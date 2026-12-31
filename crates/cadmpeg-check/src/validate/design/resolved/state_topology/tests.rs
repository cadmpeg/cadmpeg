// SPDX-License-Identifier: Apache-2.0

use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, design_findings, family_findings, set_base,
};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::test_support::design::{document, id};
use cadmpeg_ir::topology::{Edge, EdgeEnds, FaceLoops, Loop, Shell};

fn delta(ir: &mut CadIr) -> &mut Topology {
    &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
}

fn curve_of(ir: &CadIr, edge: &Edge) -> Curve {
    ir.geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .unwrap()
        .clone()
}

fn loop_of(ir: &CadIr, face: usize) -> Loop {
    let face = &ir.geometry.faces[face].id;
    ir.geometry
        .loops
        .iter()
        .find(|loop_| &loop_.face == face)
        .unwrap()
        .clone()
}

fn messages(ir: &CadIr, rule: &str) -> Vec<(Option<String>, String)> {
    crate::validate::design::fixture::design_rule_findings(ir, rule, None)
        .into_iter()
        .map(|finding| (finding.entity, finding.message))
        .collect()
}

fn move_origin_corner(ir: &mut CadIr, distance: f64) {
    let mut corner = ir
        .geometry
        .points
        .iter()
        .find(|point| point.position().get() == Point3::new(0.0, 0.0, 0.0))
        .unwrap()
        .clone();
    corner.set_position(FinitePoint3::new(Point3::new(0.0, 0.0, -distance)).unwrap());
    delta(ir).points = vec![corner];
}

#[test]
fn a_current_state_extent_holds_the_records_its_derived_child_lists_reach() {
    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let region = ir.geometry.regions[0].clone();
    let loop_ = loop_of(&ir, 0);
    let records = delta(&mut ir);
    records.faces.push(face);
    records.regions.push(region);
    records.loops.push(loop_);
    assert_no_design_finding(&ir);
}

#[test]
fn an_edge_end_belongs_to_the_resolved_state_closure() {
    let mut ir = document();
    set_base(&mut ir, 0, StateBase::Empty);
    let edge = ir.geometry.edges[0].clone();
    let ends = edge.ends.clone().unwrap();
    let curve = curve_of(&ir, &edge);
    let records = delta(&mut ir);
    records.edges.push(edge.clone());
    records.curves.push(curve.clone());
    assert_finding(&ir, "design.record-resolved-state-references-state-does");
    let _ = ends;

    let mut ghost = edge.clone();
    ghost.ends = Some(EdgeEnds::new(id("vertex", "ghost"), ends.end.clone()));
    delta(&mut ir).edges = vec![ghost];
    assert_finding(&ir, "design.record-resolved-state-references-state-does");

    let mut ir = document();
    set_base(&mut ir, 0, StateBase::Empty);
    let vertices: Vec<_> = ir
        .geometry
        .vertices
        .iter()
        .filter(|vertex| vertex.id == ends.start || vertex.id == ends.end)
        .cloned()
        .collect();
    let points: Vec<_> = ir
        .geometry
        .points
        .iter()
        .filter(|point| vertices.iter().any(|vertex| vertex.point == point.id))
        .cloned()
        .collect();
    let records = delta(&mut ir);
    records.edges.push(edge);
    records.curves.push(curve);
    records.vertices = vertices;
    records.points = points;
    assert!(messages(&ir, "design.record-resolved-state-references-state-does").is_empty());
}

#[test]
fn a_wire_edge_of_a_state_belongs_to_exactly_one_shell() {
    let mut ir = document();
    set_base(&mut ir, 0, StateBase::Empty);
    let edge = ir.geometry.edges[0].clone();
    let edge_id = edge.id.as_str().to_owned();
    let curve = curve_of(&ir, &edge);
    let records = delta(&mut ir);
    records.edges.push(edge);
    records.curves.push(curve);
    let evaluation = ir.design.evaluations[0].id.as_str().to_owned();
    assert_eq!(
        messages(&ir, "topology.wire-edge-must-belong-exactly-one"),
        vec![(
            Some(evaluation),
            format!("resolved state: record {edge_id}: wire edge must belong to exactly one shell")
        )]
    );
}

#[test]
fn a_delta_lists_children_whose_parent_is_its_lister() {
    let mut ir = document();
    let mut face = ir.geometry.faces[0].clone();
    let stolen = loop_of(&ir, 1).id;
    let mut loops = face.loops.boundary().expect("a complete face").to_vec();
    loops.push(stolen.clone());
    face.loops = FaceLoops::unspecified(loops);
    delta(&mut ir).faces.push(face);
    assert_finding(&ir, "topology.lists-parent-another-record");

    let mut ir = document();
    let mut face = ir.geometry.faces[0].clone();
    let own = loop_of(&ir, 0).id;
    face.loops = FaceLoops::unspecified(vec![own.clone(), own.clone()]);
    delta(&mut ir).faces.push(face);
    assert_finding(&ir, "topology.face-lists-loop-more-once");

    let mut ir = document();
    let mut moved = loop_of(&ir, 0);
    moved.face = ir.geometry.faces[1].id.clone();
    delta(&mut ir).loops.push(moved);
    assert_finding(&ir, "topology.lists-parent-another-record");
    assert_finding(&ir, "topology.not-listed");

    let mut ir = document();
    let lister = loop_of(&ir, 0);
    let target = loop_of(&ir, 1);
    let mut coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.owner_loop == lister.id)
        .unwrap()
        .clone();
    coedge.owner_loop = target.id.clone();
    delta(&mut ir).coedges.push(coedge);
    assert_finding(&ir, "topology.lists-parent-another-record");
    assert_finding(&ir, "topology.not-listed");
}

#[test]
fn a_delta_lists_each_shell_and_shell_member_once_and_by_its_region() {
    let mut ir = document();
    let mut region = ir.geometry.regions[0].clone();
    let shell = region.stated_shells().next().expect("a shell").clone();
    region.retain_stated_shells(|listed| listed != &shell);
    delta(&mut ir).regions.push(region);
    assert_finding(&ir, "topology.not-listed");

    let mut ir = document();
    let mut extra = ir.geometry.regions[0].clone();
    extra.id = id("region", "extra");
    delta(&mut ir).regions.push(extra);
    assert_finding(&ir, "topology.lists-parent-another-record");

    let mut ir = document();
    let original = ir.geometry.shells[0].clone();
    let edge = ir.geometry.edges[0].id.clone();
    let shell = Shell::with_members(
        original.id.clone(),
        original.region.clone(),
        vec![edge.clone(), edge.clone()],
        Vec::new(),
    );
    delta(&mut ir).shells.push(shell);
    assert_finding(&ir, "topology.shell-lists-member-more-once");
}

#[test]
fn a_breach_of_the_base_is_reported_where_the_base_is_checked() {
    let mut ir = document();
    let moved = loop_of(&ir, 0).id;
    let other = ir.geometry.faces[1].id.clone();
    let at = ir
        .geometry
        .loops
        .iter()
        .position(|loop_| loop_.id == moved)
        .unwrap();
    ir.geometry.loops[at].face = other;
    assert_no_design_finding(&ir);

    let mut ir = document();
    let mut moved = loop_of(&ir, 0);
    moved.face = ir.geometry.faces[1].id.clone();
    delta(&mut ir).loops.push(moved);
    let first = ir.design.evaluations[0].id.clone();
    set_base(&mut ir, 1, StateBase::Evaluation(first.clone()));
    let found = messages(&ir, "topology.not-listed");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0.as_deref(), Some(first.as_str()));
}

#[test]
fn a_breach_is_reported_once_along_a_chain_by_the_delta_that_makes_it() {
    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let mut moved = loop_of(&ir, 0);
    moved.face = ir.geometry.faces[1].id.clone();
    let moved_id = moved.id.as_str().to_owned();
    delta(&mut ir).loops.push(moved.clone());
    let first = ir.design.evaluations[0].id.clone();
    let second = ir.design.evaluations[1].id.clone();
    set_base(&mut ir, 1, StateBase::Evaluation(first.clone()));
    ir.design.evaluations[1]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .faces
        .push(face.clone());
    let lists = format!(
        "resolved state: record {}: lists loop `{moved_id}`, whose parent is another record",
        face.id.as_str()
    );
    let found = messages(&ir, "topology.lists-parent-another-record");
    assert_eq!(
        found,
        vec![(Some(first.as_str().to_owned()), lists.clone())]
    );

    delta(&mut ir).loops.clear();
    ir.design.evaluations[1]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .loops
        .push(moved);
    let found = messages(&ir, "topology.lists-parent-another-record");
    assert_eq!(found, vec![(Some(second.as_str().to_owned()), lists)]);
}

#[test]
fn the_findings_of_resolved_states_do_not_depend_on_the_workers() {
    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let mut moved = loop_of(&ir, 0);
    moved.face = ir.geometry.faces[1].id.clone();
    let mut edge = ir.geometry.edges[0].clone();
    edge.ends = None;
    delta(&mut ir).loops.push(moved);
    delta(&mut ir).edges.push(edge);
    let first = ir.design.evaluations[0].id.clone();
    set_base(&mut ir, 1, StateBase::Evaluation(first));
    ir.design.evaluations[1]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .faces
        .push(face);
    let with = |workers| {
        family_findings(&ir, Check::Design, |ctx, ir, ids, findings| {
            let records = DesignRecords::new(ir);
            super::super::check_resolved_states(ctx, &records, ids, None, workers, findings)
        })
    };
    let serial = with(1);
    assert!(serial.len() >= 3, "{serial:?}");
    assert_eq!(with(4), serial);
}

#[test]
fn an_edge_with_no_vertex_in_a_delta_lies_alone_on_a_closed_carrier() {
    let mut ir = document();
    let mut edge = ir.geometry.edges[0].clone();
    edge.ends = None;
    delta(&mut ir).edges.push(edge.clone());
    assert_finding(&ir, "topology.edge-no-vertex-must-carrier-curve");
    assert_finding(&ir, "topology.coedge-edge-no-vertex-must-only");

    edge.set_param_range(None);
    let curve = curve_of(&ir, &edge);
    delta(&mut ir).edges = vec![edge];
    assert_finding(&ir, "geometry_consistency.edge-no-vertex-lies-open-carrier");
    assert!(messages(&ir, "topology.edge-no-vertex-must-carrier-curve").is_empty());

    let mut circle = curve;
    circle.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    delta(&mut ir).curves.push(circle);
    assert!(messages(&ir, "geometry_consistency.edge-no-vertex-lies-open-carrier").is_empty());
    assert_finding(&ir, "topology.coedge-edge-no-vertex-must-only");
}

#[test]
fn a_radial_ring_of_a_delta_closes_on_one_edge() {
    let mut ir = document();
    let first = ir.geometry.coedges[0].clone();
    let other = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge != first.edge)
        .unwrap()
        .id
        .clone();
    let mut crossing = first.clone();
    crossing.radial_next = other;
    delta(&mut ir).coedges.push(crossing);
    let evaluation = ir.design.evaluations[0].id.as_str().to_owned();
    let found = messages(&ir, "topology.radial-ring-crosses-edges");
    assert!(
        found.contains(&(
            Some(evaluation),
            format!(
                "resolved state: record {}: radial ring crosses edges",
                first.id.as_str()
            )
        )),
        "{found:?}"
    );
}

#[test]
fn an_edge_curve_of_a_state_meets_its_vertices_within_the_allowance() {
    let mut ir = document();
    move_origin_corner(&mut ir, cadmpeg_ir::units::COINCIDENCE_TOLERANCE);
    assert!(messages(
        &ir,
        "geometry_consistency.edge-curve-endpoints-miss-edge-vertex"
    )
    .is_empty());

    let mut ir = document();
    move_origin_corner(&mut ir, 2.0 * cadmpeg_ir::units::COINCIDENCE_TOLERANCE);
    let evaluation = ir.design.evaluations[0].id.as_str();
    let found = messages(
        &ir,
        "geometry_consistency.edge-curve-endpoints-miss-edge-vertex",
    );
    assert!(!found.is_empty());
    assert!(found
        .iter()
        .all(|(entity, _)| entity.as_deref() == Some(evaluation)));
    assert!(design_findings(&ir)
        .iter()
        .filter(|finding| finding.rule.as_str()
            == "geometry_consistency.edge-curve-endpoints-miss-edge-vertex")
        .all(|finding| finding.severity == Severity::Error));
}

#[test]
fn a_stale_state_keeps_its_breaches_of_the_topology_rules() {
    let mut ir = document();
    move_origin_corner(&mut ir, 2.0 * cadmpeg_ir::units::COINCIDENCE_TOLERANCE);
    ir.design.evaluations[0].status = EvaluationStatus::Stale;
    assert_finding(
        &ir,
        "geometry_consistency.edge-curve-endpoints-miss-edge-vertex",
    );
}

const RULE_REFERENCES: &[(&str, &str)] = &[
    (
        "check_coedge_pairing",
        "Coedge.radial_next, Coedge.edge, Coedge.owner_loop, Loop.face, Face.shell, Face.loops",
    ),
    (
        "check_child_list_reciprocity",
        "Region.shells, Shell.region, Shell.members, Face.loops, Loop.face, Loop.coedges, \
         Coedge.owner_loop",
    ),
    (
        "check_closed_edges",
        "Edge.ends, Edge.carrier, Coedge.edge, Coedge.owner_loop, Loop.coedges",
    ),
    (
        "check_shell_connectivity",
        "Coedge.owner_loop, Loop.face, Coedge.edge, Edge.ends, the vertices of a loop, Face.shell",
    ),
    (
        "check_loopless_faces",
        "Face.shell, Face.loops, Face.surface",
    ),
    (
        "check_solid_edge_uses",
        "Region.body, Region.shells, Face.shell, Face.loops, Coedge.owner_loop, Loop.face, \
         Coedge.edge, Edge.carrier",
    ),
    ("check_partial_topology", "each record alone"),
    (
        "check_wire_topology",
        "Coedge.edge, Edge.ends, Shell.members, Shell.region, Region.body, Face.shell",
    ),
    (
        "check_carrier_reachability",
        "Face.surface, Edge.carrier, Coedge.use_curve, Coedge.pcurves, Vertex.point, the \
         references of a carrier's construction; the records of the document outside the \
         topology",
    ),
    (
        "check_parameter_domains",
        "Edge.carrier, Coedge.use_curve, Coedge.pcurves, the references of a curve's construction",
    ),
    (
        "check_surface_curve_fit_home",
        "each procedural curve alone",
    ),
    (
        "check_edge_endpoint_consistency",
        "Edge.carrier, Edge.ends, Vertex.point, Coedge.use_curve, Coedge.edge, the references \
         of a curve's construction",
    ),
    (
        "check_pcurve_surface_consistency",
        "Coedge.pcurves, Coedge.owner_loop, Loop.face, Face.surface, Coedge.edge, Edge.ends, \
         Vertex.point, the references of a carrier's construction; the work allowance of the \
         pass",
    ),
    (
        "check_procedural_support_consistency",
        "the references of a curve's construction, Edge.carrier, Coedge.use_curve; the work \
         allowance of the pass",
    ),
    ("check_topology_tolerances", "each record alone"),
    ("check_subdivision_schemes", "each record alone"),
];

#[test]
fn every_topology_rule_states_the_references_it_reads() {
    let source = include_str!("../../../../validate.rs").replace("\r\n", "\n");
    let start = source
        .find("fn check_topology_rules(")
        .expect("check_topology_rules is in validate.rs");
    let body = &source[start..];
    let body = &body[..body.find("\n}\n").expect("the function ends")];
    let mut called: Vec<&str> = Vec::new();
    for token in body.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if token.starts_with("check_")
            && token != "check_topology_rules"
            && !called.contains(&token)
        {
            called.push(token);
        }
    }
    let listed: Vec<&str> = RULE_REFERENCES.iter().map(|(rule, _)| *rule).collect();
    assert_eq!(
        called, listed,
        "state each rule of check_topology_rules in RULE_REFERENCES with the references it reads"
    );
}

#[test]
fn compared_of_skips_base_when_now_is_clean_and_preserves_inherited_suppression() {
    use super::Compared;
    let ir = document();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let doc = cadmpeg_ir::document::native_view::NativeView::new(&ir, None);
    let empty = Topology::default();
    let clean = Compared::of(&ctx, doc, || empty.clone(), empty.clone(), false, None).unwrap();
    assert!(clean.inherited.is_empty());
    assert!(clean.found.is_empty());
    let mut out = Vec::new();
    clean.report("clean", &mut out);
    assert!(out.is_empty());

    let mut broken = Topology::default();
    let mut ghost = ir.geometry.edges[0].clone();
    let ends = ghost.ends.clone().unwrap();
    ghost.ends = Some(EdgeEnds::new(id("vertex", "ghost"), ends.end));
    broken.edges.push(ghost);
    let suppressed =
        Compared::of(&ctx, doc, || broken.clone(), broken.clone(), false, None).unwrap();
    assert!(!suppressed.found.is_empty());
    assert_eq!(suppressed.inherited.len(), suppressed.found.len());
    let mut out = Vec::new();
    suppressed.report("suppressed", &mut out);
    assert!(out.is_empty());

    let reported = Compared::of(&ctx, doc, || empty, broken, false, None).unwrap();
    assert!(reported.inherited.is_empty());
    assert!(!reported.found.is_empty());
    let mut out = Vec::new();
    reported.report("reported", &mut out);
    assert!(!out.is_empty());
}
