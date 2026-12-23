use std::fmt;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

/// A UTC instant stored as RFC 3339 text.
///
/// Macro files, exports and bundles contain this text, so the written form is fixed: a `Z`
/// suffix and the shortest of zero, three, six or nine fractional digits that keeps the value
/// exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(OffsetDateTime);

impl UtcTimestamp {
    pub fn now() -> Self {
        Self(OffsetDateTime::now_utc())
    }

    /// Parses an RFC 3339 timestamp with any offset and converts it to UTC.
    pub fn parse_rfc3339(value: &str) -> Option<Self> {
        // `time` accepts any separator between the date and the time.
        if !matches!(value.as_bytes().get(10), Some(b'T' | b't' | b' ')) {
            return None;
        }
        let utc = OffsetDateTime::parse(value, &Rfc3339)
            .ok()?
            .checked_to_offset(UtcOffset::UTC)?;
        // The conversion can leave the four-digit years that RFC 3339 can represent.
        (0..=9999).contains(&utc.year()).then_some(Self(utc))
    }

    /// Formats like `Display`, with `+00:00` in place of `Z`.
    pub(crate) fn to_rfc3339_with_offset(self) -> String {
        let mut text = String::new();
        self.write_date_time(&mut text)
            .expect("writing to a string cannot fail");
        text.push_str("+00:00");
        text
    }

    fn write_date_time(self, output: &mut impl fmt::Write) -> fmt::Result {
        let value = self.0;
        write!(
            output,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            value.year(),
            u8::from(value.month()),
            value.day(),
            value.hour(),
            value.minute(),
            value.second()
        )?;
        match value.nanosecond() {
            0 => Ok(()),
            nanos if nanos % 1_000_000 == 0 => write!(output, ".{:03}", nanos / 1_000_000),
            nanos if nanos % 1_000 == 0 => write!(output, ".{:06}", nanos / 1_000),
            nanos => write!(output, ".{nanos:09}"),
        }
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_date_time(formatter)?;
        formatter.write_str("Z")
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimestampVisitor;

        impl de::Visitor<'_> for TimestampVisitor {
            type Value = UtcTimestamp;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an RFC 3339 timestamp")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                UtcTimestamp::parse_rfc3339(value)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Str(value), &self))
            }
        }

        deserializer.deserialize_str(TimestampVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::UtcTimestamp;

    #[test]
    fn writes_utc_with_the_stored_fraction_widths() {
        for (input, expected) in [
            ("2026-08-19T00:00:00Z", "2026-08-19T00:00:00"),
            ("2026-08-19T00:00:00.5Z", "2026-08-19T00:00:00.500"),
            ("2026-08-19T00:00:00.120000Z", "2026-08-19T00:00:00.120"),
            ("2026-08-19T00:00:00.00001Z", "2026-08-19T00:00:00.000010"),
            (
                "2026-08-19T00:00:00.1234567Z",
                "2026-08-19T00:00:00.123456700",
            ),
            (
                "2026-08-19T00:00:00.000000001Z",
                "2026-08-19T00:00:00.000000001",
            ),
            (
                "2026-08-19T00:00:00.1234567899Z",
                "2026-08-19T00:00:00.123456789",
            ),
            // A leap second is the last instant before midnight UTC at a month end.
            ("2026-06-30T23:59:60Z", "2026-06-30T23:59:59.999999999"),
            ("2026-08-19t00:00:00z", "2026-08-19T00:00:00"),
            ("2026-08-19 00:00:00Z", "2026-08-19T00:00:00"),
            ("2026-08-19T09:30:00.25+09:30", "2026-08-19T00:00:00.250"),
            ("2026-08-19T00:00:00-05:00", "2026-08-19T05:00:00"),
            ("0000-01-01T00:00:00Z", "0000-01-01T00:00:00"),
            (
                "9999-12-31T23:59:59.999999999Z",
                "9999-12-31T23:59:59.999999999",
            ),
        ] {
            let timestamp = UtcTimestamp::parse_rfc3339(input).expect(input);
            assert_eq!(timestamp.to_string(), format!("{expected}Z"), "{input}");
            assert_eq!(
                timestamp.to_rfc3339_with_offset(),
                format!("{expected}+00:00"),
                "{input}"
            );
        }
    }

    #[test]
    fn rejects_text_that_is_not_rfc3339() {
        for input in [
            "",
            "yesterday",
            "2026-08-19",
            "2026-08-19T00:00:00",
            "2026-08-19T00:00Z",
            "2026-08-19_00:00:00Z",
            "2026-08-19é00:00:00Z",
            "2026-08-19T00:00:00.Z",
            "2026-08-19T00:00:00+0000",
            "2026-08-19T00:00:00+24:00",
            "2026-08-19T24:00:00Z",
            "2026-08-19T12:34:60Z",
            "2026-02-29T00:00:00Z",
            " 2026-08-19T00:00:00Z",
            "2026-08-19T00:00:00Z ",
            "9999-12-31T23:59:59-05:00",
            "0000-01-01T00:00:00+05:00",
        ] {
            assert_eq!(UtcTimestamp::parse_rfc3339(input), None, "{input}");
        }
    }

    #[test]
    fn compares_instants_across_offsets() {
        let parse = |value| UtcTimestamp::parse_rfc3339(value).unwrap();
        assert_eq!(
            parse("2026-08-19T00:00:00Z"),
            parse("2026-08-19T09:30:00+09:30")
        );
        assert!(parse("2026-08-19T00:00:00.000000001Z") > parse("2026-08-19T01:00:00+01:00"));
    }

    #[test]
    fn json_round_trips_text_and_rejects_other_types() {
        let now = UtcTimestamp::now();
        let raw = serde_json::to_string(&now).unwrap();
        assert!(raw.ends_with("Z\""), "{raw}");
        assert_eq!(serde_json::from_str::<UtcTimestamp>(&raw).unwrap(), now);
        assert!(serde_json::from_str::<UtcTimestamp>("0").is_err());
        assert!(serde_json::from_str::<UtcTimestamp>("null").is_err());
    }
}
