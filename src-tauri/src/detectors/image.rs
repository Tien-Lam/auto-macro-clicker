//! Looks for a captured picture at its original size.
use super::Detection;
use crate::{
    visual::{Raster, Rect, Reference, Scope},
    visual_match::match_reference,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ImageDetector {
    pub scope: Scope,
    pub reference: Reference,
    pub threshold_percent: u8,
}
impl ImageDetector {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.threshold_percent) {
            return Err("similarity must be between 1 and 100 percent".into());
        }
        self.reference.decode()?;
        self.scope.validate()?;
        if let Scope::Location { rect } = &self.scope {
            if rect.width != self.reference.width || rect.height != self.reference.height {
                return Err("location size must equal reference size".into());
            }
        }
        Ok(())
    }
    pub fn detect(
        &self,
        frame: &Raster,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Detection, String> {
        let reference = self.reference.decode()?;
        let result = match_reference(frame, &reference, self.threshold_percent, cancelled)?;
        if !result.matched {
            return Ok(Detection::NotMatched { reading: None });
        }
        Ok(Detection::Matched {
            place: result.x.zip(result.y).map(|(x, y)| Rect {
                x,
                y,
                width: self.reference.width,
                height: self.reference.height,
            }),
            similarity_percent: result.similarity_percent,
            reading: None,
        })
    }
}
