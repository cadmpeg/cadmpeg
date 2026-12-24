// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use crate::test_support::test_a5a8::a5_freeform_curve_stream;
use crate::wire::bytes::AllocationReferenceEncoding;
use crate::wire::records::consolidated_records;

fn extended_stream(constant_radius: bool, mapped: bool) -> Vec<u8> {
    let mut bytes = a5_freeform_curve_stream();
    if constant_radius {
        let second_site = 8 + 4 + 2 * 8 + 80;
        for offset in [0, 4 * 8] {
            bytes[second_site + offset..second_site + offset + 8]
                .copy_from_slice(&1.0_f64.to_le_bytes());
        }
    }
    let tail = bytes.len() - 79;
    for offset in [24, 49] {
        bytes[tail + offset..tail + offset + 8].copy_from_slice(&4.0_f64.to_le_bytes());
    }
    if mapped {
        bytes.truncate(tail + 57);
        bytes.extend([1, 1]);
        for scalar in [0.0_f64, 1.0, 1.0, 1.0, 0.0, 0.0] {
            bytes.extend(scalar.to_le_bytes());
        }
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(4.0_f64.to_le_bytes());
    } else {
        bytes[tail + 57] = 1;
        bytes.extend(2.0_f64.to_le_bytes());
    }
    bytes.extend([0, 0]);
    let length = u32::try_from(bytes.len() - 8).expect("short jet");
    bytes[3..7].copy_from_slice(&length.to_le_bytes());
    for class in [0x2e, 0x27, 0x18, 0x18, 0x2e, 0x18] {
        bytes.extend([0xb2, 0x03, class, 1, 5, 0]);
    }
    let mut construction = vec![0x87, 29, 25, 21, 17, 13, 9, 5];
    construction.extend([0x11, 0x0d, 3, 5, 3]);
    construction.extend([0; 8]);
    construction.extend([1, 5]);
    bytes.extend([0xb2, 0x03, 0x37, 23, 5]);
    bytes.extend(construction);
    bytes
}

fn with_carrier<T>(bytes: &[u8], run: impl FnOnce(Carrier<'_>) -> T) -> Option<T> {
    let records = consolidated_records(bytes);
    let source = Source {
        bytes,
        records: &records,
        resolve: |index: usize, reference: AllocationReference| {
            (reference.encoding == AllocationReferenceEncoding::BackwardDistance)
                .then(|| index.checked_sub(usize::try_from(reference.value).ok()?))
                .flatten()
        },
        physical: Some,
        tensors: &BTreeMap::new(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut refusal = LaneRefusals::new();
    source.carrier(&ir, 7, &carriers, &mut refusal).map(run)
}

#[test]
fn extended_rolling_spans_preserve_native_coordinates_and_local_radius() {
    for (constant, mapped) in [(false, false), (true, false), (false, true), (true, true)] {
        with_carrier(&extended_stream(constant, mapped), |carrier| {
            assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 4.0]]));
            for u in [0.0, 1.0] {
                let radius = if constant || u == 0.0 { 1.0 } else { 2.0 };
                for v in [0.0, 2.0, 3.0, 4.0] {
                    let angle = v * std::f64::consts::PI / if mapped { 8.0 } else { 4.0 };
                    let expected = Point3::new(radius * angle.cos(), radius * angle.sin(), 0.0);
                    assert!(
                        carrier
                            .evaluate(carrier.point([u, v]))
                            .expect("native span")
                            .distance(expected)
                            < 1e-9
                    );
                }
            }
            assert!(carrier.evaluate(carrier.point([0.5, 4.1])).is_none());
            let upper = if mapped { 1.0 } else { 2.0 };
            let surface = carrier
                .solved([[0.0, 1.0], [0.0, upper]], false)
                .expect("extended surface");
            let SolvedSurfaceGeometry::Nurbs(surface) = surface else {
                panic!("fitted tensor surface")
            };
            let radius = if constant { 1.0 } else { 1.5 };
            let angle = 3.0 * std::f64::consts::PI / if mapped { 8.0 } else { 4.0 };
            let expected = Point3::new(radius * angle.cos(), radius * angle.sin(), 0.0);
            let point = eval::decode::nurbs_surface_point(
                EvaluationAdmission::Standard,
                &surface,
                0.5,
                upper * 0.75,
            )
            .expect("fitted span");
            assert!(point.get().distance(expected) < 1e-3);
        })
        .expect("reference-closed extended construction");
    }
}

#[test]
fn extended_rolling_spans_require_resolved_roles_and_complete_controls() {
    let bytes = extended_stream(false, false);
    let records = consolidated_records(&bytes);
    let start = records[7].payload().expect("construction").start;
    for (offset, value) in [(1, 0xfd), (10, 2), (13, 1), (22, 9)] {
        let mut invalid = bytes.clone();
        invalid[start + offset] = value;
        assert!(with_carrier(&invalid, |_| ()).is_none());
    }
    let mut wrong_role = bytes.clone();
    wrong_role[records[1].range().expect("support").start + 2] = 0x18;
    assert!(with_carrier(&wrong_role, |_| ()).is_none());
    for length in [1, 8, 13, 22] {
        let mut truncated = bytes.clone();
        truncated.truncate(start + length);
        assert!(with_carrier(&truncated, |_| ()).is_none());
    }
}

#[test]
fn extended_rolling_boundary_gap_uses_the_native_chart_gauge() {
    with_carrier(&extended_stream(false, false), |carrier| {
        let Carrier::OwnedRollingBall {
            chart_end,
            native_v_upper,
            ..
        } = &carrier
        else {
            panic!("owned rolling carrier");
        };
        assert_eq!(*chart_end, 2.0);
        assert_eq!(*native_v_upper, Some(4.0));
        for v in [0.0, 2.0, 3.0, 4.0] {
            assert_eq!(carrier.rolling_boundary_gap(0.5, v), Some(0.0));
        }
        for v in [-0.1, 4.1] {
            assert_eq!(carrier.rolling_boundary_gap(0.5, v), None);
        }
    })
    .expect("extended carrier");
}

fn mapped_stream(sphere: bool, controls: [u8; 2]) -> Vec<u8> {
    let mut bytes = if sphere {
        crate::test_support::test_b2::b2_sphere_stream()
    } else {
        extended_stream(false, true)
    };
    let records = consolidated_records(&bytes);
    bytes.truncate(records[0].range().expect("carrier frame").end);
    let mut bridge = vec![0x88];
    bridge.extend([5; 8]);
    bridge.extend([if sphere { 0x0d } else { 0x11 }, 9]);
    bridge.extend(controls);
    bridge.extend([0; 8]);
    bridge.extend(if sphere { [5, 9] } else { [1, 5] });
    bytes.extend([
        0xb2,
        3,
        0x37,
        u8::try_from(bridge.len()).expect("short bridge"),
        5,
    ]);
    bytes.extend(bridge);
    bytes
}

fn mapped_carrier(bytes: &[u8]) -> bool {
    let records = consolidated_records(bytes);
    if !records
        .last()
        .is_some_and(|record| (record.family(), record.class()) == (Family::B, 0x37))
    {
        return false;
    }
    let source = Source {
        bytes,
        records: &records,
        tensors: &BTreeMap::new(),
        physical: Some,
        rolling: RollingSupports::default(),
        resolve: |index: usize, reference: AllocationReference| {
            (reference.encoding == AllocationReferenceEncoding::BackwardDistance)
                .then(|| index.checked_sub(usize::try_from(reference.value).ok()?))
                .flatten()
        },
    };
    source
        .carrier(
            &CadIr::empty(),
            records.len() - 1,
            &BTreeMap::new(),
            &mut LaneRefusals::new(),
        )
        .is_some()
}

#[test]
fn mapped_bridges_keep_unassigned_references_without_target_role_gates() {
    for sphere in [false, true] {
        for controls in [[3, 3], [5, 5]] {
            let bytes = mapped_stream(sphere, controls);
            assert!(mapped_carrier(&bytes));
            let records = consolidated_records(&bytes);
            let start = records
                .last()
                .expect("bridge")
                .payload()
                .expect("payload")
                .start;
            for offset in [0, 9, 13, 22] {
                let mut invalid = bytes.clone();
                invalid[start + offset] ^= 1;
                assert!(
                    !mapped_carrier(&invalid),
                    "sphere={sphere}, offset={offset}"
                );
            }
            for length in [1, 8, 13, 22] {
                assert!(!mapped_carrier(&bytes[..start + length]));
            }
        }
    }
}

#[test]
fn mapped_rolling_bridge_requires_matching_controls_and_preceding_carrier() {
    for controls in [[3, 5], [5, 3]] {
        assert!(!mapped_carrier(&mapped_stream(false, controls)));
    }
    let bytes = mapped_stream(false, [3, 3]);
    let records = consolidated_records(&bytes);
    let end = records[0].range().expect("carrier").end;
    let mut distant = bytes[..end].to_vec();
    distant.extend_from_slice(&bytes);
    let records = consolidated_records(&distant);
    let start = records
        .last()
        .expect("bridge")
        .payload()
        .expect("payload")
        .start;
    distant[start + 1] = 9;
    assert!(!mapped_carrier(&distant));
    distant[start + 1] = 5;
    let records = consolidated_records(&distant);
    let source = Source {
        bytes: &distant,
        records: &records,
        tensors: &BTreeMap::new(),
        physical: Some,
        rolling: RollingSupports::default(),
        resolve: |_, _| Some(0),
    };
    assert!(source
        .mapped_rolling_carrier(
            2,
            payload(&distant, &records[2]).expect("bridge payload"),
            &mut LaneRefusals::new(),
        )
        .is_none());
    let mut wrong_class = bytes;
    wrong_class[2] = 0x31;
    assert!(!mapped_carrier(&wrong_class));
}

fn referenced_mapped_stream(controls: [u8; 2]) -> Vec<u8> {
    let mut bytes = mapped_stream(false, controls);
    let records = consolidated_records(&bytes);
    bytes.truncate(records[0].range().expect("carrier").end);
    for (family, class) in [
        (0xb2, 0x30),
        (0xa5, 0x34),
        (0xa5, 0x20),
        (0xb2, 0x20),
        (0xa5, 0x15),
        (0xb2, 0x48),
        (0xa5, 0x48),
    ] {
        if family == 0xa5 {
            bytes.extend([family, 3, class, 1, 0, 0, 0, 5, 0]);
        } else {
            bytes.extend([family, 3, class, 1, 5, 0]);
        }
    }
    let mut bridge = vec![0x88, 33, 29, 25, 21, 17, 13, 9, 5, 0x11, 9];
    bridge.extend(controls);
    bridge.extend([0; 8]);
    bridge.extend([1, 5]);
    bytes.extend([
        0xb2,
        3,
        0x37,
        u8::try_from(bridge.len()).expect("bridge"),
        5,
    ]);
    bytes.extend(bridge);
    bytes
}

#[test]
fn referenced_rolling_bridge_admits_resolved_targets_and_keeps_native_chart() {
    for controls in [[3, 3], [3, 5], [5, 3], [5, 5]] {
        let bytes = referenced_mapped_stream(controls);
        let records = consolidated_records(&bytes);
        assert_eq!(records.len(), 9);
        let source = Source {
            bytes: &bytes,
            records: &records,
            tensors: &BTreeMap::new(),
            physical: Some,
            rolling: RollingSupports::default(),
            resolve: |index: usize, reference: AllocationReference| {
                (reference.encoding == AllocationReferenceEncoding::BackwardDistance)
                    .then(|| index.checked_sub(usize::try_from(reference.value).ok()?))
                    .flatten()
            },
        };
        let mut refusal = LaneRefusals::new();
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let carrier = source
            .carrier(&ir, 8, &carriers, &mut refusal)
            .expect("reference-closed construction");
        assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 4.0]]));
        let angle = 3.0 * std::f64::consts::PI / 8.0;
        let expected = Point3::new(1.5 * angle.cos(), 1.5 * angle.sin(), 0.0);
        assert!(
            carrier
                .evaluate(carrier.point([0.5, 3.0]))
                .expect("native chart point")
                .distance(expected)
                < 1e-9
        );
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::CatiaLossCode::GeometryRollingConstructionReadingInferred.kind()
        );
    }
}

#[test]
fn referenced_rolling_bridge_requires_every_typed_target_and_complete_tail() {
    let bytes = referenced_mapped_stream([5, 3]);
    let records = consolidated_records(&bytes);
    for record in &records[..8] {
        let mut wrong = bytes.clone();
        wrong[record.range().expect("frame").start + 2] = 0x27;
        assert_eq!(consolidated_records(&wrong).len(), records.len());
        assert!(!mapped_carrier(&wrong));
    }
    let start = records[8].payload().expect("bridge").start;
    for (offset, value) in [(1, 0xfd), (9, 0x12), (11, 7), (12, 7), (13, 1), (22, 9)] {
        let mut invalid = bytes.clone();
        invalid[start + offset] = value;
        assert!(!mapped_carrier(&invalid), "offset={offset}");
    }
    for length in [1, 8, 13, 22] {
        assert!(!mapped_carrier(&bytes[..start + length]));
    }
}
