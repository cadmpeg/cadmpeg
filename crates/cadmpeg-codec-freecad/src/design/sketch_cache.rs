// SPDX-License-Identifier: Apache-2.0
//! Atomic projection of optional cached external sketch geometry.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::sketch_curve::{ReadEntity, ReadGeometry};
use super::{
    design_identity_text, external_geometry_metadata, external_link_indices,
    v11::sketches::StoredExternal, validate_external_geo_prefix, EXTERNAL_GEOMETRY_MISSING_FLAG,
    EXTERNAL_GEO_AXIS_COUNT,
};
use crate::native::{ObjectRecord, PropertyRecord};
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::{design::ids::SketchEntityId, report::loss::LossNote};
use std::collections::BTreeSet;

pub(super) struct CachedSketchGeometry {
    pub(super) entities: Vec<ReadEntity>,
    pub(super) externals: Vec<(SketchEntityId, StoredExternal)>,
    pub(super) matched_references: BTreeSet<usize>,
    pub(super) losses: Vec<LossNote>,
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    object: &ObjectRecord,
    external_geometry: &PropertyRecord,
    references: Option<&PropertyRecord>,
) -> Result<CachedSketchGeometry, CodecError> {
    let mut entities = Vec::new();
    let mut externals = Vec::new();
    let mut matched_references = BTreeSet::new();
    let mut losses = Vec::new();
    super::with_geometry_records(
        ctx,
        external_geometry,
        "external sketch geometry",
        |records| {
            validate_external_geo_prefix(&records, &external_geometry.id)?;
            if let Some(references) = references {
                if references.type_name != "App::PropertyLinkSubList" {
                    return Err(CodecError::malformed(format_args!(
                        "{} has runtime type {}, expected App::PropertyLinkSubList",
                        references.id, references.type_name
                    )));
                }
            }
            let link_indices = external_link_indices(references)?;
            for (external_index, node) in records
                .into_iter()
                .skip(EXTERNAL_GEO_AXIS_COUNT)
                .enumerate()
            {
                let geometry_index = external_index.checked_add(3).ok_or_else(|| {
                    CodecError::Malformed("sketch external geometry index overflows".into())
                })?;
                let (cache_reference, persisted_index, flags) =
                    external_geometry_metadata(node, geometry_index)?;
                let missing =
                    flags.is_some_and(|flags| flags & EXTERNAL_GEOMETRY_MISSING_FLAG != 0);
                let reference_index = match persisted_index {
                    Some(index) => references
                        .and_then(|property| property.links().get(index))
                        .and_then(Option::as_ref)
                        .and_then(|reference| reference.object())
                        .map(|_| index),
                    None => cache_reference
                        .as_deref()
                        .and_then(|reference| link_indices.get(reference)),
                };
                if reference_index.is_none()
                    && (persisted_index.is_some() || (!missing && cache_reference.is_some()))
                {
                    let selector = match persisted_index {
                        Some(index) => format!("RefIndex {index}"),
                        None => cache_reference.clone().unwrap_or_default(),
                    };
                    losses.push(crate::loss::FreecadLossCode::SketchExternalReferenceUnresolved.note(
                    format!("sketch {} cached external geometry {} reference {selector} has no unambiguous matching live link; cached geometry retained without a dependency",
                    object.name(), geometry_index)));
                }
                if let Some(reference_index) = reference_index {
                    matched_references.insert(reference_index);
                }
                let curve = super::read_sketch_geometry(node, geometry_index, &mut losses)?;
                let link = reference_index
                    .and_then(|index| references.and_then(|property| property.links().get(index)))
                    .and_then(Option::as_ref);
                let entity_id = SketchEntityId::mint(design_identity_text(
                    "sketch-entity",
                    object,
                    format_args!(":external:{external_index}"),
                ))
                .map_err(CodecError::malformed)?;
                externals.push((
                    entity_id.clone(),
                    StoredExternal {
                        flags: Some(flags.unwrap_or_default()),
                        link_property: references
                            .filter(|_| reference_index.is_some())
                            .map(|property| property.id.clone()),
                        link: link.and_then(|link| {
                            Some((link.object()?.to_owned(), link.subelements().to_vec()))
                        }),
                    },
                ));
                entities.push(ReadEntity {
                    id: entity_id,
                    planar: curve.planar(),
                    geometry: ReadGeometry::Curve(curve),
                    construction: true,
                    native_ref: Some(external_geometry.id.clone()),
                });
            }
            Ok(())
        },
    )?;
    Ok(CachedSketchGeometry {
        entities,
        externals,
        matched_references,
        losses,
    })
}
