// SPDX-License-Identifier: Apache-2.0

use crate::families::b5::graph::{
    object_stream_populations, select_object_stream_population, topology_runs, B5Record,
};
use crate::families::object_frames::object_stream_frames;
use std::collections::HashSet;

fn runs_sharing_isolated_surfaces(surfaces: u32, runs: u32) -> (Vec<u8>, Vec<u8>) {
    const LOOP: u32 = 9;
    let mut bytes = Vec::new();
    let mut surface_frames = Vec::new();
    for surface in 0..surfaces {
        let start = bytes.len();
        crate::test_support::test_b5::append_b5_record(&mut bytes, 0x27, 100 + surface, &[0; 200]);
        surface_frames.extend_from_slice(&bytes[start..]);
        bytes.push(0xff);
    }
    for run in 0..runs {
        for surface in 0..surfaces {
            let mut face = vec![0x82];
            face.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(100 + surface));
            face.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(LOOP));
            face.push(0x05);
            let id = 1000 + run * surfaces + surface;
            crate::test_support::test_b5::append_b5_record(&mut bytes, 0x5f, id, &face);
        }
        bytes.push(0xff);
    }
    (bytes, surface_frames)
}

#[test]
fn shared_isolated_surfaces_attach_until_the_stream_allowance() {
    const RUNS: usize = 16;
    let (bytes, surface_frames) = runs_sharing_isolated_surfaces(4, 16);
    let allowance = bytes.len() * crate::families::b5::graph::MAX_ATTACHED_GEOMETRY_PER_STREAM_BYTE;
    let attached_runs = allowance / surface_frames.len();
    assert!(attached_runs > 0 && attached_runs < RUNS);

    let mut refusal = crate::nurbs::LaneRefusals::new();
    let populations = object_stream_populations(&bytes, &mut refusal);
    assert_eq!(populations.len(), RUNS);
    for (index, population) in populations.iter().enumerate() {
        if index < attached_runs {
            assert!(matches!(population, std::borrow::Cow::Owned(_)));
            assert!(population.ends_with(&surface_frames));
        } else {
            assert!(matches!(population, std::borrow::Cow::Borrowed(_)));
        }
    }
    let notes = refusal.take_notes();
    let [note] = notes.as_slice() else {
        panic!("one bounded stream");
    };
    assert_eq!(
        note.code,
        crate::loss::CatiaLossCode::TopologyB5PopulationBounded.kind()
    );
    assert!(note
        .message
        .contains(&format!("{} topology runs were read", RUNS - attached_runs)));

    let mut refusal = crate::nurbs::LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| topology_runs(ctx, &bytes, &mut refusal))
        .expect("resolve topology runs");
    let notes = refusal.take_notes();
    assert!(notes
        .iter()
        .any(|note| note.code == crate::loss::CatiaLossCode::TopologyB5PopulationBounded.kind()));
}

fn a8_class21_pcurve(payload: &[u8]) -> Option<super::super::B5Pcurve> {
    super::super::spline_pcurve::parse(&B5Record {
        offset: 0,
        family: 0xa8,
        class: 0x21,
        object_id: 7,
        payload: payload.to_vec(),
    })
}

#[test]
fn a8_class21_rejects_count_without_frame_extent() {
    let payload = vec![
        0x81, 0x83, 0x01, 0x15, 0x01, 0x01, 0x10, 0xff, 0xff, 0xff, 0xff, 0x01,
    ];

    assert_eq!(a8_class21_pcurve(&payload), None);
}

fn open_ended_triangle_stream() -> Vec<u8> {
    let mut bytes = crate::test_support::test_b5::b5_closed_triangle_stream();
    bytes.truncate(object_stream_frames(&bytes).last().expect("record").end);
    bytes
}

fn counted_references(ids: &[u32]) -> Vec<u8> {
    let mut payload = vec![0x80 + u8::try_from(ids.len()).expect("few references")];
    for &id in ids {
        payload.extend(crate::test_support::test_b5::b5_object_ref(id));
    }
    payload
}

fn face_payload(surface: u32, bound: u32) -> Vec<u8> {
    let mut payload = counted_references(&[surface, bound]);
    payload.push(0x03);
    payload
}

#[test]
fn axis_groups_that_share_a_sheet_cost_work_linear_in_the_stream() {
    use crate::test_support::test_b5::append_b5_record;
    use cadmpeg_core::decode::WorkBudget;

    const COPIES: usize = 400;
    let mut bytes = open_ended_triangle_stream();
    for _ in 0..COPIES {
        for (id, class) in (900..).zip([0x27, 0x27, 0x27, 0x0e, 0x0e, 0x0e]) {
            append_b5_record(&mut bytes, class, id, &[]);
        }
        append_b5_record(&mut bytes, 0x5b, 950, &counted_references(&[951]));
    }
    append_b5_record(&mut bytes, 0x61, 951, &counted_references(&[960, 960, 960]));
    for _ in 0..COPIES {
        append_b5_record(&mut bytes, 0x5f, 960, &face_payload(900, 980));
    }
    let frames = object_stream_frames(&bytes).count();
    let budget = WorkBudget::new(COPIES * COPIES);
    assert!(
        !select_object_stream_population(&[bytes], &HashSet::new(), Some(&budget), None)
            .exhausted()
    );
    assert!(budget.consumed() < 16 * frames);
}

#[test]
fn axis_groups_that_share_an_identity_with_many_sheets_exhaust_the_budget() {
    use crate::test_support::test_b5::append_b5_record;
    use cadmpeg_core::decode::WorkBudget;

    const COPIES: usize = 400;
    let mut bytes = open_ended_triangle_stream();
    for _ in 0..COPIES {
        for (id, class) in (900..).zip([0x27, 0x27, 0x27, 0x0e, 0x0e, 0x0e]) {
            append_b5_record(&mut bytes, class, id, &[]);
        }
        append_b5_record(&mut bytes, 0x5b, 950, &counted_references(&[951]));
        append_b5_record(&mut bytes, 0x61, 951, &counted_references(&[960]));
    }
    let budget = WorkBudget::new(COPIES * COPIES);
    assert!(
        select_object_stream_population(&[bytes], &HashSet::new(), Some(&budget), None).exhausted()
    );
}

#[test]
fn a_stream_with_two_topology_graphs_reports_that_no_graph_is_selected() {
    let mut bytes = crate::test_support::test_b5::b5_closed_triangle_stream();
    bytes.push(0xff);
    bytes.extend(crate::test_support::test_b5::b5_closed_triangle_stream());
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let (runs, graph) = crate::test_support::with_service_context(|ctx| {
        let runs = topology_runs(ctx, &bytes, &mut crate::nurbs::LaneRefusals::new())?.len();
        let graph = crate::families::b5::graph::parse(ctx, &bytes, &mut refusal)?;
        Ok::<_, cadmpeg_core::CodecError>((runs, graph))
    })
    .expect("resolve the topology runs");
    assert_eq!(runs, 2);
    assert!(graph.is_none());
    assert_eq!(
        refusal
            .take_notes()
            .iter()
            .map(|note| note.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::CatiaLossCode::TopologyB5GraphAmbiguous.kind()]
    );
}

#[test]
fn conflicting_duplicate_b5_object_ids_name_every_id() {
    use crate::test_support::test_b5::append_b5_record;

    let mut bytes = Vec::new();
    let ids: Vec<u32> = (10..20).collect();
    for &id in &ids {
        append_b5_record(&mut bytes, 0x5f, id, &[1, 2, 3, 4]);
        append_b5_record(&mut bytes, 0x5f, id, &[5, 6, 7, 8]);
    }
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let frames: Vec<_> = object_stream_frames(&bytes).collect();
    let _ =
        super::super::topology_records_and_candidates(&bytes, &frames, None, Some(&mut refusal));
    let notes = refusal.take_notes();
    assert!(
        notes.len() >= 2,
        "10 ids should split into chunks of 8: {notes:?}"
    );
    let joined: String = notes
        .iter()
        .map(|n| n.message.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    for id in ids {
        assert!(
            joined.contains(&id.to_string()),
            "missing id {id} in {joined}"
        );
    }
}

#[test]
fn a_face_frame_without_a_face_payload_is_no_topology_root() {
    use crate::test_support::test_b5::{append_b5_record, b5_plane_payload};

    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 100, &b5_plane_payload([0.0; 3]));
    bytes.push(0xff);
    let mut face = face_payload(100, 9);
    face.extend_from_slice(&[0x7f; 5]);
    append_b5_record(&mut bytes, 0x5f, 500, &face);
    let populations =
        object_stream_populations(&bytes, &mut crate::nurbs::LaneRefusals::new()).len();
    assert_eq!(populations, 2);
}

#[test]
fn ambiguous_implicit_pcurve_binding_reports_loss() {
    use crate::test_support::test_b5::{append_b5_record, b5_object_ref, b5_plane_payload};

    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 100, &b5_plane_payload([0.0; 3]));
    append_b5_record(&mut bytes, 0x27, 101, &b5_plane_payload([0.0, 0.0, 1.0]));
    // Curve wrapper 0x23 referencing implicit pcurve 200 (no record in stream).
    append_b5_record(&mut bytes, 0x23, 250, &counted_references(&[200]));
    // Edge 0x5e with support 250, vertices 310/311, parameter incidences 320/321, terminal 0x01.
    let mut edge = vec![0x85];
    for id in [250u32, 310, 311, 320, 321] {
        edge.extend_from_slice(&b5_object_ref(id));
    }
    edge.push(0x01);
    append_b5_record(&mut bytes, 0x5e, 300, &edge);
    for (loop_id, surface_id) in [(400u32, 100u32), (401, 101)] {
        let mut loop_payload = vec![0x83];
        loop_payload.extend_from_slice(&b5_object_ref(200));
        loop_payload.extend_from_slice(&b5_object_ref(300));
        loop_payload.extend_from_slice(&b5_object_ref(surface_id));
        loop_payload.extend_from_slice(&[
            0x81, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0x01,
        ]);
        append_b5_record(&mut bytes, 0x62, loop_id, &loop_payload);
    }
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let graph = crate::test_support::with_service_context(|ctx| {
        crate::families::b5::graph::parse(ctx, &bytes, &mut refusal)
    })
    .expect("parse b5 graph");
    assert!(graph.is_none());
    let notes = refusal.take_notes();
    assert!(
        notes.iter().any(|note| note.code
            == crate::loss::CatiaLossCode::TopologyB5GraphAmbiguous.kind()
            && note.count == Some(1)),
        "expected TopologyB5GraphAmbiguous(count=1) for conflicting implicit pcurve surface binding, got {notes:?}"
    );
}
