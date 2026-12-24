// SPDX-License-Identifier: Apache-2.0
//! A state held in full is stated as a delta over its base, and a chain
//! bases each state on the one stated before it (§5.4).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{LimitScope, ResourceDimension, ResourceLimits};
use cadmpeg_core::serde_erase::json;

use super::{BaseChain, HeldChain, HeldState, StateBase, StateContent, StateDelta};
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
fn a_held_chain_bases_each_state_on_the_one_stated_before_it() {
    let end = cube();
    let later = edited(&end);
    let mut earlier = later.clone();
    earlier.points.remove(1);
    let at = Position::Start(ContainerId::try_from("test:design:container#1".to_owned()).unwrap());
    let bases = BaseChain::new(
        StateBase::Current(at.clone()),
        0,
        &ResourceLimits::default(),
    );
    let mut chain = HeldChain::new(bases, held(end.clone()));
    assert_eq!(
        chain.push(evaluation(1), held(later.clone())).unwrap(),
        StateContent {
            base: StateBase::Current(at),
            delta: StateDelta::between(&held(later.clone()), &held(end)),
        }
    );
    let second = chain.push(evaluation(2), held(earlier)).unwrap();
    assert_eq!(second.base, StateBase::Evaluation(evaluation(1)));
    assert_eq!(second.delta.records, Topology::default());
    assert_eq!(
        second.delta.removed,
        vec![RecordRef::Point(later.points[1].id.clone())]
    );
}

#[test]
fn a_base_chain_refuses_the_evaluation_past_the_ceiling() {
    let limits = ResourceLimits {
        max_state_chain_depth: 3,
        ..ResourceLimits::default()
    };
    let mut bases = BaseChain::new(StateBase::Evaluation(evaluation(1)), 1, &limits);
    assert_eq!(bases.room(), 2);
    for (id, base) in [(2, 1), (3, 2)] {
        assert_eq!(
            bases.link(evaluation(id)).unwrap(),
            StateBase::Evaluation(evaluation(base))
        );
    }
    assert_eq!(bases.room(), 0);
    let refusal = bases.link(evaluation(4)).unwrap_err();
    assert_eq!(refusal.scope, LimitScope::Session);
    assert_eq!(refusal.dimension, ResourceDimension::RecursionDepth);
    assert_eq!((refusal.limit, refusal.used, refusal.additional), (3, 3, 1));
}
