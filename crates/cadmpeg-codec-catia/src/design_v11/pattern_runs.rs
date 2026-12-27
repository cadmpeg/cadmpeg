// SPDX-License-Identifier: Apache-2.0
//! The run directions of rectangular patterns, from their copies (§7.3.3).
//!
//! A pattern stores no reading of the sense of a run. The name of a copied
//! face states the steps from the seed to the copy, so each pair of a face and
//! its copy measures the direction against the stored pitch.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameTable, TopoName};
use cadmpeg_ir::design::ops::shared::{PatternRun, Spacing};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;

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

/// States the direction of each run that the copies in `geometry` fix, and
/// returns the patterns all of whose runs have one.
pub(super) fn state(
    facts: &mut BTreeMap<FeatureId, FeatureFacts>,
    names: &NameTable,
    geometry: &Topology,
) -> BTreeSet<FeatureId> {
    let copies = copies(names, geometry);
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
            directed.measured =
                pitch(&directed.run, parameters).and_then(|pitch| direction(copies, axis, pitch));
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

/// The copies of each feature, by the name of the face that it copied.
fn copies<'a>(
    names: &'a NameTable,
    geometry: &'a Topology,
) -> BTreeMap<&'a FeatureId, BTreeMap<&'a TopoName, Copies<'a>>> {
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
    let mut plain = BTreeMap::<_, Vec<_>>::new();
    let mut copies = BTreeMap::<_, BTreeMap<_, Copies<'_>>>::new();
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
                .entry(unmodified(of))
                .or_default()
                .entry(instance.0.clone())
                .or_default()
                .push(surface);
        }
    }
    for (name, copies) in copies.values_mut().flatten() {
        let unmoved = copies
            .keys()
            .next()
            .map(|steps| steps.iter().map(|_| 0).collect());
        if let Some((unmoved, seed)) = unmoved.zip(plain.get(name)) {
            copies.insert(unmoved, seed.clone());
        }
    }
    copies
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

/// The direction of the run at `axis` that every pair of copies agrees with.
fn direction(
    copies: &BTreeMap<&TopoName, Copies<'_>>,
    axis: usize,
    pitch: f64,
) -> Option<UnitVector3> {
    let mut components = Vec::new();
    for copies in copies.values() {
        let mut bases = HashMap::new();
        for (steps, surfaces) in copies {
            let step = *steps.get(axis)?;
            let mut others = steps.clone();
            others.remove(axis);
            for surface in surfaces {
                let shape = std::mem::discriminant(*surface);
                let (base_step, base) = *bases
                    .entry((others.clone(), shape))
                    .or_insert((step, *surface));
                let reach = f64::from(step.checked_sub(base_step)?) * pitch;
                if reach == 0.0 {
                    continue;
                }
                components.extend(offsets(base, surface).into_iter().map(|(normal, offset)| {
                    Component {
                        normal,
                        reach,
                        offset,
                    }
                }));
            }
        }
    }
    let mut measured = Vec::<(Vector3, f64)>::new();
    for component in &components {
        let mut normal = component.normal;
        let mut value = component.offset / component.reach;
        for (known, along) in &measured {
            let part = component.normal.dot(*known);
            normal = normal - known.scale(part);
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
            sum + normal.scale(*along)
        });
    let agrees = ((direction.norm() - 1.0) * pitch).abs() <= PITCH_TOLERANCE_MM
        && components.iter().all(|component| {
            (component.normal.dot(direction) * component.reach - component.offset).abs()
                <= PITCH_TOLERANCE_MM
        });
    agrees.then(|| UnitVector3::normalized(direction)).flatten()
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
            .translated(axis, -cone.radius().get() / slope);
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
