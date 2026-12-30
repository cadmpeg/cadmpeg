// SPDX-License-Identifier: Apache-2.0
//! The picked-entity rules on the fixture cube's current state: the fixture's
//! extrude takes each operation in turn, its picks resolved to cube entities.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;

use super::super::fixture::apart;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::body::Graft;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Corner, EdgeSetback, Fillet, FilletSection,
    FilletSet, FilletSize, Setbacks, Stations,
};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, BendSpec, Convert, ConvertBend, ConvertFrom, Flange, FlangeWidth, SheetMetal,
    SheetMetalKind, StampForm, StampOutline, VertexBend,
};
use cadmpeg_ir::design::ops::surface::{
    Extend, ExtendLimit, ImplicitSection, ImplicitSweep, Patch, PatchBounds, PatchEdge, Unsew,
};
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, Revolve, SpineLimits, Sweep, SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, CornerRound, SectionCondition, SheetOutput, SolidOutput, Support, Thickness,
    ThinWall, WallSide,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, SetSelection};
use cadmpeg_ir::design::selection::{MemberOrder, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, NonNegativeLength, PositiveLength};
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier};
use cadmpeg_ir::transform::Transform;

fn pick(key: u32, entity: EntityRef) -> Picked {
    Picked {
        resolved: Some(vec![entity]),
        ..Picked::new(PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            feature: cadmpeg_ir::test_support::design::feature("extrude"),
            role: None,
            generator: None,
            index: Some(key),
        }))
    }
}

fn current<O: MemberOrder>(entities: Vec<EntityRef>) -> Selection<O> {
    let picks = entities
        .into_iter()
        .enumerate()
        .map(|(key, entity)| pick(u32::try_from(key).unwrap(), entity))
        .collect();
    Selection::new(Anchor::Current, Picks::Named(Members::new(picks).unwrap()))
}

fn face(ir: &CadIr, index: usize) -> EntityRef {
    EntityRef::Face(ir.geometry.faces[index].id.clone())
}

fn edge(ir: &CadIr, index: usize) -> EntityRef {
    EntityRef::Edge(ir.geometry.edges[index].id.clone())
}

fn body(ir: &CadIr) -> EntityRef {
    EntityRef::Body(ir.geometry.bodies[0].id.clone())
}

fn point(x: f64, y: f64, z: f64) -> Construction<kinds::Point> {
    Construction::new(Vec::new(), FinitePoint3::new(Point3::new(x, y, z)))
}

fn positive(value: f64) -> Dimension<PositiveLength> {
    Dimension::Literal(PositiveLength::new(value).unwrap())
}

fn nonnegative(value: f64) -> Dimension<NonNegativeLength> {
    Dimension::Literal(NonNegativeLength::new(value).unwrap())
}

fn sheet(kind: SheetMetalKind) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal::new(kind)))
}

fn with(ir: &mut CadIr, make: impl FnOnce(&CadIr) -> FeatureOperation) {
    let operation = make(ir);
    ir.design.features[0].definition.operation = operation;
}

#[track_caller]
fn assert_rule_splits(
    ir: &mut CadIr,
    rule: &str,
    admitted: impl FnOnce(&CadIr) -> FeatureOperation,
    refused: impl FnOnce(&CadIr) -> FeatureOperation,
) {
    with(ir, admitted);
    assert!(ruled(ir, rule).is_empty());
    with(ir, refused);
    assert_eq!(ruled(ir, rule).len(), 1);
}

fn place(ir: &CadIr, vertex: &VertexId) -> Point3 {
    let point = &ir
        .geometry
        .vertices
        .iter()
        .find(|record| record.id == *vertex)
        .unwrap()
        .point;
    let point = ir.geometry.points.iter().find(|record| record.id == *point);
    point.unwrap().position().get()
}

fn height(ir: &CadIr, vertex: &VertexId) -> f64 {
    place(ir, vertex).z
}

fn bottom_edges(ir: &CadIr) -> Vec<usize> {
    level_edges(ir, 0.0)
}

fn level_edges(ir: &CadIr, z: f64) -> Vec<usize> {
    let edges = ir.geometry.edges.iter().enumerate();
    edges
        .filter(|(_, edge)| edge.vertices().all(|end| height(ir, end) == z))
        .map(|(index, _)| index)
        .collect()
}

fn bottom(ir: &CadIr) -> usize {
    level(ir, 0.0)
}

fn level(ir: &CadIr, z: f64) -> usize {
    let edges: BTreeSet<_> = level_edges(ir, z)
        .into_iter()
        .map(|index| &ir.geometry.edges[index].id)
        .collect();
    let record = ir
        .geometry
        .loops
        .iter()
        .find(|record| {
            ir.geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.owner_loop == record.id)
                .all(|coedge| edges.contains(&coedge.edge))
        })
        .unwrap();
    let mut faces = ir.geometry.faces.iter();
    faces.position(|face| face.id == record.face).unwrap()
}

fn set_surface(ir: &mut CadIr, index: usize, geometry: SolvedSurfaceGeometry) {
    let surface = ir.geometry.faces[index].surface.clone();
    let record = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|record| record.id == surface)
        .unwrap();
    record.geometry = SurfaceGeometry::Solved(geometry);
}

fn curve_bottom(ir: &mut CadIr) {
    let cylinder = CylinderSurface::try_new(
        Point3::new(5.0, 5.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    set_surface(ir, bottom(ir), SolvedSurfaceGeometry::Cylinder(cylinder));
}

fn sphere_face(ir: &mut CadIr, index: usize, radius: f64) {
    let sphere = SphereSurface::try_new(
        Point3::new(5.0, 5.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .unwrap();
    set_surface(ir, index, SolvedSurfaceGeometry::Sphere(sphere));
}

fn set_kind(ir: &mut CadIr, kind: BodyKind) {
    ir.geometry.bodies[0].kind = kind;
}

fn ruled(ir: &CadIr, rule: &str) -> Vec<String> {
    super::super::fixture::design_rule_findings(ir, rule, None)
        .into_iter()
        .map(|finding| finding.message)
        .collect()
}

fn corner(ir: &CadIr) -> (EntityRef, Vec<usize>) {
    let vertex = ir.geometry.edges[0].start().unwrap().clone();
    let edges = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| edge.vertices().any(|end| *end == vertex))
        .map(|(index, _)| index)
        .collect();
    (EntityRef::Vertex(vertex), edges)
}

#[test]
fn a_fixed_face_is_planar_and_a_bend_pick_is_not() {
    let unfold = |ir: &CadIr| {
        sheet(SheetMetalKind::Unfold {
            fixed: Some(current(vec![face(ir, bottom(ir))])),
            bends: Some(BendSet::Selected(current(vec![face(ir, bottom(ir))]))),
        })
    };
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, unfold);
    assert!(ruled(&ir, "design.picked-face-not-planar").is_empty());
    assert_eq!(ruled(&ir, "design.bend-pick-planar-face").len(), 1);
    curve_bottom(&mut ir);
    assert_eq!(ruled(&ir, "design.picked-face-not-planar").len(), 1);
    assert!(ruled(&ir, "design.bend-pick-planar-face").is_empty());
}

fn hole(ir: &CadIr, z: f64) -> FeatureOperation {
    bore(ir, point(5.0, 5.0, z))
}

fn bore(ir: &CadIr, center: Construction<kinds::Point>) -> FeatureOperation {
    sheet(SheetMetalKind::ExtrudedHole {
        bore: StampOutline::Circle {
            center,
            diameter: Some(positive(2.0)),
        },
        entry: Some(current(vec![face(ir, bottom(ir))])),
        height: Some(positive(1.0)),
        root_fillet: None,
        rule: None,
    })
}

#[test]
fn a_circle_outline_center_lies_on_the_entry_plane() {
    let rule = "design.circle-outline-center-off-entry-plane";
    let mut ir = cadmpeg_ir::test_support::design::document();
    assert_rule_splits(&mut ir, rule, |ir| hole(ir, 0.0), |ir| hole(ir, 1.0));
}

#[test]
fn a_circle_outline_center_is_read_in_its_entry_face_s_frame() {
    let rule = "design.circle-outline-center-off-entry-plane";
    let mut ir = cadmpeg_ir::test_support::design::document();
    turn_body(&mut ir);
    assert_rule_splits(&mut ir, rule, |ir| hole(ir, 100.0), |ir| hole(ir, 0.0));
}

fn rib(ir: &CadIr, x: f64) -> FeatureOperation {
    sheet(SheetMetalKind::Stamp {
        entry: None,
        form: StampForm::StiffeningRib {
            bend: current(vec![face(ir, bottom(ir))]),
            at: point(x, 5.0, 3.0),
            length: Some(positive(1.0)),
            bottom_radius: Some(positive(1.0)),
            wall_angle: Some(Dimension::Literal(Angle::new(0.5).unwrap())),
            rim_radius: Some(positive(1.0)),
        },
        rule: None,
    })
}

#[test]
fn a_stiffening_rib_point_lies_on_its_bend_face() {
    let rule = "design.stiffening-rib-point-off-bend";
    let mut ir = cadmpeg_ir::test_support::design::document();
    curve_bottom(&mut ir);
    with(&mut ir, |ir| rib(ir, 10.0));
    assert!(ruled(&ir, rule).is_empty());
    assert!(ruled(&ir, "design.bend-pick-planar-face").is_empty());
    with(&mut ir, |ir| rib(ir, 5.0));
    assert_eq!(ruled(&ir, rule).len(), 1);
}

#[test]
fn a_stiffening_rib_point_is_read_in_its_bend_face_s_frame() {
    let rule = "design.stiffening-rib-point-off-bend";
    let mut ir = cadmpeg_ir::test_support::design::document();
    curve_bottom(&mut ir);
    turn_body(&mut ir);
    assert_rule_splits(&mut ir, rule, |ir| rib(ir, 3.0), |ir| rib(ir, 10.0));
}

#[test]
fn a_graft_picks_a_solid_body_and_a_sheet() {
    let graft = |ir: &CadIr| {
        FeatureOperation::Graft(Box::new(Graft::new(
            current(vec![body(ir)]),
            current(vec![body(ir)]),
        )))
    };
    let rule = "design.graft-pick-body-wrong-kind";
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, graft);
    let messages = ruled(&ir, rule);
    assert!(
        matches!(messages.as_slice(), [message] if message.starts_with("Graft.sheet")),
        "{messages:?}"
    );
    set_kind(&mut ir, BodyKind::Sheet);
    let messages = ruled(&ir, rule);
    assert!(
        matches!(messages.as_slice(), [message] if message.starts_with("Graft.body")),
        "{messages:?}"
    );
}

#[test]
fn unsew_edges_divide_one_sheet_in_two() {
    let unsew = |ir: &CadIr, edges: &[usize]| {
        FeatureOperation::Unsew(Box::new(Unsew::new(current(
            edges.iter().map(|index| edge(ir, *index)).collect(),
        ))))
    };
    let shared = "design.unsew-edge-not-shared-sheet";
    let divide = "design.unsew-edges-do-not-divide-sheet";
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, |ir| unsew(ir, &[0]));
    assert_eq!(ruled(&ir, shared).len(), 1);
    set_kind(&mut ir, BodyKind::Sheet);
    assert!(ruled(&ir, shared).is_empty());
    assert_eq!(ruled(&ir, divide).len(), 1);
    with(&mut ir, |ir| unsew(ir, &bottom_edges(ir)));
    assert!(ruled(&ir, shared).is_empty());
    assert!(ruled(&ir, divide).is_empty());
}

fn controls(corners: Vec<Corner>) -> BlendControls {
    BlendControls {
        corners,
        ..BlendControls::new()
    }
}

fn chamfer(sets: Vec<ChamferSet>, corners: Vec<Corner>) -> FeatureOperation {
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets,
        ..Chamfer::new(controls(corners))
    }))
}

fn setbacks(ir: &CadIr, edges: &[usize]) -> Vec<EdgeSetback> {
    edges
        .iter()
        .map(|index| EdgeSetback {
            distance: Some(nonnegative(1.0)),
            ..EdgeSetback::new(current(vec![edge(ir, *index)]))
        })
        .collect()
}

#[test]
fn a_corner_setback_edge_ends_at_the_corner_vertex() {
    let corner_at = |ir: &CadIr, edges: &[usize]| {
        let (vertex, _) = corner(ir);
        chamfer(
            Vec::new(),
            vec![Corner {
                setbacks: Some(Setbacks::PerEdge(setbacks(ir, edges))),
                ..Corner::new(current(vec![vertex]))
            }],
        )
    };
    let rule = "design.edge-setback-edge-not-incident";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let (_, at) = corner(&ir);
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| corner_at(ir, &at),
        |ir| corner_at(ir, &[at[0], apart(ir)]),
    );
}

#[test]
fn a_vertex_chamfer_edges_meet_at_one_vertex() {
    let vertex_chamfer = |ir: &CadIr, edges: &[usize]| {
        let set = ChamferSet {
            size: Some(ChamferSize::Vertex(setbacks(ir, edges))),
            ..ChamferSet::new(current(vec![edge(ir, edges[0])]))
        };
        chamfer(vec![set], Vec::new())
    };
    let rule = "design.chamfer-vertex-edges-meet-no-vertex";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let (_, at) = corner(&ir);
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| vertex_chamfer(ir, &at),
        |ir| vertex_chamfer(ir, &[at[0], at[1], apart(ir)]),
    );
}

fn flange(ir: &CadIr, second: f64) -> FeatureOperation {
    sheet(SheetMetalKind::Flange(Flange {
        width: Some(FlangeWidth::FromEnds {
            first: Some(nonnegative(4.0)),
            second: Some(nonnegative(second)),
        }),
        ..Flange::new(current(vec![edge(ir, 0)]), bend())
    }))
}

#[test]
fn flange_setbacks_from_the_ends_fit_the_edge() {
    let rule = "design.from-ends-setbacks-exceed-edge";
    let mut ir = cadmpeg_ir::test_support::design::document();
    assert_rule_splits(&mut ir, rule, |ir| flange(ir, 6.0), |ir| flange(ir, 7.0));
}

#[test]
fn flange_setbacks_fit_the_edge_of_a_placed_body() {
    let rule = "design.from-ends-setbacks-exceed-edge";
    let mut ir = cadmpeg_ir::test_support::design::document();
    turn_body(&mut ir);
    assert_rule_splits(&mut ir, rule, |ir| flange(ir, 6.0), |ir| flange(ir, 7.0));
}

fn bend() -> BendSpec {
    BendSpec::new()
}

#[test]
fn a_convert_bend_face_is_a_cylindrical_face_of_the_solid() {
    let convert = |ir: &CadIr| {
        sheet(SheetMetalKind::Convert(Convert {
            thickness: Some(positive(1.0)),
            ..Convert::new(
                current(vec![body(ir)]),
                current(vec![face(ir, (bottom(ir) + 1) % 6)]),
                ConvertFrom::Faces {
                    side: None,
                    bends: vec![ConvertBend::Face {
                        face: current(vec![face(ir, bottom(ir))]),
                    }],
                },
                bend(),
            )
        }))
    };
    let rule = "design.convert-bend-face-not-cylindrical";
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, convert);
    assert_eq!(ruled(&ir, rule).len(), 1);
    assert!(ruled(&ir, "design.convert-pick-outside-solid").is_empty());
    curve_bottom(&mut ir);
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_pick_without_resolved_entities_or_a_matching_name_is_not_judged() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let mut fixed: SetSelection = current(vec![face(&ir, bottom(&ir))]);
    if let Picks::Named(members) = &mut fixed.picks {
        let mut picks = members.as_slice().to_vec();
        picks[0].resolved = None;
        *members = Members::new(picks).unwrap();
    }
    with(&mut ir, |_| {
        sheet(SheetMetalKind::FlatPattern { fixed: Some(fixed) })
    });
    curve_bottom(&mut ir);
    assert!(ruled(&ir, "design.picked-face-not-planar").is_empty());
}

fn edges(ir: &CadIr, edges: &[usize]) -> Vec<EntityRef> {
    edges.iter().map(|index| edge(ir, *index)).collect()
}

fn meeting(ir: &CadIr, edges: &[usize], degree: usize) -> EntityRef {
    let mut degrees = BTreeMap::new();
    for index in edges {
        for end in ir.geometry.edges[*index].vertices() {
            *degrees.entry(end.clone()).or_insert(0) += 1;
        }
    }
    let (vertex, _) = degrees
        .into_iter()
        .find(|(_, count)| *count == degree)
        .unwrap();
    EntityRef::Vertex(vertex)
}

fn round_edge(ir: &mut CadIr, index: usize) {
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) =
        ir.geometry.edges[index].carrier.clone()
    else {
        panic!("the fixture's edges lie on curves")
    };
    let circle = CircleCurve::try_new(
        Point3::new(5.0, 5.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    let record = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == curve);
    record.unwrap().geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
}

fn place_round_edge(ir: &mut CadIr, index: usize) {
    round_edge(ir, index);
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) =
        ir.geometry.edges[index].carrier.clone()
    else {
        panic!("the fixture's edges lie on curves");
    };
    let record = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == curve)
        .unwrap();
    let CurveGeometry::Solved(basis) = record.geometry.clone() else {
        panic!("a solved carrier");
    };
    record.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(
            Box::new(basis),
            Transform::affine([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap(),
        )
        .unwrap(),
    ));
}

fn free_edge(ir: &mut CadIr, index: usize) {
    let edge = &ir.geometry.edges[index];
    let ends: Vec<Point3> = edge.vertices().map(|end| place(ir, end)).collect();
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) = edge.carrier.clone() else {
        panic!("the fixture's edges lie on curves")
    };
    let nurbs = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::from_lanes(ends, None).unwrap(),
        false,
    )
    .unwrap();
    let record = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == curve);
    record.unwrap().geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
}

fn place_body(ir: &mut CadIr, rows: [[f64; 4]; 3]) {
    ir.geometry.bodies[0].transform = Some(Transform::affine(rows).unwrap());
}

fn turn_body(ir: &mut CadIr) {
    place_body(
        ir,
        [
            [0.0, -1.0, 0.0, 3.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 100.0],
        ],
    );
}

#[test]
fn a_contour_flange_profile_is_one_open_chain_bent_where_two_pieces_meet() {
    let contour = |ir: &CadIr, profile: &[usize], at: EntityRef| {
        sheet(SheetMetalKind::ContourFlange {
            profile: current(edges(ir, profile)),
            edges: None,
            width: None,
            extent: None,
            thickness: None,
            bend: bend(),
            vertex_bends: vec![VertexBend {
                radius: Some(nonnegative(1.0)),
                ..VertexBend::new(current(vec![at]))
            }],
            rule: None,
        })
    };
    let open = "design.contour-flange-profile-not-open-chain";
    let joint = "design.vertex-bend-not-chain-joint";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    let three = &around[..3];
    with(&mut ir, |ir| contour(ir, three, meeting(ir, three, 2)));
    assert!(ruled(&ir, open).is_empty());
    assert!(ruled(&ir, joint).is_empty());
    with(&mut ir, |ir| contour(ir, three, meeting(ir, three, 1)));
    assert!(ruled(&ir, open).is_empty());
    assert_eq!(ruled(&ir, joint).len(), 1);
    with(&mut ir, |ir| contour(ir, &around, meeting(ir, &around, 2)));
    assert_eq!(ruled(&ir, open).len(), 1);
    assert!(ruled(&ir, joint).is_empty());
}

#[test]
fn a_variable_fillet_chain_starts_at_an_end_of_its_chain() {
    let fillet = |ir: &CadIr, chain: &[usize], start: EntityRef| {
        let stations = Stations {
            chain_start: Some(current(vec![start])),
            ..Stations::new()
        };
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: current(edges(ir, chain)),
                section: FilletSection {
                    size: Some(FilletSize::Variable(stations)),
                    ..FilletSection::new()
                },
                spine: None,
                hold: [None, None],
            }],
            ..Fillet::new(controls(Vec::new()))
        }))
    };
    let rule = "design.chain-start-not-chain-end";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    let three = &around[..3];
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| fillet(ir, three, meeting(ir, three, 1)),
        |ir| fillet(ir, three, meeting(ir, three, 2)),
    );
    with(&mut ir, |ir| fillet(ir, &around, meeting(ir, &around, 2)));
    assert!(ruled(&ir, rule).is_empty());
}

fn patch(outer: Vec<PatchEdge>) -> FeatureOperation {
    FeatureOperation::Patch(Box::new(Patch::new(
        PatchBounds::Loops {
            outer,
            inner: Vec::new(),
        },
        SheetOutput::new(),
    )))
}

#[test]
fn a_patch_support_face_meets_its_boundary_curve() {
    let supported = |ir: &CadIr, curve: usize, face_index: usize| {
        patch(vec![PatchEdge {
            condition: Some(SectionCondition::Tangent {
                support: Some(Support::Faces(current(vec![face(ir, face_index)]))),
                weight: None,
                flip: None,
            }),
            ..PatchEdge::new(current(vec![edge(ir, curve)]))
        }])
    };
    let rule = "design.patch-support-face-off-curve";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let top = level_edges(&ir, 10.0)[0];
    with(&mut ir, |ir| supported(ir, bottom_edges(ir)[0], bottom(ir)));
    assert!(ruled(&ir, rule).is_empty());
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| supported(ir, top, level(ir, 10.0)),
        |ir| supported(ir, top, bottom(ir)),
    );
    round_edge(&mut ir, top);
    assert!(ruled(&ir, rule).is_empty());
}

fn top_on_floor() -> (CadIr, usize) {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let top = level_edges(&ir, 10.0)[0];
    let floor = bottom(&ir);
    with(&mut ir, |ir| {
        patch(vec![PatchEdge {
            condition: Some(SectionCondition::Tangent {
                support: Some(Support::Faces(current(vec![face(ir, floor)]))),
                weight: None,
                flip: None,
            }),
            ..PatchEdge::new(current(vec![edge(ir, top)]))
        }])
    });
    (ir, floor)
}

#[test]
fn a_patch_support_on_a_sphere_meets_its_boundary_curve() {
    let rule = "design.patch-support-face-off-curve";
    let (mut ir, floor) = top_on_floor();
    sphere_face(&mut ir, floor, 50.0_f64.sqrt());
    assert!(ruled(&ir, rule).is_empty());
    sphere_face(&mut ir, floor, 1.0);
    assert_eq!(ruled(&ir, rule).len(), 1);
    sphere_face(&mut ir, floor, 10.0);
    assert_eq!(ruled(&ir, rule).len(), 1);
}

#[test]
fn a_natural_extend_picks_whole_face_loops() {
    let extend = |ir: &CadIr, picked: &[usize]| {
        FeatureOperation::Extend(Box::new(Extend {
            limit: Some(ExtendLimit::Natural),
            ..Extend::new(current(edges(ir, picked)))
        }))
    };
    let rule = "design.natural-extend-edge-not-loop";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    with(&mut ir, |ir| extend(ir, &around));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| extend(ir, &around[..3]));
    assert_eq!(ruled(&ir, rule).len(), 3);
}

#[test]
fn a_patch_loop_is_one_closed_chain() {
    let looped = |ir: &CadIr, outer: &[usize]| {
        let outer = outer
            .iter()
            .map(|index| PatchEdge::new(current(vec![edge(ir, *index)])));
        patch(outer.collect())
    };
    let rule = "design.patch-loop-not-closed-chain";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| looped(ir, &around),
        |ir| looped(ir, &around[..3]),
    );
}

#[test]
fn a_guide_path_is_one_connected_chain() {
    let loft = |ir: &CadIr, path: &[usize]| {
        FeatureOperation::Loft(Box::new(Loft {
            guides: vec![Guide::new(current(edges(ir, path)))],
            ..Loft::new(LoftShape::new(), SolidOutput::new())
        }))
    };
    let rule = "design.path-picks-not-one-chain";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    let (_, star) = corner(&ir);
    with(&mut ir, |ir| loft(ir, &around[..3]));
    assert!(ruled(&ir, rule).is_empty());
    assert_rule_splits(&mut ir, rule, |ir| loft(ir, &around), |ir| loft(ir, &star));
    with(&mut ir, |ir| loft(ir, &[0, apart(ir)]));
    assert_eq!(ruled(&ir, rule).len(), 1);

    with(&mut ir, |ir| loft(ir, &[]));
    assert!(ruled(&ir, rule).is_empty());
    let FeatureOperation::Loft(loft) = &mut ir.design.features[0].definition.operation else {
        panic!("a loft");
    };
    loft.guides[0].path.picks = Picks::Unread;
    assert!(ruled(&ir, rule).is_empty());

    let face_selection = current(vec![face(&ir, 0)]);
    let FeatureOperation::Loft(loft) = &mut ir.design.features[0].definition.operation else {
        panic!("a loft");
    };
    loft.guides[0].path = face_selection;
    assert!(ruled(&ir, rule).is_empty());

    let mut contextual: Vec<_> = star
        .iter()
        .enumerate()
        .map(|(key, index)| pick(u32::try_from(key).unwrap(), edge(&ir, *index)))
        .collect();
    contextual[0].context = Some(cadmpeg_ir::design::selection::PickContext::Occurrence(
        cadmpeg_ir::design::selection::OccurrencePath(Vec::new()),
    ));
    let FeatureOperation::Loft(loft) = &mut ir.design.features[0].definition.operation else {
        panic!("a loft");
    };
    loft.guides[0].path = Selection::new(
        Anchor::Current,
        Picks::Named(Members::new(contextual).unwrap()),
    );
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_thin_wall_side_and_corners_fit_whether_its_profile_closes() {
    let revolve = |ir: &CadIr, profile: &[usize], side: WallSide, corners: Option<CornerRound>| {
        let wall = ThinWall {
            corner_round: corners,
            ..ThinWall::new(Thickness::OneSide {
                value: Some(positive(1.0)),
                side: Some(side),
            })
        };
        FeatureOperation::Revolve(Box::new(Revolve::new(
            current(edges(ir, profile)),
            SolidOutput {
                body: Some(BodyForm::Thin(wall)),
                ..SolidOutput::new()
            },
        )))
    };
    let side = "design.wall-side-profile-closure";
    let closed = "design.corner-round-closed-profile";
    let lines = "design.round-corner-profile-not-lines";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    let three = &around[..3];
    with(&mut ir, |ir| revolve(ir, &around, WallSide::Inside, None));
    assert!(ruled(&ir, side).is_empty());
    with(&mut ir, |ir| revolve(ir, &around, WallSide::Left, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |ir| revolve(ir, three, WallSide::Outside, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    let sharp = Some(CornerRound::Sharp);
    with(&mut ir, |ir| {
        revolve(ir, &around, WallSide::Inside, sharp.clone())
    });
    assert_eq!(ruled(&ir, closed).len(), 1);
    with(&mut ir, |ir| revolve(ir, three, WallSide::Left, sharp));
    assert!(ruled(&ir, closed).is_empty());
    assert!(ruled(&ir, side).is_empty());
    let round = Some(CornerRound::Round(positive(1.0)));
    with(&mut ir, |ir| revolve(ir, three, WallSide::Left, round));
    assert!(ruled(&ir, lines).is_empty());
    round_edge(&mut ir, three[0]);
    let found = ruled(&ir, lines);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("picks edge "), "{found:?}");
}

#[test]
fn a_round_corner_refuses_a_placed_conic() {
    let lines = "design.round-corner-profile-not-lines";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = &bottom_edges(&ir)[..3];
    let round = Some(CornerRound::Round(positive(1.0)));
    with(&mut ir, |ir| {
        let wall = ThinWall {
            corner_round: round,
            ..ThinWall::new(Thickness::OneSide {
                value: Some(positive(1.0)),
                side: Some(WallSide::Left),
            })
        };
        FeatureOperation::Revolve(Box::new(Revolve::new(
            current(edges(ir, three)),
            SolidOutput {
                body: Some(BodyForm::Thin(wall)),
                ..SolidOutput::new()
            },
        )))
    });
    assert!(ruled(&ir, lines).is_empty());
    place_round_edge(&mut ir, three[0]);
    let found = ruled(&ir, lines);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_round_corner_refuses_a_curved_nurbs_edge() {
    let lines = "design.round-corner-profile-not-lines";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = &bottom_edges(&ir)[..3];
    let edge_id = &ir.geometry.edges[three[0]];
    let (EdgeCarrier::Curve(curve_id) | EdgeCarrier::Bounded(curve_id, _)) = &edge_id.carrier
    else {
        panic!("expected curve carrier");
    };
    let curve_id = curve_id.clone();
    let nurbs = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(5.0, 5.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|c| c.id == curve_id)
        .unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
    let round = Some(CornerRound::Round(positive(1.0)));
    with(&mut ir, |ir| {
        let wall = ThinWall {
            corner_round: round,
            ..ThinWall::new(Thickness::OneSide {
                value: Some(positive(1.0)),
                side: Some(WallSide::Left),
            })
        };
        FeatureOperation::Revolve(Box::new(Revolve::new(
            current(edges(ir, three)),
            SolidOutput {
                body: Some(BodyForm::Thin(wall)),
                ..SolidOutput::new()
            },
        )))
    });
    let found = ruled(&ir, lines);
    assert_eq!(
        found.len(),
        1,
        "expected curved NURBS edge to be refused: {found:?}"
    );
}

fn spine_sweep(ir: &CadIr, path: &[usize], start: EntityRef) -> FeatureOperation {
    FeatureOperation::Sweep(Box::new(Sweep::new(
        SweepSection::Profile(current(vec![face(ir, bottom(ir))])),
        current(edges(ir, path)),
        SweepControls::new(),
        SpineLimits {
            start: Some(current(vec![start])),
            ..SpineLimits::new()
        },
        SolidOutput::new(),
    )))
}

#[test]
fn a_spine_limit_lies_on_the_spine() {
    let rule = "design.spine-limit-off-spine";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = bottom_edges(&ir);
    let three = &around[..3];
    let raised = ir.geometry.edges[level_edges(&ir, 10.0)[0]]
        .start()
        .unwrap()
        .clone();
    with(&mut ir, |ir| spine_sweep(ir, three, meeting(ir, three, 1)));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| spine_sweep(ir, three, face(ir, bottom(ir))));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| {
        spine_sweep(ir, three, face(ir, level(ir, 10.0)))
    });
    assert_eq!(ruled(&ir, rule).len(), 1);
    with(&mut ir, |ir| {
        spine_sweep(ir, three, EntityRef::Vertex(raised))
    });
    assert_eq!(ruled(&ir, rule).len(), 1);
}

#[test]
fn a_spine_limit_lies_on_a_free_form_or_placed_spine() {
    let rule = "design.spine-limit-off-spine";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = bottom_edges(&ir)[..3].to_vec();
    let raised = ir.geometry.edges[level_edges(&ir, 10.0)[0]]
        .start()
        .unwrap()
        .clone();
    for &index in &three {
        free_edge(&mut ir, index);
    }
    with(&mut ir, |ir| spine_sweep(ir, &three, face(ir, bottom(ir))));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| {
        spine_sweep(ir, &three, face(ir, level(ir, 10.0)))
    });
    assert_eq!(ruled(&ir, rule).len(), 1);
    place_body(
        &mut ir,
        [
            [0.0, -1.0, 0.0, 3.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 100.0],
        ],
    );
    assert_eq!(ruled(&ir, rule).len(), 1);
    with(&mut ir, |ir| {
        spine_sweep(ir, &three, EntityRef::Vertex(raised))
    });
    assert_eq!(ruled(&ir, rule).len(), 1);
    place_body(
        &mut ir,
        [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ],
    );
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_spine_limit_resolves_to_a_point_or_a_plane() {
    let rule = "design.spine-limit-resolves-no-point-or-plane";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = bottom_edges(&ir)[..3].to_vec();
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| spine_sweep(ir, &three, face(ir, bottom(ir))),
        |ir| spine_sweep(ir, &three, edge(ir, three[0])),
    );
    with(&mut ir, |ir| spine_sweep(ir, &three, body(ir)));
    assert_eq!(ruled(&ir, rule).len(), 1);
    with(&mut ir, |ir| spine_sweep(ir, &three, face(ir, bottom(ir))));
    curve_bottom(&mut ir);
    assert_eq!(ruled(&ir, rule).len(), 1);
}

#[test]
fn a_curved_spine_limit_off_the_spine_is_reported_once() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = bottom_edges(&ir)[..3].to_vec();
    let top = level(&ir, 10.0);
    with(&mut ir, |ir| spine_sweep(ir, &three, face(ir, top)));
    sphere_face(&mut ir, top, 1.0);
    let resolves = "design.spine-limit-resolves-no-point-or-plane";
    assert_eq!(ruled(&ir, resolves).len(), 1);
    assert!(ruled(&ir, "design.spine-limit-off-spine").is_empty());
}

#[test]
fn a_spine_limit_without_a_spine_resolves_to_a_point_or_a_plane() {
    let spineless = |start: EntityRef| {
        FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep::new(
            ImplicitSection::Native(NonBlankString::new("section").unwrap()),
            SpineLimits {
                start: Some(current(vec![start])),
                ..SpineLimits::new()
            },
            SolidOutput::new(),
        )))
    };
    let rule = "design.spine-limit-resolves-no-point-or-plane";
    let mut ir = cadmpeg_ir::test_support::design::document();
    assert_rule_splits(
        &mut ir,
        rule,
        |ir| spineless(face(ir, bottom(ir))),
        |ir| spineless(edge(ir, 0)),
    );
}

#[test]
fn a_spine_limit_pick_of_a_stated_kind_leaves_the_target_s_other_picks_judged() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let three = bottom_edges(&ir)[..3].to_vec();
    with(&mut ir, |ir| {
        let mut stated = pick(1, edge(ir, three[0]));
        stated.target = PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Edge,
            feature: cadmpeg_ir::test_support::design::feature("extrude"),
            role: None,
            generator: None,
            index: Some(1),
        });
        let mut operation = spine_sweep(ir, &three, face(ir, bottom(ir)));
        let FeatureOperation::Sweep(sweep) = &mut operation else {
            panic!("spine_sweep builds a sweep")
        };
        sweep.limits.start = Some(Selection::new(
            Anchor::Current,
            Picks::Named(Members::new(vec![stated, pick(0, edge(ir, three[1]))]).unwrap()),
        ));
        operation
    });
    assert_eq!(
        ruled(&ir, "design.spine-limit-picks-no-point-or-plane").len(),
        1
    );
    let resolves = ruled(&ir, "design.spine-limit-resolves-no-point-or-plane");
    assert_eq!(resolves.len(), 1);
    assert!(resolves[0].contains(ir.geometry.edges[three[1]].id.as_str()));
}

mod frames;
mod operands;
mod ribs;
mod separation;
mod sketch_profiles;
