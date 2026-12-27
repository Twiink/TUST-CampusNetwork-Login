//! 首页与常驻主控柱视图：实体连接大拨块、状态倒计时、实时指标条、WiFi 详情与快速切换。

use super::*;

pub(super) fn now_ms() -> u64 {
    netmate_ipc::now()
}
pub(super) fn remaining(deadline: &Value) -> Option<u64> {
    let deadline = deadline.as_u64()?;
    Some(deadline.saturating_sub(now_ms()).div_ceil(1000))
}
pub(super) fn start_ticking(state: &Rc<RefCell<Ui>>) {
    if state.borrow().countdowns.is_empty() && state.borrow().dock_countdowns.is_empty() {
        return;
    }
    tick(&state.borrow());
    if state.borrow().ticking {
        return;
    }
    state.borrow_mut().ticking = true;
    let weak = Rc::downgrade(state);
    glib::timeout_add_seconds_local(1, move || {
        let Some(state) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if state.borrow().countdowns.is_empty() && state.borrow().dock_countdowns.is_empty() {
            state.borrow_mut().ticking = false;
            return glib::ControlFlow::Break;
        }
        tick(&state.borrow());
        glib::ControlFlow::Continue
    });
}
pub(super) fn tick(ui: &Ui) {
    let interval = ui.config["settings"]["heartbeatIntervalSeconds"]
        .as_u64()
        .unwrap_or(30)
        .max(1);
    for (label, bar, heartbeat) in &ui.dock_countdowns {
        if *heartbeat {
            match remaining(&ui.network["nextHeartbeatAt"]).filter(|s| *s > 0) {
                Some(s) => {
                    label.set_text(&format!("{s}s 后检测"));
                    if let Some(bar) = bar {
                        let frac = 1.0 - (s.min(interval) as f64 / interval as f64);
                        bar.set_fraction(frac.clamp(0.05, 1.0));
                    }
                }
                None => {
                    label.set_text("检测中…");
                    if let Some(bar) = bar {
                        bar.set_fraction(1.0);
                    }
                }
            }
        } else {
            match remaining(&ui.network["nextRetryAt"]) {
                Some(s) => {
                    label.set_text(&format!("剩余 {s} 秒后重试"));
                    if let Some(bar) = bar {
                        bar.set_fraction(0.25);
                    }
                }
                None => {
                    label.set_text("等待重试");
                    if let Some(bar) = bar {
                        bar.set_fraction(0.0);
                    }
                }
            }
        }
    }
    for (label, heartbeat) in &ui.countdowns {
        if *heartbeat {
            match remaining(&ui.network["nextHeartbeatAt"]).filter(|s| *s > 0) {
                Some(s) => {
                    label.set_text(&format!("{s}s 后检测"));
                    label.set_visible(true);
                }
                None => label.set_visible(false),
            }
        } else {
            match remaining(&ui.network["nextRetryAt"]) {
                Some(s) => {
                    label.set_text(&format!("剩余 {s} 秒后重试"));
                    label.set_visible(true);
                }
                None => label.set_visible(false),
            }
        }
    }
}

/// Only the fields rendered into the dock and home workspace; countdown deadlines are ticked live.
pub(super) fn state_signature(ui: &Ui) -> String {
    let mut s = ui.network.clone();
    if let Some(map) = s.as_object_mut() {
        for key in ["sequence", "logRevision", "notification", "revision"] {
            map.remove(key);
        }
        for key in ["nextHeartbeatAt", "nextRetryAt"] {
            let present = !map.get(key).is_none_or(Value::is_null);
            map.insert(key.into(), present.into());
        }
    }
    json!([s, ui.config["revision"], ui.config.is_null()]).to_string()
}

fn band_label(freq: Option<i32>) -> &'static str {
    match freq.unwrap_or(0) {
        5925.. => "6GHz",
        4900..=5924 => "5GHz",
        2400..=2500 => "2.4GHz",
        _ => "--",
    }
}

/// 刷新左侧常驻主控柱：状态 LED、实体连接大拨块、账号与心跳卡片。
pub(super) fn refresh_dock(state: &Rc<RefCell<Ui>>) {
    let signature = state_signature(&state.borrow());
    if state.borrow().dock_signature == signature {
        return;
    }
    let (dock_led, dock_body, snapshot, config) = {
        let mut ui = state.borrow_mut();
        ui.dock_signature = signature;
        ui.dock_countdowns.clear();
        (
            ui.dock_led.clone(),
            ui.dock_body.clone(),
            ui.network.clone(),
            ui.config.clone(),
        )
    };
    clear(&dock_body);

    if snapshot.is_null() || config.is_null() {
        dock_led.set_css_classes(&["dock-led"]);
        let slab = column(&dock_body, 12, &["breaker"]);
        text(&slab, "检测中…", &["breaker-ssid"]);
        text(&slab, "正在连接后台服务并读取网络快照", &["breaker-state"]);
        return;
    }

    let n = network(&snapshot);
    let wifi = n.ssid.is_some();
    let heartbeat_on = config["settings"]["enableHeartbeat"] == true;
    let paused = config["settings"]["autoAuthPaused"] == true;
    let online = snapshot["internetReachable"] == true;
    let authenticated = snapshot["authenticated"] == true;
    let phase = snapshot["phase"].as_str().unwrap_or("");
    let rule = if wifi {
        current_rule(&config, &n)
    } else {
        None
    };
    let ssid = n.ssid.clone().unwrap_or_default();
    let accounts = if wifi {
        login_accounts(&config, &n, rule.as_ref())
    } else {
        vec![]
    };
    let requires_auth = rule
        .as_ref()
        .map(|w| w.requires_auth)
        .unwrap_or(snapshot["requiresAuth"] == true);

    let recovering = match phase {
        "connecting" => Some(("正在连接…", false)),
        "authenticating" => Some(("正在认证…", false)),
        "verifying" => Some(("确认联网中…", false)),
        "cooldown" => Some(("等待下一轮重连", true)),
        "failed" => Some(("连接失败", true)),
        "cancelled" => Some(("已取消恢复", true)),
        _ => None,
    };

    enum SwitchAction {
        Login,
        Logout,
        Retry,
        StopRecovery,
        OpenSettings,
        None,
    }

    let (tone, ssid_display, state_text, switch_on, switch_busy, thumb_text, ghost_text, action) =
        if let Some((rec_status, failed)) = recovering {
            let target = snapshot["targetId"].as_str().and_then(|id| {
                config["wifiRules"]
                    .as_array()?
                    .iter()
                    .find(|w| w["id"] == id)
                    .and_then(|w| w["ssid"].as_str().map(str::to_owned))
            });
            let display = target
                .or_else(|| (!ssid.is_empty()).then(|| ssid.clone()))
                .unwrap_or_else(|| "自动重连".into());
            if failed {
                (
                    "bad",
                    display,
                    rec_status.to_string(),
                    false,
                    false,
                    "重试",
                    "立即重试",
                    SwitchAction::Retry,
                )
            } else {
                (
                    "warn",
                    display,
                    rec_status.to_string(),
                    false,
                    true,
                    "恢复中",
                    "停止恢复",
                    SwitchAction::StopRecovery,
                )
            }
        } else if !wifi {
            (
                "bad",
                "未连接 WiFi".into(),
                "请先连入校园网或切换规则".into(),
                false,
                false,
                "离线",
                "前往配置",
                SwitchAction::OpenSettings,
            )
        } else if rule.is_none() && !requires_auth {
            let same_name = rules(&config).iter().any(|w| w.ssid == ssid);
            (
                "idle",
                ssid.clone(),
                if same_name {
                    "同名规则未匹配"
                } else {
                    "当前 WiFi 未配置"
                }
                .into(),
                false,
                false,
                "未配置",
                "添加规则",
                SwitchAction::OpenSettings,
            )
        } else if !requires_auth {
            (
                if online { "ok" } else { "warn" },
                ssid.clone(),
                if online {
                    "直连网络 · 外网可达"
                } else {
                    "直连网络 · 外网暂不可达"
                }
                .into(),
                online,
                false,
                if online {
                    "直连在线"
                } else {
                    "外网受限"
                },
                "无需认证",
                SwitchAction::None,
            )
        } else if accounts.is_empty() {
            (
                "warn",
                ssid.clone(),
                "需要认证 · 尚未关联账号".into(),
                false,
                false,
                "无账号",
                "添加账号",
                SwitchAction::OpenSettings,
            )
        } else if authenticated {
            (
                if online { "ok" } else { "warn" },
                ssid.clone(),
                if online {
                    "已认证 · 外网可达"
                } else {
                    "已认证 · 正在探测外网"
                }
                .into(),
                true,
                false,
                if online { "在线" } else { "已认证" },
                "点击断开",
                SwitchAction::Logout,
            )
        } else {
            (
                "bad",
                ssid.clone(),
                if paused {
                    "已注销 · 自动认证已暂停"
                } else {
                    "等待校园网门户认证"
                }
                .into(),
                false,
                false,
                "未认证",
                "点击认证",
                SwitchAction::Login,
            )
        };

    dock_led.set_css_classes(&["dock-led", tone]);

    let status_row = row(&dock_body, 8);
    status_row.add_css_class("dock-status");
    let status_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    status_dot.set_size_request(8, 8);
    status_dot.set_valign(gtk::Align::Center);
    status_dot.add_css_class("dock-status-dot");
    status_dot.add_css_class(tone);
    status_row.append(&status_dot);
    let status_label = text(&status_row, &state_text, &["dock-status-label", tone]);
    status_label.set_wrap(false);
    status_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    // 1. Master Breaker Slab
    let slab = column(&dock_body, 14, &["breaker"]);
    let top = row(&slab, 10);
    let titles = column(&top, 3, &[]);
    titles.set_hexpand(true);
    let ssid_lbl = text(&titles, &ssid_display, &["breaker-ssid"]);
    ssid_lbl.set_wrap(false);
    ssid_lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);

    // 4-bar miniature signal indicator
    let bars_box = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    bars_box.set_valign(gtk::Align::Start);
    bars_box.set_margin_top(4);
    let lit = if !wifi {
        0
    } else {
        match n.rssi {
            Some(r) => {
                let pct = ((r + 100) * 100 / 60).clamp(0, 100);
                if pct >= 75 {
                    4
                } else if pct >= 50 {
                    3
                } else if pct >= 25 {
                    2
                } else {
                    1
                }
            }
            None => 0,
        }
    };
    for (idx, h) in [6, 10, 14, 18].into_iter().enumerate() {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        b.set_valign(gtk::Align::End);
        b.set_size_request(4, h);
        b.set_css_classes(if idx < lit {
            &["sig-bar", "on"]
        } else {
            &["sig-bar"]
        });
        bars_box.append(&b);
    }
    top.append(&bars_box);

    // Physical Horizontal Slide-Breaker Switch
    let breaker_btn = gtk::Button::new();
    breaker_btn.add_css_class("master-switch");
    if switch_on {
        breaker_btn.add_css_class("is-on");
    } else if switch_busy {
        breaker_btn.add_css_class("is-busy");
    }
    let switch_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switch_row.set_hexpand(true);
    let thumb = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    thumb.add_css_class("ms-thumb");
    thumb.set_halign(gtk::Align::Center);
    thumb.set_valign(gtk::Align::Center);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.set_size_request(7, 7);
    dot.set_valign(gtk::Align::Center);
    dot.set_css_classes(&["ms-dot", tone]);
    thumb.append(&dot);
    let tl = gtk::Label::new(Some(thumb_text));
    tl.add_css_class("ms-thumb-label");
    thumb.append(&tl);

    let ghost = gtk::Label::new(Some(ghost_text));
    ghost.add_css_class("ms-ghost");
    ghost.set_hexpand(true);
    ghost.set_valign(gtk::Align::Center);

    if switch_on {
        ghost.set_xalign(0.35);
        switch_row.append(&ghost);
        switch_row.append(&thumb);
    } else {
        ghost.set_xalign(0.65);
        switch_row.append(&thumb);
        switch_row.append(&ghost);
    }
    breaker_btn.set_child(Some(&switch_row));
    let accessible_name = match action {
        SwitchAction::Login => "立即连接",
        SwitchAction::Logout => "断开连接",
        SwitchAction::Retry => "立即重试",
        SwitchAction::StopRecovery => "停止恢复",
        SwitchAction::OpenSettings => "前往配置设置",
        SwitchAction::None => "无需认证",
    };
    breaker_btn.update_property(&[gtk::accessible::Property::Label(accessible_name)]);
    breaker_btn.set_cursor_from_name(Some("pointer"));
    match action {
        SwitchAction::Login => {
            let s = state.clone();
            breaker_btn.connect_clicked(move |_| {
                send(&s, Command::Login);
            });
        }
        SwitchAction::Logout => {
            let s = state.clone();
            breaker_btn.connect_clicked(move |_| {
                send(&s, Command::Logout);
            });
        }
        SwitchAction::Retry => {
            let s = state.clone();
            breaker_btn.connect_clicked(move |_| {
                send(&s, Command::Retry);
            });
        }
        SwitchAction::StopRecovery => {
            let s = state.clone();
            breaker_btn.connect_clicked(move |_| {
                send(&s, Command::StopRecovery);
            });
        }
        SwitchAction::OpenSettings => {
            let s = state.clone();
            breaker_btn.connect_clicked(move |_| {
                go(&s, "配置设置");
            });
        }
        SwitchAction::None => {
            breaker_btn.set_sensitive(false);
        }
    }
    slab.append(&breaker_btn);

    // Recovery attempt progress bar when recovering
    let attempt = snapshot["attempt"].as_u64().unwrap_or(0);
    let max_attempts = snapshot["maxAttempts"].as_u64().unwrap_or(0);
    if recovering.is_some() && max_attempts > 0 {
        let stripe = gtk::ProgressBar::new();
        stripe.add_css_class("stripe");
        stripe.set_fraction((attempt as f64 / max_attempts as f64).clamp(0.0, 1.0));
        stripe.update_property(&[gtk::accessible::Property::Label("尝试进度")]);
        slab.append(&stripe);
    }

    // Footer inside breaker: IPv4 | Band & Speed
    let foot = row(&slab, 8);
    foot.add_css_class("breaker-foot");
    let ip_txt = n.ipv4.as_deref().unwrap_or("无 IPv4");
    let ip_lbl = text(&foot, ip_txt, &["mono", "small"]);
    ip_lbl.set_wrap(false);
    ip_lbl.set_selectable(true);
    spacer(&foot);
    let link_meta = match n.link_speed.filter(|s| *s > 0) {
        Some(sp) => format!("{} · {sp}M", band_label(n.frequency)),
        None => band_label(n.frequency).to_string(),
    };
    let meta_lbl = text(&foot, &link_meta, &["mono", "small"]);
    meta_lbl.set_wrap(false);

    // 2. Compact Account & Heartbeat Card inside Dock
    let mini = column(&dock_body, 8, &["dock-mini"]);
    let r1 = row(&mini, 8);
    text(&r1, "认证账号", &["dm-key"]).set_wrap(false);
    spacer(&r1);
    let acct_name = accounts
        .first()
        .and_then(|a| a["username"].as_str())
        .unwrap_or(if !requires_auth && wifi {
            "直连免认证"
        } else {
            "未配置"
        });
    let a_lbl = text(&r1, acct_name, &["dm-val", "mono"]);
    a_lbl.set_wrap(false);
    a_lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let r2 = row(&mini, 8);
    text(&r2, "运营商", &["dm-key"]).set_wrap(false);
    spacer(&r2);
    let isp_txt = accounts
        .first()
        .and_then(|a| a["isp"].as_str())
        .map(isp_label)
        .unwrap_or(if !requires_auth && wifi {
            "普通网络"
        } else {
            "--"
        });
    let i_lbl = text(&r2, isp_txt, &["dm-val"]);
    i_lbl.set_wrap(false);

    // Heartbeat row + progress track
    let hb_box = column(&mini, 5, &["dm-hb-row"]);
    let hb_head = row(&hb_box, 6);
    let interval = config["settings"]["heartbeatIntervalSeconds"]
        .as_u64()
        .unwrap_or(30);
    let hb_title = if recovering.is_some() && snapshot["nextRetryAt"].is_u64() {
        "自动重试倒计时".to_string()
    } else if heartbeat_on {
        format!("{interval} 秒心跳守护")
    } else {
        "心跳检测".to_string()
    };
    text(&hb_head, &hb_title, &["dm-hb-lbl"]).set_wrap(false);
    spacer(&hb_head);
    let hb_val = gtk::Label::new(None);
    hb_val.set_css_classes(&["dm-hb-lbl", "mono"]);
    hb_head.append(&hb_val);

    let hb_bar = gtk::ProgressBar::new();
    hb_bar.add_css_class("hb-bar");
    hb_box.append(&hb_bar);

    if recovering.is_some() && snapshot["nextRetryAt"].is_u64() {
        state
            .borrow_mut()
            .dock_countdowns
            .push((hb_val, Some(hb_bar), false));
    } else if !heartbeat_on {
        hb_val.set_text("已关闭");
        hb_bar.set_fraction(0.0);
    } else if !wifi || paused {
        hb_val.set_text("已暂停");
        hb_bar.set_fraction(0.0);
    } else if snapshot["nextHeartbeatAt"].is_u64() {
        state
            .borrow_mut()
            .dock_countdowns
            .push((hb_val, Some(hb_bar), true));
    } else {
        hb_val.set_text(if online {
            "守护正常"
        } else {
            "等待探测"
        });
        hb_bar.set_fraction(if online { 1.0 } else { 0.0 });
    }

    // 3. Compact Pause Banner directly in Dock when paused
    if paused {
        let pbox = row(&dock_body, 8);
        pbox.add_css_class("dock-pause");
        let ptxt = text(&pbox, "自动认证已暂停", &["dock-pause-text"]);
        ptxt.set_hexpand(true);
        ptxt.set_valign(gtk::Align::Center);
        let s = state.clone();
        let rb = button(&pbox, "恢复", move || {
            mutate(&s, |c| c["settings"]["autoAuthPaused"] = json!(false))
        });
        rb.add_css_class("quiet");
    }

    start_ticking(state);
}

pub(super) fn refresh_home(state: &Rc<RefCell<Ui>>) {
    let signature = {
        let ui = state.borrow();
        if ui.page != "运行状态" {
            return;
        }
        state_signature(&ui)
    };
    if state.borrow().home_signature == signature {
        return;
    }
    let home = {
        let mut ui = state.borrow_mut();
        ui.home_signature = signature;
        ui.countdowns.clear();
        ui.home.clone()
    };
    clear(&home);
    let (snapshot, config) = {
        let ui = state.borrow();
        (ui.network.clone(), ui.config.clone())
    };
    pause_banner(state, &home, &config);
    if snapshot.is_null() || config.is_null() {
        let loading = card(&home, "");
        loading.add_css_class("loading-card");
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(48, 48);
        spinner.start();
        loading.append(&spinner);
        centered(&loading, "正在检测 WiFi 连接...", &["notice-title"]);
        centered(&loading, "请稍候，正在检查网络连接状态", &["secondary"]);
        return;
    }

    let n = network(&snapshot);
    let wifi = n.ssid.is_some();
    let heartbeat_on = config["settings"]["enableHeartbeat"] == true;
    let online = snapshot["internetReachable"] == true;
    let rule = if wifi {
        current_rule(&config, &n)
    } else {
        None
    };
    let ssid = n.ssid.clone().unwrap_or_default();
    let accounts = if wifi {
        login_accounts(&config, &n, rule.as_ref())
    } else {
        vec![]
    };
    let requires_auth = rule
        .as_ref()
        .map(|w| w.requires_auth)
        .unwrap_or(snapshot["requiresAuth"] == true);

    // Contextual guidance notice when action/setup is needed
    if !wifi {
        let notice = column(&home, 4, &["home-notice"]);
        text(&notice, "当前未连接到 WiFi", &["home-notice-title"]);
        text(
            &notice,
            "连接到校园 WiFi 后自动触发认证与心跳守护；也可直接从下方已保存规则中切换连接。",
            &["home-notice-body"],
        );
    } else if rule.is_none() && !requires_auth {
        let same_name = rules(&config).iter().any(|w| w.ssid == ssid);
        let notice = column(&home, 6, &["home-notice"]);
        text(
            &notice,
            if same_name {
                "同名 WiFi 规则未匹配"
            } else {
                "该 WiFi 尚未配置规则"
            },
            &["home-notice-title"],
        );
        text(
            &notice,
            &if same_name {
                "同名 WiFi 身份信息不足或规则不匹配，请在「配置设置」中补充安全类型或 BSSID。"
                    .into()
            } else {
                format!("当前连接的 WiFi \"{ssid}\" 尚未配置，请前往「配置设置」添加规则。")
            },
            &["home-notice-body"],
        );
        let acts = row(&notice, 8);
        let s = state.clone();
        button(&acts, "前往配置设置", move || go(&s, "配置设置"));
    } else if requires_auth && accounts.is_empty() {
        let notice = column(&home, 6, &["home-notice"]);
        text(&notice, "需要关联校园网认证账号", &["home-notice-title"]);
        text(
            &notice,
            "当前 WiFi 需要校园网门户认证，但尚未关联账号。请添加账号后重试。",
            &["home-notice-body"],
        );
        let acts = row(&notice, 8);
        let s = state.clone();
        button(&acts, "添加认证账号", move || go(&s, "配置设置"));
    }

    // Recovery failures panel when a round failed
    recovery_failures(&home, &snapshot);

    // 4-Column Quiet Monochrome Metric Strip
    if wifi {
        metric_strip(state, &home, &snapshot, &config, online);
    }

    // Priority WiFi Switcher (full width, clean hairline rows)
    switcher(state, &home, &snapshot, &config, rule.as_ref());

    // Interface & Portal Details
    if wifi {
        wifi_details(state, &home, &snapshot, &config);
    } else if heartbeat_on {
        heartbeat_paused(&home);
    }

    let dark = state.borrow().window.has_css_class("dark");
    campus_panorama(&home, dark);

    start_ticking(state);
}

/// Hand-inked campus panorama anchored at the bottom of the home page.
/// The PNG is embedded so packaged binaries do not depend on the checkout path.
fn campus_panorama(parent: &gtk::Box, dark: bool) {
    let png = if dark {
        glib::Bytes::from_static(include_bytes!(
            "../../../../assets/branding/netmate-campus-panorama-inkwash-night-wide.png"
        ))
    } else {
        glib::Bytes::from_static(include_bytes!(
            "../../../../assets/branding/netmate-campus-panorama-inkwash-wide.png"
        ))
    };
    let Ok(texture) = gtk::gdk::Texture::from_bytes(&png) else {
        return;
    };
    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_alternative_text(Some("校园湖畔水彩插画"));
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    // Keep the panorama compact at the bottom of the page. The frame supplies
    // a wide crop so the illustration fills its band without creating a tall
    // natural-height gap below the interface details.
    let frame = gtk::AspectFrame::new(0.5, 0.5, 6.2, false);
    frame.set_hexpand(true);
    frame.set_halign(gtk::Align::Fill);
    frame.set_height_request(156);
    frame.set_vexpand(false);
    frame.add_css_class("campus-panorama");
    frame.set_child(Some(&picture));
    parent.append(&frame);
}

pub(super) fn pause_banner(state: &Rc<RefCell<Ui>>, parent: &gtk::Box, config: &Value) {
    if config["settings"]["autoAuthPaused"] != true {
        return;
    }
    let banner = row(parent, 12);
    banner.add_css_class("banner");
    let message = text(&banner, "自动认证已暂停", &["banner-text"]);
    message.set_hexpand(true);
    message.set_valign(gtk::Align::Center);
    let s = state.clone();
    button(&banner, "恢复自动认证", move || {
        mutate(&s, |c| c["settings"]["autoAuthPaused"] = json!(false))
    });
}

/// WifiReconnectFailedCard: per-network reasons once every WiFi has failed.
pub(super) fn recovery_failures(parent: &gtk::Box, snapshot: &Value) {
    let failures = snapshot["failures"].as_array().cloned().unwrap_or_default();
    if failures.is_empty() || !matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        return;
    }
    let (c, _) = panel_card(parent, "本轮失败记录");
    for failure in failures {
        let item = column(&c, 2, &["fail-row"]);
        text(
            &item,
            failure["ssid"].as_str().unwrap_or(""),
            &["fail-name"],
        );
        text(
            &item,
            failure["reason"].as_str().unwrap_or(""),
            &["secondary", "small"],
        );
    }
}

pub(super) fn signal_grade(percent: i32) -> (&'static str, &'static str) {
    match percent {
        75.. => ("优秀", "grade-excellent"),
        50..=74 => ("良好", "grade-good"),
        25..=49 => ("一般", "grade-fair"),
        _ => ("较差", "grade-poor"),
    }
}
pub(super) fn speed_grade(speed: i32) -> (&'static str, &'static str) {
    match speed {
        500.. => ("优秀", "grade-excellent"),
        200..=499 => ("良好", "grade-good"),
        100..=199 => ("一般", "grade-fair"),
        50..=99 => ("较差", "grade-poor"),
        _ => ("很差", "grade-bad"),
    }
}

pub(super) fn strip_cell(strip: &gtk::Box, title: &str) -> (gtk::Box, gtk::Box) {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 2);
    c.add_css_class("strip-cell");
    if strip.first_child().is_some() {
        c.add_css_class("divided");
    }
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    title_row.set_valign(gtk::Align::Center);
    if let Some(icon) = metric_icon(title) {
        title_row.append(&icon);
    }
    let title_label = text(&title_row, title, &["metric-title"]);
    title_label.set_wrap(false);
    title_label.set_hexpand(true);
    c.append(&title_row);
    let value = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    c.append(&value);
    let sub = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    c.append(&sub);
    strip.append(&c);
    (value, sub)
}

fn metric_icon(title: &str) -> Option<gtk::Picture> {
    let bytes: &'static [u8] = match title {
        "信号强度" => {
            include_bytes!("../../../../assets/branding/netmate-metric-wifi-inkwash.png")
        }
        "协商速率" => {
            include_bytes!("../../../../assets/branding/netmate-metric-speed-inkwash.png")
        }
        "无线信道" => {
            include_bytes!("../../../../assets/branding/netmate-metric-radio-inkwash.png")
        }
        "外网状态" => {
            include_bytes!("../../../../assets/branding/netmate-metric-globe-inkwash.png")
        }
        _ => return None,
    };
    let texture = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_static(bytes)).ok()?;
    let icon = gtk::Picture::for_paintable(&texture);
    icon.set_content_fit(gtk::ContentFit::Contain);
    icon.set_can_shrink(true);
    icon.set_size_request(48, 42);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("metric-icon");
    Some(icon)
}

pub(super) fn metric_strip(
    _state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    snapshot: &Value,
    _config: &Value,
    online: bool,
) {
    let n = network(snapshot);
    let sec = column(parent, 8, &[]);
    let head = row(&sec, 8);
    let m_title = text(&head, "实时无线指标", &["panel-title"]);
    m_title.set_wrap(false);
    spacer(&head);
    let m_sub = text(&head, "204 并发探测", &["secondary", "small", "mono"]);
    m_sub.set_wrap(false);

    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    strip.set_homogeneous(true);
    strip.add_css_class("metrics");
    sec.append(&strip);

    // 1. Signal
    let (val, sub) = strip_cell(&strip, "信号强度");
    match n.rssi {
        Some(rssi) => {
            let percent = ((rssi + 100) * 100 / 60).clamp(0, 100);
            let (grade, class) = signal_grade(percent);
            text(&val, &format!("{percent}%"), &["metric-value", "mono"]);
            text(
                &sub,
                &format!("{rssi} dBm · {grade}"),
                &["metric-grade", class],
            );
        }
        None => {
            text(&val, "未知", &["metric-value"]);
            text(&sub, "--", &["metric-grade"]);
        }
    }

    // 2. Link speed
    let (val, sub) = strip_cell(&strip, "协商速率");
    match n.link_speed.filter(|s| *s > 0) {
        Some(speed) => {
            let (grade, class) = speed_grade(speed);
            text(&val, &format!("{speed}"), &["metric-value", "mono"]);
            text(&sub, &format!("Mbps · {grade}"), &["metric-grade", class]);
        }
        None => {
            text(&val, "未知", &["metric-value"]);
            text(&sub, "--", &["metric-grade"]);
        }
    }

    // 3. Band & Channel
    let (val, sub) = strip_cell(&strip, "无线信道");
    let ch = n
        .channel
        .map(|c| format!("CH {c}"))
        .unwrap_or_else(|| "--".into());
    text(&val, &ch, &["metric-value", "mono"]);
    text(
        &sub,
        &format!("{} 频段", band_label(n.frequency)),
        &["metric-grade"],
    );

    // 4. Internet Reachability
    let (val, sub) = strip_cell(&strip, "外网状态");
    text(
        &val,
        if online { "通畅" } else { "不可达" },
        &[
            "metric-value",
            if online {
                "grade-excellent"
            } else {
                "grade-bad"
            },
        ],
    );
    text(
        &sub,
        if snapshot["authenticated"] == true {
            "门户有效"
        } else if snapshot["requiresAuth"] == true {
            "待认证"
        } else {
            "直连模式"
        },
        &["metric-grade"],
    );
}

pub(super) fn panel_card(parent: &gtk::Box, title: &str) -> (gtk::Box, gtk::Box) {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.add_css_class("sec");
    let head = row(&c, 10);
    head.add_css_class("panel-head");
    let t = text(&head, title, &["panel-title"]);
    t.set_wrap(false);
    spacer(&head);
    parent.append(&c);
    (c, head)
}

pub(super) fn wifi_details(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    snapshot: &Value,
    config: &Value,
) {
    let n = network(snapshot);
    let (c, head) = panel_card(parent, "接口详情");
    let s = state.clone();
    let refresh = icon_button(
        &head,
        "view-refresh-symbolic",
        "刷新 WiFi 信息",
        move || {
            send(&s, Command::Snapshot);
        },
    );
    refresh.add_css_class("icon-btn");
    refresh.add_css_class("quiet");
    let unknown = |v: &Option<String>| v.clone().unwrap_or_else(|| "未知".into());
    let channel = n
        .channel
        .map(|c| c.to_string())
        .unwrap_or_else(|| "未知".into());
    let grid = gtk::Grid::new();
    grid.add_css_class("kv-grid");
    grid.set_hexpand(true);
    grid.set_column_homogeneous(true);
    grid.set_column_spacing(28);
    for (idx, (key, value, mono)) in [
        ("WiFi 名称", unknown(&n.ssid), false),
        ("IPv4 地址", unknown(&n.ipv4), true),
        ("IPv6 地址", unknown(&n.ipv6), true),
        ("BSSID", unknown(&n.bssid), true),
        ("WiFi 信道", channel, true),
        ("安全类型", unknown(&n.security), false),
    ]
    .into_iter()
    .enumerate()
    {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        line.add_css_class("kv");
        let k = text(&line, key, &["kv-key"]);
        k.set_wrap(false);
        k.set_valign(gtk::Align::Center);
        let v = text(&line, &value, &["kv-value"]);
        v.set_xalign(1.0);
        v.set_hexpand(true);
        v.set_valign(gtk::Align::Center);
        v.set_wrap_mode(gtk::pango::WrapMode::Char);
        v.set_justify(gtk::Justification::Right);
        v.set_selectable(true);
        v.set_can_focus(false);
        if mono {
            v.add_css_class("mono");
        }
        grid.attach(&line, (idx / 3) as i32, (idx % 3) as i32, 1, 1);
    }
    c.append(&grid);
    if config["settings"]["enableHeartbeat"] != true {
        return;
    }
    let mut notes = vec![];
    if let Some(message) = snapshot["message"].as_str().filter(|m| !m.is_empty()) {
        notes.push(message.to_string());
    }
    if snapshot["monitorDegraded"] == true {
        notes.push("系统网络事件监听不可用，已改为定时检测".into());
    }
    if !notes.is_empty() {
        text(&c, &notes.join("\n"), &["secondary", "small", "panel-note"]);
    }
}

pub(super) fn heartbeat_paused(parent: &gtk::Box) {
    let (c, _) = panel_card(parent, "心跳检测 (已暂停)");
    text(
        &c,
        "当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。",
        &["secondary", "small", "panel-text"],
    );
}

pub(super) fn switcher(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    snapshot: &Value,
    config: &Value,
    current: Option<&WifiRule>,
) {
    let mut list = rules(config);
    if list.is_empty() {
        return;
    }
    list.sort_by_key(|w| w.priority);
    let switching = matches!(
        snapshot["phase"].as_str(),
        Some("connecting" | "authenticating" | "verifying")
    );
    let (c, head) = panel_card(parent, "快速切换 WiFi");
    let hint = text(&head, "按优先级排序", &["secondary", "small"]);
    hint.set_wrap(false);
    let rows = column(&c, 0, &["wifi-list"]);
    for wifi in list {
        let is_current = current.is_some_and(|r| r.id == wifi.id);
        let item = row(&rows, 12);
        item.add_css_class("wifi-row");
        if is_current {
            item.add_css_class("current");
        }
        let number = text(&item, &format!("{:02}", wifi.priority), &["wifi-rank"]);
        number.set_wrap(false);
        number.set_size_request(32, -1);
        number.set_valign(gtk::Align::Center);
        let info = column(&item, 1, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);
        let name = text(&info, &wifi.ssid, &["wifi-row-name"]);
        name.set_wrap(false);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let mut sub = vec![format!("优先级 {}", wifi.priority)];
        sub.extend(wifi.security.clone());
        sub.extend(wifi.bssid.clone());
        let sub = text(&info, &sub.join(" · "), &["secondary", "small"]);
        sub.set_wrap(false);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let slot = row(&item, 0);
        slot.set_size_request(88, -1);
        slot.set_halign(gtk::Align::End);
        slot.set_valign(gtk::Align::Center);
        let tag = if wifi.requires_auth {
            badge(&slot, "校园网认证", &["badge-auth", "wifi-tag"])
        } else {
            badge(&slot, "直连网络", &["badge-open", "wifi-tag"])
        };
        tag.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let end = row(&item, 0);
        end.set_size_request(76, -1);
        end.set_halign(gtk::Align::End);
        end.set_valign(gtk::Align::Center);
        if is_current {
            let cur = gtk::Label::new(Some("当前连接"));
            cur.add_css_class("wifi-current");
            cur.set_valign(gtk::Align::Center);
            end.append(&cur);
        } else {
            let s = state.clone();
            let id = wifi.id.clone();
            let b = button(&end, "切换", move || {
                send(&s, Command::Connect { id: id.clone() });
            });
            b.add_css_class("wifi-switch");
            b.set_valign(gtk::Align::Center);
            b.update_property(&[gtk::accessible::Property::Label(&format!(
                "切换到 {}",
                wifi.ssid
            ))]);
            b.set_sensitive(!switching);
        }
    }
}
