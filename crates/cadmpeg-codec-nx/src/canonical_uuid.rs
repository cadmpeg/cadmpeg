// SPDX-License-Identifier: Apache-2.0
//! Canonical lowercase UUID text retained from OM frames.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CanonicalUuid<S>(S);

impl<S: cadmpeg_core::printable::ImmutableText> CanonicalUuid<S> {
    pub(crate) fn new(value: S) -> Result<Self, &'static str> {
        let text = value.as_ref();
        if !cadmpeg_core::text::is_guid_hyphenated(text)
            || text.bytes().any(|byte| byte.is_ascii_uppercase())
        {
            return Err("uuid: must be canonical lowercase UUID text");
        }
        Ok(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl<S: cadmpeg_core::printable::ImmutableText> serde::Serialize for CanonicalUuid<S> {
    fn serialize<T: serde::Serializer>(&self, serializer: T) -> Result<T::Ok, T::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for CanonicalUuid<String> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated::<_, String, _>(
            deserializer,
            |value| Self::new(value).ok(),
            "uuid: must be canonical lowercase UUID text",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::CanonicalUuid;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn canonical_text_has_unchanged_string_wire() {
        for text in [
            "01234567-89ab-cdef-0123-456789abcdef",
            "00000000-0000-0000-0000-000000000000",
        ] {
            let value = CanonicalUuid::new(text.to_owned()).unwrap();
            let json = json::to_string(text).unwrap();
            assert_eq!(json::to_string(&value).unwrap(), json);
            assert_eq!(
                serde_json::from_str::<CanonicalUuid<String>>(&json).unwrap(),
                value
            );
        }
    }

    #[test]
    fn deserialization_rejects_noncanonical_text() {
        for text in [
            "",
            "01234567-89AB-cdef-0123-456789abcdef",
            "01234567-89ab-cdef-0123_456789abcdef",
            "01234567-89ab-cdef-0123-456789abcdeg",
            "01234567-89ab-cdef-0123-456789abcde",
        ] {
            let json = json::to_string(text).unwrap();
            assert!(serde_json::from_str::<CanonicalUuid<String>>(&json)
                .unwrap_err()
                .to_string()
                .contains("uuid"));
        }
    }
}
