//! 配置持久化与操作系统凭据存储。
//!
//! 密码永远不会进入 `config-v1.json`。JSON 中只保存 `keyring:<key>` 形式的
//! 引用，真正内容由 [`Secrets`] 从 Windows Credential Manager、macOS Keychain
//! 或 Linux Secret Service 读取。
//!
//! 两个存储系统的写入顺序是事务性的：先写新凭据，再原子替换配置；如果替换
//! 失败，会删除刚写入的新凭据回滚；只有配置文件提交成功后，才删除旧版本中
//! 已经不再引用的凭据。这样即使进程崩溃，也不会出现“配置引用了不存在的密码”。

use crate::model::Config;
use anyhow::{Context, Result, bail};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// 凭据存储的最小抽象。
///
/// 生产环境使用系统钥匙串，测试使用内存 Map；接口只暴露按键读写和删除，
/// 避免上层代码依赖具体平台 API。
pub trait Secrets: Send + Sync {
    fn get(&self, key: &str) -> Result<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}

/// 生产实现：Windows Credential Manager、macOS Keychain 和 Linux Secret Service。
///
/// 服务名固定为 `com.netmate.native`，键名采用稳定的 `类型:ID`；仅在密码实际变化
/// 或条目删除时才写入/删除钥匙串，避免修改无关配置时反复触发系统授权弹窗。
pub struct SystemSecrets;
impl Secrets for SystemSecrets {
    fn get(&self, k: &str) -> Result<String> {
        keyring::Entry::new("com.netmate.native", k)?
            .get_password()
            .map_err(|_| anyhow::anyhow!("系统凭据无法读取，请解锁钥匙串"))
    }
    fn set(&self, k: &str, v: &str) -> Result<()> {
        keyring::Entry::new("com.netmate.native", k)?
            .set_password(v)
            .map_err(|_| anyhow::anyhow!("系统凭据无法保存，请解锁钥匙串"))
    }
    fn delete(&self, k: &str) -> Result<()> {
        let _ = keyring::Entry::new("com.netmate.native", k)?.delete_credential();
        Ok(())
    }
}

/// 配置文件的唯一写入口，同时持有凭据解析器。
pub struct Store {
    path: PathBuf,
    secrets: Box<dyn Secrets>,
}
impl Store {
    pub fn new(directory: &Path, secrets: Box<dyn Secrets>) -> Result<Self> {
        private_dir(directory)?;
        Ok(Self {
            path: directory.join("config-v1.json"),
            secrets,
        })
    }
    pub fn load(&self) -> Result<Config> {
        if !self.path.exists() {
            return Ok(Config::default());
        }
        let mut config: Config = serde_json::from_slice(&std::fs::read(&self.path)?)
            .context("配置损坏，原文件已保留")?;
        // 先解析引用再校验，这样长度限制检查的是真实密码，而不是 keyring 键名。
        // 任何无法解析的引用都会直接报错，避免把“空密码”当成用户配置。
        for a in &mut config.accounts {
            a.password = self.resolve(&a.password)?;
        }
        for w in &mut config.wifi_rules {
            w.password = self.resolve(&w.password)?;
        }
        config.validate()?;
        Ok(config)
    }
    fn resolve(&self, key: &str) -> Result<String> {
        if key.is_empty() {
            Ok(String::new())
        } else if let Some(k) = key.strip_prefix("keyring:") {
            self.secrets.get(k)
        } else {
            bail!("配置含非凭据引用的密码")
        }
    }

    /// 保存一份完整配置。
    ///
    /// 调用方必须已经通过 [`crate::model::Config::edit`] 应用编辑并完成版本号
    /// 校验；本函数只负责持久化，不会再次比较 `revision`。
    ///
    /// 顺序至关重要：
    /// 1. 校验候选配置；
    /// 2. 以稳定的 `类型:ID` 为键，仅对新增或密码发生变化的条目写入系统钥匙串；
    /// 3. 原子替换 JSON 文件；
    /// 4. 删除旧配置中不再被引用的凭据（含历史带 `revision` 后缀的旧键）。
    ///
    /// 第 3 步失败时会回滚第 2 步的变更。
    pub fn save(&self, config: &Config) -> Result<()> {
        config.validate()?;
        let old = self
            .path
            .exists()
            .then(|| std::fs::read(&self.path))
            .transpose()?;
        let old_config = old
            .as_deref()
            .and_then(|b| serde_json::from_slice::<Config>(b).ok());
        let old_refs: std::collections::HashSet<String> = old_config
            .as_ref()
            .map(|c| {
                c.accounts
                    .iter()
                    .map(|a| &a.password)
                    .chain(c.wifi_rules.iter().map(|w| &w.password))
                    .filter_map(|p| p.strip_prefix("keyring:").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let mut disk = config.clone();
        let mut active_keys = std::collections::HashSet::new();
        // 记录本次实际修改过的钥匙串条目：(key, 写入前旧值，None 表示新建)
        let mut rollback: Vec<(String, Option<String>)> = vec![];
        let prepare = (|| -> Result<()> {
            for (kind, id, pw) in disk
                .accounts
                .iter_mut()
                .map(|a| ("account", a.id.as_str(), &mut a.password))
                .chain(
                    disk.wifi_rules
                        .iter_mut()
                        .map(|w| ("wifi", w.id.as_str(), &mut w.password)),
                )
            {
                if !pw.is_empty() {
                    let key = format!("{kind}:{id}");
                    active_keys.insert(key.clone());
                    let existing = if old_refs.contains(&key) {
                        self.secrets.get(&key).ok()
                    } else {
                        None
                    };
                    if existing.as_deref() != Some(pw.as_str()) {
                        self.secrets.set(&key, pw)?;
                        rollback.push((key.clone(), existing));
                    }
                    *pw = format!("keyring:{key}");
                }
            }
            atomic_write(&self.path, &serde_json::to_vec(&disk)?)?;
            Ok(())
        })();
        if let Err(error) = prepare {
            for (key, previous) in rollback {
                match previous {
                    Some(prev) => {
                        let _ = self.secrets.set(&key, &prev);
                    }
                    None => {
                        let _ = self.secrets.delete(&key);
                    }
                }
            }
            return Err(error);
        }
        for old_key in old_refs {
            if !active_keys.contains(&old_key) {
                let _ = self.secrets.delete(&old_key);
            }
        }
        Ok(())
    }
}

/// 返回当前用户的数据目录。
///
/// 测试、冒烟和性能测量可用 `NETMATE_DATA_DIR` 指向隔离目录，避免污染真实
/// 配置。其他平台分别遵循 `LOCALAPPDATA`、`Application Support` 和
/// `XDG_DATA_HOME` 的惯例。
pub fn data_dir() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os("NETMATE_DATA_DIR") {
        return Ok(PathBuf::from(value));
    }
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("NetMateNative"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|p| p.join("Library/Application Support/NetMateNative"));
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .map(|p| p.join("netmate-native"));
    base.ok_or_else(|| anyhow::anyhow!("无法确定用户数据目录"))
}

/// 创建数据目录；在 Unix 上把权限收紧为 `0700`，只有当前用户可进入。
pub fn private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// 通过“写临时文件 + `sync_all` + 单次 rename”原子写入文件。
///
/// 先持久化临时文件再 rename，保证崩溃时旧文件仍然完整，不会出现半截配置。
/// Unix 上临时文件权限为 `0600`；Windows 的 `rename` 使用平台的替换语义，
/// 在新文件就绪前旧路径始终有效。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    // 单次 rename 完成提交；在此之前旧路径始终可见、可读。
    std::fs::rename(&temp, path)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, sync::Mutex};
    struct Memory(Mutex<HashMap<String, String>>);
    impl Secrets for Memory {
        fn get(&self, k: &str) -> Result<String> {
            self.0
                .lock()
                .unwrap()
                .get(k)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("missing"))
        }
        fn set(&self, k: &str, v: &str) -> Result<()> {
            self.0.lock().unwrap().insert(k.into(), v.into());
            Ok(())
        }
        fn delete(&self, k: &str) -> Result<()> {
            self.0.lock().unwrap().remove(k);
            Ok(())
        }
    }
    #[test]
    fn secrets_never_enter_public_or_disk_config() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path(), Box::new(Memory(Mutex::default()))).unwrap();
        let mut c = Config::default();
        c.accounts.push(crate::model::Account {
            id: "a".into(),
            username: "test".into(),
            password: "sensitive".into(),
            ..Default::default()
        });
        s.save(&c).unwrap();
        assert!(
            !std::fs::read_to_string(&s.path)
                .unwrap()
                .contains("sensitive")
        );
        assert!(!c.public().to_string().contains("sensitive"));
        assert_eq!(s.load().unwrap().accounts[0].password, "sensitive");
        let mut edit = c.public();
        edit["accounts"][0]["name"] = "renamed".into();
        assert_eq!(c.edit(edit).unwrap().accounts[0].password, "sensitive");
    }

    #[test]
    fn unchanged_secret_is_not_rewritten_across_revisions() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct CountingSecrets {
            map: Mutex<HashMap<String, String>>,
            writes: Arc<AtomicUsize>,
        }
        impl Secrets for CountingSecrets {
            fn get(&self, k: &str) -> Result<String> {
                self.map
                    .lock()
                    .unwrap()
                    .get(k)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("missing"))
            }
            fn set(&self, k: &str, v: &str) -> Result<()> {
                self.writes.fetch_add(1, Ordering::SeqCst);
                self.map.lock().unwrap().insert(k.into(), v.into());
                Ok(())
            }
            fn delete(&self, k: &str) -> Result<()> {
                self.map.lock().unwrap().remove(k);
                Ok(())
            }
        }
        let writes = Arc::new(AtomicUsize::new(0));
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(
            dir.path(),
            Box::new(CountingSecrets {
                map: Mutex::default(),
                writes: writes.clone(),
            }),
        )
        .unwrap();
        let mut c = Config::default();
        c.accounts.push(crate::model::Account {
            id: "a".into(),
            username: "student".into(),
            password: "pw".into(),
            ..Default::default()
        });
        store.save(&c).unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);

        // 修改无关设置并递增 revision，不应重复写入未变更密码的 Keychain 条目
        c.revision += 1;
        c.settings.auto_auth_paused = true;
        store.save(&c).unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert_eq!(store.load().unwrap().accounts[0].password, "pw");
    }
}
