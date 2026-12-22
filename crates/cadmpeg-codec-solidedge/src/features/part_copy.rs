// SPDX-License-Identifier: Apache-2.0
//! Part-copy features (`docs/formats/solidedge.md` §6.6), projected as stored
//! bodies that link to an external document.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::DefinitionRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::{feature_id, function_span, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &crate::container::DocStreams<'_, '_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<std::collections::BTreeMap<_, _>>();
    for entry in listed {
        if entry.kind != Kind::Function(Some("JMPartCopyFunction".to_owned())) {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let reference = |offset: usize| {
            let id = View::u32_le_at(object.bytes, end.checked_add(offset)?)?;
            cluster.object(id)
        };
        let Some(source) = reference(crate::layout::part_copy::SOURCE) else {
            continue;
        };
        if types.class_name(source.form, source.flags) != Some("CLSID_JMPartReference") {
            continue;
        }
        let Some(feature) = feature_indices
            .get(&feature_id(entry.object))
            .and_then(|&i| ir.design.features.get_mut(i))
        else {
            continue;
        };
        let mut native_options = BTreeMap::new();
        let mut scales = Vec::new();
        let site = View::u32_le_at(source.bytes, crate::layout::part_reference::SITE)
            .and_then(|id| cluster.object(id))
            .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_JSite"));
        let path = site
            .and_then(|o| snapshot.stream(&crate::assembly::site_stream(o.id)))
            .and_then(|entry| snapshot.open(ctx, entry).ok())
            .and_then(|view| crate::assembly::link_path(view.window()));
        let document = if let (Some(site), Some(path)) = (site, path) {
            let definition = crate::assembly::site_definition(site.id);
            if !ir
                .model
                .product_definitions
                .iter()
                .any(|d| d.id == definition)
            {
                ctx.charge_entities(1, "project Solid Edge referenced document")?;
                ir.model.product_definitions.push(ProductDefinition::new(
                    definition.clone(),
                    Storage::External(ExternalDocument {
                        path: Some(path),
                        ..ExternalDocument::default()
                    }),
                ));
            }
            Some(DefinitionRef {
                definition,
                configuration: None,
            })
        } else {
            None
        };
        let mut unread = vec![
            "source selection",
            "placement",
            "associativity",
            "link health",
            "mirror controls",
        ];
        if document.is_none() {
            unread.push("external document");
        }
        for (offset, name) in [
            (crate::layout::part_copy::DOUBLE_1, "copy_scale_x"),
            (crate::layout::part_copy::DOUBLE_2, "copy_scale_y"),
            (crate::layout::part_copy::DOUBLE_3, "copy_scale_z"),
            (crate::layout::part_copy::DOUBLE_4, "copy_double_4"),
        ] {
            let value = reference(offset)
                .filter(|o| types.class_name(o.form, o.flags) == Some("Double Value Object"))
                .and_then(|o| View::f64_le_at(o.bytes, crate::layout::double_value::VALUE))
                .and_then(FiniteReal::new);
            if value.is_none() {
                unread.push(name);
            }
            if let (Some(key), Some(value)) = (
                CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name),
                value,
            ) {
                if offset != crate::layout::part_copy::DOUBLE_4 {
                    scales.push(value);
                }
                native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
            }
        }
        let scale = if scales.len() == 3 && scales[0] == scales[1] && scales[1] == scales[2] {
            cadmpeg_ir::scalar::PositiveReal::new(scales[0].get())
        } else {
            None
        };
        feature.definition.operation = FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Linked(Box::new(Link {
                source: None,
                document,
                transform: None,
                scale,
                associative: None,
                state: None,
                native_ref: None,
            })),
            native_options,
            source_settings: BTreeMap::new(),
        };
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        losses.push(SolidEdgeLossCode::FeaturePartCopyAssumed.note("part copy is read as a linked stored body; the first three double slots are assumed to be x, y and z scale factors; equal positive factors state uniform scale"));
        losses.push(
            SolidEdgeLossCode::FeaturePartCopyUnread
                .note(format!("part-copy operands unread: {}", unread.join(", "))),
        );
    }
    for entry in listed {
        if entry.kind != Kind::Function(Some("JMPartCopyFunction".to_owned())) {
            continue;
        }
        if let Some(feature) = feature_indices
            .get(&feature_id(entry.object))
            .and_then(|&i| ir.design.features.get_mut(i))
            .filter(|f| matches!(f.definition.operation, FeatureOperation::Native { .. }))
        {
            feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            losses.push(SolidEdgeLossCode::FeatureKindUnknown.note("part-copy first source slot does not name a readable CLSID_JMPartReference; the operation stays native"));
        }
    }
    Ok(())
}

pub(crate) fn resolve_bodies(
    ctx: &DecodeContext<'_>,
    snapshot: &crate::container::DocStreams<'_, '_>,
    keys: &BTreeMap<u32, cadmpeg_ir::ids::BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let entries = match snapshot
        .stream(crate::parts_lite::STREAM)
        .map(|entry| snapshot.open(ctx, entry))
    {
        Some(Ok(view)) => crate::parts_lite::entries(view.window()),
        Some(Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        Some(Err(_)) | None => BTreeMap::new(),
    };
    let design_bodies = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| definition.bodies.as_slice())
        .unwrap_or_default();
    let single_feature = ir
        .design
        .features
        .iter()
        .filter(|feature| !feature.definition.operation.cannot_change_state())
        .count()
        == 1;
    // The model holds each body in its final state only.
    let last_change = ir.design.features.iter().rposition(|feature| {
        !feature.definition.operation.cannot_change_state()
            && !matches!(
                feature.definition.operation,
                FeatureOperation::Stored {
                    origin: StoredOrigin::Linked(_),
                    ..
                }
            )
    });
    let mut names = BTreeMap::new();
    for feature in &ir.design.features {
        if let Some(name) = &feature.name {
            *names.entry(name.as_str()).or_insert(0_usize) += 1;
        }
    }
    let resolved = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(position, feature)| {
            if last_change.is_some_and(|change| change > position) {
                return None;
            }
            let named = feature
                .name
                .as_deref()
                .filter(|name| names.get(name) == Some(&1));
            let links = entries
                .iter()
                .filter(|(_, entry)| Some(entry.creator.as_str()) == named)
                .collect::<Vec<_>>();
            if let [(identifier, _)] = links.as_slice() {
                keys.get(*identifier)
                    .filter(|body| design_bodies.contains(body))
                    .cloned()
            } else if links.is_empty() && single_feature && design_bodies.len() == 1 {
                design_bodies
                    .first()
                    .filter(|body| keys.values().any(|key| key == *body))
                    .cloned()
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (feature, body) in ir.design.features.iter_mut().zip(resolved) {
        if let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            ..
        } = &mut feature.definition.operation
        {
            *bodies = body.map(|body| vec![body]);
            if bodies.is_none() {
                losses.push(SolidEdgeLossCode::FeaturePartCopyUnread.note(
                    "part-copy result body is unresolved: a later feature can change it, or it has no unique creator link and is not the sole feature's body"));
            }
        }
    }
    Ok(())
}
