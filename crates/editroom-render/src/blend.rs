//! Photoshop-style blend modes on gamma-encoded values, as the original
//! `BlendMode` (`Editroom/Model/Project.swift:428–470`) and its Core Image
//! filters do them. Blend modes are computed on the RGB triples; opacity and
//! alpha are applied afterwards by [`composite_pixel`].

use crate::frame::Rgba;

/// The blend modes the original app offers (`BlendMode.allCases`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    Lighten,
    Screen,
    ColorDodge,
    Add,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// Every mode, in the original menu's order.
    pub const ALL: [BlendMode; 18] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Add,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// The project's JSON spelling (`normal`, `colorBurn`, …).
    pub fn from_key(key: &str) -> Option<BlendMode> {
        let wanted = key.trim().to_ascii_lowercase().replace([' ', '_'], "");
        BlendMode::ALL
            .into_iter()
            .find(|mode| mode.key().replace('_', "").eq_ignore_ascii_case(&wanted))
    }

    /// Snake-case key, e.g. `color_burn` (`BlendMode.key` in the original).
    pub fn key(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Darken => "darken",
            BlendMode::Multiply => "multiply",
            BlendMode::ColorBurn => "color_burn",
            BlendMode::LinearBurn => "linear_burn",
            BlendMode::Lighten => "lighten",
            BlendMode::Screen => "screen",
            BlendMode::ColorDodge => "color_dodge",
            BlendMode::Add => "add",
            BlendMode::Overlay => "overlay",
            BlendMode::SoftLight => "soft_light",
            BlendMode::HardLight => "hard_light",
            BlendMode::Difference => "difference",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminosity",
        }
    }

    /// Blends one channel with the Photoshop formula for `base` and `top`
    /// (both 0...1, gamma-encoded). Non-separable modes (Hue, Saturation,
    /// Color, Luminosity) treat channels together and call [`blend_rgb`].
    pub fn blend_rgb(self, base: [f32; 3], top: [f32; 3]) -> [f32; 3] {
        let b = base.map(clamp01);
        let t = top.map(clamp01);
        match self {
            BlendMode::Hue => set_luminosity(set_saturation(t, saturation(b)), luminosity(b)),
            BlendMode::Saturation => {
                set_luminosity(set_saturation(b, saturation(t)), luminosity(b))
            }
            BlendMode::Color => set_luminosity(t, luminosity(b)),
            BlendMode::Luminosity => set_luminosity(b, luminosity(t)),
            _ => [
                self.blend_channel(b[0], t[0]),
                self.blend_channel(b[1], t[1]),
                self.blend_channel(b[2], t[2]),
            ],
        }
    }

    /// One separable channel.
    pub fn blend_channel(self, base: f32, top: f32) -> f32 {
        let b = clamp01(base);
        let t = clamp01(top);
        let out = match self {
            BlendMode::Normal => t,
            BlendMode::Darken => b.min(t),
            BlendMode::Multiply => b * t,
            BlendMode::ColorBurn => {
                if t <= 0.0 {
                    0.0
                } else if b >= 1.0 {
                    1.0
                } else {
                    1.0 - ((1.0 - b) / t).min(1.0)
                }
            }
            BlendMode::LinearBurn => (b + t - 1.0).max(0.0),
            BlendMode::Lighten => b.max(t),
            BlendMode::Screen => 1.0 - (1.0 - b) * (1.0 - t),
            BlendMode::ColorDodge => {
                if t >= 1.0 {
                    1.0
                } else if b <= 0.0 {
                    0.0
                } else {
                    (b / (1.0 - t)).min(1.0)
                }
            }
            BlendMode::Add => (b + t).min(1.0),
            BlendMode::Overlay => {
                if b <= 0.5 {
                    2.0 * b * t
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - t)
                }
            }
            BlendMode::SoftLight => {
                // Photoshop's soft light (also what Core Image's CISoftLightBlendMode follows).
                if t <= 0.5 {
                    b - (1.0 - 2.0 * t) * b * (1.0 - b)
                } else {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * t - 1.0) * (d - b)
                }
            }
            BlendMode::HardLight => {
                if t <= 0.5 {
                    2.0 * b * t
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - t)
                }
            }
            BlendMode::Difference => (b - t).abs(),
            BlendMode::Exclusion => b + t - 2.0 * b * t,
            // Handled by blend_rgb; a single channel has no hue to keep.
            BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity => t,
        };
        clamp01(out)
    }
}

/// Photoshop's lum (0.3, 0.59, 0.11) and clip-to-luminosity helpers for the
/// four non-separable blend modes.
fn luminosity(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn saturation(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = luminosity(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    for channel in &mut c {
        if n < 0.0 {
            *channel = l + ((*channel - l) * l) / (l - n).max(1e-12);
        }
        if x > 1.0 {
            *channel = l + ((*channel - l) * (1.0 - l)) / (x - l).max(1e-12);
        }
    }
    c
}

fn set_luminosity(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - luminosity(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d]).map(clamp01)
}

fn set_saturation(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let (min_i, mid_i, max_i) = (idx[0], idx[1], idx[2]);
    let mut out = [0.0f32; 3];
    if c[max_i] > c[min_i] {
        out[mid_i] = (c[mid_i] - c[min_i]) * s / (c[max_i] - c[min_i]);
        out[max_i] = s;
    }
    out[min_i] = 0.0;
    out
}

/// Composites one straight-alpha source pixel over a destination pixel with
/// a blend mode and an extra opacity multiplier (0...1).
pub fn composite_pixel(base: Rgba, top: Rgba, opacity: f32, mode: BlendMode) -> Rgba {
    let sa = (top.a * opacity).clamp(0.0, 1.0);
    if sa <= 0.0 {
        return base;
    }
    let da = base.a.clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return Rgba::TRANSPARENT;
    }
    let base_w = da * (1.0 - sa);
    if mode == BlendMode::Normal {
        return Rgba {
            r: (base.r * base_w + top.r * sa) / out_a,
            g: (base.g * base_w + top.g * sa) / out_a,
            b: (base.b * base_w + top.b * sa) / out_a,
            a: out_a,
        };
    }
    let blended = mode.blend_rgb([base.r, base.g, base.b], [top.r, top.g, top.b]);
    Rgba {
        r: (base.r * base_w + blended[0] * sa) / out_a,
        g: (base.g * base_w + blended[1] * sa) / out_a,
        b: (base.b * base_w + blended[2] * sa) / out_a,
        a: out_a,
    }
}

#[inline]
fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn separable_modes_match_photoshop_formulas() {
        assert!(close(BlendMode::Multiply.blend_channel(0.5, 0.5), 0.25));
        assert!(close(BlendMode::Screen.blend_channel(0.5, 0.5), 0.75));
        assert!(close(BlendMode::Add.blend_channel(0.8, 0.7), 1.0));
        assert!(close(BlendMode::Darken.blend_channel(0.3, 0.7), 0.3));
        assert!(close(BlendMode::Lighten.blend_channel(0.3, 0.7), 0.7));
        assert!(close(BlendMode::Overlay.blend_channel(0.25, 0.5), 0.25));
        assert!(close(BlendMode::Overlay.blend_channel(0.75, 0.5), 0.75));
        assert!(close(BlendMode::Difference.blend_channel(0.2, 0.9), 0.7));
        assert!(close(BlendMode::Exclusion.blend_channel(0.5, 0.5), 0.5));
        assert!(close(BlendMode::Normal.blend_channel(0.2, 0.9), 0.9));
    }

    #[test]
    fn non_separable_modes_keep_the_requested_component() {
        let grey = [0.5, 0.5, 0.5];
        let red = [0.9, 0.1, 0.1];
        let colored = BlendMode::Color.blend_rgb(grey, red);
        assert!(
            close(luminosity(colored), luminosity(grey)),
            "color keeps base luma"
        );
        let saturated = BlendMode::Saturation.blend_rgb(red, [0.2, 0.8, 0.2]);
        assert!(
            close(saturation(saturated), saturation([0.2, 0.8, 0.2])),
            "saturation takes top's chroma"
        );
        let luma = BlendMode::Luminosity.blend_rgb(red, grey);
        assert!(close(luminosity(luma), luminosity(grey)));
    }

    #[test]
    fn keys_round_trip() {
        for mode in BlendMode::ALL {
            assert_eq!(BlendMode::from_key(mode.key()), Some(mode));
        }
        assert_eq!(BlendMode::from_key("colorBurn"), Some(BlendMode::ColorBurn));
        assert_eq!(BlendMode::from_key("nope"), None);
    }
}
