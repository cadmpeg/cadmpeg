// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::test_b2::append_b2_frame;
use crate::wire::bytes::AllocationReferenceEncoding;
use crate::wire::records::consolidated_records;

fn backward(distance: usize) -> u8 {
    u8::try_from(4 * distance + 1).expect("short reference")
}
fn strip(lower: f64, upper_error: f64) -> Vec<u8> {
    strip_with_chart(lower, upper_error, [0.0, 1.0], 0x1d)
}
fn strip_with_chart(lower: f64, upper_error: f64, u: [f64; 2], left_control: u8) -> Vec<u8> {
    let upper = lower + 3.0;
    let mut bytes = Vec::new();
    let mut cylinder = vec![0; 24];
    cylinder.push(0x2e);
    for value in [1.0_f64, 1.0, 3.0, u[0], u[1], lower, upper] {
        cylinder.extend(value.to_le_bytes());
    }
    cylinder.push(7);
    append_b2_frame(&mut bytes, 0x28, &cylinder);
    for _ in 0..4 {
        append_b2_frame(&mut bytes, 0x5d, &[1]);
    }
    append_b2_frame(&mut bytes, 0x5f, &[0x82, backward(5), 3, 3]);
    let mut owner = vec![0x89];
    for i in 0..4 {
        owner.extend([4 * (2 * i) + 3, 4 * (2 * i + 1) + 3]);
    }
    owner.extend([backward(6), 0x84, 0x41, 0, 0, 1]);
    append_b2_frame(&mut bytes, 0x62, &owner);
    for i in 0..4 {
        let mut line = vec![5];
        match i {
            0 => {
                line.push(0x12);
                line.extend(0.0_f64.to_le_bytes());
                line.extend(1.0_f64.to_le_bytes());
            }
            1 => {
                line.push(0x0d);
                line.extend(1.0_f64.to_le_bytes());
            }
            2 => {
                line.push(0);
                for value in [0.0, 1.0, 1.0, upper + upper_error, -1.0, 0.0] {
                    line.extend(value.to_le_bytes());
                }
            }
            _ => {
                line.push(left_control);
                if left_control == 0x11 {
                    line.extend(lower.to_le_bytes());
                    line.extend(upper.to_le_bytes());
                }
            }
        }
        append_b2_frame(&mut bytes, 0x18, &line);
        let edge = 8 + 2 * i;
        append_b2_frame(
            &mut bytes,
            0x5e,
            &[
                5,
                backward(edge - (1 + i)),
                backward(edge - (1 + (i + 1) % 4)),
                1,
                1,
                1,
            ],
        );
    }
    bytes
}
fn decode_strip(bytes: &[u8], run: impl FnOnce(Option<DecodedFace<'_>>)) {
    decode_strip_with_notes(bytes, |face, _| run(face));
}
fn decode_strip_with_notes(
    bytes: &[u8],
    run: impl FnOnce(Option<DecodedFace<'_>>, Vec<cadmpeg_ir::report::loss::LossNote>),
) {
    let records = consolidated_records(bytes);
    assert_eq!(records.len(), 15);
    let source = Source {
        referenced_tensors: std::cell::RefCell::default(),
        bytes,
        records: &records,
        tensors: &BTreeMap::new(),
        physical: Some,
        rolling: RollingSupports::default(),
        resolve: |index: usize, reference: AllocationReference| {
            let value = usize::try_from(reference.value).ok()?;
            match reference.encoding {
                AllocationReferenceEncoding::OwnedChild => index.checked_add(1)?.checked_add(value),
                AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                _ => None,
            }
        },
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut notes = LaneRefusals::new();
    let face = source.decode(
        &ir,
        5,
        Member {
            body: (0, 0),
            forward: true,
        },
        &carriers,
        &mut notes,
    );
    run(face, notes.take_notes());
}
#[test]
fn omitted_cylinder_coordinates_reach_a_face_with_nonzero_lower_limit() {
    for lower in [0.0, 2.0, -2.0] {
        let bytes = strip(lower, 0.0);
        let records = consolidated_records(&bytes);
        let vertex_ids: Vec<_> = records[1..5]
            .iter()
            .map(crate::wire::records::ConsolidatedRecord::byte_offset)
            .collect();
        decode_strip(&bytes, |face| {
            let face = face.expect("closed cylinder strip");
            let upper = lower + 3.0;
            let angle = 1.0 / 3.0;
            let corners = [[0.0, lower], [angle, lower], [angle, upper], [0.0, upper]];
            let expected: BTreeMap<_, _> = vertex_ids
                .iter()
                .copied()
                .zip(corners.map(|uv| face.carrier.evaluate(uv).expect("explicit corner")))
                .collect();
            let patch = face.patch(None).expect("bounded cylinder face");
            assert_eq!(patch.sides.len(), 4);
            for side in &patch.sides {
                for (vertex, point) in side.vertices {
                    assert!(
                        point.distance(expected[&vertex]) <= GAP_MM,
                        "lower={lower} vertex={vertex} actual={point:?} expected={:?}",
                        expected[&vertex]
                    );
                }
            }
            let (ir, _) = transfer(patch);
            assert_eq!(ir.geometry.faces.len(), 1);
        });
    }
}
fn replace_trim(bytes: &mut Vec<u8>, index: usize, payload: &[u8]) {
    let records = consolidated_records(bytes);
    let range = records[index].range().expect("trim frame");
    let mut replacement = Vec::new();
    append_b2_frame(&mut replacement, 0x18, payload);
    bytes.splice(range, replacement);
}

#[test]
fn cylinder_ring_with_a_short_side_keeps_the_ring_for_joint_validation() {
    let mut bytes = strip(2.0, 0.0);
    let mut line = vec![5, 0x01];
    for value in [1.0_f64, 2.0, 4.998] {
        line.extend(value.to_le_bytes());
    }
    replace_trim(&mut bytes, 9, &line);
    decode_strip(&bytes, |face| {
        let face = face.expect("decoded ring with a short axial side");
        assert_eq!(face.outer.trims[1].uv(1.0), Some([1.0, 4.998]));
        let patch = face.patch(None).expect("unambiguous cylinder ring");
        let expected = face
            .carrier
            .evaluate([1.0 / 3.0, 5.0])
            .expect("upper corner");
        assert!(patch
            .sides
            .iter()
            .flat_map(|side| side.vertices)
            .any(|(_, point)| point.distance(expected) <= GAP_MM));
        let (ir, _) = transfer(patch);
        assert_eq!(ir.geometry.faces.len(), 1);
    });
}

#[test]
fn tail_three_cylinder_domain_admits_trims_inside_full_turn_and_rejects_outside() {
    let radius = 1.0_f64;
    let range_origin = 0.5_f64;
    let mut full = vec![0; 24];
    full.push(0x2e);
    for value in [1.0_f64, 1.0, radius, 1.0, 2.0, 0.0, 3.0] {
        full.extend(value.to_le_bytes());
    }
    full.push(3);
    full.extend(range_origin.to_le_bytes());
    let chart = CylinderChart::read(&full).expect("tail-03 cylinder chart");
    let expected_upper = range_origin + std::f64::consts::TAU * radius;
    let domain = chart.u_domain.expect("full-turn domain");
    assert_eq!(domain.lower(), range_origin);
    assert_eq!(domain.upper(), expected_upper);
    let carrier = Carrier::Cylinder(chart);
    // Inside [range_origin, range_origin + TAU * r] but outside stored [u0, u1] = [1.0, 2.0].
    assert!(clamp_chart(&carrier, [0.6, 1.0]).is_some());
    assert!(clamp_chart(&carrier, [3.5, 1.0]).is_some());
    // Outside [range_origin, range_origin + TAU * r].
    assert!(clamp_chart(&carrier, [range_origin - 0.1, 1.0]).is_none());
    assert!(clamp_chart(&carrier, [expected_upper + 0.1, 1.0]).is_none());
}
