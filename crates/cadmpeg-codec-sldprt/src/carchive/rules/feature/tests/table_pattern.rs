// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::sync::Arc;

use crate::carchive::reader::{Reader, Stop, TablePatternSkipped, TableReference};
use crate::carchive::rules::feature::table_pattern::{
    compcoordsys, coordsysref, table_pattern_item,
};
use crate::carchive::rules::feature::{M12345, PATTERN_INSTANCE_LIMIT};
use crate::test_support::carchive::{
    named_feature_object, read_with_classes, real_parameter_body, AFTER_NAMED_OBJECT,
};

fn known_classes() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (1, Arc::from("moNodeName_c")),
        (2, Arc::from("suObList")),
        (3, Arc::from("moPMarkRecord_c")),
        (4, Arc::from("moUnitComponent_c")),
        (5, Arc::from("moCompCoordSys_c")),
        (6, Arc::from("moCoordSysRef_w")),
        (7, Arc::from("suObArray")),
        (8, Arc::from("moAllRangeDim_c")),
        (9, Arc::from("moLengthParameter_c")),
        (10, Arc::from("moTablePatternItemId_c")),
        (11, Arc::from("moPointRef_w")),
        (12, Arc::from("moCompSketchEntHandle_c")),
        (13, Arc::from("sgPointHandle")),
        (14, Arc::from("moCoordSys_c")),
        (15, Arc::from("moTablePattern_c")),
        (16, Arc::from("moAngleParameter_c")),
    ])
}

fn tag(index: u16) -> [u8; 2] {
    (0x8000 | index).to_le_bytes()
}

fn read_as<T>(bytes: &[u8], class: &str, read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    read_with_classes(bytes, known_classes(), 20, Some(19_000), |reader| {
        reader.open.push((Arc::from(class), 0));
        read(reader)
    })
}

fn read_obj<T>(
    class_tag: u16,
    class: &str,
    body: &[u8],
    check: impl FnOnce(&mut Reader<'_>, crate::carchive::reader::Res<crate::carchive::reader::Ptr>) -> T,
) -> T {
    let mut bytes = Vec::with_capacity(2 + body.len());
    bytes.extend(tag(class_tag));
    bytes.extend_from_slice(body);
    read_with_classes(&bytes, known_classes(), 20, Some(19_000), |reader| {
        let res = reader.obj(Some(&[class]));
        check(reader, res)
    })
}

fn feature_head() -> Vec<u8> {
    let mut bytes = named_feature_object(false, true);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    // swVersion >= 10000 adds four bytes past BLOCK_END (68 bytes after the +55 string).
    bytes.extend([0; 4]);
    bytes
}

fn numerical_coordsys_bytes(
    origin: [f64; 3],
    repeated: [f64; 3],
    translation_flag: u32,
    rotation_flag: u32,
    angles: [f64; 3],
) -> Vec<u8> {
    let mut bytes = feature_head();
    bytes.extend([0; 34]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 54]);
    for v in origin {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0; 7]);
    for v in repeated {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(translation_flag.to_le_bytes());
    bytes.extend(rotation_flag.to_le_bytes());
    for v in angles {
        bytes.extend(v.to_le_bytes());
    }
    bytes
}

fn unit_component_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(tag(4));
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([0; 39]);
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    bytes.extend(19_000_u32.to_le_bytes());
    bytes
}

fn comp_coordsys_body(fid: u32, frame_flag: u8, scale: f64, version: u32) -> Vec<u8> {
    let mut bytes = unit_component_bytes();
    bytes.extend(fid.to_le_bytes());
    bytes.extend(12345_u32.to_le_bytes());
    bytes.extend([0; 2]);
    for v in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0_f64] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    for v in [0.0_f64; 3] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(scale.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(99_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes.push(frame_flag);
    let count = if frame_flag == 1 { 12 } else { 3 };
    for _ in 0..count {
        bytes.extend(0.0_f64.to_le_bytes());
    }
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.push(0);
    bytes
}

fn all_range_dim_object_with_param(param_tag: u16, value: f64) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(tag(8));
    bytes.extend(tag(param_tag));
    let mut param = real_parameter_body(value.to_le_bytes());
    // real_parameter_body uses tag 0x8004 for moNodeName_c; rewrite to our map index 1.
    param[..2].copy_from_slice(&tag(1));
    // swVersion >= 18000 extends the parameter trailer by one zero byte.
    param.push(0);
    bytes.extend(param);
    bytes
}

fn all_range_dim_object(value_metres: f64) -> Vec<u8> {
    all_range_dim_object_with_param(9, value_metres)
}

fn row_array_bytes(values_metres: &[f64]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(tag(7));
    bytes.extend(
        u16::try_from(values_metres.len())
            .expect("len")
            .to_le_bytes(),
    );
    for &value in values_metres {
        bytes.extend(all_range_dim_object(value));
    }
    bytes
}

fn point_ref_with_position(point: [f64; 3], slot: Option<u16>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(tag(11)); // moPointRef_w
    bytes.extend(tag(12)); // moCompSketchEntHandle_c
    bytes.extend(unit_component_bytes());
    bytes.extend(88_u32.to_le_bytes()); // sketch id
    bytes.extend(54321_u32.to_le_bytes()); // stamp
    if let Some(slot) = slot {
        bytes.extend(tag(13));
        bytes.extend(slot.to_le_bytes());
        bytes.extend((-1_i32).to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
    } else {
        bytes.extend([0, 0]);
    }
    bytes.extend(0_u32.to_le_bytes()); // cseh_tail u32
    bytes.extend(0_u16.to_le_bytes()); // cseh_tail u16 0
    bytes.extend([0, 0]); // c2 null ptr
                          // cseh_tail 20 bytes before m3(), m3() (12B), u32 0 (4B), version (4B) => 40 bytes
    bytes.extend([0; 20]);
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    bytes.extend(19_000_u32.to_le_bytes());
    // 12 zero bytes + i32 -1 + 3 f64 point
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    for v in point {
        bytes.extend(v.to_le_bytes());
    }
    bytes
}

struct TablePatternSpec<'a> {
    seeds: &'a [u16],
    skipped: &'a [u32],
    csys_fid: u32,
    selected_ref_point: Option<[f64; 3]>,
    point_slot: Option<u16>,
    flag: u32,
    declared_rows: u16,
    rows: &'a [Vec<f64>],
    reference_point: [f64; 3],
    tail_u32: u32,
}

impl<'a> TablePatternSpec<'a> {
    fn standard(rows: &'a [Vec<f64>], reference_point: [f64; 3]) -> Self {
        Self {
            seeds: &[11],
            skipped: &[],
            csys_fid: 91,
            selected_ref_point: None,
            point_slot: None,
            flag: 1,
            declared_rows: u16::try_from(rows.len()).expect("row count"),
            rows,
            reference_point,
            tail_u32: 0,
        }
    }
}

fn default_skip_slot_bytes(skipped: &[u32]) -> Vec<u8> {
    if skipped.is_empty() {
        return vec![1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    }
    let mut slot = Vec::new();
    slot.extend(1_u32.to_le_bytes());
    slot.extend(tag(7));
    slot.extend(u16::try_from(skipped.len()).expect("skipped").to_le_bytes());
    for &row_idx in skipped {
        slot.extend(tag(10));
        slot.extend(row_idx.to_le_bytes());
    }
    slot.extend([1, 0, 0, 0, 0]);
    slot
}

fn table_pattern_bytes(spec: &TablePatternSpec<'_>) -> Vec<u8> {
    table_pattern_bytes_with_skip_slot(spec, &default_skip_slot_bytes(spec.skipped))
}

fn table_pattern_bytes_with_skip_slot(spec: &TablePatternSpec<'_>, skip_slot: &[u8]) -> Vec<u8> {
    let mut bytes = feature_head();
    // bodyhead (groups = 0, x = 2): 6 zeros, u16 h=0, u16 0, u16 count=0,
    // u32 flag=0, u32 mask=0, u32 kind=0, u32 groups=0, u32 entry=0, u16 x=2.
    bytes.extend([0; 32]);
    bytes.extend(2_u16.to_le_bytes());
    // null mark ptr -> seed_head accepts suObList directly
    // suObList #1 (seeds)
    bytes.extend(tag(2));
    bytes.extend(
        u16::try_from(spec.seeds.len())
            .expect("seeds")
            .to_le_bytes(),
    );
    for &seed in spec.seeds {
        bytes.extend(seed.to_le_bytes());
    }
    // suObList #2 (empty)
    bytes.extend(tag(2));
    bytes.extend(0_u16.to_le_bytes());
    // skip instance slot
    bytes.extend_from_slice(skip_slot);
    // suObList #3 (empty bodies)
    bytes.extend(tag(2));
    bytes.extend(0_u16.to_le_bytes());
    // 197-byte later fixed block
    bytes.extend([0; 197]);
    // suObList #4 (empty)
    bytes.extend(tag(2));
    bytes.extend(0_u16.to_le_bytes());
    // 11 zero bytes + flag byte 1
    bytes.extend([0; 11]);
    bytes.push(1);
    // moCoordSysRef_w -> moCompCoordSys_c
    bytes.extend(tag(6));
    bytes.extend(tag(5));
    bytes.extend(comp_coordsys_body(spec.csys_fid, 0, 1.0, 19_000));
    // optional reference point pointer
    match spec.selected_ref_point {
        Some(pt) => bytes.extend(point_ref_with_position(pt, spec.point_slot)),
        None => bytes.extend([0, 0]),
    }
    // flag + row_count + rows
    bytes.extend(spec.flag.to_le_bytes());
    bytes.extend(spec.declared_rows.to_le_bytes());
    for row in spec.rows {
        bytes.extend(row_array_bytes(row));
    }
    // trailing 3 f64 reference point + u32 0
    for v in spec.reference_point {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(spec.tail_u32.to_le_bytes());
    bytes
}

#[test]
fn numerical_coordsys_reads_origin_and_angles_and_refuses_bad_forms() {
    let valid = numerical_coordsys_bytes(
        [0.012, -0.005, 0.010],
        [0.012, -0.005, 0.010],
        1,
        1,
        [0.0, 0.0, 0.5],
    );
    read_obj(14, "moCoordSys_c", &valid, |r, res| {
        res.expect("valid numerical coordsys");
        assert_eq!(r.p, valid.len() + 2);
    });

    let mismatched =
        numerical_coordsys_bytes([0.012, 0.0, 0.010], [0.013, 0.0, 0.010], 1, 0, [0.0; 3]);
    read_obj(14, "moCoordSys_c", &mismatched, |_, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
    });

    let bad_flag = numerical_coordsys_bytes([0.0; 3], [0.0; 3], 1, 2, [0.0; 3]);
    read_obj(14, "moCoordSys_c", &bad_flag, |_, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
    });

    let non_finite = numerical_coordsys_bytes([0.0; 3], [0.0; 3], 1, 1, [0.0, 0.0, f64::NAN]);
    read_obj(14, "moCoordSys_c", &non_finite, |_, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
    });

    let truncated = &valid[..valid.len() - 4];
    read_obj(14, "moCoordSys_c", truncated, |_, res| {
        assert!(matches!(res, Err(Stop::End(_))));
    });
}

#[test]
fn compcoordsys_and_ref_read_feature_id_and_refuse_malformed_fields() {
    for frame_flag in [0_u8, 1_u8] {
        let mut ref_bytes = Vec::new();
        ref_bytes.extend(tag(5));
        ref_bytes.extend(comp_coordsys_body(77, frame_flag, 1.0, 19_000));
        read_as(&ref_bytes, "moCoordSysRef_w", |r| {
            let value = coordsysref(r).expect("valid coordsysref");
            assert_eq!(r.p, ref_bytes.len());
            let crate::carchive::reader::V::Ptr(inner) = value else {
                panic!("pointer");
            };
            assert_eq!(inner.value().and_then(|v| v.get("fid").as_int()), Some(77));
        });
    }

    let bad_scale = comp_coordsys_body(77, 0, 2.0, 19_000);
    read_as(&bad_scale, "moCompCoordSys_c", |r| {
        assert!(matches!(compcoordsys(r), Err(Stop::Bad(_))));
    });

    let bad_version = comp_coordsys_body(77, 0, 1.0, 123);
    read_as(&bad_version, "moCompCoordSys_c", |r| {
        assert!(matches!(compcoordsys(r), Err(Stop::Bad(_))));
    });

    let valid_item = 3_u32.to_le_bytes();
    read_as(&valid_item, "moTablePatternItemId_c", |r| {
        let item = table_pattern_item(r).expect("valid item");
        assert_eq!(item.get("index").as_int(), Some(3));
    });
    read_as(&[1, 2], "moTablePatternItemId_c", |r| {
        assert!(matches!(table_pattern_item(r), Err(Stop::End(_))));
    });
}

#[test]
fn table_pattern_preserves_coordinates_order_count_and_coordinate_system() {
    let rows = vec![
        vec![0.031, -0.012],
        vec![0.064, 0.028],
        vec![-0.015, 0.042],
        vec![0.055, 0.042],
    ];
    let bytes = table_pattern_bytes(&TablePatternSpec::standard(&rows, [0.014, 0.018, 0.008]));
    read_obj(15, "moTablePattern_c", &bytes, |r, res| {
        res.expect("valid 4-row table pattern");
        assert_eq!(r.p, bytes.len() + 2);
        let [list] = &r.pattern_seeds[..] else {
            panic!("one pattern seed list");
        };
        assert_eq!(list.seeds, vec![Some(11)]);
        let table = list.table_pattern.as_ref().expect("table pattern data");
        assert_eq!(
            table.points,
            vec![
                [0.031, -0.012],
                [0.064, 0.028],
                [-0.015, 0.042],
                [0.055, 0.042],
            ]
        );
        assert_eq!(table.coordinate_system, Some(91));
        assert_eq!(table.reference_point, [0.014, 0.018, 0.008]);
        assert_eq!(table.reference, TableReference::Centroid);
        assert_eq!(
            table.skipped_instances,
            TablePatternSkipped::Rows(Vec::new())
        );
    });

    // Swapped order yields swapped point order.
    let swapped = vec![vec![0.031, -0.012], vec![-0.015, 0.042], vec![0.064, 0.028]];
    let bytes = table_pattern_bytes(&TablePatternSpec::standard(&swapped, [0.014, 0.018, 0.008]));
    read_obj(15, "moTablePattern_c", &bytes, |r, res| {
        res.expect("valid swapped pattern");
        let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
        assert_eq!(
            table.points,
            vec![[0.031, -0.012], [-0.015, 0.042], [0.064, 0.028]]
        );
    });
}

#[test]
fn table_pattern_notes_skipped_instances_and_selected_reference_point() {
    let rows = vec![vec![0.02, 0.01], vec![0.05, 0.01]];
    let skipped = table_pattern_bytes(&TablePatternSpec {
        skipped: &[2],
        ..TablePatternSpec::standard(&rows, [0.01, 0.01, 0.005])
    });
    read_obj(15, "moTablePattern_c", &skipped, |r, res| {
        res.expect("skipped table pattern");
        assert_eq!(r.p, skipped.len() + 2);
        let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
        assert_eq!(table.skipped_instances, TablePatternSkipped::Rows(vec![2]));
        assert_eq!(table.reference, TableReference::Centroid);
    });

    let four_rows = vec![
        vec![0.02, 0.01],
        vec![0.05, 0.01],
        vec![0.02, 0.04],
        vec![0.05, 0.04],
    ];
    let multi_skipped = table_pattern_bytes(&TablePatternSpec {
        skipped: &[4, 1, 3],
        ..TablePatternSpec::standard(&four_rows, [0.01, 0.01, 0.005])
    });
    read_obj(15, "moTablePattern_c", &multi_skipped, |r, res| {
        res.expect("multi-skipped table pattern");
        assert_eq!(r.p, multi_skipped.len() + 2);
        let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
        assert_eq!(
            table.skipped_instances,
            TablePatternSkipped::Rows(vec![1, 3, 4])
        );
    });

    let mut empty_array_slot = Vec::new();
    empty_array_slot.extend(1_u32.to_le_bytes());
    empty_array_slot.extend(tag(7));
    empty_array_slot.extend(0_u16.to_le_bytes());
    empty_array_slot.extend([1, 0, 0, 0, 0]);
    let empty_array = table_pattern_bytes_with_skip_slot(
        &TablePatternSpec::standard(&rows, [0.01, 0.01, 0.005]),
        &empty_array_slot,
    );
    read_obj(15, "moTablePattern_c", &empty_array, |r, res| {
        res.expect("empty skip array table pattern");
        let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
        assert_eq!(
            table.skipped_instances,
            TablePatternSkipped::Rows(Vec::new())
        );
    });

    let selected = table_pattern_bytes(&TablePatternSpec {
        selected_ref_point: Some([0.008, 0.009, 0.005]),
        ..TablePatternSpec::standard(&rows, [0.008, 0.009, 0.005])
    });
    read_obj(15, "moTablePattern_c", &selected, |r, res| {
        res.expect("selected-ref table pattern");
        assert_eq!(r.p, selected.len() + 2);
        let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
        assert_eq!(table.reference, TableReference::Unread);
        assert_eq!(
            table.skipped_instances,
            TablePatternSkipped::Rows(Vec::new())
        );
        assert_eq!(table.reference_point, [0.008, 0.009, 0.005]);
    });
}

#[test]
fn table_pattern_keeps_the_selected_sketch_point() {
    let point = [0.003, 0.004, 0.005];
    let bytes = table_pattern_bytes(&TablePatternSpec {
        selected_ref_point: Some(point),
        point_slot: Some(7),
        ..TablePatternSpec::standard(&[vec![0.019, 0.023]], point)
    });
    read_obj(15, "moTablePattern_c", &bytes, |r, res| {
        res.expect("sketch point");
        let table = r.pattern_seeds[0].table_pattern.as_ref().unwrap();
        assert_eq!(
            table.reference,
            TableReference::SketchPoint {
                sketch: 88,
                slot: 7
            }
        );
    });
}

#[test]
fn table_pattern_rejects_a_handle_that_holds_another_position() {
    let bytes = table_pattern_bytes(&TablePatternSpec {
        selected_ref_point: Some([0.003, 0.004, 0.005]),
        point_slot: Some(0),
        ..TablePatternSpec::standard(&[vec![0.019, 0.023]], [0.003, 0.004, 0.006])
    });
    read_obj(15, "moTablePattern_c", &bytes, |r, res| {
        res.expect("table with inconsistent point positions");
        let table = r.pattern_seeds[0].table_pattern.as_ref().unwrap();
        assert_eq!(table.reference, TableReference::Unread);
        assert_eq!(table.reference_point, [0.003, 0.004, 0.006]);
        assert_eq!(table.points, [[0.019, 0.023]]);
    });
}

#[test]
fn table_pattern_marks_out_of_range_duplicate_and_malformed_skip_records_unread() {
    let rows = vec![vec![0.02, 0.01], vec![0.05, 0.01], vec![0.03, 0.04]];
    for invalid in [
        &[0_u32][..],
        &[0, 2],
        &[4],
        &[1, 5],
        &[u32::MAX],
        &[2, 2],
        &[3, 1, 3],
    ] {
        let bytes = table_pattern_bytes(&TablePatternSpec {
            skipped: invalid,
            ..TablePatternSpec::standard(&rows, [0.01, 0.01, 0.005])
        });
        read_obj(15, "moTablePattern_c", &bytes, |r, res| {
            res.expect("table pattern with invalid skip list still walks table fields");
            assert_eq!(r.p, bytes.len() + 2);
            let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
            assert_eq!(table.points.len(), 3);
            assert_eq!(table.coordinate_system, Some(91));
            assert_eq!(table.skipped_instances, TablePatternSkipped::Unread);
        });
    }

    // Null pointer, unexpected object class, and object back-reference inside suObArray.
    let mut null_entry_slot = Vec::new();
    null_entry_slot.extend(1_u32.to_le_bytes());
    null_entry_slot.extend(tag(7));
    null_entry_slot.extend(1_u16.to_le_bytes());
    null_entry_slot.extend([0, 0]);
    null_entry_slot.extend([1, 0, 0, 0, 0]);

    let mut wrong_class_slot = Vec::new();
    wrong_class_slot.extend(1_u32.to_le_bytes());
    wrong_class_slot.extend(tag(7));
    wrong_class_slot.extend(1_u16.to_le_bytes());
    wrong_class_slot.extend(unit_component_bytes());
    wrong_class_slot.extend([1, 0, 0, 0, 0]);

    let mut ref_entry_slot = Vec::new();
    ref_entry_slot.extend(1_u32.to_le_bytes());
    ref_entry_slot.extend(tag(7));
    ref_entry_slot.extend(1_u16.to_le_bytes());
    ref_entry_slot.extend(1_u16.to_le_bytes());
    ref_entry_slot.extend([1, 0, 0, 0, 0]);

    for slot in [&null_entry_slot, &wrong_class_slot, &ref_entry_slot] {
        let bytes = table_pattern_bytes_with_skip_slot(
            &TablePatternSpec::standard(&rows, [0.01, 0.01, 0.005]),
            slot,
        );
        read_obj(15, "moTablePattern_c", &bytes, |r, res| {
            res.expect("malformed skip array entry");
            let table = r.pattern_seeds[0].table_pattern.as_ref().expect("table");
            assert_eq!(table.points.len(), 3);
            assert_eq!(table.skipped_instances, TablePatternSkipped::Unread);
        });
    }
}

#[test]
fn table_pattern_refuses_bad_counts_arity_non_finite_values_and_truncation() {
    let good_rows = vec![vec![0.02, 0.01], vec![0.04, 0.03]];

    // Row count over limit.
    let over_limit = u16::try_from(PATTERN_INSTANCE_LIMIT + 1).expect("u16");
    let too_many = table_pattern_bytes(&TablePatternSpec {
        declared_rows: over_limit,
        rows: &[],
        ..TablePatternSpec::standard(&good_rows, [0.0; 3])
    });
    read_obj(15, "moTablePattern_c", &too_many, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });

    // Wrong row arity (1 element instead of 2, and 3 elements instead of 2).
    for bad_rows in [vec![vec![0.02]], vec![vec![0.02, 0.01, 0.03]]] {
        let bytes = table_pattern_bytes(&TablePatternSpec::standard(&bad_rows, [0.0; 3]));
        read_obj(15, "moTablePattern_c", &bytes, |r, res| {
            assert!(matches!(res, Err(Stop::Bad(_))));
            assert!(r.pattern_seeds.is_empty());
        });
    }

    // Non-finite coordinate and non-finite trailing reference point.
    let nan_rows = vec![vec![f64::NAN, 0.01]];
    let nan_coord = table_pattern_bytes(&TablePatternSpec::standard(&nan_rows, [0.0; 3]));
    read_obj(15, "moTablePattern_c", &nan_coord, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });
    let inf_ref = table_pattern_bytes(&TablePatternSpec::standard(
        &good_rows,
        [f64::INFINITY, 0.0, 0.0],
    ));
    read_obj(15, "moTablePattern_c", &inf_ref, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });

    // Bad flag word and nonzero closing tail u32.
    let bad_flag = table_pattern_bytes(&TablePatternSpec {
        flag: 2,
        ..TablePatternSpec::standard(&good_rows, [0.0; 3])
    });
    read_obj(15, "moTablePattern_c", &bad_flag, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });
    let bad_tail = table_pattern_bytes(&TablePatternSpec {
        tail_u32: 7,
        ..TablePatternSpec::standard(&good_rows, [0.0; 3])
    });
    read_obj(15, "moTablePattern_c", &bad_tail, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });

    // Truncated stream in tail and in rows, plus declared count exceeding remaining rows.
    let valid = table_pattern_bytes(&TablePatternSpec::standard(&good_rows, [0.01, 0.02, 0.03]));
    for cut in [2, 16, 40] {
        let truncated = &valid[..valid.len() - cut];
        read_obj(15, "moTablePattern_c", truncated, |r, res| {
            assert!(matches!(res, Err(Stop::End(_) | Stop::Bad(_))));
            assert!(r.pattern_seeds.is_empty());
        });
    }
    let short_rows = table_pattern_bytes(&TablePatternSpec {
        declared_rows: 3,
        ..TablePatternSpec::standard(&good_rows, [0.0; 3])
    });
    read_obj(15, "moTablePattern_c", &short_rows, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_) | Stop::End(_))));
        assert!(r.pattern_seeds.is_empty());
    });
}

#[test]
fn table_pattern_refuses_non_length_parameter_in_row_cell() {
    let rows = vec![vec![0.02, 0.01]];
    let mut bytes = table_pattern_bytes(&TablePatternSpec::standard(&rows, [0.0; 3]));
    // Replace the second cell's moLengthParameter_c tag (9) with moAngleParameter_c tag (16).
    let needle = all_range_dim_object(0.01);
    let replacement = all_range_dim_object_with_param(16, 0.01);
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle.as_slice())
        .expect("second coordinate cell");
    bytes.splice(pos..pos + needle.len(), replacement);
    read_obj(15, "moTablePattern_c", &bytes, |r, res| {
        assert!(matches!(res, Err(Stop::Bad(_))));
        assert!(r.pattern_seeds.is_empty());
    });
}
