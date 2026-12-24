//! What a condition checks. Each kind lives in its own file and owns its stored
//! fields, their validation and the check itself. Storage, branching, capture
//! and cancellation are shared and stay outside this folder.
pub(crate) mod bar;
pub(crate) mod chance;
pub(crate) mod color;
pub(crate) mod image;
pub(crate) mod number;
pub(crate) mod pixel;
pub(crate) mod text;
pub(crate) mod variable;

use crate::{
    variables::{ReadingKind, Variables},
    visual::{Raster, Rect, Scope},
};
use bar::BarDetector;
use chance::ChanceDetector;
use image::ImageDetector;
use number::NumberDetector;
use pixel::PixelDetector;
use serde::{Deserialize, Serialize};
use text::TextDetector;
use variable::VariableDetector;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Detector {
    Image(ImageDetector),
    Chance(ChanceDetector),
    Pixel(PixelDetector),
    Bar(BarDetector),
    Text(TextDetector),
    Number(NumberDetector),
    Variable(VariableDetector),
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(
    tag = "result",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Detection {
    Matched {
        /// Where the match is, in desktop pixels. None for a kind without a place.
        place: Option<Rect>,
        similarity_percent: Option<f64>,
        /// What was read, such as a number or a color, for kinds that read one.
        reading: Option<String>,
    },
    NotMatched {
        reading: Option<String>,
    },
    /// The check ran but could not tell. This stops the macro: it is never
    /// treated as a mismatch.
    Unreadable {
        reason: String,
    },
}

impl Detection {
    pub fn into_reading(self) -> Option<String> {
        match self {
            Self::Matched { reading, .. } | Self::NotMatched { reading } => reading,
            Self::Unreadable { .. } => None,
        }
    }
}

impl Detector {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Image(detector) => detector.validate(),
            Self::Chance(detector) => detector.validate(),
            Self::Pixel(detector) => detector.validate(),
            Self::Bar(detector) => detector.validate(),
            Self::Text(detector) => detector.validate(),
            Self::Number(detector) => detector.validate(),
            Self::Variable(detector) => detector.validate(),
        }
    }
    /// Whether the check needs something that only Windows builds contain.
    pub fn windows_only(&self) -> bool {
        match self {
            Self::Image(_)
            | Self::Chance(_)
            | Self::Pixel(_)
            | Self::Bar(_)
            | Self::Variable(_) => false,
            Self::Text(_) | Self::Number(_) => true,
        }
    }
    /// Whether every match has a place, so that a mouse action can use it.
    pub fn reports_place(&self) -> bool {
        match self {
            Self::Image(_) | Self::Pixel(_) | Self::Bar(_) | Self::Text(_) | Self::Number(_) => {
                true
            }
            Self::Chance(_) | Self::Variable(_) => false,
        }
    }
    /// What the check reads, for kinds whose reading a variable can keep.
    pub fn reading_kind(&self) -> Option<ReadingKind> {
        match self {
            Self::Pixel(_) | Self::Text(_) => Some(ReadingKind::Text),
            Self::Bar(_) | Self::Number(_) => Some(ReadingKind::Number),
            Self::Image(_) | Self::Chance(_) | Self::Variable(_) => None,
        }
    }
    /// Whether something that is there can count as not found for a moment, as
    /// words do while they fade or something moves behind them.
    pub fn can_overlook(&self) -> bool {
        matches!(self, Self::Text(_))
    }
    /// The screen area to capture first. None skips the capture.
    pub fn scope(&self) -> Option<&Scope> {
        match self {
            Self::Image(detector) => Some(&detector.scope),
            Self::Chance(_) | Self::Variable(_) => None,
            Self::Pixel(detector) => Some(&detector.scope),
            Self::Bar(detector) => Some(&detector.scope),
            Self::Text(detector) => Some(&detector.scope),
            Self::Number(detector) => Some(&detector.scope),
        }
    }
    /// `frame` holds the pixels of `scope()`, and is None only when that is None.
    pub fn detect(
        &self,
        frame: Option<&Raster>,
        variables: &Variables,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let frame = || frame.ok_or("screen capture returned no pixels");
        match self {
            Self::Image(detector) => detector.detect(frame()?, cancelled),
            Self::Chance(detector) => Ok(detector.detect()),
            Self::Pixel(detector) => detector.detect(frame()?, cancelled),
            Self::Bar(detector) => detector.detect(frame()?, cancelled),
            Self::Text(detector) => detector.detect(frame()?, cancelled),
            Self::Number(detector) => detector.detect(frame()?, cancelled),
            Self::Variable(detector) => Ok(detector.detect(variables)),
        }
    }
}
