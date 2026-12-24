// SPDX-License-Identifier: Apache-2.0
//! Placement of a sketch-block instance, in its host and in the plane of the
//! copies.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveReal};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::FinitePoint2;

use crate::classification::{classify, FeatureClass};
use crate::design_read::sketches::Sketch;
use crate::history::literals::parse_point3_mm;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, ObjectId};
use crate::resolved_features::reference_geometry::sketch_block_identity_normalization_origin;
use crate::resolved_features::scalars::feature_object_name;

const EPS_BLOCK_ORIGIN_AGREEMENT: f64 = 1.0e-8;

/// How far a block placement may leave the plane of the copies: its axes by
/// the sine of the angle, and its origin by the distance over one plus the
/// distance between the two origins.
const EPS_BLOCK_IN_PLANE: f64 = 1.0e-8;

/// The key of a sketch assembled from the instances of a block sequence,
/// after the `#` of its identifier. Such a sketch lies in the plane the first
/// instance establishes. Any other sketch that holds block copies is the
/// owning profile's own sketch.
pub(crate) const BLOCK_PROFILE_SKETCH_KEY: &str = "block-profile:";

/// The plane of a sketch that holds the copies of a block, in the coordinates
/// that a block placement maps into.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockPlane {
    pub(crate) origin: Point3,
    pub(crate) normal: Vector3,
    pub(crate) u_axis: Vector3,
    v_axis: Vector3,
}

/// A block placement in the plane of the copies.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockInPlane {
    /// The map from the coordinates of the definition into the coordinates of
    /// the plane.
    pub(crate) transform: Transform2,
    /// The image of the origin of the definition.
    pub(crate) insertion: FinitePoint2,
    /// The angle from the `u` axis of the sketch to the image of the `u` axis
    /// of the definition.
    pub(crate) angle: Angle,
    pub(crate) scale: PositiveReal,
    /// Whether the image of the `v` axis runs a quarter turn clockwise from
    /// the image of the `u` axis.
    pub(crate) mirrored: bool,
}

impl BlockPlane {
    /// The plane of the owning sketch, whose coordinates a placement states.
    pub(crate) const HOST: Self = Self {
        origin: Point3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        normal: Vector3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        u_axis: Vector3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        v_axis: Vector3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
    };

    /// The plane of the copies that `sketch` holds.
    pub(crate) fn of(sketch: &Sketch) -> Option<Self> {
        if !sketch.id.as_str().contains(BLOCK_PROFILE_SKETCH_KEY) {
            return Some(Self::HOST);
        }
        let (origin, normal, u_axis) = sketch.resolved_placement()?;
        let frame = FrameValue::from_normal_and_u_axis(origin, normal, u_axis)?;
        Some(Self {
            origin: frame.origin.get(),
            normal: *frame.z_axis.as_raw(),
            u_axis: *frame.x_axis.as_raw(),
            v_axis: *frame.y_axis.as_raw(),
        })
    }

    /// The plane that the first instance of a block sequence establishes.
    pub(crate) fn of_first(placement: Transform) -> Option<Self> {
        let axis = |axis| placement.apply_vector(axis)?.unit();
        let u_axis = axis(Vector3::new(1.0, 0.0, 0.0))?;
        let normal = u_axis.cross(axis(Vector3::new(0.0, 1.0, 0.0))?).unit()?;
        Some(Self {
            origin: placement.apply_point(Point3::new(0.0, 0.0, 0.0))?.get(),
            normal,
            u_axis,
            v_axis: normal.cross(u_axis).unit()?,
        })
    }

    /// The coordinates of the foot of `point` in the plane.
    pub(crate) fn foot(&self, point: Point3) -> Option<FinitePoint2> {
        let delta = point.vector_from(self.origin);
        FinitePoint2::new(Point2::new(delta.dot(self.u_axis), delta.dot(self.v_axis)))
    }

    /// The coordinates of `point`, where it lies in the plane.
    pub(crate) fn point(&self, point: Point3) -> Option<FinitePoint2> {
        let delta = point.vector_from(self.origin);
        (delta.dot(self.normal).abs() <= EPS_BLOCK_IN_PLANE * (1.0 + delta.norm()))
            .then(|| self.foot(point))?
    }

    /// The rotation, the scale and the shift of `placement`, where it is a
    /// similarity that keeps the definition in the plane.
    pub(crate) fn place(&self, placement: Transform) -> Option<BlockInPlane> {
        let scale = placement.similarity(EPS_BLOCK_IN_PLANE)?.scale;
        let insertion = self.point(placement.apply_point(Point3::new(0.0, 0.0, 0.0))?.get())?;
        let u = placement.apply_vector(Vector3::new(1.0, 0.0, 0.0))?;
        let v = placement.apply_vector(Vector3::new(0.0, 1.0, 0.0))?;
        let leaves = |axis: Vector3| axis.dot(self.normal).abs() > EPS_BLOCK_IN_PLANE * scale.get();
        if leaves(u.get()) || leaves(v.get()) {
            return None;
        }
        let along = |axis: Vector3| [u.dot(axis), v.dot(axis)];
        let ([uu, vu], [uv, vv]) = (along(self.u_axis), along(self.v_axis));
        Some(BlockInPlane {
            transform: Transform2::affine([[uu, vu, insertion.u], [uv, vv, insertion.v]])?,
            insertion,
            angle: Angle::new(uv.atan2(uu))?,
            scale,
            mirrored: u.cross(v.get()).dot(self.normal) < 0.0,
        })
    }
}

/// The map from the coordinates of a block definition into the coordinates of
/// its owning sketch that an instance states.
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
    use super::{sketch_block_placement, BlockPlane};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::transform::Transform;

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
    fn a_placement_in_the_host_plane_is_a_turn_a_scale_and_a_shift() {
        let place = |rows| BlockPlane::HOST.place(Transform::affine(rows).unwrap());
        let turned = place([
            [0.0, -2.0, 0.0, 0.0],
            [2.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 2.0, 0.0],
        ])
        .unwrap();
        assert_eq!(turned.insertion.get(), Point2::new(0.0, 20.0));
        assert_eq!(turned.angle.get(), std::f64::consts::FRAC_PI_2);
        assert_eq!(turned.scale.get(), 2.0);
        assert_eq!(
            turned.transform.affine_rows(),
            [[0.0, -2.0, 0.0], [2.0, 0.0, 20.0]]
        );
        assert!(!turned.mirrored);
        // A mirrored instance is a half turn about an axis of the plane.
        let mirrored = place([
            [-1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ])
        .unwrap();
        assert!(mirrored.mirrored);
        assert_eq!(
            mirrored.transform.affine_rows(),
            [[-1.0, 0.0, 3.0], [0.0, 1.0, 0.0]]
        );
        let sheared = [
            [1.0, 1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let tilted = [
            [1.0, 0.0, 0.0, 12.0],
            [0.0, 0.0, -1.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        let lifted = [
            [1.0, 0.0, 0.0, 12.0],
            [0.0, 1.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 1.0],
        ];
        for outside in [sheared, tilted, lifted] {
            assert!(place(outside).is_none());
        }
        let first = BlockPlane::of_first(Transform::affine(tilted).unwrap()).unwrap();
        let own = first.place(Transform::affine(tilted).unwrap()).unwrap();
        assert_eq!(own.insertion.get(), Point2::new(0.0, 0.0));
        assert_eq!(own.angle.get(), 0.0);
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
