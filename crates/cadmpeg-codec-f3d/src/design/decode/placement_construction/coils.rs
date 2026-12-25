// SPDX-License-Identifier: Apache-2.0
//! Bind compact coils to registered solved placement constructions.

use crate::container::ContainerScan;
use crate::design::decode::operands::entity_selections::parse_entity_selection_frame;
use crate::ids::{native_scope_matches, native_stream};
use crate::loss::F3dLossCode;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::coil::{
    DesignCoilPlacement, DesignCoilSelection, DesignCoilTransform,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::MaybeRecordedValue;
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

/// The placement a Coil scope binds: its support selection with the solved
/// frame, or, in the version-4, version-12 and version-16 forms, the solved
/// frame alone where the support selection frame carries no persistent identity.
#[derive(Debug)]
enum Bound {
    Placement(Box<DesignCoilPlacement>),
    Frame(DesignCoilTransform),
}

fn has_inferred_axis(placement: &DesignPlacementConstruction) -> bool {
    placement.fields.inferred_x_axis.value != 0 || placement.fields.inferred_z_axis.value != 0
}

/// Whether the inferred-axis bytes of `placement` leave its frame readable:
/// always in version 4, else where both are zero.
fn admits_inferred_axes(placement: &DesignPlacementConstruction) -> bool {
    placement.type_version == 4 || !has_inferred_axis(placement)
}

/// The assumption of a placed Coil scope whose support placement stores a
/// nonzero inferred-axis byte.
fn inferred_axis_loss(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<LossNote> {
    if scope.kind() != DesignFeatureKind::CoilPrimitive
        || (scope.coil_placement().is_none() && scope.coil_transform().is_none())
    {
        return None;
    }
    let stream = native_stream(&scope.id)?;
    placements
        .iter()
        .any(|placement| {
            placement.type_version == 4
                && has_inferred_axis(placement)
                && native_stream(&placement.id) == Some(stream)
                && scope
                    .reference_members()
                    .values()
                    .any(|record_index| u64::from(*record_index) == placement.record_index)
        })
        .then(|| {
            F3dLossCode::CoilInferredAxisAssumed.note(format!(
                "CoilPrimitive {} takes the stored frame of a support placement whose inferred-axis bytes are nonzero (DR-813).",
                scope.id
            ))
        })
}

fn resolved_placement(
    bytes: &[u8],
    scope: &DesignParameterScope,
    headers: &[DesignRecordHeader],
    placements: &[DesignPlacementConstruction],
) -> Option<Bound> {
    if scope.kind() != DesignFeatureKind::CoilPrimitive
        || scope.coil_placement().is_some()
        || scope.coil_transform().is_some()
    {
        return None;
    }
    let references = scope.reference_members().len();
    // Each candidate is the ordinal of the support selection, the ordinal of
    // the placement construction, and the type version of that construction.
    let candidates: &[(usize, usize, u32)] = if scope.coil_has_short_compact_prologue() {
        &[(2, 3, 9), (0, 1, 16)]
    } else if matches!(scope.frame_length(), 426 | 1186) && references == 8 {
        &[(0, 1, 4)]
    } else if scope.frame_length() == 448 && scope.coil_has_ten_reference_target() {
        &[(0, 1, 4), (2, 3, 4)]
    } else if scope.frame_length() == 431 && references == 8 {
        &[(0, 1, 8)]
    } else if scope.frame_length() == 432 && references == 8 {
        &[(0, 1, 16)]
    } else if scope.frame_length() == 444 && references == 8 {
        &[(0, 1, 12)]
    } else if scope.frame_length() == 466 && scope.coil_has_ten_reference_target() {
        &[(0, 1, 12), (2, 3, 12)]
    } else {
        return None;
    };
    let stream = native_stream(&scope.id)?;
    let registered = |ordinal: usize| {
        let index = *scope.reference_members().values().nth(ordinal)?;
        let mut candidates = placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stream)
                && placement.record_index == u64::from(index)
        });
        let placement = candidates.next()?;
        candidates.next().is_none().then_some((index, placement))
    };
    let mut found = candidates
        .iter()
        .filter_map(|&(selection, placement, version)| {
            let (placement_index, placement) = registered(placement)?;
            let selection_index = *scope.reference_members().values().nth(selection)?;
            Some((selection_index, placement_index, placement, version))
        });
    let (selection_index, placement_index, placement, version) = found.next()?;
    if found.next().is_some()
        || placement.type_version != version
        || !admits_inferred_axes(placement)
    {
        return None;
    }
    let transform = super::checked_solved_frame(placement)?;
    if !transform.value.is_right_handed() {
        return None;
    }
    let mut candidates = headers.iter().filter(|header| {
        native_stream(&header.id) == Some(stream) && header.record_index == selection_index
    });
    let header = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let frame = matches!(version, 4 | 12 | 16).then_some(Bound::Frame(DesignCoilTransform {
        transform: transform.value,
        transform_offset: transform.offset,
    }));
    let Some(selection) = parse_entity_selection_frame(
        bytes,
        selection_index,
        header.byte_offset,
        header.class_tag.as_str(),
    ) else {
        return frame;
    };
    let (Ok(asset_id), Ok(context_id)) = (
        selection.asset_id.try_into(),
        selection.context_id.try_into(),
    ) else {
        return frame;
    };
    Some(Bound::Placement(Box::new(DesignCoilPlacement {
        selection_record_index: selection_index,
        selection_record_byte_offset: header.byte_offset,
        selection_class_tag: header.class_tag.clone(),
        selection: DesignCoilSelection::Persistent {
            asset_id,
            context_id,
            serialization_form: selection.serialization_form,
            identity_record_index: selection.identity_record_index,
            primary_identity: selection.primary_identity,
            secondary: selection.secondary.map(|identity| {
                crate::records::identity::DesignSecondaryIdentity {
                    identity: identity.identity.value,
                    curve_identity: identity.curve_identity.map(|value| value.value),
                }
            }),
        },
        transform_record_index: placement_index,
        transform_record_byte_offset: placement.byte_offset,
        transform_class_tag: placement.class_tag.clone(),
        explicit_transform: placement.fields.matrix.map(|_| transform),
    })))
}

/// The frame of a long Coil whose stored matrix lies in the
/// frame of a registered placement construction: the construction at
/// ordinal 3, or at ordinal 1 where the target group follows the other
/// references.
fn supported_long_frame(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<SketchPlacementMatrix> {
    let local = scope.coil_transform()?;
    if scope.kind() != DesignFeatureKind::CoilPrimitive
        || !matches!(scope.reference_members().len(), 8 | 10)
        || scope.coil_placement().is_some()
    {
        return None;
    }
    let stream = native_stream(&scope.id)?;
    let mut found = [3usize, 1].into_iter().filter_map(|ordinal| {
        let index = *scope.reference_members().values().nth(ordinal)?;
        let mut candidates = placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stream)
                && placement.record_index == u64::from(index)
        });
        let placement = candidates.next()?;
        candidates.next().is_none().then_some(placement)
    });
    let placement = found.next()?;
    if found.next().is_some() || !admits_inferred_axes(placement) {
        return None;
    }
    let support = super::checked_solved_frame(placement)?.value.rows();
    let local = local.transform.rows();
    let rows: [[f64; 4]; 4] = std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            (0..4)
                .map(|inner| support[row][inner] * local[inner][column])
                .sum()
        })
    });
    SketchPlacementMatrix::try_from(rows).ok()
}

/// Compose the matrix that a Coil scope stores with the frame of its support
/// placement. A scope that stores a matrix and an extent word loses the matrix
/// where that frame does not read: the matrix alone does not place the Coil.
fn place_stored_matrix(
    scope: &mut DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) {
    let placed = supported_long_frame(scope, placements);
    let DesignScopePayloadMut::CoilPrimitive(Some(coil)) = scope.payload_mut() else {
        return;
    };
    if let Some(placed) = placed {
        if let Some(frame) = coil.transform.as_mut() {
            frame.transform = placed;
        }
    } else if matches!(coil.extent, Some(MaybeRecordedValue::Located(_))) {
        coil.transform = None;
    }
}

pub(crate) fn bind(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    placements: &[DesignPlacementConstruction],
) -> Result<Vec<LossNote>, CodecError> {
    for scope in scopes.iter_mut() {
        place_stored_matrix(scope, placements);
        if scope.kind() != DesignFeatureKind::CoilPrimitive
            || scope.coil_placement().is_some()
            || scope.coil_transform().is_some()
        {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan
            .entries
            .iter()
            .find(|entry| native_scope_matches(stream, &entry.name))
        else {
            continue;
        };
        let placement =
            resolved_placement(scan.entry_bytes(&entry.name)?, scope, headers, placements);
        let Some(placement) = placement else { continue };
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            let coil = slot.get_or_insert_with(Default::default);
            match placement {
                Bound::Placement(placement) => coil.placement = Some(*placement),
                Bound::Frame(frame) => coil.transform = Some(frame),
            }
        }
    }
    Ok(scopes
        .iter()
        .filter_map(|scope| inferred_axis_loss(scope, placements))
        .collect())
}

#[cfg(test)]
mod tests;
