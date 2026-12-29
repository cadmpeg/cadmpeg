// SPDX-License-Identifier: Apache-2.0
//! Exact content definitions for links that select numbered topology.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::brep::{self, ShapePayloadRecord};
use crate::loss::FreecadLossCode;
use crate::native::{EntryRecord, ProductNodeRecord, PropertyRecord};

pub(crate) struct Content {
    pub(crate) bodies: Vec<BodyId>,
    pub(crate) root: Transform,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &[ProductNodeRecord],
    properties: &[PropertyRecord],
    entries: &[EntryRecord<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<HashMap<String, Option<Content>>, CodecError> {
    let mut result = HashMap::new();
    for record in records
        .iter()
        .filter(|record| !record.linked_subelements().is_empty())
    {
        let selected = read(ctx, ir, record, properties, entries, losses);
        let content = match selected {
            Ok(content) => {
                losses.push(FreecadLossCode::FeatureLinkContentAssumed.note(format!("link {} selects numbered topology in root traversal order; this reading is assumed until a saved link subelement fixture confirms it", record.object)));
                Some(content)
            }
            Err(error) if brep::pipeline::costs_one_shape(&error) => {
                losses.push(FreecadLossCode::FeatureLinkSubelementUnresolved.note(format!("link {} selects {:?} of {:?}: {error}; no whole-object content is substituted", record.object, record.linked_subelements(), record.prototype())));
                None
            }
            Err(error) => return Err(error),
        };
        result.insert(record.object.clone(), content);
    }
    Ok(result)
}

fn read(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    record: &ProductNodeRecord,
    properties: &[PropertyRecord],
    entries: &[EntryRecord<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<Content, CodecError> {
    if record.external_document().is_some() {
        return Err(CodecError::malformed("selected object is external"));
    }
    let owned = properties
        .iter()
        .filter(|property| property.owner == record.object)
        .collect::<Vec<_>>();
    if matches!(
        super::restored_cardinality(record, &owned),
        crate::native::LinkArrayCardinality::Elements(_)
    ) {
        return Err(CodecError::malformed(
            "subelement selection on an array link is not transferred",
        ));
    }
    let target = record
        .prototype()
        .ok_or_else(|| CodecError::malformed("selected object is absent"))?;
    let mut shapes = properties
        .iter()
        .filter(|property| property.owner == target && property.name == "Shape");
    let property = shapes
        .next()
        .filter(|_| shapes.next().is_none())
        .ok_or_else(|| CodecError::malformed("selected object has no unique Shape property"))?;
    let mut payload = brep::stored_payload(ctx, property, entries)?
        .ok_or_else(|| CodecError::malformed("selected object has no stored shape"))?;
    let root = cadmpeg_brep::selection::restrict(ctx, &mut payload, record.linked_subelements())?;
    let payload = ShapePayloadRecord {
        id: crate::native::native_child_id("shape-payload", &record.object, "selection"),
        property: property.id.clone(),
        entry: String::new(),
        payload,
    };
    let bodies = brep::pipeline::append_selection(ctx, ir, &payload, &record.object, losses)?;
    if bodies.is_empty() {
        return Err(CodecError::malformed(
            "selected subelement produced no body",
        ));
    }
    Ok(Content { bodies, root })
}
