use super::attribute_record;
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::sketch::{block_map_follows, sgblock};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn declaration(bytes: &mut Vec<u8>, class: &str) {
    bytes.extend([0xff, 0xff, 1, 0]);
    bytes.extend(
        u16::try_from(class.len())
            .expect("class length")
            .to_le_bytes(),
    );
    bytes.extend(class.as_bytes());
}

fn map(count: u32, identifier: u32, repeated: u32, class: &str) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend(identifier.to_le_bytes());
    declaration(&mut bytes, class);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(repeated.to_le_bytes());
    bytes
}

fn is_map(bytes: &[u8]) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(9000));
    block_map_follows(&reader).expect("map probe")
}

#[test]
fn a_direct_block_map_repeats_its_identifier_in_the_object() {
    assert!(is_map(&map(1, 39, 39, "sgBlock")));
}

#[test]
fn a_map_requires_one_entry_the_block_class_and_the_repeated_identifier() {
    for bytes in [
        map(0, 39, 39, "sgBlock"),
        map(2, 39, 39, "sgBlock"),
        map(1, 1, 1, "sgBlock"),
        map(1, 39, 40, "sgBlock"),
        map(1, 39, 39, "sgSketch"),
    ] {
        assert!(!is_map(&bytes));
    }
    let mut nonzero_head = map(1, 39, 39, "sgBlock");
    let body = nonzero_head.len() - 8;
    nonzero_head[body] = 1;
    assert!(!is_map(&nonzero_head));
    assert!(!is_map(&[0, 0]));
}

fn block_through_handle(class: &str) -> Vec<u8> {
    let mut bytes = 0_u32.to_le_bytes().to_vec();
    bytes.extend(39_u32.to_le_bytes());
    bytes.extend(attribute_record());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 10]);
    bytes.extend((-1.0_f32).to_le_bytes());
    bytes.extend([0; 13]);
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0; 8]);
    for coordinate in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
        bytes.extend(coordinate.to_le_bytes());
    }
    bytes.extend([0; 8]);
    for coordinate in [0.013_f64, 0.021, 0.034, 1.0] {
        bytes.extend(coordinate.to_le_bytes());
    }
    bytes.extend([0; 8]);
    for coordinate in [0.0_f64; 9] {
        bytes.extend(coordinate.to_le_bytes());
    }
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend(1_u32.to_le_bytes());
    declaration(&mut bytes, class);
    bytes.extend(3_u16.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes
}

#[test]
fn a_block_reads_a_point_or_line_handle_before_its_entity_handle_table() {
    for class in ["sgPointHandle", "sgLineHandle"] {
        let mut bytes = block_through_handle(class);
        let table_start = bytes.len();
        bytes.extend([0, 0]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1, Some(11000));
        assert_eq!(
            sgblock(&mut reader),
            Err(Stop::Bad("sgBlock handle data declaration".to_owned()))
        );
        assert_eq!(reader.p, table_start, "{class}");
    }
}
