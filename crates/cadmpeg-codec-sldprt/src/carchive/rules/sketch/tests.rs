//! Byte-level tests of the sketch rules.

mod groups;
mod long_tags;
mod record_ends;
mod region_tail;
mod zero_runs;

/// A u16 `0` can stand between two faces of a shell's list. It is no member. Before the first
/// face, and in the list of another feature, it is a null member.
#[test]
fn a_shell_list_reads_a_face_after_a_face_and_two_zero_bytes() {
    let face = crate::test_support::carchive::inline_declaration("moCompFace_c");
    // The two members of the list: whether the read of the second one is that of the face, which
    // this stream does not hold whole, and how many members were kept.
    let read = |owner: &str, members: [&[u8]; 2]| {
        let bytes = [&2_u16.to_le_bytes()[..], members[0], members[1], &face].concat();
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            reader.objs.insert(5, "moCompFace_c".into());
            reader.open.push((owner.into(), 0));
            reader.open.push(("suObList".into(), 0));
            let failed = super::oblist(reader).is_err();
            let kept = reader.fillet_lists.iter().map(|list| list.members.len());
            (failed, kept.sum::<usize>())
        })
    };
    let (earlier, zeros) = (&[5, 0][..], &[0, 0][..]);
    assert_eq!(read("moShell_c", [earlier, zeros]), (true, 1));
    assert_eq!(read("Fillet_c", [earlier, zeros]), (false, 2));
    assert_eq!(read("moShell_c", [zeros, &[]]), (true, 1));
    assert_eq!(read("moChamfer_c", [earlier, zeros]), (false, 0));
}
