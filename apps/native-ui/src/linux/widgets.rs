//! Linux GTK4 通用控件工厂、草稿辅助、对话框与配置辅助函数。

use super::*;

pub(super) fn clear(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}
pub(super) fn label(box_: &gtk::Box, text: &str) {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(true);
    box_.append(&l);
}
/// A wrapped, left-aligned label with the given style classes.
pub(super) fn text(parent: &gtk::Box, value: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(value));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_css_classes(classes);
    parent.append(&l);
    l
}
pub(super) fn centered(parent: &gtk::Box, value: &str, classes: &[&str]) -> gtk::Label {
    let l = text(parent, value, classes);
    l.set_xalign(0.5);
    l.set_justify(gtk::Justification::Center);
    l
}
pub(super) fn button(box_: &gtk::Box, text: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    if matches!(
        text,
        "立即连接"
            | "保存"
            | "保存并添加"
            | "添加认证账号"
            | "添加 WiFi"
            | "一键添加此 WiFi"
            | "立即添加账号"
            | "保存并添加账号"
            | "恢复自动认证"
            | "下载更新"
            | "立即安装"
    ) {
        b.add_css_class("primary");
    }
    if text.contains("删除") || text == "断开连接" || text == "清除日志" {
        b.add_css_class("danger");
    }
    b.connect_clicked(move |_| f());
    box_.append(&b);
    b
}
pub(super) fn icon_button(
    parent: &gtk::Box,
    icon: &str,
    name: &str,
    f: impl Fn() + 'static,
) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(name));
    b.update_property(&[gtk::accessible::Property::Label(name)]);
    b.connect_clicked(move |_| f());
    parent.append(&b);
    b
}
pub(super) fn row(parent: &gtk::Box, spacing: i32) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, spacing);
    parent.append(&r);
    r
}
pub(super) fn column(parent: &gtk::Box, spacing: i32, classes: &[&str]) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    c.set_css_classes(classes);
    parent.append(&c);
    c
}
pub(super) fn spacer(parent: &gtk::Box) {
    let s = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    s.set_hexpand(true);
    parent.append(&s);
}
/// A plain section: an optional heading over an ink rule, then its rows. No card container.
pub(super) fn card(parent: &gtk::Box, title: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("sec");
    if !title.is_empty() {
        let heading = gtk::Label::new(Some(title));
        heading.set_xalign(0.0);
        heading.add_css_class("sec-title");
        card.append(&heading);
    }
    parent.append(&card);
    card
}
pub(super) fn badge(parent: &gtk::Box, value: &str, classes: &[&str]) -> gtk::Label {
    let b = gtk::Label::new(Some(value));
    b.add_css_class("badge");
    for class in classes {
        b.add_css_class(class);
    }
    b.set_valign(gtk::Align::Center);
    parent.append(&b);
    b
}
/// A `gtk::DropDown` styled like an input (`.select` in netmate.css); `up` opens the list above,
/// for the controls at the bottom of the logs page. Keyboard handling is GTK's own.
pub(super) fn dropdown(items: &[&str], name: &str, selected: u32, up: bool) -> gtk::DropDown {
    let d = gtk::DropDown::from_strings(items);
    d.add_css_class("select");
    d.set_selected(selected);
    d.update_property(&[gtk::accessible::Property::Label(name)]);
    if up {
        d.add_css_class("up");
        let mut child = d.first_child();
        while let Some(widget) = child {
            if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
                popover.set_position(gtk::PositionType::Top);
            }
            child = widget.next_sibling();
        }
    }
    d
}
pub(super) fn page_title(body: &gtk::Box, title: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("page-title-row");
    let l = gtk::Label::new(Some(title));
    l.set_xalign(0.0);
    l.add_css_class("page-title");
    row.append(&l);
    body.append(&row);
    row
}
pub(super) fn isp_label(isp: &str) -> &str {
    match isp {
        "campus" => "校园网",
        "cmcc" => "中国移动",
        "cucc" => "中国联通",
        "ctcc" => "中国电信",
        other => other,
    }
}
pub(super) fn rules(config: &Value) -> Vec<WifiRule> {
    serde_json::from_value(config["wifiRules"].clone()).unwrap_or_default()
}
pub(super) fn network(snapshot: &Value) -> Network {
    serde_json::from_value(snapshot["network"].clone()).unwrap_or_default()
}
/// The same rule the agent applies: the most specific matching identity wins.
pub(super) fn current_rule(config: &Value, n: &Network) -> Option<WifiRule> {
    rules(config)
        .into_iter()
        .filter(|w| n.matches(w))
        .max_by_key(|w| usize::from(w.bssid.is_some()) + usize::from(w.security.is_some()))
}
/// resolveLoginAccounts: linked accounts in order, else the preferred account.
pub(super) fn login_accounts(config: &Value, n: &Network, rule: Option<&WifiRule>) -> Vec<Value> {
    let accounts = config["accounts"].as_array().cloned().unwrap_or_default();
    if rule.is_none()
        && rules(config)
            .iter()
            .any(|w| Some(&w.ssid) == n.ssid.as_ref())
    {
        return vec![];
    }
    if let Some(rule) = rule {
        let linked: Vec<Value> = rule
            .linked_account_ids
            .iter()
            .filter_map(|id| accounts.iter().find(|a| a["id"] == json!(id)).cloned())
            .collect();
        if !linked.is_empty() {
            return linked;
        }
    }
    accounts
        .into_iter()
        .filter(|a| !config["currentAccountId"].is_null() && a["id"] == config["currentAccountId"])
        .collect()
}

pub(super) fn scrolled(body: &gtk::Box) -> (gtk::ScrolledWindow, gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 20);
    content.add_css_class("page-content");
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .child(&content)
        .build();
    body.append(&scroll);
    (scroll, content)
}
/// A group whose accessible name differs from its visible heading (CI looks pages up by name).
pub(super) fn named(parent: &gtk::Box, name: &str, spacing: i32) -> gtk::Box {
    let group = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    group.update_property(&[gtk::accessible::Property::Label(name)]);
    parent.append(&group);
    group
}
/// Restores the scroll offset once the rebuilt page has been allocated.
pub(super) fn restore_scroll(scroll: &gtk::ScrolledWindow, target: f64) {
    if target <= 0.0 {
        return;
    }
    let adjustment = scroll.vadjustment();
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let slot = handler.clone();
    let id = adjustment.connect_changed(move |a| {
        a.set_value(target.min(a.upper() - a.page_size()));
        if a.upper() - a.page_size() >= target
            && let Some(id) = slot.borrow_mut().take()
        {
            a.disconnect(id);
        }
    });
    *handler.borrow_mut() = Some(id);
    let weak = adjustment.downgrade();
    glib::timeout_add_local_once(Duration::from_millis(800), move || {
        if let (Some(a), Some(id)) = (weak.upgrade(), handler.borrow_mut().take()) {
            a.disconnect(id);
        }
    });
}

pub(super) fn form_group(parent: &gtk::Box, title: &str) -> gtk::Box {
    let group = column(parent, 6, &["form-group"]);
    text(&group, title, &["form-label"]);
    group
}
/// A settings row: name with an optional description on the left, a switch on the right.
pub(super) fn toggle_row(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    title: &str,
    desc: &str,
    checked: bool,
    edit: impl Fn(&mut Value, bool) + Clone + 'static,
) -> gtk::Box {
    let line = row(parent, 16);
    line.add_css_class("set");
    let copy = column(&line, 2, &[]);
    copy.set_hexpand(true);
    copy.set_valign(gtk::Align::Center);
    text(&copy, title, &["set-label"]);
    if !desc.is_empty() {
        text(&copy, desc, &["set-desc"]);
    }
    let c = gtk::Switch::new();
    c.set_active(checked);
    c.set_valign(gtk::Align::Center);
    c.update_property(&[gtk::accessible::Property::Label(title)]);
    line.append(&c);
    let s = state.clone();
    c.connect_active_notify(move |c| {
        let value = c.is_active();
        let edit = edit.clone();
        mutate(&s, move |config| edit(config, value));
    });
    line
}
/// Pure numeric text input without +/- stepper buttons.
pub(super) fn number_entry(
    initial: &str,
    name: &str,
    placeholder: &str,
    width_chars: i32,
    align: f32,
) -> gtk::Entry {
    let e = gtk::Entry::new();
    e.set_text(initial);
    if !placeholder.is_empty() {
        e.set_placeholder_text(Some(placeholder));
    }
    e.set_input_purpose(gtk::InputPurpose::Digits);
    gtk::prelude::EntryExt::set_alignment(&e, align);
    if width_chars > 0 {
        e.set_width_chars(width_chars);
        e.set_max_width_chars(width_chars.max(6));
    }
    e.update_property(&[gtk::accessible::Property::Label(name)]);
    e.add_css_class("form-control");
    e.add_css_class("number-input");
    e.add_css_class("mono");
    e.connect_changed(|entry| {
        let raw = entry.text();
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            let filtered: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            entry.set_text(&filtered);
            entry.set_position(-1);
        }
    });
    e
}
/// Number settings save 600 ms after the last change, so typing does not save every digit.
#[allow(clippy::too_many_arguments)]
pub(super) fn number_row(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    key: &'static str,
    title: &str,
    desc: &str,
    unit: &str,
    range: (i64, i64),
    value: i64,
) -> gtk::Box {
    let line = row(parent, 14);
    line.add_css_class("set");
    let copy = column(&line, 2, &[]);
    copy.set_hexpand(true);
    copy.set_valign(gtk::Align::Center);
    text(&copy, title, &["set-label"]);
    if !desc.is_empty() {
        text(&copy, desc, &["set-desc"]);
    }
    let field_box = row(&line, 6);
    field_box.set_valign(gtk::Align::Center);
    let n = number_entry(
        &value.to_string(),
        title,
        &format!("{}–{}", range.0, range.1),
        4,
        0.5,
    );
    n.set_valign(gtk::Align::Center);
    n.add_css_class("number-compact");
    field_box.append(&n);
    if !unit.is_empty() {
        let u = text(&field_box, unit, &["number-unit"]);
        u.set_wrap(false);
        u.set_valign(gtk::Align::Center);
    }
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let commit = {
        let state = state.clone();
        let pending = pending.clone();
        Rc::new(move |entry: &gtk::Entry, normalize_empty: bool| {
            if let Some(id) = pending.borrow_mut().take() {
                id.remove();
            }
            let raw = entry.text();
            let parsed = raw.trim().parse::<i64>().ok();
            let Some(num) = parsed else {
                if normalize_empty {
                    let fallback = state.borrow().config["settings"][key]
                        .as_i64()
                        .unwrap_or(value)
                        .clamp(range.0, range.1);
                    entry.set_text(&fallback.to_string());
                }
                return;
            };
            let clamped = num.clamp(range.0, range.1);
            if normalize_empty && clamped != num {
                entry.set_text(&clamped.to_string());
            }
            if state.borrow().config["settings"][key].as_i64() != Some(clamped) {
                mutate(&state, move |c| c["settings"][key] = json!(clamped));
            }
        })
    };
    let s = state.clone();
    let pending_change = pending.clone();
    n.connect_changed(move |entry| {
        if let Some(id) = pending_change.borrow_mut().take() {
            id.remove();
        }
        let Ok(num) = entry.text().trim().parse::<i64>() else {
            return;
        };
        let clamped = num.clamp(range.0, range.1);
        let s = s.clone();
        let slot = pending_change.clone();
        *pending_change.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(600),
            move || {
                slot.borrow_mut().take();
                if s.borrow().config["settings"][key].as_i64() != Some(clamped) {
                    mutate(&s, move |c| c["settings"][key] = json!(clamped));
                }
            },
        ));
    });
    let on_activate = commit.clone();
    n.connect_activate(move |entry| on_activate(entry, true));
    let focus = gtk::EventControllerFocus::new();
    let entry_weak = n.downgrade();
    focus.connect_leave(move |_| {
        if let Some(entry) = entry_weak.upgrade() {
            commit(&entry, true);
        }
    });
    n.add_controller(focus);
    line
}

pub(super) fn entry(box_: &gtk::Box, title: &str, value: &str) -> gtk::Entry {
    entry_with_placeholder(box_, title, value, "")
}
pub(super) fn entry_with_placeholder(
    box_: &gtk::Box,
    title: &str,
    value: &str,
    placeholder: &str,
) -> gtk::Entry {
    let group = form_group(box_, title);
    let e = gtk::Entry::new();
    e.set_text(value);
    if !placeholder.is_empty() {
        e.set_placeholder_text(Some(placeholder));
    }
    e.update_property(&[gtk::accessible::Property::Label(title)]);
    e.set_hexpand(true);
    e.add_css_class("form-control");
    group.append(&e);
    e
}
pub(super) fn check(box_: &gtk::Box, title: &str, value: bool) -> gtk::CheckButton {
    let c = gtk::CheckButton::with_label(title);
    c.set_active(value);
    box_.append(&c);
    c
}
pub(super) fn dialog(state: &Rc<RefCell<Ui>>, title: &str) -> (gtk::Window, gtk::Box) {
    dialog_sized(state, title, 500, 560)
}
pub(super) fn dialog_sized(
    state: &Rc<RefCell<Ui>>,
    title: &str,
    width: i32,
    height: i32,
) -> (gtk::Window, gtk::Box) {
    let d = gtk::Window::builder()
        .title(title)
        .transient_for(&state.borrow().window)
        .modal(true)
        .default_width(width)
        .default_height(height)
        .build();
    d.add_css_class("netmate");
    d.add_css_class("dialog");
    if state.borrow().window.has_css_class("dark") {
        d.add_css_class("dark");
    }
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 10);
    box_.add_css_class("dialog-body");
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.0);
    heading.add_css_class("dialog-title");
    box_.append(&heading);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&box_)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .build();
    d.set_child(Some(&scroll));
    (d, box_)
}
pub(super) fn put_item(state: &Rc<RefCell<Ui>>, field: &'static str, item: Value) {
    mutate(state, move |config| {
        let items = client::list(config, field);
        if let Some(i) = items.iter().position(|old| old["id"] == item["id"]) {
            items[i] = item.clone();
        } else {
            items.push(item.clone())
        }
    });
}
pub(super) fn password(e: &gtk::Entry, clear: &gtk::CheckButton) -> Value {
    if clear.is_active() {
        json!({"action":"clear"})
    } else if e.text().is_empty() {
        json!({"action":"keep"})
    } else {
        json!({"action":"replace","value":e.text().as_str()})
    }
}
