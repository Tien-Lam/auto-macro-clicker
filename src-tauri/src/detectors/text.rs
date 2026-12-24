//! Looks for words that are visible on the screen.
use super::Detection;
use crate::{
    text_recognition::{recognize, RecognizedText},
    visual::{Raster, Scope},
};
use serde::{Deserialize, Serialize};

const MAX_TEXT_LENGTH: usize = 200;
/// What the English reader can produce beyond ASCII. Other letters would never
/// be found, so every check would be a mismatch.
const READABLE: &str = "£€¥¢§©®™°éÉ«»‘’“”–—";
const MAX_READING_LENGTH: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TextDetector {
    /// Never a location, because words have no size of their own to place there.
    pub scope: Scope,
    /// Capital letters and spaces make no difference.
    pub text: String,
    /// Refuses "full" inside "fullness".
    pub whole_words: bool,
}

impl TextDetector {
    pub fn validate(&self) -> Result<(), String> {
        self.scope.validate()?;
        if matches!(self.scope, Scope::Location { .. }) {
            return Err("words need an area, a window or the screen".into());
        }
        if self.text.trim().is_empty()
            || self.text.chars().count() > MAX_TEXT_LENGTH
            || self
                .text
                .chars()
                .any(|c| !matches!(c, ' '..='~') && !READABLE.contains(c))
        {
            return Err(format!(
                "words to look for must be one line of 1 to {MAX_TEXT_LENGTH} English letters, digits and common symbols"
            ));
        }
        Ok(())
    }
    pub fn detect(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        Ok(self.decide(&recognize(frame, cancelled)?))
    }
    fn decide(&self, seen: &RecognizedText) -> Detection {
        let reading = Some(shorten(&seen.text())).filter(|text| !text.is_empty());
        match seen.find(&self.text, self.whole_words) {
            Some(place) => Detection::Matched {
                place: Some(place),
                similarity_percent: None,
                reading,
            },
            None => Detection::NotMatched { reading },
        }
    }
}

/// A whole screen can hold thousands of words. The start is enough to see
/// whether the right area was read.
fn shorten(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MAX_READING_LENGTH {
        return text;
    }
    let start: String = text.chars().take(MAX_READING_LENGTH - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        text_recognition::{Line, Word},
        visual::Rect,
    };

    fn detector(text: &str, whole_words: bool) -> TextDetector {
        TextDetector {
            scope: Scope::Screen {},
            text: text.into(),
            whole_words,
        }
    }
    /// One line of words, each 10 pixels wide and 5 apart.
    fn seen(words: &[&str]) -> RecognizedText {
        let words = words.iter().enumerate().map(|(index, text)| Word {
            text: (*text).into(),
            rect: Rect {
                x: -20 + 15 * index as i32,
                y: 7,
                width: 10,
                height: 9,
            },
            confidence: 90.0,
        });
        RecognizedText {
            lines: vec![Line {
                words: words.collect(),
            }],
        }
    }
    #[test]
    fn a_match_reports_where_the_words_are() {
        let detection = detector("bag FULL", true).decide(&seen(&["Your", "Bag", "full!"]));
        let place = Rect {
            x: -5,
            y: 7,
            width: 23,
            height: 9,
        };
        assert_eq!(
            detection,
            Detection::Matched {
                place: Some(place),
                similarity_percent: None,
                reading: Some("Your Bag full!".into()),
            }
        );
        for (words, reading) in [
            (&["fullness"][..], Some("fullness".to_string())),
            (&[], None),
        ] {
            let detection = detector("full", true).decide(&seen(words));
            assert_eq!(detection, Detection::NotMatched { reading });
        }
    }
    #[test]
    fn a_stopped_check_is_an_error() {
        let frame = Raster {
            rect: Rect {
                x: 0,
                y: 0,
                width: 20,
                height: 10,
            },
            rgba: vec![255; 800],
        };
        assert!(detector("a", false).detect(&frame, &|| true).is_err());
    }
    #[test]
    fn long_readings_are_cut_between_characters() {
        let text = shorten(&"é ".repeat(500));
        assert!(text.ends_with("é…") && text.chars().count() <= MAX_READING_LENGTH);
    }
    #[test]
    fn refuses_empty_long_or_multiline_words_and_a_fixed_location() {
        assert!(detector("a", false).validate().is_ok());
        assert!(detector("Café – £5", false).validate().is_ok());
        for text in ["", "  ", "a\nb", "Привет", "\u{feff}", &"a".repeat(201)] {
            assert!(detector(text, false).validate().is_err(), "{text:?}");
        }
        let mut located = detector("a", false);
        located.scope = Scope::Location {
            rect: seen(&["a"]).lines[0].words[0].rect.clone(),
        };
        assert!(located.validate().is_err());
    }
}
