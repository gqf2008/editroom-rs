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
