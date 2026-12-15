#![allow(unsafe_op_in_unsafe_fn)]
//! Windows Win32 通用控件工厂、配置编辑辅助、下拉框子类化与布局测量。

use super::*;

pub(super) fn send(command: Command) -> bool {
    ui().tx.try_send(command).is_ok()
}
pub(super) fn act(f: impl Fn(HWND) + Send + Sync + 'static) -> Action {
    Arc::new(f)
}
pub(super) fn reserve(count: u16) -> u16 {
    let mut s = ui();
    let id = s.next_id;
    s.next_id += count;
    id
}
pub(super) fn register(id: u16, action: Action) {
    ui().actions.insert(id, action);
}
pub(super) fn surface(x: i32, y: i32, width: i32, height: i32, kind: Surface) -> usize {
    let mut s = ui();
    s.surfaces.push((
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        kind,
    ));
    s.surfaces.len() - 1
}
pub(super) fn set_bottom(index: usize, bottom: i32) {
    if let Some(item) = ui().surfaces.get_mut(index) {
        item.0.bottom = bottom;
    }
}
pub(super) fn draft(key: &str, default: &str) -> String {
    ui().drafts
        .get(key)
        .cloned()
        .unwrap_or_else(|| default.into())
}
pub(super) fn set_draft(key: &str, value: &str) {
    ui().drafts.insert(key.into(), value.into());
}
pub(super) fn now_ms() -> u64 {
    netmate_ipc::now()
}
pub(super) fn remaining(deadline: &Value) -> Option<u64> {
    let deadline = deadline.as_u64()?;
    Some(deadline.saturating_sub(now_ms()).div_ceil(1000))
}
/// Local "YYYY-MM-DD HH:MM:SS" from the time zone bias in the registry.
pub(super) fn format_time(ms: u64, bias: i64) -> String {
    let seconds = (ms / 1000) as i64 - bias * 60;
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}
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
pub(super) fn level_index(level: &str) -> u8 {
    match level {
        "info" => 0,
        "success" => 1,
        "warn" => 2,
        "error" => 3,
        "debug" => 4,
        _ => 5,
    }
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
pub(super) fn signal_grade(percent: i32) -> (&'static str, Ink) {
    match percent {
        75.. => ("优秀", Ink::Ok),
        50..=74 => ("良好", Ink::Ok),
        25..=49 => ("一般", Ink::Warn),
        _ => ("较差", Ink::Warn),
    }
}
pub(super) fn speed_grade(speed: i32) -> (&'static str, Ink) {
    match speed {
        500.. => ("优秀", Ink::Ok),
        200..=499 => ("良好", Ink::Ok),
        100..=199 => ("一般", Ink::Warn),
        50..=99 => ("较差", Ink::Warn),
        _ => ("很差", Ink::Bad),
    }
}
/// Queues a configuration edit; edits apply to the newest config, one save at a time.
pub(super) fn mutate(edit: impl Fn(&mut Value) + Send + 'static) {
    let idle = {
        let mut s = ui();
        s.edits.push(Box::new(edit));
        !s.saving && !s.config.is_null()
    };
    if idle {
        flush();
    }
}
pub(super) fn flush() {
    let config = {
        let mut s = ui();
        if s.edits.is_empty() {
            return;
        }
        let edits: Vec<Edit> = std::mem::take(&mut s.edits);
        let mut config = s.config.clone();
        for edit in &edits {
            edit(&mut config);
        }
        s.saving = true;
        config
    };
    if !send(Command::SaveConfig(config)) {
        ui().saving = false;
    }
}
pub(super) fn put_item(field: &'static str, item: Value) {
    mutate(move |config| {
        let items = client::list(config, field);
        if let Some(i) = items.iter().position(|old| old["id"] == item["id"]) {
            items[i] = item.clone();
        } else {
            items.push(item.clone())
        }
    });
}
pub(super) fn remove_account(id: Value) {
    mutate(move |c| {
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
pub(super) fn remove_wifi(id: Value) {
    mutate(move |c| {
        c["wifiRules"]
            .as_array_mut()
            .unwrap()
            .retain(|w| w["id"] != id)
    });
}
pub(super) fn toggle_y(height: i32, dpi: u32) -> i32 {
    (height * 96 / dpi as i32 - 96).max(300)
}
/// Device rectangle of a control for the current client size and scroll offset.
pub(super) fn place(c: &Control, root: RECT, dpi: u32, scroll: i32) -> (i32, i32, i32, i32) {
    if c.fixed {
        let y = match c.id {
            901 => toggle_y(root.bottom, dpi),
            903 => toggle_y(root.bottom, dpi) + appearance::TOGGLE_BOX.1 + 8,
            _ => c.y,
        };
        (
            scale(c.x, dpi),
            scale(y, dpi),
            scale(c.width, dpi),
            scale(c.height, dpi),
        )
    } else {
        let k = appearance::content_scale(root.right, dpi);
        // A classic combo box takes its dropped list height from the window height.
        let list = if c.kind == Kind::Combo {
            4 * 34 + 12
        } else {
            0
        };
        (
            scale(LEFT + (c.x as f64 * k) as i32, dpi),
            scale(TOP + c.y - scroll, dpi),
            scale((c.width as f64 * k) as i32, dpi),
            scale(c.height + list, dpi),
        )
    }
}
pub(super) unsafe fn client(h: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = GetClientRect(h, &mut rect);
    rect
}
pub(super) unsafe fn make(h: HWND, class: PCWSTR, text: &str, mut c: Control, style: u32) -> HWND {
    trace(&format!("make kind={:?} id={} text={text}", c.kind, c.id));
    let (dpi, scroll, font) = {
        let s = ui();
        let font = match c.kind {
            Kind::Static | Kind::ReadOnly => c.look.font,
            _ => Font::Normal,
        };
        (s.dpi, s.scroll, s.fonts[font as usize])
    };
    let (x, y, width, height) = place(&c, client(h), dpi, scroll);
    let base = match c.kind {
        Kind::Static => SS_OWNERDRAW.0 | SS_NOPREFIX.0,
        Kind::Button => BS_OWNERDRAW as u32 | WS_TABSTOP.0,
        Kind::Edit => WS_TABSTOP.0,
        Kind::ReadOnly => WS_TABSTOP.0 | ES_READONLY as u32,
        Kind::Check => BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        Kind::List => WS_TABSTOP.0,
        Kind::Combo => {
            (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32
                | WS_TABSTOP.0
                | WS_VSCROLL.0
        }
    };
    let value = wide(text);
    let handle = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        PCWSTR(value.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | base | style),
        x,
        y,
        width,
        height,
        Some(h),
        Some(HMENU(c.id as usize as *mut _)),
        None,
        None,
    )
    .unwrap_or_default();
    c.handle = handle.0 as isize;
    let kind = c.kind;
    ui().children.push(c);
    SendMessageW(
        handle,
        WM_SETFONT,
        Some(WPARAM(font as usize)),
        Some(LPARAM(1)),
    );
    if kind == Kind::Check {
        // Classic checkboxes honor WM_CTLCOLORSTATIC on both light and dark cards.
        let _ = SetWindowTheme(handle, w!(""), w!(""));
    }
    handle
}
pub(super) fn at(kind: Kind, id: u16, (x, y, width, height): Pos) -> Control {
    Control {
        id,
        x,
        y,
        width,
        height,
        ..Control::new(kind)
    }
}
/// An owner-drawn static; returns its bottom edge.
pub(super) unsafe fn label(h: HWND, id: u16, pos: Pos, text: &str, look: Look) -> i32 {
    let c = Control {
        look,
        ..at(Kind::Static, id, pos)
    };
    make(h, w!("STATIC"), text, c, 0);
    pos.1 + pos.3
}
/// A wrapped text block measured for `width`; returns its bottom edge.
pub(super) unsafe fn para(h: HWND, x: i32, y: i32, width: i32, text: &str, look: Look) -> i32 {
    let height = if look.single {
        line(look.font)
    } else {
        measure(text, look.font, width)
    };
    label(h, 0, (x, y, width, height), text, look)
}
pub(super) unsafe fn measure(text: &str, font: Font, width: i32) -> i32 {
    let (dpi, handle, k) = {
        let s = ui();
        (s.dpi, s.fonts[font as usize], s.layout_scale)
    };
    let dc = GetDC(None);
    let old = SelectObject(dc, HGDIOBJ(handle as *mut _));
    let mut value: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT {
        left: 0,
        top: 0,
        right: scale((width as f64 * k) as i32, dpi),
        bottom: 0,
    };
    if !value.is_empty() {
        DrawTextW(
            dc,
            &mut value,
            &mut r,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
    }
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    (r.bottom * 96 / dpi as i32).max(line(font)) + 2
}
/// Single-line text width in content units.
pub(super) unsafe fn width_of(text: &str, font: Font) -> i32 {
    let (dpi, handle, k) = {
        let s = ui();
        (s.dpi, s.fonts[font as usize], s.layout_scale)
    };
    let dc = GetDC(None);
    let old = SelectObject(dc, HGDIOBJ(handle as *mut _));
    let value: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &value, &mut size);
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    (size.cx as f64 * 96.0 / dpi as f64 / k) as i32 + 2
}
/// An outline tag (`.badge`): 20 high, 7px side padding, radius 4. Returns its right edge.
pub(super) unsafe fn badge(h: HWND, x: i32, y: i32, text: &str, kind: Badge) -> i32 {
    let width = width_of(text, Font::Tiny) + 16;
    label(
        h,
        0,
        (x, y, width, 20),
        text,
        Look {
            font: Font::Tiny,
            badge: Some(kind),
            ..Default::default()
        },
    );
    x + width
}
/// An owner-drawn button; `action` runs on click. Returns the control id.
pub(super) unsafe fn button(
    h: HWND,
    pos: Pos,
    text: &str,
    btn: Btn,
    action: Option<Action>,
    disabled: bool,
) -> u16 {
    let id = reserve(1);
    if let Some(action) = action {
        register(id, action);
    }
    let c = Control {
        btn,
        ..at(Kind::Button, id, pos)
    };
    make(
        h,
        w!("BUTTON"),
        text,
        c,
        if disabled { WS_DISABLED.0 } else { 0 },
    );
    id
}
pub(super) unsafe fn click(
    h: HWND,
    pos: Pos,
    text: &str,
    btn: Btn,
    f: impl Fn(HWND) + Send + Sync + 'static,
) -> u16 {
    button(h, pos, text, btn, Some(act(f)), false)
}
/// A rounded input field; `key` keeps the text in `drafts` across re-renders.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn field(
    h: HWND,
    id: u16,
    pos: Pos,
    value: &str,
    cue: &str,
    key: Option<&str>,
    style: u32,
) -> HWND {
    let (x, y, width, height) = pos;
    surface(x, y, width, height, Surface::Field);
    let c = Control {
        field: true,
        ..at(
            Kind::Edit,
            id,
            (x + 14, y + (height - 22) / 2, width - 28, 22),
        )
    };
    let e = make(h, w!("EDIT"), value, c, ES_AUTOHSCROLL as u32 | style);
    if !cue.is_empty() {
        let cue = wide(cue);
        SendMessageW(
            e,
            EM_SETCUEBANNER,
            Some(WPARAM(1)),
            Some(LPARAM(cue.as_ptr() as isize)),
        );
    }
    if let Some(key) = key {
        ui().edit_keys.insert(id, key.into());
    }
    e
}
/// A captioned field (`.form-group`: 12.5px secondary label over the input); returns the bottom
/// edge.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn form(
    h: HWND,
    id: u16,
    x: i32,
    y: i32,
    width: i32,
    title: &str,
    value: &str,
    cue: &str,
    key: Option<&str>,
    style: u32,
) -> i32 {
    let y = para(h, x, y, width, title, look(Font::Small, Ink::Secondary)) + 6;
    field(h, id, (x, y, width, 36), value, cue, key, style);
    y + 36 + 12
}
pub(super) unsafe fn check(h: HWND, id: u16, x: i32, y: i32, title: &str, value: bool) -> i32 {
    let width = width_of(title, Font::Normal) + 30;
    let c = at(Kind::Check, id, (x, y, width, 28));
    let handle = make(h, w!("BUTTON"), title, c, 0);
    SendMessageW(handle, BM_SETCHECK, Some(WPARAM(usize::from(value))), None);
    x + width
}
/// A settings row (`.set`): the checkbox with its name, the description under it in secondary
/// text, and a hairline below. Returns the bottom edge.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn toggle_row(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    title: &str,
    desc: &str,
    value: bool,
    f: impl Fn(HWND, bool) + Send + Sync + 'static,
) -> i32 {
    let id = reserve(1);
    register(id, act(move |h| f(h, checked(h, id))));
    check(h, id, x, y + 9, title, value);
    let mut bottom = y + 9 + 28;
    if !desc.is_empty() {
        bottom = para(
            h,
            x + 22,
            bottom,
            width - 22,
            desc,
            look(Font::Small, Ink::Secondary),
        );
    }
    hairline(x, bottom + 9, width);
    bottom + 10
}
pub(super) unsafe fn text(h: HWND, id: u16) -> String {
    let c = GetDlgItem(Some(h), id as i32).unwrap_or_default();
    let mut b = vec![0u16; (GetWindowTextLengthW(c).max(0) + 1) as usize];
    let n = GetWindowTextW(c, &mut b);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
pub(super) unsafe fn set_text(h: HWND, id: u16, value: &str) {
    if let Ok(control) = GetDlgItem(Some(h), id as i32) {
        if text(h, id) == value {
            return;
        }
        let value = wide(value);
        let _ = SetWindowTextW(control, PCWSTR(value.as_ptr()));
        let _ = InvalidateRect(Some(control), None, false);
    }
}
pub(super) unsafe fn checked(h: HWND, id: u16) -> bool {
    SendMessageW(
        GetDlgItem(Some(h), id as i32).unwrap_or_default(),
        BM_GETCHECK,
        None,
        None,
    )
    .0 == 1
}
pub(super) unsafe fn feedback(h: HWND, message: &str) {
    ui().feedback = message.into();
    set_text(h, 90, message);
}
/// Marks one button of a choice group as selected without re-rendering.
pub(super) unsafe fn select(_h: HWND, group: &[u16], chosen: u16) {
    let handles: Vec<isize> = {
        let mut s = ui();
        s.children
            .iter_mut()
            .filter(|c| group.contains(&c.id))
            .map(|c| {
                c.btn = match c.btn {
                    Btn::Pill(_) => Btn::Pill(c.id == chosen),
                    _ => Btn::Choice(c.id == chosen),
                };
                c.handle
            })
            .collect()
    };
    for handle in handles {
        let _ = InvalidateRect(Some(HWND(handle as *mut _)), None, false);
    }
}
/// A choice group; `f` receives the chosen index. Returns the bottom edge.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn choices(
    h: HWND,
    x: i32,
    y: i32,
    width: i32,
    columns: usize,
    height: i32,
    titles: &[String],
    selected: usize,
    f: impl Fn(HWND, usize) + Send + Sync + 'static,
) -> i32 {
    let first = reserve(titles.len() as u16);
    let group: Vec<u16> = (0..titles.len() as u16).map(|i| first + i).collect();
    let f = Arc::new(f);
    let gap = 10;
    let cell = (width - gap * (columns as i32 - 1)) / columns as i32;
    for (i, title) in titles.iter().enumerate() {
        let id = first + i as u16;
        let group = group.clone();
        let f = f.clone();
        register(
            id,
            act(move |h| {
                select(h, &group, id);
                f(h, i);
            }),
        );
        let c = Control {
            btn: Btn::Choice(i == selected),
            ..at(
                Kind::Button,
                id,
                (
                    x + (i % columns) as i32 * (cell + gap),
                    y + (i / columns) as i32 * (height + gap),
                    cell,
                    height,
                ),
            )
        };
        make(h, w!("BUTTON"), title, c, 0);
    }
    y + titles.len().div_ceil(columns) as i32 * (height + gap) - gap
}
/// An owner-drawn dropdown (`.dd`): `name` labels it for UI Automation through the caption
/// static created just before it (a drop-down list ignores its window text); `f` gets the chosen
/// index. `up` opens the list above the field. The control is 3px larger than the 36px field on
/// every side to leave room for the open ring. Returns the bottom edge of the field.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn dropdown(
    h: HWND,
    pos: (i32, i32, i32),
    name: &str,
    titles: &[String],
    selected: usize,
    up: bool,
    f: impl Fn(HWND, usize) + Send + Sync + 'static,
) -> i32 {
    let (x, y, width) = pos;
    let id = reserve(1);
    ui().combos.insert(id, Arc::new(f));
    let c = at(Kind::Combo, id, (x - 3, y - 3, width + 6, 42));
    let combo = make(h, w!("COMBOBOX"), name, c, 0);
    for title in titles {
        let value = wide(title);
        SendMessageW(
            combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(value.as_ptr() as isize)),
        );
    }
    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(selected)), None);
    let dpi = ui().dpi;
    // Item -1 is the face (about 42 tall with the frame, room for the ring); options are 34.
    SendMessageW(
        combo,
        CB_SETITEMHEIGHT,
        Some(WPARAM(usize::MAX)),
        Some(LPARAM(scale(FACE, dpi) as isize)),
    );
    SendMessageW(
        combo,
        CB_SETITEMHEIGHT,
        Some(WPARAM(0)),
        Some(LPARAM(scale(34, dpi) as isize)),
    );
    if up {
        let _ = SetWindowLongPtrW(combo, GWLP_USERDATA, 1);
    }
    subclass(combo, &COMBO_PROC, combo_proc);
    y + 36
}
/// Height of a dropdown's selection field, in 96-DPI units.
pub(super) const FACE: i32 = 36;
/// Replaces a control's window procedure, keeping the class procedure for `CallWindowProcW`.
pub(super) unsafe fn subclass(
    handle: HWND,
    slot: &std::sync::atomic::AtomicIsize,
    f: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    let old = SetWindowLongPtrW(handle, GWLP_WNDPROC, f as usize as isize);
    if old != 0 {
        slot.store(old, std::sync::atomic::Ordering::Relaxed);
    }
}
pub(super) unsafe fn call_old(
    slot: &std::sync::atomic::AtomicIsize,
    h: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let old = slot.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `old` is the class window procedure returned by SetWindowLongPtrW.
    let old: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
    CallWindowProcW(old, h, message, w, l)
}
/// Paints a dropdown face: the window background behind it, then field, text and chevron.
pub(super) unsafe fn paint_combo(combo: HWND) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(combo, &mut paint);
    if let (Some(control), Ok(parent)) = (find(combo), GetParent(combo)) {
        let root = client(parent);
        let (dark, dpi, scroll, fonts, surfaces, open, focus) = {
            let s = ui();
            (
                s.dark,
                s.dpi,
                s.scroll,
                s.fonts,
                s.surfaces.clone(),
                s.combo_open,
                s.combo_focus,
            )
        };
        let (x, y, _, _) = place(&control, root, dpi, scroll);
        let saved = SaveDC(dc);
        let _ = SetViewportOrgEx(dc, -x, -y, None);
        appearance::background(dc, root, dark, dpi, &surfaces, scroll);
        let _ = RestoreDC(dc, saved);
        let face = client(combo);
        let disabled = GetWindowLongW(combo, GWL_STYLE) as u32 & WS_DISABLED.0 != 0;
        appearance::combo_face(
            dc,
            face,
            dark,
            &fonts,
            dpi,
            &combo_text(combo, -1),
            open == control.id,
            focus == control.id,
            disabled,
        );
    }
    let _ = EndPaint(combo, &paint);
}
/// Dropdowns paint their own face (no themed frame or arrow button); the list of an upward
/// dropdown is moved above the field when it opens.
unsafe extern "system" fn combo_proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint_combo(h);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    let result = call_old(&COMBO_PROC, h, message, w, l);
    if message == WM_CTLCOLORLISTBOX && GetWindowLongPtrW(h, GWLP_USERDATA) == 1 {
        let list = HWND(l.0 as *mut _);
        let mut field = RECT::default();
        let mut popup = RECT::default();
        if GetWindowRect(h, &mut field).is_ok()
            && GetWindowRect(list, &mut popup).is_ok()
            && popup.top >= field.bottom - 4
        {
            let height = popup.bottom - popup.top;
            let _ = SetWindowPos(
                list,
                None,
                popup.left,
                field.top - height - 2,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    result
}
/// Hover on the day/night switch: the first mouse move leans the sun 0.187em inwards and starts
/// a 50 ms check that stops when the cursor leaves (no TrackMouseEvent without
/// Win32_UI_Input_KeyboardAndMouse).
pub(super) unsafe extern "system" fn toggle_proc(
    h: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if message == WM_MOUSEMOVE {
        let start = {
            let mut s = ui();
            let start = !s.toggle.hover;
            s.toggle.hover = true;
            start
        };
        if start && let Ok(parent) = GetParent(h) {
            SetTimer(Some(parent), HOVER_TIMER, 50, None);
            animate_toggle(parent);
        }
    }
    call_old(&BUTTON_PROC, h, message, w, l)
}
/// Ends hover once the cursor is no longer over the switch.
pub(super) unsafe fn check_hover(h: HWND) {
    let mut point = POINT::default();
    let over = GetCursorPos(&mut point).is_ok()
        && GetDlgItem(Some(h), 901).is_ok_and(|toggle| WindowFromPoint(point) == toggle);
    if !over {
        let _ = KillTimer(Some(h), HOVER_TIMER);
        ui().toggle.hover = false;
        animate_toggle(h);
    }
}
/// A section heading (`.sec-title`): 13px semibold title over a 1.5px ink rule; rows below it
/// are split by hairlines. `note` is right-aligned secondary text in the heading row. Returns
/// where the first row starts.
pub(super) unsafe fn heading(h: HWND, x: i32, y: i32, width: i32, title: &str, note: &str) -> i32 {
    label(
        h,
        0,
        (x, y + 6, width, 22),
        title,
        single(Font::Section, Ink::Text),
    );
    if !note.is_empty() {
        label(
            h,
            0,
            (x + width - 200, y + 8, 200, 20),
            note,
            Look {
                align: 2,
                ..single(Font::Small, Ink::Secondary)
            },
        );
    }
    surface(x, y + 34, width, 2, Surface::Ink);
    y + 36
}
/// A 1px hairline under a row ending at `y`.
pub(super) fn hairline(x: i32, y: i32, width: i32) {
    surface(x, y, width, 1, Surface::Rule);
}
/// `.form-heading`: a 12.5px semibold secondary caption 16px below the rows above it.
pub(super) unsafe fn form_heading(h: HWND, x: i32, y: i32, width: i32, title: &str) -> i32 {
    label(
        h,
        0,
        (x, y + 16, width, 20),
        title,
        single(Font::Strong, Ink::Secondary),
    );
    y + 16 + 20 + 8
}
/// An undrawn label at `pos`; UI Automation names the next control after it.
pub(super) unsafe fn anchor_at(h: HWND, pos: Pos, name: &str) {
    label(
        h,
        0,
        pos,
        name,
        Look {
            shape: Shape::Hidden,
            ..Default::default()
        },
    );
}
/// Replaces the page's tooltip window with one that names each control in `tips`. Mouse
/// messages reach it through `TTM_RELAYEVENT` in the message loop, so the controls are not
/// subclassed a second time.
pub(super) unsafe fn tooltips(h: HWND, tips: &[(HWND, &str)]) {
    drop_tooltips();
    let Ok(window) = CreateWindowExW(
        WS_EX_TOPMOST,
        TOOLTIPS_CLASSW,
        PCWSTR::null(),
        WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        Some(h),
        None,
        None,
        None,
    ) else {
        return;
    };
    ui().tips = window.0 as isize;
    for (control, text) in tips {
        let mut text = wide(text);
        // The size without `lpReserved` is accepted by both comctl32 5.x and 6.x.
        let tool = TTTOOLINFOW {
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            uFlags: TTF_IDISHWND,
            hwnd: h,
            uId: control.0 as usize,
            lpszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        SendMessageW(
            window,
            TTM_ADDTOOLW,
            None,
            Some(LPARAM((&tool as *const TTTOOLINFOW) as isize)),
        );
    }
}
pub(super) unsafe fn drop_tooltips() {
    let old = std::mem::take(&mut ui().tips);
    if old != 0 {
        let _ = DestroyWindow(HWND(old as *mut _));
    }
}
/// Keeps a UI Automation name visible on screen without drawing anything.
pub(super) unsafe fn anchor(h: HWND, y: i32, name: &str) {
    label(
        h,
        0,
        (0, y, CW, 4),
        name,
        Look {
            shape: Shape::Hidden,
            ..Default::default()
        },
    );
}
