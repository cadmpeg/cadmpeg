// SPDX-License-Identifier: Apache-2.0
//! A state held in full is stated as a delta over the state after it, and a
//! chain-back chain bases each state on the one stated before it (§5.4).

use std::collections::BTreeMap;

use cadmpeg_core::serde_erase::json;

use super::{ChainBack, HeldState, StateBase, StateContent, StateDelta};
use crate::design::ids::{ContainerId, EvaluationId};
use crate::design::names::{NameEntry, NativeName, NativeNameValue};
use crate::design::refs::{EntityRef, Position, RecordRef};
use crate::document::Topology;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, ProceduralCurve, ProceduralSurface};
use crate::ids::{FaceId, ProceduralCurveId, ProceduralSurfaceId};
use crate::math::Point3;
use crate::units::FinitePoint3;

fn cube() -> Topology {
    crate::examples::unit_cube().unwrap().geometry
}

fn held(records: Topology) -> HeldState {
    HeldState {
        records,
        names: BTreeMap::new(),
    }
}

fn entry(value: i64) -> NameEntry {
    NameEntry {
        name: None,
        native: Some(NativeName {
            codec: crate::codec_id!("test"),
            value: NativeNameValue::Integers(vec![value]),
        }),
    }
}

fn face(key: &str) -> EntityRef {
    EntityRef::Face(FaceId::try_from(format!("test:design:face#{key}")).unwrap())
}

fn evaluation(key: u32) -> EvaluationId {
    EvaluationId::try_from(format!("test:design:evaluation#{key}")).unwrap()
}

/// `base` with its first point moved and its last vertex dropped.
fn edited(base: &Topology) -> Topology {
    let mut state = base.clone();
    state.points[0].set_position(FinitePoint3::new(Point3::new(-1.0, -2.0, -3.0)).unwrap());
    state.vertices.pop();
    state
}

#[test]
fn between_equal_states_is_empty() {
    let state = held(cube());
    assert_eq!(StateDelta::between(&state, &state), StateDelta::default());
}

#[test]
fn between_holds_changed_records_and_removes_absent_ones() {
    let base = cube();
    let state = edited(&base);
    let delta = StateDelta::between(&held(state.clone()), &held(base.clone()));
    let mut expected = Topology::default();
    expected.points.push(state.points[0].clone());
    assert_eq!(delta.records, expected);
    let dropped = base.vertices.last().unwrap().id.clone();
    assert_eq!(delta.removed, vec![RecordRef::Vertex(dropped)]);
}

#[test]
fn a_changed_procedural_construction_or_carrier_keeps_its_pair_on_the_wire() {
    let mut base = cube();
    let curve = base.curves[0].id.clone();
    let surface = base.surfaces[0].id.clone();
    base.add_procedural_curve(
        &curve,
        ProceduralCurve::new(
            ProceduralCurveId::mint("test:design:construction#curve").unwrap(),
            ProceduralCurveDefinition::Exact { cache: None },
        ),
    )
    .unwrap();
    let direct = base.curves[1].id.clone();
    let direct_construction = ProceduralCurveId::mint("test:design:construction#direct").unwrap();
    base.curves[1].geometry = CurveGeometry::Procedural {
        construction: direct_construction.clone(),
        cache: None,
    };
    base.add_procedural_curve(
        &direct,
        ProceduralCurve::new(
            direct_construction,
            ProceduralCurveDefinition::Exact { cache: None },
        ),
    )
    .unwrap();
    base.add_procedural_surface(
        &surface,
        ProceduralSurface::new(
            ProceduralSurfaceId::mint("test:design:construction#surface").unwrap(),
            ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            },
            None,
        ),
    )
    .unwrap();
    assert!(base.surfaces[0].geometry.solved_cache().is_some());
    let mut state = base.clone();
    state.procedural_curves[0].edit_definition(|definition| {
        *definition = ProceduralCurveDefinition::Exact {
            cache: Some(
                crate::geometry::legacy_cache::LegacyCache::try_new(0.01).expect("admissible"),
            ),
        };
    });
    state.curves[1].parameter_range =
        Some(crate::topology::IncreasingParameterInterval::new([0.0, 1.0]).expect("increasing"));
    state.surfaces[0].source_object = Some(crate::provenance::SourceObjectAssociation {
        geometry_role: None,
        format: crate::codec_id!("test"),
        object_id: cadmpeg_core::text::NonBlankString::new("earlier surface").expect("nonempty"),
        instance_path: Vec::new(),
    });
    let delta = StateDelta::between(&held(state.clone()), &held(base));
    assert_eq!(delta.records.curves, state.curves[..2]);
    assert_eq!(delta.records.surfaces, state.surfaces[..1]);
    assert_eq!(
        delta.records.procedural_curves,
        state.procedural_curves[..1]
    );
    assert_eq!(delta.records.procedural_surfaces, state.procedural_surfaces);
    assert!(delta.removed.is_empty());
    let wire = json::to_vec(&delta).unwrap();
    let read: StateDelta = json::from_slice(&wire).unwrap();
    assert_eq!(read, delta);
}

#[test]
fn between_sets_differing_names_and_clears_absent_ones() {
    let base = HeldState {
        records: Topology::default(),
        names: BTreeMap::from([(face("a"), entry(1)), (face("b"), entry(2))]),
    };
    let state = HeldState {
        records: Topology::default(),
        names: BTreeMap::from([(face("a"), entry(1)), (face("c"), entry(3))]),
    };
    assert_eq!(
        StateDelta::between(&state, &base).names,
        BTreeMap::from([(face("b"), None), (face("c"), Some(entry(3)))])
    );
}

#[test]
fn chain_back_bases_each_state_on_the_one_stated_before_it() {
    let end = cube();
    let later = edited(&end);
    let mut earlier = later.clone();
    earlier.points.remove(1);
    let at = Position::Start(ContainerId::try_from("test:design:container#1".to_owned()).unwrap());
    let mut chain = ChainBack::new(StateBase::Current(at.clone()), held(end.clone()));
    assert_eq!(
        chain.push(evaluation(1), held(later.clone())),
        StateContent {
            base: StateBase::Current(at),
            delta: StateDelta::between(&held(later.clone()), &held(end)),
        }
    );
    let second = chain.push(evaluation(2), held(earlier));
    assert_eq!(second.base, StateBase::Evaluation(evaluation(1)));
    assert_eq!(second.delta.records, Topology::default());
    assert_eq!(
        second.delta.removed,
        vec![RecordRef::Point(later.points[1].id.clone())]
    );
}

/// `topology` with each arena sorted by id, as a held state's.
fn by_id(mut topology: Topology) -> Topology {
    topology.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    topology.regions.sort_by(|a, b| a.id.cmp(&b.id));
    topology.shells.sort_by(|a, b| a.id.cmp(&b.id));
    topology.faces.sort_by(|a, b| a.id.cmp(&b.id));
    topology.loops.sort_by(|a, b| a.id.cmp(&b.id));
    topology.coedges.sort_by(|a, b| a.id.cmp(&b.id));
    topology.edges.sort_by(|a, b| a.id.cmp(&b.id));
    topology.vertices.sort_by(|a, b| a.id.cmp(&b.id));
    topology.points.sort_by(|a, b| a.id.cmp(&b.id));
    topology.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    topology.curves.sort_by(|a, b| a.id.cmp(&b.id));
    topology
}

#[test]
fn a_chain_told_which_records_changed_states_the_contents_of_a_full_comparison() {
    let at = Position::Start(ContainerId::try_from("test:design:container#1".to_owned()).unwrap());
    let end = by_id(cube());
    let mut later = by_id(edited(&end));
    let mut added = later.points[1].clone();
    added.id = crate::ids::PointId::try_from("test:design:point#added".to_owned()).unwrap();
    later.points.push(added.clone());
    let later = by_id(later);
    let mut earlier = later.clone();
    earlier.points.retain(|point| point.id != added.id);
    earlier.faces.pop();
    let mut full = ChainBack::new(StateBase::Current(at.clone()), held(end.clone()));
    let mut told = ChainBack::new(StateBase::Current(at), held(end.clone()));
    let moved = later.points[0].id.clone();
    for (key, state, changed) in [
        (1, later, vec![moved.as_str().to_owned()]),
        (2, earlier.clone(), Vec::new()),
        (3, end, vec![moved.as_str().to_owned()]),
    ] {
        let content = full.push(evaluation(key), held(state.clone()));
        assert_eq!(
            told.push_changed(evaluation(key), held(state), |id| changed
                .iter()
                .any(|changed| changed == id)),
            content
        );
    }
    let unsorted = edited(&cube());
    let content = full.push(evaluation(4), held(unsorted.clone()));
    assert_eq!(
        told.push_changed(evaluation(4), held(unsorted), |_| true),
        content
    );
}
