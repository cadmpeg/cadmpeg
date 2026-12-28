// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{
    f3d_with_identity_xrefs, f3d_with_redirections_json, f3d_without_brep, redirections_json,
};
use cadmpeg_core::serde_erase::json;

#[test]
fn placement_admission_preserves_existing_identity_with_or_without_derived_rows() {
    for (admitted, mixed) in [(false, false), (false, true), (true, false)] {
        let targets = [("child.f3d", XREF_ROLE)];
        let root = if admitted {
            f3d_with_identity_xrefs("assembly-design", "root.f3d", &targets)
        } else if mixed {
            let mut table: serde_json::Value = serde_json::from_str(&redirections_json(
                "root.f3d",
                &[("child.f3d", XREF_ROLE), ("source.f3d", "source-role")],
            ))
            .unwrap();
            table["references"][1]["type"] = "DERIVED".into();
            f3d_with_redirections_json("assembly-design", &json::to_vec(&table).unwrap())
        } else {
            f3d_without_brep("assembly-design", "root.f3d", &targets)
        };
        let child =
            f3d_with_identity_xrefs("assembly-design", "child.f3d", &[("leaf.f3d", XREF_ROLE)]);
        let leaf = f3d_with_smbh(&synthetic_geometry_smbh());
        let archive = f3z_archive(
            "root.f3d",
            &[
                ("root.f3d", &root),
                ("child.f3d", &child),
                ("leaf.f3d", &leaf),
            ],
        );
        let result = decode(archive.clone());
        assert_eq!(
            result.ir().geometry.bodies.len(),
            1,
            "admitted={admitted} mixed={mixed} {:?}",
            result.report()
        );
        assert_eq!(result.ir().model.occurrences.len(), 2);
        let native = f3d_native(result.ir());
        assert_eq!(native.xref_references.len(), 2);
        let reference = native
            .xref_references
            .iter()
            .find(|reference| reference.from.as_str() == "root.f3d")
            .unwrap();
        assert_eq!(reference.placement_source.is_some(), admitted);
        assert!(reference.transform.is_none());
        assert!(result.ir().model.occurrences.iter().all(|occurrence| {
            occurrence.transform == Some(cadmpeg_ir::transform::Transform::identity())
        }));
        assert_eq!(native.derived_references.len(), usize::from(mixed));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::XrefPlacementIdentityAssumed.kind())
                .count(),
            usize::from(!admitted)
        );
        assert_valid(&result);
    }
}

#[test]
fn unadmitted_existing_references_report_one_identity_warning_each() {
    let result = decode(f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("first.f3d", "role"), ("second.f3d", "role")],
    ));
    assert_eq!(result.ir().model.occurrences.len(), 2);
    assert!(result.ir().geometry.bodies.is_empty());
    assert_eq!(f3d_native(result.ir()).xref_references.len(), 2);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| { loss.code == F3dLossCode::XrefPlacementIdentityAssumed.kind() })
            .count(),
        2
    );
    let warnings = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::XrefPlacementIdentityAssumed.kind())
        .collect::<Vec<_>>();
    assert!(warnings.iter().all(
        |loss| loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains("placement did not decode")
            && loss.message.contains("identity without proof")
    ));
    assert_valid(&result);
}

#[test]
fn control_one_follows_either_attribute_block_in_a_complete_placement() {
    use crate::layout::legacy_attributed_external_placement_attributes as attributes;
    use crate::layout::legacy_attributed_external_placement_empty_attributes as empty;
    use crate::layout::legacy_attributed_external_placement_members as members;
    use crate::layout::legacy_attributed_external_placement_prefix as prefix;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
    use cadmpeg_ir::codec::Codec;

    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let matrix = crate::test_support::translation(2.0, 3.0, 4.0);
    let properties = br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut properties_entry = u32::try_from(properties.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    properties_entry.extend_from_slice(properties);
    for properties in [false, true] {
        for transform in [None, Some(matrix)] {
            for (control, truncated, admitted) in
                [(1_u16, false, true), (2, false, false), (1, true, false)]
            {
                let mut frame = crate::test_support::legacy_attributed_external_placement(
                    role, properties, transform,
                );
                let control_at = prefix::LEN
                    + if properties {
                        attributes::LEN
                    } else {
                        empty::LEN
                    }
                    + members::CONTROL;
                frame[control_at..control_at + 2].copy_from_slice(&control.to_le_bytes());
                if truncated {
                    frame.pop();
                }
                frame[crate::layout::indexed_design_record_header::CLASS_TAG..prefix::ENTITY]
                    .copy_from_slice(b"256");
                let meta = design_metastream_with_records(
                    &[(OCCURRENCE_PLACEMENT_TYPE_GUID, "", 2, "Component", &[10])],
                    &[(10, 0)],
                );
                let redirections = redirections_json("root.f3d", &[("part.f3d", role)]);
                let archive = crate::test_support::zip_fixture::manifest_archive(&[
                    ("Properties.dat", &properties_entry),
                    ("FusionAssetName[Active]/Design1/BulkStream.dat", &frame),
                    ("FusionAssetName[Active]/Design1/MetaStream.dat", &meta),
                    ("RedirectionsStream.dat", redirections.as_bytes()),
                ]);
                let decoded = crate::F3dCodec
                    .decode(&mut Cursor::new(archive), &DecodeOptions::default())
                    .unwrap();
                let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
                assert_eq!(native.xref_references.len(), 1);
                let reference = &native.xref_references[0];
                assert_eq!(reference.placement_source.is_some(), admitted);
                assert_eq!(
                    decoded.report().losses.iter().any(|loss| {
                        loss.code == crate::loss::F3dLossCode::XrefPlacementUndecoded.kind()
                    }),
                    !admitted,
                );
                if admitted {
                    assert_eq!(
                        reference
                            .transform
                            .map(cadmpeg_f3d_native::records::xref::XrefPlacementTransform::rows),
                        transform,
                    );
                    let occurrence = decoded
                        .ir()
                        .model
                        .occurrences
                        .iter()
                        .find(|occurrence| {
                            occurrence.native_ref
                                == cadmpeg_ir::native::native_record_id(&reference.id)
                        })
                        .unwrap();
                    let offset = if transform.is_some() {
                        [20.0, 30.0, 40.0]
                    } else {
                        [0.0; 3]
                    };
                    assert_eq!(
                        occurrence.transform.unwrap().affine_rows(),
                        [
                            [1.0, 0.0, 0.0, offset[0]],
                            [0.0, 1.0, 0.0, offset[1]],
                            [0.0, 0.0, 1.0, offset[2]],
                        ]
                    );
                }
            }
        }
    }
}
