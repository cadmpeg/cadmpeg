// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::ops::Range;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, ByteRange, DecodeArena, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::read_back;
use cadmpeg_ir::codec::write::{evaluation_stale, value_unwritable};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::design::configurations::CellValue;
use crate::design::decode::parameters::decode_parameter_frame;
use crate::design::decode::record::is_fatal;
use crate::design_v11::configurations::agree;
use crate::design_v11::configurations::rebase::{rebased, Rebased};
use crate::ids::{native_scope_matches, native_stream};
use crate::metastream::next_indexed_record_offset;
use crate::native::F3dNative;
use crate::record_ids::neutral_parameter_id;
use crate::records::parameters::DesignParameter as Native;
use crate::writer::generate::design::parameters::{
    database_value, printed_expression, reference_ids,
};
use crate::writer::generate::design::position;
use crate::writer::primitives::f3d_native;

use super::design::Edit;

/// The parameter edits of a patch, and the byte patches that write them.
pub(super) struct Parameters {
    changes: BTreeMap<ParameterId, Change>,
    bulk: BTreeMap<String, Vec<Replacement>>,
    meta: BTreeMap<String, Vec<u8>>,
    pub(super) written: BTreeMap<ParameterId, Written>,
}

/// The expression text and the cached value that a byte patch stores in a
/// parameter record.
pub(in crate::writer) struct Written {
    pub(in crate::writer) expression: Option<String>,
    pub(in crate::writer) value: Option<CellValue>,
}

struct Change {
    parameter: DesignParameter,
    expression: bool,
    value: bool,
}

struct Field<T> {
    range: Range<usize>,
    bytes: Vec<u8>,
    value: T,
}

struct Replacement {
    id: ParameterId,
    frame: Range<usize>,
    expression: Option<Field<String>>,
    cache: Option<Field<CellValue>>,
}

impl Parameters {
    pub(super) fn plan(
        ctx: &DecodeContext<'_>,
        archive: &[u8],
        baseline: &DecodeResult,
        edits: &[Edit<'_>],
        native: Option<&F3dNative>,
    ) -> Result<Self, CodecError> {
        let mut changes = BTreeMap::new();
        for edit in edits {
            let Some(parameter) = edit.parameter() else {
                continue;
            };
            let change = changes.entry(parameter.id.clone()).or_insert(Change {
                parameter: parameter.clone(),
                expression: false,
                value: false,
            });
            match edit {
                Edit::ParameterExpression(_) => change.expression = true,
                Edit::ParameterValue(_) => change.value = true,
                Edit::Configurations => {}
            }
        }
        if !changes.is_empty()
            && baseline.report().dialects().is_some_and(|layers| {
                crate::dialect::REPLAY_ROWS.contains(layers.primary().dialect())
            })
        {
            return Err(CodecError::NotImplemented(
                "a Fusion archive with nested Design documents requires synthesis to write parameter edits"
                    .into(),
            ));
        }
        let mut plan = Self {
            changes,
            bulk: BTreeMap::new(),
            meta: BTreeMap::new(),
            written: BTreeMap::new(),
        };
        let Some(native) = native.filter(|_| !plan.changes.is_empty()) else {
            return Ok(plan);
        };

        let arena = DecodeArena::new();
        let result = ctx.with_arena(&arena, |local| {
            let root = local.register_slice(
                View::over_retained(archive),
                ByteRange {
                    start: 0,
                    end: u64_from_index(archive.len()),
                },
            )?;
            let scan = crate::container::scan_configurations(local, root)?;
            plan.locate(&scan, native, &baseline.ir().design)
        });
        match result {
            Ok(()) => {}
            Err(error) if is_fatal(&error) => return Err(error),
            Err(_) => {}
        }
        for edit in plan.bulk.values().flatten() {
            plan.written.insert(
                edit.id.clone(),
                Written {
                    expression: edit.expression.as_ref().map(|field| field.value.clone()),
                    value: edit.cache.as_ref().map(|field| field.value.clone()),
                },
            );
        }
        Ok(plan)
    }

    fn locate(
        &mut self,
        scan: &ContainerScan<'_>,
        native: &F3dNative,
        design: &Design,
    ) -> Result<(), CodecError> {
        let records = native
            .design_parameters
            .iter()
            .map(|parameter| (neutral_parameter_id(parameter), parameter))
            .collect::<BTreeMap<_, _>>();
        for entry in scan
            .entries
            .iter()
            .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        {
            let bytes = scan.entry_bytes(&entry.name)?;
            let mut edits = self
                .changes
                .iter()
                .filter_map(|(id, change)| {
                    let record = records.get(id)?;
                    let stream = native_stream(&record.id)?;
                    if !native_scope_matches(stream, &entry.name) {
                        return None;
                    }
                    replacement(
                        bytes,
                        &entry.name,
                        record,
                        id,
                        change,
                        &records,
                        design
                            .parameters
                            .iter()
                            .find(|parameter| parameter.id == *id),
                    )
                })
                .collect::<Vec<_>>();
            if edits.is_empty() {
                continue;
            }
            edits.sort_unstable_by_key(|edit| edit.frame.start);
            if edits
                .windows(2)
                .any(|pair| pair[0].frame.end > pair[1].frame.start)
            {
                continue;
            }
            if edits.iter().any(Replacement::resizes) {
                if let Some(name) = entry
                    .name
                    .strip_suffix("BulkStream.dat")
                    .map(|prefix| format!("{prefix}MetaStream.dat"))
                    .filter(|name| scan.entries.iter().any(|entry| entry.name == *name))
                {
                    match scan.entry_bytes(&name).and_then(|meta| {
                        crate::metastream::relocate_records(meta, &name, bytes.len(), |offset| {
                            relocate(offset, &edits)
                        })
                    }) {
                        Ok(meta) => {
                            self.meta.insert(name, meta);
                        }
                        Err(error) if is_fatal(&error) => return Err(error),
                        Err(_) => edits.retain(|edit| !edit.resizes()),
                    }
                }
            }
            self.bulk.insert(entry.name.clone(), edits);
        }
        Ok(())
    }

    pub(super) fn rewrite_index(&self, name: &str, bytes: &mut Vec<u8>) {
        if let Some(meta) = self.meta.get(name) {
            bytes.clone_from(meta);
        }
    }

    pub(super) fn rewrite_bulk(&self, name: &str, bytes: &mut Vec<u8>) -> Result<(), CodecError> {
        if let Some(edits) = self.bulk.get(name) {
            for edit in edits.iter().rev() {
                edit.write(bytes, 0).ok_or_else(|| {
                    CodecError::malformed("F3D parameter patch leaves its Design stream")
                })?;
            }
        }
        Ok(())
    }

    pub(super) fn verify(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        archive: &[u8],
        target: &CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        if self.changes.is_empty() {
            return Ok(());
        }
        let read = read_back(archive, ctx.policy().limits, |ctx, root| {
            let scan = crate::container::scan_for_write(ctx, root)?;
            let decoded = crate::writer::decoded(ctx, token, &scan)?;
            let native = f3d_native(ctx, token, decoded.ir())?.unwrap_or_default();
            Ok((decoded, native))
        });
        let (decoded, native) = match read {
            Ok((decoded, native)) => (Some(decoded), native),
            Err(error) if is_fatal(&error) => return Err(error),
            Err(_) => (None, F3dNative::default()),
        };
        let records = native
            .design_parameters
            .iter()
            .map(|record| (neutral_parameter_id(record), record))
            .collect::<BTreeMap<_, _>>();
        let design = decoded
            .iter()
            .flat_map(|decoded| &decoded.ir().design.parameters)
            .map(|parameter| (&parameter.id, parameter))
            .collect::<BTreeMap<_, _>>();
        losses.extend(value_unwritable(
            "F3D",
            "reads these edited Design parameters with a missing or different expression or value",
            self.changes
                .iter()
                .filter(|(id, change)| {
                    !change.reads_back(design.get(*id).copied(), &records, &target.tolerances)
                })
                .map(|(id, _)| id.to_string()),
        ));
        Ok(())
    }

    pub(super) fn stale_losses(&self, target: &CadIr, losses: &mut Vec<LossNote>) {
        losses.extend(evaluation_stale(
            "F3D",
            "writes these parameter edits without regenerating stored geometry or history states, which may still reflect the previous values",
            self.written.keys().map(ToString::to_string),
        ));
        let status = |status| match status {
            EvaluationStatus::Current => None,
            EvaluationStatus::Stale => Some("stale"),
            EvaluationStatus::Failed => Some("failed"),
        };
        let evaluations = target.design.evaluations.iter().filter_map(|evaluation| {
            status(evaluation.status).map(|status| format!("{} ({status})", evaluation.id))
        });
        let current = target.design.scopes.iter().flat_map(|scope| {
            scope.current.iter().filter_map(|state| {
                status(state.status).map(|status| {
                    format!(
                        "{} current state {} ({status})",
                        scope.definition,
                        position(&state.at)
                    )
                })
            })
        });
        losses.extend(evaluation_stale(
            "F3D",
            "writes these states without a stale or failure mark",
            evaluations.chain(current),
        ));
    }
}

impl Replacement {
    fn write(&self, bytes: &mut Vec<u8>, origin: usize) -> Option<()> {
        let relative = |range: &Range<usize>| {
            Some(range.start.checked_sub(origin)?..range.end.checked_sub(origin)?)
        };
        if let Some(cache) = &self.cache {
            bytes
                .get_mut(relative(&cache.range)?)?
                .copy_from_slice(&cache.bytes);
        }
        if let Some(expression) = &self.expression {
            let range = relative(&expression.range)?;
            bytes.get(range.clone())?;
            bytes.splice(range, expression.bytes.iter().copied());
        }
        Some(())
    }

    fn resizes(&self) -> bool {
        self.expression
            .as_ref()
            .is_some_and(|field| field.bytes.len() != field.range.len())
    }
}

impl Change {
    /// Whether `read`, the parameter as the written archive states it, holds
    /// the edit. `records` are the stored records of that archive.
    fn reads_back(
        &self,
        read: Option<&DesignParameter>,
        records: &BTreeMap<ParameterId, &Native>,
        tolerances: &cadmpeg_ir::units::Tolerances,
    ) -> bool {
        let Some(read) = read else {
            return false;
        };
        let Self { parameter, .. } = self;
        let expression = !self.expression || read.definition == parameter.definition || {
            let name = |id: &ParameterId| Some(records.get(id)?.name());
            let text = records.get(&parameter.id).map(|record| record.expression());
            let lost_tree = matches!(
                parameter.definition,
                ParameterDefinition::Expression(Expression::Neutral(_))
            ) && !matches!(
                read.definition,
                ParameterDefinition::Expression(Expression::Neutral(_))
            );
            !lost_tree
                && text.is_some()
                && printed_expression(&parameter.definition, &name).as_deref() == text
                && reference_ids(&parameter.definition) == reference_ids(&read.definition)
        };
        let value = !self.value || {
            let cache = |parameter: &DesignParameter| {
                CellValue::stated(parameter.value.as_ref()?, parameter.kind.as_ref())
            };
            match (cache(read), cache(parameter)) {
                (Some(read), Some(stated)) => agree(&stated, &read, tolerances),
                _ => read.value == parameter.value,
            }
        };
        expression && value
    }
}

fn replacement(
    bulk: &[u8],
    stream: &str,
    record: &Native,
    id: &ParameterId,
    change: &Change,
    records: &BTreeMap<ParameterId, &Native>,
    before: Option<&DesignParameter>,
) -> Option<Replacement> {
    let start = usize::try_from(record.byte_offset()).ok()?;
    let end = next_indexed_record_offset(bulk, start.checked_add(11)?).unwrap_or(bulk.len());
    let frame = bulk.get(start..end)?;
    let parsed = decode_parameter_frame(frame, stream, start).ok()??;
    if parsed.id != record.id {
        return None;
    }
    let expression = if change.expression {
        let scope = native_stream(&record.id)?;
        let name = |id: &ParameterId| {
            let parameter = records.get(id)?;
            (native_stream(&parameter.id) == Some(scope)).then(|| parameter.name())
        };
        printed_expression(&change.parameter.definition, &name)
    } else {
        None
    };
    let cache = |parameter: &DesignParameter| {
        CellValue::stated(parameter.value.as_ref()?, parameter.kind.as_ref())
    };
    let cache = change.value.then(|| {
        let value = cache(&change.parameter)?;
        if std::mem::discriminant(&value) != std::mem::discriminant(&cache(before?)?) {
            return None;
        }
        let stored = database_value(&value)?;
        let at = usize::try_from(parsed.evaluated_value_offset()).ok()?;
        let range = at..at.checked_add(size_of::<f64>())?;
        Some(Field {
            range,
            bytes: (stored + 0.0).to_le_bytes().to_vec(),
            value,
        })
    });
    let cache = cache.flatten();
    let expression = if let Some(text) = expression {
        let at = usize::try_from(parsed.expression_offset()).ok()?;
        let end = at.checked_add(parsed.expression().encode_utf16().count().checked_mul(2)?)?;
        let range = at.checked_sub(size_of::<u32>())?..end;
        let payload = crate::bytes::lp_utf16_bytes(&text).ok()?;
        Some(Field {
            range,
            bytes: payload,
            value: text,
        })
    } else {
        None
    };
    if expression.is_none() && cache.is_none() {
        return None;
    }
    let edit = Replacement {
        id: id.clone(),
        frame: start..end,
        expression,
        cache,
    };
    let mut written = frame.to_vec();
    edit.write(&mut written, start)?;
    let written = decode_parameter_frame(&written, stream, start).ok()??;
    if written.id != record.id
        || edit
            .expression
            .as_ref()
            .is_some_and(|field| written.expression() != field.value)
        || edit.cache.as_ref().is_some_and(|field| {
            database_value(&field.value) != Some(written.evaluated_value().get())
        })
    {
        return None;
    }
    Some(edit)
}

fn relocate(offset: u64, edits: &[Replacement]) -> Option<u64> {
    let original = usize::try_from(offset).ok()?;
    let mut adjusted = original;
    for field in edits
        .iter()
        .filter(|edit| edit.resizes())
        .filter_map(|edit| edit.expression.as_ref())
    {
        if original < field.range.start {
            break;
        }
        if original < field.range.end {
            return None;
        }
        adjusted = adjusted.checked_add_signed(
            isize::try_from(field.bytes.len()).ok()? - isize::try_from(field.range.len()).ok()?,
        )?;
    }
    u64::try_from(adjusted).ok()
}

pub(super) fn active_edits(target: &CadIr, baseline: &CadIr) -> Option<Rebased> {
    let selection = baseline
        .design
        .scopes
        .iter()
        .map(|scope| (&scope.definition, scope.active_configuration.as_ref()))
        .collect::<BTreeMap<_, _>>();
    if !target.design.configurations.iter().any(|row| {
        selection.get(&row.scope).copied().flatten() == Some(&row.id)
            && (row.parent.is_some() || !row.overrides.parameters.is_empty())
    }) {
        return None;
    }
    let mut retained = target.clone();
    for scope in &mut retained.design.scopes {
        scope.active_configuration = selection.get(&scope.definition).copied().flatten().cloned();
    }
    let mut rebased = rebased(&retained)?;
    for (scope, requested) in rebased
        .ir
        .design
        .scopes
        .iter_mut()
        .zip(&target.design.scopes)
    {
        scope
            .active_configuration
            .clone_from(&requested.active_configuration);
    }
    Some(rebased)
}

pub(super) fn keep_unwritten_overrides(
    rebased: &mut Rebased,
    target: &CadIr,
    written: &BTreeMap<ParameterId, Written>,
) {
    let rows = target
        .design
        .configurations
        .iter()
        .map(|row| (&row.id, row))
        .collect::<BTreeMap<_, _>>();
    for id in rebased
        .parameters
        .keys()
        .filter(|id| !written.contains_key(*id))
    {
        for row in &mut rebased.ir.design.configurations {
            match rows[&row.id].overrides.parameters.get(id) {
                Some(stated) => {
                    row.overrides.parameters.insert(id.clone(), stated.clone());
                }
                None => {
                    row.overrides.parameters.remove(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
