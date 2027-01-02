// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts for NX assembly placement frames and their neutral
//! occurrences.

use crate::test_support::decode_prt;
use crate::test_support::nx_arena;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, Storage};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Turn;
use cadmpeg_ir::ExternalDocument;
use serde_json::Value;

use crate::loss::NxLossCode;
use crate::test_support::test_om::offset_only_indexed_om_section;
use crate::test_support::test_prt::prt_with_named_payloads;

const FRAME_UUID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const PROTOTYPE: &str = "pin";

fn append_fastload_string(bytes: &mut Vec<u8>, tag: u8, value: &str) {
    bytes.push(tag);
    bytes.push(u8::try_from(value.len() + 2).unwrap());
    bytes.extend(value.as_bytes());
    bytes.push(0);
}

fn fastload_structure_with_two_same_prototype_uses(uuid: &str) -> Vec<u8> {
    let mut bytes = vec![1, 2, 0x42, 0];
    bytes.extend([1, 2]);
    append_fastload_string(&mut bytes, 4, "MODEL");
    bytes.extend([1, 3, 0, 0, 1, 3, b'9', b'9']);
    bytes.extend([1, 2, 0xff, 0xff, 0xff, 0xff, 1, 2]);
    append_fastload_string(&mut bytes, 4, PROTOTYPE);
    bytes.extend([1, 3, 1, 1]);
    bytes.extend([1, 2, 3, 38]);
    bytes.extend(uuid.as_bytes());
    bytes.push(0);
    bytes.extend([1, 3, 1, 1]);

    let mut structure = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    structure.extend(u32::try_from(bytes.len()).unwrap().to_be_bytes());
    structure.extend(bytes);
    structure
}

/// Eight-byte placement atom: the big-endian binary64 of `4 * value` with
/// `0x10` subtracted from its first byte.
fn placement_atom(value: f64) -> Vec<u8> {
    let mut atom = (4.0 * value).to_be_bytes().to_vec();
    atom[0] -= 0x10;
    atom
}

fn placement_with_translation(uuid: &str, translation: [f64; 3]) -> Vec<u8> {
    let mut rows = Vec::new();
    for (row, value) in translation.into_iter().enumerate() {
        for column in 0..3 {
            rows.push(u8::from(row == column));
        }
        rows.extend(placement_atom(value));
    }
    placement_with_rows(uuid, &rows)
}

fn placement_with_rows(uuid: &str, rows: &[u8]) -> Vec<u8> {
    let mut frame = crate::layout::assembly_placement_prefix::MAGIC_VALUE.to_vec();
    frame.extend(rows);
    frame.extend([0, 0, 0, 1, 1, 0xf0, 0, 0, 0]);
    append_fastload_string(&mut frame, 3, "instance");
    append_fastload_string(&mut frame, 3, uuid);
    frame
}

fn decode(file: Vec<u8>) -> DecodeResult {
    decode_prt(file)
}

fn has_loss(result: &DecodeResult, code: NxLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn component_occurrences(result: &DecodeResult) -> Vec<&Occurrence> {
    result.ir().model.occurrences.iter().collect()
}

fn prototype_document<'r>(
    result: &'r DecodeResult,
    occurrence: &Occurrence,
) -> &'r ExternalDocument {
    let definition = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)
        .expect("prototype definition");
    match &definition.storage {
        Storage::External(document) => document,
        other => panic!("prototype storage {other:?} names no document"),
    }
}

fn native_counts(result: &DecodeResult) -> (usize, usize) {
    let placements: Vec<Value> = nx_arena(result.ir(), "assembly_placements");
    let uses: Vec<Value> = nx_arena(result.ir(), "fast_load_component_occurrences");
    (placements.len(), uses.len())
}

fn two_placement_file(om_section: Option<Vec<u8>>, placement_count: usize) -> Vec<u8> {
    let mut part = om_section.unwrap_or_default();
    for index in 0..placement_count {
        let offset = f64::from(u32::try_from(index).unwrap());
        part.extend(placement_with_translation(
            FRAME_UUID,
            [12.5 + offset, -3.25, 40.0],
        ));
    }
    file_with_part(part)
}

fn file_with_part(part: Vec<u8>) -> Vec<u8> {
    prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_two_same_prototype_uses(FRAME_UUID),
        ),
    ])
}

#[test]
fn a_frame_rotation_within_the_limit_gives_a_rigid_occurrence() {
    const HALF: [u8; 4] = [0x50, 0, 0, 0];
    const MINUS_HALF: [u8; 4] = [0xd0, 0, 0, 0];
    const COSINE: [u8; 4] = [0x50, 0x0b, 0xb6, 0xb6];
    let rows = [
        &COSINE[..],
        &MINUS_HALF,
        &[0, 0],
        &HALF,
        &COSINE,
        &[0, 0],
        &[0, 0, 1, 0],
    ]
    .concat();
    let mut part = offset_only_indexed_om_section();
    for _ in 0..2 {
        part.extend(placement_with_rows(FRAME_UUID, &rows));
    }
    let result = decode(file_with_part(part));

    let exact = Turn::new(UnitVector3::Z_AXIS, std::f64::consts::FRAC_PI_6)
        .transform(Point3::new(0.0, 0.0, 0.0))
        .expect("a rotation");
    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 2);
    for occurrence in occurrences {
        let placement = occurrence.transform.expect("a placement");
        assert!(placement.is_proper_rigid());
        assert!(placement.agrees_with(exact.into(), 0.0, 5.0e-5));
    }
}

#[test]
fn millimeter_part_emits_placements_of_a_single_prototype_uuid_group() {
    let result = decode(two_placement_file(
        Some(offset_only_indexed_om_section()),
        2,
    ));

    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 2);
    for (ordinal, occurrence) in occurrences.iter().enumerate() {
        assert_eq!(occurrence.name.as_deref(), Some(PROTOTYPE));
        assert_eq!(
            prototype_document(&result, occurrence),
            &ExternalDocument::default()
        );
        let rows = occurrence.transform.unwrap().affine_rows();
        let x = 12.5 + f64::from(u32::try_from(ordinal).unwrap());
        assert!((rows[0][3] - x).abs() < 1e-12);
        assert!((rows[1][3] + 3.25).abs() < 1e-12);
        assert!((rows[2][3] - 40.0).abs() < 1e-12);
        assert!((rows[0][0] - 1.0).abs() < 1e-12);
    }
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementUnitFromExpressions
    ));
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyExternalDocumentUnresolved
    ));
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementParentAssumed
    ));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
}

#[test]
fn part_without_length_expressions_emits_millimeter_placements_by_assumption() {
    let result = decode(two_placement_file(None, 2));

    assert_eq!(component_occurrences(&result).len(), 2);
    assert_eq!(native_counts(&result), (2, 2));
    assert!(has_loss(&result, NxLossCode::AssemblyPlacementUnitAssumed));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementUnitFromExpressions
    ));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementParentAssumed
    ));
}

#[test]
fn inch_part_emits_placements_scaled_to_millimeters() {
    let mut part =
        crate::test_support::test_om::global_variable_expressions(&[b"(Number [in]) p1: 1.0; "]);
    part.extend(referenced_placement(2, [2.0, 0.0, 0.0], &[1]));
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&["a.prt"], &[]),
        ),
    ]);
    let result = decode(file);

    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 1);
    let x = occurrences[0].transform.unwrap().affine_rows()[0][3];
    assert!((x - 50.8).abs() < 1e-9, "expected 50.8 mm, got {x}");
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementUnitFromExpressions
    ));
}

#[test]
fn mirrored_placement_frame_without_roster_records_a_loss() {
    let mut part = crate::layout::assembly_placement_prefix::MAGIC_VALUE.to_vec();
    // Row 0 has -1.0 (0x81) on the X axis -> determinant -1 (reflection).
    part.extend([0x81, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
    part.extend([0x3f, 0xf0, 2, 0x41, 0xff]);
    append_fastload_string(&mut part, 3, " inherited");
    append_fastload_string(&mut part, 3, "host.GenuineInt.1.0.2.3");
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", part)]);
    let result = decode(file);

    assert!(component_occurrences(&result).is_empty());
    assert!(
        has_loss(&result, NxLossCode::AssemblyPlacementFrameUnresolved),
        "expected AssemblyPlacementFrameUnresolved, got {:?}",
        result.report().losses
    );
}

#[test]
fn non_positive_weight_placement_frame_records_a_loss() {
    let part = referenced_placement(2, [2.0, 0.0, 0.0], &[0]);
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", part)]);
    let result = decode(file);

    assert!(component_occurrences(&result).is_empty());
    assert!(
        has_loss(&result, NxLossCode::AssemblyPlacementFrameUnresolved),
        "expected AssemblyPlacementFrameUnresolved, got {:?}",
        result.report().losses
    );
}

fn referenced_placement(reference: u8, translation: [f64; 3], weight: &[u8]) -> Vec<u8> {
    identified_placement(reference, translation, weight, "host.GenuineInt.1.0.2.3")
}

fn identified_placement(
    reference: u8,
    translation: [f64; 3],
    weight: &[u8],
    identity: &str,
) -> Vec<u8> {
    let mut frame = crate::layout::assembly_placement_prefix::MAGIC_VALUE.to_vec();
    for (row, value) in translation.into_iter().enumerate() {
        for column in 0..3 {
            frame.push(u8::from(row == column));
        }
        if value == 0.0 {
            frame.push(0);
        } else {
            frame.extend(placement_atom(value));
        }
    }
    frame.extend([0, 0, 0]);
    frame.extend(weight);
    frame.extend([0x3f, 0xf0, reference, 0x41, 0xff]);
    append_fastload_string(&mut frame, 3, " inherited");
    append_fastload_string(&mut frame, 3, identity);
    frame
}

fn fastload_structure_with_one_use(identity: &str, prototype: &str) -> Vec<u8> {
    let mut bytes = vec![1, 2, 0x42, 0];
    bytes.extend([1, 2]);
    append_fastload_string(&mut bytes, 4, "MODEL");
    bytes.extend([1, 3, 0, 0, 1, 2, b'9']);
    bytes.extend([1, 2, 0xff, 0xff, 0xff, 0xff, 1, 2]);
    append_fastload_string(&mut bytes, 4, prototype);
    bytes.extend([1, 2, 1]);
    bytes.extend([1, 2]);
    append_fastload_string(&mut bytes, 3, identity);
    bytes.extend([1, 2, 1]);

    let mut structure = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    structure.extend(u32::try_from(bytes.len()).unwrap().to_be_bytes());
    structure.extend(bytes);
    structure
}

fn roster_and_order_file(children: &[&str]) -> Vec<u8> {
    let mut part = identified_placement(4, [1.0, 0.0, 0.0], &[1], FRAME_UUID);
    part.extend(referenced_placement(6, [5.0, 0.0, 0.0], &[1]));
    prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(children, &[]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_one_use(FRAME_UUID, "a"),
        ),
    ])
}

fn external_children(children: &[&str], restricting: &[usize]) -> Vec<u8> {
    let mut strings = vec!["asm.prt", "O", "dir", "RM", "R"];
    strings.extend(children);
    let entry = |name: u32, code: u32| {
        let mut bytes = vec![1];
        for slot in [name, code, 2, 3] {
            bytes.extend(slot.to_le_bytes());
        }
        bytes.extend([1, 2, 0xe0, 0, 0, 0, 7, 2, 0xc4, 0, 0, 1]);
        bytes
    };
    let mut record = vec![1, 0, 0, 0];
    let entries = children.len() + 1 + restricting.len();
    record.extend(u16::try_from(entries + 1).unwrap().to_be_bytes());
    record.extend(entry(0, 1));
    for index in 0..children.len() {
        record.extend(entry(u32::try_from(index + 5).unwrap(), 1));
    }
    for index in restricting {
        record.extend(entry(u32::try_from(index + 5).unwrap(), 4));
    }
    record.push(1);

    let mut stream = b"EXTREFSTREAM".to_vec();
    stream.extend(3_u32.to_le_bytes());
    stream.extend([0; 9]);
    stream.extend(1_u32.to_le_bytes());
    stream.extend(37_u32.to_le_bytes());
    stream.extend(0_u32.to_le_bytes());
    assert_eq!(stream.len(), 37);
    stream.extend(record);
    stream.push(1);
    stream.extend(u32::try_from(strings.len()).unwrap().to_le_bytes());
    for value in strings {
        stream.extend(u16::try_from(value.len()).unwrap().to_le_bytes());
        stream.extend(value.as_bytes());
    }
    stream
}

fn child_path<'a>(result: &'a DecodeResult, occurrence: &Occurrence) -> Option<&'a str> {
    let definition = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)?;
    match &definition.storage {
        Storage::External(document) => document
            .path
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        _ => None,
    }
}

const INCH_PER_MILLIMETER: f64 = 1.0 / 25.4;

#[test]
fn ascending_part_references_select_the_ordered_children() {
    let weight = placement_atom(INCH_PER_MILLIMETER);
    let mut part = referenced_placement(6, [1.0, 2.0, 3.0], &[1]);
    part.extend(referenced_placement(4, [1.0, 0.0, 0.0], &weight));
    part.extend(referenced_placement(6, [5.0, 0.0, 0.0], &[1]));
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&["b.prt", "a.prt"], &[]),
        ),
    ]);
    let result = decode(file);

    let mut placed = component_occurrences(&result)
        .into_iter()
        .map(|occurrence| {
            let rows = occurrence.transform.unwrap().affine_rows();
            (
                child_path(&result, occurrence),
                rows[0][3],
                occurrence.name.clone(),
            )
        })
        .collect::<Vec<_>>();
    placed.sort_by(|left, right| left.1.total_cmp(&right.1));
    assert_eq!(placed.len(), 3);
    assert_eq!(placed[0].0, Some("a.prt"));
    assert!((placed[0].1 - 1.0).abs() < 1e-12);
    assert_eq!(placed[1].0, Some("a.prt"));
    assert!((placed[2].1 - 25.4).abs() < 1e-9);
    assert_eq!(placed[2].0, Some("b.prt"));
    assert!(placed.iter().all(|(_, _, name)| name.is_none()));
    assert!(has_loss(&result, NxLossCode::AssemblyPlacementUnitAssumed));
    assert_eq!(
        cadmpeg_test_support::losses::charged_kind(
            &result.report().losses,
            &NxLossCode::AssemblyPlacementPrototypeOrderAssumed.kind()
        )
        .len(),
        3
    );
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
}

#[test]
fn persistent_roster_identity_selects_the_child_of_its_placement() {
    let result = decode(prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            referenced_placement(4, [1.0, 0.0, 0.0], &[1]),
        ),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&["b.prt", "a.prt"], &[]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_one_use("host.GenuineInt.1.0.2.3", "a"),
        ),
    ]));
    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 1);
    assert_eq!(child_path(&result, occurrences[0]), Some("a.prt"));
}

#[test]
fn part_reference_order_that_contradicts_the_roster_keeps_its_other_children() {
    let result = decode(roster_and_order_file(&["b.prt", "a.prt"]));
    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 2);
    let mut placed = occurrences
        .into_iter()
        .map(|occurrence| {
            let x = occurrence.transform.unwrap().affine_rows()[0][3];
            (x, child_path(&result, occurrence))
        })
        .collect::<Vec<_>>();
    placed.sort_by(|left, right| left.0.total_cmp(&right.0));
    for ((x, child), expected) in placed.into_iter().zip([1.0, 5.0]) {
        assert!((x - expected).abs() < 1e-12);
        assert_eq!(child, Some("a.prt"));
    }
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementOrderContradicted
    ));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));

    let agreeing = decode(roster_and_order_file(&["a.prt", "b.prt"]));
    let mut placed = component_occurrences(&agreeing)
        .into_iter()
        .map(|occurrence| child_path(&agreeing, occurrence))
        .collect::<Vec<_>>();
    placed.sort_unstable();
    assert_eq!(placed, [Some("a.prt"), Some("b.prt")]);
    assert!(!has_loss(
        &agreeing,
        NxLossCode::AssemblyPlacementOrderContradicted
    ));
}

#[test]
fn an_assumed_file_name_is_named_once_on_its_component() {
    let filename = format!("{PROTOTYPE}.prt");
    let mut part = identified_placement(4, [1.0, 0.0, 0.0], &[1], FRAME_UUID);
    part.extend(identified_placement(4, [3.0, 0.0, 0.0], &[1], FRAME_UUID));
    let result = decode(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&[&filename], &[]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_two_same_prototype_uses(FRAME_UUID),
        ),
    ]));
    let shared = component_occurrences(&result)
        .into_iter()
        .filter(|occurrence| child_path(&result, occurrence) == Some(&filename))
        .map(|occurrence| occurrence.prototype.as_str())
        .collect::<Vec<_>>();
    assert_eq!(shared.len(), 2);
    assert_eq!(shared[0], shared[1]);
    let assumed = NxLossCode::AssemblyExternalFilenameAssumed.kind();
    let named = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == assumed)
        .map(|loss| loss.entity.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(named, [Some(shared[0])]);
}

#[test]
fn restricting_entries_select_children_with_an_order_assumption() {
    let mut part = referenced_placement(2, [0.0, 0.0, 0.0], &[1]);
    part.extend(referenced_placement(3, [7.0, 0.0, 0.0], &[1]));
    let children = ["a.prt", "stale.prt", "b.prt"];
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&children, &[0, 2]),
        ),
    ]);
    let result = decode(file);

    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), 2);
    for occurrence in &occurrences {
        let x = occurrence.transform.unwrap().affine_rows()[0][3];
        let expected = if x < 1.0 { "a.prt" } else { "b.prt" };
        assert_eq!(child_path(&result, occurrence), Some(expected));
    }
    let assumed = NxLossCode::AssemblyPlacementPrototypeOrderAssumed.kind();
    let named = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == assumed)
        .map(|loss| loss.entity.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), occurrences.len());
    for occurrence in occurrences {
        assert!(named.contains(&Some(occurrence.id.as_str())));
    }
}

#[test]
fn unequal_reference_and_child_counts_withhold_the_placements() {
    let mut part = referenced_placement(2, [0.0, 0.0, 0.0], &[1]);
    part.extend(referenced_placement(3, [7.0, 0.0, 0.0], &[1]));
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        (
            "/Root/UG_PART/ExternalReferences",
            external_children(&["a.prt"], &[]),
        ),
    ]);
    let result = decode(file);

    assert!(result.ir().model.occurrences.is_empty());
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
}

#[test]
fn unequal_placement_and_use_counts_withhold_the_uuid_group() {
    let result = decode(two_placement_file(
        Some(offset_only_indexed_om_section()),
        1,
    ));

    assert!(result.ir().model.occurrences.is_empty());
    assert_eq!(native_counts(&result), (1, 2));
    assert!(has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
}

struct StepUse {
    child: &'static str,
    translation: [f64; 3],
    z_sign: f64,
}

const fn step_use(child: &'static str, translation: [f64; 3], z_sign: f64) -> StepUse {
    StepUse {
        child,
        translation,
        z_sign,
    }
}

const NUT: &str = "90591A141 HEX NUT.prt";
const CAP_SCREW_SHORT: &str = "91274A118 SHCS.prt";
const CAP_SCREW_LONG: &str = "91274A141 SHCS.prt";
const FLAT_HEAD_SCREW: &str = "91304A112 FHSCS.prt";
const BOX: &str = "NIST mtc crada box.prt";
const COVER: &str = "NIST mtc crada cover.prt";
const PLATE: &str = "NIST mtc crada plate.prt";
const WINDOW: &str = "NIST mtc crada polycarb.prt";

/// Child placements of the NIST MTC assembly STEP twin, which `SolidWorks` wrote
/// with its own child-part frames.
const STEP_USES: [StepUse; 36] = [
    step_use(NUT, [83.35, 22.225, 87.275], 1.0),
    step_use(NUT, [83.35, 79.375, 87.275], 1.0),
    step_use(NUT, [96.35, 65.0875, 87.275], 1.0),
    step_use(NUT, [96.35, 36.5125, 87.275], 1.0),
    step_use(NUT, [61.35, 22.225, 87.275], 1.0),
    step_use(NUT, [39.35, 22.225, 87.275], 1.0),
    step_use(NUT, [26.35, 36.5125, 87.275], 1.0),
    step_use(NUT, [26.35, 65.0875, 87.275], 1.0),
    step_use(NUT, [39.35, 79.375, 87.275], 1.0),
    step_use(NUT, [61.35, 79.375, 87.275], 1.0),
    step_use(CAP_SCREW_SHORT, [146.9, 5.5, 64.0], -1.0),
    step_use(CAP_SCREW_SHORT, [146.9, 96.1, 64.0], -1.0),
    step_use(CAP_SCREW_SHORT, [5.5, 96.1, 64.0], -1.0),
    step_use(CAP_SCREW_SHORT, [5.5, 5.5, 64.0], -1.0),
    step_use(CAP_SCREW_SHORT, [26.35, 36.5125, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [26.35, 65.0875, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [39.35, 79.375, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [61.35, 79.375, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [83.35, 79.375, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [96.35, 65.0875, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [96.35, 36.5125, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [83.35, 22.225, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [61.35, 22.225, 83.05], -1.0),
    step_use(CAP_SCREW_SHORT, [39.35, 22.225, 83.05], -1.0),
    step_use(CAP_SCREW_LONG, [131.680_835, 20.719_164_9, -8.6], -1.0),
    step_use(CAP_SCREW_LONG, [20.719_164_9, 20.719_164_9, -8.6], -1.0),
    step_use(CAP_SCREW_LONG, [131.680_835, 80.880_835_1, -8.6], -1.0),
    step_use(CAP_SCREW_LONG, [20.719_164_9, 80.880_835_1, -8.6], -1.0),
    step_use(FLAT_HEAD_SCREW, [117.930_835, 20.719_164_9, 22.0], 1.0),
    step_use(FLAT_HEAD_SCREW, [117.930_835, 80.879_164_9, 22.0], 1.0),
    step_use(FLAT_HEAD_SCREW, [34.470_835_1, 20.719_164_9, 22.0], 1.0),
    step_use(FLAT_HEAD_SCREW, [34.470_835_1, 80.879_164_9, 22.0], 1.0),
    step_use(BOX, [0.0, 0.0, 0.0], 1.0),
    step_use(COVER, [0.0, 0.0, 70.0], 1.0),
    step_use(PLATE, [16.200_835_1, 15.219_164_9, 17.4], 1.0),
    step_use(WINDOW, [20.85, 16.6875, 88.875], 1.0),
];

fn child_centres(child: &str) -> ([f64; 3], [f64; 3]) {
    match child {
        NUT => ([0.0, 0.0, 1.6], [0.0, 0.0, 0.0]),
        CAP_SCREW_SHORT => ([0.0, 0.0, -4.0], [0.0, 0.0, -8.0]),
        CAP_SCREW_LONG => ([0.0, 0.0, -7.0], [0.0, 0.0, -13.0]),
        FLAT_HEAD_SCREW => ([0.0, 0.0, -5.0], [0.0, 0.0, -5.0]),
        BOX => ([72.2, 46.8, 33.5], [76.2, 50.8, 33.5]),
        COVER => ([76.2, 50.8, 12.525], [76.2, 50.8, 12.525]),
        PLATE => ([35.58, 60.0, 2.5], [60.0, 35.58, 2.5]),
        WINDOW => ([40.5, 34.1, -1.5875], [40.5, 34.1, 1.5875]),
        _ => panic!("child {child} has no STEP twin"),
    }
}

const MTC_CENTRE_TOLERANCE_MM: f64 = 0.06;
const MTC_AXIS_TOLERANCE_RAD: f64 = 0.01;

fn add(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

fn distance(left: [f64; 3], right: [f64; 3]) -> f64 {
    let d = [left[0] - right[0], left[1] - right[1], left[2] - right[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn apply(rows: [[f64; 4]; 3], point: [f64; 3]) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (row, value) in rows.iter().zip(&mut out) {
        *value = row[0] * point[0] + row[1] * point[1] + row[2] * point[2] + row[3];
    }
    out
}

fn child_filename<'r>(result: &'r DecodeResult, occurrence: &Occurrence) -> &'r str {
    prototype_document(result, occurrence)
        .path
        .as_ref()
        .expect("MTC occurrence prototype has a child filename")
        .as_str()
}

#[test]
fn mtc_occurrences_place_every_child_where_the_step_twin_does() {
    let bytes = include_bytes!("../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt");
    let result = decode(bytes.to_vec());
    let occurrences = component_occurrences(&result);
    assert_eq!(occurrences.len(), STEP_USES.len());
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementFrameUnresolved
    ));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyOccurrencesUnresolved
    ));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyPlacementParentAssumed
    ));

    let world = |occurrence: &Occurrence| {
        let rows = occurrence.transform.unwrap().affine_rows();
        let centre = apply(rows, child_centres(child_filename(&result, occurrence)).0);
        let axis = [rows[0][2], rows[1][2], rows[2][2]];
        (centre, axis)
    };
    let box_occurrence = occurrences
        .iter()
        .find(|occurrence| child_filename(&result, occurrence) == BOX)
        .expect("MTC places the box");
    let step_box_centre = child_centres(BOX).1;
    let nx_box_centre = world(box_occurrence).0;
    let registration = [
        step_box_centre[0] - nx_box_centre[0],
        step_box_centre[1] - nx_box_centre[1],
        step_box_centre[2] - nx_box_centre[2],
    ];

    let mut matched = [false; STEP_USES.len()];
    for occurrence in &occurrences {
        let child = child_filename(&result, occurrence);
        let (centre, axis) = world(occurrence);
        let centre = add(centre, registration);
        let candidates: Vec<usize> = STEP_USES
            .iter()
            .enumerate()
            .filter(|(index, step)| {
                let local = child_centres(step.child).1;
                let step_centre = add(
                    step.translation,
                    [local[0], local[1], step.z_sign * local[2]],
                );
                !matched[*index]
                    && step.child == child
                    && distance(centre, step_centre) < MTC_CENTRE_TOLERANCE_MM
                    && axis[2].abs().min(1.0).acos() < MTC_AXIS_TOLERANCE_RAD
            })
            .map(|(index, _)| index)
            .collect();
        let [index] = candidates.as_slice() else {
            panic!("{child} at {centre:?} matches STEP uses {candidates:?}");
        };
        matched[*index] = true;
    }
    assert!(matched.iter().all(|matched| *matched));
}

#[test]
fn inline_parasolid_assembly_reports_external_components_not_opened() {
    let stream = cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream();
    let file = prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            crate::test_support::test_bytes::zlib_compress(&stream),
        ),
        (
            "/Root/UG_PART/ExternalReferences",
            crate::test_support::test_streams::external_reference_stream(),
        ),
    ]);
    let result = decode(file);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == crate::loss::NxLossCode::AssemblyExternalComponentsNotOpened.kind()
        })
        .expect("expected assembly.external-components-not-opened loss");
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    assert_eq!(loss.count, None);
    assert!(
        !loss.message.contains("0 occurrence") && loss.message.contains("EXTREFSTREAM"),
        "unexpected message: {}",
        loss.message
    );
}

/// An assembly whose occurrences are hand-built around one placement.
fn assembly_with_states(component: Option<Vec<u8>>) -> Vec<u8> {
    use crate::test_support::test_occurrences::{objects, section, COMPONENT};
    use crate::test_support::test_sections::segmented_payload;

    let mut objects = objects(&placement_with_translation(FRAME_UUID, [1.0, 2.0, 3.0]));
    if let Some(component) = component {
        objects[COMPONENT] = component;
    }
    prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            segmented_payload(&[(6, 6, section(&objects))]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_one_use(FRAME_UUID, PROTOTYPE),
        ),
    ])
}

#[test]
fn an_assembly_states_which_components_it_suppresses() {
    use crate::test_support::assert_valid_ir;
    use crate::test_support::test_occurrences::{component, Occurrence};
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::StepRef;

    let result = decode(assembly_with_states(None));
    assert_valid_ir(result.ir());
    let [occurrence] = component_occurrences(&result)[..] else {
        panic!("one occurrence");
    };
    assert_eq!(occurrence.suppressed, Some(false));
    let [below] = occurrence.overrides.as_slice() else {
        panic!("one override");
    };
    assert_eq!((below.suppressed, below.transform), (Some(true), None));
    // The object ID that the instance has in the file of the component.
    let [step] = below.path.0.as_slice() else {
        panic!("one step");
    };
    let StepRef::Native(name) = &step.occurrence else {
        panic!("the document does not hold the instance");
    };
    assert_eq!(
        name.value,
        NativeNameValue::Text(cadmpeg_core::nonblank_literal!("6"))
    );
    assert!(!has_loss(&result, NxLossCode::AssemblySuppressionUnread));
    assert!(!has_loss(
        &result,
        NxLossCode::AssemblyOverrideNotTransferred
    ));

    let suppressed = Occurrence {
        state: [1, 1],
        ..component()
    };
    let result = decode(assembly_with_states(Some(suppressed.bytes())));
    assert_eq!(component_occurrences(&result)[0].suppressed, Some(true));

    let unknown = Occurrence {
        state: [0, 1],
        ..component()
    };
    let result = decode(assembly_with_states(Some(unknown.bytes())));
    assert_eq!(component_occurrences(&result)[0].suppressed, None);
    assert!(has_loss(&result, NxLossCode::AssemblySuppressionUnread));
}

#[test]
fn a_component_with_two_states_has_none_and_a_loss() {
    use crate::test_support::test_occurrences::{
        objects, occurrence, section, Occurrence, To, INSTANCE, ROOT, SECOND_BELOW,
    };
    use crate::test_support::test_sections::segmented_payload;

    let mut objects = objects(&placement_with_translation(FRAME_UUID, [1.0, 2.0, 3.0]));
    // A second occurrence of the same instance, which is suppressed.
    objects[SECOND_BELOW] = Occurrence {
        state: [1, 1],
        ..occurrence(
            SECOND_BELOW,
            To::Null,
            To::Object(ROOT),
            To::Object(INSTANCE),
        )
    }
    .bytes();
    let result = decode(prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            segmented_payload(&[(6, 6, section(&objects))]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_one_use(FRAME_UUID, PROTOTYPE),
        ),
    ]));
    assert_eq!(component_occurrences(&result)[0].suppressed, None);
    assert!(has_loss(&result, NxLossCode::AssemblySuppressionUnread));
}

#[test]
fn two_sections_of_occurrences_give_no_state_and_a_loss() {
    use crate::test_support::test_occurrences::{objects, section};
    use crate::test_support::test_sections::segmented_payload;

    let placed = objects(&placement_with_translation(FRAME_UUID, [1.0, 2.0, 3.0]));
    let result = decode(prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            segmented_payload(&[(6, 6, section(&placed)), (7, 6, section(&objects(b"")))]),
        ),
        (
            "/Root/FastLoad/Structure",
            fastload_structure_with_one_use(FRAME_UUID, PROTOTYPE),
        ),
    ]));
    assert_eq!(component_occurrences(&result)[0].suppressed, None);
    assert!(has_loss(&result, NxLossCode::AssemblySuppressionUnread));
    assert!(has_loss(&result, NxLossCode::FamilyLinkUnread));
}

/// An assembly whose section of occurrences holds `placements`, each in an
/// object of its own.
fn linked_assembly(
    placements: &[Vec<u8>],
    rows: &[(u8, u8)],
    (references, structure): (Vec<u8>, Vec<u8>),
    legacy: bool,
) -> DecodeResult {
    use crate::test_support::test_sections::{legacy_payload, segmented_payload, SectionFixture};

    let objects = [vec![vec![0x01]], placements.to_vec()].concat();
    let section = SectionFixture {
        classes: &["UGS::OM::RootObject", "UGS::A"],
        objects: &objects,
        rows,
        class_data: None,
        without_id: 0,
    };
    let part = if legacy {
        legacy_payload(&[(6, 6, section.bytes_before_10())])
    } else {
        segmented_payload(&[(6, 6, section.bytes())])
    };
    decode(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        ("/Root/UG_PART/ExternalReferences", references),
        ("/Root/FastLoad/Structure", structure),
    ]))
}

/// The link rows lead to the first, the second, and again the first entry, and
/// the last one to no entry.
fn linked_parts(placements: &[Vec<u8>], legacy: bool) -> DecodeResult {
    use crate::test_support::test_sections::external_references;

    linked_assembly(
        placements,
        &[(1, 6), (2, 9), (1, 8), (7, 8)],
        (
            external_references(6, &[2, 1], &["asm.prt", "other.prt", "child.prt"]),
            fastload_structure_with_one_use(FRAME_UUID, "other"),
        ),
        legacy,
    )
}

/// A roster with a use of each of `prototypes`, whose UUIDs no placement has.
fn fastload_structure_with_uses(prototypes: &[&str]) -> Vec<u8> {
    let count = u8::try_from(prototypes.len() + 1).unwrap();
    let places = 1..count;
    let mut bytes = vec![1, 2, 0x42, 0];
    bytes.extend([1, 2]);
    append_fastload_string(&mut bytes, 4, "MODEL");
    bytes.extend([1, 3, 0, 0, 1, count]);
    bytes.extend(places.clone().map(|_| b'9'));
    bytes.extend([1, 2, 0xff, 0xff, 0xff, 0xff, 1, count]);
    for prototype in prototypes {
        append_fastload_string(&mut bytes, 4, prototype);
    }
    bytes.extend([1, count]);
    bytes.extend(places.clone());
    bytes.extend([1, count]);
    for place in places.clone() {
        let uuid = format!("{place}{}", &FRAME_UUID[1..]);
        append_fastload_string(&mut bytes, 3, &uuid);
    }
    bytes.extend([1, count]);
    bytes.extend(places);

    let mut structure = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    structure.extend(u32::try_from(bytes.len()).unwrap().to_be_bytes());
    structure.extend(bytes);
    structure
}

#[test]
fn a_component_without_a_placement_is_reported_beside_repeated_ones() {
    use crate::test_support::test_sections::external_references;

    // The row 0 leads to `a.prt` and the row 1 to `b.prt`.
    for (links, missing) in [
        (&[0, 1][..], false),
        (&[0, 0, 1], false),
        (&[0], true),
        (&[0, 0], true),
        (&[0, 0, 0], true),
    ] {
        let placements = links
            .iter()
            .map(|row| referenced_placement(*row, [0.0; 3], &[1]))
            .collect::<Vec<_>>();
        let result = linked_assembly(
            &placements,
            &[(1, 6), (2, 9)],
            (
                external_references(6, &[1, 2], &["asm.prt", "a.prt", "b.prt"]),
                fastload_structure_with_uses(&["A", "B"]),
            ),
            false,
        );
        assert_eq!(native_counts(&result), (links.len(), 2));
        assert_eq!(component_occurrences(&result).len(), links.len());
        assert_eq!(
            has_loss(&result, NxLossCode::AssemblyOccurrencesUnresolved),
            missing,
            "{links:?}"
        );
    }
}

#[test]
fn files_of_one_name_in_two_directories_are_two_parts() {
    use crate::test_support::test_sections::external_reference_records;

    let strings = ["asm.prt", "bracket.prt", "left", "right"];
    let result = linked_assembly(
        &[
            referenced_placement(0, [1.0, 0.0, 0.0], &[1]),
            // The roster names this one.
            identified_placement(1, [2.0, 0.0, 0.0], &[1], FRAME_UUID),
            referenced_placement(2, [3.0, 0.0, 0.0], &[1]),
        ],
        &[(1, 6), (2, 6), (1, 9)],
        (
            external_reference_records(&[(6, &[(1, 2), (1, 3)])], &strings),
            fastload_structure_with_one_use(FRAME_UUID, "other"),
        ),
        false,
    );
    let file = Some("bracket.prt");
    assert_eq!(
        placed(&result),
        [
            (1.0, file, None),
            (2.0, file, Some("other")),
            (3.0, file, None)
        ]
    );
    let mut occurrences = component_occurrences(&result);
    let x = |occurrence: &Occurrence| occurrence.transform.unwrap().affine_rows()[0][3];
    occurrences.sort_by(|left, right| x(left).total_cmp(&x(right)));
    let [first, second, third] = occurrences.as_slice() else {
        panic!("{} components", occurrences.len());
    };
    assert_eq!(first.prototype, third.prototype);
    assert_ne!(first.prototype, second.prototype);
    let name = |occurrence: &Occurrence| {
        let definitions = &result.ir().model.product_definitions;
        let definition = definitions
            .iter()
            .find(|definition| definition.id == occurrence.prototype);
        definition.unwrap().source_name.clone()
    };
    assert_eq!(name(first), None);
    assert_eq!(name(second).as_deref(), Some("other"));
}

/// The translation in x, the file, and the name of each component.
fn placed(result: &DecodeResult) -> Vec<(f64, Option<&str>, Option<&str>)> {
    let mut placed = component_occurrences(result)
        .into_iter()
        .map(|occurrence| {
            (
                occurrence.transform.unwrap().affine_rows()[0][3],
                child_path(result, occurrence),
                occurrence.name.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    placed.sort_by(|left, right| left.0.total_cmp(&right.0));
    placed
}

#[test]
fn the_link_of_a_placement_leads_to_the_file_of_its_child() {
    for legacy in [false, true] {
        let result = linked_parts(
            &[
                referenced_placement(2, [1.0, 0.0, 0.0], &[1]),
                // The roster names the component after another file.
                identified_placement(0, [2.0, 0.0, 0.0], &[1], FRAME_UUID),
                referenced_placement(1, [3.0, 0.0, 0.0], &[1]),
            ],
            legacy,
        );
        assert_eq!(
            placed(&result),
            [
                (1.0, Some("child.prt"), None),
                (2.0, Some("child.prt"), Some("other")),
                (3.0, Some("other.prt"), None),
            ]
        );
        // Two rows lead to objects of one file, which is one component part.
        let occurrences = component_occurrences(&result);
        let prototypes = occurrences
            .iter()
            .map(|occurrence| occurrence.prototype.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(prototypes.len(), 2);
        let definitions = &result.ir().model.product_definitions;
        let names = definitions
            .iter()
            .filter(|definition| prototypes.contains(definition.id.as_str()))
            .map(|definition| definition.source_name.as_deref())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names, [None, Some("other")].into());
        for code in [
            NxLossCode::AssemblyPlacementFrameUnresolved,
            NxLossCode::AssemblyPlacementOrderContradicted,
            NxLossCode::AssemblyPlacementPrototypeOrderAssumed,
            NxLossCode::AssemblyExternalFilenameAssumed,
            NxLossCode::AssemblyExternalDocumentUnresolved,
            NxLossCode::AssemblyOccurrencesUnresolved,
        ] {
            assert!(!has_loss(&result, code), "{code:?}");
        }
    }
}

#[test]
fn a_link_without_a_file_leaves_the_child_to_the_roster() {
    // The row 3 names no entry, and the section has no row 9.
    for reference in [3, 9] {
        let result = linked_parts(
            &[
                identified_placement(reference, [1.0, 0.0, 0.0], &[1], FRAME_UUID),
                referenced_placement(reference, [2.0, 0.0, 0.0], &[1]),
            ],
            false,
        );
        assert_eq!(placed(&result), [(1.0, Some("other.prt"), Some("other"))]);
        assert!(has_loss(
            &result,
            NxLossCode::AssemblyExternalFilenameAssumed
        ));
        assert!(has_loss(
            &result,
            NxLossCode::AssemblyPlacementFrameUnresolved
        ));
    }
}

#[test]
fn an_occurrence_below_the_root_states_the_parent_of_a_placement() {
    use crate::test_support::test_occurrences::{objects, section};
    use crate::test_support::test_sections::{external_references, segmented_payload};

    let with_section = |objects: &[Vec<u8>]| {
        decode(prt_with_named_payloads(&[
            (
                "/Root/UG_PART/UG_PART",
                segmented_payload(&[(6, 6, section(objects))]),
            ),
            (
                "/Root/UG_PART/ExternalReferences",
                external_references(6, &[1, 0], &["asm.prt", "child.prt"]),
            ),
        ]))
    };
    let mut objects = objects(&placement_with_translation(FRAME_UUID, [1.0, 2.0, 3.0]));
    let stated = with_section(&objects);
    assert_eq!(placed(&stated), [(1.0, Some("child.prt"), None)]);
    assert!(!has_loss(
        &stated,
        NxLossCode::AssemblyPlacementParentAssumed
    ));

    // The occurrence of the component does not read.
    objects[crate::test_support::test_occurrences::COMPONENT].truncate(8);
    let unread = with_section(&objects);
    assert_eq!(placed(&unread), [(1.0, Some("child.prt"), None)]);
    assert!(has_loss(
        &unread,
        NxLossCode::AssemblyPlacementParentAssumed
    ));
}
