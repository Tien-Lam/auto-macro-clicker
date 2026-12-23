//! Reads how full a bar is, such as health or progress.
use super::{
    color::{pixels, Color},
    Detection,
};
use crate::visual::{present, Raster, Scope};
use serde::{Deserialize, Serialize};

/// Lines that do not fit a filled part followed by an empty part, such as a
/// border or a marker. With more than this the area does not show a readable bar.
const MAX_MISFIT_PERCENT: usize = 10;

/// The way the filled part grows.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Direction {
    Right,
    Left,
    Up,
    Down,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Comparison {
    AtLeast,
    AtMost,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BarDetector {
    /// Always a region: the inside of the bar.
    pub scope: Scope,
    pub direction: Direction,
    pub color: Color,
    /// The color of the unfilled part. Without it, an empty bar looks the same
    /// as a missing one, so it is unreadable.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub empty_color: Option<Color>,
    /// How far red, green and blue may each be from either color.
    pub tolerance: u8,
    pub comparison: Comparison,
    pub percent: u8,
}

/// One pixel-wide line across the bar.
#[derive(Clone, Copy, Default)]
struct Line {
    filled: usize,
    empty: usize,
}

impl BarDetector {
    pub fn validate(&self) -> Result<(), String> {
        self.scope.validate()?;
        if !matches!(self.scope, Scope::Region { .. }) {
            return Err("a bar needs a fixed area".into());
        }
        if self.percent > 100 {
            return Err("bar level must be between 0 and 100 percent".into());
        }
        if self.empty_color == Some(self.color) {
            return Err("the filled and empty colors of a bar must differ".into());
        }
        Ok(())
    }
    pub fn detect(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let percent = match self.measure(frame, cancelled)? {
            Ok(percent) => percent,
            Err(reason) => {
                return Ok(Detection::Unreadable {
                    reason: format!("the bar could not be measured because {reason}"),
                })
            }
        };
        // Compares the whole number that is shown, so the two always agree.
        let matched = match self.comparison {
            Comparison::AtLeast => percent >= self.percent,
            Comparison::AtMost => percent <= self.percent,
        };
        let reading = Some(format!("{percent}%"));
        Ok(if matched {
            Detection::Matched {
                place: Some(frame.rect.clone()),
                similarity_percent: None,
                reading,
            }
        } else {
            Detection::NotMatched { reading }
        })
    }
    /// The filled share, or why it cannot be told.
    fn measure(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Result<u8, String>, String> {
        let width = frame.rect.width as usize;
        let height = frame.rect.height as usize;
        let sideways = matches!(self.direction, Direction::Right | Direction::Left);
        let (length, thickness) = if sideways {
            (width, height)
        } else {
            (height, width)
        };
        let mut lines = vec![Line::default(); length];
        for (index, color) in pixels(frame)?.enumerate() {
            if index.is_multiple_of(4096) && cancelled() {
                return Err("visual evaluation cancelled".into());
            }
            let Some(color) = color else {
                return Ok(Err("part of its area is not on a display".into()));
            };
            let line = &mut lines[if sideways {
                index % width
            } else {
                index / width
            }];
            let to_filled = color.distance(self.color);
            let to_empty = self.empty_color.map(|empty| color.distance(empty));
            if to_empty.is_some_and(|to_empty| to_empty < to_filled) {
                line.empty += usize::from(to_empty <= Some(self.tolerance));
            } else {
                line.filled += usize::from(to_filled <= self.tolerance);
            }
        }
        if matches!(self.direction, Direction::Left | Direction::Up) {
            lines.reverse();
        }
        // At least half of a line decides it, so text over the bar does not.
        let filled = |line: &Line| line.filled * 2 >= thickness;
        let empty = |line: &Line| {
            !filled(line) && (self.empty_color.is_none() || line.empty * 2 >= thickness)
        };
        // Put the end of the filled part where the fewest lines are misfits.
        let mut misfits = lines.iter().filter(|line| !empty(line)).count();
        let mut best = (misfits, 0);
        for (index, line) in lines.iter().enumerate() {
            misfits -= usize::from(!empty(line));
            misfits += usize::from(!filled(line));
            if misfits < best.0 {
                best = (misfits, index + 1);
            }
        }
        let (misfits, end) = best;
        // This is 0% only if the start of the bar is seen to be empty and no
        // line is filled: anything else there could be hiding the last of the fill.
        if end == 0 && (self.empty_color.is_none() || !empty(&lines[0]) || lines.iter().any(filled))
        {
            let start = match self.direction {
                Direction::Right | Direction::Down => 0,
                Direction::Left | Direction::Up => length - 1,
            };
            let index = if sideways {
                thickness / 2 * width + start
            } else {
                start * width + thickness / 2
            };
            let seen = pixels(frame)?.nth(index).flatten().map(String::from);
            return Ok(Err(format!(
                "its fill color was not found where the bar starts, which shows {}",
                seen.unwrap_or_default()
            )));
        }
        if misfits * 100 > length * MAX_MISFIT_PERCENT {
            return Ok(Err(
                "its area does not show one filled part followed by one empty part".into(),
            ));
        }
        // Rounding never turns a nearly empty bar into 0%, or a nearly full one into 100%.
        Ok(Ok(if end == 0 {
            0
        } else if end == length {
            100
        } else {
            ((end * 200 + length) / (length * 2)).clamp(1, 99) as u8
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::Rect;
    const FULL: [u8; 4] = [200, 0, 0, 255];
    const EMPTY: [u8; 4] = [40, 40, 40, 255];
    const TEXT: [u8; 4] = [255, 255, 255, 255];
    const HIDDEN: [u8; 4] = [0, 0, 0, 0];

    fn detector(direction: Direction, empty: bool) -> BarDetector {
        BarDetector {
            scope: Scope::Region {
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
            },
            direction,
            color: Color([200, 0, 0]),
            empty_color: empty.then_some(Color([40, 40, 40])),
            tolerance: 10,
            comparison: Comparison::AtLeast,
            percent: 50,
        }
    }
    fn frame(width: u32, pixels: &[[u8; 4]]) -> Raster {
        Raster {
            rect: Rect {
                x: 7,
                y: -9,
                width,
                height: pixels.len() as u32 / width,
            },
            rgba: pixels.concat(),
        }
    }
    /// A bar one pixel thick, given as runs of the same pixel.
    fn row(runs: &[(usize, [u8; 4])]) -> Vec<[u8; 4]> {
        runs.iter()
            .flat_map(|(count, pixel)| vec![*pixel; *count])
            .collect()
    }
    fn percent(empty: bool, runs: &[(usize, [u8; 4])]) -> Result<u8, String> {
        let pixels = row(runs);
        detector(Direction::Right, empty)
            .measure(&frame(pixels.len() as u32, &pixels), &|| false)
            .unwrap()
    }

    #[test]
    fn measures_in_every_direction() {
        let pixels = row(&[(30, FULL), (70, EMPTY)]);
        for (direction, width, expected) in [(Direction::Right, 100, 30), (Direction::Down, 1, 30)]
        {
            let result = detector(direction, true).measure(&frame(width, &pixels), &|| false);
            assert_eq!(result.unwrap(), Ok(expected));
        }
        let pixels = row(&[(70, EMPTY), (30, FULL)]);
        for (direction, width) in [(Direction::Left, 100), (Direction::Up, 1)] {
            for empty in [true, false] {
                let result = detector(direction, empty).measure(&frame(width, &pixels), &|| false);
                assert_eq!(result.unwrap(), Ok(30));
            }
        }
        // Read the wrong way round, the bar does not begin where expected.
        let wrong = detector(Direction::Right, true).measure(&frame(100, &pixels), &|| false);
        assert!(wrong.unwrap().is_err());
    }
    #[test]
    fn a_missing_bar_is_unreadable_and_only_a_visible_empty_bar_is_0_percent() {
        assert!(percent(false, &[(100, EMPTY)]).is_err());
        assert!(percent(false, &[(100, TEXT)]).is_err());
        assert!(percent(true, &[(100, TEXT)]).is_err());
        assert_eq!(percent(true, &[(100, EMPTY)]), Ok(0));
        assert_eq!(percent(true, &[(100, FULL)]), Ok(100));
        assert_eq!(percent(false, &[(100, FULL)]), Ok(100));
    }
    #[test]
    fn only_a_wholly_empty_or_full_bar_reads_0_or_100_percent() {
        for empty in [true, false] {
            assert_eq!(percent(empty, &[(1, FULL), (299, EMPTY)]), Ok(1));
            assert_eq!(percent(empty, &[(299, FULL), (1, EMPTY)]), Ok(99));
        }
    }
    #[test]
    fn something_unknown_at_the_start_is_not_an_empty_bar() {
        let reason = percent(true, &[(10, TEXT), (90, EMPTY)]).unwrap_err();
        assert!(reason.ends_with("shows #ffffff"), "{reason}");
        assert!(percent(true, &[(5, EMPTY), (5, FULL), (90, EMPTY)]).is_err());
        let pixels = row(&[(90, EMPTY), (10, TEXT)]);
        for (direction, width) in [(Direction::Left, 100), (Direction::Up, 1)] {
            let result = detector(direction, false).measure(&frame(width, &pixels), &|| false);
            assert!(result.unwrap().unwrap_err().ends_with("shows #ffffff"));
        }
    }
    #[test]
    fn a_covered_or_offscreen_bar_is_unreadable() {
        // Something covers the end. The empty color is what gives that away.
        assert!(percent(true, &[(30, FULL), (30, EMPTY), (40, TEXT)]).is_err());
        assert!(percent(false, &[(30, FULL), (30, EMPTY), (40, FULL)]).is_err());
        assert!(percent(true, &[(99, FULL), (1, HIDDEN)]).is_err());
        assert!(percent(false, &[(30, FULL), (70, HIDDEN)]).is_err());
    }
    #[test]
    fn a_thin_border_or_marker_does_not_stop_the_reading() {
        let bordered = [(2, TEXT), (58, FULL), (38, EMPTY), (2, TEXT)];
        assert_eq!(percent(true, &bordered), Ok(60));
        assert_eq!(percent(false, &bordered), Ok(60));
        let marked = [(20, FULL), (3, TEXT), (27, FULL), (50, EMPTY)];
        assert_eq!(percent(true, &marked), Ok(50));
    }
    #[test]
    fn text_over_less_than_half_of_the_thickness_is_ignored() {
        let mut pixels = Vec::new();
        for text in [false, true, false] {
            for x in 0..40 {
                pixels.push(match x {
                    _ if text => TEXT,
                    0..10 => FULL,
                    _ => EMPTY,
                });
            }
        }
        let result = detector(Direction::Right, true).measure(&frame(40, &pixels), &|| false);
        assert_eq!(result.unwrap(), Ok(25));
    }
    #[test]
    fn a_wide_tolerance_takes_the_nearer_color() {
        let mut detector = detector(Direction::Right, true);
        detector.tolerance = 255;
        let pixels = row(&[(25, FULL), (75, EMPTY)]);
        let result = detector.measure(&frame(100, &pixels), &|| false);
        assert_eq!(result.unwrap(), Ok(25));
    }
    #[test]
    fn compares_the_percentage_that_is_shown() {
        // 99 of 200 lines is 49.5%, shown as 50%.
        let frame = frame(200, &row(&[(99, FULL), (101, EMPTY)]));
        let mut detector = detector(Direction::Right, false);
        let matched = Detection::Matched {
            place: Some(frame.rect.clone()),
            similarity_percent: None,
            reading: Some("50%".into()),
        };
        assert_eq!(detector.detect(&frame, &|| false).unwrap(), matched);
        detector.comparison = Comparison::AtMost;
        assert_eq!(detector.detect(&frame, &|| false).unwrap(), matched);
        detector.percent = 49;
        assert_eq!(
            detector.detect(&frame, &|| false).unwrap(),
            Detection::NotMatched {
                reading: Some("50%".into())
            }
        );
        assert!(detector.detect(&frame, &|| true).is_err());
    }
    #[test]
    fn refuses_settings_that_cannot_describe_a_bar() {
        let valid = detector(Direction::Right, true);
        valid.validate().unwrap();
        for scope in [
            Scope::Screen {},
            Scope::Window {},
            Scope::Location {
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 9,
                    height: 1,
                },
            },
        ] {
            let bar = BarDetector {
                scope,
                ..valid.clone()
            };
            assert!(bar.validate().is_err());
        }
        let too_full = BarDetector {
            percent: 101,
            ..valid.clone()
        };
        assert!(too_full.validate().is_err());
        let same_colors = BarDetector {
            empty_color: Some(valid.color),
            ..valid
        };
        assert!(same_colors.validate().is_err());
    }
}
