//! Tests for the places of the points and the lines that a relation names.

use super::ownership_tests::relation_lane;
use super::{
    marker_transform_candidates_by_feature, native_cell, project_relation_bindings,
    project_relation_point_geometry, project_relation_solved_line_geometry,
    project_spatial_relation_bindings,
};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::{SketchConstraint, SketchConstraintDefinitionInput};
use crate::design_read::sketches::{Sketch, SketchEntity, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::{
    SpatialSketch, SpatialSketchConstraintDefinitionInput, SpatialSketchEntity,
    SpatialSketchGeometry, SpatialSketchGeometryDefinition,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::stream_readings::SolidEdges;
use crate::test_support::design::{front_sketch, point_entity};
use crate::test_support::sketch_records::{coded_record_head, marker_links, unstated_marker};
use cadmpeg_ir::design::ids::{
    FeatureId, ParameterId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

const EPS_MM: f64 = 1.0e-9;

fn feature(role: Role) -> Node {
    Node {
        id: mint::<FeatureId>("synthetic:test:id#feature"),
        name: None,
        suppressed: false,
        native_ref: "feature".into(),
        role,
        references: Vec::new(),
        repeats: None,
    }
}

fn dimension(value: ParameterValue) -> Parameter {
    Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: None,
        ordinal: 0,
        name: "D1".into(),
        expression: String::new(),
        display: None,
        value: Some(value),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some("scalar".into()),
    }
}

fn point_marker(id: &str, ordinal: u32, coordinates_m: [f64; 2]) -> SketchInputEntity {
    unstated_marker(
        id,
        "feature",
        ordinal,
        u64::from(ordinal),
        SketchInputKind::Point,
        Some(coordinates_m),
    )
}

/// A lane with one relation between the two solver lines 0 and 1.
fn solver_line_lane(
    family: FeatureInputRelationFamily,
    markers: Vec<SketchInputEntity>,
) -> FeatureInputLane {
    let mut lane = relation_lane();
    lane.relation_instances[0].family = family;
    lane.relation_instances[0].operands = [0, 1]
        .map(|index| FeatureInputOperand {
            offset: u64::from(index),
            reference_ref: format!("reference-{index}"),
            kind: FeatureInputOperandKind::E1,
            entity_index: index,
            entity_ref: None,
        })
        .to_vec();
    lane.sketch_entities = markers;
    lane
}

fn lines(entities: &[SketchEntity]) -> Vec<[Point2; 2]> {
    let ends = entities
        .iter()
        .filter_map(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => Some([start.get(), end.get()]),
            _ => None,
        });
    ends.collect()
}

#[track_caller]
fn assert_line(actual: [Point2; 2], expected: [[f64; 2]; 2]) {
    let far = |point: Point2, [u, v]: [f64; 2]| (point.u - u).hypot(point.v - v) > EPS_MM;
    let [first, second] = expected;
    assert!(
        !far(actual[0], first) && !far(actual[1], second),
        "{actual:?} against {expected:?}"
    );
}

/// A sketch of two points that several transforms fit to its markers, and an
/// angle whose second line runs from (4, 0) to (9, 0) mm in the sketch frame.
struct Symmetric {
    sketch: Sketch,
    node: Node,
    entities: Vec<SketchEntity>,
    lane: FeatureInputLane,
}

impl Symmetric {
    fn new() -> Self {
        let sketch = front_sketch(mint::<SketchId>("synthetic:test:id#sketch"));
        let entities = [(0.0, 0.0), (1.0, 1.0)]
            .into_iter()
            .enumerate()
            .map(|(index, (u, v))| {
                let id = format!("synthetic:test:id#anchor-{index}");
                point_entity(id, &sketch.id, Point2::new(u, v))
            })
            .collect::<Vec<_>>();
        let lane = solver_line_lane(
            FeatureInputRelationFamily::Angle,
            vec![
                point_marker("anchor-0", 0, [0.0, 0.0]),
                point_marker("anchor-1", 1, [0.001, -0.001]),
                point_marker("end-0", 2, [0.004, 0.0]),
                point_marker("end-1", 3, [0.009, 0.0]),
            ],
        );
        let node = feature(Role::Sketch(Some(sketch.id.clone())));
        let fixture = Self {
            sketch,
            node,
            entities,
            lane,
        };
        let fits = marker_transform_candidates_by_feature(
            std::slice::from_ref(&fixture.node),
            std::slice::from_ref(&fixture.sketch),
            &fixture.entities,
            std::slice::from_ref(&fixture.lane),
        );
        assert!(fits["feature"].len() > 1);
        fixture
    }
}

fn constraints(
    sketch: &Sketch,
    node: &Node,
    entities: &[SketchEntity],
    parameters: &[Parameter],
    lane: &FeatureInputLane,
) -> Vec<SketchConstraint> {
    let mut constraints = Vec::new();
    project_relation_bindings(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut constraints,
        std::slice::from_ref(sketch),
        std::slice::from_ref(node),
        entities,
        parameters,
        std::slice::from_ref(lane),
    )
    .unwrap();
    constraints
}

#[test]
fn the_sketch_frame_places_the_solver_lines_of_an_angle_that_several_fits_place_apart() {
    let mut fixture = Symmetric::new();
    let angle = dimension(ParameterValue::Angle(
        Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
    ));
    project_relation_solved_line_geometry(
        &mut fixture.entities,
        std::slice::from_ref(&fixture.sketch),
        std::slice::from_ref(&fixture.node),
        std::slice::from_ref(&angle),
        std::slice::from_ref(&fixture.lane),
    );
    let drawn = lines(&fixture.entities);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_line(drawn[1], [[4.0, 0.0], [9.0, 0.0]]);
    let constraints = constraints(
        &fixture.sketch,
        &fixture.node,
        &fixture.entities,
        std::slice::from_ref(&angle),
        &fixture.lane,
    );
    assert!(matches!(
        constraints[0].definition.kind(),
        SketchConstraintDefinitionInput::Angle { .. }
    ));
}

/// `docs/formats/sldprt.md`: the stream of another configuration places no line of the drawn sketch.
#[test]
fn a_stream_of_another_configuration_places_no_solver_line() {
    let angle = dimension(ParameterValue::Angle(
        Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
    ));
    for (configuration, count) in [("1", 2), ("2", 0)] {
        let mut fixture = Symmetric::new();
        fixture.sketch.native_ref = Some("drawn".into());
        let drawn = FeatureInputLane {
            configuration: Some("1".into()),
            ..crate::test_support::records::feature_lane("drawn", Vec::new())
        };
        fixture.lane.configuration = Some(configuration.into());
        project_relation_solved_line_geometry(
            &mut fixture.entities,
            std::slice::from_ref(&fixture.sketch),
            std::slice::from_ref(&fixture.node),
            std::slice::from_ref(&angle),
            &[drawn, fixture.lane],
        );
        assert_eq!(lines(&fixture.entities).len(), count, "{configuration}");
    }
}

/// The projection of one configuration has only the stream of that configuration.
#[test]
fn a_stream_of_another_configuration_places_no_solver_line_where_it_is_the_only_stream() {
    let angle = dimension(ParameterValue::Angle(
        Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
    ));
    for (configuration, count) in [("1", 2), ("2", 0)] {
        let mut fixture = Symmetric::new();
        fixture.sketch.native_ref = Some("drawn".into());
        fixture.sketch.configuration = Some("1".into());
        fixture.lane.configuration = Some(configuration.into());
        project_relation_solved_line_geometry(
            &mut fixture.entities,
            std::slice::from_ref(&fixture.sketch),
            std::slice::from_ref(&fixture.node),
            std::slice::from_ref(&angle),
            std::slice::from_ref(&fixture.lane),
        );
        assert_eq!(lines(&fixture.entities).len(), count, "{configuration}");
    }
}

#[test]
fn a_curve_marker_that_a_relation_names_is_drawn_by_the_sketch_frame_or_charged() {
    for framed in [true, false] {
        let mut fixture = Symmetric::new();
        fixture.lane.relation_instances[0].operands[1].entity_ref = Some("line".into());
        let mut line =
            unstated_marker("line", "feature", 4, 4, SketchInputKind::LineOrCircle, None);
        line.links = marker_links(0, &[(1, "end-0"), (2, "end-1")]);
        fixture.lane.sketch_entities.push(line);
        let sketches = framed.then_some(fixture.sketch.clone());
        let losses = project_relation_point_geometry(
            &mut fixture.entities,
            sketches.as_slice(),
            std::slice::from_ref(&fixture.node),
            std::slice::from_ref(&fixture.lane),
            &SolidEdges::default(),
        )
        .into_notes()
        .filter(|loss| loss.code == SldprtLossCode::SketchRelationLineUnplaced.kind())
        .collect::<Vec<_>>();
        let drawn = lines(&fixture.entities);
        if framed {
            assert_eq!(drawn.len(), 1, "{drawn:?}");
            assert_line(drawn[0], [[4.0, 0.0], [9.0, 0.0]]);
            assert!(losses.is_empty(), "{losses:?}");
        } else {
            assert!(drawn.is_empty(), "{drawn:?}");
            assert_eq!(losses.len(), 1, "{losses:?}");
        }
    }
}

#[test]
fn the_rounding_of_four_line_ends_does_not_contradict_their_distance() {
    let sketch = front_sketch(mint::<SketchId>("synthetic:test:id#sketch"));
    let node = feature(Role::Sketch(Some(sketch.id.clone())));
    // Two lines at 30 degrees, 3.0000000117 mm apart.
    let lane = solver_line_lane(
        FeatureInputRelationFamily::LineLineDistance,
        vec![
            point_marker("start-0", 0, [0.020_382_715_89, 0.005_427_158_92]),
            point_marker("end-0", 1, [0.029_042_969_93, 0.010_427_158_92]),
            point_marker("start-1", 2, [0.059_672_512_41, 0.031_575_235_14]),
            point_marker("end-1", 3, [0.068_332_766_45, 0.036_575_235_14]),
        ],
    );
    let distance = dimension(ParameterValue::Length(Length::new(3.0).unwrap()));
    let mut entities = Vec::new();
    project_relation_solved_line_geometry(
        &mut entities,
        std::slice::from_ref(&sketch),
        std::slice::from_ref(&node),
        std::slice::from_ref(&distance),
        std::slice::from_ref(&lane),
    );
    assert_eq!(lines(&entities).len(), 2);
    let constraints = constraints(&sketch, &node, &entities, &[distance], &lane);
    assert!(matches!(
        constraints[0].definition.kind(),
        SketchConstraintDefinitionInput::Distance { .. }
    ));
}

#[test]
fn a_relation_without_a_parameter_keeps_its_native_constraint() {
    let fixture = Symmetric::new();
    let constraints = constraints(
        &fixture.sketch,
        &fixture.node,
        &fixture.entities,
        &[],
        &fixture.lane,
    );
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint: {constraints:?}");
    };
    assert!(matches!(
        constraint.definition.kind(),
        SketchConstraintDefinitionInput::Native {
            parameter: None,
            ..
        }
    ));
}

#[test]
fn the_stream_of_a_sketch_fits_its_markers_whatever_the_order_of_the_streams() {
    let mut sketch = front_sketch(mint::<SketchId>("synthetic:test:id#sketch"));
    sketch.native_ref = Some("source".into());
    let node = feature(Role::Sketch(Some(sketch.id.clone())));
    let entities = [(0.0, 0.0), (0.0, 1.0), (2.0, 0.0)]
        .into_iter()
        .enumerate()
        .map(|(index, (u, v))| {
            let id = format!("synthetic:test:id#point-{index}");
            point_entity(id, &sketch.id, Point2::new(u, v))
                .with_native_ref(Some(format!("source-{index}")))
        })
        .collect::<Vec<_>>();
    let mut source = relation_lane();
    source.id = "source".into();
    source.sketch_entities = vec![
        point_marker("source-0", 0, [0.0, 0.0]),
        point_marker("source-1", 1, [0.001, 0.0]),
        point_marker("source-2", 2, [0.0, 0.002]),
    ];
    let mut other = relation_lane();
    other.id = "other".into();
    other.sketch_entities = vec![
        point_marker("other-0", 0, [0.0, 0.0]),
        point_marker("other-1", 1, [0.001, 0.0]),
    ];
    let fits = |lanes: &[FeatureInputLane]| {
        let fits = marker_transform_candidates_by_feature(
            std::slice::from_ref(&node),
            std::slice::from_ref(&sketch),
            &entities,
            lanes,
        );
        fits["feature"].clone()
    };
    let [fit] = fits(std::slice::from_ref(&source))[..] else {
        panic!("one fit of the stream of the sketch");
    };
    assert_eq!(
        fit.apply(native_cell([0.003, 0.009])),
        Some((900_000_000, 300_000_000))
    );
    assert_ne!(fits(std::slice::from_ref(&other)), [fit]);
    assert_eq!(fits(&[source.clone(), other.clone()]), [fit]);
    assert_eq!(fits(&[other, source]), [fit]);
}

fn spatial_record(payload: &mut Vec<u8>, code: u32, point_m: [f64; 3]) -> u64 {
    let at = u64::try_from(payload.len()).unwrap();
    coded_record_head(payload, code, 4);
    payload.extend_from_slice(&[0x0e, 0x00]);
    for value in point_m {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.resize(payload.len() + 32, 0);
    at
}

#[test]
fn a_spatial_distance_that_cannot_draw_its_line_draws_no_point() {
    let sketch = SpatialSketch {
        id: mint::<SpatialSketchId>("synthetic:test:id#spatial-sketch"),
        name: None,
        configuration: None,
        native_ref: None,
    };
    let node = feature(Role::SpatialSketch(Some(sketch.id.clone())));
    let mut payload = Vec::new();
    let markers = [
        ("point", 2, [0.0, 0.0, 0.003]),
        ("start", 0, [0.0, 0.0, 0.0]),
        ("end", 0, [0.01, 0.0, 0.0]),
    ]
    .into_iter()
    .zip(0..)
    .map(|((id, code, point), ordinal)| {
        let offset = spatial_record(&mut payload, code, point);
        unstated_marker(id, "feature", ordinal, offset, SketchInputKind::Point, None)
            .with_test_identity(Some(ordinal + 1), None)
    })
    .collect();
    let mut lane = solver_line_lane(FeatureInputRelationFamily::PointLineDistance, markers);
    lane.native_payload = payload.into();
    lane.relation_instances[0].id = "synthetic:test:id#relation".into();
    let distance = dimension(ParameterValue::Length(Length::new(3.0).unwrap()));
    let owned = SpatialSketchEntity::new(
        mint::<SpatialSketchEntityId>("synthetic:test:id#owned-line"),
        sketch.id.clone(),
        SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Line {
            start: Point3::new(10.0, 0.0, 0.0),
            end: Point3::new(20.0, 0.0, 0.0),
        })
        .unwrap(),
    )
    .with_native_ref(Some("end".into()));
    for (mut entities, added) in [(Vec::new(), 4), (vec![owned], 0)] {
        let before = entities.len();
        let mut constraints = Vec::new();
        project_spatial_relation_bindings(
            &mut constraints,
            &mut entities,
            std::slice::from_ref(&sketch),
            std::slice::from_ref(&node),
            std::slice::from_ref(&distance),
            std::slice::from_ref(&lane),
        );
        assert_eq!(entities.len(), before + added);
        let [constraint] = constraints.as_slice() else {
            panic!("one constraint: {constraints:?}");
        };
        let typed = matches!(
            constraint.definition.kind(),
            SpatialSketchConstraintDefinitionInput::PointLineDistance { .. }
        );
        assert_eq!(typed, added > 0);
    }
}
