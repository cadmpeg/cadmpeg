// SPDX-License-Identifier: Apache-2.0
//! `PmDc` model roots, parameter tables, and the parameter scopes they define.
//!
//! A parameter's context reference selects the parameter table that owns it.
//! A parameter table's context reference selects the model root that owns the
//! table. A model root names the B-rep segment that carries its body: the
//! document model names the `PmBrepSegmentType` segment and the flat-pattern
//! model names the `MbBrepSegmentType` segment.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{insert_unique, unique_keys, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use serde::{Deserialize, Serialize};

use crate::pmdc::{flags_extension, inventor_id, reference_list, PmDcReference, PmDcReferenceList};
use crate::reader::Cursor;
use crate::record_identity::{record_index, Located, RecordIdentity, RecordPayload};

mod annotation_layout;

pub(crate) use annotation_layout::resolve as resolve_annotation_layout_scopes;

pub(crate) const MODEL_ROOT_TYPE: [u8; 16] = inventor_id(0x9087_4d16);
pub(crate) const PARAMETER_TABLE_TYPE: [u8; 16] = inventor_id(0x9087_4d63);

const MODEL_ROOT_VALUE_COUNT: usize = 15;
const MODEL_ROOT_TABLE_VALUE: usize = 3;
const MODEL_ROOT_TABLE_REPEAT_VALUE: usize = 9;
const MODEL_ROOT_IDENTIFIER_MAJOR: u8 = 10;
/// Segment major version 10: u32 values before the identifiers, the number of
/// 16-byte identifiers, and u32 values after them.
const MODEL_ROOT_V10_LEADING_VALUES: usize = 11;
const MODEL_ROOT_V10_IDENTIFIERS: usize = 4;
const MODEL_ROOT_V10_TRAILING_VALUES: usize = 5;
/// Segment major version 10: index of the parameter-table reference among the
/// model root values.
const MODEL_ROOT_V10_TABLE_VALUE: usize = 4;
const MODEL_ROOT_TRAILING_VALUE_MAJORS: [u8; 2] = [11, 12];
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrepSegmentRole {
    Document,
    FlatPattern,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrepSegmentName {
    pub(crate) display_name: String,
    pub(crate) role: BrepSegmentRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParameterScope {
    Document,
    FlatPattern(FeatureId),
    /// A detached annotation-layout parameter table whose parameters remain
    /// native and are neither model parameters nor unresolved scopes.
    AnnotationLayout,
}

#[derive(Debug)]
struct TableScope {
    scope: ParameterScope,
    names: HashMap<u32, String>,
    delegated_secondary: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ParameterScopes {
    tables: HashMap<String, HashMap<u32, TableScope>>,
}

impl ParameterScopes {
    pub(crate) fn has_table(&self, token: &str, table_ordinal: u32) -> bool {
        self.tables
            .get(token)
            .is_some_and(|tables| tables.contains_key(&table_ordinal))
    }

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

    pub(crate) fn is_delegated_secondary(
        &self,
        token: &str,
        context: PmDcReference,
        parameter_ordinal: u32,
        name: &str,
    ) -> bool {
        let Some(ordinal) = context.record_ordinal() else {
            return false;
        };
        let Some(table) = self
            .tables
            .get(token)
            .and_then(|tables| tables.get(&ordinal))
        else {
            return false;
        };
        table.delegated_secondary
            && table.names.get(&parameter_ordinal).map(String::as_str) == Some(name)
    }

    fn insert(
        &mut self,
        token: &str,
        table_ordinal: u32,
        scope: ParameterScope,
        named: &[PmDcNamedReference],
        delegated_secondary: bool,
    ) {
        let names = named
            .iter()
            .filter_map(|entry| {
                let ordinal = entry.reference.record_ordinal()?;
                Some((ordinal, entry.name.clone()))
            })
            .collect();
        self.tables.entry(token.to_owned()).or_default().insert(
            table_ordinal,
            TableScope {
                scope,
                names,
                delegated_secondary,
            },
        );
    }

    #[cfg(test)]
    pub(crate) fn document_table(
        token: &str,
        table_ordinal: u32,
        named: &[PmDcNamedReference],
    ) -> Self {
        let mut scopes = Self::default();
        scopes.insert(token, table_ordinal, ParameterScope::Document, named, false);
        scopes
    }

    #[cfg(test)]
    pub(crate) fn delegated_secondary_table(
        token: &str,
        table_ordinal: u32,
        named: &[PmDcNamedReference],
    ) -> Self {
        let mut scopes = Self::default();
        scopes.insert(token, table_ordinal, ParameterScope::Document, named, true);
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
    let identifier = cursor.array::<16>("model root identifier")?;
    let name = cursor.utf16(ctx, "model root name")?;
    let members = reference_list(&mut cursor, 2, "model root member list")?;
    let (values, identifiers, table_value) = if version == MODEL_ROOT_IDENTIFIER_MAJOR {
        let mut values = cursor
            .u32_array::<MODEL_ROOT_V10_LEADING_VALUES>("model root values")?
            .to_vec();
        let mut identifiers = Vec::new();
        for _ in 0..MODEL_ROOT_V10_IDENTIFIERS {
            let identifier = cursor.array::<16>("model root value identifier")?;
            identifiers.push(crate::pmdc::type_id_string(identifier));
        }
        values.extend(cursor.u32_array::<MODEL_ROOT_V10_TRAILING_VALUES>("model root values")?);
        (values, identifiers, MODEL_ROOT_V10_TABLE_VALUE)
    } else if MODEL_ROOT_TRAILING_VALUE_MAJORS.contains(&version) {
        let mut values = cursor
            .u32_array::<MODEL_ROOT_V10_LEADING_VALUES>("model root values")?
            .to_vec();
        let mut identifiers = Vec::new();
        for _ in 0..MODEL_ROOT_V10_IDENTIFIERS {
            let identifier = cursor.array::<16>("model root value identifier")?;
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
    let (Some(&table), Some(&repeat)) = (
        values.get(table_value),
        values.get(MODEL_ROOT_TABLE_REPEAT_VALUE),
    ) else {
        return Err(CodecError::malformed(
            "Inventor PmDc model root is missing table values",
        ));
    };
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
    // Each entry holds at least a u32 code-unit count and a u32 reference.
    let (count, names_metadata) =
        cursor.list_head(6, 8, "parameter table name-map", Cursor::u32_array)?;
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

pub(crate) fn root_role(
    root: &PmDcModelRootPayload,
    segments: &[BrepSegmentName],
) -> Option<BrepSegmentRole> {
    named_role(&root.brep_segment, body_roles(segments))
}

pub(crate) fn body_roles(
    segments: &[BrepSegmentName],
) -> impl Iterator<Item = (&str, BrepSegmentRole)> + Clone {
    segments
        .iter()
        .map(|segment| (segment.display_name.as_str(), segment.role))
}

pub(crate) fn named_role<'a>(
    name: &str,
    segments: impl IntoIterator<Item = (&'a str, BrepSegmentRole)>,
) -> Option<BrepSegmentRole> {
    let mut matches = segments.into_iter().filter(|(segment, _)| *segment == name);
    let (_, role) = matches.next()?;
    matches.next().is_none().then_some(role)
}

/// What a stored segment says about itself to the join with a kernel carrier.
#[derive(Clone, Copy)]
pub(crate) struct BodySegment<'a, I> {
    pub(crate) token: &'a str,
    /// `None` for a segment that holds no body.
    pub(crate) role: Option<BrepSegmentRole>,
    pub(crate) segment_id: I,
}

/// The one document body segment of the token `carrier`, where no other
/// segment has its segment id.
pub(crate) fn document_body_segment<'a, T, I: PartialEq>(
    segments: impl Iterator<Item = (T, BodySegment<'a, I>)> + Clone,
    carrier: &str,
) -> Option<T> {
    let mut targets = segments.clone().filter(|(_, segment)| {
        segment.token == carrier && segment.role == Some(BrepSegmentRole::Document)
    });
    let (target, stated) = targets.next()?;
    if targets.next().is_some() {
        return None;
    }
    let mut holders = segments.filter(|(_, segment)| segment.segment_id == stated.segment_id);
    (holders.next().is_some() && holders.next().is_none()).then_some(target)
}

/// Whether the one document model root of the design segment `token` names the
/// body segment `name`.
pub(crate) fn names_document_body<'a>(
    roots: &[PmDcModelRoot],
    bodies: &(impl Iterator<Item = (&'a str, BrepSegmentRole)> + Clone),
    token: &str,
    name: &str,
) -> bool {
    let mut roots = roots.iter().filter(|root| {
        root.identity.segment_token.as_str() == token
            && named_role(&root.brep_segment, bodies.clone()) == Some(BrepSegmentRole::Document)
    });
    roots.next().is_some_and(|root| root.brep_segment == name) && roots.next().is_none()
}

pub(crate) fn model_feature_id(root: &PmDcModelRoot) -> Result<FeatureId, CodecError> {
    Ok(FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        root.identity.key()?,
    ))
}

fn member_ordinals(table: &PmDcParameterTable) -> HashSet<u32> {
    (table.members.references().iter())
        .filter_map(|member| member.record_ordinal())
        .collect()
}

pub(crate) fn resolve_scopes(
    roots: &[PmDcModelRoot],
    tables: &[PmDcParameterTable],
    segments: &[BrepSegmentName],
) -> Result<ParameterScopes, CodecError> {
    let mut by_root = HashMap::new();
    let mut document_roots = HashMap::<&str, Option<()>>::new();
    for root in roots {
        let Some(role) = root_role(root, segments) else {
            continue;
        };
        let token = root.identity.segment_token.as_str();
        if role == BrepSegmentRole::Document {
            insert_unique(&mut document_roots, token, ());
        }
        by_root.insert((token, root.identity.record_ordinal), (role, root));
    }
    let tables_by_key = record_index(tables);
    let mut secondary_claims = HashMap::new();
    for table in tables {
        let token = table.identity.segment_token.as_str();
        if document_roots.get(token) != Some(&Some(())) || !table.names.is_empty() {
            continue;
        }
        let Some(root_ordinal) = table.context.record_ordinal() else {
            continue;
        };
        let Some((BrepSegmentRole::Document, root)) = by_root.get(&(token, root_ordinal)) else {
            continue;
        };
        if root.parameter_table.record_ordinal() == Some(table.identity.record_ordinal) {
            continue;
        }
        for ordinal in member_ordinals(table) {
            insert_unique(&mut secondary_claims, (token, root_ordinal, ordinal), ());
        }
    }
    let mut scopes = ParameterScopes::default();
    for table in tables {
        let token = table.identity.segment_token.as_str();
        if document_roots.get(token) != Some(&Some(())) {
            continue;
        }
        let Some(root_ordinal) = table.context.record_ordinal() else {
            continue;
        };
        let Some((role, root)) = by_root.get(&(token, root_ordinal)) else {
            continue;
        };
        match role {
            BrepSegmentRole::Document => {
                if !table.names.is_empty()
                    || root.parameter_table.record_ordinal() == Some(table.identity.record_ordinal)
                {
                    scopes.insert(
                        token,
                        table.identity.record_ordinal,
                        ParameterScope::Document,
                        &table.names,
                        false,
                    );
                } else if let Some(primary) = root
                    .parameter_table
                    .record_ordinal()
                    .and_then(|ordinal| tables_by_key.get(&(token, ordinal)).copied().flatten())
                    .filter(|primary| primary.context.record_ordinal() == Some(root_ordinal))
                {
                    let primary_members = member_ordinals(primary);
                    let secondary_members = member_ordinals(table);
                    let named_once = unique_keys(
                        primary
                            .names
                            .iter()
                            .filter_map(|entry| entry.reference.record_ordinal()),
                    );
                    let delegated: Vec<PmDcNamedReference> = primary
                        .names
                        .iter()
                        .filter(|entry| {
                            let Some(ordinal) = entry.reference.record_ordinal() else {
                                return false;
                            };
                            secondary_members.contains(&ordinal)
                                && !primary_members.contains(&ordinal)
                                && named_once.contains(&ordinal)
                                && secondary_claims.get(&(token, root_ordinal, ordinal))
                                    == Some(&Some(()))
                        })
                        .cloned()
                        .collect();
                    if !delegated.is_empty() {
                        scopes.insert(
                            token,
                            table.identity.record_ordinal,
                            ParameterScope::Document,
                            &delegated,
                            true,
                        );
                    }
                }
            }
            BrepSegmentRole::FlatPattern => {
                if root.parameter_table.record_ordinal() != Some(table.identity.record_ordinal) {
                    continue;
                }
                scopes.insert(
                    token,
                    table.identity.record_ordinal,
                    ParameterScope::FlatPattern(model_feature_id(root)?),
                    &table.names,
                    false,
                );
            }
        }
    }
    Ok(scopes)
}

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
        let [only] = ordinals.as_slice() else {
            continue;
        };
        if table.context.record_ordinal() != Some(*only) {
            continue;
        }
        scopes.insert(
            token,
            table.identity.record_ordinal,
            ParameterScope::Document,
            &table.names,
            false,
        );
    }
}

#[cfg(test)]
mod tests;
