// SPDX-License-Identifier: Apache-2.0
//! Placement of a sketch-block instance.

use crate::classification::{classify, FeatureClass};
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};
use crate::resolved_features::reference_geometry::sketch_block_identity_normalization_origin;
use crate::resolved_features::scalars::feature_object_name;
use cadmpeg_ir::transform::Transform;

use crate::history::literals::parse_point3_mm;

pub(crate) fn sketch_block_placement(
    feature: &Feature,
    history: &FeatureHistory,
    lanes: &[FeatureInputLane],
) -> Option<Transform> {
    let origin = parse_point3_mm(feature.properties.get("BlockOrigin")?)?.get();
    let source = feature.source_value()?;
    let mut proven = false;
    for lane in lanes {
        let Some(name) = feature_object_name(feature, lane) else {
            if lane
                .names
                .iter()
                .any(|name| name.object_id.and_then(ObjectId::value) == Some(source))
            {
                return None;
            }
            continue;
        };
        let start = usize::try_from(name.offset).ok()?;
        let end = lane
            .names
            .iter()
            .filter(|other| {
                other.offset > name.offset
                    && other.object_id.and_then(ObjectId::value).is_some_and(|id| {
                        history.features.iter().any(|candidate| {
                            candidate.source_value() == Some(id)
                                && classify(candidate) == Some(FeatureClass::SketchBlockInstance)
                        })
                    })
            })
            .filter_map(|other| usize::try_from(other.offset).ok())
            .min()
            .unwrap_or(lane.native_payload.len());
        let stored =
            sketch_block_identity_normalization_origin(&lane.native_payload, start, end, source)?;
        if (stored.x - origin.x).abs() > 1e-8
            || (stored.y - origin.y).abs() > 1e-8
            || (stored.z - origin.z).abs() > 1e-8
        {
            return None;
        }
        proven = true;
    }
    if !proven {
        return None;
    }
    Transform::affine([
        [1.0, 0.0, 0.0, origin.x],
        [0.0, 1.0, 0.0, origin.y],
        [0.0, 0.0, 1.0, origin.z],
    ])
}
