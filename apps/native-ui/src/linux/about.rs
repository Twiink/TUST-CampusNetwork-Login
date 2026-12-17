//! 关于页与签名更新状态轮询。

use super::*;

/// 关于页：单纵轴对称精密构图——居中品牌铭牌、通栏分组操作列表、2×2 等高能力格、底栏。
pub(super) fn about_page(state: &Rc<RefCell<Ui>>, content: &gtk::Box) {
    content.set_vexpand(true);
    let root = column(content, 18, &["about-page"]);
    root.set_vexpand(true);

    // 1. Centered Brand Showcase
    let hero = column(&root, 8, &["about-hero"]);
    hero.set_halign(gtk::Align::Fill);

    // Embed the installed artwork so a standalone binary also has a branded About page.
    let png = glib::Bytes::from_static(include_bytes!(
        "../../../../assets/branding/hicolor/128x128/apps/com.netmate.native.ui.png"
    ));
    let mark = match gtk::gdk::Texture::from_bytes(&png) {
        Ok(texture) => gtk::Image::from_paintable(Some(&texture)),
        Err(_) => gtk::Image::from_icon_name(DESKTOP_ID),
    };
    mark.set_pixel_size(56);
    mark.set_halign(gtk::Align::Center);
    hero.append(&mark);

    let title_row = row(&hero, 10);
    title_row.set_halign(gtk::Align::Center);
    let name = text(&title_row, "NetMate", &["about-name"]);
    name.set_wrap(false);
    name.set_valign(gtk::Align::Center);
    let version = badge(
        &title_row,
        concat!("v", env!("CARGO_PKG_VERSION")),
        &["version-pill"],
    );
    version.set_valign(gtk::Align::Center);

    centered(
        &hero,
        "天津科技大学校园网自动认证与跨平台 WiFi 守护工具",
        &["secondary", "small"],
    );
    centered(
        &hero,
        "Linux 原生客户端 · GTK 4 · 本地守护架构",
        &["about-spec-line", "mono"],
    );

    // 2. Unified Action Group (Update + Repo + Feedback, all flush-aligned)
    let group = column(&root, 0, &["about-group"]);

    // Row 1: Software Update
    let update_row = row(&group, 16);
    update_row.add_css_class("about-group-row");
    let update_copy = column(&update_row, 2, &[]);
    update_copy.set_hexpand(true);
    update_copy.set_valign(gtk::Align::Center);
    text(&update_copy, "软件更新", &["about-row-title"]);
    let status = text(&update_copy, "", &["secondary", "small"]);
    status.set_selectable(true);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_valign(gtk::Align::Center);
    update_row.append(&actions);
    {
        let mut ui = state.borrow_mut();
        ui.update_label = status;
        ui.update_actions = actions;
    }
    update_view(state);

    // Rows 2 & 3: External project links with aligned action buttons
    for (idx, (title, subtitle, action_label, url)) in [
        (
            "开源仓库",
            "github.com/Twiink/TUST-CampusNetwork-Login",
            "访问仓库",
            "https://github.com/Twiink/TUST-CampusNetwork-Login",
        ),
        (
            "问题反馈",
            "提交 Bug 报告、诊断日志或功能建议",
            "前往反馈",
            "https://github.com/Twiink/TUST-CampusNetwork-Login/issues",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let item = row(&group, 16);
        item.add_css_class("about-group-row");
        if idx == 1 {
            item.add_css_class("last");
        }
        let copy = column(&item, 2, &[]);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        text(&copy, title, &["about-row-title"]);
        let sub = text(&copy, subtitle, &["secondary", "small"]);
        sub.set_wrap(false);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let btn = button(&item, action_label, move || {
            let _ = gio::AppInfo::launch_default_for_uri(url, None::<&gio::AppLaunchContext>);
        });
        btn.add_css_class("about-action-btn");
        btn.set_valign(gtk::Align::Center);
        btn.set_tooltip_text(Some(url));
    }

    // 3. Strictly aligned 2×2 Capability Grid
    let caps = gtk::Grid::new();
    caps.add_css_class("about-cap-grid");
    caps.set_column_spacing(12);
    caps.set_row_spacing(12);
    caps.set_column_homogeneous(true);
    caps.set_row_homogeneous(true);
    root.append(&caps);

    for (idx, (title, desc)) in [
        ("三阶段自动重连", "断线按优先级依次重连，失败自动冷却保护"),
        ("校园网无感认证", "识别门户网络自动登录，多账号顺序兜底"),
        ("心跳探测与守护", "定时校验外网连通性，掉线自动恢复连接"),
        ("实时指标与日志", "监控信号频段与速率，保留 7 天诊断日志"),
    ]
    .into_iter()
    .enumerate()
    {
        let card_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card_box.add_css_class("about-cap-card");
        let head = row(&card_box, 8);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("about-cap-dot");
        dot.set_size_request(6, 6);
        dot.set_valign(gtk::Align::Center);
        head.append(&dot);
        text(&head, title, &["about-cap-title"]).set_valign(gtk::Align::Center);
        text(&card_box, desc, &["secondary", "small"]);
        caps.attach(&card_box, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }

    // Flexible spacer anchors footer cleanly to bottom
    let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filler.set_vexpand(true);
    root.append(&filler);

    // 4. Clean Bottom Footer Bar
    let footer = row(&root, 12);
    footer.add_css_class("about-footer");
    let copyright = text(
        &footer,
        "© 2026 NetMate · All rights reserved.",
        &["secondary", "small"],
    );
    copyright.set_hexpand(true);
    copyright.set_valign(gtk::Align::Center);
    let s = state.clone();
    let quit_btn = button(&footer, "退出 NetMate", move || {
        send(&s, Command::Quit);
    });
    quit_btn.add_css_class("danger");
    quit_btn.set_valign(gtk::Align::Center);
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
        let b = button(&actions, title, move || update_command(&s, command.clone()));
        b.add_css_class("about-action-btn");
        b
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
