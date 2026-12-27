use fontdue::{Font as RasterFont, FontSettings};

use crate::{draw_qr_block, fill_rect, Fb, QUIET};

const BG: (u8, u8, u8) = (16, 18, 24);
const CARD: (u8, u8, u8) = (255, 255, 255);
const TEXT: (u8, u8, u8) = (242, 245, 249);
const MUTED: (u8, u8, u8) = (154, 164, 178);
const RED: (u8, u8, u8) = (224, 67, 74);
const BORDER: f32 = 6.0;
const RED_PAD: f32 = 20.0;
const TOP_BAR: f32 = 10.0;
const MAX_VIEW_H: i32 = 480;

const FONT_REGULAR: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");

pub struct Fonts {
    pub regular: RasterFont,
    pub bold: RasterFont,
}

impl Fonts {
    pub fn load() -> Option<Self> {
        let regular = RasterFont::from_bytes(FONT_REGULAR, FontSettings::default()).ok()?;
        let bold = RasterFont::from_bytes(FONT_BOLD, FontSettings::default()).ok()?;
        Some(Self { regular, bold })
    }
}

pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub margin: i32,
    pub title_size: f32,
    pub subtitle_size: f32,
    pub status_size: f32,
    pub title_baseline: f32,
    pub subtitle_baseline: f32,
    pub status_baseline: f32,
    pub card_x: f32,
    pub card_y: f32,
    pub card_size: f32,
    pub card_radius: f32,
    pub qr_origin_x: f32,
    pub qr_origin_y: f32,
    pub qr_scale: usize,
    pub button_x: f32,
    pub button_y: f32,
    pub button_w: f32,
    pub button_h: f32,
    pub button_radius: f32,
    pub button_text_size: f32,
}

impl Layout {
    pub fn new(w: i32, h: i32, qr_size: usize, fonts: &Fonts) -> Self {
        let min_side = w.min(h) as f32;
        let margin = (min_side * 0.045).round().clamp(16.0, 28.0) as i32;
        let title_size = (min_side * 0.058).round().clamp(24.0, 40.0);
        let subtitle_size = (min_side * 0.035).round().clamp(14.0, 22.0);
        let status_size = (min_side * 0.028).round().clamp(12.0, 18.0);
        let gap = (min_side * 0.035).round().clamp(10.0, 22.0);
        let button_h = (min_side * 0.12).round().clamp(56.0, 96.0);
        let button_w = (min_side * 0.50).round().clamp(220.0, 360.0);
        let button_text_size = (button_h * 0.32).round().clamp(16.0, 28.0);

        let title_line = fonts.bold.horizontal_line_metrics(title_size).expect("font");
        let subtitle_line = fonts.regular.horizontal_line_metrics(subtitle_size).expect("font");
        let status_line = fonts.regular.horizontal_line_metrics(status_size).expect("font");
        let title_height = title_line.ascent - title_line.descent;
        let status_height = status_line.ascent - status_line.descent;

        let title_top = margin as f32;
        let title_baseline = title_top + title_line.ascent;
        let title_center = title_top + title_height / 2.0;
        let subtitle_baseline = title_center + (subtitle_line.ascent - subtitle_line.descent) / 2.0;
        let status_top = title_top + title_height + gap;
        let status_baseline = status_top + status_line.ascent;

        let button_y = (h as f32 - margin as f32 - button_h).max(0.0);
        let card_top = status_top + status_height + gap;
        let card_bottom_max = button_y - gap;
        let avail_h = (card_bottom_max - card_top).max(1.0);
        let avail_w = (w as f32 - 2.0 * margin as f32).max(1.0);
        let max_card = avail_w.min(avail_h);

        let qr_block = (qr_size + 2 * QUIET) as f32;
        let inner = (max_card - 2.0 * (BORDER + RED_PAD)).max(0.0);
        let qr_scale = ((inner / qr_block).floor() as usize).max(1);
        let qr_block_px = qr_block * qr_scale as f32;
        let card_size = qr_block_px + 2.0 * (BORDER + RED_PAD);
        let card_x = (w as f32 - card_size) / 2.0;
        let card_y = card_top + (avail_h - card_size) / 2.0;

        Self {
            w,
            h,
            margin,
            title_size,
            subtitle_size,
            status_size,
            title_baseline,
            subtitle_baseline,
            status_baseline,
            card_x,
            card_y,
            card_size,
            card_radius: card_size.min(32.0) * 0.06,
            qr_origin_x: card_x + BORDER + RED_PAD,
            qr_origin_y: card_y + BORDER + RED_PAD,
            qr_scale,
            button_x: (w as f32 - button_w) / 2.0,
            button_y,
            button_w,
            button_h,
            button_radius: button_h / 2.0,
            button_text_size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(w: i32, h: i32) -> Layout {
        let fonts = Fonts::load().expect("fonts");
        Layout::new(w, h, 25, &fonts)
    }

    #[test]
    fn viewport_caps_at_480() {
        assert_eq!(viewport_height(960), 480);
        assert_eq!(viewport_height(480), 480);
        assert_eq!(viewport_height(320), 320);
    }

    #[test]
    fn layout_640x960() {
        let l = layout(640, 960);
        assert!(l.qr_scale >= 1);
        assert_eq!(l.qr_scale, 16);
        assert!(l.card_x >= 0.0 && l.card_y >= 0.0);
        assert!(l.card_x + l.card_size <= l.w as f32);
        assert!(l.card_y + l.card_size <= l.h as f32);
        assert!(l.card_y + l.card_size <= l.button_y - 10.0);
        assert!(l.button_x >= 0.0 && l.button_x + l.button_w <= l.w as f32);
        assert!(l.button_y >= 0.0 && l.button_y + l.button_h <= l.h as f32);
        assert!(l.qr_origin_x >= l.card_x);
        assert!(l.qr_origin_y >= l.card_y);
        assert!((l.qr_origin_x + (25 + 2 * QUIET) as f32 * l.qr_scale as f32)
            <= l.card_x + l.card_size);
        assert!((l.qr_origin_y + (25 + 2 * QUIET) as f32 * l.qr_scale as f32)
            <= l.card_y + l.card_size);
        println!("960 card={} scale={} qr_origin=({:.1},{:.1}) button_y={}", l.card_size, l.qr_scale, l.qr_origin_x, l.qr_origin_y, l.button_y);
    }

    #[test]
    fn layout_640x480() {
        let l = layout(640, 480);
        assert!(l.qr_scale >= 1);
        assert_eq!(l.qr_scale, 6);
        assert!(l.card_x >= 0.0 && l.card_y >= 0.0);
        assert!(l.card_x + l.card_size <= l.w as f32);
        assert!(l.card_y + l.card_size <= l.h as f32);
        assert!(l.card_y + l.card_size <= l.button_y - 10.0);
        assert!(l.button_x >= 0.0 && l.button_x + l.button_w <= l.w as f32);
        assert!(l.button_y >= 0.0 && l.button_y + l.button_h <= l.h as f32);
        assert!(l.qr_origin_x >= l.card_x);
        assert!(l.qr_origin_y >= l.card_y);
        assert!((l.qr_origin_x + (25 + 2 * QUIET) as f32 * l.qr_scale as f32)
            <= l.card_x + l.card_size);
        assert!((l.qr_origin_y + (25 + 2 * QUIET) as f32 * l.qr_scale as f32)
            <= l.card_y + l.card_size);
        println!("480 card={} scale={} qr_origin=({:.1},{:.1}) button_y={}", l.card_size, l.qr_scale, l.qr_origin_x, l.qr_origin_y, l.button_y);
    }
}

fn text_width(font: &RasterFont, text: &str, px: f32) -> f32 {
    let mut width = 0.0;
    let mut previous = None;
    for ch in text.chars() {
        if let Some(prev) = previous {
            width += font.horizontal_kern(prev, ch, px).unwrap_or(0.0);
        }
        width += font.metrics(ch, px).advance_width;
        previous = Some(ch);
    }
    width
}

fn draw_text(
    fb: &mut Fb,
    font: &RasterFont,
    text: &str,
    x: f32,
    y: f32,
    px: f32,
    color: (u8, u8, u8),
) {
    let mut pen_x = x;
    let mut previous = None;
    for ch in text.chars() {
        if let Some(prev) = previous {
            pen_x += font.horizontal_kern(prev, ch, px).unwrap_or(0.0);
        }
        let (metrics, bitmap) = font.rasterize(ch, px);
        let left = (pen_x + metrics.xmin as f32).round() as i32;
        let top = (y - metrics.ymin as f32 - metrics.height as f32).round() as i32;
        for gy in 0..metrics.height {
            for gx in 0..metrics.width {
                let coverage = bitmap[gy * metrics.width + gx];
                if coverage == 0 {
                    continue;
                }
                let px = left + gx as i32;
                let py = top + gy as i32;
                if px < 0 || py < 0 || px >= fb.width as i32 || py >= fb.height as i32 {
                    continue;
                }
                fb.blend_rgb(
                    px as usize,
                    py as usize,
                    color.0,
                    color.1,
                    color.2,
                    coverage,
                );
            }
        }
        pen_x += metrics.advance_width;
        previous = Some(ch);
    }
}

fn fill_round_rect(
    fb: &mut Fb,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    color: (u8, u8, u8),
) {
    let r = radius.max(0.0).min((x1 - x0).min(y1 - y0) / 2.0);
    let x0i = x0.max(0.0).floor() as i32;
    let y0i = y0.max(0.0).floor() as i32;
    let x1i = x1.min(fb.width as f32).ceil() as i32;
    let y1i = y1.min(fb.height as f32).ceil() as i32;
    if x1i <= x0i || y1i <= y0i {
        return;
    }
    for y in y0i..y1i {
        for x in x0i..x1i {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(x0 + r, x1 - r);
            let cy = fy.clamp(y0 + r, y1 - r);
            let dx = fx - cx;
            let dy = fy - cy;
            if dx * dx + dy * dy <= r * r {
                fb.set_rgb(x as usize, y as usize, color.0, color.1, color.2);
            }
        }
    }
}

fn viewport_height(fb_h: i32) -> i32 {
    fb_h.min(MAX_VIEW_H)
}

pub fn draw_ui(m: &[bool], size: usize, kind: &str, status: &str) -> Result<(), String> {
    let mut fb = Fb::open().ok_or("cannot open /dev/fb0")?;
    let fonts = Fonts::load().ok_or("font load failed")?;
    let (bw, bh) = (fb.width, fb.height);
    let layout = Layout::new(bw as i32, viewport_height(bh as i32), size, &fonts);
    let w = layout.w as usize;

    fill_rect(&mut fb, 0, 0, bw, bh, BG.0, BG.1, BG.2);
    fill_rect(&mut fb, 0, 0, bw, TOP_BAR as usize, RED.0, RED.1, RED.2);

    draw_text(
        &mut fb,
        &fonts.bold,
        "QR КОД",
        layout.margin as f32,
        layout.title_baseline,
        layout.title_size,
        TEXT,
    );

    let sw = text_width(&fonts.regular, kind, layout.subtitle_size);
    let sx = (fb.width as f32 - layout.margin as f32 - sw).max(0.0);
    draw_text(
        &mut fb,
        &fonts.regular,
        kind,
        sx,
        layout.subtitle_baseline,
        layout.subtitle_size,
        RED,
    );

    let status_w = text_width(&fonts.regular, status, layout.status_size);
    let sx = ((w as f32 - status_w) / 2.0).max(0.0);
    draw_text(
        &mut fb,
        &fonts.regular,
        status,
        sx,
        layout.status_baseline,
        layout.status_size,
        MUTED,
    );

    fill_round_rect(
        &mut fb,
        layout.card_x,
        layout.card_y,
        layout.card_x + layout.card_size,
        layout.card_y + layout.card_size,
        layout.card_radius,
        CARD,
    );

    let band_size = layout.card_size - 2.0 * BORDER;
    let band_x = layout.card_x + BORDER;
    let band_y = layout.card_y + BORDER;
    fill_round_rect(
        &mut fb,
        band_x,
        band_y,
        band_x + band_size,
        band_y + band_size,
        (layout.card_radius - BORDER).max(0.0),
        RED,
    );

    draw_qr_block(
        &mut fb,
        m,
        size,
        layout.qr_origin_x as usize,
        layout.qr_origin_y as usize,
        layout.qr_scale,
    );

    fill_round_rect(
        &mut fb,
        layout.button_x,
        layout.button_y,
        layout.button_x + layout.button_w,
        layout.button_y + layout.button_h,
        layout.button_radius,
        RED,
    );

    let line = fonts
        .bold
        .horizontal_line_metrics(layout.button_text_size)
        .expect("font");
    let center = layout.button_y + layout.button_h / 2.0;
    let baseline = center + (line.ascent + line.descent) / 2.0;
    let label = "ВЫХОД";
    let tw = text_width(&fonts.bold, label, layout.button_text_size);
    let tx = (fb.width as f32 - tw) / 2.0;
    draw_text(
        &mut fb,
        &fonts.bold,
        label,
        tx,
        baseline,
        layout.button_text_size,
        CARD,
    );

    Ok(())
}