//! 关于页与签名更新状态轮询。

use super::*;

/// 关于页：版本号、更新操作以及许可证/旧版说明。
pub(super) fn about_page(state: &Rc<RefCell<Ui>>, content: &gtk::Box) {
    // Prototype layout: a version card beside the name, then features | update and project info.
    let hero = row(content, 36);
    hero.add_css_class("about-hero");
    let face = gtk::Box::new(gtk::Orientation::Vertical, 0);
    face.set_css_classes(&["id-card", "id-body", "about-card"]);
    face.set_size_request(320, 200);
    face.set_valign(gtk::Align::Center);
    hero.append(&face);
    let top = row(&face, 12);
    top.add_css_class("id-top");
    text(&top, "NETMATE", &[]).set_wrap(false);
    spacer(&top);
    text(&top, concat!("v", env!("CARGO_PKG_VERSION")), &["mono"]).set_wrap(false);
    chip(&face, "chip", (46, 34));
    text(&face, "NetMate", &["id-title"]).set_wrap(false);
    let gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gap.set_vexpand(true);
    face.append(&gap);
    text(&face, "TUST CAMPUS NETWORK", &["id-number", "small-number"]).set_wrap(false);
    let names = column(&hero, 8, &[]);
    names.set_hexpand(true);
    names.set_valign(gtk::Align::Center);
    text(&names, "NetMate", &["about-name"]);
    text(&names, "智能 WiFi 管理工具", &["side-body"]);
    let version = badge(
        &names,
        concat!("版本 ", env!("CARGO_PKG_VERSION")),
        &["version-pill"],
    );
    version.set_halign(gtk::Align::Start);
    let grid = gtk::Grid::new();
    grid.add_css_class("about");
    grid.set_column_spacing(32);
    grid.set_row_spacing(24);
    grid.set_column_homogeneous(true);
    content.append(&grid);
    let features = gtk::Box::new(gtk::Orientation::Vertical, 0);
    features.add_css_class("sec");
    grid.attach(&features, 0, 0, 1, 1);
    text(&features, "核心功能", &["sec-title"]);
    for item in [
        "WiFi 自动重连（三阶段优先级切换）",
        "校园网认证自动登录",
        "多账户管理",
        "网络状态监控",
        "心跳检测与断线重连",
    ] {
        let line = row(&features, 10);
        line.add_css_class("feature");
        let image = gtk::Image::from_icon_name("object-select-symbolic");
        image.set_pixel_size(16);
        image.add_css_class("ok-icon");
        line.append(&image);
        text(&line, item, &[]);
    }
    let side = gtk::Box::new(gtk::Orientation::Vertical, 24);
    grid.attach(&side, 1, 0, 1, 1);
    let update = card(&side, "更新检查");
    let line = row(&update, 12);
    line.add_css_class("kv");
    let status = text(&line, "", &["secondary"]);
    status.set_selectable(true);
    status.set_hexpand(true);
    status.set_valign(gtk::Align::Center);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_valign(gtk::Align::Center);
    line.append(&actions);
    {
        let mut ui = state.borrow_mut();
        ui.update_label = status;
        ui.update_actions = actions;
    }
    update_view(state);
    let links = card(&side, "项目信息");
    let link_row = row(&links, 24);
    link_row.add_css_class("kv");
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
        let link = gtk::LinkButton::with_label(url, title);
        link.set_halign(gtk::Align::Start);
        link.add_css_class("about-link");
        link_row.append(&link);
    }
    let quit = row(&links, 12);
    quit.add_css_class("kv");
    let copyright = text(
        &quit,
        "© 2026 NetMate. All rights reserved.",
        &["secondary", "small"],
    );
    copyright.set_hexpand(true);
    copyright.set_valign(gtk::Align::Center);
    let s = state.clone();
    let b = button(&quit, "退出 NetMate", move || {
        send(&s, Command::Quit);
    });
    b.add_css_class("danger");
}
/// About page update row; the agent's update state decides which actions are offered.
pub(super) fn update_view(state: &Rc<RefCell<Ui>>) {
    let (label, actions, update) = {
        let ui = state.borrow();
        (
            ui.update_label.clone(),
            ui.update_actions.clone(),
            ui.update.clone(),
        )
    };
    clear(&actions);
    let phase = update["state"].as_str().unwrap_or("");
    if phase == "downloading" {
        poll_update(state);
    }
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
    label.set_text(&message);
    let s = state.clone();
    let add = |title: &str, command: Command| {
        let s = s.clone();
        button(&actions, title, move || update_command(&s, command.clone()))
    };
    match phase {
        "downloading" => {
            add("查看下载进度", Command::UpdateStatus);
            add("取消下载", Command::UpdateCancel);
        }
        "downloaded" => {
            add("立即安装", Command::UpdateInstall);
        }
        _ if available.is_some() => {
            add("下载更新", Command::UpdateDownload);
        }
        _ => {}
    }
    add("检查更新", Command::UpdateCheck).set_sensitive(!checking && phase != "downloading");
}
pub(super) fn update_command(state: &Rc<RefCell<Ui>>, command: Command) {
    let checking = matches!(command, Command::UpdateCheck);
    if send(state, command) && checking {
        state.borrow_mut().update["checking"] = json!(true);
        update_view(state);
    }
}
/// Polls the download while the About page shows it, as the old update panel did.
/// Each status reply re-renders the view, which schedules the next poll.
pub(super) fn poll_update(state: &Rc<RefCell<Ui>>) {
    if std::mem::replace(&mut state.borrow_mut().update_poll, true) {
        return;
    }
    let weak = Rc::downgrade(state);
    glib::timeout_add_local_once(Duration::from_secs(1), move || {
        if let Some(state) = weak.upgrade() {
            state.borrow_mut().update_poll = false;
            if state.borrow().page == "关于" && state.borrow().update["state"] == "downloading" {
                send(&state, Command::UpdateStatus);
            }
        }
    });
}
