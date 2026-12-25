// SPDX-License-Identifier: Apache-2.0
//! Compact legacy placements with a one-byte ordinal prefix.

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use super::compact_generation::carrier;
use super::legacy_path_pose::{legacy_carrier_bytes, LegacyTestElem};
use crate::layout::legacy_attributed_external_placement_prefix as prefix;
use crate::loss::F3dLossCode;
use crate::test_support::component_design::{nested_local_component_design_with, ExtraRecord};
use crate::test_support::component_insert_fixture::unbound_matrix_insert;
use crate::test_support::{
    local_reference, lp_ascii, lp_utf16, typed_cross_document_reference, typed_local_reference,
};
use cadmpeg_test_support::losses::given_up_stream;

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const MATRIX: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 2.0],
    [1.0, 0.0, 0.0, 3.0],
    [0.0, 0.0, 1.0, 4.0],
    [0.0, 0.0, 0.0, 1.0],
];
/// The pose of [`MATRIX`] below the placements 401 and 404 of
/// [`placement_below_a_repeated_component`].
const AT_INSERTION: [[f64; 4]; 4] = [
    [-1.0, 0.0, 0.0, 0.0],
    [0.0, -1.0, 0.0, 6.0],
    [0.0, 0.0, 1.0, 4.0],
    [0.0, 0.0, 0.0, 1.0],
];
/// The record index that [`carrier`] stores.
const RECORD: u64 = 10;

/// The parts of an object prelude.
#[derive(Clone)]
struct Prelude {
    object: Vec<u8>,
    names: Vec<&'static str>,
    flag: u8,
    record: u64,
    map: Vec<u8>,
    entity: u64,
}

/// A prelude whose object reference names record 34 of segment 3.
fn cross_segment() -> Prelude {
    let mut object = vec![1];
    object.extend_from_slice(&34_u64.to_le_bytes());
    object.extend([0, 1]);
    object.extend_from_slice(&3_u32.to_le_bytes());
    Prelude {
        object,
        names: vec!["Appearance", "Geometry"],
        flag: 1,
        record: RECORD,
        map: local_reference(35),
        entity: 3,
    }
}

fn null_object() -> Prelude {
    Prelude {
        object: vec![0],
        flag: 0,
        map: vec![0],
        ..cross_segment()
    }
}

impl Prelude {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.object.clone();
        bytes.extend_from_slice(&u32::try_from(self.names.len()).unwrap().to_le_bytes());
        for name in &self.names {
            lp_ascii(&mut bytes, name);
        }
        bytes.push(self.flag);
        bytes.extend(local_reference(self.record));
        bytes.extend_from_slice(&self.map);
        bytes.push(1);
        bytes.extend_from_slice(&self.entity.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&71_u64.to_le_bytes());
        bytes.push(0);
        lp_ascii(&mut bytes, "E03784ED-5E19-4E14-B9F2-3B07017018CD");
        bytes.push(0);
        lp_utf16(&mut bytes, "0_10");
        bytes
    }
}

/// [`carrier`] with `ordinal_prefix` before its ordinal, and the offset of the
/// prefix. `attributes` stores the empty property block, which `prelude`
/// follows.
fn prefixed(
    attributes: bool,
    prelude: Option<&Prelude>,
    ordinal_prefix: u8,
    transform: Option<[[f64; 4]; 4]>,
) -> (Vec<u8>, usize) {
    let mut frame = carrier(ROLE, attributes, transform);
    let at = prefix::LEN + if attributes { 5 } else { 1 };
    let mut inserted = prelude.map(Prelude::bytes).unwrap_or_default();
    let prefix_at = at + inserted.len();
    inserted.push(ordinal_prefix);
    frame.splice(at..at, inserted);
    (frame, prefix_at)
}

#[test]
fn prefixed_legacy_placements_keep_their_owner_key_and_insertion_frame() {
    let (cross, null) = (cross_segment(), null_object());
    for (attributes, prelude) in [
        (false, None),
        (true, None),
        (true, Some(&cross)),
        (true, Some(&null)),
    ] {
        for ordinal_prefix in [0, 1] {
            for transform in [None, Some(MATRIX)] {
                let (frame, _) = prefixed(attributes, prelude, ordinal_prefix, transform);
                let details = super::super::compact_legacy_placement_details(&frame).unwrap();
                assert_eq!(details.owner, 7);
                assert_eq!(details.carrier_record_index, RECORD);
                assert_eq!(details.ordinal_prefix, Some(ordinal_prefix));
                assert_eq!(details.transform, transform);
                assert_eq!(
                    details.occurrence_guid.as_str(),
                    "66666666-7777-8888-9999-aaaaaaaaaaaa"
                );
                assert_eq!(super::super::legacy_placement_target(&frame), Some((3, 71)));
                let decoded = crate::F3dCodec
                    .decode(
                        &mut std::io::Cursor::new(super::document_with_placement(ROLE, frame)),
                        &DecodeOptions::default(),
                    )
                    .unwrap();
                let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
                let reference = &native.xref_references[0];
                assert!(super::super::placement_source_matches(reference).unwrap());
                assert_eq!(
                    reference
                        .transform
                        .map(crate::records::xref::XrefPlacementTransform::rows),
                    transform
                );
                let source = reference.placement_source.as_ref().unwrap();
                assert_eq!(source.owner.as_ref().unwrap().target, 7);
                let count = |code: F3dLossCode| {
                    let losses = &decoded.report().losses;
                    losses
                        .iter()
                        .filter(|loss| loss.code == code.kind())
                        .count()
                };
                assert_eq!(count(F3dLossCode::XrefPlacementUndecoded), 0);
                assert_eq!(count(F3dLossCode::XrefPlacementIdentityAssumed), 0);
                assert_eq!(count(F3dLossCode::XrefPlacementMetadataNative), 1);
                // No operation table and no component path states the pose.
                assert_eq!(count(F3dLossCode::XrefPlacementPoseUnstated), 1);
                assert_eq!(
                    count(F3dLossCode::XrefPlacementOrdinalPrefixOneAssumed),
                    usize::from(ordinal_prefix)
                );
            }
        }
    }
}

#[test]
fn a_prefixed_legacy_placement_with_one_wrong_field_does_not_close() {
    let details = |frame: &[u8]| super::super::compact_legacy_placement_details(frame).is_some();
    let cross = cross_segment();
    for (attributes, prelude) in [(false, None), (true, None), (true, Some(&cross))] {
        let (frame, prefix_at) = prefixed(attributes, prelude, 0, Some(MATRIX));
        assert!(details(&frame));
        for end in 0..frame.len() {
            assert!(!details(&frame[..end]));
        }
        let mut other_prefix = frame.clone();
        other_prefix[prefix_at] = 2;
        assert!(!details(&other_prefix));
        let mut zero_ordinal = frame;
        zero_ordinal[prefix_at + 1..prefix_at + 5].fill(0);
        assert!(!details(&zero_ordinal));
    }
    // The object prelude follows the property block.
    assert!(!details(&prefixed(false, Some(&cross), 0, None).0));
    let with = |change: &dyn Fn(&mut Prelude)| {
        let mut prelude = cross.clone();
        change(&mut prelude);
        prefixed(true, Some(&prelude), 0, None).0
    };
    assert!(details(&with(&|_| {})));
    for frame in [
        with(&|prelude| prelude.object = vec![0]),
        with(&|prelude| prelude.object = local_reference(34)),
        with(&|prelude| prelude.flag = 0),
        with(&|prelude| prelude.names.clear()),
        with(&|prelude| prelude.names[0] = "two words"),
        with(&|prelude| prelude.record = 11),
        with(&|prelude| prelude.map = local_reference(0)),
        with(&|prelude| prelude.entity = 4),
    ] {
        assert!(!details(&frame));
    }
}

#[test]
fn an_operation_table_states_the_pose_of_a_prefixed_legacy_placement() {
    let (frame, _) = prefixed(false, None, 0, Some(MATRIX));
    let records = super::super::indexed_records(&frame);
    for (posed, unstated) in [([11], 1), ([RECORD], 0)] {
        let (placements, failures) = super::super::occurrence_placements_with_failures(
            &frame,
            &records,
            None,
            None,
            Some(&std::collections::HashSet::from(posed)),
        )
        .unwrap();
        assert_eq!(placements.len(), 1);
        assert_eq!(failures.len(), unstated);
    }
}

/// The frame of record 11 with an ordinal prefix that has no reading.
fn unread_prefix() -> Vec<u8> {
    let (mut frame, prefix_at) = prefixed(false, None, 0, None);
    frame[prefix_at] = 2;
    frame[7..15].copy_from_slice(&11_u64.to_le_bytes());
    frame
}

/// The frame of record 11 whose ordinal prefix follows a block with one
/// property.
fn unread_property_block() -> Vec<u8> {
    let (mut frame, prefix_at) = prefixed(true, None, 0, None);
    frame[7..15].copy_from_slice(&11_u64.to_le_bytes());
    frame[prefix::LEN + 1..prefix::LEN + 5].copy_from_slice(&1_u32.to_le_bytes());
    let mut property = Vec::new();
    lp_ascii(&mut property, "SelfGated");
    lp_ascii(&mut property, "IntrinsicMetaTypebool");
    property.push(0);
    frame.splice(prefix_at..prefix_at, property);
    frame
}

#[test]
fn an_unread_placement_beside_a_read_one_names_their_reference() {
    for unread in [unread_prefix(), unread_property_block()] {
        let (mut frames, _) = prefixed(false, None, 0, Some(MATRIX));
        frames.extend(unread);
        let decoded = crate::F3dCodec
            .decode(
                &mut std::io::Cursor::new(super::document_with_placement(ROLE, frames)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(occurrences_by_reference(&decoded), ["part.f3d: 1"]);
        let messages = |code: F3dLossCode| {
            let losses = decoded.report().losses.iter();
            losses
                .filter(|loss| loss.code == code.kind())
                .map(|loss| loss.message.clone())
                .collect::<Vec<_>>()
        };
        assert!(messages(F3dLossCode::XrefPlacementIdentityAssumed).is_empty());
        for (code, record) in [
            (F3dLossCode::XrefPlacementUndecoded, "Some(11)"),
            (F3dLossCode::XrefPlacementPoseUnstated, "Some(10)"),
        ] {
            let messages = messages(code);
            assert_eq!(messages.len(), 1, "{messages:?}");
            for part in ["part.f3d", ROLE, record] {
                assert!(messages[0].contains(part), "{messages:?}");
            }
        }
    }
}

#[test]
fn the_closing_role_of_an_unread_placement_needs_its_target_and_its_closing_bytes() {
    let qualified = format!("{ROLE}_urn:adsk.wipprod:fs.file:vf.example?version=1");
    for role in [ROLE, qualified.as_str()] {
        let frame = carrier(role, true, Some(MATRIX));
        let read = |frame: &[u8]| Some(super::super::legacy_closing_role(frame)?.to_string());
        assert_eq!(read(&frame).as_deref(), Some(role));
        let end = frame.len();
        assert_eq!(read(&frame[..end - 1]), None);
        // The zero byte, the presence and the target of the owner reference,
        // and the entity of the first target.
        for (at, value) in [
            (end - 12, 1),
            (end - 11, 0),
            (end - 10, 0),
            (prefix::TARGET_REFERENCE + 1, 0),
        ] {
            let mut changed = frame.clone();
            changed[at] = value;
            assert_eq!(read(&changed), None, "byte {at}");
        }
    }
}

/// The number of occurrences of each external reference, after the target of
/// the reference. An occurrence names the id of the native record of its
/// reference.
fn occurrences_by_reference(decoded: &DecodeResult) -> Vec<String> {
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let external = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| occurrence.native_ref.as_ref())
        .map(cadmpeg_ir::ids::Identity::as_str)
        .filter(|id| id.contains("xref:reference#"))
        .collect::<Vec<_>>();
    let mut named = 0;
    let mut counts = Vec::new();
    for reference in &native.xref_references {
        let count = external.iter().filter(|id| **id == reference.id).count();
        named += count;
        counts.push(format!("{}: {count}", reference.relative_path.as_str()));
    }
    assert_eq!(named, external.len());
    counts.sort();
    counts
}

/// The `Properties.dat` of an assembly document.
fn framed_properties() -> Vec<u8> {
    let properties = br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut framed = u32::try_from(properties.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    framed.extend_from_slice(properties);
    framed
}

/// A document whose component `200`, with the owner record 201, has two
/// instances, the placements 401 and 404, and holds a prefixed placement of
/// `part.f3d`. Each of `own_poses` adds a component path that places the
/// instance below one of these two at a pose in the root component.
fn placement_below_a_repeated_component(own_poses: &[(u64, [[f64; 4]; 4])]) -> Vec<u8> {
    let (mut frame, _) = prefixed(false, None, 0, Some(MATRIX));
    let owner = frame.len() - 10;
    frame[owner..owner + 8].copy_from_slice(&201_u64.to_le_bytes());
    // The payload follows the class tag and the low half of the record index.
    let mut records = vec![ExtraRecord {
        type_guid: super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
        version: 2,
        module: "Component",
        entity: u32::try_from(RECORD).unwrap(),
        payload: frame[11..].to_vec(),
    }];
    for (entity, &(owner, pose)) in (600..).zip(own_poses) {
        let root = LegacyTestElem::Xdoc {
            entity: 3,
            identity: 71,
            type_guid: "E03784ED-5E19-4E14-B9F2-3B07017018CD",
        };
        let chain = [LegacyTestElem::Local(owner), LegacyTestElem::Local(RECORD)];
        let path =
            legacy_carrier_bytes(u64::from(entity), &[chain[0], chain[1], root], &chain, pose);
        records.push(ExtraRecord {
            type_guid: super::super::COMPONENT_PATH_TYPE_GUID,
            version: 1,
            module: "CommonData",
            entity,
            payload: path[11..].to_vec(),
        });
    }
    let (bulk, meta) = nested_local_component_design_with(&[], &[], &records);
    let redirections =
        crate::test_support::assembly_fixture::redirections_json("root.f3d", &[("part.f3d", ROLE)]);
    // The body map of the design names this body.
    crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
        &[
            ("Properties.dat", &framed_properties()),
            ("RedirectionsStream.dat", redirections.as_bytes()),
        ],
    )
}

/// The owner definition states the placement once, and each placement of the
/// owner instances it.
#[test]
fn each_instance_of_the_owner_holds_the_prefixed_placement_and_names_its_record() {
    let decoded = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(placement_below_a_repeated_component(&[])),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(occurrences_by_reference(&decoded), ["part.f3d: 1"]);
    let reference =
        &crate::test_support::native_fixture::f3d_native(decoded.ir()).xref_references[0];
    let model = &decoded.ir().model;
    let placed = model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence.native_ref == cadmpeg_ir::native::native_record_id(&reference.id)
        })
        .unwrap();
    assert_eq!(
        placed.transform.unwrap().affine_rows(),
        [
            [0.0, -1.0, 0.0, 20.0],
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 0.0, 1.0, 40.0],
        ]
    );
    let owner = crate::tree::owner_of(model, &placed.id).unwrap();
    assert!(!owner.is_root());
    let expanded = crate::tree::expand(
        &cadmpeg_core::decode::ResourceLimits::default(),
        &model.product_definitions,
        &model.occurrences,
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    let holders = expanded
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype == placed.prototype)
        .map(|occurrence| expanded.parents[&occurrence.id].clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(holders.len(), 2);
    for holder in expanded
        .occurrences
        .iter()
        .filter(|o| holders.contains(&o.id))
    {
        assert_eq!(holder.prototype, owner.id);
    }
    assert!(!charged(&decoded, F3dLossCode::XrefOwnerUnresolved));
}

#[test]
fn a_merged_member_keeps_the_record_of_its_prefixed_placement() {
    use crate::test_support::assembly_fixture::{f3d_with_xref_placements, f3z_archive};

    let top = f3d_with_xref_placements(
        "assembly-design",
        "top.f3d",
        &[("root.f3d", ROLE, MATRIX)],
        None,
    );
    let part = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let archive = f3z_archive(
        "top.f3d",
        &[
            ("top.f3d", &top),
            ("root.f3d", &placement_below_a_repeated_component(&[])),
            ("part.f3d", &part),
        ],
    );
    let decoded = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(archive),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        occurrences_by_reference(&decoded),
        ["part.f3d: 1", "root.f3d: 1"]
    );
    assert!(!charged(&decoded, F3dLossCode::XrefMemberMissing));
    assert!(!charged(&decoded, F3dLossCode::XrefPlacementUndecoded));
}

fn charged(decoded: &DecodeResult, code: F3dLossCode) -> bool {
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code == code.kind())
}

/// A `Component Insert` scope adds an occurrence of its own only while the
/// carrier of its relation does not read.
#[test]
fn an_insert_whose_relation_names_a_prefixed_placement_joins_its_occurrence() {
    for (ordinal_prefix, joined) in [(0, true), (1, true), (2, false)] {
        let (mut bulk, _) = prefixed(false, None, ordinal_prefix, Some(MATRIX));
        bulk[4..7].copy_from_slice(b"256");
        let base = u64::try_from(bulk.len()).unwrap();
        let record = u32::try_from(RECORD).unwrap();
        let (insert, [relation, scope]) =
            unbound_matrix_insert(record, record + 1, [4.0, 5.0, 6.0]);
        bulk.extend(insert);
        let meta = super::design_metastream_with_records(
            &[
                (
                    super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
                    "",
                    2,
                    "Component",
                    &[RECORD],
                ),
                (relation.0, "", 1, "Fusion", &[relation.1]),
                (scope.0, "", 1, "Fusion", &[scope.1]),
            ],
            &[
                (RECORD, 0),
                (relation.1, base + relation.2),
                (scope.1, base + scope.2),
            ],
        );
        let decoded = crate::F3dCodec
            .decode(
                &mut std::io::Cursor::new(super::document_with_streams(ROLE, &meta, &bulk)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let occurrences = &decoded.ir().model.occurrences;
        assert_eq!(occurrences.len(), if joined { 1 } else { 2 });
        assert_eq!(occurrences_by_reference(&decoded), ["part.f3d: 1"]);
        for code in [
            F3dLossCode::ComponentInsertContainerAssumed,
            F3dLossCode::ComponentInsertLegacyFrameAssumed,
            F3dLossCode::FeatureComponentInsertMembershipAssumed,
            F3dLossCode::XrefPlacementUndecoded,
            F3dLossCode::XrefPlacementIdentityAssumed,
        ] {
            assert_eq!(charged(&decoded, code), !joined, "{code:?}");
        }
    }
}

fn decode(document: Vec<u8>) -> DecodeResult {
    crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(document),
            &DecodeOptions::default(),
        )
        .unwrap()
}

/// The messages of `xref.placement-pose-unstated`.
fn unstated_poses(decoded: &DecodeResult) -> Vec<String> {
    assert!(!charged(decoded, F3dLossCode::XrefOwnedPoseNative));
    let losses = decoded.report().losses.iter();
    losses
        .filter(|loss| loss.code == F3dLossCode::XrefPlacementPoseUnstated.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_placement_is_charged_while_one_of_its_instances_keeps_the_insertion_frame() {
    use crate::test_support::assembly_fixture::{f3d_with_xref_placements, f3z_archive};

    let elsewhere = MATRIX;
    let part = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let insertions = [ROLE, "bbbbcccc-dddd-eeee-ffff-000011112222"]
        .map(|role| ("root.f3d", role, crate::xref::IDENTITY_ROWS));
    let top = |insertions| f3d_with_xref_placements("assembly-design", "top.f3d", insertions, None);
    let (once, twice) = (top(&insertions[..1]), top(&insertions[..]));
    for (own_poses, kept) in [
        (&[][..], Some(2)),
        (&[(401, elsewhere)][..], Some(1)),
        (&[(404, AT_INSERTION)][..], Some(1)),
        (&[(401, elsewhere), (404, AT_INSERTION)][..], None),
    ] {
        let root = placement_below_a_repeated_component(own_poses);
        let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", &part)]);
        let below = |top: &[u8]| {
            f3z_archive(
                "top.f3d",
                &[("top.f3d", top), ("root.f3d", &root), ("part.f3d", &part)],
            )
        };
        let (once, twice) = (below(&once), below(&twice));
        for (document, times, member) in [
            (root, 1, false),
            (archive, 1, false),
            (once, 1, true),
            (twice, 2, true),
        ] {
            let messages = unstated_poses(&decode(document))
                .into_iter()
                .filter(|message| message.contains("part.f3d"))
                .collect::<Vec<_>>();
            let Some(kept) = kept else {
                assert!(messages.is_empty(), "{messages:?}");
                continue;
            };
            assert_eq!(messages.len(), 1, "{messages:?}");
            let (kept, placed) = (kept * times, 2 * times);
            let count = format!("and {kept} of its {placed} placed instance(s) keep that frame");
            assert!(messages[0].contains(&count), "{messages:?}");
            assert!(messages[0].contains("Some(10)"), "{messages:?}");
            assert_eq!(messages[0].starts_with("xref "), member, "{messages:?}");
        }
    }
}

/// The poses do not move the instances, so only the paths show that they are
/// placed.
#[test]
fn an_own_path_that_repeats_the_insertion_frame_places_its_instance() {
    let decoded = decode(placement_below_a_repeated_component(&[
        (401, AT_INSERTION),
        (404, AT_INSERTION),
    ]));
    let messages = unstated_poses(&decoded);
    assert!(messages.is_empty(), "{messages:?}");
    assert!(charged(&decoded, F3dLossCode::XrefOwnedPose));
    assert_eq!(occurrences_by_reference(&decoded), ["part.f3d: 1"]);
    let placed = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            let native_ref = occurrence.native_ref.as_ref();
            native_ref.is_some_and(|id| id.as_str().contains("xref:reference#"))
        })
        .unwrap();
    assert_eq!(
        placed.transform.unwrap().affine_rows(),
        [
            [0.0, -1.0, 0.0, 20.0],
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 0.0, 1.0, 40.0],
        ]
    );
}

/// The form of a component path that names the placement [`RECORD`] inside the
/// inserted design.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ContainedPath {
    /// The path states no inline type.
    Untagged,
    /// The local element states its type inline.
    Inline,
    /// The root component is that of the design that the placement inserts.
    Nested,
}

/// The component path `entity` of class `class`: a root component, the
/// placement [`RECORD`] of the document, then the placement [`RECORD`] of the
/// design that it inserts.
fn contained_path(form: ContainedPath, class: u32, entity: u64, pose: [[f64; 4]; 4]) -> Vec<u8> {
    let root = if form == ContainedPath::Nested {
        "ccccdddd-eeee-ffff-0000-111122223333"
    } else {
        ROLE
    };
    let local = if form == ContainedPath::Inline {
        let mut typed = Vec::new();
        typed_local_reference(
            &mut typed,
            RECORD,
            super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
        );
        typed
    } else {
        local_reference(RECORD)
    };
    let elements = [
        typed_cross_document_reference(250, "E03784ED-5E19-4E14-B9F2-3B07017018CD", root),
        local,
        typed_cross_document_reference(RECORD, super::super::OCCURRENCE_PLACEMENT_TYPE_GUID, ROLE),
    ];
    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, &class.to_string());
    bytes.extend_from_slice(&entity.to_le_bytes());
    lp_ascii(&mut bytes, "");
    bytes.push(1);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    for (discriminator, element) in (0_u32..).zip(elements) {
        bytes.extend(element);
        bytes.extend_from_slice(&discriminator.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    for value in pose.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(local_reference(RECORD));
    bytes.push(2);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    for target in [8, 3, 6] {
        bytes.extend(local_reference(target));
    }
    bytes
}

/// A path that names the contained placement and places the insertion, or
/// places nothing, leaves the contained placement at its insertion frame.
#[test]
fn a_contained_path_states_the_pose_of_the_placement_that_it_places() {
    use crate::test_support::assembly_fixture::{
        f3d_with_xref_placements_and_records, f3z_archive,
    };
    use ContainedPath::{Inline, Nested, Untagged};

    let (frame, _) = prefixed(false, None, 0, Some(MATRIX));
    let inserted = super::document_with_placement(ROLE, frame);
    let part = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    // Each path states the insertion frame, moved along x by its distance in
    // centimetres. The insertion stands at the identity.
    for (form, moved, insertion_x, contained_x, kept, disagree) in [
        (Untagged, &[5.0][..], 50.0, 20.0, true, false),
        (Untagged, &[5.0, 6.0][..], 0.0, 20.0, true, true),
        (Nested, &[5.0][..], 50.0, 20.0, true, false),
        (Inline, &[5.0, 6.0][..], 0.0, 20.0, true, true),
        (Inline, &[5.0][..], 0.0, 70.0, false, false),
        (Inline, &[0.0][..], 0.0, 20.0, false, false),
    ] {
        let case = format!("{form:?} {moved:?}");
        let mut paths = Vec::new();
        let mut records = Vec::new();
        for ((class, entity), x) in (257..).zip(RECORD + 1..).zip(moved) {
            let mut pose = MATRIX;
            pose[0][3] += x;
            records.push((
                super::super::COMPONENT_PATH_TYPE_GUID,
                entity,
                u64::try_from(paths.len()).unwrap(),
            ));
            paths.extend(contained_path(form, class, entity, pose));
        }
        let top = f3d_with_xref_placements_and_records(
            "assembly-design",
            "top.f3d",
            &[("root.f3d", ROLE, crate::xref::IDENTITY_ROWS)],
            None,
            &paths,
            &records,
        );
        let decoded = decode(f3z_archive(
            "top.f3d",
            &[
                ("top.f3d", &top),
                ("root.f3d", &inserted),
                ("part.f3d", &part),
            ],
        ));
        for (member, expected) in [(false, insertion_x), (true, contained_x)] {
            let xs = decoded
                .ir()
                .model
                .occurrences
                .iter()
                .filter(|occurrence| {
                    occurrence.native_ref.as_ref().is_some_and(|id| {
                        id.as_str().contains("xref:reference#")
                            && id.as_str().contains('@') == member
                    })
                })
                .map(|occurrence| occurrence.transform.unwrap_or_default().rows()[0][3])
                .collect::<Vec<_>>();
            assert_eq!(xs.len(), 1, "{case}");
            assert!((xs[0] - expected).abs() < 1e-9, "{case} {member}: {xs:?}");
        }
        assert_eq!(
            charged(&decoded, F3dLossCode::XrefContainedPoseDisagrees),
            disagree,
            "{case}"
        );
        assert_eq!(
            charged(&decoded, F3dLossCode::XrefContainedPose),
            !disagree,
            "{case}"
        );
        let messages = unstated_poses(&decoded);
        assert_eq!(messages.len(), usize::from(kept), "{case}: {messages:?}");
        for message in messages {
            assert!(message.contains("part.f3d"), "{case}: {message}");
            assert!(
                message.contains("and 1 of its 1 placed instance(s)"),
                "{case}: {message}"
            );
        }
    }
}

/// A document that derives from `root.f3d` and places nothing.
fn deriving_document() -> Vec<u8> {
    const ENTITY: u64 = 20;
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, "256");
    bulk.extend_from_slice(&ENTITY.to_le_bytes());
    lp_ascii(&mut bulk, "");
    bulk.push(1);
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut bulk, crate::manifest::GENERATED_ASSET_FOLDER_GUID);
    // The root component of the source.
    bulk.push(1);
    bulk.extend_from_slice(&3_u64.to_le_bytes());
    bulk.push(1);
    bulk.extend_from_slice(&71_u64.to_le_bytes());
    bulk.push(0);
    lp_ascii(&mut bulk, "E03784ED-5E19-4E14-B9F2-3B07017018CD");
    bulk.push(0);
    for text in ["source", "source", "ExternalDerived"] {
        lp_utf16(&mut bulk, text);
    }
    bulk.extend_from_slice(&1_u64.to_le_bytes());
    lp_utf16(&mut bulk, "Derived from source");
    let meta = super::design_metastream_with_records(
        &[(
            crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE,
            "",
            4,
            "Fusion",
            &[ENTITY],
        )],
        &[(ENTITY, 0)],
    );
    let redirections =
        crate::test_support::assembly_fixture::redirections_json("top.f3d", &[("root.f3d", ROLE)])
            .replace(r#""type":"XREF""#, r#""type":"DERIVED""#);
    crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets(
        &[],
        &bulk,
        &meta,
        &[
            ("Properties.dat", &framed_properties()),
            ("RedirectionsStream.dat", redirections.as_bytes()),
        ],
    )
}

#[test]
fn a_derive_source_is_charged_by_the_poses_of_its_own_instances() {
    for (own_poses, kept) in [
        (&[][..], Some(2)),
        (&[(401, MATRIX)][..], Some(1)),
        (&[(401, MATRIX), (404, MATRIX)][..], None),
    ] {
        let decoded = decode(crate::test_support::assembly_fixture::f3z_archive(
            "top.f3d",
            &[
                ("top.f3d", &deriving_document()),
                ("root.f3d", &placement_below_a_repeated_component(own_poses)),
            ],
        ));
        assert!(decoded.ir().model.occurrences.is_empty());
        // The pose passes of the source describe no output.
        assert!(!charged(&decoded, F3dLossCode::XrefOwnedPose));
        let messages = unstated_poses(&decoded);
        assert_eq!(messages.len(), usize::from(kept.is_some()), "{messages:?}");
        for (message, kept) in messages.iter().zip(kept) {
            let count = format!("and {kept} of its 2 placed instance(s) keep that frame");
            assert!(message.contains(&count), "{message}");
            assert!(message.starts_with("xref root.f3d: "), "{message}");
        }
    }
}

/// The unreadable scalar of a work axis is a part that the scope of the axis
/// contains, not the document.
#[test]
fn a_derive_source_with_a_given_up_part_of_a_scope_is_merged_with_its_losses() {
    let source =
        crate::test_support::zip_fixture::f3d_with_work_axis(&[], "source", true, &[], false);
    let decoded = decode(crate::test_support::assembly_fixture::f3z_archive(
        "top.f3d",
        &[("top.f3d", &deriving_document()), ("root.f3d", &source)],
    ));
    let unreadable = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "decode/record.unreadable")
        .collect::<Vec<_>>();
    assert_eq!(unreadable.len(), 1, "{unreadable:?}");
    assert!(
        unreadable[0].message.starts_with("xref root.f3d: "),
        "{unreadable:?}"
    );
    let stream = given_up_stream(unreadable[0], decoded.source_fidelity());
    assert!(crate::ids::member_key(stream).is_some(), "{stream}");
    // The derive names the merged document, not an external one beside it.
    assert!(decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .all(|definition| !matches!(
            definition.storage,
            cadmpeg_ir::products::Storage::External(_)
        )));
}

#[test]
fn a_placement_that_no_reference_takes_is_charged_without_a_table_that_names_it() {
    let (frame, _) = prefixed(false, None, 0, Some(MATRIX));
    let role = "99999999-cccc-dddd-eeee-ffff00001111";
    let messages = unstated_poses(&decode(super::document_with_placement(role, frame)));
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("places no occurrence"), "{messages:?}");
}
