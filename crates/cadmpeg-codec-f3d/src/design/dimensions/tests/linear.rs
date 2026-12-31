// SPDX-License-Identifier: Apache-2.0
use super::project_dimension_constraints;
use super::project_spatial_dimension_constraints;
use crate::design::decode::parameters::parse_design_parameter_record;
use crate::design::dimensions::directional_point_dimension;
use crate::design::dimensions::exact_counted_dimension_relation;
use crate::design::dimensions::repeated_linear_dimension;
use crate::design::sketches::SketchConstraintDefinition;
use crate::design::sketches::SketchEntity;
use crate::design::sketches::SketchGeometry;
use crate::design::sketches::SpatialSketch;
use crate::design::sketches::SpatialSketchConstraintDefinition;
use crate::design::sketches::SpatialSketchGeometry;
use crate::design::test_support::parameter_record;
use crate::record_ids::neutral_sketch_id;
use crate::record_ids::neutral_spatial_sketch_id;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::ids::neutral_parameter_id_parts;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionLocus;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusGroup;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusPair;
use cadmpeg_f3d_native::records::parameters::DesignParameterCompanion;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_geometry::SketchPoint;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;

#[test]
fn presentation_dimensions_use_direct_operands_with_measurement_proofs() {
    let sketch = SketchId::mint("generated:test:sketch#presentation").unwrap();
    let entity = |record_index: u32, geometry: SketchGeometry| {
        SketchEntity::new(
            SketchEntityId::mint(format!("generated:test:entity#{record_index}")).unwrap(),
            sketch.clone(),
            geometry,
        )
        .with_native_ref(Some(format!("stream:geometry#{record_index}")))
    };
    let line = entity(
        306,
        SketchGeometry::line(Point2::new(90.4875, -17.78), Point2::new(90.4875, 17.78)).unwrap(),
    );
    let circle = entity(
        331,
        SketchGeometry::circle(
            Point2::new(0.0, 0.0),
            cadmpeg_ir::scalar::Length::new(11.1125).unwrap(),
        )
        .unwrap(),
    );
    let arc = entity(
        796,
        SketchGeometry::arc(
            Point2::new(60.344_057_626_1, -19.05),
            cadmpeg_ir::scalar::Length::new(12.7).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.975_682_713_4).unwrap(),
        )
        .unwrap(),
    );
    let outer_arc = entity(
        782,
        SketchGeometry::arc(
            Point2::new(60.344_057_626_1, 19.05),
            cadmpeg_ir::scalar::Length::new(12.7).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.975_682_713_4).unwrap(),
        )
        .unwrap(),
    );
    let first_point = entity(
        1061,
        SketchGeometry::point(Point2::new(11.1125, -11.1125)).unwrap(),
    );
    let second_point = entity(
        1075,
        SketchGeometry::point(Point2::new(11.1125, -7.3025)).unwrap(),
    );
    let entities = [line, circle, arc, outer_arc, first_point, second_point];
    let projected = entities
        .iter()
        .map(|entity| {
            let record_index = entity
                .native_ref
                .as_deref()
                .and_then(|native_ref| native_ref.rsplit_once('#'))
                .and_then(|(_, index)| index.parse::<u32>().ok())
                .expect("synthetic native geometry record");
            (("stream", record_index), entity)
        })
        .collect::<std::collections::HashMap<_, _>>();
    let frame =
        |operands| cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame {
            id: "stream:presentation#0".into(),
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "314".to_owned(),
            )
            .unwrap(),
            record_index: 0,
            frame_length: 0,
            operands,
            presentation_bytes: Vec::new().into(),
            presentation_byte_offset: 0,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "281".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 0,
            owner_reference: 0,
            owner_reference_offset: 0,
            governing_owner_record_index: 0,
            governing_parameter_record_index: 0,
            governing_companion_record_index: 0,
        };
    let operand = |record_index| {
        cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationOperand {
            geometry_record_index: std::num::NonZeroU32::new(record_index).unwrap(),
            geometry_reference_offset: 0,
            role: 0,
            role_offset: 0,
        }
    };
    let tangent_span = parse_design_parameter_record(&parameter_record(
        Some(44),
        "7.9375",
        "Tangent Dimension-2",
        Some("cm"),
        "d4",
        7.9375,
    ))
    .expect("synthetic tangent dimension");
    assert!(matches!(
        crate::design::dimensions::presentation_dimension_definition("stream", &frame(vec![operand(306), operand(331)]), &projected, super::driving(&tangent_span, &cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d4").expect("identity grammar")), 1.0e-6),
        Some(SketchConstraintDefinition::Distance { entities, .. })
            if entities.len() == 2
    ));

    let far_span = parse_design_parameter_record(&parameter_record(
        Some(44),
        "10.16",
        "Tangent Dimension-2",
        Some("cm"),
        "d4_far",
        10.16,
    ))
    .expect("synthetic far tangent dimension");
    assert!(matches!(
        crate::design::dimensions::presentation_dimension_definition(
            "stream",
            &frame(vec![operand(306), operand(331)]),
            &projected,
            super::driving(
                &far_span,
                &cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d4_far")
                    .expect("identity grammar"),
            ),
            1.0e-6
        ),
        Some(SketchConstraintDefinition::Native { native_properties, entities, .. })
            if entities.len() == 2
                && native_properties.get("tangent_side").map(String::as_str) == Some("far")
    ));

    let tangent_radius = parse_design_parameter_record(&parameter_record(
        Some(45),
        "1.27",
        "Tangent Dimension-2",
        Some("cm"),
        "d16",
        1.27,
    ))
    .expect("synthetic tangent radius dimension");
    assert!(matches!(
        crate::design::dimensions::presentation_dimension_definition("stream", &frame(vec![operand(796)]), &projected, super::driving(&tangent_radius, &cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d16").expect("identity grammar")), 1.0e-6),
        Some(SketchConstraintDefinition::Radius { entity, .. })
            if entity.as_str() == "generated:test:entity#796"
    ));
    assert!(matches!(
        crate::design::dimensions::presentation_dimension_definition("stream", &frame(vec![operand(782), operand(796)]), &projected, super::driving(&tangent_radius, &cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d16").expect("identity grammar")), 1.0e-6),
        Some(SketchConstraintDefinition::Distance { entities, .. })
            if entities.len() == 2
    ));
    let ambiguous_tangent = parse_design_parameter_record(&parameter_record(
        Some(47),
        "3.81",
        "Tangent Dimension-2",
        Some("cm"),
        "d16_ambiguous",
        3.81,
    ))
    .expect("synthetic ambiguous tangent dimension");
    assert!(
        crate::design::dimensions::presentation_dimension_definition(
            "stream",
            &frame(vec![operand(782), operand(796)]),
            &projected,
            super::driving(
                &ambiguous_tangent,
                &cadmpeg_ir::design::ids::ParameterId::mint(
                    "synthetic:test:id#parameter:d16_ambiguous"
                )
                .expect("identity grammar")
            ),
            1.0e-6
        )
        .is_none()
    );

    let point_distance = parse_design_parameter_record(&parameter_record(
        Some(46),
        "0.381",
        "Linear Dimension-2",
        Some("cm"),
        "d32",
        0.381,
    ))
    .expect("synthetic point distance dimension");
    let point_definition = crate::design::dimensions::presentation_dimension_definition(
        "stream",
        &frame(vec![operand(1061), operand(1075)]),
        &projected,
        super::driving(
            &point_distance,
            &cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d32")
                .expect("identity grammar"),
        ),
        1.0e-6,
    );
    assert!(matches!(
        point_definition,
        Some(SketchConstraintDefinition::VerticalDistance { .. })
    ));
}

#[test]
fn a_linear_diameter_is_twice_the_distance_from_the_centreline() {
    let entity = |id: &str, geometry| {
        crate::design::sketches::SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("generated:test:sketch#linear-diameter").unwrap(),
            geometry,
        )
    };
    let centreline = entity(
        "generated:test:line#centreline",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(0.0, 10.0)).unwrap(),
    );
    let line = entity(
        "generated:test:line#side",
        SketchGeometry::line(Point2::new(5.0, 2.0), Point2::new(5.0, 8.0)).unwrap(),
    );
    let point = entity(
        "generated:test:point#side",
        SketchGeometry::point(Point2::new(-5.0, 12.0)).unwrap(),
    );
    let parameter_id =
        cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#diameter")
            .expect("identity grammar");
    let diameter = |side, value| {
        crate::design::dimensions::linear_diameter(
            [&centreline, side],
            value,
            parameter_id.clone(),
            1.0e-6,
        )
    };
    for side in [&line, &point] {
        assert_eq!(
            diameter(side, 10.0),
            Some(SketchConstraintDefinition::LinearDiameter {
                entities: [centreline.id().clone(), side.id().clone()],
                parameter: parameter_id.clone(),
            })
        );
        assert_eq!(diameter(side, 5.0), None);
    }
}

#[test]
fn counted_linear_graph_selects_one_parameter_backed_direction() {
    let entity = |id: &str, position| {
        crate::design::sketches::SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("generated:test:sketch#0").unwrap(),
            SketchGeometry::point(position).unwrap(),
        )
    };
    let first = entity("generated:test:point#first", Point2::new(4.0, 16.0));
    let second = entity("generated:test:point#second", Point2::new(4.0, 14.0));
    let parameter = cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#distance")
        .expect("identity grammar");

    let definition =
        directional_point_dimension(&[&first, &second], 2.0, parameter.clone(), 0.0, None).unwrap();
    assert!(matches!(
        definition,
        SketchConstraintDefinition::VerticalDistance {
            first: cadmpeg_ir::design::stated_relation::SketchLocus::Entity(ref first_id),
            second: cadmpeg_ir::design::stated_relation::SketchLocus::Entity(ref second_id),
            parameter: ref parameter_id,
        } if first_id == first.id() && second_id == second.id() && parameter_id == &parameter
    ));
    assert!(directional_point_dimension(&[&first, &second], 3.0, parameter, 0.0, None).is_none());

    let diagonal = entity("generated:test:point#diagonal", Point2::new(7.0, 14.0));
    assert!(matches!(
        directional_point_dimension(
            &[&first, &diagonal],
            3.0,
            cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#horizontal")
                .expect("identity grammar"),
            0.0,
            None
        ),
        Some(SketchConstraintDefinition::HorizontalDistance { .. })
    ));
    let square = entity("generated:test:point#square", Point2::new(6.0, 18.0));
    let ambiguous = |kind_mask| {
        directional_point_dimension(
            &[&first, &square],
            2.0,
            cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#ambiguous")
                .expect("identity grammar"),
            0.0,
            kind_mask,
        )
    };
    assert!(ambiguous(None).is_none());
    assert!(ambiguous(Some(0x4000)).is_none());
    assert!(matches!(
        ambiguous(Some(0x40_0000)),
        Some(SketchConstraintDefinition::HorizontalDistance { .. })
    ));
    assert!(matches!(
        ambiguous(Some(0x80_0000)),
        Some(SketchConstraintDefinition::VerticalDistance { .. })
    ));
}

#[test]
fn counted_linear_graph_projects_exact_auxiliary_relations() {
    let entity = |id: &str, geometry| {
        crate::design::sketches::SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("generated:test:sketch#0").unwrap(),
            geometry,
        )
    };
    let horizontal = entity(
        "generated:test:line#horizontal",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let vertical = entity(
        "generated:test:line#vertical",
        SketchGeometry::line(Point2::new(0.0, -2.0), Point2::new(0.0, 2.0)).unwrap(),
    );
    let parallel = entity(
        "generated:test:line#parallel",
        SketchGeometry::line(Point2::new(0.0, 2.0), Point2::new(10.0, 2.0)).unwrap(),
    );
    let point = entity(
        "generated:test:point#on-line",
        SketchGeometry::point(Point2::new(4.0, 0.0)).unwrap(),
    );
    let duplicate_point = entity(
        "generated:test:point#duplicate",
        SketchGeometry::point(Point2::new(4.0, 0.0)).unwrap(),
    );
    let arc = entity(
        "generated:test:arc#bounded",
        SketchGeometry::arc(
            Point2::new(3.0, 0.0),
            cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    );
    let arc_start = entity(
        "generated:test:point#arc-start",
        SketchGeometry::point(Point2::new(4.0, 0.0)).unwrap(),
    );
    let outside_arc = entity(
        "generated:test:point#outside-arc",
        SketchGeometry::point(Point2::new(2.0, 0.0)).unwrap(),
    );

    assert!(matches!(
        exact_counted_dimension_relation(&[&horizontal, &vertical],),
        Some(SketchConstraintDefinition::Perpendicular { .. })
    ));
    assert!(matches!(
        exact_counted_dimension_relation(&[&horizontal, &parallel],),
        Some(SketchConstraintDefinition::Parallel { .. })
    ));
    assert!(matches!(
        exact_counted_dimension_relation(&[&horizontal, &point],),
        Some(SketchConstraintDefinition::Coincident { .. })
    ));
    assert!(matches!(
        exact_counted_dimension_relation(&[&point, &duplicate_point],),
        Some(SketchConstraintDefinition::Coincident { .. })
    ));
    assert!(matches!(
        exact_counted_dimension_relation(&[&arc_start, &arc],),
        Some(SketchConstraintDefinition::Coincident { .. })
    ));
    assert!(exact_counted_dimension_relation(&[&outside_arc, &arc]).is_none());
}

pub(super) struct ExactPair {
    stream: &'static str,
    placement: DesignSketchPlacement,
    parameter: cadmpeg_f3d_native::records::parameters::DesignParameter,
    owner: cadmpeg_f3d_native::records::parameters::DesignParameterOwner,
    companion: DesignParameterCompanion,
    pub(super) pair: DesignDimensionLocusPair,
    pub(super) group: DesignDimensionLocusGroup,
    points: [SketchPoint; 2],
    sketch: SketchId,
    entities: Vec<SketchEntity>,
}

pub(super) fn exact_pair() -> ExactPair {
    let stream = "f3d:A";
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),

        id: format!("{stream}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_100".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,

        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "356".to_owned(),
        )
        .unwrap(),
        record_index: 11,

        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("{stream}:design-parameter#20"),
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 20,
            source_ordinal: 4,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-4".into(),
                Some(21),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 22,
                }),
            )
            .unwrap(),
            expression: "2 mm".into(),
            expression_offset: 40,
            source_kind_offset: 60,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: "d4".into(),
            name_offset: 80,
            evaluated_value: 0.2,
            evaluated_value_offset: 90,
        },
    )
    .unwrap();
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: format!("{stream}:design-parameter-owner#21"),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 21,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.2).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 20,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 22,
        },
    )
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{stream}:design-parameter-companion#22"),
        0,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("408".to_owned())
            .unwrap(),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
    .bound(cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(58, 0, Vec::new()));
    let pair = DesignDimensionLocusPair::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusPairDraft {
            id: format!("{stream}:design-dimension-locus-pair#30"),
            companion_record_index: 99,
            governing_companion_record_index: 22,
            byte_offset: 30,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "277".to_owned(),
            )
            .unwrap(),
            record_index: 30,
            frame_length: 100,
            opaque_index: Some(cadmpeg_f3d_native::records::identity::Located {
                value: 0,
                offset: 65,
            }),
            loci: [
                cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(40),
                    geometry_reference_offset: 70,
                    role: 7,
                    role_offset: 80,
                },
                cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(41),
                    geometry_reference_offset: 85,
                    role: 8,
                    role_offset: 95,
                },
            ],
            kind_mask: None,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "273".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 130,
        },
    )
    .unwrap();
    let group = DesignDimensionLocusGroup {
        id: format!("{stream}:design-dimension-locus-group#140"),
        companion_record_index: 99,
        byte_offset: 140,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
        record_index: 31,
        frame_length: 100,
        loci: vec![DesignDimensionLocus {
            returned: cadmpeg_f3d_native::records::identity::Located {
                value: 40,
                offset: 210,
            },
            geometry_record_index: 40,
            geometry_reference_offset: 170,
            role: 0,
            role_offset: 180,
        }],
        owner_reference: 100,
        owner_reference_offset: 185,
        owner_role: 0,
        owner_role_offset: 195,
        state: 0,
        state_offset: 199,
        next_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "273".to_owned(),
        )
        .unwrap(),
        next_record_index: 32,
        next_byte_offset: 240,
    };
    let point = |record_index, y| {
        SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            id: format!("{stream}:sketch-point#{record_index}"),
            record_index,
            owner_reference: Some(100),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned())
                .unwrap(),
            byte_offset: 0,
            coordinate_offset: 0,
            companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
                cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
                None,
                0.0,
            ),
            paired_reference: 0,
            coordinates: Point2::new(0.0, y),
        })
        .unwrap()
    };
    let points = [point(40, 0.0), point(41, 2.0)];
    let sketch = neutral_sketch_id(&placement);
    let entities = points
        .iter()
        .map(|point| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#point-{}", point.record_index))
                    .unwrap(),
                sketch.clone(),
                SketchGeometry::point(point.coordinates()).unwrap(),
            )
            .with_native_ref(Some(point.id.clone()))
        })
        .collect::<Vec<_>>();
    ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        sketch,
        entities,
    }
}

#[test]
fn exact_pair_suppresses_counted_frames_in_its_containing_companion() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        sketch,
        entities,
    } = exact_pair();

    let constraints = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );

    assert_eq!(constraints.len(), 1);
    assert!(matches!(
        &constraints[0].definition,
        SketchConstraintDefinition::VerticalDistance { .. }
    ));
    assert_eq!(constraints[0].driving, None);

    let spatial_sketch = SpatialSketch {
        id: neutral_spatial_sketch_id(&placement),
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: Some(placement.id.clone()),
    };
    let spatial_entities = points
        .iter()
        .map(|point| {
            crate::design::sketches::SpatialSketchEntity::new(
                cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(format!(
                    "synthetic:test:id#spatial-point-{}",
                    point.record_index
                ))
                .unwrap(),
                spatial_sketch.id.clone(),
                SpatialSketchGeometry::point(Point3::new(0.0, point.coordinates().v, 0.0)).unwrap(),
            )
            .with_native_ref(Some(point.id.clone()))
        })
        .collect::<Vec<_>>();
    assert!(project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        std::slice::from_ref(&spatial_sketch),
    )
    .is_empty());
    let spatial_constraints = project_spatial_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &[],
        },
        std::slice::from_ref(&spatial_sketch),
        &spatial_entities,
    );
    assert_eq!(spatial_constraints.len(), 1, "{spatial_constraints:#?}");
    assert!(matches!(
        &spatial_constraints[0],
        crate::design::sketches::SpatialSketchConstraint {
            sketch: actual_sketch,
            definition,
            ..
        } if matches!(definition, SpatialSketchConstraintDefinition::PointDistance { first, second, parameter: actual_parameter } if actual_sketch == &spatial_sketch.id
            && actual_parameter == &neutral_parameter_id_parts(stream, 20)
            && first == spatial_entities[0].id()
            && second == spatial_entities[1].id())
    ));

    let point_line = |line_z: f64| {
        let line_record = SketchCurveIdentity {
            id: format!("{stream}:sketch-curve#43"),
            record_index: 43,
            owner_reference: Some(100),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "300".to_owned(),
            )
            .unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(43).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        };
        let line_entity = crate::design::sketches::SpatialSketchEntity::new(
            cadmpeg_ir::design::ids::SpatialSketchEntityId::mint("synthetic:test:id#spatial-line")
                .unwrap(),
            spatial_sketch.id.clone(),
            SpatialSketchGeometry::line(
                Point3::new(-1.0, 0.0, line_z),
                Point3::new(1.0, 0.0, line_z),
            )
            .unwrap(),
        )
        .with_native_ref(Some(line_record.id.clone()));
        let mut draft = pair.clone().into_draft();
        draft.loci[1].geometry_record_index = std::num::NonZeroU32::new(43);
        let point_line_pair = DesignDimensionLocusPair::try_new(draft).unwrap();
        let entities = vec![spatial_entities[0].clone(), line_entity.clone()];
        let constraints = project_spatial_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: std::slice::from_ref(&point_line_pair),
                groups: std::slice::from_ref(&group),
                annotation_frames: &[],
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points[..1],
                curves: std::slice::from_ref(&line_record),
                entities: &[],
            },
            std::slice::from_ref(&spatial_sketch),
            &entities,
        );
        (constraints, line_entity)
    };
    let (constraints, line_entity) = point_line(2.0);
    assert_eq!(constraints.len(), 1, "{constraints:#?}");
    assert!(matches!(
        &constraints[0].definition,
        SpatialSketchConstraintDefinition::PointLineDistance { point, line, parameter: actual }
            if point == spatial_entities[0].id()
                && line == line_entity.id()
                && actual == &neutral_parameter_id_parts(stream, 20)
    ));
    let (constraints, _) = point_line(3.0);
    assert!(!constraints.is_empty());
    assert!(constraints.iter().all(|constraint| matches!(
        &constraint.definition,
        SpatialSketchConstraintDefinition::Native { .. }
    )));

    let axis_record = SketchCurveIdentity {
        id: format!("{stream}:sketch-curve#42"),
        record_index: 42,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "300".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(42).unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let axis_entity = crate::design::sketches::SpatialSketchEntity::new(
        cadmpeg_ir::design::ids::SpatialSketchEntityId::mint("synthetic:test:id#spatial-axis")
            .unwrap(),
        spatial_sketch.id.clone(),
        SpatialSketchGeometry::line(Point3::new(-1.0, 1.0, 0.0), Point3::new(1.0, 1.0, 0.0))
            .unwrap(),
    )
    .with_native_ref(Some(axis_record.id.clone()));
    let symmetry_group = DesignDimensionLocusGroup {
        id: format!("{stream}:design-dimension-locus-group#31"),
        companion_record_index: 22,
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
        record_index: 31,
        frame_length: 100,
        loci: vec![
            DesignDimensionLocus {
                returned: cadmpeg_f3d_native::records::identity::Located {
                    value: 40,
                    offset: 0,
                },
                geometry_record_index: 42,
                geometry_reference_offset: 0,
                role: 5,
                role_offset: 0,
            },
            DesignDimensionLocus {
                returned: cadmpeg_f3d_native::records::identity::Located {
                    value: 41,
                    offset: 0,
                },
                geometry_record_index: 40,
                geometry_reference_offset: 0,
                role: 0,
                role_offset: 0,
            },
            DesignDimensionLocus {
                returned: cadmpeg_f3d_native::records::identity::Located {
                    value: 42,
                    offset: 0,
                },
                geometry_record_index: 41,
                geometry_reference_offset: 0,
                role: 0,
                role_offset: 0,
            },
        ],
        owner_reference: 100,
        owner_reference_offset: 0,
        owner_role: 0x400,
        owner_role_offset: 0,
        state: 0,
        state_offset: 0,
        next_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "273".to_owned(),
        )
        .unwrap(),
        next_record_index: 32,
        next_byte_offset: 0,
    };
    let mut symmetry_parameter = parameter.clone();
    symmetry_parameter
        .try_set_source(
            cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-6".into(),
                symmetry_parameter.owner_record_index(),
                symmetry_parameter.family_discriminator(),
            )
            .unwrap(),
        )
        .unwrap();
    let mut symmetry_entities = spatial_entities.clone();
    symmetry_entities.push(axis_entity.clone());
    let symmetry_constraints = project_spatial_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&symmetry_parameter),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: std::slice::from_ref(&symmetry_group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: std::slice::from_ref(&axis_record),
            entities: &[],
        },
        std::slice::from_ref(&spatial_sketch),
        &symmetry_entities,
    );
    let mut near_entities = spatial_entities.clone();
    near_entities.push(
        crate::design::sketches::SpatialSketchEntity::new(
            axis_entity.id().clone(),
            axis_entity.sketch.clone(),
            SpatialSketchGeometry::line(
                Point3::new(-1.0, 1.000_005, 0.0),
                Point3::new(1.0, 1.000_005, 0.0),
            )
            .unwrap(),
        )
        .with_native_ref(axis_entity.native_ref.clone()),
    );
    let near_constraints = crate::design::dimensions::project_spatial_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&symmetry_parameter),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: std::slice::from_ref(&symmetry_group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: std::slice::from_ref(&axis_record),
            entities: &[],
        },
        std::slice::from_ref(&spatial_sketch),
        &near_entities,
        1.0e-4,
    )
    .constraints;
    assert!(
        near_constraints.iter().any(|constraint| matches!(
            constraint.definition,
            SpatialSketchConstraintDefinition::Symmetric { .. }
        )),
        "a reflection within the linear tolerance: {near_constraints:#?}"
    );
    assert_eq!(symmetry_constraints.len(), 2, "{symmetry_constraints:#?}");
    assert!(symmetry_constraints.iter().any(|constraint| matches!(
        &constraint.definition,
        SpatialSketchConstraintDefinition::Symmetric {
            first,
            second,
            axis,
        } if first == spatial_entities[0].id()
            && second == spatial_entities[1].id()
            && axis == axis_entity.id()
    )));
    assert!(symmetry_constraints.iter().any(|constraint| matches!(
        &constraint.definition,
        SpatialSketchConstraintDefinition::Native {
            native_kind,
            parameter: Some(_),
            ..
        } if native_kind == "Linear Dimension"
    )));

    let mut zero_parameter = parameter;
    zero_parameter.try_set_evaluated_value(0.0).unwrap();
    let mut duplicate_pair = pair.clone().into_draft();
    duplicate_pair.loci[1].geometry_record_index = duplicate_pair.loci[0].geometry_record_index;
    let duplicate_pair = DesignDimensionLocusPair::try_new(duplicate_pair).unwrap();
    let duplicate = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&zero_parameter),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&duplicate_pair),
            groups: &[],
            annotation_frames: &[],
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    assert_eq!(duplicate.len(), 1);
    assert!(matches!(
        &duplicate[0].definition,
        SketchConstraintDefinition::Native { ref operands, .. }
            if operands.iter().map(|operand| (operand.field.as_ref().map(|field| field.name.as_str()), operand.field.as_ref().and_then(|field| field.role), operand.object_index)).collect::<Vec<_>>()
                == [
                    (Some("first_locus"), Some(7), Some(40)),
                    (Some("second_locus"), Some(8), Some(40)),
                ]
    ));

    let mut group_owner = owner.clone();
    {
        let mut wire = cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire::from(
            group_owner.clone(),
        );
        wire.companion_record_index = group.companion_record_index;
        wire.record_index = group.companion_record_index - 1;
        wire.parameter_record_index = group.companion_record_index - 2;
        wire.id = format!("{stream}:design-parameter-owner#{}", wire.record_index);
        group_owner =
            cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(wire).unwrap();
    }
    let mut group_parameter = zero_parameter.clone();
    group_parameter.record_index = group_owner.parameter_record_index();
    group_parameter.id = format!("{stream}:design-parameter#{}", group_parameter.record_index);
    group_parameter
        .try_set_source(
            cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                zero_parameter.source_kind_str().into(),
                Some(group_owner.record_index()),
                zero_parameter.family_discriminator(),
            )
            .unwrap(),
        )
        .unwrap();
    let combined = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: &[zero_parameter, group_parameter.clone()],
            owners: &[owner, group_owner.clone()],
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    assert_eq!(combined.len(), 2);

    let grouped = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&group_parameter),
            owners: std::slice::from_ref(&group_owner),
            pairs: &[],
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    assert!(matches!(
        grouped.as_slice(),
        [crate::design::sketches::SketchConstraint {
            definition,
            ..
        }] if matches!(definition, SketchConstraintDefinition::Native {
                native_state: Some(0),
                operands,
                ..
            } if operands.iter().map(|operand| (operand.field.as_ref().map(|field| field.name.as_str()), operand.field.as_ref().and_then(|field| field.role), operand.object_index)).collect::<Vec<_>>()
            == [
                (Some("locus"), Some(0), Some(40)),
                (Some("owner"), Some(0), Some(100)),
                (Some("return"), None, Some(40)),
            ]
    )));

    let mut indirect_group = group;
    indirect_group.owner_reference = 999;
    let indirect = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&group_parameter),
            owners: std::slice::from_ref(&group_owner),
            pairs: &[],
            groups: std::slice::from_ref(&indirect_group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    assert_eq!(indirect.len(), 1);
    assert_eq!(indirect[0].sketch, sketch);
}

#[test]
fn repeated_linear_dimension_requires_disjoint_measurement_pairs() {
    use crate::design::sketches::{
        SketchConstraintDefinition as Definition, SketchDistanceMeasurement as Measurement,
    };
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::stated_relation::SketchLocus;

    let entity =
        |name: &str| SketchEntityId::mint(format!("generated:test:entity#{name}")).unwrap();
    let parameter =
        ParameterId::mint("synthetic:test:id#generated:distance").expect("identity grammar");
    let horizontal = |first: &str, second: &str| Definition::HorizontalDistance {
        first: SketchLocus::Entity(entity(first)),
        second: SketchLocus::Entity(entity(second)),
        parameter: parameter.clone(),
    };
    let candidates = vec![horizontal("a", "b"), horizontal("c", "d")];
    let Definition::RepeatedDistance {
        measurements,
        parameter: actual,
    } = repeated_linear_dimension(&candidates, parameter.clone()).unwrap()
    else {
        panic!("expected repeated distance")
    };
    assert_eq!(actual, parameter);
    assert!(matches!(
        measurements.as_slice(),
        [
            Measurement::Horizontal { .. },
            Measurement::Horizontal { .. }
        ]
    ));

    let ambiguous = vec![horizontal("a", "b"), horizontal("a", "c")];
    assert!(repeated_linear_dimension(&ambiguous, parameter).is_none());
}

mod presentation_frames;

pub(super) mod driven;

mod repeated;

fn project_two_point_annotation(
    value_mm: f64,
    operands: [u32; 2],
    positions: [Point2; 2],
    annotation_bytes: Vec<u8>,
) -> Vec<SketchConstraintDefinition> {
    use cadmpeg_f3d_native::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };
    let stream = "f3d:A";
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),

        id: format!("{stream}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_100".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,

        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "356".to_owned(),
        )
        .unwrap(),
        record_index: 11,

        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("{stream}:design-parameter#20"),
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 20,
            source_ordinal: 4,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-4".into(),
                Some(21),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 22,
                }),
            )
            .unwrap(),
            expression: format!("{} mm", value_mm),
            expression_offset: 40,
            source_kind_offset: 60,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: "d4".into(),
            name_offset: 80,
            evaluated_value: value_mm / 10.0,
            evaluated_value_offset: 90,
        },
    )
    .unwrap();
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: format!("{stream}:design-parameter-owner#21"),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 21,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(value_mm / 10.0).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 20,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 22,
        },
    )
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{stream}:design-parameter-companion#22"),
        0,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("408".to_owned())
            .unwrap(),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
    .bound(cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(58, 0, Vec::new()));

    let operand = |index: u32, at: u64| DesignDimensionAnnotationOperand {
        geometry_record_index: std::num::NonZeroU32::new(index),
        geometry_reference_offset: at + 1,
        role: 1,
        role_offset: at + 11,
    };
    let owner_reference_at = 74 + u64_from_index(annotation_bytes.len()) + 1;
    let frame = DesignDimensionAnnotationFrame::try_new(DesignDimensionAnnotationFrameDraft {
        id: format!("{stream}:design-dimension-annotation-frame#14"),
        companion_record_index: None,
        governing_companion_record_index: 22,
        byte_offset: 0,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 14,
        frame_length: 300,
        operands: vec![
            operand(0, 24),
            operand(operands[0], 39),
            operand(operands[1], 54),
        ],
        entity_genesis: None,
        metadata_absent: false,
        annotation_bytes,
        annotation_byte_offset: 74,
        governing_owner_record_index: 21,
        governing_owner_reference_offset: owner_reference_at,
        return_members: operands
            .into_iter()
            .zip([owner_reference_at + 15, owner_reference_at + 26])
            .map(
                |(value, offset)| cadmpeg_f3d_native::records::identity::Located {
                    value: std::num::NonZeroU32::new(value).unwrap(),
                    offset,
                },
            )
            .collect(),
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        paired_byte_offset: 300,
        owner_reference: 100,
        owner_reference_offset: 320,
    })
    .unwrap();
    let point = |record_index: u32, position: Point2| {
        SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            id: format!("{stream}:sketch-point#{record_index}"),
            record_index,
            owner_reference: Some(100),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned())
                .unwrap(),
            byte_offset: 0,
            coordinate_offset: 0,
            companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
                cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
                None,
                0.0,
            ),
            paired_reference: 0,
            coordinates: position,
        })
        .unwrap()
    };
    let points = [point(40, positions[0]), point(41, positions[1])];
    let sketch = neutral_sketch_id(&placement);
    let entities = points
        .iter()
        .map(|point| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#point-{}", point.record_index))
                    .unwrap(),
                sketch.clone(),
                SketchGeometry::point(point.coordinates()).unwrap(),
            )
            .with_native_ref(Some(point.id.clone()))
        })
        .collect::<Vec<_>>();
    let constraints = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: &[],
            annotation_frames: std::slice::from_ref(&frame),
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    constraints
        .into_iter()
        .map(|constraint| constraint.definition)
        .collect()
}

#[test]
fn an_aligned_point_dimension_is_a_euclidean_distance() {
    let frame_bytes = |first: [f64; 3], second: [f64; 3], kind_mask: u64| {
        let mut bytes = Vec::new();
        for value in first.into_iter().chain(second) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&kind_mask.to_le_bytes());
        bytes
    };
    let on_one_row = |kind_mask| {
        project_two_point_annotation(
            2.0,
            [40, 41],
            [Point2::new(2.0, 2.0), Point2::new(0.0, 2.0)],
            frame_bytes([2.0, 2.0, 0.0], [0.0, 2.0, 0.0], kind_mask),
        )
    };
    assert!(matches!(
        on_one_row(0x4000).as_slice(),
        [SketchConstraintDefinition::DistanceLoci { .. }]
    ));
    assert!(matches!(
        on_one_row(0x40_0000).as_slice(),
        [SketchConstraintDefinition::HorizontalDistance { .. }]
    ));

    let on_a_diagonal = |kind_mask| {
        project_two_point_annotation(
            2.0,
            [40, 41],
            [Point2::new(0.0, 0.0), Point2::new(2.0, 2.0)],
            frame_bytes([1.0, 7.0, 0.0], [6.0, 7.0, 0.0], kind_mask),
        )
    };
    assert!(matches!(
        on_a_diagonal(0x4000).as_slice(),
        [SketchConstraintDefinition::HorizontalDistance { .. }]
    ));
    assert!(matches!(
        on_a_diagonal(0x40_0000).as_slice(),
        [SketchConstraintDefinition::HorizontalDistance { .. }]
    ));

    let three_four = |value_mm| {
        project_two_point_annotation(
            value_mm,
            [40, 41],
            [Point2::new(0.0, 0.0), Point2::new(3.0, 4.0)],
            frame_bytes([0.0, 0.0, 0.0], [3.0, 4.0, 0.0], 0x4000),
        )
    };
    assert!(matches!(
        three_four(5.0).as_slice(),
        [SketchConstraintDefinition::DistanceLoci { .. }]
    ));
    assert!(matches!(
        three_four(3.0).as_slice(),
        [SketchConstraintDefinition::HorizontalDistance { .. }]
    ));
    assert!(matches!(
        three_four(7.0).as_slice(),
        [SketchConstraintDefinition::Native { .. }]
    ));
}
