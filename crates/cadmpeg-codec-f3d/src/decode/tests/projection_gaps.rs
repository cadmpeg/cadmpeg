// SPDX-License-Identifier: Apache-2.0
//! Decode-module projection and completeness unit tests.

use super::super::{
    apply_appearance_base_colors, container_only_dimension_parameters,
    unresolved_dimension_companion_count, DesignProjectionGaps, DimensionCompanionSources,
};
use crate::design::sketches::Sketches;
use crate::native::F3dNative;
use cadmpeg_core::serde_erase::json;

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
        let mut losses = vec![F3dLossCode::ParameterUnitUntyped.note("two untyped units")];
        super::super::refresh_parameter_unit_loss(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            &mut losses,
        )
        .unwrap();
        assert_eq!(losses.len(), 1);
        assert!(losses[0].message.starts_with("1 decoded Design parameter"));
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
        assert!(losses[0].message.starts_with("2 decoded Design parameter"));
    });
}

#[test]
fn a_parameter_in_no_units_has_a_settled_quantity_kind() {
    use crate::design::decode::parameters::parse_design_parameter_record;
    use crate::design::parameters::untyped_parameter_unit_count;
    use crate::design::test_support::parameter_record;
    let count = |unit| {
        let record = parameter_record(None, "4", "User Parameter", Some(unit), "Steps", 4.0);
        untyped_parameter_unit_count(&[parse_design_parameter_record(&record).unwrap()])
    };
    assert_eq!(count("No Units"), 0);
    assert_eq!(count("custom"), 1);
}

use crate::records::{
    bodies::DesignBodyBinding,
    dimensions::{DesignDimensionLocusPair, DesignDimensionRecipeRecord},
    feature::scope::DesignParameterScope,
    parameters::{DesignParameterCompanion, DesignParameterOwner},
    references::LostEdgeReference,
    sketch_geometry::{SketchCurveIdentity, SketchPoint},
    sketch_placement::DesignSketchPlacement,
    sketch_relations::SketchRelation,
};

fn design_projection_gaps(native: &F3dNative) -> DesignProjectionGaps {
    super::super::design_projection_gaps(native, &Sketches::default()).unwrap()
}

/// The projected sketch that the dimension frame of an owner without a scope
/// names resolves the owner.
#[test]
fn the_sketch_of_a_dimension_frame_resolves_an_owner_without_a_scope() {
    use crate::design::sketches::{Sketch, SketchFrame};
    use crate::design::test_support::typed_dimension_frame::{
        annotation_of, parameter, unscoped_owner, Kind, COMPANION, OWNER, SKETCH, STREAM,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    let placement = DesignSketchPlacement {
        id: format!("{}:placement#20", crate::ids::native_scope(STREAM)),
        scope_record_index: None,
        entity_id: crate::records::identity::DesignEntityId::from_parts("0", u64::from(SKETCH)),
        ..crate::test_support::region_selection::sketch_placement()
    };
    let sketch = Sketch {
        id: crate::record_ids::neutral_sketch_id(&placement),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: Some(placement.id.clone()),
    };
    let native = F3dNative {
        design_parameters: vec![parameter(500, Kind::Diameter)],
        design_parameter_owners: vec![unscoped_owner(OWNER, 500, OWNER + 1, COMPANION)],
        design_dimension_annotation_frames: vec![annotation_of(400, OWNER, SKETCH)],
        design_sketch_placements: vec![placement],
        ..F3dNative::default()
    };
    let unresolved = |planar| {
        let sketches = Sketches {
            planar,
            ..Sketches::default()
        };
        super::super::design_projection_gaps(&native, &sketches)
            .unwrap()
            .unresolved_parameter_owners
    };
    assert_eq!(unresolved(Vec::new()), 1);
    assert_eq!(unresolved(vec![sketch]), 0);
}

#[test]
fn design_projection_gaps_count_native_equal_relations_of_two_ellipses() {
    /// A relation kind, its returned members, and an auxiliary member.
    type Case<'a> = (&'a str, &'a [Option<&'a str>], Option<&'a str>);
    use crate::design::sketches::{
        NativeOperandField, SketchConstraint, SketchConstraintDefinition, SketchEntity,
        SketchGeometry, SketchNativeOperand,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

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
        SketchRelation::try_new(crate::records::sketch_relations::SketchRelationDraft {
            id: "native:sketch-relation".into(),
            record_index: 1,
            class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
                .unwrap(),
            byte_offset: 0,
            state_offset: 0,
            owner_reference: 1,
            owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
            auxiliary_references: crate::records::identity::ReferenceRun::located(Vec::new()),
            rectangular_counted_reference_count: None,
            members: (Vec::new()).try_into().expect("uniform member resolution"),
            owner_reference_offset: 0,
            definition: crate::records::sketch_relations::SketchRelationDefinition::new(0, None)
                .expect("valid relation definition"),
            entity_genesis: None,
            return_members: (Vec::new()).try_into().expect("uniform member resolution"),
            raw_bytes: vec![0; 160],
        })
        .unwrap(),
    );
    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.native_sketch_relations, 5);
    assert_eq!(gaps.native_equal_ellipses, 2);
    assert_eq!(gaps.native_dimensions, 1);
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
    assert!(named[0]
        .message
        .starts_with("2 sketch relation(s) with only the equal bit on two elliptical entities"));
}

#[test]
fn design_projection_gaps_count_equal_owner_groups_that_withhold_an_elliptical_equal() {
    /// A group's state, owner role, loci, and the relation the decoder emitted
    /// for it.
    type Case = (u32, u32, [u32; 2], Option<bool>);
    use crate::design::sketches::{
        SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
    };
    use crate::records::dimensions::{DesignDimensionLocus, DesignDimensionLocusGroup};
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Length, PositiveLength};
    use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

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
            class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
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
        returned: crate::records::identity::Located {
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
                class_tag: crate::records::references::DesignClassTag::try_from("277".to_owned())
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
                next_class_tag: crate::records::references::DesignClassTag::try_from(
                    "273".to_owned(),
                )
                .unwrap(),
                next_record_index: 0,
                next_byte_offset: 0,
            });
    }

    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.withheld_equal_ellipse_groups, 2);
    assert_eq!(gaps.native_equal_ellipses, 0);
    assert_eq!(gaps.native_dimensions, 1);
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
    assert!(named[0].message.starts_with(
        "2 dimension locus group(s) whose owner role names the equal constraint and no other constraint"
    ));
}

#[test]
fn fixture_text_style_gaps_have_a_distinct_loss_count() {
    for case in crate::test_support::sketch_text::text_fixture_records() {
        let mut native = F3dNative::default();
        native.sketch_texts.push(case.decode());
        let gaps = design_projection_gaps(&native);
        assert_eq!(
            gaps.unprojected_sketch_text_styles,
            usize::from(!case.neutral_state),
            "{}",
            case.label
        );
        assert_eq!(
            gaps.unprojected_sketch_texts,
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
    use crate::records::dimensions::{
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
            class_tag: crate::records::references::DesignClassTag::try_from("256".to_owned())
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
            return_members: vec![crate::records::identity::Located {
                value: std::num::NonZeroU32::new(10).unwrap(),
                offset: 97 + operand_bytes,
            }],
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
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
    assert_eq!(gaps.one_operand_offset_frames, 1);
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
    assert!(named[0].message.starts_with("1 offset dimension(s)"));
}

#[test]
fn design_projection_gaps_count_unresolved_body_map_pairs() {
    let mut native = F3dNative::default();
    native.design_body_bindings.push(
        DesignBodyBinding::try_from(crate::records::bodies::DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            id: "f3d:Design/BulkStream.dat:design-body-binding#0".into(),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 0,
            asm_body_key_offset: 0,
            entity_suffix: 1,
            entity_suffix_offset: 8,
            blob_name: "BREP.snapshot.smb".into(),
            blob_name_offset: 16,
            body: None,
        })
        .unwrap(),
    );

    assert_eq!(design_projection_gaps(&native).unresolved_body_bindings, 1);
}

#[test]
fn design_projection_gaps_count_each_retained_selection_family() {
    use crate::design::sketches::{
        Sketch, SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    let mut sketches = Sketches::default();
    sketches.constraints.push(SketchConstraint {
        id: SketchConstraintId::mint("synthetic:test:id#constraint").unwrap(),
        sketch: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        definition: SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("dimension").unwrap(),
            native_state: None,
            native_properties: std::collections::BTreeMap::new(),
            entities: vec![SketchEntityId::mint("synthetic:test:id#entity").unwrap()],
            parameter: None,
            operands: Vec::new(),
        },
        driving: None,
        native_ref: Some("native:sketch-relation".into()),
    });
    let mut native_dimension = sketches.constraints[0].clone();
    native_dimension.id = SketchConstraintId::mint("synthetic:test:id#dimension").unwrap();
    native_dimension.native_ref = Some("native:dimension-companion".into());
    sketches.constraints.push(native_dimension);
    let mut native = F3dNative::default();
    native.design_sketch_placements.push(DesignSketchPlacement {
        frame: crate::records::sketch_placement::DesignSketchFrame::new(
            0,
            crate::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),

        id: "native:sketch-placement".into(),
        scope_record_index: Some(10),
        entity_id: crate::records::identity::DesignEntityId::try_from("Sketch_1".to_owned())
            .expect("valid entity ID"),

        visibility: None,
        display_name: None,

        class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned()).unwrap(),
        record_index: 10,

        paired_class_tag: crate::records::references::DesignClassTag::try_from("001".to_owned())
            .unwrap(),
    });
    native.sketch_points.push(
        SketchPoint::try_from(crate::records::sketch_geometry::SketchPointDraft {
            id: "native:sketch-point".into(),
            record_index: 11,
            owner_reference: Some(1),
            geometry_group: None,
            class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
                .unwrap(),
            byte_offset: 0,
            coordinate_offset: 0,
            companion: crate::records::sketch_geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: crate::records::sketch_geometry::SketchPointRecordForm::version11(
                1,
                crate::records::sketch_geometry::SketchPointClosure::Selector0State0,
                None,
                0.0,
            ),
            paired_reference: 0,
            coordinates: Point2::new(0.0, 0.0),
        })
        .unwrap(),
    );
    native.sketch_curve_identities.push(SketchCurveIdentity {
        id: "native:sketch-curve".into(),
        record_index: 12,
        owner_reference: Some(1),
        geometry_group: None,
        class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned()).unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(1).unwrap(),
        secondary_id: 2,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    });
    native.lost_edge_references.push(
        LostEdgeReference::new(
            "f3d:test:lost-edge-reference#2".into(),
            0,
            "000".into(),
            0,
            "001".into(),
            1,
        )
        .expect("valid lost-edge record layout"),
    );
    native.sketch_relations.push(
        SketchRelation::try_new(crate::records::sketch_relations::SketchRelationDraft {
            id: "native:sketch-relation".into(),
            record_index: 1,
            class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
                .unwrap(),
            byte_offset: 0,
            state_offset: 0,
            owner_reference: 1,
            owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
            auxiliary_references: crate::records::identity::ReferenceRun::located(Vec::new()),
            rectangular_counted_reference_count: None,
            members: (Vec::new()).try_into().expect("uniform member resolution"),
            owner_reference_offset: 0,
            definition: crate::records::sketch_relations::SketchRelationDefinition::new(0, None)
                .expect("valid relation definition"),
            entity_genesis: None,
            return_members: (Vec::new()).try_into().expect("uniform member resolution"),
            raw_bytes: vec![0; 160],
        })
        .unwrap(),
    );
    native.design_parameters.push(
        crate::records::parameters::DesignParameter::try_from(
            crate::records::parameters::DesignParameterDraft {
                id: "f3d:test:design-parameter#2".into(),
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
                    .unwrap(),
                record_index: 2,
                source_ordinal: 2,
                source: crate::records::parameters::DesignParameterSource::new(
                    "Linear Dimension-2".into(),
                    Some(3),
                    Some(crate::records::identity::Located {
                        value: crate::records::parameters::DesignParameterDiscriminator::Code0,
                        offset: 22,
                    }),
                )
                .unwrap(),
                expression: "1 mm".into(),
                expression_offset: 40,
                source_kind_offset: 60,

                unit: Some(crate::records::identity::RecordedValue {
                    value: "native-unit".into(),
                    offset: 70,
                }),
                name: "d2".into(),
                name_offset: 80,
                evaluated_value: 0.1,
                evaluated_value_offset: 90,
            },
        )
        .unwrap(),
    );
    native.design_parameter_scopes.push(
        DesignParameterScope::try_new(
            crate::records::feature::scope::DesignParameterScopeDraft {
                id: "native:unprojected-scope".into(),
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("000".to_owned())
                    .unwrap(),
                record_index: 3,
                frame_length: 200,
                kind_offset: 0,
                feature_ordinal: std::num::NonZeroU32::MIN,
                feature_ordinal_offset: 0,
                label: None,
                history_state_id: None,
                previous_history_state_id: None,
                previous_history_state_id_offset: None,
                reference_count_offset: 9,
                reference_members: crate::records::identity::ReferenceRun::from_columns(
                    vec![1],
                    vec![0],
                    "reference_members",
                )
                .unwrap(),
                payload: crate::records::feature::scope::DesignFeatureKind::try_from(
                    "Unsupported".to_owned(),
                )
                .expect("native family name")
                .try_into()
                .unwrap(),
                unclosed_construction_operand_groups: Vec::new(),
                deleted_members: None,
                paired_class_tag: crate::records::references::DesignClassTag::try_from(
                    "001".to_owned(),
                )
                .unwrap(),
                paired_byte_offset: 1,
            }
            .with_fixture_layout(),
        )
        .unwrap(),
    );
    assert_eq!(
        super::super::design_projection_gaps(&native, &sketches).unwrap(),
        DesignProjectionGaps {
            unresolved_body_bindings: 0,
            history_only_body_bindings: 0,
            assumed_reference_image_flags: 0,
            unresolved_parameter_owners: 1,
            untyped_parameter_units: 1,
            native_sketch_relations: 1,
            native_equal_ellipses: 0,
            withheld_equal_ellipse_groups: 0,
            one_operand_offset_frames: 0,
            native_dimensions: 1,
            unprojected_sketch_placements: 1,
            unprojected_sketch_points: 1,
            unprojected_sketch_curves: 1,
            unprojected_sketch_surfaces: 0,
            unprojected_sketch_texts: 0,
            unprojected_sketch_text_styles: 0,
            unprojected_sketch_relations: 0,
            unprojected_sketch_pattern_states: 0,
            unprojected_sketch_flags: 0,
            unprojected_dimensions: 0,
            unrepaired_lost_edge_references: 1,
            unplaced_linked_scopes: Vec::new(),
            record_ordered_linked_scopes: Vec::new(),
        }
    );

    native.design_construction_operand_groups.push(
        json::from_value(cadmpeg_core::json!({
            "id": "native:partial-edges",
            "scope_record_index": 1,
            "scope_reference_ordinal": 0,
            "record_index": 2,
            "byte_offset": 0,
            "class_tag": "300",
            "members": [3],
            "lost_edge_references": ["f3d:test:lost-edge-reference#2"],
            "member_offsets": [0],
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 1.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role": 0x10_0000_0000u64,
            "role_offset": 0,
            "paired_class_tag": "258",
            "paired_byte_offset": 0
        }))
        .expect("lost-reference construction group"),
    );
    let group = native
        .design_construction_operand_groups
        .last_mut()
        .unwrap();
    group.selected = Some(
        crate::records::topology::construction::DesignGroupSelection {
            entity: crate::records::topology::construction::DesignGroupEntity::Edge,
            state_id: 1,
            member_slots: vec![None],
            slots: Vec::new(),
            inferred: false,
            member_evidence: Vec::new(),
        },
    );
    assert_eq!(
        super::super::design_projection_gaps(&native, &sketches)
            .unwrap()
            .unrepaired_lost_edge_references,
        1
    );
    let selected = native
        .design_construction_operand_groups
        .last_mut()
        .unwrap()
        .selected
        .as_mut()
        .unwrap();
    selected.member_slots[0] = Some(7);
    selected.slots.push(7);
    assert_eq!(
        super::super::design_projection_gaps(&native, &sketches)
            .unwrap()
            .unrepaired_lost_edge_references,
        0
    );

    native.sketch_points[0].owner_reference = None;
    native.sketch_curve_identities[0].owner_reference = None;
    let ownerless = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(ownerless.unprojected_sketch_points, 0);
    assert_eq!(ownerless.unprojected_sketch_curves, 0);
    native.sketch_points[0].owner_reference = Some(1);
    native.sketch_curve_identities[0].owner_reference = Some(1);

    sketches.planar.push(Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Default::default(),
        native_ref: Some("native:sketch-placement".into()),
    });
    for (id, native_ref) in [
        ("synthetic:test:id#point", "native:sketch-point"),
        ("synthetic:test:id#curve", "native:sketch-curve"),
    ] {
        sketches.entities.push(
            SketchEntity::new(
                SketchEntityId::mint(id).unwrap(),
                SketchId::mint("synthetic:test:id#sketch").unwrap(),
                SketchGeometry::point(Point2::new(0.0, 0.0)).unwrap(),
            )
            .with_native_ref(Some(native_ref.into())),
        );
    }
    let gaps = super::super::design_projection_gaps(&native, &sketches).unwrap();
    assert_eq!(gaps.unprojected_sketch_placements, 0);
    assert_eq!(gaps.unprojected_sketch_points, 0);
    assert_eq!(gaps.unprojected_sketch_curves, 0);
}

#[test]
fn payload_bearing_dimension_companion_uses_the_governing_dimension_frame() {
    let stream = "f3d:test/BulkStream.dat";
    let mut sketches = Sketches::default();
    let mut native = F3dNative::default();
    native.design_parameters.push(
        crate::records::parameters::DesignParameter::try_from(
            crate::records::parameters::DesignParameterDraft {
                id: format!("{stream}:design-parameter#28"),
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("305".to_owned())
                    .unwrap(),
                record_index: 28,
                source_ordinal: 0,
                source: crate::records::parameters::DesignParameterSource::new(
                    "Linear Dimension-2".into(),
                    Some(29),
                    Some(crate::records::identity::Located {
                        value: crate::records::parameters::DesignParameterDiscriminator::Code0,
                        offset: 22,
                    }),
                )
                .unwrap(),
                expression: "5 mm".into(),
                expression_offset: 40,
                source_kind_offset: 60,

                unit: Some(crate::records::identity::RecordedValue {
                    value: "mm".into(),
                    offset: 90,
                }),
                name: "d1".into(),
                name_offset: 100,
                evaluated_value: 0.5,
                evaluated_value_offset: 110,
            },
        )
        .unwrap(),
    );
    native.design_parameter_owners.push(
        DesignParameterOwner::try_from(crate::records::parameters::DesignParameterOwnerWire {
            id: format!("{stream}:design-parameter-owner#29"),
            byte_offset: 120,
            frame_length: 104,
            class_tag: crate::records::references::DesignClassTag::try_from("292".to_owned())
                .unwrap(),
            record_index: 29,
            scope_record_index: 1,
            local_ordinal: 0,
            evaluated_value: 0.5,
            evaluated_value_offset: 160,
            parameter_record_index: 28,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 30,
        })
        .unwrap(),
    );
    native.design_parameter_companions.push(
        DesignParameterCompanion::unbound(
            format!("{stream}:design-parameter-companion#30"),
            220,
            crate::records::references::DesignClassTag::try_from("408".to_owned()).unwrap(),
            30,
            29,
            std::num::NonZeroU64::new(1).unwrap(),
            262,
        )
        .bound(crate::records::parameters::DesignCompanionPayload::new(
            278,
            100,
            Vec::new(),
        )),
    );
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        1
    );
    sketches
        .constraints
        .push(crate::design::sketches::SketchConstraint {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
                "f3d:model:sketch-constraint#dimension",
            )
            .unwrap(),
            sketch: cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#1").unwrap(),
            definition: crate::design::sketches::SketchConstraintDefinition::Distance {
                entities: ["first", "second"]
                    .map(|name| {
                        cadmpeg_ir::design::ids::SketchEntityId::mint(format!(
                            "f3d:model:sketch-entity#{name}"
                        ))
                        .unwrap()
                    })
                    .to_vec(),
                parameter: cadmpeg_ir::design::ids::ParameterId::mint("f3d:model:parameter#1")
                    .unwrap(),
            },
            driving: None,
            native_ref: Some(format!("{stream}:design-parameter-companion#30")),
        });
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        0
    );
    sketches.constraints.clear();

    let mut recipe_backed = native.clone();
    recipe_backed
        .design_dimension_recipe_records
        .push(DesignDimensionRecipeRecord {
            id: format!("{stream}:design-dimension-recipe-record#31"),
            companion_record_index: 30,
            recipe_ordinal: 0,
            recipe_id: format!("{stream}:construction-recipe#31"),
            recipe_kind: crate::records::recipes::ConstructionRecipeKind::Edge,
            byte_offset: 278,
            class_tag: crate::records::references::DesignClassTag::try_from("423".to_owned())
                .unwrap(),
            record_index: 31,
            frame_length: 100,
            prefix_offset: 300,
            prefix_bytes: Vec::new().into(),
            references: Vec::new(),
            program_offset: 320,
            program: vec![-1],
            matching_edge_operand_ids: Vec::new(),
        });
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&recipe_backed),
            &sketches
        ),
        0
    );

    let framed = |typed: bool| {
        let mut framed = native.clone();
        framed.design_dimension_annotation_frames.push(
            crate::design::test_support::annotation_frame(
                &crate::design::test_support::AnnotationFrameSpec {
                    stream,
                    typed,
                    container: 99,
                    governed_companion: 30,
                    governing_owner: 29,
                    sketch: 1,
                    member: 40,
                },
            ),
        );
        framed
    };
    let count = |native: &F3dNative, sketches: &Sketches| {
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(native),
            sketches,
        )
    };
    assert_eq!(count(&framed(false), &sketches), 0);
    let typed = framed(true);
    assert_eq!(count(&typed, &sketches), 1);
    let frame = typed
        .design_dimension_annotation_frames
        .last()
        .unwrap()
        .id
        .clone();
    sketches
        .constraints
        .push(crate::design::sketches::SketchConstraint {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
                "f3d:model:sketch-constraint#typed",
            )
            .unwrap(),
            sketch: cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#1").unwrap(),
            definition: crate::design::sketches::SketchConstraintDefinition::Radius {
                entity: cadmpeg_ir::design::ids::SketchEntityId::mint(
                    "f3d:model:sketch-entity#first",
                )
                .unwrap(),
                parameter: cadmpeg_ir::design::ids::ParameterId::mint("f3d:model:parameter#1")
                    .unwrap(),
            },
            driving: None,
            native_ref: Some(frame.clone()),
        });
    assert_eq!(count(&typed, &sketches), 0);
    sketches.constraints.clear();
    sketches
        .spatial_constraints
        .push(crate::design::sketches::SpatialSketchConstraint {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
                "f3d:model:sketch-constraint#typed",
            )
            .unwrap(),
            sketch: cadmpeg_ir::design::ids::SpatialSketchId::mint("f3d:model:spatial-sketch#1")
                .unwrap(),
            definition: crate::design::sketches::SpatialSketchConstraintDefinition::Fixed {
                entity: cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(
                    "f3d:model:spatial-sketch-entity#first",
                )
                .unwrap(),
            },
            native_ref: Some(frame),
        });
    assert_eq!(count(&typed, &sketches), 0);
    sketches.spatial_constraints.clear();

    native.design_dimension_locus_pairs = vec![DesignDimensionLocusPair::try_new(
        crate::records::dimensions::DesignDimensionLocusPairDraft {
            id: format!("{stream}:design-dimension-locus-pair#278"),
            companion_record_index: 99,
            governing_companion_record_index: 30,
            byte_offset: 278,
            class_tag: crate::records::references::DesignClassTag::try_from("423".to_owned())
                .unwrap(),
            record_index: 31,
            frame_length: 100,
            opaque_index: Some(crate::records::identity::Located {
                value: 0,
                offset: 313,
            }),
            loci: [
                crate::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(40),
                    geometry_reference_offset: 318,
                    role: 1,
                    role_offset: 328,
                },
                crate::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(41),
                    geometry_reference_offset: 333,
                    role: 2,
                    role_offset: 343,
                },
            ],
            kind_mask: None,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "259".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 378,
        },
    )
    .unwrap()]
    .try_into()
    .expect("pair arena");
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        0
    );
    assert!(container_only_dimension_parameters(&native).is_empty());
    let mut pairs = native.design_dimension_locus_pairs.to_vec();
    pairs[0].companion_record_index = 30;
    pairs[0].governing_companion_record_index = 99;
    native.design_dimension_locus_pairs = pairs.try_into().expect("pair arena");
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        0
    );
    assert_eq!(container_only_dimension_parameters(&native).len(), 1);

    native.design_dimension_locus_pairs = Default::default();
    native.design_dimension_null_locus_pairs = vec![DesignDimensionLocusPair::try_new(
        crate::records::dimensions::DesignDimensionLocusPairDraft {
            id: format!("{stream}:design-dimension-null-locus-pair#278"),
            companion_record_index: 99,
            governing_companion_record_index: 30,
            byte_offset: 278,
            class_tag: crate::records::references::DesignClassTag::try_from("423".to_owned())
                .unwrap(),
            record_index: 31,
            frame_length: 100,
            opaque_index: None,
            loci: [
                crate::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: None,
                    geometry_reference_offset: 303,
                    role: 14,
                    role_offset: 313,
                },
                crate::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(40),
                    geometry_reference_offset: 318,
                    role: 3,
                    role_offset: 328,
                },
            ],
            kind_mask: None,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "259".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 378,
        },
    )
    .unwrap()]
    .try_into()
    .expect("pair arena");
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        0
    );
    let mut pairs = native.design_dimension_null_locus_pairs.to_vec();
    pairs[0].companion_record_index = 30;
    pairs[0].governing_companion_record_index = 99;
    native.design_dimension_null_locus_pairs = pairs.try_into().expect("pair arena");
    assert_eq!(
        unresolved_dimension_companion_count(
            &DimensionCompanionSources::from_native(&native),
            &sketches
        ),
        0
    );
}

#[test]
fn appearance_base_colors_fill_only_uncolored_unambiguous_targets() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::topology::Color;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let first_face = ir.geometry.faces[0].id.clone();
    let second_face = ir.geometry.faces[1].id.clone();
    let direct = Color::new(0.9, 0.8, 0.7, 1.0).expect("valid color");
    let material = Color::new(0.1, 0.2, 0.3, 1.0).expect("valid color");
    ir.geometry.bodies[0].color = Some(direct);
    ir.model.appearances.push(Appearance {
        id: AppearanceId::mint("f3d:test:appearance#material").expect("identity grammar"),
        name: None,
        asset_guid: None,
        library_id: None,
        textures: Vec::new(),
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: Some(material),
        properties: Default::default(),
    });
    let binding = |id: &str, target: AppearanceTarget| AppearanceBinding {
        id: format!("test:model:appearance-binding#{id}")
            .try_into()
            .expect("valid identity"),
        target: target.into(),
        appearance: AppearanceId::mint("f3d:test:appearance#material").expect("identity grammar"),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: Default::default(),
        native_ref: None,
    };
    ir.model.appearance_bindings = vec![
        binding("body", AppearanceTarget::Body(body)),
        binding("face", AppearanceTarget::Face(first_face)),
        binding("ambiguous-a", AppearanceTarget::Face(second_face.clone())),
        binding("ambiguous-b", AppearanceTarget::Face(second_face)),
    ];

    apply_appearance_base_colors(&mut ir);
    assert_eq!(ir.geometry.bodies[0].color, Some(direct));
    assert_eq!(ir.geometry.faces[0].color, Some(material));
    assert_eq!(ir.geometry.faces[1].color, None);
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
        let unsupported = !neutral_state;
        assert_eq!(
            gaps.unprojected_sketch_pattern_states,
            usize::from(unsupported),
            "{}",
            case.label
        );
        assert_eq!(
            gaps.unprojected_sketch_relations,
            usize::from(!unsupported),
            "{}",
            case.label
        );
    }
}

#[test]
fn design_projection_gaps_omit_a_modern_canvas_with_a_cleared_flag() {
    let mut native = F3dNative::default();
    native
        .design_canvas_images
        .push(crate::test_support::canvas::canvas_image_fixture());
    assert_eq!(
        design_projection_gaps(&native).assumed_reference_image_flags,
        0
    );
    let mut cleared = crate::test_support::canvas::canvas_wire_fixture();
    cleared["id"] = cadmpeg_core::json!("f3d:native:canvas#1");
    cleared["second_boundary_flag"] = cadmpeg_core::json!(false);
    native
        .design_canvas_images
        .push(json::from_value(cleared).unwrap());
    assert_eq!(
        design_projection_gaps(&native).assumed_reference_image_flags,
        0
    );
}
