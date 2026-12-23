use cadmpeg_core::decode::u64_from_index;

use crate::entity_table;
use crate::legacy_entity;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::{
    CatiaLegacyEntityRun, CatiaLegacyField, CatiaLegacyRelation, CatiaLegacyRelationParameter,
    CatiaLegacySchemaIdentifier, CatiaLegacySchemaProgram, CatiaLegacyTypedValue, CatiaLegacyValue,
};

pub(super) fn valid_entity_record_shape(record: &CatiaEntityRecord) -> bool {
    if let Some(body) = &record.inline_body() {
        return matches!(record.lead, 0x03 | 0x08)
            && body.first() == Some(&record.lead)
            && record.definition_prefix().is_empty()
            && record.definition_schema_selections.is_empty()
            && record.definition_suffix().is_empty()
            && record.value_payload().is_empty()
            && record.value_schema_selections.is_empty()
            && record.reference_signature.is_none()
            && record.record_suffix().is_empty()
            && record.suffix_framing.is_none();
    }
    record.reference_signature == entity_table::parse_reference_signature(record.value_payload())
}

fn legacy_schema_identifiers(
    program: &CatiaLegacySchemaProgram,
) -> Option<Vec<CatiaLegacySchemaIdentifier>> {
    let program_offset = usize::try_from(program.byte_offset).ok()?;
    Some(
        legacy_entity::parse_schema_identifiers(&program.data, program_offset)
            .into_iter()
            .map(|identifier| CatiaLegacySchemaIdentifier {
                byte_offset: u64_from_index(identifier.offset),
                value: identifier.value,
            })
            .collect(),
    )
}

/// Whether the record of `entity_id` holds the byte at `offset`.
fn holds(run: &CatiaLegacyEntityRun, entity_id: u32, offset: u64) -> bool {
    let following = run
        .identities
        .partition_point(|identity| identity.byte_offset < offset);
    offset < run.catalog_offset
        && following
            .checked_sub(1)
            .and_then(|index| run.identities.get(index))
            .is_some_and(|identity| identity.entity_id == entity_id)
}

/// The one text of the first field `role` of a record.
fn field_text<'r>(
    run: &'r CatiaLegacyEntityRun,
    entity_id: u32,
    role: &str,
) -> Option<(u64, &'r str)> {
    let field = run
        .fields
        .iter()
        .find(|field| field.entity_id == entity_id && field.role.as_deref() == Some(role))?;
    match &field.value {
        Some(CatiaLegacyValue::Text { value }) => Some((field.byte_offset, value)),
        _ => None,
    }
}

fn valid_legacy_field(run: &CatiaLegacyEntityRun, field: &CatiaLegacyField) -> bool {
    holds(run, field.entity_id, field.byte_offset)
        && field.byte_offset < field.value_byte_offset
        && holds(run, field.entity_id, field.value_byte_offset - 1)
        && matches!(field.lead, 0xe8 | 0xe9)
        && (field.role.is_some() || field.role_entry.is_some())
}

fn valid_legacy_typed_value(
    run: &CatiaLegacyEntityRun,
    index: usize,
    typed: &CatiaLegacyTypedValue,
) -> bool {
    let single = run
        .typed_values
        .iter()
        .filter(|other| other.entity_id == typed.entity_id)
        .count()
        == 1;
    let name = field_text(run, typed.entity_id, "name")
        .filter(|_| single)
        .map(|(_, name)| name);
    typed.id == format!("catia:legacy:value#{index:08}-{:016}", typed.byte_offset)
        && holds(run, typed.entity_id, typed.byte_offset)
        && typed.name.as_deref() == name
}

fn valid_legacy_relation(run: &CatiaLegacyEntityRun, relation: &CatiaLegacyRelation) -> bool {
    let Some(parsed) = legacy_entity::parse_relation_signature(&relation.type_signature) else {
        return false;
    };
    let (inputs, output, result_type) = parsed.into_parts();
    let pair = |parameter: legacy_entity::LegacyRelationParameter| {
        (parameter.parameter, parameter.value_type)
    };
    let stored = |parameter: &CatiaLegacyRelationParameter| {
        (parameter.parameter.clone(), parameter.value_type.clone())
    };
    field_text(run, relation.entity_id, "body")
        == Some((relation.expression_offset, relation.expression.as_str()))
        && field_text(run, relation.entity_id, "param")
            == Some((relation.signature_offset, relation.type_signature.as_str()))
        && relation.result_type == result_type
        && relation
            .inputs
            .iter()
            .map(stored)
            .eq(inputs.into_iter().map(pair))
        && relation.output.as_ref().map(stored) == output.map(pair)
}

pub(super) fn validate_legacy_entity_runs(
    runs: &[CatiaLegacyEntityRun],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let mut previous_end = None;
    for (index, run) in runs.iter().enumerate() {
        let run_end = run.byte_offset.checked_add(run.byte_len);
        let valid = run.id == format!("catia:legacy:entity-run#{index:08}")
            && run_end == Some(run.catalog_offset)
            && run.schema_program.as_ref().is_none_or(|program| {
                !program.data.is_empty()
                    && program.data.last() == Some(&0xfe)
                    && run.catalog_offset.checked_add(
                        u64::try_from(legacy_entity::SCHEMA_PROGRAM_OFFSET_FROM_CATALOG)
                            .expect("schema-program prefix length fits u64"),
                    ) == Some(program.byte_offset)
                    && u64::try_from(program.data.len())
                        .ok()
                        .and_then(|len| program.byte_offset.checked_add(len))
                        == Some(program.boundary_byte_offset)
                    && legacy_schema_identifiers(program)
                        .is_some_and(|identifiers| program.identifiers == identifiers)
            })
            && previous_end.is_none_or(|end| end <= run.byte_offset)
            && run.identities.first().is_some_and(|identity| {
                identity.byte_offset == run.byte_offset && identity.entity_id == 1
            })
            && run.identities.windows(2).all(|pair| {
                pair[0]
                    .byte_offset
                    .checked_add(6)
                    .is_some_and(|end| end <= pair[1].byte_offset)
                    && pair[0].entity_id < pair[1].entity_id
            })
            && run.identities.iter().all(|identity| {
                identity
                    .byte_offset
                    .checked_add(6)
                    .is_some_and(|end| end <= run.catalog_offset)
            })
            && run
                .fields
                .windows(2)
                .all(|pair| pair[0].byte_offset < pair[1].byte_offset)
            && run
                .fields
                .iter()
                .all(|field| valid_legacy_field(run, field))
            && run
                .relations
                .iter()
                .all(|relation| valid_legacy_relation(run, relation))
            && run
                .typed_values
                .windows(2)
                .all(|pair| pair[0].byte_offset < pair[1].byte_offset)
            && run
                .typed_values
                .iter()
                .all(|typed| valid_legacy_typed_value(run, index, typed));
        if !valid {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "legacy entity run `{}` has an invalid identity sequence",
                run.id
            )));
        }
        previous_end = run_end;
    }
    Ok(())
}
