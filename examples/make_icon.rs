//! Draws the MarkCraft app icon (a pen nib writing on a paper tile) and writes
//! every size the installers need:
//!
//!   assets/icon.png           1024×1024 master
//!   assets/icons/*.png        16 … 1024 (Linux, macOS iconset)
//!   assets/icon.ico           Windows
//!
//! Run with:  cargo run --release --example make_icon

use image::{ImageBuffer, Rgba, RgbaImage, imageops::FilterType};

const S: f32 = 1024.0;

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

fn rgb(hex: u32) -> [f32; 4] {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, 1.0]
}

/// Signed distance to a rounded square centred at (cx, cy).
fn rounded_square(x: f32, y: f32, cx: f32, cy: f32, half: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (half - r);
    let qy = (y - cy).abs() - (half - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn inside_polygon(x: f32, y: f32, pts: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Distance from a point to a segment.
fn seg_dist(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (px, py) = (a.0 + t * dx, a.1 + t * dy);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// Rotates a nib-space point (nib points down, tip at origin + (0,200)) into the icon.
fn place(p: (f32, f32)) -> (f32, f32) {
    let ang = (-38.0f32).to_radians();
    let (s, c) = ang.sin_cos();
    let (x, y) = (p.0, p.1 - 40.0);
    (x * c - y * s + 560.0, x * s + y * c + 455.0)
}

/// The colour of one sample point.
fn shade(x: f32, y: f32) -> [f32; 4] {
    let clear = [0.0, 0.0, 0.0, 0.0];
    // Soft shadow under the tile.
    let tile = rounded_square(x, y, 512.0, 512.0, 412.0, 92.0);
    let shadow_d = rounded_square(x, y - 14.0, 512.0, 512.0, 412.0, 92.0);
    let mut col = if shadow_d < 24.0 {
        let a = (1.0 - (shadow_d.max(0.0) / 24.0)).powi(2) * 0.28;
        [0.0, 0.0, 0.0, a]
    } else {
        clear
    };
    if tile > 0.0 {
        return col;
    }
    // Paper with a gentle top-to-bottom warmth.
    let t = ((y - 100.0) / 824.0).clamp(0.0, 1.0);
    col = mix(rgb(0xFBF8F1), rgb(0xEFE6D4), t);
    // Faint ruled lines on the paper.
    for k in 0..6 {
        let ly = 300.0 + k as f32 * 100.0;
        if (y - ly).abs() < 2.5 && x > 170.0 && x < 854.0 {
            col = mix(col, rgb(0xD9CDB5), 0.55);
        }
    }

    // Ink stroke: a gentle wave from the nib tip to the right.
    let tip = place((0.0, 200.0));
    let wave: Vec<(f32, f32)> = (0..=40)
        .map(|i| {
            let u = i as f32 / 40.0;
            let px = tip.0 - 300.0 + u * 330.0;
            let py = tip.1 + 120.0 + (u * std::f32::consts::PI * 2.0).sin() * 34.0 * (1.0 - u * 0.4);
            (px, py)
        })
        .collect();
    let mut d_ink = f32::MAX;
    for w in wave.windows(2) {
        d_ink = d_ink.min(seg_dist(x, y, w[0], w[1]));
    }
    if d_ink < 13.0 {
        col = rgb(0x2B2A28);
    }
    // Orange accent dot at the start of the line.
    let dot = wave[0];
    if ((x - dot.0).powi(2) + (y - dot.1).powi(2)).sqrt() < 30.0 {
        col = rgb(0xD2642F);
    }

    // The nib.
    let nib: Vec<(f32, f32)> =
        [(-120.0, -250.0), (120.0, -250.0), (120.0, -60.0), (0.0, 200.0), (-120.0, -60.0)].iter().map(|&p| place(p)).collect();
    let shoulder: Vec<(f32, f32)> =
        [(-120.0, -250.0), (120.0, -250.0), (120.0, -200.0), (-120.0, -200.0)].iter().map(|&p| place(p)).collect();
    if inside_polygon(x, y, &nib) {
        col = rgb(0x2F2E2B);
        if inside_polygon(x, y, &shoulder) {
            col = rgb(0x46443F);
        }
        // Slit and breather hole.
        let hole = place((0.0, -40.0));
        let slit_a = place((0.0, -40.0));
        let slit_b = place((0.0, 196.0));
        if ((x - hole.0).powi(2) + (y - hole.1).powi(2)).sqrt() < 26.0 || seg_dist(x, y, slit_a, slit_b) < 6.0 {
            col = mix(rgb(0xFBF8F1), rgb(0xEFE6D4), t);
        }
        // A soft highlight down one side.
        let hl_a = place((-70.0, -180.0));
        let hl_b = place((-70.0, -70.0));
        if seg_dist(x, y, hl_a, hl_b) < 9.0 {
            col = mix(col, rgb(0x8A857B), 0.6);
        }
    }
    col
}

fn main() {
    // 3×3 samples per pixel for smooth edges.
    let n = 3;
    let img: RgbaImage = ImageBuffer::from_fn(S as u32, S as u32, |px, py| {
        let mut acc = [0.0f32; 4];
        for sy in 0..n {
            for sx in 0..n {
                let x = px as f32 + (sx as f32 + 0.5) / n as f32;
                let y = py as f32 + (sy as f32 + 0.5) / n as f32;
                let c = shade(x, y);
                // Premultiplied accumulate.
                acc[0] += c[0] * c[3];
                acc[1] += c[1] * c[3];
                acc[2] += c[2] * c[3];
                acc[3] += c[3];
            }
        }
        let k = (n * n) as f32;
        let a = acc[3] / k;
        let un = |v: f32| if a > 0.0 { (v / k / a * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
        Rgba([un(acc[0]), un(acc[1]), un(acc[2]), (a * 255.0).round() as u8])
    });

    std::fs::create_dir_all("assets/icons").unwrap();
    img.save("assets/icon.png").unwrap();
    for size in [16u32, 24, 32, 48, 64, 128, 256, 512, 1024] {
        image::DynamicImage::ImageRgba8(img.clone())
            .resize_exact(size, size, FilterType::Lanczos3)
            .save(format!("assets/icons/{size}.png"))
            .unwrap();
    }
    // Windows icon with the usual sizes inside.
    let frames: Vec<image::codecs::ico::IcoFrame> = [16u32, 24, 32, 48, 64, 128, 256]
        .iter()
        .map(|&s| {
            let small = image::DynamicImage::ImageRgba8(img.clone()).resize_exact(s, s, FilterType::Lanczos3).to_rgba8();
            image::codecs::ico::IcoFrame::as_png(small.as_raw(), s, s, image::ExtendedColorType::Rgba8).unwrap()
        })
        .collect();
    let file = std::fs::File::create("assets/icon.ico").unwrap();
    image::codecs::ico::IcoEncoder::new(file).encode_images(&frames).unwrap();
    println!("wrote assets/icon.png, assets/icons/*.png and assets/icon.ico");
}
