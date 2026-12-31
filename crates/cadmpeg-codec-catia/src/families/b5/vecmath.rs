// SPDX-License-Identifier: Apache-2.0
//! Coordinate array conversions shared by the b5 parse graph and IR transfer.

use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

pub(super) fn coordinates(point: FinitePoint3) -> [f64; 3] {
    point.get().into()
}

pub(super) fn components(direction: &UnitVector3) -> [f64; 3] {
    (*direction.as_raw()).into()
}
