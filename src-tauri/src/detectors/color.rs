//! A screen color and how far a pixel may be from it. Shared by the kinds that
//! compare single pixels.
use crate::visual::Raster;
use serde::{Deserialize, Serialize};

/// Stored as `#rrggbb` in lowercase.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Color(pub [u8; 3]);

impl TryFrom<String> for Color {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        let digits = text
            .strip_prefix('#')
            .filter(|digits| {
                digits.len() == 6
                    && digits
                        .bytes()
                        .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
            })
            .ok_or("a color must be written as #rrggbb in lowercase")?;
        let value = u32::from_str_radix(digits, 16).map_err(|error| error.to_string())?;
        let [_, red, green, blue] = value.to_be_bytes();
        Ok(Self([red, green, blue]))
    }
}
impl From<Color> for String {
    fn from(Color([red, green, blue]): Color) -> Self {
        format!("#{red:02x}{green:02x}{blue:02x}")
    }
}
impl Color {
    /// The largest difference between the two in red, green or blue.
    pub fn distance(self, other: Self) -> u8 {
        (0..3)
            .map(|channel| self.0[channel].abs_diff(other.0[channel]))
            .fold(0, u8::max)
    }
}

/// The captured pixels row by row. None is a place that no display shows.
pub(crate) fn pixels(frame: &Raster) -> Result<impl Iterator<Item = Option<Color>> + '_, String> {
    if frame.rgba.len() != frame.rect.validate()? * 4 {
        return Err("capture returned invalid pixel data".into());
    }
    Ok(frame
        .rgba
        .chunks_exact(4)
        .map(|pixel| (pixel[3] == 255).then_some(Color([pixel[0], pixel[1], pixel[2]]))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn has_one_stored_form() {
        let color: Color = serde_json::from_str(r##""#0a64ff""##).unwrap();
        assert_eq!(color, Color([10, 100, 255]));
        assert_eq!(serde_json::to_string(&color).unwrap(), r##""#0a64ff""##);
        for refused in [
            "#0A64FF", "0a64ff", "#0a64f", "#0a64ff0", "#+a64ff", "#é64f", "",
        ] {
            assert!(Color::try_from(refused.to_string()).is_err(), "{refused}");
        }
    }
    #[test]
    fn distance_is_the_worst_channel() {
        assert_eq!(Color([10, 20, 30]).distance(Color([12, 15, 30])), 5);
        assert_eq!(Color([0, 0, 0]).distance(Color([255, 0, 0])), 255);
    }
}
