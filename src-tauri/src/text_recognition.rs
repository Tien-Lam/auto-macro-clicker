//! Turns captured pixels into text and numbers on this device. This module
//! never captures the screen, injects input or sends pixels anywhere.
//!
//! Recognition can misread. A number that is missing, ambiguous or possibly
//! misread is an error for the caller to report, never a value to act on.
#![allow(dead_code)] // Text conditions (#273) are the first caller.
use crate::visual::{Raster, Rect};

/// Small screen text reads far better enlarged and away from the image edge.
const MAX_SCALE: u32 = 3;
const PADDING: u32 = 24;
const MAX_ENLARGED_PIXELS: u64 = 20_000_000;
const MAX_NUMBER_DIGITS: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    pub text: String,
    /// Desktop pixels, always inside the captured area.
    pub rect: Rect,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub words: Vec<Word>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecognizedText {
    pub lines: Vec<Line>,
}

/// Reads the text in a captured frame. Every error means that nothing was
/// read; an area without text is a successful result without lines.
pub(crate) fn recognize(
    frame: &Raster,
    cancelled: &dyn Fn() -> bool,
) -> Result<RecognizedText, String> {
    if frame.rgba.len() != frame.rect.validate()? * 4 {
        return Err("capture returned invalid pixel data".into());
    }
    let image = Enlarged::new(frame, native::max_dimension()?, cancelled)?;
    let mut lines = native::recognize(&image, cancelled)?;
    for line in &mut lines {
        line.words.retain(|word| !word.text.trim().is_empty());
    }
    lines.retain(|line| !line.words.is_empty());
    Ok(RecognizedText { lines })
}

impl RecognizedText {
    pub fn text(&self) -> String {
        let line = |line: &Line| {
            let words: Vec<_> = line.words.iter().map(|word| word.text.as_str()).collect();
            words.join(" ")
        };
        self.lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    /// Finds the first place where `wanted` appears on one line, ignoring
    /// letter case. Spaces are ignored too, because recognition often drops or
    /// adds them. With `whole_words`, "full" is not found inside "fullness".
    pub fn find(&self, wanted: &str, whole_words: bool) -> Option<Rect> {
        let wanted: Vec<char> = folded(wanted).collect();
        if wanted.is_empty() {
            return None;
        }
        self.lines.iter().find_map(|line| {
            let letters: Vec<(char, usize)> = line
                .words
                .iter()
                .enumerate()
                .flat_map(|(index, word)| folded(&word.text).map(move |letter| (letter, index)))
                .collect();
            // Two neighbouring letters belong to one word unless a space or
            // punctuation separates them.
            let joined = |right: usize| {
                right > 0
                    && right < letters.len()
                    && letters[right - 1].1 == letters[right].1
                    && letters[right - 1].0.is_alphanumeric()
                    && letters[right].0.is_alphanumeric()
            };
            letters
                .windows(wanted.len())
                .enumerate()
                .find(|(start, found)| {
                    found.iter().map(|(letter, _)| letter).eq(&wanted)
                        && !(whole_words && (joined(*start) || joined(start + wanted.len())))
                })
                .map(|(_, found)| {
                    let (first, last) = (found[0].1, found[found.len() - 1].1);
                    bounds(&line.words[first..=last])
                })
        })
    }

    /// Reads the only number in the text, or the one at `position`.
    pub fn number(&self, position: Position, mark: DecimalMark) -> Result<Number, NumberError> {
        let mut numbers = Vec::new();
        for line in &self.lines {
            line_numbers(line, mark, &mut numbers)?;
        }
        let index = match position {
            Position::Only if numbers.len() > 1 => return Err(NumberError::Several(numbers.len())),
            Position::Only => 0,
            Position::Nth(position) => position.get() - 1,
        };
        let count = numbers.len();
        numbers
            .into_iter()
            .nth(index)
            .ok_or(NumberError::Missing(count))
    }
}

/// Which number to use when an area can show more than one, such as "73/100".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    Only,
    Nth(std::num::NonZeroUsize),
}
/// "1.234" is a different number in different countries, so it is never guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecimalMark {
    Point,
    Comma,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Number {
    pub value: f64,
    /// Desktop pixels of the words that hold the number.
    pub rect: Rect,
}
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NumberError {
    #[error("the area does not show enough numbers ({0} found)")]
    Missing(usize),
    #[error("the area shows {0} numbers; choose which one to use or select a smaller area")]
    Several(usize),
    #[error("\"{0}\" could not be read as a number with certainty")]
    Unclear(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    Above,
    AtLeast,
    Equal,
    AtMost,
    Below,
}
impl Comparison {
    pub fn holds(self, value: f64, limit: f64) -> bool {
        match self {
            Self::Above => value > limit,
            Self::AtLeast => value >= limit,
            Self::Equal => value == limit,
            Self::AtMost => value <= limit,
            Self::Below => value < limit,
        }
    }
}

fn folded(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|letter| !letter.is_whitespace())
        .flat_map(char::to_lowercase)
}

/// `words` must not be empty.
fn bounds(words: &[Word]) -> Rect {
    let left = words.iter().map(|w| w.rect.x).min().unwrap();
    let top = words.iter().map(|w| w.rect.y).min().unwrap();
    let right = words.iter().map(|w| w.rect.x + w.rect.width as i32).max();
    let bottom = words.iter().map(|w| w.rect.y + w.rect.height as i32).max();
    Rect {
        x: left,
        y: top,
        width: (right.unwrap() - left) as u32,
        height: (bottom.unwrap() - top) as u32,
    }
}

fn is_minus(letter: char) -> bool {
    matches!(letter, '-' | '\u{2212}' | '\u{2010}'..='\u{2014}')
}

/// Adds every number on a line, or refuses the line when any digits in it may
/// be part of a misread or split number.
fn line_numbers(
    line: &Line,
    mark: DecimalMark,
    numbers: &mut Vec<Number>,
) -> Result<(), NumberError> {
    for (index, word) in line.words.iter().enumerate() {
        let letters: Vec<char> = word.text.chars().collect();
        let unclear = || NumberError::Unclear(word.text.clone());
        let next_starts_with_digit = line
            .words
            .get(index + 1)
            .is_some_and(|next| next.text.starts_with(|c: char| c.is_ascii_digit()));
        // "- 15" at the start of a line may be a minus sign that came loose.
        if index == 0 && letters.iter().all(|c| is_minus(*c)) && next_starts_with_digit {
            return Err(NumberError::Unclear(format!(
                "{} {}",
                word.text, line.words[1].text
            )));
        }
        let mut at = 0;
        while at < letters.len() {
            if !letters[at].is_numeric() {
                at += 1;
                continue;
            }
            let start = at;
            while at < letters.len()
                && (letters[at].is_numeric() || matches!(letters[at], '.' | ','))
            {
                at += 1;
            }
            let mut end = at;
            if matches!(letters[end - 1], '.' | ',') {
                // Sentence punctuation is fine; "1, 234" is a split number.
                end -= 1;
                if at == letters.len() && next_starts_with_digit {
                    return Err(unclear());
                }
            }
            let before = start.checked_sub(1).map(|i| letters[i]);
            let negative = before.is_some_and(is_minus)
                && !start
                    .checked_sub(2)
                    .is_some_and(|i| letters[i].is_alphanumeric());
            // Letters touching digits are often misread digits: "1O0", "l5".
            let misread_before = before.is_some_and(|c| {
                matches!(c, '.' | ',' | '|' | '!') || "oqdilszbg".contains(c.to_ascii_lowercase())
            });
            if misread_before || letters.get(at).is_some_and(|c| c.is_alphabetic()) {
                return Err(unclear());
            }
            let value = parse_digits(&letters[start..end], mark).ok_or_else(unclear)?;
            numbers.push(Number {
                value: if negative { -value } else { value },
                rect: word.rect.clone(),
            });
        }
    }
    Ok(())
}

/// Accepts plain digits, thousands in exact groups of three, and one decimal
/// part. Anything else, such as "12.3.4" or "1,23", is refused.
fn parse_digits(digits: &[char], mark: DecimalMark) -> Option<f64> {
    let (decimal, group) = match mark {
        DecimalMark::Point => ('.', ','),
        DecimalMark::Comma => (',', '.'),
    };
    let text: String = digits.iter().collect();
    let (whole, fraction) = match text.split_once(decimal) {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text.as_str(), None),
    };
    let only_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut groups = whole.split(group);
    let first = groups.next()?;
    let rest: Vec<_> = groups.collect();
    if !only_digits(first)
        || (!rest.is_empty() && first.len() > 3)
        || rest
            .iter()
            .any(|part| part.len() != 3 || !only_digits(part))
        || fraction.is_some_and(|part| !only_digits(part))
    {
        return None;
    }
    let (whole, fraction) = (format!("{first}{}", rest.concat()), fraction.unwrap_or(""));
    if whole.len() + fraction.len() > MAX_NUMBER_DIGITS {
        return None;
    }
    format!("{whole}.{fraction}").parse().ok()
}

/// A padded, enlarged, greyscale copy of a frame, ready for recognition.
struct Enlarged {
    width: u32,
    height: u32,
    grey: Vec<u8>,
    scale: u32,
    source: Rect,
}
impl Enlarged {
    fn new(
        frame: &Raster,
        max_dimension: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let (width, height) = (frame.rect.width, frame.rect.height);
        let padded = |size: u32, scale: u32| size as u64 * scale as u64 + 2 * PADDING as u64;
        let scale = (1..=MAX_SCALE)
            .rev()
            .find(|scale| {
                let (width, height) = (padded(width, *scale), padded(height, *scale));
                width.max(height) <= max_dimension as u64 && width * height <= MAX_ENLARGED_PIXELS
            })
            .ok_or("the area is too large to read text from; select a smaller area")?;
        let grey: Vec<u8> = frame
            .rgba
            .chunks_exact(4)
            .map(|p| match p[3] {
                255 => ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8,
                _ => 0, // Gaps between displays hold no pixels.
            })
            .collect();
        let (out_width, out_height) = (padded(width, scale) as u32, padded(height, scale) as u32);
        let mut out = vec![background(&grey, width as usize); (out_width * out_height) as usize];
        let columns = samples(width as usize, scale as usize);
        let rows = samples(height as usize, scale as usize);
        // Enlarge each source row sideways once, then blend rows downwards.
        let mut wide = Vec::with_capacity(columns.len() * height as usize);
        for row in grey.chunks_exact(width as usize) {
            if cancelled() {
                return Err("text reading cancelled".into());
            }
            wide.extend(
                columns.iter().map(|(at, weights)| {
                    (0..4).map(|i| row[at[i]] as f32 * weights[i]).sum::<f32>()
                }),
            );
        }
        for (y, (at, weights)) in rows.iter().enumerate() {
            if cancelled() {
                return Err("text reading cancelled".into());
            }
            let source = at.map(|row| &wide[row * columns.len()..][..columns.len()]);
            let start = (y + PADDING as usize) * out_width as usize + PADDING as usize;
            for (x, pixel) in out[start..start + columns.len()].iter_mut().enumerate() {
                let value: f32 = (0..4).map(|i| source[i][x] * weights[i]).sum();
                *pixel = value.round() as u8; // Float casts saturate.
            }
        }
        Ok(Self {
            width: out_width,
            height: out_height,
            grey: out,
            scale,
            source: frame.rect.clone(),
        })
    }

    /// Maps a box in this image back to desktop pixels inside the source.
    /// The engine reports boxes as if the image had been turned upright, so
    /// `angle` (degrees clockwise) turns them back around the image centre.
    fn desktop_rect(&self, x: f64, y: f64, width: f64, height: f64, angle: f64) -> Rect {
        let (sin, cos) = angle.to_radians().sin_cos();
        let (cx, cy) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        let corners = [
            (x, y),
            (x + width, y),
            (x, y + height),
            (x + width, y + height),
        ]
        .map(|(x, y)| (x - cx, y - cy))
        .map(|(x, y)| (cx + x * cos - y * sin, cy + x * sin + y * cos));
        let span = |values: [f64; 4], size: u32| {
            let source = |v: f64| (v - PADDING as f64) / self.scale as f64;
            let low = values.iter().copied().fold(f64::INFINITY, f64::min);
            let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let start = (source(low).floor() as i64).clamp(0, size as i64 - 1);
            let end = (source(high).ceil() as i64).clamp(start + 1, size as i64);
            (start as i32, (end - start) as u32)
        };
        let (left, width) = span(corners.map(|c| c.0), self.source.width);
        let (top, height) = span(corners.map(|c| c.1), self.source.height);
        Rect {
            x: self.source.x + left,
            y: self.source.y + top,
            width,
            height,
        }
    }
}

/// The most common grey level along the image border.
fn background(grey: &[u8], width: usize) -> u8 {
    let mut counts = [0usize; 256];
    let rows = grey.len() / width;
    for (y, row) in grey.chunks_exact(width).enumerate() {
        if y == 0 || y == rows - 1 {
            row.iter().for_each(|p| counts[*p as usize] += 1);
        } else {
            counts[row[0] as usize] += 1;
            counts[row[width - 1] as usize] += 1;
        }
    }
    (0..=255u8)
        .max_by_key(|level| counts[*level as usize])
        .unwrap()
}

/// Catmull-Rom source positions and weights for each enlarged pixel.
fn samples(size: usize, scale: usize) -> Vec<([usize; 4], [f32; 4])> {
    (0..size * scale)
        .map(|out| {
            let position = (out as f32 + 0.5) / scale as f32 - 0.5;
            let base = position.floor();
            let t = position - base;
            let at = [-1, 0, 1, 2]
                .map(|offset| (base as i64 + offset).clamp(0, size as i64 - 1) as usize);
            let weights = [
                ((2.0 - t) * t - 1.0) * t / 2.0,
                ((3.0 * t - 5.0) * t * t + 2.0) / 2.0,
                ((4.0 - 3.0 * t) * t + 1.0) * t / 2.0,
                (t - 1.0) * t * t / 2.0,
            ];
            (at, weights)
        })
        .collect()
}

#[cfg(windows)]
mod native {
    use super::{Enlarged, Line, Word};
    use std::{
        thread,
        time::{Duration, Instant},
    };
    use windows::{
        core::Error,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    /// `AsyncStatus::Started`, which the `windows` crate does not re-export.
    const STARTED: i32 = 0;
    const TIME_LIMIT: Duration = Duration::from_secs(10);

    fn failed(error: Error) -> String {
        format!("Windows could not read text: {error}")
    }

    pub fn max_dimension() -> Result<u32, String> {
        OcrEngine::MaxImageDimension().map_err(failed)
    }

    pub fn recognize(image: &Enlarged, cancelled: &dyn Fn() -> bool) -> Result<Vec<Line>, String> {
        // Windows answers "no engine" with success and an empty result.
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|error| {
            if error.code().is_ok() {
                "Windows has no text recognition installed for your languages; add a language with optical character recognition in Windows Settings".into()
            } else {
                failed(error)
            }
        })?;
        let bitmap = (|| {
            let writer = DataWriter::new()?;
            writer.WriteBytes(&image.grey)?;
            SoftwareBitmap::CreateCopyFromBuffer(
                &writer.DetachBuffer()?,
                BitmapPixelFormat::Gray8,
                image.width as i32,
                image.height as i32,
            )
        })()
        .map_err(failed)?;
        let operation = engine.RecognizeAsync(&bitmap).map_err(failed)?;
        let deadline = Instant::now() + TIME_LIMIT;
        while operation.Status().map_err(failed)?.0 == STARTED {
            let stopped = cancelled();
            if stopped || Instant::now() >= deadline {
                let _ = operation.Cancel();
                return Err(if stopped {
                    "text reading cancelled".into()
                } else {
                    "text reading timed out; select a smaller area".into()
                });
            }
            thread::sleep(Duration::from_millis(2));
        }
        if cancelled() {
            return Err("text reading cancelled".into());
        }
        let result = operation.GetResults().map_err(failed)?;
        // The angle is absent when the engine found no text to measure.
        let angle = result.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0);
        (|| {
            result
                .Lines()?
                .into_iter()
                .map(|line| {
                    let words = line.Words()?.into_iter().map(|word| {
                        let r = word.BoundingRect()?;
                        let [x, y, w, h] = [r.X, r.Y, r.Width, r.Height].map(f64::from);
                        Ok(Word {
                            text: word.Text()?.to_string(),
                            rect: image.desktop_rect(x, y, w, h, angle),
                        })
                    });
                    Ok(Line {
                        words: words.collect::<Result<_, Error>>()?,
                    })
                })
                .collect::<Result<_, Error>>()
        })()
        .map_err(failed)
    }
}

#[cfg(not(windows))]
mod native {
    use super::{Enlarged, Line};
    const UNAVAILABLE: &str = "reading text is only available on Windows";
    pub fn max_dimension() -> Result<u32, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn recognize(_: &Enlarged, _: &dyn Fn() -> bool) -> Result<Vec<Line>, String> {
        Err(UNAVAILABLE.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line per string, with each word ten pixels per letter.
    fn read(lines: &[&str]) -> RecognizedText {
        let line = |(row, line): (usize, &&str)| {
            let mut x = -50;
            let words = line.split(' ').map(|text| {
                let width = text.chars().count() as u32 * 10;
                let rect = Rect {
                    x,
                    y: row as i32 * 20,
                    width,
                    height: 15,
                };
                x += width as i32 + 10;
                Word {
                    text: text.into(),
                    rect,
                }
            });
            Line {
                words: words.collect(),
            }
        };
        RecognizedText {
            lines: lines.iter().enumerate().map(line).collect(),
        }
    }
    fn only(text: &str) -> Result<f64, NumberError> {
        let number = read(&[text]).number(Position::Only, DecimalMark::Point);
        number.map(|number| number.value)
    }

    #[test]
    fn finds_words_whatever_the_case_or_spacing() {
        let text = read(&["Your inventory", "Inventory is FULL."]);
        assert_eq!(text.text(), "Your inventory\nInventory is FULL.");
        let found = text.find("is full", true).unwrap();
        assert_eq!(
            (found.x, found.y, found.width, found.height),
            (50, 20, 80, 15)
        );
        assert!(text.find("isfull", true).is_some());
        assert_eq!(text.find("inventory", true).unwrap().y, 0);
        assert!(text.find("full inventory", false).is_none());
        assert!(text.find(" ", false).is_none());
        assert!(read(&[]).find("full", false).is_none());
    }

    #[test]
    fn whole_words_are_not_found_inside_longer_words() {
        let text = read(&["Look, fullness", "OK"]);
        assert_eq!(text.find("ok", false).unwrap().y, 0);
        assert_eq!(text.find("ok", true).unwrap().y, 20);
        assert!(text.find("full", true).is_none());
        assert!(text.find("look", true).is_some());
    }

    #[test]
    fn reads_common_number_forms() {
        for (text, value) in [
            ("7", 7.0),
            ("Gold: 1,234", 1234.0),
            ("$1,299.50", 1299.5),
            ("99%", 99.0),
            ("-15", -15.0),
            ("\u{2212}2.75", -2.75),
            ("Score 1,234,567.", 1234567.0),
            ("Gold - 15", 15.0),
        ] {
            assert_eq!(only(text), Ok(value), "{text}");
        }
        let comma = |text| read(&[text]).number(Position::Only, DecimalMark::Comma);
        assert_eq!(comma("1.234,5").unwrap().value, 1234.5);
        assert_eq!(comma("1.234").unwrap().value, 1234.0);
        assert_eq!(only("1.234"), Ok(1.234));
    }

    #[test]
    fn possible_misreads_are_never_numbers() {
        for text in [
            "1O0",
            "5O",
            "l5",
            "O7",
            "|5",
            "1,23",
            "1234,567",
            "12.3.4",
            "1, 234",
            "3. 14",
            ".5",
            "- 15",
            "1234567890123456",
            "\u{0663}",
        ] {
            assert!(matches!(only(text), Err(NumberError::Unclear(_))), "{text}");
        }
    }

    #[test]
    fn several_or_missing_numbers_are_reported() {
        let text = read(&["HP 73/100", "Level 8"]);
        let nth = |n| {
            let position = Position::Nth(std::num::NonZeroUsize::new(n).unwrap());
            text.number(position, DecimalMark::Point)
        };
        assert_eq!(
            text.number(Position::Only, DecimalMark::Point),
            Err(NumberError::Several(3))
        );
        assert_eq!(nth(1).unwrap().value, 73.0);
        assert_eq!(nth(2).unwrap().value, 100.0);
        let level = nth(3).unwrap();
        assert_eq!((level.value, level.rect.x, level.rect.y), (8.0, 10, 20));
        assert_eq!(nth(4), Err(NumberError::Missing(3)));
        assert_eq!(only("Level"), Err(NumberError::Missing(0)));
    }

    #[test]
    fn comparisons_treat_the_limit_exactly() {
        use Comparison::*;
        for (comparison, below, equal, above) in [
            (Above, false, false, true),
            (AtLeast, false, true, true),
            (Equal, false, true, false),
            (AtMost, true, true, false),
            (Below, true, false, false),
        ] {
            assert_eq!(comparison.holds(4.0, 5.0), below);
            assert_eq!(comparison.holds(5.0, 5.0), equal);
            assert_eq!(comparison.holds(6.0, 5.0), above);
        }
    }

    fn plain(width: u32, height: u32, level: u8) -> Raster {
        Raster {
            rect: Rect {
                x: -100,
                y: 40,
                width,
                height,
            },
            rgba: [level, level, level, 255].repeat((width * height) as usize),
        }
    }

    #[test]
    fn enlarging_keeps_levels_and_maps_boxes_back_to_the_desktop() {
        let mut frame = plain(20, 10, 200);
        let image = Enlarged::new(&frame, 10_000, &|| false).unwrap();
        assert_eq!((image.scale, image.width, image.height), (3, 108, 78));
        assert!(image.grey.iter().all(|level| *level == 200));
        // The word covers source pixels 5..15 across and 2..8 down.
        let rect = image.desktop_rect(39.0, 30.0, 30.0, 18.0, 0.0);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (-95, 42, 10, 6));
        let rect = image.desktop_rect(39.0, 30.0, 30.0, 18.0, 90.0);
        assert_eq!((rect.width, rect.height), (6, 10));
        let rect = image.desktop_rect(-500.0, 0.0, 9000.0, 1.0, 0.0);
        assert!(frame.rect.contains(&rect));

        frame.rgba[(3 * 20 + 4) * 4..][..3].fill(0);
        let image = Enlarged::new(&frame, 10_000, &|| false).unwrap();
        let at = |x: usize, y: usize| image.grey[(24 + y) * 108 + 24 + x];
        assert_eq!((at(4 * 3 + 1, 3 * 3 + 1), at(0, 0)), (0, 200));
    }

    #[test]
    fn large_areas_use_a_smaller_scale_or_are_refused() {
        let scale = |width, height, limit| {
            Enlarged::new(&plain(width, height, 0), limit, &|| false).map(|image| image.scale)
        };
        assert_eq!(scale(2560, 1440, 10_000), Ok(2));
        assert_eq!(scale(400, 10, 1_000), Ok(2));
        assert!(scale(1_000, 10, 1_000).unwrap_err().contains("too large"));
        let cancelled = Enlarged::new(&plain(20, 10, 0), 10_000, &|| true);
        assert!(cancelled.err().unwrap().contains("cancelled"));
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_refuse_instead_of_reading_nothing() {
        assert!(recognize(&plain(20, 10, 0), &|| false).is_err());
    }
}

/// Runs the recognizer built into Windows on text that Windows draws.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::ptr;
    use windows_sys::Win32::Graphics::Gdi::*;

    /// Draws text with its top left corner 10 pixels into the area.
    fn drawn(text: &str, height: i32, ink: u32, paper: u32) -> Raster {
        let rect = Rect {
            x: -300,
            y: 70,
            width: 260,
            height: 50,
        };
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = rect.width as i32;
            info.bmiHeader.biHeight = -(rect.height as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            assert!(!bitmap.is_null());
            let mut font: LOGFONTW = std::mem::zeroed();
            font.lfHeight = -height;
            font.lfQuality = CLEARTYPE_QUALITY;
            for (to, from) in font.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *to = from;
            }
            let font = CreateFontIndirectW(&font);
            let old_bitmap = SelectObject(dc, bitmap);
            let old_font = SelectObject(dc, font);
            SetBkColor(dc, paper);
            SetTextColor(dc, ink);
            let letters: Vec<u16> = text.encode_utf16().collect();
            let area = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: rect.width as i32,
                bottom: rect.height as i32,
            };
            let count = letters.len() as u32;
            assert_ne!(
                ExtTextOutW(
                    dc,
                    10,
                    10,
                    ETO_OPAQUE,
                    &area,
                    letters.as_ptr(),
                    count,
                    ptr::null()
                ),
                0
            );
            GdiFlush();
            let bytes = (rect.width * rect.height * 4) as usize;
            let mut rgba = std::slice::from_raw_parts(bits.cast::<u8>(), bytes).to_vec();
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            DeleteObject(font);
            DeleteObject(bitmap);
            DeleteDC(dc);
            Raster { rect, rgba }
        }
    }

    #[test]
    fn reads_small_text_on_light_and_dark_backgrounds() {
        for height in [12, 16, 24] {
            for (ink, paper) in [(0x000000, 0xFFFFFF), (0xE8E8E8, 0x202020)] {
                let frame = drawn("Inventory full 1,234", height, ink, paper);
                let text = recognize(&frame, &|| false).unwrap();
                let found = text.find("full", true);
                let found = found.unwrap_or_else(|| panic!("{height}px read {:?}", text.text()));
                assert!(frame.rect.contains(&found));
                // "full" starts right of "Inventory" and sits on the drawn line.
                assert!(found.x > frame.rect.x + 10 + 3 * height, "{found:?}");
                assert!(found.y >= frame.rect.y + 8, "{found:?}");
                assert!(found.height <= 2 * height as u32, "{found:?}");
                let number = text.number(Position::Only, DecimalMark::Point).unwrap();
                assert_eq!(number.value, 1234.0);
                assert!(number.rect.x > found.x);
            }
        }
    }

    #[test]
    fn an_empty_area_has_no_text_and_cancelling_is_not_a_result() {
        let empty = recognize(&drawn("", 16, 0, 0xFFFFFF), &|| false).unwrap();
        assert!(empty.lines.is_empty());
        let frame = drawn("Inventory full", 16, 0, 0xFFFFFF);
        assert!(recognize(&frame, &|| true)
            .unwrap_err()
            .contains("cancelled"));
    }

    #[test]
    fn temporary_timing() {
        for (width, height) in [(300, 60), (800, 600), (1920, 1080), (2736, 1824), (3840, 2160)] {
            let small = drawn("Inventory full 1,234", 16, 0, 0xFFFFFF);
            let mut rgba = vec![255u8; width * height * 4];
            for y in 0..height {
                for x in 0..width {
                    let from = ((y % 50) * 260 + x % 260) * 4;
                    rgba[(y * width + x) * 4..][..4].copy_from_slice(&small.rgba[from..][..4]);
                }
            }
            let rect = Rect { x: 0, y: 0, width: width as u32, height: height as u32 };
            let frame = Raster { rect, rgba };
            let start = std::time::Instant::now();
            let image = Enlarged::new(&frame, 10_000, &|| false).unwrap();
            let enlarged = start.elapsed();
            let text = recognize(&frame, &|| false);
            println!("timing {width}x{height} scale {} enlarge {enlarged:?} total {:?} lines {:?}", image.scale, start.elapsed() - enlarged, text.map(|t| (t.lines.len(), t.lines.iter().filter(|l| l.words.iter().any(|w| w.text == "1,234")).count())));
        }
    }
}
