// SPDX-License-Identifier: Apache-2.0
use crate::transform::{Transform, Transform2};

const EPS_ROUNDING: f64 = 1.0e-14;

fn map([x, y, z]: [[f64; 3]; 3]) -> Transform {
    Transform::affine([
        [x[0], x[1], x[2], 7.0],
        [y[0], y[1], y[2], 8.0],
        [z[0], z[1], z[2], 9.0],
    ])
    .expect("finite coefficients")
}

fn turned(factor: f64) -> [[f64; 3]; 3] {
    [[-10.0, 2.0, 11.0], [10.0, -5.0, 10.0], [5.0, 14.0, 2.0]]
        .map(|row| row.map(|value| factor * value / 15.0))
}

#[test]
fn an_exact_scale_is_stated_without_rounding() {
    for scale in [1.0, 0.1, 25.4, 1.0e-3, 3.0e200, 7.0e-200] {
        let fit = map([[0.0, -scale, 0.0], [scale, 0.0, 0.0], [0.0, 0.0, scale]])
            .similarity(0.0)
            .expect("a scaled quarter turn");
        assert_eq!(fit.scale.get(), scale);
        assert_eq!(fit.deviation, 0.0);
        assert!(!fit.mirrored);
    }
}

#[test]
fn a_mirrored_map_is_a_similarity_that_states_its_mirror() {
    let mut rows = turned(2.5);
    for row in &mut rows {
        row[1] = -row[1];
    }
    let fit = map(rows).similarity(EPS_ROUNDING).expect("a similarity");
    assert!((fit.scale.get() - 2.5).abs() <= 2.5 * EPS_ROUNDING);
    assert!(fit.mirrored);
}

#[test]
fn the_deviation_counts_unequal_lengths_and_skew() {
    let stretched = map([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0 + 2.0e-6]]);
    let deviation = 8.0e-6 / 3.0;
    assert!(stretched.similarity(0.99 * deviation).is_none());
    let fit = stretched.similarity(1.01 * deviation).expect("within");
    assert!((fit.deviation - deviation).abs() < 1.0e-10);

    let skewed = map([[1.0, 1.0e-6, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!(skewed.similarity(0.99e-6).is_none());
    assert!(skewed.similarity(1.01e-6).is_some());
}

#[test]
fn a_flat_map_has_a_best_scale_and_a_zero_map_has_none() {
    let flat = map([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]]);
    assert!(flat.similarity(0.5).is_none());
    let fit = flat.similarity(f64::INFINITY).expect("a nonzero map");
    assert!((fit.scale.get() - (2.0_f64 / 3.0).sqrt()).abs() <= EPS_ROUNDING);
    assert!(!fit.mirrored);
    assert!(map([[0.0; 3]; 3]).similarity(f64::INFINITY).is_none());
}

#[test]
fn the_largest_stretch_is_the_largest_singular_value() {
    let golden = f64::midpoint(1.0, 5.0_f64.sqrt());
    let shear = map([[1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!((shear.largest_stretch() - golden).abs() <= EPS_ROUNDING);
    let scaled = map([[3.0e200, 0.0, 0.0], [0.0, -5.0e200, 0.0], [0.0, 0.0, 1.0]]);
    assert!((scaled.largest_stretch() / 5.0e200 - 1.0).abs() <= EPS_ROUNDING);
    assert_eq!(map([[0.0; 3]; 3]).largest_stretch(), 0.0);
}

#[test]
fn a_rotation_and_a_reflection_stretch_by_exactly_one() {
    assert_eq!(map(turned(1.0)).largest_stretch(), 1.0);
    assert_eq!(map(turned(-1.0)).largest_stretch(), 1.0);
}

#[test]
fn a_proper_rigid_transform_is_its_own_nearest_rigid_transform() {
    let rigid = map(turned(1.0));
    assert!(rigid.is_proper_rigid());
    assert_eq!(
        rigid.nearest_rigid(1.0e-6).map(Transform::from),
        Some(rigid)
    );
}

#[test]
fn a_rounded_rotation_becomes_the_nearest_rotation() {
    let exact = turned(1.0);
    let rounded = map(exact.map(|row| row.map(|value| (value * 1.0e4).round() / 1.0e4)));
    assert!(!rounded.is_proper_rigid());
    assert!(rounded.nearest_rigid(1.0e-6).is_none());
    let rigid = rounded.nearest_rigid(1.0e-3).expect("a rounded rotation");
    assert!(rigid.rigid_deviation() <= 1.0e-15);
    assert_eq!(rigid.translation(), rounded.translation());
    for (row, exact) in rigid.affine_rows().iter().zip(exact) {
        for (value, exact) in row.iter().zip(exact) {
            assert!((value - exact).abs() <= 1.0e-4);
        }
    }
}

#[test]
fn the_nearest_rotation_of_a_symmetric_stretch_is_the_identity() {
    let stretch = map([[1.03, 0.01, 0.0], [0.01, 0.98, -0.02], [0.0, -0.02, 1.01]]);
    let rigid = stretch.nearest_rigid(0.1).expect("a small stretch");
    let identity = Transform::identity().with_translation(stretch.translation());
    assert!(rigid.agrees_with(identity, 0.0, 1.0e-15));
}

#[test]
fn a_uniformly_scaled_rotation_factors_into_rotation_and_scale() {
    let scaled = map([[0.0, -2.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]]);
    let (rigid, scale) = scaled.scaled_rigid(1.0e-9).expect("a scaled rotation");
    let quarter = map([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(scale.get(), 2.0);
    assert_eq!(Transform::from(rigid), quarter);
    let stretched = map([[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!(stretched.scaled_rigid(1.0e-9).is_none());
}

#[test]
fn a_rounded_scaled_rotation_gives_the_nearest_rotation() {
    let rounded = map(turned(25.4).map(|row| row.map(|value| (value * 1.0e4).round() / 1.0e4)));
    assert!(rounded.scaled_rigid(1.0e-9).is_none());
    let (rigid, scale) = rounded.scaled_rigid(1.0e-4).expect("a rounded rotation");
    assert!((scale.get() - 25.4).abs() <= 1.0e-4);
    assert!(rigid.rigid_deviation() <= 1.0e-15);
    assert!(rigid.agrees_with(
        map(turned(1.0)).with_translation(rounded.translation()),
        0.0,
        1.0e-5
    ));
}

#[test]
fn a_component_placement_is_a_rounded_similarity() {
    let rounded = map(turned(1.0).map(|row| row.map(|value| (value * 1.0e8).round() / 1.0e8)));
    assert!(!rounded.is_proper_rigid());
    let placement = rounded
        .component_placement(1.0e-6)
        .expect("a rounded rotation");
    assert!(placement.is_proper_rigid());
    for kept in [map(turned(-1.0)), map(turned(2.0)), map(turned(-2.0))] {
        assert_eq!(kept.component_placement(1.0e-6), Some(kept));
    }
    for refused in [
        [[1.0, 0.1, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.0; 3]; 3],
    ] {
        assert!(map(refused).component_placement(1.0e-6).is_none());
    }
}

#[test]
fn a_mirrored_map_has_no_nearest_rigid_transform() {
    assert_eq!(
        map(turned(-1.0)).rigid_deviation(),
        map(turned(1.0)).rigid_deviation()
    );
    assert!(map(turned(-1.0)).nearest_rigid(1.0e-4).is_none());
    assert!(map(turned(-2.0)).scaled_rigid(1.0e-4).is_none());
}

#[test]
fn a_scale_and_an_overflow_are_not_rigid() {
    assert!(map(turned(1.001)).nearest_rigid(1.0e-3).is_none());
    assert_eq!(map(turned(1.0e200)).rigid_deviation(), f64::INFINITY);
    assert!(!map(turned(1.0e200)).is_proper_rigid());
}

#[test]
fn planar_similarity_and_rigid_classification_handle_scale_and_overflow() {
    for scale in [1.0e-200, 1.0e-13, 1.0, 25.4, 3.0e200] {
        let rotated = Transform2::affine([[0.0, -scale, 3.0], [scale, 0.0, -4.0]]).unwrap();
        let fit = rotated.similarity(0.0).expect("scaled quarter turn");
        assert_eq!(fit.scale.get(), scale);
        assert_eq!(fit.deviation, 0.0);
        assert!(!fit.mirrored);

        let reflected = Transform2::affine([[scale, 0.0, 0.0], [0.0, -scale, 0.0]]).unwrap();
        let fit = reflected.similarity(0.0).expect("scaled reflection");
        assert_eq!(fit.scale.get(), scale);
        assert!(fit.mirrored);
    }

    let col1 = Transform2::affine([[1.0, 0.0, 0.0], [0.0, 1.0 + 1.0e-6, 0.0]]).unwrap();
    let col0 = Transform2::affine([[1.0 + 1.0e-6, 0.0, 0.0], [0.0, 1.0, 0.0]]).unwrap();
    assert_eq!(col1.similarity(1.0e-5), col0.similarity(1.0e-5));

    let sheared_large = Transform2::affine([[1.0e155, 0.6e155, 0.0], [0.0, 0.8e155, 0.0]]).unwrap();
    assert!(sheared_large.similarity(1.0e-6).is_none());
    assert!(!sheared_large.is_proper_rigid());
    assert_eq!(sheared_large.rigid_deviation(), f64::INFINITY);

    let quarter = Transform2::affine([[0.0, -1.0, 2.0], [1.0, 0.0, 3.0]]).unwrap();
    assert!(quarter.is_proper_rigid());
    assert_eq!(quarter.rigid_deviation(), 0.0);

    let mirror = Transform2::affine([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0]]).unwrap();
    assert!(!mirror.is_proper_rigid());
    assert_eq!(mirror.rigid_deviation(), 0.0);

    let zero = Transform2::affine([[0.0, 0.0, 1.0], [0.0, 0.0, 2.0]]).unwrap();
    assert!(zero.similarity(f64::INFINITY).is_none());
}

#[test]
fn rigid_within_classifies_proper_reflected_and_non_rigid_transforms() {
    assert_eq!(map(turned(1.0)).rigid_mirrored(1.0e-9), Some(false));
    assert_eq!(map(turned(-1.0)).rigid_mirrored(1.0e-9), Some(true));
    assert_eq!(map(turned(1.001)).rigid_mirrored(1.0e-5), None);
    let slightly_perturbed = map([[1.0, 1.0e-6, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(slightly_perturbed.rigid_mirrored(1.0e-7), None);
    assert_eq!(slightly_perturbed.rigid_mirrored(1.0e-5), Some(false));
}

#[test]
fn columns_that_are_all_longer_by_almost_the_tolerance_are_rigid() {
    let long = 1.0 + 0.45e-9;
    let scaled = |z: f64| map([[long, 0.0, 0.0], [0.0, long, 0.0], [0.0, 0.0, z * long]]);
    assert_eq!(scaled(1.0).rigid_mirrored(1.0e-9), Some(false));
    assert_eq!(scaled(-1.0).rigid_mirrored(1.0e-9), Some(true));
    assert!(scaled(1.0).is_proper_rigid());
    assert!(!scaled(-1.0).is_proper_rigid());
}
