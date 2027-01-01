// SPDX-License-Identifier: Apache-2.0
//! Count design records and values that the Fusion reader does not state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::derived_base::{
    derived_base_groups, derived_base_results, named_owner,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(super) fn report(
    records: &Records,
    stored: &[Feature<'_>],
    design: &Design,
    unread: &BTreeSet<FeatureId>,
    histories: super::thread::HistoriesOfScopes<'_>,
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
    let hole_threads = super::thread::stated_by_hole(
        &design.features,
        stored,
        &records.design_parameter_scopes,
        histories,
    );
    let mut missing = stored
        .iter()
        .map(|feature| feature.scope.id.as_str())
        .filter(|scope| !stated_scopes.contains(scope) && hole_threads.get(scope) != Some(&true))
        .collect::<Vec<_>>();
    let beside = beside_derived_bases(records, &stated_scopes);
    for scope in &beside {
        if !missing.contains(&scope.id.as_str()) {
            missing.push(&scope.id);
        }
    }
    if !missing.is_empty() {
        let unstated_threads = missing
            .iter()
            .filter(|scope| hole_threads.contains_key(*scope))
            .count();
        let threads = if unstated_threads == 0 {
            String::new()
        } else {
            format!(" For {unstated_threads} Thread scope(s) of them the feature of the Hole states the thread, but it does not state their suppression state or result, or their stream has a Thread scope that is not read.")
        };
        let derived = if beside.is_empty() {
            String::new()
        } else {
            let results = beside
                .iter()
                .map(|scope| {
                    let bodies = derived_base_results(scope);
                    format!("record {} (result bodies {bodies:?})", scope.record_index)
                })
                .collect::<NamedRecords>();
            format!(
                " {} of them are derived base scope(s) that name the owner of a derived base feature and are outside the group of that feature: {results}.",
                beside.len()
            )
        };
        losses.push(F3dLossCode::FeatureScopeUnprojected.note_records(
            &missing.into_iter().collect::<NamedRecords>(),
            &format!(
                "decoded feature scope(s) have no neutral construction-history feature.{threads}{derived}"
            ),
        ));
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
        .map(|parameter| parameter.id.as_str())
        .filter(|parameter| !stated_parameters.contains(parameter))
        .collect::<NamedRecords>();
    losses.extend(F3dLossCode::ParameterUnprojected.note_records_if_any(
        &missing_parameters,
        "decoded Design parameter(s) have no neutral parameter.",
    ));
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
    let mut unbound_parameters = BTreeSet::new();
    let unbound = own
        .chain(cells)
        .filter_map(|(parameter, expression)| {
            let Expression::Source {
                tokens, unplaced, ..
            } = expression
            else {
                return None;
            };
            let record = parameter.native_ref.as_ref()?.as_str();
            let names = names.get(native_stream(record)?)?;
            let unplaced = unplaced
                .iter()
                .filter_map(|reference| {
                    let RefTarget::Parameter(id) = &reference.target else {
                        return None;
                    };
                    Some(parameters.get(id)?.name.as_ref()?.as_str())
                })
                .collect::<HashSet<_>>();
            let symbols = tokens
                .iter()
                .filter_map(|token| match token {
                    ExpressionToken::Text(text) => Some(text.as_str()),
                    ExpressionToken::Reference(_) => None,
                })
                .flat_map(expression_identifiers)
                .filter(|name| names.contains(name) && !unplaced.contains(name))
                .collect::<HashSet<_>>()
                .len();
            if symbols != 0 {
                unbound_parameters.insert(record);
            }
            Some(symbols)
        })
        .sum::<usize>();
    if unbound != 0 {
        let parameters = unbound_parameters.into_iter().collect::<NamedRecords>();
        losses.push(F3dLossCode::ParameterExpressionUnbound.note(format!(
            "{unbound} decoded parameter expression symbol(s) name same-stream parameters without a neutral dependency edge. Records: {parameters}."
        )));
    }
}

/// The derived base scopes without a feature that name the owner of a derived
/// base feature and are outside its group.
fn beside_derived_bases<'a>(
    records: &'a Records,
    stated_scopes: &HashSet<&str>,
) -> Vec<&'a DesignParameterScope> {
    let scopes = &records.design_parameter_scopes;
    let groups = derived_base_groups(scopes.iter(), &records.design_body_bindings);
    let is_beside = |scope: &DesignParameterScope| {
        let stream = native_stream(&scope.id)?;
        let group = groups.get(&(stream, named_owner(scope)?.record_index()))?;
        let members = group.scopes.iter().map(|member| member.id.as_str());
        Some(
            members.clone().all(|member| member != scope.id)
                && members.clone().any(|member| stated_scopes.contains(member)),
        )
    };
    scopes
        .iter()
        .filter(|scope| !stated_scopes.contains(scope.id.as_str()))
        .filter(|scope| is_beside(scope) == Some(true))
        .collect()
}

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
    let mut incomplete = NamedRecords::default();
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
        let record = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str);
        incomplete.push(record.unwrap_or(feature.id.as_str()));
        let family = record.and_then(|id| scopes.get(id)).map_or_else(
            || match &feature.definition.operation {
                FeatureOperation::Native { kind, .. } => kind.as_str().to_owned(),
                FeatureOperation::Stored { .. } => "stored".to_owned(),
                _ => "unresolved".to_owned(),
            },
            |scope| scope.kind().as_str().to_owned(),
        );
        let count: &mut usize = families.entry(family).or_default();
        debug_assert!(*count < usize::MAX);
        if let Some(next) = count.checked_add(1_usize) {
            *count = next;
        }
    }
    if !incomplete.is_empty() {
        let families = families
            .iter()
            .map(|(family, count)| format!("{family}={count}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Some(F3dLossCode::FeatureDefinitionIncomplete.note_records(
            &incomplete,
            &format!("feature scope(s) have no complete neutral feature definition: {families}."),
        ));
    }
    None
}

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
        use cadmpeg_f3d_native::records::feature::scope::{
            DesignFeatureKind, DesignParameterScope,
        };
        let scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#1",
            DesignFeatureKind::Extrude,
            1,
        )
        .unwrap();
        let missing = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#2",
            DesignFeatureKind::Extrude,
            2,
        )
        .unwrap();
        let stored = [&scope, &missing].map(|scope| Feature {
            scope,
            id: crate::record_ids::neutral_feature_id(scope),
            ordinal: u64::from(scope.record_index),
            name: "Extrude".into(),
            suppressed: false,
            sketch: None,
        });
        let feature = cadmpeg_ir::design::feature::Feature {
            native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
            ..cadmpeg_ir::design::feature::Feature::new(
                stored[0].id.clone(),
                FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Extrude)),
            )
        };
        let records = Records {
            design_parameter_scopes: vec![scope.clone(), missing.clone()],
            ..Default::default()
        };
        let mut design = Design::default();
        design.features.push(feature);
        let mut losses = Vec::new();
        report(
            &records,
            &stored,
            &design,
            &BTreeSet::new(),
            [None; 2],
            &mut losses,
        );
        for (code, record) in [
            (F3dLossCode::FeatureDefinitionIncomplete, &scope.id),
            (F3dLossCode::FeatureScopeUnprojected, &missing.id),
        ] {
            let note = losses.iter().find(|note| note.code == code.kind()).unwrap();
            assert!(note.message.starts_with("1 "), "{}", note.message);
            assert!(note.message.contains(record), "{}", note.message);
        }
        design.features[0].definition.operation = FeatureOperation::MaterialRemoval;
        losses.clear();
        report(
            &records,
            &stored[..1],
            &design,
            &BTreeSet::from([stored[0].id.clone()]),
            [None; 2],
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
            [None; 2],
            &mut losses,
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn a_derived_base_scope_beside_the_feature_of_its_owner_is_reported_once() {
        use crate::design_v11::body::tests::{scope_at, STREAM};
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

        const OWNER: u32 = 40;
        let located = |value: u32| cadmpeg_core::json!({ "value": value, "offset": 0 });
        let scope = |record: u32, states: (i64, i64)| {
            let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
            scope
                .try_edit(|draft| {
                    draft.previous_history_state_id = Some(states.0);
                    draft.history_state_id = Some(states.1);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            scope
        };
        let pair = |record: u32, owner: u32| {
            let mut scope = scope(record, (1, 2));
            scope.derived_base_source = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "parameter_body": located(1), "result_body": located(record + 100),
                "owner_record": located(owner), "source_body": located(2), "result_repeat_offset": 0
            }))
            .unwrap();
            scope
        };
        let run = |record: u32, owner: u32| {
            let mut scope = scope(record, (5, 6));
            scope.derived_base_run = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "owner": located(owner), "results": [located(record + 100), located(record + 101)]
            }))
            .unwrap();
            scope
        };
        let member = |record: u32, states: (i64, i64)| {
            let mut scope = scope(record, states);
            scope.derived_base_owner =
                cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                    "record_index": located(OWNER), "repeat_offset": 0
                }))
                .unwrap();
            scope
        };
        let mut other_stream = run(16, OWNER);
        other_stream.id = other_stream.id.replace(STREAM, "f3d:Other/BulkStream.dat");
        let scopes = vec![
            member(10, (1, 2)),
            pair(11, OWNER),
            run(12, OWNER),
            pair(13, OWNER + 1),
            run(14, OWNER + 2),
            member(15, (2, 3)),
            other_stream,
        ];
        let records = Records {
            design_parameter_scopes: scopes.clone(),
            ..Default::default()
        };
        // The scopes with a feature, the ones that the decode lists as features,
        // and the ones that it reports.
        for (stated, listed, reported) in [
            (&[10][..], &[][..], &[(11, "[111]"), (12, "[112, 113]")][..]),
            (&[10], &[11], &[(11, "[111]"), (12, "[112, 113]")]),
            (&[10, 11], &[], &[(12, "[112, 113]")]),
            (&[10, 11, 12], &[], &[]),
            (&[11, 13], &[], &[]),
            (&[], &[], &[]),
        ] {
            let stored = scopes
                .iter()
                .filter(|scope| listed.contains(&scope.record_index))
                .map(|scope| Feature {
                    scope,
                    id: crate::record_ids::neutral_feature_id(scope),
                    ordinal: 0,
                    name: "Derived Base Feature".into(),
                    suppressed: false,
                    sketch: None,
                })
                .collect::<Vec<_>>();
            let mut design = Design::default();
            for scope in scopes
                .iter()
                .filter(|scope| stated.contains(&scope.record_index))
            {
                design.features.push(cadmpeg_ir::design::feature::Feature {
                    native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
                    ..cadmpeg_ir::design::feature::Feature::new(
                        crate::record_ids::neutral_feature_id(scope),
                        FeatureDefinition::new(FeatureOperation::MaterialRemoval),
                    )
                });
            }
            let mut losses = Vec::new();
            let none = BTreeSet::new();
            report(&records, &stored, &design, &none, [None; 2], &mut losses);
            if reported.is_empty() {
                assert!(losses.is_empty(), "{stated:?}: {losses:#?}");
                continue;
            }
            let [loss] = &losses[..] else {
                panic!("{stated:?}: one loss: {losses:#?}");
            };
            assert_eq!(loss.code, F3dLossCode::FeatureScopeUnprojected.kind());
            let ids = reported
                .iter()
                .map(|(record, _)| format!("{STREAM}:design-parameter-scope#{record}"))
                .collect::<Vec<_>>();
            assert!(loss.message.starts_with(&format!("{} ", reported.len())));
            assert!(loss
                .message
                .ends_with(&format!("Records: {}.", ids.join(", "))));
            for (_, bodies) in reported {
                assert!(loss.message.contains(bodies), "{}", loss.message);
            }
        }
    }

    #[test]
    fn a_set_that_the_input_state_does_not_hold_completely_is_reported() {
        use crate::design_v11::body::tests::{edge_at, group, scope, state};
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
        use cadmpeg_f3d_native::records::topology::construction::{
            DesignGroupEntity, DesignGroupSelection,
        };
        use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FinitePoint3;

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
                native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
                ..cadmpeg_ir::design::feature::Feature::new(
                    stored[0].id.clone(),
                    FeatureDefinition::new(FeatureOperation::MaterialRemoval),
                )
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
        report(
            &records,
            &[],
            &design,
            &BTreeSet::new(),
            [None; 2],
            &mut losses,
        );
        for (code, record) in [
            (
                F3dLossCode::ParameterUnprojected,
                "f3d:Other/BulkStream.dat:design-parameter#External",
            ),
            (
                F3dLossCode::ParameterExpressionUnbound,
                half.record.as_str(),
            ),
        ] {
            let note = losses.iter().find(|note| note.code == code.kind()).unwrap();
            assert!(note.message.starts_with("1 "), "{}", note.message);
            assert!(note.message.contains(record), "{}", note.message);
        }
        half.dependencies.push(width.id.clone());
        design.parameters = project(width, half);
        losses.clear();
        report(
            &records,
            &[],
            &design,
            &BTreeSet::new(),
            [None; 2],
            &mut losses,
        );
        assert!(!losses
            .iter()
            .any(|note| note.code == F3dLossCode::ParameterExpressionUnbound.kind()));
    }
}
