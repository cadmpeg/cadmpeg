// SPDX-License-Identifier: Apache-2.0
//! Two-element own component paths whose closing chain names local owners.

use std::io::{Cursor, Write};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use zip::CompressionMethod;

use super::OCCURRENCE_PLACEMENT;
use crate::loss::F3dLossCode;
use crate::test_support::appended_records::with_records;
use crate::test_support::assembly_fixture::redirections_json;
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::own_path_fixture::{component_path, own_path};
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{
    cross_document_reference, local_reference, typed_cross_document_reference,
    typed_local_reference,
};
use crate::F3dCodec;

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const IDENTITY: u64 = 0x0102_0304_0506_0708;
const PLACEMENT: u64 = 10;

fn translation(x: f64) -> [[f64; 4]; 4] {
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = x;
    rows
}

fn legacy_target() -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend(3_u64.to_le_bytes());
    bytes.push(1);
    bytes.extend(IDENTITY.to_le_bytes());
    bytes.push(0);
    bytes.extend(36_u32.to_le_bytes());
    bytes.extend(ROOT_COMPONENT.as_bytes());
    bytes.push(0);
    bytes
}

fn typed_local(target: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    typed_local_reference(&mut bytes, target, OCCURRENCE_PLACEMENT);
    bytes
}

#[test]
fn the_closing_chain_of_a_two_element_path_gives_the_owners_of_its_pose() {
    let local: fn(u64) -> Vec<u8> = local_reference;
    let magic = crate::metastream::MODERN_SERIALIZER_MAGIC;
    let targets = [
        (
            typed_cross_document_reference(250, ROOT_COMPONENT, ROLE),
            None,
        ),
        (legacy_target(), Some(IDENTITY)),
    ];
    for (target, identity) in targets {
        for reference in [local, typed_local] {
            for local_first in [false, true] {
                for transform in [None, Some(translation(12.0))] {
                    for tagged in [false, true] {
                        let magic = tagged.then_some(magic);
                        let elements = if local_first {
                            [reference(PLACEMENT), target.clone()]
                        } else {
                            [target.clone(), reference(PLACEMENT)]
                        };
                        let record = |chain: &[u64]| {
                            let chain = chain.iter().map(|&at| reference(at)).collect::<Vec<_>>();
                            component_path(11, elements.clone(), &chain, transform, tagged)
                        };
                        let owned = record(&[20, 21, PLACEMENT]);
                        let pose = super::super::super::owned_component_path_pose(&owned, magic)
                            .expect("a chain with owners gives an own pose");
                        assert_eq!(pose.carrier_record_index, 11);
                        assert_eq!(pose.placement_record_index, PLACEMENT);
                        assert_eq!(pose.owner_record_indices, [21, 20]);
                        assert_eq!(pose.legacy_identity, identity);
                        assert_eq!(pose.role, if identity.is_none() { ROLE } else { "" });
                        assert_eq!(pose.transform, transform);
                        assert!(super::super::super::component_path_pose(&owned, magic).is_none());
                        assert!(super::super::super::owned_path_states_chain(&owned));

                        // The placement alone, a chain that does not end with the
                        // placement, and no chain name no owner.
                        for chain in [&[PLACEMENT][..], &[7], &[20, PLACEMENT, 21], &[]] {
                            let body = record(chain);
                            assert!(
                                super::super::super::owned_component_path_pose(&body, magic)
                                    .is_none(),
                                "{chain:?}"
                            );
                            let pose = super::super::super::component_path_pose(&body, magic)
                                .expect("a current pose");
                            assert_eq!(pose.placement_record_index, PLACEMENT);
                            assert_eq!(pose.transform, transform);
                        }
                        // Both kinds state a pose of the placement.
                        for chain in [&[20, PLACEMENT][..], &[PLACEMENT]] {
                            assert_eq!(
                                super::super::super::posed_placement(&record(chain), magic),
                                Some(PLACEMENT)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_path_to_another_target_type_does_not_take_owners_from_its_chain() {
    let body = component_path(
        11,
        [
            cross_document_reference(250, ROLE),
            local_reference(PLACEMENT),
        ],
        &[local_reference(20), local_reference(PLACEMENT)],
        Some(translation(12.0)),
        false,
    );
    assert!(super::super::super::owned_component_path_pose(&body, None).is_none());
    assert!(super::super::super::component_path_pose(&body, None).is_some());
}

/// The stored `Properties.dat` payload of an assembly document.
fn assembly_properties() -> Vec<u8> {
    let properties = br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut framed = u32::try_from(properties.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    framed.extend(properties);
    framed
}

#[test]
fn a_legacy_chain_record_names_the_target_entity_and_the_identity_of_its_placement() {
    let frame = crate::test_support::legacy_attributed_external_placement(ROLE, false, None);
    let record = |entity: u64, identity: u64| {
        let mut target = legacy_target();
        target[1..9].copy_from_slice(&entity.to_le_bytes());
        target[10..18].copy_from_slice(&identity.to_le_bytes());
        component_path(
            11,
            [target, local_reference(PLACEMENT)],
            &[local_reference(20), local_reference(PLACEMENT)],
            Some(translation(12.0)),
            false,
        )
    };
    for (entity, identity, named) in [
        (3, IDENTITY, true),
        (4, IDENTITY, false),
        (3, IDENTITY + 1, false),
    ] {
        let body = record(entity, identity);
        let pose = super::super::super::owned_component_path_pose(&body, None).unwrap();
        assert_eq!(pose.names(ROLE, &frame), named, "{entity} {identity}");
        let mut reference: crate::records::xref::XrefReference =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "f3d:xref:reference#0", "ordinal": 0, "from": "root.f3d",
                "relative_path": "part.f3d", "neutron_role": ROLE, "neutron_data": ""
            }))
            .unwrap();
        reference.placement_source = Some(crate::records::xref::XrefPlacementSource {
            frame_bytes: frame.clone().into(),
            occurrence_guid: None,
            stream: "s".to_owned(),
            carrier_record_index: PLACEMENT,
            owner: None,
        });
        reference.owned_poses = vec![crate::records::xref::XrefOwnedPose {
            carrier_record_index: pose.carrier_record_index,
            frame_bytes: body.into(),
            owner_record_indices: pose.owner_record_indices,
            transform: pose.transform.map(|rows| rows.try_into().unwrap()),
            superseded: false,
        }];
        assert_eq!(super::super::super::owned_poses_match(&reference), named);
    }
}

/// A placement at 7 cm that states no owner.
fn placement() -> Vec<u8> {
    super::super::occurrence_record_with_serializer_magic(
        ROLE,
        PLACEMENT,
        &[1],
        Some(translation(7.0)),
        Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
    )
}

/// A document that merges no member, with one placement and own paths at
/// 12 cm, 13 cm and so on with these chains.
fn document(mut placement: Vec<u8>, chains: &[&[u64]]) -> Vec<u8> {
    placement[4..7].copy_from_slice(b"256");
    let mut bulk = placement;
    let mut records = vec![(PLACEMENT, 0)];
    for (record, chain) in (11_u32..).zip(chains) {
        records.push((u64::from(record), u64_from_index(bulk.len())));
        let pose = translation(f64::from(record) + 1.0);
        bulk.extend(own_path(u64::from(record), ROLE, PLACEMENT, chain, pose));
    }
    let paths = records
        .iter()
        .skip(1)
        .map(|(record, _)| *record)
        .collect::<Vec<_>>();
    let meta = design_metastream_with_records(
        &[
            (
                super::super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
                "",
                2,
                "Component",
                &[PLACEMENT],
            ),
            (
                super::super::super::COMPONENT_PATH_TYPE_GUID,
                "",
                0,
                "CommonData",
                paths.as_slice(),
            ),
        ],
        &records,
    );
    let framed = assembly_properties();
    let redirections = redirections_json("root.f3d", &[("part.f3d", ROLE)]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [
        ("Properties.dat", framed.as_slice()),
        ("RedirectionsStream.dat", redirections.as_bytes()),
        (
            "FusionAssetName[Active]/Design1/MetaStream.dat",
            meta.as_slice(),
        ),
        (
            "FusionAssetName[Active]/Design1/BulkStream.dat",
            bulk.as_slice(),
        ),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_document_without_members_places_a_placement_without_owner_by_its_own_path() {
    for (chain, chained) in [(&[20, PLACEMENT][..], true), (&[PLACEMENT], false)] {
        let bytes = document(placement(), &[chain]);
        let decoded = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let native = f3d_native(decoded.ir());
        let [reference] = native.xref_references.as_slice() else {
            panic!("one reference");
        };
        assert!(reference.placement_source.as_ref().unwrap().owner.is_none());
        assert_eq!(reference.owned_poses.len(), usize::from(chained));
        assert_eq!(reference.current_pose.is_none(), chained);
        // The placement states no owner, so the occurrence is at the root and
        // the pose is a world pose for either chain.
        let [occurrence] = decoded.ir().model.occurrences.as_slice() else {
            panic!("one occurrence");
        };
        assert!((occurrence.transform.unwrap().rows()[0][3] - 120.0).abs() < 1e-9);
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::XrefOwnedPoseNative.kind()));
    }
}

#[test]
fn a_compact_placement_that_no_own_path_places_reports_its_insertion_frame() {
    // Of two owner chains without a known owner none is selected.
    for (chains, unstated) in [
        (&[&[20, PLACEMENT][..]][..], 0),
        (&[&[20, PLACEMENT], &[21, PLACEMENT]], 1),
    ] {
        let compact = super::super::compact_legacy_placement::compact_record(
            PLACEMENT,
            1,
            Some(translation(7.0)),
        );
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(document(compact, chains)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let [occurrence] = decoded.ir().model.occurrences.as_slice() else {
            panic!("one occurrence");
        };
        let x = if unstated == 0 { 120.0 } else { 70.0 };
        assert!((occurrence.transform.unwrap().rows()[0][3] - x).abs() < 1e-9);
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::XrefPlacementPoseUnstated.kind())
                .count(),
            unstated,
            "{chains:?}"
        );
    }
}

/// The nested component design with one placement in the component `owner`
/// and one own path of it. Occurrences 401 and 404 place component 201 in the
/// root component 101, and occurrences 402 and 403 place component 301 in 201.
fn nested_document(owner: u64, chain: &[u64]) -> Vec<u8> {
    let mut placement =
        super::super::repeated_target_occurrence_record(ROLE, PLACEMENT, 1, Some(translation(7.0)));
    placement.truncate(placement.len() - local_reference(owner).len());
    placement.extend(local_reference(owner));
    let design = with_records(
        crate::test_support::component_design::nested_local_component_design(&[300]),
        (
            super::super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
            2,
            "Component",
        ),
        &[(PLACEMENT, placement)],
    );
    let (bulk, meta) = with_records(
        design,
        (
            super::super::super::COMPONENT_PATH_TYPE_GUID,
            0,
            "CommonData",
        ),
        &[(11, own_path(11, ROLE, PLACEMENT, chain, translation(12.0)))],
    );
    f3d_with_breps_design_and_assets(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
        &[
            ("Properties.dat", &assembly_properties()),
            (
                "RedirectionsStream.dat",
                redirections_json("root.f3d", &[("part.f3d", ROLE)]).as_bytes(),
            ),
        ],
    )
}

#[test]
fn a_document_marks_the_own_path_that_no_present_chain_equals() {
    const MODULE: u64 = 201;
    const ROOT: u64 = 101;
    for (owner, chain, owned, superseded) in [
        (MODULE, &[401, PLACEMENT][..], true, false),
        (MODULE, &[404, PLACEMENT], true, false),
        (MODULE, &[402, PLACEMENT], true, true),
        (MODULE, &[404, 401, PLACEMENT], true, true),
        (MODULE, &[PLACEMENT], false, true),
        // The record closes in another form, so its chain is not known.
        (MODULE, &[401, PLACEMENT, 21], false, false),
        (ROOT, &[401, PLACEMENT], true, true),
        (ROOT, &[PLACEMENT], false, false),
        // No component has the owner entity.
        (999, &[401, PLACEMENT], true, false),
        (999, &[PLACEMENT], false, false),
    ] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(nested_document(owner, chain)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let native = f3d_native(decoded.ir());
        let [reference] = native.xref_references.as_slice() else {
            panic!("one reference");
        };
        let source = reference.placement_source.as_ref().unwrap();
        assert_eq!(source.owner.as_ref().unwrap().target, owner);
        let current = reference.current_pose.as_ref().map(|pose| pose.superseded);
        let marks = reference
            .owned_poses
            .iter()
            .map(|pose| pose.superseded)
            .collect::<Vec<_>>();
        if owned {
            assert_eq!(
                (current, marks),
                (None, vec![superseded]),
                "{owner} {chain:?}"
            );
        } else {
            assert_eq!(
                (current, marks),
                (Some(superseded), Vec::new()),
                "{owner} {chain:?}"
            );
        }
        assert!(super::super::super::current_pose_matches(reference));
        assert!(super::super::super::owned_poses_match(reference));
    }
}
