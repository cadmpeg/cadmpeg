// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::scalar::IncreasingParameterInterval;

fn sampled(target: [f64; 3], source: [f64; 3]) -> Class25SourceRelation {
    Class25SourceRelation::Sampled {
        range: IncreasingParameterInterval::new([
            source[0].min(source[2]),
            source[0].max(source[2]),
        ])
        .expect("finite fixture interval"),
        samples: Box::new(
            json::from_value(cadmpeg_core::json!({
                "target": target,
                "source": source,
            }))
            .expect("monotone paired samples"),
        ),
    }
}

#[test]
fn sampled_identity_preserves_interior_stations_across_parameter_scales() {
    for scale in [1.0_f64, 1.0e3, 1.0e7, 1.0e12] {
        let target = [-scale, 0.0, scale];
        let source = target.map(|t| t.next_up().next_up().next_up());
        let relation = sampled(target, source);
        for axis in [0, 1] {
            for t in [-scale / 2.0, scale / 2.0] {
                assert_eq!(map_parameter(&relation, None, axis, t), Some(t));
            }
        }
    }
}

#[test]
fn sampled_constant_shift_requires_tight_fit_tolerance() {
    let relation = sampled([0.0, 5.0, 10.0], [-3.5, 1.5, 6.5]);
    assert_eq!(
        map_parameter(&relation, Some(1.0e-15), 0, 2.25),
        Some(-1.25)
    );
    assert_eq!(
        map_parameter(&relation, Some(1.0e-15), 1, -1.25),
        Some(2.25)
    );
    assert_eq!(map_parameter(&relation, Some(1.0e-3), 0, 2.25), None);
    assert_eq!(map_parameter(&relation, None, 0, 2.25), None);
    // Out-of-range parameters do not extrapolate.
    assert_eq!(map_parameter(&relation, Some(1.0e-15), 0, 12.0), None);
    assert_eq!(map_parameter(&relation, Some(1.0e-15), 1, -5.0), None);
}

#[test]
fn mapped_spline_sentinel_uses_map_interval_over_narrower_companion_range() {
    use crate::test_support::test_b2::append_b2_frame;
    use crate::wire::bytes::AllocationReferenceEncoding;
    use crate::wire::records::consolidated_records;

    let mut bytes = Vec::new();
    // Record 0: class 0x20 companion spline with knots [0.0, 2.0] and narrower stored range [0.0, 1.0].
    let mut spline = vec![0x05, 0x15, 0x09, 0x0c];
    for value in [0.0_f64, 2.0] {
        spline.extend(value.to_le_bytes());
    }
    spline.extend([0x09, 0x01]);
    for value in [0.0_f64, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        spline.extend(value.to_le_bytes());
    }
    spline.push(0x05);
    for value in [0.0_f64; 4] {
        spline.extend(value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0] {
        spline.extend(value.to_le_bytes());
    }
    spline.extend([0x07, 0x00]);
    let mut rec0 = vec![0xa5, 0x03, 0x20];
    rec0.extend(u32::try_from(spline.len()).expect("len").to_le_bytes());
    rec0.push(0x05);
    rec0.extend(spline);
    bytes.extend(rec0);

    // Record 1: class 0x20 target spline with full range [0.0, 2.0].
    let mut target = vec![0x05, 0x15, 0x09, 0x0c];
    for value in [0.0_f64, 2.0] {
        target.extend(value.to_le_bytes());
    }
    target.extend([0x09, 0x01]);
    for value in [0.0_f64, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        target.extend(value.to_le_bytes());
    }
    target.push(0x05);
    for value in [0.0_f64; 4] {
        target.extend(value.to_le_bytes());
    }
    for value in [0.0_f64, 2.0] {
        target.extend(value.to_le_bytes());
    }
    target.extend([0x07, 0x00]);
    let mut rec1 = vec![0xa5, 0x03, 0x20];
    rec1.extend(u32::try_from(target.len()).expect("len").to_le_bytes());
    rec1.push(0x05);
    rec1.extend(target);
    bytes.extend(rec1);

    // Record 2: class 0x23 identity map covering [0.0, 2.0] between record 0 (target) and record 1 (source).
    let mut map = vec![0x82, 0x09, 0x05, 0x0a, 0x85, 0x0d];
    for value in [0.0_f64, 2.0, 0.0, 0.0, 2.0, 1.0, 0.0, 2.0, 0.0] {
        map.extend(value.to_le_bytes());
    }
    append_b2_frame(&mut bytes, 0x23, &map);

    // Record 3: class 0x06 incidence addressing map (2) and companion (0) with 0x84 upper sentinel.
    append_b2_frame(&mut bytes, 0x06, &[0x82, 0x05, 0x0d, 0x84]);

    let records = consolidated_records(&bytes);
    assert_eq!(records.len(), 4);
    let resolve = |index: usize, reference: AllocationReference| {
        let value = usize::try_from(reference.value).ok()?;
        match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
            _ => None,
        }
    };
    let lookup = StationLookup {
        bytes: &bytes,
        records: &records,
        resolve: &resolve,
    };
    let mut refusals = LaneRefusals::new();
    let got = lookup.mapped_station([0, 2, 1, 3], true, &mut refusals);
    assert_eq!(got, Some((2.0, false)));
}
