//! Dev helper: writes the menu bar icons as BMP files for a visual check.
//!   cargo run -p mirrorfox-app --example render_icons -- <out_dir> [size]
#[path = "../src/icons.rs"]
mod icons;

use icons::{render, Look, SPIN_FRAMES};
use std::io::Write;

fn bmp(path: &std::path::Path, rgba: &[u8], size: u32) {
    // 24-bit BMP, icon drawn black on white.
    let row = (size * 3 + 3) & !3;
    let data_len = row * size;
    let mut f = std::fs::File::create(path).unwrap();
    let mut h = Vec::new();
    h.extend(b"BM");
    h.extend((54 + data_len).to_le_bytes());
    h.extend(0u32.to_le_bytes());
    h.extend(54u32.to_le_bytes());
    h.extend(40u32.to_le_bytes());
    h.extend((size as i32).to_le_bytes());
    h.extend((-(size as i32)).to_le_bytes()); // top-down
    h.extend(1u16.to_le_bytes());
    h.extend(24u16.to_le_bytes());
    h.extend([0u8; 24]);
    f.write_all(&h).unwrap();
    for y in 0..size {
        let mut line = Vec::with_capacity(row as usize);
        for x in 0..size {
            let v = 255 - rgba[((y * size + x) * 4 + 3) as usize];
            line.extend([v, v, v]);
        }
        line.resize(row as usize, 255);
        f.write_all(&line).unwrap();
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("out dir"));
    let size: u32 = args.next().map(|s| s.parse().unwrap()).unwrap_or(icons::SIZE);
    std::fs::create_dir_all(&out).unwrap();
    let mut looks = vec![
        ("normal", Look::Normal),
        ("faded", Look::Faded),
        ("badge", Look::Badge),
        ("alert", Look::Alert),
    ];
    for n in 0..SPIN_FRAMES {
        looks.push((Box::leak(format!("spin{n:02}").into_boxed_str()), Look::Spin(n)));
    }
    for (name, look) in looks {
        bmp(&out.join(format!("{name}.bmp")), &render(look, size), size);
    }
}
