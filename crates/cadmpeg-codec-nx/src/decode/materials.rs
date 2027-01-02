// SPDX-License-Identifier: Apache-2.0
//! The materials of the part and the bodies that have them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, MassPropertiesId, PhysicalMaterialId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::current_bodies::{material_streams, MaterialStreams};
use super::selection::{bodies_of_streams, body_stream_offsets};
use crate::container::{Container, EntryContent};
use crate::ids::IdScope;
use crate::loss::NxLossCode;
use crate::om::materials::{declares_materials, materials, Materials};
use crate::om::model_objects::{scan_om_sections, ModelObjectTable};
use crate::parasolid::{body_stream_index, Stream};

/// The name of the attribute with the library file of a material.
const LIBRARY: &str = "library";

/// The materials of a part, and the body streams that have them.
#[derive(Debug)]
pub(super) struct PartMaterials {
    stated: Materials,
    streams: MaterialStreams,
}

/// Reads the materials of the one section that declares them. Of two or more
/// such sections, none reads.
pub(super) fn part_materials(
    container: &Container<'_>,
    streams: &[Stream],
) -> Result<Option<PartMaterials>, CodecError> {
    let sections = container.om_sections()?;
    let mut candidates = sections.iter().filter(|(entry, section)| {
        entry.content() == EntryContent::PartPayload && declares_materials(&section.types)
    });
    let Some((entry, section)) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() {
        return Ok(Some(PartMaterials {
            stated: Materials::default(),
            streams: MaterialStreams::default(),
        }));
    }
    let Some((start, payload)) = entry.payload_in(&container.data) else {
        return Ok(None);
    };
    let place = crate::om::checked_relocate(start, section.offset);
    let table = scan_om_sections(payload, start)
        .into_iter()
        .find(|span| Some(span.file_offset) == place)
        .and_then(ModelObjectTable::parse);
    let stated = materials(table.as_ref(), &section.types);
    let bodies = stated
        .read
        .iter()
        .map(|material| material.bodies.clone())
        .collect::<Vec<_>>();
    let offsets = body_stream_offsets(start, streams).unwrap_or_default();
    let streams = material_streams(
        container.bounded_entry_tail(start).unwrap_or_default(),
        &offsets,
        &bodies,
        |place| Some(table.as_ref()?.object(place)?.0),
    );
    Ok(Some(PartMaterials { stated, streams }))
}

/// States the materials, and gives each emitted body its material.
pub(super) fn attach_materials(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    found: &PartMaterials,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let PartMaterials { stated, streams } = found;
    if !stated.complete || stated.unread != 0 {
        losses.push(NxLossCode::MaterialNotTransferred.note(format!(
            "{} NX material record(s) do not read{}; their materials are not transferred.",
            stated.unread,
            if stated.complete {
                ""
            } else {
                ", and the list of the records does not read to its end"
            }
        )));
    }
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let emitted = bodies_of_streams(ir, &streams.by_stream.keys().copied().collect())
        .iter()
        .filter_map(body_stream_index)
        .collect::<BTreeSet<_>>();
    let mut by_material = BTreeMap::<usize, BTreeSet<usize>>::new();
    let mut unresolved = streams.unresolved;
    for (stream, found) in &streams.by_stream {
        if emitted.contains(stream) {
            by_material
                .entry(found.material)
                .or_default()
                .insert(*stream);
        } else {
            unresolved = unresolved
                .checked_add(found.bodies)
                .ok_or_else(|| CodecError::malformed("NX material links exceed the count range"))?;
        }
    }
    if unresolved != 0 {
        losses.push(NxLossCode::MaterialBodyUnresolved.note(format!(
            "{unresolved} link(s) from an NX material lead to no emitted body of its own; these bodies have no material."
        )));
    }
    for (index, material) in stated.read.iter().enumerate() {
        ctx.charge_entities(1, "NX material")?;
        let texts = [&material.name, &material.library];
        let text_len = texts.into_iter().flatten().map(String::len);
        ctx.retain_bytes(u64_from_index(text_len.sum()), "NX material texts")?;
        let scope = IdScope::native(cadmpeg_ir::identity_component!("material"));
        let id: PhysicalMaterialId = scope.id(
            &cadmpeg_ir::identity_component!("physical-material"),
            material.source_offset,
        );
        annotations.note(&id, &stream, material.source_offset, Some("PHYS_MATERIAL"));
        annotations.exactness(&id, Exactness::ByteExact);
        annotations.derived(&id, "id")?;
        if let Some(library) = &material.library {
            ctx.charge_entities(1, "NX material library")?;
            let attribute: AttributeId = scope.id(
                &cadmpeg_ir::identity_component!("library"),
                material.source_offset,
            );
            annotations.note(
                &attribute,
                &stream,
                material.source_offset,
                Some("PHYS_MATERIAL"),
            );
            annotations.exactness(&attribute, Exactness::ByteExact);
            annotations.derived(&attribute, "target")?;
            annotations.derived(&attribute, "name")?;
            ir.model.attributes.push(SourceAttribute {
                values: vec![Some(AttributeValue::String(library.clone()))],
                ..SourceAttribute::new(
                    attribute,
                    AttributeTarget::Record {
                        arena: nonblank_literal!("physical_materials"),
                        id: id.clone().into(),
                    }
                    .into(),
                    LIBRARY.to_owned(),
                )
            });
        }
        ir.model.physical_materials.push(PhysicalMaterial {
            name: material.name.clone(),
            ..PhysicalMaterial::new(id.clone())
        });
        let own = by_material.remove(&index).unwrap_or_default();
        if own.is_empty() {
            continue;
        }
        for body in bodies_of_streams(ir, &own) {
            ctx.charge_entities(1, "NX material of a body")?;
            let mass: MassPropertiesId = body_stream_index(&body)
                .zip(body.as_str().split_once('#'))
                .and_then(|(stream, (_, key))| {
                    scope.try_id(
                        &cadmpeg_ir::identity_component!("mass-properties"),
                        format!("s{stream}-{key}"),
                    )
                })
                .ok_or_else(|| CodecError::malformed("NX body id is not identity key text"))?;
            annotations.note(
                &mass,
                &stream,
                material.source_offset,
                Some("PHYS_MATERIAL"),
            );
            annotations.exactness(&mass, Exactness::Derived);
            ir.model.mass_properties.push(MassProperties {
                material: Some(id.clone()),
                ..MassProperties::new(mass, InstanceTarget::new(PhysicsTarget::Body { body }))
            });
        }
    }
    if !stated.read.is_empty() {
        losses.push(NxLossCode::MaterialValuesNotTransferred.note(format!(
            "The values of {} NX material(s), such as the density, are not transferred.",
            stated.read.len()
        )));
    }
    ir.model
        .physical_materials
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model
        .mass_properties
        .sort_by(|left, right| left.id.cmp(&right.id));
    Ok(())
}
