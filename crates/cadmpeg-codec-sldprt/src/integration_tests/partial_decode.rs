// SPDX-License-Identifier: Apache-2.0
//! One unreadable part of a document costs that part (spec §3.3).

use crate::test_support::container::{
    cfb_sector_mut, compound_with_stream, make_block, native_envelope_fixture, sldprt_with_body,
};
use crate::test_support::parasolid::{parasolid_with_body, triangle_body};
use crate::SldprtCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_test_support::bytes::put_u32;
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

const PARTITION: &str = "Config-0-Partition";

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("the document decodes"),
    )
}

fn unreadable(decoded: &EditableDecodeResult) -> Vec<&LossNote> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == record_unreadable_kind())
        .collect()
}

fn names_a_stub(decoded: &EditableDecodeResult, loss: &LossNote) -> bool {
    decoded
        .ir()
        .native
        .namespace_any("sldprt")
        .unwrap()
        .arenas()["unknowns"]
        .iter()
        .any(|stub| loss.message.contains(&format!(" record={}: ", stub.id())))
}

fn compound_with_partition() -> Vec<u8> {
    let partition = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    compound_with_wrapped(PARTITION, &partition)
}

fn compound_with_wrapped(name: &str, partition: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, partition).unwrap();
    let member = encoder.finish().unwrap();
    let mut wrapper = crate::layout::zlb_wrapper_header::MAGIC_VALUE.to_vec();
    wrapper.extend(u32::try_from(partition.len()).unwrap().to_le_bytes());
    wrapper.extend(u32::try_from(member.len()).unwrap().to_le_bytes());
    wrapper.extend(&member);
    wrapper.extend([0; 8]);
    compound_with_stream(name, &wrapper)
}

#[test]
fn a_cfb_stream_whose_chain_cannot_be_followed_costs_that_stream() {
    let baseline = decode(compound_with_partition());
    assert!(!baseline.ir().geometry.faces.is_empty());
    assert!(unreadable(&baseline).is_empty());

    let mut file = compound_with_partition();
    put_u32(cfb_sector_mut(&mut file, 9), 4, 1);
    let decoded = decode(file);
    assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
    let [loss] = unreadable(&decoded)[..] else {
        panic!("one loss names the stream");
    };
    assert!(loss.message.contains("part compound-stream \"Payload\""));
    assert!(loss.message.contains("cyclic"));
    assert!(names_a_stub(&decoded, loss));
    assert!(loss.message.contains(" offset=0 length=512 "));
    assert!(loss.message.contains(
        "the stream declares 4096 bytes; its length counts the 512 bytes its sector chain located"
    ));
    let stub = loss
        .message
        .split(" record=")
        .nth(1)
        .and_then(|rest| rest.split(": ").next())
        .expect("the loss names its stub");
    let retained = decoded
        .source_fidelity()
        .retained_record(stub)
        .expect("the stream's located bytes are retained");
    assert_eq!(retained.stream(), "Payload");
    assert_eq!(retained.byte_len(), 512);
    assert_eq!(
        retained.untyped(),
        &std::collections::BTreeSet::from([
            cadmpeg_core::decode::ArenaClass::Model,
            cadmpeg_core::decode::ArenaClass::Design
        ])
    );
}

#[test]
fn an_unread_partition_stream_is_not_reported_as_absent() {
    let mut file = compound_with_partition();
    put_u32(cfb_sector_mut(&mut file, 9), 10 * 4, 10);
    let decoded = decode(file);
    assert!(decoded.ir().geometry.faces.is_empty());
    let [loss] = unreadable(&decoded)[..] else {
        panic!("one loss names the partition stream");
    };
    assert!(loss
        .message
        .contains(&format!("part compound-stream \"{PARTITION}\"")));
    assert!(names_a_stub(&decoded, loss));
    let absent = crate::loss::SldprtLossCode::ContainerNoParasolidStream.kind();
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == absent));
}

#[test]
fn an_unterminated_cfb_stream_chain_is_read_and_reported() {
    let mut file = compound_with_partition();
    put_u32(cfb_sector_mut(&mut file, 9), 17 * 4, 0xdead_beef);
    let decoded = decode(file.clone());
    assert_eq!(
        decoded.ir().geometry,
        decode(compound_with_partition()).ir().geometry
    );
    assert!(unreadable(&decoded).is_empty());
    let noncanonical = crate::loss::SldprtLossCode::ContainerNoncanonical.kind();
    let [loss] = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == noncanonical)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one loss names the stream");
    };
    assert!(loss.message.starts_with(PARTITION));
    let Err(cadmpeg_ir::DecodeFailure::StrictRejected { rejection }) = SldprtCodec.decode(
        &mut Cursor::new(file),
        &crate::test_support::ir::strict_options(),
    ) else {
        panic!("a pinned decode refuses the compound deviation");
    };
    assert_eq!(rejection.loss().code, noncanonical);
}

const SECOND: &str = "Contents/CnfgObjs";

/// A native file with a body, a second member that holds bytes, and `more`.
fn directory_with(more: &[(&str, &[u8])]) -> Vec<u8> {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x20, SECOND, b"second member"));
    for (name, payload) in more {
        source.extend(make_block(0x20, name, payload));
    }
    native_envelope_fixture(&source)
}

/// The local header and the directory entry of each member.
fn member_headers(file: &[u8]) -> Vec<[usize; 2]> {
    use crate::layout::{
        outer_header as outer, zip_central_header as central, zip_eocd_header as eocd,
    };
    let root = file.len() - eocd::LEN;
    let field = |at: usize| {
        usize::try_from(u32::from_le_bytes(file[at..at + 4].try_into().unwrap())).unwrap()
    };
    let mut entry = field(root + eocd::CENTRAL_OFFSET) + outer::LEN;
    let mut headers = Vec::new();
    while entry < root {
        // The marker follows the four signature bytes of the local header.
        let local = field(entry + central::LOCAL_OFFSET) + outer::LEN + 4;
        headers.push([local, entry + central::VERSION_NEEDED]);
        entry += central::LEN + usize::from(file[entry + central::NAME_LEN]);
    }
    headers
}

fn set_checksums(file: &mut [u8], members: &[[usize; 2]], change: impl Fn(u32) -> u32) {
    for at in members.iter().flatten() {
        let field = at + crate::layout::block_frame_header::CRC32;
        let stored = u32::from_le_bytes(file[field..field + 4].try_into().unwrap());
        put_u32(file, field, change(stored));
    }
}

/// `file` with no valid checksum on any member.
fn without_checksums(mut file: Vec<u8>) -> Vec<u8> {
    let headers = member_headers(&file);
    set_checksums(&mut file, &headers, |stored| stored ^ 0x5a5a_5a5a);
    file
}

fn noncanonical(decoded: &EditableDecodeResult) -> usize {
    let code = crate::loss::SldprtLossCode::ContainerNoncanonical.kind();
    let losses = decoded.report().losses.iter();
    losses.filter(|loss| loss.code == code).count()
}

/// The body reads, and the file has one `container.noncanonical` and the given-up parts of `kinds`.
fn assert_read_without_checksums(file: Vec<u8>, kinds: &[&str]) {
    let baseline = decode(directory_with(&[]));
    assert!(!baseline.ir().geometry.faces.is_empty());
    assert_eq!(noncanonical(&baseline), 0);
    let scan = crate::test_support::container::scan(&file);
    let given_up: Vec<_> = scan
        .given_up
        .iter()
        .map(cadmpeg_ir::unknown::part::GivenUpPart::kind)
        .collect();
    assert_eq!(given_up, kinds);
    let decoded = decode(file);
    assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
    assert_eq!(unreadable(&decoded).len(), kinds.len());
    assert_eq!(noncanonical(&decoded), 1);
}

/// The members are given up as a file with checksums gives them up.
fn assert_not_read(file: Vec<u8>, given_up: usize) {
    let decoded = decode(file);
    assert!(decoded.ir().geometry.faces.is_empty());
    assert_eq!(unreadable(&decoded).len(), given_up);
    assert_eq!(noncanonical(&decoded), 0);
}

#[test]
fn a_directory_without_payload_checksums_is_read_and_reported() {
    let file = without_checksums(directory_with(&[]));
    assert_read_without_checksums(file.clone(), &[]);
    let Err(cadmpeg_ir::DecodeFailure::StrictRejected { rejection }) = SldprtCodec.decode(
        &mut Cursor::new(file),
        &crate::test_support::ir::strict_options(),
    ) else {
        panic!("a pinned decode refuses a directory without checksums");
    };
    assert_eq!(
        rejection.loss().code,
        crate::loss::SldprtLossCode::ContainerNoncanonical.kind()
    );
}

#[test]
fn an_empty_member_does_not_show_that_checksums_are_stored() {
    let empty = "Contents/Empty";
    let file = directory_with(&[(empty, b"")]);
    let headers = member_headers(&file);
    for change in [|_| 0, |_| u32::MAX, |stored: u32| stored ^ 0x5a5a_5a5a] {
        let mut file = file.clone();
        set_checksums(&mut file, &headers, change);
        assert_read_without_checksums(file.clone(), &[]);
        let scan = crate::test_support::container::scan(&file);
        assert!(scan.sections().any(|section| section.name() == Some(empty)));
    }
    // One member that holds bytes and an empty one do not show it either.
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x20, empty, b""));
    assert_not_read(without_checksums(native_envelope_fixture(&source)), 2);
}

#[test]
fn a_cut_member_of_a_directory_without_checksums_costs_that_member() {
    let mut file = without_checksums(directory_with(&[("Contents/Stamp", b"cut member")]));
    for at in member_headers(&file)[2] {
        file[at + crate::layout::block_frame_header::UNCOMP_SZ] += 1;
    }
    assert_read_without_checksums(file, &["native-block"]);
}

#[test]
fn a_directory_with_one_valid_checksum_gives_up_the_member_that_fails() {
    let mut file = directory_with(&[]);
    let headers = member_headers(&file);
    set_checksums(&mut file, &headers[..1], |stored| !stored);
    assert_not_read(file, 1);
}

#[test]
fn a_directory_without_checksums_and_with_a_wrong_size_is_not_read() {
    let mut file = without_checksums(directory_with(&[]));
    for at in member_headers(&file)[1] {
        file[at + crate::layout::block_frame_header::UNCOMP_SZ] ^= 1;
    }
    assert_not_read(file, 2);
}

#[test]
fn members_without_checksums_and_without_a_sound_directory_are_given_up() {
    // The two members and the directory.
    let mut longer = without_checksums(directory_with(&[]));
    longer.push(0);
    assert_not_read(longer, 3);
    let mut local_only = directory_with(&[]);
    let headers: Vec<_> = member_headers(&local_only)
        .iter()
        .map(|[local, _]| [*local; 2])
        .collect();
    set_checksums(&mut local_only, &headers, |stored| stored.rotate_left(1));
    assert_not_read(local_only, 3);
}

#[test]
fn marker_shaped_bytes_in_a_member_without_a_checksum_are_payload_bytes() {
    use crate::test_support::container::{make_cache_cell, make_stored_block};
    let frame = make_block(0x20, "Contents/Inner", b"inner payload");
    let mut damaged = frame.clone();
    damaged[crate::layout::block_frame_header::CRC32] ^= 1;
    let mut oversized = frame.clone();
    put_u32(
        &mut oversized,
        crate::layout::block_frame_header::UNCOMP_SZ,
        u32::MAX,
    );
    let cell = make_cache_cell(500, "PreviewPNG");
    for inner in [frame, damaged, oversized, cell] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x20, SECOND, b"second member"));
        source.extend(make_stored_block(0x20, "Contents/Outer", &inner));
        let file = without_checksums(native_envelope_fixture(&source));
        assert_read_without_checksums(file.clone(), &[]);
        let scan = crate::test_support::container::scan(&file);
        assert_eq!(scan.blocks.len(), member_headers(&file).len());
        assert!(scan.cache_cells.is_empty());
    }
}

#[test]
fn members_without_checksums_expand_once() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let large: Vec<u8> = (0..100_000_u32)
        .map(|at| at.wrapping_mul(2_654_435_761).to_be_bytes()[0])
        .collect();
    let file = directory_with(&[("Contents/Large", &large)]);
    let members = crate::test_support::container::scan(&file).blocks;
    let size: usize = members.iter().map(|block| block.payload.len()).sum();
    let mut policy = DecodePolicy::service();
    // The limit has room for the text of the envelope, not for a second expansion.
    policy.limits.max_decompressed_bytes_total = u64::try_from(size + size / 2).unwrap();
    for file in [file.clone(), without_checksums(file)] {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy).unwrap();
        assert_eq!(crate::container::scan(&ctx, root).unwrap().blocks.len(), 3);
    }
}

#[test]
fn a_native_block_that_fails_its_crc_costs_that_block() {
    let baseline = decode(sldprt_with_body(&triangle_body()));
    let mut bytes = sldprt_with_body(&triangle_body());
    let mut block = make_block(0x43, "Contents/Config-1-Partition", b"payload bytes");
    let crc = crate::layout::block_frame_header::CRC32;
    block[crc] ^= 0xff;
    let offset = bytes.len();
    bytes.extend(&block);
    let decoded = decode(bytes);
    assert!(!baseline.ir().geometry.faces.is_empty());
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        baseline.ir().geometry.faces.len()
    );
    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        baseline.ir().geometry.bodies.len()
    );
    let attributes = &decoded.ir().source.as_ref().expect("source").attributes;
    assert!(!attributes.contains_key("active_parasolid_block"));
    assert_eq!(
        attributes
            .get("sldprt_active_partition_unresolved")
            .map(String::as_str),
        Some("true")
    );
    let unread = crate::loss::SldprtLossCode::ConfigActivePartitionUnread.kind();
    let [note] = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == unread)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one note says why no active partition is chosen");
    };
    assert!(note.message.contains("Contents/Config-1-Partition"));
    let [loss] = unreadable(&decoded)[..] else {
        panic!("one loss names the block");
    };
    assert!(loss
        .message
        .contains("part native-block \"Contents/Config-1-Partition\""));
    assert!(loss.message.contains(&format!("offset={offset} ")));
    assert!(names_a_stub(&decoded, loss));
}

/// The offset of the zlib member of the last ZLB wrapper of `file`.
fn last_member(file: &[u8]) -> usize {
    let magic = crate::layout::zlb_wrapper_header::MAGIC_VALUE;
    file.windows(magic.len())
        .rposition(|window| window == magic)
        .expect("the wrapper")
        + crate::layout::zlb_wrapper_header::LEN
}

#[test]
fn a_history_in_a_wrapped_member_that_does_not_inflate_is_given_up_once() {
    let name = "KeyWords__ZLB";
    let mut file = compound_with_wrapped(name, b"<Keywords><Application/></Keywords>");
    let member = last_member(&file);
    file[member + 2..member + 20].fill(0xff);
    let decoded = decode(file);
    let [loss] = unreadable(&decoded)[..] else {
        panic!(
            "one loss names the wrapped member: {:#?}",
            decoded.report().losses
        );
    };
    assert!(
        loss.message
            .contains(&format!("part wrapped-member \"{name}\"")),
        "{}",
        loss.message
    );
}

#[test]
fn a_wrapped_member_that_does_not_inflate_is_given_up_as_a_part() {
    let mut file = compound_with_partition();
    let magic = crate::layout::zlb_wrapper_header::MAGIC_VALUE;
    let member = file
        .windows(magic.len())
        .rposition(|window| window == magic)
        .expect("the partition wrapper")
        + crate::layout::zlb_wrapper_header::LEN;
    file[member + 2..member + 34].fill(0xff);
    let decoded = decode(file);
    assert!(decoded.ir().geometry.faces.is_empty());
    let [loss] = unreadable(&decoded)[..] else {
        panic!("one loss names the wrapped member");
    };
    assert!(loss
        .message
        .contains(&format!("part wrapped-member \"{PARTITION}\"")));
    assert!(names_a_stub(&decoded, loss));
    let absent = crate::loss::SldprtLossCode::ContainerNoParasolidStream.kind();
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == absent));
}
