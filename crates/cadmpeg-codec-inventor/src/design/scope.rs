// SPDX-License-Identifier: Apache-2.0
//! `PmDc` model roots, parameter tables, and the parameter scopes they define.
//!
//! A parameter's context reference selects the parameter table that owns it.
//! A parameter table's context reference selects the model root that owns the
//! table. A model root names the B-rep segment that carries its body: the
//! document model names the `PmBrepSegmentType` segment and the flat-pattern
//! model names the `MbBrepSegmentType` segment.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use serde::{Deserialize, Serialize};

use crate::feature::node::{Node, NodeKind};
use crate::pmdc::{
    flags_extension, inventor_id, reference_list, Cursor, PmDcReference, PmDcReferenceList,
};
use crate::record_identity::{Located, RecordIdentity, RecordPayload};

/// Type identifier of a `PmDc` model root.
pub(crate) const MODEL_ROOT_TYPE: [u8; 16] = inventor_id(0x9087_4d16);
/// Type identifier of a `PmDc` parameter table.
pub(crate) const PARAMETER_TABLE_TYPE: [u8; 16] = inventor_id(0x9087_4d63);

/// Number of u32 values between a model root's member list and its segment name.
const MODEL_ROOT_VALUE_COUNT: usize = 15;
/// Index of the parameter-table reference among the model root values.
const MODEL_ROOT_TABLE_VALUE: usize = 3;
/// Index of the null or repeated parameter-table reference among the model root values.
const MODEL_ROOT_TABLE_REPEAT_VALUE: usize = 9;
/// The segment major version whose model roots store identifiers among their
/// values.
const MODEL_ROOT_IDENTIFIER_MAJOR: u8 = 10;
/// Segment major version 10: u32 values before the identifiers, the number of
/// 16-byte identifiers, and u32 values after them.
const MODEL_ROOT_V10_LEADING_VALUES: usize = 11;
const MODEL_ROOT_V10_IDENTIFIERS: usize = 4;
const MODEL_ROOT_V10_TRAILING_VALUES: usize = 5;
/// Segment major version 10: index of the parameter-table reference among the
/// model root values.
const MODEL_ROOT_V10_TABLE_VALUE: usize = 4;
/// The segment major versions whose model roots store four values after the
/// identifiers and one further u32 after the terminal value.
const MODEL_ROOT_TRAILING_VALUE_MAJORS: [u8; 2] = [11, 12];
/// Segment major versions 11 and 12: u32 values after the identifiers.
const MODEL_ROOT_V12_TRAILING_VALUES: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcModelRootPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next: PmDcReference,
    pub(crate) flags: u32,
    /// The u32 that segment major versions from 28 store after `flags`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flags_extension"
    )]
    pub(crate) flags_extension: Option<u32>,
    pub(crate) identifier: String,
    pub(crate) name: String,
    pub(crate) members: PmDcReferenceList,
    /// The u32 values between the member list and the segment name, in
    /// stored order.
    pub(crate) values: Vec<u32>,
    /// The 16-byte identifiers that segment major version 10 stores among the
    /// values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) identifiers: Vec<String>,
    pub(crate) parameter_table: PmDcReference,
    pub(crate) brep_segment: String,
    pub(crate) scale: cadmpeg_ir::scalar::FiniteReal,
    pub(crate) terminal_value: u32,
    /// The u32 that the segment-major-11 and -12 model root stores after
    /// `terminal_value`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trailing_value"
    )]
    pub(crate) trailing_value: Option<u32>,
}

pub(crate) type PmDcModelRoot = Located<PmDcModelRootPayload>;

cadmpeg_core::named_optional_field!(deserialize_flags_extension, u32, "flags_extension");
cadmpeg_core::named_optional_field!(deserialize_trailing_value, u32, "trailing_value");

impl RecordPayload for PmDcModelRootPayload {
    const KIND: &'static str = "model-root";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcNamedReference {
    pub(crate) name: String,
    pub(crate) reference: PmDcReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcParameterTablePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next: PmDcReference,
    pub(crate) flags: u32,
    /// The u32 that segment major versions from 28 store after `flags`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flags_extension"
    )]
    pub(crate) flags_extension: Option<u32>,
    pub(crate) context: PmDcReference,
    pub(crate) members: PmDcReferenceList,
    pub(crate) names_metadata: Option<[u32; 2]>,
    pub(crate) names: Vec<PmDcNamedReference>,
    pub(crate) suffix_len: u32,
}

pub(crate) type PmDcParameterTable = Located<PmDcParameterTablePayload>;

impl RecordPayload for PmDcParameterTablePayload {
    const KIND: &'static str = "parameter-table";
}

/// The role of a B-rep segment a model root can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrepSegmentRole {
    /// The `PmBrepSegmentType` segment: the document model.
    Document,
    /// The `MbBrepSegmentType` segment: the flat-pattern model.
    FlatPattern,
}

/// One B-rep segment display name and the model role it selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrepSegmentName {
    pub(crate) display_name: String,
    pub(crate) role: BrepSegmentRole,
}

/// The owner of the parameters in one parameter table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParameterScope {
    /// Document parameters.
    Document,
    /// Parameters owned by the flat-pattern model feature.
    FlatPattern(FeatureId),
}

/// The scope of one parameter table and the parameters its name map lists.
#[derive(Debug)]
struct TableScope {
    scope: ParameterScope,
    /// Parameter names keyed by the record ordinal the name map references.
    names: HashMap<u32, String>,
}

/// Parameter scopes keyed by segment token and parameter-table record ordinal.
#[derive(Debug, Default)]
pub(crate) struct ParameterScopes {
    tables: HashMap<String, HashMap<u32, TableScope>>,
}

impl ParameterScopes {
    /// The scope of the parameter record `parameter_ordinal` named `name`
    /// whose context reference is `context` in the segment `token`.
    ///
    /// The parameter has a scope only when its table has an established owner
    /// and the table's name map lists the parameter under its own name. `None`
    /// means the owner is not established.
    pub(crate) fn of(
        &self,
        token: &str,
        context: PmDcReference,
        parameter_ordinal: u32,
        name: &str,
    ) -> Option<&ParameterScope> {
        let table = self.tables.get(token)?.get(&context.record_ordinal()?)?;
        (table.names.get(&parameter_ordinal).map(String::as_str) == Some(name))
            .then_some(&table.scope)
    }

    fn insert(
        &mut self,
        token: &str,
        table_ordinal: u32,
        scope: ParameterScope,
        named: &[PmDcNamedReference],
    ) {
        let names = named
            .iter()
            .filter_map(|entry| {
                let ordinal = entry.reference.record_ordinal()?;
                Some((ordinal, entry.name.clone()))
            })
            .collect();
        self.tables
            .entry(token.to_owned())
            .or_default()
            .insert(table_ordinal, TableScope { scope, names });
    }

    /// Scopes in which the one table `table_ordinal` of segment `token` holds
    /// the named document parameters `named`.
    #[cfg(test)]
    pub(crate) fn document_table(
        token: &str,
        table_ordinal: u32,
        named: &[PmDcNamedReference],
    ) -> Self {
        let mut scopes = Self::default();
        scopes.insert(token, table_ordinal, ParameterScope::Document, named);
        scopes
    }
}

pub(crate) fn parse_model_root(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcModelRootPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("model root header value")?;
    let header_id = cursor.u16("model root header id")?;
    let next = cursor.reference("model root next reference")?;
    let flags = cursor.u32("model root flags")?;
    let flags_extension = flags_extension(&mut cursor, version)?;
    let identifier = cursor.take_array::<16>("model root identifier")?;
    let name = cursor.utf16(ctx, "model root name")?;
    let members = reference_list(&mut cursor, 2, "model root member list")?;
    let (values, identifiers, table_value) = if version == MODEL_ROOT_IDENTIFIER_MAJOR {
        let mut values = cursor
            .u32_array::<MODEL_ROOT_V10_LEADING_VALUES>("model root values")?
            .to_vec();
        let mut identifiers = Vec::with_capacity(MODEL_ROOT_V10_IDENTIFIERS);
        for _ in 0..MODEL_ROOT_V10_IDENTIFIERS {
            let identifier = cursor.take_array::<16>("model root value identifier")?;
            identifiers.push(crate::pmdc::type_id_string(identifier));
        }
        values.extend(cursor.u32_array::<MODEL_ROOT_V10_TRAILING_VALUES>("model root values")?);
        (values, identifiers, MODEL_ROOT_V10_TABLE_VALUE)
    } else if MODEL_ROOT_TRAILING_VALUE_MAJORS.contains(&version) {
        let mut values = cursor
            .u32_array::<MODEL_ROOT_V10_LEADING_VALUES>("model root values")?
            .to_vec();
        let mut identifiers = Vec::with_capacity(MODEL_ROOT_V10_IDENTIFIERS);
        for _ in 0..MODEL_ROOT_V10_IDENTIFIERS {
            let identifier = cursor.take_array::<16>("model root value identifier")?;
            identifiers.push(crate::pmdc::type_id_string(identifier));
        }
        values.extend(cursor.u32_array::<MODEL_ROOT_V12_TRAILING_VALUES>("model root values")?);
        (values, identifiers, MODEL_ROOT_V10_TABLE_VALUE)
    } else {
        let values = cursor
            .u32_array::<MODEL_ROOT_VALUE_COUNT>("model root values")?
            .to_vec();
        (values, Vec::new(), MODEL_ROOT_TABLE_VALUE)
    };
    let table = values[table_value];
    let repeat = values[MODEL_ROOT_TABLE_REPEAT_VALUE];
    if repeat != 0 && repeat != table {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc model root repeats parameter table {table:#010x} as {repeat:#010x}"
        )));
    }
    let brep_segment = cursor.utf16(ctx, "model root B-rep segment name")?;
    let scale = cursor.f64("model root scale")?;
    let terminal_value = cursor.u32("model root terminal value")?;
    let trailing_value = MODEL_ROOT_TRAILING_VALUE_MAJORS
        .contains(&version)
        .then(|| cursor.u32("model root trailing value"))
        .transpose()?;
    cursor.finish("model root")?;
    Ok(PmDcModelRootPayload {
        save_version_major: version,
        header_value,
        header_id,
        next,
        flags,
        flags_extension,
        identifier: crate::pmdc::type_id_string(identifier),
        name,
        members,
        values,
        identifiers,
        parameter_table: PmDcReference::from_packed(table),
        brep_segment,
        scale,
        terminal_value,
        trailing_value,
    })
}

pub(crate) fn parse_parameter_table(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcParameterTablePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("parameter table header value")?;
    let header_id = cursor.u16("parameter table header id")?;
    let next = cursor.reference("parameter table next reference")?;
    let flags = cursor.u32("parameter table flags")?;
    let flags_extension = flags_extension(&mut cursor, version)?;
    let context = cursor.reference("parameter table context reference")?;
    let members = reference_list(&mut cursor, 2, "parameter table member list")?;
    let marker = [
        cursor.u16("parameter table name-map marker 0")?,
        cursor.u16("parameter table name-map marker 1")?,
    ];
    if marker != [6, 0x3000] {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc parameter table name-map marker is {marker:?}"
        )));
    }
    let count = usize::try_from(cursor.u32("parameter table name count")?)
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?;
    // Each entry holds at least a u32 code-unit count and a u32 reference.
    if count > cursor.remaining() / 8 {
        return Err(CodecError::malformed(
            "Inventor PmDc parameter table name count exceeds remaining payload",
        ));
    }
    let names_metadata = if count == 0 {
        None
    } else {
        Some(cursor.u32_array::<2>("parameter table name-map metadata")?)
    };
    let mut names = Vec::new();
    for _ in 0..count {
        let name = cursor.utf16(ctx, "parameter table name")?;
        let reference = cursor.reference("parameter table named reference")?;
        names.push(PmDcNamedReference { name, reference });
    }
    let suffix_len = u32::try_from(cursor.remaining())
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?;
    Ok(PmDcParameterTablePayload {
        save_version_major: version,
        header_value,
        header_id,
        next,
        flags,
        flags_extension,
        context,
        members,
        names_metadata,
        names,
        suffix_len,
    })
}

/// The role of a model root, from the B-rep segment it names.
pub(crate) fn root_role(
    root: &PmDcModelRootPayload,
    segments: &[BrepSegmentName],
) -> Option<BrepSegmentRole> {
    named_role(
        &root.brep_segment,
        segments
            .iter()
            .map(|segment| (segment.display_name.as_str(), segment.role)),
    )
}

/// The role of the B-rep segment `name`. A name resolves only when exactly
/// one B-rep segment of the document has it.
pub(crate) fn named_role<'a>(
    name: &str,
    segments: impl IntoIterator<Item = (&'a str, BrepSegmentRole)>,
) -> Option<BrepSegmentRole> {
    let mut matches = segments.into_iter().filter(|(segment, _)| *segment == name);
    let (_, role) = matches.next()?;
    matches.next().is_none().then_some(role)
}

/// The feature identity of the model a root defines.
pub(crate) fn model_feature_id(root: &PmDcModelRoot) -> Result<FeatureId, CodecError> {
    Ok(FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        root.identity.key()?,
    ))
}

/// Resolves the owner of every parameter table.
///
/// A segment admits scopes only when exactly one of its model roots names the
/// document B-rep segment. A table whose context is that root holds document
/// parameters. A table whose context is a root naming the flat-pattern B-rep
/// segment, and which that root selects as its parameter table, holds the
/// flat-pattern parameters. Every other table has no established owner.
pub(crate) fn resolve_scopes(
    roots: &[PmDcModelRoot],
    tables: &[PmDcParameterTable],
    segments: &[BrepSegmentName],
) -> Result<ParameterScopes, CodecError> {
    let mut by_root = HashMap::new();
    let mut document_roots = HashMap::<&str, usize>::new();
    for root in roots {
        let Some(role) = root_role(root, segments) else {
            continue;
        };
        let token = root.identity.segment_token.as_str();
        if role == BrepSegmentRole::Document {
            *document_roots.entry(token).or_default() += 1;
        }
        by_root.insert((token, root.identity.record_ordinal), (role, root));
    }
    let mut scopes = ParameterScopes::default();
    for table in tables {
        let token = table.identity.segment_token.as_str();
        if document_roots.get(token) != Some(&1) {
            continue;
        }
        let Some(root_ordinal) = table.context.record_ordinal() else {
            continue;
        };
        let Some((role, root)) = by_root.get(&(token, root_ordinal)) else {
            continue;
        };
        let scope = match role {
            BrepSegmentRole::Document => ParameterScope::Document,
            BrepSegmentRole::FlatPattern => {
                if root.parameter_table.record_ordinal() != Some(table.identity.record_ordinal) {
                    continue;
                }
                ParameterScope::FlatPattern(model_feature_id(root)?)
            }
        };
        scopes.insert(token, table.identity.record_ordinal, scope, &table.names);
    }
    Ok(scopes)
}

/// Resolve the parameter-table nodes of an assembly's `AmDc` segment. A table
/// node whose context reference names the segment's single browser root node
/// owns document parameters, the same rule as a part table whose context names
/// the document model root. A segment with no browser root or with more than
/// one resolves no table, and a table whose context names no browser root
/// resolves no owner.
pub(crate) fn resolve_assembly_scopes(
    roots: &[RecordIdentity],
    tables: &[PmDcParameterTable],
    scopes: &mut ParameterScopes,
) {
    let mut root_ordinals: HashMap<&str, Vec<u32>> = HashMap::new();
    for root in roots {
        root_ordinals
            .entry(root.segment_token.as_str())
            .or_default()
            .push(root.record_ordinal);
    }
    for table in tables {
        let token = table.identity.segment_token.as_str();
        let Some(ordinals) = root_ordinals.get(token) else {
            continue;
        };
        if ordinals.len() != 1 {
            continue;
        }
        if table.context.record_ordinal() != Some(ordinals[0]) {
            continue;
        }
        scopes.insert(
            token,
            table.identity.record_ordinal,
            ParameterScope::Document,
            &table.names,
        );
    }
}

/// One flat-pattern node for each flat-pattern model root of a
/// segment that has exactly one document model root.
///
/// The flat-pattern model is derived from the folded document model, so its
/// features follow every projected document feature. `first_ordinal` is the
/// first ordinal after them; roots take consecutive ordinals in record order.
pub(crate) fn project_model_nodes(
    ctx: &DecodeContext<'_>,
    roots: &[PmDcModelRoot],
    segments: &[BrepSegmentName],
    first_ordinal: u64,
) -> Result<Vec<Node>, CodecError> {
    let mut document_roots = HashMap::<&str, usize>::new();
    for root in roots {
        if root_role(root, segments) == Some(BrepSegmentRole::Document) {
            *document_roots
                .entry(root.identity.segment_token.as_str())
                .or_default() += 1;
        }
    }
    let mut nodes = Vec::new();
    let mut ordinal = first_ordinal;
    for root in roots {
        if root_role(root, segments) != Some(BrepSegmentRole::FlatPattern)
            || document_roots.get(root.identity.segment_token.as_str()) != Some(&1)
        {
            continue;
        }
        ctx.charge_entities(1, "project Inventor flat-pattern feature")?;
        nodes.push(Node {
            id: model_feature_id(root)?,
            record: root.id(),
            ordinal,
            name: None,
            suppressed: None,
            placed: false,
            below_end: false,
            flat_pattern: true,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::FlatPattern,
        });
        ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor feature ordinal overflows"))?;
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests;
