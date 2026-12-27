//! NetMate 页面的 GTK4「主控柱 · Control Dock」实现。
//!
//! 本文件是其他原生客户端的行为基准：
//! - 左侧常驻 316px 实体连接主控柱：状态灯、实体滑动主开关、账号与心跳进度、底部保留的 Cairo 日夜动画开关；
//! - 右侧顶置极简下划线标签栏（运行状态 / 配置设置 / 运行日志 / 关于）与单色工作区；
//! - 设置页编辑草稿后防抖保存；日志页使用游标分页与虚拟化列表。
//!
//! 只有渲染页面或结构签名变化时才重建控件树；倒计时和心跳进度条原地更新，
//! 避免闪烁和输入焦点丢失。

use crate::client::{self, Event};
use gtk::{gio, glib, prelude::*};
use netmate_ipc::{
    dto::{LogQuery, Network, WifiRule},
    protocol::Command,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc, time::Duration};
type Edit = Box<dyn Fn(&mut Value)>;
const DESKTOP_ID: &str = "com.netmate.native.ui";

mod about;
mod home;
mod logs;
mod settings;
mod toggle;
mod widgets;

use about::*;
use home::*;
use logs::*;
use settings::*;
use toggle::*;
use widgets::*;

struct Ui {
    window: gtk::ApplicationWindow,
    dock_led: gtk::Box,
    dock_body: gtk::Box,
    dock_signature: String,
    /// Persistent dock countdowns: `(label, optional heartbeat progress bar, is_heartbeat)`.
    dock_countdowns: Vec<(gtk::Label, Option<gtk::ProgressBar>, bool)>,
    body: gtk::Box,
    home: gtk::Box,
    home_signature: String,
    /// Home page countdown labels; `true` reads the heartbeat deadline, `false` the retry deadline.
    countdowns: Vec<(gtk::Label, bool)>,
    ticking: bool,
    scan: Value,
    scanning: bool,
    scan_button: Option<gtk::Button>,
    saving: bool,
    edits: Vec<Edit>,
    update: Value,
    /// A status poll is scheduled; at most one runs at a time.
    update_poll: bool,
    update_label: gtk::Label,
    update_actions: gtk::Box,
    scroll: Option<gtk::ScrolledWindow>,
    rendered_page: String,
    navigation: Vec<(String, gtk::ToggleButton)>,
    feedback: gtk::Label,
    tx: async_channel::Sender<Command>,
    config: Value,
    network: Value,
    page: String,
    query: LogQuery,
    cursors: Vec<Option<String>>,
    next: Option<String>,
    log_entries: Vec<Value>,
    log_count: gtk::Label,
    log_empty: gtk::Label,
    log_generation: u64,
    log_model: gtk::StringList,
}

/// 创建 GTK 应用、加载 CSS、订阅后台并显示第一页。
pub fn run() {
    let app = gtk::Application::builder()
        .application_id(DESKTOP_ID)
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        gtk::Window::set_default_icon_name(DESKTOP_ID);
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("NetMate")
            .default_width(1100)
            .default_height(800)
            .build();
        window.add_css_class("netmate");
        let dark = crate::theme::saved_dark().unwrap_or_else(|| {
            gtk::Settings::default()
                .is_some_and(|settings| settings.is_gtk_application_prefer_dark_theme())
        });
        let provider = gtk::CssProvider::new();
        provider.load_from_data(&render_stylesheet(dark));
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&window),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        if dark {
            window.add_css_class("dark");
        }
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(dark);
        }

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);

        // =====================================================================
        // Left: Persistent 316px Control Dock
        // =====================================================================
        let dock = gtk::Box::new(gtk::Orientation::Vertical, 16);
        dock.add_css_class("dock");
        dock.set_width_request(340);
        dock.set_hexpand(false);

        let brand = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        brand.add_css_class("dock-brand");
        let dock_led = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dock_led.add_css_class("dock-led");
        dock_led.set_size_request(9, 9);
        dock_led.set_valign(gtk::Align::Center);
        brand.append(&dock_led);
        let brand_texture = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_static(
            include_bytes!("../../../../assets/branding/netmate-mark-inkwash.png"),
        ))
        .expect("embedded NetMate brand mark");
        let brand_mark = gtk::Picture::for_paintable(&brand_texture);
        brand_mark.set_content_fit(gtk::ContentFit::Contain);
        brand_mark.set_can_shrink(true);
        brand_mark.set_size_request(30, 26);
        brand_mark.set_valign(gtk::Align::Center);
        brand_mark.add_css_class("brand-mark");
        brand.append(&brand_mark);
        let brand_name = text(&brand, "NetMate", &["brand-name"]);
        brand_name.set_valign(gtk::Align::Center);
        brand_name.set_wrap(false);
        spacer(&brand);
        let brand_ver = text(
            &brand,
            concat!("v", env!("CARGO_PKG_VERSION")),
            &["brand-ver"],
        );
        brand_ver.set_valign(gtk::Align::Center);
        brand_ver.set_wrap(false);
        dock.append(&brand);

        let pass_texture = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_static(
            include_bytes!("../../../../assets/branding/netmate-icon-inkwash-option-02-pass.png"),
        ))
        .expect("embedded NetMate campus pass illustration");
        let dock_hero = gtk::Picture::for_paintable(&pass_texture);
        dock_hero.set_alternative_text(Some("NetMate 校园通行卡与网线插画"));
        dock_hero.set_content_fit(gtk::ContentFit::Contain);
        dock_hero.set_can_shrink(true);
        dock_hero.set_hexpand(true);
        dock_hero.set_halign(gtk::Align::Fill);
        dock_hero.set_size_request(-1, 164);
        dock_hero.add_css_class("dock-hero");
        dock.append(&dock_hero);

        let dock_body = gtk::Box::new(gtk::Orientation::Vertical, 14);
        dock.append(&dock_body);

        let space = gtk::Box::new(gtk::Orientation::Vertical, 0);
        space.set_vexpand(true);
        dock.append(&space);

        // Preserved Cairo animated Day/Night toggle in the dock footer
        let appearance = gtk::ToggleButton::new();
        appearance.add_css_class("theme-switch");
        appearance.set_valign(gtk::Align::Center);
        appearance.set_cursor_from_name(Some("pointer"));
        appearance.set_active(dark);
        let anim = Rc::new(RefCell::new(Toggle {
            night: dark,
            theme: Tween::at(if dark { 1.0 } else { 0.0 }),
            knob: Tween::at(knob_x(dark, false)),
            ..Toggle::default()
        }));
        let drawing = gtk::DrawingArea::new();
        drawing.set_content_width(TOGGLE_BOX.0);
        drawing.set_content_height(TOGGLE_BOX.1);
        let frame = anim.clone();
        drawing.set_draw_func(move |_, context, width, height| {
            draw_toggle(context, width, height, &frame.borrow());
        });
        appearance.set_child(Some(&drawing));
        let motion = gtk::EventControllerMotion::new();
        for hover in [true, false] {
            let anim = anim.clone();
            let area = drawing.downgrade();
            let set = move || {
                if let Some(area) = area.upgrade() {
                    anim.borrow_mut().hover = hover;
                    animate_toggle(&anim, &area);
                }
            };
            if hover {
                motion.connect_enter(move |_, _, _| set());
            } else {
                motion.connect_leave(move |_| set());
            }
        }
        appearance.add_controller(motion);
        theme_accessibility(&appearance, dark);

        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        foot.add_css_class("dock-foot");
        let caption = gtk::Label::new(Some("白天 / 黑夜"));
        caption.add_css_class("rail-caption");
        caption.set_valign(gtk::Align::Center);
        foot.append(&caption);
        spacer(&foot);
        foot.append(&appearance);
        dock.append(&foot);
        root.append(&dock);

        // =====================================================================
        // Right: Top Underline Tab Bar + Clean Monochrome Workspace
        // =====================================================================
        let workspace = gtk::Box::new(gtk::Orientation::Vertical, 0);
        workspace.set_hexpand(true);
        workspace.set_vexpand(true);
        workspace.add_css_class("workspace");

        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 36);
        tabs.add_css_class("work-tabs");
        workspace.append(&tabs);

        let main = gtk::Box::new(gtk::Orientation::Vertical, 10);
        main.set_hexpand(true);
        main.set_vexpand(true);
        main.add_css_class("main-content");
        workspace.append(&main);

        let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
        body.set_vexpand(true);
        main.append(&body);

        let feedback = gtk::Label::new(None);
        feedback.set_xalign(0.0);
        feedback.set_wrap(true);
        feedback.set_selectable(true);
        feedback.set_visible(false);
        feedback.add_css_class("secondary");
        feedback.add_css_class("small");
        feedback.add_css_class("feedback-bar");
        main.append(&feedback);

        root.append(&workspace);
        window.set_child(Some(&root));

        let (tx, rx) = client::start();
        let state = Rc::new(RefCell::new(Ui {
            window: window.clone(),
            dock_led,
            dock_body,
            dock_signature: String::new(),
            dock_countdowns: vec![],
            body,
            home: gtk::Box::new(gtk::Orientation::Vertical, 0),
            home_signature: String::new(),
            countdowns: vec![],
            ticking: false,
            scan: Value::Null,
            scanning: false,
            scan_button: None,
            saving: false,
            edits: vec![],
            update: json!({}),
            update_poll: false,
            update_label: gtk::Label::new(None),
            update_actions: gtk::Box::new(gtk::Orientation::Horizontal, 8),
            scroll: None,
            rendered_page: String::new(),
            navigation: vec![],
            feedback,
            tx,
            config: Value::Null,
            network: Value::Null,
            page: "运行状态".into(),
            query: LogQuery::default(),
            cursors: vec![],
            next: None,
            log_entries: vec![],
            log_count: gtk::Label::new(None),
            log_empty: gtk::Label::new(None),
            log_generation: 0,
            log_model: gtk::StringList::new(&[]),
        }));

        for (page, title) in [
            ("运行状态", "运行状态"),
            ("配置设置", "配置设置"),
            ("日志", "运行日志"),
            ("关于", "关于"),
        ] {
            let item = gtk::ToggleButton::with_label(title);
            item.add_css_class("navigation");
            item.update_property(&[gtk::accessible::Property::Label(title)]);
            let ui = state.clone();
            item.connect_clicked(move |_| {
                ui.borrow_mut().page = page.into();
                render(&ui);
            });
            tabs.append(&item);
            state.borrow_mut().navigation.push((page.into(), item));
        }

        let weak = Rc::downgrade(&state);
        let area = drawing.downgrade();
        let css_provider = provider.clone();
        appearance.connect_toggled(move |toggle| {
            let Some(state) = weak.upgrade() else { return };
            let dark = toggle.is_active();
            css_provider.load_from_data(&render_stylesheet(dark));
            {
                let ui = state.borrow();
                if dark {
                    ui.window.add_css_class("dark");
                } else {
                    ui.window.remove_css_class("dark");
                }
                if let Some(settings) = gtk::Settings::default() {
                    settings.set_gtk_application_prefer_dark_theme(dark);
                }
            }
            theme_accessibility(toggle, dark);
            if let Some(area) = area.upgrade() {
                anim.borrow_mut().night = dark;
                animate_toggle(&anim, &area);
            }
            state.borrow_mut().home_signature.clear();
            refresh_home(&state);
            crate::theme::save_later(dark, client::report);
        });

        glib::spawn_future_local({
            let state = state.clone();
            async move {
                while let Ok(event) = rx.recv().await {
                    match event {
                        Event::State(v) => apply_state(&state, v),
                        Event::Error(command, e) => on_error(&state, command, &e),
                        Event::Reply(command, value) => on_reply(&state, command, value),
                    }
                }
            }
        });
        let quit = gio::SimpleAction::new("quit", None);
        let close_window = window.clone();
        quit.connect_activate(move |_, _| close_window.close());
        app.add_action(&quit);
        let ready = Rc::new(std::cell::Cell::new(false));
        let weak = Rc::downgrade(&state);
        let painting = Rc::new(RefCell::new(
            None::<(gtk::gdk::FrameClock, glib::SignalHandlerId)>,
        ));
        window.connect_map(move |window| {
            if ready.get() {
                return;
            }
            if let Some((old, id)) = painting.borrow_mut().take() {
                old.disconnect(id);
            }
            if let Some(clock) = window.frame_clock() {
                let ready = ready.clone();
                let weak = weak.clone();
                let slot = painting.clone();
                let id = clock.connect_after_paint(move |_| {
                    if let Some(state) = weak.upgrade()
                        && !ready.get()
                        && !state.borrow().config.is_null()
                    {
                        ready.set(true);
                        send(
                            &state,
                            Command::UiReady {
                                pid: std::process::id(),
                            },
                        );
                        let slot = slot.clone();
                        glib::idle_add_local_once(move || {
                            if let Some((clock, id)) = slot.borrow_mut().take() {
                                clock.disconnect(id);
                            }
                        });
                    }
                });
                *painting.borrow_mut() = Some((clock, id));
            }
        });
        refresh_dock(&state);
        send(&state, Command::Config);
        window.present();
    });
    app.run();
}

fn set_feedback(label: &gtk::Label, text: &str) {
    label.set_text(text);
    label.set_visible(!text.is_empty());
}

fn send(s: &Rc<RefCell<Ui>>, command: Command) -> bool {
    let sent = s.borrow().tx.try_send(command).is_ok();
    if !sent {
        set_feedback(&s.borrow().feedback, "操作队列已满，请稍后重试");
    }
    sent
}

/// Queues a configuration edit; edits apply to the newest config, one save at a time.
fn mutate(state: &Rc<RefCell<Ui>>, edit: impl Fn(&mut Value) + 'static) {
    let idle = {
        let mut ui = state.borrow_mut();
        ui.edits.push(Box::new(edit));
        !ui.saving && !ui.config.is_null()
    };
    if idle {
        flush(state);
    }
}
fn flush(state: &Rc<RefCell<Ui>>) {
    let config = {
        let mut ui = state.borrow_mut();
        if ui.edits.is_empty() {
            return;
        }
        let edits: Vec<Edit> = std::mem::take(&mut ui.edits);
        let mut config = ui.config.clone();
        for edit in &edits {
            edit(&mut config);
        }
        ui.saving = true;
        config
    };
    if !send(state, Command::SaveConfig(config)) {
        state.borrow_mut().saving = false;
    }
}
fn go(state: &Rc<RefCell<Ui>>, page: &str) {
    state.borrow_mut().page = page.into();
    render(state);
}

/// 仅在页面身份变化时重建右侧工作区。左侧主控柱常驻并按自身签名增量更新。
fn render(state: &Rc<RefCell<Ui>>) {
    let (body, page) = {
        let ui = state.borrow();
        (ui.body.clone(), ui.page.clone())
    };
    let offset = {
        let ui = state.borrow();
        if ui.rendered_page == page {
            ui.scroll
                .as_ref()
                .map(|s| s.vadjustment().value())
                .unwrap_or(0.0)
        } else {
            0.0
        }
    };
    clear(&body);
    {
        let mut ui = state.borrow_mut();
        for (key, item) in &ui.navigation {
            item.set_active(key == &page);
        }
        ui.countdowns.clear();
        ui.home_signature.clear();
        ui.scroll = None;
        ui.rendered_page = page.clone();
    }
    refresh_dock(state);
    match page.as_str() {
        "运行状态" => {
            let (scroll, content) = scrolled(&body);
            let home = named(&content, "网络连接状态", 20);
            let mut ui = state.borrow_mut();
            ui.home = home;
            ui.scroll = Some(scroll);
            drop(ui);
            refresh_home(state);
        }
        "配置设置" => {
            let heading = page_title(&body, "配置设置");
            heading.set_spacing(12);
            text(&heading, "修改后立即保存并生效", &["page-subtitle"])
                .set_valign(gtk::Align::Center);
            let (scroll, content) = scrolled(&body);
            settings_page(state, &content);
            restore_scroll(&scroll, offset);
            state.borrow_mut().scroll = Some(scroll);
        }
        "日志" => logs_page(state, &body),
        _ => {
            let (scroll, content) = scrolled(&body);
            about_page(state, &content);
            state.borrow_mut().scroll = Some(scroll);
        }
    }
}

fn apply_state(state: &Rc<RefCell<Ui>>, v: Value) {
    if v["phase"] == "exiting" {
        state.borrow().window.close();
        return;
    }
    let (stale, query, reload_config) = {
        let mut s = state.borrow_mut();
        let prev_seq = s.network["sequence"].as_u64().unwrap_or(0);
        let next_seq = v["sequence"].as_u64().unwrap_or(0);
        if prev_seq > 0 && next_seq > 0 && next_seq < prev_seq {
            (true, None, false)
        } else {
            let refresh = s.page == "日志"
                && s.query.cursor.is_none()
                && v["logRevision"] != s.network["logRevision"];
            let reload_config = !s.saving
                && !s.config.is_null()
                && v["revision"].is_u64()
                && v["revision"] != s.config["revision"];
            if s.feedback.text().contains("后台连接") {
                set_feedback(&s.feedback, "");
            }
            s.network = v;
            (false, refresh.then(|| s.query.clone()), reload_config)
        }
    };
    if stale {
        return;
    }
    refresh_dock(state);
    refresh_home(state);
    if reload_config {
        send(state, Command::Config);
    }
    if let Some(query) = query {
        send(state, Command::Logs(query));
    }
}

/// Only the failed command's pending flag is reset; a lost subscription changes no flag.
fn on_error(state: &Rc<RefCell<Ui>>, command: Option<Command>, error: &str) {
    let (saving, scanning, checking) = {
        let mut ui = state.borrow_mut();
        set_feedback(&ui.feedback, error);
        let flags = (
            ui.saving && matches!(command, Some(Command::SaveConfig(_))),
            ui.scanning && matches!(command, Some(Command::Scan)),
            ui.update["checking"] == true && matches!(command, Some(Command::UpdateCheck)),
        );
        if flags.0 {
            ui.saving = false;
        }
        if flags.1 {
            ui.scanning = false;
        }
        if flags.2 {
            ui.update["checking"] = json!(false);
            ui.update["error"] = json!(error);
        }
        flags
    };
    if saving {
        send(state, Command::Config);
    }
    if scanning && let Some(b) = state.borrow().scan_button.as_ref() {
        b.set_label("扫描附近 WiFi");
        b.set_sensitive(true);
    }
    if checking && state.borrow().page == "关于" {
        update_view(state);
    }
}

fn on_reply(state: &Rc<RefCell<Ui>>, command: Command, value: Value) {
    match command {
        Command::UiReady { .. } => {}
        Command::Snapshot => apply_state(state, value),
        Command::Config | Command::SaveConfig(_) => {
            let page = {
                let mut ui = state.borrow_mut();
                ui.config = value;
                if matches!(command, Command::SaveConfig(_)) {
                    ui.saving = false;
                    set_feedback(&ui.feedback, "配置已保存并生效");
                }
                ui.page.clone()
            };
            flush(state);
            refresh_dock(state);
            if page == "运行状态" && state.borrow().rendered_page == page {
                refresh_home(state);
            } else if page != "日志" {
                render(state);
            }
        }
        Command::Scan => {
            {
                let mut ui = state.borrow_mut();
                ui.scan = value;
                ui.scanning = false;
            }
            if state.borrow().page == "配置设置" {
                render(state);
            }
        }
        Command::Logs(ref query) => {
            let total = {
                let mut s = state.borrow_mut();
                let generation = value["generation"].as_u64().unwrap_or(0);
                if s.page != "日志" || s.query != *query || generation < s.log_generation {
                    return;
                }
                s.log_generation = generation;
                s.log_entries = value["entries"].as_array().cloned().unwrap_or_default();
                s.next = if value["hasMore"] == true {
                    value["nextCursor"].as_str().map(str::to_owned)
                } else {
                    None
                };
                let rows: Vec<String> = s.log_entries.iter().map(|e| e["id"].to_string()).collect();
                (
                    s.log_model.clone(),
                    rows,
                    value["total"].as_u64().unwrap_or(0),
                )
            };
            let (model, rows, total) = total;
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            model.splice(0, model.n_items(), &rows);
            log_status(state, Some(total));
        }
        Command::ClearLogs => {
            let model = {
                let mut s = state.borrow_mut();
                s.log_generation = value.as_u64().unwrap_or(s.log_generation + 1);
                s.log_entries.clear();
                s.log_model.clone()
            };
            model.splice(0, model.n_items(), &[]);
            reload_logs(state);
        }
        Command::ExportLogs { .. } => {
            set_feedback(
                &state.borrow().feedback,
                &format!("日志已导出：{}", value["path"].as_str().unwrap_or("")),
            );
            if let Some(parent) = value["path"]
                .as_str()
                .and_then(|p| std::path::Path::new(p).parent())
            {
                let uri = gio::File::for_path(parent).uri();
                let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
            }
        }
        Command::UpdateCheck => {
            let latest = value.is_null();
            state.borrow_mut().update =
                json!({"release": value, "latest": latest, "checking": false});
        }
        Command::UpdateDownload | Command::UpdateStatus => {
            let mut ui = state.borrow_mut();
            if let Some(fields) = value.as_object() {
                for (key, field) in fields {
                    ui.update[key] = field.clone();
                }
            }
        }
        Command::UpdateCancel => {
            state.borrow_mut().update["state"] = json!("idle");
            set_feedback(&state.borrow().feedback, "已取消下载");
        }
        Command::UpdateInstall => set_feedback(&state.borrow().feedback, "正在安装更新…"),
        _ => set_feedback(
            &state.borrow().feedback,
            &if value == true {
                "操作已提交".into()
            } else {
                value.to_string()
            },
        ),
    }
    if matches!(
        command,
        Command::UpdateCheck
            | Command::UpdateDownload
            | Command::UpdateStatus
            | Command::UpdateCancel
    ) && state.borrow().page == "关于"
    {
        update_view(state);
    }
}

/// 将 `netmate.css` 中的颜色 token 展开为具体色值，兼容 GTK 4.10+。
fn render_stylesheet(dark: bool) -> String {
    const TOKENS: [(&str, &str, &str); 23] = [
        ("var(--ground)", "#fbf5eb", "#1b2a3b"),
        ("var(--dock)", "#f1e5d5", "#172435"),
        ("var(--dock-card)", "#fffaf1", "#243448"),
        ("var(--dock-border)", "#cbb7a2", "#566579"),
        ("var(--field)", "#f7ecdc", "#223246"),
        ("var(--line)", "#cdb9a4", "#4a5b70"),
        ("var(--ink)", "#2b2926", "#f5ede0"),
        ("var(--text)", "#2b2926", "#f5ede0"),
        ("var(--text-2)", "#655d54", "#c3c9d1"),
        ("var(--faint)", "#958a7e", "#92a3b4"),
        ("var(--primary)", "#e88836", "#e69142"),
        ("var(--on-primary)", "#fffaf1", "#172435"),
        ("var(--ok)", "#557f45", "#a9d56f"),
        (
            "var(--ok-soft)",
            "rgba(85, 127, 69, 0.14)",
            "rgba(169, 213, 111, 0.16)",
        ),
        ("var(--warn)", "#c8752b", "#e9a64e"),
        (
            "var(--warn-soft)",
            "rgba(200, 117, 43, 0.14)",
            "rgba(233, 166, 78, 0.16)",
        ),
        ("var(--bad)", "#b74d3d", "#ea8c7d"),
        (
            "var(--bad-soft)",
            "rgba(183, 77, 61, 0.11)",
            "rgba(234, 140, 125, 0.15)",
        ),
        ("var(--breaker-on)", "#6d8b9d", "#344b60"),
        ("var(--breaker-off)", "#d7e3e7", "#344557"),
        (
            "var(--focus-ring)",
            "rgba(17, 19, 23, 0.14)",
            "rgba(240, 242, 245, 0.18)",
        ),
        (
            "var(--card-shadow)",
            "rgba(15, 18, 25, 0.05)",
            "rgba(0, 0, 0, 0.28)",
        ),
        (
            "var(--popover-shadow)",
            "rgba(15, 18, 25, 0.16)",
            "rgba(0, 0, 0, 0.50)",
        ),
    ];
    let mut css = include_str!("../netmate.css").to_string();
    for (token, light_value, dark_value) in TOKENS {
        css = css.replace(token, if dark { dark_value } else { light_value });
    }
    css
}

#[cfg(test)]
mod tests {
    use super::render_stylesheet;

    #[test]
    fn stylesheet_resolves_all_tokens_for_gtk4_compat() {
        for (dark, expected_ground) in [(false, "#fbf5eb"), (true, "#1b2a3b")] {
            let css = render_stylesheet(dark);
            assert!(
                !css.contains("var(--"),
                "rendered CSS (dark={dark}) still contains unresolved var(--)"
            );
            assert!(css.contains(&format!("background-color: {expected_ground};")));
        }
    }
}
