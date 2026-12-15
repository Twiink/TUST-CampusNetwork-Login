//! 用户私有数据目录与原子文件写入工具。

use anyhow::Result;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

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
