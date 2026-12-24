use std::sync::LazyLock;

use iced::{
    Color,
    widget::{Svg, svg},
    window,
};

macro_rules! path {
    ($shape:literal) => {
        concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d=""#, $shape, r#""/></svg>"#)
    };
}

macro_rules! handle {
    ($name:ident, $bytes:expr) => {
        pub static $name: LazyLock<svg::Handle> =
            LazyLock::new(|| svg::Handle::from_memory($bytes));
    };
}

const LOGO_SVG: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#,
    r##"<rect x="1.5" y="1.5" width="21" height="21" rx="5.5" fill="#213c38" stroke="#2f5a52" stroke-width="1"/>"##,
    r##"<path d="M16.31 7.54A6.2 6.2 0 1 0 16.31 16.46" fill="none" stroke="#83e2c6" stroke-width="2.2" stroke-linecap="round"/>"##,
    r##"<path d="M10.75 9.65L14.82 12 10.75 14.35Z" fill="#f1f3f6" stroke="#f1f3f6" stroke-width="1.5" stroke-linejoin="round"/>"##,
    r#"</svg>"#,
);
pub(crate) const APP_ICON_SIZE: u16 = 64;

handle!(
    FOLDER,
    path!("M2 7V5a1 1 0 0 1 1-1h6l3 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2ZM2 9h20")
        .as_bytes()
);
handle!(
    ADD,
    path!(
        "M2 7V5a1 1 0 0 1 1-1h6l3 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2ZM9 13h6m-3-3v6"
    )
    .as_bytes()
);
handle!(OPEN, path!("M7 10l5 5 5-5").as_bytes());
handle!(CLOSED, path!("M10 7l5 5-5 5").as_bytes());
handle!(
    WAVE,
    path!("M3 10v4m4-8v12m5-15v18m5-13v8m4-6v4").as_bytes()
);
handle!(PREV, path!("M5 5v14M19 5L8 12l11 7Z").as_bytes());
handle!(NEXT, path!("M19 5v14M5 5l11 7-11 7Z").as_bytes());
handle!(
    PLAY,
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 4Q6 2 8 3L21 11Q23 12 21 13L8 21Q6 22 6 20Z"/></svg>"#
        .as_bytes()
);
handle!(
    PAUSE,
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M5 4h5v16H5zM14 4h5v16h-5z"/></svg>"#
        .as_bytes()
);
handle!(
    REPEAT,
    path!("M3 10V9a3 3 0 0 1 3-3h14m-3-3 3 3-3 3M21 14v1a3 3 0 0 1-3 3H4m3-3-3 3 3 3").as_bytes()
);
handle!(
    ONE,
    path!("M3 10V9a3 3 0 0 1 3-3h14m-3-3 3 3-3 3M21 14v1a3 3 0 0 1-3 3H4m3-3-3 3 3 3M11 11l2-1v4")
        .as_bytes()
);
handle!(
    SHUFFLE,
    path!("M3 6h2q3 0 5 3m4 6q2 3 4 3h3m-3-3 3 3-3 3M3 18h2C11 18 13 6 18 6h3m-3-3 3 3-3 3")
        .as_bytes()
);
handle!(
    VOLUME,
    path!("M3 9h4l5-4v14l-5-4H3ZM16 9q3 3 0 6M19 6q6 6 0 12").as_bytes()
);
handle!(
    MUTE,
    path!("M3 9h4l5-4v14l-5-4H3ZM16 10l5 5m0-5-5 5").as_bytes()
);
handle!(
    EQ,
    path!("M5 4v16M12 4v16M19 4v16M3 14h4M10 8h4M17 15h4").as_bytes()
);
handle!(QUEUE, path!("M4 6h16M4 12h16M4 18h10").as_bytes());
handle!(UP, path!("M18 15l-6-6-6 6").as_bytes());
handle!(DOWN, path!("M6 9l6 6 6-6").as_bytes());
handle!(DISMISS, path!("M6 6l12 12M6 18 18 6").as_bytes());
handle!(LOGO, LOGO_SVG.as_bytes());
handle!(RECORD, include_bytes!("record.svg").as_slice());

pub fn icon<'a>(handle: &'static LazyLock<svg::Handle>, size: u32, color: Color) -> Svg<'a> {
    svg((*handle).clone())
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
}

pub fn logo(size: u32) -> Svg<'static> {
    svg(LOGO.clone()).width(size).height(size)
}

pub fn record(width: f32) -> Svg<'static> {
    svg(RECORD.clone())
        .width(width)
        .height(width * 156.0 / 216.0)
}

pub fn app_icon() -> Option<window::Icon> {
    let size = u32::from(APP_ICON_SIZE);
    window::icon::from_rgba(app_icon_rgba(), size, size).ok()
}

fn sd_rounded_box(px: f32, py: f32, half: f32, radius: f32) -> f32 {
    let qx = px.abs() - (half - radius);
    let qy = py.abs() - (half - radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn sd_c_arc(px: f32, py: f32, radius: f32, ex: f32, ey: f32, half_stroke: f32) -> f32 {
    let ay = py.abs();
    let dist = if px * ey > ay * ex {
        (px - ex).hypot(ay - ey)
    } else {
        (px.hypot(ay) - radius).abs()
    };
    dist - half_stroke
}

fn sd_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let pax = px - a.0;
    let pay = py - a.1;
    let bax = b.0 - a.0;
    let bay = b.1 - a.1;
    let denom = bax * bax + bay * bay;
    let t = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * t).hypot(pay - bay * t)
}

fn cross(u: (f32, f32), v: (f32, f32)) -> f32 {
    u.0 * v.1 - u.1 * v.0
}

fn sd_rounded_triangle(
    px: f32,
    py: f32,
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    radius: f32,
) -> f32 {
    let min_dist = sd_segment(px, py, a, b)
        .min(sd_segment(px, py, b, c))
        .min(sd_segment(px, py, c, a));
    let inside = cross((px - a.0, py - a.1), (b.0 - a.0, b.1 - a.1)) >= 0.0
        && cross((px - b.0, py - b.1), (c.0 - b.0, c.1 - b.1)) >= 0.0
        && cross((px - c.0, py - c.1), (a.0 - c.0, a.1 - c.1)) >= 0.0;
    if inside {
        -min_dist - radius
    } else {
        min_dist - radius
    }
}

fn over(dst: &mut [f32; 4], rgb: [f32; 3], alpha: f32) {
    let inv = 1.0 - alpha;
    dst[0] = rgb[0] * alpha + dst[0] * inv;
    dst[1] = rgb[1] * alpha + dst[1] * inv;
    dst[2] = rgb[2] * alpha + dst[2] * inv;
    dst[3] = alpha + dst[3] * inv;
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Normalized RGBA channels are clamped to 0.0..=1.0 before scaling to 0..=255"
)]
pub(crate) fn app_icon_rgba() -> Vec<u8> {
    const RIM: [f32; 3] = [47.0 / 255.0, 90.0 / 255.0, 82.0 / 255.0];
    const FILL: [f32; 3] = [33.0 / 255.0, 60.0 / 255.0, 56.0 / 255.0];
    const MINT: [f32; 3] = [131.0 / 255.0, 226.0 / 255.0, 198.0 / 255.0];
    const MARK: [f32; 3] = [241.0 / 255.0, 243.0 / 255.0, 246.0 / 255.0];

    let side = usize::from(APP_ICON_SIZE);
    let mut pixels = Vec::with_capacity(side * side * 4);
    let pixel = 24.0 / f32::from(APP_ICON_SIZE);
    let cov = |sd: f32| (0.5 - sd / pixel).clamp(0.0, 1.0);

    for y in 0..APP_ICON_SIZE {
        for x in 0..APP_ICON_SIZE {
            let px = (f32::from(x) + 0.5) * pixel - 12.0;
            let py = (f32::from(y) + 0.5) * pixel - 12.0;

            let sd_outer = sd_rounded_box(px, py, 11.0, 6.0);
            let sd_inner = sd_outer + 1.0;
            let sd_arc = sd_c_arc(px, py, 6.2, 4.306_886, 4.459_907, 1.1);
            let sd_tri =
                sd_rounded_triangle(px, py, (-1.25, -2.35), (-1.25, 2.35), (2.82, 0.0), 0.75);

            let mut out = [0.0; 4];
            over(&mut out, RIM, cov(sd_outer));
            over(&mut out, FILL, cov(sd_inner));
            over(&mut out, MINT, cov(sd_arc));
            over(&mut out, MARK, cov(sd_tri));

            let alpha = out[3].clamp(0.0, 1.0);
            for channel in &out[..3] {
                let value = if alpha > 0.0 {
                    (channel / alpha).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                pixels.push((value * 255.0).round() as u8);
            }
            pixels.push((alpha * 255.0).round() as u8);
        }
    }
    pixels
}
