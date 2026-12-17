#![allow(unsafe_op_in_unsafe_fn)]
//! NetMate 页面的 Win32 实现。
//!
//! `linux.rs` 定义共享信息架构，本文件用原生控件和少量 GDI 绘制复现。
//! 页面在快照之间保留，控件按 ID 原地修补；如果每个心跳都销毁重建原生窗口，
//! 会闪烁并丢失焦点。
//!
//! 所有坐标使用 96-DPI 内容单位，绘制时再缩放，因此窗口缩放和不同显示器 DPI
//! 变化不需要第二套布局代码。

mod appearance;
use crate::client::{self, Event};
mod about;
mod controls;
mod home;
mod logs;
mod settings;
mod settings_dialog;
use about::*;
use appearance::{Badge, Btn, Font, Ink, Look, Palette, Shape, Surface, scale};
use controls::*;
use home::*;
use logs::*;
use netmate_ipc::{
    dto::{LogQuery, Network, WifiRule},
    protocol::Command,
};
use serde_json::{Value, json};
use settings::*;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            SystemServices::{SS_NOPREFIX, SS_OWNERDRAW},
        },
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, PWSTR, w},
};
type Action = Arc<dyn Fn(HWND) + Send + Sync>;
type Choice = Arc<dyn Fn(HWND, usize) + Send + Sync>;
type Edit = Box<dyn Fn(&mut Value) + Send>;
/// x, y, width and height in 96-DPI content units.
type Pos = (i32, i32, i32, i32);
/// Content origin inside the client area, in 96-DPI units (right of the 304px Control Dock).
const LEFT: i32 = 332;
const TOP: i32 = 76;
/// Content width in the right workspace.
const CW: i32 = 780;
// winres::WindowsResource::set_icon assigns group resource 1.
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance::<u16>(1));
const HOME: u16 = 1;
const LOGS: u16 = 4;
const SETTINGS: u16 = 5;
const ABOUT: u16 = 6;
const DETAIL: u16 = 9;
const REPLY: u32 = WM_APP + 20;
/// Button clicks run after the notification returns, so an action may rebuild the page.
const ACTION: u32 = WM_APP + 21;
const FIRST_ACTION: u16 = 1000;
/// Number settings: control id, key and range; saved 600 ms after the last change.
const NUMBERS: [(u16, &str, u64, u64); 4] = [
    (210, "heartbeatIntervalSeconds", 5, 300),
    (211, "heartbeatFailureThreshold", 1, 10),
    (212, "wifiReconnectRetries", 1, 10),
    (213, "wifiReconnectCooldownMinutes", 0, 1440),
];
struct Ui {
    tx: async_channel::Sender<Command>,
    config: Value,
    state: Value,
    page: u16,
    rendered: u16,
    children: Vec<Control>,
    surfaces: Vec<(RECT, Surface)>,
    actions: HashMap<u16, Action>,
    next_id: u16,
    dark: bool,
    dpi: u32,
    scroll: i32,
    /// Wheel delta below one scroll step, kept for precision touchpads.
    wheel_rest: i32,
    layout_scale: f64,
    layout_height: i32,
    fonts: [isize; appearance::FONT_COUNT],
    ground_brush: isize,
    input_brush: isize,
    rows: Vec<Value>,
    query: LogQuery,
    cursors: Vec<Option<String>>,
    next: Option<String>,
    log_generation: u64,
    detail: Value,
    drafts: HashMap<String, String>,
    edit_keys: HashMap<u16, String>,
    number_edits: HashMap<&'static str, u64>,
    sizing: bool,
    edits: Vec<Edit>,
    saving: bool,
    scan: Value,
    scanning: bool,
    update: Value,
    poll_update: bool,
    feedback: String,
    home_signature: String,
    countdowns: Vec<(u16, bool)>,
    bias: i64,
    ready: bool,
    /// Day/night switch frame state: the 0.3 s transitions and the hover lean.
    toggle: appearance::Toggle,
    /// Tooltip window for the log toolbar and footer controls (created on first use).
    tips: isize,
    /// Owner-drawn dropdowns: change handler, plus the open and focused ones.
    combos: HashMap<u16, Choice>,
    combo_open: u16,
    combo_focus: u16,
}
/// Timers: 1 countdowns and update polling, 2 number save, 3 switch frames (16 ms, only while
/// a transition runs), 4 hover check.
const TOGGLE_TIMER: usize = 3;
const HOVER_TIMER: usize = 4;
/// The BUTTON and COMBOBOX window procedures, saved when the first control is subclassed.
static BUTTON_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static COMBO_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Static,
    Button,
    Edit,
    ReadOnly,
    Check,
    List,
    Combo,
}
#[derive(Clone)]
struct Control {
    handle: isize,
    id: u16,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    fixed: bool,
    kind: Kind,
    look: Look,
    btn: Btn,
    /// Edits drawn inside a rounded field use the input brush.
    field: bool,
}
impl Control {
    fn new(kind: Kind) -> Self {
        Self {
            handle: 0,
            id: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            fixed: false,
            kind,
            look: Look::default(),
            btn: Btn::Normal,
            field: false,
        }
    }
}
static UI: OnceLock<Mutex<Ui>> = OnceLock::new();
fn ui() -> MutexGuard<'static, Ui> {
    UI.get().unwrap().lock().unwrap()
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn look(font: Font, ink: Ink) -> Look {
    Look {
        font,
        ink,
        ..Default::default()
    }
}
fn single(font: Font, ink: Ink) -> Look {
    Look {
        single: true,
        ..look(font, ink)
    }
}
fn centered(font: Font, ink: Ink) -> Look {
    Look {
        align: 1,
        ..look(font, ink)
    }
}
/// One text line of `font`, in 96-DPI units.
fn line(font: Font) -> i32 {
    appearance::FONTS[font as usize].0 * 3 / 2 + 2
}

/// CI diagnostics: GUI-subsystem processes have no console, so panics and startup
/// checkpoints go to a trace file when NETMATE_UI_TRACE is set.
static TRACE_MSGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn trace_file() -> Option<std::path::PathBuf> {
    std::env::var_os("NETMATE_UI_TRACE")?;
    Some(std::env::temp_dir().join("netmate-ui-trace.log"))
}

fn trace(stage: &str) {
    use std::io::Write;
    if let Some(path) = trace_file()
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _guard = TRACE_LOCK.lock();
        let _ = writeln!(file, "{stage}");
    }
}

/// 注册窗口类、创建主窗口并进入 Win32 消息循环。
///
/// 后台连接和状态订阅会在第一页渲染之前建立，避免首帧显示空配置。
pub fn run() {
    unsafe {
        if let Ok(existing) = FindWindowW(w!("NetMateNativeUi"), None) {
            let _ = ShowWindow(existing, SW_RESTORE);
            let _ = SetForegroundWindow(existing);
            return;
        }
        if trace_file().is_some() {
            std::panic::set_hook(Box::new(|info| trace(&format!("panic: {info}"))));
        }
        trace("run: enter");
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        InitCommonControls();
        let (tx, rx) = client::start();
        trace("run: client started");
        let dark = crate::theme::saved_dark().unwrap_or_else(|| appearance::system_dark());
        trace("run: theme resolved");
        UI.set(Mutex::new(Ui {
            tx,
            config: Value::Null,
            state: Value::Null,
            page: HOME,
            rendered: 0,
            children: vec![],
            surfaces: vec![],
            actions: HashMap::new(),
            next_id: FIRST_ACTION,
            dark,
            dpi: 96,
            scroll: 0,
            wheel_rest: 0,
            layout_scale: 1.0,
            layout_height: 0,
            fonts: [0; appearance::FONT_COUNT],
            ground_brush: 0,
            input_brush: 0,
            rows: vec![],
            query: LogQuery::default(),
            cursors: vec![],
            next: None,
            log_generation: 0,
            detail: Value::Null,
            drafts: HashMap::new(),
            edit_keys: HashMap::new(),
            number_edits: HashMap::new(),
            sizing: false,
            edits: vec![],
            saving: false,
            scan: Value::Null,
            scanning: false,
            update: json!({}),
            poll_update: false,
            feedback: String::new(),
            home_signature: String::new(),
            countdowns: vec![],
            bias: appearance::time_bias(),
            ready: false,
            toggle: appearance::Toggle::new(dark),
            tips: 0,
            combos: HashMap::new(),
            combo_open: 0,
            combo_focus: 0,
        }))
        .ok();
        trace("run: ui state built");
        refresh_brushes();
        trace("run: brushes refreshed");
        let instance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hIcon: LoadIconW(Some(instance.into()), APP_ICON).unwrap_or_default(),
            lpszClassName: w!("NetMateNativeUi"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            ..Default::default()
        };
        RegisterClassW(&class);
        trace("run: class registered");
        let system_dpi = GetDpiForSystem().max(96);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("NetMateNativeUi"),
            w!("NetMate"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale(1140, system_dpi)
                .min(GetSystemMetrics(SM_CXSCREEN) - scale(32, system_dpi))
                .max(1),
            scale(820, system_dpi)
                .min(GetSystemMetrics(SM_CYSCREEN) - scale(64, system_dpi))
                .max(1),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .unwrap();
        TRACE_MSGS.store(false, std::sync::atomic::Ordering::Relaxed);
        trace("run: window created");
        delete_fonts(refresh_fonts(h));
        appearance::titlebar(h, dark);
        render(h);
        send(Command::Config);
        trace("run: home rendered");
        // Countdown pills tick once a second while the status page is open.
        SetTimer(Some(h), 1, 1000, None);
        let raw = h.0 as isize;
        std::thread::spawn(move || {
            while let Ok(event) = rx.recv_blocking() {
                let p = Box::into_raw(Box::new(event));
                if PostMessageW(
                    Some(HWND(raw as *mut _)),
                    REPLY,
                    WPARAM(0),
                    LPARAM(p as isize),
                )
                .is_err()
                {
                    drop(Box::from_raw(p));
                    break;
                }
            }
        });
        let mut message = MSG::default();
        trace("run: message loop");
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message.message) {
                let tips = ui().tips;
                if tips != 0 {
                    SendMessageW(
                        HWND(tips as *mut _),
                        TTM_RELAYEVENT,
                        None,
                        Some(LPARAM((&message as *const MSG) as isize)),
                    );
                }
            }
            if !IsDialogMessageW(h, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            } else if message.message == WM_KEYDOWN && message.wParam.0 == VK_TAB.0 as usize {
                reveal_focused_control(h);
            }
        }
    }
}
unsafe fn refresh_brushes() {
    let mut s = ui();
    let p = Palette::new(s.dark);
    let old = [s.ground_brush, s.input_brush];
    s.ground_brush = CreateSolidBrush(p.ground).0 as isize;
    s.input_brush = CreateSolidBrush(p.field).0 as isize;
    for brush in old.into_iter().filter(|b| *b != 0) {
        let _ = DeleteObject(HGDIOBJ(brush as *mut _));
    }
}
/// Swaps in fonts for the window DPI and returns the previous handles. Callers delete
/// them with `delete_fonts` only after every child that used them has been recreated.
unsafe fn refresh_fonts(h: HWND) -> Vec<isize> {
    let dpi = GetDpiForWindow(h).max(96);
    let mut s = ui();
    let old = s.fonts.to_vec();
    s.dpi = dpi;
    for (slot, (size, weight, face)) in s.fonts.iter_mut().zip(appearance::FONTS) {
        *slot = appearance::font(size, weight, dpi, face).0 as isize;
    }
    old
}
unsafe fn delete_fonts(old: Vec<isize>) {
    for font in old.into_iter().filter(|f| *f != 0) {
        let _ = DeleteObject(HGDIOBJ(font as *mut _));
    }
}
/// Moves every child to its place for the current size and scroll offset.
unsafe fn position_children(h: HWND) {
    layout_children(h, false)
}

unsafe fn reveal_focused_control(h: HWND) {
    let Some(control) = find(GetFocus()).filter(|control| !control.fixed) else {
        return;
    };
    let rect = client(h);
    let changed = {
        let mut s = ui();
        let top = TOP + control.y;
        let bottom = top + control.height;
        let height = rect.bottom * 96 / s.dpi as i32;
        let scroll = s
            .scroll
            .clamp((bottom - height).min(top).max(0), top.max(0));
        std::mem::replace(&mut s.scroll, scroll) != scroll
    };
    if changed {
        layout_children(h, true);
    }
}
/// `scrolled` means only the offset changed: the rail and its fixed controls stay where
/// they are, so they are neither moved nor repainted.
unsafe fn layout_children(h: HWND, scrolled: bool) {
    let rect = client(h);
    let (controls, dpi, scroll) = {
        let mut s = ui();
        let height = rect.bottom * 96 / s.dpi as i32;
        let max = s
            .children
            .iter()
            .filter(|c| !c.fixed)
            .map(|c| c.y + c.height)
            .chain(s.surfaces.iter().map(|(r, _)| r.bottom))
            .max()
            .unwrap_or(0)
            + TOP
            + 40;
        s.scroll = s.scroll.clamp(0, (max - height).max(0));
        (s.children.clone(), s.dpi, s.scroll)
    };
    let _ = SendMessageW(h, WM_SETREDRAW, Some(WPARAM(0)), None);
    let moving: Vec<&Control> = controls.iter().filter(|c| !(scrolled && c.fixed)).collect();
    // One batched move instead of one SetWindowPos per child.
    let mut batch = BeginDeferWindowPos(moving.len() as i32).ok();
    for c in &moving {
        let (x, y, width, height) = place(c, rect, dpi, scroll);
        let target = HWND(c.handle as *mut _);
        if !scrolled && matches!(c.kind, Kind::List | Kind::ReadOnly) {
            // Keep native scroll and keyboard handling inside the control, outside the visible region.
            let clip = CreateRectRgn(
                0,
                0,
                width - GetSystemMetricsForDpi(SM_CXVSCROLL, dpi),
                height,
            );
            if SetWindowRgn(target, Some(clip), false) == 0 {
                let _ = DeleteObject(clip.into());
            }
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        batch = match batch {
            Some(pending) => DeferWindowPos(pending, target, None, x, y, width, height, flags).ok(),
            None => {
                let _ = SetWindowPos(target, None, x, y, width, height, flags);
                None
            }
        };
    }
    if let Some(pending) = batch {
        let _ = EndDeferWindowPos(pending);
    }
    let _ = SendMessageW(h, WM_SETREDRAW, Some(WPARAM(1)), None);
    // Scrolling repaints the content only; the rail (and its software-drawn toggle) is unchanged.
    let content = RECT {
        left: if scrolled {
            scale(appearance::RAIL, dpi)
        } else {
            0
        },
        ..rect
    };
    let _ = RedrawWindow(
        Some(h),
        Some(&content),
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
    );
}
fn page_group(page: u16) -> u16 {
    match page {
        DETAIL => LOGS,
        other => other,
    }
}
/// Rebuilds the sidebar and the current page; drafts keep typed text across rebuilds.
/// 当页面身份或窗口宽度变化时重建当前页。
///
/// 心跳快照之间保留原生子窗口；页面函数按 ID 修补已有控件，
/// 以保留输入焦点和滚动位置。
unsafe fn render(h: HWND) {
    trace(&format!("render page={}", ui().page));
    let rect = client(h);
    let (page, old) = {
        let mut s = ui();
        s.surfaces.clear();
        s.actions.clear();
        s.edit_keys.clear();
        s.countdowns.clear();
        s.combos.clear();
        s.combo_open = 0;
        s.combo_focus = 0;
        s.next_id = FIRST_ACTION;
        s.layout_scale = appearance::content_scale(rect.right, s.dpi);
        s.layout_height = rect.bottom;
        if s.rendered != s.page {
            s.scroll = 0;
        }
        s.rendered = s.page;
        (s.page, std::mem::take(&mut s.children))
    };
    let _ = SendMessageW(h, WM_SETREDRAW, Some(WPARAM(0)), None);
    for c in old {
        let _ = DestroyWindow(HWND(c.handle as *mut _));
    }
    // After the tools are gone, so the tooltip never unhooks a live control.
    drop_tooltips();
    let _ = SendMessageW(h, WM_SETREDRAW, Some(WPARAM(1)), None);
    chrome(h, page);
    match page {
        HOME => home_page(h),
        SETTINGS => settings_page(h),
        LOGS => logs_page(h),
        DETAIL => detail_page(h),
        _ => about_page(h),
    }
    let signature = home_signature();
    ui().home_signature = signature;
    tick(h);
    position_children(h);
}
unsafe fn fixed(h: HWND, class: PCWSTR, text: &str, mut c: Control, style: u32) -> HWND {
    c.fixed = true;
    make(h, class, text, c, style)
}
unsafe fn chrome(h: HWND, _page: u16) {
    let (dark, feedback, snapshot, config) = {
        let s = ui();
        (
            s.dark,
            s.feedback.clone(),
            s.state.clone(),
            s.config.clone(),
        )
    };
    // =========================================================================
    // Left: Persistent 304px Control Dock (fixed = true, stays anchored on scroll)
    // =========================================================================
    let (
        tone,
        ssid_display,
        state_text,
        lit_bars,
        switch_on,
        switch_busy,
        thumb_text,
        ghost_text,
        action_cmd,
        ip_txt,
        link_meta,
        acct_name,
        isp_txt,
        hb_title,
        hb_fallback,
        hb_mode,
    ) = dock_view_model(&snapshot, &config);

    // Brand row: LED + NetMate + version
    let led = Control {
        look: Look {
            shape: Shape::Lamp(tone),
            ..Default::default()
        },
        ..at(Kind::Static, 904, (18, 22, 18, 18))
    };
    fixed(h, w!("STATIC"), "", led, 0);
    let brand = Control {
        look: Look {
            shape: Shape::Brand,
            ..single(Font::Brand, Ink::Text)
        },
        ..at(Kind::Static, 900, (40, 18, 246, 26))
    };
    fixed(h, w!("STATIC"), "NetMate", brand, 0);

    // 1. Master Breaker Slab (inside BREAKER_CARD 18..286, 64..266)
    let state_ink = match tone {
        1 => Ink::Ok,
        2 => Ink::Warn,
        3 => Ink::Bad,
        _ => Ink::Secondary,
    };
    let ssid_ctrl = Control {
        look: single(Font::Side, Ink::Text),
        ..at(Kind::Static, 911, (34, 80, 198, 28))
    };
    fixed(h, w!("STATIC"), &ssid_display, ssid_ctrl, 0);
    let state_ctrl = Control {
        look: single(Font::Small, state_ink),
        ..at(Kind::Static, 912, (34, 110, 198, 18))
    };
    fixed(h, w!("STATIC"), &state_text, state_ctrl, 0);
    let sig_ctrl = Control {
        look: Look {
            shape: Shape::SignalBars(lit_bars),
            ..Default::default()
        },
        ..at(Kind::Static, 0, (240, 84, 30, 20))
    };
    fixed(h, w!("STATIC"), "", sig_ctrl, 0);

    // Physical Horizontal Slide-Breaker Button
    let breaker_id = reserve(1);
    let breaker_ctrl = Control {
        btn: Btn::Breaker {
            on: switch_on,
            busy: switch_busy,
            tone,
        },
        ..at(Kind::Button, breaker_id, (34, 142, 236, 52))
    };
    let breaker_text = format!("{thumb_text}|{ghost_text}");
    let btn_hwnd = fixed(
        h,
        w!("BUTTON"),
        &breaker_text,
        breaker_ctrl,
        if action_cmd == 0 { WS_DISABLED.0 } else { 0 },
    );
    let _ = btn_hwnd;
    if action_cmd != 0 {
        register(
            breaker_id,
            act(move |h| match action_cmd {
                1 => {
                    send(Command::Login);
                }
                2 => {
                    send(Command::Logout);
                }
                3 => {
                    send(Command::Retry);
                }
                4 => {
                    send(Command::StopRecovery);
                }
                5 => go(h, SETTINGS),
                _ => {}
            }),
        );
    }

    // Breaker footer: hairline + IPv4 | band/speed
    let ip_ctrl = Control {
        look: single(Font::Mono, Ink::Secondary),
        ..at(Kind::Static, 0, (34, 230, 126, 18))
    };
    fixed(h, w!("STATIC"), &ip_txt, ip_ctrl, 0);
    let meta_ctrl = Control {
        look: Look {
            align: 2,
            ..single(Font::Mono, Ink::Secondary)
        },
        ..at(Kind::Static, 0, (162, 230, 108, 18))
    };
    fixed(h, w!("STATIC"), &link_meta, meta_ctrl, 0);

    // 2. Compact Account & Heartbeat Card (inside MINI_CARD 18..286, 280..396)
    let k1 = Control {
        look: single(Font::Small, Ink::Secondary),
        ..at(Kind::Static, 0, (34, 294, 72, 18))
    };
    fixed(h, w!("STATIC"), "认证账号", k1, 0);
    let v1 = Control {
        look: Look {
            align: 2,
            ..single(Font::Code, Ink::Text)
        },
        ..at(Kind::Static, 0, (108, 294, 162, 18))
    };
    fixed(h, w!("STATIC"), &acct_name, v1, 0);
    let k2 = Control {
        look: single(Font::Small, Ink::Secondary),
        ..at(Kind::Static, 0, (34, 320, 72, 18))
    };
    fixed(h, w!("STATIC"), "运营商", k2, 0);
    let v2 = Control {
        look: Look {
            align: 2,
            ..single(Font::Medium, Ink::Text)
        },
        ..at(Kind::Static, 0, (108, 320, 162, 18))
    };
    fixed(h, w!("STATIC"), &isp_txt, v2, 0);
    let hb_k = Control {
        look: single(Font::Tiny, Ink::Faint),
        ..at(Kind::Static, 0, (34, 352, 118, 16))
    };
    fixed(h, w!("STATIC"), &hb_title, hb_k, 0);
    let hb_v = Control {
        look: Look {
            align: 2,
            ..single(Font::Mono, Ink::Faint)
        },
        ..at(Kind::Static, 910, (152, 352, 118, 16))
    };
    fixed(h, w!("STATIC"), &hb_fallback, hb_v, 0);
    if hb_mode == 1 {
        ui().countdowns.push((910, true));
    } else if hb_mode == 2 {
        ui().countdowns.push((910, false));
    }
    let hb_prog = Control {
        look: Look {
            shape: Shape::Progress(if switch_on { 760 } else { 0 }),
            ..Default::default()
        },
        ..at(Kind::Static, 0, (34, 376, 236, 3))
    };
    fixed(h, w!("STATIC"), "", hb_prog, 0);

    // 3. Dock Footer: "白天 / 黑夜" left, preserved Day/Night toggle right
    let (box_width, box_height) = appearance::TOGGLE_BOX;
    let caption = Control {
        look: single(Font::Small, Ink::Secondary),
        ..at(Kind::Static, 903, (18, 0, 140, 18))
    };
    fixed(h, w!("STATIC"), "白天 / 黑夜", caption, 0);
    let toggle = Control {
        btn: Btn::Toggle,
        ..at(
            Kind::Button,
            901,
            (appearance::RAIL - 18 - box_width, 0, box_width, box_height),
        )
    };
    let switch = fixed(
        h,
        w!("BUTTON"),
        if dark {
            "切换至白天模式"
        } else {
            "切换至黑夜模式"
        },
        toggle,
        0,
    );
    subclass(switch, &BUTTON_PROC, toggle_proc);

    // =========================================================================
    // Right: Top Underline Tab Bar (non-fixed at y = -76..-22 so it flows cleanly)
    // =========================================================================
    let mut tab_x = 0;
    for (id, title) in [
        (1, "运行状态"),
        (5, "配置设置"),
        (4, "运行日志"),
        (6, "关于"),
    ] {
        let tw = width_of(title, Font::NavOn) + 18;
        let c = Control {
            btn: Btn::Nav,
            ..at(Kind::Button, id, (tab_x, -76, tw, 52))
        };
        make(h, w!("BUTTON"), title, c, 0);
        tab_x += tw + 16;
    }
    surface(0, -24, CW, 1, Surface::Rule);
    label(
        h,
        90,
        (tab_x + 12, -58, (CW - tab_x - 12).max(160), 22),
        &feedback,
        Look {
            align: 2,
            ..single(Font::Small, Ink::Secondary)
        },
    );
}

unsafe fn on_theme(h: HWND) {
    let dark = {
        let mut s = ui();
        s.dark = !s.dark;
        s.dark
    };
    start_toggle(h, dark);
    crate::theme::save_later(dark, client::report);
    refresh_brushes();
    appearance::titlebar(h, dark);
    // The page is repainted, not rebuilt, so typed text survives the switch.
    set_text(
        h,
        901,
        if dark {
            "切换至白天模式"
        } else {
            "切换至黑夜模式"
        },
    );
    if let Ok(list) = GetDlgItem(Some(h), 100) {
        color_list(list, dark);
    }
    let _ = RedrawWindow(
        Some(h),
        None,
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
    );
}
/// Runs the 0.3 s switch transition towards `dark`, or jumps there when animations are off.
unsafe fn start_toggle(h: HWND, dark: bool) {
    ui().toggle.night = dark;
    animate_toggle(h);
}
/// Starts the 16 ms frame timer for a theme or hover change; `step_toggle` stops it once nothing
/// moves, so the switch never animates while idle. With system animations off the switch jumps
/// to its end state and no timer runs.
unsafe fn animate_toggle(h: HWND) {
    let start = {
        let mut s = ui();
        if !appearance::animations_enabled() {
            s.toggle.settle();
            false
        } else {
            s.toggle.retarget();
            let start = !s.toggle.ticking;
            if start {
                s.toggle.ticking = true;
            }
            start
        }
    };
    if start {
        SetTimer(Some(h), TOGGLE_TIMER, 16, None);
    } else if !ui().toggle.ticking {
        let _ = KillTimer(Some(h), TOGGLE_TIMER);
    }
    if let Ok(toggle) = GetDlgItem(Some(h), 901) {
        let _ = InvalidateRect(Some(toggle), None, false);
    }
}
/// One frame of the switch; only the switch repaints, and the timer stops when nothing moves.
unsafe fn step_toggle(h: HWND) {
    let running = {
        let mut s = ui();
        let running = s.toggle.step(std::time::Instant::now());
        s.toggle.ticking = running;
        running
    };
    if !running {
        let _ = KillTimer(Some(h), TOGGLE_TIMER);
    }
    if let Ok(toggle) = GetDlgItem(Some(h), 901) {
        let _ = InvalidateRect(Some(toggle), None, false);
    }
}
unsafe fn on_command(h: HWND, id: u16, code: u32) {
    if code == EN_CHANGE {
        let key = ui().edit_keys.get(&id).cloned();
        if let Some(key) = key {
            let value = text(h, id);
            set_draft(&key, &value);
            if let Some((_, key, min, max)) =
                NUMBERS.into_iter().find(|(control, ..)| *control == id)
            {
                if let Ok(number) = value.trim().parse::<u64>() {
                    ui().number_edits.insert(key, number.clamp(min, max));
                } else {
                    ui().number_edits.remove(key);
                }
                SetTimer(Some(h), 2, 600, None);
            }
        }
        return;
    }
    if ui().combos.contains_key(&id) {
        on_combo(h, id, code);
        return;
    }
    if code != BN_CLICKED {
        return;
    }
    match id {
        901 => on_theme(h),
        DETAIL if ui().page == LOGS => go(h, DETAIL),
        1 | 4 | 5 | 6 => {
            if id == LOGS {
                let mut s = ui();
                s.query.cursor = None;
                s.cursors.clear();
            }
            go(h, id)
        }
        _ => {
            let action = ui().actions.get(&id).cloned();
            if let Some(action) = action {
                action(h);
            }
        }
    }
}
/// Dropdown notifications: selection changes go to the handler; open and focus repaint the face.
unsafe fn on_combo(h: HWND, id: u16, code: u32) {
    let Ok(combo) = GetDlgItem(Some(h), id as i32) else {
        return;
    };
    match code {
        CBN_SELCHANGE => {
            let index = SendMessageW(combo, CB_GETCURSEL, None, None).0;
            let handler = ui().combos.get(&id).cloned();
            if let (Some(handler), true) = (handler, index >= 0) {
                handler(h, index as usize);
            }
        }
        CBN_DROPDOWN => ui().combo_open = id,
        CBN_CLOSEUP => ui().combo_open = 0,
        CBN_SETFOCUS => ui().combo_focus = id,
        CBN_KILLFOCUS => {
            let mut s = ui();
            s.combo_focus = 0;
            s.combo_open = 0;
        }
        _ => return,
    }
    let _ = InvalidateRect(Some(combo), None, false);
}
unsafe fn on_state(h: HWND, v: Value) {
    if v["phase"] == "exiting" {
        let _ = DestroyWindow(h);
        return;
    }
    let (stale, refresh, reload_config, clear_feedback, connection_changed) = {
        let mut s = ui();
        let prev_seq = s.state["sequence"].as_u64().unwrap_or(0);
        let next_seq = v["sequence"].as_u64().unwrap_or(0);
        if prev_seq > 0 && next_seq > 0 && next_seq < prev_seq {
            (true, None, false, false, false)
        } else {
            let refresh = s.page == LOGS
                && s.query.cursor.is_none()
                && v["logRevision"] != s.state["logRevision"];
            let reload_config = !s.saving
                && !s.config.is_null()
                && v["revision"].is_u64()
                && v["revision"] != s.config["revision"];
            let clear_feedback = s.feedback.contains("后台连接");
            let connection_changed = s.page == SETTINGS
                && ["ssid", "bssid", "security"]
                    .into_iter()
                    .any(|key| s.state["network"][key] != v["network"][key]);
            s.state = v;
            (
                false,
                refresh.then(|| s.query.clone()),
                reload_config,
                clear_feedback,
                connection_changed,
            )
        }
    };
    if stale {
        return;
    }
    if clear_feedback {
        feedback(h, "");
    }
    refresh_home(h);
    if connection_changed {
        render(h);
    }
    if reload_config {
        send(Command::Config);
    }
    if let Some(query) = refresh {
        send(Command::Logs(query));
    }
}
/// Only the failed command's pending flag is reset; a lost subscription changes no flag.
unsafe fn on_error(h: HWND, command: Option<Command>, error: &str) {
    let (saving, scanning, checking, page) = {
        let mut s = ui();
        let flags = (
            s.saving && matches!(command, Some(Command::SaveConfig(_))),
            s.scanning && matches!(command, Some(Command::Scan)),
            s.update["checking"] == true && matches!(command, Some(Command::UpdateCheck)),
            s.page,
        );
        if flags.0 {
            s.saving = false;
            for (_, key, ..) in NUMBERS {
                if !s.number_edits.contains_key(key) {
                    s.drafts.remove(key);
                }
            }
        }
        if flags.1 {
            s.scanning = false;
        }
        if flags.2 {
            s.update["checking"] = json!(false);
            s.update["error"] = json!(error);
        }
        flags
    };
    feedback(h, error);
    if page == LOGS && matches!(command, Some(Command::Logs(_))) {
        log_status(h, None);
    }
    if saving {
        send(Command::Config);
    }
    if (scanning && page == SETTINGS) || (checking && page == ABOUT) {
        render(h);
    }
}
unsafe fn on_reply(h: HWND, command: Command, value: Value) {
    let previous_update = ui().update.clone();
    match command {
        Command::UiReady { .. } => {}
        Command::Snapshot => on_state(h, value),
        Command::Config | Command::SaveConfig(_) => {
            let saved = matches!(command, Command::SaveConfig(_));
            let page = {
                let mut s = ui();
                s.config = value;
                if saved {
                    s.saving = false;
                }
                for (_, key, min, max) in NUMBERS {
                    if s.drafts
                        .get(key)
                        .and_then(|raw| raw.trim().parse::<u64>().ok())
                        .is_some_and(|value| {
                            s.config["settings"][key].as_u64() == Some(value.clamp(min, max))
                        })
                    {
                        s.drafts.remove(key);
                    }
                }
                s.page
            };
            if saved {
                feedback(h, "配置已保存并生效");
            }
            flush();
            match page {
                HOME => refresh_home(h),
                LOGS | DETAIL => {}
                _ => render(h),
            }
            if ui().ready {
                return;
            }
            // The first config makes the page complete; UiReady follows its first paint.
            let _ = InvalidateRect(Some(h), None, false);
        }
        Command::Scan => {
            let page = {
                let mut s = ui();
                s.scan = value;
                s.scanning = false;
                s.page
            };
            if page == SETTINGS {
                render(h);
            }
        }
        Command::Logs(ref query) => {
            let (count, total) = {
                let mut s = ui();
                let generation = value["generation"].as_u64().unwrap_or(0);
                if s.page != LOGS || s.query != *query || generation < s.log_generation {
                    return;
                }
                s.log_generation = generation;
                s.rows = value["entries"].as_array().cloned().unwrap_or_default();
                s.next = if value["hasMore"] == true {
                    value["nextCursor"].as_str().map(str::to_owned)
                } else {
                    None
                };
                (s.rows.len(), value["total"].as_u64().unwrap_or(0))
            };
            if let Ok(list) = GetDlgItem(Some(h), 100) {
                SendMessageW(list, LVM_SETITEMCOUNT, Some(WPARAM(count)), None);
                let _ = InvalidateRect(Some(list), None, false);
            }
            log_status(h, Some(total));
        }
        Command::ClearLogs => {
            {
                let mut s = ui();
                s.log_generation = value.as_u64().unwrap_or(s.log_generation + 1);
                s.rows.clear();
                s.next = None;
            }
            if let Ok(list) = GetDlgItem(Some(h), 100) {
                SendMessageW(list, LVM_SETITEMCOUNT, Some(WPARAM(0)), None);
            }
            log_status(h, None);
            reload_logs();
        }
        Command::ExportLogs { .. } => feedback(
            h,
            &format!("日志已导出：{}", value["path"].as_str().unwrap_or("")),
        ),
        Command::UpdateCheck => {
            let latest = value.is_null();
            ui().update = json!({"release": value, "latest": latest, "checking": false});
        }
        Command::UpdateDownload | Command::UpdateStatus => {
            let mut s = ui();
            if let Some(fields) = value.as_object() {
                for (key, field) in fields {
                    s.update[key] = field.clone();
                }
            }
        }
        Command::UpdateCancel => {
            ui().update["state"] = json!("idle");
            feedback(h, "已取消下载");
        }
        Command::UpdateInstall => feedback(h, "正在安装更新…"),
        _ => feedback(
            h,
            &if value == true {
                "操作已提交".into()
            } else {
                value.to_string()
            },
        ),
    }
    if matches!(
        command,
        Command::UpdateCheck
            | Command::UpdateDownload
            | Command::UpdateStatus
            | Command::UpdateCancel
    ) && ui().page == ABOUT
    {
        let (before, after) = {
            let mut s = ui();
            // Polls the download once a second while the About page shows it.
            s.poll_update = s.update["state"] == "downloading";
            (previous_update, s.update.clone())
        };
        // A progress tick keeps the same actions and a one-line status; only the text changes.
        let (old_text, old_actions) = update_message(&before);
        let (new_text, new_actions) = update_message(&after);
        let same_actions = old_actions
            .iter()
            .map(|a| (a.0, a.2))
            .eq(new_actions.iter().map(|a| (a.0, a.2)));
        if same_actions && old_text != new_text && single_line(&old_text) && single_line(&new_text)
        {
            set_text(h, UPDATE_TEXT, &new_text);
        } else if !same_actions || old_text != new_text {
            render(h);
        }
    }
}
unsafe fn find(handle: HWND) -> Option<Control> {
    ui().children
        .iter()
        .find(|c| c.handle == handle.0 as isize)
        .cloned()
}
/// Text of option `index` of a dropdown; -1 means the chosen option.
unsafe fn combo_text(combo: HWND, index: isize) -> String {
    let index = if index < 0 {
        SendMessageW(combo, CB_GETCURSEL, None, None).0
    } else {
        index
    };
    if index < 0 {
        return String::new();
    }
    let length = SendMessageW(combo, CB_GETLBTEXTLEN, Some(WPARAM(index as usize)), None).0;
    if length <= 0 {
        return String::new();
    }
    let mut text = vec![0u16; length as usize + 1];
    let copied = SendMessageW(
        combo,
        CB_GETLBTEXT,
        Some(WPARAM(index as usize)),
        Some(LPARAM(text.as_mut_ptr() as isize)),
    )
    .0;
    String::from_utf16_lossy(&text[..copied.clamp(0, length) as usize])
}
unsafe fn item_text(item: &DRAWITEMSTRUCT) -> String {
    if item.CtlType == ODT_COMBOBOX {
        let index = if item.itemID == u32::MAX {
            -1
        } else {
            item.itemID as isize
        };
        return combo_text(item.hwndItem, index);
    }
    let mut text = vec![0u16; (GetWindowTextLengthW(item.hwndItem) + 1).max(1) as usize];
    let length = GetWindowTextW(item.hwndItem, &mut text);
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}
unsafe fn draw_item(h: HWND, item: &DRAWITEMSTRUCT) {
    let (dark, dpi, fonts) = {
        let s = ui();
        (s.dark, s.dpi, s.fonts)
    };
    if item.CtlType == ODT_COMBOBOX && item.itemState.0 & ODS_COMBOBOXEDIT.0 != 0 {
        // The face is painted by `paint_combo`; a direct redraw of the selection repaints it.
        let _ = InvalidateRect(Some(item.hwndItem), None, false);
        return;
    }
    // Options in an open dropdown list are drawn on the list's own surface.
    if item.CtlType == ODT_COMBOBOX {
        if item.itemID == u32::MAX {
            return;
        }
        let chosen =
            SendMessageW(item.hwndItem, CB_GETCURSEL, None, None).0 == item.itemID as isize;
        appearance::combo_item(item, dark, &fonts, dpi, &item_text(item), chosen);
        return;
    }
    let Some(control) = find(item.hwndItem) else {
        return;
    };
    let root = client(h);
    let (scroll, page, surfaces, toggle) = {
        let s = ui();
        (s.scroll, s.page, s.surfaces.clone(), s.toggle)
    };
    let (x, y, _, _) = place(&control, root, dpi, scroll);
    if control.btn == Btn::Toggle {
        // The switch repaints every frame of its transition, so it is drawn off screen first.
        let r = item.rcItem;
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let memory = CreateCompatibleDC(Some(item.hDC));
        let bitmap = CreateCompatibleBitmap(item.hDC, width, height);
        let old = SelectObject(memory, bitmap.into());
        let _ = SetViewportOrgEx(memory, -x, -y, None);
        appearance::background(memory, root, dark, dpi, &surfaces, scroll);
        let _ = SetViewportOrgEx(memory, 0, 0, None);
        let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
        let local = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        appearance::toggle(memory, local, dpi, &toggle, focused);
        let _ = BitBlt(
            item.hDC,
            r.left,
            r.top,
            width,
            height,
            Some(memory),
            0,
            0,
            SRCCOPY,
        );
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        return;
    }
    // Owner-drawn controls repaint the window background behind themselves first.
    let saved = SaveDC(item.hDC);
    let _ = SetViewportOrgEx(item.hDC, -x, -y, None);
    appearance::background(item.hDC, root, dark, dpi, &surfaces, scroll);
    let _ = RestoreDC(item.hDC, saved);
    let backdrop = appearance::Backdrop {
        root,
        dark,
        dpi,
        surfaces: &surfaces,
        scroll,
        origin: (x, y),
    };
    if item.CtlType == ODT_STATIC {
        appearance::static_text(item, control.look, dark, &fonts, dpi, &backdrop);
    } else {
        let active = control.btn == Btn::Nav && page_group(page) == control.id;
        appearance::button(
            item,
            control.btn,
            active,
            dark,
            &fonts,
            dpi,
            &item_text(item),
            &backdrop,
        );
    }
}
unsafe fn control_color(message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let dc = HDC(w.0 as *mut _);
    let control = find(HWND(l.0 as *mut _));
    let s = ui();
    let p = Palette::new(s.dark);
    let input = control.as_ref().is_some_and(|c| c.field);
    let ink = control
        .as_ref()
        .filter(|c| c.kind == Kind::ReadOnly)
        .map(|c| c.look.ink.color(s.dark))
        .unwrap_or(p.text);
    let _ = SetTextColor(dc, ink);
    let _ = SetBkColor(dc, if input { p.field } else { p.ground });
    if message == WM_CTLCOLORSTATIC || message == WM_CTLCOLORBTN {
        let _ = SetBkMode(dc, TRANSPARENT);
    }
    LRESULT(if input { s.input_brush } else { s.ground_brush })
}
unsafe fn list_notify(h: HWND, l: LPARAM) -> LRESULT {
    let header = &*(l.0 as *const NMHDR);
    if header.code == LVN_GETDISPINFOW {
        let info = &mut *(l.0 as *mut NMLVDISPINFOW);
        if !info.item.mask.contains(LVIF_TEXT) {
            return LRESULT(0);
        }
        let s = ui();
        if let Some(row) = s.rows.get(info.item.iItem.max(0) as usize) {
            let value = match info.item.iSubItem {
                0 => format_time(row["timestamp"].as_u64().unwrap_or(0), s.bias),
                1 => level_label(row["level"].as_str().unwrap_or("")).to_string(),
                2 => row["source"].as_str().unwrap_or("应用").to_string(),
                _ => row["message"].as_str().unwrap_or("").replace('\n', " "),
            };
            let wide = wide(&value);
            if !info.item.pszText.is_null() && info.item.cchTextMax > 0 {
                let count = wide.len().min(info.item.cchTextMax as usize);
                std::ptr::copy_nonoverlapping(wide.as_ptr(), info.item.pszText.0, count - 1);
                *info.item.pszText.0.add(count - 1) = 0;
            }
        }
    } else if header.code == NM_CUSTOMDRAW {
        let draw = &mut *(l.0 as *mut NMLVCUSTOMDRAW);
        let stage = draw.nmcd.dwDrawStage.0;
        if stage == CDDS_PREPAINT.0 {
            return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
        }
        if stage == CDDS_ITEMPREPAINT.0 {
            return LRESULT(CDRF_NOTIFYSUBITEMDRAW as isize);
        }
        if stage == CDDS_ITEMPREPAINT.0 | CDDS_SUBITEM.0 {
            let s = ui();
            let p = Palette::new(s.dark);
            let level = s
                .rows
                .get(draw.nmcd.dwItemSpec)
                .map(|r| level_index(r["level"].as_str().unwrap_or("")))
                .unwrap_or(5);
            draw.clrText = match draw.iSubItem {
                1 => Ink::Level(level).color(s.dark),
                0 | 2 => p.text2,
                _ => p.text,
            };
            draw.clrTextBk = p.ground;
            return LRESULT(CDRF_DODEFAULT as isize);
        }
    } else if header.code == NM_CLICK || header.code == NM_RETURN {
        let list = header.hwndFrom;
        let index = if header.code == NM_CLICK {
            (*(l.0 as *const NMITEMACTIVATE)).iItem as isize
        } else {
            SendMessageW(
                list,
                LVM_GETNEXTITEM,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(LVNI_SELECTED as isize)),
            )
            .0
        };
        let entry = (index >= 0)
            .then(|| ui().rows.get(index as usize).cloned())
            .flatten();
        if let Some(entry) = entry {
            ui().detail = entry;
            let _ = PostMessageW(Some(h), ACTION, WPARAM(DETAIL as usize), LPARAM(0));
        }
    }
    LRESULT(0)
}
unsafe extern "system" fn proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if TRACE_MSGS.load(std::sync::atomic::Ordering::Relaxed) {
        trace(&format!("msg {message:#x}"));
    }
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut paint);
            let rect = client(h);
            {
                let s = ui();
                appearance::background(dc, rect, s.dark, s.dpi, &s.surfaces, s.scroll);
            }
            let _ = EndPaint(h, &paint);
            let mut s = ui();
            if !s.ready && !s.config.is_null() {
                s.ready = true;
                let _ = s.tx.try_send(Command::UiReady {
                    pid: std::process::id(),
                });
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let info = &mut *(l.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(h).max(96);
            info.ptMinTrackSize = POINT {
                x: scale(900, dpi),
                y: scale(480, dpi),
            };
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE => {
            ui().sizing = true;
            LRESULT(0)
        }
        WM_SIZE | WM_EXITSIZEMOVE => {
            // A minimized client is 0 wide; re-flowing for it would rebuild the page twice.
            if message == WM_SIZE && w.0 as u32 == SIZE_MINIMIZED {
                return LRESULT(0);
            }
            if message == WM_EXITSIZEMOVE {
                ui().sizing = false;
            }
            let (sizing, stale, page) = {
                let s = ui();
                let k = appearance::content_scale(client(h).right, s.dpi);
                let resized_logs = s.page == LOGS && client(h).bottom != s.layout_height;
                (
                    s.sizing,
                    (k - s.layout_scale).abs() > 0.01 || resized_logs,
                    s.page,
                )
            };
            // Text wrapping is measured at render time; pages without typed input re-flow.
            if !sizing && stale && matches!(page, HOME | ABOUT | LOGS) {
                render(h);
            } else {
                position_children(h);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let old = refresh_fonts(h);
            let r = &*(l.0 as *const RECT);
            // The move sends WM_SIZE; `sizing` defers its re-flow to the render below.
            let resizing = std::mem::replace(&mut ui().sizing, true);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            ui().sizing = resizing;
            render(h);
            delete_fonts(old);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = {
                let mut s = ui();
                let total = s.wheel_rest - ((w.0 >> 16) as i16 as i32) * 72;
                s.wheel_rest = total % 120;
                total / 120
            };
            if delta != 0 {
                ui().scroll += delta;
                layout_children(h, true);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w.0 == TOGGLE_TIMER {
                step_toggle(h);
            } else if w.0 == HOVER_TIMER {
                check_hover(h);
            } else if w.0 == 2 {
                let _ = KillTimer(Some(h), 2);
                save_numbers();
            } else {
                let (page, poll) = {
                    let mut s = ui();
                    let poll = s.poll_update;
                    s.poll_update = false;
                    (s.page, poll)
                };
                tick(h);
                if page == ABOUT && poll {
                    send(Command::UpdateStatus);
                }
            }
            LRESULT(0)
        }
        WM_MEASUREITEM => {
            let item = &mut *(l.0 as *mut MEASUREITEMSTRUCT);
            if item.CtlType == ODT_COMBOBOX {
                let dpi = ui().dpi;
                item.itemHeight =
                    scale(if item.itemID == u32::MAX { FACE } else { 34 }, dpi) as u32;
            }
            LRESULT(1)
        }
        WM_DRAWITEM => {
            draw_item(h, &*(l.0 as *const DRAWITEMSTRUCT));
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            control_color(message, w, l)
        }
        WM_COMMAND => {
            let id = (w.0 & 0xffff) as u16;
            let code = ((w.0 >> 16) & 0xffff) as u32;
            if l.0 == 0 {
                // Enter from IsDialogMessageW arrives as IDOK without a control.
                if id == 1 && ui().page == LOGS {
                    apply_log_filter(h);
                }
            } else if code == BN_CLICKED {
                // Actions may rebuild the page, so they run after the click notification returns.
                let _ = PostMessageW(Some(h), ACTION, WPARAM(id as usize), LPARAM(0));
            } else {
                on_command(h, id, code);
            }
            LRESULT(0)
        }
        ACTION => {
            on_command(h, w.0 as u16, BN_CLICKED);
            LRESULT(0)
        }
        REPLY => {
            match *Box::from_raw(l.0 as *mut Event) {
                Event::State(v) => on_state(h, v),
                Event::Error(command, e) => on_error(h, command, &e),
                Event::Reply(command, value) => on_reply(h, command, value),
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            let header = &*(l.0 as *const NMHDR);
            if header.idFrom == 100 {
                list_notify(h, l)
            } else {
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            for timer in [1, 2, TOGGLE_TIMER, HOVER_TIMER] {
                let _ = KillTimer(Some(h), timer);
            }
            {
                let mut s = ui();
                for object in s.fonts.into_iter().chain([s.ground_brush, s.input_brush]) {
                    let _ = DeleteObject(HGDIOBJ(object as *mut _));
                }
                s.children.clear();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, message, w, l),
    }
}
