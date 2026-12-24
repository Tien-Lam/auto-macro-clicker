//! Reads a number in an area and compares it with a value.
use super::Detection;
use crate::{
    text_recognition::{
        number_area_fits, recognize_number, Comparison, DecimalMark, Number, NumberError, Position,
    },
    visual::{present, Raster, Scope},
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU8;

/// Every whole number up to this is exact.
const MAX_VALUE: f64 = 1e15;
const MAX_POSITION: u8 = 99;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NumberDetector {
    /// Always a region: the area around the number.
    pub scope: Scope,
    /// Which number to use, counted from the top left. Without it, the area
    /// must show exactly one.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub position: Option<NonZeroU8>,
    pub decimal_mark: DecimalMark,
    pub comparison: Comparison,
    pub value: f64,
}

impl NumberDetector {
    pub fn validate(&self) -> Result<(), String> {
        self.scope.validate()?;
        let Scope::Region { rect } = &self.scope else {
            return Err("a number needs a fixed area".into());
        };
        if !number_area_fits(rect) {
            return Err(
                "the area is too large to read a number from; select a smaller area".into(),
            );
        }
        if self.position.is_some_and(|at| at.get() > MAX_POSITION) {
            return Err(format!(
                "the position of a number must be between 1 and {MAX_POSITION}"
            ));
        }
        if !self.value.is_finite() || self.value.abs() > MAX_VALUE {
            return Err("the value to compare with is too large".into());
        }
        Ok(())
    }
    pub fn detect(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let position = self
            .position
            .map_or(Position::Only, |at| Position::Nth(at.into()));
        recognize_number(frame, position, self.decimal_mark, cancelled)
            .map(|number| self.decide(number))
    }
    fn decide(&self, number: Result<Number, NumberError>) -> Detection {
        let number = match number {
            Ok(number) => number,
            Err(error) => {
                return Detection::Unreadable {
                    reason: error.to_string(),
                }
            }
        };
        let reading = Some(number.value.to_string());
        if self.comparison.holds(number.value, self.value) {
            Detection::Matched {
                place: Some(number.rect),
                similarity_percent: None,
                reading,
            }
        } else {
            Detection::NotMatched { reading }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::Rect;

    fn detector(comparison: Comparison, value: f64) -> NumberDetector {
        NumberDetector {
            scope: Scope::Region { rect: place() },
            position: None,
            decimal_mark: DecimalMark::Point,
            comparison,
            value,
        }
    }
    fn place() -> Rect {
        Rect {
            x: -5,
            y: 10,
            width: 90,
            height: 20,
        }
    }
    #[test]
    fn a_number_matches_by_value_and_reports_its_place() {
        let number = Number {
            value: 12.5,
            rect: place(),
        };
        assert_eq!(
            detector(Comparison::Above, 12.0).decide(Ok(number.clone())),
            Detection::Matched {
                place: Some(place()),
                similarity_percent: None,
                reading: Some("12.5".into()),
            }
        );
        assert_eq!(
            detector(Comparison::Below, 12.5).decide(Ok(number)),
            Detection::NotMatched {
                reading: Some("12.5".into()),
            }
        );
    }
    #[test]
    fn a_number_that_cannot_be_told_is_never_a_mismatch() {
        for error in [
            NumberError::Missing(0),
            NumberError::Several(2),
            NumberError::Unclear("1O".into()),
        ] {
            let detection = detector(Comparison::Below, 5.0).decide(Err(error));
            assert!(matches!(detection, Detection::Unreadable { .. }));
        }
    }
    #[test]
    fn refuses_other_areas_and_impossible_settings() {
        assert!(detector(Comparison::Equal, -1e15).validate().is_ok());
        for value in [f64::NAN, f64::INFINITY, 2e15] {
            assert!(detector(Comparison::Equal, value).validate().is_err());
        }
        let mut far = detector(Comparison::Equal, 1.0);
        far.position = NonZeroU8::new(100);
        assert!(far.validate().is_err());
        let mut wide = detector(Comparison::Equal, 1.0);
        wide.scope = Scope::Screen {};
        assert!(wide.validate().is_err());
        for (width, height, fits) in [(1920, 1080, true), (2560, 1440, false)] {
            let mut area = place();
            (area.width, area.height) = (width, height);
            wide.scope = Scope::Region { rect: area };
            assert_eq!(wide.validate().is_ok(), fits);
        }
    }
}
