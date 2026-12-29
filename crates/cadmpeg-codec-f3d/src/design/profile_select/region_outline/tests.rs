// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::scalar::DirectedParameterRange;

fn edge(id: &str, range: [f64; 2], reversed: bool) -> SketchProfileBoundaryUse {
    SketchProfileBoundaryUse {
        entity: SketchEntityId::mint(format!("synthetic:test:edge#{id}")).unwrap(),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed,
    }
}

fn region(edges: Vec<SketchProfileBoundaryUse>) -> SketchProfileRegion {
    SketchProfileRegion::trimmed(edges, Vec::new()).unwrap()
}

fn divided_rectangle() -> (Vec<SketchProfileRegion>, Vec<SketchProfileRegion>) {
    let whole = vec![region(
        ["a", "b", "c", "d"]
            .map(|id| edge(id, [0.0, 1.0], false))
            .into(),
    )];
    let divided = vec![
        region(vec![
            edge("a", [0.0, 0.5], false),
            edge("divider", [0.0, 1.0], false),
            edge("c", [0.5, 1.0], false),
            edge("d", [0.0, 1.0], false),
        ]),
        region(vec![
            edge("a", [0.5, 1.0], false),
            edge("b", [0.0, 1.0], false),
            edge("c", [0.0, 0.5], false),
            edge("divider", [0.0, 1.0], true),
        ]),
    ];
    (whole, divided)
}

#[test]
fn subdivision_cancels_internal_uses_and_preserves_complete_curve_intervals() {
    let (whole, divided) = divided_rectangle();
    assert!(boundaries_agree(&whole, &divided, &[]));
    assert!(!boundaries_agree(&whole, &divided[..1], &[]));
}

#[test]
fn interval_gaps_overlaps_and_traversal_conflicts_refuse_the_certificate() {
    let (whole, divided) = divided_rectangle();
    for (range, reversed) in [([0.6, 1.0], false), ([0.4, 1.0], false), ([0.5, 1.0], true)] {
        let mut changed = divided.clone();
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = &mut changed[1] else {
            panic!("trimmed region")
        };
        outer_boundary[0] = edge("a", range, reversed);
        assert!(!boundaries_agree(&whole, &changed, &[]));
    }
    let mut duplicate = divided.clone();
    duplicate.push(divided[0].clone());
    assert!(!boundaries_agree(&whole, &duplicate, &[]));
}

#[test]
fn pieces_of_one_curve_join_against_its_parameter_too() {
    let whole = [region(vec![
        edge("arc", [2.0, 0.0], false),
        edge("chord", [0.0, 1.0], false),
    ])];
    let divided = [
        region(vec![
            edge("arc", [2.0, 1.5], false),
            edge("divider", [0.0, 1.0], false),
        ]),
        region(vec![
            edge("divider", [0.0, 1.0], true),
            edge("arc", [1.5, 0.0], false),
            edge("chord", [0.0, 1.0], false),
        ]),
    ];
    assert!(boundaries_agree(&whole, &divided, &[]));
    let turned = [region(vec![
        edge("arc", [0.0, 2.0], false),
        edge("chord", [0.0, 1.0], false),
    ])];
    assert!(!boundaries_agree(&whole, &turned, &[]));
}

#[test]
fn stored_rings_are_whole_boundaries_of_one_region() {
    let ring = |outer| DesignProfileCurveLoop {
        entries: Vec::new(),
        outer,
    };
    let members = |names: &[&str]| -> Vec<SketchEntityUse> {
        let use_ = |name: &&str| SketchEntityUse {
            entity: edge(name, [0.0, 1.0], false).entity,
            reversed: false,
        };
        names.iter().map(use_).collect()
    };
    let boundary = |names: [&str; 2]| Vec::from(names.map(|name| edge(name, [0.0, 1.0], false)));
    let holed =
        [SketchProfileRegion::trimmed(boundary(["a", "b"]), vec![boundary(["c", "d"])]).unwrap()];
    let outer_then_hole = [ring(true), ring(false)];
    let whole = [members(&["a", "b"]), members(&["d", "c"])];
    assert!(rings_are_boundaries(&outer_then_hole, &whole, &holed));
    let hole_then_outer = [ring(false), ring(true)];
    assert!(!rings_are_boundaries(&hole_then_outer, &whole, &holed));
    let partial = [members(&["a"]), members(&["d", "c"])];
    assert!(!rings_are_boundaries(&outer_then_hole, &partial, &holed));
    let twice = [holed[0].clone(), holed[0].clone()];
    assert!(!rings_are_boundaries(&outer_then_hole, &whole, &twice));
}

#[test]
fn circle_pieces_crossing_zero_join_modulo_one_turn() {
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::Length;
    use std::f64::consts::TAU;
    let circle = SketchEntity::new(
        edge("arc", [0.0, 1.0], false).entity,
        SketchId::mint("synthetic:test:sketch#wrap").unwrap(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    );
    let whole = [region(vec![
        edge("arc", [5.0, 1.0 + TAU], false),
        edge("chord", [0.0, 1.0], false),
    ])];
    let divided = [region(vec![
        edge("arc", [5.0, 0.3 + TAU], false),
        edge("arc", [0.3, 1.0], false),
        edge("chord", [0.0, 1.0], false),
    ])];
    assert!(boundaries_agree(&whole, &divided, &[circle]));
    assert!(
        !boundaries_agree(&whole, &divided, &[]),
        "non-periodic curves must not join modulo one turn"
    );
}

#[test]
fn full_circle_split_across_zero_normalizes_to_zero_tau() {
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::Length;
    use std::f64::consts::TAU;
    let circle = SketchEntity::new(
        edge("arc", [0.0, 1.0], false).entity,
        SketchId::mint("synthetic:test:sketch#full-wrap").unwrap(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    );
    let split_fwd = [region(vec![
        edge("arc", [5.0, 0.3 + TAU], false),
        edge("arc", [0.3, 5.0], false),
    ])];
    let zero_tau = [region(vec![edge("arc", [0.0, TAU], false)])];
    let shifted_fwd = [region(vec![edge("arc", [5.0, 5.0 + TAU], false)])];
    assert!(boundaries_agree(
        &split_fwd,
        &zero_tau,
        std::slice::from_ref(&circle)
    ));
    assert!(boundaries_agree(
        &split_fwd,
        &shifted_fwd,
        std::slice::from_ref(&circle)
    ));
    // Shift the interior seam by 1 ULP so `joined` leaves two pieces and `outline`
    // enters the `wrapped` branch before normalizing to `[0, TAU]`.
    let seam_hi = f64::from_bits(5.0_f64.to_bits() + 1);
    let wrapped_fwd = [region(vec![
        edge("arc", [seam_hi, 0.3 + TAU], false),
        edge("arc", [0.3, 5.0], false),
    ])];
    assert!(boundaries_agree(
        &wrapped_fwd,
        &zero_tau,
        std::slice::from_ref(&circle)
    ));
    assert!(boundaries_agree(
        &wrapped_fwd,
        &shifted_fwd,
        std::slice::from_ref(&circle)
    ));
    let split_desc = [region(vec![
        edge("arc", [0.3 + TAU, 5.0], false),
        edge("arc", [5.0, 0.3], false),
    ])];
    let tau_zero = [region(vec![edge("arc", [TAU, 0.0], false)])];
    let shifted_desc = [region(vec![edge("arc", [5.0 + TAU, 5.0], false)])];
    assert!(boundaries_agree(
        &split_desc,
        &tau_zero,
        std::slice::from_ref(&circle)
    ));
    assert!(boundaries_agree(
        &split_desc,
        &shifted_desc,
        std::slice::from_ref(&circle)
    ));
    let wrapped_desc = [region(vec![
        edge("arc", [0.3 + TAU, seam_hi], false),
        edge("arc", [5.0, 0.3], false),
    ])];
    assert!(boundaries_agree(
        &wrapped_desc,
        &tau_zero,
        std::slice::from_ref(&circle)
    ));
    assert!(boundaries_agree(
        &wrapped_desc,
        &shifted_desc,
        std::slice::from_ref(&circle)
    ));
    assert!(!boundaries_agree(&split_fwd, &tau_zero, &[circle]));
}
