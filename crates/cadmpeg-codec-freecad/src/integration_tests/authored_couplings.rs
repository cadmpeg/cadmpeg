// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::io::Cursor;

use cadmpeg_ir::queries::followers::followers;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

const RATE_TOLERANCE: f64 = 1.0e-12;

#[test]
fn authored_couplings_act_on_the_joints_that_hold_their_parts() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/couplings.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let followers = followers(decoded.ir(), |_| true);
    let found: BTreeMap<_, _> = followers
        .iter()
        .map(|held| {
            assert_eq!(held.leader.feature.name.as_deref(), Some("LeaderHinge"));
            assert!(held.offset.abs() < RATE_TOLERANCE);
            (held.follower.feature.name.as_deref().unwrap(), held.rate)
        })
        .collect();
    // The radii are 10 and 20, the pitch radius 10, and the pitch 200. The
    // axis of the hinge of the gear points down, so its coordinate grows where
    // that of the leader does.
    let expected = BTreeMap::from([
        ("GearHinge", 0.5),
        ("PulleyHinge", 0.5),
        ("RackSlide", 10.0),
        ("NutSlide", -200.0 / TAU),
    ]);
    assert_eq!(
        found.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (joint, rate) in expected {
        assert!((found[joint] - rate).abs() < RATE_TOLERANCE, "{joint}");
    }
}
