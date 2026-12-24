// SPDX-License-Identifier: Apache-2.0
//! Fetched Part Studio selection.
use base64::Engine;
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn entries(manifest: &Value) -> impl Iterator<Item = (&Value, &str)> {
    manifest
        .get("external")
        .and_then(Value::as_array)
        .filter(|rows| {
            rows.len() <= super::ROWS
                && manifest.get("external_format").and_then(Value::as_u64) == Some(1)
        })
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, row)| {
            let prefix = row.get("fetched")?.as_str()?;
            (prefix == format!("external/{index}")).then_some((row, prefix))
        })
}

fn component(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut source = text.bytes();
    while let Some(byte) = source.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let high = char::from(source.next()?).to_digit(16)?;
                let low = char::from(source.next()?).to_digit(16)?;
                u8::try_from(high * 16 + low).ok()?
            }
            other => other,
        });
    }
    String::from_utf8(bytes).ok()
}

fn configuration(row: &Value) -> Option<BTreeMap<String, String>> {
    let text = match row.get("configuration") {
        None => "",
        Some(value) => value.as_str()?,
    };
    if matches!(text, "" | "default") {
        return Some(BTreeMap::new());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(text))
        .ok()?;
    let decoded = std::str::from_utf8(&bytes).ok()?;
    let mut map = BTreeMap::new();
    for pair in decoded.split(';') {
        let (key, value) = pair.split_once('=')?;
        if map.insert(component(key)?, component(value)?).is_some() {
            return None;
        }
    }
    Some(map)
}

/// The document state and the element that a record names. The record is an
/// instance, a part record, or an entry of `external`. An empty field is an
/// omitted one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Reference<'a> {
    pub(super) document: Option<&'a str>,
    pub(super) element: Option<&'a str>,
    pub(super) version: Option<&'a str>,
    pub(super) microversion: Option<&'a str>,
}

impl<'a> Reference<'a> {
    pub(super) fn of(record: &'a Value) -> Self {
        let stated = |field: &str| {
            record
                .get(field)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        Self {
            document: stated("documentId"),
            element: stated("elementId"),
            version: stated("documentVersion").or_else(|| stated("versionId")),
            microversion: stated("documentMicroversion").or_else(|| stated("microversionId")),
        }
    }

    /// Whether both state one document and one element of it.
    pub(super) fn same_element(&self, other: &Reference<'_>) -> bool {
        self.document.is_some()
            && self.element.is_some()
            && self.document == other.document
            && self.element == other.element
    }

    /// Whether one document state can have the versions and the microversions
    /// that both state.
    pub(super) fn same_state(&self, other: &Reference<'_>) -> bool {
        let same = |one: Option<&str>, other: Option<&str>| {
            one.zip(other).is_none_or(|(one, other)| one == other)
        };
        same(self.version, other.version) && same(self.microversion, other.microversion)
    }
}

/// The one microversion that each of `stated` is.
pub(super) fn sole_microversion<'a>(
    mut stated: impl Iterator<Item = Option<&'a str>>,
) -> Option<&'a str> {
    let first = stated.next()??;
    stated.all(|other| other == Some(first)).then_some(first)
}

/// The member prefix of the fetched entry that `instance` names. An instance
/// that omits its microversion takes the one that the entries of its element
/// and version state.
pub(super) fn resolve<'a>(manifest: &'a Value, instance: &Value) -> Option<&'a str> {
    let config = configuration(instance)?;
    let wanted = Reference::of(instance);
    let candidates = || {
        entries(manifest)
            .map(|(row, prefix)| (row, Reference::of(row), prefix))
            .filter(|(_, entry, _)| wanted.same_element(entry) && wanted.same_state(entry))
    };
    let microversion = wanted.microversion.or_else(|| {
        sole_microversion(
            candidates()
                .map(|(_, entry, _)| entry.microversion)
                .filter(Option::is_some),
        )
    });
    candidates().find_map(|(row, entry, prefix)| {
        let stated = if entry.version.is_some() {
            wanted.version.is_some()
        } else {
            entry.microversion.is_some() && entry.microversion == microversion
        };
        (stated && configuration(row).as_ref() == Some(&config)).then_some(prefix)
    })
}

pub(super) fn unresolved(manifest: &Value, instance: &Value) -> String {
    let wanted = Reference::of(instance);
    let candidate = entries(manifest)
        .map(|(row, _)| (row, Reference::of(row)))
        .max_by_key(|(_, entry)| {
            usize::from(entry.document == wanted.document)
                + usize::from(entry.element == wanted.element)
        });
    let Some((row, entry)) = candidate else {
        return "no linked Part Studio was captured".into();
    };
    let mut fields = Vec::new();
    if entry.document != wanted.document {
        fields.push("documentId");
    }
    if entry.element != wanted.element {
        fields.push("elementId");
    }
    if entry.version.is_some() && entry.version != wanted.version {
        fields.push("documentVersion");
    }
    if wanted.microversion.is_some()
        && entry.microversion != wanted.microversion
        && (entry.version.is_none() || entry.microversion.is_some())
    {
        fields.push("documentMicroversion");
    }
    if configuration(row) != configuration(instance) {
        fields.push("configuration");
    }
    if fields.is_empty() {
        "the linked identity matches but its final body cannot bind".into()
    } else {
        format!("the linked reference differs in {}", fields.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::json;

    #[test]
    fn fetched_reference_requires_version_and_order_free_configuration() {
        let mut manifest = json!({"external_format":1,"external":[{"documentId":"doc","elementId":"studio","versionId":"v","configuration":"YT0xO2I9Mg==","fetched":"external/0"}]});
        let mut instance = json!({"documentId":"doc","elementId":"studio","documentVersion":"v","configuration":"Yj0yO2E9MQ=="});
        assert_eq!(resolve(&manifest, &instance), Some("external/0"));
        instance["documentVersion"] = json!("other");
        assert_eq!(resolve(&manifest, &instance), None);
        instance["documentVersion"] = json!("v");
        manifest["external"][0]
            .as_object_mut()
            .unwrap()
            .remove("fetched");
        assert_eq!(resolve(&manifest, &instance), None);
        manifest["external"][0]["fetched"] = json!("external/0");
        manifest["external_format"] = json!(0);
        assert_eq!(resolve(&manifest, &instance), None);
    }

    #[test]
    fn an_entry_of_another_version_supplies_no_microversion() {
        let manifest = json!({"external_format":1,"external":[
            {"documentId":"doc","elementId":"studio","versionId":"v1","microversionId":"m1","fetched":"external/0"},
            {"documentId":"doc","elementId":"studio","microversionId":"m2","fetched":"external/1"}
        ]});
        let instance = |version: &str| json!({"documentId":"doc","elementId":"studio","documentVersion":version});
        assert_eq!(resolve(&manifest, &instance("v1")), Some("external/0"));
        assert_eq!(resolve(&manifest, &instance("v2")), Some("external/1"));
    }

    #[test]
    fn empty_version_uses_the_stated_microversion() {
        let manifest = json!({"external_format":1,"external":[{"documentId":"doc","elementId":"studio","versionId":"","microversionId":"snapshot","fetched":"external/0"}]});
        let mut instance =
            json!({"documentId":"doc","elementId":"studio","documentMicroversion":"snapshot"});
        assert_eq!(resolve(&manifest, &instance), Some("external/0"));
        for field in ["documentId", "elementId", "documentMicroversion"] {
            let saved = instance[field].clone();
            instance[field] = json!("different");
            assert_eq!(resolve(&manifest, &instance), None, "{field}");
            instance[field] = saved;
        }
    }

    #[test]
    fn an_omitted_instance_microversion_takes_the_one_entry_microversion() {
        let mut manifest = json!({"external_format":1,"external":[{"documentId":"doc","elementId":"studio","microversionId":"m","fetched":"external/0"}]});
        let mut instance = json!({"documentId":"doc","elementId":"studio"});
        assert_eq!(resolve(&manifest, &instance), Some("external/0"));
        instance["documentMicroversion"] = json!("");
        assert_eq!(resolve(&manifest, &instance), Some("external/0"));
        instance["documentMicroversion"] = json!("other");
        assert_eq!(resolve(&manifest, &instance), None);
        instance["documentMicroversion"] = json!("");
        manifest["external"]
            .as_array_mut()
            .unwrap()
            .push(json!({"documentId":"doc","elementId":"studio","microversionId":"n","fetched":"external/1"}));
        assert_eq!(resolve(&manifest, &instance), None);
    }
}
