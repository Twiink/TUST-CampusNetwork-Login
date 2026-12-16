//! 设置页：新手引导、账号管理、WiFi 网络与扫描联动、弹窗表单与常规参数。

use super::*;

const DEFAULT_PORTAL_URL: &str = "http://10.10.102.50:801";

/// 配置设置页：账号管理、WiFi 网络（含当前连接快捷添加与附近扫描）、通用设置、检测参数、通知设置。
pub(super) fn settings_page(state: &Rc<RefCell<Ui>>, content: &gtk::Box) {
    let config = state.borrow().config.clone();
    if config.is_null() {
        let c = card(content, "");
        text(&c, "加载中...", &[]);
        return;
    }
    let settings = config["settings"].clone();
    pause_banner(state, content, &config);
    setup_guide(state, content, &config);
    accounts(state, content, &config);
    wifis(state, content, &config);

    // 1. 通用设置：严格 2×3 对齐网格，左右每行底边像素级齐平
    let general = card(content, "通用设置");
    let general_grid = gtk::Grid::new();
    general_grid.add_css_class("set-grid");
    general_grid.set_column_spacing(28);
    general_grid.set_row_spacing(0);
    general_grid.set_column_homogeneous(true);
    general_grid.set_row_homogeneous(true);
    general.append(&general_grid);
    for (idx, (key, title, desc)) in [
        (
            "autoLaunch",
            "开机自动启动",
            "登录系统时自动在后台启动 NetMate",
        ),
        (
            "enableHeartbeat",
            "启用心跳检测",
            "按间隔探测网络；关闭后仅在 WiFi 变化时检测",
        ),
        (
            "autoReconnect",
            "断线自动重连",
            "认证失效时自动重登，WiFi 断开按优先级重连",
        ),
        (
            "startupAutoConnect",
            "启动时自动连接",
            "启动时若未连 WiFi，按优先级连接已配置网络",
        ),
        (
            "keepCurrentConnection",
            "保持当前连接",
            "已连其他 WiFi 不切换；关闭则切至最高优先级",
        ),
        ("autoUpdate", "自动检查更新", "启动后自动检查新版本发布"),
    ]
    .into_iter()
    .enumerate()
    {
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let item = toggle_row(
            state,
            &holder,
            title,
            desc,
            settings[key] == true,
            move |c, v| c["settings"][key] = json!(v),
        );
        item.set_vexpand(true);
        general_grid.attach(&holder, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }

    // 2. 检测与重连参数：严格 2×2（关闭心跳时为 2×1）对齐网格，数字居中显示
    let timing = card(content, "检测与重连参数");
    let timing_grid = gtk::Grid::new();
    timing_grid.add_css_class("set-grid");
    timing_grid.set_column_spacing(28);
    timing_grid.set_row_spacing(0);
    timing_grid.set_column_homogeneous(true);
    timing_grid.set_row_homogeneous(true);
    timing.append(&timing_grid);
    let mut fields = vec![];
    if settings["enableHeartbeat"] == true {
        fields.push((
            "heartbeatIntervalSeconds",
            "心跳检测间隔",
            "定时探测网络连通性（5–300）",
            "秒",
            (5, 300),
        ));
        fields.push((
            "heartbeatFailureThreshold",
            "连续失败阈值",
            "连续失败达该次数才重登（1–10）",
            "次",
            (1, 10),
        ));
    }
    fields.push((
        "wifiReconnectRetries",
        "单网络尝试次数",
        "单个 WiFi 最多尝试次数（1–10）",
        "次",
        (1, 10),
    ));
    fields.push((
        "wifiReconnectCooldownMinutes",
        "重连冷却时长",
        "全部失败后暂停重连，0 不冷却",
        "分钟",
        (0, 1440),
    ));
    for (idx, (key, title, desc, unit, range)) in fields.into_iter().enumerate() {
        let value = settings[key].as_i64().unwrap_or(range.0);
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let item = number_row(state, &holder, key, title, desc, unit, range, value);
        item.set_vexpand(true);
        timing_grid.attach(&holder, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }

    // 3. 通知设置：通栏 2×2 严丝合缝对齐卡片
    let notices = card(content, "通知设置");
    let notice_grid = gtk::Grid::new();
    notice_grid.add_css_class("notice-grid");
    notice_grid.set_column_spacing(14);
    notice_grid.set_row_spacing(10);
    notice_grid.set_column_homogeneous(true);
    notice_grid.set_row_homogeneous(true);
    notices.append(&notice_grid);
    for (idx, (key, title)) in [
        ("wifiDisconnected", "WiFi 断开"),
        ("reconnectSuccess", "自动重连成功"),
        ("reconnectFailed", "自动重连全部失败"),
        ("authRecovered", "认证恢复成功"),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        cell.add_css_class("notice-cell");
        let lbl = text(&cell, title, &["notice-label"]);
        lbl.set_hexpand(true);
        lbl.set_valign(gtk::Align::Center);
        lbl.set_wrap(false);
        let sw = gtk::Switch::new();
        sw.set_active(settings["notificationSettings"][key] != false);
        sw.set_valign(gtk::Align::Center);
        sw.update_property(&[gtk::accessible::Property::Label(title)]);
        let s = state.clone();
        sw.connect_active_notify(move |c| {
            let v = c.is_active();
            mutate(&s, move |cfg| {
                cfg["settings"]["notificationSettings"][key] = json!(v)
            });
        });
        cell.append(&sw);
        notice_grid.attach(&cell, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }
}

/// 首次配置两步引导条：当账号或 WiFi 尚未配置时出现，全部配完后自动消失。
fn setup_guide(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let has_account = config["accounts"].as_array().is_some_and(|a| !a.is_empty());
    let has_wifi = config["wifiRules"]
        .as_array()
        .is_some_and(|w| !w.is_empty());
    if has_account && has_wifi {
        return;
    }

    let box_ = column(content, 10, &["setup-guide"]);
    let head = row(&box_, 10);
    text(&head, "首次配置 · 两步开启校园网自动守护", &["setup-title"]).set_hexpand(true);
    let done_count = usize::from(has_account) + usize::from(has_wifi);
    text(
        &head,
        &format!("已完成 {done_count}/2"),
        &["secondary", "small", "mono"],
    );

    let grid = gtk::Grid::new();
    grid.set_column_spacing(12);
    grid.set_column_homogeneous(true);
    grid.set_row_homogeneous(true);
    box_.append(&grid);

    // Step 1: Account
    let s1 = row(&gtk::Box::new(gtk::Orientation::Horizontal, 0), 10);
    if let Some(p) = s1.parent().and_downcast::<gtk::Box>() {
        p.remove(&s1);
    }
    s1.add_css_class("setup-step");
    if has_account {
        s1.add_css_class("done");
    }
    let num1 = text(
        &s1,
        if has_account { "✓" } else { "1" },
        &["setup-badge", "mono"],
    );
    num1.set_xalign(0.5);
    num1.set_valign(gtk::Align::Center);
    num1.set_wrap(false);
    let copy1 = column(&s1, 2, &[]);
    copy1.set_hexpand(true);
    copy1.set_valign(gtk::Align::Center);
    text(
        &copy1,
        if has_account {
            "校园网账号已就绪"
        } else {
            "添加校园网账号"
        },
        &["strong"],
    );
    text(
        &copy1,
        if has_account {
            "可用于需要门户认证的 WiFi"
        } else {
            "填写学号、密码和运营商"
        },
        &["secondary", "small"],
    );
    if !has_account {
        let s = state.clone();
        let b = button(&s1, "去添加", move || add_account_dialog(&s));
        b.add_css_class("primary");
        b.set_valign(gtk::Align::Center);
    }
    grid.attach(&s1, 0, 0, 1, 1);

    // Step 2: WiFi
    let s2 = row(&gtk::Box::new(gtk::Orientation::Horizontal, 0), 10);
    if let Some(p) = s2.parent().and_downcast::<gtk::Box>() {
        p.remove(&s2);
    }
    s2.add_css_class("setup-step");
    if has_wifi {
        s2.add_css_class("done");
    }
    let num2 = text(
        &s2,
        if has_wifi { "✓" } else { "2" },
        &["setup-badge", "mono"],
    );
    num2.set_xalign(0.5);
    num2.set_valign(gtk::Align::Center);
    num2.set_wrap(false);
    let copy2 = column(&s2, 2, &[]);
    copy2.set_hexpand(true);
    copy2.set_valign(gtk::Align::Center);
    let current_net = network(&state.borrow().network);
    let current_ssid = current_net.ssid.clone().filter(|s| !s.is_empty());
    let step2_title = if has_wifi {
        "守护 WiFi 已添加".to_string()
    } else if let Some(ref ssid) = current_ssid {
        format!("添加「{ssid}」")
    } else {
        "添加需要守护的 WiFi".to_string()
    };
    text(&copy2, &step2_title, &["strong"]);
    text(
        &copy2,
        if has_wifi {
            "断线后将自动重连并认证"
        } else {
            "绑定账号后断线自动登录"
        },
        &["secondary", "small"],
    );
    if !has_wifi {
        let s = state.clone();
        let prefill = current_ssid.map(|_| current_net.clone());
        let b = button(&s2, "去添加", move || {
            add_wifi_dialog(&s, prefill.clone())
        });
        if has_account {
            b.add_css_class("primary");
        }
        b.set_valign(gtk::Align::Center);
    }
    grid.attach(&s2, 1, 0, 1, 1);
}

/// 账号管理区：简洁列表 + 弹窗添加，保留 `账号配置` 可访问名称供自动化检测。
pub(super) fn accounts(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let c = named(content, "账号配置", 0);
    c.add_css_class("sec");

    let list = config["accounts"].as_array().cloned().unwrap_or_default();

    let head = row(&c, 10);
    head.add_css_class("panel-head");
    let title_box = row(&head, 10);
    title_box.set_valign(gtk::Align::Center);
    let t = text(&title_box, "校园网账号", &["panel-title"]);
    t.set_wrap(false);
    let sub = text(&title_box, "用于校园网门户自动登录", &["secondary", "tiny"]);
    sub.set_wrap(false);
    spacer(&head);
    let s = state.clone();
    let add_btn = button(&head, "+ 添加账号", move || add_account_dialog(&s));
    add_btn.set_valign(gtk::Align::Center);

    if list.is_empty() {
        let empty = row(&c, 14);
        empty.add_css_class("empty-inline");
        let copy = column(&empty, 2, &[]);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        text(&copy, "还没有添加校园网账号", &["strong"]);
        text(
            &copy,
            "添加学号和密码后，连接校园网时将自动完成登录认证",
            &["secondary", "small"],
        );
        return;
    }

    let rows = column(&c, 0, &["list"]);
    for account in list {
        let id = account["id"].clone();
        let current = config["currentAccountId"] == id;
        let item = row(&rows, 12);
        item.add_css_class("acct");
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.set_css_classes(if current {
            &["acct-dot", "on"]
        } else {
            &["acct-dot"]
        });
        dot.set_size_request(9, 9);
        dot.set_valign(gtk::Align::Center);
        item.append(&dot);

        let info = column(&item, 2, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);
        let username = account["username"].as_str().unwrap_or("").to_string();
        text(&info, &username, &["acct-name"]);
        let mut meta = vec![isp_label(account["isp"].as_str().unwrap_or("")).to_string()];
        meta.extend(
            account["serverUrl"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(str::to_owned),
        );
        text(&info, &meta.join(" · "), &["secondary", "small"]);

        let actions = row(&item, 6);
        actions.set_valign(gtk::Align::Center);
        if current {
            let inuse = text(&actions, "默认账号", &["inuse"]);
            inuse.set_wrap(false);
            inuse.set_valign(gtk::Align::Center);
        } else {
            let s = state.clone();
            let use_id = id.clone();
            button(&actions, "设为默认", move || {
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
}

pub(super) fn remove_account(state: &Rc<RefCell<Ui>>, id: Value) {
    mutate(state, move |c| {
        c["accounts"]
            .as_array_mut()
            .unwrap()
            .retain(|a| a["id"] != id);
        if c["currentAccountId"] == id {
            let next = c["accounts"]
                .as_array()
                .and_then(|a| a.first())
                .map(|a| a["id"].clone())
                .unwrap_or(Value::Null);
            c["currentAccountId"] = next;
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

/// WiFi 网络管理区：整合当前连接快捷添加、内联扫描面板、简洁规则列表与添加弹窗。
pub(super) fn wifis(state: &Rc<RefCell<Ui>>, content: &gtk::Box, config: &Value) {
    let c = card(content, "");
    let accounts_list = config["accounts"].as_array().cloned().unwrap_or_default();
    let list = config["wifiRules"].as_array().cloned().unwrap_or_default();

    // Header row: title + subtitle | 扫描附近 WiFi | + 添加 WiFi
    let head = row(&c, 8);
    head.add_css_class("panel-head");
    let title_box = row(&head, 10);
    title_box.set_valign(gtk::Align::Center);
    let t = text(&title_box, "WiFi 网络", &["panel-title"]);
    t.set_wrap(false);
    let sub = text(
        &title_box,
        "按优先级自动连接并守护网络",
        &["secondary", "tiny"],
    );
    sub.set_wrap(false);
    spacer(&head);

    let scanning = state.borrow().scanning;
    let s = state.clone();
    let scan_btn = button(
        &head,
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
    scan_btn.set_sensitive(!scanning);
    scan_btn.set_valign(gtk::Align::Center);
    state.borrow_mut().scan_button = Some(scan_btn);

    let s = state.clone();
    let add_btn = button(&head, "+ 添加 WiFi", move || add_wifi_dialog(&s, None));
    add_btn.set_valign(gtk::Align::Center);

    // Quick-add banner if currently connected to an unconfigured WiFi
    let current_net = network(&state.borrow().network);
    if let Some(ssid) = current_net.ssid.as_deref().filter(|s| !s.is_empty())
        && current_rule(config, &current_net).is_none()
    {
        let quick = row(&c, 12);
        quick.add_css_class("quick-add-bar");
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.set_css_classes(&["acct-dot", "on"]);
        dot.set_size_request(8, 8);
        dot.set_valign(gtk::Align::Center);
        quick.append(&dot);

        let copy = column(&quick, 2, &[]);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        text(&copy, &format!("当前已连接「{ssid}」"), &["strong"]);
        text(
            &copy,
            "尚未加入守护列表，一键添加即可自动认证与断线重连",
            &["secondary", "small"],
        );
        let s = state.clone();
        let net_copy = current_net.clone();
        let b = button(&quick, "一键添加此 WiFi", move || {
            add_wifi_dialog(&s, Some(net_copy.clone()))
        });
        b.set_valign(gtk::Align::Center);
    }

    // Inline nearby scan results (only rendered when user triggers scan)
    let scan = state.borrow().scan.clone();
    if let Some(raw_networks) = scan.as_array() {
        // 校园网等漫游网络会有多个不同 BSSID 的接入点：按 (SSID, 安全类型) 合并，
        // 仅保留信号最强的代表项并记录接入点数量，避免列表中出现多个重复的同名 WiFi。
        let mut grouped: Vec<(Network, usize)> = Vec::new();
        for value in raw_networks {
            let n: Network = serde_json::from_value(value.clone()).unwrap_or_default();
            let Some(ssid) = n.ssid.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            let sec_key = n.security.as_deref().map(netmate_ipc::security);
            if let Some((best, count)) = grouped.iter_mut().find(|(existing, _)| {
                existing.ssid.as_deref() == Some(ssid)
                    && existing.security.as_deref().map(netmate_ipc::security) == sec_key
            }) {
                *count += 1;
                if n.rssi.unwrap_or(i32::MIN) > best.rssi.unwrap_or(i32::MIN) {
                    *best = n;
                }
            } else {
                grouped.push((n, 1));
            }
        }
        grouped.sort_by_key(|(n, _)| std::cmp::Reverse(n.rssi));

        let panel = column(&c, 6, &["scan-drawer"]);
        let phead = row(&panel, 8);
        let title = if grouped.is_empty() {
            "未发现附近 WiFi".to_string()
        } else {
            format!("附近可添加的 WiFi（共 {} 个）", grouped.len())
        };
        text(&phead, &title, &["strong", "small"]).set_hexpand(true);
        let s = state.clone();
        let close = button(&phead, "收起", move || {
            s.borrow_mut().scan = Value::Null;
            render(&s);
        });
        close.add_css_class("quiet");

        if grouped.is_empty() {
            text(
                &panel,
                "请确认无线开关已开启，或点击右上角「+ 添加 WiFi」手动填写。",
                &["secondary", "small"],
            );
        } else {
            for (n, ap_count) in grouped {
                let ssid = n.ssid.clone().unwrap_or_default();
                let saved = current_rule(config, &n);
                let item = row(&panel, 10);
                item.add_css_class("scan-row");
                let info = column(&item, 1, &[]);
                info.set_hexpand(true);
                info.set_valign(gtk::Align::Center);
                let line1 = row(&info, 8);
                text(&line1, &ssid, &["strong"]).set_wrap(false);
                if saved.is_some() {
                    badge(&line1, "已添加", &["badge-ok"]);
                }
                let mut meta = vec![];
                if let Some(r) = n.rssi {
                    let pct = ((r + 100) * 100 / 60).clamp(0, 100);
                    meta.push(format!("信号 {pct}%"));
                }
                if let Some(sec) = n.security.as_deref().filter(|s| !s.is_empty()) {
                    meta.push(sec.to_string());
                }
                if ap_count > 1 {
                    meta.push(format!("{ap_count} 个接入点"));
                }
                if !meta.is_empty() {
                    text(&info, &meta.join(" · "), &["secondary", "tiny"]);
                }

                let s = state.clone();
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
                    None => {
                        let net_copy = n.clone();
                        button(&item, "添加", move || {
                            add_wifi_dialog(&s, Some(net_copy.clone()))
                        })
                    }
                };
                b.set_valign(gtk::Align::Center);
                b.update_property(&[gtk::accessible::Property::Label(&format!(
                    "{}网络 {ssid}",
                    b.label().unwrap_or_default()
                ))]);
            }
        }
    }

    // Empty state if no rules configured
    if list.is_empty() {
        let empty = row(&c, 14);
        empty.add_css_class("empty-inline");
        let copy = column(&empty, 2, &[]);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        text(&copy, "暂无已配置的 WiFi 网络", &["strong"]);
        text(
            &copy,
            "点击右上角「扫描附近 WiFi」或「+ 添加 WiFi」，配置后将按优先级自动连接并保持在线",
            &["secondary", "small"],
        );
        return;
    }

    // Saved WiFi rules list
    let rows = column(&c, 0, &["list"]);
    for wifi in list {
        let item = row(&rows, 12);
        item.add_css_class("rule");
        let ssid = wifi["ssid"].as_str().unwrap_or("").to_string();
        let auth = wifi["requiresAuth"] == true;
        let auto = wifi["autoConnect"] == true;
        let priority = wifi["priority"].as_u64().unwrap_or(10);

        let info = column(&item, 4, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);

        let top_line = row(&info, 8);
        let name = text(&top_line, &ssid, &["rule-name"]);
        name.set_wrap(false);
        name.set_valign(gtk::Align::Center);
        if auth {
            badge(&top_line, "需要认证", &["badge-auth"]);
        } else {
            badge(&top_line, "免认证", &["badge-open"]);
        }
        badge(
            &top_line,
            &format!("优先级 {priority}"),
            &["badge-prio", "mono"],
        );

        if auth {
            let linked: Vec<String> = wifi["linkedAccountIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| accounts_list.iter().find(|a| &a["id"] == id))
                .map(|a| {
                    format!(
                        "{}（{}）",
                        a["username"].as_str().unwrap_or(""),
                        isp_label(a["isp"].as_str().unwrap_or(""))
                    )
                })
                .collect();
            if linked.is_empty() {
                text(
                    &info,
                    "未关联账号（请点击右侧「编辑」重新选择）",
                    &["error-text", "small"],
                );
            } else {
                text(
                    &info,
                    &format!("关联账号：{}", linked.join("、")),
                    &["secondary", "small"],
                );
            }
        } else {
            text(
                &info,
                "普通 WiFi · 连接后无需门户认证",
                &["secondary", "small"],
            );
        }

        let actions = row(&item, 8);
        actions.set_valign(gtk::Align::Center);

        // Explicit "自动重连" switch instead of cryptic refresh icon
        let auto_wrap = row(&actions, 6);
        auto_wrap.add_css_class("rule-auto-wrap");
        auto_wrap.set_valign(gtk::Align::Center);
        let auto_lbl = text(&auto_wrap, "自动重连", &["secondary", "tiny"]);
        auto_lbl.set_wrap(false);
        auto_lbl.set_valign(gtk::Align::Center);
        let auto_sw = gtk::Switch::new();
        auto_sw.set_active(auto);
        auto_sw.set_valign(gtk::Align::Center);
        auto_sw.update_property(&[gtk::accessible::Property::Label(&format!(
            "{ssid} 断开后自动重连"
        ))]);
        let id = wifi["id"].clone();
        let s = state.clone();
        let toggle_id = id.clone();
        auto_sw.connect_active_notify(move |sw| {
            let v = sw.is_active();
            let id = toggle_id.clone();
            mutate(&s, move |c| {
                for w in client::list(c, "wifiRules") {
                    if w["id"] == id {
                        w["autoConnect"] = json!(v);
                    }
                }
            });
        });
        auto_wrap.append(&auto_sw);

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
}

/// 添加账号弹窗：只需填写学号/密码/运营商，服务器地址默认收进高级选项。
pub(super) fn add_account_dialog(state: &Rc<RefCell<Ui>>) {
    let (d, b) = dialog_sized(state, "添加校园网账号", 440, 420);
    text(
        &b,
        "填写校园网登录信息，保存后即可用于自动认证。",
        &["secondary", "small"],
    );

    let user = entry_with_placeholder(&b, "学号 / 用户名", "", "请输入学号或校园网用户名");
    let pw = entry_with_placeholder(&b, "密码", "", "请输入校园网登录密码");
    pw.set_visibility(false);

    let isp_group = form_group(&b, "运营商");
    let values = ["campus", "cmcc", "cucc", "ctcc"];
    let isp = dropdown(&values.map(isp_label), "运营商", 0, false);
    isp_group.append(&isp);

    let adv = gtk::Expander::new(Some("高级选项（认证服务器地址）"));
    adv.add_css_class("adv-expander");
    let adv_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    adv_box.add_css_class("adv-body");
    let server = entry_with_placeholder(
        &adv_box,
        "登录服务器地址",
        DEFAULT_PORTAL_URL,
        DEFAULT_PORTAL_URL,
    );
    text(
        &adv_box,
        "天津科技大学校园网保持默认即可，一般无需修改。",
        &["secondary", "tiny"],
    );
    adv.set_child(Some(&adv_box));
    b.append(&adv);

    let err_lbl = text(&b, "", &["error-text", "small"]);
    err_lbl.set_visible(false);

    let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filler.set_vexpand(true);
    b.append(&filler);

    let actions = row(&b, 8);
    actions.add_css_class("dialog-actions");
    spacer(&actions);
    let cancel_d = d.clone();
    button(&actions, "取消", move || cancel_d.close());

    let submit = {
        let s = state.clone();
        let d = d.clone();
        let user = user.clone();
        let pw = pw.clone();
        let isp = isp.clone();
        let server = server.clone();
        let err_lbl = err_lbl.clone();
        Rc::new(move || {
            let username = user.text().trim().to_string();
            let secret = pw.text().to_string();
            let error = if username.is_empty() || secret.is_empty() {
                Some("请输入学号/用户名和密码")
            } else if s.borrow().config["accounts"]
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a["username"] == json!(username)))
            {
                Some("该用户名已存在，无需重复添加")
            } else {
                None
            };
            if let Some(msg) = error {
                err_lbl.set_text(msg);
                err_lbl.set_visible(true);
                return;
            }
            let server_url = server.text().trim().to_string();
            let server_url = if server_url.is_empty() {
                DEFAULT_PORTAL_URL.to_string()
            } else {
                server_url
            };
            let id = format!("account-{}", now_ms());
            let account = json!({
                "id": id,
                "name": username,
                "username": username,
                "serverUrl": server_url,
                "isp": values[isp.selected() as usize],
                "passwordEdit": { "action": "replace", "value": secret }
            });
            mutate(&s, move |c| {
                client::list(c, "accounts").push(account.clone());
                if c["currentAccountId"].is_null() {
                    c["currentAccountId"] = json!(id);
                }
            });
            d.close();
        })
    };

    let run = submit.clone();
    user.connect_activate(move |_| run());
    let run = submit.clone();
    pw.connect_activate(move |_| run());
    let run = submit.clone();
    button(&actions, "保存并添加", move || run());
    d.present();
}

/// 添加 WiFi 弹窗：默认自动选中当前账号，WiFi 密码/优先级/BSSID 收进高级选项。
pub(super) fn add_wifi_dialog(state: &Rc<RefCell<Ui>>, prefill: Option<Network>) {
    let accounts_list = state.borrow().config["accounts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let current_account_id = state.borrow().config["currentAccountId"]
        .as_str()
        .map(str::to_owned);

    let (d, b) = dialog_sized(state, "添加 WiFi 网络", 470, 520);
    text(
        &b,
        "选择要守护的 WiFi 名称和认证方式，高级参数保持默认即可使用。",
        &["secondary", "small"],
    );

    let pre_ssid = prefill
        .as_ref()
        .and_then(|n| n.ssid.as_deref())
        .unwrap_or("");
    let pre_sec = prefill
        .as_ref()
        .and_then(|n| n.security.as_deref())
        .unwrap_or("");
    // 不默认锁死单个 AP 的 BSSID，避免在多 AP 漫游校园网环境下换教室就失效；
    // 确有精确限定接入点需求时再由用户在高级选项手动填写。
    let pre_bssid = "";

    let ssid = entry_with_placeholder(&b, "WiFi 名称 (SSID)", pre_ssid, "例如：TUST");

    // Toggle 1: Requires portal authentication
    let auth_row = row(&b, 12);
    auth_row.add_css_class("dialog-switch-row");
    let auth_copy = column(&auth_row, 2, &[]);
    auth_copy.set_hexpand(true);
    auth_copy.set_valign(gtk::Align::Center);
    text(&auth_copy, "需要校园网认证", &["set-label"]);
    text(
        &auth_copy,
        "校园网保持开启；家庭 WiFi 或手机热点请关闭",
        &["set-desc"],
    );
    let auth_sw = gtk::Switch::new();
    auth_sw.set_active(true);
    auth_sw.set_valign(gtk::Align::Center);
    auth_sw.update_property(&[gtk::accessible::Property::Label("需要校园网认证")]);
    auth_row.append(&auth_sw);

    // Linked account selector (clearly visible dropdown with default pre-selected)
    let acct_box = column(&b, 6, &["form-group"]);
    text(&acct_box, "关联认证账号", &["form-label"]);
    let account_ids: Vec<String> = accounts_list
        .iter()
        .map(|a| a["id"].as_str().unwrap_or("").to_string())
        .collect();
    let account_dropdown: Option<gtk::DropDown> = if accounts_list.is_empty() {
        let warn = row(&acct_box, 10);
        warn.add_css_class("warning-box");
        let wtxt = text(
            &warn,
            "还没有可用的校园网账号，请先添加一个账号",
            &["small"],
        );
        wtxt.set_hexpand(true);
        wtxt.set_valign(gtk::Align::Center);
        let s = state.clone();
        let d_close = d.clone();
        let go_add = button(&warn, "先添加账号", move || {
            d_close.close();
            add_account_dialog(&s);
        });
        go_add.set_valign(gtk::Align::Center);
        None
    } else {
        let labels: Vec<String> = accounts_list
            .iter()
            .map(|a| {
                format!(
                    "{} · {}",
                    a["username"].as_str().unwrap_or(""),
                    isp_label(a["isp"].as_str().unwrap_or(""))
                )
            })
            .collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let default_idx = current_account_id
            .as_deref()
            .and_then(|cid| account_ids.iter().position(|id| id == cid))
            .unwrap_or(0) as u32;
        let dd = dropdown(&refs, "关联认证账号", default_idx, false);
        dd.set_hexpand(true);
        acct_box.append(&dd);
        Some(dd)
    };

    // Toggle 2: Auto reconnect
    let auto_row = row(&b, 12);
    auto_row.add_css_class("dialog-switch-row");
    let auto_copy = column(&auto_row, 2, &[]);
    auto_copy.set_hexpand(true);
    auto_copy.set_valign(gtk::Align::Center);
    text(&auto_copy, "断开后自动重连", &["set-label"]);
    text(
        &auto_copy,
        "WiFi 断开时自动按优先级尝试重新连接",
        &["set-desc"],
    );
    let auto_sw = gtk::Switch::new();
    auto_sw.set_active(true);
    auto_sw.set_valign(gtk::Align::Center);
    auto_sw.update_property(&[gtk::accessible::Property::Label("断开后自动重连")]);
    auto_row.append(&auto_sw);

    // Collapsible advanced section (auto-expanded only if scanned network is encrypted)
    let needs_wifi_password = !pre_sec.is_empty()
        && !pre_sec.eq_ignore_ascii_case("open")
        && !pre_sec.eq_ignore_ascii_case("none");
    let adv = gtk::Expander::new(Some("高级选项（WiFi 密码 / 优先级 / 接入点）"));
    adv.add_css_class("adv-expander");
    adv.set_expanded(needs_wifi_password);
    let adv_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    adv_box.add_css_class("adv-body");

    let pw = entry_with_placeholder(
        &adv_box,
        "WiFi 密码（仅加密网络需要）",
        "",
        "开放校园网留空即可；加密 WiFi 请填写密码",
    );
    pw.set_visibility(false);

    let pair = row(&adv_box, 12);
    pair.set_homogeneous(true);
    let prio_group = form_group(&pair, "优先级（1–99，越小越优先）");
    let priority = number_entry("10", "WiFi 优先级", "1–99", 5, 0.5);
    priority.set_hexpand(true);
    prio_group.append(&priority);

    let sec = entry_with_placeholder(&pair, "安全类型（留空自动）", pre_sec, "WPA2 / Open");
    let bssid = entry_with_placeholder(
        &adv_box,
        "BSSID（可选，限定指定接入点）",
        pre_bssid,
        "aa:bb:cc:dd:ee:ff",
    );
    adv.set_child(Some(&adv_box));
    b.append(&adv);

    let err_lbl = text(&b, "", &["error-text", "small"]);
    err_lbl.set_visible(false);

    let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filler.set_vexpand(true);
    b.append(&filler);

    let actions = row(&b, 8);
    actions.add_css_class("dialog-actions");
    spacer(&actions);
    let cancel_d = d.clone();
    button(&actions, "取消", move || cancel_d.close());

    let s = state.clone();
    let d_submit = d.clone();
    let auth_sw_submit = auth_sw.clone();
    let add_btn = button(&actions, "添加 WiFi", move || {
        let name = ssid.text().trim().to_string();
        let secret = pw.text().to_string();
        let typed = sec.text().trim().to_string();
        let resolved =
            if !secret.is_empty() && (typed.is_empty() || typed.eq_ignore_ascii_case("open")) {
                Some("WPA2".to_string())
            } else {
                Some(typed.clone()).filter(|t| !t.is_empty())
            };
        let ap = Some(bssid.text().trim().to_string()).filter(|b| !b.is_empty());
        let auth = auth_sw_submit.is_active();
        let selected_account = account_dropdown
            .as_ref()
            .and_then(|dd| account_ids.get(dd.selected() as usize))
            .cloned()
            .unwrap_or_default();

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
            Some("该 WiFi 已在守护列表中")
        } else if auth && selected_account.is_empty() {
            Some("需要校园网认证的 WiFi 请先添加账号")
        } else {
            None
        };
        if let Some(msg) = error {
            err_lbl.set_text(msg);
            err_lbl.set_visible(true);
            return;
        }

        let prio = priority
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or(10)
            .clamp(1, 99);
        let rule = json!({
            "id": format!("wifi-{}", now_ms()),
            "ssid": name,
            "passwordEdit": if secret.is_empty() { json!({"action":"clear"}) } else { json!({"action":"replace","value":secret}) },
            "security": resolved,
            "bssid": ap,
            "priority": prio,
            "autoConnect": auto_sw.is_active(),
            "requiresAuth": auth,
            "linkedAccountIds": if auth { vec![selected_account] } else { vec![] },
        });
        mutate(&s, move |c| client::list(c, "wifiRules").push(rule.clone()));
        d_submit.close();
    });

    // Dynamic visibility & sensitivity when toggling requiresAuth
    let has_accounts = !accounts_list.is_empty();
    add_btn.set_sensitive(has_accounts);
    let acct_box_ref = acct_box.clone();
    let add_btn_ref = add_btn.clone();
    auth_sw.connect_active_notify(move |sw| {
        let on = sw.is_active();
        acct_box_ref.set_visible(on);
        add_btn_ref.set_sensitive(!on || has_accounts);
    });

    d.present();
}

pub(super) fn account_editor(state: &Rc<RefCell<Ui>>, old: Value) {
    let (d, b) = dialog_sized(state, "编辑校园网账号", 460, 480);
    let user = entry(&b, "学号 / 用户名", old["username"].as_str().unwrap_or(""));
    let pw = entry_with_placeholder(&b, "新密码（留空则保留原密码）", "", "留空不修改密码");
    pw.set_visibility(false);
    let clear = check(&b, "清空已保存密码", false);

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

    let adv = gtk::Expander::new(Some("高级选项（显示名称 / 认证服务器）"));
    adv.add_css_class("adv-expander");
    let adv_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    adv_box.add_css_class("adv-body");
    let name = entry(&adv_box, "显示名称", old["name"].as_str().unwrap_or(""));
    let server = entry(
        &adv_box,
        "登录服务器地址",
        old["serverUrl"].as_str().unwrap_or(DEFAULT_PORTAL_URL),
    );
    adv.set_child(Some(&adv_box));
    b.append(&adv);

    let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filler.set_vexpand(true);
    b.append(&filler);

    let actions = row(&b, 8);
    actions.add_css_class("dialog-actions");
    let s = state.clone();
    let del_d = d.clone();
    let del_id = old["id"].clone();
    button(&actions, "删除账号", move || {
        remove_account(&s, del_id.clone());
        del_d.close();
    });
    spacer(&actions);
    let cancel_d = d.clone();
    button(&actions, "取消", move || cancel_d.close());
    let s = state.clone();
    let dialog = d.clone();
    let id = old["id"].clone();
    button(&actions, "保存", move || {
        let username = user.text().trim().to_string();
        let display_name = if name.text().trim().is_empty() {
            username.clone()
        } else {
            name.text().trim().to_string()
        };
        put_item(
            &s,
            "accounts",
            json!({
                "id": id,
                "name": display_name,
                "username": username,
                "serverUrl": server.text().trim(),
                "isp": values[isp.selected() as usize],
                "passwordEdit": password(&pw, &clear),
            }),
        );
        dialog.close();
    });
    d.present();
}

pub(super) fn wifi_editor(state: &Rc<RefCell<Ui>>, old: Value) {
    let (d, b) = dialog_sized(state, "编辑 WiFi 网络", 500, 580);
    let ssid = entry(&b, "WiFi 名称 (SSID)", old["ssid"].as_str().unwrap_or(""));

    let pair = row(&b, 12);
    pair.set_homogeneous(true);
    let prio_group = form_group(&pair, "优先级（1–99，越小越优先）");
    let priority = number_entry(
        &old["priority"].as_u64().unwrap_or(10).to_string(),
        "WiFi 优先级",
        "1–99",
        5,
        0.5,
    );
    priority.set_hexpand(true);
    prio_group.append(&priority);

    let auto = check(&b, "断开后自动重连", old["autoConnect"] == true);
    let auth = check(&b, "需要校园网认证", old["requiresAuth"] == true);

    let linked_group = form_group(&b, "关联账号（勾选参与认证的账号，右侧填尝试顺序）");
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
        let line = row(&linked_group, 12);
        let c = check(
            &line,
            &format!(
                "{} · {}",
                a["username"].as_str().unwrap_or("账号"),
                isp_label(a["isp"].as_str().unwrap_or(""))
            ),
            active,
        );
        c.set_hexpand(true);
        let order_val = old["linkedAccountIds"]
            .as_array()
            .and_then(|ids| ids.iter().position(|v| v == &json!(id)))
            .map(|p| p + 1)
            .unwrap_or(100);
        let order = number_entry(&order_val.to_string(), "账号认证顺序", "1–100", 4, 0.5);
        order.add_css_class("number-compact");
        line.append(&order);
        linked.push((id, c, order));
    }
    linked_group.set_visible(auth.is_active());
    let lg_ref = linked_group.clone();
    auth.connect_toggled(move |c| lg_ref.set_visible(c.is_active()));

    let adv = gtk::Expander::new(Some("高级选项（WiFi 密码 / 安全类型 / BSSID）"));
    adv.add_css_class("adv-expander");
    let adv_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    adv_box.add_css_class("adv-body");
    let pw = entry_with_placeholder(
        &adv_box,
        "WiFi 密码（留空则保留原密码）",
        "",
        "留空不修改密码",
    );
    pw.set_visibility(false);
    let clear = check(&adv_box, "清空密码（设为开放网络）", false);
    let sec = entry(
        &adv_box,
        "安全类型（留空自动识别）",
        old["security"].as_str().unwrap_or(""),
    );
    let bssid = entry(
        &adv_box,
        "BSSID（可选，限定接入点）",
        old["bssid"].as_str().unwrap_or(""),
    );
    adv.set_child(Some(&adv_box));
    b.append(&adv);

    let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filler.set_vexpand(true);
    b.append(&filler);

    let actions = row(&b, 8);
    actions.add_css_class("dialog-actions");
    let s = state.clone();
    let del_d = d.clone();
    let del_id = old["id"].clone();
    button(&actions, "删除网络", move || {
        let id = del_id.clone();
        mutate(&s, move |c| {
            c["wifiRules"]
                .as_array_mut()
                .unwrap()
                .retain(|w| w["id"] != id)
        });
        del_d.close();
    });
    spacer(&actions);
    let cancel_d = d.clone();
    button(&actions, "取消", move || cancel_d.close());
    let s = state.clone();
    let id = old["id"].clone();
    let dialog = d.clone();
    button(&actions, "保存", move || {
        let mut ids: Vec<_> = linked.iter().filter(|(_, c, _)| c.is_active()).collect();
        ids.sort_by_key(|(_, _, n)| n.text().trim().parse::<u64>().unwrap_or(100).clamp(1, 100));
        let prio = priority
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or(10)
            .clamp(1, 99);
        let value = json!({
            "id": id,
            "ssid": ssid.text().trim(),
            "passwordEdit": password(&pw, &clear),
            "security": if sec.text().is_empty() { Value::Null } else { json!(sec.text().as_str()) },
            "bssid": if bssid.text().is_empty() { Value::Null } else { json!(bssid.text().as_str()) },
            "priority": prio,
            "autoConnect": auto.is_active(),
            "requiresAuth": auth.is_active(),
            "linkedAccountIds": if auth.is_active() { ids.iter().map(|(id, _, _)| id).collect::<Vec<_>>() } else { vec![] },
        });
        put_item(&s, "wifiRules", value);
        dialog.close();
    });
    d.present();
}
