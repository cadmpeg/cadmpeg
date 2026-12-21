// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a CATIA part, projected from the decoded records:
//! its feature tree (§5.2), its features and sketches (§6.1, §6.2), and its
//! parameters. No source byte is read here.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::decode::ModelingGraphScope;
use crate::formula::record::Parameter;
use crate::loss::CatiaLossCode;
use crate::native::CatiaNative;
use crate::operation::Record as OperationRecord;
use crate::sketch::record::ConstraintRecord;

pub(crate) mod classes;
mod current;
mod datums;
mod dimensions;
mod history;
mod operations;
mod parameters;
mod selections;
mod sketches;
mod tree;

/// The codec records a part's design layer is built from.
pub(crate) struct Records<'a> {
    pub(crate) parameters: &'a [Parameter],
    pub(crate) constraints: &'a [ConstraintRecord],
    pub(crate) operations: &'a [OperationRecord],
}

/// Project the decoded design records of `ir` into its v11 design layer, and
/// add to `losses` what the projection drops.
///
/// A part whose decode reads no feature tree and transfers no feature or
/// parameter states no design record. The scope's bodies are stated
/// unproduced once the root lists them ([`state_unproduced`]).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    native: &CatiaNative,
    scope: &ModelingGraphScope,
    records: &Records<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let tree = tree::read(native, scope).unwrap_or_else(|reason| {
        losses.push(CatiaLossCode::DesignTreeRecordsUnstated.note(format!(
            "the part's feature tree is not read ({reason}); its bodies, sets, and their members are not stated"
        )));
        None
    });
    if tree.is_none() && records.operations.is_empty() && records.parameters.is_empty() {
        return Ok(());
    }
    let definition = root_definition(ctx, ir)?;
    parameters::project(ctx, ir, records.parameters, &definition, losses)?;
    let facts = match tree.as_ref() {
        Some(tree) => dimensions::read(ctx, native, tree, &definition, losses)?,
        None => BTreeMap::new(),
    };
    let roots = history::project(
        ctx,
        ir,
        tree.as_ref(),
        records.constraints,
        records.operations,
        &facts,
        losses,
    )?;
    let mut seen = ir
        .design
        .parameters
        .iter()
        .map(|parameter| parameter.id.clone())
        .collect::<BTreeSet<_>>();
    for fact in facts.into_values() {
        for parameter in fact.parameters {
            if seen.insert(parameter.id.clone()) {
                ir.design.parameters.push(parameter);
            }
        }
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    if roots.is_empty() && ir.design.parameters.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(1, "project the CATIA v11 scope")?;
    ir.design.scopes.push(DesignScope {
        definition,
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::default(),
        occurrences: BTreeMap::default(),
        current: Vec::new(),
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    Ok(())
}

/// Mark each stated parameter's definition, kind and stored value derived.
///
/// # Errors
///
/// A resource refusal while the overrides are stated.
pub(crate) fn mark_parameter_exactness(
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    for parameter in &ir.design.parameters {
        let key = &parameter.id;
        if parameter.kind.is_some() {
            annotations.field_exactness(key, "kind", cadmpeg_ir::Exactness::Derived)?;
        }
        annotations.field_exactness(key, "definition", cadmpeg_ir::Exactness::Derived)?;
        if parameter.value.is_some() {
            annotations.field_exactness(key, "value", cadmpeg_ir::Exactness::Derived)?;
        }
    }
    Ok(())
}

/// Marks the Boolean the projection infers for a body's first solid feature.
///
/// # Errors
///
/// A resource refusal while the overrides are stated.
pub(crate) fn mark_inferred_booleans(
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    for feature in &ir.design.features {
        if let Some(field) = operations::inferred_boolean(&feature.definition.operation) {
            annotations.field_exactness(&feature.id, field, cadmpeg_ir::Exactness::Inferred)?;
        }
    }
    Ok(())
}

/// State the current state of each body whose stored result the decoder
/// reads, then list as unproduced each body of a definition the scope spans
/// that no current state holds (§5.5). Returns the loss that names the
/// unread results where it lists any.
pub(crate) fn state_unproduced(ir: &mut CadIr, owners: &[Option<u32>]) -> Option<LossNote> {
    current::assign(ir, owners);
    let scope = ir.design.scopes.first()?;
    let spanned = ir.spanned_definitions(&scope.definition);
    let current = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .collect::<BTreeSet<_>>();
    let geometry = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<BTreeSet<_>>();
    let unproduced = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
        })
        .filter(|body| geometry.contains(body) && !current.contains(body))
        .cloned()
        .collect::<BTreeSet<_>>();
    if unproduced.is_empty() {
        return None;
    }
    let count = unproduced.len();
    ir.design.scopes[0].unproduced = unproduced;
    Some(CatiaLossCode::HistoryFeaturesUnread.note(format!(
        "no feature result of the part is read; {count} body(ies) of its scope are unproduced"
    )))
}

/// The part's root definition: the `File` definition with no source that no
/// occurrence places, stated here where the decode states none.
fn root_definition(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<ProductDefinitionId, CodecError> {
    let placed = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect::<BTreeSet<_>>();
    if let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root() && !placed.contains(&definition.id))
    {
        return Ok(root.id.clone());
    }
    ctx.charge_entities(1, "state the CATIA root definition")?;
    let id = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    ir.model.product_definitions.push(ProductDefinition::root(
        id.clone(),
        ExternalDocument::default(),
    ));
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(id)
}

#[cfg(test)]
mod tests;
