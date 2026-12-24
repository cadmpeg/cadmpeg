// SPDX-License-Identifier: Apache-2.0
//! The profiles of one protrusion or cutout that bound its regions together
//! (`docs/formats/solidedge.md` §5.3), stated as one sketch.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, Sketch, SketchEntity,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

use super::{model_point, sketch_frame};

/// The native option that lists the profile objects of a combined sketch.
const PROFILES_KEY: &str = "combined-profiles";
/// Largest sine of the angle between the normals of two frames on one plane.
const EPS_PARALLEL_SINE: f64 = 1e-9;
/// Largest distance, in millimetres, of a frame origin from the plane of
/// another frame on one plane.
const EPS_COPLANAR_MM: f64 = 1e-5;

/// One sketch that holds the curves of all profiles of a feature.
pub(super) struct Combined {
    /// The sketch of the first profile, which keeps its identity and frame.
    pub(super) sketch: SketchId,
    /// The sketches of the other profiles.
    others: BTreeSet<SketchId>,
    /// The curves of all profiles in the frame of the first.
    entities: BTreeMap<SketchEntityId, SketchEntity<Planar>>,
    native_options: NativeOptions,
}

/// The combined sketch of `profiles`, whose sketches are `sketches` in the
/// same order. `None` where the regions of each profile do not depend on
/// another profile, or the curves do not decide the regions.
pub(super) fn read(
    ir: &CadIr,
    owner: &FeatureId,
    profiles: &[u32],
    sketches: &[SketchId],
) -> Option<Combined> {
    if sketches.len() < 2 || sketches.len() != profiles.len() {
        return None;
    }
    if !ir
        .design
        .features
        .iter()
        .any(|feature| &feature.id == owner && feature.unstated.is_none())
    {
        return None;
    }
    let records = sketches
        .iter()
        .map(|id| {
            ir.design
                .sketches
                .iter()
                .find(|sketch| &sketch.id == id && &sketch.owner == owner)
        })
        .collect::<Option<Vec<_>>>()?;
    let sketch = sketches.first()?;
    let base = sketch_frame(ir, sketch)?;
    let mut entities = Vec::new();
    let mut profile_of = BTreeMap::new();
    for (index, id) in sketches.iter().enumerate() {
        let frame = sketch_frame(ir, id)?;
        if !same_plane(&base, &frame) {
            return None;
        }
        for entity in ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| &entity.sketch == id)
        {
            let EntityDefinition::Free(curve) = &entity.definition else {
                return None;
            };
            profile_of.insert(entity.id.clone(), index);
            entities.push(SketchEntity {
                sketch: sketch.clone(),
                definition: EntityDefinition::Free(in_frame(curve, &frame, &base)?),
                ..entity.clone()
            });
        }
    }
    if !bound_together(&entities, sketch, &profile_of, profiles.len()) {
        return None;
    }
    Some(Combined {
        sketch: sketch.clone(),
        others: sketches.iter().skip(1).cloned().collect(),
        entities: entities
            .into_iter()
            .map(|entity| (entity.id.clone(), entity))
            .collect(),
        native_options: native_options(profiles, &records)?,
    })
}

impl Combined {
    /// Replace the sketches of the profiles with the combined sketch.
    pub(super) fn state(mut self, ir: &mut CadIr) {
        for entity in &mut ir.design.sketch_entities {
            if let Some(moved) = self.entities.remove(&entity.id) {
                *entity = moved;
            }
        }
        ir.design
            .sketches
            .retain(|sketch| !self.others.contains(&sketch.id));
        if let Some(sketch) = ir
            .design
            .sketches
            .iter_mut()
            .find(|sketch| sketch.id == self.sketch)
        {
            sketch.native_options = self.native_options;
        }
    }
}

/// The native options of the first sketch, the list of the profile objects,
/// and the native options of each other sketch with the position of its
/// profile in the list, counted from 1, after the name.
fn native_options(profiles: &[u32], sketches: &[&Sketch]) -> Option<NativeOptions> {
    let codec = cadmpeg_ir::codec_id!("solidedge");
    let mut options = sketches.first()?.native_options.clone();
    for (index, sketch) in sketches.iter().enumerate().skip(1) {
        for (key, value) in &sketch.native_options {
            let (_, name) = key.as_str().split_once(':')?;
            options.insert(
                CodecName::new(&codec, &format!("{name}-{}", index + 1))?,
                value.clone(),
            );
        }
    }
    options.insert(
        CodecName::new(&codec, PROFILES_KEY)?,
        NativeOption::List(
            profiles
                .iter()
                .map(|id| NativeOption::Integer(Dimension::Literal(i64::from(*id))))
                .collect(),
        ),
    );
    Some(options)
}

/// Whether two frames lie on one plane with one normal direction.
fn same_plane(base: &FrameValue, other: &FrameValue) -> bool {
    parallel::planes(
        (base.origin.get(), base.z_axis),
        (other.origin.get(), other.z_axis),
        EPS_PARALLEL_SINE,
    )
    .is_some_and(|(sense, distance)| sense == Sense::Forward && distance.abs() <= EPS_COPLANAR_MM)
}

/// `curve` of the frame `from` in the coordinates of the frame `to`, which
/// lies on the same plane. `None` for a curve that decides no region.
fn in_frame(curve: &PlanarCurve, from: &FrameValue, to: &FrameValue) -> Option<PlanarCurve> {
    let (x, y) = (Vector3::from(to.x_axis), Vector3::from(to.y_axis));
    let origin = to.origin.get();
    let same = from == to;
    let moved = |point: &FinitePoint2| {
        if same {
            return Some(*point);
        }
        let at = point.get();
        let model = model_point(from, at.u, at.v);
        let local = Vector3::new(model.x - origin.x, model.y - origin.y, model.z - origin.z);
        FinitePoint2::new(Point2 {
            u: local.dot(x),
            v: local.dot(y),
        })
    };
    let turned = |angle: &Angle| {
        if same {
            return Some(*angle);
        }
        let axis = Vector3::from(from.x_axis);
        Angle::new(angle.get() + axis.dot(y).atan2(axis.dot(x)))
    };
    let directed = |direction: &UnitVector2| {
        if same {
            return Some(*direction);
        }
        let [u, v] = direction.get();
        let model = Vector3::from(from.x_axis).scale(u) + Vector3::from(from.y_axis).scale(v);
        UnitVector2::new([model.dot(x), model.dot(y)])
    };
    Some(match curve {
        PlanarCurve::Point(point) => PlanarCurve::Point(moved(point)?),
        PlanarCurve::Line { start, end } => PlanarCurve::Line {
            start: moved(start)?,
            end: moved(end)?,
        },
        PlanarCurve::Circle { center, radius } => PlanarCurve::Circle {
            center: moved(center)?,
            radius: *radius,
        },
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => PlanarCurve::Arc {
            center: moved(center)?,
            radius: *radius,
            start: turned(start)?,
            end: turned(end)?,
        },
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => PlanarCurve::Ellipse {
            center: moved(center)?,
            major: directed(major)?,
            radii: *radii,
            range: *range,
        },
        PlanarCurve::Nurbs(spline) => {
            let mut spline = spline.clone();
            spline
                .try_map_control_points_in_place(|pole| moved(&pole).ok_or(()))
                .ok()?;
            PlanarCurve::Nurbs(spline)
        }
        _ => return None,
    })
}

/// One closed loop of the curves of a run.
struct Loop {
    /// The profiles whose curves the loop holds.
    profiles: BTreeSet<usize>,
    /// The smallest loop around this one.
    parent: Option<usize>,
}

/// Whether profiles of the run close a loop together, or one lies completely
/// inside another, and no curves cross or touch otherwise.
fn bound_together(
    entities: &[SketchEntity<Planar>],
    sketch: &SketchId,
    profile_of: &BTreeMap<SketchEntityId, usize>,
    profiles: usize,
) -> bool {
    let Some(loops) = loops(entities, sketch, profile_of) else {
        return false;
    };
    // Profiles that close a loop together are one outline.
    let mut outline = (0..profiles).collect::<Vec<_>>();
    let mut together = false;
    for entry in loops.iter().filter(|entry| entry.profiles.len() > 1) {
        together = true;
        let joined = entry
            .profiles
            .iter()
            .map(|profile| outline[*profile])
            .collect::<BTreeSet<_>>();
        if let Some(first) = joined.first() {
            for at in &mut outline {
                if joined.contains(at) {
                    *at = *first;
                }
            }
        }
    }
    let outline_of = |entry: &Loop| entry.profiles.first().map(|profile| outline[*profile]);
    // The loop count of each outline, and how many of its loops lie inside
    // each other outline.
    let mut count = BTreeMap::<usize, usize>::new();
    let mut inside = BTreeMap::<(usize, usize), usize>::new();
    for entry in &loops {
        let Some(own) = outline_of(entry) else {
            continue;
        };
        *count.entry(own).or_default() += 1;
        let mut around = BTreeSet::<usize>::new();
        let mut parent = entry.parent;
        while let Some(at) = parent {
            around.extend(outline_of(&loops[at]));
            parent = loops[at].parent;
        }
        around.remove(&own);
        for outer in around {
            *inside.entry((own, outer)).or_default() += 1;
        }
    }
    (together || !inside.is_empty())
        && inside
            .iter()
            .all(|((own, _), contained)| count.get(own) == Some(contained))
}

/// The loops that the curves close into. `None` where curves cross or touch,
/// or a curve closes no loop.
fn loops(
    entities: &[SketchEntity<Planar>],
    sketch: &SketchId,
    profile_of: &BTreeMap<SketchEntityId, usize>,
) -> Option<Vec<Loop>> {
    let arrangement = Arrangement::new(entities, sketch).ok()?;
    if arrangement.faces().ok()?.pinched_outside() {
        return None;
    }
    let loops = arrangement.whole_loops()?;
    Some(
        loops
            .iter()
            .map(|held| Loop {
                profiles: held
                    .uses
                    .iter()
                    .filter_map(|usage| profile_of.get(&usage.entity).copied())
                    .collect(),
                parent: held.parent,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
