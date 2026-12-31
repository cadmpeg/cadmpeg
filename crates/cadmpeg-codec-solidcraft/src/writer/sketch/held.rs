// SPDX-License-Identifier: Apache-2.0
//! Hold the curves that a sketch derives from geometry outside it, and leave
//! out the relations that such curves already satisfy.

use super::{indexed_point, push_named, EntityIndices, SketchEntityMap};
use crate::loss::SolidcraftLossCode;
use cadmpeg_core::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
    SketchRelation,
};
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::string_values::strings_in;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The derivation of `entity` and its solved curve.
pub(super) fn derivation(entity: &SketchEntity<Planar>) -> Option<(&Derivation, &PlanarCurve)> {
    let EntityDefinition::Defined {
        form,
        solved: Some(solved),
    } = &entity.definition
    else {
        return None;
    };
    match form.as_ref() {
        EntityForm::Derived(derivation) => Some((derivation, solved)),
        _ => None,
    }
}

/// The curve that the sketch record holds for `entity`.
pub(super) fn written_curve(entity: &SketchEntity<Planar>) -> Option<&PlanarCurve> {
    match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { .. } => derivation(entity).map(|(_, solved)| solved),
    }
}

/// The points that the record `curve` names.
pub(super) fn curve_points(curve: &Value) -> impl Iterator<Item = usize> + '_ {
    let named = ["a", "b", "c", "m"].into_iter().map(|key| &curve[key]);
    let listed = curve["pts"].as_array().into_iter().flatten();
    named.chain(listed).filter_map(indexed_point)
}

fn pick_text(pick: &Picked) -> String {
    let target = match &pick.target {
        PickTarget::Sketch(id) => id.to_string(),
        PickTarget::SketchEntity(id) => id.to_string(),
        PickTarget::SpatialSketchEntity(id) => id.to_string(),
        PickTarget::Feature(id) | PickTarget::FeatureResult(id) => id.to_string(),
        PickTarget::Native { .. } => {
            return pick.native.as_ref().map_or_else(
                || "an unnamed source".to_owned(),
                |name| json!(name.value).to_string(),
            );
        }
        target => json!(target).to_string(),
    };
    match &pick.native {
        Some(name) => format!("{target} {}", json!(name.value)),
        None => target,
    }
}

fn source_text<O>(selection: &Selection<O>) -> String
where
    O: cadmpeg_ir::design::selection::MemberOrder,
{
    match &selection.picks {
        Picks::Unread => "an unread source".to_owned(),
        Picks::Named(picks) => {
            let picks: Vec<_> = picks.as_slice().iter().map(pick_text).collect();
            picks.join(" and ")
        }
        Picks::Rule { .. } => "the result of a selection rule".to_owned(),
    }
}

fn link_text(derivation: &Derivation) -> String {
    let source = source_text(&derivation.source);
    match &derivation.mode {
        DerivationMode::Project => format!("projection of {source}"),
        DerivationMode::Include => format!("copy of {source}"),
        DerivationMode::Intersect => format!("intersection with {source}"),
        DerivationMode::Silhouette => format!("silhouette of {source}"),
        DerivationMode::Offset { distance } => match distance {
            Dimension::Literal(distance) => {
                format!("offset of {source} by {} mm", distance.get())
            }
            Dimension::Parameter(id) => format!("offset of {source} by parameter {id}"),
            Dimension::Negated(id) => format!("offset of {source} by negated parameter {id}"),
        },
        DerivationMode::OntoFaces { faces, direction } => {
            let faces = source_text(faces);
            match direction {
                Some(direction) => format!(
                    "projection of {source} onto {faces} along {}",
                    json!(direction)
                ),
                None => format!("projection of {source} onto {faces}"),
            }
        }
        DerivationMode::Native(name) => format!("{} of {source}", name.as_str()),
    }
}

/// The written derived entities of a sketch, each with its link.
#[derive(Default)]
pub(super) struct Derived<'a>(BTreeMap<&'a SketchEntityId, String>);

impl<'a> Derived<'a> {
    pub(super) fn add(&mut self, id: &'a SketchEntityId, derivation: &Derivation) {
        self.0.insert(id, link_text(derivation));
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn holds(&self, id: &SketchEntityId) -> bool {
        self.0.contains_key(id)
    }

    /// Whether `ids` names an entity and each one is derived.
    pub(super) fn holds_all<'b>(&self, ids: impl IntoIterator<Item = &'b SketchEntityId>) -> bool {
        let mut ids = ids.into_iter().peekable();
        ids.peek().is_some() && ids.all(|id| self.holds(id))
    }

    pub(super) fn points(&self, map: &SketchEntityMap, curves: &[Value]) -> BTreeSet<usize> {
        let mut points = BTreeSet::new();
        for indices in self.0.keys().filter_map(|id| map.0.get(*id)) {
            points.extend(indices.point);
            if let Some(curve) = indices.curve {
                points.extend(curve_points(&curves[curve]));
            }
        }
        points
    }

    pub(super) fn note(&self, sketch: &SketchId) -> Option<LossNote> {
        let links: Vec<_> = self
            .0
            .iter()
            .map(|(id, link)| format!("{id}: {link}"))
            .collect();
        (!links.is_empty()).then(|| {
            SolidcraftLossCode::WriterSketchCurveBaked.note(format!(
                "sketch {sketch} keeps {} derived curves or points at their solved places, with \
                 fixed points and radii; these links are not written: {}",
                links.len(),
                links.join("; ")
            ))
        })
    }
}

/// What no dimension of the sketch can move.
#[derive(Default)]
pub(super) struct Fixed {
    pub(super) points: BTreeSet<usize>,
    curves: BTreeSet<usize>,
}

impl Fixed {
    /// Everything that the fixed `points`, the origin, and the curves marked
    /// as fixed hold. A curve with its own radius is fixed only by its mark.
    pub(super) fn of(mut points: BTreeSet<usize>, curves: &[Value]) -> Self {
        points.insert(0);
        let marked = |curve: &&Value| curve["fixed"] == true;
        points.extend(curves.iter().filter(marked).flat_map(curve_points));
        let held = |curve: &Value| {
            marked(&curve)
                || (curve["r"].is_null()
                    && curve_points(curve).all(|point| points.contains(&point)))
        };
        let curves = curves
            .iter()
            .enumerate()
            .filter(|(_, curve)| held(curve))
            .map(|(index, _)| index)
            .collect();
        Self { points, curves }
    }

    pub(super) fn holds(&self, indices: &EntityIndices) -> bool {
        indices
            .point
            .is_some_and(|point| self.points.contains(&point))
            || indices
                .curve
                .is_some_and(|curve| self.curves.contains(&curve))
    }

    /// Whether each operand of the constraint `record` is fixed.
    fn holds_operands(&self, record: &Value) -> bool {
        let points = ["p", "q", "center"].map(|key| (key, &self.points));
        let curves = ["l", "c", "a", "b"].map(|key| (key, &self.curves));
        let mut operands = points
            .into_iter()
            .chain(curves)
            .filter_map(|(key, fixed)| Some((indexed_point(&record[key])?, fixed)))
            .peekable();
        operands.peek().is_some() && operands.all(|(index, fixed)| fixed.contains(&index))
    }
}

/// Whether `relation` names an entity of `map` and each one is fixed.
pub(super) fn names_only_fixed(relation: &SketchRelation<Planar>, map: &SketchEntityMap) -> bool {
    let named = strings_in(relation);
    let mut entities = map
        .0
        .iter()
        .filter(|(id, _)| named.contains(id.as_str()))
        .peekable();
    entities.peek().is_some() && entities.all(|(_, indices)| indices.fixed)
}

/// The relations between fixed operands, which constrain nothing.
#[derive(Default)]
pub(super) struct Redundant {
    pub(super) omitted: Vec<String>,
    measured: Vec<String>,
}

impl Redundant {
    /// Leaves out the constraints from `written` on, the records of the
    /// relation `id`, whose operands are all fixed. A dimension stays as a
    /// driven one.
    pub(super) fn settle(
        &mut self,
        fixed: &Fixed,
        id: &str,
        written: usize,
        constraints: &mut Vec<Value>,
    ) {
        let (mut omits, mut measures) = (false, false);
        for mut record in constraints.split_off(written) {
            if fixed.holds_operands(&record) {
                if record["value"].is_null() {
                    omits = true;
                    continue;
                }
                if record["driven"] != true {
                    measures = true;
                    record["driven"] = json!(true);
                    if let Some(fields) = record.as_object_mut() {
                        fields.remove("param");
                    }
                }
            }
            push_named(constraints, record);
        }
        if measures {
            self.measured.push(id.to_owned());
        } else if omits {
            self.omitted.push(id.to_owned());
        }
    }

    pub(super) fn notes(&self, sketch: &SketchId) -> impl Iterator<Item = LossNote> {
        let note = |ids: &[String], what: &str| {
            (!ids.is_empty()).then(|| {
                SolidcraftLossCode::WriterSketchRelationOmitted.note(format!(
                    "The writer {what} in sketch {sketch}, because each operand is fixed ({}): {}.",
                    ids.len(),
                    ids.join(", ")
                ))
            })
        };
        let omitted = note(&self.omitted, "omits constraints");
        let measured = note(
            &self.measured,
            "writes driving dimensions as driven ones without their parameters",
        );
        omitted.into_iter().chain(measured)
    }
}

#[cfg(test)]
mod tests;
