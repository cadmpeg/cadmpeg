// SPDX-License-Identifier: Apache-2.0
//! Writer-domain synthetic tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use crate::test_support::native_fixture::{f3d_native, f3d_native_mut};
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_body_color_smbh,
    synthetic_geometry_with_body_decimal_color_chain_smbh,
    synthetic_geometry_with_body_truecolor_chain_smbh, synthetic_geometry_with_face_color_smbh,
    synthetic_geometry_with_transform_smbh,
};
use crate::test_support::zip_fixture::f3d_with_smbh;

#[test]
fn generated_f3d_rewrites_body_transform() {
    let source = f3d_with_smbh(&synthetic_geometry_with_transform_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    assert_eq!(f3d_native(decoded.ir()).transform_hints.len(), 1);
    assert!(!f3d_native(decoded.ir()).transform_hints[0].rotation);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 125.0],
        [0.0, 1.0, 0.0, -75.0],
        [0.0, 0.0, 1.0, 50.0],
    ])
    .expect("affine transform");
    edited.geometry.bodies[0].transform = Some(expected);
    f3d_native_mut(&mut edited).transform_hints[0].reflection = true;
    f3d_native_mut(&mut edited).body_native_keys[0].asm_body_key = Some(84);

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("body-transform regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().geometry.bodies[0].transform, Some(expected));
    assert!(!f3d_native(round_trip.ir()).transform_hints[0].rotation);
    assert!(f3d_native(round_trip.ir()).transform_hints[0].reflection);
    assert_eq!(
        f3d_native(round_trip.ir()).body_native_keys[0].asm_body_key,
        Some(84)
    );
}

#[test]
fn body_key_edit_does_not_rewrite_ordinal_design_selector() {
    let body = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").expect("identity grammar");
    let mut baseline = crate::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                crate::ids::ID_FORMAT,
            ),
            body: body.clone(),
            record_index: 1,
            body_ordinal: 0,
            source_brep: Some("BREP.source.smb".into()),
            asm_body_key: Some(436),
        });
    baseline.body_visibilities.push(
        crate::records::bodies::BodyVisibility::try_from(
            crate::records::bodies::BodyVisibilityWire {
                id: "f3d:design:body-visibility#0".into(),
                body,
                stream: "Design1/BulkStream.dat".into(),
                byte_offset: 20,
                asm_body_key_offset: 40,
                asm_body_key: 0,
                entity_suffix: 1,
                browser_node_entity: 2,
                visible: true,
                display: None,
            },
        )
        .unwrap(),
    );
    let mut target = baseline.clone();
    target.body_native_keys[0].asm_body_key = Some(500);

    let edits = crate::writer::patch::edits::validate_body_native_key_edits(
        crate::writer::patch::edits::PatchNatives {
            baseline: Some(&baseline),
            target: Some(&target),
        },
    )
    .expect("body-key edit");

    assert_eq!(edits.asm.get(&1), Some(&500));
    assert!(edits.design.is_empty());
}

fn ordinal_blob_body_key_edit(
    source_brep: Option<&str>,
    bound: bool,
    selector_ordinal: bool,
) -> Result<crate::writer::patch::edits::BodyNativeKeyEdits, cadmpeg_core::CodecError> {
    let body = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").expect("identity grammar");
    let mut baseline = crate::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                crate::ids::ID_FORMAT,
            ),
            body: body.clone(),
            record_index: 1,
            body_ordinal: 0,
            source_brep: source_brep.map(Into::into),
            asm_body_key: Some(436),
        });
    baseline.design_body_bindings.push(
        crate::records::bodies::DesignBodyBinding::try_from(
            crate::records::bodies::DesignBodyBindingWire {
                id: "f3d:Design1/BulkStream.dat:design-body-binding#40".into(),
                stream: "Design1/BulkStream.dat".into(),
                pair_count: 1,
                pair_ordinal: 0,
                asm_body_key: 0,
                asm_body_key_offset: 40,
                entity_suffix: 1,
                entity_suffix_offset: 48,
                blob_name: "BREP.source.smb".into(),
                blob_name_offset: 60,
                body: bound.then_some(body),
                component_owner: None,
                component_owner_unresolved: false,
                history_only: false,
                selector_ordinal,
                consumers: Vec::new(),
            },
        )
        .unwrap(),
    );
    let mut target = baseline.clone();
    target.body_native_keys[0].asm_body_key = Some(500);
    crate::writer::patch::edits::validate_body_native_key_edits(
        crate::writer::patch::edits::PatchNatives {
            baseline: Some(&baseline),
            target: Some(&target),
        },
    )
}

#[test]
fn body_key_edit_in_a_blob_read_by_ordinal_is_refused() {
    for (source_brep, bound) in [(Some("BREP.source.smb"), false), (None, true)] {
        let Err(error) = ordinal_blob_body_key_edit(source_brep, bound, true) else {
            panic!("a body-key edit in a blob read by ordinal is refused: {source_brep:?}");
        };
        assert!(
            error
                .to_string()
                .contains("blob whose body maps are read as ordinals"),
            "{error}"
        );
    }
}

#[test]
fn body_key_edit_in_a_blob_read_by_key_is_written() {
    let Ok(edits) = ordinal_blob_body_key_edit(Some("BREP.source.smb"), true, false) else {
        panic!("a body-key edit in a blob read by key is written");
    };
    assert_eq!(edits.asm.get(&1), Some(&500));
}

/// The pair at offset 40 belongs to the edited body and the pair at offset 140
/// to a body with the same key in another blob. A body of a blob that the
/// decoder does not solve has no entity.
fn pairs_of_a_body_key_edit(
    extension: &str,
    other: Option<cadmpeg_ir::ids::BodyId>,
) -> std::collections::BTreeSet<(u64, u64)> {
    let entity =
        |n: u32| cadmpeg_ir::ids::BodyId::mint(format!("f3d:brep:entity#{n}")).expect("identity");
    let mut baseline = crate::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                crate::ids::ID_FORMAT,
            ),
            body: entity(1),
            record_index: 1,
            body_ordinal: 0,
            source_brep: Some(format!("BREP.source.{extension}")),
            asm_body_key: Some(436),
        });
    for (offset, blob, body) in [(40, "source", Some(entity(1))), (140, "other", other)] {
        baseline.design_body_bindings.push(
            crate::records::bodies::DesignBodyBinding::try_from(
                crate::records::bodies::DesignBodyBindingWire {
                    id: format!("f3d:Design1/BulkStream.dat:design-body-binding#{offset}"),
                    stream: "Design1/BulkStream.dat".into(),
                    pair_count: 1,
                    pair_ordinal: 0,
                    asm_body_key: 436,
                    asm_body_key_offset: offset,
                    entity_suffix: offset,
                    entity_suffix_offset: offset + 8,
                    blob_name: format!("BREP.{blob}.{extension}"),
                    blob_name_offset: offset + 20,
                    body,
                    component_owner: None,
                    component_owner_unresolved: false,
                    history_only: false,
                    selector_ordinal: false,
                    consumers: Vec::new(),
                },
            )
            .unwrap(),
        );
        baseline.design_material_assignments.push(
            crate::records::references::DesignMaterialAssignment {
                id: format!("f3d:Design1/BulkStream.dat:material-assignment#{offset}"),
                asm_body_key: 436,
                asm_body_key_offset: offset,
                entity_suffix_offset: offset + 8,
                entity_id: format!("0_{offset}").try_into().unwrap(),
                entity_id_offset: offset + 200,
                visual_guid: String::from("11111111-2222-3333-4444-555555555551")
                    .try_into()
                    .unwrap(),
                visual_guid_offset: offset + 220,
                physical_token: None,
                visual_preset: None,
            },
        );
    }
    let mut target = baseline.clone();
    target.body_native_keys[0].asm_body_key = Some(500);
    let mut edits = crate::writer::patch::edits::validate_body_native_key_edits(
        crate::writer::patch::edits::PatchNatives {
            baseline: Some(&baseline),
            target: Some(&target),
        },
    )
    .expect("body-key edit");
    assert_eq!(edits.asm.get(&1), Some(&500));
    edits.design.remove("Design1/BulkStream.dat").unwrap()
}

#[test]
fn body_key_edit_keeps_the_equal_key_of_a_snapshot_pair_of_another_blob() {
    let other = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#2").expect("identity grammar");
    for other in [None, Some(other)] {
        assert_eq!(
            pairs_of_a_body_key_edit("smb", other),
            std::collections::BTreeSet::from([(40, 500)])
        );
    }
}

#[test]
fn body_key_edit_writes_each_modern_pair_with_the_equal_key() {
    let other = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#2").expect("identity grammar");
    for other in [None, Some(other)] {
        assert_eq!(
            pairs_of_a_body_key_edit("smbh", other),
            std::collections::BTreeSet::from([(40, 500), (140, 500)])
        );
    }
}

#[test]
fn generated_f3d_rewrites_body_rgb_color() {
    let source = f3d_with_smbh(&synthetic_geometry_with_body_color_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(0.7, 0.4, 0.2, 1.0).expect("valid color");
    edited.geometry.bodies[0].color = Some(expected);

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("body-color regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_rewrites_the_winning_truecolor_attribute() {
    let source = f3d_with_smbh(&synthetic_geometry_with_body_truecolor_chain_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    assert_eq!(
        decoded.ir().geometry.bodies[0].color,
        Some(
            cadmpeg_ir::topology::Color::new(32.0 / 255.0, 64.0 / 255.0, 96.0 / 255.0, 1.0)
                .expect("valid color")
        )
    );
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected =
        cadmpeg_ir::topology::Color::new(64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0)
            .expect("valid color");
    edited.geometry.bodies[0].color = Some(expected);

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("truecolor regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_rewrites_fixed_width_decimal_color_text() {
    let source = f3d_with_smbh(&synthetic_geometry_with_body_decimal_color_chain_smbh(
        "04227264",
    ));
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 1.0)
        .expect("valid color");
    edited.geometry.bodies[0].color = Some(expected);

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("decimal-color regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_regenerates_on_lossy_truecolor_edit() {
    let source = f3d_with_smbh(&synthetic_geometry_with_body_truecolor_chain_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.bodies[0].color = Some(
        cadmpeg_ir::topology::Color::new(0.5, 64.0 / 255.0, 96.0 / 255.0, 1.0)
            .expect("valid color"),
    );

    crate::test_support::assert_patch_declined(&edited, Some(&fidelity), "");
}

#[test]
fn generated_f3d_regenerates_on_decimal_color_text_growth() {
    let source = f3d_with_smbh(&synthetic_geometry_with_body_decimal_color_chain_smbh(
        "255",
    ));
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.bodies[0].color =
        Some(cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("valid color"));

    crate::test_support::assert_patch_declined(&edited, Some(&fidelity), "");
}

#[test]
fn generated_f3d_rewrites_face_rgb_color_and_sense() {
    let source = f3d_with_smbh(&synthetic_geometry_with_face_color_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(0.6, 0.3, 0.9, 1.0).expect("valid color");
    edited.geometry.faces[0].color = Some(expected);
    edited.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("face-color regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().geometry.faces[0].color, Some(expected));
    assert_eq!(
        round_trip.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
}

#[test]
fn generated_f3d_rewrites_edge_parameter_range() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        edited.geometry.edges[0].curve().cloned(),
        Some([-2.5, 4.75]),
    )
    .unwrap();

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("edge-range regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(
        round_trip.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([-2.5, 4.75])
    );
}

#[test]
fn generated_f3d_rewrites_edge_native_metadata() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let owner = edited.geometry.coedges[0].id.clone();
    {
        let mut native = f3d_native_mut(&mut edited);
        native.edge_continuities[0].continuity = "tangent".into();
        native.edge_continuities[0].sense = cadmpeg_ir::topology::Sense::Reversed;
        native.edge_ownerships[0].owner_coedge = Some(owner.clone());
    }

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("edge-continuity regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(
        f3d_native(round_trip.ir()).edge_continuities[0].continuity,
        "tangent"
    );
    assert_eq!(
        f3d_native(round_trip.ir()).edge_continuities[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
    assert_eq!(
        f3d_native(round_trip.ir()).edge_ownerships[0].owner_coedge,
        Some(owner)
    );
}

#[test]
fn generated_f3d_rewrites_vertex_ownership() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let replacement = edited.geometry.edges[1].id.clone();
    {
        let mut native = f3d_native_mut(&mut edited);
        native.vertex_ownerships[1].owning_edge = replacement.clone();
        native.vertex_ownerships[1].endpoint_index =
            cadmpeg_asm::brep::records::EndpointSlot::Start;
    }

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("vertex-ownership regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    let ownership = &f3d_native(round_trip.ir()).vertex_ownerships[1];
    assert_eq!(ownership.owning_edge, replacement);
    assert_eq!(ownership.endpoint_index.code(), 0);
}

#[test]
fn generated_f3d_rewrites_face_and_coedge_sense() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    edited.geometry.coedges[0].sense = cadmpeg_ir::topology::Sense::Reversed;

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("orientation regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(
        round_trip.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
    assert_eq!(
        round_trip.ir().geometry.coedges[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
}

#[test]
fn generated_f3d_rewrites_a_subset_edge_range_on_its_local_parameter() {
    use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_subset_curve_smbh;

    let source = f3d_with_smbh(&synthetic_geometry_with_subset_curve_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let owner = edited
        .geometry
        .procedural_curves
        .iter()
        .find(|procedural| {
            matches!(
                procedural.definition(),
                cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(_)
            )
        })
        .and_then(|procedural| edited.geometry.procedural_curve_owner(&procedural.id))
        .cloned()
        .expect("subset curve");
    let index = edited
        .geometry
        .edges
        .iter()
        .position(|edge| edge.curve() == Some(&owner))
        .expect("edge on the subset curve");
    edited.geometry.edges[index].carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(owner), Some([0.5, 4.0])).unwrap();

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("subset edge-range regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    let [start, end] = round_trip.ir().geometry.edges[index]
        .param_range()
        .unwrap()
        .get();
    assert!((start - 0.5).abs() < 1.0e-12 && (end - 4.0).abs() < 1.0e-12);
}
