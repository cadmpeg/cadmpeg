// SPDX-License-Identifier: Apache-2.0

use crate::families::b5::graph::{B5Record, B5Surface};
use std::collections::{BTreeMap, HashMap, HashSet};

fn resolve_surface_aliases(
    records: &[B5Record],
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &mut BTreeMap<u32, B5Surface>,
    conflicts: &mut HashSet<u32>,
) -> bool {
    super::super::resolve_surface_aliases(records, by_id, surfaces, conflicts)
        .expect("resolve surface aliases")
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
    // A second disjoint cycle must not block the chain or loop.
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

#[test]
fn targeted_surface_resolution_stops_a_deep_offset_chain_at_its_own_bound() {
    let depth =
        u16::try_from(super::super::MAX_TARGETED_SURFACE_OFFSET_DEPTH + 44).expect("fixture depth");
    let records = (1..=depth)
        .map(|object_id| {
            let next = (object_id + 1).to_le_bytes();
            let mut payload = vec![0x82, 0x18, next[0], next[1], 0x18, next[0], next[1]];
            payload.extend_from_slice(&(-0.5f64).to_le_bytes());
            // A cylinder carrier and the four parameter bounds.
            payload.push(0x05);
            for bound in [0.0f64, 1.0, 0.0, 1.0] {
                payload.extend_from_slice(&bound.to_le_bytes());
            }
            (
                u32::from(object_id),
                Some(B5Record {
                    offset: usize::from(object_id),
                    family: 0xb5,
                    class: 0x30,
                    object_id: u32::from(object_id),
                    payload,
                }),
            )
        })
        .collect::<HashMap<_, _>>();
    let budget =
        cadmpeg_core::decode::WorkBudget::new(super::super::MAX_TARGETED_SURFACE_RESOLUTION_STEPS);
    let surface = super::super::resolve_targeted_surface(
        1,
        &records,
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &budget,
    )
    .expect("a deep offset chain is not a session refusal");
    assert!(surface.is_none());
    assert!(budget.exhausted());
}

/// A plane chamfer over `carrier`. Its supports and pcurves are absent, so the
/// construction is refused and only the surface is taken.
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
fn a_chain_of_surfaces_past_the_pass_bound_keeps_the_resolved_ones_and_says_so() {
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
    assert_eq!(surfaces.get(&(PLANE + BOUND)), surfaces.get(&PLANE));
    assert_eq!(surfaces.get(&(PLANE + BOUND + 1)), None);
    let [note] = notes.as_slice() else {
        panic!("one bounded population");
    };
    assert_eq!(
        note.code,
        crate::loss::CatiaLossCode::TopologyObjectStreamWorkSliceExhausted.kind()
    );
    assert!(note.message.contains("256 passes"));
}
