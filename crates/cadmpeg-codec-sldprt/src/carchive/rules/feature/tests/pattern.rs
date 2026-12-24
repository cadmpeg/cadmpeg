// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::carchive::reader::Trace;
use crate::test_support::carchive::axis_tail;
use crate::test_support::carchive::{read_with, read_with_classes};

fn pattern_head(class: &str) -> Vec<u8> {
    let mut bytes = named_feature_object(false, false);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend([0; 12]);
    for word in [0_u32; 5] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0x8002_u16.to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(vec![0; if class == "moCirPattern_c" { 228 } else { 192 }]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(vec![0; if class == "moMirrorPattern_c" { 13 } else { 11 }]);
    bytes
}

fn read_pattern<T>(bytes: &[u8], class: &str, read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    read_pattern_of_version(bytes, class, Some(9000), read)
}

fn read_pattern_of_version<T>(
    bytes: &[u8],
    class: &str,
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (2, Arc::<str>::from("suObList")),
    ]);
    read_with_classes(bytes, known, 20, version, |reader| {
        reader.trace.push(Trace {
            class: class.into(),
            body: 0,
            at: 100,
        });
        reader.open.push((class.into(), 100));
        read(reader)
    })
}

/// The bytes behind a pattern's third `suObList` in a stream below
/// `swVersion` 10000: zero bytes, a u32, u16 `0` and the bytes `01 01`.
const BELOW_10000_INTERVAL: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 1];

/// The bytes of a pattern below `swVersion` 10000 up to its third `suObList`,
/// which `pattern_head` writes as a null pointer before the bytes this
/// function drops: the 192-byte fixed block, the fourth list and the zero run.
fn pattern_head_below_10000() -> Vec<u8> {
    let mut bytes = pattern_head("moLPattern_c");
    bytes.truncate(bytes.len() - (192 + 2 + 11));
    bytes
}

/// Where a pattern's own fields open in `bytes` from `at`, read at `version`.
fn field_start(bytes: &[u8], class: &str, version: Option<u32>, at: usize) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([(2, Arc::<str>::from("suObList"))]);
    let reader = Reader::new(&ctx, bytes, at, known, 20, version);
    super::super::pattern::pattern_field_start(&reader, class)
}

#[test]
fn a_pattern_below_10000_opens_its_fields_at_the_first_display_object() {
    let mut bytes = BELOW_10000_INTERVAL.to_vec();
    bytes.extend([0; 24]);
    let at = bytes.len();
    bytes.extend(declaration("moDisplayDim_c"));
    assert_eq!(field_start(&bytes, "moLPattern_c", Some(9000), 0), Some(at));
    assert_eq!(
        field_start(&bytes, "moLPattern_c", None, 0),
        None,
        "a stream of no declared version reads as the later layout"
    );
}

#[test]
fn a_pattern_of_10000_opens_its_fields_behind_no_third_list() {
    let mut bytes = BELOW_10000_INTERVAL.to_vec();
    bytes.extend(declaration("moDisplayDim_c"));
    assert_eq!(field_start(&bytes, "moLPattern_c", Some(10000), 0), None);
    assert_eq!(field_start(&bytes, "moLPattern_c", Some(11000), 0), None);
}

#[test]
fn a_pattern_below_10000_takes_no_field_start_behind_an_object() {
    // A list of the pattern's own bodies stands in the interval, and then a
    // display object.
    let mut bytes = BELOW_10000_INTERVAL.to_vec();
    bytes.extend(declaration("suObList"));
    bytes.extend([0; 4]);
    bytes.extend(declaration("moDisplayDim_c"));
    assert_eq!(field_start(&bytes, "moLPattern_c", Some(9000), 0), None);
}

#[test]
fn a_mirror_pattern_below_10000_opens_its_fields_at_its_plane() {
    let mut bytes = BELOW_10000_INTERVAL.to_vec();
    bytes.extend([0; 12]);
    let at = bytes.len();
    bytes.extend(declaration("moCompRefPlane_c"));
    assert_eq!(
        field_start(&bytes, "moMirrorPattern_c", Some(5000), 0),
        Some(at)
    );
    assert_eq!(field_start(&bytes, "moLPattern_c", Some(5000), 0), None);
}

#[test]
fn a_pattern_below_10000_reads_on_to_its_fields_behind_the_third_list() {
    let mut bytes = pattern_head_below_10000();
    let third_list_end = bytes.len();
    bytes.extend(BELOW_10000_INTERVAL);
    let fields = bytes.len();
    bytes.extend(declaration("moDisplayDim_c"));
    assert_eq!(
        field_start(&bytes, "moLPattern_c", Some(9000), third_list_end),
        Some(fields),
        "the fields open at the display object behind the interval"
    );
    read_pattern(&bytes, "moLPattern_c", |reader| {
        assert!(super::super::pattern::featpattern(reader).is_err());
        assert!(
            reader.p >= fields,
            "the walk stands in the object the interval ends at"
        );
        assert!(reader.p > third_list_end, "the walk read past the interval");
        assert!(reader
            .layout_assumptions
            .iter()
            .any(|assumption| assumption.starts_with("feature pattern: assume")));
    });
}

#[test]
fn a_pattern_of_10000_keeps_its_fourth_list_reading_behind_the_third() {
    let mut bytes = pattern_head_below_10000();
    bytes.extend(BELOW_10000_INTERVAL);
    bytes.extend(declaration("moDisplayDim_c"));
    for version in [Some(10000), None] {
        read_pattern_of_version(&bytes, "moLPattern_c", version, |reader| {
            assert!(
                super::super::pattern::featpattern(reader).is_err(),
                "{version:?}"
            );
            assert!(
                !reader
                    .layout_assumptions
                    .iter()
                    .any(|assumption| assumption.starts_with("feature pattern: assume")),
                "{version:?}"
            );
        });
    }
}

#[test]
fn mirror_patterns_read_the_seed_list() {
    let mut bytes = pattern_head("moMirrorPattern_c");
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0x55; 2]);
    read_pattern(&bytes, "moMirrorPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
        assert_eq!(reader.p, bytes.len() - 2);
    });
}

#[test]
fn stopped_circular_patterns_remove_only_their_seed_list() {
    for class in ["moLPattern_c", "moCirPattern_c", "moMirrorPattern_c"] {
        let bytes = pattern_head(class);
        read_pattern(&bytes, class, |reader| {
            reader
                .pattern_seeds
                .push(crate::carchive::reader::PatternSeedList {
                    at: 50,
                    seeds: vec![Some(3)],
                    parameters: Vec::new(),
                    axis: None,
                    body_sources: None,
                    axis_line: false,
                    axis_reference: None,
                    axis_entity: None,
                    body_carrier: None,
                    mirror_plane: None,
                    copies: Vec::new(),
                    reverse: None,
                    other_sources: false,
                });
            assert!(super::super::pattern::featpattern(reader).is_err());
            assert_eq!(reader.pattern_seeds[0].at, 50);
            assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(3)]);
            if class == "moCirPattern_c" {
                assert_eq!(reader.pattern_seeds.len(), 1);
            } else {
                assert_eq!(reader.pattern_seeds.len(), 2);
                assert_eq!(reader.pattern_seeds[1].seeds, vec![Some(7), None]);
            }
        });
    }
}

#[test]
fn a_stopped_linear_pattern_keeps_no_reverse_flags() {
    // A reverse-flag word that no u16 `0` follows, and one that u16 `0` and
    // no reference follow.
    let tails: [&[u8]; 2] = [&[1, 0, 0, 0, 7, 7], &[1, 0, 0, 0, 0, 0, 0x55, 0x55]];
    for tail in tails {
        let mut bytes = pattern_head("moLPattern_c");
        bytes.extend(tail);
        read_pattern(&bytes, "moLPattern_c", |reader| {
            assert!(super::super::pattern::featpattern(reader).is_err());
            assert_eq!(reader.pattern_seeds.len(), 1);
            assert_eq!(reader.pattern_seeds[0].reverse, None);
        });
    }
}

#[test]
fn circular_patterns_keep_the_axis_tail_and_flag() {
    let mut bytes = pattern_head("moCirPattern_c");
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(super::super::M12345);
    bytes.extend([0; 4]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 20]);
    let axis = [0.0_f64, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0];
    for value in axis {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1]);
    bytes.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    read_pattern(&bytes, "moCirPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
        assert_eq!(reader.pattern_seeds[0].axis, Some((axis, 1)));
    });
}

#[test]
fn a_linear_pattern_reads_reverse_flags_that_start_behind_the_read() {
    // The record's u32, its zero bytes and its separator stand before the read
    // position, and a declaration of the first direction's reference follows.
    let mut bytes = vec![0_u8, 1, 0, 0];
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0xff, 0xff, 1, 0]);
    bytes.extend(11_u16.to_le_bytes());
    bytes.extend(b"moLineRef_w");
    read_pattern(&bytes, "moLPattern_c", |reader| {
        reader.p = 4;
        let word = super::super::pattern::linear_pattern_reverse(reader).unwrap();
        assert_eq!(word, 0x100);
        assert_eq!(reader.p, 6);
        assert_eq!(reader.layout_assumptions.len(), 1);
        assert!(reader
            .layout_assumptions
            .remove(0)
            .starts_with("linear pattern: assume the reverse-flags record"));
    });
}

#[test]
fn a_linear_pattern_reads_reverse_flags_at_the_read_position() {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    bytes.extend(0_u16.to_le_bytes());
    read_pattern(&bytes, "moLPattern_c", |reader| {
        let word = super::super::pattern::linear_pattern_reverse(reader).unwrap();
        assert_eq!(word, 1);
        assert_eq!(reader.p, 6);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn a_linear_pattern_takes_no_word_behind_the_read_that_is_no_flags_word() {
    // A word behind the read position whose first two bytes are not flags, then
    // the reverse flags and the u16 `0` of the record at the read position.
    let mut bytes = vec![2_u8, 0, 0, 0];
    bytes.extend([0, 0, 0xff, 0xff, 1, 0]);
    read_pattern(&bytes, "moLPattern_c", |reader| {
        reader.p = 4;
        assert!(super::super::pattern::linear_pattern_reverse(reader).is_err());
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn a_linear_pattern_takes_no_word_behind_a_separator_that_no_declaration_follows() {
    let mut bytes = vec![0_u8, 1, 0, 0];
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0x55, 0x55]);
    read_pattern(&bytes, "moLPattern_c", |reader| {
        reader.p = 4;
        assert!(super::super::pattern::linear_pattern_reverse(reader).is_err());
        assert!(reader.layout_assumptions.is_empty());
    });
}

/// A circular pattern head, then a temporary axis that holds the axis values
/// `axis`, zero bytes and no name; the pattern's zero run stands where its
/// u16 `0` would. Also the offset of the axis.
fn temporary_axis_pattern(axis: [f64; 7]) -> (Vec<u8>, usize) {
    let mut bytes = pattern_head("moCirPattern_c");
    let axis_at = bytes.len();
    bytes.extend([0xff, 0xff, 1, 0, 15, 0]);
    bytes.extend(b"moTempAxisRef_w");
    bytes.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    bytes.extend([0; 4]);
    bytes.extend(0x2a_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(&super::super::M12345[..8]);
    bytes.extend([0; 4]);
    bytes.extend(0x1130_u32.to_le_bytes());
    bytes.extend([0; 16]);
    for value in axis {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 54]);
    (bytes, axis_at)
}

const TEMPORARY_AXIS: [f64; 7] = [0.009, 0.0, 0.0, 0.009, 0.0, 0.0, -1.0];

#[test]
fn a_circular_pattern_takes_its_axis_from_the_temporary_axis_it_holds() {
    let (mut bytes, axis_at) = temporary_axis_pattern(TEMPORARY_AXIS);
    let next = bytes.len();
    bytes.extend([0xff, 0xff, 1, 0, 7, 0]);
    bytes.extend(b"moICE_c");
    read_pattern(&bytes, "moCirPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, next);
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
        assert_eq!(reader.pattern_seeds[0].axis, Some((TEMPORARY_AXIS, 0)));
        assert_eq!(reader.pattern_seeds[0].axis_reference, Some(axis_at));
        assert!(!reader.pattern_seeds[0].other_sources);
    });
}

#[test]
fn display_dimensions_and_the_end_block_can_follow_a_temporary_axis() {
    let (mut bytes, axis_at) = temporary_axis_pattern(TEMPORARY_AXIS);
    // A display dimension of `swVersion` 9000: 151 bytes, one identifier, 105
    // bytes, an empty `CString`, 132 bytes and two null pointers.
    bytes.extend([0xff, 0xff, 1, 0, 14, 0]);
    bytes.extend(b"moDisplayDim_c");
    bytes.extend([0; 151]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend([0; 105]);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    bytes.extend([0; 132]);
    bytes.extend([0; 4]);
    // The end block: u32 `0`, a byte `0`, `01 00 00`, no instance triples and
    // no instances, then six f64.
    bytes.extend([0, 0, 0, 0, 0, 1, 0, 0]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    for value in [0.0_f64, 0.0, 0.006, 0.0, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    let next = bytes.len();
    bytes.extend([0xff, 0xff, 1, 0, 7, 0]);
    bytes.extend(b"moICE_c");
    read_pattern(&bytes, "moCirPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, next);
        assert_eq!(reader.pattern_seeds[0].axis, Some((TEMPORARY_AXIS, 0)));
        assert_eq!(reader.pattern_seeds[0].axis_reference, Some(axis_at));
    });
}

#[test]
fn linear_patterns_read_the_seed_list() {
    let mut bytes = pattern_head("moLPattern_c");
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(super::super::M12345);
    bytes.extend([0; 4]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 20]);
    for value in [0.0_f64, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0; 13]);
    bytes.extend([1, 0, 0, 0, 1, 0, 0, 0]);
    bytes.extend([0; 12]);
    bytes.extend([0; 9]);
    read_pattern(&bytes, "moLPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
        assert_eq!(reader.pattern_seeds[0].axis, None);
    });
}

/// The head of a pattern of the later form: a block five bytes longer (linear
/// and circular patterns: 233 bytes) that a `suObList` ends, and a flag byte
/// after the eleven zero bytes.
fn later_pattern_head(class: &str) -> Vec<u8> {
    let mut bytes = pattern_head(class);
    let tail = if class == "moMirrorPattern_c" { 13 } else { 11 };
    bytes.truncate(
        bytes.len()
            - tail
            - 2
            - if class == "moMirrorPattern_c" {
                192
            } else {
                228
            },
    );
    let length = if class == "moMirrorPattern_c" {
        197
    } else {
        233
    };
    bytes.extend(vec![0; length]);
    bytes.extend(0x8002_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0; 11]);
    bytes.push(1);
    if class == "moMirrorPattern_c" {
        bytes.extend([0; 2]);
    }
    bytes
}

#[test]
fn the_block_of_a_pattern_is_the_length_that_a_suoblist_ends() {
    for (class, earlier, later) in [
        ("moMirrorPattern_c", 192, 197),
        ("moLPattern_c", 192, 233),
        ("moCirPattern_c", 228, 233),
    ] {
        let mut bytes = vec![0; earlier];
        bytes.extend(0x8002_u16.to_le_bytes());
        bytes.extend([0; 40]);
        read_pattern(&bytes, class, |reader| {
            let block = super::super::pattern::pattern_block(reader, class);
            assert_eq!((block.length, block.flagged), (earlier, false));
        });
        let mut bytes = vec![0; later];
        bytes.extend(0x8002_u16.to_le_bytes());
        bytes.extend([0; 40]);
        read_pattern(&bytes, class, |reader| {
            let block = super::super::pattern::pattern_block(reader, class);
            assert_eq!((block.length, block.flagged), (later, true));
        });
    }
}

#[test]
fn mirror_patterns_of_the_later_form_end_their_zero_run_with_a_flag_byte() {
    let mut bytes = later_pattern_head("moMirrorPattern_c");
    bytes.extend(0_u16.to_le_bytes());
    read_pattern(&bytes, "moMirrorPattern_c", |reader| {
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
    });
}

#[test]
fn a_flag_byte_other_than_one_stops_a_mirror_pattern_of_the_later_form() {
    let mut bytes = later_pattern_head("moMirrorPattern_c");
    let flag = bytes.len() - 3;
    bytes[flag] = 2;
    bytes.extend(0_u16.to_le_bytes());
    read_pattern(&bytes, "moMirrorPattern_c", |reader| {
        assert!(super::super::pattern::featpattern(reader).is_err());
    });
}

fn body_pattern_block(flag: u8, footer: &str) -> Vec<u8> {
    body_pattern_block_with(&[flag], [u32::MAX, u32::MAX], footer)
}

/// A body pattern block whose rosters write `words` after their identifier and whose matrix
/// index helper follows `flags`.
fn body_pattern_block_with(flags: &[u8], words: [u32; 2], footer: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [1_u32, 7, words[0], 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(flags);
    bytes.extend(declaration("moMatrixIndexHelper_c"));
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(declaration("suUIntArray"));
    bytes.extend([0; 4 + 4 + 2]);
    for value in [1_u32, 7, words[1], 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(3);
    bytes.extend([0; 228]);
    bytes.extend(declaration(footer));
    bytes.extend([0; 2]);
    bytes
}

#[test]
fn a_body_pattern_reads_its_matrix_objects_before_the_fixed_block() {
    let bytes = body_pattern_block(1, "suObList");
    read_with(&bytes, None, |reader| {
        let block = super::super::pattern::pattern_body_block(reader, 1)
            .unwrap()
            .unwrap();
        assert_eq!(block.length, 228);
        assert!(!block.flagged);
        assert_eq!(block.helper_byte, Some(3));
        assert_eq!(reader.counter, 4);
        assert!(super::super::isclass(reader, reader.p + block.length, &["suObList"]).unwrap());
    });
}

#[test]
fn a_body_pattern_roster_word_can_be_any_u32_and_its_helper_can_follow_u16_0_and_u32_1() {
    let bytes = body_pattern_block_with(&[0, 0, 1, 0, 0, 0], [0, 0x000c_247c], "suObList");
    read_with(&bytes, None, |reader| {
        let block = super::super::pattern::pattern_body_block(reader, 1)
            .unwrap()
            .unwrap();
        assert_eq!(block.length, 228);
        assert_eq!(block.helper_byte, Some(3));
        assert_eq!(block.body_ids, Some(vec![V::from(7_u32)]));
    });
}

#[test]
fn a_circular_pattern_axis_reference_can_follow_without_its_u16_0() {
    let read = |bytes: &[u8]| {
        read_with(bytes, None, |reader| {
            super::super::pattern::cirpattern_axis_lead(reader)
        })
    };
    assert_eq!(read(&declaration("moLineRef_w")), 0);
    assert_eq!(
        read(&[&[0, 0][..], &declaration("moLineRef_w")].concat()),
        2
    );
}

#[test]
fn a_body_pattern_trial_restores_state_without_its_full_frame() {
    for (flag, footer) in [(0, "suObList"), (1, "moNodeName_c")] {
        let bytes = body_pattern_block(flag, footer);
        read_with(&bytes, None, |reader| {
            assert!(super::super::pattern::pattern_body_block(reader, 1)
                .unwrap()
                .is_none());
            assert_eq!(reader.p, 0);
            assert_eq!(reader.counter, 0);
            assert!(reader.known.is_empty());
        });
    }
}

#[test]
fn body_seed_lists_require_whole_body_reference_classes() {
    use crate::carchive::reader::Ptr;
    for (class, expected) in [
        ("moCompSolidBody_c", Some(1)),
        ("moCompSurfaceBody_c", Some(1)),
        ("moCompFace_c", None),
    ] {
        let list = Ptr::Obj {
            class: "suObList".into(),
            value: V::List(vec![V::from(Ptr::Ref {
                index: 7,
                class: Some(class.into()),
            })]),
        };
        assert_eq!(super::super::pattern::pattern_body_count(&list), expected);
    }
    let list = Ptr::Obj {
        class: "suObList".into(),
        value: V::List(vec![V::from(Ptr::Null)]),
    };
    assert_eq!(super::super::pattern::pattern_body_count(&list), None);
}

fn circular_axis_frame(flag: u8, following: &str) -> (Vec<u8>, usize) {
    let (mut bytes, start) = axis_tail(16000);
    bytes.truncate(start + crate::layout::revolution_line_reference_record_tail::LEN);
    bytes.push(flag);
    bytes.extend(declaration(following));
    (bytes, start)
}

#[test]
fn a_circular_axis_tail_keeps_its_separate_pattern_flag_before_the_display() {
    for flag in [0, 1] {
        let (bytes, start) = circular_axis_frame(flag, "moDisplayDim_c");
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
        reader.open.push(("moCirPattern_c".into(), 0));
        let value = axistail(&mut reader).unwrap();
        assert!(matches!(value, V::List(values) if values.len() == 7));
        assert_eq!(reader.u8().unwrap(), flag);
        assert!(super::super::isclass(&reader, reader.p, &["moDisplayDim_c"]).unwrap());
    }
}

#[test]
fn a_circular_axis_frame_requires_its_flag_owner_and_following_display() {
    for (flag, owner, following) in [
        (2, "moCirPattern_c", "moDisplayDim_c"),
        (0, "moLPattern_c", "moDisplayDim_c"),
        (0, "moCirPattern_c", "moNodeName_c"),
    ] {
        let (bytes, start) = circular_axis_frame(flag, following);
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
        reader.open.push((owner.into(), 0));
        assert!(!super::super::axis::framed_axis_tail(&reader));
        assert_eq!(reader.p, start);
    }
}

fn body_end_frame(width: u32, body_id: u32, named: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![1, 0, 0, 0, 0, 1, 0, 0];
    bytes.extend(2_u32.to_le_bytes());
    for key in [2_u32, 1] {
        bytes.extend(key.to_le_bytes());
        bytes.extend(width.to_le_bytes());
        for _ in 0..width {
            bytes.extend(0x800c_u32.to_le_bytes());
        }
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(body_id.to_le_bytes());
    let end = bytes.len();
    bytes.extend(0x800c_u16.to_le_bytes());
    if named {
        bytes.extend(named_feature_object(false, false));
    } else {
        bytes.extend([0; 24]);
    }
    (bytes, end)
}

#[test]
fn a_body_pattern_end_reads_counted_native_rows_without_opening_numeric_tags() {
    let (bytes, end) = body_end_frame(1, 17, true);
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (12, Arc::<str>::from("moProfileFeature_c")),
    ]);
    read_with_classes(&bytes, known, 20, Some(15000), |reader| {
        let native = super::super::pattern::pattern_body_end(reader, &[V::from(17_u32)])
            .unwrap()
            .unwrap();
        assert_eq!(native.rows, [(2, vec![0x800c]), (1, vec![0x800c])]);
        assert_eq!(native.body_ids, [17]);
        assert_eq!(reader.p, end);
        assert_eq!(reader.counter, 20);
        assert!(reader.trace.is_empty());
        assert_eq!(reader.layout_assumptions.len(), 1);
    });
}

#[test]
fn a_body_pattern_end_restores_state_without_matching_identifiers_rows_and_boundary() {
    for (width, body_id, named) in [(2, 17, true), (1, 18, true), (1, 17, false)] {
        let (bytes, _) = body_end_frame(width, body_id, named);
        let known = HashMap::from([
            (1, Arc::<str>::from("moNodeName_c")),
            (12, Arc::<str>::from("moProfileFeature_c")),
        ]);
        read_with_classes(&bytes, known.clone(), 20, Some(15000), |reader| {
            assert!(
                super::super::pattern::pattern_body_end(reader, &[V::from(17_u32)])
                    .unwrap()
                    .is_none()
            );
            assert_eq!(reader.p, 0);
            assert_eq!(reader.counter, 20);
            assert_eq!(*reader.known, known);
            assert!(reader.layout_assumptions.is_empty());
        });
    }
}

#[test]
fn a_body_block_keeps_its_reading_when_its_identifiers_do_not_settle_an_end_roster() {
    let bytes = body_pattern_block(1, "suObList");
    read_with(&bytes, None, |reader| {
        let block = super::super::pattern::pattern_body_block(reader, 2)
            .unwrap()
            .unwrap();
        assert_eq!(block.length, 228);
        assert!(block.body_ids.is_none());
    });
}

#[test]
fn an_empty_ordinary_pattern_end_does_not_become_a_body_identifier_end() {
    let bytes = [vec![1, 0, 0, 0, 0, 1, 0, 0], vec![0; 8]].concat();
    read_with_classes(&bytes, HashMap::new(), 20, Some(15000), |reader| {
        assert!(
            super::super::pattern::pattern_body_end(reader, &[V::from(17_u32)])
                .unwrap()
                .is_none()
        );
        assert_eq!(reader.p, 0);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn a_body_pattern_notes_its_helper_byte_and_counted_end_with_its_seed_list() {
    let mut bytes = pattern_head("moCirPattern_c");
    bytes.truncate(bytes.len() - (8 + 2 + 11 + 2 + 228 + 2 + 11));
    for word in [0x8002_u16, 0, 0] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    for word in [0x8002_u16, 1, 7] {
        bytes.extend(word.to_le_bytes());
    }
    for value in [1_u32, 7, u32::MAX, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(body_pattern_block(1, "suObList"));
    bytes.extend([0; 11]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(super::super::M12345);
    bytes.extend([0; 4]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 20]);
    for value in [0.0_f64, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1]);
    let (end_bytes, end) = body_end_frame(1, 7, true);
    let end = bytes.len() + end;
    bytes.extend(end_bytes);
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (2, Arc::<str>::from("suObList")),
        (12, Arc::<str>::from("moProfileFeature_c")),
    ]);
    read_with_classes(&bytes, known, 20, Some(9000), |reader| {
        reader.trace.push(Trace {
            class: "moCirPattern_c".into(),
            body: 0,
            at: 100,
        });
        reader.open.push(("moCirPattern_c".into(), 100));
        reader.objs.insert(7, "moCompSolidBody_c".into());
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, end);
        let carrier = reader.pattern_seeds[0].body_carrier.as_ref().unwrap();
        assert_eq!(carrier.helper_byte, 3);
        let counted = carrier.end.as_ref().unwrap();
        assert_eq!(counted.rows, [(2, vec![0x800c]), (1, vec![0x800c])]);
        assert_eq!(counted.body_ids, [7]);
    });
}

#[test]
fn mirror_patterns_record_a_referenced_mirror_plane() {
    let mut bytes = pattern_head("moMirrorPattern_c");
    bytes.extend(5_u16.to_le_bytes());
    let plane = crate::carchive::reader::PlaneObject {
        start: 20,
        end: 180,
        feature: Some(4),
    };
    read_pattern(&bytes, "moMirrorPattern_c", |reader| {
        reader.objs.insert(5, "moCompRefPlane_c".into());
        reader.positions.insert(5, 20);
        reader.plane_objects.insert(20, plane);
        super::super::pattern::featpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].mirror_plane, Some(plane));
    });
}

/// A copy of a fill pattern: its place and its displacement in metres.
type FillCopy = (u32, [f64; 3]);

/// The bytes of a fill pattern whose ring block holds `rows`: each a row number
/// and its copies, each a place and a displacement in metres. A null pointer
/// stands for its mark record and `seeds` for its seed list.
fn fill_pattern(seeds: &[u16], rows: &[(u32, &[FillCopy])]) -> Vec<u8> {
    let mut bytes = named_feature_object(false, false);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend([0; 12]);
    for word in [0_u32; 5] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0x8002_u16.to_le_bytes());
    bytes.extend(u16::try_from(seeds.len()).unwrap().to_le_bytes());
    for seed in seeds {
        bytes.extend(seed.to_le_bytes());
    }
    bytes.extend([0; 24]);
    bytes.extend(u32::try_from(rows.len()).unwrap().to_le_bytes());
    for (row, copies) in rows {
        bytes.extend(row.to_le_bytes());
        bytes.extend(u32::try_from(copies.len()).unwrap().to_le_bytes());
        for (place, offset) in *copies {
            bytes.extend(place.to_le_bytes());
            bytes.push(0);
            for value in offset {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend(1.0_f64.to_le_bytes());
            bytes.push(0);
        }
    }
    bytes.extend([1, 0, 0, 0, 0]);
    bytes
}

#[test]
fn a_fill_pattern_notes_its_seeds_and_its_copies() {
    let first = [(2, [0.0, 0.004, 0.0]), (1, [0.0, 0.008, 0.0])];
    let second = [(3, [0.0, -0.002, 0.0035])];
    let bytes = fill_pattern(&[7, 9], &[(5, &first), (4, &second)]);
    read_pattern(&bytes, "moAPattern_c", |reader| {
        super::super::fillpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        let [list] = &reader.pattern_seeds[..] else {
            panic!("one pattern");
        };
        assert_eq!(list.seeds, vec![Some(7), Some(9)]);
        let copies = list
            .copies
            .iter()
            .map(|copy| (copy.row, copy.place, copy.offset))
            .collect::<Vec<_>>();
        assert_eq!(
            copies,
            [(5, 2, first[0].1), (5, 1, first[1].1), (4, 3, second[0].1)]
        );
    });
}

#[test]
fn a_stopped_fill_pattern_keeps_no_seed_list() {
    let copies = [(1, [0.0, 0.004, 0.0])];
    let mut bytes = fill_pattern(&[7], &[(1, &copies)]);
    bytes.truncate(bytes.len() - 5);
    bytes.extend([9; 5]);
    read_pattern(&bytes, "moAPattern_c", |reader| {
        assert!(super::super::fillpattern(reader).is_err());
        assert!(reader.pattern_seeds.is_empty());
    });
}
