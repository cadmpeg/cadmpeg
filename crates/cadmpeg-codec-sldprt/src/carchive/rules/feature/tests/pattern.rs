// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::carchive::reader::Trace;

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
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (2, Arc::<str>::from("suObList")),
    ]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 20, Some(9000));
    reader.trace.push(Trace {
        class: class.into(),
        body: 0,
        at: 100,
    });
    reader.open.push((class.into(), 100));
    read(&mut reader)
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
                    mirror_plane: None,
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
