// SPDX-License-Identifier: Apache-2.0
//! The feature history of each specimen: its state order and the key numbers
//! of its features, in millimetres and radians.

use std::f64::consts::PI;

use cadmpeg_ir::design::construction::{InputReference, Relation};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{Along, FilletSet, FilletSize, HoleShape, StationAt};
use cadmpeg_ir::design::ops::shared::{Interpolation, Limit, Span};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchPlane};
use cadmpeg_ir::design::ops::swept::{SectionForm, SweepSection};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::report::Severity;

use super::{
    decode, BOX, BOX_HEIGHT, BOX_HOLE, CONE, CYLINDER, CYLINDER_FILLET, LOFT, P04D, P04E, P10A,
    P10B, SMP_BOX,
};
use crate::loss::AlibreLossCode;

const TOLERANCE_MM: f64 = 1.0e-9;
const BASE_STATES: [&str; 7] = [
    "Origin", "X-Axis", "Y-Axis", "Z-Axis", "XY-Plane", "YZ-Plane", "ZX-Plane",
];

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= TOLERANCE_MM,
        "{actual} differs from {expected}"
    );
}

fn timeline(ir: &CadIr) -> Vec<&Feature> {
    let [Container::Ordered { members, .. }] = ir.design.containers.as_slice() else {
        panic!("one ordered timeline");
    };
    members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("feature members");
            };
            ir.design.features.iter().find(|f| &f.id == id).unwrap()
        })
        .collect()
}

fn names(ir: &CadIr) -> Vec<&str> {
    timeline(ir)
        .iter()
        .map(|feature| feature.name.as_deref().unwrap())
        .collect()
}

fn expected_names(extra: &[&str]) -> Vec<String> {
    BASE_STATES
        .iter()
        .chain(extra)
        .map(|name| (*name).to_owned())
        .collect()
}

fn parameter(ir: &CadIr, id: &ParameterId) -> f64 {
    let parameter = ir.design.parameters.iter().find(|p| &p.id == id).unwrap();
    match parameter.value {
        Some(ParameterValue::Number(value)) => value.get(),
        ref other => panic!("{other:?}"),
    }
}

fn amount(ir: &CadIr, dimension: &Dimension<impl Copy + Into<f64>>) -> f64 {
    match dimension {
        Dimension::Parameter(id) => parameter(ir, id),
        other => panic!("{:?}", std::mem::discriminant(other)),
    }
}

fn blind_end(ir: &CadIr, span: Option<&Span<cadmpeg_ir::scalar::Length>>) -> f64 {
    let Some(Span::Between { start, end }) = span else {
        panic!("between span");
    };
    assert!(matches!(**start, Limit::AtOrigin));
    let Limit::Amount(Dimension::Parameter(id)) = &**end else {
        panic!("blind end");
    };
    parameter(ir, id)
}

pub(super) fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    &timeline(ir)
        .into_iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
        .definition
        .operation
}

fn sketch_curves(ir: &CadIr, name: &str) -> Vec<PlanarCurve> {
    let FeatureOperation::Sketch(id) = operation(ir, name) else {
        panic!("sketch feature");
    };
    ir.design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == id)
        .filter_map(|entity| match &entity.definition {
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(curve) => Some(curve.clone()),
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { .. } => None,
        })
        .collect()
}

fn sketch_origin(ir: &CadIr, name: &str) -> [f64; 3] {
    let FeatureOperation::Sketch(id) = operation(ir, name) else {
        panic!("sketch feature");
    };
    let sketch = ir.design.sketches.iter().find(|s| &s.id == id).unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch");
    };
    let origin = plane.resolved.as_ref().unwrap().origin.get();
    [origin.x, origin.y, origin.z]
}

fn lines(curves: &[PlanarCurve]) -> Vec<([f64; 2], [f64; 2])> {
    curves
        .iter()
        .filter_map(|curve| match curve {
            PlanarCurve::Line { start, end } => {
                Some(([start.get().u, start.get().v], [end.get().u, end.get().v]))
            }
            _ => None,
        })
        .collect()
}

fn extent(lines: &[([f64; 2], [f64; 2])], axis: usize) -> (f64, f64) {
    let values = lines.iter().flat_map(|(a, b)| [a[axis], b[axis]]);
    values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

fn assert_rectangle(ir: &CadIr, name: &str, width: f64, height: f64) {
    let curves = sketch_curves(ir, name);
    let lines = lines(&curves);
    assert_eq!(lines.len(), 4);
    let (x0, x1) = extent(&lines, 0);
    let (y0, y1) = extent(&lines, 1);
    close(x1 - x0, width);
    close(y1 - y0, height);
    close(x0 + x1, 0.0);
    close(y0 + y1, 0.0);
    for (start, end) in &lines {
        assert!(
            (start[0] - end[0]).abs() <= TOLERANCE_MM || (start[1] - end[1]).abs() <= TOLERANCE_MM
        );
    }
}

fn circle(ir: &CadIr, name: &str) -> ([f64; 2], f64) {
    let curves = sketch_curves(ir, name);
    let circles: Vec<_> = curves
        .iter()
        .filter_map(|curve| match curve {
            PlanarCurve::Circle { center, radius } => {
                Some(([center.get().u, center.get().v], radius.get()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(circles.len(), 1);
    circles[0]
}

fn extrude_depth(ir: &CadIr, name: &str) -> f64 {
    let FeatureOperation::Extrude(extrude) = operation(ir, name) else {
        panic!("extrude");
    };
    blind_end(ir, extrude.span.as_ref())
}

fn profile_sketch(selection: &cadmpeg_ir::design::selection::OrderedSelection) -> String {
    let Picks::Named(members) = &selection.picks else {
        panic!("named profile");
    };
    match &members.as_slice()[0].target {
        PickTarget::Sketch(id) => id.as_str().to_owned(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_specimen_checks_with_a_design() {
    for (name, bytes) in super::specimens() {
        let result = decode(bytes);
        let report = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.severity >= Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
        assert_eq!(result.ir().design.scopes.len(), 1, "{name}");
        let kinds = super::loss_kinds(&result);
        assert!(
            !kinds.contains(&AlibreLossCode::HistoryStreamUnread.kind()),
            "{name}"
        );
        assert!(
            !kinds.contains(&AlibreLossCode::HistoryOperationUnmapped.kind()),
            "{name}"
        );
        assert!(
            !kinds.contains(&AlibreLossCode::HistoryConstraintUnmapped.kind()),
            "{name}"
        );
    }
}

#[test]
fn box_history_is_a_rectangle_extruded() {
    let result = decode(BOX);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "E1"]));
    assert_rectangle(ir, "S1", 20.0, 30.0);
    close(extrude_depth(ir, "E1"), 10.0);
    let FeatureOperation::Extrude(extrude) = operation(ir, "E1") else {
        panic!("extrude");
    };
    assert!(profile_sketch(&extrude.profile).ends_with("sketch#165"));
    close(sketch_origin(ir, "S1")[2], 0.0);
}

#[test]
fn cylinder_history_is_a_circle_extruded() {
    let result = decode(CYLINDER);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "E1"]));
    let (center, radius) = circle(ir, "S1");
    close(center[0], 0.0);
    close(center[1], 0.0);
    close(radius, 10.0);
    close(extrude_depth(ir, "E1"), 15.0);
}

#[test]
fn fillet_history_adds_a_constant_radius() {
    let result = decode(CYLINDER_FILLET);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "E1", "F1"]));
    close(extrude_depth(ir, "E1"), 15.0);
    let FeatureOperation::Fillet(fillet) = operation(ir, "F1") else {
        panic!("fillet");
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("one edge set");
    };
    let Some(FilletSize::Radius(radius)) = &section.size else {
        panic!("radius");
    };
    close(amount(ir, &dimension_length(radius)), 2.0);
    // The edge the fillet rounds is gone from the finished body, so the
    // selection names it by the two faces beside it, and each of those
    // faces is a face of the body in the name table.
    let Picks::Named(members) = &edges.picks else {
        panic!("named edges");
    };
    let [edge] = members.as_slice() else {
        panic!("one edge");
    };
    let PickTarget::Entity(TopoName::Bounded { faces, ends, .. }) = &edge.target else {
        panic!("an edge named by its faces");
    };
    assert_eq!(faces.len(), 2);
    assert!(ends.is_empty());
    assert!(edge.resolved.is_none());
    assert!(edges.native.is_some());
    for face in faces {
        assert!(face_of_name(ir, face).is_some());
    }
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == AlibreLossCode::HistoryEdgeSelectionUnresolved.kind()));
}

/// The face of the body that the name table gives `name` to.
pub(super) fn face_of_name<'a>(ir: &'a CadIr, name: &TopoName) -> Option<&'a FaceId> {
    ir.design
        .names
        .entries()
        .iter()
        .find_map(|(entity, entry)| match (entity, &entry.name) {
            (EntityRef::Face(face), Some(entry)) if entry == name => Some(face),
            _ => None,
        })
}

/// The station fractions and radii of the variable fillet `VarFillet3`.
fn variable_fillet_stations(ir: &CadIr) -> Vec<(f64, f64)> {
    let FeatureOperation::Fillet(fillet) = operation(ir, "VarFillet3") else {
        panic!("fillet");
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("one edge set");
    };
    let Some(FilletSize::Variable(stations)) = &section.size else {
        panic!("variable radius");
    };
    assert_eq!(stations.law, Some(Interpolation::Linear));
    assert!(stations.chain_start.is_some());
    stations
        .points
        .iter()
        .map(|station| {
            let StationAt::Parameter {
                along: Along::Chain {},
                fraction: Some(Dimension::Literal(fraction)),
            } = &station.at
            else {
                panic!("a fraction of the chain");
            };
            let Some(Dimension::Parameter(radius)) = &station.value else {
                panic!("a station radius bound to a parameter");
            };
            (fraction.get(), parameter(ir, radius))
        })
        .collect()
}

#[test]
fn a_variable_fillet_states_its_radius_at_each_end_of_the_edge() {
    for (name, bytes, start, end) in [("P04d", P04D, 1.0, 3.0), ("P04e", P04E, 3.0, 1.0)] {
        let result = decode(bytes);
        let ir = result.ir();
        assert_eq!(
            names(ir),
            expected_names(&["Sketch1", "Extrude2", "VarFillet3"]),
            "{name}"
        );
        assert!(
            !has_loss(
                &result,
                AlibreLossCode::HistoryVariableFilletDirectionAssumed
            ),
            "{name}"
        );
        let stations = variable_fillet_stations(ir);
        let [(first_at, first), (last_at, last)] = stations.as_slice() else {
            panic!("{name}: two stations");
        };
        close(*first_at, 0.0);
        close(*last_at, 1.0);
        close(*first, start);
        close(*last, end);
        let kinds: Vec<_> = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect();
        assert!(
            !kinds.contains(&AlibreLossCode::HistoryOperationUnmapped.kind()),
            "{name}"
        );
    }
}

fn dimension_length(dimension: &Dimension<cadmpeg_ir::scalar::PositiveLength>) -> Dimension<f64> {
    match dimension {
        Dimension::Parameter(id) => Dimension::Parameter(id.clone()),
        other => panic!("{:?}", std::mem::discriminant(other)),
    }
}

#[test]
fn cone_history_revolves_a_triangle_a_full_turn() {
    let result = decode(CONE);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "R1"]));
    let FeatureOperation::Revolve(revolve) = operation(ir, "R1") else {
        panic!("revolve");
    };
    assert_eq!(
        revolve.output.body,
        Some(cadmpeg_ir::design::options::BodyForm::Solid)
    );
    let Some(Span::Between { end, .. }) = &revolve.span else {
        panic!("between span");
    };
    let Limit::Amount(Dimension::Parameter(angle)) = &**end else {
        panic!("blind angle");
    };
    close(parameter(ir, angle), 2.0 * PI);
    let axis = revolve.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    let direction = cadmpeg_ir::math::Vector3::from(axis.direction);
    let origin = axis.origin.get();
    close(direction.z.abs(), 1.0);
    close(origin.x.abs() + origin.y.abs() + origin.z.abs(), 0.0);
    let curves = sketch_curves(ir, "S1");
    let lines = lines(&curves);
    assert_eq!(lines.len(), 3);
    let (r0, r1) = extent(&lines, 0);
    close(r0, 5.0);
    close(r1, 15.0);
    let (h0, h1) = extent(&lines, 1);
    close(h1 - h0, 10.0);
}

#[test]
fn box_hole_history_adds_a_through_hole_sketch_on_the_top_face() {
    let result = decode(BOX_HOLE);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "E1", "HS", "H1"]));
    assert_rectangle(ir, "S1", 20.0, 30.0);
    close(extrude_depth(ir, "E1"), 10.0);
    close(sketch_origin(ir, "HS")[2], 10.0);
    let FeatureOperation::Hole(hole) = operation(ir, "H1") else {
        panic!("hole");
    };
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore");
    };
    let Some(Dimension::Parameter(diameter)) = &bore.diameter else {
        panic!("diameter parameter");
    };
    close(parameter(ir, diameter), 6.0);
    assert!(matches!(hole.extent, Some(Limit::ThroughAll)));
    let Picks::Named(points) = (match &hole.positions {
        cadmpeg_ir::design::ops::dressup::HolePositions::Points { points, .. } => &points.picks,
        other @ (cadmpeg_ir::design::ops::dressup::HolePositions::Placed(_)
        | cadmpeg_ir::design::ops::dressup::HolePositions::PointsAndPlaced { .. }) => {
            panic!("{other:?}")
        }
    }) else {
        panic!("named position");
    };
    assert!(matches!(
        points.as_slice()[0].target,
        PickTarget::SketchEntity(_)
    ));
}

#[test]
fn loft_history_joins_a_square_and_a_circle_on_an_offset_plane() {
    let result = decode(LOFT);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "P2", "S2", "L1"]));
    assert_rectangle(ir, "S1", 20.0, 20.0);
    let (center, radius) = circle(ir, "S2");
    close(center[0], 0.0);
    close(center[1], 0.0);
    close(radius, 8.0);
    close(sketch_origin(ir, "S2")[2], 20.0);
    let FeatureOperation::Datum(datum) = operation(ir, "P2") else {
        panic!("datum");
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane datum");
    };
    close(plane.resolved.as_ref().unwrap().origin.get().z, 20.0);
    let [input] = plane.inputs.as_slice() else {
        panic!("one offset input");
    };
    assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
    assert!(matches!(input.reference, Some(InputReference::Picks(_))));
    let FeatureOperation::Loft(loft) = operation(ir, "L1") else {
        panic!("loft");
    };
    assert_eq!(loft.sections.len(), 2);
    assert!(matches!(
        loft.output.body,
        Some(cadmpeg_ir::design::options::BodyForm::Solid)
    ));
    let sections: Vec<_> = loft
        .sections
        .iter()
        .map(|section| {
            let SectionForm::Profile(profile) = &section.form else {
                panic!("profile section");
            };
            profile_sketch(profile)
        })
        .collect();
    let [FeatureOperation::Sketch(first), FeatureOperation::Sketch(second)] =
        [operation(ir, "S1"), operation(ir, "S2")]
    else {
        panic!("sketch features");
    };
    assert_eq!(sections, [first.as_str(), second.as_str()]);
}

/// The arcs of a sketch as `(centre, radius, start angle, end angle)`.
fn arcs(curves: &[PlanarCurve]) -> Vec<([f64; 2], f64, f64, f64)> {
    curves
        .iter()
        .filter_map(|curve| match curve {
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => Some((
                [center.get().u, center.get().v],
                radius.get(),
                start.get(),
                end.get(),
            )),
            _ => None,
        })
        .collect()
}

/// The sweep of a circle of the given diameter on the YZ plane along a path of
/// two lines and an arc on the XY plane.
fn assert_swept_circle(bytes: &[u8], diameter: f64) {
    let result = decode(bytes);
    let ir = result.ir();
    let kinds: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    for code in [
        AlibreLossCode::HistoryStreamUnread,
        AlibreLossCode::HistoryOperationUnmapped,
        AlibreLossCode::HistoryConstraintUnmapped,
        AlibreLossCode::HistorySketchGeometryUnmapped,
        AlibreLossCode::HistoryStateUnread,
    ] {
        assert!(!kinds.contains(&code.kind()), "{code:?}");
    }
    // The records of the sweep are not all mapped, and the decode says so.
    assert!(kinds.contains(&AlibreLossCode::HistorySweepSettingsUnmapped.kind()));
    assert_eq!(names(ir), expected_names(&["Sketch1", "Sketch2", "Sweep3"]));
    let path = sketch_curves(ir, "Sketch1");
    let mut segments = lines(&path);
    segments.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let [first, last] = segments.as_slice() else {
        panic!("two lines");
    };
    for (actual, expected) in [
        (first.0, [0.0, 0.0]),
        (first.1, [30.0, 0.0]),
        (last.0, [40.0, 10.0]),
        (last.1, [40.0, 30.0]),
    ] {
        close(actual[0], expected[0]);
        close(actual[1], expected[1]);
    }
    let found = arcs(&path);
    let [(center, radius, start, end)] = found.as_slice() else {
        panic!("one arc");
    };
    close(center[0], 30.0);
    close(center[1], 10.0);
    close(*radius, 10.0);
    close(*start, -PI / 2.0);
    close(*end, 0.0);
    let (circle_center, circle_radius) = circle(ir, "Sketch2");
    close(circle_center[0], 0.0);
    close(circle_center[1], 0.0);
    close(circle_radius, diameter / 2.0);
    let FeatureOperation::Sweep(sweep) = operation(ir, "Sweep3") else {
        panic!("sweep");
    };
    let SweepSection::Profile(profile) = &sweep.section else {
        panic!("profile section");
    };
    let [FeatureOperation::Sketch(path_sketch), FeatureOperation::Sketch(profile_sketch_id)] =
        [operation(ir, "Sketch1"), operation(ir, "Sketch2")]
    else {
        panic!("sketch features");
    };
    assert_eq!(profile_sketch(profile), profile_sketch_id.as_str());
    assert_eq!(profile_sketch(&sweep.path), path_sketch.as_str());
    let Picks::Named(members) = &sweep.path.picks else {
        panic!("named path");
    };
    assert_eq!(members.as_slice().len(), 1);
    assert_eq!(
        sweep.output.body,
        Some(cadmpeg_ir::design::options::BodyForm::Solid)
    );
    assert!(sweep.guides.is_empty());
    close(sketch_origin(ir, "Sketch1")[2], 0.0);
    close(sketch_origin(ir, "Sketch2")[2], 0.0);
}

#[test]
fn a_sweep_reads_its_profile_and_a_path_with_an_arc() {
    assert_swept_circle(P10A, 4.0);
}

#[test]
fn the_larger_swept_circle_changes_only_its_radius() {
    assert_swept_circle(P10B, 5.0);
}

pub(super) fn has_loss(result: &cadmpeg_ir::codec::DecodeResult, code: AlibreLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind() && loss.severity == Severity::Warning)
}

#[test]
fn a_sketch_on_a_face_resolves_the_face_of_the_body() {
    let result = decode(BOX_HOLE);
    let ir = result.ir();
    assert!(!has_loss(
        &result,
        AlibreLossCode::HistoryFaceSelectionUnresolved
    ));
    let FeatureOperation::Sketch(id) = operation(ir, "HS") else {
        panic!("sketch feature");
    };
    let sketch = ir.design.sketches.iter().find(|s| &s.id == id).unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch");
    };
    let [input] = plane.inputs.as_slice() else {
        panic!("one input");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("picks");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("a named face");
    };
    let [pick] = members.as_slice() else {
        panic!("one face");
    };
    let PickTarget::Entity(name) = &pick.target else {
        panic!("a named face");
    };
    let face = face_of_name(ir, name).expect("the name table names the face");
    // The face is the top face of the box, in the plane of the sketch.
    let face = ir.geometry.faces.iter().find(|f| &f.id == face).unwrap();
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == face.surface)
        .unwrap();
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("a planar face");
    };
    close(plane.origin().get().z, BOX_HEIGHT);
    close(plane.frame().axis().as_raw().z.abs(), 1.0);
    // The box has no sketch on a face.
    assert!(!has_loss(
        &decode(BOX),
        AlibreLossCode::HistoryFaceSelectionUnresolved
    ));
}

/// `bytes` with the one occurrence of `from` replaced by `to`, of the same
/// length.
fn with_text_replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes
        .windows(from.len())
        .position(|window| window == from)
        .unwrap();
    let mut patched = bytes.to_vec();
    patched[at..at + to.len()].copy_from_slice(to);
    patched
}

#[test]
fn a_signature_that_names_no_face_keeps_the_face_loss() {
    let result = decode(&with_text_replaced(BOX_HOLE, b"#0[#5]", b"#0[#9]"));
    assert!(has_loss(
        &result,
        AlibreLossCode::HistoryFaceSelectionUnresolved
    ));
    let FeatureOperation::Hole(hole) = operation(result.ir(), "H1") else {
        panic!("hole");
    };
    assert!(matches!(hole.start.as_ref().unwrap().picks, Picks::Unread));
}

#[test]
fn a_signature_whose_edge_has_one_face_keeps_the_edge_loss() {
    let result = decode(&with_text_replaced(
        CYLINDER_FILLET,
        b"#0[{513,0,0[#0][#2]}]",
        b"#0[{513,0,0[#0][#0]}]",
    ));
    assert!(has_loss(
        &result,
        AlibreLossCode::HistoryEdgeSelectionUnresolved
    ));
}

/// Overwrites the `DATA;` section keyword of the `STEP_DATA` stream, so the
/// stream no longer reads as Part 21.
fn without_step_data_section(bytes: &[u8]) -> Vec<u8> {
    let keyword = b"\nDATA;";
    let at = bytes
        .windows(keyword.len())
        .position(|window| window == keyword)
        .unwrap();
    let mut patched = bytes.to_vec();
    patched[at + 4] = b'X';
    patched
}

#[test]
fn a_step_data_stream_that_does_not_read_keeps_the_body_and_charges_the_history() {
    let result = decode(&without_step_data_section(BOX_HOLE));
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.ir().design.features.is_empty());
    assert!(result.ir().design.scopes.is_empty());
    assert!(has_loss(&result, AlibreLossCode::HistoryStreamUnread));
}

#[test]
fn a_record_that_does_not_read_leaves_the_other_records_of_the_history() {
    let whole = decode(BOX_HOLE);
    let result = decode(&with_text_replaced(
        BOX_HOLE,
        b"#319=REALVALUEPAIR('Text Size',8.25);",
        b"#319=REALVALUEPAIR('Text Size',8,,5);",
    ));
    assert!(!whole.ir().design.features.is_empty());
    assert_eq!(result.ir().design.features, whole.ir().design.features);
    assert!(!has_loss(&whole, AlibreLossCode::HistoryRecordUnread));
    assert!(!has_loss(&result, AlibreLossCode::HistoryStreamUnread));
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == AlibreLossCode::HistoryRecordUnread.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].message.contains(": #319 ("), "{losses:?}");
}

#[test]
fn a_sheet_metal_part_states_its_rule() {
    use cadmpeg_ir::design::ops::sheet_metal::BendAllowance;
    let result = decode(SMP_BOX);
    let ir = result.ir();
    let [rule] = ir.design.sheet_metal_rules.as_slice() else {
        panic!("one rule");
    };
    assert_eq!(rule.scope, ir.model.product_definitions[0].id);
    assert_eq!(rule.id.as_str(), "alibre:step:sheet-metal-rule#201");
    assert!(rule.native_ref.is_none());
    let Some(Dimension::Parameter(thickness)) = &rule.thickness else {
        panic!("a thickness bound to its parameter");
    };
    close(parameter(ir, thickness), 1.0);
    let Some(Dimension::Parameter(radius)) = &rule.bend.radius else {
        panic!("a radius bound to its parameter");
    };
    close(parameter(ir, radius), 0.5);
    let Some(BendAllowance::KFactor(Dimension::Parameter(factor))) = &rule.allowance else {
        panic!("a K-factor bound to its parameter");
    };
    assert_eq!(parameter(ir, factor), 0.33);
    let relief = rule.bend.relief.as_ref().unwrap();
    let Some(Dimension::Parameter(depth)) = &relief.depth else {
        panic!("a relief depth");
    };
    let Some(Dimension::Parameter(width)) = &relief.width else {
        panic!("a relief width");
    };
    close(parameter(ir, depth), 1.0);
    close(parameter(ir, width), 0.5);
    let options: Vec<_> = rule
        .native_options
        .keys()
        .map(cadmpeg_ir::design::names::CodecName::as_str)
        .collect();
    assert_eq!(
        options,
        [
            "alibre:bend-relief-type",
            "alibre:minimum-bend-radius",
            "alibre:minimum-rip-width"
        ]
    );
}

#[test]
fn a_sheet_metal_radius_is_an_equation_of_the_thickness() {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{Expression, MulOp, Node};
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    let result = decode(SMP_BOX);
    let ir = result.ir();
    let named = |name: &str| {
        ir.design
            .parameters
            .iter()
            .find(|p| {
                p.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap()
    };
    let thickness = named("AD_Thickness");
    let radius = named("AD_GlobalBendRadius");
    let ParameterDefinition::Expression(Expression::Neutral(tree)) = &radius.definition else {
        panic!("a neutral expression");
    };
    let Node::Product { first, rest } = &tree.0 else {
        panic!("a product");
    };
    assert_eq!(
        **first,
        Node::Reference(ParameterRef {
            target: RefTarget::Parameter(thickness.id.clone()),
            through: None
        })
    );
    assert!(matches!(
        rest.as_slice(),
        [(MulOp::Divide, Node::Number { .. })]
    ));
    let ParameterDefinition::Expression(Expression::Neutral(depth)) =
        &named("AD_BendReliefDepth").definition
    else {
        panic!("a neutral expression");
    };
    assert!(matches!(depth.0, Node::Reference(_)));
}

#[test]
fn a_sheet_metal_part_keeps_its_integer_and_unitless_parameters() {
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    let result = decode(SMP_BOX);
    let ir = result.ir();
    let named = |name: &str| {
        ir.design
            .parameters
            .iter()
            .find(|p| {
                p.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some(name)
            })
            .unwrap()
    };
    let kind = named("AD_BendReliefType");
    assert_eq!(kind.kind, Some(ValueKind::Integer));
    assert_eq!(kind.value, Some(ParameterValue::Integer(1)));
    let factor = named("AD_KFactor");
    assert_eq!(factor.kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert!(factor.unit.is_none());
    let kinds: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert!(kinds.contains(&AlibreLossCode::HistorySheetMetalSettingsUnmapped.kind()));
    assert!(!kinds.contains(&AlibreLossCode::HistoryParameterEquationUnmapped.kind()));
}

#[test]
fn a_plain_part_states_no_sheet_metal_rule() {
    for (name, bytes) in super::specimens() {
        if name != "smp_box" {
            assert!(
                decode(bytes).ir().design.sheet_metal_rules.is_empty(),
                "{name}"
            );
        }
    }
}

#[test]
fn a_sheet_metal_part_has_its_base_feature_history() {
    let result = decode(SMP_BOX);
    let ir = result.ir();
    assert_eq!(names(ir), expected_names(&["S1", "E1"]));
    assert_rectangle(ir, "S1", 20.0, 30.0);
    close(extrude_depth(ir, "E1"), 1.5);
}

mod synthetic {
    use std::collections::BTreeMap;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::ops::dressup::HolePositions;
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::ids::ProductDefinitionId;

    use super::*;
    use crate::history::{
        Curve, End, Feature, Frame, History, Operation, Parameter, ParameterKind, Primitive,
        Sketch, Support,
    };

    fn frame() -> Frame {
        Frame {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        }
    }

    fn parameter(record: u32, name: &str, guid: Option<&str>, value: f64) -> Parameter {
        Parameter {
            record,
            name: name.to_owned(),
            guid: guid.map(str::to_owned),
            kind: ParameterKind::Length,
            equation: None,
            value,
        }
    }

    fn feature(record: u32, name: &str, operation: Operation) -> Feature {
        Feature {
            record,
            name: name.to_owned(),
            operation,
        }
    }

    fn history() -> History {
        let points = [[1.0, 2.0], [-3.0, 4.0]]
            .into_iter()
            .zip([21, 22])
            .map(|(at, record)| Primitive {
                record,
                curve: Curve::Point(at),
                number: None,
            })
            .collect();
        History {
            dimension_annotations: Vec::new(),
            parameters: vec![
                parameter(1, "D1", Some("{0F0E-GUID}"), 6.0),
                parameter(2, "R1", None, 2.0),
            ],
            features: vec![
                feature(10, "XY-Plane", Operation::Plane { frame: frame() }),
                feature(
                    11,
                    "HS",
                    Operation::Sketch(Box::new(Sketch {
                        record: 20,
                        name: "HS".to_owned(),
                        frame: frame(),
                        support: Support::Face("#0".to_owned()),
                        primitives: points,
                        points: Vec::new(),
                        constraints: Vec::new(),
                    })),
                ),
                feature(
                    12,
                    "H1",
                    Operation::Hole {
                        head: None,
                        sketch: 1,
                        diameter: 0,
                        end: End::ThroughAll,
                    },
                ),
                feature(
                    13,
                    "F1",
                    Operation::Fillet {
                        radius: 1,
                        end_radius: None,
                        edge_signatures: vec!["#1".to_owned(), "#2".to_owned()],
                    },
                ),
            ],
            solid_outputs: std::collections::BTreeSet::new(),
            indexed: std::collections::BTreeMap::new(),
            first_unread: None,
            document_subtype: None,
            losses: Vec::new(),
            ..History::default()
        }
    }

    #[test]
    fn a_spatial_sweep_selects_lines_in_path_order() {
        let mut history = history();
        history.features.push(feature(
            30,
            "path",
            Operation::SpatialSketch(Box::new(crate::history::SpatialSketch {
                record: 31,
                name: "path".to_owned(),
                entities: vec![
                    (
                        32,
                        crate::history::SpatialCurve::Line {
                            start: [0.0, 0.0, 0.0],
                            end: [0.0, 0.0, 10.0],
                        },
                    ),
                    (34, crate::history::SpatialCurve::Point([0.0, 0.0, 10.0])),
                    (
                        33,
                        crate::history::SpatialCurve::Line {
                            start: [0.0, 0.0, 10.0],
                            end: [10.0, 0.0, 10.0],
                        },
                    ),
                ],
            })),
        ));
        history.features.push(feature(
            40,
            "sweep",
            Operation::Sweep {
                profile: 1,
                path: vec![4],
                attributes: Vec::new(),
                condition: None,
            },
        ));
        let (ir, _) = project_of(&history);
        let FeatureOperation::Sweep(sweep) = &ir.design.features[5].definition.operation else {
            panic!("sweep");
        };
        let Picks::Named(members) = &sweep.path.picks else {
            panic!("named path");
        };
        let ids = members
            .as_slice()
            .iter()
            .map(|member| {
                let PickTarget::SpatialSketchEntity(id) = &member.target else {
                    panic!("spatial entity");
                };
                id.as_str()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            [
                "alibre:step:spatial-sketch-entity#32",
                "alibre:step:spatial-sketch-entity#33"
            ]
        );
    }

    fn sheet_metal_history(thickness: f64) -> History {
        let mut history = history();
        let real = |record, name: &str, value| Parameter {
            kind: ParameterKind::Real,
            ..parameter(record, name, None, value)
        };
        history.parameters.extend([
            parameter(30, "AD_Thickness", None, thickness),
            Parameter {
                equation: Some("AD_Thickness/2".to_owned()),
                ..parameter(31, "AD_GlobalBendRadius", None, thickness / 2.0)
            },
            real(32, "AD_KFactor", 0.4),
        ]);
        history
    }

    #[test]
    fn a_part_without_the_thickness_parameter_states_no_rule() {
        let (ir, _) = project();
        assert!(ir.design.sheet_metal_rules.is_empty());
    }

    #[test]
    fn the_declared_parameters_make_one_rule() {
        let (ir, losses) = project_of(&sheet_metal_history(1.0));
        let [rule] = ir.design.sheet_metal_rules.as_slice() else {
            panic!("one rule");
        };
        assert_eq!(rule.id.as_str(), "alibre:step:sheet-metal-rule#30");
        assert!(rule.bend.relief.is_none());
        assert!(rule.native_options.is_empty());
        assert!(rule.allowance.is_some());
        assert!(!losses
            .iter()
            .any(|loss| loss.code == AlibreLossCode::HistorySheetMetalSettingsUnmapped.kind()));
    }

    #[test]
    fn a_thickness_that_is_no_positive_length_keeps_the_rule_without_thickness() {
        let (ir, losses) = project_of(&sheet_metal_history(0.0));
        let [rule] = ir.design.sheet_metal_rules.as_slice() else {
            panic!("one rule");
        };
        assert!(rule.thickness.is_none());
        assert!(losses.iter().any(|loss| loss.code
            == AlibreLossCode::HistorySheetMetalSettingsUnmapped.kind()
            && loss.message.contains("AD_Thickness")));
    }

    #[test]
    fn a_global_bend_radius_of_zero_is_a_sharp_bend_and_a_negative_one_is_charged() {
        for (value, stated) in [(0.0, true), (-0.5, false)] {
            let mut history = sheet_metal_history(1.0);
            let radius = history
                .parameters
                .iter_mut()
                .find(|parameter| parameter.name == "AD_GlobalBendRadius")
                .expect("radius");
            radius.equation = None;
            radius.value = value;
            let (ir, losses) = project_of(&history);
            let [rule] = ir.design.sheet_metal_rules.as_slice() else {
                panic!("one rule");
            };
            assert_eq!(rule.bend.radius.is_some(), stated, "{value}");
            assert_eq!(
                losses.iter().any(|loss| loss.code
                    == AlibreLossCode::HistorySheetMetalSettingsUnmapped.kind()
                    && loss.message.contains("AD_GlobalBendRadius")),
                !stated,
                "{value}"
            );
        }
    }

    #[test]
    fn an_equation_that_is_not_translated_is_charged_and_keeps_its_value() {
        let mut history = sheet_metal_history(1.0);
        history.parameters[3].equation = Some("AD_Thickness+1".to_owned());
        let (ir, losses) = project_of(&history);
        assert!(losses
            .iter()
            .any(|loss| loss.code == AlibreLossCode::HistoryParameterEquationUnmapped.kind()));
        let radius = ir
            .design
            .parameters
            .iter()
            .find(|p| {
                p.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("AD_GlobalBendRadius")
            })
            .unwrap();
        assert_eq!(
            radius.value,
            Some(ParameterValue::Number(
                cadmpeg_ir::scalar::FiniteReal::new(0.5).unwrap()
            ))
        );
    }

    #[test]
    fn a_sheet_metal_setting_of_another_kind_is_charged_and_not_projected() {
        let cases = [
            ("AD_KFactor", ParameterKind::Length),
            ("AD_BendReliefType", ParameterKind::Real),
            ("AD_MinimumBendRadius", ParameterKind::Real),
            ("AD_MINIMUM_RIP_WIDTH", ParameterKind::Integer(1)),
        ];
        for (name, kind) in cases {
            let mut history = sheet_metal_history(1.0);
            history.parameters.retain(|p| p.name != name);
            history.parameters.push(Parameter {
                kind,
                ..parameter(40, name, None, 0.25)
            });
            let (ir, losses) = project_of(&history);
            let [rule] = ir.design.sheet_metal_rules.as_slice() else {
                panic!("{name}: one rule");
            };
            assert!(rule.native_options.is_empty(), "{name}");
            if name == "AD_KFactor" {
                assert!(rule.allowance.is_none(), "{name}");
            }
            assert!(
                losses.iter().any(|loss| loss.code
                    == AlibreLossCode::HistorySheetMetalSettingsUnmapped.kind()
                    && loss.message.contains(name)),
                "{name}: {losses:?}"
            );
        }
    }

    /// The boolean that an extrusion of the sketch states when it follows the
    /// features of `h`.
    #[track_caller]
    fn appended_extrusion_boolean(
        mut h: History,
        cut: Option<bool>,
    ) -> Option<cadmpeg_ir::design::options::Boolean> {
        h.features.push(feature(
            30,
            "E",
            Operation::Extrude {
                cut,
                sketch: 1,
                end: End::Blind(0),
                reversed: false,
            },
        ));
        let (ir, _) = project_of(&h);
        let FeatureOperation::Extrude(extrude) = operation(&ir, "E") else {
            panic!("extrusion");
        };
        extrude.output.boolean.clone()
    }

    #[test]
    fn the_initial_extrusion_creates_a_new_body() {
        let mut h = history();
        h.features.truncate(2);
        assert_eq!(
            appended_extrusion_boolean(h, Some(false)),
            Some(cadmpeg_ir::design::options::Boolean::NewBody)
        );
    }

    #[test]
    fn an_extrusion_after_an_unread_state_states_no_boolean() {
        for cut in [Some(false), Some(true)] {
            let mut h = history();
            h.features.truncate(2);
            // A state between the sketch and the extrusion did not read: it may
            // have made or removed the bodies that the extrusion joins or cuts.
            h.first_unread = Some(2);
            assert_eq!(appended_extrusion_boolean(h, cut), None, "cut {cut:?}");
        }
    }

    #[test]
    fn the_initial_revolution_creates_a_new_body() {
        let mut h = history();
        h.features.truncate(2);
        h.parameters[0].kind = ParameterKind::Angle;
        h.features.push(feature(
            30,
            "R",
            Operation::Revolve {
                sketch: 1,
                axis_origin: [0.0; 3],
                axis_direction: [0.0, 0.0, 1.0],
                axis_feature: None,
                angle: 0,
            },
        ));
        let (ir, _) = project_of(&h);
        let FeatureOperation::Revolve(revolve) = operation(&ir, "R") else {
            panic!("revolution");
        };
        assert_eq!(
            revolve.output.boolean,
            Some(cadmpeg_ir::design::options::Boolean::NewBody)
        );
    }

    #[test]
    fn a_sweep_after_only_sketches_creates_a_new_body() {
        let mut h = history();
        h.features.truncate(2);
        h.features.push(feature(
            30,
            "path",
            Operation::SpatialSketch(Box::new(crate::history::SpatialSketch {
                record: 31,
                name: "path".to_owned(),
                entities: vec![(
                    32,
                    crate::history::SpatialCurve::Line {
                        start: [0.0, 0.0, 0.0],
                        end: [0.0, 0.0, 10.0],
                    },
                )],
            })),
        ));
        h.features.push(feature(
            40,
            "S",
            Operation::Sweep {
                profile: 1,
                path: vec![2],
                attributes: Vec::new(),
                condition: None,
            },
        ));
        let (ir, _) = project_of(&h);
        let FeatureOperation::Sweep(sweep) = operation(&ir, "S") else {
            panic!("sweep");
        };
        assert_eq!(
            sweep.output.boolean,
            Some(cadmpeg_ir::design::options::Boolean::NewBody)
        );
    }

    #[test]
    fn chamfer_distance_forms_keep_parameters_and_native_controls() {
        use cadmpeg_ir::design::ops::dressup::ChamferSize;
        for (second, angle, form) in [("$", "$", 0), ("#11", "$", 1), ("$", "#12", 2)] {
            let text = format!(
                "HEADER; FILE_SCHEMA(('ALIBRE_SCHEMA')); ENDSEC; DATA;
                #1=DESIGNPARTSTATECONTEXT((#2),#2);
                #2=DESIGNSTATE('C',1,#3,.T.,$,$,$,$,$);
                #3=CHAMFERDDOPERATION((),(#4),#10,{second},{angle},.F.,.F.,3);
                #4=OPERATIONTARGETPROXY($,#5,0,0,3,0);
                #5=TOPOLOGYSIGNATURE('#0');
                #10=DOUBLEPARAMETER('A','',$,$,$,0,$,$,$,$,$,0.4);
                #11=DOUBLEPARAMETER('B','',$,$,$,0,$,$,$,$,$,0.2);
                #12=ANGLEPARAMETER('T','',$,$,$,0,$,$,$,$,$,#13);
                #13=ANGLEUV(0.6); ENDSEC;"
            );
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
            let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
            let h = crate::history::read(&part).unwrap().unwrap();
            let (ir, losses) = project_of(&h);
            let FeatureOperation::Chamfer(chamfer) = operation(&ir, "C") else {
                panic!("chamfer");
            };
            let size = chamfer.sets[0].size.as_ref().unwrap();
            assert!(matches!(
                (form, size),
                (0, ChamferSize::Distance(_))
                    | (1, ChamferSize::Distances { .. })
                    | (2, ChamferSize::DistanceAngle { .. })
            ));
            assert_eq!(h.parameters[0].value, 4.0);
            assert!(chamfer
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("alibre:step-data-attributes")));
            assert!(losses
                .iter()
                .any(|loss| loss.code == AlibreLossCode::HistoryChamferSettingsUnmapped.kind()));
        }
    }

    fn project() -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
        project_of(&history())
    }

    fn project_of(history: &History) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let definition = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        );
        crate::design::project(&ctx, &mut ir, history, None, &definition, &mut losses).unwrap();
        (ir, losses)
    }

    #[test]
    fn a_hole_picks_every_point_of_its_sketch() {
        let (ir, _) = project();
        let FeatureOperation::Hole(hole) = operation(&ir, "H1") else {
            panic!("hole");
        };
        let HolePositions::Points { points, centers } = &hole.positions else {
            panic!("point positions");
        };
        assert!(centers.is_none());
        let Picks::Named(members) = &points.picks else {
            panic!("named points");
        };
        let ids: Vec<_> = members
            .as_slice()
            .iter()
            .map(|pick| match &pick.target {
                PickTarget::SketchEntity(id) => id.as_str().to_owned(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            ids,
            [
                "alibre:step:sketch-entity#21",
                "alibre:step:sketch-entity#22"
            ]
        );
    }

    #[test]
    fn a_fillet_keeps_every_signature() {
        let (ir, _) = project();
        let FeatureOperation::Fillet(fillet) = operation(&ir, "F1") else {
            panic!("fillet");
        };
        let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
            panic!("one edge set");
        };
        let native = edges.native.as_ref().unwrap();
        assert_eq!(
            native.as_slice(),
            [
                "alibre:topology-signature:#1".to_owned(),
                "alibre:topology-signature:#2".to_owned()
            ]
        );
    }

    #[test]
    fn a_parameter_guid_is_a_source_setting() {
        let (ir, _) = project();
        let key = cadmpeg_ir::codec_name!("alibre:guid");
        let settings: BTreeMap<_, _> = ir
            .design
            .parameters
            .iter()
            .map(|parameter| {
                (
                    parameter.name.as_ref().unwrap().as_str().to_owned(),
                    parameter.source_settings.contains_key(&key),
                )
            })
            .collect();
        assert!(settings["D1"]);
        assert!(!settings["R1"]);
    }

    #[test]
    fn the_projection_charges_the_face_the_sketch_lies_on() {
        let (_, losses) = project();
        let faces: Vec<_> = losses
            .iter()
            .filter(|loss| loss.code == AlibreLossCode::HistoryFaceSelectionUnresolved.kind())
            .collect();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].severity, Severity::Warning);
    }

    #[test]
    fn a_hole_positioned_by_a_sketch_with_points_charges_no_position_loss() {
        let (_, losses) = project();
        assert!(!losses
            .iter()
            .any(|loss| loss.code == AlibreLossCode::HistoryHolePositionUnresolved.kind()));
    }

    #[test]
    fn a_hole_whose_sketch_has_no_point_charges_its_name() {
        let mut history = history();
        let Operation::Sketch(sketch) = &mut history.features[1].operation else {
            panic!("sketch");
        };
        sketch.primitives.clear();
        let (_, losses) = project_of(&history);
        let notes: Vec<_> = losses
            .iter()
            .filter(|loss| loss.code == AlibreLossCode::HistoryHolePositionUnresolved.kind())
            .collect();
        let [note] = notes.as_slice() else {
            panic!("one loss");
        };
        assert_eq!(note.severity, Severity::Warning);
        assert!(note.message.contains("H1"), "{}", note.message);
    }
    #[test]
    fn spatial_sketch_records_project_in_three_dimensions() {
        use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SpatialCurve};
        let text = b"HEADER; FILE_SCHEMA(('ALIBRE_SCHEMA')); ENDSEC; DATA;
#1=DESIGNPARTSTATECONTEXT((#2),#2);
#2=DESIGNSTATE('spatial',1,#3,.T.,$,$,$,$,$);
#3=DEFINESKETCHXYZOPERATION((),#4);
#4=DESIGNSKETCHXYZ('path',#5,0);
#5=SKETCHXYZ('',(#6),(),(),#7);
#6=FIGUREPRIMITIVEXYZ((),(#8,#9),#10,$,0,$,.F.);
#7=CONSTRAINTCONTEXTXYZ((),());
#8=REFERENCEPOINTXYZ(.F.,#7,#11,());
#9=REFERENCEPOINTXYZ(.F.,#7,#12,());
#10=LINEXYZ($,#11,#13);
#11=CARTESIAN_POINT($,(1.,2.,3.));
#12=CARTESIAN_POINT($,(1.,2.,7.));
#13=VECTOR($,#14,4.);
#14=DIRECTION($,(0.,0.,1.)); ENDSEC;";
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text).unwrap();
        let history = crate::history::read(&part).unwrap().unwrap();
        assert!(history.losses.is_empty());
        let (ir, losses) = project_of(&history);
        assert!(losses
            .iter()
            .all(|loss| loss.code == AlibreLossCode::HistoryPresentationUnmapped.kind()));
        assert_eq!(ir.design.spatial_sketches.len(), 1);
        assert!(ir.design.spatial_sketches[0].name.is_none());
        assert!(ir.design.spatial_sketches[0]
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("alibre:sketch-name")));
        assert!(matches!(
            ir.design.features[0].definition.operation,
            FeatureOperation::SpatialSketch(_)
        ));
        assert_eq!(ir.design.spatial_sketch_entities.len(), 3);
        let EntityDefinition::Free(SpatialCurve::Bounded(line)) =
            &ir.design.spatial_sketch_entities[0].definition
        else {
            panic!("line");
        };
        assert_eq!(line.range.unwrap().endpoints(), [0.0, 40.0]);
        let cadmpeg_ir::geometry::InlineCurve::Line(carrier) = &line.carrier else {
            panic!("line carrier");
        };
        assert_eq!(
            carrier.origin().get(),
            cadmpeg_ir::math::Point3 {
                x: 10.0,
                y: 20.0,
                z: 30.0
            }
        );
        for (entity, expected_z) in ir.design.spatial_sketch_entities[1..]
            .iter()
            .zip([30.0, 70.0])
        {
            let EntityDefinition::Free(SpatialCurve::Point(at)) = &entity.definition else {
                panic!("point");
            };
            assert_eq!(
                at.get(),
                cadmpeg_ir::math::Point3 {
                    x: 10.0,
                    y: 20.0,
                    z: expected_z
                }
            );
        }
        let unknown = String::from_utf8(text.to_vec())
            .unwrap()
            .replace("LINEXYZ", "UNKNOWNXYZ")
            .replace(
                "CONSTRAINTCONTEXTXYZ((),())",
                "CONSTRAINTCONTEXTXYZ((#15),())",
            )
            .replace(
                "#14=DIRECTION($,(0.,0.,1.));",
                "#14=DIRECTION($,(0.,0.,1.)); #15=CONSTRAINTPAIRXYZ((),#7,99);",
            );
        let part = crate::part21::parse(&ctx, unknown.as_bytes()).unwrap();
        let history = crate::history::read(&part).unwrap().unwrap();
        assert!(history.losses.iter().any(|loss| loss.code
            == AlibreLossCode::HistorySpatialGeometryUnmapped.kind()
            && loss.message.contains("UNKNOWNXYZ")));
        assert!(history.losses.iter().any(|loss| loss.code
            == AlibreLossCode::HistorySpatialConstraintUnmapped.kind()
            && loss.message.contains("CONSTRAINTPAIRXYZ")));
        assert!(!history
            .losses
            .iter()
            .any(|loss| loss.code == AlibreLossCode::HistoryOperationUnmapped.kind()));
    }
}

/// The `subType` pair of the document profile of every corpus file: 1 in the
/// `AD_PRT` files, 2 in the `AD_ASM` files, and 4 in `smp_box.AD_SMP`.
#[test]
fn corpus_profile_subtype_follows_the_document_extension() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::container::{AlibreContainer, STEP_STREAM};

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let mut seen = std::collections::BTreeMap::<i64, usize>::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let expected = match path.extension().and_then(|ext| ext.to_str()) {
            Some("AD_PRT") => 1,
            Some("AD_ASM") => 2,
            Some("AD_SMP") => 4,
            _ => continue,
        };
        let bytes = std::fs::read(&path).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let stream = container.stream(&ctx, STEP_STREAM).unwrap();
        let part = crate::part21::parse(&ctx, stream.window()).unwrap();
        assert_eq!(
            crate::history::document_subtype(&part),
            Some(expected),
            "{}",
            path.display()
        );
        *seen.entry(expected).or_default() += 1;
    }
    assert_eq!(seen.keys().copied().collect::<Vec<_>>(), [1, 2, 4]);
}

#[test]
fn a_part_root_takes_its_kind_from_the_profile_subtype() {
    use cadmpeg_ir::products::ProductDefinitionKind;

    for (name, bytes) in [("box", BOX), ("smp_box", SMP_BOX), ("loft", LOFT)] {
        let result = decode(bytes);
        let root = result
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .unwrap();
        assert_eq!(root.kind, Some(ProductDefinitionKind::Part), "{name}");
    }
}

#[test]
fn a_profile_subtype_outside_1_2_and_4_names_no_kind() {
    use cadmpeg_ir::products::ProductDefinitionKind::{Assembly, Part};

    for (document_subtype, kind) in [
        (Some(1), Some(Part)),
        (Some(4), Some(Part)),
        (Some(2), Some(Assembly)),
        (Some(3), None),
        (None, None),
    ] {
        let history = crate::history::History {
            document_subtype,
            ..Default::default()
        };
        assert_eq!(history.document_kind(), kind);
    }
}

#[test]
fn corpus_extrusions_preserve_join_and_cut() {
    use cadmpeg_ir::design::options::Boolean;
    for (bytes, last) in [
        (
            super::T03A,
            Boolean::Apply {
                op: cadmpeg_ir::design::options::BooleanOp::Join,
                targets: Some(cadmpeg_ir::design::options::Targets::All),
            },
        ),
        (
            super::T04A,
            Boolean::Apply {
                op: cadmpeg_ir::design::options::BooleanOp::Cut,
                targets: Some(cadmpeg_ir::design::options::Targets::All),
            },
        ),
    ] {
        let result = decode(bytes);
        let actual: Vec<_> = timeline(result.ir())
            .into_iter()
            .filter_map(|f| match &f.definition.operation {
                FeatureOperation::Extrude(e) => Some(e.output.boolean.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            actual,
            vec![
                Some(Boolean::NewBody),
                Some(Boolean::Apply {
                    op: cadmpeg_ir::design::options::BooleanOp::Join,
                    targets: Some(cadmpeg_ir::design::options::Targets::All)
                }),
                Some(last)
            ]
        );
    }
}

#[test]
fn corpus_pair_constraints_use_documented_operand_classes() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::container::{AlibreContainer, STEP_STREAM};
    use crate::part21::Value;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let mut observed = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("AD_PRT" | "AD_ASM")
        ) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let stream = container.stream(&ctx, STEP_STREAM).unwrap();
        let part = crate::part21::parse(&ctx, stream.window()).unwrap();
        for pair in part
            .instances
            .values()
            .filter(|r| r.name == "CONSTRAINTPAIRUV")
        {
            let kind = pair.arg(2).and_then(Value::as_int).unwrap();
            let operands = pair.arg(0).and_then(Value::refs).unwrap();
            assert_eq!(operands.len(), 2, "{}", path.display());
            let mut classes = operands
                .iter()
                .map(|id| part.get(*id).unwrap().name.as_str())
                .collect::<Vec<_>>();
            classes.sort_unstable();
            assert!(
                matches!(
                    (kind, classes.as_slice()),
                    (2, ["REFERENCECIRCLEUV", "REFERENCEPOINTUV"])
                        | (4, ["REFERENCEAXISUV", "REFERENCEAXISUV"])
                        | (
                            6,
                            [
                                "REFERENCEAXISUV" | "REFERENCECIRCLEUV" | "REFERENCEPOINTUV",
                                "REFERENCEPOINTUV"
                            ]
                        )
                ),
                "{}: {kind} {classes:?}",
                path.display()
            );
            observed.insert((kind, classes.join("/")));
            if kind == 6 && classes[0] == "REFERENCECIRCLEUV" {
                let circle = operands
                    .iter()
                    .find_map(|id| part.of(*id, "REFERENCECIRCLEUV"))
                    .unwrap();
                let point = operands
                    .iter()
                    .find_map(|id| part.of(*id, "REFERENCEPOINTUV"))
                    .unwrap();
                let dependents =
                    |record: &crate::part21::Instance| record.arg(3).and_then(Value::refs).unwrap();
                let circle_owners = dependents(circle)
                    .into_iter()
                    .map(|id| {
                        part.get(id)
                            .unwrap()
                            .arg(0)
                            .and_then(Value::as_ref)
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                assert!(
                    dependents(point).into_iter().any(|id| {
                        let dependent = part.get(id).unwrap();
                        dependent
                            .arg(0)
                            .and_then(Value::as_ref)
                            .is_some_and(|owner| circle_owners.contains(&owner))
                            && matches!(dependent.arg(1).and_then(Value::as_int), Some(2 | 3))
                    }),
                    "{}: arc endpoint ownership",
                    path.display()
                );
            }
        }
        ctx.finish_session().unwrap();
    }
    assert_eq!(observed.len(), 5);
}

#[test]
fn variable_fillet_start_names_the_input_corner_on_the_sketch_plane_cap() {
    // The start vertex is a corner of the fillet's input body (the extrusion before the fillet), where the two
    // side faces beside the edge meet the sketch-plane cap. The fillet consumes that corner, so the name is
    // anchored at the input state and is not expected among the vertices of the finished body.
    for (file, bytes) in super::specimens().into_iter().filter(|(file, _)| {
        matches!(
            *file,
            "P04d" | "P04e" | "varfillet_forward" | "varfillet_reversed"
        )
    }) {
        let result = decode(bytes);
        let ir = result.ir();
        let FeatureOperation::Fillet(fillet) = operation(ir, "VarFillet3") else {
            panic!("{file}: fillet");
        };
        let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
            panic!("{file}: one edge set");
        };
        let Some(FilletSize::Variable(stations)) = &section.size else {
            panic!("{file}: variable radius");
        };
        let start = cadmpeg_core::serde_erase::json::to_value(
            stations.chain_start.as_ref().expect("chain start"),
        )
        .unwrap();
        assert_eq!(
            start["at"]["kind"], "input",
            "{file}: anchored at the input state"
        );
        let picks = start["picks"]["value"].as_array().expect("named picks");
        assert_eq!(picks.len(), 1, "{file}: one pick");
        let name = &picks[0]["target"]["value"];
        assert_eq!(
            name["kind"], "meeting",
            "{file}: a vertex name, not an edge name"
        );
        assert!(
            name["value"].get("index").is_none(),
            "{file}: unique meeting"
        );
        let faces = name["value"]["faces"].as_array().expect("faces");
        assert_eq!(faces.len(), 3, "{file}: three faces");
        let feature = &faces[0]["value"]["feature"];
        let mut roles: Vec<&str> = faces
            .iter()
            .map(|face| {
                assert_eq!(face["kind"], "generated", "{file}: generated face");
                assert_eq!(
                    &face["value"]["feature"], feature,
                    "{file}: faces of one feature"
                );
                face["value"]["role"]["kind"].as_str().unwrap()
            })
            .collect();
        roles.sort_unstable();
        assert_eq!(
            roles,
            ["side", "side", "start"],
            "{file}: two sides and the sketch-plane cap"
        );
        assert!(
            !has_loss(
                &result,
                AlibreLossCode::HistoryVariableFilletDirectionAssumed
            ),
            "{file}: no direction loss"
        );
    }
}

#[test]
fn primary_length_unit_agrees_with_dimension_format() {
    let result = decode(BOX);
    let units = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find_map(|definition| definition.units.as_ref())
        .unwrap();
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::In);
    assert_eq!(
        units.angle,
        Some(cadmpeg_ir::design::units::UnitSymbol::Deg)
    );
    assert!(result
        .ir()
        .design
        .parameters
        .iter()
        .all(|parameter| parameter.unit.is_none()));
}
