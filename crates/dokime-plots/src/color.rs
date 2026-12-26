// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Colours, the trace palette and the sequential colour scales.

/// A straight (not premultiplied) RGBA colour with channels in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

    /// An opaque colour from `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Color {
        Color {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    /// The same colour at `alpha`.
    pub const fn with_alpha(self, alpha: f32) -> Color {
        Color { a: alpha, ..self }
    }

    fn lerp(self, other: Color, t: f32) -> Color {
        Color {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// A colour from RGBA bytes.
    pub fn from_rgba8(rgba: [u8; 4]) -> Color {
        Color {
            r: rgba[0] as f32 / 255.0,
            g: rgba[1] as f32 / 255.0,
            b: rgba[2] as f32 / 255.0,
            a: rgba[3] as f32 / 255.0,
        }
    }

    /// The colour as RGBA bytes.
    pub fn to_rgba8(self) -> [u8; 4] {
        let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        [byte(self.r), byte(self.g), byte(self.b), byte(self.a)]
    }
}

/// Colours a plot's chrome and assigns trace colours in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub background: Color,
    pub foreground: Color,
    pub muted: Color,
    pub grid: Color,
    pub crosshair: Color,
    pub warning: Color,
    pub palette: Vec<Color>,
}

impl Theme {
    pub fn reference(&self, index: usize) -> Color {
        let colors =
            if self.background.r < 0.5 { [0x8ba2b2, 0xe5d5c3, 0x987f7f, 0xdacbde] } else { [0x415166, 0x9c8378, 0x435f52, 0x8f889f] };
        Color::hex(colors[index % 4])
    }

    pub fn dark() -> Theme {
        Theme {
            background: Color::hex(0x1b1b1b),
            foreground: Color::hex(0xddd9c8),
            muted: Color::hex(0xddd9c8).with_alpha(0.7),
            grid: Color::hex(0xddd9c8).with_alpha(0.07),
            crosshair: Color::hex(0xddd9c8).with_alpha(0.35),
            warning: Color::hex(0xd0aa63),
            palette: [0xd67069, 0xeeaf6e, 0xa2933b, 0x88cf8a, 0x37a69a, 0x85bcf5, 0x987aca, 0xeca0c4].map(Color::hex).to_vec(),
        }
    }

    pub fn light() -> Theme {
        Theme {
            background: Color::hex(0xf6f3e9),
            foreground: Color::hex(0x161616),
            muted: Color::hex(0x161616).with_alpha(0.7),
            grid: Color::hex(0x161616).with_alpha(0.07),
            crosshair: Color::hex(0x161616).with_alpha(0.35),
            warning: Color::hex(0x7a5a28),
            palette: [0xb54a46, 0xde9046, 0x847514, 0x67b36a, 0x008574, 0x619dda, 0x6f4fa1, 0xd887ae].map(Color::hex).to_vec(),
        }
    }

    /// The colour of the trace at `index`, cycling through the palette.
    pub fn trace(&self, index: usize) -> Color {
        if self.palette.is_empty() {
            return self.foreground;
        }
        self.palette[index % self.palette.len()]
    }
}

/// A sequential colour scale for colour-by values and contour fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorScale {
    #[default]
    Thermal,
    Viridis,
    Cividis,
    Inferno,
}

impl ColorScale {
    /// The colour at `t`, clamped to `0.0..=1.0`. Non-finite values have no colour.
    pub fn at(self, t: f64) -> Color {
        if !t.is_finite() {
            return Color::TRANSPARENT;
        }
        let stops = self.stops();
        let scaled = (t.clamp(0.0, 1.0) * (stops.len() - 1) as f64) as f32;
        let index = (scaled as usize).min(stops.len() - 2);
        Color::hex(stops[index]).lerp(Color::hex(stops[index + 1]), scaled - index as f32)
    }

    /// The scale sampled at `count` evenly spaced points, as RGBA bytes, for fast lookups.
    pub fn table(self, count: usize) -> Vec<[u8; 4]> {
        let last = count.max(2) - 1;
        (0..=last).map(|index| self.at(index as f64 / last as f64).to_rgba8()).collect()
    }

    fn stops(self) -> &'static [u32] {
        match self {
            ColorScale::Thermal => &[0xffffcc, 0xffeda0, 0xfed976, 0xfeb24c, 0xfd8d3c, 0xfc4e2a, 0xe31a1c, 0xbd0026, 0x800026],
            ColorScale::Viridis => &[0x440154, 0x482878, 0x3e4989, 0x31688e, 0x26828e, 0x1f9e89, 0x35b779, 0x6ece58, 0xb5de2b, 0xfde725],
            ColorScale::Cividis => &[0x00224e, 0x123570, 0x3b496c, 0x575d6d, 0x707173, 0x8a8779, 0xa69d75, 0xc4b56c, 0xe4cf5b, 0xfee838],
            ColorScale::Inferno => &[0x000004, 0x1b0c41, 0x4a0c6b, 0x781c6d, 0xa52c60, 0xcf4446, 0xed6925, 0xfb9b06, 0xf7d13d, 0xfcffa4],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_ends_match_their_stops() {
        assert_eq!(ColorScale::Viridis.at(0.0).to_rgba8(), [0x44, 0x01, 0x54, 0xff]);
        assert_eq!(ColorScale::Viridis.at(1.0).to_rgba8(), [0xfd, 0xe7, 0x25, 0xff]);
        assert_eq!(ColorScale::Viridis.at(7.0), ColorScale::Viridis.at(1.0));
        assert_eq!(ColorScale::Inferno.at(f64::NAN), Color::TRANSPARENT);
    }
}
