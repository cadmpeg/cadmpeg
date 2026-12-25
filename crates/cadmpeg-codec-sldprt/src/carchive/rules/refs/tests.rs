use crate::test_support::carchive::read_with;
use crate::test_support::cstring;

use crate::carchive::reader::{Ptr, Stop, V};

/// A declared `moFaceRef_c` with no hops and its eight zero bytes, then `rest`,
/// with the offset where `rest` starts.
fn face_reference(rest: &[u8]) -> (Vec<u8>, usize) {
    let name = "moFaceRef_c";
    let mut bytes = vec![0xff, 0xff, 0, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    for value in [1_u32, 0, 0, 0, 1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&super::MARKER);
    bytes.extend_from_slice(&[0; 2 + 8]);
    let end = bytes.len();
    bytes.extend_from_slice(rest);
    (bytes, end)
}

/// The reader position after the face reference in `bytes` at `version`.
fn end_after(bytes: &[u8], version: u32) -> usize {
    read_with(bytes, Some(version), |reader| {
        reader
            .ptr(Some(&["moFaceRef_c"]))
            .expect("the reference reads");
        reader.p
    })
}

#[test]
fn a_face_reference_below_swversion_14000_ends_with_four_zero_bytes() {
    for version in [12000, 13000] {
        let (bytes, end) = face_reference(&[0, 0, 0, 0, 0xaa, 0xaa]);
        assert_eq!(end_after(&bytes, version), end + 4, "swVersion {version}");
        let (bytes, end) = face_reference(&[0, 0, 1, 0, 0xaa, 0xaa]);
        assert_eq!(end_after(&bytes, version), end, "swVersion {version}");
    }
}

#[test]
fn a_swversion_14000_face_reference_ends_with_its_version_word() {
    let mut rest = 14000_u32.to_le_bytes().to_vec();
    rest.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0]);
    let (bytes, end) = face_reference(&rest);
    assert_eq!(end_after(&bytes, 14000), end + 8);
}

#[test]
fn a_swversion_14000_face_reference_without_a_version_word_reads_no_zero_bytes_more() {
    let (bytes, end) = face_reference(&[0, 0, 0, 0, 0xaa, 0xaa]);
    assert_eq!(end_after(&bytes, 14000), end);
}

/// The bytes that stand after a reference in the stream: a class tag that is no zero run.
const AFTER: [u8; 6] = [0x42, 0x82, 0x01, 0x00, 0x00, 0x00];

/// A declared reference of `class` with `count` null entries and `trailer` zero bytes, then `AFTER`.
fn reference(class: &str, count: u32, trailer: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(class.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(class.as_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&[0, 2, 0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&super::MARKER);
    bytes.extend_from_slice(&[0, 0]);
    for _ in 0..count {
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes.resize(bytes.len() + trailer, 0);
    bytes.extend_from_slice(&AFTER);
    bytes
}

/// Reads the reference at the start of `bytes` in a file of `ver`; the object's value and the
/// read position behind it, or the stop.
fn read(bytes: &[u8], ver: Option<u32>) -> Result<(V, usize), Stop> {
    read_with(bytes, ver, |reader| match reader.ptr(None)? {
        Ptr::Obj { value, .. } => Ok((value, reader.p)),
        other => panic!("an object, not {}", other.kind()),
    })
}

#[test]
fn an_edge_reference_ends_with_eight_zero_bytes() {
    let bytes = reference("moEdgeRef_c", 3, 8);
    let (value, end) = read(&bytes, Some(11000)).expect("the reference reads");
    assert_eq!(value.get("cnt"), &V::from(3_u32));
    assert_eq!(end, bytes.len() - AFTER.len());
}

#[test]
fn a_reference_below_10000_with_eight_zero_bytes_reads_them_all() {
    let bytes = reference("moEdgeRef_c", 2, 8);
    let (_, end) = read(&bytes, Some(9000)).expect("the reference reads");
    assert_eq!(end, bytes.len() - AFTER.len());
}

#[test]
fn an_edge_reference_below_10000_can_end_with_four_zero_bytes() {
    for class in ["moEdgeRef_c", "moLoopRef_c"] {
        let bytes = reference(class, 5, 4);
        let (value, end) = read(&bytes, Some(9000)).expect("the reference reads");
        assert_eq!(value.get("cnt"), &V::from(5_u32));
        assert_eq!(end, bytes.len() - AFTER.len());
    }
}

/// A reference whose last counted hop is null writes no trailer: it ends after its hops, and the
/// zero bytes after them belong to the next object.
fn ends_after_its_hops(bytes: &[u8], ver: Option<u32>, trailer: usize) {
    let (value, end) = read(bytes, ver).expect("the reference reads");
    assert_eq!(value.get("guid"), &V::None);
    assert_eq!(end, bytes.len() - AFTER.len() - trailer);
}

#[test]
fn an_edge_reference_from_10000_on_with_a_null_last_hop_ends_before_four_zero_bytes() {
    let bytes = reference("moEdgeRef_c", 2, 4);
    for ver in [Some(10000), Some(11000), None] {
        ends_after_its_hops(&bytes, ver, 4);
    }
}

#[test]
fn a_reference_with_a_null_last_hop_ends_before_fewer_than_four_zero_bytes() {
    ends_after_its_hops(&reference("moEdgeRef_c", 2, 3), Some(9000), 3);
}

#[test]
fn a_face_reference_below_10000_with_a_null_last_hop_ends_before_four_zero_bytes() {
    ends_after_its_hops(&reference("moFaceRef_c", 2, 4), Some(9000), 4);
}

/// A declared `moFaceRef_c` with no counted hops, its twelve trailer zero bytes, `tail` and
/// `AFTER`.
fn face_reference_tail(tail: &[u8]) -> Vec<u8> {
    let mut bytes = reference("moFaceRef_c", 0, 0);
    let after = bytes.split_off(bytes.len() - AFTER.len());
    bytes.resize(bytes.len() + 12, 0);
    bytes.extend_from_slice(tail);
    bytes.extend_from_slice(&after);
    bytes
}

/// A GUID the face references state.
const GUID: &str = "8F5B2443-5859-4d24-9B66-7D7C06B48FA4";

#[test]
fn a_face_reference_reads_the_guid_that_follows_its_trailer() {
    for lead in [0, 2, 4] {
        let mut tail = vec![0; lead];
        tail.extend_from_slice(&cstring(GUID));
        let bytes = face_reference_tail(&tail);
        let (value, end) = read(&bytes, Some(7000)).expect("the reference reads");
        assert_eq!(value.get("guid"), &V::from(GUID), "lead {lead}");
        assert_eq!(end, bytes.len() - AFTER.len(), "lead {lead}");
    }
}

/// Whether the reference at the start of `bytes` leaves the walk reporting bytes it did not
/// read.
fn jumped(bytes: &[u8], ver: Option<u32>) -> bool {
    read_with(bytes, ver, |reader| {
        reader.ptr(None).expect("the reference reads");
        reader.jumped
    })
}

#[test]
fn a_face_reference_that_reads_zeros_before_its_guid_passes_over_no_byte() {
    for lead in [2, 4, 8] {
        let mut tail = vec![0; lead];
        tail.extend_from_slice(&cstring(GUID));
        assert!(
            !jumped(&face_reference_tail(&tail), Some(7000)),
            "lead {lead}"
        );
    }
}

#[test]
fn a_face_reference_reads_the_guid_that_follows_its_version_and_zero_word() {
    for (gap, lead) in [(2_usize, 0_usize), (4, 2), (6, 4)] {
        let mut bytes = reference("moFaceRef_c", 0, 0);
        let after = bytes.split_off(bytes.len() - AFTER.len());
        bytes.extend(vec![0; 8 + gap]);
        bytes.extend(7000_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(vec![0; 4 + lead]);
        bytes.extend_from_slice(&cstring(GUID));
        bytes.extend_from_slice(&after);
        let (value, end) = read(&bytes, Some(7000)).expect("the reference reads");
        assert_eq!(value.get("guid"), &V::from(GUID), "gap {gap}, lead {lead}");
        assert_eq!(end, bytes.len() - AFTER.len(), "gap {gap}, lead {lead}");
    }
}

#[test]
fn a_face_reference_leaves_a_guid_that_stands_before_its_trailer_ends() {
    let mut tail = vec![0; 3];
    tail.extend_from_slice(&cstring(GUID));
    let bytes = face_reference_tail(&tail);
    let (value, end) = read(&bytes, Some(7000)).expect("the reference reads");
    assert_eq!(value.get("guid"), &V::None);
    assert_eq!(end, bytes.len() - AFTER.len() - tail.len());
}

#[test]
fn a_face_reference_inside_a_mark_record_states_no_guid() {
    let mut tail = vec![0, 0];
    tail.extend_from_slice(&cstring(GUID));
    let bytes = face_reference_tail(&tail);
    read_with(&bytes, Some(7000), |reader| {
        reader.open.push(("moPMarkRecord_c".into(), 0));
        let Ptr::Obj { value, .. } = reader.ptr(None).expect("the reference reads") else {
            panic!("an object");
        };
        assert_eq!(value.get("guid"), &V::None);
    });
}

#[test]
fn a_face_reference_leaves_a_string_that_is_no_guid() {
    let mut tail = vec![0];
    tail.extend_from_slice(&cstring("Face A"));
    let bytes = face_reference_tail(&tail);
    let (value, end) = read(&bytes, Some(7000)).expect("the reference reads");
    assert_eq!(value.get("guid"), &V::None);
    assert_eq!(end, bytes.len() - AFTER.len() - tail.len());
}

#[test]
fn an_edge_reference_reads_no_guid_after_its_trailer() {
    let mut tail = vec![0, 0];
    tail.extend_from_slice(&cstring(GUID));
    let mut bytes = reference("moEdgeRef_c", 0, 0);
    let after = bytes.split_off(bytes.len() - AFTER.len());
    bytes.resize(bytes.len() + 8, 0);
    bytes.extend_from_slice(&tail);
    bytes.extend_from_slice(&after);
    let (value, end) = read(&bytes, Some(7000)).expect("the reference reads");
    assert_eq!(value.get("guid"), &V::None);
    assert_eq!(end, bytes.len() - AFTER.len() - tail.len());
}

/// `zeros` zero bytes, version 7000, four zero bytes and a byte that ends the trailer's run.
fn trailer(zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend_from_slice(&7000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0, 9]);
    bytes
}

fn lead_of(bytes: &[u8]) -> Option<usize> {
    read_with(bytes, Some(18000), |reader| super::trailer_lead(reader))
}

#[test]
fn a_reference_trailer_can_write_two_or_four_zero_bytes_before_its_version() {
    assert_eq!(lead_of(&trailer(8)), Some(8));
    assert_eq!(lead_of(&trailer(2)), Some(2));
    assert_eq!(lead_of(&trailer(4)), Some(4));
    assert_eq!(lead_of(&trailer(1)), None);
    let mut bytes = trailer(2);
    bytes[6] = 1;
    assert_eq!(lead_of(&bytes), None);
}

/// A reference's handle block of the form that opens with ten zero bytes: an identifier, u32 `0`,
/// i32 `-1`, u32 `0`, `run` in place of the -12345 run and u32 `0`, the version `version`, twelve
/// zero bytes and i32 `-1`.
fn handle_block(run: [u32; 3], version: u32) -> Vec<u8> {
    let mut bytes = vec![0; 10];
    for word in [0x65_u32, 0, u32::MAX, 0] {
        bytes.extend(word.to_le_bytes());
    }
    for word in run {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes
}

fn handle_block_end(bytes: &[u8]) -> Result<usize, Stop> {
    read_with(bytes, Some(14000), |reader| {
        super::refblock(reader).map(|()| reader.p)
    })
}

#[test]
fn a_handle_block_can_write_three_words_in_place_of_its_minus_12345_run() {
    let minus = 0xffff_cfc7_u32;
    for run in [[minus; 3], [0x44, 2, 0]] {
        let bytes = handle_block(run, 14000);
        assert_eq!(handle_block_end(&bytes), Ok(bytes.len()), "{run:?}");
    }
    assert!(handle_block_end(&handle_block([0x44, 2, 0], 13)).is_err());
}

#[test]
fn only_the_ten_zero_form_takes_three_words_in_place_of_its_minus_12345_run() {
    // The form that opens with zero bytes, u32 `1`, u32 `0`, an identifier and twelve zero bytes.
    let mut bytes = vec![0; 4];
    for word in [1_u32, 0, 0x65] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 12]);
    for word in [0x44_u32, 2, 0, 0, 14000] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    assert!(handle_block_end(&bytes).is_err());
}

/// A hop: `open` (a declaration or a tag), a null owner, its `moFR_c` and one word.
fn hop(open: &[u8], frame: &[u8]) -> Vec<u8> {
    let mut bytes = open.to_vec();
    bytes.extend([0; 2]);
    bytes.extend_from_slice(frame);
    bytes.extend([0; 2 + 8]);
    bytes.extend(1_u32.to_le_bytes());
    bytes
}

/// A `moVertexRef_c` body with one counted hop, eight zero bytes, a further hop, eight zero bytes
/// and a declaration of `next`; with the start of the further hop and of `next`.
fn vertex_then(next: &str) -> (Vec<u8>, usize, usize) {
    let declare = crate::test_support::carchive::inline_declaration;
    let mut bytes = vec![0xff; 8];
    bytes.extend(1_u32.to_le_bytes());
    bytes.resize(38, 0);
    bytes.extend(hop(&declare("moSimpleSurfIdRep_c"), &declare("moFR_c")));
    bytes.extend([0; 8]);
    let further = bytes.len();
    bytes.extend(hop(&[0, 0x80], &[2, 0x80]));
    bytes.extend([0; 8]);
    let end = bytes.len();
    bytes.extend(declare(next));
    (bytes, further, end)
}

#[test]
fn hops_between_a_vertex_and_the_next_edge_belong_to_the_edge_that_holds_the_vertex() {
    let read = |bytes: &[u8]| {
        read_with(bytes, Some(13000), |reader| {
            super::vertexref(reader).map(|_| (reader.p, reader.counter))
        })
    };
    // Two declarations and their objects: the further hop's two objects belong to the edge.
    let (bytes, further, _) = vertex_then("moEdgeRef_c");
    assert_eq!(read(&bytes), Ok((further, 4)));
}

/// An edge reference can hold a vertex before its own hops, or a pointer to the vertex of an
/// earlier one. The counted hops of the vertex are not the edge's.
#[test]
fn an_edge_reference_leaves_out_the_hops_of_the_vertex_that_it_holds() {
    let declare = crate::test_support::carchive::inline_declaration;
    let words = |words: &[u32]| words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let hop = |local: u32| {
        let own: Vec<u8> = words(&[7, 11, local]);
        let class = [&declare("moSimpleSurfIdRep_c")[..], &[0, 0]].concat();
        [&class[..], &declare("moFR_c"), &[0, 0], &own].concat()
    };
    let reference = |kind: u32, vertex: &[u8]| {
        let head: Vec<u8> = words(&[kind, 0, 2, 0x200, 7]);
        let own = [hop(2), hop(3)].concat();
        [&head, &super::MARKER[..], vertex, &own, &[0; 8]].concat()
    };
    let vertex = [
        &declare("moVertexRef_c")[..],
        &[0xff; 8],
        &1_u32.to_le_bytes(),
        &[0; 26],
        &hop(1),
        &[0; 12],
    ];
    let mut bytes = declare("moEdgeRef_c");
    bytes.extend(reference(1, &vertex.concat()));
    let second = bytes.len();
    // The class of the first reference, then the vertex, the fourth object from zero.
    bytes.extend([0, 0x80]);
    bytes.extend(reference(2, &[3, 0]));
    bytes.extend(declare("moEdgeRef_c"));
    read_with(&bytes, Some(13000), |reader| {
        reader.ptr(None).expect("the reference reads");
        reader.p = second;
        reader.ptr(None).expect("the second reference reads");
        let locals = reader.edge_refs.iter().map(|(_, lists)| {
            let locals = lists.iter().map(|list| list.last().copied());
            locals.collect::<Vec<_>>()
        });
        let own = vec![Some(2), Some(3)];
        assert_eq!(locals.collect::<Vec<_>>(), [own.clone(), own]);
    });
}
