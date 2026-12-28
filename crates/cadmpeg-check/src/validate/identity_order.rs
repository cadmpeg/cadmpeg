// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for identity order.

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::index::identities::BorrowedIdentities;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

fn push_identity<'a>(
    seen: &mut Option<BorrowedIdentities<'a, bool>>,
    file_keys: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
    id: &'a str,
) -> Result<(), CodecError> {
    super::products::decode_set::check_qualified_scope(file_keys, id, findings);
    if !cadmpeg_ir::ids::is_valid_identity(id) {
        super::record_finding(
            findings,
            Check::Identity,
            Severity::Error,
            Some(id),
            cadmpeg_ir::rule!(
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
            cadmpeg_ir::rule!(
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
                cadmpeg_ir::rule!(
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
    if !cadmpeg_ir::ids::is_valid_identity(id) {
        super::record_finding(
            findings,
            Check::Identity,
            Severity::Error,
            Some(id),
            cadmpeg_ir::rule!(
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
                check_order(stringify!($field), ir.$home.$field.iter().map(cadmpeg_ir::schema::EntitySchema::identity), findings);
                for entity in &ir.$home.$field {
                    push_identity(seen, file_keys, findings, cadmpeg_ir::schema::EntitySchema::identity(entity))?;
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
                            ir.$home.$field.iter().map(cadmpeg_ir::schema::EntitySchema::identity),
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
                                    cadmpeg_ir::schema::EntitySchema::identity(entity),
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
cadmpeg_ir::document::arena_registry!(define_model_identity_checks);

pub(super) fn check_identity_and_order(
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    file_keys: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let view = ids.native_view();
    let distinct = ids.entity_identities_distinct();
    let workers = cadmpeg_core::parallelism();
    if distinct && workers > 1 {
        let mut native_arenas: Vec<cadmpeg_ir::document::native_view::NativeArena<'_>> = Vec::new();
        let mut by_arena: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        view.for_each(|format, arena, records| {
            if !records.is_empty() {
                native_arenas.push(records);
                by_arena
                    .entry(format!("native.{format}.{arena}"))
                    .or_default()
                    .extend(
                        records
                            .records()
                            .map(cadmpeg_ir::document::native_view::NativeEntity::id),
                    );
            }
        });
        let chunk_size = 4096;
        let native_order: Vec<(String, Vec<&str>)> = by_arena.into_iter().collect();
        let mut tasks: Vec<Box<dyn Fn() -> Vec<Finding> + Sync + '_>> = Vec::new();
        collect_model_arena_tasks(view.ir, file_keys, &mut tasks);
        for &arena in &native_arenas {
            match arena {
                cadmpeg_ir::document::native_view::NativeArena::Product(records) => {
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
                cadmpeg_ir::document::native_view::NativeArena::Source(records, order) => {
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
            let found = Schedule::at_once(workers).map(tasks.len(), |at| tasks[at]());
            findings.extend(found.into_iter().flatten());
            return Ok(());
        }
    }
    let mut seen = (!distinct).then(|| BorrowedIdentities::build(|add| {
        macro_rules! collect_model_identities {
            ($( $field:ident: $element:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
                $(for entity in &view.ir.$home.$field {
                    add(cadmpeg_ir::schema::EntitySchema::identity(entity), false);
                })*
            };
        }
        cadmpeg_ir::document::arena_registry!(collect_model_identities);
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
        if records.is_empty() {
            return Ok(());
        }
        by_arena
            .entry(format!("native.{format}.{arena}"))
            .or_default()
            .extend(
                records
                    .records()
                    .map(cadmpeg_ir::document::native_view::NativeEntity::id),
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
