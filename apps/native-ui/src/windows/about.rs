#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 关于页与签名更新状态视图。

use super::*;

/// 关于页：品牌信息、软件更新、项目链接与功能概览。
pub(super) unsafe fn about_page(h: HWND) {
    surface(CW / 2 - 28, 0, 56, 56, Surface::Field);
    label(
        h,
        0,
        (CW / 2 - 15, 13, 30, 30),
        "",
        Look {
            shape: Shape::Icon(1, Ink::Text),
            ..Default::default()
        },
    );
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let name_width = width_of("NetMate", Font::Name) + 8;
    let version_width = width_of(version, Font::Tiny) + 16;
    let left = (CW - name_width - version_width - 10) / 2;
    label(
        h,
        0,
        (left, 64, name_width, 44),
        "NetMate",
        single(Font::Name, Ink::Text),
    );
    badge(h, left + name_width + 10, 75, version, Badge::Neutral);
    label(
        h,
        0,
        (0, 108, CW, 22),
        "天津科技大学校园网自动认证与跨平台 WiFi 守护工具",
        centered(Font::Normal, Ink::Secondary),
    );
    label(
        h,
        0,
        (0, 132, CW, 22),
        "Windows 原生客户端 · Win32 · 本地守护架构",
        centered(Font::Small, Ink::Secondary),
    );

    const INSET: i32 = 16;
    const INNER: i32 = CW - 2 * INSET;
    let group = surface(0, 170, CW, 0, Surface::Field);
    let mut y = update_view(h, INSET, 170, INNER);
    for (title, detail, action, url) in [
        (
            "开源仓库",
            "GitHub · TUST-CampusNetwork-Login",
            "访问仓库",
            "https://github.com/Twiink/TUST-CampusNetwork-Login",
        ),
        (
            "问题反馈",
            "提交问题报告或功能建议",
            "前往反馈",
            "https://github.com/Twiink/TUST-CampusNetwork-Login/issues",
        ),
    ] {
        hairline(INSET, y, INNER);
        label(
            h,
            0,
            (INSET, y + 8, INNER - 128, 22),
            title,
            single(Font::Strong, Ink::Text),
        );
        label(
            h,
            0,
            (INSET, y + 29, INNER - 128, 20),
            detail,
            single(Font::Small, Ink::Secondary),
        );
        click(
            h,
            (CW - INSET - 106, y + 11, 106, 34),
            action,
            Btn::Normal,
            move |h| {
                let url = wide(url);
                let result = windows::Win32::UI::Shell::ShellExecuteW(
                    Some(h),
                    w!("open"),
                    PCWSTR(url.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
                if result.0 as isize <= 32 {
                    feedback(h, "无法打开链接");
                }
            },
        );
        y += 56;
    }
    set_bottom(group, y + 4);
    y += 20;
    const CELL: i32 = (CW - 12) / 2;
    let capabilities = [
        ("三阶段自动重连", "断线按优先级重连，失败后进入冷却期"),
        ("校园网无感认证", "识别门户网络并按账号顺序自动登录"),
        ("心跳检测与守护", "定时检查网络连通性，掉线后恢复连接"),
        ("实时指标与日志", "查看信号、速率与最近 7 天的运行记录"),
    ];
    for (i, (title, detail)) in capabilities.into_iter().enumerate() {
        let x = (i % 2) as i32 * (CELL + 12);
        let top = y + (i / 2) as i32 * 74;
        surface(x, top, CELL, 64, Surface::Field);
        label(
            h,
            0,
            (x + 14, top + 9, CELL - 28, 22),
            title,
            single(Font::Strong, Ink::Text),
        );
        label(
            h,
            0,
            (x + 14, top + 34, CELL - 28, 20),
            detail,
            single(Font::Small, Ink::Secondary),
        );
    }
    y += 154;
    hairline(0, y, CW);
    label(
        h,
        0,
        (0, y + 15, CW - 144, 20),
        "© 2026 NetMate",
        single(Font::Small, Ink::Secondary),
    );
    click(
        h,
        (CW - 132, y + 8, 132, 34),
        "退出 NetMate",
        Btn::Danger,
        |_| {
            send(Command::Quit);
        },
    );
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
/// Status and the available actions share the first row of the About card.
unsafe fn update_view(h: HWND, x: i32, y: i32, width: i32) -> i32 {
    let update = ui().update.clone();
    let (message, actions) = update_message(&update);
    let size = |title| width_of(title, Font::Medium) + 28;
    let actions_width: i32 = actions.iter().map(|(title, _, _)| size(title) + 8).sum();
    let status_width = width - actions_width - 12;
    label(
        h,
        0,
        (x, y + 9, status_width, 22),
        "软件更新",
        single(Font::Strong, Ink::Text),
    );
    let height = measure(&message, Font::Small, status_width).max(21);
    label(
        h,
        UPDATE_TEXT,
        (x, y + 30, status_width, height),
        &message,
        look(Font::Small, Ink::Secondary),
    );
    let row_height = (height + 40).max(56);
    let mut left = x + width - actions_width + 8;
    for (title, command, disabled) in actions {
        let w = size(title);
        let checking = matches!(command, Command::UpdateCheck);
        button(
            h,
            (left, y + (row_height - 34) / 2, w, 34),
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
    y + row_height
}
