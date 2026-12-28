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
use crate::test_support::round_trip::{decode_full_smbh, rewrite_and_decode_full};
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_body_color_smbh,
    synthetic_geometry_with_body_decimal_color_chain_smbh,
    synthetic_geometry_with_body_truecolor_chain_smbh, synthetic_geometry_with_face_color_smbh,
    synthetic_geometry_with_transform_smbh,
};

#[test]
fn generated_f3d_rewrites_body_transform() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_transform_smbh());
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

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "body-transform regeneration");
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
    let mut baseline = cadmpeg_f3d_native::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            body: body.clone(),
            record_index: 1,
            body_ordinal: 0,
            source_brep: Some("BREP.source.smb".into()),
            asm_body_key: Some(436),
        });
    baseline.body_visibilities.push(
        cadmpeg_f3d_native::records::bodies::BodyVisibility::try_from(
            cadmpeg_f3d_native::records::bodies::BodyVisibilityWire {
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

#[test]
fn body_key_edit_joins_design_body_binding_offset_when_unlisted_elsewhere() {
    let body = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").expect("identity grammar");
    let mut baseline = cadmpeg_f3d_native::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            body: body.clone(),
            record_index: 1,
            body_ordinal: 0,
            source_brep: Some("BREP.source.smb".into()),
            asm_body_key: Some(436),
        });
    baseline.design_body_bindings.push(
        cadmpeg_f3d_native::records::bodies::DesignBodyBinding::try_from(
            cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
                id: "f3d:Design1/BulkStream.dat:design-body-binding#40".into(),
                stream: "Design1/BulkStream.dat".into(),
                pair_count: 1,
                pair_ordinal: 0,
                asm_body_key: 436,
                asm_body_key_offset: 40,
                entity_suffix: 1,
                entity_suffix_offset: 48,
                blob_name: "BREP.source.smb".into(),
                blob_name_offset: 60,
                body: Some(body),
                component_owner: None,
                component_owner_unresolved: false,
                history_only: false,
                selector_ordinal: false,
                consumers: Vec::new(),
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
    assert!(
        edits
            .design
            .get("Design1/BulkStream.dat")
            .is_some_and(|offsets| offsets.contains(&(40, 500))),
        "expected design body binding offset 40 -> 500 in {:?}",
        edits.design
    );
}

fn ordinal_blob_body_key_edit(
    source_brep: Option<&str>,
    bound: bool,
    selector_ordinal: bool,
) -> Result<crate::writer::patch::edits::BodyNativeKeyEdits, cadmpeg_core::CodecError> {
    let body = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").expect("identity grammar");
    let mut baseline = cadmpeg_f3d_native::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            body: body.clone(),
            record_index: 1,
            body_ordinal: 0,
            source_brep: source_brep.map(Into::into),
            asm_body_key: Some(436),
        });
    baseline.design_body_bindings.push(
        cadmpeg_f3d_native::records::bodies::DesignBodyBinding::try_from(
            cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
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

/// The snapshot pair at offset 40 belongs to the edited body. The pair at
/// offset 140 has the same key, names the blob `second` and joins the body
/// `other`. A pair without a solved body joins none.
fn pairs_of_a_body_key_edit(
    second: &str,
    other: Option<cadmpeg_ir::ids::BodyId>,
) -> std::collections::BTreeSet<(u64, u64)> {
    let entity =
        |n: u32| cadmpeg_ir::ids::BodyId::mint(format!("f3d:brep:entity#{n}")).expect("identity");
    let mut baseline = cadmpeg_f3d_native::native::F3dNative::default();
    baseline
        .body_native_keys
        .push(cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            body: entity(1),
            record_index: 1,
            body_ordinal: 0,
            source_brep: Some("BREP.source.smb".into()),
            asm_body_key: Some(436),
        });
    for (offset, blob, body) in [(40, "source", Some(entity(1))), (140, second, other)] {
        baseline.design_body_bindings.push(
            cadmpeg_f3d_native::records::bodies::DesignBodyBinding::try_from(
                cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
                    id: format!("f3d:Design1/BulkStream.dat:design-body-binding#{offset}"),
                    stream: "Design1/BulkStream.dat".into(),
                    pair_count: 1,
                    pair_ordinal: 0,
                    asm_body_key: 436,
                    asm_body_key_offset: offset,
                    entity_suffix: offset,
                    entity_suffix_offset: offset + 8,
                    blob_name: format!("BREP.{blob}.smb"),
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
            cadmpeg_f3d_native::records::references::DesignMaterialAssignment {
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
fn body_key_edit_writes_the_snapshot_pairs_of_the_edited_body_only() {
    let second = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#2").expect("identity grammar");
    for (blob, other, written) in [
        ("other", None, false),
        ("other", Some(second.clone()), false),
        ("source", None, true),
        ("source", Some(second), false),
    ] {
        let mut expected = std::collections::BTreeSet::from([(40, 500)]);
        if written {
            expected.insert((140, 500));
        }
        assert_eq!(
            pairs_of_a_body_key_edit(blob, other.clone()),
            expected,
            "{blob} {other:?}"
        );
    }
}

#[test]
fn generated_f3d_rewrites_body_rgb_color() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_body_color_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(0.7, 0.4, 0.2, 1.0).expect("valid color");
    edited.geometry.bodies[0].color = Some(expected);

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "body-color regeneration");
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_rewrites_the_winning_truecolor_attribute() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_body_truecolor_chain_smbh());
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

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "truecolor regeneration");
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_rewrites_fixed_width_decimal_color_text() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_body_decimal_color_chain_smbh(
        "04227264",
    ));
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 1.0)
        .expect("valid color");
    edited.geometry.bodies[0].color = Some(expected);

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "decimal-color regeneration");
    assert_eq!(round_trip.ir().geometry.bodies[0].color, Some(expected));
}

#[test]
fn generated_f3d_rewrites_face_rgb_color_and_sense() {
    let decoded = decode_full_smbh(&synthetic_geometry_with_face_color_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    let expected = cadmpeg_ir::topology::Color::new(0.6, 0.3, 0.9, 1.0).expect("valid color");
    edited.geometry.faces[0].color = Some(expected);
    edited.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "face-color regeneration");
    assert_eq!(round_trip.ir().geometry.faces[0].color, Some(expected));
    assert_eq!(
        round_trip.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
}

#[test]
fn generated_f3d_rewrites_edge_parameter_range() {
    let decoded = decode_full_smbh(&synthetic_geometry_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        edited.geometry.edges[0].curve().cloned(),
        Some([-2.5, 4.75]),
    )
    .unwrap();

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "edge-range regeneration");
    assert_eq!(
        round_trip.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([-2.5, 4.75])
    );
}

#[test]
fn generated_f3d_rewrites_edge_native_metadata() {
    let decoded = decode_full_smbh(&synthetic_geometry_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    let owner = edited.geometry.coedges[0].id.clone();
    {
        let mut native = f3d_native_mut(&mut edited);
        native.edge_continuities[0].continuity = "tangent".into();
        native.edge_continuities[0].sense = cadmpeg_ir::topology::Sense::Reversed;
        native.edge_ownerships[0].owner_coedge = Some(owner.clone());
    }

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "edge-continuity regeneration");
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
    let decoded = decode_full_smbh(&synthetic_geometry_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    let replacement = edited.geometry.edges[1].id.clone();
    {
        let mut native = f3d_native_mut(&mut edited);
        native.vertex_ownerships[1].owning_edge = replacement.clone();
        native.vertex_ownerships[1].endpoint_index =
            cadmpeg_asm::brep::records::EndpointSlot::Start;
    }

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "vertex-ownership regeneration");
    let ownership = &f3d_native(round_trip.ir()).vertex_ownerships[1];
    assert_eq!(ownership.owning_edge, replacement);
    assert_eq!(ownership.endpoint_index.code(), 0);
}

#[test]
fn generated_f3d_rewrites_face_and_coedge_sense() {
    let decoded = decode_full_smbh(&synthetic_geometry_smbh());
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    edited.geometry.coedges[0].sense = cadmpeg_ir::topology::Sense::Reversed;

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "orientation regeneration");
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

    let decoded = decode_full_smbh(&synthetic_geometry_with_subset_curve_smbh());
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

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "subset edge-range regeneration");
    let [start, end] = round_trip.ir().geometry.edges[index]
        .param_range()
        .unwrap()
        .get();
    assert!((start - 0.5).abs() < 1.0e-12 && (end - 4.0).abs() < 1.0e-12);
}

fn wire_body_with_straight_direction(direction: [f64; 3], reverse_edge_use: bool) -> Vec<u8> {
    let mut bytes = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let old_dir: [u8; 24] = [1.0_f64, 0.0, 0.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let new_dir: [u8; 24] = direction
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let pos = bytes
        .windows(24)
        .rposition(|window| window == old_dir)
        .expect("straight direction vector");
    bytes[pos..pos + 24].copy_from_slice(&new_dir);
    if reverse_edge_use {
        let edge_marker = b"edge";
        let edge_at = bytes
            .windows(edge_marker.len())
            .position(|window| window == edge_marker)
            .expect("edge record");
        let sense_at = bytes[..edge_at]
            .iter()
            .rposition(|&byte| byte == 0x0b)
            .expect("coedge sense byte before edge");
        bytes[sense_at] = 0x0a;
    }
    bytes
}

#[test]
fn straight_curve_nonunit_direction_preserves_scale_on_range_and_origin_edits() {
    let source = wire_body_with_straight_direction([2.0, 0.0, 0.0], false);
    let decoded = decode_full_smbh(&source);
    let (mut edited_range, _, fidelity) = decoded.clone().into_parts();
    let original_range = edited_range.geometry.edges[0].param_range().unwrap().get();
    let new_end = original_range[1] + 10.0;
    let curve = edited_range.geometry.edges[0].curve().cloned();
    edited_range.geometry.edges[0].carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(curve, Some([original_range[0], new_end])).unwrap();
    let end_vertex = edited_range.geometry.edges[0].ends.clone().unwrap().end;
    let end_point = edited_range
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == end_vertex)
        .unwrap()
        .point
        .clone();
    edited_range
        .geometry
        .points
        .iter_mut()
        .find(|p| p.id == end_point)
        .unwrap()
        .set_position(
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(new_end, 0.0, 0.0))
                .unwrap(),
        );
    let range_round_trip =
        rewrite_and_decode_full(&edited_range, &fidelity, "non-unit straight range edit");
    let got_range = range_round_trip.ir().geometry.edges[0]
        .param_range()
        .unwrap()
        .get();
    assert!(
        (got_range[0] - original_range[0]).abs() < 1.0e-9
            && (got_range[1] - new_end).abs() < 1.0e-9,
        "original={original_range:?} expected [{}, {new_end}], got {got_range:?}",
        original_range[0],
    );

    let (mut edited_origin, _, fidelity) = decoded.into_parts();
    let cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
    ) = &mut edited_origin.geometry.curves[0].geometry
    else {
        panic!("expected straight line curve");
    };
    *line = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0),
        *line.direction().as_raw(),
    )
    .unwrap();
    let mut patched = Vec::new();
    crate::test_support::plan_inherited_write(&edited_origin, &fidelity, &mut patched)
        .expect("non-unit straight origin edit");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&patched)).expect("zip archive");
    let mut smbh = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.name().unwrap().ends_with(".smbh") {
            std::io::Read::read_to_end(&mut entry, &mut smbh).unwrap();
            break;
        }
    }
    let scaled_dir: [u8; 24] = [2.0_f64, 0.0, 0.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert!(
        smbh.windows(24).any(|window| window == scaled_dir),
        "origin edit must preserve the stored straight direction magnitude 2.0"
    );
    let origin_round_trip = crate::test_support::native_fixture::decode_full(&patched);
    let got_origin_range = origin_round_trip.ir().geometry.edges[0]
        .param_range()
        .unwrap()
        .get();
    let expected_origin_range = [original_range[0] - 5.0, original_range[1] - 5.0];
    assert!(
        (got_origin_range[0] - expected_origin_range[0]).abs() < 1.0e-9
            && (got_origin_range[1] - expected_origin_range[1]).abs() < 1.0e-9,
        "expected {expected_origin_range:?}, got {got_origin_range:?}"
    );
}

#[test]
fn straight_curve_used_only_by_reversed_edge_preserves_direction_on_origin_edit() {
    let decoded = decode_full_smbh(&wire_body_with_straight_direction([1.0, 0.0, 0.0], true));
    let (mut edited, _, fidelity) = decoded.into_parts();
    let before_dir = match &edited.geometry.curves[0].geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
        ) => *line.direction().as_raw(),
        other => panic!("expected line curve, got {other:?}"),
    };
    let cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
    ) = &mut edited.geometry.curves[0].geometry
    else {
        panic!("expected straight line curve");
    };
    *line = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        cadmpeg_ir::math::Point3::new(3.0, 4.0, 0.0),
        before_dir,
    )
    .unwrap();
    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "reversed straight origin edit");
    let cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Line(after_line),
    ) = &round_trip.ir().geometry.curves[0].geometry
    else {
        panic!("expected straight line curve");
    };
    let after_dir = *after_line.direction().as_raw();
    assert!(
        (after_dir.x - before_dir.x).abs() < 1.0e-9
            && (after_dir.y - before_dir.y).abs() < 1.0e-9
            && (after_dir.z - before_dir.z).abs() < 1.0e-9,
        "expected direction {before_dir:?}, got {after_dir:?}"
    );
    let after_origin = after_line.origin().get();
    assert!(
        (after_origin.x - 3.0).abs() < 1.0e-9 && (after_origin.y - 4.0).abs() < 1.0e-9,
        "expected origin (3, 4, 0), got {after_origin:?}"
    );
}
