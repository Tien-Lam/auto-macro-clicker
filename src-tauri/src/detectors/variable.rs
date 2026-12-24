//! Compares a variable of the running macro. It looks at nothing on the screen.
use super::Detection;
use crate::variables::{validate_name, VariableValue, Variables};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Comparison {
    Equal,
    NotEqual,
    Above,
    AtLeast,
    Below,
    AtMost,
    Contains,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct VariableDetector {
    pub name: String,
    pub comparison: Comparison,
    pub value: VariableValue,
}

impl VariableDetector {
    pub fn validate(&self) -> Result<(), String> {
        validate_name(&self.name)?;
        self.value.validate()?;
        match (self.comparison, &self.value) {
            (Comparison::Equal | Comparison::NotEqual, _) => Ok(()),
            (Comparison::Contains, VariableValue::Text(text)) if !text.is_empty() => Ok(()),
            (Comparison::Contains, _) => Err("enter the text that the variable contains".into()),
            (_, VariableValue::Number(_)) => Ok(()),
            _ => Err("only a number can be above or below another".into()),
        }
    }

    /// A missing value or one of the other type cannot be compared. Treating
    /// it as a mismatch could send input that nobody intended.
    pub fn detect(&self, variables: &Variables) -> Detection {
        let unreadable = |reason: String| Detection::Unreadable { reason };
        let name = &self.name;
        let matched = match (variables.get(name), &self.value) {
            (None, _) => return unreadable(format!("the variable '{name}' has no value yet")),
            (Some(VariableValue::Number(current)), VariableValue::Number(value)) => {
                match self.comparison {
                    Comparison::Equal => current == value,
                    Comparison::NotEqual => current != value,
                    Comparison::Above => current > value,
                    Comparison::AtLeast => current >= value,
                    Comparison::Below => current < value,
                    Comparison::AtMost => current <= value,
                    Comparison::Contains => return unreadable(format!("'{name}' is a number")),
                }
            }
            (Some(VariableValue::Text(current)), VariableValue::Text(value)) => {
                match self.comparison {
                    Comparison::Equal => current == value,
                    Comparison::NotEqual => current != value,
                    Comparison::Contains => current.contains(value.as_str()),
                    _ => return unreadable(format!("'{name}' is text")),
                }
            }
            (Some(VariableValue::Text(_)), VariableValue::Number(_)) => {
                return unreadable(format!(
                    "the variable '{name}' holds text and is compared with a number"
                ))
            }
            (Some(VariableValue::Number(_)), VariableValue::Text(_)) => {
                return unreadable(format!(
                    "the variable '{name}' holds a number and is compared with text"
                ))
            }
        };
        if matched {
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

    fn detector(comparison: &str, value: &str) -> VariableDetector {
        serde_json::from_str(&format!(
            r#"{{"name":"n","comparison":"{comparison}","value":{value}}}"#
        ))
        .unwrap()
    }
    fn holding(value: &str) -> Variables {
        let mut variables = Variables::default();
        let change = format!(r#"{{"kind":"set","value":{value}}}"#);
        variables
            .change("n", &serde_json::from_str(&change).unwrap())
            .unwrap();
        variables
    }

    #[test]
    fn compares_numbers_and_text() {
        for (current, comparison, value, expected) in [
            ("3", "equal", "3", true),
            ("3", "notEqual", "3", false),
            ("3", "above", "3", false),
            ("3", "atLeast", "3", true),
            ("3", "below", "3.5", true),
            ("3", "atMost", "2", false),
            (r#""Ready now""#, "contains", r#""Ready""#, true),
            (r#""Ready now""#, "contains", r#""ready""#, false),
            (r#""a""#, "equal", r#""a""#, true),
            (r#""a""#, "notEqual", r#""a""#, false),
        ] {
            let detector = detector(comparison, value);
            detector.validate().unwrap();
            let matched = matches!(
                detector.detect(&holding(current)),
                Detection::Matched { .. }
            );
            assert_eq!(matched, expected, "{current} {comparison} {value}");
        }
    }

    #[test]
    fn a_missing_value_or_another_type_is_never_a_mismatch() {
        let unreadable = |detector: VariableDetector, variables: &Variables| {
            matches!(detector.detect(variables), Detection::Unreadable { .. })
        };
        assert!(unreadable(detector("below", "3"), &Variables::default()));
        assert!(unreadable(detector("equal", "3"), &holding(r#""3""#)));
        assert!(unreadable(detector("notEqual", r#""3""#), &holding("3")));
    }

    #[test]
    fn refuses_comparisons_that_make_no_sense() {
        for (comparison, value) in [
            ("contains", "3"),
            ("contains", r#""""#),
            ("above", r#""3""#),
            ("atMost", r#""3""#),
        ] {
            assert!(detector(comparison, value).validate().is_err());
        }
    }
}
