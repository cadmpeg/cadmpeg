// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the written XT cone half-angle fields.

use super::cone_half_angle_fields;

/// The reader's half-angle of the stated sine and cosine.
fn read(fields: [f64; 2]) -> f64 {
    crate::geometry::cone_half_angle(fields[0], fields[1])
        .expect("the fields state a cone half-angle")
        .get()
}

/// Angles that step across the open interval (0, π/2).
fn angles() -> impl Iterator<Item = f64> {
    (1..20_000_i32).map(|step| f64::from(step) * std::f64::consts::FRAC_PI_2 / 20_000.0)
}

/// Half-angles that the reader takes from stated fields: the sine and cosine
/// of each angle, and the same pair scaled by a factor that keeps the
/// identity within its tolerance.
fn half_angles() -> impl Iterator<Item = f64> {
    angles().flat_map(|angle| {
        let (sine, cosine) = angle.sin_cos();
        [1.0, 1.0 + 3.0e-10].map(|factor| read([sine * factor, cosine * factor]))
    })
}

#[test]
fn written_half_angle_fields_read_back_to_the_stated_half_angle() {
    let mut direct_misses = 0_usize;
    for half_angle in half_angles() {
        assert_eq!(read(cone_half_angle_fields(half_angle)), half_angle);
        if read([half_angle.sin(), half_angle.cos()]) != half_angle {
            direct_misses += 1;
        }
    }
    assert!(direct_misses > 0);
}

#[test]
fn an_angle_off_the_arctangent_image_reads_back_within_one_unit() {
    let mut off_image = 0_usize;
    for angle in angles() {
        let read = read(cone_half_angle_fields(angle));
        assert!(read == angle || read.next_up() == angle || read.next_down() == angle);
        if read != angle {
            off_image += 1;
        }
    }
    assert!(off_image > 0);
}

#[test]
fn written_half_angle_fields_keep_the_direct_values_to_the_scale_factor() {
    for half_angle in half_angles() {
        let fields = cone_half_angle_fields(half_angle);
        let direct = [half_angle.sin(), half_angle.cos()];
        for (field, direct) in fields.into_iter().zip(direct) {
            assert!((field - direct).abs() <= 1.0e-10 * direct.abs());
        }
    }
}
