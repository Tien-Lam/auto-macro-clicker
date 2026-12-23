//! Looks for a color at one point, or anywhere in an area.
use super::{
    color::{pixels, Color},
    Detection,
};
use crate::visual::{Raster, Rect, Scope};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PixelDetector {
    /// A location is a single point, so its size is always 1 × 1.
    pub scope: Scope,
    pub color: Color,
    /// How far red, green and blue may each be from `color`.
    pub tolerance: u8,
}
impl PixelDetector {
    pub fn validate(&self) -> Result<(), String> {
        self.scope.validate()?;
        match &self.scope {
            Scope::Location { rect } if rect.width != 1 || rect.height != 1 => {
                Err("a color point must be 1 × 1 pixel".into())
            }
            _ => Ok(()),
        }
    }
    /// Finds the first pixel within the tolerance. Without one, the reading is
    /// the closest color that was seen.
    pub fn detect(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let width = frame.rect.width as usize;
        let mut closest: Option<(u8, Color)> = None;
        for (index, color) in pixels(frame)?.enumerate() {
            if index.is_multiple_of(4096) && cancelled() {
                return Err("visual evaluation cancelled".into());
            }
            let Some(color) = color else { continue };
            let distance = color.distance(self.color);
            if distance <= self.tolerance {
                return Ok(Detection::Matched {
                    place: Some(Rect {
                        x: frame.rect.x + (index % width) as i32,
                        y: frame.rect.y + (index / width) as i32,
                        width: 1,
                        height: 1,
                    }),
                    similarity_percent: None,
                    reading: Some(color.into()),
                });
            }
            if closest.is_none_or(|(best, _)| distance < best) {
                closest = Some((distance, color));
            }
        }
        Ok(match closest {
            Some((_, color)) => Detection::NotMatched {
                reading: Some(color.into()),
            },
            None => Detection::Unreadable {
                reason: "no display shows the place where the color is checked".into(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HIDDEN: [u8; 4] = [0, 0, 0, 0];
    fn detect(tolerance: u8, width: u32, rgba: &[[u8; 4]]) -> Detection {
        let rect = Rect {
            x: -5,
            y: 10,
            width,
            height: rgba.len() as u32 / width,
        };
        let detector = PixelDetector {
            scope: Scope::Region { rect: rect.clone() },
            color: Color([200, 0, 0]),
            tolerance,
        };
        detector.validate().unwrap();
        let rgba = rgba.concat();
        detector.detect(&Raster { rect, rgba }, &|| false).unwrap()
    }
    #[test]
    fn reports_the_place_and_color_of_the_first_match() {
        let frame = [
            [0, 0, 0, 255],
            [9, 9, 9, 255],
            [190, 0, 10, 255],
            [200, 0, 0, 255],
        ];
        assert_eq!(
            detect(10, 2, &frame),
            Detection::Matched {
                place: Some(Rect {
                    x: -5,
                    y: 11,
                    width: 1,
                    height: 1
                }),
                similarity_percent: None,
                reading: Some("#be000a".into()),
            }
        );
    }
    #[test]
    fn a_mismatch_reports_the_closest_visible_color() {
        let frame = [[0, 0, 0, 255], [190, 0, 10, 255], [200, 0, 0, 0]];
        assert_eq!(
            detect(9, 3, &frame),
            Detection::NotMatched {
                reading: Some("#be000a".into())
            }
        );
    }
    #[test]
    fn a_place_without_a_display_is_unreadable_even_when_black_is_accepted() {
        assert!(matches!(
            detect(255, 1, &[HIDDEN]),
            Detection::Unreadable { .. }
        ));
    }
    #[test]
    fn a_point_is_one_pixel_and_cancellation_is_an_error() {
        let mut detector: PixelDetector = serde_json::from_str(
            r##"{"scope":{"kind":"location","rect":{"x":0,"y":0,"width":1,"height":1}},"color":"#c80000","tolerance":0}"##,
        )
        .unwrap();
        detector.validate().unwrap();
        let frame = Raster {
            rect: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            rgba: vec![200, 0, 0, 255],
        };
        assert!(detector.detect(&frame, &|| true).is_err());
        detector.scope = Scope::Location {
            rect: Rect {
                width: 2,
                ..frame.rect
            },
        };
        assert!(detector.validate().is_err());
    }
}
