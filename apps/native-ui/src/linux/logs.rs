//! 日志页：筛选栏、游标分页虚拟列表与详情面板。

use super::*;

pub(super) fn level_label(level: &str) -> &str {
    match level {
        "info" => "信息",
        "success" => "成功",
        "warn" => "警告",
        "error" => "错误",
        "debug" => "调试",
        other => other,
    }
}
pub(super) fn format_time(ms: u64) -> String {
    glib::DateTime::from_unix_local((ms / 1000) as i64)
        .and_then(|t| t.format("%Y-%m-%d %H:%M:%S"))
        .map(|t| t.to_string())
        .unwrap_or_default()
}
pub(super) fn reload_logs(state: &Rc<RefCell<Ui>>) {
    let q = {
        let mut ui = state.borrow_mut();
        ui.query.cursor = None;
        ui.cursors.clear();
        ui.query.clone()
    };
    send(state, Command::Logs(q));
}
/// 游标分页的日志视图。
///
/// 筛选条件或 generation 变化时重建可见列表；加载下一页只向现有模型追加，
/// 不重新请求已经看过的记录。
pub(super) fn logs_page(state: &Rc<RefCell<Ui>>, body: &gtk::Box) {
    let heading = page_title(body, "运行日志");
    heading.set_spacing(14);
    let subtitle = text(
        &heading,
        "记录状态变化、认证与操作事件，保留最近 7 天（点击行查看详情）",
        &["page-subtitle"],
    );
    subtitle.set_wrap(false);
    subtitle.set_valign(gtk::Align::Center);
    spacer(&heading);
    let s = state.clone();
    let refresh = button(&heading, "刷新", move || reload_logs(&s));
    refresh.set_valign(gtk::Align::Center);
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("logs-card");
    panel.set_vexpand(true);
    body.append(&panel);
    let toolbar = row(&panel, 12);
    toolbar.add_css_class("logs-toolbar");
    let keyword = gtk::SearchEntry::new();
    keyword.set_placeholder_text(Some("搜索消息或详情"));
    keyword.update_property(&[gtk::accessible::Property::Label("搜索全部保留历史")]);
    keyword.set_text(&state.borrow().query.keyword);
    keyword.set_hexpand(true);
    keyword.set_valign(gtk::Align::Center);
    toolbar.append(&keyword);
    let source = gtk::Entry::new();
    source.set_placeholder_text(Some("全部来源"));
    source.update_property(&[gtk::accessible::Property::Label("来源")]);
    source.set_text(&state.borrow().query.source);
    source.set_width_chars(10);
    source.set_valign(gtk::Align::Center);
    toolbar.append(&source);
    let hours_initial = state
        .borrow()
        .query
        .start_time
        .map(|start| {
            ((now_ms().saturating_sub(start)) / 3_600_000)
                .clamp(1, 168)
                .to_string()
        })
        .unwrap_or_default();
    let hours = number_entry(&hours_initial, "最近小时", "最近小时", 8, 0.5);
    hours.set_tooltip_text(Some("最近小时（留空或 0 表示全部，最多 168）"));
    hours.set_valign(gtk::Align::Center);
    toolbar.append(&hours);
    let s = state.clone();
    let apply = {
        let keyword = keyword.clone();
        let source = source.clone();
        let hours = hours.clone();
        move || {
            let parsed_hours = hours.text().trim().parse::<u64>().unwrap_or(0).min(168);
            if parsed_hours > 0 {
                hours.set_text(&parsed_hours.to_string());
            } else if !hours.text().trim().is_empty() && hours.text().trim() != "0" {
                hours.set_text("");
            }
            let mut ui = s.borrow_mut();
            ui.query.keyword = keyword.text().to_string();
            ui.query.source = source.text().to_string();
            ui.query.start_time = if parsed_hours > 0 {
                Some(now_ms().saturating_sub(parsed_hours * 3_600_000))
            } else {
                None
            };
            drop(ui);
            reload_logs(&s);
        }
    };
    let apply = Rc::new(apply);
    let run = apply.clone();
    keyword.connect_activate(move |_| run());
    let run = apply.clone();
    source.connect_activate(move |_| run());
    let run = apply.clone();
    hours.connect_activate(move |_| run());
    let run = apply.clone();
    let filter = button(&toolbar, "筛选", move || run());
    filter.set_valign(gtk::Align::Center);
    let controls = row(&panel, 12);
    controls.add_css_class("logs-controls");
    let levels = row(&controls, 2);
    levels.add_css_class("seg");
    levels.set_valign(gtk::Align::Center);
    let current = state.borrow().query.level.clone();
    let mut first: Option<gtk::ToggleButton> = None;
    for value in ["", "info", "success", "warn", "error", "debug"] {
        let t = gtk::ToggleButton::with_label(if value.is_empty() {
            "全部"
        } else {
            level_label(value)
        });
        t.add_css_class("log-filter");
        t.set_group(first.as_ref());
        t.set_active(current == value || (value.is_empty() && current == "all"));
        let s = state.clone();
        t.connect_toggled(move |t| {
            if t.is_active() {
                s.borrow_mut().query.level = value.into();
                reload_logs(&s);
            }
        });
        levels.append(&t);
        first.get_or_insert(t);
    }
    spacer(&controls);
    let count = text(&controls, "", &["secondary", "small", "log-count"]);
    count.set_wrap(false);
    count.set_valign(gtk::Align::Center);
    let model = state.borrow().log_model.clone();
    let selection = gtk::SingleSelection::new(Some(model));
    selection.set_autoselect(false);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        // Four columns as in the prototype: time | level | source | message.
        let entry = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        entry.add_css_class("log-row");
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for class in ["log-time", "log-level", "log-source"] {
            let l = gtk::Label::new(None);
            l.set_xalign(0.0);
            l.add_css_class(class);
            meta.append(&l);
        }
        entry.append(&meta);
        let message = gtk::Label::new(None);
        message.set_xalign(0.0);
        message.set_ellipsize(gtk::pango::EllipsizeMode::End);
        message.set_hexpand(true);
        message.add_css_class("log-message");
        entry.append(&message);
        item.set_child(Some(&entry));
    });
    // A weak reference: the list lives inside `state.body`, so a strong one would form a cycle.
    let weak = Rc::downgrade(state);
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let (Some(entry), Some(s)) = (item.child().and_downcast::<gtk::Box>(), weak.upgrade())
        else {
            return;
        };
        let ui = s.borrow();
        let Some(log) = ui.log_entries.get(item.position() as usize) else {
            return;
        };
        let meta = entry.first_child().and_downcast::<gtk::Box>().unwrap();
        let time = meta.first_child().and_downcast::<gtk::Label>().unwrap();
        let level = time.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let source = level.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let message = meta.next_sibling().and_downcast::<gtk::Label>().unwrap();
        let kind = log["level"].as_str().unwrap_or("");
        time.set_text(&format_time(log["timestamp"].as_u64().unwrap_or(0)));
        level.set_text(level_label(kind));
        level.set_css_classes(&["log-level", &format!("level-{kind}")]);
        source.set_text(log["source"].as_str().unwrap_or("应用"));
        message.set_text(&log["message"].as_str().unwrap_or("").replace('\n', " "));
    });
    let list = gtk::ListView::new(Some(selection), Some(factory));
    list.add_css_class("log-list");
    list.set_single_click_activate(true);
    let s = state.clone();
    list.connect_activate(move |_, index| {
        let entry = s.borrow().log_entries.get(index as usize).cloned();
        if let Some(entry) = entry {
            log_detail(&s, &entry);
        }
    });
    let pane = gtk::Overlay::new();
    pane.set_vexpand(true);
    pane.set_child(Some(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .child(&list)
            .build(),
    ));
    let empty = gtk::Label::new(Some("正在读取日志…"));
    empty.add_css_class("logs-empty");
    empty.set_valign(gtk::Align::Center);
    empty.set_halign(gtk::Align::Center);
    empty.set_justify(gtk::Justification::Center);
    pane.add_overlay(&empty);
    panel.append(&pane);
    let footer = row(&panel, 12);
    footer.add_css_class("logs-footer");
    let s = state.clone();
    button(&footer, "上一页", move || {
        let mut ui = s.borrow_mut();
        if let Some(cursor) = ui.cursors.pop() {
            ui.query.cursor = cursor;
            let q = ui.query.clone();
            drop(ui);
            send(&s, Command::Logs(q));
        }
    });
    let s = state.clone();
    button(&footer, "下一页", move || {
        let mut ui = s.borrow_mut();
        if let Some(next) = ui.next.clone() {
            let old = ui.query.cursor.clone();
            ui.cursors.push(old);
            ui.query.cursor = Some(next);
            let q = ui.query.clone();
            drop(ui);
            send(&s, Command::Logs(q));
        }
    });
    spacer(&footer);
    let scope = dropdown(&["全部保留日志", "当前筛选结果"], "导出范围", 0, true);
    scope.set_tooltip_text(Some("导出范围"));
    footer.append(&scope);
    let format = dropdown(&["可读文本 LOG", "结构化 JSON"], "格式", 0, true);
    format.set_tooltip_text(Some("格式"));
    footer.append(&format);
    let s = state.clone();
    let export = button(&footer, "导出日志", move || {
        let query = if scope.selected() == 1 {
            let mut q = s.borrow().query.clone();
            q.cursor = None;
            q
        } else {
            LogQuery::default()
        };
        send(
            &s,
            Command::ExportLogs {
                query,
                format: (if format.selected() == 1 {
                    "json"
                } else {
                    "text"
                })
                .into(),
            },
        );
    });
    export.set_valign(gtk::Align::Center);
    let s = state.clone();
    let clear_button = button(&footer, "清除日志", move || {
        let (d, b) = dialog(&s, "清除日志");
        label(&b, "清空全部保留日志？此操作无法撤销。");
        let actions = row(&b, 8);
        let s = s.clone();
        let dialog = d.clone();
        let confirm = button(&actions, "确认清空", move || {
            send(&s, Command::ClearLogs);
            dialog.close();
        });
        confirm.add_css_class("danger");
        let dialog = d.clone();
        button(&actions, "取消", move || dialog.close());
        d.present();
    });
    clear_button.set_valign(gtk::Align::Center);
    {
        let mut ui = state.borrow_mut();
        ui.log_count = count;
        ui.log_empty = empty;
    }
    log_status(state, None);
    send(state, Command::Logs(state.borrow().query.clone()));
}
pub(super) fn log_status(state: &Rc<RefCell<Ui>>, total: Option<u64>) {
    let ui = state.borrow();
    let loaded = ui.log_entries.len() as u64;
    if let Some(total) = total {
        ui.log_count
            .set_text(&format!("共 {} 条，已加载 {loaded} 条", total.max(loaded)));
    }
    let filtered = !ui.query.keyword.is_empty()
        || !ui.query.source.is_empty()
        || ui.query.start_time.is_some()
        || !(ui.query.level.is_empty() || ui.query.level == "all");
    ui.log_empty.set_visible(loaded == 0);
    if total.is_some() {
        ui.log_empty.set_text(if filtered {
            "没有匹配的日志"
        } else {
            "暂无日志记录\n记录会在连接、认证或设置变更后显示"
        });
    }
}
pub(super) fn log_detail(state: &Rc<RefCell<Ui>>, entry: &Value) {
    let (d, b) = dialog(state, "日志详情");
    let kind = entry["level"].as_str().unwrap_or("");
    let level = text(
        &b,
        level_label(kind),
        &["log-level", &format!("level-{kind}")],
    );
    level.set_halign(gtk::Align::Start);
    text(
        &b,
        &format_time(entry["timestamp"].as_u64().unwrap_or(0)),
        &["secondary", "mono"],
    );
    text(
        &b,
        entry["source"].as_str().unwrap_or("应用"),
        &["secondary"],
    );
    let detail = format!(
        "{}{}",
        entry["message"].as_str().unwrap_or(""),
        if entry["data"].is_null() {
            String::new()
        } else {
            format!(
                "\n\n{}",
                serde_json::to_string_pretty(&entry["data"]).unwrap_or_default()
            )
        }
    );
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.add_css_class("log-detail");
    view.buffer().set_text(&detail);
    b.append(&view);
    let actions = row(&b, 8);
    let window = d.clone();
    button(&actions, "复制详情", move || {
        window.clipboard().set_text(&detail);
    });
    d.present();
}
