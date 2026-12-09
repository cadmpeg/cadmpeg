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
        super::super::featpattern(reader).unwrap();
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
                    other_sources: false,
                });
            assert!(super::super::featpattern(reader).is_err());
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
        super::super::featpattern(reader).unwrap();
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
        super::super::featpattern(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.pattern_seeds.len(), 1);
        assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(7), None]);
        assert_eq!(reader.pattern_seeds[0].axis, None);
    });
}
