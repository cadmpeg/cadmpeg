// SPDX-License-Identifier: Apache-2.0
//! Part-copy features (`docs/formats/solidedge.md` §6.6), projected as stored
//! bodies that link to an external document.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::DefinitionRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::{feature_id, feature_indices, function_span, Kind, Listed};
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
    let feature_indices = feature_indices(&ir.design.features);
    let mut known_definitions: std::collections::BTreeSet<_> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    let mut native_fallbacks = 0_usize;
    for entry in listed {
        if entry.kind != Kind::Function(Some("JMPartCopyFunction".to_owned())) {
            continue;
        }
        let Some(feature) = feature_indices
            .get(&feature_id(entry.object))
            .and_then(|&i| ir.design.features.get_mut(i))
        else {
            continue;
        };
        let source_and_object = cluster.object(entry.object).and_then(|object| {
            let (_, end) = function_span(&object)?;
            let source_id = View::u32_le_at(
                object.bytes,
                end.checked_add(crate::layout::part_copy::SOURCE)?,
            )?;
            let source = cluster.object(source_id)?;
            (types.class_name(source.form, source.flags) == Some("CLSID_JMPartReference"))
                .then_some((object, end, source))
        });
        let Some((object, end, source)) = source_and_object else {
            if matches!(
                feature.definition.operation,
                FeatureOperation::Native { .. }
            ) {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                native_fallbacks += 1;
            }
            continue;
        };
        let reference = |offset: usize| {
            let id = View::u32_le_at(object.bytes, end.checked_add(offset)?)?;
            cluster.object(id)
        };
        let mut native_options = BTreeMap::new();
        let mut scales = Vec::new();
        let site = View::u32_le_at(source.bytes, crate::layout::part_reference::SITE)
            .and_then(|id| cluster.object(id))
            .filter(|o| {
                types
                    .class_name(o.form, o.flags)
                    .is_some_and(|name| crate::assembly::SITE_CLASSES.contains(&name))
            });
        let path = site
            .and_then(|o| snapshot.stream(&crate::assembly::site_stream(o.id)))
            .and_then(|entry| snapshot.open(ctx, entry).ok())
            .and_then(|view| crate::assembly::link_path(view.window()));
        let document = if let (Some(site), Some(found)) = (site, path) {
            let definition = crate::assembly::site_definition(site.id);
            if known_definitions.insert(definition.clone()) {
                if found.short_assumed {
                    losses.push(crate::assembly::short_path_loss(site.id));
                }
                ctx.charge_entities(1, "project Solid Edge referenced document")?;
                ir.model.product_definitions.push(ProductDefinition::new(
                    definition.clone(),
                    Storage::External(ExternalDocument {
                        path: Some(found.path),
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
    for _ in 0..native_fallbacks {
        losses.push(SolidEdgeLossCode::FeatureKindUnknown.note("part-copy first source slot does not name a readable CLSID_JMPartReference; the operation stays native"));
    }
    Ok(())
}

/// State the result body of an unsuppressed part copy that is the only feature
/// that can change a body, when the document has one design body and the
/// timeline is built to its end.
pub(crate) fn resolve_bodies(designed: &[BodyId], ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root());
    let sole_body = match root.map(|definition| definition.bodies.as_slice()) {
        Some([body]) if designed.contains(body) => Some(body.clone()),
        _ => None,
    };
    let built = ir.design.containers.iter().all(|container| {
        !matches!(container, Container::Ordered { rollback, .. } if *rollback != Some(Rollback::End))
    });
    let mut changing = ir
        .design
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            feature.suppressed != Some(Dimension::Literal(true))
                && !feature.definition.operation.cannot_change_state()
        });
    let sole_feature = match (changing.next(), changing.next()) {
        (Some((position, _)), None) => Some(position),
        _ => None,
    };
    for (position, feature) in ir.design.features.iter_mut().enumerate() {
        let active = feature.suppressed == Some(Dimension::Literal(false));
        if let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            ..
        } = &mut feature.definition.operation
        {
            *bodies = sole_body
                .clone()
                .filter(|_| built && active && sole_feature == Some(position))
                .map(|body| vec![body]);
            if bodies.is_none() {
                losses.push(SolidEdgeLossCode::FeaturePartCopyUnread.note(
                    "part-copy result body is unresolved: the copy is not built, another feature can change a body, or the document does not store one design body",
                ));
            }
        }
    }
}
