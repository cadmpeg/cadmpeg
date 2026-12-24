// SPDX-License-Identifier: Apache-2.0
//! The `Extrude` of a source that stores a shape for each object, keeps its
//! objects in a group, and states a sketch's frame and an extrusion's
//! direction by value (the `FreeCAD` Part workbench).

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Node;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, Identity, PointId, ProceduralSurfaceId, RegionId, ShellId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Body, BodyKind, Point, Region, Shell, Vertex};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector2, UnitVector3};
use cadmpeg_ir::SourceObjectAssociation;
use cadmpeg_test_support::model::id;
use cadmpeg_test_support::solids::closed_edge;

use super::super::sketch::{feature_id, point2};
use super::super::{fail_records, loss, neutral, parameter, parameter_id, write};
use super::holes::{extrude_of, plate};
use super::{kinds, SIDE};

const SKETCH_OBJECT: &str = "test:native:object#profile";

/// `ir` with the hole circle of its sketch also stored as a wire body, whose
/// curve is read from the source object `object`.
fn with_stored_wire(mut ir: CadIr, object: &str) -> CadIr {
    ir.design.sketches[0].native_ref =
        Some(Identity::new(SKETCH_OBJECT).expect("identity grammar"));
    let body = id(BodyId::mint, "body", "wire");
    let region = id(RegionId::mint, "region", "wire");
    let shell = id(ShellId::mint, "shell", "wire");
    let geometry = &mut ir.geometry;
    let start = Point3::new(SIDE / 2.0 + 2.0, SIDE / 2.0, 0.0);
    geometry.points.push(Point::new(
        id(PointId::mint, "point", "wire"),
        FinitePoint3::new(start).expect("a finite point"),
        None,
    ));
    geometry.vertices.push(Vertex {
        id: id(VertexId::mint, "vertex", "wire"),
        point: id(PointId::mint, "point", "wire"),
        tolerance: None,
    });
    geometry.curves.push(Curve {
        parameter_range: None,
        id: id(CurveId::mint, "curve", "wire"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(SIDE / 2.0, SIDE / 2.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("a circle"),
        )),
        source_object: Some(SourceObjectAssociation {
            format: cadmpeg_ir::codec_id!("fcstd"),
            geometry_role: None,
            object_id: cadmpeg_core::text::NonBlankString::new(object).expect("an object id"),
            instance_path: Vec::new(),
        }),
    });
    geometry.edges.push(closed_edge("wire", "wire", "wire"));
    geometry.shells.push(Shell::with_wire_edge(
        shell.clone(),
        region.clone(),
        id(EdgeId::mint, "edge", "wire"),
    ));
    geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.design.scopes[0].unproduced.insert(body);
    ir
}

/// `ir` with each face on an extrusion surface with no solved form.
fn with_no_writable_face(mut ir: CadIr) -> CadIr {
    let construction = id(ProceduralSurfaceId::mint, "extrusion", "swept");
    let geometry = &mut ir.geometry;
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            geometry.curves[0].id.clone(),
            None,
            FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("a finite direction"),
            None,
            None,
        )),
        None,
    ));
    for surface in &mut geometry.surfaces {
        surface.geometry = SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        };
    }
    ir
}

/// The kinds of the decoded bodies, in arena order.
fn body_kinds(decoded: &CadIr) -> Vec<BodyKind> {
    decoded
        .geometry
        .bodies
        .iter()
        .map(|body| body.kind)
        .collect()
}

/// `ir` with the members of its timeline in a group.
fn in_a_group(mut ir: CadIr) -> CadIr {
    let container = &mut ir.design.containers[0];
    let Container::Ordered { id, members, .. } = container else {
        panic!("a timeline");
    };
    *container = Container::Unordered {
        name: None,
        id: id.clone(),
        kind: UnorderedKind::Group,
        members: members.iter().cloned().collect(),
    };
    ir.design.scopes[0].current[0].at = Position::After(Member::Feature(feature_id("extrude")));
    ir
}

#[test]
fn the_stored_shape_of_a_written_sketch_is_no_other_body() {
    let (report, decoded) = write(&with_stored_wire(plate(), SKETCH_OBJECT));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded.geometry.bodies.len(), 1);
    let omitted = loss(&report, "f3d/writer.body-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].contains("Sketch item"), "{omitted:?}");
}

#[test]
fn the_stored_shape_of_a_sketch_beside_an_unwritable_body_is_written() {
    let ir = with_no_writable_face(with_stored_wire(plate(), SKETCH_OBJECT));
    let (report, decoded) = write(&ir);
    assert_eq!(
        body_kinds(&decoded),
        [BodyKind::Wire],
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded.design.sketches.len(), 1, "{:#?}", report.losses);
    assert!(loss(&report, "export/output.empty").is_empty());
    let omitted = loss(&report, "f3d/writer.body-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(!omitted[0].contains("Sketch item"), "{omitted:?}");
}

#[test]
fn the_stored_shape_of_a_dropped_sketch_is_written() {
    let ir = with_stored_wire(plate(), SKETCH_OBJECT);
    let profile = feature_id("profile");
    let _failing = fail_records([profile.as_str()]);
    let (report, decoded) = write(&ir);
    assert!(decoded.design.sketches.is_empty(), "{:#?}", report.losses);
    assert_eq!(body_kinds(&decoded), [BodyKind::Solid, BodyKind::Wire]);
    assert!(loss(&report, "f3d/writer.body-omitted").is_empty());
}

#[test]
fn the_stored_shape_of_a_sketch_of_a_dropped_design_is_written() {
    let ir = with_stored_wire(plate(), SKETCH_OBJECT);
    super::super::super::FAIL_NEXT_PLAN.with(|fail| fail.set(u32::MAX));
    let (report, decoded) = write(&ir);
    super::super::super::FAIL_NEXT_PLAN.with(|fail| fail.set(0));
    assert!(decoded.design.sketches.is_empty(), "{:#?}", report.losses);
    assert_eq!(body_kinds(&decoded), [BodyKind::Solid, BodyKind::Wire]);
    assert!(loss(&report, "f3d/writer.body-omitted").is_empty());
}

#[test]
fn a_wire_body_of_another_object_is_written() {
    let (_, decoded) = write(&with_stored_wire(plate(), "test:native:object#other"));
    assert!(!kinds(&decoded).contains(&"extrude"));
    assert_eq!(decoded.geometry.bodies.len(), 2);
}

#[test]
fn the_stored_shape_of_a_sketch_with_an_unwritten_curve_is_written() {
    let mut ir = with_stored_wire(plate(), SKETCH_OBJECT);
    let hole = ir
        .design
        .sketch_entities
        .iter_mut()
        .find(|entity| {
            matches!(
                entity.definition.solved_curve(),
                Some(PlanarCurve::Circle { .. })
            )
        })
        .expect("the hole");
    hole.definition = EntityDefinition::Free(PlanarCurve::Parabola {
        vertex: point2(1.0, 1.0),
        axis: UnitVector2::new([1.0, 0.0]).expect("a unit direction"),
        focal: PositiveLength::new(1.0).expect("a length"),
        range: None,
    });
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 2);
}

#[test]
fn an_extrude_in_a_group_is_written_after_its_sketch() {
    let (report, decoded) = write(&in_a_group(plate()));
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_sketch_with_no_support_lies_on_the_origin_plane_of_its_frame() {
    let mut ir = plate();
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("a placed sketch");
    };
    plane.inputs.clear();
    let (report, decoded) = write(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert!(loss(&report, "f3d/writer.sketch-support-substituted").is_empty());
}

/// The plate extruded along the fixed `direction`.
fn plate_along(direction: [f64; 3], lengths_along_normal: Option<Dimension<bool>>) -> CadIr {
    let mut ir = plate();
    let [x, y, z] = direction;
    extrude_of(&mut ir).direction = Some(ExtrudeDirection::Along {
        direction: Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: UnitVector3::normalized(Vector3::new(x, y, z)),
            resolved_in: BTreeMap::new(),
        }),
        lengths_along_normal,
    });
    ir
}

#[test]
fn a_fixed_direction_along_the_normal_of_an_origin_plane_is_the_profile_normal() {
    for (direction, written) in [([0.0, 0.0, 1.0], true), ([0.0, 0.6, 0.8], false)] {
        let (report, decoded) = write(&plate_along(direction, None));
        assert_eq!(
            kinds(&decoded).contains(&"extrude"),
            written,
            "{direction:?}: {:#?}",
            report.losses
        );
    }
}

#[test]
fn a_parameter_that_selects_lengths_along_the_normal_is_not_dropped_in_silence() {
    let option = parameter_id("along");
    for (lengths_along_normal, written) in [
        (Dimension::Literal(false), true),
        (Dimension::Literal(true), true),
        (Dimension::Parameter(option.clone()), false),
        (Dimension::Negated(option), false),
    ] {
        let case = format!("{lengths_along_normal:?}");
        let mut ir = plate_along([0.0, 0.0, 1.0], Some(lengths_along_normal));
        ir.design.parameters.push(DesignParameter {
            kind: Some(ValueKind::Boolean),
            value: Some(ParameterValue::Boolean(true)),
            ..parameter("along", "Along", neutral(Node::Boolean(true)), None)
        });
        let (report, decoded) = write(&ir);
        assert_eq!(
            kinds(&decoded).contains(&"extrude"),
            written,
            "{case}: {:#?}",
            report.losses
        );
        let missing = loss(&report, "export/evaluation.missing").join("\n");
        assert_eq!(
            missing.contains("its direction, start or draft is not established"),
            !written,
            "{case}: {missing}"
        );
    }
}
