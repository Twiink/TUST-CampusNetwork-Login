#![allow(unsafe_op_in_unsafe_fn)]
//! Windows 日志页：筛选栏、分页列表、暗色主题适配与详情页。

use super::*;

const INSET: i32 = 12;
const INNER: i32 = CW - 2 * INSET;
const PREVIOUS: u16 = 93;
const NEXT: u16 = 94;

pub(super) fn reload_logs() {
    let q = {
        let mut s = ui();
        s.query.cursor = None;
        s.cursors.clear();
        s.query.clone()
    };
    send(Command::Logs(q));
}
/// Apply the toolbar fields and return to the first page.
pub(super) unsafe fn apply_log_filter(h: HWND) {
    let hours = text(h, 122);
    let hours = if hours.trim().is_empty() {
        Ok(0)
    } else {
        hours.trim().parse::<u64>()
    };
    let Ok(hours @ 0..=168) = hours else {
        feedback(h, "请输入 0–168 小时");
        return;
    };
    let keyword = text(h, 120);
    let source = text(h, 121).trim().to_string();
    {
        let mut s = ui();
        s.query.keyword = keyword;
        s.query.source = source;
        s.query.start_time = (hours > 0).then(|| now_ms().saturating_sub(hours * 3_600_000));
    }
    reload_logs();
}
/// 日志页：筛选工具栏、分页行、详情与导出操作。
pub(super) unsafe fn logs_page(h: HWND) {
    let (query, rows, dark) = {
        let s = ui();
        (s.query.clone(), s.rows.len(), s.dark)
    };
    let (dpi, k) = {
        let s = ui();
        (s.dpi, s.layout_scale)
    };
    label(
        h,
        0,
        (0, 8, 140, 30),
        "运行日志",
        single(Font::Title, Ink::Text),
    );
    label(
        h,
        0,
        (144, 11, CW - 206, 26),
        "保留最近 7 天，点击记录查看详情",
        single(Font::Small, Ink::Secondary),
    );
    click(
        h,
        (CW - 44, 3, 44, 36),
        "搜索 / 刷新",
        Btn::Refresh,
        |h| apply_log_filter(h),
    );

    let panel = surface(0, 52, CW, 0, Surface::Field);
    let mut y = 64;
    let hours = query
        .start_time
        .map(|start| {
            (now_ms().saturating_sub(start) / 3_600_000)
                .clamp(1, 168)
                .to_string()
        })
        .unwrap_or_default();
    let toolbar = [
        (
            120,
            INSET,
            INNER - 330,
            "搜索全部保留历史",
            "搜索消息或详情",
        ),
        (121, CW - 330, 128, "来源", "全部来源"),
        (122, CW - 190, 92, "最近小时", "最近小时"),
    ];
    let mut tips = vec![];
    for (id, x, width, name, cue) in toolbar {
        anchor_at(h, (x, y, width, 2), name);
        let (key, value, style) = match id {
            120 => ("log.keyword", query.keyword.clone(), 0),
            121 => ("log.source", query.source.clone(), 0),
            _ => ("log.hours", hours.clone(), ES_NUMBER as u32),
        };
        let edit = field(
            h,
            id,
            (x, y, width, 36),
            &draft(key, &value),
            cue,
            Some(key),
            style,
        );
        tips.push((
            edit,
            if id == 122 {
                "最近小时（留空或 0 表示全部）"
            } else {
                name
            },
        ));
    }
    click(h, (CW - 86, y, 74, 36), "筛选", Btn::Normal, |h| {
        apply_log_filter(h)
    });
    y += 36 + 12;
    let levels = ["", "info", "success", "warn", "error", "debug"];
    let first = reserve(levels.len() as u16);
    let group: Vec<u16> = (0..levels.len() as u16).map(|i| first + i).collect();
    // `.seg`: the levels sit in one field-coloured strip, 3px inside its border.
    let titles: Vec<&str> = levels
        .iter()
        .map(|value| {
            if value.is_empty() {
                "全部"
            } else {
                level_label(value)
            }
        })
        .collect();
    let widths: Vec<i32> = titles
        .iter()
        .map(|title| width_of(title, Font::Small) + 22)
        .collect();
    surface(INSET, y, widths.iter().sum::<i32>() + 6, 34, Surface::Field);
    let mut x = INSET + 3;
    for (i, value) in levels.into_iter().enumerate() {
        let id = first + i as u16;
        let title = titles[i];
        let width = widths[i];
        let group = group.clone();
        register(
            id,
            act(move |h| {
                select(h, &group, id);
                ui().query.level = value.into();
                reload_logs();
            }),
        );
        let active = query.level == value || (value.is_empty() && query.level == "all");
        let c = Control {
            btn: Btn::Pill(active),
            ..at(Kind::Button, id, (x, y + 3, width, 28))
        };
        make(h, w!("BUTTON"), title, c, 0);
        x += width;
    }
    x += 3;
    // Single line, so the count never wraps.
    label(
        h,
        91,
        (x + 12, y + 7, CW - INSET - x - 12, 20),
        "",
        Look {
            align: 2,
            ..single(Font::Tiny, Ink::Secondary)
        },
    );
    y += 34 + 12;
    surface(INSET, y, INNER, 1, Surface::Ink);
    let list_top = y + 1;
    let list_height = (client(h).bottom * 96 / dpi as i32 - TOP - list_top - 104).max(128);
    let c = at(Kind::List, 100, (INSET, list_top, INNER, list_height));
    let list = make(
        h,
        WC_LISTVIEWW,
        "",
        c,
        LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOCOLUMNHEADER,
    );
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        Some(WPARAM(
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as usize,
        )),
        Some(LPARAM(
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize,
        )),
    );
    for (index, (title, width)) in [
        ("时间", 176),
        ("级别", 64),
        ("来源", 120),
        ("消息", INNER - 176 - 64 - 120),
    ]
    .into_iter()
    .enumerate()
    {
        let mut title = wide(title);
        let column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: scale((width as f64 * k) as i32, dpi),
            pszText: PWSTR(title.as_mut_ptr()),
            ..Default::default()
        };
        SendMessageW(
            list,
            LVM_INSERTCOLUMNW,
            Some(WPARAM(index)),
            Some(LPARAM((&column as *const LVCOLUMNW) as isize)),
        );
    }
    color_list(list, dark);
    SendMessageW(list, LVM_SETITEMCOUNT, Some(WPARAM(rows)), None);
    label(
        h,
        92,
        (INSET, list_top + (list_height - 54) / 2, INNER, 54),
        "正在读取日志…",
        centered(Font::Normal, Ink::Secondary),
    );
    y = list_top + list_height + 1;
    surface(INSET, y, INNER, 1, Surface::Rule);
    y += 12;
    // Footer: paging on the left; scope and format dropdowns, export and clear on the right,
    // all 36 high on one line.
    let pager = width_of("上一页", Font::Medium) + 30;
    register(
        PREVIOUS,
        act(|h| {
            let q = {
                let mut s = ui();
                let Some(cursor) = s.cursors.pop() else {
                    return;
                };
                s.query.cursor = cursor;
                s.query.clone()
            };
            if send(Command::Logs(q)) {
                enable_log_paging(h, false, false);
            }
        }),
    );
    register(
        NEXT,
        act(|h| {
            let q = {
                let mut s = ui();
                let Some(next) = s.next.clone() else {
                    return;
                };
                let old = s.query.cursor.clone();
                s.cursors.push(old);
                s.query.cursor = Some(next);
                s.query.clone()
            };
            if send(Command::Logs(q)) {
                enable_log_paging(h, false, false);
            }
        }),
    );
    for (id, x, title) in [
        (PREVIOUS, INSET, "上一页"),
        (NEXT, INSET + pager + 8, "下一页"),
    ] {
        let control = at(Kind::Button, id, (x, y, pager, 36));
        make(h, w!("BUTTON"), title, control, 0);
    }
    let export_width = width_of("导出日志", Font::Medium) + 30;
    let clear_width = width_of("清除日志", Font::Medium) + 30;
    let menu = 132;
    let x = CW - INSET - clear_width - 8 - export_width - 12 - menu - 10 - menu;
    let scope = ["全部保留日志".to_string(), "当前筛选结果".to_string()];
    let chosen = usize::from(draft("log.scope", "0") == "1");
    let first_menu = ui().next_id;
    dropdown(
        h,
        (x, y, menu),
        "导出范围",
        &scope,
        chosen,
        true,
        |_, i| set_draft("log.scope", &i.to_string()),
    );
    let x = x + menu + 10;
    let formats = ["可读文本 LOG".to_string(), "结构化 JSON".to_string()];
    let chosen = usize::from(draft("log.format", "0") == "1");
    dropdown(h, (x, y, menu), "格式", &formats, chosen, true, |_, i| {
        set_draft("log.format", &i.to_string())
    });
    for (id, name) in [(first_menu, "导出范围"), (first_menu + 1, "格式")] {
        if let Ok(combo) = GetDlgItem(Some(h), id as i32) {
            tips.push((combo, name));
        }
    }
    click(
        h,
        (
            CW - INSET - clear_width - 8 - export_width,
            y,
            export_width,
            36,
        ),
        "导出日志",
        Btn::Normal,
        |_| {
            let query = if draft("log.scope", "0") == "1" {
                let mut q = ui().query.clone();
                q.cursor = None;
                q
            } else {
                LogQuery::default()
            };
            let format = if draft("log.format", "0") == "1" {
                "json"
            } else {
                "text"
            };
            send(Command::ExportLogs {
                query,
                format: format.into(),
            });
        },
    );
    click(
        h,
        (CW - INSET - clear_width, y, clear_width, 36),
        "清除日志",
        Btn::Danger,
        |h| {
            if MessageBoxW(
                Some(h),
                w!("清空全部保留日志？此操作无法撤销。"),
                w!("清除日志"),
                MB_YESNO | MB_ICONWARNING,
            ) == IDYES
            {
                send(Command::ClearLogs);
            }
        },
    );
    set_bottom(panel, y + 48);
    tooltips(h, &tips);
    log_status(h, None);
    send(Command::Logs(query));
}

pub(super) unsafe fn enable_log_paging(h: HWND, previous: bool, next: bool) {
    for (id, enabled) in [(PREVIOUS, previous), (NEXT, next)] {
        if let Ok(button) = GetDlgItem(Some(h), id as i32) {
            let _ = EnableWindow(button, enabled);
        }
    }
}

pub(super) unsafe fn color_list(list: HWND, dark: bool) {
    let p = Palette::new(dark);
    SendMessageW(
        list,
        LVM_SETBKCOLOR,
        None,
        Some(LPARAM(p.ground.0 as isize)),
    );
    SendMessageW(
        list,
        LVM_SETTEXTBKCOLOR,
        None,
        Some(LPARAM(p.ground.0 as isize)),
    );
    SendMessageW(
        list,
        LVM_SETTEXTCOLOR,
        None,
        Some(LPARAM(p.text.0 as isize)),
    );
}
/// Count line and empty state; `total` is known once a Logs reply arrived.
pub(super) unsafe fn log_status(h: HWND, total: Option<u64>) {
    let (loaded, filtered, previous, next) = {
        let s = ui();
        let q = &s.query;
        (
            s.rows.len() as u64,
            !q.keyword.is_empty()
                || !q.source.is_empty()
                || q.start_time.is_some()
                || !(q.level.is_empty() || q.level == "all"),
            !s.cursors.is_empty(),
            s.next.is_some(),
        )
    };
    enable_log_paging(h, previous, next);
    if let Some(total) = total {
        set_text(
            h,
            91,
            &format!("共 {} 条，已加载 {loaded} 条", total.max(loaded)),
        );
        set_text(
            h,
            92,
            if filtered {
                "没有匹配的日志"
            } else {
                "暂无日志记录\n记录会在连接、认证或设置变更后显示"
            },
        );
    }
    if let Ok(list) = GetDlgItem(Some(h), 100) {
        let _ = ShowWindow(list, if loaded == 0 { SW_HIDE } else { SW_SHOW });
    }
    if let Ok(empty) = GetDlgItem(Some(h), 92) {
        let _ = ShowWindow(empty, if loaded == 0 { SW_SHOW } else { SW_HIDE });
    }
}
pub(super) fn detail_text(entry: &Value) -> String {
    format!(
        "{}{}",
        entry["message"].as_str().unwrap_or(""),
        if entry["data"].is_null() {
            String::new()
        } else {
            format!(
                "\r\n\r\n{}",
                serde_json::to_string_pretty(&entry["data"])
                    .unwrap_or_default()
                    .replace('\n', "\r\n")
            )
        }
    )
}
pub(super) unsafe fn detail_page(h: HWND) {
    let (entry, bias) = {
        let s = ui();
        (s.detail.clone(), s.bias)
    };
    let top = heading(h, 0, 8, CW, "日志详情", "") + 14;
    let kind = entry["level"].as_str().unwrap_or("");
    badge(
        h,
        0,
        top,
        level_label(kind),
        Badge::Level(level_index(kind)),
    );
    let top = top + 30;
    let top = para(
        h,
        0,
        top,
        CW,
        &format_time(entry["timestamp"].as_u64().unwrap_or(0), bias),
        single(Font::Mono, Ink::Secondary),
    ) + 4;
    let top = para(
        h,
        0,
        top,
        CW,
        entry["source"].as_str().unwrap_or("应用"),
        single(Font::Normal, Ink::Secondary),
    ) + 12;
    surface(0, top, CW, 300, Surface::Field);
    let c = Control {
        look: look(Font::Mono, Ink::Text),
        field: true,
        ..at(Kind::ReadOnly, 160, (12, top + 12, CW - 24, 276))
    };
    make(
        h,
        w!("EDIT"),
        &detail_text(&entry),
        c,
        ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL.0,
    );
    let top = top + 316;
    click(h, (0, top, 120, 36), "复制详情", Btn::Normal, |h| {
        if let Ok(edit) = GetDlgItem(Some(h), 160) {
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            SendMessageW(edit, WM_COPY, None, None);
            feedback(h, "已复制日志详情");
        }
    });
    click(h, (128, top, 120, 36), "返回日志", Btn::Normal, |h| {
        go(h, LOGS)
    });
}
