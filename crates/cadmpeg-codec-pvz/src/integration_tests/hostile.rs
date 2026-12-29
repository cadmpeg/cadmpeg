// SPDX-License-Identifier: Apache-2.0
//! Damaged and hostile packages: cut-off bytes, trees past the nesting limit,
//! parts that share a name or a member, empty parts, and resource limits.

use std::io::Cursor;

use cadmpeg_core::decode::{ResourceDimension, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::unknown::part::{gives_up, record_undecoded_kind, record_unreadable_kind};
use cadmpeg_test_support::losses::loss_kinds;
use cadmpeg_test_support::zip_fixture::stored_archive;

use super::{decode, decode_at, DecodeDepth};
use crate::layout::token::STREAM_ATTRIBUTES;
use crate::loss::PvzLossCode;
use crate::test_support::exact::{cube_stream, Stream};
use crate::test_support::pvs::{self, definition, occurrence, Node, Place};
use crate::test_support::{
    assembly, assembly_structure, bracket_member, cube_member, exact_assembly, ol, part_package,
    plate_member, solid_package,
};
use crate::PvzCodec;

const MANY_PARTS: usize = 50_000;
/// Element nesting far past the recursion limit of every profile.
const DEEP: usize = 100_000;

/// Decodes `bytes` under the default limits as `edit` changes them.
fn decode_within(
    bytes: &[u8],
    edit: impl FnOnce(&mut ResourceLimits),
) -> Result<DecodeResult, CodecError> {
    let mut options = DecodeOptions::default();
    edit(&mut options.policy.limits);
    PvzCodec
        .decode(&mut Cursor::new(bytes), &options)
        .map_err(|failure| match failure {
            cadmpeg_ir::DecodeFailure::Codec(error) => error,
            other => panic!("unexpected decode failure: {other}"),
        })
}

/// The losses of `result` that give up a unit.
fn given_up(result: &DecodeResult) -> Vec<&LossNote> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .collect()
}

/// The losses that give up the whole archive entry `name`.
fn given_up_member<'a>(result: &'a DecodeResult, name: &str) -> Vec<&'a LossNote> {
    let start = format!("part archive-entry {name:?} ");
    given_up(result)
        .into_iter()
        .filter(|loss| loss.message.starts_with(&start))
        .collect()
}

/// Whether `result` has no definition but the document root.
fn states_no_definition(result: &DecodeResult) -> bool {
    cadmpeg_ir::products::stated_definitions(&result.ir().model.product_definitions)
        .next()
        .is_none()
}

/// A package of the structure stream `structure`, the property streams
/// `properties`, and the geometry members `members`.
fn package(structure: Vec<u8>, properties: &[Vec<u8>], members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut streams = vec![(2, "", structure)];
    streams.extend(properties.iter().map(|stream| (3, "", stream.clone())));
    let structure = pvs::member("PV-PVS0304", &streams);
    let mut entries: Vec<(&str, &[u8])> = vec![("model.pvs", structure.as_slice())];
    entries.extend_from_slice(members);
    stored_archive(&entries)
}

/// The definition `name` with the geometry member `member`.
fn part(name: &str, member: &str) -> Node {
    definition(name, vec![pvs::geometry(member, [0.0; 6])])
}

/// An element of `family` that holds [`DEEP`] nested child lists.
fn deep_element(family: u8) -> Vec<u8> {
    let mut bytes = vec![family, 0x80];
    bytes.extend([0x3c, 0x80].repeat(DEEP));
    bytes.extend([0, 0].repeat(DEEP + 1));
    bytes
}

#[test]
fn a_package_cut_at_any_byte_is_refused_or_reported_as_recovered() {
    let bytes = assembly("PV-PVS0304");
    for cut in 0..bytes.len() {
        let Ok(result) = decode_at(&bytes[..cut], DecodeDepth::default()) else {
            continue;
        };
        assert!(
            loss_kinds(&result).contains(&PvzLossCode::ContainerDirectoryRecovered.kind()),
            "cut at {cut}"
        );
    }
}

#[test]
fn a_structure_member_cut_at_any_byte_is_given_up() {
    let whole = assembly_structure("PV-PVS0304");
    for cut in 0..whole.len() {
        let bytes = stored_archive(&[
            ("model.pvs", &whole[..cut]),
            ("bracket.ol", &bracket_member()),
        ]);
        let result = decode(&bytes);
        let given_up = given_up(&result);
        let [loss] = given_up.as_slice() else {
            panic!("cut at {cut}: {given_up:?}");
        };
        assert_eq!(loss.code, record_unreadable_kind(), "cut at {cut}");
        assert!(states_no_definition(&result));
    }
}

#[test]
fn a_geometry_member_cut_at_any_byte_costs_that_member_only() {
    let whole = bracket_member();
    let structure = assembly_structure("PV-PVS0304");
    let plate = plate_member();
    for cut in 0..whole.len() {
        let result = decode(&stored_archive(&[
            ("model.pvs", &structure),
            ("bracket.ol", &whole[..cut]),
            ("plate.ol", &plate),
        ]));
        let bracket = given_up_member(&result, "bracket.ol");
        assert_eq!(bracket.len(), 1, "cut at {cut}");
        assert_eq!(result.ir().model.occurrences.len(), 3, "cut at {cut}");
        assert_eq!(result.ir().model.tessellations.len(), 1, "cut at {cut}");
    }
}

#[test]
fn a_structure_tree_past_the_nesting_limit_is_given_up() {
    let result = decode(&package(deep_element(0x02), &[], &[]));
    let given_up = given_up(&result);
    let [loss] = given_up.as_slice() else {
        panic!("one give-up: {given_up:?}");
    };
    assert_eq!(loss.code, record_undecoded_kind());
}

#[test]
fn a_property_tree_past_the_nesting_limit_costs_its_stream_only() {
    let structure = Node::list(0x02, vec![definition("A.PRT", Vec::new())]).encode();
    let good = Node::list(0x03, vec![pvs::property_set(1, &[("MATERIAL", "STEEL")])]).encode();
    let result = decode(&package(structure, &[deep_element(0x03), good], &[]));
    let given_up = given_up(&result);
    let [loss] = given_up.as_slice() else {
        panic!("one give-up: {given_up:?}");
    };
    assert_eq!(loss.code, record_undecoded_kind());
    assert_eq!(result.ir().model.product_definitions.len(), 1);
    let [attribute] = result.ir().model.attributes.as_slice() else {
        panic!("one source attribute");
    };
    assert_eq!(attribute.name, "MATERIAL");
    assert_eq!(
        attribute.values,
        [Some(cadmpeg_ir::attributes::AttributeValue::String(
            "STEEL".to_owned()
        ))]
    );
}

#[test]
fn two_parts_with_one_name_stay_two_parts() {
    let structure = Node::list(
        0x02,
        vec![
            definition(
                "TOP.ASM",
                vec![
                    occurrence(1, Place::Identity, "1"),
                    occurrence(2, Place::Identity, "2"),
                ],
            ),
            part("PART.PRT", "a.ol"),
            part("PART.PRT", "b.ol"),
        ],
    )
    .encode();
    let result = decode(&package(
        structure,
        &[],
        &[("a.ol", &cube_member(true)), ("b.ol", &cube_member(false))],
    ));
    let model = &result.ir().model;
    let [_, first, second] = model.product_definitions.as_slice() else {
        panic!("three definitions");
    };
    assert_eq!(first.source_name.as_deref(), Some("PART.PRT"));
    assert_eq!(second.source_name, first.source_name);
    assert_ne!(first.id, second.id);
    assert_eq!((first.bodies.len(), second.bodies.len()), (1, 1));
    assert_ne!(first.bodies, second.bodies);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(model.occurrences.len(), 2);
    let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn two_members_with_one_name_are_malformed() {
    let bytes = stored_archive(&[
        ("model.pvs", &assembly_structure("PV-PVS0304")),
        ("bracket.ol", &bracket_member()),
        ("bracket.ol", &plate_member()),
    ]);
    assert!(matches!(
        decode_at(&bytes, DecodeDepth::default()),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn a_part_without_geometry_keeps_its_place() {
    let structure = Node::list(
        0x02,
        vec![
            definition("TOP.ASM", vec![occurrence(1, Place::Identity, "1")]),
            definition("EMPTY.PRT", Vec::new()),
        ],
    )
    .encode();
    let result = decode(&package(structure, &[], &[]));
    let model = &result.ir().model;
    assert_eq!(model.product_definitions.len(), 2);
    assert_eq!(model.occurrences.len(), 1);
    assert!(model.product_definitions[1].bodies.is_empty());
    assert!(!result.report().geometry_transferred());
    assert!(loss_kinds(&result).is_empty());
}

#[test]
fn a_member_without_a_face_gives_no_body_and_no_mesh() {
    let attributes_only = ol::member(
        "DIV-OL09BL",
        false,
        &[(STREAM_ATTRIBUTES, ol::stream_index(STREAM_ATTRIBUTES))],
    );
    for bytes in [
        part_package(&attributes_only),
        solid_package(Stream::new(true)),
    ] {
        let result = decode(&bytes);
        assert_eq!(result.ir().model.product_definitions.len(), 2);
        assert!(result.ir().geometry.bodies.is_empty());
        assert!(result.ir().model.tessellations.is_empty());
        assert!(given_up(&result).is_empty());
        assert!(!result.report().geometry_transferred());
    }
}

#[test]
fn a_structure_without_a_definition_decodes_to_no_product() {
    let structure = Node::list(0x02, Vec::new()).encode();
    let result = decode(&package(structure, &[], &[]));
    assert!(states_no_definition(&result));
    assert!(given_up(&result).is_empty());
}

#[test]
fn each_session_limit_refuses_the_package() {
    let bytes = exact_assembly();
    let refusals = [
        (
            ResourceDimension::Entities,
            decode_within(&bytes, |limits| limits.max_entities = 10),
        ),
        (
            ResourceDimension::RetainedBytes,
            decode_within(&bytes, |limits| limits.max_retained_bytes = 10),
        ),
        (
            ResourceDimension::DecompressedBytes,
            decode_within(&bytes, |limits| limits.max_decompressed_bytes_total = 10),
        ),
        (
            ResourceDimension::InputBytes,
            decode_within(&bytes, |limits| limits.max_input_bytes = 10),
        ),
    ];
    for (dimension, result) in refusals {
        assert!(
            matches!(result, Err(CodecError::ResourceLimit(limit)) if limit.dimension == dimension),
            "{dimension:?}"
        );
    }
}

/// The exact stream of the cube is its largest stream, so a limit one byte
/// below its length refuses that stream only.
#[test]
fn an_exact_stream_past_the_expansion_limit_costs_the_body_only() {
    let exact = cube_stream(true, [false; 6], [false; 6]).finish().len();
    let limit = u64::try_from(exact).unwrap() - 1;
    let bytes = part_package(&cube_member(true));
    let result = decode_within(&bytes, |limits| {
        limits.max_decompressed_bytes_per_expand = limit;
    })
    .unwrap();
    assert!(result.ir().geometry.bodies.is_empty());
    assert_eq!(result.ir().model.tessellations.len(), 1);
    let given_up = given_up(&result);
    let [loss] = given_up.as_slice() else {
        panic!("one give-up: {given_up:?}");
    };
    assert_eq!(loss.code, record_undecoded_kind());

    let whole = decode_within(&bytes, |limits| {
        limits.max_decompressed_bytes_per_expand = limit + 1;
    })
    .unwrap();
    assert_eq!(whole.ir().geometry.bodies.len(), 1);
}

#[test]
fn many_parts_of_one_member_decode_it_once() {
    let mut definitions = vec![definition(
        "TOP.ASM",
        (1..=MANY_PARTS)
            .map(|index| occurrence(u64::try_from(index).unwrap(), Place::Identity, ""))
            .collect(),
    )];
    definitions.extend((0..MANY_PARTS).map(|_| part("CUBE.PRT", "cube.ol")));
    let bytes = package(
        Node::list(0x02, definitions).encode(),
        &[],
        &[("cube.ol", &cube_member(true))],
    );
    let result = decode(&bytes);
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(body.kind, BodyKind::Solid);
    let owners = result
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.bodies == [body.id.clone()])
        .count();
    assert_eq!(owners, MANY_PARTS);
}

#[test]
fn directory_counts_past_the_member_bytes_give_up_only_the_member() {
    use crate::layout::{ol_header, pvs_header};

    let mut structure = assembly_structure("PV-PVS0304");
    structure
        .get_mut(pvs_header::STREAM_COUNT..pvs_header::LEN)
        .unwrap()
        .copy_from_slice(&u32::MAX.to_le_bytes());
    let result = decode(&stored_archive(&[("model.pvs", &structure)]));
    let notes = given_up(&result);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, record_unreadable_kind());
    assert!(states_no_definition(&result));

    let mut member = bracket_member();
    member
        .get_mut(ol_header::DIRECTORY_LENGTH..ol_header::ENTRY_COUNT)
        .unwrap()
        .copy_from_slice(&8004_u32.to_le_bytes());
    member
        .get_mut(ol_header::ENTRY_COUNT..ol_header::LEN)
        .unwrap()
        .copy_from_slice(&1000_u32.to_le_bytes());
    let result = decode(&stored_archive(&[
        ("model.pvs", &assembly_structure("PV-PVS0304")),
        ("bracket.ol", &member),
        ("plate.ol", &plate_member()),
    ]));
    let notes = given_up_member(&result, "bracket.ol");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, record_unreadable_kind());
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.occurrences.len(), 3);
}
