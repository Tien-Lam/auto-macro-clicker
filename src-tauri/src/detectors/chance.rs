//! Matches at random. It looks at nothing on the screen.
use super::Detection;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ChanceDetector {
    pub percent: u8,
}
impl ChanceDetector {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.percent) {
            return Err("chance must be between 1 and 100 percent".into());
        }
        Ok(())
    }
    pub fn detect(&self) -> Detection {
        // The low 32 bits of a version 4 UUID are all random.
        self.decide(uuid::Uuid::new_v4().as_u128() as u32)
    }
    fn decide(&self, random: u32) -> Detection {
        if random % 100 < u32::from(self.percent) {
            Detection::Matched {
                place: None,
                similarity_percent: None,
                reading: None,
            }
        } else {
            Detection::NotMatched { reading: None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn matches(percent: u8, random: u32) -> bool {
        matches!(
            ChanceDetector { percent }.decide(random),
            Detection::Matched { .. }
        )
    }
    #[test]
    fn matches_exactly_the_configured_share_of_outcomes() {
        for percent in [1, 30, 99, 100] {
            let count = (0..100).filter(|random| matches(percent, *random)).count();
            assert_eq!(count, usize::from(percent));
        }
        assert!(ChanceDetector { percent: 0 }.validate().is_err());
        assert!(ChanceDetector { percent: 101 }.validate().is_err());
    }
    #[test]
    fn draws_again_on_every_check() {
        let detector = ChanceDetector { percent: 50 };
        let first = detector.detect();
        // All 200 agreeing by luck has a probability of 2^-200.
        assert!((0..200).any(|_| detector.detect() != first));
    }
}
