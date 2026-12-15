//! 无法放进 UI crate 的进程与操作系统集成。
//!
//! 这里负责拉起平台界面、把安装包交给系统安装器，以及在 macOS 上用短生命周期
//! 辅助进程替换 `.app`。放在后台进程中，UI 就不需要写自己的 bundle，
//! 窗口重启期间后台也能继续存活。

use anyhow::Result;
use netmate_core::update::Release;
use std::{path::Path, process::Stdio};

/// 启动与后台同目录的 UI 可执行文件，并断开 stdin。
///
/// UI 只是后台的子进程，用于跟踪生命周期；关闭 UI 绝不能反向终止后台。
pub fn open_ui() -> Result<tokio::process::Child> {
    let exe = std::env::current_exe()?;
    let ui = exe.with_file_name(if cfg!(windows) {
        "netmate-ui.exe"
    } else {
        "netmate-ui"
    });
    Ok(tokio::process::Command::new(ui)
        .stdin(Stdio::null())
        .spawn()?)
}

/// 把已经校验过的安装包交给平台安装器。
///
/// Linux 通过 `pkexec` 调用系统包管理器；Windows 启动 NSIS 安装程序；macOS
/// 重新执行当前二进制并带 `--apply-update`，等当前进程退出后再替换 app bundle。
pub fn install(path: &Path, release: &Release) -> Result<()> {
    let _ = release;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| matches!(*s, "deb" | "rpm"))
            .unwrap_or("deb");
        // 将安装包复制到全局可读临时文件，避免 apt-get 的 `_apt` 沙箱用户无法读取
        // 权限为 0700 的用户数据目录中的安装包。
        let staged =
            std::env::temp_dir().join(format!("netmate-update-{}.{ext}", std::process::id()));
        std::fs::copy(path, &staged)?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o644))?;

        let (manager, args): (&str, &[&str]) = if ext == "rpm" {
            if Path::new("/usr/bin/dnf").exists() {
                ("/usr/bin/dnf", &["install", "-y"])
            } else if Path::new("/usr/bin/zypper").exists() {
                (
                    "/usr/bin/zypper",
                    &["--non-interactive", "install", "--allow-unsigned-rpm"],
                )
            } else if Path::new("/usr/bin/rpm").exists() {
                ("/usr/bin/rpm", &["-Uvh"])
            } else {
                anyhow::bail!("未找到可用的 RPM 包管理器（dnf/zypper/rpm）")
            }
        } else {
            ("/usr/bin/apt-get", &["install", "-y"])
        };
        std::process::Command::new("pkexec")
            .arg(manager)
            .args(args)
            .arg(&staged)
            .spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        let manifest = path.with_extension("release.json");
        netmate_core::store::atomic_write(&manifest, &serde_json::to_vec(release)?)?;
        std::process::Command::new(std::env::current_exe()?)
            .arg("--apply-update")
            .arg(path)
            .arg(manifest)
            .arg(std::process::id().to_string())
            .spawn()?;
    }
    Ok(())
}
#[cfg(target_os = "macos")]
/// 校验签名压缩包和解压后的 bundle，然后替换已安装的 `.app`。
///
/// 调用方会先让主应用退出，再启动本辅助进程。旧 bundle 先重命名成同级备份，
/// 最终 rename 失败时再恢复并重新拉起旧版应用；完成后清理临时暂存目录、备份和
/// 更新元数据，避免残留垃圾目录。
pub fn apply_update(args: &[String]) -> Result<()> {
    let archive = std::path::PathBuf::from(
        args.get(2)
            .ok_or_else(|| anyhow::anyhow!("missing archive"))?,
    );
    let manifest = std::path::PathBuf::from(
        args.get(3)
            .ok_or_else(|| anyhow::anyhow!("missing release metadata"))?,
    );
    let parent: u32 = args
        .get(4)
        .ok_or_else(|| anyhow::anyhow!("missing parent"))?
        .parse()?;

    let current = std::env::current_exe()?;
    let target = current
        .ancestors()
        .nth(3)
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or_else(|| anyhow::anyhow!("更新仅支持已安装应用包"))?
        .to_path_buf();
    let stage = target.with_file_name(format!(".netmate-update-{}", std::process::id()));
    let backup = target.with_file_name(".NetMate.previous.app");

    struct Cleanup {
        stage: std::path::PathBuf,
        manifest: std::path::PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.stage);
            let _ = std::fs::remove_file(&self.manifest);
        }
    }
    let _cleanup = Cleanup {
        stage: stage.clone(),
        manifest: manifest.clone(),
    };

    let apply = || -> Result<()> {
        let release: Release = serde_json::from_slice(&std::fs::read(&manifest)?)?;
        release.verify(
            option_env!("NETMATE_UPDATE_PUBLIC_KEY")
                .ok_or_else(|| anyhow::anyhow!("更新公钥未配置"))?,
        )?;
        release.verify_file(&archive)?;
        std::fs::create_dir(&stage)
            .map_err(|_| anyhow::anyhow!("应用目录不可写，请通过 Finder 将新版应用放入安装目录"))?;
        let extracted = stage.join("NetMate.app");
        let extract = std::process::Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&archive)
            .arg(&stage)
            .status()?;
        if !extract.success() {
            anyhow::bail!("更新包解压失败")
        }
        // 校验外层 bundle 及全部内置可执行文件签名（避免依赖已弃用的 `--deep`）。
        let macos_dir = extracted.join("Contents/MacOS");
        for binary in ["netmate-agent", "netmate-cli", "netmate-host", "netmate-ui"] {
            let path = macos_dir.join(binary);
            if !std::process::Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&path)
                .status()?
                .success()
            {
                anyhow::bail!("macOS 内置组件签名无效")
            }
        }
        if !std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&extracted)
            .status()?
            .success()
        {
            anyhow::bail!("macOS 应用签名无效")
        }
        let info = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
            .arg(extracted.join("Contents/Info.plist"))
            .output()?;
        if !info.status.success()
            || String::from_utf8_lossy(&info.stdout).trim() != "com.netmate.native"
        {
            anyhow::bail!("更新应用标识不匹配")
        }
        for _ in 0..100 {
            if unsafe { libc::kill(parent as i32, 0) } != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if unsafe { libc::kill(parent as i32, 0) } == 0 {
            anyhow::bail!("请先退出正在运行的 NetMate")
        }
        if backup.exists() {
            std::fs::remove_dir_all(&backup)?;
        }
        std::fs::rename(&target, &backup)
            .map_err(|_| anyhow::anyhow!("应用目录不可写，请通过 Finder 将新版应用放入安装目录"))?;
        if let Err(error) = std::fs::rename(&extracted, &target) {
            let _ = std::fs::rename(&backup, &target);
            return Err(error.into());
        }
        let _ = std::fs::remove_dir_all(&backup);
        let _ = std::fs::remove_file(&archive);
        Ok(())
    };

    let result = apply();
    // 无论升级成功还是失败，只要旧进程已经退出且目标 bundle 存在，都重新拉起应用避免用户失联。
    if target.exists() && (result.is_ok() || unsafe { libc::kill(parent as i32, 0) } != 0) {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(&target)
            .spawn();
    }
    result
}
