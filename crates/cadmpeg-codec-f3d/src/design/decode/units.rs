// SPDX-License-Identifier: Apache-2.0
//! Read the document's modelling length unit from the Design `UnitSystems`
//! collection.
//!
//! The collection names five presets and a `Custom` system. `AssetSettings`
//! references the active system. Its `ModelingLength` entry states the display
//! length unit; the `Custom` entry uses the property name `modelingLengthName`.

use cadmpeg_core::decode::index_from_u32;

use cadmpeg_core::container::ContainerRole;

use crate::bytes::{local_reference_target, typed_local_reference};
use crate::container::ContainerScan;
use crate::design::decode::meta::{asset_settings_registration, AssetSettingsRegistration};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

/// One reference slot: `01`, a `u32` record index, and six zero bytes.
const REFERENCE_LEN: usize = 11;
/// The collection names six unit systems.
const UNIT_SYSTEM_COUNT: u32 = 6;
/// Seventeen quantity families plus `ModelingLength` and `ModelingMass`.
const UNIT_ENTRY_COUNT: u32 = 19;
/// The type GUID of a unit-system record.
const UNIT_SYSTEM_TYPE_GUID: &str = "21086CE0-C398-4b1b-9CD6-86F092429833";
/// The system holding the document's active settings.
const CUSTOM_SYSTEM: &str = "Custom";
/// The property name of the `Custom` system's `ModelingLength` entry.
const MODELING_LENGTH_PROPERTY: &str = "modelingLengthName";
/// The namespace every unit-system record stores.
const SYSTEM_NAMESPACE: &str = "NaFusion";
/// The namespace every unit-entry record stores.
const ENTRY_NAMESPACE: &str = "NsCommonData";
/// The length unit names the `ModelingLength` entry takes.
const LENGTH_UNIT_NAMES: [&str; 5] = ["millimeter", "centimeter", "meter", "inch", "foot"];

/// Read one LP-ASCII field, returning it with the offset past its payload.
///
/// A stored key, name, or namespace is graphic ASCII; a label is display text,
/// so the space is admissible alongside it.
fn ascii_at(bytes: &[u8], at: usize) -> Option<(&str, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if length > 256 {
        return None;
    }
    let start = at.checked_add(4)?;
    let end = start.checked_add(length)?;
    let raw = bytes.get(start..end)?;
    if !raw
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        return None;
    }
    Some((std::str::from_utf8(raw).ok()?, end))
}

/// Read the `u32` field at `at` and check it equals `expected`, returning the
/// offset past it.
fn expect_u32(bytes: &[u8], at: usize, expected: u32) -> Option<usize> {
    (View::u32_le_at(bytes, at)? == expected).then(|| at + 4)
}

/// Check that the four bytes at `at` are zero, returning the offset past them.
fn expect_zero_quad(bytes: &[u8], at: usize) -> Option<usize> {
    (bytes.get(at..at.checked_add(4)?)? == [0u8; 4]).then_some(at + 4)
}

/// Read the record index out of one `01 + u32 index + six zero bytes` slot.
fn reference_at(bytes: &[u8], at: usize) -> Option<u32> {
    if bytes.get(at) != Some(&1)
        || bytes.get(at.checked_add(5)?..at.checked_add(REFERENCE_LEN)?)? != [0u8; 6]
    {
        return None;
    }
    View::u32_le_at(bytes, at + 1)
}

/// Read a `u32 expected` count followed by that many reference slots.
fn references<const N: usize>(bytes: &[u8], at: usize) -> Option<[u32; N]> {
    let mut position = expect_u32(bytes, at, u32::try_from(N).ok()?)?;
    let mut out = [0; N];
    for slot in &mut out {
        *slot = reference_at(bytes, position)?;
        position = position.checked_add(REFERENCE_LEN)?;
    }
    Some(out)
}

/// The payload of one unit-system record: its key and its unit-entry
/// references. The record stores the key, a label, byte `01`, the name
/// `<key>UnitSystemName`, the `NaFusion` namespace, four zero bytes, and the
/// counted entry references.
fn unit_system(bytes: &[u8], at: usize) -> Option<(&str, [u32; index_from_u32(UNIT_ENTRY_COUNT)])> {
    let (key, position) = ascii_at(bytes, at)?;
    let (_label, position) = ascii_at(bytes, position)?;
    (bytes.get(position) == Some(&1)).then_some(())?;
    let (name, position) = ascii_at(bytes, position + 1)?;
    (name.strip_prefix(key) == Some("UnitSystemName")).then_some(())?;
    let (namespace, position) = ascii_at(bytes, position)?;
    (namespace == SYSTEM_NAMESPACE).then_some(())?;
    let position = expect_zero_quad(bytes, position)?;
    Some((key, references(bytes, position)?))
}

/// The property name and unit name of one unit-entry record. The record stores
/// a key, a label, byte `01`, the property name, the `NsCommonData` namespace,
/// four zero bytes, and the UTF-16 unit name.
fn unit_entry(bytes: &[u8], at: usize) -> Option<(&str, &'static str)> {
    let (_key, position) = ascii_at(bytes, at)?;
    let (_label, position) = ascii_at(bytes, position)?;
    (bytes.get(position) == Some(&1)).then_some(())?;
    let (property, position) = ascii_at(bytes, position + 1)?;
    let (namespace, position) = ascii_at(bytes, position)?;
    (namespace == ENTRY_NAMESPACE).then_some(())?;
    let position = expect_zero_quad(bytes, position)?;
    let count = usize::try_from(View::u32_le_at(bytes, position)?).ok()?;
    if count > 64 {
        return None;
    }
    let start = position.checked_add(4)?;
    let end = count
        .checked_mul(2)
        .and_then(|size| start.checked_add(size))?;
    let raw = bytes.get(start..end)?;
    let value = LENGTH_UNIT_NAMES.iter().copied().find(|name| {
        name.len() == count
            && raw
                .chunks_exact(2)
                .zip(name.as_bytes())
                .all(|(unit, byte)| unit == [*byte, 0])
    })?;
    Some((property, value))
}

/// Offsets of the unit-system reference count following each `UnitSystems`
/// collection name. The name is the LP-ASCII string followed by two zero bytes.
fn collection_counts(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    const PREFIX: &[u8] = b"\x0b\x00\x00\x00UnitSystems\x00\x00";
    memchr::memmem::find_iter(bytes, PREFIX).map(|start| start + PREFIX.len())
}

pub(crate) fn state_document_units(
    scan: &ContainerScan,
    ir: &mut cadmpeg_ir::CadIr,
    losses: &mut Vec<LossNote>,
) {
    if let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    {
        let read = document_length_unit_read(scan);
        root.units = read.as_ref().and_then(|read| ir_unit_system(&read.unit));
        if let Some(read) = &read {
            losses.extend(assumption_note(read));
            losses.extend(prefix_note(read));
        }
    }
}

/// The loss that names a preset record read without its ten zero bytes.
fn prefix_note(read: &LengthUnitRead) -> Option<LossNote> {
    read.prefix_assumed.then(|| {
        F3dLossCode::SettingsLengthUnitPrefixAssumed.note(format!(
            "the preset unit-system record that record 0 names does not hold ten zero bytes \
             after its header; assume it names the display length unit `{}`",
            read.unit
        ))
    })
}

/// The loss that names the assumption a length unit rests on.
fn assumption_note(read: &LengthUnitRead) -> Option<LossNote> {
    let unit = &read.unit;
    Some(match read.assumption? {
        UnitAssumption::RecordZero { record } => F3dLossCode::SettingsLengthUnitRecordZeroAssumed
            .note(format!(
                "record {record}, which the type table registers as AssetSettings, names no unit \
                 system whose display length unit the decoder reads; assume record 0, which \
                 names `{unit}`, states the display length unit"
            )),
        UnitAssumption::CollectionCustom => {
            F3dLossCode::SettingsLengthUnitCustomAssumed.note(format!(
                "no AssetSettings record that the decoder reads names a unit system whose \
                 display length unit it reads; assume the modelingLengthName `{unit}` of the \
                 Custom system of the UnitSystems collection is the display length unit"
            ))
        }
    })
}

/// The authoring units represented in CADIR.
fn ir_unit_system(unit: &str) -> Option<cadmpeg_ir::design::units::UnitSystem> {
    use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
    let length = match unit {
        "millimeter" => UnitSymbol::Mm,
        "centimeter" => UnitSymbol::Cm,
        "meter" => UnitSymbol::M,
        "inch" => UnitSymbol::In,
        "foot" => UnitSymbol::Ft,
        _ => return None,
    };
    Some(UnitSystem {
        length,
        angle: None,
        mass: None,
        time: None,
    })
}

/// The `Custom` system's `modelingLengthName` value, when one design
/// `BulkStream` carries a well-formed `UnitSystems` collection.
///
/// The collection is located by name rather than by offset, so every candidate
/// match is parsed and the first that yields the property wins. A value outside
/// the five stored length unit names is rejected: the search is a byte-window
/// scan, and the closed name set is what separates the collection from a window
/// that merely reads like one.
#[cfg(test)]
fn decode_modeling_length_unit(bytes: &[u8]) -> Option<String> {
    let mut counts = collection_counts(bytes).peekable();
    counts.peek()?;
    let offsets = IndexedRecordOffsets::build(bytes);
    decode_modeling_length_unit_with_offsets(bytes, &offsets, counts)
}

fn decode_modeling_length_unit_with_offsets(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    counts: impl Iterator<Item = usize>,
) -> Option<String> {
    let payloads = |record_index: u32| {
        offsets
            .offsets(record_index)
            .iter()
            .filter_map(|at| zero_prefixed_key(bytes, *at))
    };
    for count_at in counts {
        let Some(systems) = references::<{ index_from_u32(UNIT_SYSTEM_COUNT) }>(bytes, count_at)
        else {
            continue;
        };
        for system in systems {
            for system_at in payloads(system) {
                let Some((key, entries)) = unit_system(bytes, system_at) else {
                    continue;
                };
                if key != CUSTOM_SYSTEM {
                    continue;
                }
                for entry in &entries {
                    for entry_at in payloads(*entry) {
                        let Some((property, value)) = unit_entry(bytes, entry_at) else {
                            continue;
                        };
                        if property == MODELING_LENGTH_PROPERTY {
                            return Some(value.to_owned());
                        }
                    }
                }
            }
        }
    }
    None
}

/// The unit system that an `AssetSettings` record references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveSystem {
    /// A preset system, with its fixed `ModelingLength` name.
    Preset(&'static str),
    /// A preset system named by a plain reference in record 0, whose record
    /// does not hold ten zero bytes after its header.
    PresetNonzeroPrefix(&'static str),
    /// The `Custom` system, with the `modelingLengthName` of its
    /// `ModelingLength` entry where that entry is readable.
    Custom(Option<&'static str>),
    /// No readable `AssetSettings` record references a known system.
    Unread,
}

impl ActiveSystem {
    /// The display length unit that the system states.
    fn unit(self) -> Option<&'static str> {
        match self {
            Self::Preset(unit) | Self::PresetNonzeroPrefix(unit) | Self::Custom(Some(unit)) => {
                Some(unit)
            }
            Self::Custom(None) | Self::Unread => None,
        }
    }
}

/// The `modelingLengthName` of the `ModelingLength` entry of the `Custom`
/// unit-system record at `system_at`.
fn custom_length_unit(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    system_at: usize,
) -> Option<&'static str> {
    let (_, entries) = unit_system(bytes, zero_prefixed_key(bytes, system_at)?)?;
    entries.iter().find_map(|entry| {
        offsets.offsets(*entry).iter().find_map(|entry_at| {
            let (property, value) = unit_entry(bytes, zero_prefixed_key(bytes, *entry_at)?)?;
            (property == MODELING_LENGTH_PROPERTY).then_some(value)
        })
    })
}

/// The offset of the key of the unit-system record, or the `ModelingLength`
/// or `ModelingMass` entry, at `at`: after its indexed header and its
/// ten-byte prefix.
fn unit_record_key(at: usize) -> Option<usize> {
    use crate::layout::unit_record_prefix as prefix;
    at.checked_add(prefix::ZERO + prefix::ZERO_VALUE.len())
}

/// [`unit_record_key`] for a record whose ten-byte prefix holds zero bytes.
fn zero_prefixed_key(bytes: &[u8], at: usize) -> Option<usize> {
    use crate::layout::unit_record_prefix as prefix;
    let zero = at.checked_add(prefix::ZERO)?;
    let key = unit_record_key(at)?;
    (bytes.get(zero..key)? == prefix::ZERO_VALUE).then_some(key)
}

fn active_system_at(bytes: &[u8], offsets: &IndexedRecordOffsets, record: u32) -> ActiveSystem {
    use crate::layout::base_feature_asset_settings as settings;
    let record_index = record;
    for at in offsets.offsets(record) {
        let Some(record) = at
            .checked_add(settings::TEMPLATE.len())
            .and_then(|end| bytes.get(*at..end))
        else {
            continue;
        };
        if record.get(settings::KEY..settings::KEY + settings::KEY_VALUE.len())
            != Some(settings::KEY_VALUE.as_slice())
        {
            continue;
        }
        let plain = local_reference_target(record, settings::UNIT_SYSTEM, false);
        let Some(index) = plain.or_else(|| {
            typed_local_reference(record, settings::UNIT_SYSTEM)
                .filter(|(_, guid)| guid.eq_ignore_ascii_case(UNIT_SYSTEM_TYPE_GUID))
                .map(|(target, _)| target)
        }) else {
            continue;
        };
        let unchecked = plain.is_some() && record_index == 0;
        for system_at in offsets.offsets(index) {
            let key_at = if unchecked {
                unit_record_key(*system_at)
            } else {
                zero_prefixed_key(bytes, *system_at)
            };
            let Some(position) = key_at else {
                continue;
            };
            let Some((key, position)) = ascii_at(bytes, position) else {
                continue;
            };
            let Some((_, position)) = ascii_at(bytes, position) else {
                continue;
            };
            if bytes.get(position) != Some(&1) {
                continue;
            }
            let Some((name, position)) = ascii_at(bytes, position + 1) else {
                continue;
            };
            let Some((namespace, _)) = ascii_at(bytes, position) else {
                continue;
            };
            if name.strip_prefix(key) != Some("UnitSystemName") || namespace != SYSTEM_NAMESPACE {
                continue;
            }
            let preset = |unit| {
                if zero_prefixed_key(bytes, *system_at).is_some() {
                    ActiveSystem::Preset(unit)
                } else {
                    ActiveSystem::PresetNonzeroPrefix(unit)
                }
            };
            return match key {
                "CmMKS" => preset("centimeter"),
                "MmMKS" => preset("millimeter"),
                "MMKS" => preset("meter"),
                "InchImperial" => preset("inch"),
                "Imperial" => preset("foot"),
                CUSTOM_SYSTEM => {
                    ActiveSystem::Custom(custom_length_unit(bytes, offsets, *system_at))
                }
                _ => ActiveSystem::Unread,
            };
        }
    }
    ActiveSystem::Unread
}

/// The document's modelling length unit, read from the design `BulkStream`s.
///
/// An entry whose bytes cannot be read is skipped rather than failing the
/// decode: the unit is presentation metadata, and no geometry depends on it.
pub(crate) fn decode_document_length_unit(scan: &ContainerScan) -> Option<String> {
    document_length_unit_read(scan).map(|read| read.unit)
}

/// The assumption that a document length unit rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitAssumption {
    /// The registered `AssetSettings` record names no readable unit system,
    /// and record 0 names one.
    RecordZero { record: u32 },
    /// No `AssetSettings` record that the decoder reads (the registered record,
    /// then record 0) names a readable unit system, and the unit is the
    /// `Custom` value of the `UnitSystems` collection.
    CollectionCustom,
}

/// A document length unit and the assumption it rests on, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LengthUnitRead {
    unit: String,
    assumption: Option<UnitAssumption>,
    /// The unit comes from a preset record whose ten-byte prefix is not zero.
    prefix_assumed: bool,
}

/// The unit of the first design `BulkStream` that states one.
fn document_length_unit_read(scan: &ContainerScan) -> Option<LengthUnitRead> {
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Ok(bytes) = scan.entry_bytes(&entry.name) else {
            continue;
        };
        let Ok(offsets) = scan.design_record_offsets(&entry.name) else {
            continue;
        };
        let registration = asset_settings_registration(scan, &entry.name);
        if let Some(read) = stream_length_unit(bytes, &offsets, registration) {
            return Some(read);
        }
    }
    None
}

/// The length unit of one design `BulkStream`: the unit of the system that the
/// registered `AssetSettings` record names, else the unit of the system that
/// record 0 names, else the `Custom` value of the `UnitSystems` collection.
fn stream_length_unit(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    registration: AssetSettingsRegistration,
) -> Option<LengthUnitRead> {
    let registered = match registration {
        AssetSettingsRegistration::Record(record) if record != 0 => Some(record),
        _ => None,
    };
    let read = |unit: &str, assumption| LengthUnitRead {
        unit: unit.to_owned(),
        assumption,
        prefix_assumed: false,
    };
    if let Some(unit) =
        registered.and_then(|record| active_system_at(bytes, offsets, record).unit())
    {
        return Some(read(unit, None));
    }
    let zero = active_system_at(bytes, offsets, 0);
    if let Some(unit) = zero.unit() {
        return Some(LengthUnitRead {
            prefix_assumed: matches!(zero, ActiveSystem::PresetNonzeroPrefix(_)),
            ..read(
                unit,
                registered.map(|record| UnitAssumption::RecordZero { record }),
            )
        });
    }
    decode_modeling_length_unit_with_offsets(bytes, offsets, collection_counts(bytes))
        .map(|unit| read(&unit, Some(UnitAssumption::CollectionCustom)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        CUSTOM_SYSTEM, ENTRY_NAMESPACE, LENGTH_UNIT_NAMES, SYSTEM_NAMESPACE, UNIT_ENTRY_COUNT,
        UNIT_SYSTEM_COUNT,
    };
    use crate::design::decode::meta::AssetSettingsRegistration;
    use crate::metastream::IndexedRecordOffsets;
    use crate::test_support::{lp_ascii, lp_utf16};

    use super::{
        assumption_note, decode_modeling_length_unit, prefix_note, state_document_units,
        stream_length_unit, LengthUnitRead, UnitAssumption, UNIT_SYSTEM_TYPE_GUID,
    };
    use crate::loss::F3dLossCode;
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::report::loss::LossNote;

    /// The six systems in collection order.
    const SYSTEMS: [&str; 6] = [
        "CmMKS",
        "MmMKS",
        "MMKS",
        "InchImperial",
        "Imperial",
        CUSTOM_SYSTEM,
    ];
    /// The nineteen unit entries a system stores, `ModelingLength` last but one.
    const ENTRIES: [&str; 19] = [
        "Length",
        "Mass",
        "Time",
        "Temperature",
        "Speed",
        "Volume",
        "Pressure",
        "Force",
        "Power",
        "Energy",
        "Current",
        "Substance",
        "Luminosity",
        "Angle",
        "Currency",
        "Percentage",
        "Pieces",
        "ModelingLength",
        "ModelingMass",
    ];

    fn header(out: &mut Vec<u8>, record_index: u32) {
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(b"001");
        out.extend_from_slice(&record_index.to_le_bytes());
    }

    fn reference(out: &mut Vec<u8>, record_index: u32) {
        out.push(1);
        out.extend_from_slice(&record_index.to_le_bytes());
        out.extend_from_slice(&[0u8; 6]);
    }

    /// The first entry record index belonging to system `slot`.
    fn entry_base(slot: usize) -> u32 {
        100 + u32::try_from(slot).unwrap() * 19
    }

    /// A design stream carrying the collection, its six systems, and every
    /// system's nineteen unit entries. `lengths[slot]` is the `ModelingLength`
    /// name that system stores.
    pub(crate) fn stream(lengths: [&str; 6]) -> Vec<u8> {
        let mut out = Vec::new();
        header(&mut out, 1);
        lp_ascii(&mut out, "UnitSystems");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&UNIT_SYSTEM_COUNT.to_le_bytes());
        for slot in 0..SYSTEMS.len() {
            reference(&mut out, 10 + u32::try_from(slot).unwrap());
        }
        for (slot, key) in SYSTEMS.iter().enumerate() {
            header(&mut out, 10 + u32::try_from(slot).unwrap());
            out.extend_from_slice(&[0u8; 10]);
            lp_ascii(&mut out, key);
            lp_ascii(&mut out, &format!("{key} label"));
            out.push(1);
            lp_ascii(&mut out, &format!("{key}UnitSystemName"));
            lp_ascii(&mut out, SYSTEM_NAMESPACE);
            out.extend_from_slice(&[0u8; 4]);
            out.extend_from_slice(&UNIT_ENTRY_COUNT.to_le_bytes());
            for offset in 0..ENTRIES.len() {
                reference(&mut out, entry_base(slot) + u32::try_from(offset).unwrap());
            }
        }
        for (slot, length) in lengths.iter().enumerate() {
            for (offset, entry) in ENTRIES.iter().enumerate() {
                header(&mut out, entry_base(slot) + u32::try_from(offset).unwrap());
                out.extend_from_slice(&[0u8; 10]);
                lp_ascii(&mut out, entry);
                lp_ascii(&mut out, &format!("{entry} label"));
                out.push(1);
                lp_ascii(&mut out, &format!("{}Name", lower_camel(entry)));
                lp_ascii(&mut out, ENTRY_NAMESPACE);
                out.extend_from_slice(&[0u8; 4]);
                lp_utf16(
                    &mut out,
                    if *entry == "ModelingLength" {
                        length
                    } else {
                        "unit"
                    },
                );
            }
        }
        out
    }

    fn lower_camel(value: &str) -> String {
        let mut chars = value.chars();
        chars
            .next()
            .map(|first| first.to_ascii_lowercase().to_string() + chars.as_str())
            .unwrap_or_default()
    }

    #[test]
    fn reads_every_stored_length_unit_name_from_the_custom_system() {
        for unit in LENGTH_UNIT_NAMES {
            let bytes = stream(["centimeter", "millimeter", "meter", "inch", "foot", unit]);
            assert_eq!(
                decode_modeling_length_unit(&bytes).as_deref(),
                Some(unit),
                "expected the Custom system's {unit}"
            );
        }
    }

    #[test]
    fn preset_systems_do_not_supply_the_document_unit() {
        // Every preset holds a different fixed name; only `Custom` carries the
        // document's active setting.
        let bytes = stream(["centimeter", "millimeter", "meter", "foot", "foot", "inch"]);
        assert_eq!(decode_modeling_length_unit(&bytes).as_deref(), Some("inch"));
    }

    #[test]
    fn a_name_outside_the_stored_set_is_rejected() {
        let bytes = stream([
            "centimeter",
            "millimeter",
            "meter",
            "inch",
            "foot",
            "furlong",
        ]);
        assert_eq!(decode_modeling_length_unit(&bytes), None);
    }

    #[test]
    fn a_stream_without_the_collection_yields_no_unit() {
        let mut bytes = Vec::new();
        header(&mut bytes, 1);
        lp_ascii(&mut bytes, "BodiesRoot");
        assert_eq!(decode_modeling_length_unit(&bytes), None);
    }

    /// Append an `AssetSettings` record at `record` that references the
    /// unit-system record `system`, and the record `system` with key `key`.
    /// Returns the offset of the settings record.
    fn append_settings(out: &mut Vec<u8>, record: u32, system: u32, key: &str) -> usize {
        use crate::layout::base_feature_asset_settings as settings;
        let settings_at = out.len();
        out.extend_from_slice(&settings::TEMPLATE);
        let mut settings_header = Vec::new();
        header(&mut settings_header, record);
        out[settings_at..settings_at + settings_header.len()].copy_from_slice(&settings_header);
        let mut slot = Vec::new();
        reference(&mut slot, system);
        out[settings_at + settings::UNIT_SYSTEM..settings_at + settings::UNIT_SYSTEM + slot.len()]
            .copy_from_slice(&slot);
        header(out, system);
        out.extend_from_slice(&[0u8; 10]);
        lp_ascii(out, key);
        lp_ascii(out, &format!("{key} label"));
        out.push(1);
        lp_ascii(out, &format!("{key}UnitSystemName"));
        lp_ascii(out, SYSTEM_NAMESPACE);
        settings_at
    }

    /// A stream whose collection holds `custom` in the `Custom` system,
    /// followed by an `AssetSettings` record at `settings_record` that
    /// references the `preset` system record 30.
    fn settings_stream(custom: &str, settings_record: u32, preset: &str) -> (Vec<u8>, usize) {
        let mut out = stream(["centimeter", "millimeter", "meter", "inch", "foot", custom]);
        let settings_at = append_settings(&mut out, settings_record, 30, preset);
        (out, settings_at)
    }

    fn read(unit: &str, assumption: Option<UnitAssumption>) -> LengthUnitRead {
        LengthUnitRead {
            unit: unit.to_owned(),
            assumption,
            prefix_assumed: false,
        }
    }

    const COLLECTION: Option<UnitAssumption> = Some(UnitAssumption::CollectionCustom);

    fn unit_read(bytes: &[u8], registration: AssetSettingsRegistration) -> Option<LengthUnitRead> {
        stream_length_unit(bytes, &IndexedRecordOffsets::build(bytes), registration)
    }

    #[test]
    fn the_registered_settings_record_names_the_preset_unit() {
        let (bytes, _) = settings_stream("millimeter", 4, "InchImperial");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("inch", None))
        );
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Unregistered),
            Some(read("millimeter", COLLECTION))
        );
    }

    #[test]
    fn the_registered_record_comes_before_record_zero() {
        let (mut bytes, _) = settings_stream("millimeter", 4, "InchImperial");
        append_settings(&mut bytes, 0, 31, "Imperial");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("inch", None))
        );
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Unregistered),
            Some(read("foot", None))
        );
    }

    #[test]
    fn record_zero_settings_keep_the_record_zero_rule() {
        let (bytes, _) = settings_stream("millimeter", 0, "Imperial");
        for registration in [
            AssetSettingsRegistration::Record(0),
            AssetSettingsRegistration::Unregistered,
        ] {
            assert_eq!(unit_read(&bytes, registration), Some(read("foot", None)));
        }
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("foot", Some(UnitAssumption::RecordZero { record: 4 })))
        );
    }

    #[test]
    fn an_unreadable_registered_custom_system_falls_back_to_record_zero() {
        let (mut bytes, _) = settings_stream("furlong", 4, CUSTOM_SYSTEM);
        append_settings(&mut bytes, 0, 31, "MmMKS");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read(
                "millimeter",
                Some(UnitAssumption::RecordZero { record: 4 })
            ))
        );
    }

    #[test]
    fn a_custom_system_without_a_readable_entry_assumes_the_collection_unit() {
        let (bytes, _) = settings_stream("centimeter", 4, CUSTOM_SYSTEM);
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("centimeter", COLLECTION))
        );
    }

    #[test]
    fn a_registered_record_without_the_settings_key_states_no_preset() {
        use crate::layout::base_feature_asset_settings as settings;
        let (mut bytes, settings_at) = settings_stream("millimeter", 4, "InchImperial");
        bytes[settings_at + settings::KEY + 4] ^= 0xFF;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("millimeter", COLLECTION))
        );
    }

    /// `settings_stream` whose referenced `Custom` system record 30 stores
    /// ten zero bytes after its header and its nineteen entries, the
    /// `ModelingLength` entry naming `referenced` and the `Length` entry
    /// naming `length`.
    fn referenced_custom_stream(collection: &str, referenced: &str, length: &str) -> Vec<u8> {
        let (mut out, _) = settings_stream(collection, 4, CUSTOM_SYSTEM);
        let entry_base = 40;
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&UNIT_ENTRY_COUNT.to_le_bytes());
        for offset in 0..ENTRIES.len() {
            reference(&mut out, entry_base + u32::try_from(offset).unwrap());
        }
        for (offset, entry) in ENTRIES.iter().enumerate() {
            header(&mut out, entry_base + u32::try_from(offset).unwrap());
            out.extend_from_slice(&[0u8; 10]);
            lp_ascii(&mut out, entry);
            lp_ascii(&mut out, &format!("{entry} label"));
            out.push(1);
            lp_ascii(&mut out, &format!("{}Name", lower_camel(entry)));
            lp_ascii(&mut out, ENTRY_NAMESPACE);
            out.extend_from_slice(&[0u8; 4]);
            lp_utf16(
                &mut out,
                match *entry {
                    "ModelingLength" => referenced,
                    "Length" => length,
                    _ => "unit",
                },
            );
        }
        out
    }

    #[test]
    fn a_referenced_custom_system_states_its_own_unit() {
        let bytes = referenced_custom_stream("millimeter", "inch", "centimeter");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("inch", None))
        );
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Unregistered),
            Some(read("millimeter", COLLECTION))
        );
    }

    #[test]
    fn a_referenced_custom_system_without_a_readable_entry_assumes_the_collection_unit() {
        let bytes = referenced_custom_stream("millimeter", "yard", "unit");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("millimeter", COLLECTION))
        );
    }

    /// `bytes` with the ten zero bytes after the header of `record` removed,
    /// so that its key follows the header.
    fn without_zero_prefix(bytes: &[u8], record: u32) -> Vec<u8> {
        let at = IndexedRecordOffsets::build(bytes).offsets(record)[0];
        let mut out = bytes.to_vec();
        out.drain(at + 11..at + 21);
        out
    }

    #[test]
    fn a_referenced_custom_record_with_its_key_after_the_header_falls_back_to_the_collection_unit()
    {
        let bytes =
            without_zero_prefix(&referenced_custom_stream("millimeter", "inch", "unit"), 30);
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("millimeter", COLLECTION))
        );
    }

    #[test]
    fn a_stream_without_settings_assumes_the_custom_unit() {
        let bytes = stream(["centimeter", "millimeter", "meter", "inch", "foot", "meter"]);
        for registration in [
            AssetSettingsRegistration::Unregistered,
            AssetSettingsRegistration::Record(0),
            AssetSettingsRegistration::Record(4),
        ] {
            assert_eq!(
                unit_read(&bytes, registration),
                Some(read("meter", COLLECTION))
            );
        }
    }

    #[test]
    fn a_settings_record_that_references_an_unknown_system_assumes_the_custom_unit() {
        let (bytes, _) = settings_stream("inch", 4, "Survey");
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("inch", COLLECTION))
        );
    }

    #[test]
    fn each_assumption_charges_its_own_loss() {
        assert_eq!(assumption_note(&read("inch", None)), None);
        let zero = assumption_note(&read(
            "foot",
            Some(UnitAssumption::RecordZero { record: 4 }),
        ))
        .unwrap();
        assert_eq!(
            zero.code,
            F3dLossCode::SettingsLengthUnitRecordZeroAssumed.kind()
        );
        assert_eq!(
            zero.message,
            "record 4, which the type table registers as AssetSettings, names no unit system \
             whose display length unit the decoder reads; assume record 0, which names `foot`, \
             states the display length unit"
        );
        let custom = assumption_note(&read("meter", COLLECTION)).unwrap();
        assert_eq!(
            custom.code,
            F3dLossCode::SettingsLengthUnitCustomAssumed.kind()
        );
        assert_eq!(
            custom.message,
            "no AssetSettings record that the decoder reads names a unit system whose display \
             length unit it reads; assume the modelingLengthName `meter` of the Custom system of \
             the UnitSystems collection is the display length unit"
        );
    }

    /// An archive whose Design stream is `bulk`, without a type table row for
    /// `AssetSettings`.
    fn archive(bulk: &[u8]) -> Vec<u8> {
        use std::io::{Cursor, Write};
        let meta = crate::test_support::streams_fixture::design_metastream(&[]);
        let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(
            "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat",
            stored,
        )
        .unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file(
            "FusionAssetName[Active]/FusionDesignSegmentType1/MetaStream.dat",
            stored,
        )
        .unwrap();
        zip.write_all(&meta).unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// The root length unit and the losses that stating it charges.
    fn stated(bulk: &[u8]) -> (Option<UnitSymbol>, Vec<LossNote>) {
        crate::test_support::zip_fixture::with_scan(&archive(bulk), |scan| {
            let mut ir = cadmpeg_ir::CadIr::empty();
            cadmpeg_ir::examples::add_document_root(&mut ir);
            let mut losses = Vec::new();
            state_document_units(scan, &mut ir, &mut losses);
            let root = ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.is_root())
                .unwrap();
            (root.units.as_ref().map(|units| units.length), losses)
        })
    }

    #[test]
    fn a_document_whose_settings_name_the_unit_charges_no_loss() {
        let (bytes, _) = settings_stream("millimeter", 0, "InchImperial");
        let (unit, losses) = stated(&bytes);
        assert_eq!(unit, Some(UnitSymbol::In));
        assert!(losses.is_empty(), "{losses:?}");
    }

    #[test]
    fn a_record_zero_preset_without_its_zero_prefix_states_the_unit_with_the_prefix_loss() {
        let (mut bytes, _) = settings_stream("meter", 0, "InchImperial");
        let system_at = IndexedRecordOffsets::build(&bytes).offsets(30)[0];
        bytes[system_at + 20] = 1;
        let (unit, losses) = stated(&bytes);
        assert_eq!(unit, Some(UnitSymbol::In));
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::SettingsLengthUnitPrefixAssumed.kind()]
        );
    }

    #[test]
    fn a_conforming_collection_without_settings_states_its_custom_unit_with_the_loss() {
        let bytes = stream(["centimeter", "millimeter", "meter", "inch", "foot", "meter"]);
        let (unit, losses) = stated(&bytes);
        assert_eq!(unit, Some(UnitSymbol::M));
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::SettingsLengthUnitCustomAssumed.kind()]
        );
    }

    #[test]
    fn a_referenced_custom_record_with_a_nonzero_prefix_byte_falls_back_to_the_collection_unit() {
        let mut bytes = referenced_custom_stream("millimeter", "inch", "unit");
        let system_at = IndexedRecordOffsets::build(&bytes).offsets(30)[0];
        bytes[system_at + 20] = 1;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("millimeter", COLLECTION))
        );
    }

    #[test]
    fn every_preset_system_names_its_fixed_unit() {
        for (key, unit) in [
            ("CmMKS", "centimeter"),
            ("MmMKS", "millimeter"),
            ("MMKS", "meter"),
            ("InchImperial", "inch"),
            ("Imperial", "foot"),
        ] {
            let (bytes, _) = settings_stream("furlong", 4, key);
            assert_eq!(
                unit_read(&bytes, AssetSettingsRegistration::Record(4)),
                Some(read(unit, None)),
                "{key}"
            );
        }
    }

    #[test]
    fn a_typed_unit_system_reference_names_its_preset_unit() {
        use crate::layout::base_feature_asset_settings as settings;
        let (mut bytes, settings_at) = settings_stream("meter", 4, "InchImperial");
        let mut typed = vec![1];
        typed.extend_from_slice(&30u64.to_le_bytes());
        lp_ascii(&mut typed, "21086CE0-C398-4b1b-9CD6-86F092429833");
        typed.extend_from_slice(&[0, 0]);
        let at = settings_at + settings::UNIT_SYSTEM;
        bytes[at..at + typed.len()].copy_from_slice(&typed);
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("inch", None))
        );
    }

    #[test]
    fn a_registered_preset_record_with_a_nonzero_prefix_byte_gives_no_unit_from_it() {
        let (mut bytes, _) = settings_stream("meter", 4, "InchImperial");
        let system_at = IndexedRecordOffsets::build(&bytes).offsets(30)[0];
        bytes[system_at + 20] = 1;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("meter", COLLECTION))
        );
        let (mut bytes, _) = settings_stream("meter", 0, "InchImperial");
        let system_at = IndexedRecordOffsets::build(&bytes).offsets(30)[0];
        bytes[system_at + 20] = 1;
        let stated = unit_read(&bytes, AssetSettingsRegistration::Unregistered).unwrap();
        assert_eq!(
            stated,
            LengthUnitRead {
                prefix_assumed: true,
                ..read("inch", None)
            }
        );
        assert_eq!(
            prefix_note(&stated).unwrap().message,
            "the preset unit-system record that record 0 names does not hold ten zero bytes \
             after its header; assume it names the display length unit `inch`"
        );
        assert_eq!(prefix_note(&read("inch", None)), None);
    }

    #[test]
    fn a_typed_reference_in_record_zero_needs_the_zero_prefix() {
        use crate::layout::base_feature_asset_settings as settings;
        let (mut bytes, settings_at) = settings_stream("meter", 0, "InchImperial");
        let mut typed = vec![1];
        typed.extend_from_slice(&30u64.to_le_bytes());
        lp_ascii(&mut typed, UNIT_SYSTEM_TYPE_GUID);
        typed.extend_from_slice(&[0, 0]);
        let at = settings_at + settings::UNIT_SYSTEM;
        bytes[at..at + typed.len()].copy_from_slice(&typed);
        let system_at = IndexedRecordOffsets::build(&bytes).offsets(30)[0];
        bytes[system_at + 20] = 1;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Unregistered),
            Some(read("meter", COLLECTION))
        );
    }

    #[test]
    fn a_typed_reference_of_another_type_gives_no_unit_from_its_record() {
        use crate::layout::base_feature_asset_settings as settings;
        let (mut bytes, settings_at) = settings_stream("meter", 4, "InchImperial");
        let mut typed = vec![1];
        typed.extend_from_slice(&30u64.to_le_bytes());
        lp_ascii(&mut typed, "23FD63FB-4EBE-4c85-A42B-5D9809AA3499");
        typed.extend_from_slice(&[0, 0]);
        let at = settings_at + settings::UNIT_SYSTEM;
        bytes[at..at + typed.len()].copy_from_slice(&typed);
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("meter", COLLECTION))
        );
    }

    #[test]
    fn a_modeling_length_entry_with_a_nonzero_prefix_byte_gives_no_custom_unit() {
        let mut bytes = referenced_custom_stream("millimeter", "inch", "unit");
        let entry_at = IndexedRecordOffsets::build(&bytes).offsets(40 + 17)[0];
        bytes[entry_at + 20] = 1;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("millimeter", COLLECTION))
        );
    }

    #[test]
    fn a_unit_system_slot_of_neither_reference_form_gives_no_unit_from_its_record() {
        use crate::layout::base_feature_asset_settings as settings;
        let (mut bytes, settings_at) = settings_stream("meter", 4, "InchImperial");
        bytes[settings_at + settings::UNIT_SYSTEM] = 2;
        assert_eq!(
            unit_read(&bytes, AssetSettingsRegistration::Record(4)),
            Some(read("meter", COLLECTION))
        );
    }

    #[test]
    fn a_collection_custom_record_with_a_nonzero_prefix_byte_yields_no_unit() {
        let mut bytes = stream(["centimeter", "millimeter", "meter", "inch", "foot", "inch"]);
        let custom_at = IndexedRecordOffsets::build(&bytes).offsets(15)[0];
        bytes[custom_at + 20] = 1;
        assert_eq!(decode_modeling_length_unit(&bytes), None);
    }

    #[test]
    fn a_collection_custom_record_with_its_key_after_the_header_yields_no_unit() {
        let bytes = without_zero_prefix(
            &stream(["centimeter", "millimeter", "meter", "inch", "foot", "inch"]),
            15,
        );
        assert_eq!(decode_modeling_length_unit(&bytes), None);
    }

    #[test]
    fn a_truncated_collection_yields_no_unit() {
        let full = stream(["centimeter", "millimeter", "meter", "inch", "foot", "inch"]);
        let truncated = &full[..full.len() / 2];
        assert_eq!(decode_modeling_length_unit(truncated), None);
    }
}
