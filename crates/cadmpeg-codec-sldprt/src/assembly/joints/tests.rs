//! Tests for the `joints` module.

use cadmpeg_ir::design::construction::{ConstructionInput, InputReference, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{
    OrderedSelection, PickContext, PickTarget, Picked, Picks, StepRef,
};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::scalar::FiniteReal;

use super::{project, Joints, Tree};
use crate::assembly::mates::{MateAlignment, MateComponent, MateRecord};
use crate::carchive::reader::V;

const TREE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Shaft.SLDPRT"/>
  <swFile id="12" swDocType="PART" swPath="C:\work\Bush.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Shaft" swConfigurationName="Default" swFileRef="9"/>
  <swModel id="13" swName="Bush" swConfigurationName="Default" swFileRef="12"/>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">
   <swReference id="4" swName="Shaft" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.01 0 0 1"/>
   <swReference id="7" swName="Bush" swReferenceNumber="1" swModelRef="13" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="0 1 0 0 -1 0 0 0 0 0 1 0 0 0.02 0 1"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#;

const SHAFT: &str = "sldprt:assembly:occurrence#4";
const BUSH: &str = "sldprt:assembly:occurrence#7";
const EPS: f64 = 1e-9;

fn tree() -> Tree {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let projection = crate::assembly::project(&ctx, TREE).expect("project the component tree");
    let root = projection
        .definitions()
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root definition")
        .id
        .clone();
    Tree::new(
        &ctx,
        &root,
        projection.definitions(),
        projection.occurrences(),
    )
    .expect("walk the occurrence paths")
}

fn record(class: &str, name: &str, alignment: Option<MateAlignment>) -> MateRecord {
    MateRecord {
        id: format!("sldprt:assembly:mate#0-{name}"),
        configuration: 0,
        ordinal: 0,
        source_id: 30,
        name: name.to_owned(),
        class: Some(class.to_owned()),
        suppressed: Some(false),
        alignment,
        operand_count: Some(2),
        components: vec![
            MateComponent {
                instance: "Shaft-1@Top".to_owned(),
                occurrence: OccurrenceId::mint(SHAFT).ok(),
            },
            MateComponent {
                instance: "Bush-1@Top".to_owned(),
                occurrence: OccurrenceId::mint(BUSH).ok(),
            },
        ],
        distance: None,
        angle: None,
        dimension_flip: None,
        lock_rotation: None,
        sides: Vec::new(),
    }
}

fn values(geometry: &[f64]) -> V {
    V::List(geometry.iter().copied().map(V::F).collect())
}

fn operand(instance: &str, kind: &str, geometry: &[f64]) -> V {
    identified(instance, "moFromSktEntSurfIdRep_c,34,1, \n", kind, geometry)
}

fn identified(instance: &str, identity: &str, kind: &str, geometry: &[f64]) -> V {
    V::map([
        ("instance", V::from(instance)),
        ("identity", V::from(identity)),
        ("placement", V::None),
        ("kind", V::from(kind)),
        ("geometry", values(geometry)),
    ])
}

fn assembly_plane(geometry: &[f64]) -> V {
    V::map([
        ("reference", V::from("moPlaneRef_w")),
        ("owner", V::from("assembly")),
        ("kind", V::from("plane")),
        ("geometry", values(geometry)),
    ])
}

fn mate(class: &str, name: &str, operands: Vec<V>) -> V {
    V::map([
        ("class", V::from(class)),
        ("name", V::from(name)),
        ("operands", V::List(operands)),
    ])
}

fn shaft_plane() -> V {
    operand("Shaft-1@Top", "plane", &[0.015, 0.0, 0.0, 1.0, 0.0, 0.0])
}

fn bush_plane() -> V {
    operand("Bush-1@Top", "plane", &[0.015, 0.0, 0.0, -1.0, 0.0, 0.0])
}

fn joints(record: &MateRecord, walked: Option<&[V]>) -> Joints {
    project(&[record], walked, &tree())
}

fn only(joints: &Joints) -> (&Feature, &Joint) {
    let [feature] = joints.features.as_slice() else {
        panic!("one joint feature");
    };
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("a joint operation");
    };
    (feature, joint)
}

fn inputs(connector: &JointConnector) -> &[ConstructionInput] {
    match connector {
        JointConnector::Plane(construction) => &construction.inputs,
        JointConnector::Axis(construction) => &construction.inputs,
        JointConnector::Direction(construction) => &construction.inputs,
        JointConnector::Point(construction) => &construction.inputs,
        JointConnector::Frame(construction) => &construction.inputs,
        JointConnector::Entity(_) => &[],
    }
}

fn selection(connector: &JointConnector) -> &OrderedSelection {
    if let JointConnector::Entity(selection) = connector {
        return selection;
    }
    let [input] = inputs(connector) else {
        panic!("one input");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a pick reference");
    };
    selection
}

fn pick(connector: &JointConnector) -> &Picked {
    let Picks::Named(members) = &selection(connector).picks else {
        panic!("named picks");
    };
    members.as_slice().first().expect("one pick")
}

fn relation(connector: &JointConnector) -> &Relation {
    &inputs(connector)[0].role.as_ref().expect("a role").relation
}

fn occurrence_path(pick: &Picked) -> Vec<String> {
    match &pick.context {
        Some(PickContext::Occurrence(path)) => path
            .0
            .iter()
            .map(|step| match &step.occurrence {
                StepRef::Occurrence(id) => id.to_string(),
                StepRef::Native(_) => "native".to_owned(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn rigid() -> JointKind {
    JointKind::Motion {
        motion: JointMotion::Rigid,
        axes: None,
        offset: JointOffset::new(),
        limits: Vec::new(),
        drives: Vec::new(),
    }
}

#[test]
fn a_coincident_mate_of_two_component_planes_relates_their_planes_in_component_coordinates() {
    let record = record(
        "moMateCoincident",
        "Coincident1",
        Some(MateAlignment::AntiAligned),
    );
    let walked = vec![mate(
        "moMateCoincident",
        "Coincident1",
        vec![shaft_plane(), bush_plane()],
    )];
    let joints = joints(&record, Some(&walked));
    assert!(joints.unresolved.is_empty());
    let (feature, joint) = only(&joints);
    assert_eq!(feature.name.as_deref(), Some("Coincident1"));
    assert_eq!(feature.suppressed, Some(Dimension::Literal(false)));
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("sldprt:assembly:mate#0-Coincident1")
    );
    assert_eq!(joint.kind, JointKind::Coincident { offset: None });
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    let [JointConnector::Plane(shaft), JointConnector::Plane(bush)] = &joint.connectors else {
        panic!("two plane connectors");
    };
    let shaft = shaft.resolved.as_ref().expect("a resolved plane");
    let origin = shaft.origin.get();
    assert!((origin.x - 5.0).abs() < EPS && origin.y.abs() < EPS && origin.z.abs() < EPS);
    assert!((shaft.normal.as_raw().x - 1.0).abs() < EPS);
    let bush = bush.resolved.as_ref().expect("a resolved plane");
    let origin = bush.origin.get();
    assert!((origin.x + 20.0).abs() < EPS && (origin.y + 15.0).abs() < EPS);
    assert!((bush.normal.as_raw().y - 1.0).abs() < EPS);
    let shaft_pick = pick(&joint.connectors[0]);
    assert_eq!(shaft_pick.target, PickTarget::Native { within: None });
    assert!(shaft_pick.native.is_some());
    assert_eq!(occurrence_path(shaft_pick), [SHAFT]);
    assert_eq!(occurrence_path(pick(&joint.connectors[1])), [BUSH]);
}

#[test]
fn the_alignment_word_states_aligned_opposed_or_no_sense() {
    for (stored, expected) in [
        (Some(MateAlignment::Aligned), Some(Alignment::Aligned)),
        (Some(MateAlignment::AntiAligned), Some(Alignment::Opposed)),
        (Some(MateAlignment::None), None),
        (None, None),
    ] {
        let record = record("moMateParallel", "Parallel1", stored);
        let walked = vec![mate(
            "moMateParallel",
            "Parallel1",
            vec![shaft_plane(), bush_plane()],
        )];
        let joints = joints(&record, Some(&walked));
        let (_, joint) = only(&joints);
        assert_eq!(joint.kind, JointKind::Parallel);
        assert_eq!(joint.alignment, expected);
        if stored == Some(MateAlignment::None) {
            assert_eq!(joints.values_unread, ["Parallel1 (alignment word 0)"]);
        } else {
            assert!(joints.values_unread.is_empty());
        }
    }
}

#[test]
fn a_perpendicular_mate_stores_alignment_word_0_with_no_loss() {
    let record = record(
        "moMatePerpendicular",
        "Perpendicular1",
        Some(MateAlignment::None),
    );
    let walked = vec![mate(
        "moMatePerpendicular",
        "Perpendicular1",
        vec![shaft_plane(), bush_plane()],
    )];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::Perpendicular);
    assert_eq!(joint.alignment, None);
    assert!(joints.values_unread.is_empty());
}

#[test]
fn a_concentric_mate_relates_the_axes_of_its_cylinders_and_keeps_its_rotation_lock() {
    let mut record = record(
        "moMateConcentric",
        "Concentric1",
        Some(MateAlignment::Aligned),
    );
    record.lock_rotation = Some(true);
    let walked = vec![mate(
        "moMateConcentric",
        "Concentric1",
        vec![
            operand(
                "Shaft-1@Top",
                "cylinder",
                &[0.015, 0.0, 0.0, 0.0, 0.0, 1.0, 0.002],
            ),
            operand(
                "Bush-1@Top",
                "cylinder",
                &[0.015, 0.0, 0.004, 0.0, 0.0, -1.0, 0.002],
            ),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::ConcentricLocked);
    let [JointConnector::Axis(shaft), JointConnector::Axis(bush)] = &joint.connectors else {
        panic!("two axis connectors");
    };
    assert_eq!(relation(&joint.connectors[0]), &Relation::AxisOf);
    let shaft = shaft.resolved.as_ref().expect("a resolved axis");
    assert!((shaft.origin.get().x - 5.0).abs() < EPS);
    assert!((shaft.direction.as_raw().z - 1.0).abs() < EPS);
    let bush = bush.resolved.as_ref().expect("a resolved axis");
    assert!((bush.origin.get().z - 4.0).abs() < EPS);
    assert!((bush.direction.as_raw().z + 1.0).abs() < EPS);
}

#[test]
fn a_distance_mate_states_its_value_in_millimetres() {
    let mut record = record(
        "moMateDistanceDim_c",
        "Distance1",
        Some(MateAlignment::Aligned),
    );
    record.distance = FiniteReal::new(12.5);
    let walked = vec![mate(
        "moMateDistanceDim_c",
        "Distance1",
        vec![shaft_plane(), bush_plane()],
    )];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    let JointKind::Distance {
        distance: Some(Dimension::Literal(distance)),
        limits: None,
    } = &joint.kind
    else {
        panic!("a distance joint with a literal distance");
    };
    assert!((distance.get() - 12.5).abs() < EPS);
}

#[test]
fn an_angle_mate_states_its_value_in_radians_and_keeps_its_flip() {
    let mut record = record(
        "moMatePlanarAngleDim_c",
        "Angle1",
        Some(MateAlignment::Aligned),
    );
    record.angle = FiniteReal::new(std::f64::consts::FRAC_PI_4);
    record.dimension_flip = Some(false);
    let walked = vec![mate(
        "moMatePlanarAngleDim_c",
        "Angle1",
        vec![shaft_plane(), bush_plane()],
    )];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    let JointKind::Angle {
        angle: Some(Dimension::Literal(angle)),
        limits: None,
    } = &joint.kind
    else {
        panic!("an angle joint with a literal angle");
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_4).abs() < EPS);
    assert!(joint
        .native_options
        .keys()
        .any(|name| name.to_string() == "sldprt:dimension_flip"));
}

#[test]
fn tangent_and_in_place_mates_relate_the_picked_entities() {
    for (class, kind) in [
        ("moMateTangent", JointKind::Tangent { contact: None }),
        ("moMateInPlace", rigid()),
    ] {
        let record = record(class, "Mate1", None);
        let walked = vec![mate(class, "Mate1", vec![shaft_plane(), bush_plane()])];
        let joints = joints(&record, Some(&walked));
        let (_, joint) = only(&joints);
        assert_eq!(joint.kind, kind);
        assert!(joint
            .connectors
            .iter()
            .all(|connector| matches!(connector, JointConnector::Entity(_))));
        assert_eq!(occurrence_path(pick(&joint.connectors[0])), [SHAFT]);
    }
}

#[test]
fn a_third_entity_does_not_change_what_a_tangent_mate_relates() {
    let record = record("moMateTangent", "Mate1", None);
    let round = [0.015, 0.0, 0.004, 0.0, 0.0, 1.0, 0.002];
    let entities = vec![
        shaft_plane(),
        bush_plane(),
        operand("Bush-1@Top", "cylinder", &round),
    ];
    let walked = [mate("moMateTangent", "Mate1", entities)];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    assert!(joint
        .connectors
        .iter()
        .all(|connector| matches!(connector, JointConnector::Entity(_))));
}

#[test]
fn a_tangent_mate_relates_the_plane_that_a_curved_face_touches() {
    let joints = tangent("cylinder", &[0.015, 0.0, 0.004, 0.0, 0.0, 1.0, 0.002]);
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::Tangent { contact: None });
    let [JointConnector::Plane(plane), JointConnector::Entity(_)] = &joint.connectors else {
        panic!("a plane and an entity: {:#?}", joint.connectors);
    };
    let plane = plane.resolved.as_ref().expect("a resolved plane");
    assert!((plane.normal.as_raw().x - 1.0).abs() < EPS);
}

fn tangent(kind: &str, geometry: &[f64]) -> Joints {
    let record = record("moMateTangent", "Tangent1", None);
    let entity = operand("Bush-1@Top", kind, geometry);
    let walked = [mate(
        "moMateTangent",
        "Tangent1",
        vec![shaft_plane(), entity],
    )];
    joints(&record, Some(&walked))
}

#[test]
fn a_picked_face_states_its_surface() {
    let witness = |joints: &Joints| {
        let (_, joint) = only(joints);
        let witness = pick(&joint.connectors[1]).witness.clone();
        witness.expect("a witness").surface
    };
    let round = tangent("cylinder", &[0.015, 0.0, 0.004, 0.0, 0.0, 1.0, 0.002]);
    let Some(InlineSurface::Cylinder(cylinder)) = witness(&round) else {
        panic!("a cylinder");
    };
    assert!((cylinder.radius().get() - 2.0).abs() < EPS);
    let ball = tangent("sphere", &[0.015, 0.0, 0.004, 0.003]);
    let Some(InlineSurface::Sphere(sphere)) = witness(&ball) else {
        panic!("a sphere");
    };
    assert!((sphere.radius().get() - 3.0).abs() < EPS);
}

#[test]
fn the_cones_of_a_countersink_state_one_apex() {
    let apex = |origin: f64, radius: f64| {
        let cone = [
            0.58,
            origin,
            0.05,
            0.0,
            -1.0,
            0.0,
            radius,
            std::f64::consts::FRAC_PI_4,
        ];
        let joints = tangent("cone", &cone);
        let (_, joint) = only(&joints);
        let witness = pick(&joint.connectors[1]).witness.clone();
        let Some(InlineSurface::Cone(cone)) = witness.expect("a witness").surface else {
            panic!("a cone");
        };
        let along = -cone.radius().get() / cone.half_angle().get().tan();
        cone.origin()
            .get()
            .translated(*cone.frame().axis().as_raw(), along)
    };
    // At 45 degrees, a cone that starts 3 mm further is 3 mm wider.
    assert!(apex(0.001, 0.002).distance(apex(0.004, 0.005)) < 1e-6);
}

#[test]
fn a_picked_edge_states_its_curve() {
    let line = tangent("line", &[0.015, 0.0, 0.004, 0.0, 0.0, 1.0]);
    let circle = tangent("circle", &[0.015, 0.0, 0.004, 0.0, 0.0, 1.0, 0.002]);
    let [line, circle] = [&line, &circle].map(|joints| {
        let (_, joint) = only(joints);
        let [JointConnector::Plane(_), edge @ JointConnector::Entity(_)] = &joint.connectors else {
            panic!("a plane and an entity: {:#?}", joint.connectors);
        };
        pick(edge).witness.clone().expect("a witness").curves
    });
    assert!(matches!(line.as_slice(), [InlineCurve::Line(_)]));
    let [InlineCurve::Circle(circle)] = circle.as_slice() else {
        panic!("a circle: {circle:#?}");
    };
    assert!((circle.radius().get() - 2.0).abs() < EPS);
}

#[test]
fn limit_mates_state_no_value_and_charge_their_bounds() {
    for (class, kind, bounds) in [
        (
            "moMateLimitDistanceDim_c",
            JointKind::Distance {
                distance: None,
                limits: None,
            },
            "distance limits",
        ),
        (
            "moMateLimitPlanarAngleDim_c",
            JointKind::Angle {
                angle: None,
                limits: None,
            },
            "angle limits",
        ),
    ] {
        let record = record(class, "Limit1", None);
        let walked = vec![mate(class, "Limit1", vec![shaft_plane(), bush_plane()])];
        let joints = joints(&record, Some(&walked));
        assert_eq!(only(&joints).1.kind, kind);
        assert_eq!(joints.limits_unread, [format!("Limit1 ({bounds})")]);
        assert!(joints.unresolved.is_empty());
    }
}

#[test]
fn lock_slot_and_path_mates_are_native_kinds_on_constructions() {
    for class in ["moMateLock", "moMateSlot", "moMatePath"] {
        let record = record(class, "Mate1", None);
        let walked = vec![mate(class, "Mate1", vec![shaft_plane(), bush_plane()])];
        let joints = joints(&record, Some(&walked));
        let (_, joint) = only(&joints);
        let JointKind::Native(text) = &joint.kind else {
            panic!("a native kind for {class}");
        };
        assert_eq!(text.as_str(), format!("sldprt:{class}"));
        assert!(joint
            .connectors
            .iter()
            .all(|connector| matches!(connector, JointConnector::Plane(_))));
    }
}

#[test]
fn a_coordinate_mate_of_two_points_is_a_coincidence_of_points() {
    let record = record("moMateCoordinate", "Coordinate1", None);
    let walked = vec![mate(
        "moMateCoordinate",
        "Coordinate1",
        vec![
            operand("Shaft-1@Top", "point", &[0.01, 0.0, 0.0]),
            operand("Bush-1@Top", "point", &[0.01, 0.0, 0.0]),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::Coincident { offset: None });
    let [JointConnector::Point(shaft), JointConnector::Point(_)] = &joint.connectors else {
        panic!("two point connectors");
    };
    let origin = shaft.resolved.as_ref().expect("a resolved point").get();
    assert!(origin.x.abs() < EPS && origin.y.abs() < EPS);
}

#[test]
fn a_mate_on_a_plane_of_the_assembly_picks_that_plane_in_the_assembly() {
    let mut record = record(
        "moMateCoincident",
        "Coincident1",
        Some(MateAlignment::Aligned),
    );
    record.components.truncate(1);
    let walked = vec![mate(
        "moMateCoincident",
        "Coincident1",
        vec![
            shaft_plane(),
            assembly_plane(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    assert!(joints.unresolved.is_empty());
    let (_, joint) = only(&joints);
    let JointConnector::Plane(plane) = &joint.connectors[1] else {
        panic!("a plane connector");
    };
    let datum = pick(&joint.connectors[1]);
    assert_eq!(datum.target, PickTarget::Native { within: None });
    assert!(datum.context.is_none());
    assert!(datum.native.is_none());
    assert!(datum.witness.is_some());
    let value = plane.resolved.as_ref().expect("a resolved plane");
    assert!(value.origin.get().x.abs() < EPS);
    assert!((value.normal.as_raw().x - 1.0).abs() < EPS);
}

#[test]
fn a_symmetric_mate_takes_the_plane_of_the_assembly_as_its_symmetry_plane() {
    let record = record("moMateSymmetric", "Symmetric1", None);
    let walked = vec![mate(
        "moMateSymmetric",
        "Symmetric1",
        vec![
            shaft_plane(),
            bush_plane(),
            assembly_plane(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    assert!(joints.assumed.is_empty());
    let (_, joint) = only(&joints);
    let JointKind::Symmetric { plane } = &joint.kind else {
        panic!("a symmetric joint");
    };
    let value = plane.resolved.as_ref().expect("a resolved plane");
    assert!((value.normal.as_raw().y - 1.0).abs() < EPS);
    assert_eq!(occurrence_path(pick(&joint.connectors[0])), [SHAFT]);
    assert_eq!(occurrence_path(pick(&joint.connectors[1])), [BUSH]);
}

#[test]
fn a_width_mate_holds_the_last_two_entities_between_the_first_two() {
    let record = record("moMateWidth", "Width1", None);
    let walked = vec![mate(
        "moMateWidth",
        "Width1",
        vec![
            identified(
                "Bush-1@Top",
                "face 1",
                "plane",
                &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            ),
            identified(
                "Bush-1@Top",
                "face 2",
                "plane",
                &[0.01, 0.0, 0.0, -1.0, 0.0, 0.0],
            ),
            identified(
                "Shaft-1@Top",
                "face 3",
                "plane",
                &[0.002, 0.0, 0.0, 1.0, 0.0, 0.0],
            ),
            identified(
                "Shaft-1@Top",
                "face 4",
                "plane",
                &[0.008, 0.0, 0.0, -1.0, 0.0, 0.0],
            ),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    assert_eq!(joints.assumed.len(), 1);
    let (_, joint) = only(&joints);
    let JointKind::Width { pair, mode: None } = &joint.kind else {
        panic!("a centred width joint");
    };
    assert!(pair
        .iter()
        .all(|element| matches!(element, JointConnector::Plane(_))));
    assert_eq!(occurrence_path(pick(&pair[0])), [BUSH]);
    let Picks::Named(tab) = &selection(&joint.connectors[1]).picks else {
        panic!("named picks");
    };
    assert_eq!(tab.as_slice().len(), 2);
    assert_eq!(occurrence_path(pick(&joint.connectors[1])), [SHAFT]);
}

#[test]
fn an_operand_whose_component_does_not_resolve_keeps_its_stored_names() {
    let record = record("moMateCoincident", "Coincident1", None);
    let walked = vec![mate(
        "moMateCoincident",
        "Coincident1",
        vec![
            shaft_plane(),
            operand("Pin-3@Top", "plane", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    let [unresolved] = joints.unresolved.as_slice() else {
        panic!("one unresolved joint");
    };
    assert!(unresolved.starts_with("Coincident1"));
    let (feature, joint) = only(&joints);
    assert_eq!(feature.name.as_deref(), Some("Coincident1"));
    let lost = pick(&joint.connectors[1]);
    assert_eq!(lost.target, PickTarget::Native { within: None });
    assert!(lost.context.is_none());
    assert!(lost.native.is_some());
    assert!(lost.witness.is_none());
}

#[test]
fn a_mate_that_is_not_walked_picks_its_named_components() {
    let record = record("moMateCoincident", "Coincident1", None);
    let joints = joints(&record, None);
    assert_eq!(joints.unresolved.len(), 1);
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::Coincident { offset: None });
    let shaft = pick(&joint.connectors[0]);
    assert_eq!(shaft.target, PickTarget::Native { within: None });
    assert_eq!(occurrence_path(shaft), [SHAFT]);
    let mut one = record.clone();
    one.components.truncate(1);
    let joints = project(&[&one], None, &tree());
    let (_, joint) = only(&joints);
    assert!(matches!(
        selection(&joint.connectors[1]).picks,
        Picks::Unread
    ));
}

#[test]
fn a_concentric_mate_with_a_third_entity_relates_its_two_axial_entities() {
    let record = record("moMateConcentric", "Concentric1", None);
    let walked = vec![mate(
        "moMateConcentric",
        "Concentric1",
        vec![
            operand(
                "Shaft-1@Top",
                "cylinder",
                &[0.015, 0.0, 0.0, 0.0, 0.0, 1.0, 0.002],
            ),
            V::map([
                ("reference", V::from("moConeRef_w")),
                ("kind", V::from("other")),
            ]),
            operand(
                "Bush-1@Top",
                "cylinder",
                &[0.015, 0.0, 0.004, 0.0, 0.0, -1.0, 0.002],
            ),
        ],
    )];
    let joints = joints(&record, Some(&walked));
    assert!(joints.unresolved.is_empty());
    let (_, joint) = only(&joints);
    assert_eq!(joint.kind, JointKind::Concentric);
    assert_eq!(occurrence_path(pick(&joint.connectors[0])), [SHAFT]);
    assert_eq!(occurrence_path(pick(&joint.connectors[1])), [BUSH]);
}

#[test]
fn duplicate_mate_names_report_order_assumption() {
    let first = record("moMateCoincident", "Mate1", None);
    let mut distinct = record("moMateConcentric", "Mate1", None);
    distinct.ordinal = 1;
    let walked_distinct = vec![
        mate("moMateCoincident", "Mate1", Vec::new()),
        mate("moMateConcentric", "Mate1", Vec::new()),
    ];
    let resolved = project(&[&first, &distinct], Some(&walked_distinct), &tree());
    assert!(
        resolved.assumed.is_empty(),
        "name and class together uniquely identify each mate"
    );

    let mut same_class = record("moMateCoincident", "Mate1", None);
    same_class.ordinal = 1;
    let walked_same = vec![
        mate("moMateCoincident", "Mate1", Vec::new()),
        mate("moMateCoincident", "Mate1", Vec::new()),
    ];
    let ambiguous = project(&[&first, &same_class], Some(&walked_same), &tree());
    assert_eq!(
        ambiguous.assumed,
        vec!["Mate1".to_owned()],
        "pairing duplicate name and class by list order must record one assumption"
    );
}

mod face_sides;
