// SPDX-License-Identifier: Apache-2.0
//! The renamed rise per revolution of a helix whose text rounds it.

use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;

use super::Entries;
use crate::classification::FeatureClass;
use crate::design_v11::tree::Timeline;
use crate::history::parameters::numbered_dimension;
use crate::records::classify;
use crate::records::FeatureHistory;

/// How far the stored rise of a helix can lie from its stored rise per
/// revolution times its revolutions, relative to it.
const EPS_STORED_RISE: f64 = 1.0e-9;

/// The lengths in metres that `manager` stores for the rise `D3` and for the
/// one renamed dimension of each helix without `D4`, where the first is the
/// second times the revolutions `D5`.
pub(in crate::design_v11) fn exact_lengths(
    histories: &[FeatureHistory],
    timeline: &Timeline,
    entries: &Entries<'_>,
    manager: &HashMap<ParameterId, f64>,
) -> HashMap<ParameterId, f64> {
    let records = histories.iter().flat_map(|history| &history.features);
    records
        .filter(|record| classify(record) == Some(FeatureClass::Helix))
        .filter(|record| !record.parameters.contains_key("D4"))
        .filter_map(|record| {
            let owner = timeline.features_by_record.get(record.id.as_str())?;
            let mut renamed = record
                .parameters
                .keys()
                .map(NonBlankString::as_str)
                .filter(|name| !numbered_dimension(name));
            let name = renamed.next().filter(|_| renamed.next().is_none())?;
            let pitch = entries.owned(owner, name)?;
            let metres = *manager.get(pitch)?;
            let height = entries.owned(owner, "D3")?;
            let rise = *manager.get(height)?;
            let turns = record.parameters.get("D5")?.trim().parse::<f64>().ok()?;
            ((rise.abs() - metres.abs() * turns).abs() <= EPS_STORED_RISE * rise.abs())
                .then(|| [(pitch.clone(), metres), (height.clone(), rise)])
        })
        .flatten()
        .collect()
}
