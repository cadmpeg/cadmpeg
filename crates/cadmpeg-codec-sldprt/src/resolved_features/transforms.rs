//! Marker-to-sketch transform selection.

use super::grid::{quantize, GridCoordinate, GridPoint};

use crate::design_read::nodes::Node;
use crate::design_read::relations::SketchLocus;
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

const EPS_TRANSFORMS_AXIS_ALIGNED_SKETCH_FRAME_MARKER_TRANSFORM_E8: f64 = 1.0e-8;
const EPS_TRANSFORMS_AFFINE_SKETCH_FRAME_MARKER_TRANSFORM_E8: f64 = 1.0e-8;
const EPS_TRANSFORMS_DIMENSIONED_CIRCLE_SURFACE_TRANSFORMS_E8: f64 = 1.0e-8;
const EPS_TRANSFORMS_LOCAL_PAIR_FRAME_E8: f64 = 1.0e-8;

/// The origin, the normal and the u axis of a sketch in model space.
pub(crate) type Frame = (FinitePoint3, FiniteVector3, FiniteVector3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MarkerTransform {
    axes: Axes,
    translation: (i64, i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Negative,
    Positive,
}

impl Sign {
    fn value(self) -> i8 {
        match self {
            Self::Negative => -1,
            Self::Positive => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axes {
    Aligned { swap: bool, u: Sign, v: Sign },
    Affine([i64; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProfileAxis {
    U,
    V,
}

impl MarkerTransform {
    /// The transform that turns the pair half a turn about the frame origin.
    fn half_turn() -> Self {
        Self {
            axes: Axes::Aligned {
                swap: false,
                u: Sign::Negative,
                v: Sign::Negative,
            },
            translation: (0, 0),
        }
    }

    pub(super) fn identity() -> Self {
        Self {
            axes: Axes::Aligned {
                swap: false,
                u: Sign::Positive,
                v: Sign::Positive,
            },
            translation: (0, 0),
        }
    }

    pub(super) fn apply_axes(self, point: impl Into<GridPoint>) -> Option<(i64, i64)> {
        let point = point.into().cells()?;
        match self.axes {
            Axes::Affine([uu, uv, vu, vv]) => {
                const SCALE: i128 = 1_000_000_000_000;
                let u = i128::from(uu) * i128::from(point.0) + i128::from(uv) * i128::from(point.1);
                let v = i128::from(vu) * i128::from(point.0) + i128::from(vv) * i128::from(point.1);
                let rounded = |value: i128| {
                    let adjustment = if value < 0 { -(SCALE / 2) } else { SCALE / 2 };
                    i64::try_from((value + adjustment) / SCALE).ok()
                };
                Some((rounded(u)?, rounded(v)?))
            }
            Axes::Aligned { swap, u, v } => {
                let point = if swap { (point.1, point.0) } else { point };
                Some((
                    i64::try_from(i128::from(point.0) * i128::from(u.value())).ok()?,
                    i64::try_from(i128::from(point.1) * i128::from(v.value())).ok()?,
                ))
            }
        }
    }

    pub(super) fn apply(self, point: impl Into<GridPoint>) -> Option<(i64, i64)> {
        let point = self.apply_axes(point)?;
        Some((
            point.0.checked_add(self.translation.0)?,
            point.1.checked_add(self.translation.1)?,
        ))
    }

    pub(super) fn profile_axis_for_native(self, native_axis: usize) -> Option<ProfileAxis> {
        let native_axis = match native_axis {
            0 => ProfileAxis::U,
            1 => ProfileAxis::V,
            _ => return None,
        };
        match self.axes {
            Axes::Affine([uu, uv, vu, vv]) => {
                const SCALE: i64 = 1_000_000_000_000;
                let (u, v) = match native_axis {
                    ProfileAxis::U => (uu, vu),
                    ProfileAxis::V => (uv, vv),
                };
                match (u, v) {
                    (u, 0) if u.abs() == SCALE => Some(ProfileAxis::U),
                    (0, v) if v.abs() == SCALE => Some(ProfileAxis::V),
                    _ => None,
                }
            }
            Axes::Aligned { swap, .. } => Some(match (swap, native_axis) {
                (false, ProfileAxis::U) | (true, ProfileAxis::V) => ProfileAxis::U,
                (false, ProfileAxis::V) | (true, ProfileAxis::U) => ProfileAxis::V,
            }),
        }
    }
}

/// The principal planes in whose component frames the marker pairs of a
/// sketch are sketch coordinates.
pub(crate) const PRINCIPAL_COMPONENTS: [(crate::classification::PrincipalPlane, &str); 2] = [
    (
        crate::classification::PrincipalPlane::Top,
        "principal-top-component",
    ),
    (
        crate::classification::PrincipalPlane::Right,
        "principal-right-component",
    ),
];

/// Whether `frame` is a principal component frame.
fn principal_component_frame(frame: (Point3, Vector3, Vector3)) -> bool {
    PRINCIPAL_COMPONENTS
        .into_iter()
        .any(|(plane, _)| super::compact_reference_planes::principal_sketch_frame(plane) == frame)
}

/// Records on `node` that its sketch's marker pairs are sketch coordinates in
/// the frame of the principal plane `component`, which the profile's own
/// principal-plane component record names (`PlaneBinding::Principal`).
pub(super) fn record_component_marker_coordinates(
    node: &mut Node,
    component: Option<crate::classification::PrincipalPlane>,
) {
    if let Some(component) = component {
        if PRINCIPAL_COMPONENTS
            .into_iter()
            .any(|(plane, _)| plane == component)
        {
            node.component = Some(component);
        }
    }
}

pub(super) fn component_sketch_marker_transform(
    sketch: &crate::design_read::sketches::Sketch,
    quantum: f64,
    local: bool,
) -> Option<MarkerTransform> {
    match sketch.resolved_placement() {
        Some(frame) => frame_marker_transform(&sketch.id, frame, quantum, local),
        None => Some(MarkerTransform::identity()),
    }
}

/// The transform that `frame` gives the feature-input marker pair of
/// `sketch`, whose own principal-plane component record gave the frame where
/// the pair is `local`.
pub(super) fn frame_marker_transform(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    frame: Frame,
    quantum: f64,
    local: bool,
) -> Option<MarkerTransform> {
    let (origin, normal, u_axis) = frame;
    let (origin, normal, u_axis) = (origin.get(), normal.get(), u_axis.get());
    if local && principal_component_frame((origin, normal, u_axis))
        || support_plane_sketch_kind(sketch) && local_pair_frame(origin, normal, u_axis)
    {
        return Some(MarkerTransform::identity());
    }
    if support_plane_sketch_kind(sketch) && turned_right_frame(origin, normal, u_axis) {
        return Some(MarkerTransform::half_turn());
    }
    axis_aligned_sketch_frame_marker_transform(frame, quantum)
        .or_else(|| affine_sketch_frame_marker_transform(frame, quantum))
}

pub(super) fn feature_sketch_marker_transform(
    sketch: &crate::design_read::sketches::Sketch,
    quantum: f64,
    nodes: &[Node],
) -> Option<MarkerTransform> {
    component_sketch_marker_transform(sketch, quantum, local_markers(&sketch.id, nodes))
}

/// Whether the marker pairs of `sketch` are sketch coordinates in the frame
/// of the principal plane that its feature names.
pub(super) fn local_markers(sketch: &cadmpeg_ir::design::ids::SketchId, nodes: &[Node]) -> bool {
    nodes
        .iter()
        .any(|node| node.component.is_some() && node.sketch() == Some(sketch))
}

/// The transform the sketch placement gives the feature-input marker pair. On
/// the frame of a support plane whose frame family `local_pair_frame` admits,
/// the pair is the local sketch coordinate (`sldprt.md` §2); on a frame that
/// `turned_right_frame` admits, it is the local coordinate of the Right frame;
/// on any other frame it is the model-component reading.
pub(super) fn sketch_frame_marker_transform(
    sketch: &crate::design_read::sketches::Sketch,
    quantum: f64,
) -> Option<MarkerTransform> {
    component_sketch_marker_transform(sketch, quantum, false)
}

fn axis_aligned_sketch_frame_marker_transform(
    (origin, normal, u_axis): Frame,
    quantum: f64,
) -> Option<MarkerTransform> {
    let normal = [normal.x, normal.y, normal.z];
    let u_axis = [u_axis.x, u_axis.y, u_axis.z];
    let v_axis = [
        normal[1] * u_axis[2] - normal[2] * u_axis[1],
        normal[2] * u_axis[0] - normal[0] * u_axis[2],
        normal[0] * u_axis[1] - normal[1] * u_axis[0],
    ];
    let origin = [origin.x, origin.y, origin.z];
    let axis = |vector: [f64; 3]| {
        let mut matches = vector
            .iter()
            .enumerate()
            .filter(|(_, value)| {
                (value.abs() - 1.0).abs()
                    <= EPS_TRANSFORMS_AXIS_ALIGNED_SKETCH_FRAME_MARKER_TRANSFORM_E8
            })
            .map(|(index, value)| {
                (
                    index,
                    if *value < 0.0 {
                        Sign::Negative
                    } else {
                        Sign::Positive
                    },
                )
            });
        let (index, sign) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        vector
            .iter()
            .enumerate()
            .all(|(candidate, value)| {
                candidate == index
                    || value.abs() <= EPS_TRANSFORMS_AXIS_ALIGNED_SKETCH_FRAME_MARKER_TRANSFORM_E8
            })
            .then_some((index, sign))
    };
    let (normal_axis, _) = axis(normal)?;
    let mut native_axes = (0..3).filter(|candidate| *candidate != normal_axis);
    let first_native_axis = native_axes.next()?;
    let second_native_axis = native_axes.next()?;
    let (u_axis_index, u_sign) = axis(u_axis)?;
    let (v_axis_index, v_sign) = axis(v_axis)?;
    if u_axis_index == normal_axis || v_axis_index == normal_axis || u_axis_index == v_axis_index {
        return None;
    }
    let swap = match (u_axis_index, v_axis_index) {
        (u, v) if u == first_native_axis && v == second_native_axis => false,
        (u, v) if u == second_native_axis && v == first_native_axis => true,
        _ => return None,
    };
    Some(MarkerTransform {
        axes: Axes::Aligned {
            swap,
            u: u_sign,
            v: v_sign,
        },
        translation: quantize(
            Point2::new(
                -origin[u_axis_index] * f64::from(u_sign.value()),
                -origin[v_axis_index] * f64::from(v_sign.value()),
            ),
            quantum,
        )
        .cells()?,
    })
}

/// The sketch-id kind of a marker profile sketch.
pub(super) const MARKER_SKETCH_KIND: &str = "markers";
/// The sketch-id kind of a compact profile sketch.
pub(super) const COMPACT_SKETCH_KIND: &str = "compact";
/// The sketch-id kind of a legacy-configuration profile sketch.
pub(super) const LEGACY_CONFIG_SKETCH_KIND: &str = "legacy-config";

/// Whether the sketch comes from a path that places it on the frame of its
/// support plane: the marker and compact sketches (`feature_input_sketch_frame`)
/// and the legacy-configuration sketches (the same table, or the unique frame of
/// their lane). `bore:` sketches take their frame from the same table but project
/// their points from model space, so their pair is not a sketch coordinate.
fn support_plane_sketch_kind(sketch: &cadmpeg_ir::design::ids::SketchId) -> bool {
    sketch
        .as_str()
        .strip_prefix("sldprt:model:sketch#")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(kind, _)| {
            [
                MARKER_SKETCH_KIND,
                COMPACT_SKETCH_KIND,
                LEGACY_CONFIG_SKETCH_KIND,
            ]
            .contains(&kind)
        })
}

/// Whether the feature-input marker pair of a sketch on its support plane's
/// frame is the local sketch coordinate (`sldprt.md` §2): on a frame whose
/// normal is oblique to the model axes; on a frame with `N=+X`, `U=-Z` (the
/// Right frame and its offsets) or `N=-X`, `U=+Z` whose origin lies on the `X`
/// axis; on a frame with `N=-Z`, `U=-X` whose origin lies on the `Z` axis;
/// and on a frame with `N=+Y` whose origin lies on the `Y` axis, with
/// `U=-X`, or with `U=+X` other than the Top frame itself. On a frame with
/// `N=+X`, `U=+Z` whose origin lies on the `X` axis, `turned_right_frame`
/// reads the pair as the local coordinate of the Right frame. On every other
/// axis-parallel frame, the Top frame and the frames whose origin is displaced
/// within the plane among them, the decoder keeps the model-component reading
/// (open item DI-80); a Top sketch that a principal-plane component record
/// places reads locally through `component_sketch_marker_transform`.
fn local_pair_frame(origin: Point3, normal: Vector3, u_axis: Vector3) -> bool {
    const EPS: f64 = EPS_TRANSFORMS_LOCAL_PAIR_FRAME_E8;
    let (normal_length, u_length) = (normal.norm(), u_axis.norm());
    if !(normal_length > f64::EPSILON && u_length > f64::EPSILON) {
        return false;
    }
    let normal = [normal.x, normal.y, normal.z].map(|value| value / normal_length);
    let u_axis = [u_axis.x, u_axis.y, u_axis.z].map(|value| value / u_length);
    if !normal.iter().any(|value| (value.abs() - 1.0).abs() <= EPS) {
        return true;
    }
    let along = |vector: [f64; 3], axis: usize, sign: f64| (vector[axis] * sign - 1.0).abs() <= EPS;
    let on_x_axis = origin.y.abs() <= EPS && origin.z.abs() <= EPS;
    let on_y_axis = origin.x.abs() <= EPS && origin.z.abs() <= EPS;
    let on_z_axis = origin.x.abs() <= EPS && origin.y.abs() <= EPS;
    on_z_axis && along(normal, 2, -1.0) && along(u_axis, 0, -1.0)
        || on_x_axis
            && (along(normal, 0, 1.0) && along(u_axis, 2, -1.0)
                || along(normal, 0, -1.0) && along(u_axis, 2, 1.0))
        || along(normal, 1, 1.0)
            && on_y_axis
            && (along(u_axis, 0, -1.0) || along(u_axis, 0, 1.0) && origin.y.abs() > EPS)
}

/// Whether the frame has `N=+X` and `U=+Z` and its origin lies on the `X`
/// axis. On such a frame the feature-input marker pair of a sketch on its
/// support plane is the local sketch coordinate of the Right frame
/// (`N=+X`, `U=-Z`), the frame turned half a turn about its normal
/// (`sldprt.md` §2).
fn turned_right_frame(origin: Point3, normal: Vector3, u_axis: Vector3) -> bool {
    const EPS: f64 = EPS_TRANSFORMS_LOCAL_PAIR_FRAME_E8;
    let (normal_length, u_length) = (normal.norm(), u_axis.norm());
    if !(normal_length > f64::EPSILON && u_length > f64::EPSILON) {
        return false;
    }
    let normal = [normal.x, normal.y, normal.z].map(|value| value / normal_length);
    let u_axis = [u_axis.x, u_axis.y, u_axis.z].map(|value| value / u_length);
    origin.y.abs() <= EPS
        && origin.z.abs() <= EPS
        && (normal[0] - 1.0).abs() <= EPS
        && (u_axis[2] - 1.0).abs() <= EPS
}

/// The model-component reading of the feature-input marker pair on a frame the
/// decoder computed with an oblique normal: the two model-coordinate components
/// other than the normal's dominant one, lifted onto the plane and projected
/// onto the frame. That reading is open item DI-80.
fn affine_sketch_frame_marker_transform(
    (origin, normal, u_axis): Frame,
    quantum: f64,
) -> Option<MarkerTransform> {
    const SCALE: f64 = 1_000_000_000_000.0;
    let normal = [normal.x, normal.y, normal.z];
    let normal_axis =
        (0..3).max_by(|left, right| normal[*left].abs().total_cmp(&normal[*right].abs()))?;
    let u_axis = [u_axis.x, u_axis.y, u_axis.z];
    let v_axis = [
        normal[1] * u_axis[2] - normal[2] * u_axis[1],
        normal[2] * u_axis[0] - normal[0] * u_axis[2],
        normal[0] * u_axis[1] - normal[1] * u_axis[0],
    ];
    let origin = [origin.x, origin.y, origin.z];
    // The resolved frame holds finite axes and origin; the product axis is
    // computed and can overflow.
    if !(v_axis.into_iter().all(f64::is_finite) && quantum.is_finite() && quantum > 0.0) {
        return None;
    }
    if normal[normal_axis].abs() <= EPS_TRANSFORMS_AFFINE_SKETCH_FRAME_MARKER_TRANSFORM_E8 {
        return None;
    }
    let mut native_axes = (0..3).filter(|candidate| *candidate != normal_axis);
    let first_axis = native_axes.next()?;
    let second_axis = native_axes.next()?;
    let tangent = |axis: usize| {
        let mut value = [0.0; 3];
        value[axis] = 1.0;
        value[normal_axis] = -normal[axis] / normal[normal_axis];
        value
    };
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    let first = tangent(first_axis);
    let second = tangent(second_axis);
    let first_row = quantize(
        Point2::new(dot(first, u_axis) * SCALE, dot(second, u_axis) * SCALE),
        1.0,
    )
    .cells()?;
    let second_row = quantize(
        Point2::new(dot(first, v_axis) * SCALE, dot(second, v_axis) * SCALE),
        1.0,
    )
    .cells()?;
    let matrix = [first_row.0, first_row.1, second_row.0, second_row.1];
    let mut zero_world_delta = [0.0; 3];
    zero_world_delta[first_axis] = -origin[first_axis];
    zero_world_delta[second_axis] = -origin[second_axis];
    zero_world_delta[normal_axis] = -(normal[first_axis] * zero_world_delta[first_axis]
        + normal[second_axis] * zero_world_delta[second_axis])
        / normal[normal_axis];
    Some(MarkerTransform {
        axes: Axes::Affine(matrix),
        translation: quantize(
            Point2::new(dot(zero_world_delta, u_axis), dot(zero_world_delta, v_axis)),
            quantum,
        )
        .cells()?,
    })
}

pub(super) fn marker_transforms_with_frame_fallback(
    candidates: Vec<MarkerTransform>,
    sketch: &crate::design_read::sketches::Sketch,
    quantum: f64,
    nodes: &[Node],
) -> Vec<MarkerTransform> {
    if candidates.is_empty() {
        feature_sketch_marker_transform(sketch, quantum, nodes)
            .into_iter()
            .collect()
    } else {
        candidates
    }
}

pub(super) fn dimensioned_circle_surface_transforms(
    sketch: &crate::design_read::sketches::Sketch,
    surfaces: &[cadmpeg_ir::geometry::Surface],
    circles: &[(impl Copy + Into<GridPoint>, GridCoordinate)],
    quantum: f64,
) -> Vec<MarkerTransform> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    if circles.is_empty() {
        return Vec::new();
    }
    let Some((frame_origin, normal, u_axis)) = sketch.resolved_placement() else {
        return Vec::new();
    };
    let v_axis = cadmpeg_ir::math::Vector3::new(
        normal.y * u_axis.z - normal.z * u_axis.y,
        normal.z * u_axis.x - normal.x * u_axis.z,
        normal.x * u_axis.y - normal.y * u_axis.x,
    );
    let mut targets_by_radius = HashMap::<GridCoordinate, HashSet<GridPoint>>::new();
    for surface in surfaces {
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
        else {
            continue;
        };
        let origin = cylinder_surface.origin().get();
        let axis = cylinder_surface.frame().axis().as_raw();
        let radius = cylinder_surface.radius().get();
        let alignment = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
        if !alignment.is_finite()
            || (alignment.abs() - 1.0).abs()
                > EPS_TRANSFORMS_DIMENSIONED_CIRCLE_SURFACE_TRANSFORMS_E8
        {
            continue;
        }
        let radius_key = GridCoordinate::new(radius, quantum);
        if !circles
            .iter()
            .any(|(_, candidate)| *candidate == radius_key)
        {
            continue;
        }
        let delta = cadmpeg_ir::math::Vector3::new(
            origin.x - frame_origin.x,
            origin.y - frame_origin.y,
            origin.z - frame_origin.z,
        );
        let center = Point2::new(
            delta.x * u_axis.x + delta.y * u_axis.y + delta.z * u_axis.z,
            delta.x * v_axis.x + delta.y * v_axis.y + delta.z * v_axis.z,
        );
        targets_by_radius
            .entry(radius_key)
            .or_default()
            .insert(quantize(center, quantum));
    }
    let mut compatible = HashMap::new();
    for (center, radius) in circles {
        let Some(targets) = targets_by_radius.get(radius) else {
            continue;
        };
        let center = (*center).into();
        compatible.insert(center, targets);
    }
    if compatible.len() != circles.len() {
        return Vec::new();
    }
    let candidates = compatible_marker_transform_candidates(&compatible);
    let mut result = Vec::new();
    for transform in candidates {
        let mut used = HashSet::new();
        let mut complete = true;
        for (center, radius) in circles {
            let Some(center) = transform.apply(*center) else {
                complete = false;
                break;
            };
            if !targets_by_radius
                .get(radius)
                .is_some_and(|targets| targets.contains(&GridPoint::from(center)))
            {
                complete = false;
                break;
            }
            if used.contains(&(*radius, center)) {
                complete = false;
                break;
            }
            used.insert((*radius, center));
        }
        if complete {
            result.push(transform);
        }
    }
    result
}

pub(super) fn dimensioned_circle_transform(
    candidates: &[MarkerTransform],
    circles: &[(impl Copy + Into<GridPoint>, GridCoordinate)],
) -> Option<MarkerTransform> {
    let signature = |transform: MarkerTransform| {
        let mut transformed = Vec::new();
        for (center, radius) in circles {
            let Some(center) = transform.apply(*center) else {
                continue;
            };
            transformed.push((center.0, center.1, *radius));
        }
        transformed.sort_unstable_by(Ord::cmp);
        (transformed.len() == circles.len() && !transformed.is_empty()).then_some(transformed)
    };
    let first = candidates.first()?;
    let first_signature = signature(*first)?;
    for transform in candidates.iter().skip(1) {
        if signature(*transform).as_ref() != Some(&first_signature) {
            return None;
        }
    }
    candidates.iter().copied().min_by_key(|transform| {
        let (swap, u, v, matrix) = match transform.axes {
            Axes::Aligned { swap, u, v } => (swap, u.value(), v.value(), None),
            Axes::Affine(matrix) => (false, 1, 1, Some(matrix)),
        };
        (swap, u, v, matrix, transform.translation)
    })
}

#[cfg(test)]
fn unique_marker_transform(
    marker_points: &HashSet<(i64, i64)>,
    locus_points: &HashSet<(i64, i64)>,
) -> Option<MarkerTransform> {
    let identity = MarkerTransform {
        axes: Axes::Aligned {
            swap: false,
            u: Sign::Positive,
            v: Sign::Positive,
        },
        translation: (0, 0),
    };
    if let Some(transform) = unique_transform_translation(identity, marker_points, locus_points) {
        return Some(transform);
    }
    let mut scored = Vec::new();
    for swap in [false, true] {
        for u_sign in [Sign::Negative, Sign::Positive] {
            for v_sign in [Sign::Negative, Sign::Positive] {
                if !swap && u_sign == Sign::Positive && v_sign == Sign::Positive {
                    continue;
                }
                let transform = MarkerTransform {
                    axes: Axes::Aligned {
                        swap,
                        u: u_sign,
                        v: v_sign,
                    },
                    translation: (0, 0),
                };
                let transformed = marker_points
                    .iter()
                    .filter_map(|point| transform.apply_axes(*point))
                    .collect::<HashSet<_>>();
                let mut translations = HashMap::<(i64, i64), usize>::new();
                for marker in &transformed {
                    for locus in locus_points {
                        let Some(translation) = locus
                            .0
                            .checked_sub(marker.0)
                            .zip(locus.1.checked_sub(marker.1))
                        else {
                            continue;
                        };
                        *translations.entry(translation).or_default() += 1;
                    }
                }
                scored.extend(translations.into_iter().map(|(translation, count)| {
                    (
                        MarkerTransform {
                            translation,
                            ..transform
                        },
                        count,
                    )
                }));
            }
        }
    }
    let maximum = scored
        .iter()
        .map(|(_, count)| *count)
        .max()
        .filter(|count| *count >= 2)?;
    let candidates = scored
        .into_iter()
        .filter_map(|(transform, count)| (count == maximum).then_some(transform))
        .collect::<Vec<_>>();
    if let [transform] = candidates.as_slice() {
        return Some(*transform);
    }
    let mut zero_translation = candidates
        .iter()
        .copied()
        .filter(|transform| transform.translation == (0, 0));
    let first = zero_translation.next()?;
    zero_translation.next().is_none().then_some(first)
}

#[cfg(test)]
fn unique_compatible_marker_transform(
    compatible_locus_points: &HashMap<(i64, i64), HashSet<(i64, i64)>>,
) -> Option<MarkerTransform> {
    let candidates = compatible_marker_transform_candidates(
        &compatible_locus_points
            .iter()
            .map(|(point, loci)| {
                (
                    GridPoint::from(*point),
                    loci.iter()
                        .copied()
                        .map(GridPoint::from)
                        .collect::<HashSet<_>>(),
                )
            })
            .collect::<HashMap<_, _>>(),
    );
    let [transform] = candidates.as_slice() else {
        return None;
    };
    Some(*transform)
}

pub(super) fn compatible_marker_transform_candidates<V, S, VS>(
    compatible_locus_points: &HashMap<GridPoint, V, S>,
) -> Vec<MarkerTransform>
where
    V: Borrow<HashSet<GridPoint, VS>>,
    S: BuildHasher,
    VS: BuildHasher,
{
    let flattened: Vec<(GridPoint, Vec<(i64, i64)>)> = compatible_locus_points
        .iter()
        .filter_map(|(&marker, loci)| {
            let cells: Vec<(i64, i64)> = loci
                .borrow()
                .iter()
                .filter_map(|locus| locus.cells())
                .collect();
            (!cells.is_empty()).then_some((marker, cells))
        })
        .collect();
    let mut translations = HashMap::<(i64, i64), usize, FastBuildHasher>::default();
    let score = |axes: MarkerTransform,
                 translations: &mut HashMap<(i64, i64), usize, FastBuildHasher>| {
        translations.clear();
        for &(marker, ref loci) in &flattened {
            let Some(marker) = axes.apply_axes(marker) else {
                continue;
            };
            for &(lu, lv) in loci {
                let Some(translation) = lu.checked_sub(marker.0).zip(lv.checked_sub(marker.1))
                else {
                    continue;
                };
                *translations.entry(translation).or_default() += 1;
            }
        }
    };
    let identity = MarkerTransform {
        axes: Axes::Aligned {
            swap: false,
            u: Sign::Positive,
            v: Sign::Positive,
        },
        translation: (0, 0),
    };
    score(identity, &mut translations);
    if let Some(transform) = unique_scored_transform(identity, &translations) {
        return vec![transform];
    }
    let mut candidates = Vec::new();
    let mut maximum = 2;
    for swap in [false, true] {
        for u_sign in [Sign::Negative, Sign::Positive] {
            for v_sign in [Sign::Negative, Sign::Positive] {
                if !swap && u_sign == Sign::Positive && v_sign == Sign::Positive {
                    continue;
                }
                let axes = MarkerTransform {
                    axes: Axes::Aligned {
                        swap,
                        u: u_sign,
                        v: v_sign,
                    },
                    translation: (0, 0),
                };
                score(axes, &mut translations);
                let start = candidates.len();
                for (&translation, &count) in &translations {
                    if count < maximum {
                        continue;
                    }
                    if count > maximum {
                        maximum = count;
                        candidates.clear();
                    }
                    candidates.push(MarkerTransform {
                        translation,
                        ..axes
                    });
                }
                if candidates.len() > start + 1 {
                    let sort_from = start.min(candidates.len());
                    candidates[sort_from..].sort_unstable_by_key(|t| t.translation);
                }
            }
        }
    }
    if candidates.len() > 1
        && candidates
            .iter()
            .any(|transform| transform.translation == (0, 0))
    {
        candidates.retain(|transform| transform.translation == (0, 0));
    }
    candidates
}

fn unique_scored_transform(
    axes: MarkerTransform,
    translations: &HashMap<(i64, i64), usize, FastBuildHasher>,
) -> Option<MarkerTransform> {
    let maximum = translations
        .values()
        .copied()
        .max()
        .filter(|count| *count >= 2)?;
    let mut candidates = translations
        .iter()
        .filter_map(|(&translation, &count)| (count == maximum).then_some(translation));
    let translation = candidates.next()?;
    candidates.next().is_none().then_some(MarkerTransform {
        translation,
        ..axes
    })
}

#[cfg(test)]
fn unique_transform_translation(
    transform: MarkerTransform,
    marker_points: &HashSet<(i64, i64)>,
    locus_points: &HashSet<(i64, i64)>,
) -> Option<MarkerTransform> {
    let transformed = marker_points
        .iter()
        .filter_map(|point| transform.apply_axes(*point))
        .collect::<HashSet<_>>();
    let mut translations = HashMap::<(i64, i64), usize>::new();
    for marker in &transformed {
        for locus in locus_points {
            let Some(translation) = locus
                .0
                .checked_sub(marker.0)
                .zip(locus.1.checked_sub(marker.1))
            else {
                continue;
            };
            *translations.entry(translation).or_default() += 1;
        }
    }
    let maximum = translations
        .values()
        .copied()
        .max()
        .filter(|count| *count >= 2)?;
    let mut candidates = translations
        .into_iter()
        .filter_map(|(translation, count)| (count == maximum).then_some(translation));
    let translation = candidates.next()?;
    candidates.next().is_none().then_some(MarkerTransform {
        translation,
        ..transform
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SketchLocusRole {
    Entity,
    Start,
    End,
    Center,
}

impl SketchLocusRole {
    pub(super) const fn of_locus(locus: &SketchLocus) -> Self {
        match locus {
            SketchLocus::Entity(_) => Self::Entity,
            SketchLocus::Start(_) => Self::Start,
            SketchLocus::End(_) => Self::End,
            SketchLocus::Center(_) => Self::Center,
        }
    }

    pub(super) fn copy_locus(self, entity: &SketchEntityId) -> SketchLocus {
        let entity = entity.clone();
        match self {
            Self::Entity => SketchLocus::Entity(entity),
            Self::Start => SketchLocus::Start(entity),
            Self::End => SketchLocus::End(entity),
            Self::Center => SketchLocus::Center(entity),
        }
    }

    pub(super) fn matches(self, locus: &SketchLocus) -> bool {
        self == Self::of_locus(locus)
    }
}

pub(super) fn sketch_entity_locus_points(
    entity: &SketchEntity,
) -> [Option<(Point2, SketchLocusRole)>; 3] {
    let locus = |point: Point2, role| Some((point, role));
    match entity.geometry.definition() {
        SketchGeometryDefinition::Point { position } => {
            [locus(position.get(), SketchLocusRole::Entity), None, None]
        }
        SketchGeometryDefinition::Line { start, end } => [
            locus(start.get(), SketchLocusRole::Start),
            locus(end.get(), SketchLocusRole::End),
            None,
        ],
        SketchGeometryDefinition::Circle { center, .. } => {
            [locus(center.get(), SketchLocusRole::Center), None, None]
        }
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let major_radius = radii.major();
            let minor_radius = radii.minor();
            let mut loci = [locus(center.get(), SketchLocusRole::Center), None, None];
            if let Some([start, end]) = bounds {
                let point = |parameter: f64| {
                    Point2::new(
                        center.u + major_angle.get().cos() * major_radius.get() * parameter.cos()
                            - major_angle.get().sin() * minor_radius.get() * parameter.sin(),
                        center.v
                            + major_angle.get().sin() * major_radius.get() * parameter.cos()
                            + major_angle.get().cos() * minor_radius.get() * parameter.sin(),
                    )
                };
                loci[1] = locus(point(start.get()), SketchLocusRole::Start);
                loci[2] = locus(point(end.get()), SketchLocusRole::End);
            }
            loci
        }
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => [
            locus(center.get(), SketchLocusRole::Center),
            locus(
                Point2::new(
                    center.u + radius.get() * start_angle.get().cos(),
                    center.v + radius.get() * start_angle.get().sin(),
                ),
                SketchLocusRole::Start,
            ),
            locus(
                Point2::new(
                    center.u + radius.get() * end_angle.get().cos(),
                    center.v + radius.get() * end_angle.get().sin(),
                ),
                SketchLocusRole::End,
            ),
        ],
        SketchGeometryDefinition::Nurbs { curve } => {
            let control_points = curve.control_points();
            [
                locus(control_points[0].get(), SketchLocusRole::Start),
                locus(
                    control_points[control_points.len() - 1].get(),
                    SketchLocusRole::End,
                ),
                None,
            ]
        }
        SketchGeometryDefinition::Native { .. } => [None, None, None],
    }
}

pub(super) fn locus_key(locus: &SketchLocus) -> (&str, u8) {
    match locus {
        SketchLocus::Entity(entity) => (entity.as_str(), 0),
        SketchLocus::Start(entity) => (entity.as_str(), 1),
        SketchLocus::End(entity) => (entity.as_str(), 2),
        SketchLocus::Center(entity) => (entity.as_str(), 3),
    }
}

pub(super) fn locus_entity(locus: &SketchLocus) -> &SketchEntityId {
    match locus {
        SketchLocus::Entity(entity)
        | SketchLocus::Start(entity)
        | SketchLocus::End(entity)
        | SketchLocus::Center(entity) => entity,
    }
}

#[derive(Clone, Copy)]
pub(super) enum MarkerEntityFilter<'a> {
    All,
    Lines(&'a [SketchEntity]),
}

pub(super) fn marker_entities<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    marker_id: &'a str,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
    filter: MarkerEntityFilter<'_>,
) -> Result<Vec<SketchEntityId>, cadmpeg_core::CodecError> {
    let sort = matches!(filter, MarkerEntityFilter::All) && markers_by_id.contains_key(marker_id);
    let mut walk = MarkerEntityWalk {
        ctx,
        markers_by_id,
        loci_by_marker,
        filter,
        visited: HashSet::new(),
        settled: HashMap::new(),
        remaining: MARKER_ENTITY_WALK_EXPANSIONS,
    };
    let mut result = walk
        .entities(marker_id)?
        .entities
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if sort {
        sort_marker_entity_ids(&mut result);
    }
    Ok(result)
}

/// The entities one marker resolves to, and whether the walk met a marker
/// already on its path.
struct MarkerEntities<'loci> {
    entities: HashSet<&'loci SketchEntityId>,
    cut_by_path: bool,
}

/// Marker expansions one linked-entity walk performs before it stops.
const MARKER_ENTITY_WALK_EXPANSIONS: usize = 1 << 16;

/// One depth-first walk over marker links.
///
/// A result whose walk met no marker on its path does not depend on the
/// path, so `settled` reuses it for every later visit of that marker. After
/// [`MARKER_ENTITY_WALK_EXPANSIONS`] expansions, each further marker
/// contributes no entities.
struct MarkerEntityWalk<'a, 'loci, 'm, 'f, 'c> {
    ctx: &'m cadmpeg_core::decode::DecodeContext<'c>,
    markers_by_id: &'m HashMap<&'m str, &'a SketchInputEntity>,
    loci_by_marker: &'loci HashMap<String, Vec<SketchLocus>>,
    filter: MarkerEntityFilter<'f>,
    visited: HashSet<&'a str>,
    settled: HashMap<&'a str, HashSet<&'loci SketchEntityId>>,
    remaining: usize,
}

impl<'a, 'loci> MarkerEntityWalk<'a, 'loci, '_, '_, '_> {
    fn entities(
        &mut self,
        marker_id: &'a str,
    ) -> Result<MarkerEntities<'loci>, cadmpeg_core::CodecError> {
        const OPERATION: &str = "resolve SLDPRT linked marker entities";
        let _nesting = self.ctx.enter_nested(OPERATION)?;
        let mut direct = None;
        if let Some(loci) = self.loci_by_marker.get(marker_id) {
            let mut identities = HashSet::new();
            for locus in loci {
                let identity = locus_entity(locus);
                if let MarkerEntityFilter::Lines(entities) = self.filter {
                    let Some(entity) =
                        super::relation_loci::find_profile_entity(entities, identity)
                    else {
                        continue;
                    };
                    if !matches!(
                        entity.geometry.definition(),
                        SketchGeometryDefinition::Line { .. }
                    ) {
                        continue;
                    }
                }
                identities.insert(identity);
            }
            if matches!(self.filter, MarkerEntityFilter::Lines(_)) || identities.len() == 1 {
                return Ok(MarkerEntities {
                    entities: identities,
                    cut_by_path: false,
                });
            }
            direct = Some(identities);
        }
        if let Some(settled) = self.settled.get(marker_id) {
            return Ok(MarkerEntities {
                entities: settled.clone(),
                cut_by_path: false,
            });
        }
        if self.remaining == 0 || !self.visited.insert(marker_id) {
            return Ok(MarkerEntities {
                entities: HashSet::new(),
                cut_by_path: true,
            });
        }
        self.remaining -= 1;
        let result = self.linked_entities(marker_id, direct);
        self.visited.remove(marker_id);
        let result = result?;
        if !result.cut_by_path {
            self.settled.insert(marker_id, result.entities.clone());
        }
        Ok(result)
    }

    fn linked_entities(
        &mut self,
        marker_id: &'a str,
        direct: Option<HashSet<&'loci SketchEntityId>>,
    ) -> Result<MarkerEntities<'loci>, cadmpeg_core::CodecError> {
        let Some(marker) = self.markers_by_id.get(marker_id).copied() else {
            return Ok(MarkerEntities {
                entities: direct.unwrap_or_default(),
                cut_by_path: false,
            });
        };
        let mut selected = direct;
        let mut cut_by_path = false;
        for link in marker.links() {
            if selected.as_ref().is_some_and(HashSet::is_empty) {
                break;
            }
            if link.entity_ref == marker_id
                || (matches!(self.filter, MarkerEntityFilter::Lines(_))
                    && matches!(marker.kind(), SketchInputKind::Relation(_))
                    && super::typed_relations::relation_link_identifies_owner(marker, link))
            {
                continue;
            }
            let candidates = self.entities(&link.entity_ref)?;
            cut_by_path |= candidates.cut_by_path;
            let candidates = candidates.entities;
            if candidates.is_empty() {
                continue;
            }
            let Some(entities) = selected.as_mut() else {
                selected = Some(candidates);
                continue;
            };
            entities.retain(|identity| candidates.contains(identity));
        }
        Ok(MarkerEntities {
            entities: selected.unwrap_or_default(),
            cut_by_path,
        })
    }
}

pub(super) fn sort_marker_entity_ids(entities: &mut Vec<SketchEntityId>) {
    entities.sort_unstable_by(Ord::cmp);
    entities.dedup();
}

#[cfg(test)]
pub(in crate::resolved_features) mod tests;
