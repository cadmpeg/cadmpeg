// SPDX-License-Identifier: Apache-2.0
//! Compact sketch constraint transfer (`catia.md` §7.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_test_support::EditableDecodeResult;

use super::{design_findings, entity, field_packet, has_loss, line_packet, point_packet};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::part;

fn compact_ref(entity_id: u8) -> [u8; 2] {
    [0x81, 0x80 + entity_id]
}

fn constraint_payload(refs: &[u8], kind: u32) -> Vec<u8> {
    let mut payload = vec![0x97];
    // Payload byte `81` is a reference tag, so a count of one uses the
    // escaped atom.
    if refs.len() == 1 {
        payload.push(0x80);
        payload.extend(1u32.to_le_bytes());
    } else {
        payload.push(0x80 + u8::try_from(refs.len()).expect("fixture operand count"));
    }
    for entity_id in refs {
        payload.extend(compact_ref(*entity_id));
    }
    let mut blob = vec![0; 46];
    blob[22..25].copy_from_slice(&[0x05, 0x00, 0x09]);
    blob[25..29].copy_from_slice(&kind.to_le_bytes());
    payload.push(0xe5);
    payload.extend(46u32.to_le_bytes());
    payload.extend(blob);
    payload.push(0xfe);
    payload
}

fn line_packet_dir(du: u8, dv: u8) -> Vec<u8> {
    vec![
        0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81, 0xe8, 0xe8, du, dv, 0xe8, 0xe7, 0xe7, 0xfe,
    ]
}

fn line_packet_at(u: u8, v: u8, du: u8, dv: u8) -> Vec<u8> {
    vec![
        0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81, u, v, du, dv, 0xe8, 0xe7, 0xe7, 0xfe,
    ]
}

fn valued(
    entity_id: u32,
    tag: u8,
    payload: Vec<u8>,
    value: Vec<u8>,
) -> crate::test_support::test_feature_tree::ValuedEntity {
    crate::test_support::test_feature_tree::ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x08, tag, tag],
        payload,
        value,
    }
}

fn decode_compact_constraints(
    extra_catalog: &[&str],
    extra: Vec<crate::test_support::test_feature_tree::ValuedEntity>,
    roster: &[u8],
) -> EditableDecodeResult {
    use crate::test_support::test_feature_tree::{
        stream_with_catalog_values, ValuedEntity, CATALOG, SKETCH,
    };

    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Sketch"]);
    catalog.extend(extra_catalog);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
        })
        .collect::<Vec<_>>();
    let mut payload = Vec::new();
    for entity_id in roster {
        payload.extend(compact_ref(*entity_id));
    }
    payload.push(0xfe);
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = payload;
    records.extend(extra);
    super::decode(
        outer_container_catpart(&stream_with_catalog_values(&records, &catalog)).0,
        &DecodeOptions::default(),
    )
}

/// Type 49 with a transferred line and the vertical axis transfers one
/// vertical constraint of that line (§7.3).
#[test]
fn a_compact_vertical_constraint_transfers_with_its_line() {
    let result = decode_compact_constraints(
        &["2DLine", "2DAxis_VDirection", "ConstraintDYS"],
        vec![
            valued(
                9,
                0x45,
                vec![0xfe],
                field_packet(line_packet_dir(0xe8, 0xe7)),
            ),
            valued(10, 0x46, vec![0xfe], Vec::new()),
            valued(11, 0x47, constraint_payload(&[9, 10], 49), Vec::new()),
        ],
        &[9, 10, 11],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    let SketchRelation::Vertical { a, b } = &constraint.relation else {
        panic!("a vertical relation");
    };
    assert!(b.is_none());
    let cadmpeg_ir::design::ops::sketch::Operand::Entity(line) = a else {
        panic!("the transferred line");
    };
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.id == *line));
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignSketchConstraintsUnstated,
        sketch.id.as_str()
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 50 with one transferred line transfers one horizontal constraint
/// of that line (§7.3).
#[test]
fn a_compact_horizontal_constraint_transfers_with_its_line() {
    let result = decode_compact_constraints(
        &["2DLine", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(line_packet())),
            valued(10, 0x46, constraint_payload(&[9], 50), Vec::new()),
        ],
        &[9, 10],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(matches!(
        constraint.relation,
        SketchRelation::Horizontal { b: None, .. }
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 46 with two transferred lines transfers one parallel constraint
/// of those lines (§7.3).
#[test]
fn a_compact_parallel_constraint_transfers_with_its_lines() {
    let result = decode_compact_constraints(
        &["2DLine", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(line_packet())),
            valued(
                10,
                0x45,
                vec![0xfe],
                field_packet(line_packet_at(0xe8, 0xe7, 0xe7, 0xe8)),
            ),
            valued(11, 0x46, constraint_payload(&[9, 10], 46), Vec::new()),
        ],
        &[9, 10, 11],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(matches!(
        constraint.relation,
        SketchRelation::Parallel { .. }
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// A compact constraint whose operands do not close stays native, and the
/// sketch reports the unstated-constraint loss (§7.3).
#[test]
fn a_compact_constraint_without_a_closed_operand_stays_unstated() {
    let result = decode_compact_constraints(
        &["2DPoint", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(point_packet(1.0, 2.0))),
            valued(10, 0x46, constraint_payload(&[9], 50), Vec::new()),
        ],
        &[9, 10],
    );
    let ir = result.ir();
    assert!(ir.design.sketch_constraints.is_empty());
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSketchConstraintsUnstated,
        sketch.id.as_str()
    ));
}
