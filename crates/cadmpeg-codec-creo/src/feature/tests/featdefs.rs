// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::wire;

use crate::test_support::build_prt;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Operand, SketchPlane, SketchRelation};

use crate::container::{self};

#[test]
fn scan_decodes_featdefs_segtab_line_and_arc_rows() {
    let mut payload =
        b"feat_defs_40\0segtab_ptr\0\xf8\x05\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2".to_vec();
    push_fields(
        &mut payload,
        "02 00 00 00 07 08 f6 00 00 f6 f6 2a e2 e3 03 00 00 00 08 09 0a 01 00 0b 0c 2b e2 e3 \
             02 00 00 00 09 0a f6 00 00 f6 f6 80 e3 e2 e3 e2 00 f6 e2 c0 80 02 00 00 00 0b 0c f6 \
             00 00 f6 f6 00 e2 e3 e2 00 f6 e2 05 01 00 e4 0d e4 f6 00 02 f6 f6 04 e2",
    );
    payload.extend_from_slice(b"dimtab_ptr\0");
    payload.extend_from_slice(&[2, 0, 0, 0, 11, 12, 0xf6, 0, 0, 0xf6, 0xf6, 44, 0xe2]);
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data.clone());

    let segments = scan.features.definitions[0]
        .segments
        .as_ref()
        .expect("segtab");
    assert_eq!(segments.declared_count, 5);
    assert_eq!(segments.rows.ordinary().count(), 5);
    assert!(matches!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].kind,
        crate::feature::definitions::FeatureSegmentKind::Line(_)
    ));
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].point_ids(),
        [7, 8]
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].center_id,
        None
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].external_id,
        42
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[0].body,
        [2, 0, 0, 0, 7, 8, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2]
    );
    assert!(matches!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[1].kind,
        crate::feature::definitions::FeatureSegmentKind::Arc(_)
    ));
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[1].center_id,
        Some(10)
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[2].external_id,
        227
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[3].point_ids(),
        [11, 12]
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[3].external_id,
        0
    );
    assert!(matches!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[4].kind,
        crate::feature::definitions::FeatureSegmentKind::Point(_)
    ));
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[4].point_ids(),
        [13, 13]
    );
    assert_eq!(
        segments.rows.ordinary().cloned().collect::<Vec<_>>()[4].external_id,
        4
    );

    let result = crate::test_support::decode_prt(&data);
    let native_sketch = &result.ir().native.namespace_any("creo").unwrap().arenas()["sketches"][0];
    assert_eq!(
        crate::test_support::native_bytes(&native_sketch.fields().unwrap()["segments"][0]["body"]),
        [2, 0, 0, 0, 7, 8, 246, 0, 0, 246, 246, 42, 226]
    );
    let sketch = result
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id.as_str() == "creo:model:sketch#40")
        .expect("neutral unplaced sketch");
    assert!(
        matches!(&sketch.plane, SketchPlane::Placed(placement) if placement.resolved.is_none())
    );
    let fields = native_sketch.fields().unwrap();
    assert_eq!(fields["segments"][1]["radius_dimension_id"], 11);
    assert_eq!(fields["segments"][1]["secondary_radius_dimension_id"], 12);
    for (constraint, kind, entity) in [
        ("segtab-radius:43", "radius", 43),
        ("segtab-radius2:43", "radius2", 43),
        ("verhor:4", "verhor", 4),
    ] {
        let id = format!("creo:featdefs:sketch_constraint#40:{constraint}");
        let constraint = result
            .ir()
            .design
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.sketch == sketch.id && constraint.id.as_str() == id)
            .expect("native segment relation");
        let SketchRelation::Native {
            kind: stored,
            operands,
            ..
        } = &constraint.relation
        else {
            panic!("the relation must remain native: {constraint:#?}");
        };
        assert_eq!(stored.as_str(), format!("creo:segtab:{kind}"));
        let entity = format!("creo:featdefs:sketch_entity#40:{entity}");
        assert_eq!(
            operands,
            &[Operand::Entity(SketchEntityId::mint(entity).unwrap())]
        );
    }
}

#[test]
fn scan_retains_typed_special_segment_rows_in_native_sketch_records() {
    let mut payload =
        b"feat_defs_40\0segtab_ptr\0\xf8\x06\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2".to_vec();
    payload.extend_from_slice(&[10, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 20, 0xe2, 0xe3]);
    payload.extend_from_slice(&[1, 0, 0, 0, 0xf6, 1, 3, 0, 0, 0xf6, 0xf6, 21, 0xe2, 0xe3]);
    payload.extend_from_slice(&[47, 0, 0, 0, 0xf6, 1, 2, 0, 0, 1, 0xf6, 22, 0xe2, 0xe3]);
    payload.extend_from_slice(&[25, 0, 1, 0, 10, 11, 0xf6, 0, 0, 0xf6, 0xf6, 24, 0xe2, 0xe3]);
    payload.extend_from_slice(&[12, 0, 0, 0, 2, 3, 0xf6, 1, 0, 2, 0xf6, 25, 0xe2, 0xe3]);
    payload.extend_from_slice(&[47, 0, 0, 0, 0xf6, 1, 0, 0, 0, 1, 0xf6, 23, 0xe2]);
    payload.extend_from_slice(b"dimtab_ptr\0");
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data.clone());
    let segments = scan.features.definitions[0]
        .segments
        .as_ref()
        .expect("segtab");

    assert!(segments.is_complete());
    assert_eq!(segments.rows.circles().count(), 1);
    assert_eq!(segments.rows.points().count(), 1);
    assert_eq!(
        segments
            .rows
            .centered_lines()
            .map(|row| (row.external_id, row.center_id))
            .collect::<Vec<_>>(),
        vec![(22, 2), (23, 0)]
    );
    assert_eq!(segments.rows.reference_lines().count(), 1);
    assert_eq!(segments.rows.bounded_curves().count(), 1);
    assert!(segments.rows.opaque().next().is_none());

    let result = crate::test_support::decode_prt(&data);
    let sketch = &result.ir().native.namespace_any("creo").unwrap().arenas()["sketches"][0];
    assert_eq!(
        sketch.fields().unwrap()["circle_segments"][0]["external_id"],
        20
    );
    assert_eq!(
        sketch.fields().unwrap()["circle_segments"][0]["center_id"],
        2
    );
    assert_eq!(
        sketch.fields().unwrap()["circle_segments"][0]["radius_dimension_id"],
        1
    );
    assert_eq!(
        sketch.fields().unwrap()["point_segments"][0]["external_id"],
        21
    );
    assert_eq!(sketch.fields().unwrap()["point_segments"][0]["point_id"], 3);
    assert_eq!(
        sketch.fields().unwrap()["centered_line_segments"][0]["external_id"],
        22
    );
    assert_eq!(
        sketch.fields().unwrap()["centered_line_segments"][0]["center_id"],
        2
    );
    assert_eq!(
        sketch.fields().unwrap()["centered_line_segments"][1]["external_id"],
        23
    );
    assert_eq!(
        sketch.fields().unwrap()["centered_line_segments"][1]["center_id"],
        0
    );
    assert_eq!(
        sketch.fields().unwrap()["reference_line_segments"][0]["external_id"],
        24
    );
    assert_eq!(
        sketch.fields().unwrap()["reference_line_segments"][0]["point_ids"][0],
        10
    );
    assert_eq!(
        sketch.fields().unwrap()["reference_line_segments"][0]["point_ids"][1],
        11
    );
    assert_eq!(
        sketch.fields().unwrap()["bounded_curve_segments"][0]["external_id"],
        25
    );
    assert_eq!(
        sketch.fields().unwrap()["bounded_curve_segments"][0]["point_ids"][0],
        2
    );
    assert_eq!(
        sketch.fields().unwrap()["bounded_curve_segments"][0]["point_ids"][1],
        3
    );
    assert!(sketch.fields().unwrap()["opaque_segments"]
        .as_array()
        .is_some_and(Vec::is_empty));
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SEGMENT_ROW_COUNT.as_str()
        ),
        6
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_CIRCLE_SEGMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_POINT_SEGMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_CENTERED_LINE_SEGMENT_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_REFERENCE_LINE_SEGMENT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_BOUNDED_CURVE_SEGMENT_COUNT.as_str()
        ),
        1
    );
    assert!(!wire::coverage(&(coverage)).contains_key("decoded_feature_segment_count"));
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::RESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT.as_str()
        ) + wire::coverage_count(
            &(coverage),
            crate::coverage::UNRESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT.as_str()
        ),
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SEGMENT_ROW_COUNT.as_str()
        )
    );
}

#[test]
fn scan_solves_featdefs_trim_vertex_line_intersection() {
    fn variable_row(payload: &mut Vec<u8>, variable_type: u8, key: u8, value: f64) {
        payload.extend_from_slice(&[variable_type, key]);
        match value {
            0.0 => payload.push(0x18),
            1.0 => payload.push(0xe4),
            2.0 => payload.extend_from_slice(&[0x2d, 0, 0, 0, 0, 0, 0, 0]),
            _ => panic!("generated fixture uses defined scalar constants"),
        }
        payload.extend_from_slice(&[0x0f, 1, 0, key, 0xe2]);
    }

    let mut payload = b"feat_defs_40\0var_arr\0\xf8\x08\xf7\x01\xfb\xe2\xf1\xf7\x01\xe2".to_vec();
    for (point, u, v) in [(7, 0.0, 0.0), (8, 2.0, 2.0), (9, 0.0, 2.0), (10, 2.0, 0.0)] {
        variable_row(&mut payload, 1, point, u);
        variable_row(&mut payload, 2, point, v);
    }
    payload.extend_from_slice(b"\xffsegtab_ptr\0\xf8\x02\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2");
    payload.extend_from_slice(&[2, 0, 0, 0, 7, 8, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    payload.extend_from_slice(&[2, 0, 0, 0, 9, 10, 0xf6, 0, 0, 0xf6, 0xf6, 43, 0xe2, 0xe3]);
    payload.extend_from_slice(b"ent_tab\0\xe3entry_ptr(entity_entry)\0schema\xf2\xf7\x01\xe3");
    payload.extend_from_slice(&[42, 0, 100, 101, 0xf6, 0, 0xe3]);
    payload.extend_from_slice(&[43, 0, 100, 102, 0xf6, 0, 0xe3]);
    payload.extend_from_slice(b"vert_tab\0chains\0\xf8\x01\xf7\x80\xa2\xfb\xe2");
    payload.extend_from_slice(b"\xf3\xf7\x80\xa2\xe2\x01\xf8\x01\xf7\x80\xa3\xfb\xe3\xf7\x80\xa4");
    payload.extend_from_slice(&[42, 43, 100, 0]);

    let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));
    let vertex = &scan.features.definitions[0]
        .trim_vertices
        .as_ref()
        .expect("vert_tab")
        .rows[0];
    assert_eq!(vertex.vertex_id, 100);
    assert_eq!(vertex.entities, vec![42, 43]);
}

#[test]
fn a_relation_row_can_state_a_negative_sign_and_no_dimension() {
    let payload = b"feat_defs_40\0relat_ptr\0\xf4\x04\xf8\x04\xf7\x6a\xfb\xe2\
        \xe0\x01id\0\x33\xe0\x01used\0\x00\
        \xe0\x01a\0\xf8\x04\x00\xe6\xe0\x01b\0\xf8\x04\x00\xe6\
        \xe0\x02c\0\xf8\x04\x0f\xe6\xe0\x01sign\0\x01\
        \xe0\x01idim\0\x02\xe0\x01type\0\x0e\xf1\xf7\x6a\xe2\
        \x34\x00\x05\x01\xf6\xe4\x00\xe6\x0f\x10\x0f\xe4\xf6\x04\x00\xe2\
        \x35\x01\x07\x29\x32\xf6\x00\xe6\x0f\x10\x0f\xe4\x00\xf6\x00\xe2\
        \x36\x01\x07\x29\x32\xf6\x00\xe6\x0f\x10\x0f\xe4\x01\x2a\x03\xe2"
        .to_vec();
    let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));
    let relations = scan.features.definitions[0]
        .relations
        .as_ref()
        .expect("relat_ptr");
    assert_eq!(
        relations
            .rows
            .iter()
            .map(|row| (
                row.relation_id,
                row.sign,
                row.dimension_id,
                row.relation_type
            ))
            .collect::<Vec<_>>(),
        [
            (51, 1, Some(2), 14),
            (52, -1, Some(4), 0),
            (53, 0, None, 0),
            (54, 1, Some(42), 3)
        ]
    );
}

#[test]
fn scan_decodes_counted_featdefs_constraint_relations() {
    let mut payload = b"feat_defs_40\0relat_ptr\0\xf4\x04\xf8\x03\xf7\x6a\xfb\xe2\
        \xe0\x01id\0\x33\xe0\x01used\0\x00\
        \xe0\x01a\0\xf8\x04\x00\xe6\xe0\x01b\0\xf8\x04\x00\xe6\
        \xe0\x02c\0\xf8\x04\x0f\xe6\xe0\x01sign\0\x01\
        \xe0\x01idim\0\x02\xe0\x01type\0\x0e\xf1\xf7\x6a\xe2\
        \x34\x00\x05\x01\xf6\xe4\x00\xe6\x0f\x10\x0f\xe4\x00\x00\x00\xe2\
        \x35\x01\x07\x29\x32\xf6\x00\xe6\x0f\x10\x0f\xe4\x01\x2a\x03\xe2"
        .to_vec();
    payload.extend_from_slice(
        b"skamp_ptr\0\xf3\xf8\x01\xf7\x6b\xfb\xe2\
          \xe0\x01id\0\x05\xe0\x01type\0\x02\xe0\x01flags\0\x03\
          \xe0\x01status\0\x04\xe0\x00items\0\xf8\x01\xf7\x6c\xfb\xe2\
          \xe0\x01ent_id\0\x2a\xe0\x01sense\0\x01\xf1\xf7\x6c\xe2\
          \xf3\xf7\x6b\xe2\
          triples_ptr\0\xf4\x04\xf8\x02\xf7\x6d\xfb\xe2\
          \xe0\x01rel_id\0\x07\xe0\x01eqn_id\0\x08\xe0\x01skamp_id\0\x05\
          \xf1\xf7\x6d\xe2\xf6\x09\x05\xe2",
    );
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data.clone());

    let relations = scan.features.definitions[0]
        .relations
        .as_ref()
        .expect("relat_ptr");
    assert_eq!(relations.declared_count, 3);
    assert_eq!(relations.entity_ref, Some(106));
    assert_eq!(relations.rows.len(), 3);
    assert_eq!(relations.rows[0].bound_radius(), Some(0));
    assert_eq!(relations.rows[0].relation_id, 51);
    assert_eq!(relations.rows[0].dimension_id, Some(2));
    assert_eq!(relations.rows[1].relation_id, 52);
    assert_eq!(relations.rows[1].used, 0);
    assert_eq!(
        relations.rows[1].operands,
        [0x05, 0x01, 0xf6, 0xe4, 0x00, 0xe6, 0x0f, 0x10, 0x0f, 0xe4]
    );
    assert_eq!(
        relations.rows[1].operand_vectors,
        Some([
            [Some(5), Some(1), None, Some(1)],
            [Some(0), Some(0), Some(0), Some(0)],
            [Some(15), Some(16), Some(15), Some(1)],
        ])
    );
    assert_eq!(relations.rows[1].sign, 0);
    assert_eq!(relations.rows[1].dimension_id, Some(0));
    assert_eq!(relations.rows[1].relation_type, 0);
    assert_eq!(relations.rows[2].relation_id, 53);
    assert_eq!(relations.rows[2].used, 1);
    assert_eq!(relations.rows[2].dimension_id, Some(42));
    assert_eq!(relations.rows[2].relation_type, 3);
    assert_eq!(relations.skamps().len(), 1);
    assert_eq!(relations.skamps()[0].id, 5);
    assert_eq!(relations.skamps()[0].kind, 2);
    assert_eq!(relations.skamps()[0].items[0].entity_id, 42);
    assert_eq!(relations.skamps()[0].items[0].sense, 1);
    let skamp_header = relations
        .skamps
        .as_ref()
        .expect("skamp table")
        .header()
        .expect("skamp header");
    assert_eq!(skamp_header.declared_count, 1);
    assert_eq!(skamp_header.entity_ref, 107);
    assert!(relations.offset < skamp_header.offset);
    assert!(skamp_header.offset <= relations.skamps()[0].offset);
    assert_eq!(relations.triples().len(), 2);
    assert_eq!(relations.triples()[0].relation_id, Some(7));
    assert_eq!(relations.triples()[0].equation_id, Some(8));
    assert_eq!(relations.triples()[0].skamp_id, Some(5));
    assert_eq!(relations.triples()[1].relation_id, None);
    assert_eq!(relations.triples()[1].equation_id, Some(9));
    let triples_header = relations
        .triples
        .as_ref()
        .expect("triples table")
        .header()
        .expect("triples header");
    assert_eq!(triples_header.declared_count, 2);
    assert_eq!(triples_header.entity_ref, 109);
    assert!(skamp_header.offset < triples_header.offset);
    assert!(triples_header.offset <= relations.triples()[0].offset);

    let result = crate::test_support::decode_prt(&data);
    let sketch_fields = result.ir().native.namespace_any("creo").unwrap().arenas()["sketches"][0]
        .fields()
        .unwrap();
    let headers = sketch_fields["table_headers"]
        .as_array()
        .expect("table headers");
    let solver = headers
        .iter()
        .find(|header| header["kind"] == "solver_incidences")
        .expect("solver-incidence header");
    assert_eq!(solver["declared_count"], 1);
    assert_eq!(solver["entity_ref"], 107);
    assert_eq!(solver["row_count"], 1);
    let triples = headers
        .iter()
        .find(|header| header["kind"] == "relation_triples")
        .expect("relation-triple header");
    assert_eq!(triples["declared_count"], 2);
    assert_eq!(triples["entity_ref"], 109);
    assert_eq!(triples["row_count"], 2);
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_RELATION_COUNT.as_str()
        ),
        3
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_RELATION_ROW_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MALFORMED_FEATURE_RELATION_TABLE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SKAMP_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_SKAMP_ROW_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_RELATION_TRIPLE_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_RELATION_TRIPLE_ROW_COUNT.as_str()
        ),
        0
    );
}

fn single_section_frame(payload: Vec<u8>) -> crate::feature::definitions::FeatureParameterFrame {
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data);
    let [definition] = scan.features.definitions.as_slice() else {
        panic!("one bounded feature definition");
    };
    let [frame] = definition.parameter_frames.as_slice() else {
        panic!("one section-location frame");
    };
    frame.clone()
}

#[test]
fn compact_left_handed_rotation_section_location_states_no_frame() {
    let definition = b"feat_defs_40\0local_sys\0\xf9\x04\x03\x0f\x18\xe6\x0f\x18\x0f\x18\xe6\xe0\x00rigid_data\0\xf6".to_vec();
    let frame = single_section_frame(definition);
    assert_eq!(frame.decoded_values, None);
}
