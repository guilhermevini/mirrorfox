//! Menu bar icons, drawn procedurally: a geometric fox head. They are macOS
//! template images (only alpha matters; the system picks the color), so they
//! work on light and dark menu bars.

/// 22pt at 2x.
pub const SIZE: u32 = 44;
/// Frames in one full spin of the syncing animation.
pub const SPIN_FRAMES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Solid fox: in sync.
    Normal,
    /// Faded fox: waiting for the browsers.
    Faded,
    /// Fox with a filled badge: needs your confirmation.
    Badge,
    /// Fox with a "!" badge: error.
    Alert,
    /// Frame `n` of the spinning fox: syncing.
    Spin(usize),
}

type Pt = (f32, f32);

// Shapes in a 22x22 unit square, y pointing down.
// Head with pointed cheek tufts and a narrow snout.
const HEAD: &[Pt] = &[
    (3.2, 8.4),
    (8.0, 6.6),
    (14.0, 6.6),
    (18.8, 8.4),
    (19.6, 11.2),
    (21.6, 13.4),
    (16.0, 14.4),
    (11.0, 20.8),
    (6.0, 14.4),
    (0.4, 13.4),
    (2.4, 11.2),
];
/// Light muzzle: a thin cut outlining the lower face, from cheek to nose.
const MUZZLE_CUT_L: (Pt, Pt) = ((6.6, 14.6), (9.4, 17.4));
const MUZZLE_CUT_R: (Pt, Pt) = ((15.4, 14.6), (12.6, 17.4));
const EAR_L: &[Pt] = &[(2.6, 1.6), (9.0, 7.2), (3.2, 10.0)];
const EAR_R: &[Pt] = &[(19.4, 1.6), (13.0, 7.2), (18.8, 10.0)];
const INNER_EAR_L: &[Pt] = &[(4.2, 4.6), (6.8, 7.0), (4.5, 8.2)];
const INNER_EAR_R: &[Pt] = &[(17.8, 4.6), (15.2, 7.0), (17.5, 8.2)];
const EYE_L: Pt = (7.6, 11.3);
const EYE_R: Pt = (14.4, 11.3);
const BADGE: Pt = (18.0, 18.2);

fn in_poly(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist(a: Pt, b: Pt) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Almond eye slanting up toward the outside (`side` = -1 left, 1 right).
fn eye(p: Pt, c: Pt, side: f32) -> bool {
    let a = side * 0.45; // tilt
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    let (u, v) = (dx * a.cos() + dy * a.sin(), -dx * a.sin() + dy * a.cos());
    (u / 1.7).powi(2) + (v / 0.8).powi(2) < 1.0
}

/// Distance from `p` to segment `ab`.
fn seg_dist(p: Pt, (a, b): (Pt, Pt)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    dist(p, (a.0 + t * vx, a.1 + t * vy))
}

fn fox(p: Pt) -> bool {
    let body = in_poly(p, HEAD) || in_poly(p, EAR_L) || in_poly(p, EAR_R);
    let holes = in_poly(p, INNER_EAR_L)
        || in_poly(p, INNER_EAR_R)
        || eye(p, EYE_L, -1.0)
        || eye(p, EYE_R, 1.0)
        || seg_dist(p, MUZZLE_CUT_L) < 0.35
        || seg_dist(p, MUZZLE_CUT_R) < 0.35;
    body && !holes
}

/// Coverage (0..=1) of `look` at unit-space point `p`.
fn shade(look: Look, p: Pt) -> f32 {
    match look {
        Look::Normal => fox(p) as u8 as f32,
        Look::Faded => 0.35 * fox(p) as u8 as f32,
        Look::Badge | Look::Alert => {
            let d = dist(p, BADGE);
            if d < 3.7 {
                let bang = look == Look::Alert
                    && ((p.0 - BADGE.0).abs() < 0.6 && (BADGE.1 - 2.3..BADGE.1 + 0.6).contains(&p.1)
                        || dist(p, (BADGE.0, BADGE.1 + 1.7)) < 0.6);
                (!bang) as u8 as f32
            } else if d < 5.0 {
                0.0 // gap between the badge and the fox
            } else {
                fox(p) as u8 as f32
            }
        }
        Look::Spin(n) => {
            // Turn around the vertical axis like a coin: squeeze horizontally.
            let angle = n as f32 / SPIN_FRAMES as f32 * std::f32::consts::TAU;
            let scale = angle.cos().abs().max(0.08);
            fox((11.0 + (p.0 - 11.0) / scale, p.1)) as u8 as f32
        }
    }
}

/// RGBA pixels (black, alpha = coverage), `size`x`size`, 4x4 supersampled.
pub fn render(look: Look, size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let unit = 22.0 / size as f32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut sum = 0.0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let p = (
                        (x as f32 + (sx as f32 + 0.5) / SS as f32) * unit,
                        (y as f32 + (sy as f32 + 0.5) / SS as f32) * unit,
                    );
                    sum += shade(look, p);
                }
            }
            rgba[((y * size + x) * 4 + 3) as usize] = (sum / (SS * SS) as f32 * 255.0).round() as u8;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(look: Look) -> u32 {
        render(look, SIZE).chunks(4).map(|px| px[3] as u32).sum()
    }

    #[test]
    fn looks_differ_and_spin_squeezes() {
        let normal = coverage(Look::Normal);
        assert!(normal > 0);
        assert!(coverage(Look::Faded) < normal / 2);
        assert_eq!(coverage(Look::Spin(0)), normal); // frame 0 = facing forward
        assert!(coverage(Look::Spin(SPIN_FRAMES / 4)) < normal / 5); // edge-on
        assert_ne!(coverage(Look::Badge), coverage(Look::Alert));
    }
}
