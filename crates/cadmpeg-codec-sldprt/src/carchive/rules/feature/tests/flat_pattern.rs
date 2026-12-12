use super::with_reader;
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::feature::{flat_tail_block, flat_tail_id, template_flat_block_end};
use crate::carchive::rules::sheetmetal::perbodysm;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The 269 bytes of a `moTemplateFlatPattern_c` block: 237 filler bytes, u32 `4` four times, i32 `-1`, u32 `0`, `count`
/// and an identifier.
fn template_flat_block(count: u32) -> Vec<u8> {
    let mut bytes = vec![0x13; 237];
    for word in [4_u32, 4, 4, 4] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0xff; 4]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    bytes.extend(77_u32.to_le_bytes());
    bytes
}

#[test]
fn a_template_flat_pattern_block_holds_a_count_of_one_or_more() {
    for count in [1, 2, 3, 4, 90] {
        let bytes = template_flat_block(count);
        assert_eq!(bytes.len(), 269);
        assert_eq!(
            with_reader(&bytes, template_flat_block_end),
            Ok(269),
            "{count}"
        );
    }
}

#[test]
fn a_template_flat_pattern_block_refuses_a_zero_count_and_a_changed_run() {
    let zero = template_flat_block(0);
    assert!(matches!(
        with_reader(&zero, template_flat_block_end),
        Err(Stop::Bad(_))
    ));
    for at in [237, 252, 256] {
        let mut bytes = template_flat_block(2);
        bytes[at] ^= 0x01;
        assert!(
            matches!(
                with_reader(&bytes, template_flat_block_end),
                Err(Stop::Bad(_))
            ),
            "{at}"
        );
    }
    assert!(matches!(
        with_reader(&template_flat_block(2)[..250], template_flat_block_end),
        Err(Stop::Bad(_))
    ));
}

/// The class tag of `moPerBodySheetMetalDataNew_c` in the reader's class map.
const PER_BODY_TAG: u16 = 0x8010;

/// The class tag of a class that is not `moPerBodySheetMetalDataNew_c`.
const OTHER_TAG: u16 = 0x8011;

/// Runs `read` on a reader over `bytes` whose class map names the two test classes.
fn read_with<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let known = HashMap::from([
        (0x10, Arc::<str>::from("moPerBodySheetMetalDataNew_c")),
        (0x11, Arc::<str>::from("moThing")),
    ]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known, 0, None);
    read(&mut reader)
}

/// The 168 bytes that end a `moFlatPattern_c`: 128 filler bytes, u32 `4` four times, `id`, u32 `0`, `flag`, `previous`,
/// i32 `-1` and u32 `0`.
fn flat_tail(id: u32, flag: u32, previous: u32) -> Vec<u8> {
    let mut bytes = vec![0x21; 128];
    for word in [4_u32, 4, 4, 4, id, 0, flag, previous] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend((-1_i32).to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes
}

#[test]
fn a_flat_pattern_block_holds_the_identifier_of_its_body() {
    for (id, flag, previous) in [(5, 0, u32::MAX), (200, 1, 199), (7, 1, 2), (7, 1, u32::MAX)] {
        let block = flat_tail(id, flag, previous);
        assert_eq!(block.len(), 168);
        assert_eq!(
            read_with(&block, |r| flat_tail_id(r, 0)),
            Ok(Some(id)),
            "{id} {flag} {previous}"
        );
        let mut led = vec![0x55; 12];
        led.extend(&block);
        assert_eq!(read_with(&led, |r| flat_tail_id(r, 12)), Ok(Some(id)));
        assert_eq!(read_with(&led, |r| flat_tail_id(r, 0)), Ok(None));
    }
}

#[test]
fn a_flat_pattern_block_refuses_a_changed_field() {
    let refused = [
        flat_tail(0, 0, u32::MAX),
        flat_tail(9, 2, u32::MAX),
        flat_tail(9, 0, 4),
    ];
    for bytes in &refused {
        assert_eq!(read_with(bytes, |r| flat_tail_id(r, 0)), Ok(None));
    }
    for at in [128, 143, 148, 152, 160, 164] {
        let mut bytes = flat_tail(9, 1, 8);
        bytes[at] ^= 0x01;
        assert_eq!(read_with(&bytes, |r| flat_tail_id(r, 0)), Ok(None), "{at}");
    }
    let bytes = flat_tail(9, 1, 8);
    assert_eq!(read_with(&bytes[..167], |r| flat_tail_id(r, 0)), Ok(None));
}

#[test]
fn a_flat_pattern_block_leaves_the_identifier_of_a_following_body() {
    let mut bytes = flat_tail(5, 0, u32::MAX);
    bytes.extend(6_u32.to_le_bytes());
    bytes.extend(PER_BODY_TAG.to_le_bytes());
    bytes.extend([1, 0, 0, 0]);
    assert_eq!(
        read_with(&bytes, |r| flat_tail_block(r).map(|read| (read, r.p))),
        Ok((true, 172))
    );
    let mut other = flat_tail(5, 0, u32::MAX);
    other.extend(6_u32.to_le_bytes());
    other.extend(OTHER_TAG.to_le_bytes());
    other.extend([1, 0, 0, 0]);
    assert_eq!(
        read_with(&other, |r| flat_tail_block(r).map(|read| (read, r.p))),
        Ok((true, 168))
    );
}

#[test]
fn a_flat_pattern_block_at_the_end_of_the_stream_is_read() {
    let bytes = flat_tail(5, 0, u32::MAX);
    assert_eq!(
        read_with(&bytes, |r| flat_tail_block(r).map(|read| (read, r.p))),
        Ok((true, 168))
    );
    let mut short = flat_tail(5, 0, u32::MAX);
    short.extend([6, 0, 0]);
    assert_eq!(
        read_with(&short, |r| flat_tail_block(r).map(|read| (read, r.p))),
        Ok((true, 168))
    );
}

#[test]
fn bytes_that_are_no_flat_pattern_block_are_left_unread() {
    let bytes = flat_tail(0, 0, u32::MAX);
    assert_eq!(
        read_with(&bytes, |r| flat_tail_block(r).map(|read| (read, r.p))),
        Ok((false, 0))
    );
}

/// A `moPerBodySheetMetalDataNew_c` body: u16 `ids.len()`, `ids`, `own` and `last`.
fn per_body(ids: &[u32], own: u32, last: u32) -> Vec<u8> {
    let count = u16::try_from(ids.len()).expect("count");
    let mut bytes = count.to_le_bytes().to_vec();
    for id in ids {
        bytes.extend(id.to_le_bytes());
    }
    bytes.extend(own.to_le_bytes());
    bytes.extend(last.to_le_bytes());
    bytes
}

#[test]
fn a_per_body_object_holds_a_count_of_identifiers() {
    for ids in [vec![], vec![31], vec![31, 32, 40]] {
        let bytes = per_body(&ids, 41, 77);
        let expected = V::List(vec![V::from(ids.clone()), V::from(41_u32), V::from(77_u32)]);
        assert_eq!(
            read_with(&bytes, |r| perbodysm(r).map(|value| (value, r.p))),
            Ok((expected, bytes.len())),
            "{ids:?}"
        );
    }
}

#[test]
fn a_per_body_object_that_ends_early_stops_the_read() {
    let bytes = per_body(&[31, 32], 41, 77);
    for end in [1, 5, bytes.len() - 1] {
        assert!(
            matches!(read_with(&bytes[..end], perbodysm), Err(Stop::End(_))),
            "{end}"
        );
    }
}
