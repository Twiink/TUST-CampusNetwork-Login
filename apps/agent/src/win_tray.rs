//! 原生 Win32 托盘图标与右键菜单。
//!
//! 一个隐藏的 message-only 窗口接收托盘回调和电源广播。菜单动作通过与其他 IPC
//! 命令相同的 `Call` 通道提交，绝不在窗口消息线程里直接执行认证或配置操作。

#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::sync::OnceLock;
use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance::<u16>(1));
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CALLS: OnceLock<mpsc::Sender<Call>> = OnceLock::new();

fn copy_utf16(dest: &mut [u16], text: &str) {
    let limit = dest.len().saturating_sub(1);
    let mut written = 0usize;
    let mut unit = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut unit);
        if written + encoded.len() > limit {
            break;
        }
        dest[written..written + encoded.len()].copy_from_slice(encoded);
        written += encoded.len();
    }
    dest[written] = 0;
}

unsafe fn add_tray_icon(h: HWND) {
    let Ok(instance) = GetModuleHandleW(None) else {
        return;
    };
    let Ok(image) = LoadImageW(
        Some(instance.into()),
        APP_ICON,
        IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON),
        GetSystemMetrics(SM_CYSMICON),
        LR_DEFAULTCOLOR,
    ) else {
        return;
    };
    let mut icon = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP + 1,
        hIcon: HICON(image.0),
        ..Default::default()
    };
    copy_utf16(&mut icon.szTip, "NetMate");
    let _ = Shell_NotifyIconW(NIM_ADD, &icon);
    let _ = DestroyIcon(icon.hIcon);
}

fn send(command: Command) {
    if let Some(tx) = CALLS.get() {
        let (reply, _) = oneshot::channel();
        let _ = tx.try_send(Call { command, reply });
    }
}
unsafe extern "system" fn proc(h: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_msg = TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed);
    if taskbar_msg != 0 && message == taskbar_msg {
        add_tray_icon(h);
        return LRESULT(0);
    }
    match message {
        m if m == WM_APP + 1 => {
            if lparam.0 as u32 == WM_LBUTTONUP {
                send(Command::OpenUi)
            } else if lparam.0 as u32 == WM_RBUTTONUP
                && let Ok(menu) = CreatePopupMenu()
            {
                for (id, text) in [
                    (1, w!("打开 NetMate")),
                    (2, w!("立即登录")),
                    (3, w!("注销并暂停认证")),
                    (4, w!("恢复网络")),
                    (5, w!("退出 NetMate")),
                ] {
                    let _ = AppendMenuW(menu, MF_STRING, id, text);
                }
                let mut point = POINT::default();
                let _ = GetCursorPos(&mut point);
                let _ = SetForegroundWindow(h);
                let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, None, h, None);
                let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
                let _ = DestroyMenu(menu);
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 == 4 {
                send(Command::SystemSuspend(true));
            } else if wparam.0 == 18 || wparam.0 == 7 {
                send(Command::SystemSuspend(false));
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            match wparam.0 & 0xffff {
                1 => send(Command::OpenUi),
                2 => send(Command::Login),
                3 => send(Command::Logout),
                4 => send(Command::Retry),
                5 => send(Command::Quit),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, message, wparam, lparam),
    }
}
pub fn start(
    calls: mpsc::Sender<Call>,
    mut state: watch::Receiver<Snapshot>,
) -> tokio::task::JoinHandle<()> {
    CALLS.set(calls).ok();
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            std::sync::atomic::Ordering::Relaxed,
        );
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: w!("NetMateTray"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("NetMateTray"),
            w!("NetMate"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        add_tray_icon(h);
        WINDOW.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let _ = tx.send(h.0 as isize);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let icon = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon);
        WINDOW.store(0, std::sync::atomic::Ordering::Relaxed);
    });
    tokio::spawn(async move {
        if let Ok(raw) = rx.await {
            while state.changed().await.is_ok() {
                let state = state.borrow_and_update();
                unsafe {
                    let mut icon = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: HWND(raw as *mut _),
                        uID: 1,
                        uFlags: NIF_TIP,
                        ..Default::default()
                    };
                    let tip = format!(
                        "NetMate · {}",
                        if state.internet_reachable {
                            "已联网"
                        } else {
                            "等待网络"
                        }
                    );
                    copy_utf16(&mut icon.szTip, &tip);
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &icon);
                }
            }
        }
    })
}

pub fn shutdown() {
    let raw = WINDOW.swap(0, std::sync::atomic::Ordering::Relaxed);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn notify(title: &str, message: &str) {
    let raw = WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let balloon = GetModuleHandleW(None)
            .and_then(|instance| LoadIconW(Some(instance.into()), APP_ICON))
            .unwrap_or_default();
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(raw as *mut _),
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_USER | NIIF_LARGE_ICON,
            hBalloonIcon: balloon,
            ..Default::default()
        };
        copy_utf16(&mut data.szInfoTitle, title);
        copy_utf16(&mut data.szInfo, message);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}
