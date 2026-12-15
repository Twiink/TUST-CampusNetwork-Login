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
            | "添加认证账号"
            | "添加 WiFi"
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
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    content.add_css_class("page-content");
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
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

pub(super) fn draft(state: &Rc<RefCell<Ui>>, key: &str, default: &str) -> String {
    state
        .borrow()
        .drafts
        .get(key)
        .cloned()
        .unwrap_or_else(|| default.into())
}
pub(super) fn set_draft(state: &Rc<RefCell<Ui>>, key: &str, value: &str) {
    state.borrow_mut().drafts.insert(key.into(), value.into());
}
pub(super) fn form_group(parent: &gtk::Box, title: &str) -> gtk::Box {
    let group = column(parent, 8, &["form-group"]);
    text(&group, title, &["form-label"]);
    group
}
/// An add-form field whose text is kept in `drafts` across re-renders.
pub(super) fn draft_entry(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    key: &'static str,
    title: &str,
    name: &str,
    placeholder: &str,
    secret: bool,
) -> gtk::Entry {
    let group = form_group(parent, title);
    let e = gtk::Entry::new();
    e.set_text(&draft(state, key, ""));
    e.set_placeholder_text(Some(placeholder));
    e.set_visibility(!secret);
    e.update_property(&[gtk::accessible::Property::Label(name)]);
    e.add_css_class("form-control");
    let s = state.clone();
    e.connect_changed(move |e| set_draft(&s, key, &e.text()));
    group.append(&e);
    e
}
/// A settings row: name with an optional description on the left, a switch on the right.
pub(super) fn toggle_row(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    title: &str,
    desc: &str,
    checked: bool,
    edit: impl Fn(&mut Value, bool) + Clone + 'static,
) {
    let line = row(parent, 24);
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
}
/// Number settings save 600 ms after the last change, so typing does not save every digit.
pub(super) fn number_row(
    state: &Rc<RefCell<Ui>>,
    parent: &gtk::Box,
    key: &'static str,
    title: &str,
    range: (f64, f64),
    value: f64,
) {
    let line = row(parent, 24);
    line.add_css_class("set");
    let name = text(&line, title, &["set-label"]);
    name.set_hexpand(true);
    name.set_valign(gtk::Align::Center);
    let n = gtk::SpinButton::with_range(range.0, range.1, 1.0);
    n.set_value(value);
    n.set_valign(gtk::Align::Center);
    n.set_width_chars(4);
    n.update_property(&[gtk::accessible::Property::Label(title)]);
    n.add_css_class("stepper");
    line.append(&n);
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let s = state.clone();
    n.connect_value_changed(move |n| {
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        let value = n.value_as_int();
        let s = s.clone();
        let slot = pending.clone();
        *pending.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(600),
            move || {
                slot.borrow_mut().take();
                mutate(&s, move |c| c["settings"][key] = json!(value));
            },
        ));
    });
}

pub(super) fn empty_box(parent: &gtk::Box, icon: &str, message: &str) {
    let b = column(parent, 8, &["empty-box"]);
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(32);
    image.add_css_class("faded");
    b.append(&image);
    centered(&b, message, &["secondary"]);
}

pub(super) fn priority_value(state: &Rc<RefCell<Ui>>) -> u64 {
    draft(state, "wifi.priority", "10")
        .parse::<u64>()
        .unwrap_or(10)
        .clamp(1, 99)
}
pub(super) fn entry(box_: &gtk::Box, title: &str, value: &str) -> gtk::Entry {
    let group = form_group(box_, title);
    let e = gtk::Entry::new();
    e.set_text(value);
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
    let d = gtk::Window::builder()
        .title(title)
        .transient_for(&state.borrow().window)
        .modal(true)
        .default_width(520)
        .default_height(620)
        .build();
    d.add_css_class("netmate");
    d.add_css_class("dialog");
    if state.borrow().window.has_css_class("dark") {
        d.add_css_class("dark");
    }
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    box_.add_css_class("dialog-body");
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.0);
    heading.add_css_class("dialog-title");
    box_.append(&heading);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&box_)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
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
