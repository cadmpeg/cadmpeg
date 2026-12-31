// SPDX-License-Identifier: Apache-2.0
//! The run directions of rectangular patterns, from their copies (§7.3.3).
//!
//! A pattern stores no reading of the sense of a run. The name of a copied
//! face states the steps from the seed to the copy, so each pair of a face and
//! its copy measures the direction against the stored pitch.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::revolved::apex_height;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameTable, TopoName};
use cadmpeg_ir::design::ops::shared::{PatternRun, Spacing};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;

use super::dimensions::FeatureFacts;
use crate::operation::{DirectedRun, Layout};

/// The largest difference between a stored pitch and the distance between two
/// copies. The coordinates of the surfaces are single-precision numbers.
const PITCH_TOLERANCE_MM: f64 = 1.0e-4;
/// The largest sine of the angle between two parallel normals or axes.
const PARALLEL_EPS: f64 = 1.0e-6;
/// The smallest part of a normal outside the span of the others for which it
/// measures a further component of a direction.
const INDEPENDENT_PART: f64 = 0.05;

/// The faces with one name before the copy, by their steps from the seed.
type Copies<'a> = BTreeMap<Vec<i32>, Vec<&'a SolvedSurfaceGeometry>>;

/// A copied face, either directly named or a blend involving one `(pattern, step)`.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum CopyKey<'a> {
    Face(&'a TopoName),
    Blend {
        feature: &'a FeatureId,
        index: Option<u32>,
        stationary: Vec<&'a TopoName>,
        moved: Vec<&'a TopoName>,
    },
}

struct CopyGroup<'a> {
    copies: Copies<'a>,
    stationary: Vec<&'a TopoName>,
}

/// States the direction of each run that the copies in `geometry` fix, and
/// returns the patterns all of whose runs have one.
pub(super) fn state(
    facts: &mut BTreeMap<FeatureId, FeatureFacts>,
    names: &NameTable,
    geometry: &Topology,
) -> BTreeSet<FeatureId> {
    let (plain, copies) = copies(names, geometry);
    let mut settled = BTreeSet::new();
    for (id, fact) in facts {
        let FeatureFacts {
            parameters,
            operands,
            ..
        } = fact;
        let Some(Layout::Rectangular { first, second }) = operands
            .pattern
            .as_deref_mut()
            .map(|pattern| &mut pattern.layout)
        else {
            continue;
        };
        let Some(copies) = copies.get(id) else {
            continue;
        };
        let measure = |axis: usize, directed: &mut DirectedRun| {
            directed.measured = pitch(&directed.run, parameters)
                .and_then(|pitch| direction(copies, &plain, axis, pitch));
            directed.measured.is_some()
        };
        let first = single_instance(&first.run, parameters) || measure(0, first);
        let second = second
            .as_mut()
            .is_none_or(|second| single_instance(&second.run, parameters) || measure(1, second));
        if first && second {
            settled.insert(id.clone());
        }
    }
    settled
}

fn single_instance(run: &PatternRun<Length>, parameters: &[DesignParameter]) -> bool {
    let count = match &run.spacing {
        Spacing::Pitch { count, .. } | Spacing::Span { count, .. } | Spacing::Fit { count, .. } => {
            count.as_ref()
        }
        _ => return false,
    };
    match count {
        Some(Dimension::Literal(1)) => true,
        Some(Dimension::Parameter(id)) => parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .is_some_and(|parameter| match parameter.value {
                Some(ParameterValue::Integer(1)) => true,
                Some(ParameterValue::Number(value)) => value.get() == 1.0,
                _ => false,
            }),
        _ => false,
    }
}

fn pitch(run: &PatternRun<Length>, parameters: &[DesignParameter]) -> Option<f64> {
    let Spacing::Pitch {
        pitch: Some(Dimension::Parameter(id)),
        ..
    } = &run.spacing
    else {
        return None;
    };
    let parameter = parameters.iter().find(|parameter| parameter.id == *id)?;
    match parameter.value {
        Some(ParameterValue::Number(value)) => {
            Some(value.get()).filter(|pitch| *pitch > PITCH_TOLERANCE_MM)
        }
        _ => None,
    }
}

type Plain<'a> = BTreeMap<&'a TopoName, Vec<&'a SolvedSurfaceGeometry>>;
type PatternCopies<'a> = BTreeMap<&'a FeatureId, BTreeMap<CopyKey<'a>, CopyGroup<'a>>>;

/// The copies of each feature, by the name of the face that it copied, plus
/// the unmodified plain faces for seeding and checking stationary blend sides.
fn copies<'a>(names: &'a NameTable, geometry: &'a Topology) -> (Plain<'a>, PatternCopies<'a>) {
    let surfaces = geometry
        .surfaces
        .iter()
        .filter_map(|surface| Some((&surface.id, surface.geometry.solved()?)))
        .collect::<HashMap<_, _>>();
    let faces = geometry
        .faces
        .iter()
        .filter_map(|face| Some((&face.id, *surfaces.get(&face.surface)?)))
        .collect::<HashMap<_, _>>();
    let mut plain = Plain::new();
    let mut copies = PatternCopies::new();
    for (entity, entry) in names.entries() {
        let (EntityRef::Face(face), Some(name)) = (entity, &entry.name) else {
            continue;
        };
        let Some(surface) = faces.get(face).copied() else {
            continue;
        };
        let name = unmodified(name);
        plain.entry(name).or_default().push(surface);
        if let TopoName::Instance {
            feature,
            instance,
            of,
        } = name
        {
            copies
                .entry(feature)
                .or_default()
                .entry(CopyKey::Face(unmodified(of)))
                .or_insert_with(|| CopyGroup {
                    copies: Copies::new(),
                    stationary: Vec::new(),
                })
                .copies
                .entry(instance.0.clone())
                .or_default()
                .push(surface);
        } else if let Some((feature, steps, key)) = blend_copy(name) {
            let stationary = match &key {
                CopyKey::Blend { stationary, .. } => stationary.clone(),
                CopyKey::Face(_) => Vec::new(),
            };
            copies
                .entry(feature)
                .or_default()
                .entry(key)
                .or_insert_with(|| CopyGroup {
                    copies: Copies::new(),
                    stationary,
                })
                .copies
                .entry(steps.to_vec())
                .or_default()
                .push(surface);
        }
    }
    for (key, group) in copies.values_mut().flatten() {
        let CopyKey::Face(name) = key else {
            continue;
        };
        let unmoved = group
            .copies
            .keys()
            .next()
            .map(|steps| steps.iter().map(|_| 0).collect());
        if let Some((unmoved, seed)) = unmoved.zip(plain.get(name)) {
            group.copies.insert(unmoved, seed.clone());
        }
    }
    (plain, copies)
}

/// If `name` is a blend whose moved sides all belong to one `(pattern, steps)`
/// instance, return that instance and the normalized blend key.
fn blend_copy(name: &TopoName) -> Option<(&FeatureId, &[i32], CopyKey<'_>)> {
    let TopoName::Blend {
        feature,
        between,
        index,
    } = name
    else {
        return None;
    };
    let mut owner: Option<(&FeatureId, &[i32])> = None;
    let mut moved = Vec::new();
    let mut stationary = Vec::new();
    for side in between {
        let side = unmodified(side);
        match side {
            TopoName::Instance {
                feature: pattern,
                instance,
                of,
            } => {
                match owner {
                    None => owner = Some((pattern, instance.0.as_slice())),
                    Some((prev_pattern, prev_steps))
                        if prev_pattern == pattern && prev_steps == instance.0.as_slice() => {}
                    Some(_) => return None,
                }
                moved.push(unmodified(of));
            }
            _ => stationary.push(side),
        }
    }
    let (pattern, steps) = owner?;
    moved.sort_unstable();
    stationary.sort_unstable();
    Some((
        pattern,
        steps,
        CopyKey::Blend {
            feature,
            index: *index,
            stationary,
            moved,
        },
    ))
}

fn unmodified(mut name: &TopoName) -> &TopoName {
    while let TopoName::Modified { from, .. } = name {
        name = from;
    }
    name
}

/// One measured component of a direction: `normal` · direction · `reach` is
/// `offset`.
struct Component {
    normal: Vector3,
    reach: f64,
    offset: f64,
}

/// Whether every known surface of a blend's stationary side allows rigid
/// translation along `direction` (planes parallel to `direction`, cylinders
/// with axis parallel to `direction`).
fn stationary_allows(
    plain: &Plain<'_>,
    stationary: &[&TopoName],
    direction: Option<Vector3>,
) -> bool {
    for side in stationary {
        let Some(surfaces) = plain.get(side) else {
            continue;
        };
        for surface in surfaces {
            match surface {
                SolvedSurfaceGeometry::Plane(plane) => {
                    if direction.is_some_and(|dir| {
                        Vector3::from(*plane.frame().axis()).dot(dir).abs() > PARALLEL_EPS
                    }) {
                        return false;
                    }
                }
                SolvedSurfaceGeometry::Cylinder(cylinder) => {
                    if direction.is_some_and(|dir| {
                        Vector3::from(*cylinder.frame().axis()).cross(dir).norm() > PARALLEL_EPS
                    }) {
                        return false;
                    }
                }
                SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Nurbs(_)
                | SolvedSurfaceGeometry::Polygonal(_)
                | SolvedSurfaceGeometry::Transformed(_)
                | SolvedSurfaceGeometry::Unknown { .. } => return false,
            }
        }
    }
    true
}

/// The direction of the run at `axis` that every pair of copies agrees with.
fn direction(
    copies: &BTreeMap<CopyKey<'_>, CopyGroup<'_>>,
    plain: &Plain<'_>,
    axis: usize,
    pitch: f64,
) -> Option<UnitVector3> {
    measure_direction(copies, plain, axis, pitch, false)
        .or_else(|| measure_direction(copies, plain, axis, pitch, true))
}

fn measure_direction(
    copies: &BTreeMap<CopyKey<'_>, CopyGroup<'_>>,
    plain: &Plain<'_>,
    axis: usize,
    pitch: f64,
    include_blends: bool,
) -> Option<UnitVector3> {
    let mut components = Vec::new();
    let mut blend_stationary = Vec::new();
    for (key, group) in copies {
        if !include_blends && matches!(key, CopyKey::Blend { .. }) {
            continue;
        }
        if !stationary_allows(plain, &group.stationary, None) {
            continue;
        }
        let mut group_components = Vec::new();
        let mut bases = HashMap::<(Vec<i32>, _), Vec<(i32, &SolvedSurfaceGeometry)>>::new();
        for (steps, surfaces) in &group.copies {
            let Some(&step) = steps.get(axis) else {
                continue;
            };
            let mut others = steps.clone();
            others.remove(axis);
            for surface in surfaces {
                let shape = std::mem::discriminant(*surface);
                let seen = bases.entry((others.clone(), shape)).or_default();
                for &(base_step, base) in &*seen {
                    let Some(delta) = step.checked_sub(base_step) else {
                        continue;
                    };
                    let reach = f64::from(delta) * pitch;
                    if reach == 0.0 {
                        continue;
                    }
                    let measured = offsets(base, surface);
                    if !measured.is_empty() {
                        group_components.extend(measured.into_iter().map(|(normal, offset)| {
                            Component {
                                normal,
                                reach,
                                offset,
                            }
                        }));
                        break;
                    }
                }
                seen.push((step, *surface));
            }
        }
        if !group_components.is_empty() {
            blend_stationary.extend(group.stationary.iter().copied());
            components.extend(group_components);
        }
    }
    let mut measured = Vec::<(Vector3, f64)>::new();
    for component in &components {
        let mut normal = component.normal;
        let mut value = component.offset / component.reach;
        for (known, along) in &measured {
            let part = component.normal.dot(*known);
            let proj = known.scale(part);
            normal = Vector3::new(normal.x - proj.x, normal.y - proj.y, normal.z - proj.z);
            value -= along * part;
        }
        let part = normal.norm();
        if part > INDEPENDENT_PART {
            measured.push((normal.scale(part.recip()), value / part));
        }
    }
    // One component bounds a direction to a cone; its length alone does not
    // tell a small lateral part from none.
    if measured.len() < 2 {
        return None;
    }
    let direction = measured
        .iter()
        .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (normal, along)| {
            let term = normal.scale(*along);
            Vector3::new(sum.x + term.x, sum.y + term.y, sum.z + term.z)
        });
    let unit = UnitVector3::normalized(direction)?;
    if !stationary_allows(plain, &blend_stationary, Some(Vector3::from(unit))) {
        return None;
    }
    let agrees = ((direction.norm() - 1.0) * pitch).abs() <= PITCH_TOLERANCE_MM
        && components.iter().all(|component| {
            (component.normal.dot(direction) * component.reach - component.offset).abs()
                <= PITCH_TOLERANCE_MM
        });
    agrees.then_some(unit)
}

/// The components of the translation from `from` to `to` that their shapes
/// fix. A plane fixes the one along its normal, a cylinder the two across its
/// axis, and a sphere, torus, or circular cone all three from its center or apex.
fn offsets(from: &SolvedSurfaceGeometry, to: &SolvedSurfaceGeometry) -> Vec<(Vector3, f64)> {
    let parallel = |a: UnitVector3, b: UnitVector3| {
        Vector3::from(a).cross(Vector3::from(b)).norm() <= PARALLEL_EPS
    };
    let shift_axes = |shift: Vector3| {
        [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ]
        .map(|normal| (normal, normal.dot(shift)))
        .to_vec()
    };
    let cone_apex = |cone: &ConeSurface| {
        let slope = cone.half_angle().get().tan();
        if !slope.is_finite() || slope.abs() <= PARALLEL_EPS {
            return None;
        }
        let axis = Vector3::from(*cone.frame().axis());
        let apex = cone
            .origin()
            .get()
            .translated(axis, apex_height(cone.radius().get(), slope)?);
        let (axis, half_angle) = if slope < 0.0 {
            (axis.scale(-1.0), -cone.half_angle().get())
        } else {
            (axis, cone.half_angle().get())
        };
        Some((apex, axis, half_angle))
    };
    match (from, to) {
        (SolvedSurfaceGeometry::Plane(from), SolvedSurfaceGeometry::Plane(to)) => {
            let normal = *from.frame().axis();
            if !parallel(normal, *to.frame().axis()) {
                return Vec::new();
            }
            let normal = Vector3::from(normal);
            let shift = to.origin().get().vector_from(from.origin().get());
            vec![(normal, normal.dot(shift))]
        }
        (SolvedSurfaceGeometry::Cylinder(from), SolvedSurfaceGeometry::Cylinder(to)) => {
            if !parallel(*from.frame().axis(), *to.frame().axis()) {
                return Vec::new();
            }
            let shift = to.origin().get().vector_from(from.origin().get());
            let across = Vector3::from(*from.frame().reference());
            let other = Vector3::from(*from.frame().axis()).cross(across);
            [across, other]
                .map(|normal| (normal, normal.dot(shift)))
                .to_vec()
        }
        (SolvedSurfaceGeometry::Sphere(from), SolvedSurfaceGeometry::Sphere(to)) => {
            if (from.radius().get().abs() - to.radius().get().abs()).abs() > PITCH_TOLERANCE_MM {
                return Vec::new();
            }
            shift_axes(to.center().get().vector_from(from.center().get()))
        }
        (SolvedSurfaceGeometry::Torus(from), SolvedSurfaceGeometry::Torus(to)) => {
            if !parallel(*from.frame().axis(), *to.frame().axis())
                || (from.major_radius().get() - to.major_radius().get()).abs() > PITCH_TOLERANCE_MM
                || (from.minor_radius().get().abs() - to.minor_radius().get().abs()).abs()
                    > PITCH_TOLERANCE_MM
            {
                return Vec::new();
            }
            shift_axes(to.center().get().vector_from(from.center().get()))
        }
        (SolvedSurfaceGeometry::Cone(from), SolvedSurfaceGeometry::Cone(to)) => {
            if (from.ratio().get() - 1.0).abs() > PARALLEL_EPS
                || (to.ratio().get() - 1.0).abs() > PARALLEL_EPS
            {
                return Vec::new();
            }
            let (Some((from_apex, from_axis, from_angle)), Some((to_apex, to_axis, to_angle))) =
                (cone_apex(from), cone_apex(to))
            else {
                return Vec::new();
            };
            if from_axis.dot(to_axis) <= 0.0
                || from_axis.cross(to_axis).norm() > PARALLEL_EPS
                || (from_angle - to_angle).abs() > PARALLEL_EPS
            {
                return Vec::new();
            }
            shift_axes(to_apex.vector_from(from_apex))
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
