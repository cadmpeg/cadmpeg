// SPDX-License-Identifier: Apache-2.0

#[test]
fn extrusion_span_refuses_offsets_whose_length_overflows() {
    let planes = [
        ([0.0, 0.0, f64::MAX], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, -f64::MAX], [0.0, 0.0, 1.0]),
    ];
    assert!(super::extrusion_span([0.0; 3], [0.0, 0.0, 1.0], planes).is_none());
    assert_eq!(
        super::extrusion_span(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [
                ([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
                ([0.0, 0.0, -1.0], [0.0, 0.0, -1.0]),
            ],
        ),
        Some(super::ExtrusionSpan::new(-1.0, 2.0).expect("valid span fixture"))
    );
}

#[test]
fn extrusion_span_keeps_the_first_offset_in_a_near_duplicate_pair() {
    let plane = |z| ([0.0, 0.0, z], [0.0, 0.0, 1.0]);
    assert_eq!(
        super::extrusion_span(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [plane(1.0), plane(1.0 + 5.0e-10)]
        ),
        super::ExtrusionSpan::new(0.0, 1.0)
    );
    assert_eq!(
        super::extrusion_span([0.0; 3], [0.0, 0.0, 1.0], [plane(5.0e-10), plane(-5.0e-10)]),
        super::ExtrusionSpan::new(0.0, 5.0e-10)
    );
}

#[test]
fn extrusion_span_both_planes_one_side_uses_near_to_far() {
    let plane = |z| ([0.0, 0.0, z], [0.0, 0.0, 1.0]);
    assert_eq!(
        super::extrusion_span([0.0; 3], [0.0, 0.0, 1.0], [plane(2.0), plane(8.0)]),
        super::ExtrusionSpan::new(2.0, 8.0)
    );
    assert_eq!(
        super::extrusion_span([0.0; 3], [0.0, 0.0, 1.0], [plane(-2.0), plane(-8.0)]),
        super::ExtrusionSpan::new(-8.0, -2.0)
    );
}
