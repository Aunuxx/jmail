use serde::Deserialize;
use serde::Serialize;
use std::hash::Hash;
use worker::wasm_bindgen::JsValue;
// TODO: Add EmailAddress struct?

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Id(pub String);

impl Id {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Id {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty() {
            return Err("Id cannot be empty".into());
        }
        if value.len() > 255 {
            return Err(format!(
                "Id cannot be longer than 255 characters, got {}",
                value.len()
            )
            .into());
        }
        for ch in value.chars() {
            if !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_' {
                return Err(format!(
                    "Id contains invalid character {:?} (U+{:04X})",
                    ch, ch as u32
                ));
            }
        }

        Ok(Self(value))
    }
}

impl From<Id> for JsValue {
    fn from(id: Id) -> Self {
        JsValue::from(id.0)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::try_from(s).map_err(serde::de::Error::custom)
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UTCDate(pub String); // TODO

impl TryFrom<String> for UTCDate {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        if s.len() < 20 {
            return Err(format!(
                "UTCDate must be at least 20 characters (YYYY-MM-DDTHH:MM:SSZ), got {:?}",
                s
            ));
        }
        let b = s.as_bytes();
        // Tail after the seconds: `Z`, or `.` + non-zero digit run + `Z`.
        let tail_ok = match &b[19..] {
            [b'Z'] => true,
            [b'.', frac @ .., b'Z'] => {
                !frac.is_empty()
                    && frac.iter().all(u8::is_ascii_digit)
                    && frac.iter().any(|&d| d != b'0')
            }
            _ => false,
        };
        // Fixed separators: dashes, T, colons.
        if !tail_ok
            || b[4] != b'-'
            || b[7] != b'-'
            || b[10] != b'T'
            || b[13] != b':'
            || b[16] != b':'
        {
            return Err(format!(
                "UTCDate has wrong structure, expected YYYY-MM-DDTHH:MM:SS[.fff]Z, got {:?}",
                s
            ));
        }
        // Digit positions: 0-3 (year), 5-6 (month), 8-9 (day),
        //                  11-12 (hour), 14-15 (min), 17-18 (sec).
        for &pos in &[0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
            if !b[pos].is_ascii_digit() {
                return Err(format!(
                    "UTCDate position {} is not a digit in {:?}",
                    pos, s
                ));
            }
        }

        // Value-range checks. Shape is now confirmed, so digit positions
        // are guaranteed ASCII digits and the parses are infallible.
        let parse = |start: usize, end: usize| -> i64 {
            let mut n: i64 = 0;
            for &byte in &b[start..end] {
                n = n * 10 + (byte - b'0') as i64;
            }
            n
        };
        let year = parse(0, 4);
        let month = parse(5, 7) as u32;
        let day = parse(8, 10) as u32;
        let hour = parse(11, 13) as u32;
        let minute = parse(14, 16) as u32;
        let second = parse(17, 19) as u32;

        if !(1..=12).contains(&month) {
            return Err(format!(
                "UTCDate month must be 1..=12, got {month} in {s:?}"
            ));
        }
        let max_day = days_in_month(year, month);
        if !(1..=max_day).contains(&day) {
            return Err(format!(
                "UTCDate day must be 1..={max_day} for {year:04}-{month:02}, got {day} in {s:?}"
            ));
        }
        if hour > 23 {
            return Err(format!("UTCDate hour must be 0..=23, got {hour} in {s:?}"));
        }
        if minute > 59 {
            return Err(format!(
                "UTCDate minute must be 0..=59, got {minute} in {s:?}"
            ));
        }
        // No leap seconds in RFC 8620 §1.4 (it specifies seconds 0..=59).
        if second > 59 {
            return Err(format!(
                "UTCDate second must be 0..=59, got {second} in {s:?}"
            ));
        }
        Ok(Self(s))
    }
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0, // unreachable when month range is validated by caller
    }
}

pub fn deserialize_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolOrNum {
        Bool(bool),
        Float(f64),
    }
    match BoolOrNum::deserialize(deserializer)? {
        BoolOrNum::Bool(b) => Ok(b),
        BoolOrNum::Float(f) => Ok(f != 0.0),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_accepts_valid_rfc_jmap_chars() {
        assert_eq!(
            Id::try_from("abc-123_X".to_owned()).unwrap().as_str(),
            "abc-123_X"
        );
    }

    #[test]
    fn id_rejects_empty_long_and_invalid_values() {
        assert!(Id::try_from(String::new()).is_err());
        assert!(Id::try_from("a".repeat(255)).is_ok());
        assert!(Id::try_from("a".repeat(256)).is_err());
        assert!(Id::try_from("bad/id".to_owned()).is_err());
    }

    #[test]
    fn utc_date_accepts_valid_shapes() {
        assert!(UTCDate::try_from("2026-01-01T00:00:00Z".to_owned()).is_ok());
        assert!(UTCDate::try_from("2024-02-29T23:59:59.123Z".to_owned()).is_ok());
    }

    #[test]
    fn utc_date_rejects_invalid_shapes_and_values() {
        assert!(UTCDate::try_from("2026-02-29T00:00:00Z".to_owned()).is_err());
        assert!(UTCDate::try_from("2026-13-01T00:00:00Z".to_owned()).is_err());
        assert!(UTCDate::try_from("2026-01-01 00:00:00Z".to_owned()).is_err());
        assert!(UTCDate::try_from("2026-01-01T24:00:00Z".to_owned()).is_err());
    }

    #[test]
    fn deserializes_json_and_number_booleans() {
        assert!(
            serde_json::from_value::<TestBool>(serde_json::json!({"value": true}))
                .unwrap()
                .value
        );
        assert!(
            serde_json::from_value::<TestBool>(serde_json::json!({"value": 1}))
                .unwrap()
                .value
        );
        assert!(
            !serde_json::from_value::<TestBool>(serde_json::json!({"value": 0}))
                .unwrap()
                .value
        );
    }

    #[derive(Deserialize)]
    struct TestBool {
        #[serde(deserialize_with = "deserialize_bool")]
        #[allow(dead_code)]
        value: bool,
    }
}
