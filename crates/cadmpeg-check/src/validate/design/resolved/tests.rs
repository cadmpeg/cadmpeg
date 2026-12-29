// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, design_findings, set_base,
};
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::test_support::design::{
    after, body, configuration, document, evaluation, feature, id, stored,
};

#[test]
fn a_resolved_state_holds_one_record_per_id() {
    let mut ir = document();
    let mut face = ir.geometry.faces[0].clone();
    face.id = body(&ir).as_str().to_owned().try_into().unwrap();
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta.records.faces.push(face);
    assert_finding(&ir, "design.two-records-resolved-state-share-id");
}

#[test]
fn resolved_state_entries_name_what_the_state_holds() {
    let mut ir = document();
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta.names.insert(
        EntityRef::Face(id("face", "missing")),
        Some(NameEntry::new()),
    );
    delta
        .owners
        .insert(id("body", "missing"), Some(id("definition", "part")));
    delta
        .members
        .insert(id("occurrence", "missing"), Some(id("definition", "part")));
    assert_finding(&ir, "design.name-entry-names-no-record-resolved");
    assert_finding(&ir, "design.owner-entry-names-no-body-resolved");
    assert_finding(&ir, "design.member-entry-names-no-occurrence-model");
    let mut ir = document();
    let body = body(&ir);
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta
        .removed
        .push(cadmpeg_ir::design::refs::RecordRef::Body(body.clone()));
    delta.owners.insert(body, Some(id("definition", "part")));
    assert_finding(&ir, "design.owner-entry-names-no-body-resolved");
}

#[test]
fn a_resolved_state_is_closed() {
    let mut ir = document();
    let face = ir.geometry.faces[0].clone();
    let content = ir.design.evaluations[0].content.as_mut().unwrap();
    content.base = StateBase::Empty;
    content.delta.records.faces.push(face);
    assert_finding(&ir, "design.record-resolved-state-references-state-does");
}

#[test]
fn a_resolved_state_is_closed_over_ids_in_no_topology() {
    let mut ir = document();
    let mut vertex = ir.geometry.vertices[0].clone();
    vertex.point = id("point", "ghost");
    let content = ir.design.evaluations[0].content.as_mut().unwrap();
    content.base = StateBase::Empty;
    content.delta.records.vertices.push(vertex);
    assert_finding(&ir, "design.record-resolved-state-references-state-does");
}

fn stored_override(configuration: usize, bodies: Vec<BodyId>) -> CadIr {
    let mut ir = document();
    ir.design.configurations[configuration]
        .overrides
        .features
        .insert(
            feature("fillet"),
            FeatureStateOverride {
                definition: Some(FeatureDefinition::new(FeatureOperation::Stored {
                    bodies: Some(bodies),
                    tessellations: Vec::new(),
                    origin: StoredOrigin::Base {},
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                })),
                ..FeatureStateOverride::new()
            },
        );
    ir
}

#[test]
fn a_stored_definition_override_names_bodies_of_the_state_after_it() {
    let mut ir = stored_override(1, vec![id("body", "missing")]);
    set_base(&mut ir, 1, StateBase::Empty);
    assert_finding(&ir, "design.stored-feature-names-no-body-state");
    let ir = stored_override(0, vec![id("body", "missing")]);
    assert_finding(&ir, "design.stored-feature-names-no-body-current");

    let body = body(&document());
    let mut ir = stored_override(1, vec![body.clone()]);
    set_base(&mut ir, 1, StateBase::Current(after("fillet")));
    assert_no_design_finding(&ir);
    let ir = stored_override(0, vec![body]);
    assert_no_design_finding(&ir);
}

#[test]
fn the_current_geometry_names_its_own_entities() {
    let mut ir = document();
    ir.design.names =
        BTreeMap::from([(EntityRef::Edge(id("edge", "missing")), NameEntry::new())]).into();
    assert_finding(&ir, "design.name-entry-names-no-record-current");
}

fn owner_chain() -> CadIr {
    let mut ir = document();
    for (at, base) in [(0, None), (1, Some(0)), (2, Some(1)), (3, Some(1))] {
        let key = format!("e{at}");
        ir.design.configurations.push(configuration(&key, None));
        let mut content = stored(base.map_or(StateBase::Empty, |base| {
            StateBase::Evaluation(id("evaluation", &format!("e{base}")))
        }));
        if base.is_none() {
            content
                .delta
                .owners
                .insert(id("body", "missing"), Some(id("definition", "part")));
        }
        ir.design.evaluations.push(evaluation(
            &key,
            &key,
            Evaluated::State(after("extrude")),
            Some(content),
        ));
    }
    ir
}

fn with_owner_entry(ir: &CadIr) -> BTreeSet<String> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "design.owner-entry-names-no-body-resolved"
                && finding.message.contains("test:design:body#missing")
        })
        .filter_map(|finding| finding.entity)
        .collect()
}

#[test]
fn a_base_delta_reaches_each_state_above_it_in_any_arena_order() {
    let expected: BTreeSet<String> = (0..4)
        .map(|at| format!("test:design:evaluation#e{at}"))
        .collect();
    let mut ir = owner_chain();
    assert_eq!(with_owner_entry(&ir), expected);
    ir.design.evaluations.reverse();
    assert_eq!(with_owner_entry(&ir), expected);
}

#[test]
fn geometry_extent_matches_extent_index_across_radial_next() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::queries::design::DesignRecords;
    use cadmpeg_ir::queries::states::state::RefGraph;
    use cadmpeg_ir::queries::states::Resolver;
    use cadmpeg_ir::queries::ExtentIndex;

    let mut ir = document();
    let b1 = body(&ir);
    let b2_body = {
        let mut b = ir.geometry.bodies[0].clone();
        b.id = id("body", "b2");
        b
    };
    let b2 = b2_body.id.clone();
    let mut r2 = ir.geometry.regions[0].clone();
    r2.id = id("region", "r2");
    r2.body = b2.clone();
    let mut s2 = ir.geometry.shells[0].clone();
    s2.id = id("shell", "s2");
    s2.region = r2.id.clone();
    let mut f2 = ir.geometry.faces[0].clone();
    f2.id = id("face", "f2");
    f2.shell = s2.id.clone();
    let mut l2 = ir.geometry.loops[0].clone();
    l2.id = id("loop", "l2");
    l2.face = f2.id.clone();
    let mut c2 = ir.geometry.coedges[0].clone();
    c2.id = id("coedge", "c2");
    c2.owner_loop = l2.id.clone();
    c2.radial_next = ir.geometry.coedges[0].id.clone();
    ir.geometry.coedges[0].radial_next = c2.id.clone();
    ir.geometry.bodies.push(b2_body);
    ir.geometry.regions.push(r2);
    ir.geometry.shells.push(s2);
    ir.geometry.faces.push(f2);
    ir.geometry.loops.push(l2);
    ir.geometry.coedges.push(c2);
    ir.model.product_definitions[0].bodies.push(b2.clone());

    let extent_index = ExtentIndex::new(&ir.geometry).unwrap();
    let expected: BTreeSet<&str> = extent_index.ids([&b1]).unwrap().into_iter().collect();
    assert!(!expected.contains(b2.as_str()));

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let graph = RefGraph::new(&ctx, std::iter::once(&ir.geometry), None).unwrap();
    let design = DesignRecords::new(&ir);
    let resolver = Resolver::new(&design, &graph);
    let actual: BTreeSet<&str> = resolver
        .geometry_extent([&b1], false)
        .unwrap()
        .slots
        .into_iter()
        .filter_map(|slot| graph.record_name(graph.own(slot)))
        .collect();
    assert_eq!(actual, expected);
}

mod cost;
mod siblings;
mod unproduced;
mod whole_state;
