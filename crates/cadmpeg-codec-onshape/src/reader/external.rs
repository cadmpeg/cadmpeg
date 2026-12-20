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

pub(super) fn resolve<'a>(manifest: &'a Value, instance: &Value) -> Option<&'a str> {
    let config = configuration(instance)?;
    let identity = |entry: &Value| {
        ["documentId", "elementId"].iter().all(|key| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|value| instance.get(key).and_then(Value::as_str) == Some(value))
        })
    };
    let supplied = supplied_microversion(manifest, instance, identity);
    entries(manifest).find_map(|(entry, prefix)| {
        let (entry_key, stated) = if entry.get("versionId").is_some() {
            ("versionId", nonempty(instance, "documentVersion"))
        } else {
            (
                "microversionId",
                nonempty(instance, "documentMicroversion").or(supplied),
            )
        };
        let version = entry
            .get(entry_key)
            .and_then(Value::as_str)
            .is_some_and(|value| stated == Some(value));
        (identity(entry)
            && version
            && nonempty(instance, "documentMicroversion").is_none_or(|value| {
                nonempty(entry, "microversionId").is_none_or(|captured| captured == value)
            })
            && configuration(entry).as_ref() == Some(&config))
        .then_some(prefix)
    })
}

/// The microversion that the external reference entries supply for an
/// instance that omits `documentMicroversion`: the one `microversionId` of
/// the entries for the instance's document and element.
fn supplied_microversion<'a>(
    manifest: &'a Value,
    instance: &Value,
    identity: impl Fn(&Value) -> bool,
) -> Option<&'a str> {
    if nonempty(instance, "documentMicroversion").is_some() {
        return None;
    }
    let mut microversions = entries(manifest)
        .filter(|(entry, _)| identity(entry))
        .filter_map(|(entry, _)| nonempty(entry, "microversionId"));
    let first = microversions.next()?;
    microversions.all(|other| other == first).then_some(first)
}

fn nonempty<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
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
