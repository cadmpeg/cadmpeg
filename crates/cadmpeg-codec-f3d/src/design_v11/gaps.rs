// SPDX-License-Identifier: Apache-2.0
//! Count design records and values that the Fusion reader does not state.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::dimension::RefTarget;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::Unordered;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;

use super::read::{Read, Together};
use super::records::Records;
use crate::design::features::Feature;
use crate::design::parameters::expression_identifiers;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;

pub(super) fn report(
    records: &Records,
    stored: &[Feature<'_>],
    design: &Design,
    unread: &BTreeSet<FeatureId>,
    losses: &mut Vec<LossNote>,
) {
    losses.extend(definition_incomplete(records, design, unread));
    losses.extend(unheld_sets(records, stored, design));
    let stated_scopes = design
        .features
        .iter()
        .filter_map(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .collect::<HashSet<_>>();
    let missing_scopes = stored
        .iter()
        .filter(|feature| !stated_scopes.contains(feature.scope.id.as_str()))
        .count();
    if missing_scopes != 0 {
        losses.push(F3dLossCode::FeatureScopeUnprojected.note(format!(
            "{missing_scopes} decoded feature scope(s) have no neutral construction-history feature."
        )));
    }
    let stated_parameters = design
        .parameters
        .iter()
        .filter_map(|parameter| {
            parameter
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .collect::<HashSet<_>>();
    let missing_parameters = records
        .design_parameters
        .iter()
        .filter(|parameter| !stated_parameters.contains(parameter.id.as_str()))
        .count();
    if missing_parameters != 0 {
        losses.push(F3dLossCode::ParameterUnprojected.note(format!(
            "{missing_parameters} decoded Design parameter(s) have no neutral parameter."
        )));
    }
    let mut names = HashMap::<&str, HashSet<&str>>::new();
    for parameter in &records.design_parameters {
        if let Some(stream) = native_stream(&parameter.id) {
            names.entry(stream).or_default().insert(parameter.name());
        }
    }
    let parameters = design
        .parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<HashMap<_, _>>();
    let own = design.parameters.iter().filter_map(|parameter| {
        let ParameterDefinition::Expression(expression) = &parameter.definition else {
            return None;
        };
        Some((parameter, expression))
    });
    let cells = design
        .configurations
        .iter()
        .flat_map(|row| &row.overrides.parameters)
        .filter_map(|(id, cell)| Some((*parameters.get(id)?, cell.expression.as_ref()?)));
    let unbound = own
        .chain(cells)
        .filter_map(|(parameter, expression)| {
            let Expression::Source {
                tokens, unplaced, ..
            } = expression
            else {
                return None;
            };
            let stream = native_stream(
                parameter
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)?,
            )?;
            let names = names.get(stream)?;
            let unplaced = unplaced
                .iter()
                .filter_map(|reference| {
                    let RefTarget::Parameter(id) = &reference.target else {
                        return None;
                    };
                    Some(parameters.get(id)?.name.as_ref()?.as_str())
                })
                .collect::<HashSet<_>>();
            Some(
                tokens
                    .iter()
                    .filter_map(|token| match token {
                        ExpressionToken::Text(text) => Some(text.as_str()),
                        ExpressionToken::Reference(_) => None,
                    })
                    .flat_map(expression_identifiers)
                    .filter(|name| names.contains(name) && !unplaced.contains(name))
                    .collect::<HashSet<_>>()
                    .len(),
            )
        })
        .sum::<usize>();
    if unbound != 0 {
        losses.push(F3dLossCode::ParameterExpressionUnbound.note(format!(
            "{unbound} decoded parameter expression symbol(s) name same-stream parameters without a neutral dependency edge."
        )));
    }
}

/// The `feature.definition-incomplete` note of `design`, where a feature is
/// incomplete when it is marked unstated, its operation is native or
/// unresolved, or `unread` holds it.
fn definition_incomplete(
    records: &Records,
    design: &Design,
    unread: &BTreeSet<FeatureId>,
) -> Option<LossNote> {
    let scopes = records
        .design_parameter_scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    let mut families = BTreeMap::<String, usize>::new();
    for feature in &design.features {
        if feature.unstated.is_none()
            && !unread.contains(&feature.id)
            && !matches!(
                feature.definition.operation,
                FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
            )
        {
            continue;
        }
        let family = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|id| scopes.get(id))
            .map_or_else(
                || match &feature.definition.operation {
                    FeatureOperation::Native { kind, .. } => kind.as_str().to_owned(),
                    _ => "unresolved".to_owned(),
                },
                |scope| scope.kind().as_str().to_owned(),
            );
        *families.entry(family).or_default() += 1;
    }
    let incomplete = families.values().sum::<usize>();
    if incomplete != 0 {
        let families = families
            .iter()
            .map(|(family, count)| format!("{family}={count}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Some(F3dLossCode::FeatureDefinitionIncomplete.note(format!(
            "{incomplete} feature scope(s) have no complete neutral feature definition: {families}."
        )));
    }
    None
}

/// Restate the `feature.definition-incomplete` note in `losses` after pick
/// resolution left `unread` as the set of incomplete features.
pub(super) fn restate_definition_incomplete(
    records: &Records,
    design: &Design,
    unread: &BTreeSet<FeatureId>,
    losses: &mut Vec<LossNote>,
) {
    let kind = F3dLossCode::FeatureDefinitionIncomplete.kind();
    let Some(at) = losses.iter().position(|note| note.code == kind) else {
        return;
    };
    match definition_incomplete(records, design, unread) {
        Some(note) => losses[at] = note,
        None => {
            losses.remove(at);
        }
    }
}

/// A note for each feature with an operand group that selects more than its
/// members, where the stored input state does not hold every entity of that set.
fn unheld_sets(records: &Records, stored: &[Feature<'_>], design: &Design) -> Vec<LossNote> {
    let stated = design
        .features
        .iter()
        .filter_map(|feature| Some((feature.native_ref.as_ref()?.as_str(), &feature.id)))
        .collect::<HashMap<_, _>>();
    let scopes = stored
        .iter()
        .filter_map(|feature| {
            let id = *stated.get(feature.scope.id.as_str())?;
            let stream = native_stream(&feature.scope.id)?;
            Some(((stream, feature.scope.record_index), (feature.scope, id)))
        })
        .collect::<HashMap<_, _>>();
    records
        .design_construction_operand_groups
        .iter()
        .filter_map(|group| {
            let key = (native_stream(&group.id)?, group.scope_record_index);
            let &(scope, id) = scopes.get(&key)?;
            matches!(Read::together::<Unordered>(scope, group), Together::Unheld).then_some(id)
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| {
            F3dLossCode::FeatureOperandSetIncomplete.note(format!(
                "feature {id}: an operand group selects a set that differs from what its members state each, and the stored input state does not hold every entity of that set; no resolved set is stated."
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
    use cadmpeg_ir::ids::ProductDefinitionId;

    #[test]
    fn feature_counts_follow_design_and_positioned_scope_records() {
        use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
        let scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#1",
            DesignFeatureKind::Extrude,
            1,
        );
        let missing = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#2",
            DesignFeatureKind::Extrude,
            2,
        );
        let stored = [&scope, &missing].map(|scope| Feature {
            scope,
            id: crate::record_ids::neutral_feature_id(scope),
            ordinal: u64::from(scope.record_index),
            name: "Extrude".into(),
            suppressed: false,
            sketch: None,
        });
        let feature = cadmpeg_ir::design::feature::Feature {
            id: stored[0].id.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
        };
        let records = Records {
            design_parameter_scopes: vec![scope.clone(), missing.clone()],
            ..Default::default()
        };
        let mut design = Design::default();
        design.features.push(feature);
        let mut losses = Vec::new();
        report(&records, &stored, &design, &BTreeSet::new(), &mut losses);
        for code in [
            F3dLossCode::FeatureDefinitionIncomplete,
            F3dLossCode::FeatureScopeUnprojected,
        ] {
            let note = losses.iter().find(|note| note.code == code.kind()).unwrap();
            assert!(note.message.starts_with("1 "), "{}", note.message);
        }
        design.features[0].definition.operation = FeatureOperation::MaterialRemoval;
        losses.clear();
        report(
            &records,
            &stored[..1],
            &design,
            &BTreeSet::from([stored[0].id.clone()]),
            &mut losses,
        );
        assert!(losses
            .iter()
            .any(|note| note.code == F3dLossCode::FeatureDefinitionIncomplete.kind()));
        losses.clear();
        report(
            &records,
            &stored[..1],
            &design,
            &BTreeSet::new(),
            &mut losses,
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn a_set_that_the_input_state_does_not_hold_completely_is_reported() {
        use crate::design_v11::body::tests::{edge_at, group, scope, state};
        use crate::records::feature::scope::DesignFeatureKind;
        use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
        use crate::records::topology::extrude_selection::DesignOperandRole;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::units::FinitePoint3;

        let edge = |slot: i32| {
            let middle = FinitePoint3::new(Point3::new(f64::from(slot), 0.0, 0.0)).unwrap();
            edge_at(i64::from(slot), middle)
        };
        let mut edges = group(0, 100, &[101], DesignOperandRole::BODIES_B);
        edges.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 4,
            member_slots: vec![Some(7)],
            slots: vec![7, 8],
            inferred: false,
            member_evidence: Vec::new(),
        });
        for (held, notes) in [(vec![edge(7)], 1), (vec![edge(7), edge(8)], 0)] {
            let mut scope = scope(DesignFeatureKind::Fillet);
            scope.input_states = vec![state(4, held)];
            let stored = [Feature {
                scope: &scope,
                id: crate::record_ids::neutral_feature_id(&scope),
                ordinal: 0,
                name: "Fillet".into(),
                suppressed: false,
                sketch: None,
            }];
            let records = Records {
                design_construction_operand_groups: vec![edges.clone()],
                ..Default::default()
            };
            let mut design = Design::default();
            design.features.push(cadmpeg_ir::design::feature::Feature {
                id: stored[0].id.clone(),
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::MaterialRemoval,
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
            });
            let found = unheld_sets(&records, &stored, &design);
            assert_eq!(found.len(), notes);
            assert!(found
                .iter()
                .all(|note| note.code == F3dLossCode::FeatureOperandSetIncomplete.kind()));
        }
    }

    #[test]
    fn parameter_counts_follow_design_expressions_and_streams() {
        let width = super::super::tests::parameter("Width", None, "1 mm", "mm", 0.1);
        let mut half =
            super::super::tests::parameter("Half", None, "Width + Width + External", "mm", 0.1);
        let make = |parameter: &crate::design::parameters::Parameter| {
            let mut native = crate::design::decode::parameters::parse_design_parameter_record(
                &crate::design::test_support::parameter_record(
                    None,
                    &parameter.expression,
                    "User Parameter",
                    Some("mm"),
                    &parameter.name,
                    1.0,
                ),
            )
            .unwrap();
            native.id = parameter.record.clone();
            native
        };
        let external = super::super::tests::parameter("External", None, "1 mm", "mm", 0.1);
        let mut other = make(&external);
        other.id = "f3d:Other/BulkStream.dat:design-parameter#External".into();
        let records = Records {
            design_parameters: vec![make(&width), make(&half), other],
            ..Default::default()
        };
        let scopes = BTreeMap::from([(
            String::new(),
            ProductDefinitionId::mint("f3d:test:definition#1").unwrap(),
        )]);
        let project = |width: crate::design::parameters::Parameter,
                       half: crate::design::parameters::Parameter| {
            super::super::parameters::project(
                &[width, half],
                &HashMap::new(),
                &scopes,
                &BTreeSet::new(),
                &BTreeSet::new(),
                &mut Vec::new(),
            )
        };
        let mut design = Design {
            parameters: project(width.clone(), half.clone()),
            ..Default::default()
        };
        let mut losses = Vec::new();
        report(&records, &[], &design, &BTreeSet::new(), &mut losses);
        for code in [
            F3dLossCode::ParameterUnprojected,
            F3dLossCode::ParameterExpressionUnbound,
        ] {
            let note = losses.iter().find(|note| note.code == code.kind()).unwrap();
            assert!(note.message.starts_with("1 "), "{}", note.message);
        }
        half.dependencies.push(width.id.clone());
        design.parameters = project(width, half);
        losses.clear();
        report(&records, &[], &design, &BTreeSet::new(), &mut losses);
        assert!(!losses
            .iter()
            .any(|note| note.code == F3dLossCode::ParameterExpressionUnbound.kind()));
    }
}
