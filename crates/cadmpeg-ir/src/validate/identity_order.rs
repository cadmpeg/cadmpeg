// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for identity order.

use crate::index::identities::BorrowedIdentities;
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet};

use crate::document::CadIr;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

/// `seen` is absent when every visited identity is known to be distinct.
fn push_identity<'a>(
    seen: &mut Option<BorrowedIdentities<'a, bool>>,
    file_keys: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
    id: &'a str,
) -> Result<(), CodecError> {
    super::products::decode_set::check_qualified_scope(file_keys, id, findings);
    if !crate::ids::is_valid_identity(id) {
        super::record_finding(
            findings,
            Check::Identity,
            Severity::Error,
            Some(id),
            crate::rule!(
                "identity_order.entity-id-does-not-match-format",
                "entity id does not match `<format>:<scope>:<kind>#<key>`"
            ),
        );
    }
    let Some(seen) = seen else {
        return Ok(());
    };
    let Some(visited) = seen.get_mut(id) else {
        return Err(CodecError::malformed(
            "validation identity index omits an entity",
        ));
    };
    if std::mem::replace(visited, true) {
        super::record_finding(
            findings,
            Check::Identity,
            Severity::Error,
            Some(id),
            crate::rule!(
                "identity_order.entity-id-not-globally-unique",
                "entity id is not globally unique"
            ),
        );
    }
    Ok(())
}

fn check_order<'a>(
    arena: &str,
    ids: impl IntoIterator<Item = &'a str>,
    findings: &mut Vec<Finding>,
) {
    let mut previous: Option<&str> = None;
    for id in ids {
        if previous.is_some_and(|value| value >= id) {
            super::record_finding(
                findings,
                Check::ArenaOrder,
                Severity::Error,
                Some(id),
                crate::rule!(
                    "identity_order.arena-not-strictly-sorted-id",
                    "arena `{arena}` is not strictly sorted by id"
                ),
            );
            return;
        }
        previous = Some(id);
    }
}

fn check_identity_only(file_keys: &BTreeSet<&str>, findings: &mut Vec<Finding>, id: &str) {
    super::products::decode_set::check_qualified_scope(file_keys, id, findings);
    if !crate::ids::is_valid_identity(id) {
        super::record_finding(
            findings,
            Check::Identity,
            Severity::Error,
            Some(id),
            crate::rule!(
                "identity_order.entity-id-does-not-match-format",
                "entity id does not match `<format>:<scope>:<kind>#<key>`"
            ),
        );
    }
}

macro_rules! define_model_identity_checks {
    ($( $field:ident: $element:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
        fn check_model_identity_and_order<'a>(
            ir: &'a CadIr,
            seen: &mut Option<BorrowedIdentities<'a, bool>>,
            file_keys: &BTreeSet<&str>,
            findings: &mut Vec<Finding>,
        ) -> Result<(), CodecError> {
            $(
                check_order(stringify!($field), ir.$home.$field.iter().map(crate::schema::EntitySchema::identity), findings);
                for entity in &ir.$home.$field {
                    push_identity(seen, file_keys, findings, crate::schema::EntitySchema::identity(entity))?;
                }
            )*
            Ok(())
        }

        fn collect_model_arena_tasks<'a>(
            ir: &'a CadIr,
            file_keys: &'a BTreeSet<&'a str>,
            tasks: &mut Vec<Box<dyn Fn() -> Vec<Finding> + Sync + 'a>>,
        ) {
            const CHUNK: usize = 4096;
            $(
                if !ir.$home.$field.is_empty() {
                    tasks.push(Box::new(move || {
                        let mut local = Vec::new();
                        check_order(
                            stringify!($field),
                            ir.$home.$field.iter().map(crate::schema::EntitySchema::identity),
                            &mut local,
                        );
                        local
                    }));
                    for chunk in ir.$home.$field.chunks(CHUNK) {
                        tasks.push(Box::new(move || {
                            let mut local = Vec::new();
                            for entity in chunk {
                                check_identity_only(
                                    file_keys,
                                    &mut local,
                                    crate::schema::EntitySchema::identity(entity),
                                );
                            }
                            local
                        }));
                    }
                }
            )*
        }
    };
}
crate::document::arena_registry!(define_model_identity_checks);

/// Check model and native identities and preserve arena-ordered findings.
/// `file_keys` are the keys of the `File` definitions of the document that
/// holds the records.
pub(super) fn check_identity_and_order(
    ids: &crate::index::ModelIndex<'_>,
    file_keys: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let view = ids.native_view();
    // Build the complete identity table once. Ordered insertion for each visit
    // would shift the existing slots quadratically on large models. Every
    // occurrence of an identity updates the same last slot, preserving which
    // visit first reports a duplicate and the original finding order.
    let distinct = ids.entity_identities_distinct();
    let workers = cadmpeg_core::parallelism();
    if distinct && workers > 1 {
        let mut native_arenas: Vec<super::super::native::view::NativeArena<'_>> = Vec::new();
        let mut by_arena: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        view.for_each(|format, arena, records| {
            if records.len() > 0 {
                native_arenas.push(records);
                by_arena
                    .entry(format!("native.{format}.{arena}"))
                    .or_default()
                    .extend(
                        records
                            .records()
                            .map(super::super::native::view::NativeEntity::id),
                    );
            }
        });
        let chunk_size = 4096;
        let native_order: Vec<(String, Vec<&str>)> = by_arena.into_iter().collect();
        let mut tasks: Vec<Box<dyn Fn() -> Vec<Finding> + Sync + '_>> = Vec::new();
        collect_model_arena_tasks(view.ir, file_keys, &mut tasks);
        for &arena in &native_arenas {
            match arena {
                super::super::native::view::NativeArena::Product(records) => {
                    for chunk in records.chunks(chunk_size) {
                        tasks.push(Box::new(move || {
                            let mut local = Vec::new();
                            for record in chunk {
                                check_identity_only(file_keys, &mut local, record.id());
                            }
                            local
                        }));
                    }
                }
                super::super::native::view::NativeArena::Source(records, order) => {
                    for chunk in order.chunks(chunk_size) {
                        tasks.push(Box::new(move || {
                            let mut local = Vec::new();
                            for &idx in chunk {
                                check_identity_only(
                                    file_keys,
                                    &mut local,
                                    records[idx].id().as_str(),
                                );
                            }
                            local
                        }));
                    }
                }
            }
        }
        for (arena, arena_ids) in &native_order {
            tasks.push(Box::new(move || {
                let mut local = Vec::new();
                check_order(arena, arena_ids.iter().copied(), &mut local);
                local
            }));
        }
        if tasks.len() > 1 {
            let mut results: Vec<Vec<Finding>> =
                std::iter::repeat_with(Vec::new).take(tasks.len()).collect();
            let slots: Vec<std::sync::Mutex<Vec<Finding>>> = (0..tasks.len())
                .map(|_| std::sync::Mutex::new(Vec::new()))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let worker = || loop {
                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(task) = tasks.get(idx) else {
                    break;
                };
                let found = task();
                if !found.is_empty() {
                    *slots[idx]
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = found;
                }
            };
            let helpers = workers.min(tasks.len()) - 1;
            cadmpeg_core::parallelism::join_pool(helpers, &worker, worker);
            for (dst, slot) in results.iter_mut().zip(slots) {
                *dst = slot
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            for found in results {
                findings.extend(found);
            }
            return Ok(());
        }
    }
    let mut seen = (!distinct).then(|| BorrowedIdentities::build(|add| {
        macro_rules! collect_model_identities {
            ($( $field:ident: $element:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
                $(for entity in &view.ir.$home.$field {
                    add(crate::schema::EntitySchema::identity(entity), false);
                })*
            };
        }
        crate::document::arena_registry!(collect_model_identities);
        view.for_each(|_, _, records| {
            for record in records.records() {
                add(record.id(), false);
            }
        });
    }));
    check_model_identity_and_order(view.ir, &mut seen, file_keys, findings)?;
    let mut by_arena: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    view.visit::<cadmpeg_core::CodecError>(|format, arena, records| {
        for record in records.records() {
            push_identity(&mut seen, file_keys, findings, record.id())?;
        }
        if records.len() == 0 {
            return Ok(());
        }
        by_arena
            .entry(format!("native.{format}.{arena}"))
            .or_default()
            .extend(
                records
                    .records()
                    .map(super::super::native::view::NativeEntity::id),
            );
        Ok(())
    })?;
    for (arena, ids) in &by_arena {
        check_order(arena, ids.iter().copied(), findings);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
