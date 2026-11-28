#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! Windows 与 Linux 的原生界面入口。
//!
//! 本 crate 用系统原生控件还原原 React 桌面端的页面结构。界面不直接读取凭据
//! 或网络状态，所有数据都通过 `client` 从 `netmate-agent` 获取。
//!
//! Linux 在 GTK 启动前默认选择 Cairo 渲染器，避免在无 GPU 或远程环境下加载
//! 整套 GL 驱动。UI 是普通 GUI 进程，关闭它不会停止后台或正在进行的恢复轮次。

mod client;
#[cfg(target_os = "linux")]
mod linux;
mod theme;
#[cfg(target_os = "windows")]
mod windows;
fn main() {
    // Native forms and virtual lists need no GPU renderer or shader compiler.
    // Set the default before any UI or worker thread is created; users can override it.
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("GSK_RENDERER").is_none() {
            unsafe {
                std::env::set_var("GSK_RENDERER", "cairo");
            }
        }
        // GDK otherwise initializes EGL even with the Cairo renderer. On headless
        // systems that loads the entire software GL driver and its compiler.
        if std::env::var("GSK_RENDERER").as_deref() == Ok("cairo")
            && std::env::var_os("GDK_DISABLE").is_none()
        {
            unsafe {
                std::env::set_var("GDK_DISABLE", "gl,vulkan");
            }
        }
    }

    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(target_os = "windows")]
    windows::run();
    #[cfg(target_os = "macos")]
    eprintln!("macOS 界面由 Swift AppKit 目标构建");
}
