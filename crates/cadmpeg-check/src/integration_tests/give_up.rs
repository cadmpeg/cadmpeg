// SPDX-License-Identifier: Apache-2.0
//! The give-up of a record: the part it leaves, the records it drops, and
//! the records it states in a partial form.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::give_up::{Arena, Seed};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::test_support::give_up::{
    after_extrude, delta, feature, gone, holds, lose, native_name, run, seed, stored_state,
    Outcome, CODEC,
};
use cadmpeg_ir::topology::{FaceLoops, RegionUnstated, Shell, Unstated};
use std::collections::{BTreeMap, BTreeSet};

#[track_caller]
fn assert_closed(ir: &CadIr, seed: &str, outcome: &Outcome) {
    let gone = gone(ir, seed, outcome);
    let names: Vec<String> = crate::validate::validate_neutral(ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.check == cadmpeg_ir::report::check::Check::ReferentialIntegrity)
        .filter(|finding| {
            gone.iter()
                .any(|id| finding.message.contains(id.as_str()) || finding.related.contains(id))
        })
        .map(|finding| finding.message)
        .collect();
    assert!(
        names.is_empty(),
        "the document names a removed id: {names:?}"
    );
}

#[test]
fn a_given_up_point_leaves_its_part_and_drops_each_record_that_needs_it() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let point = ir.geometry.points[0].clone();
    let vertex = ir.geometry.vertices[0].id.as_str().to_owned();
    let (outcome, fidelity) = run(&mut ir, seed("geometry", "points", point.id.as_str()));

    assert!(!holds(&ir, point.id.as_str()));
    assert!(outcome.dropped.contains(&vertex));
    let lost_edges: BTreeSet<String> = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .edges
        .iter()
        .filter(|edge| {
            edge.ends
                .as_ref()
                .is_some_and(|ends| ends.start.as_str() == vertex || ends.end.as_str() == vertex)
        })
        .map(|edge| edge.id.as_str().to_owned())
        .collect();
    assert_eq!(lost_edges.len(), 3);
    assert!(outcome.dropped.is_superset(&lost_edges));
    assert_eq!(ir.geometry.points.len(), 7);
    assert_eq!(ir.geometry.faces.len(), 6);
    for face in &ir.geometry.faces {
        if outcome.marked.contains(face.id.as_str()) {
            assert!(matches!(
                face.loops,
                FaceLoops::PartialClassified { .. } | FaceLoops::PartialUnspecified { .. }
            ));
        }
    }
    assert_closed(&ir, point.id.as_str(), &outcome);

    assert_eq!(
        outcome.path,
        format!("geometry.points/{}", point.id.as_str())
    );
    let stubs = ir.native_unknowns(CODEC).expect("the codec's stubs");
    assert_eq!(stubs.len(), 1);
    assert_eq!(stubs[0].id.as_str(), outcome.stub);
    assert!(stubs[0].links.is_empty());
    let retained = fidelity
        .retained_record(&outcome.stub)
        .expect("the retained record");
    assert_eq!(retained.stream(), outcome.path);
    assert_eq!(retained.offset(), 0);
    let text = cadmpeg_ir::hash::finite_json::to_compact_canonical_json_string(&point).unwrap();
    assert_eq!(retained.data(), Some(text.as_bytes()));
    let classes: BTreeSet<_> = Arena::home("geometry", "points")
        .unwrap()
        .classes()
        .into_iter()
        .collect();
    assert!(!classes.is_empty());
    assert_eq!(retained.untyped(), &classes);
}

#[test]
fn a_region_that_loses_a_void_states_voids_and_one_that_loses_its_exterior_states_exterior() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let region = ir.geometry.regions[0].clone();
    let exterior = ir.geometry.shells[0].id.clone();
    let void = cadmpeg_ir::ids::ShellId::mint("synthetic:cube:shell#void").unwrap();
    let edge = ir.geometry.edges[0].id.clone();
    ir.geometry
        .shells
        .push(Shell::with_wire_edge(void.clone(), region.id.clone(), edge));
    ir.geometry.regions[0].push_shell(void.clone());

    let mut lost_void = ir.clone();
    let (outcome, _) = run(&mut lost_void, seed("geometry", "shells", void.as_str()));
    assert!(outcome.marked.contains(region.id.as_str()));
    let region_after = &lost_void.geometry.regions[0];
    assert_eq!(region_after.unstated, Some(RegionUnstated::Voids));
    assert_eq!(
        region_after.stated_shells().collect::<Vec<_>>(),
        [&exterior]
    );
    assert_closed(&lost_void, void.as_str(), &outcome);

    let (outcome, _) = run(&mut ir, seed("geometry", "shells", exterior.as_str()));
    assert!(outcome.marked.contains(region.id.as_str()));
    assert_eq!(
        ir.geometry.regions[0].unstated,
        Some(RegionUnstated::Exterior { voids: vec![void] })
    );
    assert!(ir.geometry.faces.is_empty());
    assert_closed(&ir, exterior.as_str(), &outcome);
}

#[test]
fn a_shell_that_loses_a_wire_edge_states_its_members_unstated() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let region = ir.geometry.regions[0].id.clone();
    let wire = cadmpeg_ir::ids::ShellId::mint("synthetic:cube:shell#wire").unwrap();
    let edge = ir.geometry.edges[0].id.clone();
    ir.geometry
        .shells
        .push(Shell::with_wire_edge(wire.clone(), region, edge.clone()));
    let (outcome, _) = run(&mut ir, seed("geometry", "edges", edge.as_str()));
    assert!(outcome.marked.contains(wire.as_str()));
    let shell = ir
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == wire)
        .expect("the wire shell stays");
    assert!(shell.members.is_empty());
    assert_eq!(shell.unstated, Some(Unstated::Members));
    assert_closed(&ir, edge.as_str(), &outcome);
}

#[test]
fn a_given_up_face_marks_its_shell_and_a_given_up_region_marks_its_body() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].clone();
    let lost_loops: BTreeSet<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|item| item.face == face.id)
        .map(|item| item.id.as_str().to_owned())
        .collect();
    let surviving_loops: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|item| item.face != face.id)
        .cloned()
        .collect();
    let lost_coedges: BTreeSet<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|item| lost_loops.contains(item.owner_loop.as_str()))
        .map(|item| item.id.as_str().to_owned())
        .collect();
    let expected: BTreeSet<_> = lost_loops
        .iter()
        .chain(&lost_coedges)
        .cloned()
        .chain([face.surface.as_str().to_owned()])
        .collect();
    let neighbours: BTreeSet<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|item| lost_coedges.contains(item.radial_next.as_str()))
        .map(|item| item.id.as_str().to_owned())
        .collect();
    let (outcome, _) = run(&mut ir, seed("geometry", "faces", face.id.as_str()));
    assert_eq!(outcome.dropped, expected);
    assert_eq!(
        outcome.marked,
        BTreeSet::from([face.shell.as_str().to_owned()])
    );
    assert_eq!(ir.geometry.loops, surviving_loops);
    assert_eq!(neighbours.len(), 4);
    for coedge in ir
        .geometry
        .coedges
        .iter()
        .filter(|item| neighbours.contains(item.id.as_str()))
    {
        assert_eq!(coedge.radial_next, coedge.id);
    }
    assert_eq!(ir.geometry.shells[0].unstated, Some(Unstated::Members));
    assert_eq!(ir.geometry.faces.len(), 5);
    assert_closed(&ir, face.id.as_str(), &outcome);

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let region = ir.geometry.regions[0].clone();
    let expected: BTreeSet<_> = ir
        .geometry
        .shells
        .iter()
        .map(|x| x.id.as_str())
        .chain(ir.geometry.faces.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.loops.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.coedges.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.edges.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.vertices.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.points.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.curves.iter().map(|x| x.id.as_str()))
        .chain(ir.geometry.surfaces.iter().map(|x| x.id.as_str()))
        .map(str::to_owned)
        .collect();
    let (outcome, _) = run(&mut ir, seed("geometry", "regions", region.id.as_str()));
    assert_eq!(outcome.dropped, expected);
    assert_eq!(
        outcome.marked,
        BTreeSet::from([region.body.as_str().to_owned()])
    );
    assert_eq!(ir.geometry.bodies[0].unstated, Some(Unstated::Members));
    assert!(ir.geometry.shells.is_empty());
    assert_closed(&ir, region.id.as_str(), &outcome);
}

#[test]
fn a_feature_whose_operation_names_a_lost_record_states_its_operation_unresolved() {
    let mut ir = CadIr::empty();
    let base = feature(
        "base",
        json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
    );
    let pick = json!({"target": {"kind": "datum", "value": {"feature": base.id.as_str()}}});
    let plane = feature(
        "plane",
        json!({
            "kind": "datum",
            "value": {
                "element": {"kind": "plane", "value": {
                    "after": [],
                    "resolved_in": {},
                    "inputs": [{
                        "role": {"subject": "whole", "relation": {"kind": "coincident"}},
                        "reference": {"kind": "picks", "value": {
                            "at": {"kind": "pinned", "value": {"kind": "after", "value": {"kind": "container", "value": "test:design:container#body"}}},
                            "picks": {"kind": "named", "value": [pick]}
                        }}
                    }]
                }},
                "native_options": {},
                "source_settings": {}
            }
        }),
    );
    let mut other = plane.clone();
    other.id = cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#other").unwrap();
    let native = feature(
        "native",
        json!({"kind": "native", "value": {
            "kind": "test:operation",
            "native_options": {"test:seed": {"kind": "ordered_selection", "value": {
                "at": {"kind": "pinned", "value": {"kind": "after", "value": {"kind": "container", "value": "test:design:container#timeline"}}},
                "picks": {"kind": "named", "value": [pick]}
            }}},
            "source_settings": {}
        }}),
    );
    ir.design.features = vec![base.clone(), plane.clone(), other.clone(), native.clone()];
    let container = cadmpeg_ir::design::container::Container::Ordered {
        name: None,
        id: cadmpeg_ir::design::ids::ContainerId::mint("test:design:container#timeline").unwrap(),
        kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
        members: vec![
            cadmpeg_ir::design::refs::Member::Feature(plane.id.clone()),
            cadmpeg_ir::design::refs::Member::Feature(other.id.clone()),
            cadmpeg_ir::design::refs::Member::Feature(native.id.clone()),
        ],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    };
    ir.design.containers.push(container.clone());
    let (outcome, _) = run(&mut ir, seed("design", "features", base.id.as_str()));
    assert!(outcome.dropped.is_empty());
    assert_eq!(
        outcome.marked,
        [&native, &other, &plane]
            .map(|feature| feature.id.as_str().to_owned())
            .into()
    );
    assert_eq!(ir.design.containers, [container]);
    let unresolved = FeatureOperation::unresolved(OperationFamily::Datum);
    let unread = FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("cadir:unread"),
        marker: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let operations: Vec<_> = ir
        .design
        .features
        .iter()
        .map(|feature| feature.definition.operation.clone())
        .collect();
    assert_eq!(operations, [unread, unresolved.clone(), unresolved]);
    assert_closed(&ir, base.id.as_str(), &outcome);
}

#[test]
fn a_feature_whose_component_is_lost_keeps_its_operation() {
    let mut ir = CadIr::empty();
    let definition =
        cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:definition#part").unwrap();
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            definition.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        ));
    let mut held = feature(
        "held",
        json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
    );
    held.component = Some(definition.clone());
    ir.design.features.push(held.clone());
    let outcome = lose(
        &mut ir,
        &seed("model", "product_definitions", definition.as_str()),
    );
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.marked,
        BTreeSet::from([held.id.as_str().to_owned()])
    );
    held.component = None;
    held.unstated = Some(Unstated::Members);
    assert_eq!(ir.design.features, [held]);
    assert_closed(&ir, definition.as_str(), &outcome);
}

#[test]
fn a_feature_whose_fuzzy_tolerance_parameter_is_lost_states_its_members_unstated() {
    let mut ir = CadIr::empty();
    let parameter: cadmpeg_ir::design::parameter::DesignParameter = json::from_value(json!({
        "id": "test:design:parameter#fuzzy",
        "scope": "test:model:definition#part",
        "kind": {"kind": "integer"},
        "definition": {"kind": "driven"},
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap();
    ir.design.parameters.push(parameter.clone());
    let mut held = feature(
        "held",
        json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
    );
    held.definition.fuzzy_tolerance = Some(cadmpeg_ir::design::feature::FuzzyTolerance::Explicit(
        cadmpeg_ir::design::dimension::Dimension::Parameter(parameter.id.clone()),
    ));
    ir.design.features.push(held.clone());
    let outcome = lose(
        &mut ir,
        &seed("design", "parameters", parameter.id.as_str()),
    );
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    held.definition.fuzzy_tolerance = None;
    held.unstated = Some(Unstated::Members);
    assert_eq!(ir.design.features, [held]);
    assert_closed(&ir, parameter.id.as_str(), &outcome);
}

#[test]
fn a_record_that_projects_a_given_up_native_record_keeps_its_values() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let native = "test:native:face#1";
    let record =
        cadmpeg_ir::NativeRecord::new(Identity::new(native).unwrap(), serde_json::Map::new())
            .unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::design::names::CodecId::new("test").unwrap())
        .set_arena_records("faces", vec![record])
        .unwrap();
    let mut projecting = unresolved("kept");
    projecting.native_ref = Some(Identity::new(native).unwrap());
    let feature = projecting.clone();
    ir.design.features.push(projecting);
    let (outcome, _) = run(
        &mut ir,
        Seed {
            arena: Arena::Native {
                codec: "test".to_owned(),
                arena: "faces".to_owned(),
            },
            id: native.to_owned(),
        },
    );
    assert!(outcome.dropped.is_empty());
    assert_eq!(
        outcome.marked,
        BTreeSet::from([feature.id.as_str().to_owned()])
    );
    let kept = ir
        .design
        .features
        .iter()
        .find(|kept| kept.id == feature.id)
        .expect("the feature stays");
    assert_eq!(kept.native_ref, None);
    assert_eq!(kept.definition, feature.definition);
    assert_closed(&ir, native, &outcome);
}

fn unresolved(name: &str) -> Feature {
    feature(
        name,
        json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
    )
}

fn datum_pick(of: &Feature) -> serde_json::Value {
    json!({"target": {"kind": "datum", "value": {"feature": of.id.as_str()}}})
}

fn datum_plane(name: &str, picks: &[serde_json::Value]) -> Feature {
    feature(
        name,
        json!({
            "kind": "datum",
            "value": {
                "element": {"kind": "plane", "value": {
                    "after": [],
                    "resolved_in": {},
                    "inputs": [{
                        "role": {"subject": "whole", "relation": {"kind": "coincident"}},
                        "reference": {"kind": "picks", "value": {
                            "at": {"kind": "current"},
                            "picks": {"kind": "named", "value": picks}
                        }}
                    }]
                }},
                "native_options": {},
                "source_settings": {}
            }
        }),
    )
}

fn plane_picks(feature: &Feature) -> serde_json::Value {
    let operation =
        cadmpeg_ir::hash::finite_json::to_json_value(&feature.definition.operation).unwrap();
    operation
        .pointer("/value/element/value/inputs/0/reference/value/picks/value")
        .cloned()
        .expect("the plane's picks")
}

#[test]
fn a_pick_of_a_lost_record_with_a_native_name_states_its_target_native() {
    let mut ir = CadIr::empty();
    let base = unresolved("base");
    let mut pick = datum_pick(&base);
    pick["native"] = native_name("Plane1");
    let plane = datum_plane("plane", &[pick]);
    ir.design.features = vec![base.clone(), plane.clone()];
    let (outcome, _) = run(&mut ir, seed("design", "features", base.id.as_str()));
    assert!(outcome.dropped.is_empty());
    assert_eq!(
        outcome.marked,
        BTreeSet::from([plane.id.as_str().to_owned()])
    );
    let native =
        json::to_value(cadmpeg_ir::design::selection::PickTarget::Native { within: None }).unwrap();
    assert_eq!(
        plane_picks(&ir.design.features[0]),
        json!([{"target": native, "native": native_name("Plane1")}])
    );
    assert_closed(&ir, base.id.as_str(), &outcome);
}

#[test]
fn an_unordered_selection_loses_only_the_pick_of_a_lost_record() {
    let mut ir = CadIr::empty();
    let base = unresolved("base");
    let other = unresolved("other");
    let picks: Vec<cadmpeg_ir::design::selection::Picked> =
        json::from_value(json!([datum_pick(&base), datum_pick(&other)])).unwrap();
    let picks =
        cadmpeg_ir::design::selection::Members::<_, cadmpeg_ir::design::selection::Unordered>::new(
            picks,
        )
        .unwrap();
    let cut = feature(
        "cut",
        json!({"kind": "delete_bodies", "value": {
            "bodies": {"at": {"kind": "current"}, "picks": {"kind": "named", "value": picks}},
            "retain": "delete_selected",
            "native_options": {},
            "source_settings": {}
        }}),
    );
    ir.design.features = vec![base.clone(), cut.clone(), other.clone()];
    let (outcome, _) = run(&mut ir, seed("design", "features", base.id.as_str()));
    assert!(outcome.dropped.is_empty());
    assert_eq!(outcome.marked, BTreeSet::from([cut.id.as_str().to_owned()]));
    let kept = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == cut.id)
        .expect("the cut stays");
    let operation =
        cadmpeg_ir::hash::finite_json::to_json_value(&kept.definition.operation).unwrap();
    assert_eq!(
        operation.pointer("/value/bodies/picks/value"),
        Some(&json!([datum_pick(&other)]))
    );
    assert_closed(&ir, base.id.as_str(), &outcome);
}

#[test]
fn an_expression_that_names_a_lost_parameter_states_it_source() {
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect};
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
    let parameter = |name: &str, definition: serde_json::Value| -> DesignParameter {
        json::from_value(json!({
            "id": format!("test:design:parameter#{name}"),
            "scope": "test:model:definition#part",
            "kind": {"kind": "integer"},
            "definition": definition,
            "native_options": {},
            "source_settings": {}
        }))
        .unwrap()
    };
    let mut ir = CadIr::empty();
    let a = parameter("a", json!({"kind": "driven"}));
    let b = parameter(
        "b",
        json!({"kind": "expression", "value": {"kind": "neutral", "value": {
            "text": "$0",
            "refs": [{"target": {"kind": "parameter", "value": a.id.as_str()}}],
            "measures": []
        }}}),
    );
    ir.design.parameters = vec![a.clone(), b.clone()];
    let outcome = lose(&mut ir, &seed("design", "parameters", a.id.as_str()));
    assert!(outcome.dropped.is_empty());
    assert_eq!(outcome.marked, BTreeSet::from([b.id.as_str().to_owned()]));
    assert_eq!(
        ir.design.parameters[0].definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Native(
                cadmpeg_core::text::NonBlankString::new(CODEC).unwrap()
            ),
            tokens: Vec::new(),
            unplaced: Vec::new(),
        })
    );
    assert_closed(&ir, a.id.as_str(), &outcome);
}

#[test]
fn a_procedural_curve_on_a_lost_surface_states_its_definition_unknown() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let surface = ir.geometry.surfaces[0].id.as_str().to_owned();
    let spine: cadmpeg_ir::geometry::ProceduralCurve = json::from_value(json!({
        "id": "test:geometry:procedural-curve#spine",
        "definition": {"kind": "blend_spine", "blend_surface": surface}
    }))
    .unwrap();
    let owner = ir.geometry.curves.last_mut().unwrap();
    let cadmpeg_ir::geometry::CurveGeometry::Solved(solved) = owner.geometry.clone() else {
        panic!("the unit cube's curves are solved");
    };
    owner.geometry = cadmpeg_ir::geometry::CurveGeometry::Procedural {
        construction: spine.id.clone(),
        cache: Some(solved),
    };
    ir.geometry.procedural_curves.push(spine.clone());
    let outcome = lose(&mut ir, &seed("geometry", "surfaces", &surface));
    assert!(outcome.marked.contains(spine.id.as_str()));
    assert!(!outcome.dropped.contains(spine.id.as_str()));
    let kept = ir
        .geometry
        .procedural_curves
        .iter()
        .find(|kept| kept.id == spine.id)
        .expect("the spine stays");
    assert_eq!(
        cadmpeg_ir::hash::finite_json::to_json_value(kept.definition()).unwrap(),
        json!({"kind": "unknown"})
    );
    assert_closed(&ir, &surface, &outcome);
}

#[test]
fn a_name_of_a_lost_feature_keeps_its_native_name_or_is_released() {
    let mut ir = CadIr::empty();
    let base = unresolved("base");
    ir.design.features = vec![base.clone()];
    let generated =
        json!({"kind": "generated", "value": {"kind": "face", "feature": base.id.as_str()}});
    ir.design.names = json::from_value(json!([
        [{"kind": "face", "value": "test:geometry:face#1"},
         {"name": generated, "native": native_name("Face1")}],
        [{"kind": "face", "value": "test:geometry:face#2"}, {"name": generated}]
    ]))
    .unwrap();
    let (outcome, _) = run(&mut ir, seed("design", "features", base.id.as_str()));
    assert!(outcome.dropped.is_empty());
    assert_eq!(
        cadmpeg_ir::hash::finite_json::to_json_value(&ir.design.names).unwrap(),
        json!([[{"kind": "face", "value": "test:geometry:face#1"}, {"native": native_name("Face1")}]])
    );
    assert_closed(&ir, base.id.as_str(), &outcome);
}

#[test]
fn a_native_record_that_states_a_lost_id_is_kept() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let point = ir.geometry.points[0].id.as_str().to_owned();
    let native = "test:native:mark#1";
    let record = cadmpeg_ir::NativeRecord::new(
        Identity::new(native).unwrap(),
        [("at".to_owned(), json!(point))].into_iter().collect(),
    )
    .unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::design::names::CodecId::new("test").unwrap())
        .set_arena_records("marks", vec![record])
        .unwrap();
    let (outcome, _) = run(&mut ir, seed("geometry", "points", &point));
    assert!(!outcome.dropped.contains(native));
    assert!(!outcome.marked.contains(native));
    assert!(holds(&ir, native));
    assert_closed(&ir, &point, &outcome);
}

/// A carrier that names a given-up construction is stated in the form that
/// holds only what was read (§3.3): its retained cache where it holds one,
/// and `Unknown` otherwise. It keeps its place: the edge on it stays.
#[test]
fn a_carrier_on_a_lost_construction_states_its_retained_cache() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    for retained in [true, false] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let spine: cadmpeg_ir::geometry::ProceduralCurve = json::from_value(json!({
            "id": "test:geometry:procedural-curve#spine",
            "definition": {"kind": "unknown"}
        }))
        .unwrap();
        let owner = ir.geometry.curves.last_mut().unwrap();
        let CurveGeometry::Solved(solved) = owner.geometry.clone() else {
            panic!("the unit cube's curves are solved");
        };
        owner.geometry = CurveGeometry::Procedural {
            construction: spine.id.clone(),
            cache: retained.then(|| solved.clone()),
        };
        let owner = owner.id.clone();
        ir.geometry.procedural_curves.push(spine.clone());
        let curves = ir.geometry.curves.len();
        let edges = ir.geometry.edges.len();
        let (outcome, _) = run(
            &mut ir,
            seed("geometry", "procedural_curves", spine.id.as_str()),
        );
        assert!(outcome.marked.contains(owner.as_str()), "{outcome:?}");
        assert!(outcome.dropped.is_empty(), "{outcome:?}");
        assert_eq!(ir.geometry.curves.len(), curves);
        assert_eq!(ir.geometry.edges.len(), edges);
        let stated = ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == owner)
            .unwrap();
        let expected = if retained {
            solved
        } else {
            SolvedCurveGeometry::Unknown { record: None }
        };
        assert_eq!(stated.geometry, CurveGeometry::Solved(expected));
        assert_closed(&ir, spine.id.as_str(), &outcome);
    }
}

/// A carrier whose construction stays and whose cache alone names a
/// given-up record loses only its cache (§3.3).
#[test]
fn a_cache_that_names_a_lost_record_is_cleared_and_the_construction_stays() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let native = "test:native:curve#1";
    let record =
        cadmpeg_ir::NativeRecord::new(Identity::new(native).unwrap(), serde_json::Map::new())
            .unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::design::names::CodecId::new("test").unwrap())
        .set_arena_records("curves", vec![record])
        .unwrap();
    let spine: cadmpeg_ir::geometry::ProceduralCurve = json::from_value(json!({
        "id": "test:geometry:procedural-curve#spine",
        "definition": {"kind": "unknown"}
    }))
    .unwrap();
    let owner = ir.geometry.curves.last_mut().unwrap();
    owner.geometry = CurveGeometry::Procedural {
        construction: spine.id.clone(),
        cache: Some(SolvedCurveGeometry::Unknown {
            record: Some(cadmpeg_ir::ids::UnknownId::mint(native).unwrap()),
        }),
    };
    let owner = owner.id.clone();
    ir.geometry.procedural_curves.push(spine.clone());
    let (outcome, _) = run(
        &mut ir,
        Seed {
            arena: Arena::Native {
                codec: "test".to_owned(),
                arena: "curves".to_owned(),
            },
            id: native.to_owned(),
        },
    );
    assert!(outcome.marked.contains(owner.as_str()), "{outcome:?}");
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(ir.geometry.procedural_curves, std::slice::from_ref(&spine));
    let stated = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == owner)
        .unwrap();
    assert_eq!(
        stated.geometry,
        CurveGeometry::Procedural {
            construction: spine.id,
            cache: None,
        }
    );
    assert_closed(&ir, native, &outcome);
}

fn errors(ir: &CadIr) -> BTreeSet<(String, Option<String>)> {
    crate::validate::validate_neutral(ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| (finding.rule.as_str().to_owned(), finding.entity))
        .collect()
}

/// A shell whose cage is given up holds no member and states its members
/// unstated (§5.6), and the document holds no cage outside a shell.
#[test]
fn a_shell_that_loses_its_cage_states_its_members_unstated() {
    let mut ir = cadmpeg_ir::examples::directed_subd_sum().unwrap();
    let cage = ir.geometry.subds[0].id.clone();
    let holder = ir
        .geometry
        .shells
        .iter()
        .find(|shell| shell.subds().any(|held| *held == cage))
        .map(|shell| shell.id.clone())
        .unwrap();
    let before = errors(&ir);

    let (outcome, _) = run(&mut ir, seed("geometry", "subds", cage.as_str()));
    assert!(outcome.marked.contains(holder.as_str()), "{outcome:?}");
    let shell = ir
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == holder)
        .expect("the cage's shell stays");
    assert!(shell.members.is_empty());
    assert_eq!(shell.unstated, Some(Unstated::Members));
    assert!(ir.geometry.subds.is_empty());
    let after = errors(&ir);
    assert!(
        after.is_subset(&before),
        "new errors: {:?}",
        after.difference(&before).collect::<Vec<_>>()
    );
}

fn findings(
    ir: &CadIr,
    checks: &[cadmpeg_ir::report::check::Check],
) -> BTreeSet<(String, Option<String>)> {
    crate::validate::validate_neutral(ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| checks.contains(&finding.check))
        .map(|finding| (finding.rule.as_str().to_owned(), finding.entity))
        .collect()
}

#[track_caller]
fn assert_no_dangling_reference(ir: &CadIr) {
    let dangling = findings(
        ir,
        &[cadmpeg_ir::report::check::Check::ReferentialIntegrity],
    );
    assert!(dangling.is_empty(), "{dangling:#?}");
}

/// A stored state loses only the records of its delta that need a given-up
/// id, and keeps each record of its own of that id (§3.3, §5.4).
#[test]
fn a_stored_state_loses_only_what_of_its_delta_needs_a_given_up_record() {
    let (mut ir, shell, face, own) = stored_state();
    assert_no_dangling_reference(&ir);
    let (outcome, _) = run(&mut ir, seed("geometry", "shells", &shell));
    let evaluation = after_extrude(&ir).id.as_str().to_owned();
    assert!(!outcome.dropped.contains(&evaluation), "{outcome:?}");
    assert!(outcome.marked.contains(&evaluation), "{outcome:?}");
    assert!(!outcome.dropped.contains(&own), "{outcome:?}");
    assert!(
        outcome.states[&state_path(&evaluation)].0.contains(&own),
        "{outcome:?}"
    );
    assert!(delta(&ir).records.faces.is_empty());
    assert!(delta(&ir).removed.is_empty());
    assert_no_dangling_reference(&ir);

    let (mut ir, _, face_id, _) = stored_state();
    let (outcome, _) = run(&mut ir, seed("geometry", "faces", &face_id));
    let evaluation = after_extrude(&ir).id.as_str().to_owned();
    assert!(!outcome.dropped.contains(&evaluation), "{outcome:?}");
    let held: BTreeSet<&str> = delta(&ir)
        .records
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect();
    assert_eq!(held, BTreeSet::from([face.as_str(), own.as_str()]));
    assert_eq!(delta(&ir).removed.len(), 1);
    assert_no_dangling_reference(&ir);
}

/// A configuration and an arrangement that override a given-up parameter
/// lose that override: their overrides are keyed by their members' own ids
/// (§3.3).
#[test]
fn an_override_keyed_by_a_given_up_record_is_released() {
    use cadmpeg_ir::design::configuration::{
        Arrangement, ArrangementKind, Overrides, ParameterOverride,
    };
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
    use cadmpeg_ir::test_support::design::{id, parameter};

    let mut ir = cadmpeg_ir::test_support::design::document();
    let length = parameter("length", cadmpeg_ir::design::units::ValueKind::Boolean);
    let overrides = || Overrides {
        parameters: [(
            length.id.clone(),
            ParameterOverride {
                expression: Some(Expression::Neutral(Neutral(Node::Boolean(true)))),
                value: None,
            },
        )]
        .into_iter()
        .collect(),
        ..Overrides::default()
    };
    for configuration in &mut ir.design.configurations {
        configuration.overrides = overrides();
    }
    ir.design.arrangements.push(Arrangement {
        id: id("arrangement", "shown"),
        scope: id("definition", "part"),
        name: cadmpeg_core::text::NonBlankString::new("shown".to_owned()),
        kind: Some(ArrangementKind::Display),
        configuration: None,
        overrides: overrides(),
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    ir.design.parameters.push(length.clone());
    ir.finalize();
    assert_no_dangling_reference(&ir);

    let outcome = lose(&mut ir, &seed("design", "parameters", length.id.as_str()));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    let holders: BTreeSet<String> = ir
        .design
        .configurations
        .iter()
        .map(|configuration| configuration.id.as_str().to_owned())
        .chain(
            ir.design
                .arrangements
                .iter()
                .map(|arrangement| arrangement.id.as_str().to_owned()),
        )
        .collect();
    assert_eq!(holders.len(), 3);
    assert_eq!(outcome.marked, holders);
    assert!(ir
        .design
        .configurations
        .iter()
        .all(|configuration| configuration.overrides.parameters.is_empty()));
    assert!(ir.design.arrangements[0].overrides.parameters.is_empty());
    assert_no_dangling_reference(&ir);
}

#[test]
fn a_carrier_left_with_no_user_is_dropped() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].clone();
    let checks = [
        cadmpeg_ir::report::check::Check::ReferentialIntegrity,
        cadmpeg_ir::report::check::Check::CarrierReachability,
    ];
    assert!(findings(&ir, &checks).is_empty());

    let (outcome, _) = run(&mut ir, seed("geometry", "faces", face.id.as_str()));
    assert!(
        outcome.dropped.contains(face.surface.as_str()),
        "{outcome:?}"
    );
    assert!(!holds(&ir, face.surface.as_str()));
    let after = findings(&ir, &checks);
    assert!(after.is_empty(), "{after:#?}");
}

fn state_path(evaluation: &str) -> String {
    format!("design.evaluations/{evaluation}")
}

fn edges_of(ir: &CadIr, face: &str) -> BTreeSet<String> {
    let loops: BTreeSet<&str> = ir
        .geometry
        .loops
        .iter()
        .filter(|held| held.face.as_str() == face)
        .map(|held| held.id.as_str())
        .collect();
    ir.geometry
        .coedges
        .iter()
        .filter(|coedge| loops.contains(coedge.owner_loop.as_str()))
        .map(|coedge| coedge.edge.as_str().to_owned())
        .collect()
}

/// A record a delta drops is the state's own: the loss names it under its
/// state, and the document's record of the same id keeps its own mark
/// (§3.3, §5.4).
#[test]
fn a_record_a_delta_drops_leaves_the_document_record_of_its_id() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let face = ir.geometry.faces[0].clone();
    let edges = edges_of(&ir, face.id.as_str());
    let neighbour = ir
        .geometry
        .faces
        .iter()
        .find(|other| other.id != face.id && !edges_of(&ir, other.id.as_str()).is_disjoint(&edges))
        .expect("a face that shares an edge")
        .clone();
    ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta
        .records
        .faces = vec![cadmpeg_ir::topology::Face {
        surface: neighbour.surface.clone(),
        ..face.clone()
    }];
    ir.finalize();

    let outcome = lose(
        &mut ir,
        &seed("geometry", "surfaces", neighbour.surface.as_str()),
    );
    let evaluation = after_extrude(&ir).id.as_str().to_owned();
    let id = face.id.as_str().to_owned();
    assert!(
        outcome.dropped.contains(neighbour.id.as_str()),
        "{outcome:?}"
    );
    assert!(!outcome.dropped.contains(&id), "{outcome:?}");
    assert!(!outcome.marked.contains(&id), "{outcome:?}");
    assert!(outcome.marked.contains(&evaluation), "{outcome:?}");
    let (dropped, _) = &outcome.states[&state_path(&evaluation)];
    assert_eq!(dropped, &BTreeSet::from([id.clone()]));
    assert!(ir.geometry.faces.iter().any(|held| held.id == face.id));
    assert!(delta(&ir).records.faces.is_empty());
    assert_no_dangling_reference(&ir);
}

#[test]
fn a_carrier_a_delta_leaves_with_no_user_is_dropped() {
    let (mut ir, shell, face, own) = stored_state();
    let carrier = cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("test:design:surface#delta").unwrap(),
        ..ir.geometry.surfaces[0].clone()
    };
    let records = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta
        .records;
    records.surfaces = vec![carrier.clone()];
    for held in &mut records.faces {
        if held.id.as_str() == own {
            held.surface = carrier.id.clone();
        }
    }
    ir.finalize();

    let (outcome, _) = run(&mut ir, seed("geometry", "shells", &shell));
    let evaluation = after_extrude(&ir).id.as_str().to_owned();
    let (dropped, _) = &outcome.states[&state_path(&evaluation)];
    assert_eq!(
        dropped,
        &BTreeSet::from([face, own, carrier.id.as_str().to_owned()])
    );
    assert!(!outcome.dropped.contains(carrier.id.as_str()));
    assert!(delta(&ir).records.surfaces.is_empty());
    let naming: Vec<String> = crate::validate::validate_neutral(&ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.contains(carrier.id.as_str()))
        .collect();
    assert!(naming.is_empty(), "{naming:#?}");
}

fn resolved_findings(ir: &CadIr) -> BTreeSet<String> {
    crate::validate::validate_neutral(ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.contains("resolved state"))
        .collect()
}

/// Asserts that the fixture's stored state lists every record of the
/// document geometry as removed, and keeps no entry that names one: the
/// geometry's one body reaches each of its records, so a state without that
/// body holds none of them (§5.4, §5.6, §8.1).
fn assert_base_withdrawn(ir: &CadIr) {
    let ids = cadmpeg_ir::queries::entities::ids(&ir.geometry);
    let removed: BTreeSet<String> = delta(ir)
        .removed
        .iter()
        .map(|record| record.id().to_owned())
        .collect();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(removed, ids);
    assert_eq!(delta(ir).removed.len(), ids.len());
    assert!(delta(ir).owners.is_empty(), "{:?}", delta(ir).owners);
    assert!(delta(ir).members.is_empty(), "{:?}", delta(ir).members);
    assert!(delta(ir).instance_bodies.is_empty());
    for (entity, entry) in &delta(ir).names {
        assert!(
            !ids.contains(entity.id()) || entry.is_none(),
            "the state names the withdrawn {entity:?}"
        );
    }
    for entity in ir.design.names.entries().keys() {
        if ids.contains(entity.id()) {
            assert_eq!(delta(ir).names.get(entity), Some(&None), "{entity:?}");
        }
    }
}

/// An owner entry of a delta that names a given-up definition takes its body
/// out of the state: the delta drops its own body, lists the base body and
/// every record only it reaches as removed, and keeps no owner entry of
/// either (§5.4, §5.6, §8.1).
#[test]
fn an_owner_entry_of_a_given_up_definition_takes_its_body_out_of_the_state() {
    use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::test_support::design::id;

    let mut ir = cadmpeg_ir::test_support::design::document();
    let other: ProductDefinitionId = id("definition", "other");
    ir.model
        .product_definitions
        .push(ProductDefinition::new(other.clone(), Storage::Embedded));
    let base = ir.geometry.bodies[0].id.clone();
    let own = cadmpeg_ir::topology::Body {
        id: BodyId::mint("test:design:body#delta").unwrap(),
        ..ir.geometry.bodies[0].clone()
    };
    let stored = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta;
    stored.records.bodies = vec![own.clone()];
    stored.owners = BTreeMap::from([
        (base.clone(), Some(other.clone())),
        (own.id.clone(), Some(other.clone())),
    ]);
    ir.finalize();
    assert_no_dangling_reference(&ir);
    let before = resolved_findings(&ir);

    let outcome = lose(
        &mut ir,
        &seed("model", "product_definitions", other.as_str()),
    );
    let evaluation = after_extrude(&ir).id.as_str().to_owned();
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(outcome.marked, BTreeSet::from([evaluation.clone()]));
    let (dropped, _) = &outcome.states[&state_path(&evaluation)];
    assert!(dropped.contains(own.id.as_str()), "{dropped:?}");
    assert!(dropped.contains(base.as_str()), "{dropped:?}");
    assert!(delta(&ir).records.bodies.is_empty());
    assert_base_withdrawn(&ir);
    assert!(resolved_findings(&ir).is_subset(&before));
    assert_no_dangling_reference(&ir);
}

/// A member entry of a delta that names a given-up definition, for an
/// occurrence that stays, has no form: the state holds no occurrence without
/// its owner (§8.1), and no delta states that an occurrence leaves a state
/// (§5.4, §6.7). The give-up drops the whole stored state and names the
/// occurrence in its loss.
#[test]
fn a_member_entry_of_a_given_up_definition_drops_the_state() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::test_support::design::id;

    let mut ir = cadmpeg_ir::test_support::design::document();
    let other: ProductDefinitionId = id("definition", "other");
    ir.model
        .product_definitions
        .push(ProductDefinition::new(other.clone(), Storage::Embedded));
    let base = ir.geometry.bodies[0].id.clone();
    let occurrence: OccurrenceId = id("occurrence", "member");
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence.clone()),
        configuration: None,
    }]);
    let stored = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta;
    stored.members = BTreeMap::from([(occurrence.clone(), Some(other.clone()))]);
    stored.instance_bodies = BTreeMap::from([(path, Some(vec![base]))]);
    ir.finalize();
    let evaluation = after_extrude(&ir).id.as_str().to_owned();

    let outcome = lose(
        &mut ir,
        &seed("model", "product_definitions", other.as_str()),
    );
    assert!(outcome.dropped.contains(&evaluation), "{outcome:?}");
    assert!(!ir
        .design
        .evaluations
        .iter()
        .any(|stored| stored.id.as_str() == evaluation));
    assert!(
        outcome.tail.contains(&format!(
            "state {evaluation} dropped: its delta cannot state that [{}] leave it",
            occurrence.as_str()
        )),
        "{}",
        outcome.tail
    );
    assert_closed(&ir, other.as_str(), &outcome);
}

mod lost_pmi;
mod lost_product_members;
mod marks;
