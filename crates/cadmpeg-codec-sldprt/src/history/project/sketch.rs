// SPDX-License-Identifier: Apache-2.0
//! Placement of a sketch-block instance.

use crate::records::Feature;
use cadmpeg_ir::transform::Transform;

use crate::history::literals::parse_point3_mm;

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
