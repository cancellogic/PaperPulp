//! Perceptual OKLCH colour space, sRGB gamut cusp solver, and tint helpers.
//! Ported from `tinsel::pulp::oklch`.

use std::f32::consts::TAU;

use crate::geom::Vec2;

/// Perceptual colour in cylindrical OKLab:
/// `l` lightness (0..1), `c` chroma (0..~0.37), `h` hue in radians (0..TAU).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Lch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

pub const C_CEILING: f32 = 0.37;
const GAMUT_SLACK: f32 = 1e-3;

/// Linear sRGB to OKLab (L, a, b).
pub fn lab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_99 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab (L, a, b) to linear sRGB (unclamped).
pub fn rgb_of_lab(lab: [f32; 3]) -> [f32; 3] {
    let [ll, a, b] = lab;
    let l = (ll + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (ll - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (ll - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

impl Lch {
    pub fn of(rgb: [f32; 3]) -> Lch {
        let [l, a, b] = lab(rgb);
        Lch { l, c: (a * a + b * b).sqrt(), h: b.atan2(a).rem_euclid(TAU) }
    }

    pub fn rgb_raw(&self) -> [f32; 3] {
        rgb_of_lab([self.l, self.c * self.h.cos(), self.c * self.h.sin()])
    }

    pub fn rgb(&self) -> [f32; 3] {
        self.rgb_raw().map(|x| x.clamp(0.0, 1.0))
    }

    pub fn rgba(&self, a: f32) -> [f32; 4] {
        let [r, g, b] = self.rgb();
        [r, g, b, a]
    }

    pub fn shown(&self) -> bool {
        let c = self.rgb_raw();
        let top = c[0].max(c[1]).max(c[2]);
        c.iter().all(|x| *x >= -GAMUT_SLACK * top.max(0.0) && *x <= 1.0 + GAMUT_SLACK)
    }

    pub fn into_gamut(self) -> Lch {
        let l = self.l.clamp(0.0, 1.0);
        Lch { l, c: self.c.clamp(0.0, max_chroma(l, self.h)), h: self.h.rem_euclid(TAU) }
    }
}

/// The highest in-gamut chroma at lightness `l` and hue `h`.
pub fn max_chroma(l: f32, h: f32) -> f32 {
    if l <= 0.0 || l >= 1.0 {
        return 0.0;
    }
    let (mut inside, mut outside) = (0.0_f32, C_CEILING);
    for _ in 0..24 {
        let mid = 0.5 * (inside + outside);
        if (Lch { l, c: mid, h }).shown() {
            inside = mid;
        } else {
            outside = mid;
        }
    }
    inside
}

/// A hue's most colourful in-gamut colour (its cusp).
pub fn cusp(h: f32) -> Lch {
    let steps = 32;
    let best = (1..steps)
        .max_by(|a, b| {
            let ca = max_chroma(*a as f32 / steps as f32, h);
            let cb = max_chroma(*b as f32 / steps as f32, h);
            ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(steps / 2);
    let (mut lo, mut hi) = ((best - 1) as f32 / steps as f32, (best + 1) as f32 / steps as f32);
    let g = 0.618_034_f32;
    for _ in 0..20 {
        let (x1, x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if max_chroma(x1, h) < max_chroma(x2, h) {
            lo = x1;
        } else {
            hi = x2;
        }
    }
    let l = 0.5 * (lo + hi);
    Lch { l, c: max_chroma(l, h), h }
}

/// Sample the gamut cusp around the full hue circle.
pub fn rim(n: usize) -> Vec<Lch> {
    (0..n).map(|k| cusp(TAU * k as f32 / n as f32)).collect()
}

pub const TINT_C: f32 = 0.15;

pub fn tinted(rgb: [f32; 3], hue: f32, strength: f32) -> [f32; 3] {
    let s = strength.clamp(0.0, 1.0);
    let b = Lch::of(rgb);
    Lch { l: b.l, c: b.c + (TINT_C - b.c) * s, h: b.h + hue_turn(b.h, hue) * s }
        .into_gamut()
        .rgb()
}

pub fn tint_at(c: Vec2, r: f32, p: Vec2) -> Option<(f32, f32)> {
    if r <= 0.0 {
        return None;
    }
    let v = p.sub(c);
    let s = (v.len() / r).min(1.0);
    (s >= 0.1).then(|| (v.y.atan2(v.x).rem_euclid(TAU), s))
}

/// Shortest signed angular turn from `from` to `to` in -PI..PI.
pub fn hue_turn(from: f32, to: f32) -> f32 {
    (to - from + std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greys_and_primaries_round_trip() {
        for rgb in [
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0],
            [0.17, 0.37, 0.13],
            [0.80, 0.87, 0.74],
            [0.93, 0.44, 0.04],
        ] {
            let back = Lch::of(rgb).rgb_raw();
            assert!(rgb.iter().zip(back).all(|(a, b)| (a - b).abs() < 2e-4));
        }
    }

    #[test]
    fn cusps_land_on_srgb_primaries() {
        for rgb in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
        ] {
            let p = Lch::of(rgb);
            let c = cusp(p.h);
            assert!((c.l - p.l).abs() < 0.01 && (c.c - p.c).abs() < 0.004);
        }
    }

    #[test]
    fn hue_turn_shortest_way() {
        assert!((hue_turn(0.1, TAU - 0.1) + 0.2).abs() < 1e-5);
        assert!((hue_turn(TAU - 0.1, 0.1) - 0.2).abs() < 1e-5);
    }
}
