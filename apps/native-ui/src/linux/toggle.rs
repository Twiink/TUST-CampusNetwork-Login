//! 侧栏日夜主题 Cairo 动画开关。

use gtk::{cairo, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

pub(super) fn theme_accessibility(toggle: &gtk::ToggleButton, dark: bool) {
    let name = if dark {
        "切换至白天模式"
    } else {
        "切换至黑夜模式"
    };
    toggle.set_tooltip_text(Some(name));
    toggle.update_property(&[gtk::accessible::Property::Label(name)]);
}
/// Size of the day/night toggle's drawing area: the pen's 5.625em × 2.5em switch at 16px per em
/// (90×40), plus 3px on each side for its outer highlight.
pub(super) const TOGGLE_BOX: (i32, i32) = (96, 46);
pub(super) const TOGGLE_EM: f64 = 16.0;
pub(super) const TOGGLE_W: f64 = 5.625;
pub(super) const TOGGLE_H: f64 = 2.5;
pub(super) const SUN_D: f64 = 2.125;
pub(super) const SUN_OFFSET: f64 = (TOGGLE_H - SUN_D) / 2.0;
/// While hovered the sun leans 0.187em towards the middle.
pub(super) const SUN_LEAN: f64 = 0.187;
/// Every transition in the pen is `0.3s ease`.
pub(super) const SWITCH_US: f64 = 300_000.0;
/// A CSS transition: retargeting starts a fresh 0.3 s run from the current value, as a browser
/// does when a transition is interrupted.
#[derive(Default)]
pub(super) struct Tween {
    from: f64,
    to: f64,
    value: f64,
    started: Option<i64>,
}
impl Tween {
    pub(super) fn at(value: f64) -> Self {
        Self {
            from: value,
            to: value,
            value,
            started: None,
        }
    }
    fn set(&mut self, to: f64) {
        if self.to != to {
            self.from = self.value;
            self.to = to;
            self.started = None;
        }
    }
    fn snap(&mut self) {
        self.value = self.to;
        self.from = self.to;
        self.started = None;
    }
    fn moving(&self) -> bool {
        self.value != self.to
    }
    fn step(&mut self, now: i64) {
        if !self.moving() {
            return;
        }
        let start = *self.started.get_or_insert(now);
        let k = ((now - start) as f64 / SWITCH_US).clamp(0.0, 1.0);
        self.value = self.from + (self.to - self.from) * ease(k);
        if k >= 1.0 {
            self.snap();
        }
    }
}
/// Frame state of the toggle. The tick callback only runs while a transition is in progress.
#[derive(Default)]
pub(super) struct Toggle {
    pub(super) night: bool,
    pub(super) hover: bool,
    /// Day 0 .. night 1: background colour, clouds, stars and the moon mask.
    pub(super) theme: Tween,
    /// The sun's left edge in em, hover lean included.
    pub(super) knob: Tween,
    pub(super) ticking: bool,
}
pub(super) fn knob_x(night: bool, hover: bool) -> f64 {
    let lean = if hover { SUN_LEAN } else { 0.0 };
    if night {
        TOGGLE_W - SUN_D - SUN_OFFSET - lean
    } else {
        SUN_OFFSET + lean
    }
}
pub(super) fn animations_enabled() -> bool {
    gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations())
}
/// Starts the frame clock for a switch or hover change; it stops itself once nothing moves.
pub(super) fn animate_toggle(anim: &Rc<RefCell<Toggle>>, area: &gtk::DrawingArea) {
    {
        let mut t = anim.borrow_mut();
        let (night, hover) = (t.night, t.hover);
        t.theme.set(if night { 1.0 } else { 0.0 });
        t.knob.set(knob_x(night, hover));
        if !animations_enabled() {
            t.theme.snap();
            t.knob.snap();
            drop(t);
            area.queue_draw();
            return;
        }
        if t.ticking {
            return;
        }
        t.ticking = true;
    }
    let anim = anim.clone();
    area.add_tick_callback(move |area, clock| {
        let now = clock.frame_time();
        let mut t = anim.borrow_mut();
        t.theme.step(now);
        t.knob.step(now);
        area.queue_draw();
        if t.theme.moving() || t.knob.moving() {
            glib::ControlFlow::Continue
        } else {
            t.ticking = false;
            glib::ControlFlow::Break
        }
    });
}
/// CSS `ease` (cubic-bezier(0.25, 0.1, 0.25, 1)).
pub(super) fn ease(t: f64) -> f64 {
    bezier(0.25, 0.1, 0.25, 1.0, t)
}
pub(super) fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let curve = |a: f64, b: f64, s: f64| {
        3.0 * (1.0 - s).powi(2) * s * a + 3.0 * (1.0 - s) * s * s * b + s.powi(3)
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if curve(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.0)
}
pub(super) fn rgb(hex: u32) -> (f64, f64, f64) {
    (
        ((hex >> 16) & 255) as f64 / 255.0,
        ((hex >> 8) & 255) as f64 / 255.0,
        (hex & 255) as f64 / 255.0,
    )
}
pub(super) fn mix(a: u32, b: u32, k: f64) -> (f64, f64, f64) {
    let (a, b) = (rgb(a), rgb(b));
    (
        a.0 + (b.0 - a.0) * k,
        a.1 + (b.1 - a.1) * k,
        a.2 + (b.2 - a.2) * k,
    )
}
pub(super) fn pill(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    let r = h.min(w) / 2.0;
    cr.new_sub_path();
    cr.arc(
        x + w - r,
        y + r,
        r,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI * 1.5,
    );
    cr.close_path();
}
pub(super) fn disc(cr: &cairo::Context, x: f64, y: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
}
pub(super) type Rect = (f64, f64, f64, f64);
/// CSS `box-shadow` on a pill (a circle when square). `shape` is the shadow's own box, already
/// offset and spread; the blur fades its edge over ±`blur`. An inset shadow fills outside `shape`.
pub(super) fn soft_shadow(
    cr: &cairo::Context,
    (x, y, w, h): Rect,
    blur: f64,
    color: (f64, f64, f64),
    alpha: f64,
    inset: bool,
) {
    const LAYERS: usize = 6;
    let each = 1.0 - (1.0 - alpha).powf(1.0 / LAYERS as f64);
    let _ = cr.save();
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.set_source_rgba(color.0, color.1, color.2, each);
    for i in 0..LAYERS {
        let e = blur * ((i as f64 + 0.5) / LAYERS as f64 * 2.0 - 1.0);
        if inset {
            cr.rectangle(x - 10.0, y - 10.0, w + 20.0, h + 20.0);
        }
        pill(cr, x - e, y - e, w + 2.0 * e, h + 2.0 * e);
        let _ = cr.fill();
    }
    let _ = cr.restore();
}
/// `box-shadow: inset ox oy blur color` on the pill `b`.
pub(super) fn inset_shadow(
    cr: &cairo::Context,
    b: Rect,
    (ox, oy): (f64, f64),
    blur: f64,
    color: (f64, f64, f64),
    alpha: f64,
) {
    let _ = cr.save();
    pill(cr, b.0, b.1, b.2, b.3);
    cr.clip();
    soft_shadow(cr, (b.0 + ox, b.1 + oy, b.2, b.3), blur, color, alpha, true);
    let _ = cr.restore();
}
/// The pen's cloud: a 1.25em circle plus its box-shadow copies, (x, y, spread) in em from the
/// circle's centre. Back puffs are listed after the front ones in CSS, so they paint beneath.
pub(super) const CLOUD_FRONT: [(f64, f64, f64); 8] = [
    (0.0, 0.0, 0.0),
    (0.937, 0.312, 0.0),
    (1.437, 0.375, 0.0),
    (2.187, 0.0, 0.0),
    (2.937, 0.312, 0.0),
    (3.625, -0.062, 0.0),
    (4.5, -0.312, 0.0),
    (4.625, -1.75, 0.437),
];
pub(super) const CLOUD_BACK: [(f64, f64, f64); 8] = [
    (-0.312, -0.312, 0.0),
    (0.5, -0.125, 0.0),
    (1.25, -0.062, 0.0),
    (2.0, -0.312, 0.0),
    (2.625, 0.0, 0.0),
    (3.375, -0.437, 0.0),
    (4.0, -0.625, 0.0),
    (4.125, -2.125, 0.437),
];
/// Centres of the seven sparkles in the pen's star SVG (viewBox 144×55).
pub(super) const SPARKLES: [(f64, f64); 7] = [
    (136.996, 4.3545),
    (34.9956, 23.3545),
    (3.9956, 36.3545),
    (57.9956, 25.3545),
    (84.9956, 25.3545),
    (139.996, 36.3545),
    (102.996, 50.3545),
];
/// One sparkle as cubic segments around its centre, starting from the left tip (-3.9956, 0).
pub(super) const SPARKLE: [[f64; 6]; 9] = [
    [-2.8842, -0.055, -1.9405, -0.5042, -1.1643, -1.3476],
    [-0.3881, -2.191, 0.0, -3.1903, 0.0, -4.3545],
    [0.0, -3.1903, 0.3881, -2.191, 1.1643, -1.3476],
    [1.9405, -0.5042, 2.8842, -0.0642, 4.0044, 0.0],
    [3.2723, 0.0366, 2.602, 0.2475, 1.9846, 0.6508],
    [1.376, 1.045, 0.8908, 1.5767, 0.5292, 2.2368],
    [0.1764, 2.8968, 0.0, 3.6027, 0.0, 4.3728],
    [0.0, 3.2085, -0.3881, 2.2001, -1.1643, 1.3567],
    [-1.9405, 0.5042, -2.8842, 0.055, -3.9956, 0.0],
];
/// Moon craters: (left, top, size) in em inside the moon mask.
pub(super) const CRATERS: [(f64, f64, f64); 3] =
    [(0.3, 0.75, 0.75), (1.375, 0.9, 0.375), (0.8, 0.3, 0.25)];
/// Day/night switch ported from CodePen linxiang-webcraft/pvbvLBN ("Animated Day/Night Theme
/// Toggle", kept as `design/toggle-pen.html`), drawn in its em units: the sun knob slides right
/// while a moon mask slides over it, the clouds sink away and the stars drop in.
pub(super) fn draw_toggle(cr: &cairo::Context, width: i32, height: i32, t: &Toggle) {
    let _ = cr.save();
    cr.translate(
        (width as f64 - TOGGLE_W * TOGGLE_EM) / 2.0,
        (height as f64 - TOGGLE_H * TOGGLE_EM) / 2.0,
    );
    cr.scale(TOGGLE_EM, TOGGLE_EM);
    let k = t.theme.value.clamp(0.0, 1.0);
    let frame = (0.0, 0.0, TOGGLE_W, TOGGLE_H);
    let black = (0.0, 0.0, 0.0);
    // Outer highlight: 0.06em 0.06em 0.125em rgba(255, 255, 255, 0.94).
    soft_shadow(
        cr,
        (0.06, 0.06, TOGGLE_W, TOGGLE_H),
        0.125,
        (1.0, 1.0, 1.0),
        0.94,
        false,
    );
    let _ = cr.save();
    pill(cr, frame.0, frame.1, frame.2, frame.3);
    cr.clip();
    let bg = mix(0x3d7eae, 0x1d1f2c, k);
    cr.set_source_rgb(bg.0, bg.1, bg.2);
    let _ = cr.paint();
    // Clouds hang from (0.3em, 2em) and sink 3em at night.
    let (cx, cy) = (0.3 + 0.625, 2.0 + 0.625 + 3.0 * k);
    for (puffs, color) in [(CLOUD_BACK, 0xaacadf), (CLOUD_FRONT, 0xf3fdff)] {
        let c = rgb(color);
        cr.set_source_rgb(c.0, c.1, c.2);
        for (dx, dy, spread) in puffs {
            disc(cr, cx + dx, cy + dy, 0.625 + spread);
        }
        let _ = cr.fill();
    }
    // Stars: 2.75em wide at 0.3em; 2em above the frame by day, 0.5em down at night.
    let _ = cr.save();
    cr.translate(0.3, -2.0 + 2.5 * k);
    cr.scale(2.75 / 144.0, 2.75 / 144.0);
    for (x, y) in SPARKLES {
        cr.move_to(x - 3.9956, y);
        for [a, b, c, d, e, f] in SPARKLE {
            cr.curve_to(x + a, y + b, x + c, y + d, x + e, y + f);
        }
        cr.close_path();
    }
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let _ = cr.fill();
    let _ = cr.restore();
    // Sun: box-shadows paint last-listed first, so the halo rings go under the drop shadows.
    let sun = (t.knob.value, SUN_OFFSET, SUN_D, SUN_D);
    let r = SUN_D / 2.0;
    let (sx, sy) = (sun.0 + r, sun.1 + r);
    for spread in [1.875, 1.25, 0.625] {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.1);
        disc(cr, sx, sy, r + spread);
        let _ = cr.fill();
    }
    soft_shadow(
        cr,
        (sun.0, sun.1 + 0.05, SUN_D, SUN_D),
        0.125,
        black,
        0.25,
        false,
    );
    soft_shadow(
        cr,
        (sun.0 + 0.05, sun.1 + 0.125, SUN_D, SUN_D),
        0.125,
        black,
        0.25,
        false,
    );
    let gold = rgb(0xecca2f);
    cr.set_source_rgb(gold.0, gold.1, gold.2);
    disc(cr, sx, sy, r);
    let _ = cr.fill();
    inset_shadow(cr, sun, (0.0, -0.05), 0.05, rgb(0xa1872a), 1.0);
    inset_shadow(cr, sun, (0.05, 0.05), 0.05, rgb(0xfeffef), 0.61);
    // Moon mask: slides in from the right, clipped to the sun's circle.
    let _ = cr.save();
    disc(cr, sx, sy, r);
    cr.clip();
    let moon = (sun.0 + SUN_D * (1.0 - k), sun.1, SUN_D, SUN_D);
    let grey = rgb(0xc4c9d1);
    cr.set_source_rgb(grey.0, grey.1, grey.2);
    disc(cr, moon.0 + r, moon.1 + r, r);
    let _ = cr.fill();
    inset_shadow(cr, moon, (0.0, -0.062), 0.062, rgb(0x969696), 1.0);
    inset_shadow(cr, moon, (0.062, 0.062), 0.062, rgb(0xfeffef), 0.61);
    let pit = rgb(0x959db1);
    for (left, top, size) in CRATERS {
        let crater = (moon.0 + left, moon.1 + top, size, size);
        cr.set_source_rgb(pit.0, pit.1, pit.2);
        disc(cr, crater.0 + size / 2.0, crater.1 + size / 2.0, size / 2.0);
        let _ = cr.fill();
        inset_shadow(cr, crater, (0.0, 0.03), 0.06, black, 0.25);
    }
    let _ = cr.restore();
    // The container's ::after: inset 0 0.05em 0.187em rgba(0, 0, 0, 0.5).
    inset_shadow(cr, frame, (0.0, 0.05), 0.187, black, 0.5);
    let _ = cr.restore();
    let _ = cr.restore();
}
