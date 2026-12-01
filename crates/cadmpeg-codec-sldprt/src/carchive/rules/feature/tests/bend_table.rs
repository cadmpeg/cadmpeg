use super::{bend_block_and_flange_block, bend_trailer, declaration, flange_display, name_and_id};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::{
    bend_later_tail, bend_table_axes, bend_table_values, bend_trailer_end, flange_edge_data,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The tag of `moCompFeature_c` in the reader's class map.
const COMPONENT_TAG: u16 = 0x8021;

/// The tag of `moUnitComponent_c` in the reader's class map.
const UNIT_TAG: u16 = 0x8022;

/// The tag of `moCompEdge_c` in the reader's class map.
const EDGE_TAG: u16 = 0x8024;

/// The map index that the first declared class takes.
const FIRST_DECLARED: u32 = 0x30;

/// The map index of `moLinearEdgeGeom_c`, which the first edge object declares: its edge object takes the index after
/// its class, then its `moCompEdge_c` object and that object's unit component take two more.
const GEOMETRY_INDEX: u16 = 0x34;

/// The class map: a node name, a display class and the classes that the bend table and the edge data hold.
fn known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (4, Arc::from("moNodeName_c")),
        (6, Arc::from("moDisplayRadialDim_c")),
        (0x21, Arc::from("moCompFeature_c")),
        (0x22, Arc::from("moUnitComponent_c")),
        (0x24, Arc::from("moCompEdge_c")),
    ])
}

/// Runs `read` on a reader over `bytes` of a file of `version` at the depth of a display object inside a bend.
fn with_version<T>(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_DECLARED, version);
    reader.depth = 2;
    read(&mut reader)
}

/// Runs `read` on a reader over `bytes` of a file whose version is not stated.
fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    with_version(bytes, None, read)
}

/// The versions of the files whose edge objects end without and with a u32 `0`.
const WORDLESS_VERSION: u32 = 17000;
const WORD_VERSION: u32 = 19000;

/// An axis: the 16-byte head and `count` f64 values.
fn axis(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [8_u32, 16, 1, count] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(vec![0x3f; 8 * usize::try_from(count).expect("count")]);
    bytes
}

/// The first part of a bend table: u16 `0`, u8 `1`, three axes with the counts `counts`, a path of `path` units, u32
/// `3` and u8 `1`.
fn axes_part(counts: [u32; 3], path: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1];
    for count in counts {
        bytes.extend(axis(count));
    }
    bytes.extend([0xff, 0xfe, 0xff, u8::try_from(path).expect("path")]);
    bytes.extend(vec![0x41; 2 * path]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.push(1);
    bytes
}

/// The body of a unit component: u16 `2`, u16 flags, 39 bytes, sixteen `ff` bytes and 20 bytes.
fn unit_body() -> Vec<u8> {
    let mut bytes = vec![2, 0, 0, 0];
    bytes.extend([0; 39]);
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    bytes
}

/// A `moCompFeature_c` object with a unit component.
fn component_object() -> Vec<u8> {
    let mut bytes = COMPONENT_TAG.to_le_bytes().to_vec();
    bytes.extend(UNIT_TAG.to_le_bytes());
    bytes.extend(unit_body());
    bytes.extend([0; 8]);
    bytes
}

/// The second part of a bend table with `cells` values and a tail of the 18 bytes `tail`.
fn values_part(cells: usize, tail: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(vec![0x3f; 8 * cells]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 24]);
    bytes.extend(component_object());
    bytes.extend(tail);
    bytes
}

/// The 18-byte tail of the second part: eight zero bytes, u16 `1`, a back-reference, u32 `1` and a back-reference.
fn values_tail() -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(5_u16.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(6_u16.to_le_bytes());
    bytes
}

#[test]
fn the_first_part_of_a_bend_table_states_the_number_of_the_values() {
    for counts in [[2, 3, 5], [1, 1, 1], [4, 2, 7]] {
        for path in [0, 1, 40] {
            let mut bytes = vec![0x11; 6];
            let part = axes_part(counts, path);
            bytes.extend(&part);
            bytes.extend([0x11; 20]);
            let cells = usize::try_from(counts[0] * counts[1] * counts[2]).expect("cells");
            assert_eq!(
                with_reader(&bytes, |r| bend_table_axes(r, 6)),
                Some((6 + part.len(), cells)),
                "{counts:?} {path}"
            );
        }
    }
}

#[test]
fn the_first_part_of_a_bend_table_is_refused_where_a_fixed_field_differs() {
    let part = axes_part([2, 3, 4], 5);
    let marks = [
        0,
        2,
        3,
        7,
        11,
        3 + 16 + 16,
        3 + 16 + 20,
        part.len() - 5,
        part.len() - 1,
    ];
    for byte in marks {
        let mut changed = part.clone();
        changed[byte] ^= 0x01;
        assert_eq!(
            with_reader(&changed, |r| bend_table_axes(r, 0)),
            None,
            "{byte}"
        );
    }
    let mut short = part.clone();
    short.truncate(part.len() - 8);
    assert_eq!(with_reader(&short, |r| bend_table_axes(r, 0)), None);
}

#[test]
fn an_axis_count_that_runs_past_the_stream_is_refused() {
    let mut part = axes_part([2, 3, 4], 0);
    part[3 + 12..3 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(with_reader(&part, |r| bend_table_axes(r, 0)), None);
    let mut second = axes_part([2, 3, 4], 0);
    second[35 + 12..35 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(with_reader(&second, |r| bend_table_axes(r, 0)), None);
}

#[test]
fn the_second_part_of_a_bend_table_ends_after_its_tail() {
    for cells in [1, 6, 24] {
        let mut bytes = values_part(cells, &values_tail());
        let end = bytes.len();
        bytes.extend(flange_display());
        let at = with_reader(&bytes, |r| (bend_table_values(r, cells), r.p));
        assert_eq!(at, (Ok(true), end), "{cells}");
    }
}

#[test]
fn the_second_part_of_a_bend_table_is_not_read_where_its_shape_differs() {
    let cells = 6;
    let part = values_part(cells, &values_tail());
    let strings_at = 8 + 8 * cells;
    for byte in [
        0,
        4,
        strings_at,
        strings_at + 15,
        strings_at + 16,
        strings_at + 39,
    ] {
        let mut changed = part.clone();
        changed.extend(flange_display());
        changed[byte] ^= 0x01;
        let at = with_reader(&changed, |r| (bend_table_values(r, cells), r.p));
        assert_eq!(at, (Ok(false), 0), "{byte}");
    }
    let mut other = part.clone();
    other.extend(flange_display());
    assert_eq!(
        with_reader(&other, |r| bend_table_values(r, cells + 1)),
        Ok(false)
    );
    let mut component = part;
    component.extend(flange_display());
    component[strings_at + 40] = 0x23;
    assert_eq!(
        with_reader(&component, |r| bend_table_values(r, cells)),
        Ok(false)
    );
}

#[test]
fn the_second_part_of_a_bend_table_refuses_a_broken_tail() {
    let mut tail = values_tail();
    tail[8] = 0;
    let mut bytes = values_part(6, &tail);
    bytes.extend(flange_display());
    assert!(matches!(
        with_reader(&bytes, |r| bend_table_values(r, 6)),
        Err(Stop::Bad(_))
    ));
}

/// A `moCompEdge_c` object: its unit component, a zero byte and a back-reference.
fn edge_component() -> Vec<u8> {
    let mut bytes = EDGE_TAG.to_le_bytes().to_vec();
    bytes.extend(UNIT_TAG.to_le_bytes());
    bytes.extend(unit_body());
    bytes.push(0);
    bytes.extend(3_u16.to_le_bytes());
    bytes
}

/// The body of an edge object: a back-reference, a `moCompEdge_c` object, 66 zero bytes, the geometry `geometry` and,
/// with `word`, u32 `0`.
fn edge_body(geometry: &[u8], word: bool) -> Vec<u8> {
    let mut bytes = 7_u16.to_le_bytes().to_vec();
    bytes.extend(edge_component());
    bytes.extend([0; 66]);
    bytes.extend(geometry);
    if word {
        bytes.extend([0; 4]);
    }
    bytes
}

/// A `moLinearEdgeGeom_c` object that opens with a declaration (`declared`) or the tag `tag`: u32 `0` and fifteen
/// f64 values.
fn geometry(declared: bool, tag: u16) -> Vec<u8> {
    let mut bytes = if declared {
        declaration("moLinearEdgeGeom_c")
    } else {
        tag.to_le_bytes().to_vec()
    };
    bytes.extend([0; 4]);
    bytes.extend([0x3f; 120]);
    bytes
}

/// The edge data of `count` edges: 18 zero bytes, the count and the edge objects, each with the end word where `word`.
fn edge_data(count: u16, word: bool) -> Vec<u8> {
    edge_data_after(count, word, 0)
}

/// The edge data of `count` edges that the reader reaches after it has given `objects` map indices to objects: the
/// later edge objects name the class of the first with its index.
fn edge_data_after(count: u16, word: bool, objects: u16) -> Vec<u8> {
    let mut bytes = vec![0; 18];
    bytes.extend(count.to_le_bytes());
    // The first edge declares its class and its geometry's class, which take the next map indices.
    bytes.extend(declaration("moMultiEdgeFlangeDataPerEdge_c"));
    bytes.extend(edge_body(&geometry(true, 0), word));
    for _ in 1..count {
        let class = u16::try_from(FIRST_DECLARED).expect("index") + objects;
        bytes.extend((0x8000 | class).to_le_bytes());
        bytes.extend(edge_body(
            &geometry(false, 0x8000 | (GEOMETRY_INDEX + objects)),
            word,
        ));
    }
    bytes
}

#[test]
fn edge_data_is_read_where_a_display_object_follows_the_last_edge() {
    for count in [1, 2] {
        let mut bytes = edge_data(count, false);
        let end = bytes.len();
        bytes.extend(flange_display());
        let at = with_reader(&bytes, |r| (flange_edge_data(r), r.p));
        assert_eq!(at, (Ok(true), end), "{count}");
    }
}

#[test]
fn an_edge_object_ends_in_a_zero_word_from_version_18000() {
    for count in [1, 2] {
        let mut with_word = edge_data(count, true);
        let end = with_word.len();
        with_word.extend(flange_display());
        let mut without = edge_data(count, false);
        let short_end = without.len();
        without.extend(flange_display());
        for (bytes, version, expected) in [
            (&with_word, WORD_VERSION, true),
            (&without, WORDLESS_VERSION, true),
            (&with_word, WORDLESS_VERSION, false),
            (&without, WORD_VERSION, false),
        ] {
            let at = with_version(bytes, Some(version), |r| (flange_edge_data(r), r.p));
            let wanted = if expected {
                if version == WORD_VERSION {
                    end
                } else {
                    short_end
                }
            } else {
                0
            };
            assert_eq!(at, (Ok(expected), wanted), "{count} {version}");
        }
    }
}

#[test]
fn edge_data_is_left_unread_where_no_display_object_follows() {
    let mut bytes = edge_data(1, false);
    bytes.extend([0x11; 200]);
    assert_eq!(
        with_reader(&bytes, |r| (flange_edge_data(r), r.p)),
        (Ok(false), 0)
    );
    // A null pointer where the geometry stands leaves the bytes after the edge object open.
    let mut null_geometry = edge_data(1, false);
    let end = null_geometry.len() - geometry(true, 0).len();
    null_geometry.truncate(end);
    null_geometry.extend([0; 2]);
    null_geometry.extend([0x11; 200]);
    assert_eq!(
        with_reader(&null_geometry, |r| (flange_edge_data(r), r.p)),
        (Ok(false), 0)
    );
}

/// A named object that opens with a class declaration and has the identifier 93.
fn named_object() -> Vec<u8> {
    let mut bytes = declaration("moTemplateFlatPattern_c");
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", 93));
    bytes.extend([0x11; 20]);
    bytes
}

#[test]
fn the_flange_displays_end_at_the_named_object_after_edge_data_without_display_objects() {
    let (mut bytes, _) = bend_block_and_flange_block(215, 0);
    bytes.extend(flange_display());
    bytes.extend(edge_data(1, false));
    bytes.extend([0x11; 194]);
    let named = bytes.len();
    bytes.extend(named_object());
    let end = with_reader(&bytes, |r| {
        let mut dims = Vec::new();
        bend_later_tail(r, &mut dims)
    });
    assert_eq!(end, Ok(named));
}

#[test]
fn edge_data_is_not_read_where_its_lead_or_class_differs() {
    let mut display = edge_data(1, false);
    display.extend(flange_display());
    for byte in [0, 17] {
        let mut changed = display.clone();
        changed[byte] = 1;
        assert_eq!(with_reader(&changed, flange_edge_data), Ok(false), "{byte}");
    }
    let mut empty = display.clone();
    empty[18] = 0;
    assert_eq!(with_reader(&empty, flange_edge_data), Ok(false));
    let mut renamed = display;
    renamed[30] ^= 0x01;
    assert_eq!(with_reader(&renamed, flange_edge_data), Ok(false));
}

/// The bend's block and flange block, then the flange display objects with a bend table and edge data among them: a
/// display object, the first part of the table, two display objects, the second part, a display object, the edge
/// data, a display object, 90 bytes and a named object. Returns the bytes and the start of the named object.
fn flange_with_table() -> (Vec<u8>, usize) {
    let (mut bytes, _) = bend_block_and_flange_block(215, 0);
    bytes.extend(flange_display());
    bytes.extend(axes_part([2, 3, 4], 9));
    bytes.extend(flange_display());
    bytes.extend(flange_display());
    bytes.extend(values_part(24, &values_tail()));
    bytes.extend(flange_display());
    // Before the edge data the reader has read four display objects and the component object with its unit component.
    bytes.extend(edge_data_after(2, false, 6));
    bytes.extend(flange_display());
    bytes.extend([0x22; 90]);
    let named = bytes.len();
    bytes.extend(declaration("moTemplateFlatPattern_c"));
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", 93));
    bytes.extend([0x11; 20]);
    (bytes, named)
}

#[test]
fn the_flange_displays_are_read_across_the_bend_table_and_the_edge_data() {
    let (bytes, named) = flange_with_table();
    let (end, dims) = with_reader(&bytes, |r| {
        let mut dims = Vec::new();
        (bend_later_tail(r, &mut dims), dims.len())
    });
    assert_eq!(end, Ok(named));
    assert_eq!(dims, 5);
}

#[test]
fn a_bend_block_trailer_has_a_word_of_zero_or_one() {
    for (word, found) in [(0_u32, true), (1, true), (2, false), (0x0100_0000, false)] {
        let mut trailer = bend_trailer();
        trailer[51..55].copy_from_slice(&word.to_le_bytes());
        let mut bytes = vec![0x11; 8];
        bytes.extend(&trailer);
        let end = with_reader(&bytes, |r| bend_trailer_end(r, 0));
        assert_eq!(end, found.then_some(8 + trailer.len()), "{word}");
    }
}

/// The map counter after `bend_later_tail` on a bend whose flange block holds `lookalike` at `string_end + at`, then a
/// display object and a named object.
fn counter_after_flange_block(lookalike: &[u8], at: usize) -> u32 {
    let (mut bytes, string_end) = bend_block_and_flange_block(215, 0);
    bytes[string_end + at..string_end + at + lookalike.len()].copy_from_slice(lookalike);
    bytes.extend(flange_display());
    bytes.extend([0x22; 90]);
    bytes.extend(named_object());
    with_reader(&bytes, |r| {
        let mut dims = Vec::new();
        assert!(bend_later_tail(r, &mut dims).is_ok());
        r.counter
    })
}

#[test]
fn a_class_tag_lookalike_in_the_identifiers_of_the_block_tail_takes_no_map_index() {
    // The display class tag and a small word, as the identifier bytes of the block's tail can read.
    let lookalike = [0x06, 0x80, 0x22, 0x00];
    for at in [46, 48, 50] {
        assert_eq!(
            counter_after_flange_block(&lookalike, at),
            counter_after_flange_block(&[0x33; 4], at),
            "{at}"
        );
    }
}

#[test]
fn an_object_elsewhere_in_the_flange_block_and_its_gap_takes_a_map_index() {
    let lookalike = [0x06, 0x80, 0x22, 0x00];
    for at in [20, 40, 100] {
        assert_eq!(
            counter_after_flange_block(&lookalike, at),
            counter_after_flange_block(&[0x33; 4], at) + 1,
            "{at}"
        );
    }
}

#[test]
fn the_component_after_a_bend_table_can_be_a_sheet_metal_component() {
    let mut bytes = values_part(6, &values_tail());
    bytes.extend(flange_display());
    let component_at = 8 + 8 * 6 + 16 + 24;
    bytes[component_at..component_at + 2].copy_from_slice(&0x8025_u16.to_le_bytes());
    let known_sheet = |r: &mut Reader<'_>| {
        r.known.insert(0x25, Arc::from("moCompSheetmetalFeat_c"));
        bend_table_values(r, 6)
    };
    assert_eq!(with_reader(&bytes, known_sheet), Ok(true));
    assert_eq!(with_reader(&bytes, |r| bend_table_values(r, 6)), Ok(false));
}
