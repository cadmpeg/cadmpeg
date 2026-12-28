// SPDX-License-Identifier: Apache-2.0
//! A named `body_id` extension with one actual scalar integer value record.

use super::{
    ParasolidAttributeDefinition, ParasolidEntity51Record, ParasolidEntity52IntegerRecord,
};

#[derive(Clone, Copy, serde::Serialize)]
pub(in crate::native) struct BodyIdMatch<'a> {
    pub(in crate::native) stream: u32,
    pub(in crate::native) body_xmt: u32,
    pub(in crate::native) definition: &'a str,
    pub(in crate::native) entity: &'a str,
    pub(in crate::native) value_record: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::native) enum BodyIdEncoding {
    CurveMeshIgnored,
    BrepInteger,
}

pub(in crate::native) fn encoding(
    record: &crate::native::features::operation_record::FeatureOperationRecord,
    labels: &std::collections::BTreeMap<
        &str,
        Option<&crate::native::features::FeatureOperationLabel>,
    >,
) -> Option<BodyIdEncoding> {
    if matches!(
        record.core,
        Some(crate::om::operation_core::OperationCore::CurveMesh(_))
    ) {
        Some(BodyIdEncoding::CurveMeshIgnored)
    } else if labels
        .get(record.operation_label.as_str())
        .copied()
        .flatten()
        .is_some_and(|owner| owner.value == "BREP")
    {
        Some(BodyIdEncoding::BrepInteger)
    } else {
        None
    }
}

pub(in crate::native) fn resolve<'a>(
    identity: u8,
    encoding: BodyIdEncoding,
    definitions: &'a [ParasolidAttributeDefinition],
    entities: &'a [ParasolidEntity51Record],
    integers: &'a [ParasolidEntity52IntegerRecord],
) -> Option<BodyIdMatch<'a>> {
    let (field, value) = match encoding {
        BodyIdEncoding::CurveMeshIgnored => (super::AttributeField::Ignored, u32::from(identity)),
        BodyIdEncoding::BrepInteger => {
            let value = identity.checked_sub(1)?;
            (super::AttributeField::Integer, u32::from(value))
        }
    };
    let mut found = None;
    for definition in definitions {
        if definition.name.as_str() != "body_id" {
            continue;
        }
        let stream = definition.stream_ordinal;
        if definitions
            .iter()
            .filter(|d| {
                d.stream_ordinal == stream
                    && (d.name.as_str() == "body_id" || d.xmt == definition.xmt)
            })
            .count()
            != 1
            || definition.field_codes.as_slice() != [field]
            || (matches!(encoding, BodyIdEncoding::BrepInteger) && definition.type_id.get() != 9000)
        {
            continue;
        }
        let mut instances = entities.iter().filter(|e| {
            e.stream_ordinal == stream && e.definition_xmt == u32::from(definition.xmt)
        });
        let Some(entity) = instances.next() else {
            continue;
        };
        if instances.next().is_some() {
            continue;
        }
        if entities
            .iter()
            .filter(|e| e.stream_ordinal == stream && e.xmt == entity.xmt)
            .count()
            != 1
        {
            continue;
        }
        let [target] = entity.trailing_references.values() else {
            continue;
        };
        let mut storage = integers
            .iter()
            .filter(|r| r.stream_ordinal == stream && u32::from(r.xmt) == *target);
        let Some(integer) = storage.next() else {
            continue;
        };
        if storage.next().is_some() {
            continue;
        }
        let [stored] = integer.values.as_slice() else {
            continue;
        };
        if *stored != value {
            continue;
        }
        let body_xmt = entity.leading_references[0];
        if body_xmt <= 1 {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(BodyIdMatch {
            stream,
            body_xmt,
            definition: &definition.id,
            entity: &entity.id,
            value_record: &integer.id,
        });
    }
    found
}

#[cfg(test)]
mod tests;
