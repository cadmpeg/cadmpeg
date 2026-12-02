// SPDX-License-Identifier: Apache-2.0
//! Facts read from a document that its design state does not state.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::sketches::StoredSketches;
use crate::design::feature::ReadFeature;
use crate::loss::FreecadLossCode;

/// Charge the read output bodies and derived profile chains that the design
/// does not state. This uses the records read from the document, rather than
/// creating the omitted model arenas to discover the losses at write time.
pub(crate) fn charge(
    ir: &CadIr,
    features: &[ReadFeature],
    sketches: &StoredSketches,
    parameters: &[crate::design::stored::StoredParameter],
    losses: &mut Vec<LossNote>,
) {
    let mut produced = HashSet::new();
    for (entity, entry) in ir.design.names.entries() {
        if let (EntityRef::Body(body), Some(TopoName::Generated { feature, .. })) =
            (entity, &entry.name)
        {
            produced.insert((body.as_str(), feature.as_str()));
        }
    }
    for evaluation in &ir.design.evaluations {
        if let (Evaluated::State(Position::After(Member::Feature(feature))), Some(content)) =
            (&evaluation.of, &evaluation.content)
        {
            for body in &content.delta.records.bodies {
                produced.insert((body.id.as_str(), feature.as_str()));
            }
        }
    }
    for scope in &ir.design.scopes {
        for state in &scope.current {
            if let Position::After(Member::Feature(feature)) = &state.at {
                for body in &state.bodies {
                    produced.insert((body.as_str(), feature.as_str()));
                }
            }
        }
    }
    let stated = ir
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let available = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    for read in features {
        let Some(feature) = stated.get(&read.id) else {
            continue;
        };
        let stored = match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => bodies.as_deref().unwrap_or_default(),
            _ => &[],
        };
        let missing = read
            .outputs
            .iter()
            .filter(|body| {
                available.contains(body)
                    && !stored.contains(body)
                    && !produced.contains(&(body.as_str(), read.id.as_str()))
            })
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            losses.push(FreecadLossCode::FeatureOutputNotStated.note(format!(
                "Feature {} names output bodies {} that no design state identifies as its results.",
                read.id,
                missing.join(", ")
            )));
        }
    }
    parameter_order(ir, parameters, losses);
    for sketch in &sketches.sketches {
        if sketch.entities.iter().any(|entity| !entity.construction) {
            losses.push(FreecadLossCode::SketchProfileChainsNotStated.note(format!(
                "Sketch {} has profile chains derived from its curves that the design does not state; the source curves and constraints remain.",
                sketch.id
            )));
        }
    }
}

/// Groups with missing or incomparable positions cannot state the former
/// evaluation order. Spreadsheet cell positions count as positions too.
fn parameter_order(
    ir: &CadIr,
    parameters: &[crate::design::stored::StoredParameter],
    losses: &mut Vec<LossNote>,
) {
    use cadmpeg_ir::design::parameter::ParameterOwner;
    #[derive(PartialEq, Eq)]
    enum List<'a> {
        Owner(&'a str, Option<&'a ParameterOwner>),
        Sheet(&'a str),
    }
    let sheets = ir
        .design
        .spreadsheets
        .iter()
        .flat_map(|sheet| {
            sheet
                .cells()
                .iter()
                .enumerate()
                .map(move |(index, cell)| (&cell.parameter, (index, sheet.id.as_str())))
        })
        .collect::<HashMap<_, _>>();
    let design = ir
        .design
        .parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<HashMap<_, _>>();
    let all_names = parameters
        .iter()
        .flat_map(|parameter| {
            std::iter::once(parameter.name.as_str())
                .chain(parameter.properties.get("address").map(String::as_str))
                .chain(parameter.properties.get("source_name").map(String::as_str))
        })
        .collect::<HashSet<_>>();
    let mut groups = BTreeMap::new();
    for parameter in parameters {
        groups
            .entry(parameter.owner.as_ref())
            .or_insert_with(Vec::new)
            .push(parameter);
    }
    for group in groups.into_values().filter(|group| group.len() > 1) {
        let places = group
            .iter()
            .map(|parameter| {
                if let Some((index, sheet)) = sheets.get(&parameter.id) {
                    return Some((*index, List::Sheet(sheet)));
                }
                let parameter = design.get(&parameter.id)?;
                Some((
                    usize::try_from(parameter.position?).ok()?,
                    List::Owner(parameter.scope.as_str(), parameter.owner.as_ref()),
                ))
            })
            .collect::<Option<Vec<_>>>();
        let complete = places.as_ref().is_some_and(|places| {
            places.iter().all(|(_, list)| *list == places[0].1)
                && places
                    .iter()
                    .map(|(index, _)| index)
                    .collect::<HashSet<_>>()
                    .len()
                    == places.len()
        });
        // A sheet's cell order is the persisted list order, not the
        // dependency-ordered evaluation sequence of its formulas.
        let sheet = places
            .as_ref()
            .is_some_and(|places| matches!(places[0].1, List::Sheet(_)));
        let local_names = group
            .iter()
            .flat_map(|parameter| {
                std::iter::once(parameter.name.as_str())
                    .chain(parameter.properties.get("address").map(String::as_str))
                    .chain(parameter.properties.get("source_name").map(String::as_str))
            })
            .collect::<HashSet<_>>();
        let formula_references_parameter = sheet
            && group.iter().any(|parameter| {
                parameter.properties.contains_key("address")
                    && parameter.expression.starts_with('=')
                    && crate::design::expression_identifiers(&parameter.expression)
                        .into_iter()
                        .any(|name| {
                            name.rsplit_once('.').map_or_else(
                                || local_names.contains(name),
                                |(_, suffix)| all_names.contains(suffix),
                            )
                        })
            });
        if !complete || formula_references_parameter {
            for parameter in group {
                if design.contains_key(&parameter.id) {
                    let message = if complete {
                        format!("Parameter {} belongs to a spreadsheet whose dependency-ordered evaluation sequence is not explicitly stated by its design cell order.", parameter.id)
                    } else {
                        format!("Parameter {} belongs to a group whose evaluation order is not stated by the design positions.", parameter.id)
                    };
                    losses.push(FreecadLossCode::ParameterOrderNotStated.note(message));
                }
            }
        }
    }
}
