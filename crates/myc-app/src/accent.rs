//! Contrast-safe accent tokens from any base color (the system accent or Slate).
//!
//! The same math the mockup used: the fill is darkened or lightened until white text on it reads
//! at 4.5:1 and it still stands out from dark surfaces; the tint and text variants are derived per
//! theme and pushed until text on them is comfortably readable.

pub const SLATE: [u8; 3] = [0x5d, 0x6e, 0x79];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccentTokens {
    pub ac: [u8; 3],
    pub acs_light: [u8; 3],
    pub acx_light: [u8; 3],
    pub acs_dark: [u8; 3],
    pub acx_dark: [u8; 3],
}

const LIGHT_BG: [u8; 3] = [0xf6, 0xf6, 0xf7];
const LIGHT_SF: [u8; 3] = [0xff, 0xff, 0xff];
const DARK_SF: [u8; 3] = [0x1a, 0x1a, 0x1d];

fn channel(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn luminance(c: [u8; 3]) -> f64 {
    0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2])
}

pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn to_hsl(c: [u8; 3]) -> (f64, f64, f64) {
    let [r, g, b] = c.map(|v| f64::from(v) / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    if (mx - mn).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = mx - mn;
    let s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
    let h = if mx == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> [u8; 3] {
    let f = |n: f64| {
        let k = (n + h * 12.0) % 12.0;
        let a = s * l.min(1.0 - l);
        let v = l - a * (-1.0f64).max((k - 3.0).min(9.0 - k).min(1.0));
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn with_lightness(c: [u8; 3], l: f64) -> [u8; 3] {
    let (h, s, _) = to_hsl(c);
    from_hsl(h, s, l)
}

fn mix(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    [0, 1, 2].map(|i| (f64::from(a[i]) * t + f64::from(b[i]) * (1.0 - t)).round().clamp(0.0, 255.0) as u8)
}

pub fn tokens(base: [u8; 3]) -> AccentTokens {
    let mut ac = base;
    let mut l = to_hsl(base).2;
    for _ in 0..200 {
        if luminance(ac) <= 0.175 {
            break;
        }
        l -= 0.005;
        ac = with_lightness(base, l);
    }
    for _ in 0..200 {
        if luminance(ac) >= 0.14 {
            break;
        }
        l += 0.005;
        ac = with_lightness(base, l);
    }
    let acs_light = mix(ac, LIGHT_SF, 0.17);
    let acs_dark = mix(ac, DARK_SF, 0.30);

    let mut acx_light = ac;
    let mut ll = to_hsl(ac).2;
    while contrast(acx_light, acs_light).min(contrast(acx_light, LIGHT_BG)) < 5.5 && ll > 0.05 {
        ll -= 0.01;
        acx_light = with_lightness(ac, ll);
    }
    let mut acx_dark = ac;
    let mut dl = to_hsl(ac).2;
    while contrast(acx_dark, acs_dark).min(contrast(acx_dark, DARK_SF)) < 7.0 && dl < 0.95 {
        dl += 0.01;
        acx_dark = with_lightness(ac, dl);
    }
    AccentTokens { ac, acs_light, acx_light, acs_dark, acx_dark }
}

/// WinUI's accent per theme: the fill of accent buttons (Windows' AccentDark1 on light, Light2 on
/// dark) and accent text (Dark2, Light3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WinTokens {
    pub ac_light: [u8; 3],
    pub acx_light: [u8; 3],
    pub ac_dark: [u8; 3],
    pub acx_dark: [u8; 3],
}

/// The WinUI shades of an accent the system didn't shade itself (Slate, or a Linux accent): its
/// lightness scaled the way Windows' own shades sit, then pushed until the text on the fill (white
/// on light, black on dark) reads at 4.5:1.
pub fn winui(base: [u8; 3]) -> WinTokens {
    let (h, s, l) = to_hsl(base);
    let mut dl = l * 0.87;
    while contrast([255, 255, 255], from_hsl(h, s, dl)) < 4.5 && dl > 0.05 {
        dl -= 0.01;
    }
    let mut ll = l + (1.0 - l) * 0.47;
    while contrast([0, 0, 0], from_hsl(h, s, ll)) < 4.5 && ll < 0.95 {
        ll += 0.01;
    }
    WinTokens {
        ac_light: from_hsl(h, s, dl),
        acx_light: from_hsl(h, s, dl * 0.79),
        ac_dark: from_hsl(h, s, ll),
        acx_dark: from_hsl(h, s, ll + (1.0 - ll) * 0.36),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_winui_accent_is_readable() {
        for base in [SLATE, [0x35, 0x84, 0xe4], [0xe6, 0x61, 0x00], [0xff, 0xff, 0xff], [0, 0, 0]] {
            let t = winui(base);
            assert!(contrast([255, 255, 255], t.ac_light) >= 4.5, "white on {base:?}");
            assert!(contrast([0, 0, 0], t.ac_dark) >= 4.5, "black on {base:?}");
            assert!(contrast(t.acx_light, [0xf9, 0xf9, 0xf9]) >= 4.5, "light text {base:?}");
            assert!(contrast(t.acx_dark, [0x27, 0x27, 0x27]) >= 4.5, "dark text {base:?}");
        }
    }

    #[test]
    fn slate_matches_the_mockup() {
        let t = tokens(SLATE);
        assert_eq!(t.ac, SLATE);
        assert_eq!(t.acs_light, [0xe3, 0xe6, 0xe8]);
        assert_eq!(t.acs_dark, [0x2e, 0x33, 0x39]);
    }

    #[test]
    fn every_accent_is_readable() {
        for base in [
            [0x00, 0x78, 0xd4],
            [0xe3, 0x00, 0x8c],
            [0x10, 0x7c, 0x10],
            [0xff, 0xb9, 0x00],
            [0xff, 0xff, 0xff],
            [0, 0, 0],
        ] {
            let t = tokens(base);
            assert!(contrast([255, 255, 255], t.ac) >= 4.4, "white on {base:?}");
            assert!(contrast(t.acx_light, t.acs_light) >= 4.5, "light text on tint {base:?}");
            assert!(contrast(t.acx_dark, t.acs_dark) >= 4.5, "dark text on tint {base:?}");
        }
    }
}
