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
    decode_strip_with_notes(bytes, |face, _| run(face));
}
fn decode_strip_with_notes(
    bytes: &[u8],
    run: impl FnOnce(Option<DecodedFace<'_>>, Vec<cadmpeg_ir::report::loss::LossNote>),
) {
    let records = consolidated_records(bytes);
    assert_eq!(records.len(), 15);
    let source = Source {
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
fn omitted_cylinder_coordinates_preserve_a_contradictory_upper_trim() {
    let bytes = strip(2.0, 0.2);
    let records = consolidated_records(&bytes);
    decode_strip(&bytes, |face| {
        let face = face.expect("retain the decoded ring when restoration does not apply");
        let endpoints = |trims: &[Trim]| {
            trims
                .iter()
                .map(|trim| [trim.uv(0.0), trim.uv(1.0)])
                .collect::<Vec<_>>()
        };
        let before = endpoints(&face.outer.trims);
        let mut candidate = face.outer.trims.clone();
        assert!(
            restore_cylinder_lower_trim(&mut candidate, [2.0, 5.0], |trim| compact_line_control(
                &bytes,
                &records[trim.source]
            ))
            .is_none()
        );
        assert_eq!(endpoints(&candidate), before);
        assert_eq!(face.outer.trims[2].uv(0.0), Some([1.0, 5.2]));
        assert_eq!(face.outer.trims[0].uv(0.0), Some([0.0, 2.0]));
        let patch = face
            .patch(&CadIr::empty(), None)
            .expect("unambiguous cylinder ring");
        for uv in [[0.0, 2.0], [1.0 / 3.0, 2.0], [1.0 / 3.0, 5.2], [0.0, 5.2]] {
            let expected = face.carrier.evaluate(uv).expect("native corner");
            assert!(patch
                .sides
                .iter()
                .flat_map(|side| side.vertices)
                .any(|(_, point)| point.distance(expected) <= GAP_MM));
        }
        let (ir, _) = transfer(patch);
        assert_eq!(ir.geometry.faces.len(), 1);
    });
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

#[test]
fn scalar_trim_interval_reports_the_substituted_carrier_bounds_once() {
    let bytes = strip(2.0, 0.0);
    let records = consolidated_records(&bytes);
    let record = records[9].byte_offset();
    decode_strip_with_notes(&bytes, |face, notes| {
        assert!(face
            .expect("cylinder strip")
            .patch(&CadIr::empty(), None)
            .is_some());
        let inferred: Vec<_> = notes
            .iter()
            .filter(|note| {
                note.code
                    == crate::loss::CatiaLossCode::TopologyTrimIntervalFromCarrierBounds.kind()
            })
            .collect();
        assert_eq!(inferred.len(), 1, "{notes:?}");
        assert_eq!(inferred[0].message, format!("For scalar trim record at byte {record}, inferred the varying interval [2, 5] from the carrier bounds."));
    });
}

#[test]
fn scalar_plane_and_cylinder_trims_report_only_inferred_intervals() {
    for plane in [false, true] {
        for control in [0x0d, 0x0e, 0x01] {
            let mut bytes = strip(2.0, 0.0);
            let records = consolidated_records(&bytes);
            let raw = records[9].payload().expect("scalar trim");
            bytes[raw.start + 1] = control;
            if control == 0x01 {
                let mut payload = vec![5, control];
                for value in [1.0_f64, 2.0, 5.0] {
                    payload.extend(value.to_le_bytes());
                }
                let frame_start = records[9].range().expect("trim frame").start;
                let frame_end = records[9].range().expect("trim frame").end;
                let mut replacement = Vec::new();
                frame(&mut replacement, 0x18, &payload);
                bytes.splice(frame_start..frame_end, replacement);
            }
            let records = consolidated_records(&bytes);
            let mut plane_bytes = vec![0xd4, 0xa0];
            for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, -1.0, -4.0, 4.0, 2.0, 5.0] {
                plane_bytes.extend(value.to_le_bytes());
            }
            let carrier = if plane {
                Carrier::Plane(SpatialPlane::read(&plane_bytes).expect("bounded plane"))
            } else {
                Carrier::Cylinder(
                    SpatialCylinder::read(payload(&bytes, &records[0]).expect("cylinder payload"))
                        .expect("cylinder"),
                )
            };
            let source = Source {
                bytes: &bytes,
                records: &records,
                tensors: &BTreeMap::new(),
                physical: Some,
                rolling: RollingSupports::default(),
                resolve: |index: usize, reference: AllocationReference| {
                    let value = usize::try_from(reference.value).ok()?;
                    match reference.encoding {
                        AllocationReferenceEncoding::OwnedChild => {
                            index.checked_add(1)?.checked_add(value)
                        }
                        AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                        _ => None,
                    }
                },
            };
            let mut notes = LaneRefusals::new();
            assert!(source
                .trim(6, &[11, 15], &mut 0, &carrier, &mut notes, None)
                .is_some());
            let notes = notes.take_notes();
            let inferred: Vec<_> = notes
                .iter()
                .filter(|note| {
                    note.code
                        == crate::loss::CatiaLossCode::TopologyTrimIntervalFromCarrierBounds.kind()
                })
                .collect();
            assert_eq!(inferred.len(), usize::from(control != 0x01));
            if control != 0x01 {
                let bounds = if control == 0x0d {
                    [2.0, 5.0]
                } else if plane {
                    [-4.0, 4.0]
                } else {
                    [0.0, 1.0]
                };
                assert_eq!(inferred[0].message, format!("For scalar trim record at byte {}, inferred the varying interval [{}, {}] from the carrier bounds.", records[9].byte_offset(), bounds[0], bounds[1]));
            }
        }
    }
}

fn replace_trim(bytes: &mut Vec<u8>, index: usize, payload: &[u8]) {
    let records = consolidated_records(bytes);
    let range = records[index].range().expect("trim frame");
    let mut replacement = Vec::new();
    frame(&mut replacement, 0x18, payload);
    bytes.splice(range, replacement);
}

fn with_side_trim(bytes: &[u8], run: impl FnOnce(Trim)) {
    let records = consolidated_records(bytes);
    let source = Source {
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
    let carrier = Carrier::Cylinder(
        SpatialCylinder::read(payload(bytes, &records[0]).expect("cylinder payload"))
            .expect("bounded cylinder"),
    );
    let trim = source
        .trim(
            6,
            &[11, 15],
            &mut 0,
            &carrier,
            &mut LaneRefusals::new(),
            None,
        )
        .expect("bounded trim");
    run(trim);
}

#[test]
fn bounded_trim_controls_preserve_the_carrier_bound_reading() {
    let cases: &[(u8, &[f64], LineEndpoints)] = &[
        (0x11, &[2.0, 5.0], [[2.0, 2.0], [2.0, 5.0]]),
        (0x15, &[4.5], [[2.0, 2.0], [2.0, 4.5]]),
        (0x09, &[3.0, 3.0], [[3.0, 3.0], [3.0, 5.0]]),
        (0x1e, &[], [[2.0, 2.0], [4.0, 2.0]]),
        (0x0d, &[3.0], [[3.0, 2.0], [3.0, 5.0]]),
        (0x0e, &[3.0], [[2.0, 3.0], [4.0, 3.0]]),
    ];
    for &(control, scalars, expected) in cases {
        let mut bytes = strip_with_chart(2.0, 0.0, [2.0, 4.0], 0x1d);
        let mut line = vec![5, control];
        for value in scalars {
            line.extend(value.to_le_bytes());
        }
        replace_trim(&mut bytes, 9, &line);
        with_side_trim(&bytes, |trim| {
            assert_eq!(
                [trim.uv(0.0), trim.uv(1.0)],
                expected.map(Some),
                "control={control:x}"
            );
        });
    }
}

#[test]
fn bounded_trim_control_keeps_its_zero_origin_alternative() {
    let mut bytes = strip_with_chart(2.0, 0.0, [-3.0, 3.0], 0x1d);
    let mut line = vec![5, 0x11];
    for value in [2.0_f64, 5.0] {
        line.extend(value.to_le_bytes());
    }
    replace_trim(&mut bytes, 9, &line);
    with_side_trim(&bytes, |trim| {
        assert_eq!(trim.uv(0.0), Some([-3.0, 2.0]));
        assert_eq!(trim.uv(1.0), Some([-3.0, 5.0]));
        assert!(trim.bound_origin_alternative);
        let alternate = PcurveGeometry::Line(trim.alternate_line.expect("zero-origin alternative"));
        for (t, expected) in [(0.0, [0.0, 2.0]), (1.0, [0.0, 5.0])] {
            let point = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &alternate, t)
                .expect("alternate point")
                .get();
            assert_eq!([point.u, point.v], expected);
        }
    });
}

#[test]
fn cylinder_ring_without_the_lower_restoration_pattern_still_reaches_a_face() {
    let mut bytes = strip(2.0, 0.0);
    let mut line = vec![5, 0x0e];
    line.extend(2.0_f64.to_le_bytes());
    replace_trim(&mut bytes, 7, &line);
    decode_strip(&bytes, |face| {
        let patch = face
            .expect("ring without a 0x12 trim")
            .patch(&CadIr::empty(), None)
            .expect("closed cylinder strip");
        assert_eq!(patch.sides.len(), 4);
        let (ir, _) = transfer(patch);
        assert_eq!(ir.geometry.faces.len(), 1);
    });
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
        let patch = face
            .patch(&CadIr::empty(), None)
            .expect("unambiguous cylinder ring");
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
