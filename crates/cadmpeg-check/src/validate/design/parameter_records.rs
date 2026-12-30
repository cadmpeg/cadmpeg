// SPDX-License-Identifier: Apache-2.0
//! The records of design parameters and spreadsheets (§5.12): names, owners,
//! kinds, units, cached values, and the sheets that own cell parameters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

type NameKey<'a> = (&'a str, Option<(&'static str, &'a str)>, &'a str);

type PositionKey<'a> = (&'a str, Option<(&'static str, &'a str)>, u32);

pub(super) fn check_parameter_records(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let design = &index.ir.design;
    let cells: BTreeSet<&str> = design
        .spreadsheets
        .iter()
        .flat_map(Spreadsheet::cells)
        .map(|cell| cell.parameter.as_str())
        .collect();
    let mut names: BTreeMap<NameKey<'_>, usize> = BTreeMap::new();
    let mut positions: BTreeMap<PositionKey<'_>, usize> = BTreeMap::new();
    let mut unnamed = Vec::new();
    for parameter in &design.parameters {
        let id = parameter.id.as_str();
        if let Some(position) = parameter.position {
            if cells.contains(id) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.parameter-cell-position",
                        "spreadsheet cell parameter states a `position`; its sheet orders it"
                    ),
                );
            }
            let count = positions
                .entry((
                    parameter.scope.as_str(),
                    parameter.owner.as_ref().map(owner_key),
                    position,
                ))
                .or_default();
            if let Some(next) = count.checked_add(1_usize) {
                *count = next;
            }
        }
        match &parameter.name {
            Some(name) => {
                let count = names
                    .entry((
                        parameter.scope.as_str(),
                        parameter.owner.as_ref().map(owner_key),
                        name.as_str(),
                    ))
                    .or_default();
                if let Some(next) = count.checked_add(1_usize) {
                    *count = next;
                }
            }
            None if !cells.contains(id) => unnamed.push(id),
            None => {}
        }
        check_owner(index, parameter, findings);
        check_kind(parameter, findings);
        if matches!(parameter.definition, ParameterDefinition::Unset) && parameter.value.is_some() {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.unset-parameter-states-value-none",
                    "an `Unset` parameter states a `value`; it has none"
                ),
            );
        }
    }
    if !unnamed.is_empty() {
        let sketch_bound = super::dimensions::sketch_constraint_bindings(ctx, index)?;
        for id in unnamed {
            if !sketch_bound.contains(id) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.parameter-states-no-name-no-spreadsheet-cell", 
                        "parameter states no name but is no spreadsheet cell's parameter and no sketch constraint's dimension binds it"
                    ),
                );
            }
        }
    }
    for ((scope, owner, name), count) in names {
        if count > 1 {
            let owner = owner.map_or_else(
                || "no owner".to_owned(),
                |(kind, owner)| format!("owner {kind} {owner}"),
            );
            super::error(
                findings,
                scope,
                cadmpeg_ir::rule!(
                    "design.parameters-scope-named",
                    "{count} parameters of the scope with {owner} are named {name:?}"
                ),
            );
        }
    }
    for ((scope, owner, position), count) in positions {
        if count > 1 {
            let owner = owner.map_or_else(
                || "no owner".to_owned(),
                |(kind, owner)| format!("owner {kind} {owner}"),
            );
            super::error(
                findings,
                scope,
                cadmpeg_ir::rule!(
                    "design.parameters-position-distinct",
                    "{count} parameters of the scope with {owner} state position {position}"
                ),
            );
        }
    }
    check_spreadsheets(index, findings);
    Ok(())
}

fn owner_key(owner: &ParameterOwner) -> (&'static str, &str) {
    match owner {
        ParameterOwner::Feature(feature) => ("feature", feature.as_str()),
        ParameterOwner::Container(container) => ("container", container.as_str()),
        ParameterOwner::Attribute(attribute) => ("attribute", attribute.as_str()),
    }
}

fn may_be_in(index: &DesignRecords<'_>, member: MemberKey<'_>, scope: &str) -> bool {
    index
        .scope_of(member)
        .map_or_else(|| index.members_unstated(), |its_scope| its_scope == scope)
}

fn check_owner(
    index: &DesignRecords<'_>,
    parameter: &DesignParameter,
    findings: &mut Vec<Finding>,
) {
    let id = parameter.id.as_str();
    let scope = parameter.scope.as_str();
    match &parameter.owner {
        None => {}
        Some(ParameterOwner::Feature(feature)) => {
            let feature = feature.as_str();
            if !index.features.contains_key(feature) {
                super::missing_record(
                    findings,
                    id,
                    feature,
                    cadmpeg_ir::rule!(
                        "design.parameter-owner-no-feature-design",
                        "parameter's owner {feature} is no feature of the design"
                    ),
                );
            } else if !may_be_in(index, MemberKey::Feature(feature), scope) {
                super::missing_record(
                    findings,
                    id,
                    feature,
                    cadmpeg_ir::rule!(
                        "design.parameter-owner-no-feature-scope",
                        "parameter's owner {feature} is no feature of its scope {scope}"
                    ),
                );
            }
        }
        Some(ParameterOwner::Container(container)) => {
            let container = container.as_str();
            match index.containers.get(container) {
                None => super::missing_record(
                    findings,
                    id,
                    container,
                    cadmpeg_ir::rule!(
                        "design.parameter-owner-no-container-design",
                        "parameter's owner {container} is no container of the design"
                    ),
                ),
                Some(Container::Unordered { .. }) => super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.parameter-owner-unordered-container",
                        "parameter's owner {container} is an unordered container"
                    ),
                ),
                Some(Container::Ordered { .. } | Container::Unstated { .. })
                    if !may_be_in(index, MemberKey::Container(container), scope) =>
                {
                    super::missing_record(
                        findings,
                        id,
                        container,
                        cadmpeg_ir::rule!(
                            "design.parameter-owner-no-container-scope",
                            "parameter's owner {container} is no container of its scope {scope}"
                        ),
                    );
                }
                Some(Container::Ordered { .. } | Container::Unstated { .. }) => {}
            }
        }
        Some(ParameterOwner::Attribute(attribute)) => {
            let names = index
                .ir
                .model
                .attributes
                .iter()
                .find(|record| record.id == *attribute)
                .is_some_and(|record| {
                    record.values.iter().any(|value| {
                        matches!(value, Some(AttributeValue::Parameter(named)) if *named == parameter.id)
                    })
                });
            if !names {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.parameter-owner-no-model-attribute-value", 
                        "parameter's owner {} is no model attribute with a value naming the parameter",
                        attribute.as_str()
                    ),
                );
            }
        }
    }
}

pub(super) fn follows_kind(kind: Option<&ValueKind>, value: &ParameterValue) -> bool {
    matches!(
        (kind, value),
        (
            None | Some(ValueKind::Quantity(_)),
            ParameterValue::Number(_)
        ) | (Some(ValueKind::Integer), ParameterValue::Integer(_))
            | (Some(ValueKind::Boolean), ParameterValue::Boolean(_))
            | (Some(ValueKind::Text), ParameterValue::Text(_))
            | (Some(ValueKind::Native(_)), _)
    )
}

fn check_kind(parameter: &DesignParameter, findings: &mut Vec<Finding>) {
    let id = parameter.id.as_str();
    if let Some(value) = &parameter.value {
        if !follows_kind(parameter.kind.as_ref(), value) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.parameter-value-does-not-follow-kind",
                    "parameter's value {value:?} does not follow its kind {:?}",
                    parameter.kind
                ),
            );
        }
    }
    let Some(unit) = &parameter.unit else {
        return;
    };
    let Some(ValueKind::Quantity(kind)) = parameter.kind else {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.parameter-states-unit-kind-no-quantity",
                "parameter states a unit but its kind is no quantity"
            ),
        );
        return;
    };
    match unit.canonical() {
        Some((_, quantity)) if quantity == kind => {}
        Some((_, quantity)) => super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.parameter-unit-quantity-not-kind",
                "parameter's unit has the quantity {quantity:?}, not its kind's {kind:?}"
            ),
        ),
        None => super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.parameter-unit-exponents-outside-quantity-range",
                "parameter's unit has exponents outside the quantity range"
            ),
        ),
    }
}

fn check_spreadsheets(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    let mut naming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for feature in &design.features {
        if let FeatureOperation::Spreadsheet(sheet) = &feature.definition.operation {
            naming
                .entry(sheet.as_str())
                .or_default()
                .push(feature.id.as_str());
        }
    }
    let sheets: BTreeSet<&str> = design
        .spreadsheets
        .iter()
        .map(|sheet| sheet.id.as_str())
        .collect();
    for (sheet, features) in &naming {
        if !sheets.contains(sheet) {
            for feature in features {
                super::missing_record(
                    findings,
                    feature,
                    sheet,
                    cadmpeg_ir::rule!(
                        "design.feature-spreadsheet-no-spreadsheet-design",
                        "feature's spreadsheet {sheet} is no spreadsheet of the design"
                    ),
                );
            }
        }
    }
    for sheet in &design.spreadsheets {
        let id = sheet.id.as_str();
        let owner = match naming.get(id).map(Vec::as_slice) {
            Some([feature]) => *feature,
            Some(features) => {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.spreadsheet-named-features-spreadsheet-operations-one",
                        "spreadsheet is named by {} features' spreadsheet operations; one names it",
                        features.len()
                    ),
                );
                continue;
            }
            None => {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.spreadsheet-named-no-feature-spreadsheet-operation",
                        "spreadsheet is named by no feature's spreadsheet operation"
                    ),
                );
                continue;
            }
        };
        for cell in sheet.cells() {
            let parameter = cell.parameter.as_str();
            let owned = index.parameters.get(parameter).is_some_and(|record| {
                matches!(&record.owner, Some(ParameterOwner::Feature(feature)) if feature.as_str() == owner)
            });
            if !owned {
                super::missing_record(
                    findings,
                    id,
                    parameter, cadmpeg_ir::rule!("design.spreadsheet-cell-parameter-no-parameter-owned", 
                        "spreadsheet cell's parameter {parameter} is no parameter owned by the sheet's feature {owner}"
                    ),
                );
            }
        }
    }
}
