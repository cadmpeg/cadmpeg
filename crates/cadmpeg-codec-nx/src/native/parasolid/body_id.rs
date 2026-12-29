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

use std::collections::BTreeMap;

use cadmpeg_core::decode::{insert_unique, unique_index};

pub(in crate::native) struct BodyIdIndex<'a>(
    BTreeMap<(BodyIdEncoding, u32), Option<BodyIdMatch<'a>>>,
);

impl<'a> BodyIdIndex<'a> {
    pub(in crate::native) fn new(
        definitions: &'a [ParasolidAttributeDefinition],
        entities: &'a [ParasolidEntity51Record],
        integers: &'a [ParasolidEntity52IntegerRecord],
    ) -> Self {
        let mut body_id_defs = BTreeMap::new();
        let mut def_xmts = BTreeMap::new();
        for definition in definitions {
            insert_unique(
                &mut def_xmts,
                (definition.stream_ordinal, u32::from(definition.xmt)),
                (),
            );
            if definition.name.as_str() == "body_id" {
                insert_unique(&mut body_id_defs, definition.stream_ordinal, definition);
            }
        }
        let mut entities_by_def = BTreeMap::new();
        let mut entity_xmts = BTreeMap::new();
        for entity in entities {
            insert_unique(
                &mut entities_by_def,
                (entity.stream_ordinal, entity.definition_xmt),
                entity,
            );
            insert_unique(
                &mut entity_xmts,
                (entity.stream_ordinal, u32::from(entity.xmt)),
                (),
            );
        }
        let integers_by_xmt = unique_index(
            integers
                .iter()
                .map(|integer| ((integer.stream_ordinal, u32::from(integer.xmt)), integer)),
        );
        let mut by_encoding = BTreeMap::new();
        for (stream, definition) in body_id_defs {
            let Some(definition) = definition else {
                continue;
            };
            if !matches!(
                def_xmts.get(&(stream, u32::from(definition.xmt))),
                Some(Some(()))
            ) {
                continue;
            }
            let Some(Some(entity)) = entities_by_def.get(&(stream, u32::from(definition.xmt)))
            else {
                continue;
            };
            if !matches!(
                entity_xmts.get(&(stream, u32::from(entity.xmt))),
                Some(Some(()))
            ) {
                continue;
            }
            let [target] = entity.trailing_references.values() else {
                continue;
            };
            let Some(Some(integer)) = integers_by_xmt.get(&(stream, *target)) else {
                continue;
            };
            let [stored] = integer.values.as_slice() else {
                continue;
            };
            let body_xmt = entity.leading_references[0];
            if body_xmt <= 1 {
                continue;
            }
            let matched = BodyIdMatch {
                stream,
                body_xmt,
                definition: &definition.id,
                entity: &entity.id,
                value_record: &integer.id,
            };
            let encoding = match definition.field_codes.as_slice() {
                [super::AttributeField::Ignored] => BodyIdEncoding::CurveMeshIgnored,
                [super::AttributeField::Integer] if definition.type_id.get() == 9000 => {
                    BodyIdEncoding::BrepInteger
                }
                _ => continue,
            };
            insert_unique(&mut by_encoding, (encoding, *stored), matched);
        }
        Self(by_encoding)
    }

    pub(in crate::native) fn resolve(
        &self,
        identity: u8,
        encoding: BodyIdEncoding,
    ) -> Option<BodyIdMatch<'a>> {
        let value = match encoding {
            BodyIdEncoding::CurveMeshIgnored => u32::from(identity),
            BodyIdEncoding::BrepInteger => u32::from(identity.checked_sub(1)?),
        };
        self.0.get(&(encoding, value)).copied().flatten()
    }
}

#[cfg(test)]
pub(in crate::native) fn resolve<'a>(
    identity: u8,
    encoding: BodyIdEncoding,
    definitions: &'a [ParasolidAttributeDefinition],
    entities: &'a [ParasolidEntity51Record],
    integers: &'a [ParasolidEntity52IntegerRecord],
) -> Option<BodyIdMatch<'a>> {
    BodyIdIndex::new(definitions, entities, integers).resolve(identity, encoding)
}

#[cfg(test)]
mod tests;
