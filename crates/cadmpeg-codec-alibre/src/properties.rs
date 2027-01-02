// SPDX-License-Identifier: Apache-2.0
//! The `PROP_DATA` stream and document-level properties from `STEP_DATA`.
//!
//! `PROP_DATA` is a flat sequence of length-prefixed property records with no
//! header and no record count. Each record holds a big-endian 16-bit UTF-8 key,
//! three little-endian 32-bit integers (`flags`, value type code, and value
//! count), and `count` values:
//!
//! - type `10`: little-endian `i32`
//! - type `20`: big-endian 16-bit length and UTF-8 bytes
//! - type `30`: little-endian `f64`
//! - type `-1` with count `0`: empty list
//!
//! Entries with `flags == 1` mirror `STEP_DATA` `PROFILE` pairs (and
//! `HATCHPATTERN` attribute 1 for `Hatch Pattern Name`). Entries with
//! `flags == -111` (`__ConstituentMinorVersions`) mirror `STEP_DATA`
//! `__ConstituentMinorVersions\...` pairs. Entries with `flags == 0` hold
//! document provenance metadata (timestamps, authors, version comment) and
//! transfer-size bookkeeping (`TotalSize`, `TransferSize`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::AlibreLossCode;
use crate::part21::{Part21, Value};
use crate::references::framed_text;

const TYPE_INT: i32 = 10;
const TYPE_STRING: i32 = 20;
const TYPE_REAL: i32 = 30;
const TYPE_EMPTY: i32 = -1;

const FLAGS_META: i32 = 0;
const FLAGS_PROFILE: i32 = 1;
const FLAGS_CONSTITUENTS: i32 = -111;

/// `PROP_DATA` `subType` integer observed for Alibre Design drawings (`.AD_DRW`).
pub(crate) const DRAWING_SUBTYPE: i32 = 3;

const REAL_TOLERANCE: f64 = 1e-12;

#[derive(Debug, Clone, PartialEq)]
enum PropValue<'a> {
    Int(i32),
    String(&'a str),
    Real(f64),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry<'a> {
    flags: i32,
    values: Vec<PropValue<'a>>,
}

impl<'a> Entry<'a> {
    /// The one value of an entry with the flags `expected`.
    fn single(&self, expected: i32) -> Option<&PropValue<'a>> {
        match self.values.as_slice() {
            [value] if self.flags == expected => Some(value),
            _ => None,
        }
    }

    fn string(&self, expected: i32) -> Option<&'a str> {
        match self.single(expected)? {
            PropValue::String(text) => Some(text),
            _ => None,
        }
    }
}

/// Document-level product identity fields read from `STEP_DATA`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct StepDocumentProperties {
    pub(crate) source_name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) part_number: Option<String>,
    /// Properties whose records disagree.
    pub(crate) disagreeing: BTreeSet<&'static str>,
}

/// Document provenance metadata projected from `PROP_DATA`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PropMetadata {
    pub(crate) attributes: BTreeMap<String, String>,
}

/// Drawing metadata read from `PROP_DATA` without requiring a matching
/// `STEP_DATA` `PROFILE` for every key.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DrawingPropRead {
    pub(crate) attributes: BTreeMap<String, String>,
    pub(crate) title: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) carried: bool,
}

/// Returns the `subType` profile integer from `PROP_DATA` when the stream
/// parses cleanly.
pub(crate) fn drawing_subtype(stream: View<'_>) -> Option<i32> {
    let entries = parse(stream)?;
    match entries.get("subType")?.single(FLAGS_PROFILE)? {
        PropValue::Int(value) => Some(*value),
        _ => None,
    }
}

/// Parse `PROP_DATA` for a drawing document, extracting provenance, version,
/// and document identity fields. `carried` is true only when every entry in
/// the stream matches a known key and type and `TotalSize == TransferSize`
/// (when both are present).
pub(crate) fn read_drawing(stream: View<'_>) -> Option<DrawingPropRead> {
    let entries = parse(stream)?;
    if entries.is_empty() {
        return None;
    }
    let mut out = DrawingPropRead {
        carried: true,
        ..DrawingPropRead::default()
    };
    let mut total_size: Option<&str> = None;
    let mut transfer_size: Option<&str> = None;

    for (key, entry) in &entries {
        match *key {
            "Creation_Time"
            | "Last_Modification_Time"
            | "Last_Accessed_Time"
            | "Creation_Author"
            | "Last_Modification_Author"
            | "Last_Accessed_Author"
            | "Version_Comment" => {
                if let Some(value) = entry.string(FLAGS_META) {
                    if !value.is_empty() {
                        out.attributes
                            .insert(key.to_ascii_lowercase(), value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "TotalSize" => {
                if let Some(value) = entry.string(FLAGS_META).filter(|v| is_ascii_digits(v)) {
                    total_size = Some(value);
                } else {
                    out.carried = false;
                }
            }
            "TransferSize" => {
                if let Some(value) = entry.string(FLAGS_META).filter(|v| is_ascii_digits(v)) {
                    transfer_size = Some(value);
                } else {
                    out.carried = false;
                }
            }
            "name" | "Title" => {
                if let Some(value) = entry
                    .string(FLAGS_PROFILE)
                    .or_else(|| entry.string(FLAGS_META))
                {
                    if !value.is_empty() && out.title.is_none() {
                        out.title = Some(value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "number" | "DrawingNumber" => {
                if let Some(value) = entry
                    .string(FLAGS_PROFILE)
                    .or_else(|| entry.string(FLAGS_META))
                {
                    if !value.is_empty() && out.number.is_none() {
                        out.number = Some(value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "description" | "Description" => {
                if let Some(value) = entry
                    .string(FLAGS_PROFILE)
                    .or_else(|| entry.string(FLAGS_META))
                {
                    if !value.is_empty() && out.description.is_none() {
                        out.description = Some(value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "revision" | "Revision" => {
                if let Some(value) = entry
                    .string(FLAGS_PROFILE)
                    .or_else(|| entry.string(FLAGS_META))
                {
                    if !value.is_empty() && out.revision.is_none() {
                        out.revision = Some(value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "__MinorVersionNumber" => {
                if let Some(value) = entry.string(FLAGS_PROFILE) {
                    if !value.is_empty() {
                        out.attributes
                            .insert("minor_version_number".to_owned(), value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "stepFileVersion" => {
                if let Some(value) = entry.string(FLAGS_PROFILE) {
                    if !value.is_empty() {
                        out.attributes
                            .insert("step_file_version".to_owned(), value.to_owned());
                    }
                } else {
                    out.carried = false;
                }
            }
            "Hatch Category" | "Hatch Pattern Name" => {
                if entry.string(FLAGS_PROFILE).is_none() {
                    out.carried = false;
                }
            }
            "subType"
            | "secureObjectType"
            | "snapshot_outdated"
            | "Hatching Color"
            | "Hatching Line Weight" => {
                if !matches!(entry.single(FLAGS_PROFILE), Some(PropValue::Int(_))) {
                    out.carried = false;
                }
            }
            "Hatching Angle" | "Hatching Scale" => {
                if !matches!(entry.single(FLAGS_PROFILE), Some(PropValue::Real(_))) {
                    out.carried = false;
                }
            }
            "__ConstituentMinorVersions" => {
                let strings_ok = entry.flags == FLAGS_CONSTITUENTS
                    && entry
                        .values
                        .iter()
                        .all(|value| matches!(value, PropValue::String(_)));
                if !strings_ok {
                    out.carried = false;
                }
            }
            _ => out.carried = false,
        }
    }

    if let (Some(total), Some(transfer)) = (total_size, transfer_size) {
        if total != transfer {
            out.carried = false;
        }
    }

    Some(out)
}

fn parse(mut stream: View<'_>) -> Option<BTreeMap<&'_ str, Entry<'_>>> {
    let mut entries = BTreeMap::new();
    while stream.remaining() > 0 {
        let key = framed_text(&mut stream)?;
        let flags = stream.i32_le()?;
        let vtype = stream.i32_le()?;
        let raw_count = stream.i32_le()?;
        let count = usize::try_from(raw_count).ok()?;
        let values = match vtype {
            TYPE_EMPTY if count == 0 => Vec::new(),
            TYPE_INT => {
                let count = stream.counted(u64::try_from(count).ok()?, 4)?.get();
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(PropValue::Int(stream.i32_le()?));
                }
                out
            }
            TYPE_STRING => {
                let count = stream.counted(u64::try_from(count).ok()?, 2)?.get();
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(PropValue::String(framed_text(&mut stream)?));
                }
                out
            }
            TYPE_REAL => {
                let count = stream.counted(u64::try_from(count).ok()?, 8)?.get();
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    let value = stream.f64_le()?;
                    if !value.is_finite() {
                        return None;
                    }
                    out.push(PropValue::Real(value));
                }
                out
            }
            _ => return None,
        };
        if entries.insert(key, Entry { flags, values }).is_some() {
            return None;
        }
    }
    Some(entries)
}

fn profile_pair_values<'a>(
    part: &'a Part21,
    class: &'a str,
    name: &'a str,
) -> impl Iterator<Item = &'a Value> {
    part.instances
        .values()
        .filter(|instance| instance.name == "PROFILE")
        .filter_map(|profile| profile.arg(0).and_then(Value::refs))
        .flatten()
        .filter_map(move |id| part.of(id, class))
        .filter(move |pair| pair.arg(0).and_then(Value::as_str) == Some(name))
        .filter_map(|pair| pair.arg(1))
}

pub(crate) fn unique_profile_pair<'a>(
    part: &'a Part21,
    class: &'a str,
    name: &'a str,
) -> Option<&'a Value> {
    let mut found = profile_pair_values(part, class, name);
    let first = found.next()?;
    found.all(|other| other == first).then_some(first)
}

/// The first stated text of a document property. A later record that differs
/// adds `property` to `disagreeing`.
pub(crate) fn first_profile_text(
    part: &Part21,
    name: &str,
    property: &'static str,
    disagreeing: &mut BTreeSet<&'static str>,
) -> Option<String> {
    let mut found = profile_pair_values(part, "STRINGVALUEPAIR", name)
        .filter_map(Value::as_str)
        .filter(|text| !text.is_empty());
    let first = found.next()?;
    if found.any(|other| other != first) {
        disagreeing.insert(property);
    }
    Some(first.to_owned())
}

/// The loss for properties whose records disagree.
pub(crate) fn disagreement_loss(disagreeing: &BTreeSet<&'static str>) -> Option<LossNote> {
    (!disagreeing.is_empty()).then(|| {
        let properties: Vec<&str> = disagreeing.iter().copied().collect();
        AlibreLossCode::MetadataRecordsDisagree.note(format!(
            "the records disagree on {}; the first stated value was kept",
            properties.join(", ")
        ))
    })
}

fn unique_hatch_pattern_description(part: &Part21) -> Option<&str> {
    let mut found = part
        .instances
        .values()
        .filter(|instance| instance.name == "HATCHPATTERN")
        .filter_map(|pattern| pattern.arg(1).and_then(Value::as_str));
    let first = found.next()?;
    found.all(|other| other == first).then_some(first)
}

fn step_constituent_minor_versions(part: &Part21) -> BTreeSet<String> {
    const PREFIX: &str = "__ConstituentMinorVersions\\";
    part.instances
        .values()
        .filter(|instance| instance.name == "PROFILE")
        .filter_map(|profile| profile.arg(0).and_then(Value::refs))
        .flatten()
        .filter_map(|id| part.of(id, "STRINGVALUEPAIR"))
        .filter_map(|pair| {
            let key = pair.arg(0).and_then(Value::as_str)?.strip_prefix(PREFIX)?;
            let value = pair.arg(1).and_then(Value::as_str)?;
            Some(format!("{key}:?/{value}"))
        })
        .collect()
}

fn is_ascii_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Read product identity fields (`source_name`, `description`, `part_number`)
/// from the `STEP_DATA` records of a part or assembly.
pub(crate) fn step_document_properties(part: &Part21) -> StepDocumentProperties {
    let source_name = part
        .instances
        .values()
        .find_map(|instance| match instance.name.as_str() {
            "DESIGNPART" | "DESIGNASSEMBLY" => instance.arg(18).and_then(Value::as_ref),
            _ => None,
        })
        .and_then(|id| part.of(id, "PRODUCT"))
        .and_then(|product| product.arg(1))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let mut disagreeing = BTreeSet::new();
    let description = first_profile_text(part, "description", "description", &mut disagreeing);
    let part_number = first_profile_text(part, "number", "part_number", &mut disagreeing);
    StepDocumentProperties {
        source_name,
        description,
        part_number,
        disagreeing,
    }
}

/// Parse `PROP_DATA`, verify every mirrored property against `STEP_DATA`, and
/// return the projected metadata attributes when every byte and entry of the
/// stream is accounted for. Returns `None` if any entry is unread, unknown, or
/// disagrees with `STEP_DATA`.
pub(crate) fn read_and_verify(
    stream: View<'_>,
    part: &Part21,
    include_step_file_version: bool,
) -> Option<PropMetadata> {
    let entries = parse(stream)?;
    if entries.is_empty() {
        return None;
    }
    let mut attributes = BTreeMap::new();
    let mut total_size: Option<&str> = None;
    let mut transfer_size: Option<&str> = None;

    for (key, entry) in &entries {
        match *key {
            "Creation_Time"
            | "Last_Modification_Time"
            | "Last_Accessed_Time"
            | "Creation_Author"
            | "Last_Modification_Author"
            | "Last_Accessed_Author"
            | "Version_Comment" => {
                let value = entry.string(FLAGS_META)?;
                if !value.is_empty() {
                    attributes.insert(key.to_ascii_lowercase(), value.to_owned());
                }
            }
            "TotalSize" => {
                let value = entry.string(FLAGS_META)?;
                if !is_ascii_digits(value) {
                    return None;
                }
                total_size = Some(value);
            }
            "TransferSize" => {
                let value = entry.string(FLAGS_META)?;
                if !is_ascii_digits(value) {
                    return None;
                }
                transfer_size = Some(value);
            }
            "name"
            | "number"
            | "description"
            | "Hatch Category"
            | "__MinorVersionNumber"
            | "stepFileVersion" => {
                let value = entry.string(FLAGS_PROFILE)?;
                if value != unique_profile_pair(part, "STRINGVALUEPAIR", key)?.as_str()? {
                    return None;
                }
                let attribute = match *key {
                    "__MinorVersionNumber" => Some("minor_version_number"),
                    "stepFileVersion" if include_step_file_version => Some("step_file_version"),
                    _ => None,
                };
                if let Some(attribute) = attribute.filter(|_| !value.is_empty()) {
                    attributes.insert(attribute.to_owned(), value.to_owned());
                }
            }
            "Hatch Pattern Name" => {
                let value = entry.string(FLAGS_PROFILE)?;
                if value != unique_hatch_pattern_description(part)? {
                    return None;
                }
            }
            "subType"
            | "secureObjectType"
            | "snapshot_outdated"
            | "Hatching Color"
            | "Hatching Line Weight" => {
                let &PropValue::Int(value) = entry.single(FLAGS_PROFILE)? else {
                    return None;
                };
                let step = unique_profile_pair(part, "INTEGERVALUEPAIR", key)?.as_int()?;
                if i64::from(value) != step {
                    return None;
                }
            }
            "Hatching Angle" | "Hatching Scale" => {
                let &PropValue::Real(value) = entry.single(FLAGS_PROFILE)? else {
                    return None;
                };
                let step = unique_profile_pair(part, "REALVALUEPAIR", key)?.as_real()?;
                if (value - step).abs() > REAL_TOLERANCE * value.abs().max(step.abs()).max(1.0) {
                    return None;
                }
            }
            "__ConstituentMinorVersions" => {
                if entry.flags != FLAGS_CONSTITUENTS {
                    return None;
                }
                let prop_set: BTreeSet<String> = entry
                    .values
                    .iter()
                    .map(|value| match value {
                        PropValue::String(text) => Some((*text).to_owned()),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                if prop_set.len() != entry.values.len() {
                    return None;
                }
                if prop_set != step_constituent_minor_versions(part) {
                    return None;
                }
            }
            _ => return None,
        }
    }

    if let (Some(total), Some(transfer)) = (total_size, transfer_size) {
        if total != transfer {
            return None;
        }
    }

    Some(PropMetadata { attributes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn push_str(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&u16::try_from(text.len()).unwrap().to_be_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    fn push_string_entry(out: &mut Vec<u8>, key: &str, flags: i32, values: &[&str]) {
        push_str(out, key);
        out.extend_from_slice(&flags.to_le_bytes());
        if values.is_empty() && flags == FLAGS_CONSTITUENTS {
            out.extend_from_slice(&TYPE_EMPTY.to_le_bytes());
            out.extend_from_slice(&0_i32.to_le_bytes());
            return;
        }
        out.extend_from_slice(&TYPE_STRING.to_le_bytes());
        out.extend_from_slice(&i32::try_from(values.len()).unwrap().to_le_bytes());
        for value in values {
            push_str(out, value);
        }
    }

    fn push_int_entry(out: &mut Vec<u8>, key: &str, flags: i32, value: i32) {
        push_str(out, key);
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&TYPE_INT.to_le_bytes());
        out.extend_from_slice(&1_i32.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_real_entry(out: &mut Vec<u8>, key: &str, flags: i32, value: f64) {
        push_str(out, key);
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&TYPE_REAL.to_le_bytes());
        out.extend_from_slice(&1_i32.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn parse_step(text: &str) -> Part21 {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        crate::part21::parse(&ctx, text.as_bytes()).unwrap()
    }

    #[test]
    fn disagreeing_profile_records_keep_the_first_value_and_name_the_property() {
        let part = parse_step(
            "DATA;
#1=PROFILE((#2,#3,#4,#5));
#2=STRINGVALUEPAIR('number','PN-42');
#3=STRINGVALUEPAIR('number','PN-43');
#4=STRINGVALUEPAIR('description','Bracket');
#5=STRINGVALUEPAIR('description','Bracket');
ENDSEC;",
        );
        let identity = step_document_properties(&part);
        assert_eq!(identity.part_number.as_deref(), Some("PN-42"));
        assert_eq!(identity.description.as_deref(), Some("Bracket"));
        assert_eq!(identity.disagreeing, BTreeSet::from(["part_number"]));
        assert_eq!(
            disagreement_loss(&identity.disagreeing).map(|loss| loss.code),
            Some(AlibreLossCode::MetadataRecordsDisagree.kind())
        );
    }

    fn sample_step() -> Part21 {
        parse_step(
            "DATA;
#1=PROFILE((#2,#3,#4,#5,#6,#7,#8,#9,#10,#11,#12,#13));
#2=STRINGVALUEPAIR('name','widget');
#3=STRINGVALUEPAIR('number','PN-42');
#4=STRINGVALUEPAIR('description','Bracket');
#5=INTEGERVALUEPAIR('subType',1);
#6=STRINGVALUEPAIR('__MinorVersionNumber','1');
#7=STRINGVALUEPAIR('stepFileVersion','PRODUCTVERSION 28,1,1,28227');
#8=INTEGERVALUEPAIR('secureObjectType',2);
#9=STRINGVALUEPAIR('Hatch Category','Material');
#10=REALVALUEPAIR('Hatching Angle',0.);
#11=REALVALUEPAIR('Hatching Scale',1.);
#12=INTEGERVALUEPAIR('Hatching Color',-16777216);
#13=INTEGERVALUEPAIR('Hatching Line Weight',1);
#14=HATCHPATTERN('ANSI31','ANSI31 Full',());
#15=PRODUCT('','widget','',());
#16=DESIGNPART('',(),(),$,$,$,$,(),0,$,2,2,1,1,(),(),(),$,#15,(),$,$,0,0,0,.F.,(),$,3,$);
ENDSEC;",
        )
    }

    fn sample_prop_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_string_entry(&mut bytes, "TotalSize", FLAGS_META, &["1024"]);
        push_string_entry(&mut bytes, "TransferSize", FLAGS_META, &["1024"]);
        push_string_entry(
            &mut bytes,
            "Creation_Time",
            FLAGS_META,
            &["01 Jan 2026 00:00:00 GMT"],
        );
        push_string_entry(&mut bytes, "Creation_Author", FLAGS_META, &["author"]);
        push_string_entry(&mut bytes, "Version_Comment", FLAGS_META, &["initial"]);
        push_string_entry(&mut bytes, "name", FLAGS_PROFILE, &["widget"]);
        push_string_entry(&mut bytes, "number", FLAGS_PROFILE, &["PN-42"]);
        push_string_entry(&mut bytes, "description", FLAGS_PROFILE, &["Bracket"]);
        push_int_entry(&mut bytes, "subType", FLAGS_PROFILE, 1);
        push_string_entry(&mut bytes, "__MinorVersionNumber", FLAGS_PROFILE, &["1"]);
        push_string_entry(
            &mut bytes,
            "stepFileVersion",
            FLAGS_PROFILE,
            &["PRODUCTVERSION 28,1,1,28227"],
        );
        push_int_entry(&mut bytes, "secureObjectType", FLAGS_PROFILE, 2);
        push_string_entry(&mut bytes, "Hatch Category", FLAGS_PROFILE, &["Material"]);
        push_string_entry(
            &mut bytes,
            "Hatch Pattern Name",
            FLAGS_PROFILE,
            &["ANSI31 Full"],
        );
        push_real_entry(&mut bytes, "Hatching Angle", FLAGS_PROFILE, 0.0);
        push_real_entry(&mut bytes, "Hatching Scale", FLAGS_PROFILE, 1.0);
        push_int_entry(&mut bytes, "Hatching Color", FLAGS_PROFILE, -16_777_216);
        push_int_entry(&mut bytes, "Hatching Line Weight", FLAGS_PROFILE, 1);
        push_string_entry(
            &mut bytes,
            "__ConstituentMinorVersions",
            FLAGS_CONSTITUENTS,
            &[],
        );
        bytes
    }

    #[test]
    fn verified_prop_data_projects_metadata_and_step_identity() {
        let part = sample_step();
        let identity = step_document_properties(&part);
        assert_eq!(identity.source_name.as_deref(), Some("widget"));
        assert_eq!(identity.part_number.as_deref(), Some("PN-42"));
        assert_eq!(identity.description.as_deref(), Some("Bracket"));

        let bytes = sample_prop_bytes();
        let meta =
            read_and_verify(View::over_retained(&bytes), &part, true).expect("verified PROP_DATA");
        assert_eq!(
            meta.attributes.get("creation_time").map(String::as_str),
            Some("01 Jan 2026 00:00:00 GMT")
        );
        assert_eq!(
            meta.attributes.get("creation_author").map(String::as_str),
            Some("author")
        );
        assert_eq!(
            meta.attributes.get("version_comment").map(String::as_str),
            Some("initial")
        );
        assert_eq!(
            meta.attributes
                .get("minor_version_number")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            meta.attributes.get("step_file_version").map(String::as_str),
            Some("PRODUCTVERSION 28,1,1,28227")
        );
    }

    #[test]
    fn unknown_key_or_step_mismatch_refuses_prop_data() {
        let part = sample_step();
        let mut with_extra = sample_prop_bytes();
        push_string_entry(&mut with_extra, "CustomProperty", FLAGS_PROFILE, &["value"]);
        assert!(read_and_verify(View::over_retained(&with_extra), &part, true).is_none());

        let mut wrong_subtype = sample_prop_bytes();
        let last_int = wrong_subtype
            .windows(b"subType".len())
            .position(|window| window == b"subType")
            .unwrap();
        wrong_subtype[last_int + b"subType".len() + 12] = 9;
        assert!(read_and_verify(View::over_retained(&wrong_subtype), &part, true).is_none());

        let mut truncated = sample_prop_bytes();
        truncated.pop();
        assert!(read_and_verify(View::over_retained(&truncated), &part, true).is_none());
    }
}
