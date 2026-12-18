//! A setting's value: the four scalar types a key can hold, and how a JSON
//! value is read as one of them.

use std::fmt;

/// The type a key is declared with in [`crate::keys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// `true` / `false`.
    Bool,
    /// A non-negative whole number.
    U64,
    /// A finite number, whole or fractional.
    F64,
    /// Text.
    String,
}

impl Kind {
    /// The name used in the key table and in `docs/SETTINGS.md`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Bool => "bool",
            Kind::U64 => "u64",
            Kind::F64 => "f64",
            Kind::String => "string",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The value of one setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// No scalar value: a key that is absent and has no default, or one
    /// whose file value is an array, an object or JSON `null`. It cannot be
    /// written; remove a key with [`crate::Settings::reset`].
    Null,
    /// A switch.
    Bool(bool),
    /// A whole number.
    U64(u64),
    /// A fractional number.
    F64(f64),
    /// Text.
    String(String),
}

/// The largest whole number a JSON float may spell (`2^53`) and still be
/// read back exactly as a [`Value::U64`].
const MAX_EXACT_FLOAT_INTEGER: f64 = 9_007_199_254_740_992.0;

impl Value {
    /// The type of this value; `None` for [`Value::Null`].
    pub fn kind(&self) -> Option<Kind> {
        match self {
            Value::Null => None,
            Value::Bool(_) => Some(Kind::Bool),
            Value::U64(_) => Some(Kind::U64),
            Value::F64(_) => Some(Kind::F64),
            Value::String(_) => Some(Kind::String),
        }
    }

    /// Whether this is [`Value::Null`].
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The value when it is a switch.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The value when it is a whole number.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::U64(value) => Some(*value),
            _ => None,
        }
    }

    /// The value as a number: a whole number converts exactly.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::U64(value) => Some(*value as f64),
            Value::F64(value) => Some(*value),
            _ => None,
        }
    }

    /// The value when it is text.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// The value as it is written to the settings file.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Value::Null => serde_json::Value::Null,
            Value::Bool(value) => serde_json::Value::Bool(*value),
            Value::U64(value) => serde_json::Value::from(*value),
            Value::F64(value) => serde_json::Value::from(*value),
            Value::String(value) => serde_json::Value::from(value.as_str()),
        }
    }

    /// The scalar view of a JSON value: an array, an object and `null` all
    /// read as [`Value::Null`] (the file keeps them as they are).
    pub(crate) fn from_json(raw: &serde_json::Value) -> Value {
        match raw {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(value) => Value::Bool(*value),
            serde_json::Value::Number(number) => number
                .as_u64()
                .map(Value::U64)
                .or_else(|| number.as_f64().map(Value::F64))
                .unwrap_or(Value::Null),
            serde_json::Value::String(value) => Value::String(value.clone()),
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => Value::Null,
        }
    }

    /// `raw` read as a value of `kind`; `None` when it is not one, and the
    /// caller falls back to the key's default.
    ///
    /// One spelling is accepted beyond the exact type: a whole number
    /// written as a JSON float (`30.0`, `1.2e2`) reads as [`Value::U64`].
    /// A fraction, a negative number or a float too large to be exact does
    /// not.
    pub(crate) fn coerce(raw: &serde_json::Value, kind: Kind) -> Option<Value> {
        match kind {
            Kind::Bool => raw.as_bool().map(Value::Bool),
            Kind::U64 => raw
                .as_u64()
                .map(Value::U64)
                .or_else(|| raw.as_f64().and_then(whole_number)),
            Kind::F64 => raw
                .as_f64()
                .filter(|value| value.is_finite())
                .map(Value::F64),
            Kind::String => raw.as_str().map(|text| Value::String(text.to_string())),
        }
    }
}

/// `number` as a whole number when a float spells one.
fn whole_number(number: f64) -> Option<Value> {
    let exact = number.is_finite()
        && number >= 0.0
        && number.fract() == 0.0
        && number <= MAX_EXACT_FLOAT_INTEGER;
    exact.then_some(Value::U64(number as u64))
}

/// Renders as in the file: `true`, `120`, `1.5`, `"text"`; [`Value::Null`]
/// as `<none>`.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("<none>"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::U64(value) => write!(f, "{value}"),
            Value::F64(value) => write!(f, "{value}"),
            Value::String(value) => write!(f, "{value:?}"),
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<u64> for Value {
    fn from(value: u64) -> Self {
        Value::U64(value)
    }
}

impl From<u32> for Value {
    fn from(value: u32) -> Self {
        Value::U64(u64::from(value))
    }
}

impl From<u16> for Value {
    fn from(value: u16) -> Self {
        Value::U64(u64::from(value))
    }
}

impl From<u8> for Value {
    fn from(value: u8) -> Self {
        Value::U64(u64::from(value))
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Value::U64(value as u64)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::F64(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::String(value.to_string())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::String(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_whole_number_may_be_spelled_as_a_float_but_never_partly() {
        assert_eq!(Value::coerce(&json!(30), Kind::U64), Some(Value::U64(30)));
        assert_eq!(Value::coerce(&json!(30.0), Kind::U64), Some(Value::U64(30)));
        assert_eq!(
            Value::coerce(&json!(1.2e2), Kind::U64),
            Some(Value::U64(120))
        );
        assert_eq!(Value::coerce(&json!(30.5), Kind::U64), None);
        assert_eq!(Value::coerce(&json!(-1), Kind::U64), None);
        assert_eq!(Value::coerce(&json!(-1.0), Kind::U64), None);
        assert_eq!(
            Value::coerce(&json!(9_007_199_254_740_992.0), Kind::U64),
            Some(Value::U64(9_007_199_254_740_992))
        );
        // Past 2^53 a float no longer carries every digit: two past is a
        // different number and is refused.
        assert_eq!(
            Value::coerce(&json!(9_007_199_254_740_994.0), Kind::U64),
            None
        );
        assert_eq!(
            Value::coerce(&json!(u64::MAX), Kind::U64),
            Some(Value::U64(u64::MAX))
        );
    }

    #[test]
    fn each_type_reads_only_its_own_json_type() {
        assert_eq!(
            Value::coerce(&json!(true), Kind::Bool),
            Some(Value::Bool(true))
        );
        assert_eq!(Value::coerce(&json!("true"), Kind::Bool), None);
        assert_eq!(Value::coerce(&json!(1), Kind::Bool), None);
        assert_eq!(Value::coerce(&json!(1.5), Kind::F64), Some(Value::F64(1.5)));
        assert_eq!(Value::coerce(&json!(7), Kind::F64), Some(Value::F64(7.0)));
        assert_eq!(Value::coerce(&json!("1.5"), Kind::F64), None);
        assert_eq!(
            Value::coerce(&json!("dark"), Kind::String),
            Some(Value::String("dark".to_string()))
        );
        assert_eq!(Value::coerce(&json!(null), Kind::String), None);
        assert_eq!(Value::coerce(&json!({"a": 1}), Kind::String), None);
    }

    #[test]
    fn the_scalar_view_keeps_scalars_and_flattens_the_rest_to_null() {
        assert_eq!(Value::from_json(&json!(false)), Value::Bool(false));
        assert_eq!(Value::from_json(&json!(5)), Value::U64(5));
        assert_eq!(Value::from_json(&json!(2.5)), Value::F64(2.5));
        assert_eq!(
            Value::from_json(&json!("x")),
            Value::String("x".to_string())
        );
        assert_eq!(Value::from_json(&json!(null)), Value::Null);
        assert_eq!(Value::from_json(&json!([1, 2])), Value::Null);
        assert_eq!(Value::from_json(&json!({"nested": [1]})), Value::Null);
    }

    #[test]
    fn values_round_trip_through_json_and_render_like_the_file() {
        let cases = [
            (Value::Bool(true), json!(true), "true"),
            (Value::U64(120), json!(120), "120"),
            (Value::F64(1.5), json!(1.5), "1.5"),
            (Value::String("dark".to_string()), json!("dark"), "\"dark\""),
        ];
        for (value, json_value, text) in cases {
            assert_eq!(value.to_json(), json_value);
            assert_eq!(Value::from_json(&json_value), value);
            assert_eq!(value.to_string(), text);
            assert_eq!(
                value.kind(),
                Some(Value::from_json(&json_value).kind().expect("kind"))
            );
        }
        assert_eq!(Value::Null.to_string(), "<none>");
        assert!(Value::Null.is_null());
        assert_eq!(Value::Null.kind(), None);
    }

    #[test]
    fn typed_views_convert_or_decline() {
        assert_eq!(Value::Bool(true).as_bool(), Some(true));
        assert_eq!(Value::U64(3).as_bool(), None);
        assert_eq!(Value::U64(3).as_u64(), Some(3));
        assert_eq!(Value::U64(3).as_f64(), Some(3.0));
        assert_eq!(Value::F64(2.5).as_f64(), Some(2.5));
        assert_eq!(Value::F64(2.5).as_u64(), None);
        assert_eq!(Value::String("a".to_string()).as_str(), Some("a"));
        assert_eq!(Value::Null.as_str(), None);
        assert_eq!(Value::from(true), Value::Bool(true));
        assert_eq!(Value::from(47920u16), Value::U64(47920));
        assert_eq!(Value::from(47920u32), Value::U64(47920));
        assert_eq!(Value::from(47920u64), Value::U64(47920));
        assert_eq!(Value::from(1usize), Value::U64(1));
        assert_eq!(Value::from(1u8), Value::U64(1));
        assert_eq!(Value::from(2.5f64), Value::F64(2.5));
        assert_eq!(Value::from("x"), Value::String("x".to_string()));
        assert_eq!(
            Value::from(String::from("x")),
            Value::String("x".to_string())
        );
    }

    #[test]
    fn kind_names_are_the_documented_ones() {
        assert_eq!(Kind::Bool.to_string(), "bool");
        assert_eq!(Kind::U64.to_string(), "u64");
        assert_eq!(Kind::F64.to_string(), "f64");
        assert_eq!(Kind::String.to_string(), "string");
    }
}
