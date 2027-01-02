// SPDX-License-Identifier: Apache-2.0

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::{BodyKind, Coedge};

use super::*;
use crate::feature::history_states::StateRef;
use crate::feature::node::{Node, NodeKind};
use crate::kernel::parse_carrier;
use crate::test_support::history_carrier::{
    carrier_bytes, carrier_bytes_with_name, framed_carrier, CURRENT_BODY_KEY, SPHERE_BODY_KEY,
};
use cadmpeg_ir::topology::Sense;

fn feature(native: &str) -> Node {
    Node {
        suppressed: Some(false),
        placed: true,
        ..crate::test_support::records::node(
            &format!("inventor:model:feature#{native}"),
            native,
            NodeKind::Sketch,
        )
    }
}

fn record(kind: &str, native: &str, before: Option<u32>, key: Option<i64>) -> FeatureHistoryState {
    FeatureHistoryState {
        id: format!("inventor:pmdc:feature-history-state#{native}"),
        feature: native.to_owned(),
        source_index: 1,
        kind: kind.to_owned(),
        state_after: Some(StateRef {
            ordinal: before.map_or(0, |ordinal| ordinal + 1),
            state_id: 0,
        }),
        state_before: before,
        body_key: key,
        result_key: None,
        binding: Binding::Bound,
    }
}

#[test]
fn a_split_takes_the_state_before_and_a_base_the_state_after() {
    let records = [
        record(SPLIT_TAG, "split", Some(3), Some(9)),
        record(BASE_TAG, "base", Some(1), Some(4)),
        record(NATIVE_BASE_KIND, "native-base", None, Some(5)),
        record("extrusion", "other", Some(2), Some(6)),
    ];
    let mut outcome = Outcome::default();
    let wants = wants(&records, &mut outcome);
    let found = wants
        .iter()
        .map(|want| (want.record, want.role, want.ordinal, want.key))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (0, Role::Split, 3, 9),
            (1, Role::Base, 2, 4),
            (2, Role::Base, 0, 5)
        ]
    );
    assert_eq!(outcome.requested, 3);
}

#[test]
fn a_stated_result_key_marks_the_sole_body_request_as_stated() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    let mut stated = record("extrude", "stated", Some(0), None);
    stated.result_key = Some(9);
    let records = [stated, record("extrude", "assumed", Some(0), None)];
    let mut index = StateIndex::default();
    index.states.push(IndexedState {
        state_id: 0,
        body_keys: vec![9],
    });
    index.states.push(IndexedState {
        state_id: 1,
        body_keys: vec![9],
    });
    let mut requested = Vec::new();
    let mut outcome = Outcome::default();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    let found = requested
        .iter()
        .map(|want| (want.record, want.role, want.key, want.stated))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [(0, Role::Result, 9, true), (1, Role::Result, 9, false)]
    );
    assert_eq!(outcome.requested, 2);
}

#[test]
fn a_step_that_changes_the_sole_part_solid_states_its_result() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    use crate::feature::step_effects::StepEffect;
    let mut index = StateIndex::default();
    index.states.push(IndexedState {
        state_id: 0,
        body_keys: vec![9],
    });
    for (effect, stored_key, stated) in [
        (Some(StepEffect::ChangesSolid), None, true),
        (Some(StepEffect::ChangesSolid), Some(11), false),
        (Some(StepEffect::AttributesOnly), None, false),
        (Some(StepEffect::NoPartSolidTouched), None, false),
        (None, None, false),
    ] {
        let records = [record("rib", "rib", None, stored_key)];
        let effects = effect
            .map(|effect| ("rib".to_owned(), effect))
            .into_iter()
            .collect();
        let mut requested = Vec::new();
        let mut outcome = Outcome::default();
        result_requests(&records, &index, &effects, &mut requested, &mut outcome);
        let found = requested
            .iter()
            .map(|want| (want.role, want.key, want.stated))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [(Role::Result, 9, stated)],
            "effect {effect:?} stored key {stored_key:?}"
        );
    }
}

#[test]
fn a_step_that_makes_the_sole_body_states_its_result() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    for (keys_before, stored_key, stated) in [
        (vec![], None, true),
        (vec![4], None, true),
        (vec![9], None, false),
        (vec![], Some(11), false),
    ] {
        let mut index = StateIndex::default();
        for (state_id, body_keys) in [(0, keys_before.clone()), (1, vec![9])] {
            index.states.push(IndexedState {
                state_id,
                body_keys,
            });
        }
        let records = [record("composite", "composite", Some(0), stored_key)];
        let mut requested = Vec::new();
        let mut outcome = Outcome::default();
        result_requests(
            &records,
            &index,
            &BTreeMap::new(),
            &mut requested,
            &mut outcome,
        );
        let found = requested
            .iter()
            .map(|want| (want.role, want.key, want.stated))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [(Role::Result, 9, stated)],
            "before {keys_before:?} stored key {stored_key:?}"
        );
    }
}

#[test]
fn requests_over_the_cap_are_counted_as_bounded() {
    let records = (0..=MAX_HISTORY_BODIES)
        .map(|index| record(BASE_TAG, &format!("base{index}"), Some(0), Some(7)))
        .collect::<Vec<_>>();
    let mut built = Built::default();
    let requested = wants(&records, &mut built.outcome);
    let wants = bound(requested, &mut built, &records).expect("bound");
    assert_eq!(wants.len(), MAX_HISTORY_BODIES);
    assert_eq!(built.outcome.requested, MAX_HISTORY_BODIES + 1);
    assert_eq!(built.outcome.bounded, 1);
    let first_bounded = format!("inventor:history-body:nest#h{MAX_HISTORY_BODIES:04}");
    assert_eq!(
        given_up(&built),
        [(first_bounded.as_str(), Unbuilt::Bounded)]
    );
}

fn given_up(built: &Built) -> Vec<(&str, Unbuilt)> {
    built
        .unbuilt
        .iter()
        .map(|(id, why, _)| (id.as_str(), *why))
        .collect()
}

fn cube() -> cadmpeg_ir::brep::Topology {
    cadmpeg_ir::examples::unit_cube().expect("cube").geometry
}

fn measure_cube(geometry: &cadmpeg_ir::brep::Topology) -> Result<Option<Extent>, Unbuilt> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let body = geometry.bodies[0].id.as_str().to_owned();
    measure(&ctx, geometry, &body).expect("the measure runs")
}

#[test]
fn a_body_that_leads_to_another_body_is_not_closed() {
    let mut geometry = cube();
    let mut other = geometry.bodies[0].clone();
    other.id = "inventor:brep:entity#other".try_into().expect("identity");
    let region = cadmpeg_ir::topology::Region::new(
        "inventor:brep:entity#other-region"
            .try_into()
            .expect("identity"),
        other.id.clone(),
        Vec::new(),
    );
    geometry.shells[0].region = region.id.clone();
    geometry.regions.push(region);
    geometry.bodies.push(other);
    assert_eq!(
        measure_cube(&geometry),
        Err(Unbuilt::NotClosed(Open::Reference))
    );
}

fn alone_on_first_edge(geometry: &mut cadmpeg_ir::brep::Topology) {
    let edge = geometry.edges[0].id.clone();
    let members = geometry
        .coedges
        .iter()
        .enumerate()
        .filter(|(_, coedge)| coedge.edge == edge)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 2);
    let free: cadmpeg_ir::ids::EdgeId = "inventor:brep:entity#free".try_into().expect("identity");
    geometry.coedges[members[1]].edge = free.clone();
    for &member in &members {
        geometry.coedges[member].radial_next = geometry.coedges[member].id.clone();
    }
    geometry.edges.push(cadmpeg_ir::topology::Edge {
        ends: geometry.edges[0].ends.clone(),
        ..cadmpeg_ir::topology::Edge::new(free, EdgeCarrier::Free)
    });
}

fn collapse_first_edge(geometry: &mut cadmpeg_ir::brep::Topology) {
    let start = geometry.edges[0].ends.as_ref().expect("ends").start.clone();
    geometry.edges[0].ends = Some(cadmpeg_ir::topology::EdgeEnds {
        start: start.clone(),
        end: start,
    });
}

fn carrier_on_first_edge(
    geometry: &mut cadmpeg_ir::brep::Topology,
    name: &str,
    solved: cadmpeg_ir::geometry::SolvedCurveGeometry,
    range: Option<[f64; 2]>,
) {
    let owned = format!("inventor:brep:entity#{name}");
    let id = owned.as_str().try_into().expect("curve id");
    geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
        id,
        cadmpeg_ir::geometry::CurveGeometry::Solved(solved),
    ));
    let curve = geometry.curves.last().expect("curve").id.clone();
    geometry.edges[0].carrier = EdgeCarrier::new(Some(curve), range).expect("carrier");
}

#[test]
fn a_point_loop_on_an_edge_collapsed_to_a_point_is_closed() {
    let mut geometry = cube();
    alone_on_first_edge(&mut geometry);
    collapse_first_edge(&mut geometry);
    carrier_on_first_edge(
        &mut geometry,
        "point",
        cadmpeg_ir::geometry::SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            )
            .expect("point"),
        ),
        None,
    );
    assert!(matches!(measure_cube(&geometry), Ok(Some(_))));
}

#[test]
fn a_self_partnered_coedge_on_a_full_circle_edge_is_not_closed() {
    let mut geometry = cube();
    alone_on_first_edge(&mut geometry);
    collapse_first_edge(&mut geometry);
    let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("circle");
    carrier_on_first_edge(
        &mut geometry,
        "circle",
        cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle),
        Some([-std::f64::consts::PI, std::f64::consts::PI]),
    );
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

fn join_edges(geometry: &mut cadmpeg_ir::brep::Topology, into: usize, from: usize) {
    let [into, from] = [into, from].map(|index| geometry.edges[index].id.clone());
    for coedge in &mut geometry.coedges {
        if coedge.edge == from {
            coedge.edge = into.clone();
        }
    }
    geometry.edges.retain(|edge| edge.id != from);
}

fn first_edge_uses(geometry: &mut cadmpeg_ir::brep::Topology) -> Vec<&mut Coedge> {
    let edge = geometry.edges[0].id.clone();
    geometry
        .coedges
        .iter_mut()
        .filter(|coedge| coedge.edge == edge)
        .collect()
}

#[test]
fn a_solid_that_touches_itself_along_an_edge_is_closed() {
    let mut geometry = cube();
    join_edges(&mut geometry, 0, 1);
    assert!(matches!(measure_cube(&geometry), Ok(Some(_))));
    let mut uses = first_edge_uses(&mut geometry);
    assert_eq!(uses.len(), 4);
    for coedge in &mut uses {
        coedge.sense = Sense::Forward;
    }
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

#[test]
fn a_sheet_has_border_edges_and_no_edge_with_more_than_two_uses() {
    let mut geometry = cube();
    alone_on_first_edge(&mut geometry);
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
    geometry.bodies[0].kind = BodyKind::Sheet;
    assert!(matches!(measure_cube(&geometry), Ok(Some(_))));
    join_edges(&mut geometry, 1, 2);
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

#[test]
fn a_body_whose_radial_ring_crosses_edges_is_not_closed() {
    let mut geometry = cube();
    let edge = geometry.edges[0].id.clone();
    let [on, off] = [true, false].map(|on| {
        (geometry.coedges.iter())
            .position(|coedge| (coedge.edge == edge) == on)
            .expect("a coedge")
    });
    geometry.coedges[on].radial_next = geometry.coedges[off].id.clone();
    assert!(matches!(
        measure_cube(&geometry),
        Err(Unbuilt::NotClosed(_))
    ));
}

#[test]
fn a_wire_body_is_not_closed() {
    let mut geometry = cube();
    geometry.bodies[0].kind = BodyKind::Wire;
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Kind)));
}

fn build_from(
    width: RefWidth,
    dangling: bool,
    records: &[FeatureHistoryState],
    features: &[Node],
) -> Built {
    let payload = framed_carrier(&carrier_bytes(width, dangling));
    build_with_budget(&payload, &DecodePolicy::default(), records, features)
}

fn build_with_budget(
    payload: &[u8],
    policy: &DecodePolicy,
    records: &[FeatureHistoryState],
    features: &[Node],
) -> Built {
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(payload, &arena, policy).expect("carrier fits policy");
    let carrier =
        parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 1, 0, 18).expect("carrier parses");
    let header = carrier.header.as_ref().expect("header parses");
    let window = carrier.bytes.window();
    let crate::feature::history_states::Framing::Framed(framed) =
        crate::feature::history_states::frame_chain(&ctx, window, header.width).expect("frame")
    else {
        panic!("the chain frames");
    };
    let crate::feature::history_states::Prepared::Ready(chain) =
        crate::feature::history_states::prepare(&ctx, &framed, window, header.width, None)
            .expect("prepare")
    else {
        panic!("the chain closes");
    };
    let closed = crate::feature::history_states::Closed::new(
        *chain,
        crate::feature::history_states::StateIndex::default(),
        header.metadata.save_format_version,
    );
    let built = build(&ctx, &carrier, &closed, records, &BTreeMap::new(), features).expect("build");
    assert!(ctx.resource_refusal().is_none());
    built
}

fn split(key: i64) -> FeatureHistoryState {
    let mut state = record(SPLIT_TAG, "split", Some(0), Some(key));
    state.state_after = Some(StateRef {
        ordinal: 1,
        state_id: 13,
    });
    state
}

#[test]
fn the_state_before_a_split_gives_the_consumed_body() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let built = build_from(width, false, &[split(SPHERE_BODY_KEY)], &[feature("split")]);
        assert_eq!(
            built.outcome,
            Outcome {
                requested: 1,
                built: 1,
                ..Outcome::default()
            },
            "{width:?}"
        );
        let [body] = built.held.as_slice() else {
            panic!("one history body at {width:?}");
        };
        assert_eq!((body.ordinal, body.identifier), (0, 12));
        assert_eq!(body.id.as_str(), "inventor:history-body:nest#h0000");
        assert_eq!(body.feature.as_str(), "inventor:model:feature#split");
        assert_eq!(body.role, Role::Split);
        let ordinals: Vec<_> = built.states.keys().copied().collect();
        assert_eq!(ordinals, [0], "{width:?}");
        let state = &built.states[&0].geometry;
        let [only] = state.bodies.as_slice() else {
            panic!("one body: {:?}", state.bodies);
        };
        assert_eq!(only.id, body.slot);
        assert_eq!(only.kind, BodyKind::Solid);
        assert_eq!(
            (
                state.regions.len(),
                state.shells.len(),
                state.faces.len(),
                state.surfaces.len()
            ),
            (1, 1, 1, 1)
        );
        assert!(
            matches!(
                &state.surfaces[0].geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
            ),
            "{:?}",
            state.surfaces[0].geometry
        );
    }
}

#[test]
fn a_second_named_body_gives_up_only_the_feature_that_cannot_keep_it() {
    let name = "n".repeat(1200);
    let payload = framed_carrier(&carrier_bytes_with_name(
        RefWidth::Eight,
        false,
        Some(&name),
    ));
    let records = [
        record(BASE_TAG, "base", Some(0), Some(CURRENT_BODY_KEY)),
        split(SPHERE_BODY_KEY),
    ];
    let features = [feature("base"), feature("split")];
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1800;
    let built = build_with_budget(&payload, &policy, &records, &features);
    assert_eq!(built.outcome.requested, 2);
    assert_eq!(built.outcome.built, 1);
    assert_eq!(built.outcome.bounded, 1);
    let held = &built.held[0];
    let body = built.states[&held.ordinal]
        .geometry
        .bodies
        .iter()
        .find(|body| body.id == held.slot)
        .expect("held body");
    assert_eq!(body.name.as_deref(), Some(name.as_str()));
    let [(id, Unbuilt::ResourceBounded(limit), feature)] = built.unbuilt.as_slice() else {
        panic!("one named body gave up: {:?}", built.unbuilt);
    };
    assert!(id.as_str().ends_with("h0001"));
    assert_eq!(feature, "split");
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::RetainedBytes
    );
    let notes = super::super::history_states::losses(&super::super::history_states::Projection {
        schema_assumed: 0,
        records: records.to_vec(),
        unread: None,
        cut: Vec::new(),
        bodies: built,
        step_effects: BTreeMap::new(),
    });
    assert!(notes
        .iter()
        .any(|note| note.message.contains("split history body")
            && note.message.contains("RetainedBytes")));
}

#[test]
fn naming_bound_result_requires_one_live_body() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    let records = vec![record("extrude", "result", None, None)];
    let mut index = StateIndex::default();
    index.states.push(IndexedState {
        state_id: 0,
        body_keys: vec![9],
    });
    let mut requested = Vec::new();
    let mut outcome = Outcome::default();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].key, 9);
    assert_eq!(requested[0].role, Role::Result);
    index.states[0].body_keys.push(10);
    requested.clear();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert!(requested.is_empty());
    index.states[0].body_keys.clear();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert!(requested.is_empty());
}

#[test]
fn stored_result_key_selects_a_body_in_a_multiple_body_state() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    let mut records = vec![record("extrude", "result", None, None)];
    records[0].body_key = Some(10);
    let mut index = StateIndex::default();
    index.states.push(IndexedState {
        state_id: 0,
        body_keys: vec![9, 10],
    });
    let mut requested = Vec::new();
    let mut outcome = Outcome::default();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].key, 10);
    assert_eq!(requested[0].role, Role::LinkedResult);
    requested.clear();
    records[0].body_key = Some(11);
    index.states[0].body_keys = vec![9];
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].key, 9);
    assert_eq!(requested[0].role, Role::Result);
    assert!(requested[0].result_key_absent);
}

#[test]
fn absent_stored_result_key_selects_no_body_in_a_multiple_body_state() {
    use crate::feature::history_states::{IndexedState, StateIndex};
    let records = vec![record("extrude", "result", None, Some(11))];
    let mut index = StateIndex::default();
    index.states.push(IndexedState {
        state_id: 0,
        body_keys: vec![9, 10],
    });
    let mut requested = Vec::new();
    let mut outcome = Outcome::default();
    result_requests(
        &records,
        &index,
        &BTreeMap::new(),
        &mut requested,
        &mut outcome,
    );
    assert!(requested.is_empty());
    assert_eq!(outcome.requested, 0);
}

#[test]
fn a_bounded_base_body_that_the_current_geometry_holds_is_not_given_up() {
    const ABSENT_KEY: i64 = 1000;
    let after = |ordinal: u32, key| {
        let mut state = record(BASE_TAG, "base", ordinal.checked_sub(1), Some(key));
        state.state_after = Some(StateRef {
            ordinal,
            state_id: 0,
        });
        state
    };
    for (ordinal, key, kept) in [
        (1, CURRENT_BODY_KEY, true),
        (0, CURRENT_BODY_KEY, false),
        (0, SPHERE_BODY_KEY, false),
        (1, ABSENT_KEY, false),
    ] {
        let mut records = vec![after(1, ABSENT_KEY); MAX_HISTORY_BODIES];
        records.push(after(ordinal, key));
        let built = build_from(RefWidth::Eight, false, &records, &[feature("base")]);
        let bounded = format!("inventor:history-body:nest#h{MAX_HISTORY_BODIES:04}");
        let expected = if kept {
            Vec::new()
        } else {
            vec![(bounded.as_str(), Unbuilt::Bounded)]
        };
        let bounded_given_up: Vec<_> = given_up(&built)
            .into_iter()
            .filter(|(_, why)| *why == Unbuilt::Bounded)
            .collect();
        assert_eq!(bounded_given_up, expected, "{ordinal} {key}");
        assert_eq!(built.outcome.bounded, usize::from(!kept));
        assert_eq!(
            built.outcome.requested,
            MAX_HISTORY_BODIES + usize::from(!kept)
        );
    }
    let mut records = vec![after(1, ABSENT_KEY); MAX_HISTORY_BODIES];
    records.push(split(SPHERE_BODY_KEY));
    let built = build_from(RefWidth::Eight, false, &records, &[feature("base")]);
    assert_eq!(built.outcome.bounded, 1);
}

#[test]
fn absent_key_in_decoded_state_records_give_up() {
    let mut state = record(BASE_TAG, "base", Some(0), Some(1000));
    state.state_after = Some(StateRef {
        ordinal: 1,
        state_id: 13,
    });
    let built = build_from(RefWidth::Eight, false, &[state], &[feature("base")]);
    assert_eq!(built.outcome.undecoded, 1);
    assert_eq!(built.unbuilt.len(), 1);
    assert_eq!(built.unbuilt[0].1, Unbuilt::Undecoded);
}

#[test]
fn a_body_that_closes_after_vertex_tolerance_widening_is_admitted() {
    let mut geometry = cube();
    let target = geometry.edges[0].ends.as_ref().expect("ends").start.clone();
    let vertex = geometry
        .vertices
        .iter_mut()
        .find(|vertex| vertex.id == target)
        .expect("start vertex");
    let point_id = vertex.point.clone();
    let original_tolerance = vertex.tolerance;
    vertex.tolerance = Some(cadmpeg_ir::scalar::PositiveLength::new(1e-6).expect("tiny tol"));
    let point = geometry
        .points
        .iter_mut()
        .find(|point| point.id == point_id)
        .expect("vertex point");
    let shifted = point.position().get();
    point.set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            shifted.x + 0.1,
            shifted.y + 0.1,
            shifted.z + 0.1,
        ))
        .expect("finite"),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert!(
        !cadmpeg_check::validate::admit::admit_closed_topology(&ctx, geometry.clone())
            .expect("raw admission runs")
    );
    assert!(matches!(measure_cube(&geometry), Ok(Some(_))));

    let vertex = geometry
        .vertices
        .iter_mut()
        .find(|vertex| vertex.id == target)
        .expect("start vertex");
    vertex.tolerance = original_tolerance;
    let point = geometry
        .points
        .iter_mut()
        .find(|point| point.id == point_id)
        .expect("vertex point");
    point.set_position(cadmpeg_ir::scalar::FinitePoint3::new(shifted).expect("finite"));
    let curve = geometry.edges[0].carrier.curve().cloned();
    let range = geometry.edges[0]
        .carrier
        .param_range()
        .expect("range")
        .get();
    geometry.edges[0].carrier =
        EdgeCarrier::new(curve, Some([range[0] + 0.5, range[1]])).expect("shifted range");
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Rule)));
}
