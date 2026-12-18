//! The vertex that an up-to-vertex end spec stores for a sketch point.

use super::*;

/// An up-to-vertex end spec whose point reference names a sketch point:
/// its class token repeats before its body and it has no component path.
/// `copy` is the vertex before the handle block's lead, which has a u16 `0`
/// when `zero_lead` is set; the block ends with `tail` and the vertex, and
/// `after` follows the vertex. Returns the payload and the handle offset.
fn sketch_point_end_spec(
    copy: Option<[f64; 3]>,
    zero_lead: bool,
    tail: &[u8],
    vertex: [f64; 3],
    after: &[u8],
) -> (Vec<u8>, usize) {
    let mut payload = vec![0; 30];
    payload[..2].copy_from_slice(&[0x0c, 0x8e]);
    payload[4] = 1;
    payload[18] = 3;
    payload.extend_from_slice(&[0x4f, 0x81, 0xbd, 0x80, 0x2d, 0x80, 2, 0, 0, 0, 0]);
    payload.extend_from_slice(&[0; 8]);
    match copy {
        Some(copy) => copy
            .iter()
            .for_each(|value| payload.extend_from_slice(&value.to_le_bytes())),
        None => payload.extend_from_slice(&[0x55; 24]),
    }
    if zero_lead {
        payload.extend_from_slice(&[0, 0]);
    }
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x80]);
    payload.extend_from_slice(&[0; 14]);
    let handle = payload.len();
    payload.extend_from_slice(&(-12345i32).to_le_bytes().repeat(3));
    payload.extend_from_slice(&[0, 0, 0, 0, 0x50, 0x46, 0, 0]);
    payload.extend_from_slice(tail);
    for value in vertex {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(after);
    payload.extend_from_slice(&[0; 16]);
    (payload, handle)
}

#[test]
fn compact_extrusion_to_vertex_reads_a_sketch_point_by_its_stored_vertex() {
    let path_arena = cadmpeg_core::decode::DecodeArena::new();
    let (path_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &path_arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("component path test context");
    let read = |payload: &[u8]| {
        compact_extrusion_to_vertex_at(&path_ctx, payload, 0, payload.len())
            .expect("parse the compact extrusion termination at a vertex")
    };
    let twelve_and_minus_one = [[0; 12].as_slice(), &[0xff; 4]].concat();

    // Twelve zero bytes and i32 -1 before the vertex.
    let vertex = [0.108_25, 0.0, -0.02];
    let (payload, handle) = sketch_point_end_spec(None, false, &twelve_and_minus_one, vertex, &[]);
    let (found, kind, point) = read(&payload).expect("a point reference with its stored vertex");
    assert_eq!(found, 30);
    assert_eq!(kind, CompactPointReferenceKind::Point);
    assert_eq!(point, Some(vertex));

    // Twelve zero bytes before the vertex that also precedes the block,
    // with or without the u16 0 before the block's lead.
    for zero_lead in [false, true] {
        let (payload, _) = sketch_point_end_spec(Some(vertex), zero_lead, &[0; 12], vertex, &[]);
        let (_, _, point) = read(&payload).expect("a point reference with its stored vertex");
        assert_eq!(point, Some(vertex));
    }

    // A second handle block leaves the vertex unknown, and with no path the
    // reference is not read.
    let mut twice = payload.clone();
    twice.extend_from_slice(&(-12345i32).to_le_bytes().repeat(3));
    assert_eq!(read(&twice), None);

    // A non-finite vertex is not a vertex.
    let mut infinite = payload.clone();
    infinite[handle + 36..handle + 44].copy_from_slice(&f64::INFINITY.to_le_bytes());
    assert_eq!(read(&infinite), None);
}

#[test]
fn compact_extrusion_to_vertex_reads_a_ten_zero_tail_whose_vertex_starts_with_zero_bytes() {
    let path_arena = cadmpeg_core::decode::DecodeArena::new();
    let (path_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &path_arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("component path test context");
    let read = |payload: &[u8]| {
        compact_extrusion_to_vertex_at(&path_ctx, payload, 0, payload.len())
            .expect("parse the compact extrusion termination at a vertex")
    };

    // The low two bytes of 2.0 and of 0.5 are zero, so the ten zero bytes
    // and the first coordinate start with a twelve-byte zero run.
    for vertex in [[2.0_f64, 0.25, -0.02], [0.5, -0.125, 0.0]] {
        assert_eq!(vertex[0].to_le_bytes()[..2], [0, 0]);
        for (copy, zero_lead) in [(None, false), (Some(vertex), false), (Some(vertex), true)] {
            let (payload, _) =
                sketch_point_end_spec(copy, zero_lead, &[0; 10], vertex, &[0x34, 0x12]);
            let (_, kind, point) =
                read(&payload).expect("a point reference with its stored vertex");
            assert_eq!(kind, CompactPointReferenceKind::Point);
            assert_eq!(point, Some(vertex));
        }
    }

    // After a u16 0 before the lead and two zero bytes after the vertex,
    // both tails find a copy of their vertex before the block: the vertex
    // is not read, and with no path the reference is not read.
    let vertex = [2.0, 0.25, -0.02];
    let (payload, _) = sketch_point_end_spec(Some(vertex), true, &[0; 10], vertex, &[0, 0]);
    assert_eq!(read(&payload), None);
}
