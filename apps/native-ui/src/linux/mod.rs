//! NetMate 页面的 GTK4 实现。
//!
//! 本文件是其他原生客户端的行为基准：
//! - 侧栏包含品牌卡、页面导航和主题开关；
//! - 首页展示账号卡、恢复进度和实时指标条；
//! - 设置页编辑 JSON 草稿，再通过后台保存；
//! - 日志页使用游标分页和虚拟化列表模型。
//!
//! 只有渲染页面变化时才重建控件树；倒计时、信号值等高频变化标签会被保留并
//! 原地更新，避免每个心跳都重建整棵树造成闪烁和输入焦点丢失。

use crate::client::{self, Event};
use gtk::{gio, glib, prelude::*};
use netmate_ipc::{
    dto::{LogQuery, Network, WifiRule},
    protocol::Command,
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};
type Edit = Box<dyn Fn(&mut Value)>;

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
    body: gtk::Box,
    home: gtk::Box,
    home_signature: String,
    /// Countdown labels on the home page; `true` reads the heartbeat deadline, `false` the retry deadline.
    countdowns: Vec<(gtk::Label, bool)>,
    ticking: bool,
    scan: Value,
    scanning: bool,
    scan_button: Option<gtk::Button>,
    /// Unsaved add-form input survives re-renders after each configuration save.
    drafts: HashMap<String, String>,
    /// Draft key prefixes to clear once the pending save succeeds.
    clear_on_save: Vec<String>,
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
///
/// GTK 的 activate 信号也用于重新呈现已有窗口，因此用户重复启动界面时
/// 不会创建第二个窗口。
pub fn run() {
    let app = gtk::Application::builder()
        .application_id("com.netmate.native.ui")
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("NetMate")
            .default_width(1100)
            .default_height(820)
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
        let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar.add_css_class("rail");
        sidebar.set_width_request(200);
        // Brand: a small card with its chip, the same object as the home page's account card.
        let brand = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        brand.add_css_class("brand");
        let brand_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        brand_card.add_css_class("brand-card");
        brand_card.set_size_request(30, 21);
        brand_card.set_valign(gtk::Align::Center);
        let brand_chip = gtk::Box::new(gtk::Orientation::Vertical, 0);
        brand_chip.add_css_class("brand-chip");
        brand_chip.set_size_request(9, 7);
        brand_chip.set_halign(gtk::Align::Start);
        brand_chip.set_valign(gtk::Align::Start);
        brand_card.append(&brand_chip);
        brand.append(&brand_card);
        let brand_text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        brand_text.set_valign(gtk::Align::Center);
        text(&brand_text, "NetMate", &["brand-name"]);
        text(&brand_text, "天津科技大学校园网", &["brand-sub"]);
        brand.append(&brand_text);
        sidebar.append(&brand);
        let navs = gtk::Box::new(gtk::Orientation::Vertical, 4);
        navs.add_css_class("navs");
        sidebar.append(&navs);
        root.append(&sidebar);
        let main = gtk::Box::new(gtk::Orientation::Vertical, 12);
        main.set_hexpand(true);
        main.set_vexpand(true);
        main.add_css_class("main-content");
        root.append(&main);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
        body.set_vexpand(true);
        main.append(&body);
        let feedback = gtk::Label::new(None);
        feedback.set_xalign(0.0);
        feedback.set_wrap(true);
        feedback.set_selectable(true);
        feedback.add_css_class("secondary");
        main.append(&feedback);
        window.set_child(Some(&root));
        let (tx, rx) = client::start();
        let state = Rc::new(RefCell::new(Ui {
            window: window.clone(),
            body,
            home: gtk::Box::new(gtk::Orientation::Vertical, 0),
            home_signature: String::new(),
            countdowns: vec![],
            ticking: false,
            scan: Value::Null,
            scanning: false,
            scan_button: None,
            drafts: HashMap::new(),
            clear_on_save: vec![],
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
        for (page, title, icon) in [
            ("运行状态", "运行状态", "network-workgroup-symbolic"),
            ("配置设置", "配置设置", "emblem-system-symbolic"),
            ("日志", "运行日志", "text-x-generic-symbolic"),
            ("关于", "关于", "help-about-symbolic"),
        ] {
            let item = gtk::ToggleButton::new();
            item.add_css_class("navigation");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(18);
            row.append(&image);
            row.append(&gtk::Label::new(Some(title)));
            item.set_child(Some(&row));
            item.update_property(&[gtk::accessible::Property::Label(title)]);
            let ui = state.clone();
            item.connect_clicked(move |_| {
                ui.borrow_mut().page = page.into();
                render(&ui);
            });
            navs.append(&item);
            state.borrow_mut().navigation.push((page.into(), item));
        }
        let space = gtk::Box::new(gtk::Orientation::Vertical, 0);
        space.set_vexpand(true);
        sidebar.append(&space);
        let appearance = gtk::ToggleButton::new();
        appearance.add_css_class("theme-switch");
        appearance.set_halign(gtk::Align::Center);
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
        let weak = Rc::downgrade(&state);
        let area = drawing.downgrade();
        let css_provider = provider.clone();
        appearance.connect_toggled(move |toggle| {
            let Some(ui) = weak.upgrade() else { return };
            let dark = toggle.is_active();
            css_provider.load_from_data(&render_stylesheet(dark));
            let ui = ui.borrow();
            if dark {
                ui.window.add_css_class("dark");
            } else {
                ui.window.remove_css_class("dark");
            }
            if let Some(settings) = gtk::Settings::default() {
                settings.set_gtk_application_prefer_dark_theme(dark);
            }
            theme_accessibility(toggle, dark);
            if let Some(area) = area.upgrade() {
                anim.borrow_mut().night = dark;
                animate_toggle(&anim, &area);
            }
            crate::theme::save_later(dark, client::report);
        });
        let foot = gtk::Box::new(gtk::Orientation::Vertical, 8);
        foot.add_css_class("rail-foot");
        foot.append(&appearance);
        let caption = gtk::Label::new(Some("白天 / 黑夜"));
        caption.add_css_class("rail-caption");
        caption.set_halign(gtk::Align::Center);
        foot.append(&caption);
        sidebar.append(&foot);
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
        // Reports the first painted frame with a config once; the handler then goes away.
        let painting = Rc::new(RefCell::new(
            None::<(gtk::gdk::FrameClock, glib::SignalHandlerId)>,
        ));
        window.connect_map(move |window| {
            if ready.get() {
                return;
            }
            // A remapped surface may get a new clock; move the handler onto it.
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
        send(&state, Command::Config);
        window.present();
    });
    app.run();
}

fn send(s: &Rc<RefCell<Ui>>, command: Command) -> bool {
    let sent = s.borrow().tx.try_send(command).is_ok();
    if !sent {
        s.borrow().feedback.set_text("操作队列已满，请稍后重试")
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

/// 仅在页面身份变化时重建当前页。
///
/// 同一页面上的快照更新会原地修补控件；本函数是较慢的结构性路径，
/// 只在导航切换或配置结构变化时调用。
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
    match page.as_str() {
        "运行状态" => {
            page_title(&body, "运行状态");
            let (scroll, content) = scrolled(&body);
            let home = named(&content, "网络连接状态", 22);
            let mut ui = state.borrow_mut();
            ui.home = home;
            ui.scroll = Some(scroll);
            drop(ui);
            refresh_home(state);
        }
        "配置设置" => {
            let heading = page_title(&body, "配置设置");
            heading.set_spacing(14);
            text(&heading, "修改后立即保存并生效", &["page-subtitle"])
                .set_valign(gtk::Align::Center);
            let (scroll, content) = scrolled(&body);
            settings_page(state, &content);
            restore_scroll(&scroll, offset);
            state.borrow_mut().scroll = Some(scroll);
        }
        "日志" => logs_page(state, &body),
        _ => {
            page_title(&body, "关于");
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
                s.feedback.set_text("");
            }
            s.network = v;
            (false, refresh.then(|| s.query.clone()), reload_config)
        }
    };
    if stale {
        return;
    }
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
        ui.feedback.set_text(error);
        let flags = (
            ui.saving && matches!(command, Some(Command::SaveConfig(_))),
            ui.scanning && matches!(command, Some(Command::Scan)),
            ui.update["checking"] == true && matches!(command, Some(Command::UpdateCheck)),
        );
        if flags.0 {
            ui.saving = false;
            ui.clear_on_save.clear();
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
                    let prefixes: Vec<String> = std::mem::take(&mut ui.clear_on_save);
                    ui.drafts
                        .retain(|key, _| !prefixes.iter().any(|p| key.starts_with(p.as_str())));
                    ui.feedback.set_text("配置已保存并生效");
                }
                ui.page.clone()
            };
            flush(state);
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
            // The list binds rows from `log_entries`, so the model changes only after the borrow ends.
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
            state.borrow().feedback.set_text(&format!(
                "日志已导出：{}",
                value["path"].as_str().unwrap_or("")
            ));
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
            state.borrow().feedback.set_text("已取消下载");
        }
        Command::UpdateInstall => state.borrow().feedback.set_text("正在安装更新…"),
        _ => state.borrow().feedback.set_text(&if value == true {
            "操作已提交".into()
        } else {
            value.to_string()
        }),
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

/// 将 `netmate.css` 中的颜色 token 展开为具体色值，避免依赖 GTK 4.16+ 的
/// CSS custom properties，从而兼容 Ubuntu 24.04 LTS、Debian 13、Fedora 等 GTK 4.10+ 环境。
fn render_stylesheet(dark: bool) -> String {
    const TOKENS: [(&str, &str, &str); 26] = [
        ("var(--ground)", "#ecebe6", "#14181c"),
        ("var(--field)", "#f6f5f1", "#1b2026"),
        ("var(--line)", "#d6d4cd", "#2a3138"),
        ("var(--ink)", "#1d2329", "#e8e6df"),
        ("var(--text)", "#1d2329", "#e8e6df"),
        ("var(--text-2)", "#5c636a", "#9aa1a7"),
        ("var(--faint)", "#b5b2aa", "#3a434c"),
        ("var(--gold)", "#c9a24a", "#d9b85e"),
        ("var(--gold-text)", "#87661c", "#d9b85e"),
        (
            "var(--gold-soft)",
            "rgba(201, 162, 74, 0.18)",
            "rgba(217, 184, 94, 0.16)",
        ),
        ("var(--ok)", "#2f7d5b", "#5cc795"),
        ("var(--warn)", "#9a5f0c", "#e8a94e"),
        ("var(--bad)", "#b8372b", "#f07b6e"),
        ("var(--rail)", "#1d2329", "#0d1013"),
        ("var(--rail-2)", "#2b333b", "#1d2329"),
        ("var(--rail-text)", "#e8e6df", "#e8e6df"),
        ("var(--rail-text-2)", "#9aa1a7", "#9aa1a7"),
        ("var(--face-a)", "#26313b", "#323d47"),
        ("var(--face-b)", "#1a2128", "#232a32"),
        ("var(--face-text)", "#f1efe8", "#f1efe8"),
        ("var(--face-text-2)", "#a9afb5", "#a9afb5"),
        ("var(--deck-1)", "#cfcdc6", "#262c33"),
        ("var(--deck-2)", "#dddbd5", "#1f252b"),
        ("var(--primary)", "#1d2329", "#d9b85e"),
        ("var(--on-primary)", "#ffffff", "#1a1606"),
        (
            "var(--popover-shadow)",
            "rgba(29, 35, 41, 0.18)",
            "rgba(0, 0, 0, 0.5)",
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
        for (dark, expected_ground) in [(false, "#ecebe6"), (true, "#14181c")] {
            let css = render_stylesheet(dark);
            assert!(
                !css.contains("var(--"),
                "rendered CSS (dark={dark}) still contains unresolved var(--)"
            );
            assert!(css.contains(&format!("background-color: {expected_ground};")));
        }
    }
}
