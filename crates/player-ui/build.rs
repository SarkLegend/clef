use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const ICON_SIZES: [u16; 4] = [16, 32, 48, 64];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        println!("cargo::warning=OUT_DIR is unset; skipping Clef icon resource");
        return;
    };
    let ico_path = out_dir.join("clef.ico");
    let rc_path = out_dir.join("clef.rc");
    let res_path = out_dir.join("clef.res");

    if let Err(err) = fs::write(&ico_path, build_ico(&ICON_SIZES)) {
        println!("cargo::warning=Failed to write clef.ico: {err}");
        return;
    }
    if let Err(err) = fs::write(&rc_path, "1 ICON \"clef.ico\"\n") {
        println!("cargo::warning=Failed to write clef.rc: {err}");
        return;
    }

    let Some(rc) = find_rc() else {
        println!("cargo::warning=rc.exe not found; building without embedded Windows icon");
        return;
    };
    let status = Command::new(&rc)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status();
    match status {
        Ok(status) if status.success() => {
            println!("cargo::rustc-link-arg-bin=clef={}", res_path.display());
        }
        Ok(status) => {
            println!(
                "cargo::warning=rc.exe exited with {status}; building without embedded Windows icon"
            );
        }
        Err(err) => {
            println!("cargo::warning=Failed to run rc.exe: {err}");
        }
    }
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(status) = Command::new("rc.exe").arg("/?").output()
        && (status.status.success() || !status.stdout.is_empty() || !status.stderr.is_empty())
    {
        return Some(PathBuf::from("rc.exe"));
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(arch).join("rc.exe"))
        .filter(|path| path.is_file())
        .collect();
    versions.sort();
    versions.pop()
}

fn build_ico(sizes: &[u16]) -> Vec<u8> {
    let mut images: Vec<(u16, Vec<u8>)> =
        sizes.iter().map(|&size| (size, build_dib(size))).collect();
    let count = u16::try_from(images.len()).unwrap_or(0);
    let mut out = Vec::new();
    // ICONDIR header: reserved, type (1 = icon), image count.
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6_u32 + u32::from(count) * 16;
    for &(size, ref dib) in &images {
        let dim = u8::try_from(size).unwrap_or(0);
        let bytes_len = u32::try_from(dib.len()).unwrap_or(0);
        out.push(dim);
        out.push(dim);
        out.push(0); // color palette count
        out.push(0); // reserved
        out.extend_from_slice(&1_u16.to_le_bytes()); // color planes
        out.extend_from_slice(&32_u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&bytes_len.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset = offset.saturating_add(bytes_len);
    }
    for (_, dib) in images.drain(..) {
        out.extend_from_slice(&dib);
    }
    out
}

fn build_dib(size: u16) -> Vec<u8> {
    let rgba = render_clef_rgba(size);
    let side = usize::from(size);
    let mask_stride = side.div_ceil(32) * 4;
    let pixel_bytes = side * side * 4;
    let mask_bytes = mask_stride * side;
    let mut dib = Vec::with_capacity(40 + pixel_bytes + mask_bytes);

    let side_i32 = i32::from(size);
    // BITMAPINFOHEADER with doubled height for XOR + AND masks.
    dib.extend_from_slice(&40_u32.to_le_bytes());
    dib.extend_from_slice(&side_i32.to_le_bytes());
    dib.extend_from_slice(&(side_i32 * 2).to_le_bytes());
    dib.extend_from_slice(&1_u16.to_le_bytes()); // planes
    dib.extend_from_slice(&32_u16.to_le_bytes()); // bit count
    dib.extend_from_slice(&0_u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&(u32::try_from(pixel_bytes).unwrap_or(0)).to_le_bytes());
    dib.extend_from_slice(&0_i32.to_le_bytes()); // x pixels per meter
    dib.extend_from_slice(&0_i32.to_le_bytes()); // y pixels per meter
    dib.extend_from_slice(&0_u32.to_le_bytes()); // colors used
    dib.extend_from_slice(&0_u32.to_le_bytes()); // colors important

    // Bottom-up BGRA scanlines.
    for y in (0..side).rev() {
        let row = y * side * 4;
        for x in 0..side {
            let idx = row + x * 4;
            dib.push(rgba[idx + 2]);
            dib.push(rgba[idx + 1]);
            dib.push(rgba[idx]);
            dib.push(rgba[idx + 3]);
        }
    }
    // Zeroed 1bpp AND mask; alpha channel carries transparency.
    dib.resize(dib.len() + mask_bytes, 0);
    dib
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
fn render_clef_rgba(size: u16) -> Vec<u8> {
    const RIM: [f32; 3] = [47.0 / 255.0, 90.0 / 255.0, 82.0 / 255.0];
    const FILL: [f32; 3] = [33.0 / 255.0, 60.0 / 255.0, 56.0 / 255.0];
    const MINT: [f32; 3] = [131.0 / 255.0, 226.0 / 255.0, 198.0 / 255.0];
    const MARK: [f32; 3] = [241.0 / 255.0, 243.0 / 255.0, 246.0 / 255.0];

    let side = usize::from(size);
    let mut pixels = Vec::with_capacity(side * side * 4);
    let pixel = 24.0 / f32::from(size);
    let cov = |sd: f32| (0.5 - sd / pixel).clamp(0.0, 1.0);

    for y in 0..size {
        for x in 0..size {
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
