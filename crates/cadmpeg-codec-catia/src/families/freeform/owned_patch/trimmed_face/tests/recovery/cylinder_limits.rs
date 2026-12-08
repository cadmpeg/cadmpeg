// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::wire::bytes::AllocationReferenceEncoding;
use crate::wire::records::consolidated_records;

fn frame(bytes: &mut Vec<u8>, class: u8, data: &[u8]) {
    bytes.extend([
        0xb2,
        3,
        class,
        u8::try_from(data.len()).expect("short frame"),
        5,
    ]);
    bytes.extend(data);
}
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
    frame(&mut bytes, 0x28, &cylinder);
    for _ in 0..4 {
        frame(&mut bytes, 0x5d, &[1]);
    }
    frame(&mut bytes, 0x5f, &[0x82, backward(5), 3, 3]);
    let mut owner = vec![0x89];
    for i in 0..4 {
        owner.extend([4 * (2 * i) + 3, 4 * (2 * i + 1) + 3]);
    }
    owner.extend([backward(6), 0x84, 0x41, 0, 0, 1]);
    frame(&mut bytes, 0x62, &owner);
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
        frame(&mut bytes, 0x18, &line);
        let edge = 8 + 2 * i;
        frame(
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
    let records = consolidated_records(bytes);
    assert_eq!(records.len(), 15);
    let source = Source {
        bytes,
        records: &records,
        tensors: &BTreeMap::new(),
        physical: Some,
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
    run(source.decode(
        &ir,
        5,
        Member {
            body: (0, 0),
            forward: true,
        },
        &carriers,
        &mut notes,
    ));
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
            // Native cylinder pcurves store circumferential arc length, not radians.
            let angle = 1.0 / 3.0;
            let corners = [[0.0, lower], [angle, lower], [angle, upper], [0.0, upper]];
            let expected: BTreeMap<_, _> = vertex_ids
                .iter()
                .copied()
                .zip(corners.map(|uv| face.carrier.evaluate(uv).expect("explicit corner")))
                .collect();
            let patch = face
                .patch(&CadIr::empty(), None)
                .expect("bounded cylinder face");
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
#[test]
fn omitted_cylinder_coordinates_reject_a_contradictory_upper_trim() {
    let bytes = strip(2.0, 0.2);
    decode_strip(&bytes, |face| assert!(face.is_none()));
}

#[test]
fn implicit_cylinder_line_retains_the_zero_origin_selected_by_its_ring() {
    let bytes = strip_with_chart(0.0, 0.0, [-3.0, 3.0], 0x11);
    decode_strip(&bytes, |face| {
        let face = face.expect("cylinder strip");
        let patch = face
            .patch(&CadIr::empty(), None)
            .expect("unique closed cylinder strip");
        assert_eq!(patch.sides.len(), 4);
        let points: Vec<_> = patch
            .sides
            .iter()
            .flat_map(|s| s.vertices.map(|(_, p)| p))
            .collect();
        for uv in [[0.0, 0.0], [1.0 / 3.0, 0.0], [1.0 / 3.0, 3.0], [0.0, 3.0]] {
            let expected = face.carrier.evaluate(uv).expect("corner");
            assert!(
                points.iter().any(|p| p.distance(expected) <= GAP_MM),
                "missing corner {uv:?}; got {points:?}"
            );
        }
        let (ir, _) = transfer(patch);
        assert_eq!(ir.geometry.faces.len(), 1);
    });
}

#[test]
fn implicit_cylinder_line_rejects_unwitnessed_interval_extension() {
    let bytes = strip_with_chart(0.0, 0.2, [-3.0, 3.0], 0x11);
    decode_strip(&bytes, |face| {
        let face = face.expect("decoded cylinder ring");
        assert!(face.patch(&CadIr::empty(), None).is_none());
    });
}
