//! 首页视图：账号卡、状态倒计时、实时指标条、WiFi 详情与快速切换。

use super::*;

pub(super) fn now_ms() -> u64 {
    netmate_ipc::now()
}
pub(super) fn remaining(deadline: &Value) -> Option<u64> {
    let deadline = deadline.as_u64()?;
    Some(deadline.saturating_sub(now_ms()).div_ceil(1000))
}
pub(super) fn start_ticking(state: &Rc<RefCell<Ui>>) {
    if state.borrow().countdowns.is_empty() {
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
        if state.borrow().countdowns.is_empty() || state.borrow().page != "运行状态" {
            state.borrow_mut().ticking = false;
            return glib::ControlFlow::Break;
        }
        tick(&state.borrow());
        glib::ControlFlow::Continue
    });
}
pub(super) fn tick(ui: &Ui) {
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
/// Only the fields the home cards render; countdown deadlines are read live by `tick`.
pub(super) fn home_signature(ui: &Ui) -> String {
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
pub(super) fn refresh_home(state: &Rc<RefCell<Ui>>) {
    let signature = {
        let ui = state.borrow();
        if ui.page != "运行状态" {
            return;
        }
        home_signature(&ui)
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
        spinner.set_size_request(64, 64);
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
    let number = accounts
        .first()
        .and_then(|a| a["username"].as_str())
        .map(card_number);
    // Each extra account in the login order shows as one more card behind the front one.
    let backs = accounts.len().saturating_sub(1).min(2);
    let view = if !wifi {
        let mut notes = vec![("连接到 WiFi 后才能使用网络认证功能".to_string(), "")];
        if heartbeat_on {
            notes.push(("心跳检测已暂停".into(), "bad"));
        }
        Face {
            tone: "bad",
            void: true,
            backs: 0,
            issuer: "TUST · 校园网认证",
            place: "无 WiFi".into(),
            status: "未连接 WiFi".into(),
            headline: "先连上 WiFi".into(),
            body: "当前设备未连接到任何 WiFi 网络，请先连接 WiFi。".into(),
            meta: vec![
                ("WiFi", "无".into()),
                (
                    "心跳检测",
                    if heartbeat_on {
                        "已暂停"
                    } else {
                        "已关闭"
                    }
                    .into(),
                ),
            ],
            notes,
            action: None,
        }
    } else if rule.is_none() && snapshot["requiresAuth"] != true {
        let same_name = rules(&config).iter().any(|w| w.ssid == ssid);
        Face {
            tone: "idle",
            void: true,
            backs: 0,
            issuer: "TUST · 未配置",
            place: ssid.clone(),
            status: if same_name {
                "请选择当前 WiFi 规则"
            } else {
                "该 WiFi 未配置"
            }
            .into(),
            headline: if same_name {
                "选择 WiFi 规则"
            } else {
                "添加这个 WiFi"
            }
            .into(),
            body: if same_name {
                "同名 WiFi 身份信息不足或规则不匹配，请在配置设置中选择安全类型及 BSSID 后重试。"
                    .to_string()
            } else {
                format!(
                    "当前连接的 WiFi \"{ssid}\" 尚未配置，请前往\"配置设置\"添加此 WiFi 的配置。"
                )
            },
            meta: vec![
                ("WiFi", ssid.clone()),
                (
                    "WiFi 规则",
                    if same_name { "未匹配" } else { "未配置" }.into(),
                ),
            ],
            notes: vec![("点击左侧菜单的\"配置设置\"添加 WiFi 配置".into(), "")],
            action: None,
        }
    } else if !rule
        .as_ref()
        .map(|w| w.requires_auth)
        .unwrap_or(snapshot["requiresAuth"] == true)
    {
        Face {
            tone: if online { "ok" } else { "warn" },
            void: false,
            backs: 0,
            issuer: "TUST · 无需认证",
            place: ssid.clone(),
            status: "无需认证".into(),
            headline: if online {
                "互联网可达"
            } else {
                "互联网暂不可达"
            }
            .into(),
            body: if online {
                "当前 WiFi 无需校园网认证，互联网可达。"
            } else {
                "当前 WiFi 无需校园网认证，互联网暂不可达。"
            }
            .into(),
            meta: vec![
                ("WiFi", ssid.clone()),
                ("WiFi 规则", "无需认证".into()),
                ("互联网", if online { "可达" } else { "不可达" }.into()),
            ],
            notes: vec![
                ("此 WiFi 已配置为「无需认证」".into(), "gold"),
                ("如家庭 WiFi、手机热点等网络".into(), ""),
            ],
            action: None,
        }
    } else if accounts.is_empty() {
        let s = state.clone();
        Face {
            tone: "idle",
            void: true,
            backs: 0,
            issuer: "TUST · 校园网认证",
            place: ssid.clone(),
            status: "未配置账户".into(),
            headline: "还差一个账号".into(),
            body: "该 WiFi 需要校园网认证，但尚未关联账户。请前往\"配置设置\"添加账户并关联到此 WiFi。"
                .into(),
            meta: vec![("WiFi 规则", "需要认证".into()), ("关联账户", "无".into())],
            notes: vec![("点击左侧菜单的\"配置设置\"添加账户并关联".into(), "")],
            action: Some(Box::new(move |footer: &gtk::Box| {
                let s = s.clone();
                button(footer, "添加认证账号", move || go(&s, "配置设置"));
            })),
        }
    } else {
        let authenticated = snapshot["authenticated"] == true;
        let connecting = matches!(
            snapshot["phase"].as_str(),
            Some("connecting" | "authenticating" | "verifying")
        );
        let s = state.clone();
        let action: Box<dyn Fn(&gtk::Box)> = Box::new(move |footer: &gtk::Box| {
            if authenticated {
                let s = s.clone();
                button(footer, "断开连接", move || {
                    send(&s, Command::Logout);
                });
            } else if connecting {
                let b = button(footer, "正在认证...", || {});
                b.add_css_class("primary");
                b.set_sensitive(false);
            } else {
                let s = s.clone();
                button(footer, "立即连接", move || {
                    send(&s, Command::Login);
                });
            }
        });
        let isp = accounts[0]["isp"].as_str().unwrap_or("");
        Face {
            tone: if authenticated && online {
                "ok"
            } else {
                "warn"
            },
            void: false,
            backs,
            issuer: "TUST · 校园网认证",
            place: ssid.clone(),
            status: if authenticated {
                if online {
                    "已认证并联网"
                } else {
                    "已认证，互联网不可达"
                }
            } else {
                "需要认证"
            }
            .into(),
            headline: if authenticated {
                if online {
                    "一切正常"
                } else {
                    "正在检查互联网"
                }
            } else if connecting {
                "正在认证"
            } else {
                "等待认证"
            }
            .into(),
            body: if authenticated {
                if online {
                    "当前 WiFi 已通过认证且可访问互联网。"
                } else {
                    "门户已确认认证成功，正在检查互联网连接。"
                }
            } else {
                "当前 WiFi 需要校园网认证，请点击下方按钮进行认证。"
            }
            .into(),
            meta: vec![
                ("运营商", isp_label(isp).to_string()),
                ("关联账户", format!("{} 个", accounts.len())),
                (
                    "WiFi 规则",
                    if rule.is_some() {
                        "需要认证"
                    } else {
                        "自动识别"
                    }
                    .into(),
                ),
            ],
            notes: vec![
                (
                    if rule.is_some() {
                        "此 WiFi 已配置为「需要认证」"
                    } else {
                        "根据当前网络信息识别为校园网"
                    }
                    .into(),
                    "gold",
                ),
                ("如校园网 CMCC/CUCC/CTCC".into(), ""),
            ],
            action: Some(action),
        }
    };
    account_card(state, &home, view, number.as_deref(), &snapshot, &config);
    if wifi {
        metric_strip(state, &home, &snapshot, &config);
    }
    let cols = gtk::Box::new(gtk::Orientation::Horizontal, 32);
    cols.set_homogeneous(true);
    cols.add_css_class("home-cols");
    let left = column(&cols, 24, &[]);
    recovery_failures(&left, &snapshot);
    if wifi {
        wifi_details(state, &left, &snapshot, &config);
    } else if heartbeat_on {
        heartbeat_paused(&left);
    }
    if left.first_child().is_none() {
        cols.remove(&left);
    }
    switcher(state, &cols, &snapshot, &config, rule.as_ref());
    if cols.first_child().is_some() {
        home.append(&cols);
    }
    start_ticking(state);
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
/// "2023101234" → "2023 1012 34", printed like the number on a campus card.
pub(super) fn card_number(username: &str) -> String {
    let chars: Vec<char> = username.chars().collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}
/// Note text plus an extra style class (`gold`, `bad` or none).
pub(super) type CardNote = (String, &'static str);
/// Button callback rendered into the card footer.
pub(super) type CardAction = Box<dyn Fn(&gtk::Box)>;
/// Copy for the home account card and the column beside it; the recovery phase, when active,
/// replaces the status, copy, meta and actions in `account_card`.
pub(super) struct Face {
    /// Lamp colour class: `ok`, `warn`, `bad` or `idle`.
    tone: &'static str,
    /// An empty dashed outline instead of a card face: no WiFi, no rule or no account.
    void: bool,
    /// Cards stacked behind the front one (0–2).
    backs: usize,
    issuer: &'static str,
    place: String,
    status: String,
    headline: String,
    body: String,
    meta: Vec<(&'static str, String)>,
    /// Note text and an extra style class (`gold`, `bad` or none).
    notes: Vec<CardNote>,
    action: Option<CardAction>,
}
/// Pins an overlay child at `(x, y)` with a fixed size, so the deck needs no CSS transforms.
pub(super) fn place(widget: &impl IsA<gtk::Widget>, x: i32, y: i32, width: i32, height: i32) {
    widget.set_halign(gtk::Align::Start);
    widget.set_valign(gtk::Align::Start);
    widget.set_margin_start(x);
    widget.set_margin_top(y);
    widget.set_size_request(width, height);
}
/// The top of the home page: the account card deck on the left, headline, copy, notes and
/// actions beside it. The magnetic stripe at the card's foot is the retry progress.
pub(super) fn account_card(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    mut view: Face,
    number: Option<&str>,
    snapshot: &Value,
    config: &Value,
) {
    let phase = snapshot["phase"].as_str().unwrap_or("");
    let recovering = match phase {
        "connecting" => Some(("正在连接", false)),
        "authenticating" => Some(("正在认证", false)),
        "verifying" => Some(("正在确认联网", false)),
        "cooldown" => Some(("等待下一轮重连", true)),
        "failed" => Some(("连接失败", true)),
        "cancelled" => Some(("已取消", true)),
        _ => None,
    };
    let hero = row(parent, 40);
    hero.add_css_class("hero");
    let deck = gtk::Overlay::new();
    deck.add_css_class("deck");
    deck.set_valign(gtk::Align::Center);
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.set_size_request(456, 298);
    deck.set_child(Some(&frame));
    hero.append(&deck);
    let side = column(&hero, 12, &["side"]);
    side.set_hexpand(true);
    side.set_valign(gtk::Align::Center);
    // Notes wrap onto new lines in the narrow column beside the card.
    let notes = gtk::FlowBox::new();
    notes.add_css_class("notes");
    notes.set_selection_mode(gtk::SelectionMode::None);
    notes.set_column_spacing(6);
    notes.set_row_spacing(6);
    notes.set_max_children_per_line(4);
    notes.set_halign(gtk::Align::Start);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.add_css_class("acts");
    let mut progress = None;
    if let Some((status, failed)) = recovering {
        let target = snapshot["targetId"].as_str().and_then(|id| {
            config["wifiRules"]
                .as_array()?
                .iter()
                .find(|w| w["id"] == id)
                .and_then(|w| w["ssid"].as_str().map(str::to_owned))
        });
        let ssid = target
            .or_else(|| snapshot["network"]["ssid"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let all_failed = failed
            && snapshot["failures"]
                .as_array()
                .is_some_and(|f| !f.is_empty());
        view.void = false;
        view.tone = if failed { "bad" } else { "warn" };
        view.status = status.into();
        view.headline = if all_failed {
            "所有 WiFi 连接失败"
        } else {
            "WiFi 自动重连"
        }
        .into();
        let mut body = vec![];
        if !ssid.is_empty() {
            body.push(format!("目标 WiFi：{ssid}"));
        }
        if let Some(message) = snapshot["message"].as_str().filter(|m| !m.is_empty()) {
            body.push(message.to_string());
        }
        view.body = body.join("\n");
        view.meta.clear();
        if !ssid.is_empty() {
            view.place = ssid.clone();
            view.meta.push(("目标 WiFi", ssid));
        }
        let attempt = snapshot["attempt"].as_u64().unwrap_or(0);
        let max = snapshot["maxAttempts"].as_u64().unwrap_or(0);
        if max > 0 {
            view.meta.push(("尝试", format!("第 {attempt} / {max} 次")));
            progress = Some((attempt as f64 / max as f64).clamp(0.0, 1.0));
        }
        view.notes.clear();
        let countdown = gtk::Label::new(None);
        countdown.add_css_class("note");
        countdown.set_visible(false);
        countdown.set_halign(gtk::Align::Start);
        notes.insert(&countdown, -1);
        state.borrow_mut().countdowns.push((countdown, false));
        if failed {
            let s = state.clone();
            button(&actions, "立即重试", move || {
                send(&s, Command::Retry);
            })
            .add_css_class("primary");
        }
        if phase != "failed" && phase != "cancelled" {
            let s = state.clone();
            button(&actions, "停止恢复", move || {
                send(&s, Command::StopRecovery);
            });
        }
        // The home action stays reachable; while connecting it would only repeat the title.
        if failed && let Some(action) = view.action.as_ref() {
            action(&actions);
        }
    } else if let Some(action) = view.action.as_ref() {
        action(&actions);
    }
    let backs = if view.void { 0 } else { view.backs };
    for (class, x, y, w, h) in [("back-2", 45, 11, 409, 257), ("back-1", 24, 16, 424, 266)]
        .into_iter()
        .skip(2 - backs)
    {
        let back = gtk::Box::new(gtk::Orientation::Vertical, 0);
        back.set_css_classes(&["card-back", class]);
        place(&back, x, y, w, h);
        deck.add_overlay(&back);
    }
    let face = gtk::Overlay::new();
    face.add_css_class("id-card");
    if view.void {
        face.add_css_class("void");
    }
    face.set_overflow(gtk::Overflow::Hidden);
    place(&face, 0, 22, 440, 276);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.add_css_class("id-body");
    face.set_child(Some(&body));
    let top = row(&body, 12);
    top.add_css_class("id-top");
    text(&top, view.issuer, &[]).set_wrap(false);
    spacer(&top);
    let place_label = text(&top, &view.place, &[]);
    place_label.set_wrap(false);
    place_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    chip(&body, "chip", (46, 34));
    let status = row(&body, 13);
    status.add_css_class("id-status");
    let lamp = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    lamp.set_css_classes(&["lamp", view.tone]);
    lamp.set_size_request(12, 12);
    lamp.set_valign(gtk::Align::Center);
    status.append(&lamp);
    let title = text(&status, &view.status, &["id-title"]);
    title.set_wrap(false);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gap.set_vexpand(true);
    body.append(&gap);
    let digits = text(
        &body,
        if view.void {
            "•••• •••• ••"
        } else {
            number.unwrap_or("•••• •••• ••")
        },
        &["id-number"],
    );
    digits.set_wrap(false);
    digits.set_selectable(!view.void && number.is_some());
    let meta = row(&body, 26);
    meta.add_css_class("id-meta");
    for (key, value) in &view.meta {
        let cell = column(&meta, 0, &[]);
        text(&cell, key, &["id-meta-key"]).set_wrap(false);
        let v = text(&cell, value, &["id-meta-value"]);
        v.set_wrap(false);
        v.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    if let Some(fraction) = progress {
        let stripe = gtk::ProgressBar::new();
        stripe.add_css_class("stripe");
        stripe.set_fraction(fraction);
        stripe.set_valign(gtk::Align::End);
        stripe.update_property(&[gtk::accessible::Property::Label("尝试进度")]);
        face.add_overlay(&stripe);
    }
    deck.add_overlay(&face);
    text(&side, &view.headline, &["side-title"]);
    if !view.body.is_empty() {
        text(&side, &view.body, &["side-body"]);
    }
    for (note, class) in &view.notes {
        let l = gtk::Label::new(Some(note.as_str()));
        l.add_css_class("note");
        if !class.is_empty() {
            l.add_css_class(class);
        }
        l.set_halign(gtk::Align::Start);
        notes.insert(&l, -1);
    }
    if notes.first_child().is_some() {
        // Notes are text, not choices: keep the flow box's children out of the focus chain.
        let mut child = notes.first_child();
        while let Some(widget) = child {
            widget.set_focusable(false);
            child = widget.next_sibling();
        }
        side.append(&notes);
    }
    if actions.first_child().is_some() {
        side.append(&actions);
    }
}
/// The card's gold chip: a pad outline and a contact line drawn as child boxes, since GTK CSS
/// has no `::before`/`::after`.
pub(super) fn chip(parent: &gtk::Box, class: &str, size: (i32, i32)) {
    let chip = gtk::Overlay::new();
    chip.add_css_class(class);
    chip.set_halign(gtk::Align::Start);
    chip.set_size_request(size.0, size.1);
    let pad = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pad.add_css_class("chip-pad");
    chip.set_child(Some(&pad));
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.add_css_class("chip-line");
    line.set_valign(gtk::Align::Start);
    chip.add_overlay(&line);
    parent.append(&chip);
}
/// WifiReconnectFailedCard: per-network reasons once every WiFi has failed.
pub(super) fn recovery_failures(parent: &gtk::Box, snapshot: &Value) {
    let failures = snapshot["failures"].as_array().cloned().unwrap_or_default();
    if failures.is_empty() || !matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        return;
    }
    let (c, _) = panel_card(parent, "本轮尝试");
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
/// One cell of the metric strip: caption above a value row.
pub(super) fn strip_cell(strip: &gtk::Box, title: &str) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 2);
    c.add_css_class("strip-cell");
    if strip.first_child().is_some() {
        c.add_css_class("divided");
    }
    text(&c, title, &["metric-title"]);
    let value = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    c.append(&value);
    strip.append(&c);
    value
}
pub(super) fn strip_value(cell: &gtk::Box, value: &str, grade: Option<(&str, &str)>) {
    let v = gtk::Label::new(Some(value));
    v.add_css_class("metric-value");
    v.set_selectable(true);
    cell.append(&v);
    // Only the grade word carries the colour; the number stays in ink.
    if let Some((label, class)) = grade {
        let g = gtk::Label::new(Some(label));
        g.set_css_classes(&["metric-grade", class]);
        g.set_valign(gtk::Align::Center);
        cell.append(&g);
    }
}
/// Signal, speed, band, internet and heartbeat under one ink rule; the countdown label is the only
/// widget the one-second tick touches.
pub(super) fn metric_strip(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    snapshot: &Value,
    config: &Value,
) {
    let n = network(snapshot);
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    strip.set_homogeneous(true);
    strip.add_css_class("metrics");
    parent.append(&strip);
    let cell = strip_cell(&strip, "信号强度");
    match n.rssi {
        Some(rssi) => {
            let percent = ((rssi + 100) * 100 / 60).clamp(0, 100);
            strip_value(&cell, &format!("{percent}%"), Some(signal_grade(percent)));
        }
        None => strip_value(&cell, "未知", None),
    }
    let cell = strip_cell(&strip, "连接速度");
    match n.link_speed.filter(|s| *s > 0) {
        Some(speed) => strip_value(&cell, &format!("{speed} Mbps"), Some(speed_grade(speed))),
        None => strip_value(&cell, "未知", None),
    }
    let band = match n.frequency.unwrap_or(0) {
        5925.. => "6GHz",
        4900..=5924 => "5GHz",
        2400..=2500 => "2.4GHz",
        _ => "未知",
    };
    strip_value(&strip_cell(&strip, "频段"), band, None);
    let online = snapshot["internetReachable"] == true;
    let cell = strip_cell(&strip, "互联网");
    strip_value(&cell, if online { "可达" } else { "不可达" }, None);
    if let Some(v) = cell.first_child() {
        v.add_css_class(if online {
            "grade-excellent"
        } else {
            "grade-bad"
        });
    }
    if config["settings"]["enableHeartbeat"] != true {
        let cell = strip_cell(&strip, "心跳检测");
        strip_value(&cell, "已关闭", None);
        if let Some(v) = cell.first_child() {
            v.add_css_class("secondary");
        }
        return;
    }
    let interval = config["settings"]["heartbeatIntervalSeconds"]
        .as_u64()
        .unwrap_or(30);
    let cell = strip_cell(&strip, &format!("心跳检测 · 每 {interval} 秒"));
    let state_label = gtk::Label::new(Some(if online { "正常" } else { "异常" }));
    state_label.set_css_classes(&[
        "metric-value",
        if online {
            "grade-excellent"
        } else {
            "grade-bad"
        },
    ]);
    cell.append(&state_label);
    let countdown = gtk::Label::new(None);
    countdown.set_css_classes(&["metric-grade", "secondary", "countdown"]);
    countdown.set_valign(gtk::Align::Center);
    countdown.set_visible(false);
    cell.append(&countdown);
    state.borrow_mut().countdowns.push((countdown, true));
}
/// A section: title over an ink rule, a flexible gap and an optional trailing widget; rows
/// below it are split by hairlines instead of sitting in a card.
pub(super) fn panel_card(parent: &gtk::Box, title: &str) -> (gtk::Box, gtk::Box) {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.add_css_class("sec");
    let head = row(&c, 10);
    head.add_css_class("panel-head");
    text(&head, title, &["panel-title"]);
    spacer(&head);
    parent.append(&c);
    (c, head)
}
/// 网络详情: key/value table with right-aligned values.
pub(super) fn wifi_details(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    snapshot: &Value,
    config: &Value,
) {
    let n = network(snapshot);
    let (c, head) = panel_card(parent, "网络详情");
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
    for (key, value, mono) in [
        ("WiFi 名称", unknown(&n.ssid), false),
        ("IPv4 地址", unknown(&n.ipv4), true),
        ("IPv6 地址", unknown(&n.ipv6), true),
        ("BSSID", unknown(&n.bssid), true),
        ("WiFi 信道", channel, true),
        ("安全类型", unknown(&n.security), false),
    ] {
        let line = row(&c, 16);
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
        if mono {
            v.add_css_class("mono");
        }
    }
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
/// Left column while no WiFi is connected and heartbeat is enabled.
pub(super) fn heartbeat_paused(parent: &gtk::Box) {
    let (c, _) = panel_card(parent, "心跳检测 (已暂停)");
    text(
        &c,
        "当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。",
        &["secondary", "small", "panel-text"],
    );
}
/// WifiSwitcherCard: configured networks ordered by priority, in fixed columns so badges and
/// actions line up: priority (44) | name and subtitle | badge (92) | action (70).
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
    let (c, head) = panel_card(parent, "切换 WiFi");
    text(&head, "按优先级排序", &["secondary", "small"]);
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
        number.set_size_request(44, -1);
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
        slot.set_size_request(92, -1);
        let tag = if wifi.requires_auth {
            badge(&slot, "校园网认证", &["badge-auth", "wifi-tag"])
        } else {
            badge(&slot, "普通热点", &["badge-open", "wifi-tag"])
        };
        tag.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let end = row(&item, 0);
        end.set_size_request(70, -1);
        end.set_halign(gtk::Align::End);
        spacer(&end);
        if is_current {
            let cur = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            cur.add_css_class("wifi-current");
            cur.set_valign(gtk::Align::Center);
            let mark = gtk::Image::from_icon_name("object-select-symbolic");
            mark.set_pixel_size(14);
            cur.append(&mark);
            cur.append(&gtk::Label::new(Some("当前")));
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
