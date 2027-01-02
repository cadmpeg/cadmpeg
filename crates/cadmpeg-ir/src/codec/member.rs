// SPDX-License-Identifier: Apache-2.0
//! The decode of a component file on its way into the document that places
//! it.
//!
//! [`Decoded::rescoped`] gives every record of the component the identity it
//! has in the document that places it (CADIR §2.2), and
//! [`Decoded::append_to`] moves the records there. Between the two, a decoder
//! states the `File` definition of the component and takes out, with
//! [`Decoded::retain_records`], what the document already holds.

use crate::source_fidelity::Moved;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{DecodeBody, Decoded};
use crate::arenas::home::EntityRewrite;
use crate::document::CadIr;
use crate::ids::{is_valid_identity, Identity, ProductDefinitionId};
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use crate::source_fidelity::SourceFidelity;
use crate::NativeRecord;

const NATIVE_SOURCE_TEXT: &[&str] = &["name", "label", "source_name", "description", "expression"];

struct Scope<'m, 'a> {
    ctx: &'m DecodeContext<'a>,
    identity: Moved<'m>,
}

impl EntityRewrite for Scope<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: RewriteIdentities>(&mut self, entity: T) -> Result<T, CodecError> {
        let mut map =
            IdentityMap::new(|id: &str| Ok((self.identity)(id).unwrap_or_else(|| id.to_owned())));
        let rewritten = entity.rewrite_identities(self.ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

fn moved(text: &str, identity: Moved<'_>) -> Option<String> {
    is_valid_identity(text).then(|| identity(text)).flatten()
}

fn rescope_value(value: &mut Value, identity: Moved<'_>) {
    match value {
        Value::String(text) => {
            if let Some(moved) = moved(text, identity) {
                *text = moved;
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| rescope_value(item, identity)),
        Value::Object(members) => rescope_members(members, identity),
        _ => {}
    }
}

fn rescope_members(members: &mut Map<String, Value>, identity: Moved<'_>) {
    for (field, member) in members.iter_mut() {
        let is_text = member.is_string() && NATIVE_SOURCE_TEXT.contains(&field.as_str());
        if !is_text {
            rescope_value(member, identity);
        }
    }
    if members.keys().any(|key| is_valid_identity(key)) {
        *members = std::mem::take(members)
            .into_iter()
            .map(|(key, member)| (moved(&key, identity).unwrap_or(key), member))
            .collect();
    }
}

/// `record` with each identity it holds moved, using `CADIR_JSON_SCHEMA` for
/// the arena `home.field` so that a string is renamed if and only if its
/// schema type ends at `Identity`.
///
/// # Errors
///
/// The depth refusal of `ctx`, or [`CodecError::Malformed`] where the schema
/// is unavailable or the record does not read back with the moved identities.
pub(crate) fn rescoped_record<T: Serialize + DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    record: &T,
    home: &str,
    field: &str,
    identity: Moved<'_>,
) -> Result<T, CodecError> {
    let mut value = crate::schema::structural::project(ctx, record, "component record projection")?;
    let schema = crate::give_up::restate::Schema::cadir()
        .ok_or_else(|| CodecError::malformed("CADIR schema unavailable"))?;
    schema.rescope_record(ctx, home, field, &mut value, identity)?;
    json::from_value(value).map_err(CodecError::malformed)
}

/// `record` with each identity it holds moved, using `CADIR_JSON_SCHEMA` for
/// `$defs/{def_name}` so that a string is renamed if and only if its schema
/// type ends at `Identity`.
///
/// # Errors
///
/// The depth refusal of `ctx`, or [`CodecError::Malformed`] where the schema
/// is unavailable or the record does not read back with the moved identities.
pub fn rescoped_def<T: Serialize + DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    record: &T,
    def_name: &str,
    identity: Moved<'_>,
) -> Result<T, CodecError> {
    let mut value = crate::schema::structural::project(ctx, record, "component record projection")?;
    let schema = crate::give_up::restate::Schema::cadir()
        .ok_or_else(|| CodecError::malformed("CADIR schema unavailable"))?;
    schema.rescope_def(ctx, def_name, &mut value, identity)?;
    json::from_value(value).map_err(CodecError::malformed)
}

/// `record` with each identity it holds moved, for untyped JSON records that
/// have no CADIR schema entry. A text of the form of an identity is one,
/// except in a field of [`NATIVE_SOURCE_TEXT`].
///
/// # Errors
///
/// The depth refusal of `ctx`, or [`CodecError::Malformed`] where the record
/// does not read back with the moved identities.
pub fn rescoped<T: Serialize + DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    record: &T,
    identity: Moved<'_>,
) -> Result<T, CodecError> {
    let mut value = crate::schema::structural::project(ctx, record, "component record projection")?;
    rescope_value(&mut value, identity);
    json::from_value(value).map_err(CodecError::malformed)
}

/// Rescopes each record of an arena whose home has no typed identity rewrite.
macro_rules! rescope_arena {
    (design, $ir:ident, $field:ident, $ctx:ident, $identity:ident) => {
        for record in &mut $ir.design.$field {
            *record = rescoped_record($ctx, record, "design", stringify!($field), $identity)?;
        }
    };
    (process, $ir:ident, $field:ident, $ctx:ident, $identity:ident) => {
        for record in &mut $ir.process.$field {
            *record = rescoped_record($ctx, record, "process", stringify!($field), $identity)?;
        }
    };
    ($home:ident, $($rest:tt)*) => {};
}

macro_rules! declare_rescope_records {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        fn rescope_records(
            ir: &mut CadIr,
            ctx: &DecodeContext<'_>,
            identity: Moved<'_>,
        ) -> Result<(), CodecError> {
            $(rescope_arena!($home, ir, $field, ctx, identity);)*
            Ok(())
        }
    };
}

crate::document::every_arena_registry!(declare_rescope_records);

fn rescoped_native(record: NativeRecord, identity: Moved<'_>) -> Result<NativeRecord, CodecError> {
    let next_id = identity(record.id());
    let tail = record.fields_tail().as_bytes();
    // Every valid identity contains both `:` and `#`; without escapes, fields
    // lacking either delimiter cannot contain a nested identity or key.
    if !tail.contains(&b'\\') && (!tail.contains(&b':') || !tail.contains(&b'#')) {
        return match next_id {
            Some(id) => record
                .replace_id_same_fields(Identity::new(id).map_err(CodecError::malformed)?)
                .map_err(CodecError::from),
            None => Ok(record),
        };
    }
    let mut fields = record.fields().map_err(CodecError::from)?;
    rescope_members(&mut fields, identity);
    let id = next_id.unwrap_or_else(|| record.id().to_owned());
    NativeRecord::new(Identity::new(id).map_err(CodecError::malformed)?, fields)
        .map_err(CodecError::from)
}

impl Decoded {
    /// This decode with `identity` applied to every identity that its
    /// records, its source metadata, its losses, and its transfer ledger
    /// hold, and `stream` to every stream name of its source metadata and its
    /// losses.
    ///
    /// # Errors
    ///
    /// The refusal of `ctx`, or [`CodecError::Malformed`] where a moved
    /// identity has not the form of one or two identities become one.
    pub fn rescoped(
        mut self,
        ctx: &DecodeContext<'_>,
        identity: Moved<'_>,
        stream: Moved<'_>,
    ) -> Result<Self, CodecError> {
        let mut scope = Scope { ctx, identity };
        let ir = &mut self.ir;
        let geometry = std::mem::take(&mut ir.geometry);
        ir.geometry.extend_rewritten(geometry, &mut scope)?;
        let model = std::mem::take(&mut ir.model);
        ir.model.extend_rewritten(model, &mut scope)?;
        rescope_records(ir, ctx, identity)?;
        ir.design.names = std::mem::take(&mut ir.design.names)
            .into_entries()
            .into_iter()
            .map(|(entity, entry)| Ok((scope.rewrite(entity)?, scope.rewrite(entry)?)))
            .collect::<Result<std::collections::BTreeMap<_, _>, CodecError>>()?
            .into();
        for namespace in ir.native.0.values_mut() {
            for records in namespace.arenas_mut().values_mut() {
                let moved = std::mem::take(records);
                let mut rebuilt = Vec::with_capacity(moved.len());
                for record in moved {
                    rebuilt.push(rescoped_native(record, identity)?);
                }
                *records = rebuilt;
            }
        }
        self.source_fidelity.rescope(identity, stream)?;
        for loss in &mut self.body.losses {
            loss.map_subjects(|subject| {
                moved(subject, identity).unwrap_or_else(|| subject.to_owned())
            });
            crate::unknown::part::rescope_give_up(loss, |id| {
                Ok(identity(id).unwrap_or_else(|| id.to_owned()))
            })?;
            crate::unknown::part::rescope_stream(loss, stream)?;
        }
        for entry in &mut self.body.transfer_ledger.entries {
            match &mut entry.outcome {
                crate::report::decode::TransferOutcome::Emitted { target }
                | crate::report::decode::TransferOutcome::Retained { target, .. }
                | crate::report::decode::TransferOutcome::Approximated { target, .. } => {
                    if let Some(next) = moved(target, identity) {
                        *target = next;
                    }
                }
                crate::report::decode::TransferOutcome::Omitted { .. } => {}
            }
        }
        Ok(self)
    }

    /// Keeps the records whose id `keep` selects, with their names and their
    /// source metadata.
    pub fn retain_records(&mut self, keep: &dyn Fn(&str) -> bool) {
        let ir = &mut self.ir;
        ir.geometry.retain_records(keep);
        ir.model.retain_records(keep);
        ir.design.retain_records(keep);
        ir.design
            .names
            .entries_mut()
            .retain(|entity, _| keep(entity.id()));
        ir.process.retain_records(keep);
        for namespace in ir.native.0.values_mut() {
            for records in namespace.arenas_mut().values_mut() {
                records.retain(|record| keep(record.id()));
            }
        }
        self.source_fidelity.retain_records(keep);
    }

    /// Moves the records of this decode of a component file to `ir`, and its
    /// source metadata to `fidelity`, with the digest of the file under
    /// `file`, its `File` definition. Returns the report of the component,
    /// which the caller states for its document.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] where `fidelity` holds the same record.
    pub fn append_to(
        self,
        ir: &mut CadIr,
        fidelity: &mut SourceFidelity,
        file: Option<&ProductDefinitionId>,
    ) -> Result<DecodeBody, CodecError> {
        fidelity.append_component(self.source_fidelity, file)?;
        ir.design.append(self.ir.design);
        ir.process.append(self.ir.process);
        match ir.try_append(self.ir.geometry, self.ir.model, self.ir.native, |_| {
            Ok(Ok::<(), std::convert::Infallible>(()))
        })? {
            Ok(()) => Ok(self.body),
            Err(never) => match never {},
        }
    }
}

#[cfg(test)]
mod tests;
