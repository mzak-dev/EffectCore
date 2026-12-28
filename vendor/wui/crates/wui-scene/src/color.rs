/// A straight-alpha sRGB color; components are in `0.0..=1.0`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Opacity.
    pub a: f32,
}

impl Color {
    /// Fully transparent.
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    /// Opaque white.
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    /// Opaque black.
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    /// Creates a color from components.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// An opaque color from `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Self {
        Self::hexa((rgb << 8) | 0xff)
    }

    /// A color from `0xRRGGBBAA`.
    pub const fn hexa(rgba: u32) -> Self {
        let [r, g, b, a] = rgba.to_be_bytes();
        Self::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0)
    }

    /// Parses `#rgb`, `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.trim().strip_prefix('#')?;
        if !digits.is_ascii() {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            3 => {
                let spread = |shift: u32| ((value >> shift) & 0xf) * 0x11;
                Some(Self::hex((spread(8) << 16) | (spread(4) << 8) | spread(0)))
            }
            6 => Some(Self::hex(value)),
            8 => Some(Self::hexa(value)),
            _ => None,
        }
    }

    /// Formats as `#rrggbb`, or `#rrggbbaa` when not opaque.
    pub fn to_hex(self) -> String {
        let [r, g, b, a] = self.to_bytes();
        if a == u8::MAX {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    /// The components as bytes.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255"
    )]
    pub fn to_bytes(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a].map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    /// The same color with its opacity multiplied by `factor`.
    #[must_use]
    pub fn opacity(self, factor: f32) -> Self {
        Self::new(self.r, self.g, self.b, self.a * factor)
    }

    /// Interpolates towards `other`; `amount` 0 is `self` and 1 is `other`.
    #[must_use]
    pub fn mix(self, other: Self, amount: f32) -> Self {
        // Fading from or to transparent keeps the hue of the visible color.
        let (from, to) = match (self.a <= 0.0, other.a <= 0.0) {
            (true, false) => (other.opacity(0.0), other),
            (false, true) => (self, self.opacity(0.0)),
            _ => (self, other),
        };
        let lerp = |a: f32, b: f32| a + (b - a) * amount;
        Self::new(
            lerp(from.r, to.r),
            lerp(from.g, to.g),
            lerp(from.b, to.b),
            lerp(from.a, to.a),
        )
    }

    /// Perceived lightness in `0.0..=1.0`, for choosing readable text over a fill.
    pub fn luminance(self) -> f32 {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b
    }

    /// Components multiplied by opacity.
    pub fn premultiplied(self) -> [f32; 4] {
        [self.r * self.a, self.g * self.a, self.b * self.a, self.a]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        for text in ["#16171a", "#7c9cff80"] {
            assert_eq!(Color::parse(text).unwrap().to_hex(), text);
        }
        assert_eq!(Color::parse("#fff"), Some(Color::WHITE));
        assert_eq!(Color::parse("red"), None);
    }

    #[test]
    fn fading_to_transparent_keeps_the_hue() {
        let half = Color::hex(0xff0000).mix(Color::TRANSPARENT, 0.5);
        assert_eq!(half, Color::new(1.0, 0.0, 0.0, 0.5));
    }
}
