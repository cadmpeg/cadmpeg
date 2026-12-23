// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use crate::test_support::test_a5a8::a5_freeform_curve_stream;
use crate::wire::bytes::AllocationReferenceEncoding;
use crate::wire::records::consolidated_records;

fn jet(radius: f64, second_rail_error: f64) -> Vec<u8> {
    let mut bytes = a5_freeform_curve_stream();
    for site in 0_u16..2 {
        let start = 8 + 4 + 16 + usize::from(site) * 80;
        for (lane, value) in [
            (0, radius),
            (4, radius + second_rail_error),
            (2, f64::from(site)),
            (5, f64::from(site)),
            (8, f64::from(site)),
        ] {
            bytes[start + lane * 8..start + (lane + 1) * 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}
fn frame(bytes: &mut Vec<u8>, class: u8, payload: &[u8]) {
    bytes.extend([
        0xb2,
        3,
        class,
        u8::try_from(payload.len()).expect("short payload"),
        5,
    ]);
    bytes.extend(payload);
}
fn construction(bytes: &mut Vec<u8>, reference: u8, radius: f64) {
    let mut p = vec![0x85, reference, 5, 5, 5, 5, 0x11, 5];
    p.extend(radius.to_le_bytes());
    p.extend([3, 5]);
    p.extend([0; 8]);
    p.extend([1, 5]);
    frame(bytes, 0x37, &p);
}
fn with_carrier<T>(
    bytes: &[u8],
    index: usize,
    cached: bool,
    run: impl FnOnce(Carrier<'_>, Vec<cadmpeg_ir::report::loss::LossNote>) -> T,
) -> Option<T> {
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
    let mut ir = CadIr::empty();
    let mut carriers = BTreeMap::new();
    if cached {
        use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
        let native_bytes = jet(1.0, 0.0);
        let native_records = consolidated_records(&native_bytes);
        let definition = a5_owned_rolling_curves(&native_bytes, &native_records)
            .next()?
            .definition()?;
        let construction = ProceduralSurfaceId::mint("catia:test:cached-result#0").expect("ID");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            definition,
            None,
        ));
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:cached-support#0").expect("ID"),
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
            source_object: None,
        });
        carriers.insert(records[1].byte_offset(), 0);
    }
    let mut refusal = LaneRefusals::new();
    let carrier = source.carrier(&ir, index, &carriers, &mut refusal)?;
    Some(run(carrier, refusal.take_notes()))
}
fn result_stream(bounds: [[f64; 2]; 2]) -> Vec<u8> {
    let mut bytes = jet(0.75, 0.0);
    bytes.extend(jet(1.0, 0.0));
    construction(&mut bytes, 9, 0.75);
    let mut p = vec![9, 5];
    p.extend(0.25_f64.to_le_bytes());
    p.push(0x19);
    for f in bounds.into_iter().flatten() {
        p.extend(f.to_le_bytes());
    }
    frame(&mut bytes, 0x30, &p);
    bytes
}

#[test]
fn cropped_rolling_results_keep_the_native_transverse_parameterization() {
    for cached in [false, true] {
        for (v, inferred) in [
            ([0.0, 2.0], false),
            ([0.0, 1.5], true),
            ([0.5, 1.5], true),
            ([1.0, 1.5], true),
            ([f64::EPSILON, 2.0], false),
            ([0.0, f64::from_bits(2.0_f64.to_bits() - 1)], false),
        ] {
            let bytes = result_stream([[0.2, 0.8], v]);
            with_carrier(&bytes, 3, cached, |carrier, notes| {
                assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 2.0]]));
                assert_eq!(notes.len(), usize::from(inferred));
                if let Some(note) = notes.first() {
                    assert_eq!(
                        note.code.local_code(),
                        "geometry.rolling-result-window-inferred"
                    );
                }
                for u in [0.0, 0.5, 1.0] {
                    let point = carrier
                        .evaluate(carrier.point([u, 1.0]))
                        .expect("native midpoint");
                    let r = std::f64::consts::FRAC_1_SQRT_2;
                    assert!(point.distance(Point3::new(r, r, u)) < 1e-10);
                }
            })
            .expect("cropped result construction");
        }
    }
}

#[test]
fn rolling_result_windows_do_not_reject_native_supports() {
    for cached in [false, true] {
        for bounds in [
            [[-0.1, 1.0], [0.0, 1.0]],
            [[0.0, 1.0], [-0.1, 1.5]],
            [[0.0, 1.0], [0.0, 2.1]],
            [[0.0, 1.0], [0.0, f64::from_bits(2.0_f64.to_bits() + 1)]],
        ] {
            let bytes = result_stream(bounds);
            with_carrier(&bytes, 3, cached, |carrier, notes| {
                assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 2.0]]));
                let discrepancy =
                    bounds[1][0] != 0.0 || bounds[1][1] != f64::from_bits(2.0_f64.to_bits() + 1);
                assert_eq!(notes.len(), usize::from(discrepancy));
                if discrepancy {
                    assert_eq!(
                        notes[0].code.local_code(),
                        "geometry.rolling-result-window-inferred"
                    );
                }
                let endpoint = carrier
                    .evaluate(carrier.point([1.0, 2.0]))
                    .expect("native endpoint");
                assert!(endpoint.distance(Point3::new(0.0, 1.0, 1.0)) < 1e-10);
            })
            .expect("native support survives result window");
        }
    }
}

#[test]
fn cached_rolling_result_survives_unavailable_native_sites() {
    let mut bytes = result_stream([[0.0, 1.0], [0.0, 2.0]]);
    let records = consolidated_records(&bytes);
    let rail = records[1].payload().expect("jet payload").start + 4 + 16;
    bytes[rail..rail + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(
        a5_owned_rolling_curves(&bytes, &consolidated_records(&bytes))
            .all(|j| j.pos != records[1].byte_offset())
    );
    with_carrier(&bytes, 3, true, |carrier, notes| {
        assert!(notes.is_empty());
        assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 2.0]]));
    })
    .expect("cached support remains available");
}

#[test]
fn cached_extended_rolling_results_report_replaced_positive_lower_limit() {
    let mut bytes = result_stream([[0.0, 1.0], [0.5, 1.5]]);
    let records = consolidated_records(&bytes);
    let support = &records[1];
    let end = support.payload().expect("support payload").end;
    let mut tail = bytes[end - 79..end].to_vec();
    tail[24..32].copy_from_slice(&4.0_f64.to_le_bytes());
    tail[49..57].copy_from_slice(&4.0_f64.to_le_bytes());
    tail[57] = 1;
    tail.extend(2.0_f64.to_le_bytes());
    tail.extend([0, 0]);
    let length =
        u32::try_from(support.payload().expect("payload").len() + 10).expect("short support");
    let header = support.byte_offset() + 3;
    bytes[header..header + 4].copy_from_slice(&length.to_le_bytes());
    bytes.splice(end - 79..end, tail);
    let records = consolidated_records(&bytes);
    assert!(
        crate::families::a5a8::records::a5_extended_rolling_curve(&bytes, &records[1]).is_some()
    );
    assert!(
        a5_owned_rolling_curves(&bytes, &records).all(|jet| jet.pos != records[1].byte_offset())
    );
    with_carrier(&bytes, 3, true, |carrier, notes| {
        assert_eq!(carrier.bounds(), Some([[0.0, 1.0], [0.0, 1.5]]));
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code.local_code(),
            "geometry.rolling-result-window-inferred"
        );
        assert!(notes[0].message.contains("[0, 1.5]"));
        assert!(!notes[0].message.contains("native"));
    })
    .expect("cached extended support remains available");
}

fn nested_offset_stream(inner_radius: f64) -> Vec<u8> {
    let mut bytes = jet(1.0, 0.0);
    bytes.extend(jet(inner_radius, 0.0));
    bytes.extend(jet(1.5, 0.0));
    construction(&mut bytes, 13, 1.0);
    for distance in [-0.25_f64, 0.25] {
        let mut p = vec![13, 5];
        p.extend(distance.to_le_bytes());
        p.push(0x19);
        for value in [0.0_f64, 1.0, 0.0, 2.0] {
            p.extend(value.to_le_bytes());
        }
        frame(&mut bytes, 0x30, &p);
    }
    bytes
}

#[test]
fn nested_rolling_offsets_corroborate_each_result_radius() {
    let bytes = nested_offset_stream(1.25);
    with_carrier(&bytes, 5, false, |carrier, notes| {
        assert!(notes.iter().any(|note| note.code
            == crate::loss::CatiaLossCode::GeometryRollingOffsetReadingInferred.kind()));
        let r = 1.5 * std::f64::consts::FRAC_1_SQRT_2;
        for u in [0.0, 0.5, 1.0] {
            let point = carrier
                .evaluate(carrier.point([u, 1.0]))
                .expect("result point");
            assert!(point.distance(Point3::new(r, r, u)) < 1e-10);
        }
    })
    .expect("corroborated per-layer radius");
}

#[test]
fn nested_rolling_offsets_reject_uncorroborated_results_and_support_cycles() {
    assert!(with_carrier(&nested_offset_stream(1.4), 5, false, |_, _| ()).is_none());
    let mut wrong = nested_offset_stream(1.25);
    let records = consolidated_records(&wrong);
    wrong[records[1].range().expect("inner result").start + 2] = 0x31;
    assert!(with_carrier(&wrong, 5, false, |_, _| ()).is_none());
    let mut cycle = nested_offset_stream(1.25);
    let records = consolidated_records(&cycle);
    cycle[records[4].payload().expect("inner offset").start + 1] = 1;
    assert!(with_carrier(&cycle, 5, false, |_, _| ()).is_none());
}

#[test]
fn rolling_support_walks_cache_shared_chains_and_cycles() {
    let bytes = nested_offset_stream(1.25);
    let records = consolidated_records(&bytes);
    let source = Source {
        bytes: &bytes,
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
    assert_eq!(source.rolling_support_radius(4, 0.25), Some(1.0));
    assert_eq!(source.rolling_support_radius(4, -0.25), Some(0.5));
    assert_eq!(source.corroborated_rolling_support_radius(4), Some(1.25));
    assert_eq!(source.rolling.primary.borrow().len(), 2);
    assert_eq!(source.rolling.corroborated.borrow().len(), 2);

    let mut cycle = nested_offset_stream(1.25);
    let cycle_records = consolidated_records(&cycle);
    cycle[cycle_records[4].payload().expect("inner offset").start + 1] = 1;
    let cycle_records = consolidated_records(&cycle);
    let cyclic = Source {
        bytes: &cycle,
        records: &cycle_records,
        resolve: |index: usize, reference: AllocationReference| {
            (reference.encoding == AllocationReferenceEncoding::BackwardDistance)
                .then(|| index.checked_sub(usize::try_from(reference.value).ok()?))
                .flatten()
        },
        physical: Some,
        tensors: &BTreeMap::new(),
        rolling: RollingSupports::default(),
    };
    assert_eq!(cyclic.rolling_support_radius(4, 0.25), None);
    assert_eq!(cyclic.rolling_support_radius(4, 0.25), None);
    assert_eq!(cyclic.corroborated_rolling_support_radius(4), None);
    assert_eq!(cyclic.rolling.primary.borrow().len(), 1);
    assert_eq!(cyclic.rolling.corroborated.borrow().len(), 1);
}
