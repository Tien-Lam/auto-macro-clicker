//! Numbers and text that a running macro remembers. Values are only stored,
//! compared and counted. Nothing runs them or opens them as a path.
use serde::{Deserialize, Serialize, Serializer};
use std::{collections::BTreeMap, fmt};

const MAX_NAME_CHARACTERS: usize = 40;
const MAX_TEXT_CHARACTERS: usize = 10_000;
const MAX_NUMBER: f64 = 1_000_000_000.0;
/// Numbers keep six decimals, so that ten steps of 0.1 make exactly 1.
const DECIMALS: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Deserialize)]
#[serde(transparent)]
pub struct Number(f64);

impl Number {
    /// Rounds to the kept decimals. None when the number is too large.
    fn new(value: f64) -> Option<Self> {
        let rounded = (value * DECIMALS).round() / DECIMALS;
        (rounded.abs() <= MAX_NUMBER).then_some(Self(rounded))
    }

    fn validate(self) -> Result<(), String> {
        if Self::new(self.0) != Some(self) {
            return Err(
                "a number must be between -1,000,000,000 and 1,000,000,000 with at most 6 decimals"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Whole numbers are written without a decimal point, as the editor does.
impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VariableValue {
    Number(Number),
    Text(String),
}

impl VariableValue {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Number(number) => number.validate(),
            Self::Text(text) if text.chars().count() > MAX_TEXT_CHARACTERS => Err(format!(
                "text in a variable can have at most {MAX_TEXT_CHARACTERS} characters"
            )),
            Self::Text(text)
                if text
                    .chars()
                    .any(|item| item.is_control() && item != '\n' && item != '\t') =>
            {
                Err("text in a variable contains an unsupported control character".into())
            }
            Self::Text(_) => Ok(()),
        }
    }
}

impl fmt::Display for VariableValue {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Number(number) => write!(formatter, "{}", number.0),
            Self::Text(text) => formatter.write_str(text),
        }
    }
}

/// What a step does to its variable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum VariableChange {
    Set { value: VariableValue },
    Add { amount: Number },
}

impl VariableChange {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Set { value } => value.validate(),
            Self::Add { amount } => amount.validate(),
        }
    }
}

pub(crate) fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > MAX_NAME_CHARACTERS
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "a variable needs a name of 1 to {MAX_NAME_CHARACTERS} characters without spaces around it"
        ));
    }
    Ok(())
}

/// What a kind of condition reads from the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadingKind {
    Number,
    Text,
}

/// The values of one run of a macro. They start empty each time the macro
/// starts and carry over between its repeats.
#[derive(Debug, Default)]
pub(crate) struct Variables(BTreeMap<String, VariableValue>);

impl Variables {
    pub fn get(&self, name: &str) -> Option<&VariableValue> {
        self.0.get(name)
    }

    /// Adding to a variable without a value counts from zero.
    pub fn change(&mut self, name: &str, change: &VariableChange) -> Result<(), String> {
        let value = match change {
            VariableChange::Set { value } => value.clone(),
            VariableChange::Add { amount } => {
                let current = match self.get(name) {
                    None => 0.0,
                    Some(VariableValue::Number(number)) => number.0,
                    Some(VariableValue::Text(_)) => {
                        return Err(format!(
                            "the variable '{name}' holds text, so a number cannot be added to it"
                        ))
                    }
                };
                let sum = Number::new(current + amount.0)
                    .ok_or_else(|| format!("the variable '{name}' became too large"))?;
                VariableValue::Number(sum)
            }
        };
        self.0.insert(name.into(), value);
        Ok(())
    }

    /// Keeps what a check read. When it read nothing, the variable loses its
    /// value, so that a later step cannot act on an old one.
    pub fn store_reading(
        &mut self,
        name: &str,
        kind: ReadingKind,
        reading: Option<&str>,
    ) -> Result<(), String> {
        let Some(reading) = reading else {
            self.0.remove(name);
            return Ok(());
        };
        let value = match kind {
            ReadingKind::Number => reading
                .trim()
                .trim_end_matches('%')
                .parse()
                .ok()
                .and_then(Number::new)
                .map(VariableValue::Number)
                .ok_or_else(|| {
                    format!("'{reading}' cannot be kept as a number in the variable '{name}'")
                })?,
            ReadingKind::Text => VariableValue::Text(reading.into()),
        };
        value.validate()?;
        self.0.insert(name.into(), value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(value: f64) -> VariableValue {
        VariableValue::Number(Number(value))
    }
    fn add(amount: f64) -> VariableChange {
        VariableChange::Add {
            amount: Number(amount),
        }
    }

    #[test]
    fn counts_from_zero_without_rounding_drift() {
        let mut variables = Variables::default();
        for _ in 0..10 {
            variables.change("n", &add(0.1)).unwrap();
        }
        assert_eq!(variables.get("n"), Some(&number(1.0)));
        variables.change("n", &add(-3.0)).unwrap();
        assert_eq!(variables.get("n"), Some(&number(-2.0)));
        // Names are exact.
        assert_eq!(variables.get("N"), None);
    }

    #[test]
    fn refuses_to_add_to_text_or_past_the_limit() {
        let mut variables = Variables::default();
        let set = |value| VariableChange::Set { value };
        variables
            .change("t", &set(VariableValue::Text("1".into())))
            .unwrap();
        assert!(variables.change("t", &add(1.0)).is_err());
        variables.change("n", &set(number(MAX_NUMBER))).unwrap();
        assert!(variables.change("n", &add(1.0)).is_err());
        assert_eq!(variables.get("n"), Some(&number(MAX_NUMBER)));
    }

    #[test]
    fn a_reading_replaces_or_clears_the_value() {
        let mut variables = Variables::default();
        let mut store = |kind, reading| {
            variables.store_reading("r", kind, reading)?;
            Ok::<_, String>(variables.get("r").cloned())
        };
        assert_eq!(
            store(ReadingKind::Number, Some("42%")),
            Ok(Some(number(42.0)))
        );
        assert_eq!(
            store(ReadingKind::Text, Some("42%")),
            Ok(Some(VariableValue::Text("42%".into())))
        );
        for unusable in ["", "abc", "NaN", "inf", "1e300"] {
            assert!(store(ReadingKind::Number, Some(unusable)).is_err());
        }
        assert_eq!(store(ReadingKind::Text, None), Ok(None));
    }

    #[test]
    fn stored_values_keep_their_form_and_limits() {
        for json in [
            r#"{"kind":"set","value":5}"#,
            r#"{"kind":"set","value":-0.25}"#,
            r#"{"kind":"set","value":"5"}"#,
            r#"{"kind":"add","amount":1}"#,
        ] {
            let change: VariableChange = serde_json::from_str(json).unwrap();
            change.validate().unwrap();
            assert_eq!(serde_json::to_string(&change).unwrap(), json);
        }
        for json in [
            r#"{"kind":"set","value":0.0000001}"#,
            r#"{"kind":"set","value":1000000001}"#,
            r#"{"kind":"set","value":true}"#,
            r#"{"kind":"set","value":null}"#,
            r#"{"kind":"set","value":1,"amount":1}"#,
            r#"{"kind":"add","amount":"1"}"#,
            r#"{"kind":"run","value":1}"#,
            "{\"kind\":\"set\",\"value\":\"\\u0000\"}",
        ] {
            let accepted = serde_json::from_str::<VariableChange>(json)
                .is_ok_and(|change| change.validate().is_ok());
            assert!(!accepted, "{json}");
        }
        assert!(validate_name("lives left").is_ok());
        for name in ["", " a", "a ", "a\nb", &"x".repeat(41)] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
    }
}
