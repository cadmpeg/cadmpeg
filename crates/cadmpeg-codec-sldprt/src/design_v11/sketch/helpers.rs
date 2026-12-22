//! The sketch records that the design leaves out (`docs/formats/sldprt.md`,
//! "Sketch objects"): helper records that no relation, profile, feature or
//! name needs, helper point records whose place an entity of the sketch
//! states, state `0` curve records that repeat a state `1` curve
//! record of the same sketch, and lines the decoder builds for a relation
//! where a line record of the sketch runs between the same points.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::dressup::HolePositions;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchConstraint, SketchEntity,
    SketchRelation,
};
use cadmpeg_ir::design::selection::{Members, PickTarget, Picks};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::design_read::sketches::{self, Helper, SketchGeometryDefinition as Geometry};
use crate::loss::SldprtLossCode;

/// A state `0` curve that the design leaves out for the state `1` curve it
/// repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::design_v11) struct Repeated {
    pub(in crate::design_v11) kept: SketchEntityId,
    pub(in crate::design_v11) dropped: SketchEntityId,
    /// The relations without a value that name only the two curves, which
    /// state nothing once they are one curve and leave the design.
    pub(in crate::design_v11) tied: Vec<SketchConstraintId>,
}

/// A line built for a relation that the design leaves out for the line
/// record between the same points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::design_v11) struct BuiltLine {
    pub(in crate::design_v11) kept: SketchEntityId,
    pub(in crate::design_v11) dropped: SketchEntityId,
    /// The relations that named the built line and now name the line
    /// record.
    pub(in crate::design_v11) moved: Vec<SketchConstraintId>,
}

/// The state `0` curves of a sketch that repeat a state `1` curve record of
/// the sketch that is no helper: the same geometry, end records, center
/// record and construction flag. A full circle has no end records and
/// repeats by its center record; any other curve without end records repeats
/// nothing. A curve that `keep` admits stays,
/// as does a curve that a relation names other than a relation without a
/// value that names the two curves. Those relations leave `constraints`.
pub(super) fn repeats(
    entities: &[&sketches::SketchEntity],
    outside_profile: &HashSet<SketchEntityId>,
    keep: impl Fn(&SketchEntityId) -> bool,
    constraints: &mut Vec<SketchConstraint<Planar>>,
) -> Vec<Repeated> {
    let mut repeated = Vec::new();
    let mut index = super::RelationNames::default();
    let mut tied = HashSet::new();
    for dropped in entities {
        let id = dropped.id();
        if !outside_profile.contains(id)
            || keep(id)
            || (dropped.endpoint_refs.is_empty()
                && !(matches!(dropped.geometry.definition(), Geometry::Circle { .. })
                    && dropped.center_ref.is_some()))
            || matches!(dropped.geometry.definition(), Geometry::Point { .. })
        {
            continue;
        }
        let Some(kept) = entities.iter().find(|kept| {
            kept.native_ref.is_some()
                && kept.helper.is_none()
                && !outside_profile.contains(kept.id())
                && kept.geometry == dropped.geometry
                && kept.endpoint_refs == dropped.endpoint_refs
                && kept.center_ref == dropped.center_ref
                && kept.construction == dropped.construction
        }) else {
            continue;
        };
        let naming = index.naming(constraints, id);
        if !naming
            .iter()
            .all(|&at| bare(&constraints[at].relation) && index.names(at, kept.id()))
        {
            continue;
        }
        let ties = naming
            .iter()
            .map(|&at| constraints[at].id.clone())
            .collect::<Vec<_>>();
        tied.extend(ties.iter().cloned());
        repeated.push(Repeated {
            kept: kept.id().clone(),
            dropped: id.clone(),
            tied: ties,
        });
    }
    constraints.retain(|constraint| !tied.contains(&constraint.id));
    repeated
}

/// The lines that the decoder builds for a relation between two points of
/// a sketch where exactly one line record of the sketch, no helper, runs
/// between the same two points. Each such line that `keep` does not admit
/// leaves the design for the line record, and the relations of
/// `constraints` that name it move to the line record. A built line stays
/// where a relation names it and the line record both, and where an angle
/// names it and the line record runs the other way.
pub(super) fn built_lines(
    entities: &[&sketches::SketchEntity],
    keep: impl Fn(&SketchEntityId) -> bool,
    constraints: &mut [SketchConstraint<Planar>],
) -> Vec<BuiltLine> {
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= LINEAR_RESOLUTION_MM;
    let ends = |entity: &sketches::SketchEntity| match entity.geometry.definition() {
        Geometry::Line { start, end } => {
            Some([start, end].map(|point| [point.get().u, point.get().v]))
        }
        _ => None,
    };
    let mut built = Vec::new();
    let mut index = super::RelationNames::default();
    for dropped in entities {
        let id = dropped.id();
        let Some([start, end]) = ends(dropped) else {
            continue;
        };
        if dropped.native_ref.is_some()
            || !dropped
                .geometry_ref
                .as_deref()
                .is_some_and(|reference| reference.contains(SOLVER_LINE))
            || keep(id)
        {
            continue;
        }
        let mut stored = entities.iter().filter_map(|kept| {
            let [first, last] = ends(kept)?;
            let along = close(first, start) && close(last, end);
            let against = close(first, end) && close(last, start);
            (kept.native_ref.is_some() && kept.helper.is_none() && (along || against))
                .then_some((kept, along))
        });
        let (Some((kept, along)), None) = (stored.next(), stored.next()) else {
            continue;
        };
        let naming = index.naming(constraints, id);
        let moved = naming
            .iter()
            .map(|&at| {
                let relation = &constraints[at].relation;
                if index.names(at, kept.id())
                    || (!along && matches!(relation, SketchRelation::Angle { .. }))
                {
                    return None;
                }
                renamed(relation, id, kept.id())
            })
            .collect::<Option<Vec<_>>>();
        let Some(moved) = moved else {
            continue;
        };
        let mut relations = Vec::with_capacity(naming.len());
        for (at, relation) in naming.into_iter().zip(moved) {
            constraints[at].relation = relation;
            index.refresh(at, &constraints[at].relation);
            relations.push(constraints[at].id.clone());
        }
        built.push(BuiltLine {
            kept: kept.id().clone(),
            dropped: id.clone(),
            moved: relations,
        });
    }
    built
}

/// `relation` with `to` in place of every operand `from`; `None` where the
/// relation does not serialize and read back.
fn renamed(
    relation: &SketchRelation<Planar>,
    from: &SketchEntityId,
    to: &SketchEntityId,
) -> Option<SketchRelation<Planar>> {
    fn rename(value: &mut serde_json::Value, from: &str, to: &str) {
        match value {
            serde_json::Value::String(text) if text == from => to.clone_into(text),
            serde_json::Value::Array(items) => {
                for item in items {
                    rename(item, from, to);
                }
            }
            serde_json::Value::Object(fields) => {
                for item in fields.values_mut() {
                    rename(item, from, to);
                }
            }
            _ => {}
        }
    }
    let mut value = cadmpeg_core::serde_erase::to_json_value(relation).ok()?;
    rename(&mut value, from.as_str(), to.as_str());
    cadmpeg_core::serde_erase::json::from_value(value).ok()
}

/// The part of a curve carrier id that marks a line the decoder builds for
/// a relation between two points.
const SOLVER_LINE: &str = ":solver-line:";

/// The helpers of one sketch that the design can leave out.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Helpers {
    /// The helper records that no profile curve and no relation but those
    /// of [`Self::relations`] names.
    pub(in crate::design_v11) records: Vec<SketchEntityId>,
    /// Those of [`Self::records`] that are point records of type 6 or 8
    /// ([`Helper::PointType`]), each with its point type.
    pub(in crate::design_v11) point_types: Vec<(SketchEntityId, u16)>,
    /// Those of [`Self::records`] that are line, arc or circle records. A
    /// text record and any other helper are not curves, so an operation that
    /// takes open curves does not keep them.
    pub(in crate::design_v11) curves: HashSet<SketchEntityId>,
    /// Point records of selector 0 and point type 0
    /// ([`Helper::SelectorZero`]): the positions of a hole while they stay,
    /// and no positions once they leave.
    pub(in crate::design_v11) selector_zero: HashSet<SketchEntityId>,
    /// The points the decoder derived whose roles are all on those helper
    /// curves.
    pub(in crate::design_v11) derived: Vec<SketchEntityId>,
    /// The native relations without a value that name a helper entity.
    pub(in crate::design_v11) relations: Vec<SketchConstraintId>,
}

/// The helpers of a sketch: its helper entities that no profile curve of
/// `uses` and no relation of `constraints` names other than a native
/// relation without a value, and the points of `derived` whose roles are all
/// on those helper curves.
pub(super) fn sketch_helpers<'a>(
    entities: &[&sketches::SketchEntity],
    derived: impl Iterator<Item = &'a SketchEntity<Planar>>,
    uses: &HashSet<&SketchEntityId>,
    constraints: &[SketchConstraint<Planar>],
) -> Helpers {
    let candidates = entities
        .iter()
        .filter(|entity| entity.helper.is_some() && !uses.contains(entity.id()))
        .map(|entity| entity.id().as_str())
        .collect::<HashSet<_>>();
    if candidates.is_empty() {
        return Helpers::default();
    }
    let mut named = HashSet::new();
    let mut relations = Vec::new();
    for constraint in constraints {
        let Ok(value) = cadmpeg_core::serde_erase::to_json_value(&constraint.relation) else {
            return Helpers::default();
        };
        let mut mentioned = HashSet::new();
        strings(&value, &mut mentioned);
        if bare(&constraint.relation)
            && mentioned
                .iter()
                .any(|text| candidates.contains(text.as_str()))
        {
            relations.push(constraint.id.clone());
        } else {
            named.extend(mentioned);
        }
    }
    let free = |id: &SketchEntityId| !uses.contains(id) && !named.contains(id.as_str());
    let helpers = entities
        .iter()
        .filter(|entity| entity.helper.is_some() && free(entity.id()))
        .collect::<Vec<_>>();
    let records = helpers
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    let point_types = helpers
        .iter()
        .filter_map(|entity| match entity.helper {
            Some(Helper::PointType(kind)) => Some((entity.id().clone(), kind)),
            _ => None,
        })
        .collect();
    let helper_curves = helpers
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry.definition(),
                Geometry::Line { .. } | Geometry::Arc { .. } | Geometry::Circle { .. }
            )
        })
        .map(|entity| entity.id().clone())
        .collect();
    let selector_zero = helpers
        .iter()
        .filter(|entity| matches!(entity.helper, Some(Helper::SelectorZero)))
        .map(|entity| entity.id().clone())
        .collect();
    let curves = records.iter().collect::<HashSet<_>>();
    let derived = derived
        .filter(|point| {
            !point.roles.is_empty()
                && point.roles.iter().all(|role| curves.contains(&role.of))
                && free(&point.id)
        })
        .map(|point| point.id.clone())
        .collect();
    Helpers {
        records,
        point_types,
        curves: helper_curves,
        selector_zero,
        derived,
        relations,
    }
}

/// Whether `relation` is a native relation without a value.
fn bare(relation: &SketchRelation<Planar>) -> bool {
    matches!(relation, SketchRelation::Native { values, .. } if values.is_empty())
}

/// What [`leave_out`] left out of the design, and the helper point records
/// that stay.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct LeftOut {
    /// The helper records that left the design, and the points the decoder
    /// built on them.
    pub(in crate::design_v11) records: Vec<SketchEntityId>,
    /// Those of [`Self::records`] whose place a curve that stays states as
    /// its start, end or center. The value of such a record stays in that
    /// curve, and the design states no sketch point for it.
    pub(in crate::design_v11) folded: Vec<SketchEntityId>,
    /// Those of [`Self::records`] whose place a point entity of the sketch
    /// that stays states. The place stays in that point.
    pub(in crate::design_v11) restated: Vec<SketchEntityId>,
    /// Those of [`Self::records`] that the decoder built: a point at the end
    /// of a curve record or at a locus a relation names, which the source
    /// states no record of. Its place leaves with the records that it stands
    /// on, whose loss [`Self::records`] names.
    pub(in crate::design_v11) built: Vec<SketchEntityId>,
    /// The relations without a value that named only records that left.
    pub(in crate::design_v11) relations: Vec<SketchConstraintId>,
    /// The helper point records that stay points of the sketch: a relation
    /// with a value or another part of the design names them, a relation
    /// without a value names them together with an entity that stays, or a
    /// feature that picks their sketch as a whole keeps their point type
    /// ([`keeps`]).
    pub(in crate::design_v11) stated: Vec<SketchEntityId>,
}

/// Leave out of `design` the helpers of `helpers` that it holds and that
/// nothing else in it names, the relations of `helpers.relations` that name
/// only entities left out, and the roles on those entities. A helper point
/// record is no point of the sketch even where a curve of the sketch that
/// stays starts, ends or centres on its place, or where a point entity of the
/// sketch states that place; the curve or the point states it. A helper stays
/// where a relation still names it, where a relation without a value names it
/// together with an entity that stays, for a point record of
/// type 6 or 8 where an operation that keeps the type picks its sketch as a
/// whole ([`keeps`]), and for a line, arc or circle record where an operation
/// that can take open profile curves picks its sketch as a whole
/// ([`takes_open_curves`]). A copy of a helper that a block instance makes leaves and stays with
/// the helper.
pub(in crate::design_v11) fn leave_out(design: &mut Design, helpers: &Helpers) -> LeftOut {
    let mut left = LeftOut::default();
    if helpers.records.is_empty() {
        return left;
    }
    let candidates = helpers.relations.iter().collect::<HashSet<_>>();
    let entities = std::mem::take(&mut design.sketch_entities);
    let constraints = std::mem::take(&mut design.sketch_constraints);
    let evaluations = std::mem::take(&mut design.evaluations);
    let names = std::mem::take(&mut design.names);
    let (bare, rest): (Vec<_>, Vec<_>) = constraints
        .iter()
        .partition(|constraint| candidates.contains(&constraint.id));
    let rest = cadmpeg_core::serde_erase::to_json_value(&rest);
    let value = cadmpeg_core::serde_erase::to_json_value(&*design);
    let mentions = bare
        .iter()
        .map(|constraint| {
            let value = cadmpeg_core::serde_erase::to_json_value(&constraint.relation).ok()?;
            let mut mentioned = HashSet::new();
            strings(&value, &mut mentioned);
            Some((constraint.id.clone(), mentioned))
        })
        .collect::<Option<Vec<_>>>();
    design.sketch_entities = entities;
    design.sketch_constraints = constraints;
    design.evaluations = evaluations;
    design.names = names;
    let (Ok(rest), Ok(value), Some(mentions)) = (rest, value, mentions) else {
        return left;
    };
    let mut named = HashSet::new();
    strings(&rest, &mut named);
    strings(&value, &mut named);
    let mut whole = HashMap::<String, Vec<String>>::new();
    let mut open = HashSet::new();
    for feature in value
        .get("features")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let operation = &feature["definition"]["operation"];
        let Some(kind) = operation["kind"].as_str() else {
            continue;
        };
        let mut picked = HashSet::new();
        picked_sketches(operation, &mut picked);
        if takes_open_curves(kind, operation) {
            open.extend(picked.iter().cloned());
        }
        for sketch in picked {
            whole.entry(sketch).or_default().push(kind.to_owned());
        }
    }
    let curves = helpers
        .curves
        .iter()
        .map(SketchEntityId::as_str)
        .collect::<HashSet<_>>();
    let point_types = helpers
        .point_types
        .iter()
        .map(|(id, kind)| (id.as_str(), *kind))
        .collect::<HashMap<_, _>>();
    let ids = design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.as_str())
        .collect::<HashSet<_>>();
    let records = helpers.records.iter().collect::<HashSet<_>>();
    let listed = helpers
        .records
        .iter()
        .chain(&helpers.derived)
        .map(SketchEntityId::as_str)
        .collect::<HashSet<_>>();
    let mut gone = design
        .sketch_entities
        .iter()
        .filter(|entity| {
            let kept_point = point_types
                .get(entity.id.as_str())
                .zip(whole.get(entity.sketch.as_str()))
                .is_some_and(|(point_type, kinds)| {
                    kinds.iter().any(|kind| keeps(kind, *point_type))
                });
            let kept_curve =
                curves.contains(entity.id.as_str()) && open.contains(entity.sketch.as_str());
            !(kept_point || kept_curve)
        })
        .map(|entity| entity.id.as_str())
        .filter(|id| listed.contains(id) && !named.contains(*id))
        .collect::<HashSet<_>>();
    // A block instance's copy of an entity leaves with that entity, and keeps it where something
    // names the copy.
    let copies = design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Defined { form, .. } => match form.as_ref() {
                EntityForm::Instanced { of, .. } => Some((entity.id.as_str(), of.as_str())),
                _ => None,
            },
            EntityDefinition::Free(_) => None,
        })
        .collect::<Vec<_>>();
    let copied = copies
        .iter()
        .filter(|(copy, of)| gone.contains(of) && !named.contains(*copy))
        .map(|(copy, _)| *copy)
        .collect::<Vec<_>>();
    gone.extend(copied);
    let mut dropped = HashSet::new();
    loop {
        dropped.clear();
        let mut kept = HashSet::new();
        for (id, mentioned) in &mentions {
            let operands = mentioned
                .iter()
                .map(String::as_str)
                .filter(|text| ids.contains(text))
                .collect::<Vec<_>>();
            if !operands.is_empty() && operands.iter().all(|text| gone.contains(text)) {
                dropped.insert(id.clone());
            } else {
                kept.extend(operands);
            }
        }
        let before = gone.len();
        gone.retain(|id| !kept.contains(id));
        for (copy, of) in &copies {
            if gone.contains(copy) != gone.contains(of) {
                gone.remove(copy);
                gone.remove(of);
            }
        }
        if gone.len() == before {
            break;
        }
    }
    left.stated = design
        .sketch_entities
        .iter()
        .filter(|entity| records.contains(&entity.id) && !gone.contains(entity.id.as_str()))
        .filter(|entity| is_point(entity))
        .map(|entity| entity.id.clone())
        .collect();
    left.folded = design
        .sketch_entities
        .iter()
        .filter(|entity| gone.contains(entity.id.as_str()) && is_point(entity))
        .filter(|entity| {
            entity
                .roles
                .iter()
                .any(|role| !gone.contains(role.of.as_str()))
        })
        .map(|entity| entity.id.clone())
        .collect();
    let stated = design
        .sketch_entities
        .iter()
        .filter(|entity| !gone.contains(entity.id.as_str()))
        .flat_map(places)
        .collect::<HashSet<_>>();
    left.restated = design
        .sketch_entities
        .iter()
        .filter(|entity| gone.contains(entity.id.as_str()) && is_point(entity))
        .filter(|entity| places(entity).iter().any(|at| stated.contains(at)))
        .map(|entity| entity.id.clone())
        .collect();
    if gone.is_empty() {
        return left;
    }
    let gone = gone.into_iter().map(str::to_owned).collect::<HashSet<_>>();
    design
        .sketch_entities
        .retain(|entity| !gone.contains(entity.id.as_str()));
    for entity in &mut design.sketch_entities {
        entity.roles.retain(|role| !gone.contains(role.of.as_str()));
    }
    design
        .sketch_constraints
        .retain(|constraint| !dropped.contains(&constraint.id));
    left.records = helpers
        .records
        .iter()
        .chain(&helpers.derived)
        .filter(|id| gone.contains(id.as_str()))
        .cloned()
        .collect();
    left.relations = helpers
        .relations
        .iter()
        .filter(|id| dropped.contains(*id))
        .cloned()
        .collect();
    left.built = helpers
        .derived
        .iter()
        .filter(|id| gone.contains(id.as_str()))
        .cloned()
        .collect();
    left
}

/// The places an entity states, with the sketch they lie in: a point's
/// position, the ends of a line, the point an infinite line runs through, and
/// the centre of a circle or an arc. Two records of one sketch that state one
/// pair of coordinates compare equal.
fn places(entity: &SketchEntity<Planar>) -> Vec<(String, u64, u64)> {
    let sketch = entity.sketch.as_str().to_owned();
    let key = |at: FinitePoint2| {
        let at = at.get();
        (sketch.clone(), at.u.to_bits(), at.v.to_bits())
    };
    let curve = match &entity.definition {
        EntityDefinition::Free(curve) => curve,
        EntityDefinition::Defined { solved, .. } => match solved {
            Some(curve) => curve,
            None => return Vec::new(),
        },
    };
    match curve {
        PlanarCurve::Point(at) => vec![key(*at)],
        PlanarCurve::Line { start, end } => vec![key(*start), key(*end)],
        PlanarCurve::InfiniteLine { through, .. } => vec![key(*through)],
        PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => {
            vec![key(*center)]
        }
        _ => Vec::new(),
    }
}

/// Whether `entity` is a point of its sketch.
fn is_point(entity: &SketchEntity<Planar>) -> bool {
    matches!(
        &entity.definition,
        EntityDefinition::Free(PlanarCurve::Point(_))
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Point(_)),
                ..
            }
    )
}

/// What [`name_hole_positions`] reports for holes that pick a whole sketch.
pub(in crate::design_v11) struct NamedHoles {
    /// Positions unread because no position point remains.
    pub(in crate::design_v11) unread: Vec<FeatureId>,
    /// A point record of selector 0 and point type 0 left the position
    /// sketch. The decoder reads that record as no position of the hole.
    pub(in crate::design_v11) assumed: Vec<FeatureId>,
}

/// The loss for a hole whose position sketch lost a point record of selector
/// 0 and point type 0. The record is a position while it stays; leaving it
/// out is the assumption of open item EV-253.
pub(in crate::design_v11) fn selector_zero_position_note(feature: &FeatureId) -> LossNote {
    SldprtLossCode::DesignHolePointTypeAssumed.note(format!(
        "{feature}: the point records of selector 0 and point type 0 in the position sketch are \
         read as no positions of the hole (EV-253)"
    ))
}

/// Name the positions of each hole that picks a whole sketch in which a point
/// of `helper_points` stays ([`name_positions`]), in the features and in
/// their configuration definitions. A sketch in `lost_sketches` lost a point
/// record of selector 0 and point type 0. [`NamedHoles::unread`] are the holes
/// whose positions are unread. [`NamedHoles::assumed`] are the holes that
/// lost such a record.
pub(in crate::design_v11) fn name_hole_positions(
    design: &mut Design,
    helper_points: &HashMap<SketchEntityId, Helper>,
    lost_sketches: &HashSet<SketchId>,
) -> NamedHoles {
    let entities = &design.sketch_entities;
    let overridden = design.configurations.iter_mut().flat_map(|configuration| {
        configuration
            .overrides
            .features
            .iter_mut()
            .filter_map(|(id, state)| Some((id, state.definition.as_mut()?)))
    });
    let definitions = design
        .features
        .iter_mut()
        .map(|feature| (&feature.id, &mut feature.definition))
        .chain(overridden);
    let mut unread = Vec::new();
    let mut assumed = Vec::new();
    for (id, definition) in definitions {
        let (is_unread, is_assumed) = name_positions(
            &mut definition.operation,
            entities,
            helper_points,
            lost_sketches,
        );
        if is_unread && !unread.contains(id) {
            unread.push(id.clone());
        }
        if is_assumed && !assumed.contains(id) {
            assumed.push(id.clone());
        }
    }
    NamedHoles { unread, assumed }
}

/// Where `operation` is a hole that picks a whole sketch of `entities` in
/// which a non-construction point of `helper_points` stays, name its
/// positions: the points of the sketch that are no helper and no
/// construction, in sketch order, with no center source, as no pick targets a
/// whole sketch. Where no such point is left, the positions are unread.
/// A point record of selector 0 and point type 0 is a position while it
/// stays. Where `lost_sketches` holds the sketch, that record left: the
/// positions stay the whole sketch when another position point remains, and
/// they are unread when none remains. The pair is whether the positions are
/// unread, and whether such a record left this sketch.
fn name_positions(
    operation: &mut FeatureOperation,
    entities: &[SketchEntity<Planar>],
    helper_points: &HashMap<SketchEntityId, Helper>,
    lost_sketches: &HashSet<SketchId>,
) -> (bool, bool) {
    let FeatureOperation::Hole(hole) = operation else {
        return (false, false);
    };
    let HolePositions::Points { points, centers } = &mut hole.positions else {
        return (false, false);
    };
    let Picks::Named(picks) = &points.picks else {
        return (false, false);
    };
    let [only] = picks.as_slice() else {
        return (false, false);
    };
    let PickTarget::Sketch(sketch) = &only.target else {
        return (false, false);
    };
    let points_of_sketch = || {
        entities.iter().filter(|entity| {
            &entity.sketch == sketch
                && entity.construction != Some(true)
                && matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(_))
                        | EntityDefinition::Defined {
                            solved: Some(PlanarCurve::Point(_)),
                            ..
                        }
                )
        })
    };
    let lost = lost_sketches.contains(sketch);
    let helper_stays = points_of_sketch().any(|entity| helper_points.contains_key(&entity.id));
    if !helper_stays && !lost {
        return (false, false);
    }
    if !helper_stays {
        if points_of_sketch().next().is_some() {
            return (false, true);
        }
        *centers = None;
        points.picks = Picks::Unread;
        return (true, true);
    }
    let named = points_of_sketch()
        .filter(|entity| !helper_points.contains_key(&entity.id))
        .map(|entity| super::pick(PickTarget::SketchEntity(entity.id.clone())))
        .collect::<Vec<_>>();
    *centers = None;
    points.picks = if named.is_empty() {
        Picks::Unread
    } else {
        Members::new(named).map_or(Picks::Unread, Picks::Named)
    };
    (matches!(points.picks, Picks::Unread), lost)
}

/// Whether an operation of `kind` that picks a sketch as a whole keeps its
/// point records of `point_type` (6 or 8, open item EV-253): a pattern's
/// sketch points, a sweep's path and a sheet metal flange's sketch keep both;
/// a hole keeps type 6 and takes no type 8 point as a position.
fn keeps(kind: &str, point_type: u16) -> bool {
    match kind {
        "pattern" | "sweep" | "sheet_metal" => true,
        "hole" => point_type == 6,
        _ => false,
    }
}

/// Whether an operation of `kind`, serialized as `operation`, can take open
/// curves of a sketch it picks as a whole as its profile: a rib, a sweep, a
/// sheet metal flange, or an operation whose result is a thin wall or a sheet.
fn takes_open_curves(kind: &str, operation: &serde_json::Value) -> bool {
    matches!(kind, "rib" | "sweep" | "sheet_metal") || open_body(operation)
}

/// Whether `value` holds a `body` whose kind is a thin wall or a sheet.
fn open_body(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(items) => items.iter().any(open_body),
        serde_json::Value::Object(fields) => {
            fields.get("body").is_some_and(|body| {
                matches!(
                    body.get("kind").and_then(serde_json::Value::as_str),
                    Some("thin" | "sheet")
                )
            }) || fields.values().any(open_body)
        }
        _ => false,
    }
}

/// The sketches that a pick of `value` targets as a whole: each `target`
/// of kind `sketch`, into `into`.
fn picked_sketches(value: &serde_json::Value, into: &mut HashSet<String>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                picked_sketches(item, into);
            }
        }
        serde_json::Value::Object(fields) => {
            if let Some(serde_json::Value::Object(target)) = fields.get("target") {
                if let (Some("sketch"), Some(serde_json::Value::String(sketch))) = (
                    target.get("kind").and_then(serde_json::Value::as_str),
                    target.get("value"),
                ) {
                    into.insert(sketch.clone());
                }
            }
            for item in fields.values() {
                picked_sketches(item, into);
            }
        }
        _ => {}
    }
}

/// Every string and object key of `value`, into `into`.
fn strings(value: &serde_json::Value, into: &mut HashSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            into.insert(text.clone());
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        serde_json::Value::Object(fields) => {
            for (key, item) in fields {
                into.insert(key.clone());
                strings(item, into);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        built_lines, keeps, leave_out, name_positions, picked_sketches, repeats, sketch_helpers,
        takes_open_curves, Helpers,
    };
    use crate::design_read::sketches::{
        self as read, Helper, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::dressup::{Bore, CenterSource, Hole, HolePositions, HoleShape};
    use cadmpeg_ir::design::ops::sketch::{
        AngleOperands, DefiningRole, EntityDefinition, EntityForm, EntityRole, Operand, Planar,
        PlanarCurve, SketchConstraint, SketchEntity, SketchRelation, SketchText, TextContent,
    };
    use cadmpeg_ir::design::ops::swept::Rib;
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picks, Selection};
    use cadmpeg_ir::document::Design;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    use cadmpeg_ir::units::FinitePoint2;
    use std::collections::{BTreeSet, HashMap, HashSet};

    fn sketch() -> SketchId {
        SketchId::mint("synthetic:test:sketch#helpers").unwrap()
    }

    fn entity_id(key: &str) -> SketchEntityId {
        SketchEntityId::mint(format!("synthetic:test:entity#{key}")).unwrap()
    }

    fn relation_id(key: &str) -> SketchConstraintId {
        SketchConstraintId::mint(format!("synthetic:test:relation#{key}")).unwrap()
    }

    fn point(key: &str, roles: Vec<EntityRole<Planar>>) -> SketchEntity<Planar> {
        point_at(key, [0.0, 0.0], roles)
    }

    fn point_at(
        key: &str,
        [u, v]: [f64; 2],
        roles: Vec<EntityRole<Planar>>,
    ) -> SketchEntity<Planar> {
        SketchEntity {
            id: entity_id(key),
            sketch: sketch(),
            definition: EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(Point2::new(u, v)).expect("a finite point"),
            )),
            roles,
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    fn bare(key: &str, operands: &[&str]) -> SketchConstraint<Planar> {
        SketchConstraint {
            id: relation_id(key),
            sketch: sketch(),
            relation: SketchRelation::Native {
                kind: cadmpeg_core::nonblank_literal!("synthetic:relation"),
                operands: operands
                    .iter()
                    .map(|key| Operand::Entity(entity_id(key)))
                    .collect(),
                values: Vec::new(),
            },
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    /// A helper leaves with the relations without a value that name only
    /// helpers; a relation that also names a kept entity keeps its helper.
    #[test]
    fn helpers_leave_with_the_relations_that_name_only_helpers() {
        let mut design = Design::default();
        let end = EntityRole {
            of: entity_id("helper-a"),
            role: DefiningRole::End,
        };
        design.sketch_entities = vec![
            point("kept", vec![end]),
            point("helper-a", Vec::new()),
            point("helper-b", Vec::new()),
        ];
        design.sketch_constraints = vec![
            bare("only-a", &["helper-a"]),
            bare("b-and-kept", &["helper-b", "kept"]),
        ];
        let helpers = Helpers {
            records: vec![entity_id("helper-a"), entity_id("helper-b")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::new(),
            derived: Vec::new(),
            relations: vec![relation_id("only-a"), relation_id("b-and-kept")],
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("helper-a")]);
        assert_eq!(left.relations, [relation_id("only-a")]);
        assert!(left.folded.is_empty());
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("kept"), entity_id("helper-b")]);
        assert!(design.sketch_entities[0].roles.is_empty());
        assert_eq!(design.sketch_constraints.len(), 1);
    }

    /// A block instance's copy of a helper leaves with the helper. A relation that keeps one copy
    /// keeps the helper and its other copies.
    #[test]
    fn copies_of_a_helper_leave_and_stay_with_it() {
        let copy = |id: &str, of: &str| {
            let mut copy = point(id, Vec::new());
            let EntityDefinition::Free(solved) = copy.definition.clone() else {
                panic!("a free point")
            };
            copy.definition = EntityDefinition::Defined {
                form: Box::new(EntityForm::Instanced {
                    instance: entity_id("instance"),
                    of: entity_id(of),
                }),
                solved: Some(solved),
            };
            copy
        };
        let mut design = Design {
            sketch_entities: vec![
                point("kept", Vec::new()),
                point("helper-a", Vec::new()),
                point("helper-b", Vec::new()),
                copy("a1", "helper-a"),
                copy("b1", "helper-b"),
                copy("b2", "helper-b"),
            ],
            sketch_constraints: vec![distance("b1", "kept")],
            ..Default::default()
        };
        let helpers = Helpers {
            records: vec![entity_id("helper-a"), entity_id("helper-b")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::new(),
            derived: Vec::new(),
            relations: Vec::new(),
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("helper-a")]);
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, ["kept", "helper-b", "b1", "b2"].map(entity_id));
    }

    fn distance(a: &str, b: &str) -> SketchConstraint<Planar> {
        SketchConstraint {
            relation: SketchRelation::Distance {
                a: Operand::Entity(entity_id(a)),
                b: Operand::Entity(entity_id(b)),
                along: None,
                doubled: None,
                value: Dimension::Literal(Length::new(100.0).unwrap()),
            },
            ..bare("distance", &[])
        }
    }

    fn line(key: &str, start: [f64; 2], end: [f64; 2]) -> read::SketchEntity {
        let [start, end] = [start, end].map(|[u, v]| Point2::new(u, v));
        let geometry = SketchGeometry::try_from(Geometry::Line { start, end }).unwrap();
        read::SketchEntity::new(entity_id(key), sketch(), geometry)
    }

    /// A line built for a relation leaves for the line record between the
    /// same points, and its relations name the line record; a relation that
    /// names both lines keeps the built line.
    #[test]
    fn a_built_line_leaves_for_the_line_record_between_its_points() {
        let mut built = line("built", [0.0, 0.0], [0.0, 30.0]);
        built.geometry_ref = Some("synthetic:test:relation#1:solver-line:2".to_owned());
        let mut record = line("record", [0.0, 30.0], [0.0, 0.0]);
        record.native_ref = Some("synthetic:test:record#1".to_owned());
        let mut other = line("other", [10.0, 0.0], [10.0, 30.0]);
        other.native_ref = Some("synthetic:test:record#2".to_owned());
        let entities = [&built, &record, &other];
        let mut constraints = vec![bare("distance", &["built", "other"])];
        let moved = built_lines(&entities, |_| false, &mut constraints);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].dropped, entity_id("built"));
        assert_eq!(moved[0].kept, entity_id("record"));
        assert_eq!(moved[0].moved, vec![relation_id("distance")]);
        assert_eq!(constraints, vec![bare("distance", &["record", "other"])]);

        let mut constraints = vec![distance("built", "other")];
        assert_eq!(built_lines(&entities, |_| false, &mut constraints).len(), 1);
        assert_eq!(constraints, vec![distance("record", "other")]);

        let mut constraints = vec![bare("both", &["built", "record"])];
        assert!(built_lines(&entities, |_| false, &mut constraints).is_empty());
        assert_eq!(constraints, vec![bare("both", &["built", "record"])]);
        let mut constraints = vec![bare("distance", &["built", "other"])];
        assert!(
            built_lines(&entities, |id| id == &entity_id("built"), &mut constraints).is_empty()
        );
    }

    fn angle(a: &str, b: &str) -> SketchConstraint<Planar> {
        SketchConstraint {
            relation: SketchRelation::Angle {
                between: AngleOperands::Between([
                    Operand::Entity(entity_id(a)),
                    Operand::Entity(entity_id(b)),
                ]),
                sector: None,
                value: Dimension::Literal(Angle::new(0.5).unwrap()),
            },
            ..bare("angle", &[])
        }
    }

    /// An angle on a built line moves to a line record that runs the same
    /// way, and keeps the built line where the record runs the other way.
    #[test]
    fn an_angle_moves_only_to_a_line_record_in_its_direction() {
        let mut built = line("built", [0.0, 0.0], [0.0, 30.0]);
        built.geometry_ref = Some("synthetic:test:relation#1:solver-line:2".to_owned());
        let mut other = line("other", [10.0, 0.0], [20.0, 30.0]);
        other.native_ref = Some("synthetic:test:record#2".to_owned());
        for (record_ends, moves) in [
            ([[0.0, 0.0], [0.0, 30.0]], true),
            ([[0.0, 30.0], [0.0, 0.0]], false),
        ] {
            let mut record = line("record", record_ends[0], record_ends[1]);
            record.native_ref = Some("synthetic:test:record#1".to_owned());
            let entities = [&built, &record, &other];
            let mut constraints = vec![angle("built", "other")];
            let moved = built_lines(&entities, |_| false, &mut constraints);
            assert_eq!(moved.len(), usize::from(moves));
            let expected = if moves { "record" } else { "built" };
            assert_eq!(constraints, vec![angle(expected, "other")]);
        }
    }

    /// A state `0` line repeats a state `1` line record of the same ends,
    /// but never a helper record.
    #[test]
    fn a_state_zero_line_repeats_no_helper() {
        let ends = vec![
            "synthetic:test:point#1".to_owned(),
            "synthetic:test:point#2".to_owned(),
        ];
        let mut dropped = line("state-0", [0.0, 0.0], [0.0, 30.0]);
        dropped.native_ref = Some("synthetic:test:record#1".to_owned());
        dropped.endpoint_refs.clone_from(&ends);
        let mut kept = line("state-1", [0.0, 0.0], [0.0, 30.0]);
        kept.native_ref = Some("synthetic:test:record#2".to_owned());
        kept.endpoint_refs = ends;
        let outside = std::collections::HashSet::from([entity_id("state-0")]);
        let repeated = repeats(&[&dropped, &kept], &outside, |_| false, &mut Vec::new());
        assert_eq!(repeated.len(), 1);
        assert_eq!(repeated[0].kept, entity_id("state-1"));
        kept.helper = Some(Helper::Stated);
        assert!(repeats(&[&dropped, &kept], &outside, |_| false, &mut Vec::new()).is_empty());
    }

    fn circle(key: &str, center: [f64; 2], radius: f64) -> read::SketchEntity {
        let geometry = SketchGeometry::try_from(Geometry::Circle {
            center: Point2::new(center[0], center[1]),
            radius: Length::new(radius).unwrap(),
        })
        .unwrap();
        read::SketchEntity::new(entity_id(key), sketch(), geometry)
    }

    /// A state `0` full circle, which has no end records, repeats a state
    /// `1` full circle of the same center record and geometry; a circle of
    /// another center record or radius, a circle with no center record, and
    /// an arc whose end records are not admitted repeat nothing.
    #[test]
    fn a_state_zero_full_circle_repeats_by_its_center_record() {
        let center = "synthetic:test:point#1".to_owned();
        let mut dropped = circle("state-0", [5.0, 5.0], 10.0);
        dropped.native_ref = Some("synthetic:test:record#1".to_owned());
        dropped.center_ref = Some(center.clone());
        let mut kept = circle("state-1", [5.0, 5.0], 10.0);
        kept.native_ref = Some("synthetic:test:record#2".to_owned());
        kept.center_ref = Some(center.clone());
        let outside = std::collections::HashSet::from([entity_id("state-0")]);
        let repeated = repeats(&[&dropped, &kept], &outside, |_| false, &mut Vec::new());
        assert_eq!(repeated.len(), 1);
        assert_eq!(repeated[0].kept, entity_id("state-1"));
        assert_eq!(repeated[0].dropped, entity_id("state-0"));

        let mut other_center = kept.clone();
        other_center.center_ref = Some("synthetic:test:point#2".to_owned());
        let mut other_radius = circle("state-1", [5.0, 5.0], 12.0);
        other_radius.native_ref.clone_from(&kept.native_ref);
        other_radius.center_ref = Some(center);
        for kept in [&other_center, &other_radius] {
            assert!(repeats(&[&dropped, kept], &outside, |_| false, &mut Vec::new()).is_empty());
        }
        let mut unanchored = dropped.clone();
        unanchored.center_ref = None;
        let mut unanchored_kept = kept.clone();
        unanchored_kept.center_ref = None;
        let entities = [&unanchored, &unanchored_kept];
        assert!(repeats(&entities, &outside, |_| false, &mut Vec::new()).is_empty());

        let arc = |key: &str| {
            let geometry = SketchGeometry::try_from(Geometry::Arc {
                center: Point2::new(5.0, 5.0),
                radius: Length::new(10.0).unwrap(),
                start_angle: Angle::new(0.0).unwrap(),
                end_angle: Angle::new(1.0).unwrap(),
            })
            .unwrap();
            let mut arc = read::SketchEntity::new(entity_id(key), sketch(), geometry);
            arc.center_ref = Some("synthetic:test:point#1".to_owned());
            arc
        };
        let mut dropped_arc = arc("state-0");
        dropped_arc.native_ref = Some("synthetic:test:record#1".to_owned());
        let mut kept_arc = arc("state-1");
        kept_arc.native_ref = Some("synthetic:test:record#2".to_owned());
        let entities = [&dropped_arc, &kept_arc];
        assert!(repeats(&entities, &outside, |_| false, &mut Vec::new()).is_empty());
    }

    /// A helper point record that holds a role on a curve that stays leaves:
    /// the curve states its place, and the design states no sketch point for
    /// it.
    #[test]
    fn a_helper_point_on_a_curve_that_stays_leaves_as_its_end() {
        let mut design = Design::default();
        let end = EntityRole {
            of: entity_id("curve"),
            role: DefiningRole::End,
        };
        design.sketch_entities = vec![point("curve", Vec::new()), point("helper", vec![end])];
        let helpers = Helpers {
            records: vec![entity_id("helper")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::new(),
            derived: Vec::new(),
            relations: Vec::new(),
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("helper")]);
        assert_eq!(left.folded, [entity_id("helper")]);
        assert_eq!(design.sketch_entities.len(), 1);
    }

    /// A helper point record that lies where a point of the sketch stays
    /// leaves, and that point states its place: no curve names the record.
    #[test]
    fn a_helper_point_at_the_place_a_point_states_is_restated() {
        let mut design = Design {
            sketch_entities: vec![
                point_at("stays", [1.0, 2.0], Vec::new()),
                point_at("helper", [1.0, 2.0], Vec::new()),
            ],
            ..Design::default()
        };
        let helpers = Helpers {
            records: vec![entity_id("helper")],
            ..Helpers::default()
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("helper")]);
        assert_eq!(left.restated, [entity_id("helper")]);
        assert!(left.folded.is_empty());
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("stays")]);
    }

    /// A point the decoder built on a helper record leaves with it, and
    /// [`LeftOut::built`] names it: the source states no record for it.
    #[test]
    fn a_point_the_decoder_built_leaves_with_the_record_it_stands_on() {
        let end = EntityRole {
            of: entity_id("helper-line"),
            role: DefiningRole::End,
        };
        let mut design = Design {
            sketch_entities: vec![
                point("helper-line", Vec::new()),
                point_at("built", [3.0, 4.0], vec![end]),
            ],
            ..Design::default()
        };
        let helpers = Helpers {
            records: vec![entity_id("helper-line")],
            derived: vec![entity_id("built")],
            ..Helpers::default()
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("helper-line"), entity_id("built")]);
        assert_eq!(left.built, [entity_id("built")]);
        assert!(design.sketch_entities.is_empty());
    }

    /// A point record of selector 0 and point type 0 and a stated helper
    /// point record leave where a curve that stays ends on them. Each leaves
    /// as its own role, which names the curve, so the curve that stays holds
    /// no role of a record that left.
    #[test]
    fn a_helper_point_leaves_where_a_curve_ends_on_it() {
        let mut design = Design::default();
        let end = || EntityRole {
            of: entity_id("curve"),
            role: DefiningRole::End,
        };
        design.sketch_entities = vec![
            point("curve", Vec::new()),
            point("stated", vec![end()]),
            point("selector-zero", vec![end()]),
        ];
        let helpers = Helpers {
            records: vec![entity_id("stated"), entity_id("selector-zero")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::from([entity_id("selector-zero")]),
            derived: Vec::new(),
            relations: Vec::new(),
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(
            left.records,
            [entity_id("stated"), entity_id("selector-zero")]
        );
        assert_eq!(
            left.folded,
            [entity_id("stated"), entity_id("selector-zero")]
        );
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("curve")]);
        assert!(design.sketch_entities[0].roles.is_empty());
        assert!(design.sketch_entities.iter().all(|entity| entity
            .roles
            .iter()
            .all(|role| !left.records.contains(&role.of))));
    }

    /// A helper point record that a relation with a value names stays a
    /// point of the sketch, and [`Helpers`] reports it as a stated point; a
    /// helper point record that no curve and nothing else keeps leaves with
    /// the value it states.
    #[test]
    fn a_stated_helper_point_is_the_point_a_relation_keeps() {
        let mut design = Design {
            sketch_entities: vec![
                point("kept", Vec::new()),
                point("named-helper", Vec::new()),
                point("free-helper", Vec::new()),
            ],
            sketch_constraints: vec![distance("named-helper", "kept")],
            ..Design::default()
        };
        let helpers = Helpers {
            records: vec![entity_id("named-helper"), entity_id("free-helper")],
            ..Helpers::default()
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.stated, [entity_id("named-helper")]);
        assert_eq!(left.records, [entity_id("free-helper")]);
        assert!(left.folded.is_empty());
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("kept"), entity_id("named-helper")]);
    }

    /// A selector-0 point record is a helper the sketch can leave out. A
    /// relation with a value names it, so it stays.
    #[test]
    fn a_selector_zero_point_record_stays_when_a_relation_names_it() {
        let geometry = SketchGeometry::try_from(Geometry::Point {
            position: Point2::new(0.0, 0.0),
        })
        .unwrap();
        let mut record = read::SketchEntity::new(entity_id("selector-zero"), sketch(), geometry);
        record.helper = Some(Helper::SelectorZero);
        let curve = line("curve", [0.0, 0.0], [10.0, 0.0]);
        let helpers = sketch_helpers(&[&record, &curve], std::iter::empty(), &HashSet::new(), &[]);
        assert_eq!(helpers.records, [entity_id("selector-zero")]);
        assert_eq!(
            helpers.selector_zero,
            HashSet::from([entity_id("selector-zero")])
        );
        let helpers = sketch_helpers(
            &[&record, &curve],
            std::iter::empty(),
            &HashSet::new(),
            &[distance("selector-zero", "curve")],
        );
        assert!(helpers.records.is_empty());
        assert!(helpers.selector_zero.is_empty());
    }

    /// A hole that picks `sketch` as a whole, with the center source that a
    /// planar position sketch states.
    fn whole_sketch_hole(sketch: SketchId) -> FeatureOperation {
        FeatureOperation::Hole(Box::new(Hole {
            positions: HolePositions::Points {
                points: Selection {
                    at: Anchor::Input,
                    picks: Picks::Named(
                        Members::new(vec![crate::design_v11::sketch::pick(PickTarget::Sketch(
                            sketch,
                        ))])
                        .unwrap(),
                    ),
                    native: None,
                },
                centers: Some(BTreeSet::from([CenterSource::Points])),
            },
            start: None,
            direction: None,
            shape: HoleShape::Bore(Bore {
                diameter: None,
                head: None,
                taper: None,
                bottom: None,
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: None,
            standard: None,
            thread: None,
            targets: None,
            series: Vec::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))
    }

    /// A feature whose operation is [`whole_sketch_hole`].
    fn hole_on(sketch: SketchId) -> Feature {
        Feature {
            unstated: None,
            id: FeatureId::mint("synthetic:test:feature#hole").unwrap(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: whole_sketch_hole(sketch),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        }
    }

    /// The picks and the center sources of the positions of `operation`.
    fn positions(
        operation: &FeatureOperation,
    ) -> (Option<Vec<PickTarget>>, Option<BTreeSet<CenterSource>>) {
        let FeatureOperation::Hole(hole) = operation else {
            panic!("hole")
        };
        let HolePositions::Points { points, centers } = &hole.positions else {
            panic!("points")
        };
        let picks = match &points.picks {
            Picks::Named(picks) => Some(
                picks
                    .as_slice()
                    .iter()
                    .map(|pick| pick.target.clone())
                    .collect(),
            ),
            _ => None,
        };
        (picks, centers.clone())
    }

    /// A hole that picks a whole sketch in which a non-construction helper
    /// point stays names the other points that are no construction, with no
    /// center source; where only helper points are left its positions are
    /// unread; a construction helper point or none keeps the whole sketch.
    #[test]
    fn a_hole_names_its_positions_where_a_helper_point_stays() {
        let construction = |key: &str| {
            let mut entity = point(key, Vec::new());
            entity.construction = Some(true);
            entity
        };
        let helpers = |keys: &[&str]| {
            keys.iter()
                .map(|key| (entity_id(key), Helper::Stated))
                .collect::<HashMap<_, _>>()
        };
        let entities = [
            point("a", Vec::new()),
            point("helper", Vec::new()),
            construction("construction"),
            point("b", Vec::new()),
        ];
        let mut operation = whole_sketch_hole(sketch());
        assert!(
            !name_positions(
                &mut operation,
                &entities,
                &helpers(&["helper"]),
                &HashSet::new(),
            )
            .0
        );
        assert_eq!(
            positions(&operation),
            (
                Some(vec![
                    PickTarget::SketchEntity(entity_id("a")),
                    PickTarget::SketchEntity(entity_id("b"))
                ]),
                None
            )
        );

        let mut operation = whole_sketch_hole(sketch());
        assert!(
            name_positions(
                &mut operation,
                &entities,
                &helpers(&["a", "helper", "b"]),
                &HashSet::new(),
            )
            .0
        );
        assert_eq!(positions(&operation), (None, None));

        let whole = (
            Some(vec![PickTarget::Sketch(sketch())]),
            Some(BTreeSet::from([CenterSource::Points])),
        );
        for keys in [&["construction"][..], &["other"][..]] {
            let mut operation = whole_sketch_hole(sketch());
            assert!(!name_positions(&mut operation, &entities, &helpers(keys), &HashSet::new()).0);
            assert_eq!(positions(&operation), whole, "{keys:?}");
        }
    }

    /// A hole whose only position point is a selector-0 point-type-0 record
    /// has unread positions when that record leaves, and the decoder charges
    /// `design.hole-point-type-assumed`. The point stays a position while it
    /// stays in the sketch. Another position point keeps the whole-sketch
    /// pick, and the loss is still charged.
    #[test]
    fn a_hole_whose_only_position_point_is_selector_zero_is_unread() {
        let end = || EntityRole {
            of: entity_id("curve"),
            role: DefiningRole::End,
        };
        let mut curve = point("curve", Vec::new());
        curve.definition = EntityDefinition::Free(PlanarCurve::Line {
            start: FinitePoint2::ZERO,
            end: FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        });
        let mut design = Design {
            sketch_entities: vec![curve, point("selector-zero", vec![end()])],
            features: vec![hole_on(sketch())],
            ..Design::default()
        };
        let helpers = Helpers {
            records: vec![entity_id("selector-zero")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::from([entity_id("selector-zero")]),
            derived: Vec::new(),
            relations: Vec::new(),
        };
        let left_out = leave_out(&mut design, &helpers);
        assert_eq!(left_out.records, [entity_id("selector-zero")]);
        assert_eq!(left_out.folded, [entity_id("selector-zero")]);
        let named =
            super::name_hole_positions(&mut design, &HashMap::new(), &HashSet::from([sketch()]));
        let feature = design.features[0].id.clone();
        assert_eq!(named.unread.as_slice(), std::slice::from_ref(&feature));
        assert_eq!(named.assumed.as_slice(), std::slice::from_ref(&feature));
        assert_eq!(
            positions(&design.features[0].definition.operation),
            (None, None)
        );
        let note = super::selector_zero_position_note(&feature);
        assert_eq!(note.code.local_code(), "design.hole-point-type-assumed");
        assert!(note.message.contains(feature.as_str()));

        let mut stayed = Design {
            sketch_entities: vec![point("selector-zero", Vec::new())],
            features: vec![hole_on(sketch())],
            ..Design::default()
        };
        let named = super::name_hole_positions(&mut stayed, &HashMap::new(), &HashSet::new());
        assert!(named.unread.is_empty());
        assert!(named.assumed.is_empty());
        let whole = (
            Some(vec![PickTarget::Sketch(sketch())]),
            Some(BTreeSet::from([CenterSource::Points])),
        );
        assert_eq!(positions(&stayed.features[0].definition.operation), whole);

        let mut kept = Design {
            sketch_entities: vec![point("kept", Vec::new())],
            features: vec![hole_on(sketch())],
            ..Design::default()
        };
        let named =
            super::name_hole_positions(&mut kept, &HashMap::new(), &HashSet::from([sketch()]));
        assert!(named.unread.is_empty());
        assert_eq!(
            named.assumed.as_slice(),
            std::slice::from_ref(&kept.features[0].id)
        );
        assert_eq!(positions(&kept.features[0].definition.operation), whole);
    }

    /// The positions that a hole names where a helper point stays pass the
    /// validation of the neutral model, whose rule refuses a center source
    /// where no pick targets a whole sketch.
    #[test]
    fn named_hole_positions_pass_the_neutral_validation() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};

        const CENTERS: &str = "design.holepositions-points-centers-present-where-no";
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/sldprt/Pair3/sketch_concentric_ring.SLDPRT"
        );
        let decoded = crate::SldprtCodec
            .decode(
                &mut std::io::Cursor::new(std::fs::read(path).unwrap()),
                &DecodeOptions::default(),
            )
            .unwrap();
        let mut ir = cadmpeg_test_support::EditableDecodeResult::from(decoded)
            .ir()
            .clone();
        let design = &mut ir.design;
        let sketch = design.sketches[0].id.clone();
        let mut helper = design
            .sketch_entities
            .iter()
            .find(|entity| {
                entity.sketch == sketch
                    && matches!(
                        entity.definition,
                        EntityDefinition::Free(PlanarCurve::Point(_))
                    )
            })
            .unwrap()
            .clone();
        helper.id = entity_id("kept-helper");
        design.sketch_entities.push(helper);
        let consumer = design
            .features
            .iter_mut()
            .find(|feature| !matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
            .unwrap();
        consumer.definition.operation = whole_sketch_hole(sketch);
        let centers = |ir: &cadmpeg_ir::CadIr| {
            cadmpeg_ir::validate_neutral(ir)
                .unwrap()
                .findings
                .iter()
                .any(|finding| finding.rule.as_str() == CENTERS)
        };
        assert!(!centers(&ir));
        let helpers = HashMap::from([(entity_id("kept-helper"), Helper::Stated)]);
        assert!(
            super::name_hole_positions(&mut ir.design, &helpers, &HashSet::new())
                .unread
                .is_empty()
        );
        let consumer = ir
            .design
            .features
            .iter()
            .find(|feature| matches!(feature.definition.operation, FeatureOperation::Hole(_)))
            .unwrap();
        assert!(matches!(
            positions(&consumer.definition.operation),
            (Some(picks), None) if !picks.is_empty()
                && picks.iter().all(|pick| matches!(pick, PickTarget::SketchEntity(_)))
        ));
        assert!(!centers(&ir));
        let mut kept = ir.clone();
        for feature in &mut kept.design.features {
            if let FeatureOperation::Hole(hole) = &mut feature.definition.operation {
                if let HolePositions::Points { centers, .. } = &mut hole.positions {
                    *centers = Some(BTreeSet::from([CenterSource::Points]));
                }
            }
        }
        assert!(
            centers(&kept),
            "the rule refuses named points with a center source"
        );
    }

    /// A pattern, a sweep and a sheet metal flange keep the point records of
    /// type 6 and 8 of a sketch they pick as a whole; a hole keeps type 6
    /// only; other operations keep neither.
    #[test]
    fn whole_sketch_consumers_keep_their_point_types() {
        for (kind, six, eight) in [
            ("pattern", true, true),
            ("sweep", true, true),
            ("sheet_metal", true, true),
            ("hole", true, false),
            ("extrude", false, false),
        ] {
            assert_eq!((keeps(kind, 6), keeps(kind, 8)), (six, eight), "{kind}");
        }
    }

    /// The targets of kind `sketch` are the sketches picked as a whole; a
    /// sketch feature's own operation is no pick.
    #[test]
    fn picked_sketches_are_the_sketch_targets_of_picks() {
        let value = cadmpeg_core::json!({
            "features": [
                {"operation": {"kind": "sketch", "value": "s1"}},
                {"picks": [{"target": {"kind": "sketch", "value": "s2"}},
                           {"target": {"kind": "sketch_entity", "value": "e1"}}]}
            ]
        });
        let mut whole = std::collections::HashSet::new();
        picked_sketches(&value, &mut whole);
        assert_eq!(whole, std::collections::HashSet::from(["s2".to_owned()]));
    }

    /// A derived point on a helper curve that a relation keeps leaves as the
    /// end of that curve, and the curve and its relation stay.
    #[test]
    fn a_derived_point_leaves_as_the_end_of_the_curve_that_stays() {
        let mut design = Design::default();
        let on = |of: &str| EntityRole {
            of: entity_id(of),
            role: DefiningRole::End,
        };
        design.sketch_entities = vec![
            point("helper-curve", Vec::new()),
            point("derived", vec![on("helper-curve")]),
            point("kept", Vec::new()),
        ];
        design.sketch_constraints = vec![bare("curve-and-kept", &["helper-curve", "kept"])];
        let helpers = Helpers {
            records: vec![entity_id("helper-curve")],
            point_types: Vec::new(),
            curves: HashSet::new(),
            selector_zero: HashSet::new(),
            derived: vec![entity_id("derived")],
            relations: vec![relation_id("curve-and-kept")],
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("derived")]);
        assert_eq!(left.folded, [entity_id("derived")]);
        assert!(left.relations.is_empty());
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("helper-curve"), entity_id("kept")]);
    }

    /// A helper curve that a closed profile loop uses or that a relation
    /// with a value names is no helper the design can leave out; a free one
    /// is, and it is a helper curve.
    #[test]
    fn a_helper_curve_leaves_only_where_no_loop_or_valued_relation_names_it() {
        let mut looped = line("looped", [0.0, 0.0], [10.0, 0.0]);
        let mut valued = line("valued", [0.0, 0.0], [0.0, 10.0]);
        let mut free = line("free", [0.0, 0.0], [10.0, 10.0]);
        let other = line("other", [10.0, 0.0], [10.0, 10.0]);
        for entity in [&mut looped, &mut valued, &mut free] {
            entity.helper = Some(Helper::Stated);
        }
        let uses = HashSet::from([looped.id()]);
        let helpers = sketch_helpers(
            &[&looped, &valued, &free, &other],
            std::iter::empty(),
            &uses,
            &[distance("valued", "other")],
        );
        assert_eq!(helpers.records, [entity_id("free")]);
        assert_eq!(helpers.curves, HashSet::from([entity_id("free")]));
    }

    /// A rib that picks `sketch` as a whole as its profile.
    fn whole_sketch_rib(sketch: SketchId) -> Feature {
        let profile = Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![crate::design_v11::sketch::pick(PickTarget::Sketch(
                    sketch,
                ))])
                .unwrap(),
            ),
            native: None,
        };
        Feature {
            unstated: None,
            id: FeatureId::mint("synthetic:test:feature#rib").unwrap(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::Rib(Box::new(Rib {
                    profile,
                    thickness: None,
                    growth: None,
                    flipped: None,
                    extent: None,
                    draft: None,
                    thickness_at: None,
                    root_fillet: None,
                    extend_profile: None,
                    boolean: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                })),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        }
    }

    /// The helper points on which a helper curve ends leave as the ends of
    /// that curve; a rib that picks the sketch as a whole keeps the curve.
    #[test]
    fn helper_ends_leave_with_their_curve_unless_an_open_profile_takes_the_sketch() {
        let end = || EntityRole {
            of: entity_id("helper-line"),
            role: DefiningRole::End,
        };
        let design = || Design {
            sketch_entities: vec![
                point("helper-line", Vec::new()),
                point("end-a", vec![end()]),
                point("end-b", vec![end()]),
            ],
            ..Design::default()
        };
        let helpers = Helpers {
            records: vec![
                entity_id("helper-line"),
                entity_id("end-a"),
                entity_id("end-b"),
            ],
            point_types: Vec::new(),
            curves: HashSet::from([entity_id("helper-line")]),
            selector_zero: HashSet::new(),
            derived: Vec::new(),
            relations: Vec::new(),
        };
        let mut free = design();
        let left = leave_out(&mut free, &helpers);
        assert_eq!(left.records.len(), 3);
        assert!(left.folded.is_empty());
        assert!(free.sketch_entities.is_empty());
        let mut ribbed = design();
        ribbed.features.push(whole_sketch_rib(sketch()));
        let left = leave_out(&mut ribbed, &helpers);
        assert_eq!(left.records.len(), 2);
        assert_eq!(left.folded.len(), 2);
        let kept = ribbed
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("helper-line")]);
    }

    /// A stated text helper is not a curve, so a rib that picks the sketch
    /// as a whole leaves it out.
    #[test]
    fn a_stated_text_helper_on_a_whole_sketch_rib_is_left_out() {
        let mut text = read::SketchEntity::new(
            entity_id("note"),
            sketch(),
            SketchGeometry::native(cadmpeg_core::nonblank_literal!("synthetic:text")),
        );
        text.helper = Some(Helper::Stated);
        let helpers = sketch_helpers(&[&text], std::iter::empty(), &HashSet::new(), &[]);
        assert_eq!(helpers.records, [entity_id("note")]);
        assert!(helpers.curves.is_empty());
        let mut design = Design {
            sketch_entities: vec![SketchEntity {
                definition: EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(SketchText {
                        text: TextContent {
                            content: cadmpeg_core::nonblank_literal!("note"),
                            font: None,
                            height: None,
                            width_factor: None,
                            angle: None,
                            horizontal: None,
                            vertical: None,
                            horizontal_box: None,
                            vertical_box: None,
                            tracking: None,
                            oblique: None,
                            filled: None,
                        },
                        layout: None,
                    }))),
                    solved: None,
                },
                ..point("note", Vec::new())
            }],
            features: vec![whole_sketch_rib(sketch())],
            ..Design::default()
        };
        let left = leave_out(&mut design, &helpers);
        assert_eq!(left.records, [entity_id("note")]);
        assert!(left.relations.is_empty());
        assert!(design.sketch_entities.is_empty());
    }

    /// A rib, a sweep, a sheet metal flange and an operation with a thin
    /// wall or a sheet result take open curves; a solid extrude and a hole
    /// do not.
    #[test]
    fn open_profile_operations_take_the_curves_of_a_whole_sketch() {
        let body = |kind: &str| cadmpeg_core::json!({"kind": "extrude", "value": {"output": {"body": {"kind": kind}}}});
        assert!(takes_open_curves("extrude", &body("thin")));
        assert!(takes_open_curves("extrude", &body("sheet")));
        assert!(!takes_open_curves("extrude", &body("solid")));
        for kind in ["rib", "sweep", "sheet_metal"] {
            assert!(takes_open_curves(kind, &body("solid")), "{kind}");
        }
        assert!(!takes_open_curves("hole", &body("solid")));
    }
}
