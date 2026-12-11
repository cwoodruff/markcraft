//! Makes the 1200 × 630 featured image for a release post (LinkedIn, Substack):
//! a real MarkCraft screenshot on the app's paper colour, with a headline and
//! a subtitle beside it.
//!
//!   cargo run --release --example feature_image -- SCREENSHOT.png OUT.png \
//!       "MarkCraft 1.1.0" "An AI assistant that asks first" "github.com/cwoodruff/markcraft" \
//!       "AI-enhanced Markdown editor" [CROP_LEFT]
//!
//! SCREENSHOT is a `--screenshot` picture of the app (any scale); its left
//! sidebar is cropped away so the document and the Assistant panel fill the
//! frame.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{Rgba, RgbaImage, imageops};

const W: u32 = 1200;
const H: u32 = 630;

fn blend(img: &mut RgbaImage, x: i32, y: i32, c: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 || a <= 0.0 {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let a = a.min(1.0);
    for k in 0..3 {
        p[k] = (p[k] as f32 * (1.0 - a) + c[k] as f32 * a).round() as u8;
    }
}

/// Width of `text` at `px` pixels.
fn measure(font: &FontRef, px: f32, text: &str) -> f32 {
    let sf = font.as_scaled(PxScale::from(px));
    let mut w = 0.0;
    let mut prev = None;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(p) = prev {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        prev = Some(id);
    }
    w
}

/// Draws one line of text with its top at `y`; returns the line height.
fn draw(img: &mut RgbaImage, font: &FontRef, px: f32, x: f32, y: f32, color: [u8; 3], text: &str) -> f32 {
    let sf = font.as_scaled(PxScale::from(px));
    let baseline = y + sf.ascent();
    let mut caret = x;
    let mut prev = None;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(p) = prev {
            caret += sf.kern(p, id);
        }
        let g = id.with_scale_and_position(PxScale::from(px), point(caret, baseline));
        caret += sf.h_advance(id);
        prev = Some(id);
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| blend(img, b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, color, cov));
        }
    }
    sf.ascent() - sf.descent()
}

/// Like [`draw`], with `track` extra pixels between letters.
fn draw_tracked(img: &mut RgbaImage, font: &FontRef, px: f32, x: f32, y: f32, color: [u8; 3], text: &str, track: f32) -> f32 {
    let mut caret = x;
    let mut h = 0.0;
    for c in text.chars() {
        let s = c.to_string();
        h = draw(img, font, px, caret, y, color, &s);
        caret += measure(font, px, &s) + track;
    }
    h
}

/// Splits `text` into lines no wider than `max`.
fn wrap(font: &FontRef, px: f32, text: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let tryline = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if measure(font, px, &tryline) > max && !cur.is_empty() {
            lines.push(std::mem::replace(&mut cur, word.to_string()));
        } else {
            cur = tryline;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Signed distance to a rounded rectangle (negative inside).
fn rounded(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) / 2.0;
    let cy = (y0 + y1) / 2.0;
    let qx = (x - cx).abs() - ((x1 - x0) / 2.0 - r);
    let qy = (y - cy).abs() - ((y1 - y0) / 2.0 - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let shot_path = a.get(1).ok_or("usage: feature_image SCREENSHOT OUT [headline] [subtitle] [footer]")?;
    let out_path = a.get(2).ok_or("missing OUT")?;
    let headline = a.get(3).map_or("MarkCraft 1.1.0", |s| s.as_str());
    let subtitle = a.get(4).map_or("An AI assistant that asks first", |s| s.as_str());
    let footer = a.get(5).map_or("github.com/cwoodruff/markcraft", |s| s.as_str());
    // What MarkCraft is, shown small in capitals above the headline.
    let tagline = a.get(6).map_or("AI-enhanced Markdown editor", |s| s.as_str());
    // Where the picture starts, in window points (328 by default: just past the
    // sidebar; less keeps a bar that spans the page, like Find, whole).
    let crop_left: f32 = a.get(7).and_then(|s| s.parse().ok()).unwrap_or(328.0);

    let bold_data = std::fs::read("/System/Library/Fonts/Supplemental/Arial Bold.ttf")?;
    let reg_data = std::fs::read("/System/Library/Fonts/Supplemental/Arial.ttf")?;
    let bold = FontRef::try_from_slice(&bold_data)?;
    let reg = FontRef::try_from_slice(&reg_data)?;

    // The screenshot without its sidebar (the window is 1120 points wide;
    // the page's text starts about 350 points in), shown at PT pixels per
    // point, its top at TOP and running off the bottom edge.
    const PT: f32 = 0.84;
    const TOP: u32 = 58;
    let shot = image::open(shot_path)?.to_rgba8();
    let scale = shot.width() as f32 / 1120.0;
    let x0 = (crop_left * scale) as u32;
    let crop_h = (((H - TOP) as f32 / PT) * scale).min(shot.height() as f32) as u32;
    let crop = imageops::crop_imm(&shot, x0, 0, shot.width() - x0, crop_h).to_image();
    // The app's own paper colour, from an empty part of the page.
    let paper = *shot.get_pixel((700.0 * scale) as u32, (650.0 * scale) as u32);
    let bg = [paper[0], paper[1], paper[2]];
    let darker = |c: [u8; 3], d: u8| [c[0].saturating_sub(d), c[1].saturating_sub(d), c[2].saturating_sub(d)];

    // Canvas: paper colour with a slightly deeper band behind the picture.
    let mut img = RgbaImage::from_pixel(W, H, Rgba([bg[0], bg[1], bg[2], 255]));
    let band = darker(bg, 12);
    for y in 0..H {
        for x in 480..W {
            blend(&mut img, x as i32, y as i32, band, 1.0);
        }
    }

    // The screenshot with rounded top corners and a soft shadow.
    let sw = (crop.width() as f32 / scale * PT).round() as u32;
    let sh = H - TOP;
    let pic = imageops::resize(&crop, sw, sh, imageops::FilterType::Lanczos3);
    let (px, py) = (W - 30 - sw, TOP);
    let r = 14.0;
    let mut shadow = RgbaImage::from_pixel(W, H, Rgba([0, 0, 0, 0]));
    for y in 0..H {
        for x in 0..W {
            let d = rounded(x as f32 + 0.5, y as f32 + 0.5, px as f32, py as f32 + 8.0, (px + sw) as f32, (py + sh) as f32 + 40.0, r);
            if d < 0.0 {
                shadow.put_pixel(x, y, Rgba([0, 0, 0, 70]));
            }
        }
    }
    let shadow = imageops::blur(&shadow, 16.0);
    for (x, y, p) in shadow.enumerate_pixels() {
        blend(&mut img, x as i32, y as i32, [0, 0, 0], p[3] as f32 / 255.0);
    }
    for y in 0..sh {
        for x in 0..sw {
            let d = rounded(x as f32 + 0.5, y as f32 + 0.5, 0.0, 0.0, sw as f32, sh as f32 + 2.0 * r, r);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover > 0.0 {
                let p = pic.get_pixel(x, y);
                blend(&mut img, (px + x) as i32, (py + y) as i32, [p[0], p[1], p[2]], cover);
            }
            // A hairline border.
            if d > -1.2 && d < 0.5 {
                blend(&mut img, (px + x) as i32, (py + y) as i32, darker(bg, 60), 0.55);
            }
        }
    }

    // Text on the left.
    let left = 60.0;
    let max = px as f32 - left - 30.0;
    let ink = [0x26, 0x26, 0x26];
    let blue = [0x2f, 0x7d, 0xd1];
    let mut y = 136.0;
    for yy in 0..6 {
        for xx in 0..56 {
            blend(&mut img, left as i32 + xx, y as i32 + yy, blue, 1.0);
        }
    }
    y += 26.0;
    // The tagline, letter-spaced capitals, as big as fits (at most 20 px).
    let caps = tagline.to_uppercase();
    let mut tp = 20.0;
    while tp > 12.0 && measure(&bold, tp, &caps) + tp * 0.12 * caps.chars().count() as f32 > max {
        tp -= 1.0;
    }
    y += draw_tracked(&mut img, &bold, tp, left, y, blue, &caps, tp * 0.12) + 12.0;
    // The headline as big as fits (at most 64 px) on one line.
    let mut hp = 64.0;
    while hp > 40.0 && measure(&bold, hp, headline) > max {
        hp -= 2.0;
    }
    for line in wrap(&bold, hp, headline, max) {
        y += draw(&mut img, &bold, hp, left, y, ink, &line) * 1.02;
    }
    y += 18.0;
    for line in wrap(&reg, 36.0, subtitle, max) {
        y += draw(&mut img, &reg, 36.0, left, y, [0x4a, 0x4a, 0x4a], &line) * 1.12;
    }
    draw(&mut img, &reg, 19.0, left, H as f32 - 64.0, [0x80, 0x80, 0x80], footer);

    image::DynamicImage::ImageRgba8(img).to_rgb8().save(out_path)?;
    println!("wrote {out_path} ({W} x {H})");
    Ok(())
}
