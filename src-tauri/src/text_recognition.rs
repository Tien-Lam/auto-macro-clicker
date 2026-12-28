//! Turns captured pixels into text and numbers on this device, with the
//! Tesseract engine and English model built into the app. This module never
//! captures the screen, injects input or sends pixels anywhere.
//!
//! Recognition can misread, most often by losing a tiny decimal point, a minus
//! sign, a slash or the bar of a 5, or by taking a 7 for a 1. A number that is
//! missing, ambiguous or visibly uncertain is an error for the caller to report,
//! never a value to act on. That leaves about 1 wrong number in 200 accepted ones
//! on hard test pictures, mostly in text of 13 pixels or less. Zeros with a slash
//! or dot are cleaned first, but a few are still read as 6 or 8.
//!
//! An area should hold text of about one size. Small text beside much larger
//! text is often missed, and then "the only number" may not be the only one.
#![cfg_attr(not(windows), allow(dead_code))] // Only Windows builds read text.
#[cfg(windows)]
mod engine;
#[cfg(not(windows))]
mod engine {
    use super::{Enlarged, Word};
    pub fn recognize(
        _: &Enlarged,
        _: std::time::Instant,
        _: &dyn Fn() -> bool,
    ) -> Result<Vec<Vec<Word>>, String> {
        Err("reading text is only available on Windows".into())
    }
}

mod slashed_zero;
mod stopping;

use crate::visual::{Raster, Rect};
#[cfg(windows)]
pub(crate) use engine::serve;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

/// Small screen text reads far better enlarged and away from the image edge.
const SCALES: [u32; 3] = [3, 2, 1];
/// A number is read at both sizes, because a digit that is misread with
/// confidence at one is often read differently at the other.
const NUMBER_SCALES: [u32; 2] = [3, 2];
/// The engine misreads large letters. Taller words are shrunk to this height, in
/// captured pixels, before they are enlarged like any other text.
const MAX_WORD_HEIGHT: u32 = 16;
const PADDING: u32 = 24;
const MAX_ENLARGED_PIXELS: u64 = 24_000_000;
const MAX_NUMBER_DIGITS: usize = 15;
/// Right digits rarely score below this. Misread ones often do, but not always.
const MIN_NUMBER_CONFIDENCE: f32 = 76.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Word {
    pub text: String,
    /// Desktop pixels, always inside the captured area.
    pub rect: Rect,
    /// How sure the engine is, from 0 to 100.
    pub confidence: f32,
}
impl Word {
    /// About where some of its letters are, as if all were equally wide. The
    /// engine keeps "Accept/Decline" together and only knows the place of the whole.
    fn part(&self, letters: std::ops::Range<usize>) -> Rect {
        let count = self.text.chars().count().max(1) as u64;
        let edge = |at: usize| (u64::from(self.rect.width) * at as u64 / count) as u32;
        let left = edge(letters.start).min(self.rect.width.saturating_sub(1));
        Rect {
            x: self.rect.x + left as i32,
            width: edge(letters.end).saturating_sub(left).max(1),
            ..self.rect
        }
    }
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
    let text = read_at(frame, 1, &SCALES, cancelled)?;
    let mut heights: Vec<u32> = text.words().map(|word| word.rect.height).collect();
    heights.sort_unstable();
    match heights.get(heights.len() / 2) {
        Some(&middle) if middle > MAX_WORD_HEIGHT => {
            read_at(frame, shrink_for(middle), &SCALES, cancelled)
        }
        _ => Ok(text),
    }
}

fn shrink_for(word_height: u32) -> u32 {
    word_height.div_ceil(MAX_WORD_HEIGHT).max(1)
}

/// Whether `recognize_number` can enlarge an area enough. The renderer has the
/// same limit in `src/detectors/number.ts`.
pub(crate) fn number_area_fits(area: &Rect) -> bool {
    padded_pixels(area.width, area.height, NUMBER_SCALES[0]) <= MAX_ENLARGED_PIXELS
}

fn padded(size: u32, scale: u32) -> u64 {
    size as u64 * scale as u64 + 2 * PADDING as u64
}

fn padded_pixels(width: u32, height: u32, scale: u32) -> u64 {
    padded(width, scale) * padded(height, scale)
}

/// Reads a number twice, at two sizes, and refuses it unless both agree. The
/// outer error means that nothing was read, as in `recognize`.
pub(crate) fn recognize_number(
    frame: &Raster,
    position: Position,
    mark: DecimalMark,
    cancelled: &dyn Fn() -> bool,
) -> Result<Result<Number, NumberError>, String> {
    let mut first = read_at(frame, 1, &NUMBER_SCALES[..1], cancelled)?;
    let height = match first.number(position, mark) {
        Ok(number) => Some(number.rect.height),
        Err(_) => first.words().map(|word| word.rect.height).max(),
    };
    let shrink = shrink_for(height.unwrap_or(1));
    if shrink > 1 {
        first = read_at(frame, shrink, &NUMBER_SCALES[..1], cancelled)?;
    }
    let number = match first.number(position, mark) {
        Ok(number) => number,
        Err(error) => return Ok(Err(error)),
    };
    let second = read_at(frame, shrink, &NUMBER_SCALES[1..], cancelled)?;
    Ok(match second.number(position, mark) {
        Ok(check) if check.value == number.value => Ok(number),
        _ => Err(NumberError::Unclear(first.text())),
    })
}

fn read_at(
    frame: &Raster,
    shrink: u32,
    scales: &[u32],
    cancelled: &dyn Fn() -> bool,
) -> Result<RecognizedText, String> {
    if frame.rgba.len() != frame.rect.validate()? * 4 {
        return Err("capture returned invalid pixel data".into());
    }
    let deadline = Instant::now() + stopping::TIME_LIMIT;
    // Preparing a large picture can take seconds on a slow PC.
    let image = {
        let (frame, scales) = (frame.clone(), scales.to_vec());
        let prepare =
            move |stopped: &dyn Fn() -> bool| Enlarged::new(&frame, shrink, &scales, stopped);
        stopping::stoppable(prepare, &|| stopping::stop_reason(deadline, cancelled))?
    };
    let lines = engine::recognize(&image, deadline, cancelled)?;
    Ok(RecognizedText {
        lines: lines.into_iter().flat_map(split_columns).collect(),
    })
}

impl RecognizedText {
    fn words(&self) -> impl Iterator<Item = &Word> {
        self.lines.iter().flat_map(|line| &line.words)
    }

    pub fn text(&self) -> String {
        let line = |line: &Line| {
            let words: Vec<_> = line.words.iter().map(|word| word.text.as_str()).collect();
            words.join(" ")
        };
        self.lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    /// Finds the first place where `wanted` appears on one line, ignoring
    /// letter case and the kind of quote or dash. Spaces are ignored too, because recognition often drops or
    /// adds them. With `whole_words`, "full" is not found inside "fullness".
    pub fn find(&self, wanted: &str, whole_words: bool) -> Option<Rect> {
        let wanted: Vec<char> = folded(wanted).collect();
        if wanted.is_empty() {
            return None;
        }
        self.lines.iter().find_map(|line| {
            // Each folded letter with its word, and its place in that word.
            let letters: Vec<(char, usize, usize)> = line
                .words
                .iter()
                .enumerate()
                .flat_map(|(index, word)| {
                    let letters = word.text.chars().enumerate();
                    letters.flat_map(move |(at, letter)| fold(letter).map(move |c| (c, index, at)))
                })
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
                    found.iter().map(|(letter, _, _)| letter).eq(&wanted)
                        && !(whole_words && (joined(*start) || joined(start + wanted.len())))
                })
                .map(|(_, found)| {
                    let ((_, first, start), (_, last, end)) = (found[0], found[found.len() - 1]);
                    let parts = (first..=last).map(|index| {
                        let word = &line.words[index];
                        let from = if index == first { start } else { 0 };
                        let all = word.text.chars().count();
                        word.part(from..if index == last { end + 1 } else { all })
                    });
                    bounds(&parts.collect::<Vec<_>>())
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
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DecimalMark {
    Point,
    Comma,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Number {
    pub value: f64,
    /// Desktop pixels, estimated when the number is only part of a word.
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
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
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
    text.chars().flat_map(fold)
}
fn fold(letter: char) -> impl Iterator<Item = char> {
    Some(letter)
        .filter(|letter| !letter.is_whitespace())
        .map(|letter| match letter {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            dash if is_minus(dash) => '-',
            other => other,
        })
        .into_iter()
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

/// `parts` must not be empty.
fn bounds(parts: &[Rect]) -> Rect {
    let left = parts.iter().map(|part| part.x).min().unwrap();
    let top = parts.iter().map(|part| part.y).min().unwrap();
    let right = parts.iter().map(|part| part.x + part.width as i32).max();
    let bottom = parts.iter().map(|part| part.y + part.height as i32).max();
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

fn is_currency(letter: char) -> bool {
    matches!(letter, '$' | '\u{a3}' | '\u{a5}' | '\u{20a0}'..='\u{20cf}')
}

/// Whether a sign next to a digit belongs there. Any other, as in "25@" or
/// "~$5", is probably a misread digit or minus sign.
fn may_precede_digits(letter: char) -> bool {
    letter.is_alphabetic()
        || is_minus(letter)
        || is_currency(letter)
        || "+#([/:=<>*\u{d7}\"'\u{201c}\u{2018}".contains(letter)
}
fn may_follow_digits(letter: char) -> bool {
    is_minus(letter)
        || is_currency(letter)
        || "%/:;)]+=<>*?\u{d7}\"'\u{201d}\u{2019}".contains(letter)
}

/// Letters that digits are often misread as: "1O0", "l5", "A2".
fn looks_like_digit(letter: char) -> bool {
    matches!(letter, '|' | '!') || "oqdilszbga".contains(letter.to_ascii_lowercase())
}

/// Whether a word without digits may be a misread number: "Q" in "Q / 100".
fn may_be_digits(words: &[Word], index: usize) -> bool {
    let word = &words[index];
    let slash = |at: Option<usize>| {
        at.and_then(|at| words.get(at))
            .is_some_and(|w| w.text == "/")
    };
    let digit = |at: Option<usize>, last: bool| {
        let text = at.and_then(|at| words.get(at)).map(|w| w.text.as_str());
        let mut letters = text.unwrap_or("").chars();
        let letter = if last {
            letters.next_back()
        } else {
            letters.next()
        };
        letter.is_some_and(|c| c.is_ascii_digit())
    };
    // "25 @" is a misread "250" whose last digit came loose.
    if word.text.chars().all(|c| "@&\u{a9}\u{ae}".contains(c))
        && (digit(index.checked_sub(1), true) || digit(Some(index + 1), false))
    {
        return true;
    }
    word.text.chars().count() <= 3
        && word.text.chars().all(looks_like_digit)
        && (word.confidence < MIN_NUMBER_CONFIDENCE
            || slash(index.checked_sub(1))
            || slash(Some(index + 1)))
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
        let next: Vec<char> = line
            .words
            .get(index + 1)
            .map_or(Vec::new(), |next| next.text.chars().collect());
        let next_digits = next.iter().take_while(|c| c.is_ascii_digit()).count();
        let unclear = || NumberError::Unclear(word.text.clone());
        let unclear_pair = || {
            let next: String = next.iter().collect();
            NumberError::Unclear(format!("{} {next}", word.text))
        };
        // "- 15" may be a minus sign that came loose, except in "10 - 15".
        let next_symbol = next.iter().position(|c| is_currency(*c));
        let next_is_number = next[next_symbol.unwrap_or(0)..]
            .iter()
            .find(|c| !is_currency(**c))
            .is_some_and(|c| c.is_ascii_digit());
        let minus = |c: &char| is_minus(*c) || *c == '~';
        let loose = |c: &char| minus(c) || is_currency(*c);
        let after_number = index > 0
            && line.words[index - 1]
                .text
                .ends_with(|c: char| c.is_ascii_digit());
        if !after_number && next_is_number && letters.iter().all(loose) && letters.iter().any(minus)
        {
            return Err(unclear_pair());
        }
        if !letters.iter().any(|c| c.is_numeric()) {
            if may_be_digits(&line.words, index) {
                return Err(unclear());
            }
            continue;
        }
        // "Q/100": a short part made of look-alikes beside a real number.
        let mut parts = word.text.split(['/', ':', '-']);
        if word.confidence < MIN_NUMBER_CONFIDENCE
            || parts.any(|part| !part.is_empty() && part.chars().all(looks_like_digit))
        {
            return Err(unclear());
        }
        // "/0" and "© / 5" are what is left when the first number is misread.
        let slash_word = |at: usize| line.words[at].text == "/";
        if letters[0] == '/' && !after_number
            || index > 0
                && slash_word(index - 1)
                && !(index > 1
                    && line.words[index - 2]
                        .text
                        .ends_with(|c: char| c.is_ascii_digit()))
        {
            return Err(unclear());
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
                if at == letters.len() && next_digits > 0 {
                    return Err(unclear_pair());
                }
            }
            // "1 234" may be one number whose thousands are set apart.
            let digits = end - start;
            if at == letters.len() && digits <= 3 && next_digits == 3 {
                return Err(unclear_pair());
            }
            // The sign may stand before a currency symbol: "-$5".
            let symbol = letters[..start]
                .iter()
                .rev()
                .take_while(|c| is_currency(**c));
            let sign_end = start - symbol.count();
            let before = start.checked_sub(1).map(|i| letters[i]);
            let minus = sign_end > 0 && is_minus(letters[sign_end - 1]);
            let before_minus = letters[..sign_end].iter().rev().nth(1);
            // "10-20" is a range, but "Profit-$20" may have lost a space.
            let range = before_minus.is_some_and(|c| c.is_ascii_digit());
            let unclear_minus = minus && before_minus.is_some_and(|c| c.is_alphabetic());
            let negative = minus && !range;
            // "05" is usually "0.5" without its point, except in "12:05".
            let lost_point = digits > 1
                && letters[start] == '0'
                && letters[start + 1].is_ascii_digit()
                && before != Some(':');
            let after = letters.get(at);
            // A lone degree sign may be a small misread zero, but not in "25°C".
            let degrees = matches!(letters[at..], ['\u{b0}', 'C' | 'F', ..]);
            // The minus sign of "-US$5" does not touch the symbol.
            let far_minus = sign_end < start && {
                let name = letters[..sign_end].iter().rev();
                let name = name.take_while(|c| c.is_alphabetic()).count();
                name > 0 && sign_end > name && is_minus(letters[sign_end - name - 1])
            };
            // "15-" and "($5)" are other ways to write a negative number.
            let other_negative = at + 1 == letters.len() && after.is_some_and(|c| is_minus(*c))
                || sign_end < start && after == Some(&')');
            if other_negative
                || unclear_minus
                || lost_point
                || before.is_some_and(|c| !may_precede_digits(c) || looks_like_digit(c))
                || sign_end < start && sign_end > 0 && letters[sign_end - 1] == '~'
                || after.is_some_and(|c| !may_follow_digits(*c)) && !degrees
                || far_minus
            {
                return Err(unclear());
            }
            let value = parse_digits(&letters[start..end], mark).ok_or_else(unclear)?;
            numbers.push(Number {
                value: if negative { -value } else { value },
                rect: word.part(sign_end - usize::from(negative)..end),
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
    shrink: u32,
    scale: u32,
    source: Rect,
}
impl Enlarged {
    /// Averages squares of `shrink` pixels, then enlarges by the first of
    /// `scales` that fits.
    fn new(
        frame: &Raster,
        shrink: u32,
        scales: &[u32],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let width = frame.rect.width.div_ceil(shrink);
        let height = frame.rect.height.div_ceil(shrink);
        let scale = scales
            .iter()
            .copied()
            .find(|scale| padded_pixels(width, height, *scale) <= MAX_ENLARGED_PIXELS)
            .ok_or("the area is too large to read text from; select a smaller area")?;
        let grey: Vec<u8> = frame
            .rgba
            .chunks_exact(4)
            .map(|p| match p[3] {
                255 => ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8,
                _ => 0, // Gaps between displays hold no pixels.
            })
            .collect();
        let grey = dark_on_white(&grey, frame.rect.width as usize, cancelled)
            .ok_or("text reading cancelled")?;
        let grey = shrunk(grey, frame.rect.width as usize, shrink as usize);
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
        slashed_zero::open_zeros(&mut out, out_width as usize, cancelled);
        if cancelled() {
            return Err("text reading cancelled".into());
        }
        Ok(Self {
            width: out_width,
            height: out_height,
            grey: out,
            shrink,
            scale,
            source: frame.rect.clone(),
        })
    }

    /// Maps a box in this image back to desktop pixels inside the source.
    fn desktop_rect(&self, (left, top, right, bottom): (i32, i32, i32, i32)) -> Rect {
        let span = |low: i32, high: i32, size: u32| {
            let source =
                |v: i32| (v - PADDING as i32) as f64 * self.shrink as f64 / self.scale as f64;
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

/// Averages squares of `by` pixels. Squares at the edge may hold fewer.
fn shrunk(grey: Vec<u8>, width: usize, by: usize) -> Vec<u8> {
    if by == 1 {
        return grey;
    }
    let mut out = Vec::new();
    for rows in grey.chunks(width * by) {
        for left in (0..width).step_by(by) {
            let square = rows
                .chunks_exact(width)
                .flat_map(|row| &row[left..width.min(left + by)]);
            let (sum, count) = square.fold((0, 0), |(sum, n), level| (sum + *level as u32, n + 1));
            out.push((sum / count) as u8);
        }
    }
    out
}

/// Rewrites a greyscale screen area as dark text on white. Screens mix light
/// text on dark panels with dark text on light ones, and their frames look
/// like letters, both of which make the engine miss whole labels.
///
/// Panels of even colour are background and turn white. Every other pixel
/// becomes as dark as it differs from the background beside it.
/// None when cancelled.
fn dark_on_white(grey: &[u8], width: usize, cancelled: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    const EVEN: u8 = 3;
    const MIN_INK: u8 = 16;
    let height = grey.len() / width;
    let mut even = Groups::new(grey.len());
    for at in 0..grey.len() {
        if at % width == 0 && cancelled() {
            return None;
        }
        if at % width > 0 && grey[at].abs_diff(grey[at - 1]) <= EVEN {
            even.join(at, at - 1);
        }
        if at >= width && grey[at].abs_diff(grey[at - width]) <= EVEN {
            even.join(at, at - width);
        }
    }
    let backgrounds = background_groups(&mut even, width, height);
    let page = background(grey, width);
    let mut ink = vec![0u8; grey.len()];
    for y in 0..height {
        if cancelled() {
            return None;
        }
        let row = y * width..(y + 1) * width;
        let is_background: Vec<bool> = row
            .clone()
            .map(|at| backgrounds.contains(&even.root(at)))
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
    Some(ink.iter().map(|level| 255 - level).collect())
}

/// Finds the even areas that are panels or the page, not strokes of large text.
fn background_groups(even: &mut Groups, width: usize, height: usize) -> HashSet<usize> {
    const ALWAYS: usize = 20_000;
    const MIN_PANEL: usize = 800;
    const MIN_SOLID: usize = 30;
    #[derive(Default)]
    struct Sides {
        left: usize,
        right: usize,
        top: usize,
        bottom: usize,
    }
    let pixels = width * height;
    let mut areas = vec![0usize; pixels];
    (0..pixels).for_each(|at| areas[even.root(at)] += 1);
    let min_panel = MIN_PANEL.min(pixels / 4);
    let mut boxes: HashMap<usize, Sides> = HashMap::new();
    for at in 0..pixels {
        let (group, x, y) = (even.root(at), at % width, at / width);
        if areas[group] >= min_panel {
            let sides = boxes.entry(group).or_insert(Sides {
                left: x,
                right: x,
                top: y,
                bottom: y,
            });
            sides.left = sides.left.min(x);
            sides.right = sides.right.max(x);
            sides.bottom = y;
        }
    }
    // How much of each side of its box, and of the image border, a group fills.
    let mut filled: HashMap<usize, (Sides, usize)> = HashMap::new();
    for at in 0..pixels {
        let (group, x, y) = (even.root(at), at % width, at / width);
        if let Some(sides) = boxes.get(&group) {
            let (count, border) = filled.entry(group).or_default();
            count.left += usize::from(x == sides.left);
            count.right += usize::from(x == sides.right);
            count.top += usize::from(y == sides.top);
            count.bottom += usize::from(y == sides.bottom);
            *border += usize::from(x == 0 || y == 0 || x == width - 1 || y == height - 1);
        }
    }
    let is_background = |(group, sides): &(usize, Sides)| {
        let (w, h) = (sides.right - sides.left + 1, sides.bottom - sides.top + 1);
        let (count, border) = &filled[group];
        let mostly = |part: usize, whole: usize| part * 10 >= whole * 7;
        // A stroke such as "I" is a narrow solid block. A panel has text in it.
        let panel = mostly(count.left, h)
            && mostly(count.right, h)
            && mostly(count.top, w)
            && mostly(count.bottom, w)
            && (areas[*group] < w * h || w.min(h) >= MIN_SOLID);
        areas[*group] >= ALWAYS || panel || border * 100 >= 2 * (width + height) * 15
    };
    let groups = boxes.into_iter().filter(is_background);
    groups.map(|(group, _)| group).collect()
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
    let mut found: HashMap<usize, Shape> = HashMap::new();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
            (50, 20, 70, 15)
        );
        assert!(text.find("isfull", true).is_some());
        assert_eq!(text.find("inventory", true).unwrap().y, 0);
        assert!(text.find("full inventory", false).is_none());
        assert!(text.find(" ", false).is_none());
        assert!(read(&[]).find("full", false).is_none());
    }

    #[test]
    fn a_part_of_a_word_has_its_own_place() {
        let text = read(&["x Accept/Decline", "-73/100"]);
        let place = |rect: Rect| (rect.x, rect.width);
        assert_eq!(place(text.find("accept", true).unwrap()), (-30, 60));
        assert_eq!(place(text.find("decline", true).unwrap()), (40, 70));
        assert_eq!(place(text.find("x accept", true).unwrap()), (-50, 80));
        let number = |at| {
            let position = Position::Nth(std::num::NonZeroUsize::new(at).unwrap());
            text.number(position, DecimalMark::Point).unwrap()
        };
        assert_eq!((number(1).value, place(number(1).rect)), (-73.0, (-50, 30)));
        assert_eq!((number(2).value, place(number(2).rect)), (100.0, (-10, 30)));
        // Letters narrower than a pixel still have a place inside the word.
        let mut narrow = text.lines[0].words[1].clone();
        narrow.rect.width = 1;
        assert_eq!(narrow.part(13..14), narrow.rect);
    }
    #[test]
    fn whole_words_are_not_found_inside_longer_words() {
        let text = read(&["Look, fullness", "OK"]);
        assert_eq!(text.find("ok", false).unwrap().y, 0);
        assert_eq!(text.find("ok", true).unwrap().y, 20);
        assert!(text.find("full", true).is_none());
        assert!(text.find("look", true).is_some());
        let text = read(&["Don\u{2019}t stop \u{2014} yet"]);
        assert!(text.find("don't stop - yet", true).is_some());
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
            ("-$5.00", -5.0),
            ("US$5", 5.0),
            ("25\u{b0}C", 25.0),
            ("2\u{d7}", 2.0),
            ("\u{201c}5\u{201d}", 5.0),
            ("Profit -$1,299.50", -1299.5),
            ("\u{20ac}20", 20.0),
            ("(3)", 3.0),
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
            "25@ ms",
            "25 @ ms",
            "25@",
            "~$5.00",
            "~ 5",
            "25\u{b0}",
            "-US$5",
            "- US$5",
            "R-US$5",
            "Gold - 15",
            "Balance -$ 5",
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
        let image = Enlarged::new(&frame, 1, &SCALES, &|| false).unwrap();
        assert_eq!((image.scale, image.width, image.height), (3, 108, 78));
        assert!(image.grey.iter().all(|level| *level == 255));
        // The word covers source pixels 5..15 across and 2..8 down.
        let rect = image.desktop_rect((39, 30, 69, 48));
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (-95, 42, 10, 6));
        let half = Enlarged::new(&frame, 2, &SCALES, &|| false).unwrap();
        assert_eq!((half.scale, half.width, half.height), (3, 78, 63));
        let whole = half.desktop_rect((0, 0, 9000, 9000));
        assert_eq!(whole, frame.rect);
        let rect = image.desktop_rect((-500, 0, 9000, 1));
        assert!(frame.rect.contains(&rect));

        frame.rgba[(3 * 20 + 4) * 4..][..3].fill(240);
        let image = Enlarged::new(&frame, 1, &SCALES, &|| false).unwrap();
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
        let clean = dark_on_white(&grey, 100, &|| false).unwrap();
        let ink: Vec<usize> = (0..clean.len()).filter(|at| clean[*at] < 200).collect();
        let marks: Vec<usize> = (550..556).chain(3050..3056).collect();
        assert!(ink == marks, "{} dark pixels", ink.len());
    }

    #[test]
    fn the_slash_in_a_small_zero_is_erased_but_an_eight_keeps_its_bar() {
        // Consolas at 12 pixels, as Windows draws it.
        let zero = [
            [0xFF, 0xDD, 0x11, 0x00, 0x06, 0xC8, 0xFF],
            [0xF6, 0x1E, 0xA6, 0xFF, 0xDD, 0x1C, 0xE9],
            [0xC2, 0x32, 0xF4, 0xFF, 0x9C, 0x00, 0xA6],
            [0x9C, 0x50, 0xFF, 0x72, 0x32, 0x66, 0xA6],
            [0x9C, 0x7A, 0x4D, 0x7E, 0xFF, 0x72, 0xA6],
            [0xC2, 0x00, 0xA6, 0xFF, 0xFA, 0x4D, 0xA6],
            [0xF6, 0x25, 0xC8, 0xFF, 0xC2, 0x32, 0xF4],
            [0xFF, 0xDD, 0x11, 0x00, 0x0B, 0xE9, 0xFF],
        ];
        let eight = [
            [0xFF, 0xC2, 0x00, 0x00, 0x00, 0x7E, 0xFF],
            [0xF6, 0x2A, 0xE9, 0xFF, 0xF6, 0x2A, 0xE9],
            [0xFA, 0x4D, 0x7E, 0xFF, 0xC2, 0x32, 0xF4],
            [0xFF, 0xFF, 0x72, 0x00, 0x50, 0xFF, 0xFF],
            [0xFA, 0x4D, 0x50, 0xFF, 0x72, 0x32, 0xF4],
            [0xDD, 0x1C, 0xE9, 0xFF, 0xFA, 0x4D, 0xA6],
            [0xDD, 0x17, 0xC8, 0xFF, 0xF6, 0x25, 0xC8],
            [0xFF, 0x9C, 0x00, 0x00, 0x00, 0xA6, 0xFF],
        ];
        // The darkest pixel around the middle of a letter, `down` rows from its top.
        let middle = |letter: [[u8; 7]; 8], down: f32, scale: u32| {
            let mut frame = plain(47, 48, 0xFF);
            for (y, row) in letter.iter().enumerate() {
                for (x, level) in row.iter().enumerate() {
                    let at = ((y + 20) * 47 + x + 20) * 4;
                    frame.rgba[at..at + 3].fill(*level);
                }
            }
            let image = Enlarged::new(&frame, 1, &[scale], &|| false).unwrap();
            let place = |at: f32| (PADDING as f32 + (20.0 + at) * scale as f32) as usize;
            let (x, y) = (place(3.5), place(down));
            let near = (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)));
            near.map(|(x, y)| image.grey[y * image.width as usize + x])
                .min()
                .unwrap()
        };
        for scale in NUMBER_SCALES {
            assert_eq!(middle(zero, 4.0, scale), 0xFF, "scale {scale}");
            assert!(middle(eight, 3.5, scale) < 0x40, "scale {scale}");
        }
    }

    #[test]
    fn large_areas_use_a_smaller_scale_or_are_refused() {
        let scale = |width, height| {
            Enlarged::new(&plain(width, height, 0), 1, &SCALES, &|| false).map(|image| image.scale)
        };
        assert_eq!(scale(1000, 100), Ok(3));
        assert_eq!(scale(2736, 1824), Ok(2));
        assert_eq!(scale(4000, 4000), Ok(1));
        let cancelled = Enlarged::new(&plain(20, 10, 0), 1, &SCALES, &|| true);
        assert!(cancelled.err().unwrap().contains("cancelled"));
    }

    #[test]
    fn preparing_a_whole_screen_can_be_stopped_at_any_moment() {
        let mut frame = plain(1920, 1080, 230);
        for (at, pixel) in frame.rgba.chunks_exact_mut(4).enumerate() {
            if at * 7919 % 11 < 3 {
                pixel[..3].fill(20);
            }
        }
        for wait in [0, 40, 150, 400, 900] {
            let stop = Instant::now() + Duration::from_millis(wait);
            let result = recognize(&frame, &|| Instant::now() >= stop);
            let late = stop.elapsed();
            assert!(late < Duration::from_secs(1), "{late:?} after {wait}");
            assert!(result.is_err());
        }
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
            width: 90 + text.chars().count() as u32 * height as u32,
            height: 40 + 2 * height as u32,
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
                let checked =
                    recognize_number(&frame, Position::Only, DecimalMark::Point, &|| false);
                assert_eq!(checked.unwrap().unwrap().value, 1234.0);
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
    #[ignore = "accuracy measurement over 1680 pictures"]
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
            ("-$5.00", Some(-5.0)),
            ("Ammo 11", Some(11.0)),
            ("250 ms", Some(250.0)),
            ("66", Some(66.0)),
        ];
        let bare = |text: &str| text.split_whitespace().collect::<String>();
        let (mut total, mut right, mut numbers, mut refused) = (0, 0, 0, 0);
        let (mut misread, mut wrong_numbers) = (Vec::new(), Vec::new());
        let start = std::time::Instant::now();
        for font in ["Segoe UI", "Consolas", "Arial", "Tahoma"] {
            for height in [12, 14, 16, 20, 28, 48, 72] {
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
                        let mark = DecimalMark::Point;
                        match recognize_number(&frame, Position::Only, mark, &|| false).unwrap() {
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
        // At most 1 in 200 accepted numbers may be wrong.
        assert!(wrong_numbers.len() * 200 <= numbers - refused);
        assert!(right * 100 >= total * 93);
    }
}
