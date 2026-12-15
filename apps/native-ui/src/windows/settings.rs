#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 设置页：常规参数、附近扫描、账号管理、WiFi 规则管理与编辑页。

use super::*;

/// `.empty-box`: a dashed outline 12px below the heading with a centered message.
pub(super) unsafe fn empty_box(h: HWND, x: i32, y: i32, width: i32, message: &str) -> i32 {
    let boxed = surface(x, y + 12, width, 0, Surface::Dashed);
    let bottom = para(
        h,
        x + 24,
        y + 12 + 24,
        width - 48,
        message,
        centered(Font::Normal, Ink::Secondary),
    );
    set_bottom(boxed, bottom + 24);
    bottom + 24
}
/// 设置页：基于草稿的账号/WiFi 编辑、扫描结果和行为开关。
pub(super) unsafe fn settings_page(h: HWND) {
    let config = ui().config.clone();
    anchor(h, 0, "账号配置");
    if config.is_null() {
        para(h, 0, 8, CW, "加载中...", look(Font::Normal, Ink::Text));
        return;
    }
    let settings = config["settings"].clone();
    let y = pause_banner(h, 8, &config);
    let y = accounts(h, y, &config) + 28;
    let y = wifis(h, y, &config) + 28;
    // Two columns as in linux.rs: 通用设置 | 附近 WiFi over 通知设置.
    let mut top = heading(h, 0, y, COL, "通用设置", "");
    for (key, title, desc) in [
        ("autoLaunch", "开机自动启动", ""),
        (
            "enableHeartbeat",
            "启用心跳检测",
            "按间隔检测网络；关闭后仅在 WiFi 变化时检测，另有 30 秒兜底检查",
        ),
        (
            "autoReconnect",
            "断线自动重连",
            "认证失效时自动登录；WiFi 断开时按优先级重连已开启自动连接的 WiFi",
        ),
        (
            "startupAutoConnect",
            "启动时自动连接",
            "启动时若未连接 WiFi，按优先级连接已配置的 WiFi",
        ),
        (
            "keepCurrentConnection",
            "保持当前连接",
            "启动时已连接其他 WiFi 则不切换；关闭后切换到附近最高优先级的已配置 WiFi",
        ),
        ("autoUpdate", "自动检查更新", "启动后自动检查新版本"),
    ] {
        top = toggle_row(
            h,
            0,
            top,
            COL,
            title,
            desc,
            settings[key] == true,
            move |_, v| mutate(move |c| c["settings"][key] = json!(v)),
        );
    }
    for (id, key, min, max) in NUMBERS {
        if key.starts_with("heartbeat") && settings["enableHeartbeat"] != true {
            continue;
        }
        let title = match key {
            "heartbeatIntervalSeconds" => "心跳检测间隔 (秒)",
            "heartbeatFailureThreshold" => {
                "连续失败阈值 (次，已在线后连续检测失败达到该次数才重新认证)"
            }
            "wifiReconnectRetries" => "每个 WiFi 最多尝试次数（含首次）",
            _ => "冷却期时长 (分钟，全部 WiFi 失败后暂停重连；0 为不冷却)",
        };
        // `.set` with the name on the left and a short number field on the right.
        let value = settings[key].as_u64().unwrap_or(min).clamp(min, max);
        let name_bottom = para(
            h,
            0,
            top + 10,
            COL - 112,
            title,
            look(Font::Medium, Ink::Text),
        );
        let row = (name_bottom + 10).max(top + 56);
        field(
            h,
            id,
            (COL - 96, (top + row - 36) / 2, 96, 36),
            &value.to_string(),
            &format!("{min}–{max}"),
            None,
            ES_NUMBER as u32,
        );
        hairline(0, row - 1, COL);
        top = row;
    }
    let x = COL + 32;
    let right = nearby(h, x, y, COL, &config) + 24;
    let mut top = heading(h, x, right, COL, "通知设置", "");
    for (key, title) in [
        ("wifiDisconnected", "WiFi 断开"),
        ("reconnectSuccess", "自动重连成功"),
        ("reconnectFailed", "自动重连全部失败"),
        ("authRecovered", "认证恢复成功"),
    ] {
        top = toggle_row(
            h,
            x,
            top,
            COL,
            title,
            "",
            settings["notificationSettings"][key] != false,
            move |_, v| mutate(move |c| c["settings"]["notificationSettings"][key] = json!(v)),
        );
    }
}
/// Reads the number settings after typing pauses and saves the ones that changed.
pub(super) unsafe fn save_numbers(h: HWND) {
    let config = ui().config.clone();
    let mut changes = vec![];
    for (id, key, min, max) in NUMBERS {
        if GetDlgItem(Some(h), id as i32).is_err() {
            continue;
        }
        let Ok(value) = text(h, id).parse::<u64>() else {
            continue;
        };
        let value = value.clamp(min, max);
        if config["settings"][key].as_u64() != Some(value) {
            changes.push((key, value));
        }
    }
    if !changes.is_empty() {
        mutate(move |c| {
            for (key, value) in &changes {
                c["settings"][*key] = json!(value);
            }
        });
    }
}
/// 附近 WiFi: a quiet scan button in the heading, the note and the scanned networks.
pub(super) unsafe fn nearby(h: HWND, x: i32, y: i32, width: i32, config: &Value) -> i32 {
    let (scanning, scan) = {
        let s = ui();
        (s.scanning, s.scan.clone())
    };
    let top = heading(h, x, y, width, "附近 WiFi", "");
    let scan_text = if scanning {
        "扫描中…"
    } else {
        "扫描附近 WiFi"
    };
    let scan_width = width_of(scan_text, Font::Medium) + 16;
    button(
        h,
        (x + width - scan_width, y + 3, scan_width, 28),
        scan_text,
        Btn::Quiet,
        Some(act(|h| {
            if send(Command::Scan) {
                ui().scanning = true;
                render(h);
            }
        })),
        scanning,
    );
    let mut top = para(
        h,
        x,
        top + 10,
        width,
        "扫描附近网络，选择后添加配置或编辑已保存的网络。",
        look(Font::Small, Ink::Secondary),
    ) + 10;
    hairline(x, top, width);
    top += 1;
    let Some(networks) = scan.as_array() else {
        return top;
    };
    if networks.is_empty() {
        top = para(
            h,
            x,
            top + 10,
            width,
            "未发现网络，请确认 WiFi 已开启，或手动填写 WiFi 名称。",
            look(Font::Small, Ink::Secondary),
        ) + 10;
        hairline(x, top, width);
        return top + 1;
    }
    for value in networks {
        let n: Network = serde_json::from_value(value.clone()).unwrap_or_default();
        let saved = current_rule(config, &n);
        let percent = n.rssi.map(|r| ((r + 100) * 100 / 60).clamp(0, 100));
        let mut parts = vec![n.ssid.clone().unwrap_or_default()];
        if let Some(p) = percent {
            parts.push(format!("{p}%"));
        }
        parts.extend(n.security.clone());
        parts.extend(n.bssid.clone());
        if saved.is_some() {
            parts.push("已保存".into());
        }
        label(
            h,
            0,
            (x, top + 16, width - 76, 22),
            &parts.join(" · "),
            single(Font::Normal, Ink::Text),
        );
        let pos = (x + width - 64, top + 9, 64, 34);
        match saved {
            Some(rule) => {
                let id = json!(rule.id);
                click(h, pos, "编辑", Btn::Normal, move |h| {
                    let rule = ui().config["wifiRules"]
                        .as_array()
                        .and_then(|r| r.iter().find(|w| w["id"] == id).cloned());
                    if let Some(rule) = rule {
                        open_editor(h, WIFI, rule);
                    }
                });
            }
            None => {
                click(h, pos, "选择", Btn::Normal, move |h| {
                    set_draft("wifi.ssid", n.ssid.as_deref().unwrap_or(""));
                    set_draft("wifi.security", n.security.as_deref().unwrap_or(""));
                    set_draft("wifi.bssid", n.bssid.as_deref().unwrap_or(""));
                    render(h);
                });
            }
        }
        top += 52;
        hairline(x, top - 1, width);
    }
    top
}
pub(super) unsafe fn open_editor(h: HWND, page: u16, item: Value) {
    {
        let mut s = ui();
        s.edit = item;
        s.page = page;
    }
    render(h);
}
pub(super) unsafe fn error_line(h: HWND, x: i32, y: i32, width: i32, key: &str) -> i32 {
    let error = ui().drafts.get(key).cloned();
    match error {
        Some(error) => para(h, x, y, width, &error, look(Font::Normal, Ink::Bad)) + 10,
        None => y,
    }
}
/// 账号管理: account rows with a mini card face, then the add form (用户名 | 密码 | 运营商 in
/// one row, then the server address and the submit button). Returns the bottom edge.
pub(super) unsafe fn accounts(h: HWND, y: i32, config: &Value) -> i32 {
    let mut top = heading(h, 0, y, CW, "账号管理", "按顺序依次认证");
    let list = config["accounts"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        top = empty_box(h, 0, top, CW, "暂无账号，请添加账号以使用登录功能");
    }
    for account in list {
        let username = account["username"].as_str().unwrap_or("").to_string();
        let id = account["id"].clone();
        let current = config["currentAccountId"] == id;
        label(
            h,
            0,
            (0, top + 13, 58, 38),
            "",
            Look {
                shape: Shape::Mini(current),
                ..Default::default()
            },
        );
        let actions = 330;
        label(
            h,
            0,
            (72, top + 12, CW - 72 - actions, 22),
            &username,
            single(Font::Code, Ink::Text),
        );
        let mut sub = vec![isp_label(account["isp"].as_str().unwrap_or("")).to_string()];
        sub.extend(
            account["serverUrl"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(str::to_owned),
        );
        label(
            h,
            0,
            (72, top + 36, CW - 72 - actions, 18),
            &sub.join(" · "),
            single(Font::Small, Ink::Secondary),
        );
        let row = top + 15;
        let mut right = CW - 64;
        click(h, (right, row, 64, 34), "删除", Btn::Danger, {
            let id = id.clone();
            move |_| remove_account(id.clone())
        });
        right -= 6 + 64;
        let edit = account.clone();
        click(h, (right, row, 64, 34), "编辑", Btn::Normal, move |h| {
            open_editor(h, ACCOUNT, edit.clone())
        });
        if current {
            label(
                h,
                0,
                (right - 6 - 70, row + 7, 64, 20),
                "使用中",
                Look {
                    align: 2,
                    ..single(Font::Strong, Ink::Ok)
                },
            );
        } else {
            let width = width_of("使用此账号", Font::Medium) + 30;
            let use_id = id.clone();
            click(
                h,
                (right - 6 - width, row, width, 34),
                "使用此账号",
                Btn::Normal,
                move |_| {
                    let id = use_id.clone();
                    mutate(move |c| c["currentAccountId"] = id.clone());
                },
            );
        }
        top += 64;
        hairline(0, top - 1, CW);
    }
    top = form_heading(h, 0, top, CW, "添加新账号");
    let third = (CW - 20) / 3;
    form(
        h,
        130,
        0,
        top,
        third,
        "用户名",
        &draft("account.username", ""),
        "请输入学号/用户名",
        Some("account.username"),
        0,
    );
    form(
        h,
        131,
        third + 10,
        top,
        third,
        "密码",
        &draft("account.password", ""),
        "请输入密码",
        Some("account.password"),
        ES_PASSWORD as u32,
    );
    let isp_x = 2 * (third + 10);
    let field_top = para(
        h,
        isp_x,
        top,
        third,
        "运营商",
        look(Font::Small, Ink::Secondary),
    ) + 6;
    let values = ["campus", "cmcc", "cucc", "ctcc"];
    let selected = draft("account.isp", "campus");
    let titles: Vec<String> = values.iter().map(|v| isp_label(v).to_string()).collect();
    dropdown(
        h,
        (isp_x, field_top, CW - isp_x),
        "运营商",
        &titles,
        values.iter().position(|v| *v == selected).unwrap_or(0),
        false,
        move |_, i| set_draft("account.isp", values[i]),
    );
    top = field_top + 36 + 12;
    if !ui().drafts.contains_key("account.server") {
        set_draft("account.server", "http://10.10.102.50:801");
    }
    let submit = width_of("保存并添加账号", Font::Medium) + 30;
    let bottom = form(
        h,
        132,
        0,
        top,
        CW - submit - 10,
        "登录服务器地址",
        &draft("account.server", ""),
        "",
        Some("account.server"),
        0,
    );
    click(
        h,
        (CW - submit, bottom - 12 - 36, submit, 36),
        "保存并添加账号",
        Btn::Primary,
        |h| {
            let username = text(h, 130).trim().to_string();
            let secret = text(h, 131);
            let error = if username.is_empty() || secret.is_empty() {
                Some("请输入用户名和密码")
            } else if ui().config["accounts"]
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a["username"] == json!(username)))
            {
                Some("该用户名已存在")
            } else {
                None
            };
            if let Some(error) = error {
                set_draft("account.error", error);
                render(h);
                return;
            }
            ui().drafts.remove("account.error");
            let id = format!("account-{}", now_ms());
            let account = json!({"id":id,"name":username,"username":username,"serverUrl":text(h, 132).trim(),"isp":draft("account.isp","campus"),"passwordEdit":{"action":"replace","value":secret}});
            ui().clear_on_save.push("account.".into());
            mutate(move |c| {
                client::list(c, "accounts").push(account.clone());
                if c["currentAccountId"].is_null() {
                    c["currentAccountId"] = json!(id);
                }
            });
        },
    );
    error_line(h, 0, bottom - 6, CW, "account.error")
}
/// WiFi 配置: rules numbered by priority in gold, then the add form. Returns the bottom edge.
pub(super) unsafe fn wifis(h: HWND, y: i32, config: &Value) -> i32 {
    let top = heading(h, 0, y, CW, "WiFi 配置", "");
    let mut top = para(
        h,
        0,
        top + 10,
        CW,
        "配置WiFi网络及其连接选项。新添加的WiFi默认启用自动重连，WiFi断开后会自动尝试重新连接。点击刷新图标按钮可切换自动重连状态。",
        look(Font::Small, Ink::Secondary),
    ) + 10;
    hairline(0, top, CW);
    top += 1;
    let accounts = config["accounts"].as_array().cloned().unwrap_or_default();
    let list = config["wifiRules"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        top = empty_box(h, 0, top, CW, "暂无 WiFi 配置");
    }
    for wifi in list {
        let ssid = wifi["ssid"].as_str().unwrap_or("").to_string();
        let auth = wifi["requiresAuth"] == true;
        let auto = wifi["autoConnect"] == true;
        let priority = wifi["priority"].as_u64().unwrap_or(10);
        // Actions: auto reconnect (34) | 连接 | 编辑 | 删除, 8 apart; the badge sits before them.
        let actions = 34 + 8 + 64 + 8 + 64 + 8 + 64;
        let tag = if auth { "需要认证" } else { "无需认证" };
        let tag_width = width_of(tag, Font::Tiny) + 16;
        let info_x = 56;
        let info_width = CW - actions - 12 - tag_width - 12 - info_x;
        let mut line = top + 11;
        line = label(
            h,
            0,
            (info_x, line, info_width, 22),
            &ssid,
            single(Font::Strong, Ink::Text),
        ) + 2;
        let mut sub = vec![];
        if auth {
            let linked: Vec<String> = wifi["linkedAccountIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| accounts.iter().find(|a| &a["id"] == id))
                .map(|a| {
                    format!(
                        "{} ({} - {})",
                        a["username"].as_str().unwrap_or(""),
                        isp_label(a["isp"].as_str().unwrap_or("")),
                        a["serverUrl"].as_str().unwrap_or("")
                    )
                })
                .collect();
            if linked.is_empty() {
                line = label(
                    h,
                    0,
                    (info_x, line, info_width, 18),
                    "未关联账号（账号可能已删除）",
                    single(Font::Small, Ink::Bad),
                ) + 2;
            } else {
                sub.push(format!("关联账号: {}", linked.join("，")));
            }
        }
        sub.push(
            if auto {
                "断开后自动重连"
            } else {
                "手动连接"
            }
            .into(),
        );
        line = label(
            h,
            0,
            (info_x, line, info_width, 18),
            &sub.join(" · "),
            single(Font::Small, Ink::Secondary),
        );
        let bottom = line + 11;
        let middle = (top + bottom) / 2;
        label(
            h,
            0,
            (0, middle - 15, 44, 30),
            &format!("{priority:02}"),
            single(Font::Rank, Ink::Gold),
        );
        label(
            h,
            0,
            (info_x + info_width + 12, middle - 10, tag_width, 20),
            tag,
            Look {
                font: Font::Tiny,
                badge: Some(if auth { Badge::Auth } else { Badge::Neutral }),
                ..Default::default()
            },
        );
        let id = wifi["id"].clone();
        let row = middle - 17;
        let mut x = CW - actions;
        let toggle_id = id.clone();
        click(
            h,
            (x, row, 34, 34),
            if auto {
                "↻ 自动重连"
            } else {
                "↻ 手动连接"
            },
            Btn::Auto(auto),
            move |_| {
                let id = toggle_id.clone();
                mutate(move |c| {
                    for w in client::list(c, "wifiRules") {
                        if w["id"] == id {
                            w["autoConnect"] = json!(w["autoConnect"] != true);
                        }
                    }
                });
            },
        );
        x += 34 + 8;
        let connect = id.as_str().unwrap_or("").to_string();
        click(h, (x, row, 64, 34), "连接", Btn::Normal, move |_| {
            send(Command::Connect {
                id: connect.clone(),
            });
        });
        x += 64 + 8;
        let edit = wifi.clone();
        click(h, (x, row, 64, 34), "编辑", Btn::Normal, move |h| {
            open_editor(h, WIFI, edit.clone())
        });
        x += 64 + 8;
        click(h, (x, row, 64, 34), "删除", Btn::Danger, move |_| {
            remove_wifi(id.clone())
        });
        top = bottom.max(row + 34 + 11);
        hairline(0, top - 1, CW);
    }
    top = form_heading(h, 0, top, CW, "添加 WiFi");
    for (id, key, title, cue, style) in [
        (140, "wifi.ssid", "WiFi 名称 (SSID)", "请输入 WiFi 名称", 0),
        (
            141,
            "wifi.security",
            "安全类型（留空自动识别）",
            "WPA2 / WPA3 / WPA2-WPA3 / Open",
            0,
        ),
        (
            142,
            "wifi.bssid",
            "BSSID（可选，限定接入点）",
            "aa:bb:cc:dd:ee:ff",
            0,
        ),
        (
            143,
            "wifi.password",
            "WiFi 密码",
            "请输入 WiFi 密码（可选）",
            ES_PASSWORD as u32,
        ),
    ] {
        top = form(
            h,
            id,
            0,
            top,
            CW,
            title,
            &draft(key, ""),
            cue,
            Some(key),
            style,
        );
    }
    let auth = draft("wifi.auth", "1") == "1";
    for (key, title, desc, value) in [
        (
            "wifi.auth",
            "需要校园网认证",
            "关闭则视为家庭/热点网络",
            auth,
        ),
        (
            "wifi.auto",
            "断开后自动重连",
            "关闭后需手动连接此 WiFi",
            draft("wifi.auto", "1") == "1",
        ),
    ] {
        // `.form-group` row: the checkbox, then its description in parentheses.
        let id = reserve(1);
        register(
            id,
            act(move |h| {
                set_draft(key, if checked(h, id) { "1" } else { "0" });
                if key == "wifi.auth" {
                    ui().drafts.remove("wifi.account");
                    render(h);
                }
            }),
        );
        let right = check(h, id, 0, top, title, value);
        label(
            h,
            0,
            (right + 8, top + 5, CW - right - 8, 18),
            &format!("({desc})"),
            single(Font::Small, Ink::Secondary),
        );
        top += 28 + 10;
    }
    if auth {
        top = para(h, 0, top, CW, "关联账号", look(Font::Small, Ink::Secondary)) + 6;
        if accounts.is_empty() {
            let boxed = surface(0, top, CW, 0, Surface::Warning);
            let bottom = para(
                h,
                12,
                top + 8,
                CW - 24,
                "请先在上方「账号管理」添加账号",
                look(Font::Normal, Ink::Warn),
            );
            set_bottom(boxed, bottom + 8);
            top = bottom + 8 + 12;
        } else {
            let selected = draft("wifi.account", "");
            let ids: Vec<String> = accounts
                .iter()
                .map(|a| a["id"].as_str().unwrap_or("").to_string())
                .collect();
            let titles: Vec<String> = accounts
                .iter()
                .map(|a| {
                    format!(
                        "{}\n{} · {}",
                        a["username"].as_str().unwrap_or(""),
                        isp_label(a["isp"].as_str().unwrap_or("")),
                        a["serverUrl"].as_str().unwrap_or("")
                    )
                })
                .collect();
            let chosen = ids
                .iter()
                .position(|id| *id == selected)
                .unwrap_or(usize::MAX);
            top = choices(h, 0, top, CW, 1, 56, &titles, chosen, move |_, i| {
                set_draft("wifi.account", &ids[i])
            }) + 12;
        }
    }
    top = form(
        h,
        144,
        0,
        top,
        CW,
        "优先级",
        &draft("wifi.priority", "10"),
        "1–99",
        Some("wifi.priority"),
        ES_NUMBER as u32,
    ) - 6;
    top = para(
        h,
        0,
        top,
        CW,
        "数字越小优先级越高（1=最高，99=最低，默认=10）",
        look(Font::Small, Ink::Secondary),
    ) + 12;
    top = error_line(h, 0, top, CW, "wifi.error");
    let add = width_of("添加 WiFi", Font::Medium) + 30;
    button(
        h,
        (0, top, add, 36),
        "添加 WiFi",
        Btn::Primary,
        Some(act(|h| add_wifi(h))),
        auth && accounts.is_empty(),
    );
    top + 36
}
pub(super) unsafe fn add_wifi(h: HWND) {
    let name = text(h, 140).trim().to_string();
    let secret = text(h, 143);
    let typed = text(h, 141).trim().to_string();
    let resolved = if !secret.is_empty() && (typed.is_empty() || typed.eq_ignore_ascii_case("open"))
    {
        Some("WPA2".to_string())
    } else {
        Some(typed.clone()).filter(|t| !t.is_empty())
    };
    let ap = Some(text(h, 142).trim().to_string()).filter(|b| !b.is_empty());
    let auth = draft("wifi.auth", "1") == "1";
    let account = draft("wifi.account", "");
    // Without a typed security or BSSID any rule with the same name counts as a duplicate.
    let loose = typed.is_empty() && ap.is_none();
    let exists = ui().config["wifiRules"].as_array().is_some_and(|rules| {
        rules.iter().any(|w| {
            if loose {
                same_identity(w, &name, None, None)
            } else {
                same_identity(w, &name, resolved.as_deref(), ap.as_deref())
            }
        })
    });
    let error = if name.is_empty() {
        Some("请输入 WiFi 名称")
    } else if exists {
        Some("该 WiFi 配置已存在")
    } else if auth && account.is_empty() {
        Some("需要认证的 WiFi 必须选择关联账号")
    } else {
        None
    };
    if let Some(error) = error {
        set_draft("wifi.error", error);
        render(h);
        return;
    }
    ui().drafts.remove("wifi.error");
    let priority = text(h, 144).parse::<u64>().unwrap_or(10).clamp(1, 99);
    let rule = json!({
        "id": format!("wifi-{}", now_ms()),
        "ssid": name,
        "passwordEdit": if secret.is_empty() { json!({"action":"clear"}) } else { json!({"action":"replace","value":secret}) },
        "security": resolved,
        "bssid": ap,
        "priority": priority,
        "autoConnect": draft("wifi.auto", "1") == "1",
        "requiresAuth": auth,
        "linkedAccountIds": if auth { vec![account] } else { vec![] },
    });
    ui().clear_on_save.push("wifi.".into());
    mutate(move |c| client::list(c, "wifiRules").push(rule.clone()));
}
pub(super) fn password(secret: String, clear: bool) -> Value {
    if clear {
        json!({"action":"clear"})
    } else if secret.is_empty() {
        json!({"action":"keep"})
    } else {
        json!({"action":"replace","value":secret})
    }
}
pub(super) unsafe fn editor_actions(
    h: HWND,
    y: i32,
    remove: &'static str,
    save: Action,
    delete: Action,
) {
    button(h, (0, y, 120, 36), "保存", Btn::Primary, Some(save), false);
    button(
        h,
        (128, y, 120, 36),
        remove,
        Btn::Danger,
        Some(delete),
        false,
    );
    click(h, (256, y, 100, 36), "取消", Btn::Normal, |h| {
        go(h, SETTINGS)
    });
}
pub(super) unsafe fn account_editor(h: HWND) {
    let old = ui().edit.clone();
    let mut top = heading(h, 0, 8, CW, "编辑账号", "") + 14;
    for (id, title, key) in [(300, "显示名称", "name"), (301, "用户名", "username")] {
        top = form(
            h,
            id,
            0,
            top,
            CW,
            title,
            old[key].as_str().unwrap_or(""),
            "",
            None,
            0,
        );
    }
    top = form(
        h,
        302,
        0,
        top,
        CW,
        "密码（留空保留）",
        "",
        "",
        None,
        ES_PASSWORD as u32,
    );
    let clear = reserve(1);
    check(h, clear, 0, top - 4, "清空已保存密码", false);
    top = form(
        h,
        303,
        0,
        top + 34,
        CW,
        "登录服务器地址",
        old["serverUrl"].as_str().unwrap_or(""),
        "",
        None,
        0,
    );
    top = para(h, 0, top, CW, "运营商", look(Font::Small, Ink::Secondary)) + 6;
    let values = ["campus", "cmcc", "cucc", "ctcc"];
    let selected = values
        .iter()
        .position(|v| Some(*v) == old["isp"].as_str())
        .unwrap_or(0);
    ui().drafts
        .insert("editor.isp".into(), values[selected].into());
    let titles: Vec<String> = values.iter().map(|v| isp_label(v).to_string()).collect();
    top = dropdown(
        h,
        (0, top, CW),
        "运营商",
        &titles,
        selected,
        false,
        move |_, i| set_draft("editor.isp", values[i]),
    ) + 24;
    let id = old["id"].clone();
    let save = act(move |h| {
        put_item(
            "accounts",
            json!({"id":id,"name":text(h, 300),"username":text(h, 301).trim(),"serverUrl":text(h, 303).trim(),"isp":draft("editor.isp","campus"),"passwordEdit":password(text(h, 302), checked(h, clear))}),
        );
        go(h, SETTINGS);
    });
    let id = old["id"].clone();
    let delete = act(move |h| {
        remove_account(id.clone());
        go(h, SETTINGS);
    });
    editor_actions(h, top, "删除账号", save, delete);
}
pub(super) unsafe fn wifi_editor(h: HWND) {
    let (old, accounts) = {
        let s = ui();
        (
            s.edit.clone(),
            s.config["accounts"].as_array().cloned().unwrap_or_default(),
        )
    };
    let mut top = heading(h, 0, 8, CW, "编辑 WiFi", "") + 14;
    top = form(
        h,
        300,
        0,
        top,
        CW,
        "WiFi 名称 (SSID)",
        old["ssid"].as_str().unwrap_or(""),
        "",
        None,
        0,
    );
    top = form(
        h,
        301,
        0,
        top,
        CW,
        "WiFi 密码（留空保留）",
        "",
        "",
        None,
        ES_PASSWORD as u32,
    );
    let clear = reserve(1);
    check(h, clear, 0, top - 4, "清空密码（开放网络）", false);
    top += 34;
    for (id, title, key) in [
        (302, "安全类型（留空自动识别）", "security"),
        (303, "BSSID（可选，限定接入点）", "bssid"),
    ] {
        top = form(
            h,
            id,
            0,
            top,
            CW,
            title,
            old[key].as_str().unwrap_or(""),
            "",
            None,
            0,
        );
    }
    top = form(
        h,
        304,
        0,
        top,
        CW,
        "优先级",
        &old["priority"].as_u64().unwrap_or(10).to_string(),
        "1–99",
        None,
        ES_NUMBER as u32,
    );
    let auto = reserve(2);
    check(
        h,
        auto,
        0,
        top,
        "断开后自动重连",
        old["autoConnect"] == true,
    );
    check(
        h,
        auto + 1,
        0,
        top + 36,
        "需要校园网认证",
        old["requiresAuth"] == true,
    );
    top = para(
        h,
        0,
        top + 82,
        CW,
        "关联账号（按下面顺序尝试；可调整序号）",
        look(Font::Small, Ink::Secondary),
    ) + 8;
    let ids = old["linkedAccountIds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut linked = vec![];
    for a in &accounts {
        let id = a["id"].as_str().unwrap_or("").to_string();
        let box_id = reserve(2);
        let name = a["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or(a["username"].as_str())
            .unwrap_or("账号");
        check(h, box_id, 0, top + 7, name, ids.contains(&json!(id)));
        let order = ids
            .iter()
            .position(|v| v == &json!(id))
            .map(|p| p + 1)
            .unwrap_or(100);
        field(
            h,
            box_id + 1,
            (CW - 120, top, 120, 36),
            &order.to_string(),
            "序号",
            None,
            ES_NUMBER as u32,
        );
        linked.push((id, box_id));
        top += 54;
    }
    top += 14;
    let id = old["id"].clone();
    let save = act(move |h| {
        let mut chosen: Vec<_> = linked
            .iter()
            .filter(|(_, c)| checked(h, *c))
            .map(|(id, c)| (id.clone(), text(h, c + 1).parse::<u64>().unwrap_or(100)))
            .collect();
        chosen.sort_by_key(|(_, n)| *n);
        let optional = |v: String| {
            if v.trim().is_empty() {
                Value::Null
            } else {
                json!(v.trim())
            }
        };
        let value = json!({
            "id": id,
            "ssid": text(h, 300).trim(),
            "passwordEdit": password(text(h, 301), checked(h, clear)),
            "security": optional(text(h, 302)),
            "bssid": optional(text(h, 303)),
            "priority": text(h, 304).parse::<u64>().unwrap_or(10).clamp(1, 99),
            "autoConnect": checked(h, auto),
            "requiresAuth": checked(h, auto + 1),
            "linkedAccountIds": chosen.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        });
        put_item("wifiRules", value);
        go(h, SETTINGS);
    });
    let id = old["id"].clone();
    let delete = act(move |h| {
        remove_wifi(id.clone());
        go(h, SETTINGS);
    });
    editor_actions(h, top, "删除网络", save, delete);
}
