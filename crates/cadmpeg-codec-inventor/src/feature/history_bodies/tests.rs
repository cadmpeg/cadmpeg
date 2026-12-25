// SPDX-License-Identifier: Apache-2.0

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::BodyKind;

use super::*;
use crate::feature::history_states::{StateRef, UnboundReason};
use crate::feature::node::{Node, NodeKind};
use crate::kernel::parse_carrier;
use crate::test_support::history_carrier::{
    carrier_bytes, carrier_bytes_with_name, framed_carrier, CURRENT_BODY_KEY, SPHERE_BODY_KEY,
};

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

// Selection of the bodies to hold.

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
fn unbound_features_and_a_split_at_the_oldest_state_are_not_requested() {
    let mut unbound = record(SPLIT_TAG, "a", Some(1), Some(9));
    unbound.binding = Binding::Unbound {
        reason: UnboundReason::BodyKeyMismatch,
    };
    let mut keyless = record(BASE_TAG, "b", Some(1), None);
    keyless.body_key = None;
    let oldest = record(SPLIT_TAG, "c", None, Some(9));
    let mut outcome = Outcome::default();
    assert!(wants(&[unbound, keyless, oldest], &mut outcome).is_empty());
    assert_eq!(outcome.requested, 0);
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
    result_requests(&records, &index, &mut requested, &mut outcome);
    let found = requested
        .iter()
        .map(|want| (want.record, want.role, want.key, want.stated))
        .collect::<Vec<_>>();
    // Both features hold the sole body of their state; only the feature whose
    // own record states the key marks the request as stated.
    assert_eq!(
        found,
        [(0, Role::Result, 9, true), (1, Role::Result, 9, false)]
    );
    assert_eq!(outcome.requested, 2);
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

/// The history bodies that `built` gives up, by identity.
fn given_up(built: &Built) -> Vec<(&str, Unbuilt)> {
    built
        .unbuilt
        .iter()
        .map(|(id, why, _)| (id.as_str(), *why))
        .collect()
}

// The check of one body of a decoded state.

fn cube() -> cadmpeg_ir::document::Topology {
    cadmpeg_ir::examples::unit_cube().expect("cube").geometry
}

fn measure_cube(geometry: &cadmpeg_ir::document::Topology) -> Result<Option<Extent>, Unbuilt> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let body = geometry.bodies[0].id.as_str().to_owned();
    measure(&ctx, geometry, &body).expect("the measure runs")
}

#[test]
fn a_closed_solid_counts_every_record_it_reaches() {
    let mut geometry = cube();
    geometry.bodies[0].name = Some("body".to_owned());
    geometry.faces[0].name = Some("a face".to_owned());
    let records = geometry.bodies.len()
        + geometry.regions.len()
        + geometry.shells.len()
        + geometry.faces.len()
        + geometry.loops.len()
        + geometry.coedges.len()
        + geometry.edges.len()
        + geometry.vertices.len()
        + geometry.surfaces.len()
        + geometry.curves.len()
        + geometry.pcurves.len()
        + geometry.points.len();
    let name_bytes = geometry
        .faces
        .iter()
        .filter_map(|face| face.name.as_deref())
        .map(str::len)
        .sum::<usize>()
        + "body".len();
    assert_eq!(
        measure_cube(&geometry),
        Ok(Some(Extent {
            records,
            name_bytes
        }))
    );
}

#[test]
fn a_reference_that_names_no_record_is_not_closed() {
    let mut geometry = cube();
    geometry.surfaces.remove(0);
    assert_eq!(
        measure_cube(&geometry),
        Err(Unbuilt::NotClosed(Open::Reference))
    );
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

#[test]
fn a_sheet_is_not_closed() {
    let mut geometry = cube();
    geometry.bodies[0].kind = BodyKind::Sheet;
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Kind)));
}

#[test]
fn an_edge_that_joins_one_coedge_is_not_closed() {
    let mut geometry = cube();
    let other = geometry.coedges[1].edge.clone();
    assert_ne!(geometry.coedges[0].edge, other);
    geometry.coedges[0].edge = other;
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

/// Move the second coedge of the first edge to a new free edge, so the first
/// coedge is alone on its edge, and return the first coedge's index.
fn alone_on_first_edge(geometry: &mut cadmpeg_ir::document::Topology) -> usize {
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
    geometry.edges.push(cadmpeg_ir::topology::Edge {
        id: free,
        carrier: EdgeCarrier::Free,
        ends: None,
        tolerance: None,
    });
    members[0]
}

/// Collapse the first edge to one point at its start vertex.
fn collapse_first_edge(geometry: &mut cadmpeg_ir::document::Topology) {
    let start = geometry.edges[0].ends.as_ref().expect("ends").start.clone();
    geometry.edges[0].ends = Some(cadmpeg_ir::topology::EdgeEnds {
        start: start.clone(),
        end: start,
    });
}

/// Put a solved carrier on the first edge.
fn carrier_on_first_edge(
    geometry: &mut cadmpeg_ir::document::Topology,
    name: &str,
    solved: cadmpeg_ir::geometry::SolvedCurveGeometry,
    range: Option<[f64; 2]>,
) {
    let owned = format!("inventor:brep:entity#{name}");
    let id = owned.as_str().try_into().expect("curve id");
    geometry.curves.push(cadmpeg_ir::geometry::Curve {
        id,
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(solved),
        parameter_range: None,
        source_object: None,
    });
    let curve = geometry.curves.last().expect("curve").id.clone();
    geometry.edges[0].carrier = EdgeCarrier::new(Some(curve), range).expect("carrier");
}

#[test]
fn a_point_loop_on_an_edge_collapsed_to_a_point_is_closed() {
    let mut geometry = cube();
    let first = alone_on_first_edge(&mut geometry);
    let id = geometry.coedges[first].id.clone();
    geometry.coedges[first].radial_next = id;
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
    let first = alone_on_first_edge(&mut geometry);
    let id = geometry.coedges[first].id.clone();
    geometry.coedges[first].radial_next = id;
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

#[test]
fn a_self_partnered_coedge_on_a_same_vertex_line_is_not_closed() {
    let mut geometry = cube();
    let first = alone_on_first_edge(&mut geometry);
    let id = geometry.coedges[first].id.clone();
    geometry.coedges[first].radial_next = id;
    collapse_first_edge(&mut geometry);
    assert!(geometry.edges[0].curve().is_some());
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

#[test]
fn a_self_partnered_coedge_on_an_edge_that_is_not_collapsed_is_not_closed() {
    let mut geometry = cube();
    let first = alone_on_first_edge(&mut geometry);
    let id = geometry.coedges[first].id.clone();
    geometry.coedges[first].radial_next = id;
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

#[test]
fn a_collapsed_edge_whose_coedge_is_not_its_own_partner_is_not_closed() {
    let mut geometry = cube();
    alone_on_first_edge(&mut geometry);
    collapse_first_edge(&mut geometry);
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::NotClosed(Open::Edge)));
}

#[test]
fn records_of_other_bodies_are_not_counted() {
    let mut geometry = cube();
    let alone = measure_cube(&geometry);
    let mut other = geometry.bodies[0].clone();
    other.id = "inventor:brep:entity#other".try_into().expect("identity");
    geometry.bodies.push(other);
    assert!(matches!(alone, Ok(Some(_))), "{alone:?}");
    assert_eq!(measure_cube(&geometry), alone);
}

#[test]
fn a_procedural_carrier_with_a_solved_cache_is_held() {
    let mut geometry = cube();
    let solved = geometry.surfaces[0].geometry.clone();
    let SurfaceGeometry::Solved(cache) = solved else {
        panic!("the cube states solved surfaces");
    };
    geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: "inventor:brep:procedural-surface#1"
            .try_into()
            .expect("identity"),
        cache: Some(cache),
    };
    assert_eq!(measure_cube(&geometry), measure_cube(&cube()));
}

#[test]
fn a_procedural_carrier_without_a_cache_is_unsolved() {
    let mut geometry = cube();
    geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: "inventor:brep:procedural-surface#1"
            .try_into()
            .expect("identity"),
        cache: None,
    };
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::Unsolved));
}

#[test]
fn a_carrier_of_unknown_shape_is_unsolved() {
    let mut geometry = cube();
    geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    assert_eq!(measure_cube(&geometry), Err(Unbuilt::Unsolved));
}

#[test]
fn a_body_that_the_state_lacks_is_absent() {
    let geometry = cube();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert_eq!(
        measure(&ctx, &geometry, "inventor:brep:entity#missing").expect("the measure runs"),
        Ok(None)
    );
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
    let built = build(&ctx, &carrier, &closed, records, features).expect("build");
    assert!(ctx.resource_refusal().is_none());
    built
}

fn split(key: i64) -> FeatureHistoryState {
    // The state after the Split is the head, ordinal 1; the state before is 0.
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
        // The decode keeps the whole state that holds the body.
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
        bodies: built,
        step_effects: BTreeMap::new(),
    });
    assert!(notes
        .iter()
        .any(|note| note.message.contains("split history body")
            && note.message.contains("RetainedBytes")));
}

#[test]
fn a_body_key_that_the_older_state_lacks_gives_no_history_body() {
    let built = build_from(
        RefWidth::Eight,
        false,
        &[split(CURRENT_BODY_KEY)],
        &[feature("split")],
    );
    assert!(built.held.is_empty());
    assert_eq!(built.outcome.requested, 1);
    assert_eq!(built.outcome.undecoded, 1);
    assert!(built.unbuilt.is_empty(), "{:?}", built.unbuilt);
}

#[test]
fn a_state_with_a_reference_to_no_slot_gives_no_history_body() {
    let built = build_from(
        RefWidth::Eight,
        true,
        &[split(SPHERE_BODY_KEY)],
        &[feature("split")],
    );
    assert!(built.held.is_empty());
    assert_eq!(built.outcome.undecoded, 1);
    assert_eq!(
        given_up(&built),
        [("inventor:history-body:nest#h0000", Unbuilt::Undecoded)]
    );
}

#[test]
fn a_decoded_body_of_an_unprojected_feature_gives_no_history_body() {
    let built = build_from(RefWidth::Eight, false, &[split(SPHERE_BODY_KEY)], &[]);
    assert!(built.held.is_empty());
    assert_eq!(
        built.outcome,
        Outcome {
            requested: 1,
            unlinked: 1,
            ..Outcome::default()
        }
    );
    assert_eq!(
        given_up(&built),
        [("inventor:history-body:nest#h0000", Unbuilt::Unlinked)]
    );
}

#[test]
fn a_base_reads_the_state_after_it() {
    let mut base = record(BASE_TAG, "base", Some(0), Some(CURRENT_BODY_KEY));
    base.state_after = Some(StateRef {
        ordinal: 1,
        state_id: 13,
    });
    let built = build_from(RefWidth::Eight, false, &[base], &[feature("base")]);
    let [body] = built.held.as_slice() else {
        panic!("one history body");
    };
    assert_eq!((body.ordinal, body.identifier), (1, 13));
    assert_eq!(body.feature.as_str(), "inventor:model:feature#base");
    assert_eq!(body.role, Role::Base);
    assert_eq!(built.states[&1].geometry.bodies[0].id, body.slot);
}

#[test]
fn two_requests_give_distinct_history_bodies() {
    let mut base = record(BASE_TAG, "base", Some(0), Some(CURRENT_BODY_KEY));
    base.state_after = Some(StateRef {
        ordinal: 1,
        state_id: 13,
    });
    let built = build_from(
        RefWidth::Eight,
        false,
        &[split(SPHERE_BODY_KEY), base],
        &[feature("split"), feature("base")],
    );
    let ids = built
        .held
        .iter()
        .map(|body| body.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "inventor:history-body:nest#h0000",
            "inventor:history-body:nest#h0001"
        ]
    );
}

#[test]
fn the_losses_name_each_count() {
    let notes = super::super::history_states::losses(&super::super::history_states::Projection {
        schema_assumed: 0,
        records: Vec::new(),
        unread: None,
        bodies: Built {
            outcome: Outcome {
                requested: 6,
                built: 1,
                undecoded: 2,
                open: [1, 0, 1],
                bounded: 1,
                unlinked: 1,
            },
            ..Built::default()
        },
        step_effects: BTreeMap::new(),
    });
    let codes = notes
        .iter()
        .map(|note| note.code.local_code().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [
            "feature.history-body-undecoded",
            "feature.history-body-not-closed",
            "feature.history-body-unlinked",
            "feature.history-body-bounded"
        ]
    );
    assert!(
        notes[1].message.contains("2 body(ies)")
            && notes[1].message.contains(
                "(1 with a reference outside the body, 0 not solid bodies, 1 with an edge"
            ),
        "{}",
        notes[1].message
    );
}

#[test]
fn each_given_up_body_is_charged_by_its_id() {
    let body = |index| history_body_id(index).expect("id");
    let notes = super::super::history_states::losses(&super::super::history_states::Projection {
        schema_assumed: 0,
        records: Vec::new(),
        unread: None,
        bodies: Built {
            unbuilt: vec![
                (body(1), Unbuilt::NotClosed(Open::Edge), "split".to_string()),
                (body(9), Unbuilt::Bounded, "base".to_string()),
            ],
            outcome: Outcome {
                requested: 10,
                open: [0, 0, 1],
                bounded: 1,
                ..Outcome::default()
            },
            ..Built::default()
        },
        step_effects: BTreeMap::new(),
    });
    let charges = notes
        .iter()
        .filter(|note| note.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .map(|note| note.message.as_str())
        .collect::<Vec<_>>();
    let [closed, bounded] = charges.as_slice() else {
        panic!("one charge per given-up body: {notes:#?}");
    };
    for (message, nest, code) in [
        (
            closed,
            "h0001",
            crate::loss::InventorLossCode::FeatureHistoryBodyNotClosed,
        ),
        (
            bounded,
            "h0009",
            crate::loss::InventorLossCode::FeatureHistoryBodyBounded,
        ),
    ] {
        assert!(
            message.starts_with(&format!(
                "record inventor:history-body:nest#{nest} given up: {}: ",
                code.kind()
            )),
            "{message}"
        );
    }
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
    result_requests(&records, &index, &mut requested, &mut outcome);
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].key, 9);
    assert_eq!(requested[0].role, Role::Result);
    index.states[0].body_keys.push(10);
    requested.clear();
    result_requests(&records, &index, &mut requested, &mut outcome);
    assert!(requested.is_empty());
    index.states[0].body_keys.clear();
    result_requests(&records, &index, &mut requested, &mut outcome);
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
    result_requests(&records, &index, &mut requested, &mut outcome);
    assert_eq!(requested.len(), 1);
    assert_eq!(requested[0].key, 10);
    assert_eq!(requested[0].role, Role::LinkedResult);
    requested.clear();
    records[0].body_key = Some(11);
    index.states[0].body_keys = vec![9];
    result_requests(&records, &index, &mut requested, &mut outcome);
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
    result_requests(&records, &index, &mut requested, &mut outcome);
    assert!(requested.is_empty());
    assert_eq!(outcome.requested, 0);
}
