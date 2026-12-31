// SPDX-License-Identifier: Apache-2.0

use std::convert::Infallible;

use super::agree_at_fractions;
use crate::math::Point3;

#[test]
fn a_point_that_does_not_evaluate_leaves_the_question_open() {
    let line = |offset: f64| {
        move |fraction: f64| Ok::<_, Infallible>(Some(Point3::new(fraction, offset, 0.0)))
    };
    assert_eq!(
        agree_at_fractions(line(0.0), line(1.0), 1.0),
        Ok(Some(true))
    );
    assert_eq!(
        agree_at_fractions(line(0.0), line(2.0), 1.0),
        Ok(Some(false))
    );
    assert_eq!(agree_at_fractions(line(0.0), |_| Ok(None), 1.0), Ok(None));
}

#[test]
fn a_distance_that_is_not_a_number_does_not_agree() {
    let agreed = super::agree_at_fractions(
        |_| Ok::<_, std::convert::Infallible>(Some(crate::math::Point3::new(f64::NAN, 0.0, 0.0))),
        |_| Ok(Some(crate::math::Point3::new(0.0, 0.0, 0.0))),
        1.0,
    );
    assert_eq!(agreed, Ok(Some(false)));
}
