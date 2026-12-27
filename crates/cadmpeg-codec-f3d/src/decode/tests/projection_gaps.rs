// SPDX-License-Identifier: Apache-2.0
//! Decode-module projection and completeness unit tests.

use super::super::DesignProjectionGaps;
use crate::design::sketches::Sketches;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::native::F3dNative;

#[test]
fn typed_v11_units_clear_only_their_own_untyped_unit_diagnostic() {
    use crate::design::decode::parameters::parse_design_parameter_record;
    use crate::design::test_support::parameter_record;
    use crate::loss::F3dLossCode;
    let mut mass = parse_design_parameter_record(&parameter_record(
        None,
        "3 kg",
        "User Parameter",
        Some("kg"),
        "Mass",
        3.0,
    ))
    .unwrap();
    mass.id = "f3d:native:parameter#mass".into();
    let mut other = parse_design_parameter_record(&parameter_record(
        None,
        "4 custom",
        "User Parameter",
        Some("custom"),
        "Other",
        4.0,
    ))
    .unwrap();
    other.id = "f3d:native:parameter#other".into();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design.parameters.push(json::from_value(cadmpeg_core::json!({
        "id": "f3d:model:parameter#mass", "scope": "f3d:model:product-definition#root", "name": "Mass",
        "kind": {"kind":"quantity", "value":{"length":0,"mass":1,"angle":0,"time":0}},
        "unit": [{"symbol":"kg","power":1}], "definition":{"kind":"driven"},
        "value":{"kind":"number","value":3.0}, "native_options":{}, "source_settings":{},
        "native_ref": "f3d:native:parameter#mass"
    })).unwrap());
    crate::test_support::with_decode_context(|ctx| {
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameters", &[&mass, &other])
            .unwrap();
        let member = || F3dLossCode::ParameterUnitUntyped.note("two untyped units");
        let mut losses = vec![member(), member()];
        super::super::refresh_parameter_unit_loss(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            &mut losses,
        )
        .unwrap();
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, F3dLossCode::ParameterUnitUntyped.kind());
        assert!(losses[0].message.contains(&other.id));
        assert!(!losses[0].message.contains(&mass.id));
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameters", std::slice::from_ref(&mass))
            .unwrap();
        super::super::refresh_parameter_unit_loss(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            &mut losses,
        )
        .unwrap();
        assert!(losses.is_empty());
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameters", &[&mass, &other])
            .unwrap();
        losses.push(F3dLossCode::ParameterUnitUntyped.note("two untyped units"));
        ir.design.parameters.clear();
        super::super::refresh_parameter_unit_loss(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            &mut losses,
        )
        .unwrap();
        assert!(losses[0].message.contains(&mass.id));
        assert!(losses[0].message.contains(&other.id));
    });
}

use cadmpeg_f3d_native::records::{
    sketch_geometry::SketchCurveIdentity, sketch_relations::SketchRelation,
};

fn design_projection_gaps(native: &F3dNative) -> DesignProjectionGaps {
    super::super::design_projection_gaps(native, &Sketches::default()).unwrap()
}

#[test]
fn design_projection_gaps_count_native_equal_relations_of_two_ellipses() {
    type Case<'a> = (&'a str, &'a [Option<&'a str>], Option<&'a str>);
    use crate::design::sketches::{
        NativeOperandField, SketchConstraint, SketchConstraintDefinition, SketchEntity,
        SketchGeometry, SketchNativeOperand,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let id = |name: &str| SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap();
    let curve = |name: &str| format!("native:sketch-curve#{name}");
    let ellipse = |name: &str| {
        SketchEntity::new(
            id(name),
            sketch.clone(),
            SketchGeometry::Curve(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                major: UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: [
                    PositiveLength::new(4.0).unwrap(),
                    PositiveLength::new(2.0).unwrap(),
                ],
                range: None,
            }),
        )
        .with_native_ref(Some(curve(name)))
    };
    let mut sketches = Sketches::default();
    sketches.entities.push(ellipse("first"));
    sketches.entities.push(ellipse("second"));
    sketches.entities.push(
        SketchEntity::new(
            id("line"),
            sketch.clone(),
            SketchGeometry::Curve(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                end: FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
            }),
        )
        .with_native_ref(Some(curve("line"))),
    );
    let operand = |field: &str, name: Option<&str>| SketchNativeOperand {
        native_kind: cadmpeg_core::text::NonBlankString::new("curve").unwrap(),
        field: Some(NativeOperandField {
            name: cadmpeg_core::text::NonBlankString::new(field).unwrap(),
            role: None,
        }),
        object_index: Some(7),
        native_ref: name.map(curve),
    };
    let cases: [Case<'_>; 8] = [
        ("equal", &[Some("first"), Some("second")], None),
        ("equal", &[Some("first"), Some("second")], Some("line")),
        ("equal", &[Some("first"), Some("line")], None),
        ("equal", &[Some("first"), Some("first")], None),
        ("equal", &[Some("first"), Some("second"), None], None),
        ("equal", &[Some("first"), None], None),
        ("tangent", &[Some("first"), Some("second")], None),
        ("equal", &[Some("first"), Some("second")], None),
    ];
    for (index, (kind, returned, auxiliary)) in cases.into_iter().enumerate() {
        let mut operands = returned
            .iter()
            .map(|name| operand("member", *name))
            .collect::<Vec<_>>();
        operands.extend(auxiliary.map(|name| operand("auxiliary", Some(name))));
        operands.extend(returned.iter().map(|name| operand("return", *name)));
        sketches.constraints.push(SketchConstraint {
            id: SketchConstraintId::mint(format!("synthetic:test:id#constraint-{index}")).unwrap(),
            sketch: sketch.clone(),
            definition: SketchConstraintDefinition::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new(kind).unwrap(),
                native_state: None,
                native_properties: std::collections::BTreeMap::new(),
                entities: returned.iter().flatten().copied().map(id).collect(),
                parameter: None,
                operands,
            },
            driving: None,
            native_ref: Some(if index == 7 {
                "native:dimension-companion".into()
            } else {
                "native:sketch-relation".into()
            }),
        });
    }
    let mut native = F3dNative::default();
    native.sketch_relations.push(
        SketchRelation::try_new(
            cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
                id: "native:sketch-relation".into(),
                record_index: 1,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "000".to_owned(),
                )
                .unwrap(),
                byte_offset: 0,
                state_offset: 0,
                owner_reference: 1,
                owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
                auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                    Vec::new(),
                ),
                rectangular_counted_reference_count: None,
                members: (Vec::new()).try_into().expect("uniform member resolution"),
                owner_reference_offset: 0,
                definition:
                    cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                        0, None,
                    )
                    .expect("valid relation definition"),
                entity_genesis: None,
                return_members: (Vec::new()).try_into().expect("uniform member resolution"),
                raw_bytes: vec![0; 160],
            },
        )
        .unwrap(),
    );
    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.native_sketch_relations.count(), 5);
    assert_eq!(gaps.native_equal_ellipses.count(), 2);
    assert_eq!(gaps.native_dimensions.count(), 1);
    let mut report =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
    super::super::report_design_projection_gaps(&mut report, &native, &sketches).unwrap();
    let named = report
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchEqualEllipsesNative.kind())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1);
    assert!(named[0].message.contains("native:sketch-relation"));
}

#[test]
fn design_projection_gaps_count_equal_owner_groups_that_withhold_an_elliptical_equal() {
    type Case = (u32, u32, [u32; 2], Option<bool>);
    use crate::design::sketches::{
        SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
    };
    use cadmpeg_f3d_native::records::dimensions::{
        DesignDimensionLocus, DesignDimensionLocusGroup,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};
    use cadmpeg_ir::scalar::{Length, PositiveLength};

    let stream = "f3d:Design/BulkStream.dat";
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let curve = |record_index: u32| format!("{stream}:sketch-curve-identity#{record_index}");
    let ellipse = SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [
            PositiveLength::new(4.0).unwrap(),
            PositiveLength::new(2.0).unwrap(),
        ],
        range: None,
    });
    let line = SketchGeometry::Curve(PlanarCurve::Line {
        start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        end: FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
    });
    let mut sketches = Sketches::default();
    let mut native = F3dNative::default();
    let circle = SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(1.0).unwrap()).unwrap();
    let entity = |record_index: u32| {
        SketchEntityId::mint(format!("synthetic:test:id#{record_index}")).unwrap()
    };
    for (record_index, geometry) in [
        (40, ellipse.clone()),
        (41, ellipse),
        (42, line),
        (43, circle),
    ] {
        sketches.entities.push(
            SketchEntity::new(entity(record_index), sketch.clone(), geometry)
                .with_native_ref(Some(curve(record_index))),
        );
        native.sketch_curve_identities.push(SketchCurveIdentity {
            id: curve(record_index),
            record_index,
            owner_reference: Some(1),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "000".to_owned(),
            )
            .unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        });
    }
    let locus = |geometry_record_index| DesignDimensionLocus {
        returned: cadmpeg_f3d_native::records::identity::Located {
            value: geometry_record_index,
            offset: 0,
        },
        geometry_record_index,
        geometry_reference_offset: 0,
        role: 0,
        role_offset: 0,
    };
    let cases: [Case; 8] = [
        (0, 0x800, [40, 41], Some(true)),
        (0, 0x800, [40, 43], Some(true)),
        (0, 0x800, [40, 41], Some(false)),
        (0, 0x800, [40, 41], None),
        (0, 0x4, [40, 41], Some(true)),
        (0, 0x804, [40, 41], Some(true)),
        (0x20, 0x800, [40, 41], Some(true)),
        (0, 0x800, [42, 43], Some(true)),
    ];
    for (record_index, (state, owner_role, loci, typed)) in cases.into_iter().enumerate() {
        let record_index = u32::try_from(record_index).unwrap();
        let id = format!("{stream}:design-dimension-locus-group#{record_index}");
        if let Some(typed) = typed {
            let [first, second] = loci.map(entity);
            sketches.constraints.push(SketchConstraint {
                id: SketchConstraintId::mint(format!("synthetic:test:id#group-{record_index}"))
                    .unwrap(),
                sketch: sketch.clone(),
                definition: if typed {
                    SketchConstraintDefinition::Concentric { first, second }
                } else {
                    SketchConstraintDefinition::Native {
                        native_kind: cadmpeg_core::text::NonBlankString::new("dimension").unwrap(),
                        native_state: None,
                        native_properties: std::collections::BTreeMap::new(),
                        entities: vec![first, second],
                        parameter: None,
                        operands: Vec::new(),
                    }
                },
                driving: None,
                native_ref: Some(id.clone()),
            });
        }
        native
            .design_dimension_locus_groups
            .push(DesignDimensionLocusGroup {
                id,
                companion_record_index: 99,
                byte_offset: 0,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "277".to_owned(),
                )
                .unwrap(),
                record_index,
                frame_length: 0,
                loci: loci.map(locus).to_vec(),
                owner_reference: 1,
                owner_reference_offset: 0,
                owner_role,
                owner_role_offset: 0,
                state,
                state_offset: 0,
                next_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "273".to_owned(),
                )
                .unwrap(),
                next_record_index: 0,
                next_byte_offset: 0,
            });
    }

    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.withheld_equal_ellipse_groups.count(), 2);
    assert_eq!(gaps.native_equal_ellipses.count(), 0);
    assert_eq!(gaps.native_dimensions.count(), 1);
    let mut report =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
    super::super::report_design_projection_gaps(&mut report, &native, &sketches).unwrap();
    let named = report
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchEqualEllipsesNative.kind())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1);
    for record_index in [0, 1] {
        assert!(named[0].message.contains(&format!(
            "{stream}:design-dimension-locus-group#{record_index}"
        )));
    }
    assert!(!named[0]
        .message
        .contains(&format!("{stream}:design-dimension-locus-group#2")));
}

#[test]
fn fixture_text_style_gaps_have_a_distinct_loss_count() {
    for case in crate::test_support::sketch_text::text_fixture_records() {
        let mut native = F3dNative::default();
        native.sketch_texts.push(case.decode());
        let gaps = design_projection_gaps(&native);
        let mut report =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ));
        super::super::report_design_projection_gaps(&mut report, &native, &Sketches::default())
            .unwrap();
        let code = if case.neutral_state {
            crate::loss::F3dLossCode::SketchTextUnprojected
        } else {
            crate::loss::F3dLossCode::SketchTextStyleUnprojected
        };
        let loss = report
            .losses
            .iter()
            .find(|loss| loss.code == code.kind())
            .unwrap();
        assert!(loss.message.contains(&native.sketch_texts[0].id));
        assert_eq!(
            gaps.unprojected_sketch_text_styles.count(),
            usize::from(!case.neutral_state),
            "{}",
            case.label
        );
        assert_eq!(
            gaps.unprojected_sketch_texts.count(),
            usize::from(case.neutral_state),
            "{}",
            case.label
        );
    }
}

#[test]
fn design_projection_gaps_count_offsets_of_one_operand_annotation_frames() {
    use crate::design::sketches::{
        OffsetParameter, SketchConstraint, SketchConstraintDefinition, SketchOffsetPair,
    };
    use cadmpeg_f3d_native::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };
    use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId, SketchId};

    let operand = |geometry_record_index, offset: u64| DesignDimensionAnnotationOperand {
        geometry_record_index: std::num::NonZeroU32::new(geometry_record_index),
        geometry_reference_offset: offset + 1,
        role: 2,
        role_offset: offset + 11,
    };
    let frame = |id: &str, operands: Vec<DesignDimensionAnnotationOperand>| {
        let operand_bytes = 15 * u64::try_from(operands.len()).unwrap();
        DesignDimensionAnnotationFrame::try_new(DesignDimensionAnnotationFrameDraft {
            id: id.into(),
            companion_record_index: Some(15),
            governing_companion_record_index: 15,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            record_index: 14,
            frame_length: 100,
            operands,
            entity_genesis: Some(0x80),
            metadata_absent: false,
            annotation_bytes: Vec::new(),
            annotation_byte_offset: 81 + operand_bytes,
            governing_owner_record_index: 13,
            governing_owner_reference_offset: 82 + operand_bytes,
            return_members: vec![cadmpeg_f3d_native::records::identity::Located {
                value: std::num::NonZeroU32::new(10).unwrap(),
                offset: 97 + operand_bytes,
            }],
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 100,
            owner_reference: 100,
            owner_reference_offset: 120,
        })
        .unwrap()
    };
    let mut native = F3dNative::default();
    native
        .design_dimension_annotation_frames
        .push(frame("native:frame-one", vec![operand(10, 24)]));
    native.design_dimension_annotation_frames.push(frame(
        "native:frame-two",
        vec![operand(0, 24), operand(10, 39)],
    ));

    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity = |name: &str| SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap();
    let parameter = ParameterId::mint("synthetic:test:id#parameter").unwrap();
    let offset = || SketchConstraintDefinition::Offset {
        pairs: vec![SketchOffsetPair {
            source: entity("source"),
            result: entity("result"),
            source_reversed: false,
        }],
        distance: cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
        parameter: Some(OffsetParameter {
            id: parameter.clone(),
            negated: false,
        }),
    };
    let distance = || SketchConstraintDefinition::Distance {
        entities: vec![entity("source"), entity("result")],
        parameter: parameter.clone(),
    };
    let mut sketches = Sketches::default();
    for (index, (definition, native_ref)) in [
        (offset(), "native:frame-one"),
        (offset(), "native:frame-two"),
        (distance(), "native:frame-one"),
    ]
    .into_iter()
    .enumerate()
    {
        sketches.constraints.push(SketchConstraint {
            id: SketchConstraintId::mint(format!("synthetic:test:id#constraint-{index}")).unwrap(),
            sketch: sketch.clone(),
            definition,
            driving: None,
            native_ref: Some(native_ref.into()),
        });
    }

    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.one_operand_offset_frames.count(), 1);
    let mut report =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
    super::super::report_design_projection_gaps(&mut report, &native, &sketches).unwrap();
    let named = report
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchOffsetOneOperandAssumed.kind())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1);
    assert!(named[0].message.contains("native:frame-one"));
    assert!(!named[0].message.contains("native:frame-two"));
}

#[test]
fn fixture_pattern_states_have_a_distinct_native_retention_loss_count() {
    for case in crate::test_support::sketch_relations::relation_fixture_records() {
        let Some(neutral_state) = case.pattern_neutral_state else {
            continue;
        };
        let mut native = F3dNative::default();
        native.sketch_relations.push(case.decode());
        let gaps = design_projection_gaps(&native);
        let mut report =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ));
        super::super::report_design_projection_gaps(&mut report, &native, &Sketches::default())
            .unwrap();
        let code = if neutral_state {
            crate::loss::F3dLossCode::SketchRelationUnprojected
        } else {
            crate::loss::F3dLossCode::SketchPatternStateUnprojected
        };
        let loss = report
            .losses
            .iter()
            .find(|loss| loss.code == code.kind())
            .unwrap();
        assert!(loss.message.contains(&native.sketch_relations[0].id));
        let unsupported = !neutral_state;
        assert_eq!(
            gaps.unprojected_sketch_pattern_states.count(),
            usize::from(unsupported),
            "{}",
            case.label
        );
        assert_eq!(
            gaps.unprojected_sketch_relations.count(),
            usize::from(!unsupported),
            "{}",
            case.label
        );
    }
}

#[test]
fn design_projection_gaps_count_ownerless_geometry_once() {
    use crate::design::sketches::{SketchEntity, SketchGeometry};
    use crate::loss::F3dLossCode;
    use cadmpeg_f3d_native::records::sketch_geometry::{
        SketchPoint, SketchSurface, SketchSurfaceGeometry,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::Length;

    let id = |kind: &str| format!("synthetic:test:{kind}#1");
    let mut native = F3dNative::default();
    native.sketch_points.push(
        SketchPoint::try_from(crate::design::test_support::sketch_point_draft(
            id("point"),
            1,
        ))
        .unwrap(),
    );
    native.sketch_curve_identities.push(SketchCurveIdentity {
        id: id("curve"),
        record_index: 1,
        owner_reference: None,
        geometry_group: None,
        class_tag: "000".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(1).unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    });
    native.sketch_surfaces.push(SketchSurface {
        id: id("surface"),
        record_index: 1,
        owner_reference: None,
        class_tag: "000".to_owned().try_into().unwrap(),
        byte_offset: 0,
        entity_genesis: None,
        persistent_id: std::num::NonZeroU64::new(1).unwrap(),
        geometry: SketchSurfaceGeometry::from_parts(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
        )
        .unwrap(),
    });
    let mut sketches = Sketches::default();
    for owner in [None, Some(2)] {
        native.sketch_points.first_mut().unwrap().owner_reference = owner;
        native
            .sketch_curve_identities
            .first_mut()
            .unwrap()
            .owner_reference = owner;
        native.sketch_surfaces.first_mut().unwrap().owner_reference = owner;
        let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
        assert_eq!(
            [
                gaps.unprojected_sketch_points.count(),
                gaps.unprojected_sketch_curves.count(),
                gaps.unprojected_sketch_surfaces.count()
            ],
            [1; 3]
        );
        assert_eq!(
            gaps.ownerless_sketch_geometry,
            if owner.is_none() { [1; 3] } else { [0; 3] }
        );
        let mut report =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ));
        super::super::report_design_projection_gaps(&mut report, &native, &sketches).unwrap();
        for code in [
            F3dLossCode::SketchPointUnprojected,
            F3dLossCode::SketchCurveUnprojected,
            F3dLossCode::SketchSurfaceUnprojected,
        ] {
            assert_eq!(
                report
                    .losses
                    .iter()
                    .filter(|loss| loss.code == code.kind())
                    .count(),
                1
            );
        }
    }
    for kind in ["point", "curve", "surface"] {
        sketches.entities.push(
            SketchEntity::new(
                SketchEntityId::mint(id(kind)).unwrap(),
                SketchId::mint(id("sketch")).unwrap(),
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
            )
            .with_native_ref(Some(id(kind))),
        );
    }
    native.sketch_points.first_mut().unwrap().owner_reference = None;
    native
        .sketch_curve_identities
        .first_mut()
        .unwrap()
        .owner_reference = None;
    native.sketch_surfaces.first_mut().unwrap().owner_reference = None;
    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(
        [
            gaps.unprojected_sketch_points.count(),
            gaps.unprojected_sketch_curves.count(),
            gaps.unprojected_sketch_surfaces.count()
        ],
        [0; 3]
    );
    assert_eq!(gaps.ownerless_sketch_geometry, [0; 3]);
}
