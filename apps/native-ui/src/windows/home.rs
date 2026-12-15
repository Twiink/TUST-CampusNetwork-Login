#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 首页视图：账号卡、状态倒计时、实时指标条、WiFi 详情与快速切换。

use super::*;

pub(super) fn home_signature() -> String {
    let s = ui();
    let mut v = s.state.clone();
    if let Some(map) = v.as_object_mut() {
        for key in ["sequence", "logRevision", "notification", "revision"] {
            map.remove(key);
        }
        for key in ["nextHeartbeatAt", "nextRetryAt"] {
            let present = !map.get(key).is_none_or(Value::is_null);
            map.insert(key.into(), present.into());
        }
    }
    json!([v, s.config["revision"], s.config.is_null()]).to_string()
}
/// Re-renders the status page only when a field it shows changed.
pub(super) unsafe fn refresh_home(h: HWND) {
    if ui().page != HOME {
        return;
    }
    let current = home_signature();
    if ui().home_signature != current {
        render(h);
    }
}
pub(super) unsafe fn tick(h: HWND) {
    let (countdowns, state) = {
        let s = ui();
        (s.countdowns.clone(), s.state.clone())
    };
    for (id, heartbeat) in countdowns {
        let value = if heartbeat {
            remaining(&state["nextHeartbeatAt"])
                .filter(|s| *s > 0)
                .map(|s| format!("{s}s 后检测"))
        } else {
            remaining(&state["nextRetryAt"]).map(|s| format!("剩余 {s} 秒后重试"))
        };
        set_text(h, id, &value.unwrap_or_default());
    }
}
pub(super) unsafe fn go(h: HWND, page: u16) {
    ui().page = page;
    render(h);
}
/// `.banner`: a gold outline with the paused message and the resume action.
pub(super) unsafe fn pause_banner(h: HWND, y: i32, config: &Value) -> i32 {
    if config["settings"]["autoAuthPaused"] != true {
        return y;
    }
    surface(0, y, CW, 50, Surface::Banner);
    label(
        h,
        0,
        (14, y + 14, CW - 200, 22),
        "自动认证已暂停",
        single(Font::Strong, Ink::GoldText),
    );
    let width = width_of("恢复自动认证", Font::Medium) + 30;
    click(
        h,
        (CW - 8 - width, y + 8, width, 34),
        "恢复自动认证",
        Btn::Primary,
        |_| mutate(|c| c["settings"]["autoAuthPaused"] = json!(false)),
    );
    y + 50 + 22
}
/// `.loading-card`: the spinner and the two lines under it, without a card container.
pub(super) unsafe fn loading(h: HWND, y: i32) -> i32 {
    label(
        h,
        0,
        (CW / 2 - 32, y + 48, 64, 64),
        "",
        Look {
            shape: Shape::Glyph(4, Ink::Text),
            ..Default::default()
        },
    );
    let top = para(
        h,
        32,
        y + 48 + 64 + 16,
        CW - 64,
        "正在检测 WiFi 连接...",
        centered(Font::Notice, Ink::Text),
    ) + 6;
    para(
        h,
        32,
        top,
        CW - 64,
        "请稍候，正在检查网络连接状态",
        centered(Font::Normal, Ink::Secondary),
    ) + 48
}
/// WifiReconnectFailedCard (`本轮尝试`): per-network reasons once every WiFi has failed.
/// Returns the bottom edge, or `y` when there is nothing to show.
pub(super) unsafe fn failures(h: HWND, x: i32, y: i32, width: i32, snapshot: &Value) -> i32 {
    let list = snapshot["failures"].as_array().cloned().unwrap_or_default();
    if list.is_empty() || !matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        return y;
    }
    let mut top = heading(h, x, y, width, "本轮尝试", "");
    for failure in list {
        let name = label(
            h,
            0,
            (x, top + 10, width, 22),
            failure["ssid"].as_str().unwrap_or(""),
            single(Font::Strong, Ink::Text),
        );
        top = para(
            h,
            x,
            name + 2,
            width,
            failure["reason"].as_str().unwrap_or(""),
            look(Font::Small, Ink::Secondary),
        ) + 10;
        hairline(x, top, width);
        top += 1;
    }
    top
}
/// Signal, speed, band, internet and heartbeat under one ink rule (`.metrics`), split by
/// hairlines; the heartbeat countdown is the only control `tick` updates.
pub(super) unsafe fn strip(h: HWND, y: i32, snapshot: &Value, config: &Value) -> i32 {
    let n = network(snapshot);
    surface(0, y, CW, 2, Surface::Ink);
    let (signal, grade, signal_ink) = match n.rssi {
        Some(rssi) => {
            let percent = ((rssi + 100) * 100 / 60).clamp(0, 100);
            let (grade, ink) = signal_grade(percent);
            (format!("{percent}%"), grade, ink)
        }
        None => ("未知".into(), "", Ink::Text),
    };
    let (speed, speed_grade_text, speed_ink) = match n.link_speed.filter(|s| *s > 0) {
        Some(speed) => {
            let (grade, ink) = speed_grade(speed);
            (format!("{speed} Mbps"), grade, ink)
        }
        None => ("未知".into(), "", Ink::Text),
    };
    let band = match n.frequency.unwrap_or(0) {
        5925.. => "6GHz",
        4900..=5924 => "5GHz",
        2400..=2500 => "2.4GHz",
        _ => "未知",
    };
    let online = snapshot["internetReachable"] == true;
    let enabled = config["settings"]["enableHeartbeat"] == true;
    let interval = config["settings"]["heartbeatIntervalSeconds"]
        .as_u64()
        .unwrap_or(30);
    let heartbeat = if enabled {
        format!("心跳检测 · 每 {interval} 秒")
    } else {
        "心跳检测".into()
    };
    let (status, status_ink) = if !enabled {
        ("已关闭", Ink::Secondary)
    } else if online {
        ("正常", Ink::Ok)
    } else {
        ("异常", Ink::Bad)
    };
    // Only the grade word carries the colour; the number stays in ink.
    let cells: [(&str, String, Ink, &str, Ink); 5] = [
        ("信号强度", signal, Ink::Text, grade, signal_ink),
        ("连接速度", speed, Ink::Text, speed_grade_text, speed_ink),
        ("频段", band.into(), Ink::Text, "", Ink::Text),
        (
            "互联网",
            if online { "可达" } else { "不可达" }.into(),
            if online { Ink::Ok } else { Ink::Bad },
            "",
            Ink::Text,
        ),
        (heartbeat.as_str(), status.into(), status_ink, "", Ink::Text),
    ];
    let width = CW / 5;
    for (i, (title, value, ink, grade, grade_ink)) in cells.iter().enumerate() {
        let mut x = i as i32 * width;
        if i > 0 {
            surface(x, y + 2, 1, 54, Surface::Rule);
            x += 16;
        }
        let inner = (i as i32 + 1) * width - x - 8;
        label(
            h,
            0,
            (x, y + 11, inner, 18),
            title,
            single(Font::Tiny, Ink::Secondary),
        );
        let value_width = (width_of(value, Font::Metric) + 4).min(inner);
        label(
            h,
            0,
            (x, y + 30, value_width, 26),
            value,
            single(Font::Metric, *ink),
        );
        let rest = (x + value_width + 6, y + 34, inner - value_width - 6, 20);
        if i == 4 && enabled {
            let countdown = reserve(1);
            label(h, countdown, rest, "", single(Font::Mono, Ink::Secondary));
            ui().countdowns.push((countdown, true));
        } else if !grade.is_empty() {
            label(h, 0, rest, grade, single(Font::Tiny, *grade_ink));
        }
    }
    y + 56 + 22
}
/// Column width for the two home and settings columns (`.home-cols`, spacing 32).
pub(super) const COL: i32 = (CW - 32) / 2;
/// 网络详情: key/value rows with right-aligned values, then the heartbeat notes.
pub(super) unsafe fn details(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    snapshot: &Value,
    config: &Value,
) -> i32 {
    let n = network(snapshot);
    let mut top = heading(h, x, y, width, "网络详情", "");
    click(
        h,
        (x + width - 28, y + 3, 28, 28),
        "刷新",
        Btn::Refresh,
        |_| {
            send(Command::Snapshot);
        },
    );
    let unknown = |v: &Option<String>| v.clone().unwrap_or_else(|| "未知".into());
    let rows = [
        ("WiFi 名称", unknown(&n.ssid), false),
        ("IPv4 地址", unknown(&n.ipv4), true),
        ("IPv6 地址", unknown(&n.ipv6), true),
        ("BSSID", unknown(&n.bssid), true),
        (
            "WiFi 信道",
            n.channel
                .map(|c| c.to_string())
                .unwrap_or_else(|| "未知".into()),
            true,
        ),
        ("安全类型", unknown(&n.security), false),
    ];
    for (key, value, mono) in rows {
        label(
            h,
            0,
            (x, top + 11, 100, 20),
            key,
            single(Font::Normal, Ink::Secondary),
        );
        label(
            h,
            0,
            (x + 104, top + 11, width - 104, 20),
            &value,
            Look {
                align: 2,
                ..single(if mono { Font::Mono } else { Font::Medium }, Ink::Text)
            },
        );
        top += 42;
        hairline(x, top - 1, width);
    }
    if config["settings"]["enableHeartbeat"] != true {
        return top;
    }
    let mut notes = vec![];
    if let Some(message) = snapshot["message"].as_str().filter(|m| !m.is_empty()) {
        notes.push(message.to_string());
    }
    if snapshot["monitorDegraded"] == true {
        notes.push("系统网络事件监听不可用，已改为定时检测".into());
    }
    if !notes.is_empty() {
        top = para(
            h,
            x,
            top + 10,
            width,
            &notes.join("\n"),
            look(Font::Small, Ink::Secondary),
        ) + 10;
        hairline(x, top, width);
        top += 1;
    }
    top
}
/// The left column while no WiFi is connected and heartbeat is enabled.
pub(super) unsafe fn heartbeat_paused(h: HWND, x: i32, y: i32, width: i32) -> i32 {
    let top = heading(h, x, y, width, "心跳检测 (已暂停)", "");
    let top = para(
        h,
        x,
        top + 10,
        width,
        "当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。",
        look(Font::Small, Ink::Secondary),
    ) + 10;
    hairline(x, top, width);
    top + 1
}
/// WifiSwitcherCard: configured networks by priority in fixed columns so badges and actions
/// line up: rank (44) | name and subtitle | badge (92) | action (70).
pub(super) unsafe fn switcher(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    snapshot: &Value,
    list: &[WifiRule],
    current: Option<&WifiRule>,
) -> i32 {
    let switching = matches!(
        snapshot["phase"].as_str(),
        Some("connecting" | "authenticating" | "verifying")
    );
    let mut row = heading(h, x, y, width, "切换 WiFi", "按优先级排序");
    let height = 60;
    let action_x = x + width - 70;
    let badge_x = action_x - 12 - 92;
    let name_x = x + 44 + 12;
    let name_width = badge_x - 12 - name_x;
    for wifi in list {
        let is_current = current.is_some_and(|r| r.id == wifi.id);
        label(
            h,
            0,
            (x, row + 15, 44, 30),
            &format!("{:02}", wifi.priority),
            single(Font::Rank, if is_current { Ink::Gold } else { Ink::Faint }),
        );
        label(
            h,
            0,
            (name_x, row + 10, name_width, 22),
            &wifi.ssid,
            single(Font::Strong, Ink::Text),
        );
        let mut sub = vec![format!("优先级 {}", wifi.priority)];
        sub.extend(wifi.security.clone());
        sub.extend(wifi.bssid.clone());
        label(
            h,
            0,
            (name_x, row + 32, name_width, 18),
            &sub.join(" · "),
            single(Font::Small, Ink::Secondary),
        );
        let (tag, kind) = if wifi.requires_auth {
            ("校园网认证", Badge::Auth)
        } else {
            ("普通热点", Badge::Neutral)
        };
        let tag_width = (width_of(tag, Font::Tiny) + 16).min(92);
        label(
            h,
            0,
            (badge_x, row + 20, tag_width, 20),
            tag,
            Look {
                font: Font::Tiny,
                badge: Some(kind),
                ..Default::default()
            },
        );
        if is_current {
            label(
                h,
                0,
                (action_x + 18, row + 23, 14, 14),
                "",
                Look {
                    shape: Shape::Icon(10, Ink::Ok),
                    ..Default::default()
                },
            );
            label(
                h,
                0,
                (action_x + 36, row + 19, 34, 22),
                "当前",
                single(Font::Strong, Ink::Ok),
            );
        } else {
            let target = wifi.id.clone();
            button(
                h,
                (action_x + 70 - 56, row + 16, 56, 28),
                &wifi.ssid,
                Btn::Switch,
                Some(act(move |_| {
                    send(Command::Connect { id: target.clone() });
                })),
                switching,
            );
        }
        row += height;
        hairline(x, row - 1, width);
    }
    row
}
/// 网络详情 or the paused heartbeat beside 切换 WiFi; a column with nothing to show gives the
/// other one the full width, as the homogeneous GTK box does.
pub(super) unsafe fn columns(
    h: HWND,
    y: i32,
    snapshot: &Value,
    config: &Value,
    wifi: bool,
    current: Option<&WifiRule>,
) {
    let mut list = rules(config);
    list.sort_by_key(|w| w.priority);
    let failed = snapshot["failures"]
        .as_array()
        .is_some_and(|f| !f.is_empty())
        && matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown"));
    let heartbeat = config["settings"]["enableHeartbeat"] == true;
    let left = failed || wifi || heartbeat;
    let right = !list.is_empty();
    let (left_width, right_x, right_width) = match (left, right) {
        (true, true) => (COL, COL + 32, COL),
        (true, false) => (CW, 0, 0),
        _ => (0, 0, CW),
    };
    if left {
        let mut top = failures(h, 0, y, left_width, snapshot);
        if top > y {
            top += 24;
        }
        if wifi {
            details(h, 0, top, left_width, snapshot, config);
        } else if heartbeat {
            heartbeat_paused(h, 0, top, left_width);
        }
    }
    if right {
        switcher(h, right_x, y, right_width, snapshot, &list, current);
    }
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
/// Copy for the home account card and the column beside it (`Face` in linux.rs); a running or
/// finished recovery replaces the status, copy, meta and actions in `account_card`.
pub(super) struct Face {
    /// Lamp: 0 idle, 1 ok, 2 warn, 3 bad.
    tone: u8,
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
    notes: Vec<(String, Badge)>,
    action: Option<(&'static str, Btn, Option<Action>)>,
}
/// Offsets of tags laid out left to right and wrapped at `width`; returns them and the height.
pub(super) fn flow(widths: &[i32], width: i32, gap: i32, height: i32) -> (Vec<(i32, i32)>, i32) {
    let (mut x, mut y) = (0, 0);
    let mut spots = vec![];
    for &w in widths {
        if x > 0 && x + w > width {
            x = 0;
            y += height + gap;
        }
        spots.push((x, y));
        x += w + gap;
    }
    (spots, if widths.is_empty() { 0 } else { y + height })
}
/// Size of the card deck (the face plus room for two cards behind it) and the gap to the side.
pub(super) const DECK: (i32, i32) = (456, 298);
pub(super) const DECK_GAP: i32 = 40;
/// The top of the home page: the account card deck on the left, headline, copy, notes and
/// actions beside it. The magnetic stripe at the card's foot is the retry progress. Returns
/// where the next block starts.
pub(super) unsafe fn account_card(
    h: HWND,
    y: i32,
    mut view: Face,
    number: Option<String>,
    snapshot: &Value,
    config: &Value,
) -> i32 {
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
    let mut actions: Vec<(&'static str, Btn, Option<Action>)> = vec![];
    let mut progress = None;
    let mut countdown = false;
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
        view.tone = if failed { 3 } else { 2 };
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
            progress = Some((attempt.min(max) * 1000 / max) as u16);
        }
        view.notes.clear();
        countdown = true;
        if failed {
            actions.push((
                "立即重试",
                Btn::Primary,
                Some(act(|_| {
                    send(Command::Retry);
                })),
            ));
        }
        if phase != "failed" && phase != "cancelled" {
            actions.push((
                "停止恢复",
                Btn::Normal,
                Some(act(|_| {
                    send(Command::StopRecovery);
                })),
            ));
        }
        // The home action stays reachable; while connecting it would only repeat the title.
        if failed {
            actions.extend(view.action.take());
        }
    } else {
        actions.extend(view.action.take());
    }
    // The deck: cards behind the face first, so the face paints over them.
    let backs = if view.void { 0 } else { view.backs };
    for (level, x, dy, width, height) in [(2, 45, 11, 409, 257), (1, 24, 16, 424, 266)]
        .into_iter()
        .skip(2 - backs)
    {
        surface(x, y + dy, width, height, Surface::Back(level));
    }
    surface(0, y + 22, 440, 276, Surface::Face(view.void));
    if let Some(permille) = progress {
        surface(0, y + 22 + 276 - 6, 440, 6, Surface::Stripe(permille));
    }
    let (soft, ink, digits) = if view.void {
        (Ink::Secondary, Ink::Text, Ink::Faint)
    } else {
        (Ink::FaceSoft, Ink::Face, Ink::Face)
    };
    // `.id-body` padding 22/24: issuer and place, chip, lamp and status, then number and meta.
    let top = y + 44;
    label(
        h,
        0,
        (24, top, 200, 16),
        view.issuer,
        single(Font::Tiny, soft),
    );
    label(
        h,
        0,
        (224, top, 192, 16),
        &view.place,
        Look {
            align: 2,
            ..single(Font::Tiny, soft)
        },
    );
    label(
        h,
        0,
        (24, top + 34, 46, 34),
        "",
        Look {
            shape: Shape::Chip(view.void),
            ..Default::default()
        },
    );
    let status = top + 34 + 34 + 14;
    label(
        h,
        0,
        (19, status + 11, 22, 22),
        "",
        Look {
            shape: Shape::Lamp(view.tone),
            ..Default::default()
        },
    );
    label(
        h,
        0,
        (49, status, 367, 44),
        &view.status,
        single(Font::Face, ink),
    );
    let meta = y + 276 - 39;
    label(
        h,
        0,
        (24, meta - 8 - 30, 392, 30),
        match number.as_deref() {
            Some(number) if !view.void => number,
            _ => "•••• •••• ••",
        },
        single(Font::Number, digits),
    );
    let mut x = 24;
    for (key, value) in &view.meta {
        if x >= 416 {
            break;
        }
        let width = width_of(key, Font::Key)
            .max(width_of(value, Font::Meta))
            .min(416 - x);
        label(h, 0, (x, meta, width, 18), key, single(Font::Key, soft));
        label(
            h,
            0,
            (x, meta + 18, width, 21),
            value,
            single(Font::Meta, ink),
        );
        x += width + 26;
    }
    // The side column (spacing 12), centered against the deck.
    let sx = DECK.0 + DECK_GAP;
    let sw = CW - sx;
    let mut tags: Vec<(String, Badge, u16)> = view
        .notes
        .iter()
        .map(|(text, kind)| (text.clone(), *kind, 0))
        .collect();
    if countdown {
        // The retry countdown note stays hidden until `tick` gives it text.
        let id = reserve(1);
        ui().countdowns.push((id, false));
        tags.push((String::new(), Badge::Neutral, id));
    }
    let widths: Vec<i32> = tags
        .iter()
        .map(|(text, _, id)| {
            let text = if *id == 0 {
                text.as_str()
            } else {
                "剩余 000 秒后重试"
            };
            (width_of(text, Font::Tiny) + 16).min(sw)
        })
        .collect();
    let (spots, notes_height) = flow(&widths, sw, 6, 20);
    let title_height = line(Font::Side);
    let body_height = if view.body.is_empty() {
        0
    } else {
        measure(&view.body, Font::Normal, sw)
    };
    let mut total = title_height;
    for part in [
        body_height,
        notes_height,
        if actions.is_empty() { 0 } else { 34 },
    ] {
        if part > 0 {
            total += 12 + part;
        }
    }
    let mut row = y + ((DECK.1 - total) / 2).max(0);
    row = label(
        h,
        0,
        (sx, row, sw, title_height),
        &view.headline,
        single(Font::Side, Ink::Text),
    );
    if body_height > 0 {
        row = para(
            h,
            sx,
            row + 12,
            sw,
            &view.body,
            look(Font::Normal, Ink::Secondary),
        );
    }
    if notes_height > 0 {
        row += 12;
        for ((text, kind, id), ((dx, dy), width)) in tags.iter().zip(spots.into_iter().zip(widths))
        {
            label(
                h,
                *id,
                (sx + dx, row + dy, width, 20),
                text,
                Look {
                    font: Font::Tiny,
                    badge: Some(*kind),
                    ..Default::default()
                },
            );
        }
        row += notes_height;
    }
    if !actions.is_empty() {
        row += 12;
        let mut x = sx;
        for (text, btn, action) in actions {
            let width = width_of(text, Font::Medium) + 30;
            let disabled = action.is_none();
            button(h, (x, row, width, 34), text, btn, action, disabled);
            x += width + 8;
        }
    }
    y + DECK.1.max(total) + 22
}
/// 首页：账号卡、恢复失败清单、实时指标和 WiFi 详情。
pub(super) unsafe fn home_page(h: HWND) {
    let (snapshot, config) = {
        let s = ui();
        (s.state.clone(), s.config.clone())
    };
    anchor(h, 0, "网络连接状态");
    let y = pause_banner(h, 8, &config);
    if snapshot.is_null() || config.is_null() {
        loading(h, y);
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
        let mut notes = vec![(
            "连接到 WiFi 后才能使用网络认证功能".to_string(),
            Badge::Neutral,
        )];
        if heartbeat_on {
            notes.push(("心跳检测已暂停".into(), Badge::Bad));
        }
        Face {
            tone: 3,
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
            tone: 0,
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
            notes: vec![(
                "点击左侧菜单的\"配置设置\"添加 WiFi 配置".into(),
                Badge::Neutral,
            )],
            action: None,
        }
    } else if !rule
        .as_ref()
        .map(|w| w.requires_auth)
        .unwrap_or(snapshot["requiresAuth"] == true)
    {
        Face {
            tone: if online { 1 } else { 2 },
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
                ("此 WiFi 已配置为「无需认证」".into(), Badge::Auth),
                ("如家庭 WiFi、手机热点等网络".into(), Badge::Neutral),
            ],
            action: None,
        }
    } else if accounts.is_empty() {
        Face {
            tone: 0,
            void: true,
            backs: 0,
            issuer: "TUST · 校园网认证",
            place: ssid.clone(),
            status: "未配置账户".into(),
            headline: "还差一个账号".into(),
            body: "该 WiFi 需要校园网认证，但尚未关联账户。请前往\"配置设置\"添加账户并关联到此 WiFi。"
                .into(),
            meta: vec![("WiFi 规则", "需要认证".into()), ("关联账户", "无".into())],
            notes: vec![(
                "点击左侧菜单的\"配置设置\"添加账户并关联".into(),
                Badge::Neutral,
            )],
            action: Some((
                "添加认证账号",
                Btn::Primary,
                Some(act(|h| go(h, SETTINGS))),
            )),
        }
    } else {
        let authenticated = snapshot["authenticated"] == true;
        let connecting = matches!(
            snapshot["phase"].as_str(),
            Some("connecting" | "authenticating" | "verifying")
        );
        let action = if authenticated {
            (
                "断开连接",
                Btn::Danger,
                Some(act(|_| {
                    send(Command::Logout);
                })),
            )
        } else if connecting {
            ("正在认证...", Btn::Primary, None)
        } else {
            (
                "立即连接",
                Btn::Primary,
                Some(act(|_| {
                    send(Command::Login);
                })),
            )
        };
        let isp = accounts[0]["isp"].as_str().unwrap_or("");
        Face {
            tone: if authenticated && online { 1 } else { 2 },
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
                    Badge::Auth,
                ),
                ("如校园网 CMCC/CUCC/CTCC".into(), Badge::Neutral),
            ],
            action: Some(action),
        }
    };
    let mut y = account_card(h, y, view, number, &snapshot, &config);
    if wifi {
        y = strip(h, y, &snapshot, &config);
    }
    columns(h, y, &snapshot, &config, wifi, rule.as_ref());
}
