// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::{line_proxy_body, ref_plane_body};

fn plane(word: u32, name: &str) -> Vec<u8> {
    ref_plane_body(word, name, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
}

fn reference_plane_relation(body: Vec<u8>) -> DecodeResult {
    let mut placed = OccurrenceSpec::at_identity(FIRST, 10);
    placed.state = 4;
    decode_with_picks(
        &[placed],
        &[31],
        &[
            RelationSpec::Planar {
                id: 31,
                operands: [FIRST, 0],
                picks: PICKS,
                offset: 0.0,
                flags: 0x3002,
                dimension: 50,
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: crate::test_support::plane_pick_bytes([0.0; 3], [0.0, 0.0, -1.0])[8..]
                    .to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 16,
                bytes: body,
            },
        ],
    )
}

#[test]
fn reference_plane_structure_accepts_known_and_unknown_words() {
    for (word, assumed) in [(0x4101, 0), (0x4001, 0), (0x4000, 0), (0x5723, 1)] {
        let result = reference_plane_relation(plane(word, "Datum"));
        let found = joints(&result);
        assert_eq!(found.len(), 1);
        assert!(matches!(
            found[0].kind,
            JointKind::Coincident { offset: None }
        ));
        assert_eq!(found[0].alignment, Some(Alignment::Opposed));
        assert_eq!(count(&result, "assembly.ref-plane-word-assumed"), assumed);
        assert_eq!(count(&result, "assembly.ref-plane-pick-assumed"), 0);
        assert_eq!(count(&result, "assembly.relation-not-typed"), 0);
        let record = &records(&result)[0];
        assert_eq!(record["operands"][1]["reference"], 0);
        assert_eq!(record["operands"][1]["pick"], PICKS[1]);
        assert_eq!(
            record["operands"][1]["plane"]["normal"],
            cadmpeg_core::json!([0.0, 0.0, 1.0])
        );
    }
}

#[test]
fn reference_plane_structure_checks_count_header_and_orthogonal_unit_axes() {
    for word in [0x4101, 0x4001, 0x4000, 0x5723] {
        let mut bad_header = plane(word, "Datum");
        bad_header[18] = 0;
        let mut bad_count = plane(word, "Datum");
        bad_count[4..8].copy_from_slice(&600_u32.to_le_bytes());
        let mut truncated = plane(word, "Datum");
        truncated.truncate(50);
        let bad_normal = ref_plane_body(word, "Datum", [0.0; 3], [0.0, 0.0, 2.0], [1.0, 0.0, 0.0]);
        let bad_x = ref_plane_body(word, "Datum", [0.0; 3], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        for body in [
            bad_header,
            bad_count,
            truncated,
            bad_normal,
            bad_x,
            plane(word, &"X".repeat(257)),
        ] {
            let result = reference_plane_relation(body);
            assert!(joints(&result).is_empty());
            assert_eq!(records(&result).len(), 1);
            assert_eq!(count(&result, "assembly.ref-plane-pick-assumed"), 1);
            assert_eq!(count(&result, "assembly.ref-plane-word-assumed"), 0);
            assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
        }
        assert_eq!(
            joints(&reference_plane_relation(plane(word, &"X".repeat(256)))).len(),
            1
        );
    }
}

fn line_relation(
    plane_first: bool,
    shift: f64,
    flags: u32,
    offset: f64,
    state: u32,
    body: Vec<u8>,
) -> DecodeResult {
    let mut placed = OccurrenceSpec::at_identity(FIRST, 10);
    placed.state = 4;
    placed.rotation = [0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0];
    placed.translation = [0.1 + shift, 0.0, 0.0];
    let operands = if plane_first { [FIRST, 0] } else { [0, FIRST] };
    let picks = if plane_first {
        PICKS
    } else {
        [PICKS[1], PICKS[0]]
    };
    decode_with_picks(
        &[placed],
        &[31],
        &[
            RelationSpec::Patched {
                spec: Box::new(RelationSpec::Planar {
                    id: 31,
                    operands,
                    picks,
                    offset,
                    flags,
                    dimension: 50,
                }),
                at: 40,
                bytes: state.to_le_bytes().to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: crate::test_support::plane_pick_bytes([0.0; 3], [0.0, 0.0, 1.0])[8..]
                    .to_vec(),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 17,
                bytes: body,
            },
        ],
    )
}

fn line(prefix: usize, kind: u8, direction: [f64; 3]) -> Vec<u8> {
    line_proxy_body(prefix, kind, [0.1, 0.0, 0.0], direction, 0.05)
}

#[test]
fn plane_on_assembly_line_uses_placed_plane_and_preserves_operand_order() {
    for plane_first in [true, false] {
        for prefix in [75, 23] {
            for flags in [0x3000, 0x3002] {
                let result = line_relation(
                    plane_first,
                    0.0,
                    flags,
                    0.0,
                    1,
                    line(prefix, 3, [0.0, 1.0, 0.0]),
                );
                let found = joints(&result);
                assert_eq!(found.len(), 1);
                let joint = found[0];
                assert!(matches!(joint.kind, JointKind::Coincident { offset: None }));
                assert_eq!(joint.alignment, None);
                let plane_index = usize::from(!plane_first);
                let JointConnector::Plane(plane) = &joint.connectors[plane_index] else {
                    panic!("expected plane");
                };
                assert_eq!(plane.resolved.as_ref().unwrap().normal.as_raw().z, 1.0);
                let JointConnector::Axis(axis) = &joint.connectors[1 - plane_index] else {
                    panic!("expected axis");
                };
                let resolved = axis.resolved.as_ref().unwrap();
                assert!((resolved.origin.get().x - 100.0).abs() < EPS_VALUE);
                assert_eq!(resolved.direction.as_raw().y, 1.0);
                let cadmpeg_ir::design::construction::InputReference::Picks(selection) =
                    axis.inputs[0].reference.as_ref().unwrap()
                else {
                    panic!("expected axis selection");
                };
                let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
                    panic!("expected named axis pick");
                };
                let picked = picks.iter().next().unwrap();
                assert!(matches!(
                    picked.target,
                    cadmpeg_ir::design::selection::PickTarget::Native { within: None }
                ));
                assert!(picked.context.is_none());
                let records = records(&result);
                assert_eq!(records.len(), 1);
                let operand = &records[0]["operands"][1 - plane_index];
                assert_eq!(operand["reference"], 0);
                assert_eq!(operand["pick"], PICKS[1]);
                assert_eq!(
                    operand["line"]["start"],
                    cadmpeg_core::json!({"x": 100.0, "y": 0.0, "z": 0.0})
                );
                assert_eq!(
                    operand["line"]["direction"],
                    cadmpeg_core::json!({"x": 0.0, "y": 1.0, "z": 0.0})
                );
                assert_eq!(operand["line"]["length"], 50.0);
                assert_eq!(count(&result, "assembly.relation-unread"), 0);
                assert_eq!(count(&result, "assembly.relation-not-typed"), 0);
                let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
                assert!(
                    !report
                        .findings
                        .iter()
                        .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
                    "{:?}",
                    report.findings
                );
            }
        }
    }
}

#[test]
fn plane_on_line_refusals_keep_both_native_operands() {
    for plane_first in [true, false] {
        for (shift, flags, offset, state, kind, direction, readable) in [
            (0.001, 0x3000, 0.0, 1, 3, [0.0, 1.0, 0.0], true),
            (0.0, 0x3000, 0.001, 1, 3, [0.0, 1.0, 0.0], true),
            (0.0, 0x3000, -0.001, 1, 3, [0.0, 1.0, 0.0], true),
            (0.0, 0x3004, 0.0, 1, 3, [0.0, 1.0, 0.0], true),
            (0.0, 0x3000, 0.0, 0x80000200, 3, [0.0, 1.0, 0.0], true),
            (0.0, 0x3000, 0.0, 1, 14, [0.0, 1.0, 0.0], false),
            (0.0, 0x3000, 0.0, 1, 3, [1.0, 0.0, 0.0], true),
            (0.0, 0x3000, 0.0, 1, 3, [0.0, 2.0, 0.0], false),
        ] {
            let result = line_relation(
                plane_first,
                shift,
                flags,
                offset,
                state,
                line(75, kind, direction),
            );
            assert!(joints(&result).is_empty());
            let records = records(&result);
            assert_eq!(records.len(), 1);
            let plane_index = usize::from(!plane_first);
            assert_eq!(records[0]["operands"][plane_index]["reference"], FIRST);
            assert_eq!(records[0]["offset"], offset * 1000.0);
            assert_eq!(records[0]["flags"], flags);
            assert_eq!(records[0]["suppressed"], state == 0x80000200);
            let line_operand = &records[0]["operands"][1 - plane_index];
            assert_eq!(line_operand["reference"], 0);
            assert_eq!(line_operand["pick"], PICKS[1]);
            assert_eq!(line_operand.get("line").is_some(), readable);
            assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
            assert_eq!(count(&result, "assembly.relation-unread"), 0);
        }
        let mut body = line(75, 3, [0.0, 1.0, 0.0]);
        body.truncate(120);
        let result = line_relation(plane_first, 0.0, 0x3000, 0.0, 1, body);
        assert!(joints(&result).is_empty());
        assert_eq!(records(&result).len(), 1);
        assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
    }
}

#[test]
fn plane_on_line_proof_uses_planar_distance_and_angle_tolerances() {
    for (shift, angle, typed) in [
        (0.0000005, 0.0_f64, true),
        (0.000002, 0.0, false),
        (0.0, 0.005, true),
        (0.0, 0.03, false),
    ] {
        let (sine, cosine) = angle.sin_cos();
        let result = line_relation(
            true,
            shift,
            0x3000,
            0.0,
            1,
            line(75, 3, [sine, cosine, 0.0]),
        );
        assert_eq!(joints(&result).len(), usize::from(typed));
        assert_eq!(records(&result).len(), 1);
        assert_eq!(
            count(&result, "assembly.relation-not-typed"),
            usize::from(!typed)
        );
    }
}

#[test]
fn an_unreadable_plane_keeps_the_assembly_line_and_relation() {
    let mut placed = OccurrenceSpec::at_identity(FIRST, 10);
    placed.state = 4;
    let result = decode_with_picks(
        &[placed],
        &[31],
        &[
            RelationSpec::Planar {
                id: 31,
                operands: [FIRST, 0],
                picks: PICKS,
                offset: 0.0,
                flags: 0x3000,
                dimension: 50,
            },
            RelationSpec::Raw {
                id: PICKS[0],
                form: 9,
                bytes: Vec::new(),
            },
            RelationSpec::Raw {
                id: PICKS[1],
                form: 17,
                bytes: line(75, 3, [0.0, 1.0, 0.0]),
            },
        ],
    );
    assert!(joints(&result).is_empty());
    let records = records(&result);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["operands"][0]["pick"], PICKS[0]);
    assert_eq!(records[0]["operands"][1]["line"]["length"], 50.0);
    assert_eq!(count(&result, "assembly.relation-not-typed"), 1);
    assert_eq!(count(&result, "assembly.relation-unread"), 0);
}

#[test]
fn assembly_proxy_acceptance_is_limited_to_full_planar_zero_reference_operands() {
    let mut first = OccurrenceSpec::at_identity(FIRST, 10);
    first.state = 4;
    let mut second = OccurrenceSpec::at_identity(SECOND, 11);
    second.state = 4;
    let placed = [first, second];
    for relation in [
        RelationSpec::Axial {
            id: 31,
            operands: [FIRST, 0],
            picks: PICKS,
            flags: 0x3000,
            offset: 0.0,
        },
        RelationSpec::Tangent {
            id: 31,
            operands: [FIRST, 0],
            picks: PICKS,
            flags: 0x3000,
            dimension: 50,
        },
        RelationSpec::Gear {
            id: 31,
            operands: [FIRST, 0],
            picks: PICKS,
            values: [1.0, 2.0],
            flags: 0x3000,
        },
        RelationSpec::Short {
            spec: Box::new(RelationSpec::Planar {
                id: 31,
                operands: [FIRST, 0],
                picks: PICKS,
                flags: 0x3000,
                offset: 0.0,
                dimension: 50,
            }),
            len: 40,
        },
        RelationSpec::Planar {
            id: 31,
            operands: [FIRST, SECOND],
            picks: PICKS,
            flags: 0x3000,
            offset: 0.0,
            dimension: 50,
        },
    ] {
        let bytes = assembly_document_with_relations(
            &placed,
            &sites(),
            &[31],
            &[
                relation,
                RelationSpec::Raw {
                    id: PICKS[0],
                    form: 9,
                    bytes: crate::test_support::plane_pick_bytes([0.0; 3], [0.0, 0.0, 1.0])[8..]
                        .to_vec(),
                },
                RelationSpec::Raw {
                    id: PICKS[1],
                    form: 17,
                    bytes: line(75, 3, [0.0, 1.0, 0.0]),
                },
            ],
            &[],
        );
        let result = crate::test_support::decode(bytes);
        assert!(records(&result).is_empty());
        assert!(joints(&result).is_empty());
        assert_eq!(count(&result, "assembly.relation-unread"), 1);
    }
}
