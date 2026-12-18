//! The optic: Panoptes' status mark, a sphere of contour lines in five
//! states. This is a CPU port of the reference fragment shader
//! (`revamp/optic-shader.frag` in the design notes), because GPUI has no
//! custom shaders: each optic is rasterised once per state, size and
//! appearance into a small bitmap and drawn as an image.
//!
//! Everything here is pure and has no window, so it is tested directly.

use std::f32::consts::TAU;

/// What an optic says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpticState {
    /// Work in progress: the landscape flows and the outline wobbles.
    Running,
    /// Waiting on something: half the lines.
    Waiting,
    /// Nothing known yet: frozen and dimmed to a third.
    Idle,
    /// Settled: clean, round rings.
    Done,
    /// Broken: the surface is torn into slipped bands, in red.
    Failed,
}

impl OpticState {
    /// The shader's `st` uniform for this state.
    fn st(self) -> f32 {
        match self {
            OpticState::Running => 0.,
            OpticState::Waiting => 1.,
            OpticState::Idle => 2.,
            OpticState::Done => 3.,
            OpticState::Failed => 4.,
        }
    }

    /// The optic for a repository: done once it was scanned, idle until
    /// then. It says what Panoptes knows about the repository, never that a
    /// check passed.
    pub fn for_scan(scanned: bool) -> Self {
        if scanned {
            OpticState::Done
        } else {
            OpticState::Idle
        }
    }
}

/// The moment in the shader's ten-second loop a still optic is drawn at.
pub const STILL_TIME: f32 = 1.3;

/// Below this many points an optic is a small mark: heavier lines and a rim,
/// supersampled, as in the sidebar. Above it, a hero.
pub const SMALL_BELOW: f32 = 40.;

/// A rasterised optic: `side` × `side` pixels, RGB, rows from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub side: u32,
    pub rgb: Vec<[u8; 3]>,
}

/// The ground and ink an optic is drawn with, as 0..1 RGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ground {
    pub bg: [f32; 3],
    /// Light appearance: lines in ink on the ground instead of light on dark.
    pub light: bool,
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The shader's height field at `p`: the contour height and how far inside
/// the sphere's edge the point is.
fn level(px: f32, py: f32, st: f32, t: f32, small: bool) -> (f32, f32) {
    let (mut x, mut y) = (px, py);
    let tt = if st > 0.5 { 2.5 } else { t };
    let mut breath = 0.5 - 0.5 * (TAU * t / 2.5).cos();
    breath = breath * breath * (3. - 2. * breath);
    if st > 0.5 && st < 1.5 {
        x *= 1. + 0.04 * breath;
        y *= 1. + 0.04 * breath;
    }
    if st > 3.5 {
        let band = (y * 9. + 0.5).floor();
        let u = t / 2.;
        let k = u.floor();
        let f = smoothstep(0.65, 1., fract(u));
        let k2 = (k + 1.) % 5.;
        let o1 = (band * 12.9 + k * 3.1).sin()
            * smoothstep(0.35, 0.55, fract((band * 7.3 + k).sin() * 43.7));
        let o2 = (band * 12.9 + k2 * 3.1).sin()
            * smoothstep(0.35, 0.55, fract((band * 7.3 + k2).sin() * 43.7));
        x += 0.035 * mix(o1, o2, f);
    }
    let r = (x * x + y * y).sqrt();
    let ang = y.atan2(x);
    let wob = if st < 0.5 {
        1.
    } else if st > 3.5 {
        0.6
    } else {
        0.
    };
    let radius = 0.40
        * (1.
            + wob
                * (0.013 * (ang * 3. + TAU * t / 5.).sin()
                    + 0.010 * (ang * 5. - TAU * t / 2.5 + 1.3).sin()
                    + 0.006 * (ang * 7. + TAU * t / 10. * 3.).sin()));
    let s = r / radius;
    if s > 1. {
        return (0., 0.);
    }
    let dome = 1.6 * (1. - s * s).max(0.).sqrt();
    let h = if st > 2.5 && st < 3.5 {
        dome
    } else {
        let (qx, qy) = (x * 3., y * 3.);
        let a1 = TAU * tt / 10.;
        let a2 = 2. * TAU * tt / 10.;
        let (dx, dy) = (qx - a1.sin(), qy - a1.cos());
        (qx * 1.3 + a1).sin() * (qy * 1.1 - a1 + 0.5).cos()
            + 0.6 * (qx * 2.1 - qy * 1.7 + a2).sin()
            + 0.35 * ((dx * dx + dy * dy).sqrt() * 3. - a2).cos()
            + dome
    };
    let density = if st > 0.5 && st < 1.5 { 0.5 } else { 1. };
    let scale = if small { 1.2 } else { 6. };
    (h * scale * density, smoothstep(1., 0.98, s))
}

/// The line coverage and glow at `p`; `step` is one pixel in `p`'s units,
/// standing in for the shader's `fwidth`.
fn line_at(px_: f32, py: f32, step: f32, st: f32, t: f32, small: bool, pw: f32) -> (f32, f32) {
    let l = level(px_, py, st, t, small);
    let lx = level(px_ + step, py, st, t, small);
    let ly = level(px_, py + step, st, t, small);
    let fw = ((lx.0 - l.0).abs() + (ly.0 - l.0).abs()).max(1e-4);
    let dist = (0.5 - (fract(l.0) - 0.5).abs()) / fw;
    let line = 1. - smoothstep(0.6 * pw, 1.5 * pw, dist);
    let glow = ((-dist / (3. * pw)).exp() * 0.35 + (-dist / (10. * pw)).exp() * 0.08)
        * l.1
        * if small { 0.35 } else { 1. };
    (line * l.1, glow)
}

/// The shader's colour for one pixel centre, in GL coordinates (origin at
/// the bottom left), before it meets the ground.
fn shade(fx: f32, fy: f32, res: f32, st: f32, t: f32, small: bool, pw: f32) -> [f32; 3] {
    let mut ux = (fx - 0.5 * res) / res;
    let mut uy = (fy - 0.5 * res) / res;
    let mut step = 1. / res;
    if small {
        ux *= 0.92;
        uy *= 0.92;
        step *= 0.92;
    }
    let len = (ux * ux + uy * uy).sqrt();
    let (dx, dy) = ((ux + 1e-5) / (len + 1e-5), (uy + 1e-5) / (len + 1e-5));
    let mut ab = (if small { 0.012 } else { 0.0065 }) * (0.6 + len * 1.5);
    if st > 1.5 && st < 3.5 {
        ab = 0.;
    }
    if st > 3.5 {
        ab *= 3.;
    }
    let (r, gr) = line_at(ux + dx * ab, uy + dy * ab, step, st, t, small, pw);
    let (g, gg) = line_at(ux, uy, step, st, t, small, pw);
    let (b, gb) = line_at(ux - dx * ab, uy - dy * ab, step, st, t, small, pw);
    const BLUE: [f32; 3] = [0.10, 0.22, 1.0];
    const GREEN: [f32; 3] = [0.05, 0.90, 0.38];
    const RED: [f32; 3] = [1.0, 0.10, 0.06];
    let failed = st > 3.5;
    let core = g.min(1.);
    let side1 = (r - core).max(0.);
    let side2 = (b - core).max(0.);
    let tint = if failed { 1.2 } else { 0.85 };
    let second = if failed { RED } else { GREEN };
    let halo = (gr - gg).max(0.) * 0.2 * tint;
    let extra = [gr * 0.15, gg * 0.1, gb * 0.15];
    let mut o = [0.; 3];
    for i in 0..3 {
        o[i] = core * 0.95
            + gg * 0.55
            + BLUE[i] * side1 * tint
            + second[i] * side2 * tint
            + GREEN[i] * halo
            + extra[i];
    }
    let mut lum = 1.;
    if st > 0.5 && st < 1.5 {
        let mut b = 0.5 - 0.5 * (TAU * t / 2.5).cos();
        b = b * b * (3. - 2. * b);
        lum = 0.55 + 0.45 * b;
    }
    if st > 1.5 && st < 2.5 {
        lum = 0.38;
    }
    if failed {
        let lm = o[0].max(o[1]).max(o[2]);
        for i in 0..3 {
            o[i] = mix(
                o[i],
                RED[i] * lm.min(1.) * 1.05 + RED[i] * side2 * 0.5,
                0.95,
            );
        }
    }
    for c in &mut o {
        *c *= lum;
    }
    if small {
        let e = (len - 0.40).abs();
        let rim = 0.55 * (1. - smoothstep(0., 0.02, e));
        for c in &mut o {
            *c += rim;
        }
    }
    // Film grain, only where something is drawn.
    if o.iter().sum::<f32>() > 0.001 {
        let seed = (fx as f64 + f64::from(fract(t * 7.)) * 91.) * 127.1
            + (fy as f64 + f64::from(fract(t * 7.)) * 91.) * 311.7;
        let n = (seed.sin() * 43_758.545_3).rem_euclid(1.) as f32;
        for c in &mut o {
            *c += (n - 0.5) * 0.05;
        }
    }
    o.map(|c| c.clamp(0., 1.3))
}

/// Puts a shaded colour on the ground. On a dark ground the shader's light
/// lines are drawn as they are; on a light one white becomes the ink
/// (black) while the blue, green and red fringes keep their hue.
fn on_ground(c: [f32; 3], ground: Ground) -> [f32; 3] {
    let lum = c[0].max(c[1]).max(c[2]).min(1.);
    if lum <= 0. {
        return ground.bg;
    }
    let hue = c.map(|v| (v / lum.max(1e-4)).min(1.));
    let ink = if ground.light {
        let low = hue[0].min(hue[1]).min(hue[2]);
        hue.map(|v| v - low)
    } else {
        hue
    };
    [0, 1, 2].map(|i| ground.bg[i] * (1. - lum) + ink[i] * lum)
}

/// Rasterises an optic `side` pixels wide at time `t`. `scale` is the
/// display's pixels per point, which sets the line weight. Small optics are
/// drawn at four times the size and averaged down, then cut to a circle.
pub fn raster(state: OpticState, side: u32, scale: f32, t: f32, ground: Ground) -> Raster {
    let st = state.st();
    let small = (side as f32) / scale < SMALL_BELOW;
    let ss: u32 = if small { 4 } else { 1 };
    let res = (side * ss) as f32;
    let pw = if small { scale * 1.3 } else { scale * 0.3 };
    let mut rgb = Vec::with_capacity((side * side) as usize);
    let half = side as f32 / 2.;
    for row in 0..side {
        for col in 0..side {
            let mut acc = [0f32; 3];
            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = (col * ss + sx) as f32 + 0.5;
                    // GL's origin is the bottom left; the bitmap's the top.
                    let fy = res - ((row * ss + sy) as f32 + 0.5);
                    let c = shade(fx, fy, res, st, t, small, pw);
                    for i in 0..3 {
                        acc[i] += c[i].min(1.);
                    }
                }
            }
            let n = (ss * ss) as f32;
            let mut c = acc.map(|v| v / n);
            if small {
                // Cut to a circle with a one-pixel soft edge.
                let (dx, dy) = (col as f32 + 0.5 - half, row as f32 + 0.5 - half);
                let inside = (side as f32 * 0.46 - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.);
                c = c.map(|v| v * inside);
            }
            let out = on_ground(c, ground);
            rgb.push(out.map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8));
        }
    }
    Raster { side, rgb }
}

/// A 24-bit BMP of the raster, which GPUI decodes as an image.
pub fn bmp(raster: &Raster) -> Vec<u8> {
    let side = raster.side as usize;
    let stride = (side * 3).div_ceil(4) * 4;
    let data_len = stride * side;
    let file_len = 54 + data_len;
    let mut out = Vec::with_capacity(file_len);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_len as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(side as i32).to_le_bytes());
    out.extend_from_slice(&(side as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // Rows bottom-up, each pixel blue, green, red, each row padded to four
    // bytes.
    for row in (0..side).rev() {
        let start = out.len();
        for px in &raster.rgb[row * side..(row + 1) * side] {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        out.resize(start + stride, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Ground = Ground {
        bg: [0., 0., 0.],
        light: false,
    };
    const LIGHT: Ground = Ground {
        bg: [0.945, 0.929, 0.894],
        light: true,
    };

    fn at(r: &Raster, x: u32, y: u32) -> [u8; 3] {
        r.rgb[(y * r.side + x) as usize]
    }

    fn lit(r: &Raster) -> usize {
        r.rgb.iter().filter(|p| p.iter().any(|&c| c > 40)).count()
    }

    #[::core::prelude::v1::test]
    fn the_same_inputs_draw_the_same_pixels() {
        let a = raster(OpticState::Running, 56, 2., STILL_TIME, DARK);
        let b = raster(OpticState::Running, 56, 2., STILL_TIME, DARK);
        assert_eq!(a, b);
        assert_eq!(a.rgb.len(), 56 * 56);
    }

    #[::core::prelude::v1::test]
    fn outside_the_sphere_is_the_ground() {
        for state in [OpticState::Running, OpticState::Done, OpticState::Failed] {
            let r = raster(state, 112, 2., STILL_TIME, DARK);
            assert_eq!(at(&r, 0, 0), [0, 0, 0]);
            assert_eq!(at(&r, 111, 111), [0, 0, 0]);
            let l = raster(state, 112, 2., STILL_TIME, LIGHT);
            assert_eq!(at(&l, 0, 0), [241, 237, 228]);
        }
    }

    #[::core::prelude::v1::test]
    fn every_state_draws_lines() {
        for state in [
            OpticState::Running,
            OpticState::Waiting,
            OpticState::Idle,
            OpticState::Done,
            OpticState::Failed,
        ] {
            let r = raster(state, 112, 2., STILL_TIME, DARK);
            assert!(lit(&r) > 200, "{state:?} drew almost nothing");
        }
    }

    #[::core::prelude::v1::test]
    fn idle_is_dimmer_than_done() {
        let bright = |r: &Raster| r.rgb.iter().map(|p| p[1] as u64).sum::<u64>();
        let idle = raster(OpticState::Idle, 112, 2., STILL_TIME, DARK);
        let done = raster(OpticState::Done, 112, 2., STILL_TIME, DARK);
        assert!(bright(&idle) < bright(&done));
    }

    #[::core::prelude::v1::test]
    fn failed_is_red_and_the_others_are_not() {
        let reddish = |r: &Raster| {
            r.rgb
                .iter()
                .filter(|p| p[0] > 120 && p[1] < 60 && p[2] < 60)
                .count()
        };
        let failed = raster(OpticState::Failed, 112, 2., STILL_TIME, DARK);
        assert!(reddish(&failed) > 100);
        let done = raster(OpticState::Done, 112, 2., STILL_TIME, DARK);
        assert_eq!(reddish(&done), 0);
    }

    #[::core::prelude::v1::test]
    fn light_ground_draws_dark_lines() {
        let r = raster(OpticState::Done, 112, 2., STILL_TIME, LIGHT);
        let dark = r.rgb.iter().filter(|p| p.iter().all(|&c| c < 90)).count();
        assert!(dark > 100);
    }

    #[::core::prelude::v1::test]
    fn small_optics_are_cut_to_a_circle() {
        let r = raster(OpticState::Done, 28, 2., STILL_TIME, DARK);
        assert_eq!(at(&r, 0, 0), [0, 0, 0]);
        assert!(lit(&r) > 20);
    }

    #[::core::prelude::v1::test]
    fn a_scanned_repository_is_done_and_an_unscanned_one_idle() {
        assert_eq!(OpticState::for_scan(true), OpticState::Done);
        assert_eq!(OpticState::for_scan(false), OpticState::Idle);
    }

    #[::core::prelude::v1::test]
    fn the_bitmap_has_a_valid_header_and_padded_rows() {
        let r = raster(OpticState::Done, 27, 2., STILL_TIME, DARK);
        let b = bmp(&r);
        assert_eq!(&b[0..2], b"BM");
        let stride = (27 * 3usize).div_ceil(4) * 4;
        assert_eq!(b.len(), 54 + stride * 27);
        assert_eq!(
            u32::from_le_bytes(b[2..6].try_into().unwrap()) as usize,
            b.len()
        );
    }
}
