//! Where a sketch's record list, a dimension's parameter and a plane's trailer end.

use super::super::{dimension_groups, list_trailer, planetrailer, pntpntdist};
use crate::carchive::reader::{Stop, WalkedSketch, V};
use crate::test_support::carchive::{inline_declaration, read_with, read_with_classes};
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

/// A dimension after the zero bytes states where they end. The shorter lengths of the list fit
/// too, as an empty count and further empty counts.
#[test]
fn the_zero_bytes_after_a_record_list_end_at_the_first_dimension() {
    let body = || V::map([("body", V::Bool(true))]);
    let arc = || V::map([("b", V::Int(1))]);
    let fit = || V::map([("fit", V::Bool(true))]);
    let line = || V::map([("b", V::Int(0))]);
    for (last, zeros) in [
        (body(), 12),
        (body(), 22),
        (body(), 36),
        (arc(), 22),
        (arc(), 36),
        (fit(), 20),
        (line(), 18),
    ] {
        let mut bytes = vec![0; zeros];
        push_fields(&mut bytes, "u16:1 01 80 00*8");
        let classes = HashMap::from([(1, "sgPntPntDist".into())]);
        let found = read_with_classes(&bytes, classes, 2, None, |reader| {
            list_trailer(reader, &[last]).expect("the trailer")
        });
        assert_eq!(found, zeros);
    }
}

/// Empty dimension groups stand between the zero bytes and the first relation.
#[test]
fn a_relation_after_a_record_list_leaves_the_stated_length() {
    let bytes = {
        let mut bytes = vec![0; 22 + 6];
        push_fields(&mut bytes, "u16:1 00*8 ff*4 00*8");
        bytes
    };
    let arc = V::map([("b", V::Int(1))]);
    let found = read_with(&bytes, None, |reader| {
        list_trailer(reader, &[arc]).expect("the trailer")
    });
    assert_eq!(found, 22);
}

/// Before `swVersion` 10000 the count of the operands stands two bytes nearer, and a trailer
/// whose placement word is `1` holds fifteen f64 before them.
#[test]
fn a_dimension_that_shares_its_parameter_holds_the_trailer_of_a_parameter() {
    let early = "00*22 u16:2 00*8";
    let placed = "00*24 u16:2 00*4 u16:1 11*120";
    for (version, trailer) in [(9000, early), (12_000, placed)] {
        let mut bytes = Vec::new();
        push_fields(
            &mut bytes,
            &format!("00*4 05 00 00 00 {trailer} 06 00 06 00 11*34"),
        );
        let dimension_at = bytes.len();
        push_fields(&mut bytes, "01 80 00*8");
        let classes = HashMap::from([(1, "sgPntPntDist".into())]);
        let end = read_with_classes(&bytes, classes, 9, Some(version), |reader| {
            reader.objs.insert(5, "moLengthParameter_c".into());
            reader.objs.insert(6, "sgPointHandle".into());
            pntpntdist(reader).expect("the dimension");
            reader.p
        });
        assert_eq!(end, dimension_at, "{version}");
    }
}

/// The two counts of a plane's trailer add up to more than a u16 holds.
#[test]
fn a_plane_trailer_reads_two_lists_of_32768_null_pointers() {
    let mut bytes = vec![0, 2, 0, 0, 0];
    push_fields(&mut bytes, "00*12 u32:1");
    for _ in 0..2 {
        bytes.extend(0x8000_u16.to_le_bytes());
        bytes.extend(vec![0; 2 * 0x8000]);
    }
    let end = bytes.len();
    push_fields(&mut bytes, "01 80 00*8");
    let classes = HashMap::from([(1, "suObList".into())]);
    read_with_classes(&bytes, classes, 2, None, |reader| {
        planetrailer(reader, false).expect("the trailer");
        assert_eq!(reader.p, end);
    });
}

/// A dimension's tag names the index one above its declaration, because the walk passed an object without a rule.
#[test]
fn a_dimension_group_reads_a_dimension_whose_class_took_a_later_index() {
    let dimension = "00*4 05 00 00 00 00*22 u16:2 00*8 06 00 06 00 11*34";
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u16:1");
    bytes.extend(inline_declaration("sgPntPntDist"));
    push_fields(
        &mut bytes,
        &format!("{dimension} u16:1 0a 80 {dimension} u16:0"),
    );
    read_with_classes(&bytes, HashMap::new(), 9, Some(9000), |reader| {
        reader.objs.insert(5, "moLengthParameter_c".into());
        reader.objs.insert(6, "sgPointHandle".into());
        let mut walked = WalkedSketch::default();
        assert_eq!(dimension_groups(reader, &mut walked), Ok(2));
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.layout_assumptions.len(), 1);
    });
}

/// `docs/formats/sldprt.md`, "Sketch objects": the count `0` of an empty relation group can stand
/// between the short tail of the last dimension and the first group with a relation.
#[test]
fn a_short_dimension_tail_ends_before_empty_relation_groups() {
    use super::super::relations_after_short_tail;

    let relations = "00*8 ff ff ff ff";
    let classes = || HashMap::from([(1, "sgPointHandle".into())]);
    let ends = |tail: &str| {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, tail);
        read_with_classes(&bytes, classes(), 9, Some(9000), |reader| {
            relations_after_short_tail(reader)
        })
    };
    let handle = "01 80 u16:3 i32:-1 u32:0";
    assert!(ends(&format!("{handle} u16:1 u16:0 u16:2 {relations}")));
    assert!(ends(&format!(
        "{handle} u16:1 u16:0 u16:0 u16:9 {relations}"
    )));
    assert!(!ends(&format!(
        "{handle} u16:0 u16:0 u16:0 u16:9 {relations}"
    )));
    assert!(!ends(&format!("{handle} u16:1 u16:0 00*32")));
}

#[test]
fn pntpntdist_records_a_layout_assumption_when_falling_back_to_34_bytes() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*4 01 80 00*4 11*40");
    let classes = HashMap::from([(1, "sgPGMLoopOffsetEdgeData_c".into())]);
    read_with_classes(&bytes, classes, 2, Some(12_000), |reader| {
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("fallback dimension tail");
        assert_eq!(reader.p, 44);
        assert_eq!(reader.layout_assumptions.len(), 1);
    });
}

#[test]
fn pntpntdist_dimlast_does_not_skip_32_on_undeclared_high_bit_word() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*4 01 80 00*4 11*32 u16:1 0a 80 11*4");
    let classes = HashMap::from([(1, "sgPGMLoopOffsetEdgeData_c".into())]);
    read_with_classes(&bytes, classes, 2, Some(12_000), |reader| {
        reader.st.sk.set_dimlast(true);
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("fallback 34-byte tail");
        assert_eq!(reader.p, 44);
        assert_eq!(reader.layout_assumptions.len(), 1);
    });
}

#[test]
fn pntpntdist_dimlast_recognizes_empty_groups_before_inline_relation_at_34() {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "00*4 01 80 00*4 01 00 01 00 01 00 00*28 00*4 u16:4 00*8 ff*4 00*8",
    );
    let classes = HashMap::from([(1, "sgPGMLoopOffsetEdgeData_c".into())]);
    read_with_classes(&bytes, classes, 2, Some(14_000), |reader| {
        reader.st.sk.set_dimlast(true);
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("dimlast empty groups before inline relation");
        assert_eq!(reader.p, 44);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn pntpntdist_dimlast_recognizes_empty_groups_before_class_declaration_at_34() {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "00*4 01 80 00*4 01 00 01 00 01 00 00*28 00*2 u16:2 ff ff 01 00",
    );
    let classes = HashMap::from([(1, "sgPGMLoopOffsetEdgeData_c".into())]);
    read_with_classes(&bytes, classes, 2, Some(11_000), |reader| {
        reader.st.sk.set_dimlast(true);
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("dimlast empty groups before class declaration");
        assert_eq!(reader.p, 44);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn pntpntdist_dimlast_recognizes_empty_groups_before_suoblist_at_34() {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "00*4 01 80 00*4 01 00 01 00 01 00 00*28 00*20 08 80 00*2",
    );
    let classes = HashMap::from([
        (1, "sgPGMLoopOffsetEdgeData_c".into()),
        (8, "suObList".into()),
    ]);
    read_with_classes(&bytes, classes, 9, Some(9_000), |reader| {
        reader.st.sk.set_dimlast(true);
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("dimlast empty groups before suObList");
        assert_eq!(reader.p, 44);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn pntpntdist_recognizes_undeclared_class_tag_before_dim_zero_at_34() {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "00*4 01 80 00*4 01 00 01 00 01 00 00*28 75 84 00*4 01 80",
    );
    let classes = HashMap::from([(1, "sgPGMLoopOffsetEdgeData_c".into())]);
    read_with_classes(&bytes, classes, 2, Some(13_000), |reader| {
        reader.trace.push(crate::carchive::reader::Trace {
            class: "sgPntPntDist".into(),
            body: 0,
            at: 0,
        });
        pntpntdist(reader).expect("undeclared dim class tag before zero u32");
        assert_eq!(reader.p, 44);
        assert!(reader.layout_assumptions.is_empty());
    });
}

#[test]
fn contourchooser_u32_count_form_skips_zero_before_second_ob_array() {
    use super::super::contourchooser;

    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "u16:0 u32:0 u32:1 u32:42 u16:0 05 80 u16:0 u16:0 05 80 u16:0 u32:1 01 80",
    );
    let classes = HashMap::from([(1, "moRefPlane_c".into()), (5, "suObArray".into())]);
    read_with_classes(&bytes, classes, 6, Some(12_000), |reader| {
        let parsed = contourchooser(reader).expect("chooser u32-count form");
        assert_eq!(reader.p, bytes.len() - 2);
        assert_eq!(
            parsed,
            crate::carchive::reader::V::List(vec![
                crate::carchive::reader::V::Int(0),
                crate::carchive::reader::V::Int(1),
                crate::carchive::reader::V::List(vec![crate::carchive::reader::V::List(vec![
                    crate::carchive::reader::V::Int(42),
                    crate::carchive::reader::V::Int(0),
                    crate::carchive::reader::V::Int(0),
                ])]),
                crate::carchive::reader::V::Int(1),
            ])
        );
    });
}

/// The fields of a contour chooser without boxes up to the end of its one chain array, in the form
/// with a null box and in the form with a u32 count.
const CHOOSER_HEADS: [&str; 2] = [
    "u16:0 u32:1 u16:42 u32:1 u32:2 u16:1",
    "u16:0 u32:0 u32:1 u32:42 u16:1",
];
const CHOOSER_CHAIN: &str =
    "05 80 u16:1 06 80 u16:1 u32:7 u16:0 00*24 ff fe ff 00 u16:0 u32:1 u32:0 00*12 u32:0";

/// Where the chain array of the chooser of `head` ends before `ending` and a further object, where
/// the chooser ends, and its value.
fn chooser_end_before(head: &str, ending: &str) -> (usize, usize, V) {
    let (chains_end, read) = read_chooser_before(head, ending);
    let (end, value) = read.expect("the chooser");
    (chains_end, end, value)
}

fn read_chooser_before(head: &str, ending: &str) -> (usize, Result<(usize, V), Stop>) {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, head);
    push_fields(&mut bytes, CHOOSER_CHAIN);
    let chains_end = bytes.len();
    push_fields(&mut bytes, ending);
    push_fields(&mut bytes, "01 80");
    let classes = HashMap::from([
        (1, "moProfileFeature_c".into()),
        (5, "suObArray".into()),
        (6, "moSketchChain_c".into()),
        (7, "sgLineHandle".into()),
    ]);
    let read = read_with_classes(&bytes, classes, 8, None, |reader| {
        super::super::contourchooser(reader).map(|value| (reader.p, value))
    });
    (chains_end, read)
}

#[test]
fn a_chooser_ends_after_a_group_block_without_groups() {
    let hops = || V::List(vec![V::List(vec![V::Int(42), V::Int(0), V::Int(0)])]);
    let values = [
        V::List(vec![V::Int(0), hops()]),
        V::List(vec![V::Int(0), V::Int(1), hops()]),
    ];
    for (head, expected) in CHOOSER_HEADS.into_iter().zip(values) {
        for words in ["u32:0 u16:18", "u32:2 u16:18", "u32:64 u16:64"] {
            let ending = format!("{words} u16:0 u32:100000 u16:0");
            let (chains_end, end, value) = chooser_end_before(head, &ending);
            assert_eq!(end, chains_end + 14, "{head} {words}");
            assert_eq!(value, expected, "{head} {words}");

            // A handle object in place of the null handle.
            let ending = format!("{words} 07 80 u16:4 ff*4 00*4 u32:100000 u16:0");
            let (chains_end, end, value) = chooser_end_before(head, &ending);
            assert_eq!(end, chains_end + 24, "{head} {words}");
            assert_eq!(value, expected, "{head} {words}");
        }
    }
}

#[test]
fn a_chooser_with_empty_hop_lists_ends_after_them() {
    for head in CHOOSER_HEADS {
        for ending in [
            "u16:0 u16:0",
            // The words before and after the identifier of a block without groups.
            "u16:0 u16:0 u16:18 u16:0 u32:100001 u16:0",
            "u16:0 u16:0 u16:18 u16:0 u32:99999 u16:0",
            // The u16 `0` of the group block is not zero.
            "u16:0 u16:0 u16:18 u16:0 u32:100000 u16:1",
            // The u16 before the handle is zero or too large, or the handle is not null.
            "u16:0 u16:0 u16:0 u16:0 u32:100000 u16:0",
            "u16:0 u16:0 u16:65 u16:0 u32:100000 u16:0",
            "u16:0 u16:0 u16:18 u16:9 u32:100000 u16:0",
        ] {
            let (chains_end, end, _) = chooser_end_before(head, ending);
            assert_eq!(end, chains_end + 4, "{head} {ending}");
        }
    }
}

/// The u16 before the handle object then counts hops that the bytes do not hold.
#[test]
fn a_chooser_with_a_handle_object_before_another_word_is_refused() {
    for word in [99_999, 104_097] {
        let ending = format!("u32:0 u16:18 07 80 u16:4 ff*4 00*4 u32:{word} u16:0");
        let (_, read) = read_chooser_before(CHOOSER_HEADS[0], &ending);
        assert!(matches!(read, Err(Stop::Bad(_))), "{word}");
    }
}

/// The block of a loft cut with two sketches, each of which reuses the sketch of an earlier
/// profile feature and ends with a contour chooser.
#[test]
fn a_loft_cut_reads_both_sketches_whose_choosers_have_no_groups() {
    let block_end = "00*12 00*35 ff fe ff 00 00 ff ff 00*51 02 00 00*8";
    for ending in [
        "u16:0 u16:0",
        "u32:0 u16:18 u16:0 u32:100000 u16:0",
        "u32:0 u16:18 07 80 u16:4 ff*4 00*4 u32:100000 u16:0",
    ] {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "00*4 u16:0 u16:2");
        for _ in 0..2 {
            push_fields(
                &mut bytes,
                "02 80 01 80 ff fe ff 01 61 00 u32:0 u16:0 00 40 u32:77 u32:0 ff fe ff 00 00*8",
            );
            push_fields(&mut bytes, block_end);
            push_fields(&mut bytes, "00*6 u32:3 u16:9 03 80");
            push_fields(&mut bytes, CHOOSER_HEADS[0]);
            push_fields(&mut bytes, CHOOSER_CHAIN);
            push_fields(&mut bytes, ending);
        }
        push_fields(&mut bytes, block_end);
        push_fields(&mut bytes, "01 80");
        let classes = HashMap::from([
            (1, "moNodeName_c".into()),
            (2, "moProfileFeature_c".into()),
            (3, "moContourChooser_c".into()),
            (5, "suObArray".into()),
            (6, "moSketchChain_c".into()),
            (7, "sgLineHandle".into()),
        ]);
        let (kids, end) = read_with_classes(&bytes, classes, 20, Some(10_000), |reader| {
            let kids = crate::carchive::rules::feature::block(reader, "moBlendCut_c", false)
                .expect("the block");
            (kids, reader.p)
        });
        assert_eq!(kids.as_list().map(<[V]>::len), Some(2), "{ending}");
        assert_eq!(end, bytes.len() - 2, "{ending}");
    }
}

#[test]
fn sketchextref_propagates_refused_budget_from_comp_ent_group_member() {
    use super::super::sketchextref;
    use crate::carchive::reader::{Reader, Stop};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let mut bytes = Vec::new();
    // Inline moCompEntGroup_c (01 80) holding inline moUnitComponent_c (03 80, u16 2, u16 0, 39 lead bytes)
    // followed by moCompEdge_c (02 80).
    push_fields(&mut bytes, "01 80 03 80 u16:2 u16:0 00*39 00*4 u16:0 02 80");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_entities = 2;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let classes = HashMap::from([
        (1, "moCompEntGroup_c".into()),
        (2, "moCompEdge_c".into()),
        (3, "moUnitComponent_c".into()),
    ]);
    let mut reader = Reader::new(&ctx, &bytes, 0, classes, 4, Some(9_000));
    reader.trace.push(crate::carchive::reader::Trace {
        class: "moGeneralCurveRef_w".into(),
        body: 0,
        at: 0,
    });
    assert!(matches!(sketchextref(&mut reader), Err(Stop::Refused(_))));
}

/// Where more than one length of the list fits, the length taken is an assumption.
#[test]
fn a_record_list_end_that_several_lengths_fit_is_assumed() {
    let mut several = vec![0; 42];
    push_fields(&mut several, "07 00");
    let mut one = vec![0; 18];
    push_fields(&mut one, "u16:1 00*8 ff*4");
    for (bytes, assumed) in [(several, 1), (one, 0)] {
        let line = V::map([("b", V::Int(0))]);
        let found = read_with(&bytes, None, |reader| {
            list_trailer(reader, &[line]).expect("the trailer");
            reader.layout_assumptions.len()
        });
        assert_eq!(found, assumed);
    }
}
