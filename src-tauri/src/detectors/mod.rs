//! What a condition checks. Each kind lives in its own file and owns its stored
//! fields, their validation and the check itself. Storage, branching, capture
//! and cancellation are shared and stay outside this folder.
pub(crate) mod chance;
pub(crate) mod image;

use crate::visual::{Raster, Rect, Scope};
use chance::ChanceDetector;
use image::ImageDetector;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Detector {
    Image(ImageDetector),
    Chance(ChanceDetector),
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
        /// The text or number that was read, for kinds that read one.
        reading: Option<String>,
    },
    NotMatched {
        reading: Option<String>,
    },
    /// The check ran but could not tell. This stops the macro: it is never
    /// treated as a mismatch.
    #[allow(dead_code)] // For kinds that read a value; image and chance always decide.
    Unreadable {
        reason: String,
    },
}

impl Detector {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Image(detector) => detector.validate(),
            Self::Chance(detector) => detector.validate(),
        }
    }
    /// Whether every match has a place, so that a mouse action can use it.
    pub fn reports_place(&self) -> bool {
        match self {
            Self::Image(_) => true,
            Self::Chance(_) => false,
        }
    }
    /// The screen area to capture first. None skips the capture.
    pub fn scope(&self) -> Option<&Scope> {
        match self {
            Self::Image(detector) => Some(&detector.scope),
            Self::Chance(_) => None,
        }
    }
    /// `frame` holds the pixels of `scope()`, and is None only when that is None.
    pub fn detect(
        &self,
        frame: Option<&Raster>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let frame = || frame.ok_or("screen capture returned no pixels");
        match self {
            Self::Image(detector) => detector.detect(frame()?, cancelled),
            Self::Chance(detector) => Ok(detector.detect()),
        }
    }
}
