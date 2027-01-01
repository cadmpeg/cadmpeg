// SPDX-License-Identifier: Apache-2.0
//! Tests for the typed ISO 14739-1 section readers through the public
//! [`crate::PrcCodec`] entry point.

use crate::bits::schema::SchemaTable;
use crate::bits::BitReader;
use crate::read::common::ReadCtx;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::model::common::prc_type;
use crate::test_writer::{zlib_compress, BitWriter, PrcFixtureBuilder};
use crate::PrcCodec;

#[test]
fn decodes_minimal_prc_stream_with_all_sections_clean_eof() {
    let bytes = PrcFixtureBuilder::new(8137, 8137, "UnitPart").build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode succeeds");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.model_name").map(String::as_str),
        Some("UnitPart")
    );
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        attrs.get("prc.section_total_count").map(String::as_str),
        Some("5")
    );
    assert_eq!(
        attrs.get("prc.section_clean_eof_count").map(String::as_str),
        Some("5")
    );
}

#[test]
fn evaluates_unknown_schema_extensions_before_user_data() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    // Add one schema entry for FileStructureGlobals (303) with Block_Version 9500
    // containing a double and a string.
    let tokens = [20u32, 9500, 1, 5, 21];
    w.write_u32(1);
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GLOBALS);
    w.write_u32(u32::try_from(tokens.len()).unwrap());
    for t in tokens {
        w.write_u32(t);
    }
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GLOBALS);
    w.write_content_prc_base("SchemaGlobals", &mut cur);
    w.write_u32(0); // refs
    w.write_double(0.01);
    w.write_double(30.0);
    w.write_string("");
    // Nine empty tables, from the font keys to the reference coordinate systems.
    for _ in 0..9 {
        w.write_u32(0);
    }
    // Schema extension payload: double + string.
    w.write_double(42.5);
    w.write_string("extra");
    w.write_user_data(&[]);

    let mut fx = PrcFixtureBuilder::new(8137, 9500, "SchemaModel");
    fx.globals = w.finish_zlib();
    let bytes = fx.build();

    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode succeeds");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.globals_schema_entries").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("0")
    );
}

#[test]
fn reports_truncated_tree_and_false_count_without_panicking() {
    let mut fx = PrcFixtureBuilder::new(8137, 8137, "BadTree");
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TREE);
    w.write_content_prc_base("T", &mut cur);
    w.write_u32(u32::MAX); // absurd part count
    fx.tree = w.finish_zlib();
    let bytes = fx.build();

    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode degrades gracefully");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("1")
    );
}

fn write_empty_tree_header(w: &mut BitWriter, cur: &mut String, part_count: u32) {
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TREE);
    w.write_content_prc_base("Tree", cur);
    w.write_u32(part_count);
}

fn write_empty_tree_trailer(w: &mut BitWriter, cur: &mut String, prod_count: u32, root_occ: u32) {
    w.write_u32(prc_type::ASM_FILE_STRUCTURE);
    w.write_content_prc_base("FS", cur);
    w.write_u32(prod_count.saturating_add(1));
    w.write_u32(root_occ);
    w.write_user_data(&[]);
}

fn write_ri_set_open(w: &mut BitWriter, cur: &mut String, name: &str, child_count: u32) {
    w.write_u32(prc_type::RI_SET);
    w.write_base_with_graphics(name, 1, 0, 0, 1, cur);
    w.write_u32(0); // local CS
    w.write_u32(0); // tessellation
    w.write_u32(child_count);
}

#[test]
fn decodes_nested_ri_set_and_reports_corrupt_zlib_section() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    write_empty_tree_header(&mut w, &mut cur, 1);
    w.write_u32(prc_type::ASM_PART_DEFINITION);
    w.write_base_with_graphics("SetPart", 1, 0, 0, 1, &mut cur);
    w.write_vec3([0.0, 0.0, 0.0]);
    w.write_vec3([1.0, 1.0, 1.0]);
    w.write_u32(1); // 1 top-level RI
    write_ri_set_open(&mut w, &mut cur, "Outer", 1);
    write_ri_set_open(&mut w, &mut cur, "Inner", 1);
    w.write_u32(prc_type::RI_POINT_SET);
    w.write_base_with_graphics("Pts", 2, 0, 0, 1, &mut cur);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(1);
    w.write_vec3([1.0, 2.0, 3.0]);
    w.write_user_data(&[]);
    w.write_user_data(&[]); // Inner
    w.write_user_data(&[]); // Outer
    for _ in 0..5 {
        w.write_u32(0); // 4 markup counts + view count
    }
    w.write_user_data(&[]); // Part
    w.write_u32(0); // 0 product occurrences
    write_empty_tree_trailer(&mut w, &mut cur, 0, 0);

    let mut fx = PrcFixtureBuilder::new(8137, 8137, "NestedSet");
    fx.tree = w.finish_zlib();
    fx.extra_geometry = zlib_compress(b"\x01"); // truncated invalid stream
    let bytes = fx.build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode degrades gracefully");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        attrs.get("prc.section_clean_eof_count").map(String::as_str),
        Some("4")
    );
}

#[test]
fn rejects_excessive_ri_set_nesting_without_stack_overflow() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    write_empty_tree_header(&mut w, &mut cur, 1);
    w.write_u32(prc_type::ASM_PART_DEFINITION);
    w.write_base_with_graphics("DeepPart", 1, 0, 0, 1, &mut cur);
    w.write_vec3([0.0, 0.0, 0.0]);
    w.write_vec3([1.0, 1.0, 1.0]);
    w.write_u32(1);
    let depth = crate::model::common::MAX_ENTITY_DEPTH + 2;
    for _ in 0..depth {
        write_ri_set_open(&mut w, &mut cur, "S", 1);
    }
    w.write_u32(prc_type::RI_POINT_SET);
    w.write_base_with_graphics("Leaf", 2, 0, 0, 1, &mut cur);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(0);
    w.write_user_data(&[]);
    for _ in 0..depth {
        w.write_user_data(&[]);
    }
    for _ in 0..5 {
        w.write_u32(0);
    }
    w.write_user_data(&[]);
    w.write_u32(0);
    write_empty_tree_trailer(&mut w, &mut cur, 0, 0);

    let mut fx = PrcFixtureBuilder::new(8137, 8137, "TooDeep");
    fx.tree = w.finish_zlib();
    let bytes = fx.build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode degrades gracefully");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("1")
    );
}

#[test]
fn reads_self_referencing_product_occurrence_cycle_without_looping() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    write_empty_tree_header(&mut w, &mut cur, 0);
    w.write_u32(1); // 1 product occurrence referencing itself as prototype and child
    w.write_u32(prc_type::ASM_PRODUCT_OCCURRENCE);
    w.write_base_with_graphics("Cycle", 1, 0, 0, 1, &mut cur);
    w.write_u32(0); // part
    w.write_u32(1); // prototype -> self
    w.write_bool(true); // same file structure
    w.write_u32(0); // external data
    w.write_u32(1); // child count
    w.write_u32(1); // child -> self
    w.write_i8(0); // product_behavior
    w.write_bool(false); // unit_from_cad_file
    w.write_double(1.0); // unit
    w.write_i8(0); // flags
    w.write_i32(0); // load_status
    w.write_bool(false); // location
    for _ in 0..6 {
        w.write_u32(0); // entity refs + 4 markup counts + view count
    }
    w.write_bool(false); // entity filter
    w.write_u32(0); // display filter count
    w.write_u32(0); // scene display parameter count
    w.write_user_data(&[]);
    write_empty_tree_trailer(&mut w, &mut cur, 1, 1);

    let mut fx = PrcFixtureBuilder::new(8137, 8137, "CycleModel");
    fx.tree = w.finish_zlib();
    let bytes = fx.build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode succeeds");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        attrs.get("prc.section_clean_eof_count").map(String::as_str),
        Some("5")
    );
}

#[test]
fn decodes_view_version_gates_at_8016() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    write_empty_tree_header(&mut w, &mut cur, 1);
    w.write_u32(prc_type::ASM_PART_DEFINITION);
    w.write_base_with_graphics("ViewPart", 1, 0, 0, 1, &mut cur);
    w.write_vec3([0.0, 0.0, 0.0]);
    w.write_vec3([1.0, 1.0, 1.0]);
    for _ in 0..5 {
        w.write_u32(0); // RI + 4 markup counts
    }
    w.write_u32(1); // 1 view
    w.write_u32(prc_type::MKP_VIEW);
    w.write_base_with_graphics("Front", 2, 0, 0, 1, &mut cur);
    w.write_u32(0); // annotations
                    // SURF_Plane (86)
    w.write_u32(prc_type::SURF_PLANE);
    w.write_bool(false); // has_base
    w.write_u32(0); // extend_type
    w.write_i8(0); // identity Transform3d
    w.write_vec2([0.0, 0.0]);
    w.write_vec2([1.0, 1.0]);
    w.write_double(1.0);
    w.write_double(0.0);
    w.write_double(0.0);
    w.write_double(1.0);
    w.write_bool(false); // has_parameters (>= 7046)
    w.write_bool(true); // is_annotation_view (>= 7309)
    w.write_bool(true); // is_default_view (>= 8016)
    w.write_bool(false); // is_direction (>= 8016)
    w.write_u32(0); // linked_items (>= 8016)
    w.write_u32(0); // filters (>= 8016)
    w.write_user_data(&[]);
    w.write_user_data(&[]); // Part
    w.write_u32(0);
    write_empty_tree_trailer(&mut w, &mut cur, 0, 0);

    let mut fx = PrcFixtureBuilder::new(7094, 8016, "View8016");
    fx.tree = w.finish_zlib();
    let bytes = fx.build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode succeeds");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        attrs.get("prc.section_clean_eof_count").map(String::as_str),
        Some("5")
    );
}

#[test]
fn a_cut_off_stream_never_reads_as_complete() {
    let bytes = PrcFixtureBuilder::new(8137, 8137, "Cut").build();
    for length in 0..bytes.len() {
        let mut cursor = std::io::Cursor::new(&bytes[..length]);
        let Ok(decoded) = PrcCodec.decode(&mut cursor, &DecodeOptions::default()) else {
            continue;
        };
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|note| crate::loss::PrcLossCode::SectionUnreadable.matches(note)),
            "no unreadable section reported for a stream of {length} bytes"
        );
    }
}

#[test]
fn decodes_ri_sets_nested_to_the_limit() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    write_empty_tree_header(&mut w, &mut cur, 1);
    w.write_u32(prc_type::ASM_PART_DEFINITION);
    w.write_base_with_graphics("DeepPart", 1, 0, 0, 1, &mut cur);
    w.write_vec3([0.0, 0.0, 0.0]);
    w.write_vec3([1.0, 1.0, 1.0]);
    w.write_u32(1);
    let depth = crate::model::common::MAX_ENTITY_DEPTH;
    for _ in 0..depth {
        write_ri_set_open(&mut w, &mut cur, "S", 1);
    }
    w.write_u32(prc_type::RI_POINT_SET);
    w.write_base_with_graphics("Leaf", 2, 0, 0, 1, &mut cur);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(0);
    w.write_user_data(&[]);
    for _ in 0..depth {
        w.write_user_data(&[]);
    }
    for _ in 0..5 {
        w.write_u32(0);
    }
    w.write_user_data(&[]);
    w.write_u32(0);
    write_empty_tree_trailer(&mut w, &mut cur, 0, 0);

    let mut fx = PrcFixtureBuilder::new(8137, 8137, "Deep");
    fx.tree = w.finish_zlib();
    let bytes = fx.build();
    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let decoded = PrcCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("decode succeeds");
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attrs.get("prc.section_unread_count").map(String::as_str),
        Some("0")
    );
}

#[test]
fn rejects_excessive_annotation_set_nesting_without_stack_overflow() {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    for _ in 0..crate::model::common::MAX_ENTITY_DEPTH + 2 {
        w.write_u32(prc_type::MKP_ANNOTATION_SET);
        w.write_base_with_graphics("Set", 1, 0, 0, 1, &mut cur);
        w.write_u32(1);
    }
    let bytes = w.finish();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut schema = SchemaTable::empty();
    let mut ctx = ReadCtx::new(8137, &mut schema, &decode);
    let refused = super::tree::read_annotation_entity(&mut BitReader::new(&bytes), &mut ctx, 0)
        .expect_err("too deep");
    assert!(refused.to_string().contains("nesting depth"), "{refused}");
}
