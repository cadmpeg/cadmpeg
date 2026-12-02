use super::{scope_bytes, Notes};
use crate::container::ContainerScan;
use crate::design::decode::mesh_operations::combine::{CombineReference, MeshCombineScope};
use crate::design::decode::mesh_operations::{MeshOperationRecords, MESH_GROUP_GUID};
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
use cadmpeg_ir::features::{
    CombineOperands, Feature, FeatureDefinition, FeatureOperation, UnresolvedFamily,
};
use cadmpeg_ir::{
    design::selection::NativeSelections,
    features::selections::{BodySelection, SelectionReference},
};
use std::collections::HashMap;

pub(in crate::decode) const SOURCE_KIND: &str = "MeshCombine";

fn native(scope: Option<&str>) -> BodySelection {
    scope.map_or(BodySelection::Unresolved, |scope| {
        BodySelection::Native(scope.to_owned())
    })
}

fn reference(notes: &mut Notes<'_>, key: String, value: CombineReference<'_>) {
    match value {
        CombineReference::Null => notes.property(key, "null"),
        CombineReference::Local(index) => notes.property(key, index),
        CombineReference::TypedLocal {
            target,
            inline_type,
        } => {
            notes.property(format!("{key}:inline-type"), inline_type);
            notes.property(key, target);
        }
        CombineReference::Other(bytes) => notes.property(key, format!("{bytes:02x?}").as_str()),
    }
}

fn selection(
    ctx: &DecodeContext<'_>,
    records: &MeshOperationRecords<'_>,
    references: &[CombineReference<'_>],
    complete: bool,
    role: &str,
    scope: &str,
    notes: &mut Notes<'_>,
) -> Result<BodySelection, CodecError> {
    let mut valid = complete && !references.is_empty();
    let mut bodies = Vec::new();
    for (ordinal, value) in references.iter().enumerate() {
        let prefix = format!("mesh-combine:{role}:{ordinal}");
        reference(notes, format!("{prefix}:group"), *value);
        let group = match *value {
            CombineReference::Local(group) => group,
            CombineReference::TypedLocal {
                target,
                inline_type,
            } if inline_type.eq_ignore_ascii_case(MESH_GROUP_GUID) => target,
            _ => {
                valid = false;
                continue;
            }
        };
        let captured = records.group_body_references(ctx, group)?;
        if let Some(count) = captured.declared_count {
            notes.property(format!("{prefix}:member-count"), count);
        }
        for (member, index) in captured.member_references.iter().enumerate() {
            if *index != 0 {
                notes.property(format!("{prefix}:member:{member}"), index);
            }
        }
        for (member, body) in captured.references.iter().enumerate() {
            if *body != 0 {
                notes.property(format!("{prefix}:body:{member}"), body);
                bodies.push(body.to_string());
            }
        }
        if let Some(error) = captured.framing {
            notes.property(format!("{prefix}:framing"), error.to_string().as_str());
            valid = false;
        }
        if captured.references.is_empty() || captured.references.contains(&0) {
            valid = false;
        }
    }
    if valid {
        match NativeSelections::try_from(bodies) {
            Ok(bodies) => {
                let native = SelectionReference::try_from(scope.to_owned())
                    .map_err(|error| CodecError::malformed(error.to_string()))?;
                return Ok(BodySelection::Local { bodies, native });
            }
            Err(error) => notes.property(
                format!("mesh-combine:{role}:selection-error"),
                error.to_string().as_str(),
            ),
        }
    }
    Ok(native(Some(scope)))
}

fn project(
    control: Option<u32>,
    target: BodySelection,
    tools: BodySelection,
    scope: Option<&str>,
) -> Result<FeatureOperation, CodecError> {
    let Some(control @ 0..=3) = control else {
        return Ok(FeatureOperation::Unresolved {
            family: UnresolvedFamily::Combine,
        });
    };
    let operands = match CombineOperands::new(target, tools) {
        Ok(operands) => operands,
        Err(_) => CombineOperands::new(BodySelection::Unresolved, BodySelection::Unresolved)
            .map_err(CodecError::malformed)?,
    };
    if control == 3 {
        let (target, tools) = operands.into_parts();
        let members = match (target, tools) {
            (
                BodySelection::Local {
                    bodies: target,
                    native,
                },
                BodySelection::Local { bodies: tools, .. },
            ) => {
                match NativeSelections::try_from(
                    target.into_iter().chain(tools).collect::<Vec<_>>(),
                ) {
                    Ok(bodies) => BodySelection::Local { bodies, native },
                    Err(_) => self::native(scope),
                }
            }
            _ => native(scope),
        };
        return Ok(FeatureOperation::Compound { members });
    }
    Ok(FeatureOperation::Combine {
        operands,
        op: match control {
            0 => BooleanKind::Join,
            1 => BooleanKind::Cut,
            _ => BooleanKind::Intersect,
        },
        keep_tools: false,
        destination: CombineDestination::TargetComponent,
    })
}

fn captured(
    ctx: &DecodeContext<'_>,
    records: &MeshOperationRecords<'_>,
    parsed: &MeshCombineScope<'_>,
    scope: &str,
    notes: &mut Notes<'_>,
) -> Result<FeatureOperation, CodecError> {
    notes.property("mesh-combine:version", parsed.version);
    if let Some(flag) = parsed.flag {
        notes.property("mesh-combine:flag", flag);
    }
    if let Some(word) = parsed.prefix_word {
        notes.property("mesh-combine:prefix-word", word);
    }
    if let Some(control) = parsed.control {
        notes.property("mesh-combine:control", control);
    }
    if let Some(word) = parsed.extra_word {
        notes.property("mesh-combine:version-word", word);
    }
    if let Some(byte) = parsed.raw_byte {
        notes.property("mesh-combine:control-byte", byte);
    }
    if let Some(count) = parsed.tool_count {
        notes.property("mesh-combine:tool-count", count);
    }
    if let Some(value) = parsed.output_geometry {
        reference(notes, "mesh-combine:output-geometry".into(), value);
    }
    if let Some(value) = parsed.input_geometry {
        reference(notes, "mesh-combine:input-geometry".into(), value);
    }
    if let Some(word) = parsed.tail_word {
        notes.property("mesh-combine:tail-word", word);
    }
    if parsed.prefix.iter().any(|byte| *byte != 0) {
        notes.property(
            "mesh-combine:prefix-bytes",
            format!("{:02x?}", parsed.prefix).as_str(),
        );
    }
    let target = selection(
        ctx,
        records,
        parsed.target.as_slice(),
        parsed.target.is_some(),
        "target",
        scope,
        notes,
    )?;
    let complete = parsed
        .tool_count
        .and_then(|count| usize::try_from(count).ok())
        == Some(parsed.tools.len());
    let tools = selection(ctx, records, &parsed.tools, complete, "tool", scope, notes)?;
    project(parsed.control, target, tools, Some(scope))
}

pub(in crate::decode) fn bind_features(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    features: &mut [Feature],
    scopes: &[DesignParameterScope],
) -> Result<(), CodecError> {
    let mut records = HashMap::<String, Option<MeshOperationRecords<'_>>>::new();
    for feature in features {
        if feature.source_tag.as_deref() != Some(SOURCE_KIND) {
            continue;
        }
        let mut candidates = scopes
            .iter()
            .filter(|scope| feature.native_ref.as_deref() == Some(scope.id.as_str()));
        let scope = candidates.next().filter(|_| candidates.next().is_none());
        let source = scope.map_or_else(|| feature.id.to_string(), |scope| scope.id.clone());
        let mut notes = Notes {
            source: &source,
            properties: Vec::new(),
        };
        if let FeatureDefinition::Operation(FeatureOperation::Native { parameters, .. }) =
            feature.evaluation.definition()
        {
            for (name, expression) in parameters {
                notes.property(format!("parameter:{name}"), expression);
            }
        }
        let parsed = if let Some((scope, (entry, bytes))) =
            scope.and_then(|scope| Some((scope, scope_bytes(scan, scope)?)))
        {
            let indexed = match records.entry(entry) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let meta = match crate::design::decode::meta::metadata_for_bulk_stream(
                        scan,
                        entry.key(),
                    ) {
                        Ok(meta) => meta,
                        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                        Err(_) => None,
                    };
                    entry.insert(meta.map(|meta| MeshOperationRecords::index(bytes, meta)))
                }
            };
            match indexed.as_ref() {
                Some(records) => Some((records, records.combine_scope(ctx, scope.record_index)?)),
                None => None,
            }
        } else {
            None
        };
        let operation = match parsed {
            Some((records, Ok(parsed))) => captured(ctx, records, &parsed, &source, &mut notes)?,
            _ => project(
                None,
                BodySelection::Unresolved,
                BodySelection::Unresolved,
                None,
            )?,
        };
        for (key, value) in notes.properties {
            let key = NonBlankString::new(key)
                .ok_or_else(|| CodecError::malformed("blank mesh combination property key"))?;
            feature.source_properties.insert(key, value);
        }
        feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(operation));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
