#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 首页与常驻主控柱视图：实体连接大拨块、状态倒计时、实时指标条、WiFi 详情与快速切换。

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
        if let Some(text) = value {
            set_text(h, id, &text);
        }
    }
}

pub(super) unsafe fn go(h: HWND, page: u16) {
    ui().page = page;
    render(h);
}

fn band_label(freq: Option<i32>) -> &'static str {
    match freq.unwrap_or(0) {
        5925.. => "6GHz",
        4900..=5924 => "5GHz",
        2400..=2500 => "2.4GHz",
        _ => "--",
    }
}

/// Computes the Control Dock view model rendered in `chrome`.
/// Returns `(tone, ssid, state_text, lit_bars, switch_on, switch_busy, thumb, ghost, action_cmd,
///           ip_txt, link_meta, acct_name, isp_txt, hb_title, hb_fallback, hb_mode)`.
/// `action_cmd`: 0 none, 1 Login, 2 Logout, 3 Retry, 4 StopRecovery, 5 OpenSettings.
/// `hb_mode`: 0 static, 1 heartbeat countdown, 2 retry countdown.
#[allow(clippy::type_complexity)]
pub(super) fn dock_view_model(
    snapshot: &Value,
    config: &Value,
) -> (
    u8,
    String,
    String,
    u8,
    bool,
    bool,
    &'static str,
    &'static str,
    u8,
    String,
    String,
    String,
    String,
    String,
    String,
    u8,
) {
    if snapshot.is_null() || config.is_null() {
        return (
            0,
            "检测中…".into(),
            "正在连接后台服务…".into(),
            0,
            false,
            false,
            "检测中",
            "请稍候",
            0,
            "无 IPv4".into(),
            "--".into(),
            "加载中".into(),
            "--".into(),
            "心跳守护".into(),
            "连接中…".into(),
            0,
        );
    }
    let n = network(snapshot);
    let wifi = n.ssid.is_some();
    let heartbeat_on = config["settings"]["enableHeartbeat"] == true;
    let paused = config["settings"]["autoAuthPaused"] == true;
    let online = snapshot["internetReachable"] == true;
    let authenticated = snapshot["authenticated"] == true;
    let phase = snapshot["phase"].as_str().unwrap_or("");
    let rule = if wifi { current_rule(config, &n) } else { None };
    let ssid = n.ssid.clone().unwrap_or_default();
    let accounts = if wifi {
        login_accounts(config, &n, rule.as_ref())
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

    let lit_bars = if !wifi {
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

    let (tone, ssid_display, state_text, switch_on, switch_busy, thumb, ghost, action_cmd) =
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
                    3,
                    display,
                    rec_status.into(),
                    false,
                    false,
                    "重试",
                    "立即重试",
                    3,
                )
            } else {
                (
                    2,
                    display,
                    rec_status.into(),
                    false,
                    true,
                    "恢复中",
                    "停止恢复",
                    4,
                )
            }
        } else if !wifi {
            (
                3,
                "未连接 WiFi".into(),
                "请先连入校园网或切换规则".into(),
                false,
                false,
                "离线",
                "前往配置",
                5,
            )
        } else if rule.is_none() && !requires_auth {
            let same_name = rules(config).iter().any(|w| w.ssid == ssid);
            (
                0,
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
                5,
            )
        } else if !requires_auth {
            (
                if online { 1 } else { 2 },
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
                0,
            )
        } else if accounts.is_empty() {
            (
                2,
                ssid.clone(),
                "需要认证 · 尚未关联账号".into(),
                false,
                false,
                "无账号",
                "添加账号",
                5,
            )
        } else if authenticated {
            (
                if online { 1 } else { 2 },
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
                2,
            )
        } else {
            (
                3,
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
                1,
            )
        };

    let ip_txt = n.ipv4.clone().unwrap_or_else(|| "无 IPv4".into());
    let link_meta = match n.link_speed.filter(|s| *s > 0) {
        Some(sp) => format!("{} · {sp}M", band_label(n.frequency)),
        None => band_label(n.frequency).to_string(),
    };
    let acct_name = accounts
        .first()
        .and_then(|a| a["username"].as_str())
        .unwrap_or(if !requires_auth && wifi {
            "直连免认证"
        } else {
            "未配置"
        })
        .to_string();
    let isp_txt = accounts
        .first()
        .and_then(|a| a["isp"].as_str())
        .map(isp_label)
        .unwrap_or(if !requires_auth && wifi {
            "普通网络"
        } else {
            "--"
        })
        .to_string();
    let interval = config["settings"]["heartbeatIntervalSeconds"]
        .as_u64()
        .unwrap_or(30);
    let (hb_title, hb_fallback, hb_mode) =
        if recovering.is_some() && snapshot["nextRetryAt"].is_u64() {
            ("自动重试倒计时".into(), "等待重试".into(), 2)
        } else if !heartbeat_on {
            ("心跳检测".into(), "已关闭".into(), 0)
        } else if !wifi || paused {
            (format!("{interval} 秒心跳守护"), "已暂停".into(), 0)
        } else if snapshot["nextHeartbeatAt"].is_u64() {
            (format!("{interval} 秒心跳守护"), "检测中…".into(), 1)
        } else {
            (
                format!("{interval} 秒心跳守护"),
                if online {
                    "守护正常"
                } else {
                    "等待探测"
                }
                .into(),
                0,
            )
        };

    (
        tone,
        ssid_display,
        state_text,
        lit_bars,
        switch_on,
        switch_busy,
        thumb,
        ghost,
        action_cmd,
        ip_txt,
        link_meta,
        acct_name,
        isp_txt,
        hb_title,
        hb_fallback,
        hb_mode,
    )
}

pub(super) unsafe fn pause_banner(h: HWND, y: i32, config: &Value) -> i32 {
    if config["settings"]["autoAuthPaused"] != true {
        return y;
    }
    surface(0, y, CW, 48, Surface::Banner);
    label(
        h,
        0,
        (14, y + 13, CW - 200, 22),
        "自动认证已暂停",
        single(Font::Strong, Ink::Warn),
    );
    let width = width_of("恢复自动认证", Font::Medium) + 28;
    click(
        h,
        (CW - 8 - width, y + 7, width, 34),
        "恢复自动认证",
        Btn::Primary,
        |_| mutate(|c| c["settings"]["autoAuthPaused"] = json!(false)),
    );
    y + 48 + 18
}

pub(super) unsafe fn loading(h: HWND, y: i32) -> i32 {
    label(
        h,
        0,
        (CW / 2 - 24, y + 48, 48, 48),
        "",
        Look {
            shape: Shape::Glyph(4, Ink::Text),
            ..Default::default()
        },
    );
    let top = para(
        h,
        32,
        y + 48 + 48 + 14,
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

pub(super) unsafe fn failures(h: HWND, x: i32, y: i32, width: i32, snapshot: &Value) -> i32 {
    let list = snapshot["failures"].as_array().cloned().unwrap_or_default();
    if list.is_empty() || !matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        return y;
    }
    let mut top = heading(h, x, y, width, "本轮失败记录", "");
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
    top + 18
}

/// 4-column quiet monochrome metric strip (`信号强度`, `协商速率`, `无线信道`, `外网状态`).
pub(super) unsafe fn strip(h: HWND, y: i32, snapshot: &Value, _config: &Value) -> i32 {
    let n = network(snapshot);
    let mut top = heading(h, 0, y, CW, "实时无线指标", "204 并发探测");
    let (signal, sig_sub, signal_ink) = match n.rssi {
        Some(rssi) => {
            let percent = ((rssi + 100) * 100 / 60).clamp(0, 100);
            let (grade, ink) = signal_grade(percent);
            (format!("{percent}%"), format!("{rssi} dBm · {grade}"), ink)
        }
        None => ("未知".into(), "--".into(), Ink::Secondary),
    };
    let (speed, speed_sub, speed_ink) = match n.link_speed.filter(|s| *s > 0) {
        Some(speed) => {
            let (grade, ink) = speed_grade(speed);
            (format!("{speed}"), format!("Mbps · {grade}"), ink)
        }
        None => ("未知".into(), "--".into(), Ink::Secondary),
    };
    let ch = n
        .channel
        .map(|c| format!("CH {c}"))
        .unwrap_or_else(|| "--".into());
    let band = format!("{} 频段", band_label(n.frequency));
    let online = snapshot["internetReachable"] == true;
    let net_sub = if snapshot["authenticated"] == true {
        "门户有效"
    } else if snapshot["requiresAuth"] == true {
        "待认证"
    } else {
        "直连模式"
    };

    let cells: [(&str, String, Ink, String, Ink); 4] = [
        ("信号强度", signal, Ink::Text, sig_sub, signal_ink),
        ("协商速率", speed, Ink::Text, speed_sub, speed_ink),
        ("无线信道", ch, Ink::Text, band, Ink::Secondary),
        (
            "外网状态",
            if online { "通畅" } else { "不可达" }.into(),
            if online { Ink::Ok } else { Ink::Bad },
            net_sub.into(),
            Ink::Secondary,
        ),
    ];
    let width = CW / 4;
    for (i, (title, value, ink, sub, sub_ink)) in cells.iter().enumerate() {
        let mut x = i as i32 * width;
        if i > 0 {
            surface(x, top + 6, 1, 64, Surface::Rule);
            x += 16;
        }
        let inner = (i as i32 + 1) * width - x - 8;
        label(
            h,
            0,
            (x, top + 10, inner, 16),
            title,
            single(Font::Tiny, Ink::Faint),
        );
        label(
            h,
            0,
            (x, top + 28, inner, 26),
            value,
            single(Font::Metric, *ink),
        );
        label(
            h,
            0,
            (x, top + 56, inner, 16),
            sub,
            single(Font::Tiny, *sub_ink),
        );
    }
    top += 80;
    hairline(0, top, CW);
    top + 22
}

/// Column width for two-column sections in settings and about (spacing 32).
pub(super) const COL: i32 = (CW - 32) / 2;

pub(super) unsafe fn details(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    snapshot: &Value,
    config: &Value,
) -> i32 {
    let n = network(snapshot);
    let mut top = heading(h, x, y, width, "接口详情", "");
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
            (x, top + 10, 100, 20),
            key,
            single(Font::Normal, Ink::Secondary),
        );
        label(
            h,
            0,
            (x + 104, top + 10, width - 104, 20),
            &value,
            Look {
                align: 2,
                ..single(if mono { Font::Mono } else { Font::Medium }, Ink::Text)
            },
        );
        top += 40;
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

pub(super) unsafe fn switcher(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    snapshot: &Value,
    list: &[WifiRule],
    current: Option<&WifiRule>,
) -> i32 {
    if list.is_empty() {
        return y;
    }
    let switching = matches!(
        snapshot["phase"].as_str(),
        Some("connecting" | "authenticating" | "verifying")
    );
    let mut row = heading(h, x, y, width, "快速切换 WiFi", "按优先级排序");
    let height = 56;
    let action_x = x + width - 74;
    let badge_x = action_x - 12 - 90;
    let name_x = x + 36;
    let name_width = badge_x - 12 - name_x;
    for wifi in list {
        let is_current = current.is_some_and(|r| r.id == wifi.id);
        label(
            h,
            0,
            (x, row + 17, 32, 22),
            &format!("{:02}", wifi.priority),
            single(Font::Code, if is_current { Ink::Text } else { Ink::Faint }),
        );
        label(
            h,
            0,
            (name_x, row + 8, name_width, 22),
            &wifi.ssid,
            single(Font::Strong, Ink::Text),
        );
        let mut sub = vec![format!("优先级 {}", wifi.priority)];
        sub.extend(wifi.security.clone());
        sub.extend(wifi.bssid.clone());
        label(
            h,
            0,
            (name_x, row + 30, name_width, 18),
            &sub.join(" · "),
            single(Font::Small, Ink::Secondary),
        );
        badge(
            h,
            badge_x,
            row + (height - 22) / 2,
            if wifi.requires_auth {
                "校园网认证"
            } else {
                "直连网络"
            },
            if wifi.requires_auth {
                Badge::Auth
            } else {
                Badge::Neutral
            },
        );
        if is_current {
            label(
                h,
                0,
                (action_x, row + (height - 20) / 2, 74, 20),
                "当前连接",
                Look {
                    align: 2,
                    ..single(Font::Small, Ink::Ok)
                },
            );
        } else {
            let id = wifi.id.clone();
            button(
                h,
                (action_x + 6, row + (height - 28) / 2, 68, 28),
                &format!("切换到 {}", wifi.ssid),
                Btn::Switch,
                Some(act(move |_| {
                    send(Command::Connect { id: id.clone() });
                })),
                switching,
            );
        }
        row += height;
        hairline(x, row - 1, width);
    }
    row + 22
}

pub(super) unsafe fn home_page(h: HWND) {
    // Hidden accessible group marker preserving UI Automation `网络连接状态`.
    label(
        h,
        0,
        (0, 0, 1, 1),
        "网络连接状态",
        Look {
            shape: Shape::Hidden,
            ..Default::default()
        },
    );
    let (snapshot, config) = {
        let s = ui();
        (s.state.clone(), s.config.clone())
    };
    let mut y = pause_banner(h, 0, &config);
    if snapshot.is_null() || config.is_null() {
        loading(h, y);
        return;
    }
    let n = network(&snapshot);
    let wifi = n.ssid.is_some();
    let heartbeat_on = config["settings"]["enableHeartbeat"] == true;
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

    // Contextual notice callout if action/setup is needed
    if !wifi {
        surface(0, y, CW, 70, Surface::Field);
        label(
            h,
            0,
            (16, y + 12, CW - 32, 22),
            "当前未连接到 WiFi",
            single(Font::Strong, Ink::Text),
        );
        label(
            h,
            0,
            (16, y + 36, CW - 32, 20),
            "连接到校园 WiFi 后自动触发认证与心跳守护；也可从下方已保存规则中切换连接。",
            single(Font::Small, Ink::Secondary),
        );
        y += 70 + 20;
    } else if rule.is_none() && !requires_auth {
        surface(0, y, CW, 76, Surface::Field);
        let same_name = rules(&config).iter().any(|w| w.ssid == ssid);
        label(
            h,
            0,
            (16, y + 12, CW - 160, 22),
            if same_name {
                "同名 WiFi 规则未匹配"
            } else {
                "该 WiFi 尚未配置规则"
            },
            single(Font::Strong, Ink::Text),
        );
        label(
            h,
            0,
            (16, y + 38, CW - 160, 22),
            &if same_name {
                "请在「配置设置」中补充安全类型或 BSSID。".into()
            } else {
                format!("当前 WiFi \"{ssid}\" 尚未配置，请前往配置设置添加。")
            },
            single(Font::Small, Ink::Secondary),
        );
        click(
            h,
            (CW - 134, y + 21, 118, 34),
            "前往配置设置",
            Btn::Primary,
            |h| go(h, SETTINGS),
        );
        y += 76 + 20;
    } else if requires_auth && accounts.is_empty() {
        surface(0, y, CW, 76, Surface::Field);
        label(
            h,
            0,
            (16, y + 12, CW - 160, 22),
            "需要关联校园网认证账号",
            single(Font::Strong, Ink::Text),
        );
        label(
            h,
            0,
            (16, y + 38, CW - 160, 22),
            "当前 WiFi 需要校园网认证，但尚未关联账号。",
            single(Font::Small, Ink::Secondary),
        );
        click(
            h,
            (CW - 134, y + 21, 118, 34),
            "添加认证账号",
            Btn::Primary,
            |h| go(h, SETTINGS),
        );
        y += 76 + 20;
    }

    y = failures(h, 0, y, CW, &snapshot);
    if wifi {
        y = strip(h, y, &snapshot, &config);
    }
    let mut list = rules(&config);
    list.sort_by_key(|w| w.priority);
    y = switcher(h, 0, y, CW, &snapshot, &list, rule.as_ref());
    if wifi {
        details(h, 0, y, CW, &snapshot, &config);
    } else if heartbeat_on {
        heartbeat_paused(h, 0, y, CW);
    }
}
