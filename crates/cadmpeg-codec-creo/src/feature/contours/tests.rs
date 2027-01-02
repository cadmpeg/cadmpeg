// SPDX-License-Identifier: Apache-2.0
use super::read;

const SCHEMA: &[u8] = b"\xe0\x00contours\0\xf8\x01\xf7\x44\xfb\xe2\
    \xe0\x01p_srf\0\x04\xe0\x01srf_id\0\x04\
    \xe0\x00removed\0\xf8\x01\xf7\x46\xfb\xe2\
    \xe0\x01edges\0\xf8\x01\x09\xe0\x01first_edge_id\0\x09\
    \xe0\x01trv\0\x01\xe0\x01prev_cntr_id\0\xf6\
    \xe0\x02envlp\0\xf9\x02\x02\x18\xe6\
    \xe0\x00inserted\0\xf2\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\
    \x0a\x0a\x01\xf6\x18\xe6\xf4\x04\xf7\x49\xe1";
const END: &[u8] = b"\xf4\x04\xf7\x49\xe1";

type Face<'a> = (u8, &'a [u8], Option<&'a [u8]>);

fn boundary(bytes: &mut Vec<u8>, edges: &[u8], explicit: bool) {
    if explicit {
        bytes.extend_from_slice(&[0xf8, u8::try_from(edges.len()).expect("small boundary")]);
    }
    bytes.extend_from_slice(edges);
    bytes.extend_from_slice(&[
        *edges.first().expect("nonempty boundary"),
        1,
        0xf6,
        0x18,
        0xe6,
    ]);
}

fn positional(faces: &[Face<'_>], first_count: bool) -> Vec<u8> {
    let mut bytes = vec![
        0xf8,
        u8::try_from(faces.len()).expect("small array"),
        0xf7,
        0x44,
        0xfb,
        0xe2,
        0xf7,
        0x45,
    ];
    for (index, (face, old, new)) in faces.iter().enumerate() {
        if index != 0 {
            bytes.extend_from_slice(b"\xf3\xf7\x44\xe2");
        }
        bytes.extend_from_slice(&[*face, *face, 0xf8, 1, 0xf7, 0x46, 0xfb, 0xe2, 0xf7, 0x48]);
        boundary(&mut bytes, old, index != 0 || first_count);
        bytes.extend_from_slice(b"\xf2\xf7\x47");
        match new {
            Some(new) => {
                bytes.extend_from_slice(b"\xf8\x01\xf7\x47\xfb\xe2\xf7\x48");
                boundary(&mut bytes, new, true);
            }
            None => bytes.push(0xe1),
        }
    }
    bytes.extend_from_slice(END);
    bytes
}

fn infer(body: &[u8]) -> Option<Vec<u32>> {
    let payload = [b"#AllFeatur\n".as_slice(), SCHEMA, body].concat();
    let start = payload.len().checked_sub(body.len()).expect("row start");
    edges(&payload, start..payload.len())
}

fn edges(payload: &[u8], row: std::ops::Range<usize>) -> Option<Vec<u32>> {
    read(payload, row).map(|replaced| replaced.into_keys().collect())
}

#[test]
fn labelled_before_and_after_boundaries_are_complete() {
    assert_eq!(edges(SCHEMA, 0..SCHEMA.len()), Some(vec![]));
    let broken = SCHEMA.strip_suffix(END).expect("array only");
    assert_eq!(edges(broken, 0..broken.len()), None);
}

#[test]
fn a_closed_edge_replaced_on_two_faces_is_selected() {
    let body = positional(&[(10, &[12], Some(&[20])), (11, &[12], Some(&[21]))], true);
    assert_eq!(infer(&body), Some(vec![12]));
    let one_face = positional(&[(10, &[12], Some(&[20]))], true);
    assert_eq!(infer(&one_face), Some(vec![]));
}

#[test]
fn several_replaced_edges_are_selected_together() {
    let body = positional(
        &[(10, &[12, 13], Some(&[20])), (11, &[12, 13], Some(&[21]))],
        true,
    );
    assert_eq!(infer(&body), Some(vec![12, 13]));
    let nonmanifold = positional(
        &[(10, &[12], None), (11, &[12], None), (14, &[12], None)],
        true,
    );
    assert_eq!(infer(&nonmanifold), Some(vec![]));
}

#[test]
fn a_shortened_neighbor_has_a_new_edge_shared_by_its_faces() {
    let shortened = positional(&[(10, &[12], Some(&[20])), (11, &[12], Some(&[20]))], true);
    assert_eq!(infer(&shortened), Some(vec![]));
    let retained = positional(&[(10, &[12], Some(&[12])), (11, &[12], Some(&[21]))], true);
    assert_eq!(infer(&retained), Some(vec![]));
}

#[test]
fn only_new_shared_edges_exclude_a_candidate() {
    let unchanged = positional(
        &[(10, &[12, 13], Some(&[13])), (11, &[12, 13], Some(&[13]))],
        true,
    );
    assert_eq!(infer(&unchanged), Some(vec![12]));
    let new_shared = positional(
        &[(10, &[12, 13], Some(&[20])), (11, &[12, 13], Some(&[20]))],
        true,
    );
    assert_eq!(infer(&new_shared), Some(vec![]));
}

#[test]
fn count_replay_uses_the_last_boundary_in_the_same_stream() {
    let inherited = positional(&[(10, &[12], Some(&[20])), (11, &[12], Some(&[21]))], false);
    assert_eq!(infer(&inherited), Some(vec![12]));
    let declarations = b"\xe0\x00contours\0\xf8\x01\xf7\x44\xfb\
        \xe0\x00removed\0\xf8\x01\xf7\x46\xfb\
        \xe0\x00inserted\0\xf8\x01\xf7\x47\xfb";
    let payload = [declarations.as_slice(), inherited.as_slice()].concat();
    assert_eq!(edges(&payload, declarations.len()..payload.len()), None);
}

#[test]
fn a_removed_face_can_have_null_inserted_boundaries() {
    let body = positional(&[(10, &[12], None), (11, &[12], Some(&[21]))], true);
    assert_eq!(infer(&body), Some(vec![12]));
    let duplicate_face = positional(&[(10, &[12], None), (10, &[12], None)], true);
    assert_eq!(infer(&duplicate_face), None);
}

#[test]
fn a_null_inserted_field_can_be_omitted_before_the_next_face() {
    let body = positional(&[(10, &[12], None), (11, &[12], None)], true);
    let omitted = body
        .windows(4)
        .position(|bytes| bytes == b"\xf2\xf7\x47\xe1")
        .expect("null");
    let mut body = body;
    drop(body.drain(omitted..omitted.checked_add(4).expect("field end")));
    assert_eq!(infer(&body), Some(vec![12]));
    let end = body.len().checked_sub(END.len()).expect("end");
    assert_eq!(
        infer(body.get(..end).expect("without following field")),
        None
    );
}

#[test]
fn a_seam_used_twice_by_one_face_is_not_two_faces() {
    let seam = positional(&[(10, &[12, 12], Some(&[20]))], true);
    assert_eq!(infer(&seam), Some(vec![]));
    let shared = positional(&[(10, &[12, 12], None), (11, &[12], None)], true);
    assert_eq!(infer(&shared), Some(vec![12]));
}

#[test]
fn a_partial_array_never_supplies_a_partial_selection() {
    let body = positional(&[(10, &[12], Some(&[20])), (11, &[12], Some(&[21]))], true);
    let end = body.len().checked_sub(END.len()).expect("array end");
    for cutoff in 0..=end {
        assert_eq!(
            infer(body.get(..cutoff).expect("prefix")),
            None,
            "cutoff {cutoff}"
        );
    }
    assert_eq!(infer(&[body.as_slice(), body.as_slice()].concat()), None);
}

#[test]
fn an_unread_envelope_or_inconsistent_face_id_refuses_the_array() {
    let body = positional(&[(10, &[12], None), (11, &[12], None)], true);
    let mut unknown = body.clone();
    let at = unknown
        .windows(2)
        .position(|bytes| bytes == b"\x18\xe6")
        .expect("envelope");
    *unknown.get_mut(at).expect("head") = 0xff;
    assert_eq!(infer(&unknown), None);
    let mut inconsistent = body;
    *inconsistent.get_mut(9).expect("second face identifier") = 11;
    assert_eq!(infer(&inconsistent), None);
}

#[test]
fn null_removed_boundaries_start_at_the_inserted_field() {
    let mut body = positional(&[(10, &[12], None), (11, &[12], None)], true);
    body.truncate(body.len().checked_sub(END.len()).expect("array end"));
    *body.get_mut(1).expect("face count") = 3;
    body.extend_from_slice(b"\xf3\xf7\x44\xe2\x0e\x0e\xf2\xf7\x47\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\xf8\x01\x16\x16\x01\xf6\x18\xe6");
    body.extend_from_slice(END);
    assert_eq!(infer(&body), Some(vec![12]));
    let bad_class = b"\xe0\x00inserted\0\xf8\x01\xf7\x50\xfb";
    assert_eq!(infer(&[body.as_slice(), bad_class].concat()), None);
}

#[test]
fn multiple_boundaries_of_a_face_share_the_boundary_count_state() {
    let mut body =
        b"\xf8\x02\xf7\x44\xfb\xe2\xf7\x45\x0a\x0a\xf8\x02\xf7\x46\xfb\xe2\xf7\x48".to_vec();
    boundary(&mut body, &[12], true);
    body.extend_from_slice(b"\xf1\xf7\x46\xe2");
    boundary(&mut body, &[13], false);
    body.extend_from_slice(
        b"\xf2\xf7\x47\xe1\xf3\xf7\x44\xe2\x0b\x0b\xf8\x01\xf7\x46\xfb\xe2\xf7\x48",
    );
    boundary(&mut body, &[12, 13], true);
    body.extend_from_slice(b"\xf2\xf7\x47\xe1");
    body.extend_from_slice(END);
    assert_eq!(infer(&body), Some(vec![12, 13]));
    let mut missing_boundary = body;
    let second = missing_boundary
        .windows(4)
        .position(|bytes| bytes == b"\xf1\xf7\x46\xe2")
        .expect("second boundary");
    *missing_boundary.get_mut(second).expect("continuation") = 0xff;
    assert_eq!(infer(&missing_boundary), None);
}

#[test]
fn a_protrusion_can_declare_contours_for_a_later_round() {
    let round = positional(&[(10, &[12], None), (11, &[12], None)], false);
    let prefix = [
        b"#AllFeatur\n\x04\x90\x01\xe3\xf6\x83\x95\xe1".as_slice(),
        SCHEMA,
        b"\xe3\x07\x90\x01\xe3\xf6\x83\x91\xe1",
    ]
    .concat();
    let payload = [prefix.as_slice(), round.as_slice()].concat();
    assert_eq!(edges(&payload, prefix.len()..payload.len()), Some(vec![12]));
    assert_eq!(edges(&round, 0..round.len()), None);
}

#[test]
fn declared_counts_are_bounded_by_the_feature_row() {
    for body in [
        b"\xf8\xc0\x40\x00\xf7\x44\xfb\xe2".as_slice(),
        b"\xf8\x00\xf7\x44\xfb\xe2",
        b"\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0a\x0a\xf8\x01\xf7\x46\xfb\xe2\xf7\x48\xf8\xc0\x40\x00\x0c",
    ] {
        assert_eq!(infer(body), None);
    }
}
