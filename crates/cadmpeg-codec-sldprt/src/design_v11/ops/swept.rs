// SPDX-License-Identifier: Apache-2.0
//! The operations of extrusions, revolutions, sweeps, ribs, lofts and curves.

use cadmpeg_ir::design::feature::FeatureOperation;

use super::super::read::Read;
use crate::records::Feature;

pub(super) fn read(_record: &Feature, _read: &Read<'_>) -> Option<FeatureOperation> {
    None
}
