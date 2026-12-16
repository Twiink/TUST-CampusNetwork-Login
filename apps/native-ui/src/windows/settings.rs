#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 设置页与原生编辑表单。

use super::*;
use settings_dialog::Section::{Accounts, Advanced, Always};

const PORTAL_URL: &str = "http://10.10.102.50:801";
const PROVIDERS: [&str; 4] = ["campus", "cmcc", "cucc", "ctcc"];
const INSET: i32 = 16;
const RIGHT: i32 = CW - INSET;
const INNER: i32 = RIGHT - INSET;
const CELL: i32 = (INNER - 24) / 2;

unsafe fn card_title(h: HWND, top: i32, title: &str) -> i32 {
    label(
        h,
        0,
        (INSET, top + 10, INNER, 30),
        title,
        single(Font::Strong, Ink::Text),
    );
    top + 48
}

pub(super) unsafe fn settings_page(h: HWND) {
    let (config, current) = {
        let s = ui();
        (s.config.clone(), network(&s.state))
    };
    if config.is_null() {
        para(h, 0, 8, CW, "加载中…", look(Font::Normal, Ink::Text));
        return;
    }
    let settings = &config["settings"];
    let mut y = pause_banner(h, 8, &config);
    y = setup_guide(h, y, &config, &current);
    y = accounts(h, y, &config) + 14;
    y = wifis(h, y, &config, current) + 14;

    let general = surface(0, y, CW, 0, Surface::Field);
    y = card_title(h, y, "通用设置");
    let switches = [
        ("autoLaunch", "开机自动启动", "登录系统时自动启动 NetMate"),
        ("enableHeartbeat", "启用心跳检测", "按间隔探测网络连通性"),
        ("autoReconnect", "断线自动重连", "认证失效时自动重登"),
        (
            "startupAutoConnect",
            "启动时自动连接",
            "未连接 WiFi 时按优先级连接",
        ),
        (
            "keepCurrentConnection",
            "保持当前连接",
            "启动时保留已连接的其他 WiFi",
        ),
        ("autoUpdate", "自动检查更新", "启动后自动检查新版本"),
    ];
    for pair in switches.chunks(2) {
        let row = y;
        for (col, &(key, title, detail)) in pair.iter().enumerate() {
            y = y.max(toggle_row(
                h,
                INSET + col as i32 * (CELL + 24),
                row,
                CELL,
                title,
                detail,
                settings[key] == true,
                move |_, value| mutate(move |c| c["settings"][key] = json!(value)),
            ));
        }
    }
    set_bottom(general, y + 12);

    let timing = surface(0, y + 26, CW, 0, Surface::Field);
    y = card_title(h, y + 26, "检测与重连参数");
    let mut index = 0;
    for ((id, key, min, max), (title, detail, unit)) in NUMBERS.into_iter().zip([
        ("心跳检测间隔", "5–300 秒", "秒"),
        ("连续失败阈值", "达到阈值后重新认证", "次"),
        ("单网络尝试次数", "单个 WiFi 最多尝试 1–10 次", "次"),
        ("重连冷却时长", "0 分钟表示不冷却", "分钟"),
    ]) {
        if key.starts_with("heartbeat") && settings["enableHeartbeat"] != true {
            continue;
        }
        let x = INSET + (index % 2) * (CELL + 24);
        let row = y + (index / 2) * 62;
        label(
            h,
            0,
            (x, row + 10, CELL - 124, 22),
            title,
            single(Font::Medium, Ink::Text),
        );
        label(
            h,
            0,
            (x, row + 34, CELL - 124, 18),
            detail,
            single(Font::Small, Ink::Secondary),
        );
        let value = settings[key].as_u64().unwrap_or(min).clamp(min, max);
        anchor_at(h, (x + CELL - 108, row + 10, 72, 2), title);
        field(
            h,
            id,
            (x + CELL - 108, row + 13, 72, 36),
            &draft(key, &value.to_string()),
            &format!("{min}–{max}"),
            Some(key),
            (ES_NUMBER | ES_CENTER) as u32,
        );
        label(
            h,
            0,
            (x + CELL - 30, row + 21, 30, 22),
            unit,
            single(Font::Small, Ink::Secondary),
        );
        hairline(x, row + 61, CELL);
        index += 1;
    }
    y += (index / 2) * 62 + 12;
    set_bottom(timing, y);

    let notices = surface(0, y + 14, CW, 0, Surface::Field);
    y = card_title(h, y + 14, "通知设置");
    let options = [
        ("wifiDisconnected", "WiFi 断开"),
        ("reconnectSuccess", "自动重连成功"),
        ("reconnectFailed", "自动重连全部失败"),
        ("authRecovered", "认证恢复成功"),
    ];
    for pair in options.chunks(2) {
        let row = y;
        for (col, &(key, title)) in pair.iter().enumerate() {
            y = y.max(toggle_row(
                h,
                INSET + col as i32 * (CELL + 24),
                row,
                CELL,
                title,
                "",
                settings["notificationSettings"][key] != false,
                move |_, value| {
                    mutate(move |c| c["settings"]["notificationSettings"][key] = json!(value))
                },
            ));
        }
    }
    set_bottom(notices, y + 12);
}

pub(super) fn save_numbers() {
    let changes = std::mem::take(&mut ui().number_edits);
    if !changes.is_empty() {
        mutate(move |c| {
            for (key, value) in &changes {
                c["settings"][*key] = json!(value);
            }
        });
    }
}

unsafe fn setup_guide(h: HWND, y: i32, config: &Value, current: &Network) -> i32 {
    let account = config["accounts"]
        .as_array()
        .is_some_and(|items| !items.is_empty());
    let wifi = config["wifiRules"]
        .as_array()
        .is_some_and(|items| !items.is_empty());
    if account && wifi {
        return y;
    }

    surface(0, y, CW, 94, Surface::Field);
    let row = card_title(h, y, "首次配置") - 2;
    for (x, done, label_text) in [
        (
            INSET,
            account,
            if account {
                "校园网账号已就绪"
            } else {
                "添加校园网账号"
            },
        ),
        (
            RIGHT - CELL,
            wifi,
            if wifi {
                "守护 WiFi 已添加"
            } else {
                "添加需要守护的 WiFi"
            },
        ),
    ] {
        label(
            h,
            0,
            (x, row + 4, CELL - 92, 24),
            label_text,
            single(Font::Medium, if done { Ink::Ok } else { Ink::Secondary }),
        );
        if !done {
            let current = current.clone();
            click(
                h,
                (x + CELL - 86, row, 86, 32),
                "去添加",
                Btn::Normal,
                move |h| {
                    if x == INSET {
                        account_dialog(h, None);
                    } else {
                        wifi_dialog(h, None, Some(&current));
                    }
                },
            );
        }
    }
    y + 108
}

unsafe fn accounts(h: HWND, y: i32, config: &Value) -> i32 {
    let card = surface(0, y, CW, 0, Surface::Field);
    anchor_at(h, (INSET, y, 1, 1), "账号配置");
    let mut top = card_title(h, y, "校园网账号");
    click(
        h,
        (RIGHT - 100, y + 8, 100, 32),
        "添加账号",
        Btn::Normal,
        |h| account_dialog(h, None),
    );
    let list = config["accounts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if list.is_empty() {
        top = para(
            h,
            INSET,
            top,
            INNER,
            "添加学号和密码后，连接校园网时可自动认证。",
            look(Font::Small, Ink::Secondary),
        ) + 8;
    }
    for account in list {
        let current = config["currentAccountId"] == account["id"];
        let username = account["username"].as_str().unwrap_or("");
        let id = account["id"].clone();
        hairline(INSET, top, INNER);
        label(
            h,
            0,
            (INSET, top + 16, 24, 24),
            "",
            Look {
                shape: Shape::Mini(current),
                ..Default::default()
            },
        );
        label(
            h,
            0,
            (INSET + 34, top + 9, INNER - 290, 22),
            username,
            single(Font::Strong, Ink::Text),
        );
        let mut details = vec![isp_label(account["isp"].as_str().unwrap_or(""))];
        details.extend(account["serverUrl"].as_str().filter(|url| !url.is_empty()));
        label(
            h,
            0,
            (INSET + 34, top + 33, INNER - 290, 20),
            &details.join(" · "),
            single(Font::Small, Ink::Secondary),
        );

        let row = top + 12;
        if current {
            label(
                h,
                0,
                (RIGHT - 242, row + 6, 100, 22),
                "默认账号",
                centered(Font::Small, Ink::Ok),
            );
        } else {
            let id = id.clone();
            click(
                h,
                (RIGHT - 242, row, 100, 34),
                "设为默认",
                Btn::Normal,
                move |_| {
                    let id = id.clone();
                    mutate(move |c| c["currentAccountId"] = id.clone());
                },
            );
        }
        let account = account.clone();
        click(
            h,
            (RIGHT - 136, row, 64, 34),
            "编辑",
            Btn::Normal,
            move |h| account_dialog(h, Some(&account)),
        );
        click(
            h,
            (RIGHT - 64, row, 64, 34),
            "删除",
            Btn::Danger,
            move |_| remove_account(id.clone()),
        );
        top += 58;
    }
    set_bottom(card, top + 10);
    top + 10
}

unsafe fn nearby(h: HWND, y: i32, config: &Value, scan: &[Value]) -> i32 {
    let grouped = client::group_scans(scan);
    let panel = surface(INSET, y, INNER, 0, Surface::Field);
    let title = if grouped.is_empty() {
        "未发现附近 WiFi".to_string()
    } else {
        format!("附近 WiFi（共 {} 个）", grouped.len())
    };
    label(
        h,
        0,
        (INSET + 12, y + 10, INNER - 108, 22),
        &title,
        single(Font::Strong, Ink::Text),
    );
    click(h, (RIGHT - 74, y + 6, 62, 30), "收起", Btn::Quiet, |h| {
        ui().scan = Value::Null;
        render(h);
    });
    let mut top = y + 42;
    if grouped.is_empty() {
        top = para(
            h,
            INSET + 12,
            top,
            INNER - 24,
            "请确认无线网络已开启，或手动添加 WiFi。",
            look(Font::Small, Ink::Secondary),
        ) + 6;
    }
    for group in grouped {
        let representative = &group[0];
        let ssid = representative.ssid.as_deref().unwrap_or("");
        let saved = group
            .iter()
            .find_map(|network| current_rule(config, network));
        let mut details = Vec::new();
        if let Some(rssi) = representative.rssi {
            details.push(format!("信号 {}%", ((rssi + 100) * 100 / 60).clamp(0, 100)));
        }
        details.extend(representative.security.clone());
        if group.len() > 1 {
            details.push(format!("{} 个接入点", group.len()));
        }
        if saved.is_some() {
            details.push("已添加".into());
        }

        hairline(INSET + 12, top, INNER - 24);
        label(
            h,
            0,
            (INSET + 12, top + 6, INNER - 118, 22),
            ssid,
            single(Font::Medium, Ink::Text),
        );
        label(
            h,
            0,
            (INSET + 12, top + 27, INNER - 118, 18),
            &details.join(" · "),
            single(Font::Small, Ink::Secondary),
        );
        let pos = (RIGHT - 74, top + 9, 62, 32);
        if let Some(saved) = saved {
            let id = json!(saved.id);
            click(h, pos, "编辑", Btn::Normal, move |h| {
                let item = ui().config["wifiRules"]
                    .as_array()
                    .and_then(|rules| rules.iter().find(|item| item["id"] == id).cloned());
                if let Some(item) = item {
                    wifi_dialog(h, Some(&item), None);
                }
            });
        } else {
            let representative = representative.clone();
            click(h, pos, "添加", Btn::Normal, move |h| {
                wifi_dialog(h, None, Some(&representative))
            });
        }
        top += 50;
    }
    set_bottom(panel, top + 6);
    top + 14
}

unsafe fn wifis(h: HWND, y: i32, config: &Value, current: Network) -> i32 {
    let (scanning, scan) = {
        let ui = ui();
        (ui.scanning, ui.scan.clone())
    };
    let card = surface(0, y, CW, 0, Surface::Field);
    let mut top = card_title(h, y, "WiFi 网络");
    click(
        h,
        (RIGHT - 100, y + 8, 100, 32),
        "添加 WiFi",
        Btn::Normal,
        |h| wifi_dialog(h, None, None),
    );
    button(
        h,
        (RIGHT - 232, y + 8, 124, 32),
        if scanning {
            "扫描中…"
        } else {
            "扫描附近 WiFi"
        },
        Btn::Normal,
        Some(act(|h| {
            if send(Command::Scan) {
                ui().scanning = true;
                render(h);
            }
        })),
        scanning,
    );
    if let Some(ssid) = current.ssid.as_deref().filter(|ssid| !ssid.is_empty())
        && current_rule(config, &current).is_none()
    {
        surface(INSET, top, INNER, 48, Surface::Banner);
        label(
            h,
            0,
            (INSET + 12, top + 12, INNER - 172, 24),
            &format!("当前已连接「{ssid}」，尚未加入守护列表"),
            single(Font::Medium, Ink::Text),
        );
        click(
            h,
            (RIGHT - 146, top + 8, 134, 32),
            "一键添加此 WiFi",
            Btn::Normal,
            move |h| wifi_dialog(h, None, Some(&current)),
        );
        top += 58;
    }
    if let Some(scan) = scan.as_array() {
        top = nearby(h, top, config, scan);
    }

    let mut list: Vec<_> = config["wifiRules"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    list.sort_by_key(|item| item["priority"].as_u64().unwrap_or(10));
    if list.is_empty() {
        top = para(
            h,
            INSET,
            top,
            INNER,
            "暂无已配置的 WiFi 网络",
            look(Font::Small, Ink::Secondary),
        ) + 8;
    }
    for rule in list {
        let ssid = rule["ssid"].as_str().unwrap_or("");
        let id = rule["id"].clone();
        let auth = rule["requiresAuth"] == true;
        let auto = rule["autoConnect"] == true;
        let priority = rule["priority"].as_u64().unwrap_or(10);
        hairline(INSET, top, INNER);
        label(
            h,
            0,
            (INSET, top + 10, INNER - 382, 22),
            ssid,
            single(Font::Strong, Ink::Text),
        );
        let mut details = vec![
            if auth {
                "需要认证".into()
            } else {
                "免认证".into()
            },
            format!("优先级 {priority}"),
        ];
        if auth {
            let names: Vec<_> = rule["linkedAccountIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| {
                    config["accounts"]
                        .as_array()?
                        .iter()
                        .find(|a| &a["id"] == id)
                })
                .filter_map(|account| account["username"].as_str())
                .collect();
            details.push(if names.is_empty() {
                "未关联账号".into()
            } else {
                format!("关联账号：{}", names.join("、"))
            });
        }
        label(
            h,
            0,
            (INSET, top + 34, INNER - 382, 20),
            &details.join(" · "),
            single(Font::Small, Ink::Secondary),
        );

        let row = top + 13;
        let edit_id = id.clone();
        click(
            h,
            (RIGHT - 326, row, 110, 34),
            if auto {
                "自动重连 · 开"
            } else {
                "自动重连 · 关"
            },
            Btn::Choice(auto),
            move |_| {
                let id = edit_id.clone();
                mutate(move |config| {
                    for item in client::list(config, "wifiRules") {
                        if item["id"] == id {
                            item["autoConnect"] = json!(item["autoConnect"] != true);
                        }
                    }
                });
            },
        );
        let connect = id.as_str().unwrap_or("").to_string();
        click(
            h,
            (RIGHT - 208, row, 64, 34),
            "连接",
            Btn::Normal,
            move |_| {
                send(Command::Connect {
                    id: connect.clone(),
                });
            },
        );
        let rule = rule.clone();
        click(
            h,
            (RIGHT - 136, row, 64, 34),
            "编辑",
            Btn::Normal,
            move |h| wifi_dialog(h, Some(&rule), None),
        );
        click(
            h,
            (RIGHT - 64, row, 64, 34),
            "删除",
            Btn::Danger,
            move |_| remove_wifi(id.clone()),
        );
        top += 58;
    }
    set_bottom(card, top + 10);
    top + 10
}

unsafe fn selected(h: HWND, id: u16) -> Option<usize> {
    let control = GetDlgItem(Some(h), id as i32).ok()?;
    usize::try_from(SendMessageW(control, CB_GETCURSEL, None, None).0).ok()
}

fn secret_edit(secret: String, clear: bool) -> Value {
    if clear {
        json!({"action": "clear"})
    } else if secret.is_empty() {
        json!({"action": "keep"})
    } else {
        json!({"action": "replace", "value": secret})
    }
}

unsafe fn account_dialog(owner: HWND, previous: Option<&Value>) {
    const USERNAME: u16 = 200;
    const SECRET: u16 = 201;
    const ISP: u16 = 202;
    const NAME: u16 = 203;
    const SERVER: u16 = 204;
    const CLEAR: u16 = 205;

    let adding = previous.is_none();
    let old = previous.unwrap_or(&Value::Null);
    let id = old["id"]
        .as_str()
        .map_or_else(|| format!("account-{}", now_ms()), str::to_owned);
    let providers = PROVIDERS.map(|value| isp_label(value).to_string());
    let provider = PROVIDERS
        .iter()
        .position(|value| Some(*value) == old["isp"].as_str())
        .unwrap_or(0);
    let item = settings_dialog::show(
        owner,
        if adding {
            "添加校园网账号"
        } else {
            "编辑校园网账号"
        },
        if adding { "保存并添加" } else { "保存" },
        |form| {
            form.field(
                Always,
                USERNAME,
                "学号 / 用户名",
                old["username"].as_str().unwrap_or(""),
                0,
            );
            form.field(
                Always,
                SECRET,
                if adding {
                    "密码"
                } else {
                    "新密码（留空保留原密码）"
                },
                "",
                ES_PASSWORD as u32,
            );
            form.select(Always, ISP, "运营商", &providers, provider);
            form.advanced(false);
            if !adding {
                form.field(
                    Advanced,
                    NAME,
                    "显示名称",
                    old["name"].as_str().unwrap_or(""),
                    0,
                );
            }
            form.field(
                Advanced,
                SERVER,
                "登录服务器地址",
                old["serverUrl"].as_str().unwrap_or(PORTAL_URL),
                0,
            );
            if !adding {
                form.check(Advanced, CLEAR, "清空已保存密码", false);
            }
        },
        |h| {
            let username = text(h, USERNAME);
            let username = username.trim();
            let secret = text(h, SECRET);
            if username.is_empty() || (adding && secret.is_empty()) {
                return Err("请输入学号 / 用户名和密码");
            }
            if ui().config["accounts"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["id"] != id && item["username"] == username)
            }) {
                return Err("该用户名已存在");
            }
            let name = text(h, NAME);
            let server = text(h, SERVER);
            let provider = selected(h, ISP)
                .and_then(|i| PROVIDERS.get(i))
                .unwrap_or(&PROVIDERS[0]);
            Ok(json!({
                "id": id,
                "name": nonblank(&name).unwrap_or(username),
                "username": username,
                "serverUrl": nonblank(&server).unwrap_or(PORTAL_URL),
                "isp": provider,
                "passwordEdit": secret_edit(secret, checked(h, CLEAR)),
            }))
        },
    );
    if let Some(item) = item {
        if adding {
            mutate(move |config| {
                client::list(config, "accounts").push(item.clone());
                if config["currentAccountId"].is_null() {
                    config["currentAccountId"] = item["id"].clone();
                }
            });
        } else {
            put_item("accounts", item);
        }
    }
}

fn nonblank(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

unsafe fn wifi_dialog(owner: HWND, previous: Option<&Value>, prefill: Option<&Network>) {
    const SSID: u16 = 200;
    const AUTH: u16 = 201;
    const DEFAULT_ACCOUNT: u16 = 202;
    const AUTO: u16 = 203;
    const PRIORITY: u16 = 204;
    const SECURITY: u16 = 205;
    const BSSID: u16 = 206;
    const SECRET: u16 = 207;
    const CLEAR: u16 = 208;
    const FIRST_ACCOUNT: u16 = 300;

    let adding = previous.is_none();
    let old = previous.unwrap_or(&Value::Null);
    let id = old["id"]
        .as_str()
        .map_or_else(|| format!("wifi-{}", now_ms()), str::to_owned);
    let config = ui().config.clone();
    let accounts = config["accounts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let account_ids: Vec<_> = accounts
        .iter()
        .map(|a| a["id"].as_str().unwrap_or(""))
        .collect();
    let titles: Vec<_> = accounts
        .iter()
        .map(|account| {
            format!(
                "{} · {}",
                account["username"].as_str().unwrap_or(""),
                isp_label(account["isp"].as_str().unwrap_or(""))
            )
        })
        .collect();
    let current = account_ids
        .iter()
        .position(|id| config["currentAccountId"] == *id)
        .unwrap_or(0);
    let linked = old["linkedAccountIds"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let initial_ssid = old["ssid"]
        .as_str()
        .or_else(|| prefill.and_then(|n| n.ssid.as_deref()))
        .unwrap_or("");
    let initial_sec = old["security"]
        .as_str()
        .or_else(|| prefill.and_then(|n| n.security.as_deref()))
        .unwrap_or("");
    let encrypted = prefill.is_some()
        && !initial_sec.is_empty()
        && netmate_ipc::security(initial_sec) != "open";

    let item = settings_dialog::show(
        owner,
        if adding {
            "添加 WiFi 网络"
        } else {
            "编辑 WiFi 网络"
        },
        if adding { "添加 WiFi" } else { "保存" },
        |form| {
            form.field(Always, SSID, "WiFi 名称 (SSID)", initial_ssid, 0);
            form.auth(AUTH, adding || old["requiresAuth"] == true);
            if accounts.is_empty() {
                form.note(Accounts, "还没有可用的校园网账号，可在配置设置中添加。");
            } else if adding {
                form.select(Accounts, DEFAULT_ACCOUNT, "关联认证账号", &titles, current);
            } else {
                form.note(Accounts, "勾选参与认证的账号，右侧填尝试顺序");
                for (index, (title, id)) in titles.iter().zip(&account_ids).enumerate() {
                    let order = linked.iter().position(|value| value == *id);
                    form.ordered_account(
                        FIRST_ACCOUNT + index as u16 * 2,
                        title,
                        order.is_some(),
                        order.map_or(100, |n| n + 1),
                    );
                }
            }
            form.check(
                Always,
                AUTO,
                "断开后自动重连",
                adding || old["autoConnect"] == true,
            );
            let rank = old["priority"].as_u64().unwrap_or(10).to_string();
            if adding {
                form.advanced(encrypted);
            }
            form.field(
                if adding { Advanced } else { Always },
                PRIORITY,
                "优先级（1–99，越小越优先）",
                &rank,
                (ES_NUMBER | ES_CENTER) as u32,
            );
            if !adding {
                form.advanced(false);
            }
            form.field(
                Advanced,
                SECURITY,
                "安全类型（留空自动识别）",
                initial_sec,
                0,
            );
            form.field(
                Advanced,
                BSSID,
                "BSSID（可选，限定接入点）",
                old["bssid"].as_str().unwrap_or(""),
                0,
            );
            form.field(
                Advanced,
                SECRET,
                if adding {
                    "WiFi 密码（开放网络可留空）"
                } else {
                    "WiFi 密码（留空保留原密码）"
                },
                "",
                ES_PASSWORD as u32,
            );
            if !adding {
                form.check(Advanced, CLEAR, "清空已保存密码", false);
            }
        },
        |h| {
            let ssid = text(h, SSID);
            let ssid = ssid.trim();
            if ssid.is_empty() {
                return Err("请输入 WiFi 名称");
            }
            let priority = text(h, PRIORITY);
            let Ok(rank @ 1..=99) = priority.trim().parse::<u64>() else {
                return Err("优先级需为 1–99");
            };
            let typed = text(h, SECURITY);
            let ap = text(h, BSSID);
            let ap = nonblank(&ap);
            let secret = text(h, SECRET);
            let security = if adding
                && !secret.is_empty()
                && nonblank(&typed).is_none_or(|t| netmate_ipc::security(t) == "open")
            {
                Some("WPA2")
            } else {
                nonblank(&typed)
            };
            let auth = checked(h, AUTH);
            let linked: Vec<&str> = if !auth {
                Vec::new()
            } else if adding {
                selected(h, DEFAULT_ACCOUNT)
                    .and_then(|i| account_ids.get(i).copied())
                    .into_iter()
                    .collect()
            } else {
                let mut chosen = Vec::new();
                for (index, id) in account_ids.iter().enumerate() {
                    let control = FIRST_ACCOUNT + index as u16 * 2;
                    if checked(h, control) {
                        let order = text(h, control + 1)
                            .trim()
                            .parse::<u64>()
                            .unwrap_or(100)
                            .clamp(1, 100);
                        chosen.push((*id, order));
                    }
                }
                chosen.sort_by_key(|(_, order)| *order);
                chosen.into_iter().map(|(id, _)| id).collect()
            };
            if adding && auth && linked.is_empty() {
                return Err("需要校园网认证的 WiFi 请先添加账号");
            }
            let identity = if nonblank(&typed).is_none() && ap.is_none() {
                None
            } else {
                security
            };
            if adding
                && ui().config["wifiRules"].as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|item| same_identity(item, ssid, identity, ap))
                })
            {
                return Err("该 WiFi 已在守护列表中");
            }

            let clear = (adding && secret.is_empty()) || checked(h, CLEAR);
            Ok(json!({
                "id": id, "ssid": ssid, "priority": rank, "requiresAuth": auth,
                "autoConnect": checked(h, AUTO), "security": security, "bssid": ap,
                "linkedAccountIds": linked, "passwordEdit": secret_edit(secret, clear),
            }))
        },
    );
    if let Some(item) = item {
        put_item("wifiRules", item);
    }
}
