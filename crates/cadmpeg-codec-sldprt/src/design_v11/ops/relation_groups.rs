// SPDX-License-Identifier: Apache-2.0
//! The polygons and the patterns that the relation groups of the sketches state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::shared::{RunSides, Spacing};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, SketchPattern, SketchPatternAxis,
    SketchPatternDirection, SketchPatternInstance, SketchPatternLayout, SketchPolygon,
    SketchRelation,
};
use cadmpeg_ir::design::selection::{Anchor, PrincipalEntity, Selection};
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, Length};

use super::super::swept::Context;
use super::outside::{kept, Stated};
use super::pattern::count;
use super::{Out, Reader};
use crate::carchive::reader::{WalkedEntry, WalkedForm, WalkedMember};
use crate::design_read::relations::{ArrayKind, RowGroup, RowPlace, RowRelations};
use crate::resolved_features::relation_table::{class_kind, row_id};
use crate::stored::NATIVE_TO_IR;

/// The largest distance, in millimetres, of the center point of a circular pattern from the center
/// that the pattern stores.
const EPS_CENTER_MM: f64 = 1e-2;

const EPS_WHOLE_TURN: f64 = 1.0e-6;
const EPS_POLYGON_CIRCLE_MM: f64 = 1.0e-6;
/// The type of the relations that bind the members of a group.
const MEMBER_SIDES: usize = 3;

/// A member relation whose two operands are entities of the design.
struct Bound {
    row: SketchConstraintId,
    steps: [u16; 2],
    from: SketchEntityId,
    to: SketchEntityId,
}

/// The copies of one seed, by their steps.
type Copies = BTreeMap<[u16; 2], SketchEntityId>;

/// State the polygons and the patterns of `read` in place of the relations that bind their
/// members.
pub(in crate::design_v11) fn state(
    features: &[Feature],
    context: &Context<'_>,
    read: &RowRelations,
    out: &mut Out,
    stated: &mut Stated,
) {
    let owners = features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => Some((sketch, feature)),
            _ => None,
        });
    let owners = owners.collect::<HashMap<_, _>>();
    let geometry_hole_profiles = HashMap::new();
    for group in &read.groups {
        // Only another configuration draws a sketch that no feature of the timeline states.
        let holder = || {
            let record = read.sketch_features.get(&group.sketch)?;
            let holder = context.features.get(record)?;
            features.iter().find(|feature| &feature.id == holder)
        };
        let owner = owners.get(&group.sketch).copied();
        let anchor = owner.map_or(Anchor::Current, |_| Anchor::Input);
        let Some(feature) = owner.or_else(holder) else {
            continue;
        };
        let Some(record) = context.read.record(feature) else {
            continue;
        };
        let mut reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out,
        };
        for (ordinal, (entry, center)) in group.group.entries.iter().zip(&group.centers).enumerate()
        {
            let Ok(ordinal) = u16::try_from(ordinal) else {
                break;
            };
            let entries = match entry.form {
                WalkedForm::Linear { ordinals, .. } if ordinals[0] != ordinal => continue,
                WalkedForm::Linear { ordinals, .. } => ordinals,
                WalkedForm::Polygon { .. } | WalkedForm::Circular { .. } => [ordinal; 2],
            };
            let members = group.group.members.iter();
            let members = members.filter(|member| entries.contains(&member.entry));
            let members = members.filter_map(|member| bound(context, group, member, read));
            let members = members.collect::<Vec<_>>();
            if members.is_empty() {
                continue;
            }
            let round = members.iter().any(|member| {
                let from = curve(context, &member.from);
                !matches!(from, Some(PlanarCurve::Line { .. }))
            });
            let turned = match entry.form {
                WalkedForm::Circular { instances, at, .. } => Some((instances, at)),
                WalkedForm::Polygon { sides, at, .. } if round => Some((sides, at)),
                WalkedForm::Polygon { .. } | WalkedForm::Linear { .. } => None,
            };
            let relations = match &entry.form {
                WalkedForm::Circular { .. } | WalkedForm::Polygon { .. } if turned.is_some() => {
                    let Some((instances, at)) = turned else {
                        continue;
                    };
                    let count = reader.group_count(entry, instances);
                    let at = at.map(|value| value * NATIVE_TO_IR);
                    let named = center
                        .as_ref()
                        .and_then(|center| reader.center(center, read, &anchor))
                        .filter(|center| centers(context, center, at));
                    let placed = || point_at(context, &group.sketch, at);
                    let (center, placed) = match named {
                        Some(center) => (Some(center), false),
                        None => (placed(), true),
                    };
                    let patterns =
                        center.map(|center| circular(context, &members, (center, at), count));
                    let patterns = patterns.unwrap_or_default();
                    if placed && !patterns.is_empty() {
                        reader.out.pattern_centers.push(feature.id.clone());
                    }
                    patterns
                }
                WalkedForm::Circular { .. } => Vec::new(),
                WalkedForm::Polygon { circle, .. } => {
                    let circle = circle.and_then(|slot| {
                        read.slots
                            .get(&(group.sketch.clone(), ArrayKind::Arc, slot))
                    });
                    let circle = circle.map(|circle| kept(context, circle));
                    let polygon = polygon(context, &members, center.as_ref(), circle);
                    polygon.into_iter().collect()
                }
                WalkedForm::Linear { .. } => {
                    let other = group.group.entries.get(usize::from(entries[1]));
                    let axes = [Some(entry), other.filter(|_| entries[0] != entries[1])];
                    reader.linear_group(&members, axes, (&group.sketch, read))
                }
            };
            let mut relations = relations.into_iter();
            let Some(first) = relations.next() else {
                continue;
            };
            let further = (1_usize..)
                .zip(relations)
                .map(|(index, relation)| (format!("pattern-{index}"), relation));
            let statement = Statement::Relations(first, further.collect());
            let mut rows = members.into_iter().map(|member| member.row);
            if let Some(row) = rows.next() {
                stated.relations.push((row, statement));
            }
            stated.members.extend(rows);
        }
    }
}

/// The member relation `member` where the sketch applies it and holds both of its operands.
fn bound(
    context: &Context<'_>,
    group: &RowGroup,
    member: &WalkedMember,
    read: &RowRelations,
) -> Option<Bound> {
    let entity = |(class, slot): &(String, Option<u16>)| {
        let place = (group.sketch.clone(), class_kind(class)?, (*slot)?);
        let entity = kept(context, read.slots.get(&place)?);
        let stated = context.entities.iter().any(|stated| &stated.id == entity);
        stated.then(|| entity.clone())
    };
    let [from, to] = member.row.operands.as_slice() else {
        return None;
    };
    member.row.applied.then_some(())?;
    let row = SketchConstraintId::mint(row_id(&group.lane, member.row.at)).ok()?;
    Some(Bound {
        row,
        steps: member.steps,
        from: entity(from)?,
        to: entity(to)?,
    })
}

pub(super) fn curve<'a>(context: &'a Context<'_>, id: &SketchEntityId) -> Option<&'a PlanarCurve> {
    let entity = context.entities.iter().find(|entity| &entity.id == id)?;
    match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { solved, .. } => solved.as_ref(),
    }
}

/// A point that a copy of `curve` has at the same place on it.
fn place(curve: &PlanarCurve) -> Option<[f64; 2]> {
    let at = |point: &FinitePoint2| [point.get().u, point.get().v];
    match curve {
        PlanarCurve::Point(point) => Some(at(point)),
        PlanarCurve::Line { start, end } => {
            let ([a, b], [c, d]) = (at(start), at(end));
            Some([f64::midpoint(a, c), f64::midpoint(b, d)])
        }
        PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => Some(at(center)),
        _ => None,
    }
}

fn polygon(
    context: &Context<'_>,
    members: &[Bound],
    center: Option<&RowPlace>,
    circle: Option<&SketchEntityId>,
) -> Option<SketchRelation<Planar>> {
    let RowPlace::Own(center) = center? else {
        return None;
    };
    let center = kept(context, center.entity()).clone();
    let mut edges = Vec::new();
    for edge in members.iter().flat_map(|member| [&member.from, &member.to]) {
        if !edges.contains(edge) {
            edges.push(edge.clone());
        }
    }
    let lines = edges.iter().map(|edge| match curve(context, edge)? {
        PlanarCurve::Line { start, end } => Some([start.get(), end.get()]),
        _ => None,
    });
    let lines = lines.collect::<Option<Vec<_>>>()?;
    if lines.len() < MEMBER_SIDES {
        return None;
    }
    let inscribed = circle.and_then(|circle| {
        let PlanarCurve::Circle { center, radius } = curve(context, circle)? else {
            return None;
        };
        let (center, radius) = (center.get(), radius.get());
        let [start, end] = lines.first()?;
        let reach = |u: f64, v: f64| (u - center.u).hypot(v - center.v);
        let on = |reach: f64| (reach - radius).abs() <= EPS_POLYGON_CIRCLE_MM;
        if on(reach(start.u, start.v)) {
            Some(false)
        } else {
            let middle = reach(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v));
            on(middle).then_some(true)
        }
    });
    Some(SketchRelation::Polygon(SketchPolygon {
        edges,
        circle: circle.cloned(),
        inscribed,
        ..SketchPolygon::new(center)
    }))
}

/// The patterns of `layout`: one for the seeds whose copies stand at the same steps. An instance
/// whose copies are all `absent` from the sketch is suppressed.
fn patterns(
    members: &[Bound],
    absent: &HashSet<SketchEntityId>,
    layout: &SketchPatternLayout<Planar>,
    index: impl Fn([u16; 2]) -> Option<InstanceIndex>,
) -> Vec<SketchRelation<Planar>> {
    let mut seeds = Vec::<(&SketchEntityId, Copies)>::new();
    let mut copied = HashSet::new();
    for member in members {
        // A relation between two copies closes the ring of a circular pattern.
        if copied.contains(&member.from) || !copied.insert(&member.to) {
            continue;
        }
        let known = seeds.iter().position(|(seed, _)| *seed == &member.from);
        let at = known.unwrap_or_else(|| {
            let idx = seeds.len();
            seeds.push((&member.from, Copies::new()));
            idx
        });
        seeds[at].1.insert(member.steps, member.to.clone());
    }
    let sets = super::by_group(
        seeds
            .into_iter()
            .map(|(seed, copies)| (copies.keys().copied().collect::<Vec<_>>(), (seed, copies))),
    );
    let pattern = |(steps, seeds): (Vec<[u16; 2]>, Vec<(&SketchEntityId, Copies)>)| {
        let instances = steps.into_iter().map(|steps| {
            let entities = seeds.iter().filter_map(|(_, copies)| copies.get(&steps));
            let suppressed = entities.clone().all(|copy| absent.contains(copy));
            let entities = entities.filter(|_| !suppressed);
            Some(SketchPatternInstance {
                entities: entities.cloned().collect(),
                suppressed: suppressed.then_some(true),
                ..SketchPatternInstance::new(index(steps)?)
            })
        });
        let seeds = seeds.iter().map(|(seed, _)| (*seed).clone()).collect();
        Some(SketchRelation::Pattern(Box::new(SketchPattern {
            seeds,
            instances: instances.collect::<Option<Vec<_>>>()?,
            ..SketchPattern::new(layout.clone())
        })))
    };
    sets.into_iter()
        .map(pattern)
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// Whether the center point of a circular pattern stands where the copies turn about. An edit of
/// the sketch can move the point alone.
fn stands_at(point: Option<[f64; 2]>, about: [f64; 2]) -> bool {
    let off = |at: [f64; 2]| (at[0] - about[0]).hypot(at[1] - about[1]);
    point.is_some_and(|at| off(at) <= EPS_CENTER_MM)
}

/// Whether `center` can be the center of a pattern that turns about `about`.
fn centers(context: &Context<'_>, center: &Operand<Planar>, about: [f64; 2]) -> bool {
    match center {
        Operand::Entity(point) => stands_at(curve(context, point).and_then(place), about),
        Operand::Frame(_) | Operand::Model(_) => true,
    }
}

/// The first point of `sketch` that stands at `about`, or the origin of the sketch there.
fn point_at(context: &Context<'_>, sketch: &SketchId, about: [f64; 2]) -> Option<Operand<Planar>> {
    let mut points = context.entities.iter().filter(|entity| {
        let point = curve(context, &entity.id);
        let point = point.filter(|curve| matches!(curve, PlanarCurve::Point(_)));
        &entity.sketch == sketch && stands_at(point.and_then(place), about)
    });
    let point = points.next().map(|point| Operand::Entity(point.id.clone()));
    let origin = stands_at(Some([0.0; 2]), about);
    point.or_else(|| origin.then_some(Operand::Frame(PrincipalEntity::Origin)))
}

fn circular(
    context: &Context<'_>,
    members: &[Bound],
    (center, about): (Operand<Planar>, [f64; 2]),
    count: (u32, Option<Dimension<u32>>),
) -> Vec<SketchRelation<Planar>> {
    let (instances, count) = count;
    let turn = members.iter().find_map(|member| {
        if member.steps != [1, 0] {
            return None;
        }
        let from = place(curve(context, &member.from)?)?;
        let to = place(curve(context, &member.to)?)?;
        let from = [from[0] - about[0], from[1] - about[1]];
        let to = [to[0] - about[0], to[1] - about[1]];
        let cross = from[0] * to[1] - from[1] * to[0];
        let along = from[0] * to[0] + from[1] * to[1];
        (cross != 0.0 || along != 0.0).then(|| cross.atan2(along))
    });
    let whole = turn.is_some_and(|turn| {
        let turns = turn.abs() * f64::from(instances) / std::f64::consts::TAU;
        (turns - 1.0).abs() <= EPS_WHOLE_TURN
    });
    let spacing = if whole && turn.is_some_and(f64::is_sign_positive) {
        Spacing::Fit { count }
    } else {
        Spacing::Pitch {
            count,
            pitch: turn.and_then(Angle::new).map(Dimension::Literal),
        }
    };
    let layout = SketchPatternLayout::Circular {
        center,
        spacing,
        sides: Some(RunSides::One),
    };
    patterns(members, context.deleted, &layout, |steps| {
        let step = u32::from(steps[0]);
        (step < instances).then(|| InstanceIndex(vec![i32::from(steps[0].cast_signed())]))
    })
}

impl Reader<'_> {
    /// The count of the entry, bound to its parameter where the design has it.
    fn group_count(
        &mut self,
        entry: &WalkedEntry,
        instances: u16,
    ) -> (u32, Option<Dimension<u32>>) {
        let instances = u32::from(instances);
        let named = entry.count.as_deref().and_then(|name| {
            let whole = |value| count(value).filter(|count| *count == instances);
            self.named_size(name, &ValueKind::Integer, whole)
        });
        (
            instances,
            Some(named.unwrap_or(Dimension::Literal(instances))),
        )
    }

    /// The point that `place` states, or the pick of the one outside the sketch.
    fn center(
        &self,
        place: &RowPlace,
        read: &RowRelations,
        at: &Anchor,
    ) -> Option<Operand<Planar>> {
        match place {
            RowPlace::Own(point) => {
                Some(Operand::Entity(kept(self.context, point.entity()).clone()))
            }
            RowPlace::Outside(projection) => {
                let picked = self.projected(projection.as_ref()?, read)?;
                Some(Operand::Model(Box::new(Selection::one(at.clone(), picked))))
            }
        }
    }

    fn linear_group(
        &mut self,
        members: &[Bound],
        entries: [Option<&WalkedEntry>; 2],
        (sketch, read): (&SketchId, &RowRelations),
    ) -> Vec<SketchRelation<Planar>> {
        let mut directions = Vec::new();
        let mut counts = Vec::new();
        for (position, entry) in entries.into_iter().enumerate() {
            let Some(entry) = entry else { continue };
            let WalkedForm::Linear {
                instances,
                direction: [u, v],
                line,
                pitch,
                ..
            } = &entry.form
            else {
                return Vec::new();
            };
            let (axis, instances) = if entries[1].is_some() {
                (position, instances[position])
            } else {
                let axis = usize::from(instances[1] > instances[0]);
                (axis, instances[axis])
            };
            let line =
                line.and_then(|slot| read.slots.get(&(sketch.clone(), ArrayKind::Line, slot)));
            let line = line.map(|line| kept(self.context, line));
            let along = line.and_then(|line| match curve(self.context, line)? {
                PlanarCurve::Line { start, end } => {
                    let (start, end) = (start.get(), end.get());
                    let along = (end.u - start.u) * u + (end.v - start.v) * v;
                    Some(SketchPatternDirection::Along {
                        line: Operand::Entity(line.clone()),
                        reversed: Some(along < 0.0),
                    })
                }
                _ => None,
            });
            let angle = || Angle::new(v.atan2(*u)).map(Dimension::Literal);
            let direction = along.or_else(|| Some(SketchPatternDirection::Angle(angle()?)));
            let (_, count) = self.group_count(entry, instances);
            let pitch = Length::new(pitch * NATIVE_TO_IR).map(Dimension::Literal);
            directions.push(SketchPatternAxis {
                direction,
                sides: Some(RunSides::One),
                ..SketchPatternAxis::new(Spacing::Pitch { count, pitch })
            });
            counts.push((axis, instances));
        }
        let layout = SketchPatternLayout::Linear { directions };
        patterns(members, self.context.deleted, &layout, |steps| {
            let steps = counts.iter().map(|(axis, count)| {
                let step = steps[*axis];
                (step < *count).then(|| i32::from(step.cast_signed()))
            });
            Some(InstanceIndex(steps.collect::<Option<Vec<_>>>()?))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::ids::mint;

    fn entity(name: &str) -> SketchEntityId {
        mint(&format!("sldprt:model:sketch-entity#test:{name}"))
    }

    fn member(from: &str, to: &str, step: u16) -> Bound {
        Bound {
            row: mint(&format!("sldprt:model:sketch-constraint#test:{to}")),
            steps: [step, 0],
            from: entity(from),
            to: entity(to),
        }
    }

    #[test]
    fn a_center_point_that_left_the_center_is_none() {
        assert!(stands_at(Some([25.0, 43.0]), [25.0, 43.001]));
        assert!(!stands_at(Some([0.0, 43.0]), [0.0, 0.0]));
        assert!(!stands_at(None, [0.0, 0.0]));
    }

    #[test]
    fn seeds_with_copies_at_the_same_steps_share_a_pattern_and_the_closing_relation_adds_none() {
        let layout = SketchPatternLayout::Native(cadmpeg_core::nonblank_literal!("test"));
        let members = [
            member("a", "a1", 1),
            member("b", "b1", 1),
            member("c", "c1", 1),
            member("a", "a2", 2),
            member("b", "b2", 2),
            member("a2", "a1", 2),
        ];
        let index = |steps: [u16; 2]| Some(InstanceIndex(vec![i32::from(steps[0].cast_signed())]));
        let pattern = |seeds: &[&str], instances: &[(i32, &[&str])]| {
            let instances = instances
                .iter()
                .map(|(step, copies)| SketchPatternInstance {
                    entities: copies.iter().map(|copy| entity(copy)).collect(),
                    ..SketchPatternInstance::new(InstanceIndex(vec![*step]))
                });
            SketchRelation::Pattern(Box::new(SketchPattern {
                seeds: seeds.iter().map(|seed| entity(seed)).collect(),
                instances: instances.collect(),
                ..SketchPattern::new(layout.clone())
            }))
        };
        assert_eq!(
            patterns(&members, &HashSet::new(), &layout, index),
            [
                pattern(&["a", "b"], &[(1, &["a1", "b1"]), (2, &["a2", "b2"])]),
                pattern(&["c"], &[(1, &["c1"])]),
            ]
        );
        let absent = ["a1", "b1", "a2"].map(entity).into();
        let stated = patterns(&members[..5], &absent, &layout, index);
        let SketchRelation::Pattern(pattern) = &stated[0] else {
            panic!("a pattern");
        };
        let instances = pattern.instances.iter();
        let instances = instances.map(|instance| (instance.entities.len(), instance.suppressed));
        assert_eq!(instances.collect::<Vec<_>>(), [(0, Some(true)), (2, None)]);
    }
}
