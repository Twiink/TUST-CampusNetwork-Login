#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 关于页与签名更新状态视图。

use super::*;

/// 关于页：版本号、签名更新状态和项目链接。
pub(super) unsafe fn about_page(h: HWND) {
    // Layout as in linux.rs: a 320×200 version card beside the name, then 核心功能 | 更新检查
    // over 项目信息.
    surface(0, 0, 320, 200, Surface::Face(false));
    label(
        h,
        0,
        (24, 22, 140, 16),
        "NETMATE",
        single(Font::Tiny, Ink::FaceSoft),
    );
    label(
        h,
        0,
        (164, 22, 132, 16),
        concat!("v", env!("CARGO_PKG_VERSION")),
        Look {
            align: 2,
            ..single(Font::Mono, Ink::FaceSoft)
        },
    );
    label(
        h,
        0,
        (24, 56, 46, 34),
        "",
        Look {
            shape: Shape::Chip(false),
            ..Default::default()
        },
    );
    label(
        h,
        0,
        (24, 104, 272, 40),
        "NetMate",
        single(Font::Name, Ink::Face),
    );
    label(
        h,
        0,
        (24, 156, 272, 22),
        "TUST CAMPUS NETWORK",
        single(Font::Mono, Ink::Face),
    );
    let x = 320 + 36;
    let names = CW - x;
    label(
        h,
        0,
        (x, 44, names, 42),
        "NetMate",
        single(Font::Name, Ink::Text),
    );
    label(
        h,
        0,
        (x, 94, names, 22),
        "智能 WiFi 管理工具",
        single(Font::Normal, Ink::Secondary),
    );
    let version = concat!("版本 ", env!("CARGO_PKG_VERSION"));
    badge(h, x, 124, version, Badge::Auth);
    let top = 200 + 32;
    // Left column: core features.
    let mut y = heading(h, 0, top, COL, "核心功能", "");
    for item in [
        "WiFi 自动重连（三阶段优先级切换）",
        "校园网认证自动登录",
        "多账户管理",
        "网络状态监控",
        "心跳检测与断线重连",
    ] {
        label(
            h,
            0,
            (0, y + 12, 16, 16),
            "",
            Look {
                shape: Shape::Glyph(3, Ink::Ok),
                ..Default::default()
            },
        );
        label(
            h,
            0,
            (26, y + 9, COL - 26, 22),
            item,
            single(Font::Normal, Ink::Text),
        );
        y += 40;
        hairline(0, y - 1, COL);
    }
    // Right column: update check above project information.
    let x = COL + 32;
    let y = heading(h, x, top, COL, "更新检查", "");
    let y = update_view(h, x, y + 10, COL) + 24;
    let mut y = heading(h, x, y, COL, "项目信息", "");
    for (title, url) in [
        (
            "GitHub 仓库",
            "https://github.com/Twiink/TUST-CampusNetwork-Login",
        ),
        (
            "问题反馈",
            "https://github.com/Twiink/TUST-CampusNetwork-Login/issues",
        ),
    ] {
        label(
            h,
            0,
            (x, y + 10, 96, 22),
            title,
            single(Font::Strong, Ink::GoldText),
        );
        // Without Win32_UI_Shell there is no ShellExecuteW; the address stays selectable.
        let c = Control {
            look: look(Font::Small, Ink::Secondary),
            ..at(Kind::ReadOnly, 0, (x + 100, y + 12, COL - 100, 20))
        };
        make(h, w!("EDIT"), url, c, ES_AUTOHSCROLL as u32);
        y += 42;
        hairline(x, y - 1, COL);
    }
    let quit = width_of("退出 NetMate", Font::Medium) + 30;
    label(
        h,
        0,
        (x, y + 15, COL - quit - 12, 20),
        "© 2026 NetMate. All rights reserved.",
        single(Font::Small, Ink::Secondary),
    );
    click(
        h,
        (x + COL - quit, y + 8, quit, 34),
        "退出 NetMate",
        Btn::Danger,
        |_h| {
            // 只发送退出命令，等待后台回推 phase="exiting" 再销毁窗口，
            // 避免窗口先退出导致异步 IPC 线程未发出 Quit 就被强杀。
            send(Command::Quit);
        },
    );
    hairline(x, y + 50, COL);
}
/// The update status label; a progress reply only rewrites its text.
pub(super) const UPDATE_TEXT: u16 = 960;
/// Status lines that fit the label height measured for any other short status.
pub(super) fn single_line(text: &str) -> bool {
    text.chars().count() <= 24 && !text.contains('\n')
}
/// The status line and action set the update block shows for `update`.
pub(super) fn update_message(update: &Value) -> (String, Vec<(&'static str, Command, bool)>) {
    let phase = update["state"].as_str().unwrap_or("");
    let available = update["release"]["version"].as_str();
    let checking = update["checking"] == true;
    let message = if checking {
        "正在检查更新...".to_string()
    } else if let Some(error) = update["error"].as_str() {
        format!("更新失败：{error}")
    } else {
        match phase {
            "downloading" => match (update["received"].as_u64(), update["total"].as_u64()) {
                (Some(r), Some(t)) if t > 0 => format!("正在下载更新 {}%", r * 100 / t),
                _ => "正在下载更新...".into(),
            },
            "downloaded" => "更新已下载，可以安装".into(),
            "failed" => "下载失败，请重试".into(),
            _ => match available {
                Some(v) => format!("发现新版本 {v}"),
                None if update["latest"] == true => "当前已是最新版本".into(),
                None => "点击检查是否有新版本".into(),
            },
        }
    };
    let mut actions: Vec<(&str, Command, bool)> = match phase {
        "downloading" => vec![
            ("查看下载进度", Command::UpdateStatus, false),
            ("取消下载", Command::UpdateCancel, false),
        ],
        "downloaded" => vec![("立即安装", Command::UpdateInstall, false)],
        _ if available.is_some() => vec![("下载更新", Command::UpdateDownload, false)],
        _ => vec![],
    };
    actions.push((
        "检查更新",
        Command::UpdateCheck,
        checking || phase == "downloading",
    ));
    (message, actions)
}
/// The update block: status text above the actions the agent's update state allows.
/// Returns the bottom edge.
pub(super) unsafe fn update_view(h: HWND, x: i32, y: i32, width: i32) -> i32 {
    let update = ui().update.clone();
    let (message, actions) = update_message(&update);
    let height = measure(&message, Font::Small, width);
    let top = label(
        h,
        UPDATE_TEXT,
        (x, y, width, height),
        &message,
        look(Font::Small, Ink::Secondary),
    ) + 10;
    let mut left = x;
    for (title, command, disabled) in actions {
        let w = width_of(title, Font::Medium) + 30;
        let checking = matches!(command, Command::UpdateCheck);
        button(
            h,
            (left, top, w, 34),
            title,
            if matches!(command, Command::UpdateDownload | Command::UpdateInstall) {
                Btn::Primary
            } else {
                Btn::Normal
            },
            Some(act(move |h| {
                if send(command.clone()) && checking {
                    ui().update["checking"] = json!(true);
                    render(h);
                }
            })),
            disabled,
        );
        left += w + 8;
    }
    top + 34
}
