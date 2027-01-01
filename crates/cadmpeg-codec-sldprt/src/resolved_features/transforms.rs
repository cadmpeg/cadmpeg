//! Marker-to-sketch transform selection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::grid::{located, native_cell, quantize, GridCoordinate, GridPoint};
use crate::frame::Frame;
use crate::sole::sole;

use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::{CurvePoint, SketchLocus};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::math::Point2;

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

const EPS_TRANSFORMS_AXIS_ALIGNED_SKETCH_FRAME_MARKER_TRANSFORM_E8: f64 = 1.0e-8;
const EPS_TRANSFORMS_AFFINE_SKETCH_FRAME_MARKER_TRANSFORM_E8: f64 = 1.0e-8;
const EPS_TRANSFORMS_DIMENSIONED_CIRCLE_SURFACE_TRANSFORMS_E8: f64 = 1.0e-8;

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

impl ProfileAxis {
    pub(super) fn separation(self, first: Point2, second: Point2) -> f64 {
        match self {
            Self::U => (second.u - first.u).abs(),
            Self::V => (second.v - first.v).abs(),
        }
    }
}

impl MarkerTransform {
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
                const HALF_SCALE: i128 = SCALE / 2;
                let u = i128::from(uu)
                    .checked_mul(i128::from(point.0))?
                    .checked_add(i128::from(uv).checked_mul(i128::from(point.1))?)?;
                let v = i128::from(vu)
                    .checked_mul(i128::from(point.0))?
                    .checked_add(i128::from(vv).checked_mul(i128::from(point.1))?)?;
                let rounded = |value: i128| {
                    let adjustment = if value < 0 { -HALF_SCALE } else { HALF_SCALE };
                    i64::try_from(value.checked_add(adjustment)? / SCALE).ok()
                };
                Some((rounded(u)?, rounded(v)?))
            }
            Axes::Aligned { swap, u, v } => {
                let point = if swap { (point.1, point.0) } else { point };
                Some((
                    i64::try_from(i128::from(point.0).checked_mul(i128::from(u.value()))?).ok()?,
                    i64::try_from(i128::from(point.1).checked_mul(i128::from(v.value()))?).ok()?,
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

    /// Where the transform places a cell of the stored coordinates, in millimetres.
    pub(super) fn place(self, cell: impl Into<GridPoint>) -> Option<Point2> {
        located(self.apply(cell)?)
    }

    /// Where the transform places a point stated in metres, in millimetres.
    pub(super) fn place_native(self, position: [f64; 2]) -> Option<Point2> {
        self.place(native_cell(position))
    }

    pub(super) fn profile_axis_for_native(self, native_axis: usize) -> Option<ProfileAxis> {
        let native_axis = match native_axis {
            0 => ProfileAxis::U,
            1 => ProfileAxis::V,
            _ => return None,
        };
        match self.axes {
            Axes::Affine([uu, uv, vu, vv]) => {
                const SCALE: u64 = 1_000_000_000_000;
                let (u, v) = match native_axis {
                    ProfileAxis::U => (uu, vu),
                    ProfileAxis::V => (uv, vv),
                };
                match (u, v) {
                    (u, 0) if u.unsigned_abs() == SCALE => Some(ProfileAxis::U),
                    (0, v) if v.unsigned_abs() == SCALE => Some(ProfileAxis::V),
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

/// The transform that places the marker pairs of a sketch without a fit.
#[derive(Debug, Clone, Copy)]
pub(super) enum SketchFrameTransform {
    /// The transform that the resolved frame of the sketch gives.
    Read(MarkerTransform),
    /// The sketch has no resolved frame, and the pair is placed as it is stored.
    Assumed,
}

impl SketchFrameTransform {
    pub(super) fn transform(self) -> MarkerTransform {
        match self {
            Self::Read(transform) => transform,
            Self::Assumed => MarkerTransform::identity(),
        }
    }

    /// The transform, where a frame gives it.
    pub(super) fn read(self) -> Option<MarkerTransform> {
        match self {
            Self::Read(transform) => Some(transform),
            Self::Assumed => None,
        }
    }
}

/// The transform the sketch placement gives the feature-input marker pair:
/// the local sketch coordinate on the frame of a support plane (`sldprt.md`
/// §2), else the model-component reading. Nothing where a resolved frame gives
/// no reading.
pub(super) fn sketch_frame_marker_transform(
    sketch: &crate::design_read::sketches::Sketch,
    quantum: f64,
) -> Option<SketchFrameTransform> {
    match sketch.resolved_placement() {
        Some(frame) => {
            frame_marker_transform(&sketch.id, frame, quantum).map(SketchFrameTransform::Read)
        }
        None => Some(SketchFrameTransform::Assumed),
    }
}

/// The frame transform of each sketch, from the first record of its identifier.
pub(super) fn sketch_frame_transforms(
    sketches: &[crate::design_read::sketches::Sketch],
    quantum: f64,
) -> HashMap<cadmpeg_ir::design::ids::SketchId, Option<SketchFrameTransform>> {
    let mut frames = HashMap::new();
    for sketch in sketches {
        frames
            .entry(sketch.id.clone())
            .or_insert_with(|| sketch_frame_marker_transform(sketch, quantum));
    }
    frames
}

/// The transform that `frame` gives the feature-input marker pair of
/// `sketch`: the identity for a sketch on its support plane's frame, whose
/// pair is the local sketch coordinate (`sldprt.md` §2), else the
/// model-component reading of the frame (open item DI-80).
pub(super) fn frame_marker_transform(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    frame: Frame,
    quantum: f64,
) -> Option<MarkerTransform> {
    if support_plane_sketch_kind(sketch) {
        return Some(MarkerTransform::identity());
    }
    axis_aligned_sketch_frame_marker_transform(frame, quantum)
        .or_else(|| affine_sketch_frame_marker_transform(frame, quantum))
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
        let (index, sign) = sole(
            vector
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
                }),
        )?;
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

pub(super) const MARKER_SKETCH_KIND: &str = "markers";
pub(super) const COMPACT_SKETCH_KIND: &str = "compact";
pub(super) const LEGACY_CONFIG_SKETCH_KIND: &str = "legacy-config";

fn sketch_kind<'a>(id: &'a str, arena: &str) -> Option<&'a str> {
    let (kind, _) = id.strip_prefix(arena)?.split_once(':')?;
    Some(kind)
}

pub(super) fn is_compact_sketch(sketch: &cadmpeg_ir::design::ids::SketchId) -> bool {
    sketch_kind(sketch.as_str(), "sldprt:model:sketch#") == Some(COMPACT_SKETCH_KIND)
}

pub(super) fn is_compact_sketch_entity(entity: &SketchEntityId) -> bool {
    sketch_kind(entity.as_str(), "sldprt:model:sketch-entity#") == Some(COMPACT_SKETCH_KIND)
}

fn support_plane_sketch_kind(sketch: &cadmpeg_ir::design::ids::SketchId) -> bool {
    let kind = sketch_kind(sketch.as_str(), "sldprt:model:sketch#");
    kind.is_some_and(|kind| {
        [
            MARKER_SKETCH_KIND,
            COMPACT_SKETCH_KIND,
            LEGACY_CONFIG_SKETCH_KIND,
        ]
        .contains(&kind)
    })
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
) -> Vec<MarkerTransform> {
    if candidates.is_empty() {
        sketch_frame_marker_transform(sketch, quantum)
            .map(SketchFrameTransform::transform)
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
    let target_radii = circles
        .iter()
        .map(|(_, radius)| *radius)
        .collect::<HashSet<_>>();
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
        if !target_radii.contains(&radius_key) {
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
                let translations = translation_counts(transform, marker_points, locus_points);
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
    sole(
        candidates
            .iter()
            .copied()
            .filter(|transform| transform.translation == (0, 0)),
    )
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
                let count: &mut usize = translations.entry(translation).or_default();
                if let Some(next) = count.checked_add(1) {
                    *count = next;
                }
            }
        }
    };
    let mut candidates = Vec::new();
    let mut maximum = 2;
    for swap in [false, true] {
        for u_sign in [Sign::Negative, Sign::Positive] {
            for v_sign in [Sign::Negative, Sign::Positive] {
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
                if start
                    .checked_add(1_usize)
                    .is_some_and(|min_len| candidates.len() > min_len)
                {
                    let sort_from = start.min(candidates.len());
                    candidates[sort_from..].sort_unstable_by_key(|t| t.translation);
                }
            }
        }
    }
    let distinct_axes = candidates
        .iter()
        .enumerate()
        .all(|(i, a)| candidates[..i].iter().all(|b| b.axes != a.axes));
    if distinct_axes
        && candidates.len() > 1
        && candidates
            .iter()
            .any(|transform| transform.translation == (0, 0))
    {
        candidates.retain(|transform| transform.translation == (0, 0));
    }
    candidates
}

#[cfg(test)]
fn translation_counts(
    transform: MarkerTransform,
    marker_points: &HashSet<(i64, i64)>,
    locus_points: &HashSet<(i64, i64)>,
) -> HashMap<(i64, i64), usize, FastBuildHasher> {
    let transformed = marker_points
        .iter()
        .filter_map(|point| transform.apply_axes(*point))
        .collect::<HashSet<_>>();
    let mut translations = HashMap::<(i64, i64), usize, FastBuildHasher>::default();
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
    translations
}

#[cfg(test)]
fn unique_scored_transform(
    axes: MarkerTransform,
    translations: &HashMap<(i64, i64), usize, FastBuildHasher>,
) -> Option<MarkerTransform> {
    let maximum = translations
        .values()
        .copied()
        .max()
        .filter(|count| *count >= 2)?;
    let translation = sole(
        translations
            .iter()
            .filter_map(|(&translation, &count)| (count == maximum).then_some(translation)),
    )?;
    Some(MarkerTransform {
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
    let translations = translation_counts(transform, marker_points, locus_points);
    unique_scored_transform(transform, &translations)
}

pub(super) fn sketch_entity_locus_points(
    entity: &SketchEntity,
) -> [Option<(Point2, Option<CurvePoint>)>; 3] {
    let center = match entity.geometry.definition() {
        SketchGeometryDefinition::Point { position } => {
            return [Some((position.get(), None)), None, None];
        }
        SketchGeometryDefinition::Circle { center, .. }
        | SketchGeometryDefinition::Ellipse { center, .. }
        | SketchGeometryDefinition::Arc { center, .. } => Some(center.get()),
        SketchGeometryDefinition::Line { .. }
        | SketchGeometryDefinition::Nurbs { .. }
        | SketchGeometryDefinition::Native { .. } => None,
    };
    let [start, end] = entity
        .geometry
        .ends()
        .map_or([None; 2], |ends| ends.map(Some));
    [
        (center, CurvePoint::Center),
        (start, CurvePoint::Start),
        (end, CurvePoint::End),
    ]
    .map(|(point, role)| Some((point?, Some(role))))
}

#[derive(Clone, Copy)]
pub(super) enum MarkerEntityFilter<'a> {
    All,
    Lines(&'a [SketchEntity]),
}

/// The sketch entities that `marker_id` names through its links. None where
/// the links are too many to follow, as a part of them can name a wrong one.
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
        budget: cadmpeg_core::decode::WorkBudget::new(MARKER_ENTITY_WALK_EXPANSIONS),
    };
    let found = walk.entities(marker_id)?.entities;
    if walk.budget.exhausted() {
        return Ok(Vec::new());
    }
    let mut result = found.into_iter().cloned().collect::<Vec<_>>();
    if sort {
        sort_marker_entity_ids(&mut result);
    }
    Ok(result)
}

struct MarkerEntities<'loci> {
    entities: HashSet<&'loci SketchEntityId>,
    /// The links name entities and no entity is common to them, so that a
    /// marker that links here has none either.
    contradicted: bool,
    cut_by_path: bool,
}

const MARKER_ENTITY_WALK_EXPANSIONS: usize = 1 << 16;

struct MarkerEntityWalk<'a, 'loci, 'm, 'f, 'c> {
    ctx: &'m cadmpeg_core::decode::DecodeContext<'c>,
    markers_by_id: &'m HashMap<&'m str, &'a SketchInputEntity>,
    loci_by_marker: &'loci HashMap<String, Vec<SketchLocus>>,
    filter: MarkerEntityFilter<'f>,
    visited: HashSet<&'a str>,
    settled: HashMap<&'a str, (HashSet<&'loci SketchEntityId>, bool)>,
    budget: cadmpeg_core::decode::WorkBudget,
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
                let identity = locus.entity();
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
                    contradicted: false,
                    cut_by_path: false,
                });
            }
            direct = Some(identities);
        }
        if let Some((entities, contradicted)) = self.settled.get(marker_id) {
            return Ok(MarkerEntities {
                entities: entities.clone(),
                contradicted: *contradicted,
                cut_by_path: false,
            });
        }
        if self.budget.exhausted() || !self.visited.insert(marker_id) {
            return Ok(MarkerEntities {
                entities: HashSet::new(),
                contradicted: false,
                cut_by_path: true,
            });
        }
        if !self.budget.charge() {
            return Ok(MarkerEntities {
                entities: HashSet::new(),
                contradicted: false,
                cut_by_path: true,
            });
        }
        let result = self.linked_entities(marker_id, direct);
        self.visited.remove(marker_id);
        let result = result?;
        if !result.cut_by_path {
            let settled = (result.entities.clone(), result.contradicted);
            self.settled.insert(marker_id, settled);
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
                contradicted: false,
                cut_by_path: false,
            });
        };
        let mut selected = direct;
        let mut contradicted = false;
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
            if candidates.contradicted {
                selected = Some(HashSet::new());
                contradicted = true;
                break;
            }
            let candidates = candidates.entities;
            if candidates.is_empty() {
                continue;
            }
            let Some(entities) = selected.as_mut() else {
                selected = Some(candidates);
                continue;
            };
            entities.retain(|identity| candidates.contains(identity));
            contradicted = entities.is_empty();
        }
        Ok(MarkerEntities {
            entities: selected.unwrap_or_default(),
            contradicted,
            cut_by_path,
        })
    }
}

pub(super) fn sort_marker_entity_ids(entities: &mut Vec<SketchEntityId>) {
    entities.sort_unstable_by(Ord::cmp);
    entities.dedup();
}

#[cfg(test)]
mod profile_axis_tests {
    use super::{Axes, MarkerTransform};

    #[test]
    fn profile_axis_for_native_rejects_i64_min_without_panicking() {
        let transform = MarkerTransform {
            axes: Axes::Affine([i64::MIN, 0, 0, i64::MIN]),
            translation: (0, 0),
        };
        assert_eq!(transform.profile_axis_for_native(0), None);
        assert_eq!(transform.profile_axis_for_native(1), None);
    }
}

#[cfg(test)]
pub(in crate::resolved_features) mod tests;
