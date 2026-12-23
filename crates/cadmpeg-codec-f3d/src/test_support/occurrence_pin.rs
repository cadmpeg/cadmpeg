// SPDX-License-Identifier: Apache-2.0
//! The records of an occurrence pin (f3d.md §3.1, "Occurrence pins").

use crate::records::entity_header::PIN_TYPE_GUID;
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::test_support::assembly_fixture::{redirections_json, XREF_ROLE};
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::timeline_fixture::{append_timeline, TIMELINE_TYPE};
use crate::test_support::{
    legacy_attributed_external_placement, lp_ascii, lp_utf16, push_reference_u64,
};

/// The record index of the pin. Its other records follow it.
pub(crate) const PIN: u64 = 900;
/// The key of the occurrence that [`f3d_with_pin_into_linked_design`] places.
pub(crate) const LINKED_OCCURRENCE_KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";
/// The record of that occurrence.
const LINKED_OCCURRENCE: u64 = 10;
const LOCATOR: u64 = 901;
const PATH: u64 = 902;
const WRAPPER: u64 = 903;
const RESULTS: u64 = 904;
const TIMESTAMPS: u64 = 905;
const COMPANION: u64 = 906;

/// Bytes of an extension of zero and of one that a zero u32 follows.
#[derive(Clone, Copy)]
pub(crate) enum Extension {
    Null,
    Counted,
}

/// A pin and its state.
#[derive(Clone, Copy)]
pub(crate) struct Pin {
    pub(crate) keys: &'static [&'static str],
    pub(crate) state: PinState,
}

/// The state that the item tail of a pin stores.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinState {
    Active,
    Suppressed,
    RolledBack,
    /// The pin has no item tail.
    Unread,
}

/// One record: its type, its type version, its index, and its bytes after the
/// class tag.
pub(crate) type PinRecord = (&'static str, u32, u64, Vec<u8>);

fn body(index: u64, zeros: usize) -> Vec<u8> {
    let mut bytes = index.to_le_bytes().to_vec();
    bytes.extend(std::iter::repeat_n(0, zeros));
    bytes
}

fn pin_record(pin: Pin, extension: Extension) -> Vec<u8> {
    let mut bytes = body(PIN, 5);
    match extension {
        Extension::Null => bytes.push(0),
        Extension::Counted => bytes.extend_from_slice(&[1, 0, 0, 0, 0]),
    }
    bytes.push(1);
    push_reference_u64(&mut bytes, LOCATOR);
    lp_utf16(&mut bytes, "Pin");
    if pin.state == PinState::Unread {
        return bytes;
    }
    let suppressed = u8::from(pin.state == PinState::Suppressed);
    let rolled_back = u8::from(pin.state == PinState::RolledBack);
    bytes.extend_from_slice(&[0, suppressed, 0]);
    push_reference_u64(&mut bytes, RESULTS);
    bytes.push(0);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&260_u32.to_le_bytes());
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    bytes.extend_from_slice(&260_u32.to_le_bytes());
    push_reference_u64(&mut bytes, COMPANION);
    bytes.push(1);
    bytes.extend_from_slice(&[suppressed, rolled_back]);
    push_reference_u64(&mut bytes, TIMESTAMPS);
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// The locator of type version 3 (62 bytes) or 5 (87 bytes).
fn locator(version: u32) -> Vec<u8> {
    let mut bytes = if version == 3 {
        let mut bytes = body(LOCATOR, 6);
        push_reference_u64(&mut bytes, 1207);
        bytes
    } else {
        let mut bytes = body(LOCATOR, 24);
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 14]);
        bytes
    };
    bytes.extend_from_slice(&[1, 0]);
    push_reference_u64(&mut bytes, PIN);
    push_reference_u64(&mut bytes, WRAPPER);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn path(keys: &[&str]) -> Vec<u8> {
    let mut bytes = body(PATH, 6);
    bytes.extend_from_slice(&u32::try_from(keys.len()).unwrap().to_le_bytes());
    for key in keys {
        lp_utf16(&mut bytes, key);
    }
    for pair in 0..2 {
        for identity in 0..2 {
            lp_utf16(
                &mut bytes,
                &format!("00000000-0000-4000-9000-{:012}", pair * 2 + identity),
            );
        }
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

fn wrapper() -> Vec<u8> {
    let mut bytes = body(WRAPPER, 6);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut bytes, PATH);
    bytes
}

/// The records of `pin`, the pin first.
pub(crate) fn records(pin: Pin, extension: Extension, locator_version: u32) -> Vec<PinRecord> {
    vec![
        (PIN_TYPE_GUID, 1, PIN, pin_record(pin, extension)),
        (
            "2E3AC990-483D-4A55-8662-C064B976A957",
            locator_version,
            LOCATOR,
            locator(locator_version),
        ),
        (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4, PATH, path(pin.keys)),
        (
            "FF415D89-A1DB-44AC-B824-E9A772B86ED4",
            1,
            WRAPPER,
            wrapper(),
        ),
        (
            "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
            0,
            RESULTS,
            body(RESULTS, 8),
        ),
        (
            "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
            1,
            TIMESTAMPS,
            body(TIMESTAMPS, 8),
        ),
        (
            "5FBE538E-139B-46D4-BCAF-CC796D1E1F78",
            0,
            COMPANION,
            body(COMPANION, 8),
        ),
    ]
}

/// The bytes of a record with the class tag `tag`.
pub(crate) fn tagged(tag: usize, bytes: &[u8]) -> Vec<u8> {
    let mut record = Vec::new();
    lp_ascii(&mut record, &tag.to_string());
    record.extend_from_slice(bytes);
    record
}

/// The design `root.f3d`, whose one occurrence places the design `target` and
/// whose timeline holds `pin`.
pub(crate) fn f3d_with_pin_into_linked_design(target: &str, pin: Pin) -> Vec<u8> {
    let mut bulk = legacy_attributed_external_placement(XREF_ROLE, false, None);
    bulk[4..7].copy_from_slice(b"256");
    let mut offsets = vec![(LINKED_OCCURRENCE, 0)];
    let mut types = vec![(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        "",
        2,
        "Component",
        &[LINKED_OCCURRENCE][..],
    )];
    let pin_records = records(pin, Extension::Null, 5);
    for (type_guid, version, index, bytes) in &pin_records {
        offsets.push((*index, u64::try_from(bulk.len()).expect("record offset")));
        bulk.extend_from_slice(&tagged(256 + types.len(), bytes));
        types.push((
            *type_guid,
            "",
            *version,
            "Fusion",
            std::slice::from_ref(index),
        ));
    }
    append_timeline(&mut bulk, &mut offsets, types.len(), PIN);
    types.push(TIMELINE_TYPE);
    let document = br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut properties = u32::try_from(document.len())
        .expect("properties length")
        .to_le_bytes()
        .to_vec();
    properties.extend_from_slice(document);
    f3d_with_breps_design_and_assets(
        &[],
        &bulk,
        &design_metastream_with_records(&types, &offsets),
        &[
            ("Properties.dat", &properties),
            (
                "RedirectionsStream.dat",
                redirections_json("root.f3d", &[(target, XREF_ROLE)]).as_bytes(),
            ),
        ],
    )
}
