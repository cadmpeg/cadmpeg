// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry the cleared reversal of an extrusion.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::features::extents::ExtrudeDirection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

use super::{Patcher, Unwritable};
use crate::history::configuration::configuration_lane_assignments;
use crate::history::extrude_direction::{configuration_label, label, REVERSE};
use crate::layout::extrusion_end_spec_header::REVERSAL;
use crate::loss::SldprtLossCode;
use crate::resolved_features::terminations::reversed_end_specs;

impl Patcher<'_> {
    /// Writes `0` to the end-spec reversal word of the extrusion `feature`
    /// in every lane that holds it, and drops the attribute of its record
    /// that states the flag. Names each lane outside the active
    /// configuration whose flag it clears: where the part has fewer than two
    /// configurations, every lane holds the model's state.
    pub(super) fn clear_reversal(&mut self, feature: &Feature) -> Result<(), Unwritable> {
        let (history, at) = self.feature_record(feature)?;
        let record = &self.native.feature_histories[history].features[at];
        let anchors = reversed_end_specs(
            self.ctx,
            &self.native.feature_histories,
            &self.native.feature_input_lanes,
        )?
        .remove(&record.id)
        .unwrap_or_default();
        if anchors.is_empty() && !record.properties.contains_key(REVERSE) {
            return Err("no stored end spec states the reversal".into());
        }
        let configurations = &self.written.model.configurations;
        let lane_configurations = configuration_lane_assignments(
            crate::arenas::configurations::slots(configurations),
            &self.native.feature_input_lanes,
        )
        .into_iter()
        .map(|(configuration, lane)| (lane, &configurations[configuration]))
        .collect::<HashMap<_, _>>();
        let mut elsewhere = BTreeMap::new();
        let mut payloads = BTreeMap::new();
        for anchor in &anchors {
            let lane = &self.native.feature_input_lanes[anchor.lane];
            let at = anchor.offset + REVERSAL;
            payloads
                .entry(anchor.lane)
                .or_insert_with(|| lane.native_payload.clone())
                .get_mut(at..at + 4)
                .ok_or("its end spec lies outside its lane")?
                .copy_from_slice(&0_u32.to_le_bytes());
            let id = &lane.id;
            let place = match lane_configurations.get(&anchor.lane) {
                Some(configuration) if configuration.active => continue,
                Some(configuration) => {
                    let state = match configuration
                        .feature_states
                        .get(&feature.id)
                        .map(|state| state.definition.operation())
                    {
                        Some(FeatureOperation::Extrude {
                            direction: ExtrudeDirection::ProfileNormal {},
                            ..
                        }) => {
                            "whose state there travels along the normal over that flag: the \
                             written flag can change that configuration's extrusion"
                        }
                        Some(FeatureOperation::Extrude {
                            direction: ExtrudeDirection::ReversedProfileNormal {},
                            ..
                        }) => {
                            "whose state there travels against the normal: that configuration \
                             is written along it"
                        }
                        _ => {
                            "which states no resolved travel for it: that configuration is \
                             written along it"
                        }
                    };
                    format!(
                        "in lane {id} of configuration {}, {state}",
                        configuration_label(configuration)
                    )
                }
                None if configurations.len() < 2 => continue,
                None => format!(
                    "in lane {id}, which the writer assigns to no configuration: the \
                     configuration that lane holds is written along it"
                ),
            };
            elsewhere.insert(anchor.lane, place);
        }
        for (lane, payload) in payloads {
            self.native.feature_input_lanes[lane].native_payload = payload;
        }
        self.native.feature_histories[history].features[at]
            .properties
            .remove(REVERSE);
        let Some(stated) = self
            .written
            .model
            .features
            .iter_mut()
            .find(|stated| stated.id == feature.id)
        else {
            return Ok(());
        };
        stated.source_properties.remove(REVERSE);
        stated.evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Extrude { direction, .. }) =
                definition
            {
                *direction = ExtrudeDirection::ProfileNormal {};
            }
        });
        let extrusion = label(stated);
        self.losses.extend(elsewhere.into_values().map(|place| {
            SldprtLossCode::WriterExtrudeReversalConfigurationCleared.note(format!(
                "Extrusion {extrusion} is edited to travel along the profile normal, and \
                     the writer also cleared its end-spec reversal flag {place}."
            ))
        }));
        Ok(())
    }
}
