// SPDX-License-Identifier: Apache-2.0
//! The decode of a component file on its way into the document that places
//! it.
//!
//! [`Decoded::rescoped`] gives every record of the component the identity it
//! has in the document that places it (CADIR §2.2), and
//! [`Decoded::append_to`] moves the records there. Between the two, a decoder
//! states the `File` definition of the component and takes out, with
//! [`Decoded::retain_records`], what the document already holds.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{DecodeBody, Decoded};
use crate::document::{CadIr, EntityRewrite};
use crate::ids::{is_valid_identity, Identity, ProductDefinitionId};
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use crate::source_fidelity::SourceFidelity;
use crate::NativeRecord;

/// The identity or the stream name that a text of a component has in the
/// document that places the component. `None` keeps the text.
pub type Moved<'m> = &'m dyn Fn(&str) -> Option<String>;

const SOURCE_TEXT: &[&str] = &[
    "address",
    "class",
    "comment",
    "content",
    "control",
    "cross_section",
    "description",
    "document_id",
    "end",
    "expression",
    "extension",
    "filename",
    "folder",
    "font",
    "form_variance",
    "grade",
    "label",
    "link",
    "material",
    "model",
    "name",
    "native",
    "native_kind",
    "object",
    "object_id",
    "operator",
    "path",
    "post",
    "product_id",
    "program",
    "relief",
    "role",
    "shape",
    "slot",
    "source_name",
    "stamp",
    "standard",
    "start",
    "text",
    "title",
    "tolerance",
    "values",
    "variant",
    "vendor",
    "version",
];

const SOURCE_TEXT_TAGS: &[&str] = &[
    "blank",
    "bytes",
    "code",
    "comment",
    "guid",
    "literal",
    "message",
    "named",
    "native",
    "selection",
    "selection_max",
    "selection_min",
    "text",
    "uri",
];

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
    let text_tagged = members
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|tag| SOURCE_TEXT_TAGS.contains(&tag));
    for (field, member) in members.iter_mut() {
        let key = field.as_str();
        if key == "bom_properties" {
            continue;
        }
        let is_text =
            member.is_string() && (SOURCE_TEXT.contains(&key) || (text_tagged && key == "value"));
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

/// `record` with each identity it holds moved, for a type that has no typed
/// identity rewrite. A text of the form of an identity is one, except in a
/// field that holds text of the source.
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

fn rescoped_native(record: &NativeRecord, identity: Moved<'_>) -> Result<NativeRecord, CodecError> {
    let mut fields = record.fields().map_err(CodecError::from)?;
    rescope_members(&mut fields, identity);
    let id = identity(record.id()).unwrap_or_else(|| record.id().to_owned());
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
        ir.design.rescope_arenas(ctx, identity)?;
        ir.design.names = std::mem::take(&mut ir.design.names)
            .into_entries()
            .into_iter()
            .map(|entry| rescoped(ctx, &entry, identity))
            .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?
            .into();
        ir.process.rescope_arenas(ctx, identity)?;
        for namespace in ir.native.0.values_mut() {
            for record in namespace.arenas_mut().values_mut().flatten() {
                *record = rescoped_native(record, identity)?;
            }
        }
        self.source_fidelity.rescope(identity, stream)?;
        for loss in &mut self.body.losses {
            if let Some(entity) = &mut loss.entity {
                if let Some(moved) = identity(entity) {
                    *entity = moved;
                }
            }
            crate::unknown::part::rescope_give_up(loss, |id| {
                Ok(identity(id).unwrap_or_else(|| id.to_owned()))
            })?;
            crate::unknown::part::rescope_stream(loss, stream)?;
        }
        for entry in &mut self.body.transfer_ledger.entries {
            *entry = rescoped(ctx, entry, identity)?;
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
