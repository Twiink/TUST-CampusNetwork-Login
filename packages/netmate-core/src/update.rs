//! 签名发布元数据与流式产物校验。
//!
//! 信任链分为三步：
//! 1. 通过 HTTPS 获取更新索引；
//! 2. 用编译进二进制的 Ed25519 公钥验证选中的 [`Release`] 字段；
//! 3. 把安装包流式下载到磁盘，按签名中的长度和 SHA-256 校验后，才交给安装器。
//!
//! 私钥永远不进入构建产物，只存在于发布工作流；只有
//! `tools/native/manifest.py` 用它给索引签名。客户端即使拿到完整索引，
//! 也无法伪造新的下载地址或替换安装包。

use anyhow::{Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::Path,
};

/// 单个平台/架构的一条签名发布记录。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub version: String,
    pub platform: String,
    pub arch: String,
    pub url: String,
    pub length: u64,
    pub sha256: String,
    pub signature: String,
}

impl Release {
    /// 参与签名的规范字节串。
    ///
    /// 字段顺序和换行分隔符属于协议的一部分，必须与
    /// `tools/native/manifest.py` 完全一致；任何改动都会让已发布的签名全部失效。
    pub fn signed_message(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.version, self.platform, self.arch, self.url, self.length, self.sha256
        )
    }

    /// 校验元数据签名，以及下载前就能判断的安全约束。
    ///
    /// URL 必须是 HTTPS 且不能内嵌用户名/密码；文件长度必须大于 0 且不超过
    /// 128 MiB；平台和架构必须与当前二进制一致。这样可以在浪费流量下载之前
    /// 拒绝指向其他平台或明显异常的更新。
    pub fn verify(&self, key: &str) -> Result<()> {
        use ed25519_dalek::{Signature, Verifier, VerifyingKey};
        let bytes = base64::engine::general_purpose::STANDARD.decode(key)?;
        let key = VerifyingKey::from_bytes(bytes.as_slice().try_into()?)?;
        let signature = base64::engine::general_purpose::STANDARD.decode(&self.signature)?;
        key.verify(
            self.signed_message().as_bytes(),
            &Signature::from_slice(&signature)?,
        )?;
        let url = url::Url::parse(&self.url)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || self.length == 0
            || self.length > 128 * 1024 * 1024
            || self.sha256.len() != 64
        {
            bail!("更新元数据无效")
        }
        if self.platform != std::env::consts::OS || self.arch != std::env::consts::ARCH {
            bail!("更新平台不匹配")
        }
        Ok(())
    }

    /// 用签名元数据校验已经下载的安装包。
    ///
    /// 以 32 KiB 块计算 SHA-256，几百 MiB 的安装包也不需要整体载入内存。
    /// 先比较长度可以尽早发现截断文件，再计算摘要确认内容未被替换。
    pub fn verify_file(&self, path: &Path) -> Result<()> {
        let mut file = std::fs::File::open(path)?;
        if file.metadata()?.len() != self.length {
            bail!("更新文件长度不匹配")
        }
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 32768];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        if format!("{:x}", hash.finalize()) != self.sha256.to_lowercase() {
            bail!("更新摘要不匹配")
        }
        Ok(())
    }

    /// 下载到 `.partial` 文件，校验通过后再原子改名为正式文件。
    ///
    /// 下载失败会删除临时文件，避免下次误用半成品。流式写入在阻塞线程中执行，
    /// 避免阻塞单线程 Tokio 运行时；同时校验重定向后的最终 URL 仍为 HTTPS。
    pub async fn download(&self, path: &Path, progress: impl Fn(u64)) -> Result<()> {
        let temp = path.with_extension("partial");
        let result = async {
            let client = reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::limited(5))
                .build()?;
            let mut response = client
                .get(&self.url)
                .timeout(std::time::Duration::from_secs(300))
                .send()
                .await
                .map_err(|_| anyhow::anyhow!("更新下载失败"))?
                .error_for_status()
                .map_err(|_| anyhow::anyhow!("更新服务器返回错误"))?;
            if response.url().scheme() != "https" {
                bail!("更新重定向目标必须使用 HTTPS")
            }
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let write_temp = temp.clone();
            let writer = tokio::task::spawn_blocking(move || -> Result<()> {
                let mut file = std::fs::File::create(&write_temp)?;
                while let Some(chunk) = rx.blocking_recv() {
                    file.write_all(&chunk)?;
                }
                file.sync_all()?;
                Ok(())
            });
            let mut received = 0u64;
            while let Some(chunk) =
                tokio::time::timeout(std::time::Duration::from_secs(30), response.chunk())
                    .await
                    .map_err(|_| anyhow::anyhow!("更新下载超时"))?
                    .map_err(|_| anyhow::anyhow!("更新下载中断"))?
            {
                received += chunk.len() as u64;
                if received > self.length {
                    bail!("更新文件超过声明长度")
                }
                tx.send(chunk.to_vec())
                    .await
                    .map_err(|_| anyhow::anyhow!("更新写入失败"))?;
                progress(received);
            }
            drop(tx);
            writer
                .await
                .map_err(|_| anyhow::anyhow!("更新写入任务中断"))??;
            let verify_release = self.clone();
            let verify_temp = temp.clone();
            let final_path = path.to_path_buf();
            tokio::task::spawn_blocking(move || -> Result<()> {
                verify_release.verify_file(&verify_temp)?;
                std::fs::rename(&verify_temp, &final_path)?;
                Ok(())
            })
            .await
            .map_err(|_| anyhow::anyhow!("更新校验任务中断"))??;
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}

/// 获取更新索引并选出最新的兼容版本。
///
/// 没有配置 `NETMATE_UPDATE_ENDPOINT` 或 `NETMATE_UPDATE_PUBLIC_KEY` 的构建
/// 故意不允许更新：返回 `Ok(None)` 会掩盖打包错误，因此这里明确报错，
/// 让发布流程尽早发现漏配。
pub async fn check() -> Result<Option<Release>> {
    let endpoint = option_env!("NETMATE_UPDATE_ENDPOINT")
        .ok_or_else(|| anyhow::anyhow!("此构建尚未配置签名更新源"))?;
    let key = option_env!("NETMATE_UPDATE_PUBLIC_KEY")
        .ok_or_else(|| anyhow::anyhow!("此构建尚未配置更新公钥"))?;
    if !endpoint.starts_with("https://") {
        bail!("更新源必须使用 HTTPS")
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    let mut response = client
        .get(endpoint)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("检查更新失败"))?
        .error_for_status()
        .map_err(|_| anyhow::anyhow!("更新服务器返回错误"))?;
    let mut bytes = Vec::new();
    while let Some(b) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("更新元数据读取失败"))?
    {
        if bytes.len() + b.len() > 65536 {
            bail!("更新元数据过大")
        }
        bytes.extend_from_slice(&b)
    }
    let releases: Vec<Release> = serde_json::from_slice(&bytes)?;
    let linux_ext = if cfg!(target_os = "linux") {
        Some(linux_package_extension())
    } else {
        None
    };
    let release = releases
        .into_iter()
        .filter(|r| {
            r.platform == std::env::consts::OS
                && r.arch == std::env::consts::ARCH
                && version(&r.version) > version(env!("CARGO_PKG_VERSION"))
                && linux_ext.is_none_or(|ext| r.url.split('?').next().unwrap_or("").ends_with(ext))
        })
        .max_by_key(|r| version(&r.version));
    if let Some(r) = &release {
        r.verify(key)?;
    }
    Ok(release)
}

fn package_ext_from_os_release(content: &str) -> Option<&'static str> {
    let mut ids = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let value = trimmed
            .strip_prefix("ID=")
            .or_else(|| trimmed.strip_prefix("ID_LIKE="));
        if let Some(raw) = value {
            let clean = raw.trim_matches(['"', '\'']);
            ids.extend(clean.split_whitespace().map(str::to_ascii_lowercase));
        }
    }
    if ids.iter().any(|id| {
        matches!(
            id.as_str(),
            "debian" | "ubuntu" | "linuxmint" | "pop" | "kali" | "deepin"
        )
    }) {
        return Some(".deb");
    }
    if ids.iter().any(|id| {
        matches!(
            id.as_str(),
            "fedora"
                | "rhel"
                | "centos"
                | "rocky"
                | "almalinux"
                | "suse"
                | "opensuse"
                | "opensuse-tumbleweed"
                | "opensuse-leap"
        )
    }) {
        return Some(".rpm");
    }
    None
}

fn linux_package_extension() -> &'static str {
    if let Ok(content) = std::fs::read_to_string("/etc/os-release")
        && let Some(ext) = package_ext_from_os_release(&content)
    {
        return ext;
    }
    if std::path::Path::new("/usr/bin/dpkg").exists() {
        ".deb"
    } else {
        ".rpm"
    }
}

/// 解析 `major.minor.patch` 形式的版本号，并允许带前导 `v`。
///
/// 只接受三个十进制片段；缺段、多段、预发布后缀或非数字内容都返回 `None`，
/// 从而在比较更新版本时不会把 `2.0`、`2.0.0-beta` 之类的字符串误判为正式版。
fn version(v: &str) -> Option<(u32, u32, u32)> {
    let p: Vec<_> = v
        .trim_start_matches('v')
        .split('.')
        .map(str::parse::<u32>)
        .collect();
    if p.len() != 3 {
        return None;
    }
    Some((
        *p[0].as_ref().ok()?,
        *p[1].as_ref().ok()?,
        *p[2].as_ref().ok()?,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signed_metadata_and_streamed_artifact_reject_tampering() {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let public =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().to_bytes());
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("update");
        std::fs::write(&file, b"native artifact").unwrap();
        let mut release = Release {
            version: "2.1.0".into(),
            platform: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            url: "https://example.com/native-package".into(),
            length: 15,
            sha256: format!("{:x}", Sha256::digest(b"native artifact")),
            signature: String::new(),
        };
        release.signature = base64::engine::general_purpose::STANDARD
            .encode(signing.sign(release.signed_message().as_bytes()).to_bytes());
        release.verify(&public).unwrap();
        release.verify_file(&file).unwrap();
        release.version = "2.2.0".into();
        assert!(release.verify(&public).is_err());
        std::fs::write(&file, b"modified bytes!").unwrap();
        assert!(release.verify_file(&file).is_err());
    }

    #[test]
    fn detects_linux_package_format_from_os_release() {
        assert_eq!(
            package_ext_from_os_release("ID=ubuntu\nID_LIKE=debian\n"),
            Some(".deb")
        );
        assert_eq!(
            package_ext_from_os_release("ID=fedora\nVERSION_ID=41\n"),
            Some(".rpm")
        );
        assert_eq!(
            package_ext_from_os_release("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"),
            Some(".rpm")
        );
        assert_eq!(package_ext_from_os_release("ID=arch\n"), None);
    }
}
