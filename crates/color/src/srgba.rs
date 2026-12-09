use crate::{Hsla, LinearRgba};

/// sRGB + linear alpha color.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Srgba {
    /// The red channel, sRGB-encoded, 0.0 to 1.0.
    pub r: f32,
    /// The green channel, sRGB-encoded, 0.0 to 1.0.
    pub g: f32,
    /// The blue channel, sRGB-encoded, 0.0 to 1.0.
    pub b: f32,
    /// The alpha, linear, 0.0 transparent to 1.0 opaque.
    pub a: f32,
}

impl Srgba {
    /// Creates a color from sRGB-encoded channels and linear alpha.
    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Returns the channels as `[r, g, b, a]`, still sRGB-encoded.
    #[inline]
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Construct from raw sRGB bytes (0–255).
    #[inline]
    pub fn from_bytes(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }

    /// Construct from a CSS-style hex string (`#RRGGBB` or `#RRGGBBAA`).
    ///
    /// Returns `None` if the string is malformed.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        let parse_byte = |s: &str| u8::from_str_radix(s, 16).ok();
        match hex.len() {
            6 => Some(Self::from_bytes(
                parse_byte(&hex[0..2])?,
                parse_byte(&hex[2..4])?,
                parse_byte(&hex[4..6])?,
                255,
            )),
            8 => Some(Self::from_bytes(
                parse_byte(&hex[0..2])?,
                parse_byte(&hex[2..4])?,
                parse_byte(&hex[4..6])?,
                parse_byte(&hex[6..8])?,
            )),
            _ => None,
        }
    }

    /// Formats the color as an uppercase CSS-style hex string, `#RRGGBB` when
    /// alpha is 1.0 and `#RRGGBBAA` when it is below.
    ///
    /// Each channel is clamped to 0.0 to 1.0 and rounded to the nearest byte, so
    /// an alpha just below 1.0 still writes its `AA` digits, as `FF`.
    ///
    /// # Examples
    ///
    /// ```
    /// use concerto_color::Srgba;
    ///
    /// assert_eq!(Srgba::new(1.0, 0.5, 0.0, 1.0).to_hex(), "#FF8000");
    /// assert_eq!(Srgba::new(1.0, 0.5, 0.0, 0.5).to_hex(), "#FF800080");
    /// assert_eq!(Srgba::new(1.0, 0.5, 0.0, 0.999).to_hex(), "#FF8000FF");
    /// ```
    pub fn to_hex(&self) -> String {
        let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
        let rgb = format!(
            "#{:02X}{:02X}{:02X}",
            byte(self.r),
            byte(self.g),
            byte(self.b)
        );
        if self.a == 1.0 {
            rgb
        } else {
            format!("{rgb}{:02X}", byte(self.a))
        }
    }

    /// Relative luminance computed after converting to linear light.
    #[inline]
    pub fn luminance(&self) -> f32 {
        LinearRgba::from(*self).luminance()
    }

    /// Converts to linear light.
    #[inline]
    pub fn to_linear(self) -> LinearRgba {
        LinearRgba::from(self)
    }

    /// Converts to hue, saturation and lightness.
    #[inline]
    pub fn to_hsl(self) -> Hsla {
        Hsla::from(self)
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

impl From<Srgba> for LinearRgba {
    fn from(c: Srgba) -> Self {
        Self::new(
            srgb_to_linear(c.r),
            srgb_to_linear(c.g),
            srgb_to_linear(c.b),
            c.a,
        )
    }
}

impl From<LinearRgba> for Srgba {
    fn from(c: LinearRgba) -> Self {
        Self::new(
            linear_to_srgb(c.r),
            linear_to_srgb(c.g),
            linear_to_srgb(c.b),
            c.a,
        )
    }
}
