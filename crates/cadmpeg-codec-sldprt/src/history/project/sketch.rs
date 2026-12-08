// SPDX-License-Identifier: Apache-2.0
//! Placement of a sketch-block instance.

use crate::classification::{classify, FeatureClass};
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};
use crate::resolved_features::reference_geometry::sketch_block_identity_normalization_origin;
use crate::resolved_features::scalars::feature_object_name;
const EPS_BLOCK_ORIGIN_AGREEMENT: f64 = 1.0e-8;
use cadmpeg_ir::transform::Transform;

use crate::history::literals::parse_point3_mm;

pub(crate) fn sketch_block_placement(
    feature: &Feature,
    history: &FeatureHistory,
    lanes: &[FeatureInputLane],
) -> Option<Transform> {
    let origin = parse_point3_mm(feature.properties.get("BlockOrigin")?)?.get();
    if !feature.properties.contains_key("BlockAxes") {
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
                                    && classify(candidate)
                                        == Some(FeatureClass::SketchBlockInstance)
                            })
                        })
                })
                .filter_map(|other| usize::try_from(other.offset).ok())
                .min()
                .unwrap_or(lane.native_payload.len());
            let stored = sketch_block_identity_normalization_origin(
                &lane.native_payload,
                start,
                end,
                source,
            )?;
            if (stored.x - origin.x).abs() > EPS_BLOCK_ORIGIN_AGREEMENT
                || (stored.y - origin.y).abs() > EPS_BLOCK_ORIGIN_AGREEMENT
                || (stored.z - origin.z).abs() > EPS_BLOCK_ORIGIN_AGREEMENT
            {
                return None;
            }
            proven = true;
        }
        if !proven {
            return None;
        }
        return Transform::affine([
            [1.0, 0.0, 0.0, origin.x],
            [0.0, 1.0, 0.0, origin.y],
            [0.0, 0.0, 1.0, origin.z],
        ]);
    }
    let axes = feature
        .properties
        .get("BlockAxes")?
        .split(',')
        .map(str::parse::<f64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let [ux, uy, uz, vx, vy, vz, nx, ny, nz] = axes.as_slice() else {
        return None;
    };
    let scale = feature.properties.get("BlockScale")?.parse::<f64>().ok()?;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Transform::affine([
        [ux * scale, vx * scale, nx * scale, origin.x],
        [uy * scale, vy * scale, ny * scale, origin.y],
        [uz * scale, vz * scale, nz * scale, origin.z],
    ])
}

#[cfg(test)]
mod tests {
    use super::sketch_block_placement;
    use cadmpeg_ir::math::Point3;

    fn empty_history() -> crate::records::FeatureHistory {
        crate::records::FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: std::collections::BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: Vec::new(),
        }
    }

    #[test]
    fn block_placement_requires_axes_and_scale() {
        let mut feature = crate::history::tests::feature("instance", Some("25"), 1);
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockOrigin"),
            "0mm,20mm,0mm".into(),
        );
        assert!(sketch_block_placement(&feature, &empty_history(), &[]).is_none());
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockAxes"),
            "0,1,0,-1,0,0,0,0,1".into(),
        );
        assert!(sketch_block_placement(&feature, &empty_history(), &[]).is_none());
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("BlockScale"), "2".into());
        let transform = sketch_block_placement(&feature, &empty_history(), &[]).unwrap();
        for (point, expected) in [
            ([0.0, 0.0], [0.0, 20.0]),
            ([4.0, 0.0], [0.0, 28.0]),
            ([4.0, 2.0], [-4.0, 28.0]),
            ([0.0, 2.0], [-4.0, 20.0]),
        ] {
            let actual = transform
                .apply_point(Point3::new(point[0], point[1], 0.0))
                .unwrap()
                .get();
            assert_eq!([actual.x, actual.y], expected);
        }
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockOrigin"),
            "10mm,0mm,0mm".into(),
        );
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockAxes"),
            "1,0,0,0,1,0,0,0,1".into(),
        );
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("BlockScale"), "1".into());
        let actual = sketch_block_placement(&feature, &empty_history(), &[])
            .unwrap()
            .apply_point(Point3::new(4.0, 2.0, 0.0))
            .unwrap()
            .get();
        assert_eq!([actual.x, actual.y], [14.0, 2.0]);
    }
}
