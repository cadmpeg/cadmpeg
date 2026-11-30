// SPDX-License-Identifier: Apache-2.0
//! The operations of datums.

use cadmpeg_ir::design::feature::FeatureOperation;

use super::super::read::Read;
use crate::records::Feature;

pub(super) fn read(_record: &Feature, _read: &Read<'_>) -> Option<FeatureOperation> {
    None
}
