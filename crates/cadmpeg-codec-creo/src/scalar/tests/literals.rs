// SPDX-License-Identifier: Apache-2.0

use super::ScalarCache;

#[test]
fn stateful_compact_and_angular_lanes_read_literal_variants() {
    let cache = ScalarCache::default();
    let quarter = f64::from_bits(0x3fd0_0000_0000_0000);
    let (value, repeat, end) = crate::scalar::decode_stateful_scalar_run(
        &[0x0d],
        0,
        None,
        &cache,
        crate::scalar::StatefulScalarKind::Plane,
    )
    .expect("stateful quarter literal");
    assert_eq!((value, repeat, end), (quarter, 1, 1));
    let near_one = f64::from_bits(0x3fef_ffff_ffff_ffff);
    for kind in [
        crate::scalar::StatefulScalarKind::Pcurve,
        crate::scalar::StatefulScalarKind::LegacyTwoChart,
        crate::scalar::StatefulScalarKind::RevolutionEndpoint,
    ] {
        let (value, repeat, end) =
            crate::scalar::decode_stateful_scalar_run(&[0x04], 0, None, &cache, kind)
                .expect("stateful near-one literal");
        assert_eq!((value.to_bits(), repeat, end), (near_one.to_bits(), 1, 1));
    }
    assert!(crate::scalar::decode_stateful_scalar_run(
        &[0x04],
        0,
        None,
        &cache,
        crate::scalar::StatefulScalarKind::CylinderRotation,
    )
    .is_none());
    let (value, repeat, end) = crate::scalar::decode_stateful_scalar_run(
        &[0x0d],
        0,
        None,
        &cache,
        crate::scalar::StatefulScalarKind::LegacyTwoChart,
    )
    .expect("legacy two-chart negative one literal");
    assert_eq!((value, repeat, end), (-1.0, 1, 1));
}
