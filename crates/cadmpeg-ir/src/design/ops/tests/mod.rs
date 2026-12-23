// SPDX-License-Identifier: Apache-2.0
//! Strict round trips, wire forms, and schemas of the sketch, datum, and
//! shared operation types.

mod datum;
mod shared;
pub(in crate::design) mod sketch;
mod unit_variants;

use crate::design::ops::shared::tests::fixtures::lit;
use crate::design::options::{NativeOption, NativeOptions};
use crate::math::Point2;
use crate::units::FinitePoint2;

fn point2(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

fn native_options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("f3d:point_flags"),
        NativeOption::Integer(lit(5)),
    )])
}
