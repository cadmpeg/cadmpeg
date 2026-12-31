// SPDX-License-Identifier: Apache-2.0
//! The edits of a document since the decode of its source file, and those that
//! a written file leaves out (docs/cadir-v11.md §3.4, Paths item 4).
//!
//! A writer that patches its source replays the design edits that it can write
//! on the decoded design. What the document states neither as the source nor
//! as the replay does is an edit that the file does not hold.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::to_json_value;
use cadmpeg_core::CodecError;
use serde::Serialize;
use serde_json::{Map, Value};

use cadmpeg_check::edit::Editor;
use cadmpeg_ir::codec::write::{edit_dropped_note, ListedExportLoss};
use cadmpeg_ir::compare::numbers_agree;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::diff::ArenaKind;
use cadmpeg_ir::document::{ArenaName, CadIr, Design};
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::schema::{ArenaRecord, EntityKind};

/// One edit of a design.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DesignEdit {
    arena: String,
    record: Option<String>,
    field: String,
    why: Option<String>,
}

impl DesignEdit {
    /// The edit of `field` of `record` that is not written because `why`.
    /// `field` is empty for the record as a whole and starts with a dot
    /// otherwise.
    #[must_use]
    pub fn refused(arena: &str, record: &str, field: &str, why: impl Into<String>) -> Self {
        Self {
            arena: arena.to_owned(),
            record: Some(record.to_owned()),
            field: field.to_owned(),
            why: Some(why.into()),
        }
    }

    /// The path of the edited value in the document.
    #[must_use]
    pub fn path(&self) -> String {
        let Self {
            arena,
            record,
            field,
            why: _,
        } = self;
        match record {
            Some(record) => format!("design.{arena}[{record}]{field}"),
            None => format!("design.{arena}{field}"),
        }
    }

    /// The edited record, with its arena.
    #[must_use]
    pub fn record(&self) -> Option<(&str, &str)> {
        Some((&self.arena, self.record.as_deref()?))
    }

    /// Whether the edit is of `field` or of a value below it. Every edit of a
    /// record is below the empty field.
    #[must_use]
    pub fn is_below(&self, field: &str) -> bool {
        self.field
            .strip_prefix(field)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }

    /// Whether the edit is part of `other`: of the same record, at its field or
    /// below it.
    #[must_use]
    pub fn is_part_of(&self, other: &Self) -> bool {
        self.arena == other.arena && self.record == other.record && self.is_below(&other.field)
    }
}

impl std::fmt::Display for DesignEdit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.path())?;
        match &self.why {
            Some(why) => write!(formatter, " ({why})"),
            None => Ok(()),
        }
    }
}

/// `export:edit.dropped` for each arena of `edits`, the edits of the design
/// that a patched `format` file does not hold.
#[must_use]
pub fn dropped_edits(format: &str, edits: &[DesignEdit]) -> Vec<LossNote> {
    let mut arenas = BTreeMap::<&str, Vec<String>>::new();
    for edit in edits {
        arenas
            .entry(&edit.arena)
            .or_default()
            .push(edit.to_string());
    }
    arenas
        .into_iter()
        .filter_map(|(arena, paths)| {
            ListedExportLoss::EditDropped(
                ArenaName::record_kind("design", arena).unwrap_or(EntityKind::DesignScope),
            )
            .note(
                format,
                "keeps the stored state of the source file, whose records do not carry these \
                 design edits",
                paths,
            )
        })
        .collect()
}

/// Compares the local digests of `stored` and `edited` and, when they differ,
/// returns [`kept_as_stored`]. Returns `Ok(None)` when the digests match.
///
/// # Errors
///
/// Returns [`CodecError`] when digest computation fails.
pub fn edits_outside_digest(
    ctx: &DecodeContext<'_>,
    format: &str,
    label: &str,
    source_image_id: &str,
    reason: &str,
    stored: &CadIr,
    edited: &CadIr,
) -> Result<Option<Vec<LossNote>>, CodecError> {
    let digest = |ir: &CadIr| {
        cadmpeg_ir::document_digest::document_local_sha256(
            ctx,
            ir,
            ir.source.as_ref(),
            format,
            source_image_id,
        )
    };
    if digest(stored)? == digest(edited)? {
        return Ok(None);
    }
    Ok(Some(kept_as_stored(label, reason, Some(stored), edited)))
}

/// The losses of a file that keeps stored records although `edited` is no
/// longer `stored`: [`dropped_records`], or, where there is no stored document
/// or the comparison names no record, one `export:edit.dropped` that says so.
/// `reason` completes "the `format` write …".
#[must_use]
pub fn kept_as_stored(
    format: &str,
    reason: &str,
    stored: Option<&CadIr>,
    edited: &CadIr,
) -> Vec<LossNote> {
    let named = stored.map_or_else(Vec::new, |stored| {
        dropped_records(format, reason, stored, edited)
    });
    if !named.is_empty() {
        return named;
    }
    vec![edit_dropped_note(
        EntityKind::DesignFeature,
        format!("the {format} write {reason}; no record is named"),
    )]
}

/// `export:edit.dropped` for each arena in which `edited` differs from
/// `stored`, naming each added, removed or changed record. `reason` completes
/// "the `format` write …".
#[must_use]
pub fn dropped_records(
    format: &str,
    reason: &str,
    stored: &CadIr,
    edited: &CadIr,
) -> Vec<LossNote> {
    cadmpeg_ir::diff::diff(stored, edited)
        .per_arena
        .into_iter()
        .filter_map(|arena| {
            let kind = match arena.kind {
                ArenaKind::Registered(name) => {
                    ArenaName::record_kind(name.home().as_str(), name.key())
                }
                _ => None,
            };
            ListedExportLoss::EditDropped(kind.unwrap_or(EntityKind::DesignFeature)).note(
                format,
                reason,
                arena
                    .added
                    .into_iter()
                    .chain(arena.removed)
                    .chain(arena.modified.into_iter().map(|entity| entity.id)),
            )
        })
        .collect()
}

/// Gives each parameter of `expressions` its expression in `document` with
/// the design editor, and returns each one that the editor refuses, with why.
/// An expression that is refused only until another one is set is set after
/// it.
///
/// # Errors
///
/// Returns [`CodecError::ResourceLimit`] where a validation runs out of a
/// ceiling, and [`CodecError::Malformed`] where `document` does not validate.
pub fn replay_expressions(
    document: &mut CadIr,
    expressions: Vec<(ParameterId, Expression)>,
) -> Result<Vec<(ParameterId, EditError)>, CodecError> {
    if expressions.is_empty() {
        return Ok(Vec::new());
    }
    let mut editor = match Editor::new(document, &Strictness::default()) {
        Ok(editor) => editor,
        Err(EditError::ResourceLimit(limit)) => return Err(limit.into()),
        Err(error) => return Err(CodecError::malformed(error)),
    };
    let retry =
        |pending: Vec<(ParameterId, Expression)>,
         apply: &mut dyn FnMut(&ParameterId, Expression) -> Result<(), EditError>| {
            let mut pending = pending;
            loop {
                let before = pending.len();
                let mut refused = Vec::new();
                let mut errors = Vec::new();
                for (parameter, expression) in pending {
                    match apply(&parameter, expression.clone()) {
                        Ok(()) => {}
                        Err(EditError::ResourceLimit(limit)) => return Err(limit),
                        Err(error) => {
                            refused.push((parameter.clone(), expression));
                            errors.push((parameter, error));
                        }
                    }
                }
                if refused.is_empty() || refused.len() == before {
                    return Ok(errors);
                }
                pending = refused;
            }
        };
    let batch = editor.apply_batch(|candidate| {
        retry(expressions.clone(), &mut |parameter, expression| {
            candidate.set_parameter_expression(parameter, expression)
        })
    });
    match batch {
        Ok(Some(Ok(errors))) => return Ok(errors),
        Ok(Some(Err(limit))) => return Err(limit.into()),
        Ok(None) => {}
        Err(EditError::ResourceLimit(limit)) => return Err(limit.into()),
        Err(error) => return Err(CodecError::malformed(error)),
    }
    retry(expressions, &mut |parameter, expression| {
        editor.set_parameter_expression(parameter, expression)
    })
    .map_err(Into::into)
}

/// The edits of `edited` since `stored` that a patched file does not hold:
/// the differences that `replayed`, `stored` with the written edits applied,
/// does not hold and no edit of `refused` covers, then `refused`.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] where a record has no JSON form.
pub fn unwritten_edits(
    edited: &Design,
    stored: &Design,
    replayed: &Design,
    refused: Vec<DesignEdit>,
) -> Result<Vec<DesignEdit>, CodecError> {
    let Design {
        scopes: _,
        containers: _,
        features: _,
        sketches: _,
        sketch_entities: _,
        sketch_constraints: _,
        spatial_sketches: _,
        spatial_sketch_entities: _,
        spatial_sketch_constraints: _,
        parameters: _,
        spreadsheets: _,
        sheet_metal_rules: _,
        programs: _,
        configurations: _,
        arrangements: _,
        publications: _,
        evaluations: _,
        welds: _,
        cable_routes: _,
        motion_studies: _,
        motion_traces: _,
        contact_sets: _,
        configuration_rules: _,
        names: _,
    } = edited;
    let mut found = Vec::new();
    macro_rules! compare {
        ($($arena:ident)*) => {
            $(unwritten_records(
                stringify!($arena),
                [&edited.$arena, &stored.$arena, &replayed.$arena],
                &mut found,
            )?;)*
        };
    }
    compare!(
        scopes containers features sketches sketch_entities sketch_constraints spatial_sketches
        spatial_sketch_entities spatial_sketch_constraints parameters spreadsheets
        sheet_metal_rules programs configurations arrangements publications evaluations
        welds cable_routes motion_studies motion_traces contact_sets configuration_rules
    );
    if edited.names != stored.names && edited.names != replayed.names {
        let names = [&edited.names, &stored.names, &replayed.names].map(json);
        let [edited, stored, replayed] = names;
        DOCUMENT.arena("names", [&edited?, &stored?, &replayed?], &mut found);
    }
    found.retain(|edit| !refused.iter().any(|refused| edit.is_part_of(refused)));
    found.extend(refused);
    Ok(found)
}

fn unwritten_records<T: ArenaRecord + PartialEq + Serialize>(
    arena: &str,
    records: [&[T]; 3],
    found: &mut Vec<DesignEdit>,
) -> Result<(), CodecError> {
    // The first record of a repeated identity wins, as in the diff.
    let [edited, stored, replayed] = records.map(|records| {
        records
            .iter()
            .rev()
            .map(|record| (record.record_identity(), record))
            .collect::<BTreeMap<_, _>>()
    });
    for id in edited.keys().chain(stored.keys()).collect::<BTreeSet<_>>() {
        let states = [&edited, &stored, &replayed].map(|records| records.get(id));
        let [now, before, made] = states;
        if now == before || now == made {
            continue;
        }
        let mut values = [None, None, None];
        for (value, record) in values.iter_mut().zip(states) {
            *value = record.map(json).transpose()?;
        }
        DOCUMENT.record(arena, id, values.each_ref().map(Option::as_ref), found);
    }
    Ok(())
}

fn json<T: Serialize>(value: &T) -> Result<Value, CodecError> {
    to_json_value(value).map_err(|error| {
        CodecError::malformed(format_args!("a design record does not serialize: {error}"))
    })
}

/// How a record tells itself apart in the JSON form of its arena.
#[must_use]
pub fn identity(record: &Value) -> Option<&str> {
    record
        .get("id")
        .or_else(|| record.pointer("/value/id"))
        .or_else(|| record.get("definition"))
        .and_then(Value::as_str)
}

/// The records of `arena` by identity. The first record of a repeated identity
/// wins, as in the diff.
fn records(arena: &Value) -> Option<BTreeMap<&str, &Value>> {
    arena
        .as_array()?
        .iter()
        .rev()
        .map(|record| Some((identity(record)?, record)))
        .collect()
}

/// How two JSON values of a design are compared.
#[derive(Debug, Clone, Copy)]
pub struct Comparison {
    /// The relative difference up to which two fractional numbers are one
    /// value.
    pub tolerance: f64,
    /// The fields that hold what the rest of their design derives.
    pub derived: &'static [&'static str],
}

const DOCUMENT: Comparison = Comparison {
    tolerance: 0.0,
    derived: &["status"],
};

impl Comparison {
    /// The differences of the design `read` from `stored`, in their JSON
    /// forms, that `replayed` does not hold.
    #[must_use]
    pub fn residue(self, read: &Value, stored: &Value, replayed: &Value) -> Vec<DesignEdit> {
        let mut found = Vec::new();
        let absent = Value::Null;
        let arenas = [read, stored]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(Map::keys)
            .collect::<BTreeSet<_>>();
        for arena in arenas {
            let values =
                [read, stored, replayed].map(|design| design.get(arena).unwrap_or(&absent));
            self.arena(arena, values, &mut found);
        }
        found
    }

    fn arena(self, arena: &str, values: [&Value; 3], found: &mut Vec<DesignEdit>) {
        let [Some(read), Some(stored), Some(replayed)] = values.map(records) else {
            self.differences(arena, None, "", values, found);
            return;
        };
        for id in read.keys().chain(stored.keys()).collect::<BTreeSet<_>>() {
            let states = [&read, &stored, &replayed].map(|records| records.get(id).copied());
            self.record(arena, id, states, found);
        }
    }

    fn record(
        self,
        arena: &str,
        id: &str,
        [read, stored, replayed]: [Option<&Value>; 3],
        found: &mut Vec<DesignEdit>,
    ) {
        match (read, stored) {
            (Some(read), Some(stored)) => {
                let replayed = replayed.unwrap_or(stored);
                self.differences(arena, Some(id), "", [read, stored, replayed], found);
            }
            (Some(read), None) if !replayed.is_some_and(|made| self.same(read, made)) => {
                found.push(DesignEdit::refused(arena, id, "", "added"));
            }
            (None, Some(_)) if replayed.is_some() => {
                found.push(DesignEdit::refused(arena, id, "", "removed"));
            }
            _ => {}
        }
    }

    fn same(self, left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Number(left), Value::Number(right)) => {
                numbers_agree(left, right, self.tolerance)
            }
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| self.same(left, right))
            }
            (Value::Object(left), Value::Object(right)) => {
                let counts = |key: &str| !self.derived.contains(&key);
                left.iter()
                    .filter(|(key, _)| counts(key))
                    .all(|(key, left)| right.get(key).is_some_and(|right| self.same(left, right)))
                    && right
                        .keys()
                        .filter(|key| counts(key))
                        .all(|key| left.contains_key(key))
            }
            (left, right) => left == right,
        }
    }

    /// The edits at or below `field` of `record` in which the first of
    /// `values`, the one read, is neither the stored nor the replayed one.
    pub fn differences(
        self,
        arena: &str,
        record: Option<&str>,
        field: &str,
        values: [&Value; 3],
        found: &mut Vec<DesignEdit>,
    ) {
        let [read, stored, replayed] = values;
        if self.same(read, stored) || self.same(read, replayed) {
            return;
        }
        let (Value::Object(read), Value::Object(stored)) = (read, stored) else {
            found.push(DesignEdit {
                arena: arena.to_owned(),
                record: record.map(str::to_owned),
                field: field.to_owned(),
                why: None,
            });
            return;
        };
        let absent = Value::Null;
        for key in read.keys().chain(stored.keys()).collect::<BTreeSet<_>>() {
            if self.derived.contains(&key.as_str()) {
                continue;
            }
            let values = [
                read.get(key).unwrap_or(&absent),
                stored.get(key).unwrap_or(&absent),
                replayed.get(key).unwrap_or(&absent),
            ];
            self.differences(arena, record, &format!("{field}.{key}"), values, found);
        }
    }
}

#[cfg(test)]
mod tests;
