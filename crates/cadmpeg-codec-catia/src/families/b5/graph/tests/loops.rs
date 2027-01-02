// SPDX-License-Identifier: Apache-2.0

use crate::families::b5::graph::{B5Record, B5Surface};
use std::collections::{BTreeMap, HashMap, HashSet};

fn resolve_surface_aliases(
    records: &[B5Record],
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &mut BTreeMap<u32, B5Surface>,
    conflicts: &mut HashSet<u32>,
) -> bool {
    let mut changed = false;
    let mut resolved = HashMap::new();
    for record in records {
        changed |=
            super::super::resolve_surface_alias(record, by_id, &mut resolved, surfaces, conflicts);
    }
    changed
}

#[test]
fn surface_alias_chain_and_offset_support_chain_memoize_each_record() {
    const LEN: u32 = 4_000;
    let mut records = (1..=LEN)
        .map(|object_id| {
            let mut payload = vec![0x81, 0x38];
            payload.extend_from_slice(&(object_id - 1).to_le_bytes()[..3]);
            B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x2e,
                object_id,
                payload,
            }
        })
        .collect::<Vec<_>>();
    records.push(B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 10_000,
        payload: vec![0x81, 0x38, 0x11, 0x27, 0x00],
    });
    records.push(B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 10_001,
        payload: vec![0x81, 0x38, 0x10, 0x27, 0x00],
    });
    let by_id = records
        .iter()
        .map(|record| (record.object_id, record))
        .collect::<HashMap<_, _>>();
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
    };
    let mut surfaces = BTreeMap::from([(0, plane.clone())]);
    let mut conflicts = HashSet::new();
    assert!(resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));
    assert_eq!(surfaces.get(&LEN), Some(&plane));
    assert_eq!(surfaces.get(&1), Some(&plane));
    assert!(!surfaces.contains_key(&10_000));
    assert!(!resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));

    let mut offsets = HashMap::new();
    let offset_records = (1..=LEN)
        .map(|object_id| {
            let mut payload = vec![0x82, 0x82, 0x38];
            payload.extend_from_slice(&(object_id - 1).to_le_bytes()[..3]);
            payload.extend_from_slice(&0.5_f64.to_le_bytes());
            payload.push(0x01);
            for value in [0.0_f64, 1.0, 0.0, 1.0] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
            B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x30,
                object_id,
                payload,
            }
        })
        .collect::<Vec<_>>();
    let offset_by_id = offset_records
        .iter()
        .map(|record| (record.object_id, record))
        .collect::<HashMap<_, _>>();
    assert_eq!(
        super::super::first_offset_support(
            LEN,
            crate::test_support::test_b5::finite(1.0),
            &offset_by_id,
            &mut offsets,
        ),
        Some((0, crate::test_support::test_b5::finite(2_001.0)))
    );
    assert_eq!(offsets.len(), usize::try_from(LEN + 1).expect("len"));

    let aliases = (1..=LEN)
        .map(|object_id| (object_id, object_id - 1))
        .chain([(10_000, 10_001), (10_001, 10_000)])
        .collect::<BTreeMap<_, _>>();
    let mut canonical = HashMap::new();
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, LEN, &mut canonical),
        Some(0)
    );
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, 1, &mut canonical),
        Some(0)
    );
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, 10_000, &mut canonical),
        None
    );
    assert_eq!(canonical.len(), usize::try_from(LEN + 3).expect("len"));
}

fn plane_chamfer(object_id: u32, carrier: u32) -> B5Record {
    let mut payload = vec![0x85];
    for reference in [carrier, 6, 7, 8, 9] {
        payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(reference));
    }
    payload.extend_from_slice(&[0x09, 0x01, 0x01, 0x03, 0x05, 0x11]);
    for value in [0.5, std::f64::consts::FRAC_PI_4] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x3b,
        object_id,
        payload,
    }
}

fn plane_record(object_id: u32) -> B5Record {
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x27,
        object_id,
        payload: crate::test_support::test_b5::b5_plane_payload([0.0; 3]),
    }
}

#[test]
fn a_chain_of_surfaces_past_256_resolves_within_the_record_count_bound() {
    const BOUND: u32 = 256;
    const PLANE: u32 = 1000;
    let chain = |length: u32| {
        let mut records = (0..length)
            .map(|step| plane_chamfer(PLANE + length - step, PLANE + length - step - 1))
            .collect::<Vec<_>>();
        records.push(plane_record(PLANE));
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let graph = crate::test_support::with_service_context(|ctx| {
            super::super::parse_from_records(
                ctx,
                &[],
                &records,
                &[],
                super::super::B5GraphScope::Carriers,
                &mut refusal,
            )
        })
        .expect("parse the records")
        .expect("carrier graph");
        (graph.surfaces, refusal.take_notes())
    };

    let (surfaces, notes) = chain(BOUND - 1);
    assert_eq!(
        surfaces.get(&(PLANE + BOUND - 1)),
        surfaces.get(&PLANE),
        "each step of a chain within the bound resolves"
    );
    assert!(notes.is_empty());

    let (surfaces, notes) = chain(BOUND + 1);
    assert_eq!(
        surfaces.get(&(PLANE + BOUND + 1)),
        surfaces.get(&PLANE),
        "acyclic chain past 256 resolves within the record-count wave bound"
    );
    assert!(notes.is_empty());
}

fn copy_record(object_id: u32, source: u32, scale: f64, translation: [f64; 3]) -> B5Record {
    let mut payload = vec![0x81];
    payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(source));
    for value in [-10_000_000.0_f64, -10_000_000.0, 10_000_000.0, 10_000_000.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend([0x05; 4]);
    for value in [
        [scale, 0.0, 0.0],
        [0.0, scale, 0.0],
        [0.0, 0.0, scale],
        translation,
    ]
    .into_iter()
    .flatten()
    {
        payload.extend(value.to_le_bytes());
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x3d,
        object_id,
        payload,
    }
}

fn offset_record(object_id: u32, carrier: u32, source: u32, distance: f64) -> B5Record {
    let mut payload = vec![0x82];
    for reference in [carrier, source] {
        payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(reference));
    }
    payload.extend(distance.to_le_bytes());
    payload.push(0x15);
    for value in [0.0_f64, 1.0, 0.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id,
        payload,
    }
}

fn carrier_graph(records: &[B5Record]) -> super::super::B5Graph {
    crate::test_support::with_service_context(|ctx| {
        super::super::parse_from_records(
            ctx,
            &[],
            records,
            &[],
            super::super::B5GraphScope::Carriers,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse the records")
    .expect("carrier graph")
}

fn plane_height(surface: Option<&B5Surface>) -> Option<f64> {
    let Some(B5Surface::Plane { origin, .. }) = surface else {
        return None;
    };
    Some(origin.get().z)
}

#[test]
fn a_class_3d_record_copies_a_plane_with_its_uniform_scale() {
    let mut source = plane_record(1);
    source.payload = crate::test_support::test_b5::b5_plane_payload([0.0, 0.0, 3.0]);
    let graph = carrier_graph(&[
        source,
        copy_record(2, 1, 1.0, [0.0, 0.0, 1.0]),
        copy_record(3, 1, 2.0, [0.0, 0.0, 1.0]),
    ]);
    assert_eq!(
        [2, 3].map(|id| plane_height(graph.surfaces.get(&id))),
        [Some(4.0), Some(7.0)]
    );
}

#[test]
fn an_alias_of_a_class_3d_copy_resolves_in_the_targeted_graph() {
    use crate::test_support::test_b5::append_b5_record;

    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 1, &plane_record(1).payload);
    let copy = copy_record(2, 1, 1.0, [0.0, 0.0, 1.0]);
    append_b5_record(&mut bytes, 0x3d, 2, &copy.payload);
    append_b5_record(&mut bytes, 0x2e, 3, &[0x81, 0x18, 2, 0]);
    let frames = crate::families::object_frames::object_stream_frames(&bytes).collect::<Vec<_>>();
    let graph = crate::test_support::with_service_context(|ctx| {
        super::super::targeted_geometry_graph_from_frames(
            ctx,
            &bytes,
            &frames,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse the frames")
    .expect("carrier graph");
    assert_eq!(plane_height(graph.surfaces.get(&3)), Some(1.0));
}

#[test]
fn an_offset_lies_on_the_side_that_the_sign_of_its_distance_states() {
    let mut carrier = plane_record(2);
    carrier.payload = crate::test_support::test_b5::b5_plane_payload([0.0, 0.0, 3.0]);
    let graph = carrier_graph(&[
        plane_record(1),
        carrier,
        offset_record(3, 2, 1, 3.0),
        offset_record(4, 2, 1, -3.0),
    ]);
    assert_eq!(
        graph.offset_surfaces.keys().copied().collect::<Vec<_>>(),
        [3]
    );
}

#[test]
fn an_offset_through_a_cache_wakes_when_the_cache_source_resolves_in_a_later_wave() {
    let mut cache_payload = vec![0x81];
    cache_payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(2));
    for value in [3.0_f64, 0.0, 0.0, 1.0, 1.0] {
        cache_payload.extend_from_slice(&value.to_le_bytes());
    }
    let cache = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x31,
        object_id: 3,
        payload: cache_payload,
    };
    let mut offset = offset_record(4, 3, 1, 3.0);
    // Byte after carrier, source, and distance f64 is B5OffsetCarrierKind (0x01 = Cache).
    let kind_at = offset.payload.len() - 33;
    offset.payload[kind_at] = 0x01;
    let graph = carrier_graph(&[
        plane_record(1),
        copy_record(2, 6, 1.0, [0.0, 0.0, 0.0]),
        copy_record(6, 1, 1.0, [0.0, 0.0, 0.0]),
        cache,
        offset,
    ]);
    assert!(
        graph.offset_surfaces.contains_key(&4),
        "offset 4 must wake when indirect cache source 2 resolves in wave 1"
    );
}

#[test]
fn a_copy_of_a_revolution_wakes_when_its_profile_copy_resolves_in_a_later_wave() {
    let mut line_payload = vec![0x80];
    for value in [2.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0] {
        line_payload.extend_from_slice(&value.to_le_bytes());
    }
    let profile = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x0e,
        object_id: 10,
        payload: line_payload,
    };
    let revolution_record = |object_id: u32, profile_curve: u32| {
        let mut payload = vec![0x81];
        payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(profile_curve));
        for value in [
            0.0_f64, 0.0, 0.0, // axis origin
            1.0, 0.0, 0.0, // reference_x
            0.0, 1.0, 0.0, // reference_y
            0.0, 0.0, 1.0, // axis
            0.0, 1.0, // angular range
            0.0, 1.0, // profile range
        ] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.extend_from_slice(&[0x05, 0x05]);
        for value in [1.0_f64, 1.0, 1.0, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.push(0x01);
        payload.extend_from_slice(&0.5_f64.to_le_bytes());
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x2d,
            object_id,
            payload,
        }
    };
    let graph = carrier_graph(&[
        profile,
        revolution_record(11, 10),
        revolution_record(40, 20),
        copy_record(20, 21, 1.0, [0.0, 0.0, 0.0]),
        copy_record(21, 11, 1.0, [0.0, 0.0, 0.0]),
        copy_record(30, 40, 1.0, [0.0, 0.0, 0.0]),
    ]);
    assert!(
        graph.surfaces.contains_key(&30),
        "copy 30 of revolution 40 must wake when profile copy 20 resolves in wave 1"
    );
}

#[test]
fn a_copy_that_leads_back_to_a_rolling_ball_leaves_the_ball_its_own_width() {
    let ball = |object_id: u32| {
        let mut record = crate::test_support::test_a5a8::a8_freeform_curve_stream();
        record[7..11].copy_from_slice(&object_id.to_le_bytes());
        // Both stations get the radius of the first one.
        for at in 0..record.len() - 7 {
            if record[at..at + 8] == 2.0_f64.to_le_bytes() {
                record[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
            }
        }
        record
    };
    for copies in [&[(1, 1)][..], &[(1, 2), (2, 1)]] {
        let mut bytes = Vec::new();
        for &(object_id, _) in copies {
            bytes.extend(ball(object_id));
        }
        let records = copies
            .iter()
            .map(|&(object_id, base)| copy_record(object_id, base, 1.0, [0.0, 0.0, 1.0]))
            .collect::<Vec<_>>();
        let frames =
            crate::families::object_frames::object_stream_frames(&bytes).collect::<Vec<_>>();
        let graph = crate::test_support::with_service_context(|ctx| {
            super::super::parse_from_records(
                ctx,
                &bytes,
                &records,
                &frames,
                super::super::B5GraphScope::Carriers,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("parse the records")
        .expect("carrier graph");
        for &(object_id, _) in copies {
            assert!(matches!(
                graph.surfaces.get(&object_id),
                Some(B5Surface::RollingBall { .. })
            ));
            assert_eq!(
                graph
                    .rolling_ball_width(object_id)
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                Some(1.0)
            );
            assert!(!graph.is_copied_surface(object_id));
        }
    }
}

#[test]
fn conflicting_duplicate_loop_id_keeps_other_face() {
    use crate::test_support::test_b5::{
        append_b5_record, b5_closed_triangle_stream, b5_object_ref,
    };
    let mut stream = b5_closed_triangle_stream();
    let tail_at = stream.len() - 45;
    let tail = stream.split_off(tail_at);
    let mut loop_payload = vec![0x83];
    loop_payload.extend(b5_object_ref(200));
    loop_payload.extend(b5_object_ref(300));
    loop_payload.extend(b5_object_ref(100));
    loop_payload.extend([
        0x83, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0x01,
    ]);
    // Add a second independent face (id 501) using loop 401 on surface 100.
    append_b5_record(&mut stream, 0x62, 401, &loop_payload);
    let mut second_face = vec![0x82];
    second_face.extend(b5_object_ref(100));
    second_face.extend(b5_object_ref(401));
    second_face.push(0x05);
    append_b5_record(&mut stream, 0x5f, 501, &second_face);
    // Append a conflicting copy of loop 401 with a different byte.
    let mut conflicting = loop_payload;
    let at = conflicting.len() - 2;
    conflicting[at] = 0x02;
    append_b5_record(&mut stream, 0x62, 401, &conflicting);
    stream.extend(tail);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let graph = crate::test_support::with_service_context(|ctx| {
        super::super::parse(ctx, &stream, &mut refusal)
    })
    .expect("parse");
    let graph = graph.expect("conflicting duplicate loop 401 must not discard the whole graph");
    assert!(graph
        .topology
        .faces
        .iter()
        .any(|face| face.object_id == 500));
    assert!(
        refusal
            .take_notes()
            .iter()
            .any(|note| note.message.contains("401")),
        "conflicting duplicate loop 401 must record a loss note"
    );
}
