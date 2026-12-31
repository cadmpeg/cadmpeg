// SPDX-License-Identifier: Apache-2.0
//! Part 10 rules for appearances, appearance bindings, and source attributes
//! (§8) that the reference checks of `topology` leave out: the targets that
//! name a shell, a loop, a region, a carrier, a design record, a product,
//! PMI, drawing, or presentation record, or a neutral record by its arena;
//! and the `native_ref` of each record.

use super::design::error;
use std::collections::BTreeSet;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::ArenaRecord;

pub(super) fn check_appearance_attributes_with(
    ir: &CadIr,
    ids: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    check_native_refs(ir, ids, findings);
    if ir.model.appearance_bindings.is_empty() && ir.model.attributes.is_empty() {
        return;
    }
    let assemblies: BTreeSet<&str> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !definition.occurrences.is_empty())
        .map(|definition| definition.id.as_str())
        .collect();
    let mut arenas = ArenaIds::default();
    let mut stated = std::collections::HashMap::with_hasher(
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for binding in &ir.model.appearance_bindings {
        let owner = binding.id.as_str();
        match &binding.target.entity {
            AppearanceTarget::Definition(_) if binding.target.path.is_some() => {
                error(
                    findings,
                    owner,
                    cadmpeg_ir::rule!(
                        "appearance_attributes.definition-target-states-path",
                        "a definition target states a path"
                    ),
                );
            }
            AppearanceTarget::Record { arena, id } => {
                if ARM_ARENAS.contains(&arena.as_str()) {
                    error(
                        findings,
                        owner,
                        cadmpeg_ir::rule!(
                            "appearance_attributes.record-target-names-records-another-target",
                            "record target names `{arena}`, whose records another target arm names"
                        ),
                    );
                }
                record(ir, &mut arenas, findings, owner, arena, id.as_str());
            }
            _ => {}
        }
        let orders = match &binding.target.entity {
            AppearanceTarget::Occurrence(_) => true,
            AppearanceTarget::Definition(id) => assemblies.contains(id.as_str()),
            AppearanceTarget::Body(_) | AppearanceTarget::Tessellation(_) => {
                binding.target.path.is_some()
            }
            _ => false,
        };
        if orders != binding.precedence.is_some() {
            error(
                findings,
                owner,
                cadmpeg_ir::rule!(
                    "appearance_attributes.states-no-precedence-target-placed-definition",
                    "{}",
                    if orders {
                        "states no precedence on a target a placed definition can state a nearer target under"
                    } else {
                        "states a precedence on a target no placed definition states a nearer target under"
                    }
                ),
            );
        }
        let earlier = match binding.target.entity {
            AppearanceTarget::Unresolved => None,
            _ => stated.insert(&binding.target, &binding.appearance),
        };
        if let Some(other) = earlier {
            if other != &binding.appearance {
                super::record_finding(
                    findings,
                    Check::Design,
                    Severity::Warning,
                    Some(owner),
                    cadmpeg_ir::rule!("appearance_attributes.another-binding-names-same-target-path", 
                        "another binding names the same target, path, and state with a different appearance"
                    ),
                );
            }
        }
        if binding
            .source_entity_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty())
        {
            super::record_finding(
                findings,
                Check::Design,
                Severity::Warning,
                Some(owner),
                cadmpeg_ir::rule!(
                    "appearance_attributes.source-entity-id-blank",
                    "source_entity_id is blank"
                ),
            );
        }
        if matches!(binding.target.entity, AppearanceTarget::Unresolved) {
            if binding.source_entity_id.is_none() && binding.native_ref.is_none() {
                error(
                    findings,
                    owner,
                    cadmpeg_ir::rule!(
                        "appearance_attributes.unresolved-target-states-neither-source-entity",
                        "an unresolved target states neither source_entity_id nor native_ref"
                    ),
                );
            }
            if binding.target.current().is_none() {
                error(
                    findings,
                    owner,
                    cadmpeg_ir::rule!(
                        "appearance_attributes.unresolved-target-states-path-state",
                        "an unresolved target states a path or a state"
                    ),
                );
            }
        }
    }
    for attribute in &ir.model.attributes {
        let owner = attribute.id.as_str();
        if let AttributeTarget::Record { arena, id } = &attribute.target.entity {
            record(ir, &mut arenas, findings, owner, arena, id.as_str());
        }
    }
}

const ARM_ARENAS: [&str; 10] = [
    "bodies",
    "occurrences",
    "product_definitions",
    "faces",
    "edges",
    "vertices",
    "surfaces",
    "curves",
    "points",
    "tessellations",
];

type ArenaIds<'a> = std::collections::HashMap<
    &'static str,
    std::collections::HashSet<&'a str, cadmpeg_ir::identity_hash::FastBuildHasher>,
    cadmpeg_ir::identity_hash::FastBuildHasher,
>;

macro_rules! record_arena_holds {
    (@arena $ir:ident, $arena:ident, $id:ident, $named:ident, $found:ident, $field:ident, process) => {};
    (@arena $ir:ident, $arena:ident, $id:ident, $named:ident, $found:ident, $field:ident, $home:ident) => {
        if $arena == stringify!($field) {
            $named = true;
            $found.entry(stringify!($field)).or_default().extend($ir.$home.$field.iter().map(ArenaRecord::record_identity));
        }
    };
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        fn record_arena_holds<'a>(ir: &'a CadIr, found: &mut ArenaIds<'a>, arena: &str, id: &str) -> Option<bool> {
            let mut named = false;
            if let Some(ids) = found.get(arena) { return Some(ids.contains(id)); }
            $(record_arena_holds!(@arena ir, arena, id, named, found, $field, $home);)*
            named.then(|| found[arena].contains(id))
        }
    };
}
cadmpeg_ir::document::every_arena_registry!(record_arena_holds);

fn record<'a>(
    ir: &'a CadIr,
    arenas: &mut ArenaIds<'a>,
    findings: &mut Vec<Finding>,
    owner: &str,
    arena: &cadmpeg_core::text::NonBlankString,
    id: &str,
) {
    match record_arena_holds(ir, arenas, arena.as_str(), id) {
        None => error(
            findings,
            owner,
            cadmpeg_ir::rule!("appearance_attributes.record-target-names-no-arena-model", "record target names `{arena}`, which is no arena of the model, the design, or the topology"),
        ),
        Some(false) => error(
            findings,
            owner,
            cadmpeg_ir::rule!("appearance_attributes.record-target-no-record-arena", "record target `{id}` is no record of arena `{arena}`"),
        ),
        Some(true) => {}
    }
}

fn check_native_refs(ir: &CadIr, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    const RULE: cadmpeg_ir::report::check::RuleName =
        cadmpeg_ir::rule_name!("appearance_attributes.native-ref-does-not-resolve");
    for binding in &ir.model.appearance_bindings {
        if let Some(target) = binding.native_ref.as_ref() {
            crate::validate::check_native_ref(
                ids,
                Check::Design,
                &RULE,
                binding.id.as_str(),
                target.as_str(),
                findings,
            );
        }
    }
}

#[cfg(test)]
mod tests;
