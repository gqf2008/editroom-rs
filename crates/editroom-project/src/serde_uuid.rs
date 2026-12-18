//! UUID (de)serialization matching Swift's `UUID` Codable conformance.
//!
//! Swift writes `uuidString` — uppercase with hyphens — and reads any case
//! (`UUID(uuidString:)`). The `uuid` crate's own serde support writes
//! lowercase, which the original's decoder would still accept, but files this
//! crate writes should be byte-plausible originals, so serialize uppercase and
//! deserialize case-insensitively (`Uuid::parse_str`).

use serde::{Deserialize, Deserializer, Serializer};
use uuid::Uuid;

pub fn serialize<S: Serializer>(uuid: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&uuid.hyphenated().to_string().to_uppercase())
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
    let raw = String::deserialize(deserializer)?;
    Uuid::parse_str(&raw).map_err(serde::de::Error::custom)
}

/// Same format, for `Option<BTreeMap<Uuid, Vec<T>>>` fields: Swift's
/// `JSONEncoder` writes a UUID-keyed dictionary as an unkeyed array of
/// alternating keys and values; reading also accepts a JSON object keyed by
/// UUID strings (the shape hand-written files use).
pub mod map {
    use std::collections::BTreeMap;

    use serde::de::DeserializeOwned;
    use serde::ser::SerializeSeq;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;
    use uuid::Uuid;

    pub fn serialize<S, T>(
        map: &Option<BTreeMap<Uuid, Vec<T>>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        let Some(map) = map else {
            return serializer.serialize_none();
        };
        let mut seq = serializer.serialize_seq(Some(map.len() * 2))?;
        for (key, value) in map {
            seq.serialize_element(&key.hyphenated().to_string().to_uppercase())?;
            seq.serialize_element(value)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D, T>(
        deserializer: D,
    ) -> Result<Option<BTreeMap<Uuid, Vec<T>>>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Form<T> {
            Map(BTreeMap<String, Vec<T>>),
            Pairs(Vec<Value>),
        }
        let form: Option<Form<T>> = Option::deserialize(deserializer)?;
        let Some(form) = form else {
            return Ok(None);
        };
        let mut out = BTreeMap::new();
        match form {
            Form::Map(map) => {
                for (raw, values) in map {
                    let key = Uuid::parse_str(&raw).map_err(serde::de::Error::custom)?;
                    out.insert(key, values);
                }
            }
            Form::Pairs(items) => {
                if items.len() % 2 != 0 {
                    return Err(serde::de::Error::custom(
                        "a UUID map's alternating array must hold key/value pairs",
                    ));
                }
                let mut iter = items.into_iter();
                while let (Some(key), Some(value)) = (iter.next(), iter.next()) {
                    let raw = key.as_str().ok_or_else(|| {
                        serde::de::Error::custom("a UUID map key must be a string")
                    })?;
                    let key = Uuid::parse_str(raw).map_err(serde::de::Error::custom)?;
                    let values: Vec<T> =
                        serde_json::from_value(value).map_err(serde::de::Error::custom)?;
                    out.insert(key, values);
                }
            }
        }
        Ok(Some(out))
    }
}

/// Same format, for `Option<Uuid>` fields: `None` serializes to nothing (the
/// call site pairs this with `skip_serializing_if`), a JSON `null` reads back
/// as `None`.
pub mod option {
    use super::*;

    pub fn serialize<S: Serializer>(uuid: &Option<Uuid>, serializer: S) -> Result<S::Ok, S::Error> {
        match uuid {
            Some(u) => serializer.serialize_some(&u.hyphenated().to_string().to_uppercase()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Uuid>, D::Error> {
        let raw: Option<String> = Option::deserialize(deserializer)?;
        raw.map(|s| Uuid::parse_str(&s).map_err(serde::de::Error::custom))
            .transpose()
    }
}
