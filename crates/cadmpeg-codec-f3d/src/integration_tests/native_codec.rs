// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::codec::write::EncodeInput;
use std::io::{Cursor, Write};

use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::Severity;
use zip::CompressionMethod;

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::{f3d_native, f3d_native_mut, update_f3d_native};
use crate::test_support::round_trip::{decode_full_smbh, into_source_less, write};
use crate::test_support::smbh_blocks_fixture::{
    generated_curve_block, generated_pcurve_block, generated_surface_block,
};
use crate::test_support::smbh_curves_fixture::{
    push_solved_cache_first_head, stamped_law_curve_subtype,
    synthetic_geometry_with_cache_first_curve_smbh, synthetic_geometry_with_law_curve_smbh,
    synthetic_geometry_with_stamped_law_curve_smbh,
};
use crate::test_support::smbh_geometry_fixture::{
    append_generated_record_tail, replace_generated_record_head, synthetic_geometry_smbh,
};
use crate::test_support::smbh_header_fixture::with_save_format;
use crate::test_support::smbh_revision_fixture::construction_scope;
use crate::test_support::smbh_revision_fixture::{
    assert_parameterized_tail, decoded_revision_loft_member,
    push_parameterized_revision_surface_tail, push_revision_loft_body, push_revision_surface_tail,
    regenerated_procedural_surface_span, synthetic_revision_surface_smbh,
    synthetic_revision_surface_subtype_span,
};
use crate::test_support::tokens_fixture::{
    t_dbl, t_ident, t_long, t_pos, t_ref, t_str, t_subident, t_vec,
};
use crate::test_support::zip_fixture::manifest_archive;
use crate::test_support::zip_fixture::{
    assert_revision_surface_round_trip, f3d_with_deflated_smbh, f3d_with_smbh,
    f3d_with_smbh_and_protein, set_zip_entry_uncompressed_size,
};
use crate::F3dCodec;
use cadmpeg_ir::geometry::SolvedCurveGeometry;

#[test]
fn native_arenas_have_pinned_shape_and_typed_round_trip() {
    let family_names = cadmpeg_f3d_native::native::f3d_family_names();
    let catalogue_names = family_names
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(family_names.len(), 101);
    assert!(catalogue_names.contains("design_inline_meshes"));
    assert!(catalogue_names.contains("design_derived_contexts"));
    assert!(catalogue_names.contains("cam_tool_documents"));
    assert!(catalogue_names.contains("sketch_derivations"));
    assert!(catalogue_names.contains("asm_face_boundaries"));
    assert!(catalogue_names.contains("display_poses"));
    assert!(catalogue_names.contains("design_intent_failures"));
    assert!(catalogue_names.contains("design_hidden_occurrences"));
    assert!(catalogue_names.contains("design_body_reference_tails"));
    assert!(catalogue_names.contains("design_placement_constructions"));
    assert!(catalogue_names.contains("design_sheet_metal_settings"));
    assert_eq!(
        catalogue_names,
        cadmpeg_f3d_native::native::F3D_ARENA_NAMES
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    );
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh_and_protein(&synthetic_geometry_smbh()),
        &DecodeOptions::default(),
    )
    .unwrap();
    let original = decoded.ir().native.namespace_any("f3d").unwrap();
    let typed = cadmpeg_f3d_native::native::F3dNative::load_inner(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        original,
    )
    .unwrap();
    let mut round_trip = cadmpeg_ir::NativeNamespace::default();
    typed
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut round_trip,
        )
        .unwrap();
    assert_eq!(
        typed,
        cadmpeg_f3d_native::native::F3dNative::load_inner(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &round_trip
        )
        .unwrap()
    );
    for name in cadmpeg_f3d_native::native::F3D_ARENA_NAMES {
        assert_eq!(
            round_trip.arenas().get(*name),
            original.arenas().get(*name),
            "native arena {name} did not survive a typed round trip"
        );
    }
    assert_eq!(
        round_trip
            .arenas()
            .keys()
            .map(cadmpeg_core::text::NonBlankString::as_str)
            .collect::<Vec<_>>(),
        cadmpeg_f3d_native::native::F3D_ARENA_NAMES
            .iter()
            .copied()
            .filter(|name| !name.starts_with("cam_"))
            .collect::<Vec<_>>()
    );
    for records in round_trip.arenas().values() {
        for record in records {
            let json = json::to_value(record).unwrap();
            assert_eq!(json["id"], record.id());
            assert!(json.as_object().unwrap().len() > 1);
        }
    }
}

#[test]
fn decode_transfers_generated_tolerant_coedge_parameters_and_topology() {
    let mut smbh = synthetic_geometry_smbh();
    let mut parameter_tail = Vec::new();
    t_dbl(&mut parameter_tail, 0.25);
    t_dbl(&mut parameter_tail, 0.75);
    t_ref(&mut parameter_tail, -1);
    t_long(&mut parameter_tail, 0);
    t_long(&mut parameter_tail, 0);
    append_generated_record_tail(&mut smbh, "coedge", &parameter_tail);
    replace_generated_record_head(&mut smbh, "coedge", "tcoedge");
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh_and_protein(&smbh),
        &DecodeOptions::default(),
    )
    .expect("generated tolerant coedges must decode");
    let mut decoded = EditableDecodeResult::from(decoded);

    assert_eq!(decoded.ir().geometry.coedges.len(), 3);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert_eq!(
        decoded
            .ir()
            .geometry
            .stated_shell_faces(&decoded.ir().geometry.shells[0].id)
            .count(),
        1
    );
    assert_eq!(
        f3d_native(decoded.ir())
            .tolerant_coedge_parameters
            .iter()
            .map(|parameters| parameters.parameter_range.get())
            .collect::<Vec<_>>(),
        [[0.25, 0.75]; 3].to_vec()
    );
    assert!(f3d_native(decoded.ir())
        .tolerant_coedge_parameters
        .iter()
        .all(|parameters| matches!(
            parameters.extension,
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field: None
            }
        )));

    decoded.ir_mut().geometry.coedges[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    update_f3d_native(&mut decoded.ir_mut(), |native| {
        native.tolerant_coedge_parameters[0].parameter_range =
            cadmpeg_ir::units::FiniteVector::new([-1.5, 2.25]).expect("finite interval");
    });
    let mut edited = Vec::new();
    crate::test_support::plan_inherited_write(decoded.ir(), decoded.source_fidelity(), &mut edited)
        .expect("tolerant coedge sense edit");
    let round_trip = crate::test_support::native_fixture::decode_full(&edited);
    assert_eq!(
        round_trip.ir().geometry.coedges[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
    assert_eq!(
        f3d_native(round_trip.ir()).tolerant_coedge_parameters[0]
            .parameter_range
            .get(),
        [-1.5, 2.25]
    );
}

#[test]
fn decode_selects_tolerant_coedge_extension_from_save_format() {
    for (release, fixed_tail, expected) in [
        (
            23000u32,
            {
                let mut bytes = Vec::new();
                t_ref(&mut bytes, -1);
                t_long(&mut bytes, 1);
                bytes.extend_from_slice(&[0x0a, 0x0f]);
                t_long(&mut bytes, 22800);
                bytes.extend_from_slice(&[0x10, 0x0a]);
                t_dbl(&mut bytes, -2.0);
                bytes.push(0x0a);
                t_dbl(&mut bytes, 3.0);
                t_long(&mut bytes, 0);
                bytes
            },
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: true,
                payload_token_count: 1,
                parameter_range: Some(
                    cadmpeg_ir::units::FiniteVector::new([-2.0, 3.0]).expect("finite interval"),
                ),
                trailing_field: None,
            },
        ),
        (
            21900u32,
            {
                let mut bytes = Vec::new();
                t_ref(&mut bytes, 17);
                t_long(&mut bytes, 0);
                bytes
            },
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::Empty {
                target: Some(17),
                trailing_field: None,
            },
        ),
        (
            21800u32,
            {
                let mut bytes = Vec::new();
                t_ref(&mut bytes, -1);
                t_long(&mut bytes, 1);
                bytes.extend_from_slice(&[0x0b, 0x0f]);
                t_long(&mut bytes, 21800);
                bytes.push(0x10);
                bytes.extend_from_slice(&[0x0b, 0x0b]);
                bytes
            },
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: false,
                payload_token_count: 1,
                parameter_range: None,
                trailing_field: None,
            },
        ),
        (
            21400u32,
            Vec::new(),
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::None {},
        ),
    ] {
        let mut smbh = synthetic_geometry_smbh();
        smbh[15..19].copy_from_slice(&release.to_le_bytes());
        let mut tail = Vec::new();
        t_dbl(&mut tail, -0.5);
        t_dbl(&mut tail, 1.5);
        tail.extend_from_slice(&fixed_tail);
        append_generated_record_tail(&mut smbh, "coedge", &tail);
        replace_generated_record_head(&mut smbh, "coedge", "tcoedge");

        let decoded = crate::test_support::native_fixture::decode_full_with_options(
            &f3d_with_smbh_and_protein(&smbh),
            &DecodeOptions::default(),
        )
        .expect("release-selected tolerant coedges must decode");
        assert_eq!(
            f3d_native(decoded.ir())
                .tolerant_coedge_parameters
                .iter()
                .map(|parameters| parameters.extension.clone())
                .collect::<Vec<_>>(),
            [(); 3].map(|()| expected.clone())
        );
    }
}

#[test]
fn decode_transfers_embedded_tolerant_coedge_use_curves() {
    let mut smbh = synthetic_geometry_smbh();
    let mut tail = Vec::new();
    t_dbl(&mut tail, 0.0);
    t_dbl(&mut tail, 1.0);
    t_ref(&mut tail, -1);
    t_long(&mut tail, 1);
    tail.extend_from_slice(&[0x0a, 0x0f]);
    tail.extend_from_slice(&generated_curve_block());
    tail.extend_from_slice(&[0x10, 0x0a]);
    t_dbl(&mut tail, -2.0);
    tail.push(0x0a);
    t_dbl(&mut tail, 3.0);
    t_long(&mut tail, 0);
    append_generated_record_tail(&mut smbh, "coedge", &tail);
    replace_generated_record_head(&mut smbh, "coedge", "tcoedge");

    let decoded = EditableDecodeResult::from(
        crate::test_support::native_fixture::decode_full_with_options(
            &f3d_with_smbh_and_protein(&smbh),
            &DecodeOptions::default(),
        )
        .expect("embedded tolerant-coedge curves must decode"),
    );
    assert_eq!(
        decoded
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.use_curve.is_some())
            .count(),
        3
    );
    assert!(decoded.ir().geometry.coedges.iter().all(|coedge| {
        coedge.use_curve.as_ref().is_some_and(|use_| {
            use_.parameter_range.endpoints() == [-2.0, 3.0]
                && decoded.ir().geometry.curves.iter().any(|curve| {
                    curve.id == use_.curve
                        && matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref nurbs)) if nurbs.degree() == 2)
                })
        })
    }));
    let first_use_curve = decoded.ir().geometry.coedges[0]
        .use_curve
        .as_ref()
        .and_then(|use_| {
            decoded
                .ir()
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == use_.curve)
        })
        .expect("first embedded use curve");
    let Some(SolvedCurveGeometry::Nurbs(first_use_curve)) = first_use_curve.geometry.solved()
    else {
        panic!("embedded use curve must be NURBS")
    };
    assert_eq!(
        first_use_curve.control_points()[0],
        cadmpeg_ir::math::Point3::new(20.0, 0.0, 0.0)
    );
    assert_eq!(
        first_use_curve.control_points()[2],
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(
        first_use_curve.knots().as_slice(),
        [-1.0, -1.0, -1.0, -0.0, -0.0, -0.0]
    );

    let mut edited = decoded.ir().clone();
    let use_curve = edited.geometry.coedges[0]
        .use_curve
        .clone()
        .expect("first coedge use curve")
        .curve;
    let curve = edited
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == use_curve)
        .expect("embedded use-curve carrier");
    let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &mut curve.geometry
    else {
        panic!("embedded use curve must be NURBS")
    };
    nurbs
        .try_map_control_points(|index, point| {
            let mut point = point.get();
            if index == 0 {
                point.x += 1.0;
            }
            cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .expect("pole edit admission");
    let expected = nurbs.clone();
    let mut preserved = Vec::new();
    crate::test_support::plan_inherited_write(&edited, decoded.source_fidelity(), &mut preserved)
        .expect("embedded use-curve edit");
    let preserved = crate::test_support::native_fixture::decode_full(&preserved);
    assert!(preserved.ir().geometry.curves.iter().any(|curve| {
        curve.id == use_curve
            && matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref curve)) if *curve == expected)
    }));

    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let generated_curve_id = cadmpeg_ir::ids::CurveId::mint("generated:test:tolerant-use-curve#0")
        .expect("identity grammar");
    source_less
        .geometry
        .curves
        .push(cadmpeg_ir::geometry::Curve::new(
            generated_curve_id.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                expected.clone(),
            )),
        ));
    let tolerant_coedge = source_less.geometry.coedges[0].id.clone();
    source_less.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve: generated_curve_id,
        parameter_range: cadmpeg_ir::topology::ParameterInterval::new([-2.0, 3.0]).unwrap(),
    });
    f3d_native_mut(&mut source_less).tolerant_coedge_parameters =
        vec![cadmpeg_asm::brep::records::TolerantCoedgeParameters {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("generated"),
            ),
            coedge: tolerant_coedge,
            record_index: 0,
            parameter_range: cadmpeg_ir::units::FiniteVector::new([0.0, 1.0])
                .expect("finite interval"),
            extension: cadmpeg_asm::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: false,
                payload_token_count: 0,
                parameter_range: Some(
                    cadmpeg_ir::units::FiniteVector::new([-2.0, 3.0]).expect("finite interval"),
                ),
                trailing_field: None,
            },
        }];
    let mut generated = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut generated))
        .expect("source-less embedded use curves");
    let generated = crate::test_support::native_fixture::decode_full(&generated);
    assert_eq!(
        generated
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.use_curve.is_some())
            .count(),
        1
    );
    assert!(generated.ir().geometry.curves.iter().any(|curve| {
        matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref curve)) if *curve == expected)
    }));
}

fn smbh_whose_final_record_ends_at_eof() -> Vec<u8> {
    // A history-less `.smb` stream has no `delta_state` boundary and its final
    // `End-of-ASM-data` record ends at EOF without the `0x11` terminator.
    let mut smbh = synthetic_geometry_smbh();
    let marker = smbh
        .windows(b"\x0d\x0bdelta_state".len())
        .position(|window| window == b"\x0d\x0bdelta_state")
        .expect("generated history boundary");
    smbh.truncate(marker);
    for name in ["End", "of", "ASM"] {
        t_subident(&mut smbh, name);
    }
    t_ident(&mut smbh, "data");
    assert!(cadmpeg_asm::asm_header::solved_record_limit(&smbh).is_none());
    smbh
}

#[test]
fn decode_frames_history_less_stream_whose_final_record_ends_at_eof() {
    let smbh = smbh_whose_final_record_ends_at_eof();
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh_and_protein(&smbh),
        &DecodeOptions::default(),
    )
    .expect("history-less stream must decode");
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert_eq!(decoded.ir().geometry.vertices.len(), 3);
}

#[test]
fn an_edit_patches_a_stream_whose_final_record_ends_at_eof() {
    let decode = |bytes: Vec<u8>| -> EditableDecodeResult {
        crate::test_support::native_fixture::decode_full_with_options(
            &bytes,
            &DecodeOptions::default(),
        )
        .expect("history-less stream must decode")
        .into()
    };
    let decoded = decode(f3d_with_smbh_and_protein(
        &smbh_whose_final_record_ends_at_eof(),
    ));
    let mut edited = decoded.ir().clone();
    let moved = edited.geometry.points[0].position().get();
    let moved = cadmpeg_ir::math::Point3::new(moved.x + 1.0, moved.y, moved.z);
    edited.geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(moved).expect("a finite position is a point"),
    );
    let mut patched = Vec::new();
    let path =
        crate::test_support::plan_inherited_write(&edited, decoded.source_fidelity(), &mut patched)
            .expect("an edit of a decoded file");
    assert!(
        matches!(path, cadmpeg_ir::report::export::WritePath::Patched { .. }),
        "{path:?}"
    );
    let written = decode(patched);
    assert_eq!(written.ir().geometry.points[0].position().get(), moved);
}

#[test]
fn stamped_law_intcurve_round_trips_byte_exactly() {
    use cadmpeg_ir::geometry::laws::{LawExpression, LawFormula};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;

    let primary_name = format!("TRANS({},TRANS1)", "VEC(X,X2,X3)*COS(X)+".repeat(20));
    let raw_name = "VEC(X,X2,X3)*COS(X)+".repeat(20);
    assert!(primary_name.len() > 255 && raw_name.len() > 255);
    let subtype = stamped_law_curve_subtype(&primary_name, &raw_name);

    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&synthetic_geometry_with_stamped_law_curve_smbh(&subtype)),
        &DecodeOptions::default(),
    )
    .expect("stamped law intcurve decode");
    let procedural = decoded
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find(|curve| matches!(curve.definition(), ProceduralCurveDefinition::Law { .. }))
        .expect("stamped law construction");
    let ProceduralCurveDefinition::Law {
        version,
        primary,
        additional,
        ..
    } = procedural.definition()
    else {
        panic!("unexpected branch")
    };
    let version = version.as_ref().expect("version stamp");
    assert_eq!(version.stamp(), 20900);
    assert_eq!(version.post_enum(), 0);
    assert_eq!(version.parameter_range(), [None, None]);
    assert!(
        matches!(primary.formula(), LawFormula::Named { name, .. } if name.as_str() == primary_name)
    );
    assert!(matches!(
        primary.formula().variables()[0],
        LawExpression::TransformVec { .. }
    ));
    assert_eq!(additional.len(), 4);
    assert!(matches!(additional[0].formula(), LawFormula::Null {}));
    assert!(matches!(additional[1].formula(), LawFormula::Null {}));
    assert!(
        matches!(additional[2].formula(), LawFormula::Named { name, .. } if name.as_str() == raw_name)
    );
    assert!(
        matches!(additional[3].formula(), LawFormula::Named { name, .. }
        if name.as_str() == "TRANS(VEC(X,X2,X3),TRANS1)")
    );
    assert!(matches!(
        additional[3].formula().variables()[0],
        LawExpression::TransformVec { .. }
    ));

    let solved = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| {
            decoded.ir().geometry.procedural_curve_owner(&procedural.id) == Some(&curve.id)
        })
        .and_then(|curve| match curve.geometry.solved_cache() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs.clone()),
            _ => None,
        })
        .expect("solved cache");
    let owner = decoded
        .ir()
        .geometry
        .procedural_curve_owner(&procedural.id)
        .expect("law curve owner");
    let mut regenerated = Vec::new();
    crate::writer::generate::native_geometry::native_procedural_curve(
        &mut regenerated,
        decoded.ir(),
        &crate::writer::generate::native_geometry::ProceduralOwners::new(decoded.ir()),
        owner,
        &solved,
        false,
    )
    .expect("regenerate stamped law curve");
    assert_eq!(construction_scope(&regenerated), subtype.as_slice());
}

#[test]
fn legacy_law_intcurve_round_trips_byte_exactly() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;

    let smbh = synthetic_geometry_with_law_curve_smbh();
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&smbh),
        &DecodeOptions::default(),
    )
    .expect("legacy law intcurve decode");
    let procedural = decoded
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find(|curve| matches!(curve.definition(), ProceduralCurveDefinition::Law { .. }))
        .expect("legacy law construction");
    let ProceduralCurveDefinition::Law { version, .. } = procedural.definition() else {
        panic!("unexpected branch")
    };
    assert!(version.is_none());

    let marker = smbh
        .windows(b"law_int_cur".len())
        .position(|window| window == b"law_int_cur")
        .unwrap()
        - 3;
    let solved = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| {
            decoded.ir().geometry.procedural_curve_owner(&procedural.id) == Some(&curve.id)
        })
        .and_then(|curve| match curve.geometry.solved_cache() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs.clone()),
            _ => None,
        })
        .expect("solved cache");
    let owner = decoded
        .ir()
        .geometry
        .procedural_curve_owner(&procedural.id)
        .expect("law curve owner");
    let mut regenerated = Vec::new();
    crate::writer::generate::native_geometry::native_procedural_curve(
        &mut regenerated,
        decoded.ir(),
        &crate::writer::generate::native_geometry::ProceduralOwners::new(decoded.ir()),
        owner,
        &solved,
        false,
    )
    .expect("regenerate legacy law curve");
    assert!(smbh[marker..].starts_with(construction_scope(&regenerated)));
}

#[test]
fn generated_cache_first_spring_decodes_and_writes_source_less() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;

    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&synthetic_geometry_with_cache_first_curve_smbh(
            "spring_int_cur",
            push_solved_cache_first_head,
            |curve| {
                curve.push(0x15);
                curve.extend_from_slice(&4i64.to_le_bytes());
            },
        )),
        &DecodeOptions::default(),
    )
    .expect("cache-first spring decode");
    let ProceduralCurveDefinition::Spring(definition_payload) =
        &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected spring construction")
    };
    let layout = &definition_payload.layout().to_raw();
    let direction = definition_payload.direction();

    let cadmpeg_ir::geometry::surface_curves::SpringLayout::CacheFirst { context, form } = layout
    else {
        panic!("expected cache-first spring layout")
    };
    assert_eq!(form.revision.get(), 23100);
    assert_eq!(form.solved_range, [Some(-1.0), Some(2.0)]);
    assert_eq!(form.extension, 7);
    assert_eq!(*direction, 4);
    assert_eq!(context.parameter_range().endpoints(), [-1.0, 2.0]);

    let source_less = into_source_less(result);
    let encoded = write(&source_less, "source-less cache-first spring encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(
        round_trip.ir().geometry.procedural_curves[0].definition(),
        source_less.geometry.procedural_curves[0].definition()
    );
}

#[test]
fn generated_cache_first_parametric_curve_decodes_and_writes_source_less() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;

    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&synthetic_geometry_with_cache_first_curve_smbh(
            "par_int_cur",
            push_solved_cache_first_head,
            |curve| {
                curve.push(0x0a);
                curve.push(0x0b);
            },
        )),
        &DecodeOptions::default(),
    )
    .expect("cache-first parametric decode");
    let ProceduralCurveDefinition::SurfaceCurve {
        family:
            SurfaceCurveFamily::Parametric {
                context,
                tail: Some(tail),
            },
        ..
    } = &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected surface-curve construction")
    };
    assert_eq!(tail.form.revision().get(), 23100);
    assert_eq!(tail.form.extension(), 7);
    assert!(tail.flags.flag);
    assert_eq!(tail.flags.second_flag, Some(false));
    assert_eq!(
        *tail.form.solved_range(),
        [
            cadmpeg_ir::scalar::FiniteReal::new(-1.0),
            cadmpeg_ir::scalar::FiniteReal::new(2.0)
        ]
    );
    assert_eq!(context.parameter_range().endpoints(), [-1.0, 2.0]);

    let source_less = into_source_less(result);
    let encoded = write(&source_less, "source-less cache-first parametric encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(
        round_trip.ir().geometry.procedural_curves[0].definition(),
        source_less.geometry.procedural_curves[0].definition()
    );
}

#[test]
fn generated_cache_first_surface_offset_decodes_and_writes_source_less() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;

    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&synthetic_geometry_with_cache_first_curve_smbh(
            "off_surf_int_cur",
            push_solved_cache_first_head,
            |curve| {
                for value in [-1.0, 2.0, -3.0, 4.0] {
                    curve.push(0x0a);
                    t_dbl(curve, value);
                }
                curve.extend_from_slice(&generated_curve_block());
                curve.push(0x0b);
                curve.push(0x0b);
                curve.push(0x0a);
                t_dbl(curve, -0.5);
                curve.push(0x0a);
                t_dbl(curve, 1.5);
                t_dbl(curve, -0.25);
                t_dbl(curve, 0.75);
                t_dbl(curve, 1.25);
            },
        )),
        &DecodeOptions::default(),
    )
    .expect("cache-first surface-offset decode");
    let ProceduralCurveDefinition::SurfaceOffset(definition_payload) =
        &result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected surface-offset construction")
    };
    let cache_first = definition_payload.cache_first();
    let base_u_range = definition_payload.base_u_range();
    let base_v_range = definition_payload.base_v_range();
    let base_endpoints = definition_payload.base_endpoints();
    let base_range = definition_payload.base_range();
    let distance = definition_payload.distance();
    let shift = definition_payload.shift();
    let scale = definition_payload.scale();
    let form = cache_first
        .as_ref()
        .expect("cache-first surface-offset form");
    assert_eq!(form.revision.get(), 23100);
    assert_eq!(form.extension, 7);
    assert_eq!(base_u_range.endpoints(), [-1.0, 2.0]);
    assert_eq!(base_v_range.endpoints(), [-3.0, 4.0]);
    assert_eq!(base_endpoints, [None, None]);
    assert_eq!(base_range.endpoints(), [-0.5, 1.5]);
    assert_eq!(distance.get(), -2.5);
    assert_eq!(shift.get(), 0.75);
    assert_eq!(scale.get(), 1.25);

    let source_less = into_source_less(result);
    let encoded = write(
        &source_less,
        "source-less cache-first surface-offset encode",
    );
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    let expected = source_less.geometry.procedural_curves[0]
        .definition()
        .clone();
    let mut actual = round_trip.ir().geometry.procedural_curves[0]
        .definition()
        .clone();
    let (
        ProceduralCurveDefinition::SurfaceOffset(expected_payload),
        ProceduralCurveDefinition::SurfaceOffset(actual_payload),
    ) = (&expected, &mut actual)
    else {
        panic!("expected surface-offset round trip")
    };
    let round_trip_base = actual_payload.base().clone();
    *actual_payload =
        cadmpeg_ir::geometry::curve_payloads::SurfaceOffsetCurveConstruction::try_new(
            actual_payload.context().clone(),
            *actual_payload.discontinuity_flag(),
            [
                actual_payload.base_u_range().endpoints(),
                actual_payload.base_v_range().endpoints(),
            ],
            (
                expected_payload.base().clone(),
                actual_payload.base_range().endpoints(),
                actual_payload
                    .base_endpoints()
                    .map(|endpoint| endpoint.map(cadmpeg_ir::scalar::FiniteReal::get)),
            ),
            cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                actual_payload
                    .cache_first()
                    .map(cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm::to_raw),
            ),
            actual_payload.distance().get(),
            [actual_payload.shift().get(), actual_payload.scale().get()],
        )
        .unwrap();
    assert_eq!(actual, expected);
    assert!(round_trip
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.id == round_trip_base));
}

/// The definition on the interval `[-0.5, 1.5]`, with extension `9` and the
/// other form fields as stored.
fn moved_cache_first_definition(
    definition: &cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition,
) -> cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition {
    use cadmpeg_ir::geometry::curve_payloads::{
        SpringCurvePayload, SurfaceOffsetCurveConstruction,
    };
    use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
    use cadmpeg_ir::geometry::legacy_cache::CacheContract;
    use cadmpeg_ir::geometry::procedural_curves::{IntersectionAsm, ProceduralCurveDefinition};
    use cadmpeg_ir::geometry::surface_curves::{
        CacheFirstCurveForm, SpringLayout, SurfaceCurveCacheFirst, SurfaceCurveFamily,
        SurfaceCurveTail,
    };
    use cadmpeg_ir::scalar::FiniteReal;

    let moved = |context: &IntcurveSupportContext| {
        let lanes = context.discontinuities().expect("stated discontinuities");
        IntcurveSupportContext::try_new(
            context.sides().clone(),
            [-0.5, 1.5],
            FiniteReal::raw_lanes(lanes),
        )
        .expect("an ordered interval")
    };
    let restated = |form: CacheFirstCurveForm| CacheFirstCurveForm {
        solved_range: [Some(-0.5), Some(1.5)],
        extension: 9,
        ..form
    };
    match definition {
        ProceduralCurveDefinition::Intersection {
            context,
            asm: Some(IntersectionAsm::CacheFirst(form)),
            cache: None,
        } => ProceduralCurveDefinition::Intersection {
            context: moved(context),
            asm: IntersectionAsm::cache_first(restated(form.to_raw())),
            cache: None,
        },
        ProceduralCurveDefinition::Spring(payload) => {
            let SpringLayout::CacheFirst { context, form } = payload.layout().to_raw() else {
                panic!("a cache-first spring")
            };
            let layout = SpringLayout::CacheFirst {
                context: moved(&context),
                form: restated(form),
            };
            ProceduralCurveDefinition::Spring(SpringCurvePayload::try_new(layout, 1).unwrap())
        }
        ProceduralCurveDefinition::SurfaceCurve {
            family:
                SurfaceCurveFamily::SurfaceConstrained {
                    context,
                    tail: Some(tail),
                },
            fit_tolerance,
        } => {
            let form = CacheFirstCurveForm {
                extension: 7,
                ..restated(tail.form.to_raw())
            };
            let form = SurfaceCurveTail::try_new(
                form.extension,
                form.revision,
                form.cache,
                form.support_bounds,
                form.solved_range,
            )
            .unwrap();
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::SurfaceConstrained {
                    context: moved(context),
                    tail: Some(SurfaceCurveCacheFirst {
                        form,
                        flags: tail.flags,
                    }),
                },
                fit_tolerance: *fit_tolerance,
            }
        }
        ProceduralCurveDefinition::SurfaceOffset(payload) => {
            let form = payload.cache_first().expect("a cache-first offset");
            ProceduralCurveDefinition::SurfaceOffset(
                SurfaceOffsetCurveConstruction::try_new(
                    moved(payload.context()),
                    false,
                    [[-1.5, 2.5], [-3.5, 4.5]],
                    (payload.base().clone(), [-0.25, 1.25], [None, Some(0.75)]),
                    CacheContract::from_form(Some(restated(form.to_raw()))),
                    -7.5,
                    [0.5, 1.75],
                )
                .unwrap(),
            )
        }
        other => panic!("unexpected construction {other:?}"),
    }
}

#[test]
fn an_edit_of_a_cache_first_curve_writes_its_stored_layout() {
    let smbh = |subtype, tail: fn(&mut Vec<u8>)| {
        synthetic_geometry_with_cache_first_curve_smbh(subtype, push_solved_cache_first_head, tail)
    };
    let streams = [
        smbh("int_int_cur", |_| {}),
        smbh("spring_int_cur", |curve| {
            curve.push(0x15);
            curve.extend_from_slice(&4i64.to_le_bytes());
        }),
        smbh("surf_int_cur", |curve| curve.push(0x0a)),
        smbh("off_surf_int_cur", |curve| {
            for value in [-1.0, 2.0, -3.0, 4.0] {
                curve.push(0x0a);
                t_dbl(curve, value);
            }
            curve.extend_from_slice(&generated_curve_block());
            curve.extend_from_slice(&[0x0b, 0x0a]);
            t_dbl(curve, 1.0);
            for value in [-0.5, 1.5, -0.25, 0.75, 1.25] {
                t_dbl(curve, value);
            }
        }),
    ];
    for stream in streams {
        let result = crate::test_support::native_fixture::decode_full(&f3d_with_smbh(&stream));
        let mut edited = result.ir().clone();
        let expected =
            moved_cache_first_definition(edited.geometry.procedural_curves[0].definition());
        edited.geometry.procedural_curves[0]
            .edit_definition(|definition| *definition = expected.clone());
        let mut written = Vec::new();
        let path = crate::test_support::plan_inherited_write(
            &edited,
            result.source_fidelity(),
            &mut written,
        )
        .expect("an edit of a cache-first curve");
        assert!(
            matches!(path, cadmpeg_ir::report::export::WritePath::Patched { .. }),
            "{path:?} for {expected:?}"
        );
        let regenerated = crate::test_support::native_fixture::decode_full(&written);
        assert_eq!(
            regenerated.ir().geometry.procedural_curves[0].definition(),
            &expected
        );
    }
}

#[test]
fn a_cache_first_intersection_keeps_its_form_through_decode_and_encode() {
    use cadmpeg_ir::geometry::procedural_curves::{IntersectionAsm, ProceduralCurveDefinition};

    let result = crate::test_support::native_fixture::decode_full(&f3d_with_smbh(
        &synthetic_geometry_with_cache_first_curve_smbh(
            "int_int_cur",
            push_solved_cache_first_head,
            |_| {},
        ),
    ));
    let ProceduralCurveDefinition::Intersection {
        asm: Some(IntersectionAsm::CacheFirst(form)),
        cache: None,
        ..
    } = result.ir().geometry.procedural_curves[0].definition()
    else {
        panic!("expected a cache-first intersection")
    };
    assert_eq!(form.revision.get(), 23100);
    assert_eq!(form.to_raw().solved_range, [Some(-1.0), Some(2.0)]);
    assert_eq!(form.extension, 7);
    let tolerance = result.ir().geometry.procedural_curves[0]
        .cache_fit_tolerance()
        .expect("a solved cache");
    assert_eq!(tolerance.get(), 0.0004 * 10.0);

    let source_less = into_source_less(result);
    let encoded = write(&source_less, "source-less cache-first intersection encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(
        round_trip.ir().geometry.procedural_curves[0].definition(),
        source_less.geometry.procedural_curves[0].definition()
    );
}

#[test]
fn generated_parameterized_revision_offset_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("off_spl_sur", |surface| {
        t_ident(surface, "spline");
        surface.extend_from_slice(&generated_surface_block());
        surface.push(0x0a);
        t_dbl(surface, -1.0);
        surface.push(0x0b);
        surface.push(0x0a);
        t_dbl(surface, 2.0);
        surface.push(0x0b);
        t_dbl(surface, 0.3);
        for flag in [false, true, false, false] {
            surface.push(if flag { 0x0a } else { 0x0b });
        }
        push_parameterized_revision_surface_tail(surface);
    });
    assert_revision_surface_round_trip(smbh.clone(), "offset");

    let subtype = synthetic_revision_surface_subtype_span(&smbh);
    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&smbh),
        &DecodeOptions::default(),
    )
    .expect("parameterized revision offset decode");
    let procedural = &result.ir().geometry.procedural_surfaces[0];
    assert_eq!(procedural.cache_fit_tolerance(), None);
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Offset(
        definition_payload,
    ) = procedural.definition()
    else {
        panic!("expected offset surface construction")
    };
    let asm = definition_payload.asm().expect("stated ASM form").to_raw();
    let cadmpeg_ir::geometry::OffsetAsm::Revision { form } = &asm else {
        panic!("expected revision form")
    };
    assert!(form.cache.parameterization().is_some());
    let parameterization = form
        .cache
        .parameterization()
        .expect("tail parameterization");
    assert_eq!(parameterization.u_interval, [Some(0.25), None]);
    assert_eq!(parameterization.v_interval, [Some(-1.5), Some(3.5)]);
    assert_eq!(
        (parameterization.u_closure, parameterization.v_closure),
        (1, 0)
    );
    assert_eq!(
        (
            parameterization.u_singularity,
            parameterization.v_singularity
        ),
        (2, 3)
    );
    assert_eq!(regenerated_procedural_surface_span(result.ir()), subtype);
}

#[test]
fn generated_revision_orthogonal_taper_round_trips() {
    let smbh = synthetic_revision_surface_smbh("ortho_spl_sur", |surface| {
        t_ident(surface, "spline");
        surface.extend_from_slice(&generated_surface_block());
        surface.extend_from_slice(&[0x0b; 4]);
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, -1.0);
        surface.push(0x0a);
        t_dbl(surface, 2.0);
        surface.extend_from_slice(&generated_pcurve_block());
        t_dbl(surface, 0.5);
        push_revision_surface_tail(surface);
        surface.push(0x0a);
    });
    assert_revision_surface_round_trip(smbh, "taper");
}

#[test]
fn generated_revision_sweep_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("sweep_sur", |surface| {
        surface.push(0x0b);
        t_long(surface, -1);
        surface.extend_from_slice(&generated_curve_block());
        surface.extend_from_slice(&[0x0b, 0x0b]);
        surface.push(0x0a);
        t_dbl(surface, 0.0);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        t_pos(surface, [1.0, 2.0, 3.0]);
        t_vec(surface, [0.0, 0.0, 1.0]);
        t_vec(surface, [1.0, 0.0, 0.0]);
        t_vec(surface, [0.0, 1.0, 0.0]);
        t_long(surface, 1);
        surface.push(0x0b);
        surface.extend_from_slice(&generated_curve_block());
        surface.extend_from_slice(&[0x0b, 0x0b]);
        surface.push(0x0a);
        t_dbl(surface, 0.0);
        surface.push(0x0a);
        t_dbl(surface, 0.5);
        t_dbl(surface, 0.0);
        surface.push(0x0b);
        t_str(surface, "MTRAIL(EDGE1)");
        t_long(surface, 1);
        t_str(surface, "EDGE");
        surface.extend_from_slice(&generated_curve_block());
        surface.extend_from_slice(&[0x0b, 0x0b]);
        t_dbl(surface, 0.0);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        push_revision_surface_tail(surface);
    });
    assert_revision_surface_round_trip(smbh, "sweep");
}

#[test]
fn generated_parameterized_revision_loft_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("loft_spl_sur", |surface| {
        push_revision_loft_body(
            surface,
            1,
            Some(-1),
            push_parameterized_revision_surface_tail,
        );
    });
    assert_revision_surface_round_trip(smbh.clone(), "loft");

    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&smbh),
        &DecodeOptions::default(),
    )
    .expect("parameterized revision loft decode");
    let procedural = &result.ir().geometry.procedural_surfaces[0];
    assert_eq!(procedural.cache_fit_tolerance(), None);
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Loft(
        definition_payload,
    ) = procedural.definition()
    else {
        panic!("expected a loft construction")
    };
    let revision_form = definition_payload
        .revision_form()
        .map(cadmpeg_ir::geometry::lofts::LoftRevisionForm::to_raw);

    let form = revision_form.as_ref().expect("revision form");
    assert_parameterized_tail(&form.cache);
}

#[test]
fn revision_loft_member_omits_the_asm_integer_in_an_early_save_format_stream() {
    let smbh = with_save_format(
        synthetic_revision_surface_smbh("loft_spl_sur", |surface| {
            push_revision_loft_body(surface, 1, None, push_revision_surface_tail);
        }),
        22600,
    );
    let subtype = synthetic_revision_surface_subtype_span(&smbh);

    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&smbh),
        &DecodeOptions::default(),
    )
    .expect("early-era revision loft decode");
    let member = decoded_revision_loft_member(decoded.ir());
    assert!(matches!(
        &member.form,
        cadmpeg_ir::geometry::lofts::LoftMemberForm::Support {
            type_code: 1,
            first_flag: false,
            asm_extension: None,
            ..
        }
    ));
    assert_eq!(regenerated_procedural_surface_span(decoded.ir()), subtype);
}

#[test]
fn revision_loft_type_zero_member_stores_two_pcurve_slots() {
    let smbh = synthetic_revision_surface_smbh("loft_spl_sur", |surface| {
        push_revision_loft_body(surface, 0, Some(-1), push_revision_surface_tail);
    });
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_smbh(&smbh),
        &DecodeOptions::default(),
    )
    .expect("type-zero revision loft decode");
    let member = decoded_revision_loft_member(decoded.ir());
    assert!(matches!(
        &member.form,
        cadmpeg_ir::geometry::lofts::LoftMemberForm::PcurvePair {
            pcurve: Some(_),
            secondary_pcurve: None,
            asm_extension: Some(-1),
            ..
        }
    ));
    assert_revision_surface_round_trip(smbh, "loft");
}

const MALFORMED_PARAMESH: &str =
    "FusionAssetName[Active]/ParaMeshGeometry.BlobParts/broken.paramesh";

fn malformed_paramesh_archive() -> Vec<u8> {
    manifest_archive(&[(MALFORMED_PARAMESH, b"not a paramesh container")])
}

#[test]
fn malformed_paramesh_reports_its_entry_and_parser_failure() {
    let entry = MALFORMED_PARAMESH;
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &malformed_paramesh_archive(),
        &DecodeOptions::default(),
    )
    .expect("independent malformed mesh entry must not abort document decode");
    let unreadable = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .collect::<Vec<_>>();
    let [unreadable] = unreadable.as_slice() else {
        panic!("one given-up archive entry for the container: {unreadable:?}");
    };
    assert_eq!(unreadable.severity, Severity::Error);
    assert!(
        unreadable.message.starts_with(&format!(
            "part {} {entry:?} stream=\"\" offset=",
            crate::container::ENTRY_PART
        )),
        "{}",
        unreadable.message
    );
    assert!(
        unreadable
            .message
            .contains("paramesh container has no magic"),
        "{}",
        unreadable.message
    );
    // §3.3: the given-up container is the one loss of its failure.
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::MeshContainerUndecoded.kind()));
}

#[test]
fn a_pinned_decode_keeps_a_paramesh_container_of_another_version() {
    const ENTRY: &str = "FusionAssetName[Active]/ParaMeshGeometry.BlobParts/later.paramesh";
    let mut container = crate::paramesh::MAGIC.to_vec();
    container.extend_from_slice(&3_u32.to_le_bytes());
    container.extend_from_slice(&[0; 48]);
    let archive = manifest_archive(&[(ENTRY, &container)]);

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let decoded = crate::test_support::native_fixture::decode_full_with_options(&archive, &options)
        .expect("full decode");
    let given_up = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    let [loss] = given_up.as_slice() else {
        panic!("one give-up for the container: {given_up:?}");
    };
    assert_eq!(
        loss.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(
        loss.message
            .starts_with(&format!("part {} {ENTRY:?} ", crate::container::ENTRY_PART)),
        "{}",
        loss.message
    );
    assert!(
        loss.message
            .contains("paramesh container declares an unknown version"),
        "{}",
        loss.message
    );
}

#[test]
fn oversized_zip_entry_declaration_is_given_up_before_allocation() {
    let mut archive = f3d_with_deflated_smbh(&synthetic_geometry_smbh());
    let target = b"FusionAssetName[Active]/Breps.BlobParts/Body1.smbh";
    set_zip_entry_uncompressed_size(&mut archive, target, u32::MAX - 1);

    let decoded = crate::test_support::native_fixture::decode_full(&archive);
    assert!(decoded.ir().geometry.bodies.is_empty());
    // §4: a decoder bound refuses the entry, so the give-up is undecoded.
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.to_string() == "decode/record.undecoded"
            && loss.message.starts_with(
                "part archive-entry \"FusionAssetName[Active]/Breps.BlobParts/Body1.smbh\"",
            )
            && loss.message.contains("scope Part")
    }));
}

#[test]
fn oversized_nested_protein_entry_is_rejected_before_allocation() {
    let target = b"AssetData/InstanceProperties.bin";
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    zip.start_file(std::str::from_utf8(target).unwrap(), stored)
        .unwrap();
    zip.write_all(b"properties").unwrap();
    let mut protein = zip.finish().unwrap().into_inner();
    set_zip_entry_uncompressed_size(&mut protein, target, u32::MAX);

    let error = crate::materials::patch_protein_appearances(
        &protein,
        &std::collections::BTreeMap::new(),
        &mut Vec::new(),
        &cadmpeg_core::decode::test_support::desktop_decode_context(),
    )
    .expect_err("oversized nested Protein entry must be rejected");
    assert!(error.to_string().contains(&format!(
        "AssetData/InstanceProperties.bin exceeds the {}-byte inflated limit",
        crate::zip_write::MAX_INFLATED_ENTRY_BYTES
    )));
}

const PROTEIN_PROPERTIES: &[u8] = b"AssetData/InstanceProperties.bin";

fn deflated_protein(payload: &[u8]) -> Vec<u8> {
    let mut nested = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let deflated = cadmpeg_container::member_options(CompressionMethod::Deflated);
    nested
        .start_file(std::str::from_utf8(PROTEIN_PROPERTIES).unwrap(), deflated)
        .unwrap();
    nested.write_all(payload).unwrap();
    nested.finish().unwrap().into_inner()
}

fn archive_with_protein(protein: &[u8]) -> Vec<u8> {
    manifest_archive(&[
        (
            "FusionAssetName[Active]/Breps.BlobParts/BREP.synthetic.smbh",
            &synthetic_geometry_smbh(),
        ),
        (
            "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
            protein,
        ),
    ])
}

#[track_caller]
fn assert_decompression_refusal(error: &cadmpeg_ir::DecodeFailure) {
    assert!(
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == cadmpeg_core::decode::ResourceDimension::DecompressedBytes
        ),
        "{error:?}"
    );
}

#[test]
fn nested_protein_decode_charges_through_session_expand_ceilings() {
    let mut protein = deflated_protein(b"properties");
    set_zip_entry_uncompressed_size(&mut protein, PROTEIN_PROPERTIES, u32::MAX - 1);
    let archive = archive_with_protein(&protein);

    let error = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .expect_err("nested Protein inflate must refuse session expand ceilings");
    assert_decompression_refusal(&error);
}

#[test]
fn nested_protein_decode_honors_operator_per_expand_ceiling() {
    let archive = archive_with_protein(&deflated_protein(&b"x".repeat(64 * 1024)));

    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_per_expand = 1024;
    let error = F3dCodec
        .decode(&mut Cursor::new(archive), &options)
        .expect_err("operator per-expand ceiling must bind nested Protein inflate");
    assert_decompression_refusal(&error);
}

#[test]
fn decoded_asm_delta_states_omit_transitions_while_preserving_source_image_round_trip() {
    use crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh;

    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};

    let decoded = decode_full_smbh(&synthetic_geometry_with_history_smbh());
    let namespace = decoded.ir().native.namespace_any("f3d").unwrap();
    let states = &namespace.arenas()["asm_delta_states"];
    assert!(!states.is_empty());
    assert!(states.iter().all(|state| {
        state.field("transition").is_none()
            && state.field("state_id").is_some()
            && state.field("node_index").is_some()
            && state.field("parent").is_some()
    }));

    let mut round_tripped = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .write_to(&mut round_tripped)
        .unwrap();
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "export/native.records-omitted"),
        "{:?}",
        report.losses
    );

    let redecoded = crate::test_support::native_fixture::decode_full(&round_tripped);
    assert_eq!(
        redecoded.ir().native.namespace_any("f3d").unwrap().arenas()["asm_delta_states"].len(),
        states.len()
    );
}

#[test]
fn a_restored_document_has_the_derive_records_that_no_link_names() {
    let context = |record: u32| {
        cadmpeg_core::serde_erase::json::from_value::<
            cadmpeg_f3d_native::records::feature::derived_context::DesignDerivedContext,
        >(cadmpeg_core::json!({
            "id": format!("f3d:Design/BulkStream.dat:design-derived-context#{record}"),
            "byte_offset": record, "record_index": record, "ordinal": 1,
            "source_name": "Source v17", "scopes": []
        }))
        .unwrap()
    };
    let native = |records: &[u32]| cadmpeg_f3d_native::native::F3dNative {
        design_derived_contexts: records.iter().map(|record| context(*record)).collect(),
        ..Default::default()
    };
    let baseline = native(&[40, 50]);
    for kept in [&[40][..], &[50], &[]] {
        let mut compacted = native(kept);
        compacted.merge_missing_source_backed(&baseline);
        assert_eq!(
            compacted.design_derived_contexts, baseline.design_derived_contexts,
            "{kept:?}"
        );
    }
}
