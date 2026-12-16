#![allow(unsafe_op_in_unsafe_fn)]
//! Native modal forms for account and WiFi settings.

use super::*;
use std::cell::RefCell;

const MARGIN: i32 = 20;
const WIDTH: i32 = 440;
const DISCLOSURE: u16 = 100;
const ERROR: u16 = 101;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Always,
    Accounts,
    Advanced,
}

struct Row {
    section: Section,
    height: i32,
    controls: Vec<(HWND, Pos)>,
}

pub(super) struct Form {
    window: HWND,
    font: HFONT,
    dpi: u32,
    rows: Vec<Row>,
    expanded: bool,
    auth_id: Option<u16>,
    offset: i32,
    wheel_rest: i32,
}

impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

impl Form {
    unsafe fn control(
        &self,
        class: PCWSTR,
        value: &str,
        id: u16,
        style: u32,
        extended: WINDOW_EX_STYLE,
    ) -> HWND {
        let value = wide(value);
        let control = CreateWindowExW(
            extended,
            class,
            PCWSTR(value.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
            0,
            0,
            0,
            0,
            Some(self.window),
            Some(HMENU(id as usize as *mut _)),
            None,
            None,
        )
        .unwrap_or_default();
        SendMessageW(
            control,
            WM_SETFONT,
            Some(WPARAM(self.font.0 as usize)),
            None,
        );
        control
    }

    pub(super) unsafe fn note(&mut self, section: Section, note: &str) {
        let label = self.control(
            w!("STATIC"),
            note,
            0,
            SS_NOPREFIX.0,
            WINDOW_EX_STYLE::default(),
        );
        self.rows.push(Row {
            section,
            height: 30,
            controls: vec![(label, (0, 4, WIDTH, 24))],
        });
    }

    /// Labels precede their EDIT widgets in tab order. Numeric fields are ordinary EDITs.
    pub(super) unsafe fn field(
        &mut self,
        section: Section,
        id: u16,
        title: &str,
        value: &str,
        style: u32,
    ) {
        let label = self.control(
            w!("STATIC"),
            title,
            0,
            SS_NOPREFIX.0,
            WINDOW_EX_STYLE::default(),
        );
        let edit = self.control(
            w!("EDIT"),
            value,
            id,
            WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | style,
            WS_EX_CLIENTEDGE,
        );
        self.rows.push(Row {
            section,
            height: 62,
            controls: vec![(label, (0, 0, WIDTH, 21)), (edit, (0, 23, WIDTH, 32))],
        });
    }

    pub(super) unsafe fn select(
        &mut self,
        section: Section,
        id: u16,
        title: &str,
        options: &[String],
        selected: usize,
    ) {
        let label = self.control(
            w!("STATIC"),
            title,
            0,
            SS_NOPREFIX.0,
            WINDOW_EX_STYLE::default(),
        );
        let combo = self.control(
            w!("COMBOBOX"),
            "",
            id,
            WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32,
            WINDOW_EX_STYLE::default(),
        );
        for option in options {
            let option = wide(option);
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(option.as_ptr() as isize)),
            );
        }
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(selected)), None);
        self.rows.push(Row {
            section,
            height: 62,
            controls: vec![(label, (0, 0, WIDTH, 21)), (combo, (0, 23, WIDTH, 172))],
        });
    }

    unsafe fn checkbox(&self, id: u16, title: &str, enabled: bool) -> HWND {
        let check = self.control(
            w!("BUTTON"),
            title,
            id,
            WS_TABSTOP.0 | (BS_AUTOCHECKBOX | BS_NOTIFY) as u32,
            WINDOW_EX_STYLE::default(),
        );
        SendMessageW(check, BM_SETCHECK, Some(WPARAM(usize::from(enabled))), None);
        check
    }

    pub(super) unsafe fn check(&mut self, section: Section, id: u16, title: &str, enabled: bool) {
        let control = self.checkbox(id, title, enabled);
        self.rows.push(Row {
            section,
            height: 36,
            controls: vec![(control, (0, 0, WIDTH, 30))],
        });
    }

    pub(super) unsafe fn auth(&mut self, id: u16, enabled: bool) {
        self.auth_id = Some(id);
        self.check(Section::Always, id, "需要校园网认证", enabled);
    }

    pub(super) unsafe fn ordered_account(
        &mut self,
        id: u16,
        title: &str,
        enabled: bool,
        order: usize,
    ) {
        let check = self.checkbox(id, title, enabled);
        let label = self.control(
            w!("STATIC"),
            "顺序",
            0,
            SS_NOPREFIX.0,
            WINDOW_EX_STYLE::default(),
        );
        let edit = self.control(
            w!("EDIT"),
            &order.to_string(),
            id + 1,
            WS_TABSTOP.0 | (ES_NUMBER | ES_CENTER) as u32,
            WS_EX_CLIENTEDGE,
        );
        self.rows.push(Row {
            section: Section::Accounts,
            height: 38,
            controls: vec![
                (check, (0, 0, WIDTH - 124, 30)),
                (label, (WIDTH - 112, 5, 36, 24)),
                (edit, (WIDTH - 70, 0, 70, 30)),
            ],
        });
    }

    pub(super) unsafe fn advanced(&mut self, expanded: bool) {
        self.expanded = expanded;
        let title = if expanded {
            "收起高级选项"
        } else {
            "高级选项"
        };
        let button = self.control(
            w!("BUTTON"),
            title,
            DISCLOSURE,
            WS_TABSTOP.0 | BS_NOTIFY as u32,
            WINDOW_EX_STYLE::default(),
        );
        self.rows.push(Row {
            section: Section::Always,
            height: 44,
            controls: vec![(button, (0, 0, 128, 32))],
        });
    }

    unsafe fn actions(&mut self, submit: &str) {
        let error = self.control(
            w!("STATIC"),
            "",
            ERROR,
            SS_NOPREFIX.0,
            WINDOW_EX_STYLE::default(),
        );
        self.rows.push(Row {
            section: Section::Always,
            height: 26,
            controls: vec![(error, (0, 0, WIDTH, 24))],
        });
        let cancel = self.control(
            w!("BUTTON"),
            "取消",
            IDCANCEL.0 as u16,
            WS_TABSTOP.0 | BS_NOTIFY as u32,
            WINDOW_EX_STYLE::default(),
        );
        let save = self.control(
            w!("BUTTON"),
            submit,
            IDOK.0 as u16,
            WS_TABSTOP.0 | (BS_DEFPUSHBUTTON | BS_NOTIFY) as u32,
            WINDOW_EX_STYLE::default(),
        );
        self.rows.push(Row {
            section: Section::Always,
            height: 36,
            controls: vec![
                (cancel, (WIDTH - 206, 0, 86, 34)),
                (save, (WIDTH - 110, 0, 110, 34)),
            ],
        });
        SendMessageW(
            self.window,
            DM_SETDEFID,
            Some(WPARAM(IDOK.0 as usize)),
            None,
        );
    }

    unsafe fn visible(&self, section: Section) -> bool {
        match section {
            Section::Always => true,
            Section::Advanced => self.expanded,
            Section::Accounts => self.auth_id.is_some_and(|id| checked(self.window, id)),
        }
    }

    unsafe fn height(&self) -> i32 {
        self.rows
            .iter()
            .filter(|row| self.visible(row.section))
            .map(|row| row.height)
            .sum::<i32>()
            + 2 * MARGIN
    }

    unsafe fn resize(&mut self, owner: HWND) {
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let work = info.rcWork;
        let mut rect = RECT {
            right: scale(WIDTH + 2 * MARGIN, self.dpi),
            bottom: scale(self.height(), self.dpi),
            ..Default::default()
        };
        let style = WINDOW_STYLE(GetWindowLongW(self.window, GWL_STYLE) as u32);
        let extended = WINDOW_EX_STYLE(GetWindowLongW(self.window, GWL_EXSTYLE) as u32);
        let _ = AdjustWindowRectExForDpi(&mut rect, style, false, extended, self.dpi);
        let width = (rect.right - rect.left).min(work.right - work.left);
        let height = (rect.bottom - rect.top).min(work.bottom - work.top);
        let mut parent = RECT::default();
        let _ = GetWindowRect(owner, &mut parent);
        let x = ((parent.left + parent.right - width) / 2).clamp(work.left, work.right - width);
        let y = ((parent.top + parent.bottom - height) / 2).clamp(work.top, work.bottom - height);
        let _ = SetWindowPos(
            self.window,
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        self.layout(None);
    }

    unsafe fn layout(&mut self, focus: Option<HWND>) {
        let height = client(self.window).bottom * 96 / self.dpi as i32;
        if let Some(focus) = focus {
            let mut y = MARGIN;
            for row in self.rows.iter().filter(|row| self.visible(row.section)) {
                if row.controls.iter().any(|(control, _)| *control == focus) {
                    self.offset = self.offset.clamp((y + row.height - height).max(0), y);
                    break;
                }
                y += row.height;
            }
        }
        self.offset = self.offset.clamp(0, (self.height() - height).max(0));
        let mut y = MARGIN - self.offset;
        for row in &self.rows {
            let visible = self.visible(row.section);
            let flags = SWP_NOZORDER
                | SWP_NOACTIVATE
                | if visible {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
            for (control, (x, top, width, height)) in &row.controls {
                let _ = SetWindowPos(
                    *control,
                    None,
                    scale(x + MARGIN, self.dpi),
                    scale(y + top, self.dpi),
                    scale(*width, self.dpi),
                    scale(*height, self.dpi),
                    flags,
                );
            }
            if visible {
                y += row.height;
            }
        }
        let _ = InvalidateRect(Some(self.window), None, true);
    }
}

struct Session<'a> {
    owner: HWND,
    title: &'a str,
    submit: &'a str,
    build: &'a dyn Fn(&mut Form),
    save: &'a dyn Fn(HWND) -> Result<Value, &'static str>,
    form: RefCell<Option<Form>>,
    result: RefCell<Option<Value>>,
}

pub(super) unsafe fn show(
    owner: HWND,
    title: &str,
    submit: &str,
    build: impl Fn(&mut Form),
    save: impl Fn(HWND) -> Result<Value, &'static str>,
) -> Option<Value> {
    // Standard DLGTEMPLATE, followed by empty menu, class and title entries.
    // The dialog manager owns modality, Tab traversal and Enter/Esc.
    #[repr(C, align(4))]
    struct Template {
        style: u32,
        extended: u32,
        items: u16,
        x: i16,
        y: i16,
        width: i16,
        height: i16,
        menu: u16,
        class: u16,
        title: u16,
    }
    let template = Template {
        style: (WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN).0 | DS_MODALFRAME as u32,
        extended: 0,
        items: 0,
        x: 0,
        y: 0,
        width: 260,
        height: 230,
        menu: 0,
        class: 0,
        title: 0,
    };
    let session = Session {
        owner,
        title,
        submit,
        build: &build,
        save: &save,
        form: RefCell::new(None),
        result: RefCell::new(None),
    };
    let result = DialogBoxIndirectParamW(
        GetModuleHandleW(None).ok().map(Into::into),
        (&template as *const Template).cast(),
        Some(owner),
        Some(dialog_proc),
        LPARAM(&session as *const Session<'_> as isize),
    );
    if result == -1 {
        feedback(owner, "无法打开配置表单");
    }
    session.result.into_inner()
}

unsafe extern "system" fn dialog_proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, l.0);
        let session = &*(l.0 as *const Session<'_>);
        let title = wide(session.title);
        let _ = SetWindowTextW(h, PCWSTR(title.as_ptr()));
        let dpi = GetDpiForWindow(h).max(96);
        let mut form = Form {
            window: h,
            dpi,
            font: appearance::font(14, 400, dpi, 0),
            rows: Vec::new(),
            expanded: false,
            auth_id: None,
            offset: 0,
            wheel_rest: 0,
        };
        (session.build)(&mut form);
        form.actions(session.submit);
        form.resize(session.owner);
        appearance::titlebar(h, ui().dark);
        *session.form.borrow_mut() = Some(form);
        return 1;
    }
    let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Session<'_>;
    let Some(session) = ptr.as_ref() else {
        return 0;
    };
    match message {
        WM_CLOSE => {
            let _ = EndDialog(h, 0);
            1
        }
        WM_COMMAND => {
            let id = (w.0 & 0xffff) as u16;
            let code = (w.0 >> 16) as u32;
            if code == BN_CLICKED && id as i32 == IDOK.0 {
                match (session.save)(h) {
                    Ok(value) => {
                        *session.result.borrow_mut() = Some(value);
                        let _ = EndDialog(h, 1);
                    }
                    Err(error) => {
                        let error = wide(error);
                        let _ = SetDlgItemTextW(h, ERROR as i32, PCWSTR(error.as_ptr()));
                        if let Ok(label) = GetDlgItem(Some(h), ERROR as i32)
                            && let Ok(mut state) = session.form.try_borrow_mut()
                            && let Some(form) = state.as_mut()
                        {
                            form.layout(Some(label));
                        }
                    }
                }
                return 1;
            }
            if code == BN_CLICKED && id as i32 == IDCANCEL.0 {
                let _ = EndDialog(h, 0);
                return 1;
            }
            let Ok(mut state) = session.form.try_borrow_mut() else {
                return 0;
            };
            let Some(form) = state.as_mut() else {
                return 0;
            };
            if code == BN_CLICKED && (id == DISCLOSURE || Some(id) == form.auth_id) {
                if id == DISCLOSURE {
                    form.expanded = !form.expanded;
                    let title = wide(if form.expanded {
                        "收起高级选项"
                    } else {
                        "高级选项"
                    });
                    let _ = SetDlgItemTextW(h, DISCLOSURE as i32, PCWSTR(title.as_ptr()));
                }
                form.resize(session.owner);
                return 1;
            }
            if (code == EN_SETFOCUS || code == BN_SETFOCUS || code == CBN_SETFOCUS) && l.0 != 0 {
                form.layout(Some(HWND(l.0 as *mut _)));
            }
            0
        }
        WM_MOUSEWHEEL => {
            if let Ok(mut state) = session.form.try_borrow_mut()
                && let Some(form) = state.as_mut()
            {
                let total = form.wheel_rest - ((w.0 >> 16) as i16 as i32) * 64;
                form.wheel_rest = total % 120;
                form.offset += total / 120;
                form.layout(None);
            }
            1
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let ui = ui();
            let palette = Palette::new(ui.dark);
            let dc = HDC(w.0 as *mut _);
            let input = message == WM_CTLCOLOREDIT;
            let ink = if l.0 != 0 && GetDlgCtrlID(HWND(l.0 as *mut _)) == ERROR as i32 {
                Ink::Bad.color(ui.dark)
            } else {
                palette.text
            };
            SetTextColor(dc, ink);
            SetBkColor(dc, if input { palette.field } else { palette.ground });
            if input {
                ui.input_brush
            } else {
                ui.ground_brush
            }
        }
        _ => 0,
    }
}
