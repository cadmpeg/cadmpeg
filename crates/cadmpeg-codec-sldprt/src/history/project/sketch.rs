// SPDX-License-Identifier: Apache-2.0
//! Split-face, cosmetic-thread, and sketch-block projection.

use crate::records::Feature;
use cadmpeg_ir::features::direct_edit::SplitFaceTool;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{CosmeticThreadExtent, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::transform::Transform;

use crate::history::literals::{
    parse_angle_rad, parse_dimension_display_length, parse_point3_mm,
    parse_positive_dimension_length_mm, strip_diameter_modifier,
};

pub(super) fn project_split_face(feature: &Feature) -> Option<FeatureDefinition> {
    if feature.input_class.as_deref() != Some("moPLine_c")
        || feature
            .properties
            .get(crate::resolved_features::operations::SPLIT_LINE_MODE_PROPERTY)
            .map(String::as_str)
            != Some(crate::resolved_features::operations::SPLIT_LINE_PROJECTION_MODE)
    {
        return None;
    }
    let native = feature
        .properties
        .get(crate::resolved_features::operations::SPLIT_LINE_TOOL_PROPERTY)
        .map(String::as_str)?;
    Some(FeatureDefinition::Operation(FeatureOperation::SplitFace {
        targets: FaceSelection::Unresolved,
        tool: SplitFaceTool::Path(PathRef::Native(native.to_owned())),
        method: cadmpeg_ir::features::surfaces::SplitFaceMethod::default(),
    }))
}

pub(super) fn project_cosmetic_thread(feature: &Feature) -> FeatureDefinition {
    let diameter = feature
        .parameters
        .get("D2")
        .and_then(|value| parse_dimension_display_length(value))
        .or_else(|| {
            let mut tagged = feature
                .parameters
                .values()
                .filter(|value| strip_diameter_modifier(value).is_some())
                .filter_map(|value| parse_dimension_display_length(value));
            let diameter = tagged.next()?;
            tagged.next().is_none().then_some(diameter)
        })
        .and_then(|value| cadmpeg_ir::scalar::PositiveLength::try_from(value).ok());
    let extent = match feature.parameters.get("D1") {
        Some(value) => parse_positive_dimension_length_mm(value)
            .map(|length| CosmeticThreadExtent::Blind { length })
            .or_else(|| {
                (parse_angle_rad(value).is_some()
                    || parse_dimension_display_length(value)
                        == Some(cadmpeg_ir::scalar::Length::ZERO))
                .then_some(CosmeticThreadExtent::Through {})
            }),
        None => Some(CosmeticThreadExtent::Through {}),
    };
    FeatureDefinition::Operation(FeatureOperation::CosmeticThread {
        face: feature
            .properties
            .get("Face")
            .cloned()
            .map_or(FaceSelection::Unresolved, FaceSelection::Native),
        diameter,
        extent,
        standard: None,
        designation: None,
        pitch: None,
        modeled: None,
    })
}

pub(crate) fn sketch_block_placement(feature: &Feature) -> Option<Transform> {
    let origin = parse_point3_mm(feature.properties.get("BlockOrigin")?)?.get();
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

    #[test]
    fn block_placement_requires_axes_and_scale() {
        let mut feature = crate::history::tests::feature("instance", Some("25"), 1);
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockOrigin"),
            "0mm,20mm,0mm".into(),
        );
        assert!(sketch_block_placement(&feature).is_none());
        feature.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockAxes"),
            "0,1,0,-1,0,0,0,0,1".into(),
        );
        assert!(sketch_block_placement(&feature).is_none());
        feature
            .properties
            .insert(cadmpeg_core::nonblank_literal!("BlockScale"), "2".into());
        let transform = sketch_block_placement(&feature).unwrap();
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
        let actual = sketch_block_placement(&feature)
            .unwrap()
            .apply_point(Point3::new(4.0, 2.0, 0.0))
            .unwrap()
            .get();
        assert_eq!([actual.x, actual.y], [14.0, 2.0]);
    }
}
