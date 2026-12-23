//! Turns captured pixels into text and numbers on this device, with the
//! Tesseract engine and English model built into the app. This module never
//! captures the screen, injects input or sends pixels anywhere.
//!
//! Recognition can misread. A number that is missing, ambiguous or possibly
//! misread is an error for the caller to report, never a value to act on.
#![allow(dead_code)] // Text conditions (#273) are the first caller.
use crate::visual::{Raster, Rect};

/// Small screen text reads far better enlarged and away from the image edge.
const MAX_SCALE: u32 = 3;
const PADDING: u32 = 24;
const MAX_ENLARGED_PIXELS: u64 = 24_000_000;
const MAX_NUMBER_DIGITS: usize = 15;
/// Every wrong digit in the engine comparison on #269 that the other number
/// rules let through scored below this, and 98% of right numbers above it.
const MIN_NUMBER_CONFIDENCE: f32 = 76.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Word {
    pub text: String,
    /// Desktop pixels, always inside the captured area.
    pub rect: Rect,
    /// How sure the engine is, from 0 to 100.
    pub confidence: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub words: Vec<Word>,
}
#[derive(Clone, Debug, PartialEq)]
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
    let lines = engine::recognize(Enlarged::new(frame, cancelled)?, cancelled)?;
    Ok(RecognizedText {
        lines: lines.into_iter().flat_map(split_columns).collect(),
    })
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

/// Labels side by side, such as two buttons, are read as one line. A gap wider
/// than twice the text height starts a new one.
fn split_columns(words: Vec<Word>) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for word in words {
        let joined = lines.last_mut().filter(|line| {
            let last = &line.words[line.words.len() - 1].rect;
            let gap = i64::from(word.rect.x) - i64::from(last.x) - i64::from(last.width);
            gap <= 2 * i64::from(last.height.max(word.rect.height))
        });
        match joined {
            Some(line) => line.words.push(word),
            None => lines.push(Line { words: vec![word] }),
        }
    }
    lines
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
                matches!(c, '.' | ',' | '|' | '!') || "oqdilszbga".contains(c.to_ascii_lowercase())
            });
            if word.confidence < MIN_NUMBER_CONFIDENCE
                || misread_before
                || letters.get(at).is_some_and(|c| c.is_alphabetic())
            {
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

/// Dark text on white, enlarged and padded, ready for recognition.
struct Enlarged {
    width: u32,
    height: u32,
    grey: Vec<u8>,
    scale: u32,
    source: Rect,
}
impl Enlarged {
    fn new(frame: &Raster, cancelled: &dyn Fn() -> bool) -> Result<Self, String> {
        let (width, height) = (frame.rect.width, frame.rect.height);
        let padded = |size: u32, scale: u32| size as u64 * scale as u64 + 2 * PADDING as u64;
        let scale = (1..=MAX_SCALE)
            .rev()
            .find(|scale| padded(width, *scale) * padded(height, *scale) <= MAX_ENLARGED_PIXELS)
            .ok_or("the area is too large to read text from; select a smaller area")?;
        let grey: Vec<u8> = frame
            .rgba
            .chunks_exact(4)
            .map(|p| match p[3] {
                255 => ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8,
                _ => 0, // Gaps between displays hold no pixels.
            })
            .collect();
        let grey = dark_on_white(&grey, width as usize);
        if cancelled() {
            return Err("text reading cancelled".into());
        }
        let (out_width, out_height) = (padded(width, scale) as u32, padded(height, scale) as u32);
        let mut out = vec![255; (out_width * out_height) as usize];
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
    fn desktop_rect(&self, (left, top, right, bottom): (i32, i32, i32, i32)) -> Rect {
        let span = |low: i32, high: i32, size: u32| {
            let source = |v: i32| (v - PADDING as i32) as f64 / self.scale as f64;
            let start = (source(low).floor() as i64).clamp(0, size as i64 - 1);
            let end = (source(high).ceil() as i64).clamp(start + 1, size as i64);
            (start as i32, (end - start) as u32)
        };
        let (x, width) = span(left, right, self.source.width);
        let (y, height) = span(top, bottom, self.source.height);
        Rect {
            x: self.source.x + x,
            y: self.source.y + y,
            width,
            height,
        }
    }
}

/// Rewrites a greyscale screen area as dark text on white. Screens mix light
/// text on dark panels with dark text on light ones, and their frames look
/// like letters, both of which make the engine miss whole labels.
///
/// Large areas of even colour are background and turn white. Every other pixel
/// becomes as dark as it differs from the background beside it.
fn dark_on_white(grey: &[u8], width: usize) -> Vec<u8> {
    const EVEN: u8 = 3;
    const MIN_BACKGROUND: usize = 800;
    const MIN_INK: u8 = 16;
    let height = grey.len() / width;
    let mut even = Groups::new(grey.len());
    for at in 0..grey.len() {
        if at % width > 0 && grey[at].abs_diff(grey[at - 1]) <= EVEN {
            even.join(at, at - 1);
        }
        if at >= width && grey[at].abs_diff(grey[at - width]) <= EVEN {
            even.join(at, at - width);
        }
    }
    let mut areas = vec![0usize; grey.len()];
    (0..grey.len()).for_each(|at| areas[even.root(at)] += 1);
    let min_area = MIN_BACKGROUND.min(grey.len() / 4);
    let page = background(grey, width);
    let mut ink = vec![0u8; grey.len()];
    for y in 0..height {
        let row = y * width..(y + 1) * width;
        let is_background: Vec<bool> = row
            .clone()
            .map(|at| areas[even.root(at)] >= min_area)
            .collect();
        // Until the first background pixel, use that one.
        let first = is_background.iter().position(|b| *b);
        let mut level = first.map_or(page, |x| grey[row.start + x]);
        for (x, at) in row.enumerate() {
            if is_background[x] {
                level = grey[at];
            } else {
                ink[at] = grey[at].abs_diff(level);
            }
        }
    }
    remove_frames(&mut ink, width, MIN_INK);
    ink.iter().map(|level| 255 - level).collect()
}

/// Erases connected ink that is a long thin rule or a hollow outline.
fn remove_frames(ink: &mut [u8], width: usize, min_ink: u8) {
    const LONG: usize = 40;
    const THIN: usize = 3;
    const MIN_OUTLINE: usize = 12;
    let mut shapes = Groups::new(ink.len());
    for at in 0..ink.len() {
        if ink[at] <= min_ink {
            continue;
        }
        let x = at % width;
        if x > 0 && ink[at - 1] > min_ink {
            shapes.join(at, at - 1);
        }
        if at >= width {
            let above = at - width - usize::from(x > 0)..=at - width + usize::from(x + 1 < width);
            for above in above.filter(|above| ink[*above] > min_ink) {
                shapes.join(at, above);
            }
        }
    }
    struct Shape {
        left: usize,
        right: usize,
        top: usize,
        bottom: usize,
        pixels: usize,
    }
    let mut found: std::collections::HashMap<usize, Shape> = std::collections::HashMap::new();
    for at in (0..ink.len()).filter(|at| ink[*at] > min_ink) {
        let (x, y) = (at % width, at / width);
        let shape = found.entry(shapes.root(at)).or_insert(Shape {
            left: x,
            right: x,
            top: y,
            bottom: y,
            pixels: 0,
        });
        shape.left = shape.left.min(x);
        shape.right = shape.right.max(x);
        shape.bottom = y;
        shape.pixels += 1;
    }
    found.retain(|_, shape| {
        let (w, h) = (shape.right - shape.left + 1, shape.bottom - shape.top + 1);
        w.max(h) > LONG && w.min(h) <= THIN
            || w.min(h) > MIN_OUTLINE && shape.pixels * 100 < w * h * 12
    });
    for (at, level) in ink.iter_mut().enumerate() {
        if *level > min_ink && found.contains_key(&shapes.root(at)) {
            *level = 0;
        }
    }
}

/// Groups of connected pixels (a union-find forest).
struct Groups(Vec<u32>);
impl Groups {
    fn new(pixels: usize) -> Self {
        Self((0..pixels as u32).collect())
    }
    fn root(&mut self, mut at: usize) -> usize {
        while self.0[at] as usize != at {
            self.0[at] = self.0[self.0[at] as usize];
            at = self.0[at] as usize;
        }
        at
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b) as u32;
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
mod engine {
    use super::{Enlarged, Word};
    use parking_lot::Mutex;
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc::{self, RecvTimeoutError},
            Arc,
        },
        thread,
        time::{Duration, Instant},
    };
    use tesseract_rs::{TessPageSegMode, TesseractAPI, TesseractError};

    const TIME_LIMIT: Duration = Duration::from_secs(10);
    /// Loading the model takes longer than reading a small area, so keep it.
    static ENGINE: Mutex<Option<TesseractAPI>> = Mutex::new(None);

    /// The engine cannot be interrupted, so it runs on its own thread and this
    /// returns as soon as it is cancelled. An abandoned read ends by itself, and
    /// any reads that were waiting for it give up without starting.
    pub fn recognize(
        image: Enlarged,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Vec<Word>>, String> {
        let (sender, result) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let gave_up = abandoned.clone();
        thread::Builder::new()
            .name("text-recognition".into())
            .spawn(move || {
                let mut engine = ENGINE.lock();
                if !gave_up.load(Ordering::SeqCst) {
                    let read = read(&mut engine, &image);
                    if read.is_err() {
                        *engine = None; // Start afresh after any failure.
                    }
                    let _ = sender.send(read);
                }
            })
            .map_err(|error| format!("text reading could not start: {error}"))?;
        let deadline = Instant::now() + TIME_LIMIT;
        loop {
            let stopped = cancelled();
            if stopped || Instant::now() >= deadline {
                abandoned.store(true, Ordering::SeqCst);
                return Err(if stopped {
                    "text reading cancelled".into()
                } else {
                    "text reading took too long; select a smaller area".into()
                });
            }
            match result.recv_timeout(Duration::from_millis(5)) {
                Ok(read) => return read.map_err(|error| format!("text reading failed: {error}")),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("text reading ended unexpectedly".into())
                }
            }
        }
    }

    fn read(
        engine: &mut Option<TesseractAPI>,
        image: &Enlarged,
    ) -> Result<Vec<Vec<Word>>, TesseractError> {
        if engine.is_none() {
            let new = TesseractAPI::new();
            new.init_embedded("eng")?;
            new.set_page_seg_mode(TessPageSegMode::PSM_SINGLE_BLOCK)?;
            *engine = Some(new);
        }
        let engine = engine.as_ref().ok_or(TesseractError::InitError)?;
        let (width, height) = (image.width as i32, image.height as i32);
        engine.set_image(&image.grey, width, height, 1, width)?;
        engine.set_source_resolution(96 * image.scale as i32)?;
        // One row per word: level, page, block, paragraph, line, word, left,
        // top, width, height, confidence, text. Other levels are not words.
        let table = engine.get_tsv_text(0)?;
        let mut lines: Vec<Vec<Word>> = Vec::new();
        let mut current = "";
        for row in table.lines().filter(|row| row.starts_with("5\t")) {
            let word = parse_row(row).ok_or(TesseractError::OcrError)?;
            // Everything up to the fifth tab names the line.
            let line = row
                .match_indices('\t')
                .nth(4)
                .map_or(row, |(end, _)| &row[..end]);
            if line != current {
                lines.push(Vec::new());
                current = line;
            }
            let ([left, top, width, height], confidence, text) = word;
            if let (Some(line), false) = (lines.last_mut(), text.trim().is_empty()) {
                line.push(Word {
                    text: text.trim().into(),
                    rect: image.desktop_rect((left, top, left + width, top + height)),
                    confidence,
                });
            }
        }
        Ok(lines)
    }

    fn parse_row(row: &str) -> Option<([i32; 4], f32, &str)> {
        let mut fields = row.splitn(12, '\t').skip(6);
        let mut number = || fields.next()?.parse::<f32>().ok();
        let place = [number()?, number()?, number()?, number()?].map(|v| v as i32);
        Some((place, number()?, fields.next()?))
    }
}

#[cfg(not(windows))]
mod engine {
    use super::{Enlarged, Word};
    pub fn recognize(_: Enlarged, _: &dyn Fn() -> bool) -> Result<Vec<Vec<Word>>, String> {
        Err("reading text is only available on Windows".into())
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
                    confidence: 95.0,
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
    fn uncertain_digits_are_never_numbers_but_uncertain_words_do_not_matter() {
        let mut text = read(&["Level 8"]);
        text.lines[0].words[0].confidence = 10.0;
        let number = |text: &RecognizedText| text.number(Position::Only, DecimalMark::Point);
        assert_eq!(number(&text).unwrap().value, 8.0);
        text.lines[0].words[1].confidence = 60.0;
        assert_eq!(number(&text), Err(NumberError::Unclear("8".into())));
    }

    #[test]
    fn labels_far_apart_are_separate_lines() {
        let mut words = read(&["Save changes Cancel"]).lines.remove(0).words;
        words[2].rect.x += 40;
        let text = RecognizedText {
            lines: split_columns(words),
        };
        assert_eq!(text.text(), "Save changes\nCancel");
        assert!(text.find("changes cancel", false).is_none());
    }

    #[test]
    fn enlarging_keeps_ink_and_maps_boxes_back_to_the_desktop() {
        let mut frame = plain(20, 10, 40);
        let image = Enlarged::new(&frame, &|| false).unwrap();
        assert_eq!((image.scale, image.width, image.height), (3, 108, 78));
        assert!(image.grey.iter().all(|level| *level == 255));
        // The word covers source pixels 5..15 across and 2..8 down.
        let rect = image.desktop_rect((39, 30, 69, 48));
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (-95, 42, 10, 6));
        let rect = image.desktop_rect((-500, 0, 9000, 1));
        assert!(frame.rect.contains(&rect));

        frame.rgba[(3 * 20 + 4) * 4..][..3].fill(240);
        let image = Enlarged::new(&frame, &|| false).unwrap();
        let at = |x: usize, y: usize| image.grey[(24 + y) * 108 + 24 + x];
        assert!(at(4 * 3 + 1, 3 * 3 + 1) < 60);
        assert_eq!(at(0, 0), 255);
    }

    #[test]
    fn light_and_dark_panels_both_become_dark_on_white_without_frames() {
        // A dark panel with a light border on a white page, 100 by 60.
        let mut grey = vec![255u8; 100 * 60];
        for y in 10..50 {
            for x in 10..90 {
                let border = y == 10 || y == 49 || x == 10 || x == 89;
                grey[y * 100 + x] = if border { 120 } else { 30 };
            }
        }
        grey[5 * 100 + 50..][..6].fill(0); // Dark mark on the page.
        grey[30 * 100 + 50..][..6].fill(230); // Light mark on the panel.
        let clean = dark_on_white(&grey, 100);
        let ink: Vec<usize> = (0..clean.len()).filter(|at| clean[*at] < 200).collect();
        let marks: Vec<usize> = (550..556).chain(3050..3056).collect();
        assert_eq!(ink, marks);
    }

    #[test]
    fn large_areas_use_a_smaller_scale_or_are_refused() {
        let scale = |width, height| {
            Enlarged::new(&plain(width, height, 0), &|| false).map(|image| image.scale)
        };
        assert_eq!(scale(1000, 100), Ok(3));
        assert_eq!(scale(2736, 1824), Ok(2));
        assert_eq!(scale(4000, 4000), Ok(1));
        let cancelled = Enlarged::new(&plain(20, 10, 0), &|| true);
        assert!(cancelled.err().unwrap().contains("cancelled"));
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_refuse_instead_of_reading_nothing() {
        assert!(recognize(&plain(20, 10, 0), &|| false).is_err());
    }
}

/// Reads text that Windows itself draws.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::ptr;
    use windows_sys::Win32::Graphics::Gdi::*;

    /// Draws text with its top left corner 10 pixels into the area.
    fn drawn(text: &str, font_name: &str, height: i32, ink: u32, paper: u32) -> Raster {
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
            for (to, from) in font.lfFaceName.iter_mut().zip(font_name.encode_utf16()) {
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
                let frame = drawn("Inventory full 1,234", "Segoe UI", height, ink, paper);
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
        let empty = recognize(&drawn("", "Segoe UI", 16, 0, 0xFFFFFF), &|| false).unwrap();
        assert!(empty.lines.is_empty());
        let frame = drawn("Inventory full", "Segoe UI", 16, 0, 0xFFFFFF);
        assert!(recognize(&frame, &|| true)
            .unwrap_err()
            .contains("cancelled"));
    }

    /// Run this after changing the engine, its model or the picture cleanup:
    /// `cargo test --release --lib text_recognition -- --ignored --nocapture`
    #[test]
    #[ignore = "accuracy measurement over 960 pictures"]
    fn small_text_in_common_fonts_is_read_accurately() {
        let samples = [
            ("Gold: 1,234", Some(1234.0)),
            ("HP 73/100", None),
            ("Inventory full", None),
            ("99%", Some(99.0)),
            ("7", Some(7.0)),
            ("42", Some(42.0)),
            ("-15", Some(-15.0)),
            ("3.14", Some("3.14".parse().unwrap())),
            ("12:45", None),
            ("Level 8", Some(8.0)),
            ("Connection lost", None),
            ("OK", None),
            ("$1,299.50", Some(1299.5)),
            ("Save changes?", None),
            ("0", Some(0.0)),
            ("Wave 101", Some(101.0)),
        ];
        let bare = |text: &str| text.split_whitespace().collect::<String>();
        let (mut total, mut right, mut numbers, mut refused) = (0, 0, 0, 0);
        let (mut misread, mut wrong_numbers) = (Vec::new(), Vec::new());
        let start = std::time::Instant::now();
        for font in ["Segoe UI", "Consolas", "Arial", "Tahoma"] {
            for height in [12, 14, 16, 20, 28] {
                // Black on white, light grey on dark grey and yellow on dark red.
                for (ink, paper) in [(0, 0xFFFFFF), (0xE8E8E8, 0x202020), (0x66E0FF, 0x1F1F7A)] {
                    for (sample, value) in samples {
                        let frame = drawn(sample, font, height, ink, paper);
                        let text = recognize(&frame, &|| false).unwrap();
                        total += 1;
                        if bare(&text.text()) == bare(sample) {
                            right += 1;
                        } else {
                            misread.push((sample, text.text(), font, height));
                        }
                        let Some(value) = value else { continue };
                        numbers += 1;
                        match text.number(Position::Only, DecimalMark::Point) {
                            Ok(number) if number.value == value => {}
                            Ok(number) => wrong_numbers.push((sample, number.value, font, height)),
                            Err(_) => refused += 1,
                        }
                    }
                }
            }
        }
        println!("{right} of {total} right in {:?}", start.elapsed());
        println!("{refused} of {numbers} numbers refused, wrong: {wrong_numbers:?}");
        println!("misread: {misread:?}");
        assert!(wrong_numbers.is_empty());
        assert!(right * 100 >= total * 95);
    }
}
