// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::{directed_subd_sum, unit_cube};
use cadmpeg_ir::report::check::{Check, Finding};

fn findings(ir: &cadmpeg_ir::CadIr) -> Vec<Finding> {
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
}

fn has(findings: &[Finding], check: Check, entity: &str, rule: &str) -> bool {
    findings.iter().any(|finding| {
        finding.check == check
            && finding.entity.as_deref() == Some(entity)
            && finding.rule.as_str() == rule
    })
}

#[test]
fn a_stored_child_list_must_name_the_children_whose_parent_is_its_owner() {
    let mut ir = unit_cube().unwrap();
    let region = ir.geometry.regions[0].id.as_str().to_owned();
    let shell = ir.geometry.regions[0]
        .stated_shells()
        .next()
        .expect("a shell")
        .clone();
    ir.geometry.regions[0].retain_stated_shells(|listed| listed != &shell);
    let report = findings(&ir);
    assert!(has(
        &report,
        Check::ReferentialIntegrity,
        shell.as_str(),
        "topology.not-listed"
    ));
    let _ = region;

    let mut ir = unit_cube().unwrap();
    let stolen = ir.geometry.faces[1]
        .loops
        .stated()
        .next()
        .expect("a loop")
        .clone();
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let mut loops = ir.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .collect::<Vec<_>>();
    loops.push(stolen.clone());
    ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(loops);
    let report = findings(&ir);
    assert!(has(
        &report,
        Check::ReferentialIntegrity,
        &face,
        "topology.lists-parent-another-record"
    ));
}

#[test]
fn an_edge_with_no_vertex_needs_an_unbounded_closed_carrier_and_a_loop_of_its_own() {
    let mut ir = unit_cube().unwrap();
    let edge = ir.geometry.edges[0].id.as_str().to_owned();
    ir.geometry.edges[0].ends = None;
    let report = findings(&ir);
    assert_eq!(
        has(
            &report,
            Check::GeometricConsistency,
            &edge,
            "topology.edge-no-vertex-must-carrier-curve"
        ),
        ir.geometry.edges[0].param_range().is_some()
    );
    let coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge.as_str() == edge)
        .unwrap();
    assert!(has(
        &report,
        Check::RingOrder,
        coedge.id.as_str(),
        "topology.coedge-edge-no-vertex-must-only"
    ));

    ir.geometry.edges[0].set_param_range(None);
    let report = findings(&ir);
    assert!(has(
        &report,
        Check::GeometricConsistency,
        &edge,
        "geometry_consistency.edge-no-vertex-lies-open-carrier"
    ));
}

#[test]
fn a_catmull_clark_cage_states_one_knot_interval() {
    let mut ir = directed_subd_sum().unwrap();
    let subd = ir.geometry.subds[0].id.as_str().to_owned();
    ir.geometry.subds[0]
        .cage
        .edit_edges(|edges| {
            edges[0] = cadmpeg_ir::subd::SubdEdge::new(
                [0, 1],
                [0.25, 0.75],
                cadmpeg_ir::subd::SubdEdgeTag::Crease,
                Some(1.0),
                [0.125, 0.875],
            )?;
            edges[1] = cadmpeg_ir::subd::SubdEdge::new(
                [1, 2],
                [0.0, 0.5],
                cadmpeg_ir::subd::SubdEdgeTag::SmoothX,
                Some(2.0),
                [0.25, 0.75],
            )?;
            Ok(())
        })
        .unwrap();
    let rule = "topology.catmull-clark-cage-edges-state-different";
    assert!(has(
        &findings(&ir),
        Check::GeometricConsistency,
        &subd,
        rule
    ));
    ir.geometry.subds[0].scheme = cadmpeg_ir::subd::SubdScheme::TSpline;
    assert!(!has(
        &findings(&ir),
        Check::GeometricConsistency,
        &subd,
        rule
    ));
}
