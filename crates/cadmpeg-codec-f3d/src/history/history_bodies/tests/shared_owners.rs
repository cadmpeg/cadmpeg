// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn admission_preserves_a_nest_that_one_feature_produces_and_another_consumes() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let candidate = nest("shared", Some("base"), Some("split"), 1);
    let expected = candidate.clone();
    assert_eq!(admit(&ctx, candidate).expect("admission"), Some(expected));
}

/// A Base Feature whose body a later Split changes, and the Split that takes
/// the same body slot at the same state as its input, share one nest.
#[test]
fn a_base_feature_body_that_a_split_consumes_is_one_history_body_of_both() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = carrier_bytes(width, true);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let mut allowance = u64::MAX;
        let history = crate::history::decode(
            &ctx,
            &bytes,
            "test",
            width,
            &mut allowance,
            &WorkBudget::new(1 << 20),
        )
        .unwrap()
        .unwrap();
        let base = feature("base");
        let split = feature("split");
        let mut bodies = Vec::new();
        let mut losses = Vec::new();
        fill_history(
            &ctx,
            &bytes,
            (&history, None),
            &[Want {
                origin: &base,
                producer: Some(&base),
                consumer: Some(&split),
                identity: None,
                state: 12,
                slot: 1,
                capture_current: false,
                consumed: false,
            }],
            &mut bodies,
            &WorkBudget::new(MAX_HISTORY_BODY_WORK),
            &mut losses,
        )
        .unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        let [body] = bodies.as_slice() else {
            panic!("one history body")
        };
        assert_eq!(body.produced_by.as_ref(), Some(&base.id));
        assert_eq!(body.consumed_by.as_ref(), Some(&split.id));
        assert_eq!(body.state.identifier, 12);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) =
            &body.topology.surfaces[0].geometry
        else {
            panic!("sphere")
        };
        assert_eq!(
            sphere.center().get(),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
        );
    }
}
