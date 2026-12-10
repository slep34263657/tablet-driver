use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.svg");
    println!("cargo:rerun-if-changed=build.rs");

    // Generate a minimal 32x32 RGBA ICO (tablet outline + center dot) for the taskbar & tray icon.
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico_path = out_dir.join("app.ico");
    let ico_bytes = generate_minimal_ico();
    fs::write(&ico_path, &ico_bytes).expect("failed to write app.ico");

    // Also copy to assets/app.ico so shortcuts/explorers can find it.
    let _ = fs::write("assets/app.ico", &ico_bytes);
}

fn generate_minimal_ico() -> Vec<u8> {
    let w: usize = 32;
    let h: usize = 32;
    let mut bgra = vec![0u8; w * h * 4];

    // Draw a crisp rounded tablet outline + center point in off-white (#e8e8ea) on transparent.
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Outer rect [3..29] x [7..25], thickness 2.0
            let in_outer = fx >= 3.0 && fx <= 29.0 && fy >= 7.0 && fy <= 25.0;
            let in_inner = fx >= 5.2 && fx <= 26.8 && fy >= 9.2 && fy <= 22.8;
            let on_border = in_outer && !in_inner;

            // Center dot at (16, 16), radius 2.6
            let dx = fx - 16.0;
            let dy = fy - 16.0;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha = if on_border {
                255u8
            } else if dist <= 2.3 {
                255u8
            } else if dist <= 3.1 {
                ((3.1 - dist) / 0.8 * 255.0).clamp(0.0, 255.0) as u8
            } else {
                0u8
            };

            if alpha > 0 {
                // ICO BMP is stored bottom-up
                let row = h - 1 - y;
                let idx = (row * w + x) * 4;
                bgra[idx] = 0xea;     // B
                bgra[idx + 1] = 0xe8; // G
                bgra[idx + 2] = 0xe8; // R
                bgra[idx + 3] = alpha;
            }
        }
    }

    let and_mask_size = (w / 8) * h; // 4 bytes per row * 32 = 128
    let dib_header_size = 40u32;
    let image_size = dib_header_size as usize + bgra.len() + and_mask_size;

    let mut out = Vec::with_capacity(22 + image_size);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&1u16.to_le_bytes()); // count = 1
    // ICONDIRENTRY
    out.push(w as u8);
    out.push(h as u8);
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // offset
    // BITMAPINFOHEADER
    out.extend_from_slice(&dib_header_size.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // height * 2 for XOR+AND
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // Pixel data + AND mask
    out.extend_from_slice(&bgra);
    out.resize(out.len() + and_mask_size, 0);
    out
}
