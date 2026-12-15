//! 设置页：常规开关、附近 WiFi 扫描、账号管理、WiFi 规则管理与编辑弹窗。

use super::*;

/// 设置页是草稿编辑器：文本框和下拉框先改 `Ui.config`，600 ms 防抖后再用
/// `save_config` 提交一个 revision。这样后台回显保存结果时，当前输入和焦点
/// 不会被清空。
pub(super) fn settings_page(state: &Rc<RefCell<Ui>>, content: &gtk::Box) {
    let config = state.borrow().config.clone();
    if config.is_null() {
        let c = card(content, "");
        text(&c, "加载中...", &[]);
        return;
    }
    let settings = config["settings"].clone();
    pause_banner(state, content, &config);
    accounts(state, content, &config);
    wifis(state, content, &config);
    // Two columns as in the prototype: 通用设置 | 附近 WiFi and 通知设置.
    let cols = row(content, 32);
    cols.set_homogeneous(true);
    let left = column(&cols, 24, &[]);
    let right = column(&cols, 24, &[]);
    let general = card(&left, "通用设置");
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
        toggle_row(
            state,
            &general,
            title,
            desc,
            settings[key] == true,
            move |c, v| c["settings"][key] = json!(v),
        );
    }
    let numbers = column(&general, 0, &[]);
    let mut fields = vec![];
    if settings["enableHeartbeat"] == true {
        fields.push((
            "heartbeatIntervalSeconds",
            "心跳检测间隔 (秒)",
            (5.0, 300.0),
        ));
        fields.push((
            "heartbeatFailureThreshold",
            "连续失败阈值 (次，已在线后连续检测失败达到该次数才重新认证)",
            (1.0, 10.0),
        ));
    }
    fields.push((
        "wifiReconnectRetries",
        "每个 WiFi 最多尝试次数（含首次）",
        (1.0, 10.0),
    ));
    fields.push((
        "wifiReconnectCooldownMinutes",
        "冷却期时长 (分钟，全部 WiFi 失败后暂停重连；0 为不冷却)",
        (0.0, 1440.0),
    ));
    for (key, title, range) in fields {
        let value = settings[key].as_f64().unwrap_or(range.0);
        number_row(state, &numbers, key, title, range, value);
    }
    nearby(state, &right, &config);
    let notices = card(&right, "通知设置");
    for (key, title) in [
        ("wifiDisconnected", "WiFi 断开"),
        ("reconnectSuccess", "自动重连成功"),
        ("reconnectFailed", "自动重连全部失败"),
        ("authRecovered", "认证恢复成功"),
    ] {
        toggle_row(
            state,
            &notices,
            title,
            "",
            settings["notificationSettings"][key] != false,
            move |c, v| c["settings"]["notificationSettings"][key] = json!(v),
        );
    }
}
pub(super) fn nearby(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let (c, actions) = panel_card(content, "附近 WiFi");
    text(
        &c,
        "扫描附近网络，选择后添加配置或编辑已保存的网络。",
        &["secondary", "small", "sec-note"],
    );
    let scanning = state.borrow().scanning;
    let s = state.clone();
    let b = button(
        &actions,
        if scanning {
            "扫描中…"
        } else {
            "扫描附近 WiFi"
        },
        move || {
            if send(&s, Command::Scan) {
                s.borrow_mut().scanning = true;
                if let Some(b) = s.borrow().scan_button.as_ref() {
                    b.set_label("扫描中…");
                    b.set_sensitive(false);
                }
            }
        },
    );
    b.add_css_class("quiet");
    b.set_sensitive(!scanning);
    state.borrow_mut().scan_button = Some(b);
    let scan = state.borrow().scan.clone();
    let Some(networks) = scan.as_array() else {
        return;
    };
    if networks.is_empty() {
        text(
            &c,
            "未发现网络，请确认 WiFi 已开启，或手动填写 WiFi 名称。",
            &["secondary", "small", "sec-note"],
        );
        return;
    }
    let list = column(&c, 0, &["list"]);
    for value in networks {
        let n: Network = serde_json::from_value(value.clone()).unwrap_or_default();
        let saved = current_rule(config, &n);
        let item = row(&list, 12);
        item.add_css_class("list-row");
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
        let l = text(&item, &parts.join(" · "), &[]);
        l.set_hexpand(true);
        let s = state.clone();
        let ssid = n.ssid.clone().unwrap_or_default();
        let b = match saved {
            Some(rule) => {
                let id = rule.id.clone();
                button(&item, "编辑", move || {
                    let rule = s.borrow().config["wifiRules"]
                        .as_array()
                        .and_then(|r| r.iter().find(|w| w["id"] == json!(id)).cloned());
                    if let Some(rule) = rule {
                        wifi_editor(&s, rule);
                    }
                })
            }
            None => button(&item, "选择", move || {
                set_draft(&s, "wifi.ssid", n.ssid.as_deref().unwrap_or(""));
                set_draft(&s, "wifi.security", n.security.as_deref().unwrap_or(""));
                set_draft(&s, "wifi.bssid", n.bssid.as_deref().unwrap_or(""));
                render(&s);
            }),
        };
        b.update_property(&[gtk::accessible::Property::Label(&format!(
            "{}网络 {ssid}",
            b.label().unwrap_or_default()
        ))]);
    }
}

pub(super) fn accounts(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let c = named(content, "账号配置", 0);
    c.add_css_class("sec");
    let head = row(&c, 10);
    head.add_css_class("panel-head");
    text(&head, "账号管理", &["panel-title"]);
    spacer(&head);
    text(&head, "按顺序依次认证", &["secondary", "small"]);
    let list = config["accounts"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        empty_box(
            &c,
            "avatar-default-symbolic",
            "暂无账号，请添加账号以使用登录功能",
        );
    }
    let rows = column(&c, 0, &["list"]);
    for account in list {
        let id = account["id"].clone();
        let current = config["currentAccountId"] == id;
        let item = row(&rows, 14);
        item.add_css_class("acct");
        // A small card face: gold chip for the account in use, greyed out for the others.
        let mini = gtk::Box::new(gtk::Orientation::Vertical, 0);
        mini.set_css_classes(&["mini-card", if current { "on" } else { "off" }]);
        mini.set_size_request(58, 38);
        mini.set_valign(gtk::Align::Center);
        let mini_chip = gtk::Box::new(gtk::Orientation::Vertical, 0);
        mini_chip.add_css_class("mini-chip");
        mini_chip.set_size_request(14, 10);
        mini_chip.set_halign(gtk::Align::Start);
        mini_chip.set_valign(gtk::Align::Start);
        mini.append(&mini_chip);
        item.append(&mini);
        let info = column(&item, 2, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);
        let username = account["username"].as_str().unwrap_or("").to_string();
        text(&info, &username, &["acct-name"]);
        let mut sub = vec![isp_label(account["isp"].as_str().unwrap_or("")).to_string()];
        sub.extend(
            account["serverUrl"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(str::to_owned),
        );
        text(&info, &sub.join(" · "), &["secondary", "small"]);
        let actions = row(&item, 6);
        actions.set_valign(gtk::Align::Center);
        if current {
            let inuse = text(&actions, "使用中", &["inuse"]);
            inuse.set_wrap(false);
            inuse.set_valign(gtk::Align::Center);
        } else {
            let s = state.clone();
            let use_id = id.clone();
            button(&actions, "使用此账号", move || {
                let id = use_id.clone();
                mutate(&s, move |c| c["currentAccountId"] = id.clone());
            });
        }
        let s = state.clone();
        let edit = account.clone();
        button(&actions, "编辑", move || account_editor(&s, edit.clone())).update_property(&[
            gtk::accessible::Property::Label(&format!("编辑账号 {username}")),
        ]);
        let s = state.clone();
        let b = icon_button(
            &actions,
            "user-trash-symbolic",
            &format!("删除账号 {username}"),
            move || remove_account(&s, id.clone()),
        );
        b.add_css_class("danger");
    }
    text(&c, "添加新账号", &["form-heading"]);
    // Fields side by side as in the prototype: 用户名 | 密码 | 运营商, then server and the button.
    let fields = row(&c, 10);
    fields.add_css_class("form");
    fields.set_homogeneous(true);
    let user = draft_entry(
        state,
        &fields,
        "account.username",
        "用户名",
        "用户名",
        "请输入学号/用户名",
        false,
    );
    let password = draft_entry(
        state,
        &fields,
        "account.password",
        "密码",
        "密码",
        "请输入密码",
        true,
    );
    let isp = form_group(&fields, "运营商");
    let values = ["campus", "cmcc", "cucc", "ctcc"];
    let selected = draft(state, "account.isp", "campus");
    let choice = dropdown(
        &values.map(isp_label),
        "运营商",
        values.iter().position(|v| *v == selected).unwrap_or(0) as u32,
        false,
    );
    let s = state.clone();
    choice.connect_selected_notify(move |d| {
        if let Some(value) = values.get(d.selected() as usize) {
            set_draft(&s, "account.isp", value);
        }
    });
    isp.append(&choice);
    if !state.borrow().drafts.contains_key("account.server") {
        set_draft(state, "account.server", "http://10.10.102.50:801");
    }
    let submit = row(&c, 10);
    submit.add_css_class("form");
    let server = draft_entry(
        state,
        &submit,
        "account.server",
        "登录服务器地址",
        "登录服务器地址",
        "",
        false,
    );
    if let Some(group) = server.parent() {
        group.set_hexpand(true);
    }
    let s = state.clone();
    let b = button(&submit, "保存并添加账号", move || {
        let username = user.text().trim().to_string();
        let secret = password.text().to_string();
        let error = if username.is_empty() || secret.is_empty() {
            Some("请输入用户名和密码")
        } else if s.borrow().config["accounts"]
            .as_array()
            .is_some_and(|a| a.iter().any(|a| a["username"] == json!(username)))
        {
            Some("该用户名已存在")
        } else {
            None
        };
        if let Some(error) = error {
            set_draft(&s, "account.error", error);
            render(&s);
            return;
        }
        s.borrow_mut().drafts.remove("account.error");
        let id = format!("account-{}", now_ms());
        let account = json!({"id":id,"name":username,"username":username,"serverUrl":server.text().trim(),"isp":draft(&s,"account.isp","campus"),"passwordEdit":{"action":"replace","value":secret}});
        s.borrow_mut().clear_on_save.push("account.".into());
        mutate(&s, move |c| {
            client::list(c, "accounts").push(account.clone());
            if c["currentAccountId"].is_null() {
                c["currentAccountId"] = json!(id);
            }
        });
    });
    b.set_valign(gtk::Align::End);
    if let Some(error) = state.borrow().drafts.get("account.error") {
        text(&c, error, &["error-text"]);
    }
}
pub(super) fn remove_account(state: &Rc<RefCell<Ui>>, id: Value) {
    mutate(state, move |c| {
        c["accounts"]
            .as_array_mut()
            .unwrap()
            .retain(|a| a["id"] != id);
        if c["currentAccountId"] == id {
            c["currentAccountId"] = Value::Null;
        }
        for w in client::list(c, "wifiRules") {
            if let Some(ids) = w["linkedAccountIds"].as_array_mut() {
                ids.retain(|linked| linked != &id);
            }
        }
    });
}
pub(super) fn same_identity(
    rule: &Value,
    ssid: &str,
    security: Option<&str>,
    bssid: Option<&str>,
) -> bool {
    if rule["ssid"] != json!(ssid) {
        return false;
    }
    if security.is_none() && bssid.is_none() {
        return true;
    }
    let norm = |s: Option<&str>| s.map(netmate_ipc::security);
    norm(rule["security"].as_str()) == norm(security)
        && rule["bssid"].as_str().map(str::to_ascii_lowercase) == bssid.map(str::to_ascii_lowercase)
}
pub(super) fn wifis(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let c = card(content, "WiFi 配置");
    text(
        &c,
        "配置WiFi网络及其连接选项。新添加的WiFi默认启用自动重连，WiFi断开后会自动尝试重新连接。点击刷新图标按钮可切换自动重连状态。",
        &["secondary", "small", "sec-note"],
    );
    let accounts = config["accounts"].as_array().cloned().unwrap_or_default();
    let list = config["wifiRules"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        empty_box(&c, "network-wireless-symbolic", "暂无 WiFi 配置");
    }
    let rows = column(&c, 0, &["list"]);
    for wifi in list {
        let item = row(&rows, 12);
        item.add_css_class("rule");
        let ssid = wifi["ssid"].as_str().unwrap_or("").to_string();
        let auth = wifi["requiresAuth"] == true;
        let auto = wifi["autoConnect"] == true;
        let priority = wifi["priority"].as_u64().unwrap_or(10);
        let number = text(&item, &format!("{priority:02}"), &["rule-rank"]);
        number.set_wrap(false);
        number.set_size_request(44, -1);
        number.set_valign(gtk::Align::Center);
        number.set_tooltip_text(Some(&format!("优先级 {priority}")));
        let info = column(&item, 2, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);
        text(&info, &ssid, &["rule-name"]);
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
                text(
                    &info,
                    "未关联账号（账号可能已删除）",
                    &["error-text", "small"],
                );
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
        text(&info, &sub.join(" · "), &["secondary", "small"]);
        if auth {
            badge(&item, "需要认证", &["badge-auth"]);
        } else {
            badge(&item, "无需认证", &["badge-open"]);
        }
        let actions = row(&item, 8);
        actions.set_valign(gtk::Align::Center);
        let id = wifi["id"].clone();
        let s = state.clone();
        let toggle_id = id.clone();
        let b = icon_button(
            &actions,
            "view-refresh-symbolic",
            &if auto {
                format!("禁用 {ssid} 自动重连")
            } else {
                format!("启用 {ssid} 自动重连")
            },
            move || {
                let id = toggle_id.clone();
                mutate(&s, move |c| {
                    for w in client::list(c, "wifiRules") {
                        if w["id"] == id {
                            w["autoConnect"] = json!(w["autoConnect"] != true);
                        }
                    }
                });
            },
        );
        b.add_css_class(if auto { "auto-on" } else { "auto-off" });
        let s = state.clone();
        let connect = id.as_str().unwrap_or("").to_string();
        button(&actions, "连接", move || {
            send(
                &s,
                Command::Connect {
                    id: connect.clone(),
                },
            );
        })
        .update_property(&[gtk::accessible::Property::Label(&format!("连接 {ssid}"))]);
        let s = state.clone();
        let edit = wifi.clone();
        button(&actions, "编辑", move || wifi_editor(&s, edit.clone())).update_property(&[
            gtk::accessible::Property::Label(&format!("编辑 WiFi {ssid}")),
        ]);
        let s = state.clone();
        let b = icon_button(
            &actions,
            "user-trash-symbolic",
            &format!("删除 WiFi {ssid}"),
            move || {
                let id = id.clone();
                mutate(&s, move |c| {
                    c["wifiRules"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|w| w["id"] != id)
                });
            },
        );
        b.add_css_class("danger");
    }
    text(&c, "添加 WiFi", &["form-heading"]);
    let ssid = draft_entry(
        state,
        &c,
        "wifi.ssid",
        "WiFi 名称 (SSID)",
        "WiFi 名称",
        "请输入 WiFi 名称",
        false,
    );
    let security = draft_entry(
        state,
        &c,
        "wifi.security",
        "安全类型（留空自动识别）",
        "安全类型",
        "WPA2 / WPA3 / WPA2-WPA3 / Open",
        false,
    );
    let bssid = draft_entry(
        state,
        &c,
        "wifi.bssid",
        "BSSID（可选，限定接入点）",
        "BSSID",
        "aa:bb:cc:dd:ee:ff",
        false,
    );
    let password = draft_entry(
        state,
        &c,
        "wifi.password",
        "WiFi 密码",
        "WiFi 密码",
        "请输入 WiFi 密码（可选）",
        true,
    );
    let auth = draft(state, "wifi.auth", "1") == "1";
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
            draft(state, "wifi.auto", "1") == "1",
        ),
    ] {
        let group = row(&c, 8);
        group.add_css_class("form-group");
        let check = gtk::CheckButton::with_label(title);
        check.set_active(value);
        group.append(&check);
        text(&group, &format!("({desc})"), &["secondary", "small"]);
        let s = state.clone();
        check.connect_toggled(move |check| {
            set_draft(&s, key, if check.is_active() { "1" } else { "0" });
            if key == "wifi.auth" {
                s.borrow_mut().drafts.remove("wifi.account");
                render(&s);
            }
        });
    }
    if auth {
        let group = form_group(&c, "关联账号");
        if accounts.is_empty() {
            text(&group, "请先在上方「账号管理」添加账号", &["warning-box"]);
        } else {
            let selected = draft(state, "wifi.account", "");
            let mut first: Option<gtk::ToggleButton> = None;
            for account in &accounts {
                let id = account["id"].as_str().unwrap_or("").to_string();
                let name = account["username"].as_str().unwrap_or("").to_string();
                let t = gtk::ToggleButton::new();
                let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
                text(&inner, &name, &["strong"]);
                text(
                    &inner,
                    &format!(
                        "{} · {}",
                        isp_label(account["isp"].as_str().unwrap_or("")),
                        account["serverUrl"].as_str().unwrap_or("")
                    ),
                    &["secondary", "tiny"],
                );
                t.set_child(Some(&inner));
                t.add_css_class("choice");
                t.update_property(&[gtk::accessible::Property::Label(&format!(
                    "选择账号 {name}"
                ))]);
                t.set_group(first.as_ref());
                t.set_active(selected == id);
                let s = state.clone();
                t.connect_toggled(move |t| {
                    if t.is_active() {
                        set_draft(&s, "wifi.account", &id);
                    }
                });
                group.append(&t);
                first.get_or_insert(t);
            }
        }
    }
    let group = form_group(&c, "优先级");
    let priority = gtk::SpinButton::with_range(1.0, 99.0, 1.0);
    priority.set_value(draft(state, "wifi.priority", "10").parse().unwrap_or(10.0));
    priority.update_property(&[gtk::accessible::Property::Label("WiFi 优先级")]);
    priority.add_css_class("form-control");
    let s = state.clone();
    priority.connect_value_changed(move |p| {
        set_draft(&s, "wifi.priority", &p.value_as_int().to_string())
    });
    group.append(&priority);
    text(
        &group,
        "数字越小优先级越高（1=最高，99=最低，默认=10）",
        &["secondary", "small"],
    );
    if let Some(error) = state.borrow().drafts.get("wifi.error") {
        text(&c, error, &["error-text"]);
    }
    let s = state.clone();
    let add = button(&c, "添加 WiFi", move || {
        let name = ssid.text().trim().to_string();
        let secret = password.text().to_string();
        let typed = security.text().trim().to_string();
        let resolved =
            if !secret.is_empty() && (typed.is_empty() || typed.eq_ignore_ascii_case("open")) {
                Some("WPA2".to_string())
            } else {
                Some(typed.clone()).filter(|t| !t.is_empty())
            };
        let ap = Some(bssid.text().trim().to_string()).filter(|b| !b.is_empty());
        let auth = draft(&s, "wifi.auth", "1") == "1";
        let account = draft(&s, "wifi.account", "");
        // Without a typed security or BSSID any rule with the same name counts as a duplicate.
        let loose = typed.is_empty() && ap.is_none();
        let exists = s.borrow().config["wifiRules"]
            .as_array()
            .is_some_and(|rules| {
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
            set_draft(&s, "wifi.error", error);
            render(&s);
            return;
        }
        s.borrow_mut().drafts.remove("wifi.error");
        let rule = json!({
            "id": format!("wifi-{}", now_ms()),
            "ssid": name,
            "passwordEdit": if secret.is_empty() { json!({"action":"clear"}) } else { json!({"action":"replace","value":secret}) },
            "security": resolved,
            "bssid": ap,
            "priority": priority_value(&s),
            "autoConnect": draft(&s, "wifi.auto", "1") == "1",
            "requiresAuth": auth,
            "linkedAccountIds": if auth { vec![account] } else { vec![] },
        });
        s.borrow_mut().clear_on_save.push("wifi.".into());
        mutate(&s, move |c| client::list(c, "wifiRules").push(rule.clone()));
    });
    add.set_sensitive(!(auth && accounts.is_empty()));
}

pub(super) fn account_editor(state: &Rc<RefCell<Ui>>, old: Value) {
    let (d, b) = dialog(state, "编辑账号");
    let name = entry(&b, "显示名称", old["name"].as_str().unwrap_or(""));
    let user = entry(&b, "用户名", old["username"].as_str().unwrap_or(""));
    let pw = entry(&b, "密码（留空保留）", "");
    pw.set_visibility(false);
    let clear = check(&b, "清空已保存密码", false);
    let server = entry(
        &b,
        "登录服务器地址",
        old["serverUrl"].as_str().unwrap_or(""),
    );
    let group = form_group(&b, "运营商");
    let values = ["campus", "cmcc", "cucc", "ctcc"];
    let isp = dropdown(
        &values.map(isp_label),
        "运营商",
        values
            .iter()
            .position(|v| Some(*v) == old["isp"].as_str())
            .unwrap_or(0) as u32,
        false,
    );
    group.append(&isp);
    let actions = row(&b, 8);
    let s = state.clone();
    let dialog = d.clone();
    let id = old["id"].clone();
    button(&actions, "保存", move || {
        put_item(
            &s,
            "accounts",
            json!({"id":id,"name":name.text().as_str(),"username":user.text().trim(),"serverUrl":server.text().trim(),"isp":values[isp.selected() as usize],"passwordEdit":password(&pw,&clear)}),
        );
        dialog.close();
    });
    let s = state.clone();
    let dialog = d.clone();
    button(&actions, "删除账号", move || {
        remove_account(&s, old["id"].clone());
        dialog.close();
    });
    d.present();
}
pub(super) fn wifi_editor(state: &Rc<RefCell<Ui>>, old: Value) {
    let (d, b) = dialog(state, "编辑 WiFi");
    let ssid = entry(&b, "WiFi 名称 (SSID)", old["ssid"].as_str().unwrap_or(""));
    let pw = entry(&b, "WiFi 密码（留空保留）", "");
    pw.set_visibility(false);
    let clear = check(&b, "清空密码（开放网络）", false);
    let sec = entry(
        &b,
        "安全类型（留空自动识别）",
        old["security"].as_str().unwrap_or(""),
    );
    let bssid = entry(
        &b,
        "BSSID（可选，限定接入点）",
        old["bssid"].as_str().unwrap_or(""),
    );
    let group = form_group(&b, "优先级");
    let priority = gtk::SpinButton::with_range(1.0, 99.0, 1.0);
    priority.set_value(old["priority"].as_f64().unwrap_or(10.0));
    priority.update_property(&[gtk::accessible::Property::Label("WiFi 优先级")]);
    group.append(&priority);
    let auto = check(&b, "断开后自动重连", old["autoConnect"] == true);
    let auth = check(&b, "需要校园网认证", old["requiresAuth"] == true);
    let group = form_group(&b, "关联账号（按下面顺序尝试；可调整序号）");
    let mut linked = vec![];
    for a in state.borrow().config["accounts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let id = a["id"].as_str().unwrap_or("").to_string();
        let active = old["linkedAccountIds"]
            .as_array()
            .is_some_and(|ids| ids.contains(&json!(id)));
        let line = row(&group, 12);
        let c = check(
            &line,
            a["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or(a["username"].as_str())
                .unwrap_or("账号"),
            active,
        );
        c.set_hexpand(true);
        let order = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
        order.set_value(
            old["linkedAccountIds"]
                .as_array()
                .and_then(|ids| ids.iter().position(|v| v == &json!(id)))
                .map(|p| p + 1)
                .unwrap_or(100) as f64,
        );
        line.append(&order);
        linked.push((id, c, order));
    }
    let actions = row(&b, 8);
    let s = state.clone();
    let id = old["id"].clone();
    let dialog = d.clone();
    button(&actions, "保存", move || {
        let mut ids: Vec<_> = linked.iter().filter(|(_, c, _)| c.is_active()).collect();
        ids.sort_by_key(|(_, _, n)| n.value_as_int());
        let value = json!({"id":id,"ssid":ssid.text().trim(),"passwordEdit":password(&pw,&clear),"security":if sec.text().is_empty(){Value::Null}else{json!(sec.text().as_str())},"bssid":if bssid.text().is_empty(){Value::Null}else{json!(bssid.text().as_str())},"priority":priority.value_as_int(),"autoConnect":auto.is_active(),"requiresAuth":auth.is_active(),"linkedAccountIds":ids.iter().map(|(id,_,_)|id).collect::<Vec<_>>()});
        put_item(&s, "wifiRules", value);
        dialog.close();
    });
    let s = state.clone();
    let dialog = d.clone();
    button(&actions, "删除网络", move || {
        let id = old["id"].clone();
        mutate(&s, move |c| {
            c["wifiRules"]
                .as_array_mut()
                .unwrap()
                .retain(|w| w["id"] != id)
        });
        dialog.close();
    });
    d.present();
}
