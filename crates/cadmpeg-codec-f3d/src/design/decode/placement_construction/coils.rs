// SPDX-License-Identifier: Apache-2.0
//! Bind compact coils to registered solved placement constructions.

use crate::container::ContainerScan;
use crate::design::decode::operands::entity_selections::parse_entity_selection_frame;
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::{native_scope_matches, native_stream};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::coil::{
    DesignCoilPlacement, DesignCoilSelection, DesignCoilTransform,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::MaybeRecordedValue;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

/// The placement a Coil scope binds: its support selection with the solved
/// frame, or, in the version-4, version-12 and version-16 forms, the solved
/// frame alone where the support selection frame carries no persistent identity.
#[derive(Debug)]
enum Bound {
    Placement(Box<DesignCoilPlacement>),
    Frame(DesignCoilTransform),
}

/// Whether the inferred-axis bytes of `placement` leave its frame readable:
/// always in version 4, else where both are zero.
fn admits_inferred_axes(placement: &DesignPlacementConstruction) -> bool {
    placement.type_version == 4 || !super::has_inferred_axis(placement)
}

fn inferred_axis_loss(
    scope: &DesignParameterScope,
    support: &DesignPlacementConstruction,
) -> Option<LossNote> {
    super::has_inferred_axis(support).then(|| {
        F3dLossCode::CoilInferredAxisAssumed.note(format!(
            "CoilPrimitive {} takes the stored frame of a support placement whose inferred-axis bytes are nonzero (DR-813).",
            scope.id
        ))
    })
}

fn resolved_placement<'a>(
    bytes: &[u8],
    scope: &DesignParameterScope,
    headers: &[DesignRecordHeader],
    placements: &'a [DesignPlacementConstruction],
) -> Option<(Bound, &'a DesignPlacementConstruction)> {
    if scope.kind() != DesignFeatureKind::CoilPrimitive
        || scope.coil_placement().is_some()
        || scope.coil_transform().is_some()
    {
        return None;
    }
    let references = scope.reference_members().len();
    let prefixed_length = scope.coil_prefixed_frame_length()?;
    let candidates: &[(usize, usize, u32)] = if scope.coil_has_short_compact_prologue() {
        &[(2, 3, 9), (0, 1, 16)]
    } else if matches!(prefixed_length, 426 | 427 | 437 | 1186) && references == 8 {
        &[(0, 1, 4)]
    } else if prefixed_length == 448 && scope.coil_has_ten_reference_target() {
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
        Some((index, super::sole_record(scope, index, placements)?))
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
    let header = sole(headers.iter().filter(|header| {
        native_stream(&header.id) == Some(stream) && header.record_index == selection_index
    }))?;
    let frame = matches!(version, 4 | 12 | 16).then_some((
        Bound::Frame(DesignCoilTransform {
            transform: transform.value,
            transform_offset: transform.offset,
        }),
        placement,
    ));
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
    let bound = Bound::Placement(Box::new(DesignCoilPlacement {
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
                cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                    identity: identity.identity.value,
                    curve_identity: identity.curve_identity.map(|value| value.value),
                }
            }),
        },
        transform_record_index: placement_index,
        transform_record_byte_offset: placement.byte_offset,
        transform_class_tag: placement.class_tag.clone(),
        explicit_transform: placement.fields.matrix.map(|_| transform),
    }));
    Some((bound, placement))
}

enum LongSupport<'a> {
    Placed(SketchPlacementMatrix, &'a DesignPlacementConstruction),
    Refused,
    Absent,
}

enum PlacedLongMatrix<'a> {
    Placed(&'a DesignPlacementConstruction),
    SupportRefused,
    None,
}

fn resolve_long_support<'a>(
    scope: &DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> LongSupport<'a> {
    let Some(local) = scope.coil_transform() else {
        return LongSupport::Absent;
    };
    if scope.kind() != DesignFeatureKind::CoilPrimitive
        || !matches!(scope.reference_members().len(), 8 | 10)
        || scope.coil_placement().is_some()
    {
        return LongSupport::Absent;
    }
    let mut candidates = [3usize, 1].into_iter().filter_map(|ordinal| {
        let index = *scope.reference_members().values().nth(ordinal)?;
        super::sole_record(scope, index, placements)
    });
    let Some(placement) = candidates.next() else {
        return LongSupport::Absent;
    };
    if candidates.next().is_some() || !admits_inferred_axes(placement) {
        return LongSupport::Refused;
    }
    let Some(support) = super::checked_solved_frame(placement)
        .and_then(|frame| Transform::from_matrix(frame.value.rows()))
    else {
        return LongSupport::Refused;
    };
    let Some(local) = Transform::from_matrix(local.transform.rows()) else {
        return LongSupport::Refused;
    };
    let Some(placed) = support
        .compose(local)
        .ok()
        .and_then(|composed| SketchPlacementMatrix::try_from(composed.rows()).ok())
        .filter(SketchPlacementMatrix::is_right_handed)
    else {
        return LongSupport::Refused;
    };
    LongSupport::Placed(placed, placement)
}

#[cfg(test)]
fn supported_long_frame<'a>(
    scope: &DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> Option<(SketchPlacementMatrix, &'a DesignPlacementConstruction)> {
    match resolve_long_support(scope, placements) {
        LongSupport::Placed(placed, support) => Some((placed, support)),
        LongSupport::Refused | LongSupport::Absent => None,
    }
}

fn place_stored_matrix_outcome<'a>(
    scope: &mut DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> PlacedLongMatrix<'a> {
    let resolved = resolve_long_support(scope, placements);
    let DesignScopePayloadMut::CoilPrimitive(Some(coil)) = scope.payload_mut() else {
        return PlacedLongMatrix::None;
    };
    match resolved {
        LongSupport::Placed(placed, support) => {
            if let Some(frame) = coil.transform.as_mut() {
                frame.transform = placed;
                return PlacedLongMatrix::Placed(support);
            }
            PlacedLongMatrix::None
        }
        LongSupport::Refused => {
            if matches!(coil.extent, Some(MaybeRecordedValue::Located(_))) {
                coil.transform = None;
                return PlacedLongMatrix::None;
            }
            PlacedLongMatrix::SupportRefused
        }
        LongSupport::Absent => {
            if matches!(coil.extent, Some(MaybeRecordedValue::Located(_))) {
                coil.transform = None;
            }
            PlacedLongMatrix::None
        }
    }
}

#[cfg(test)]
fn place_stored_matrix<'a>(
    scope: &mut DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> Option<&'a DesignPlacementConstruction> {
    match place_stored_matrix_outcome(scope, placements) {
        PlacedLongMatrix::Placed(support) => Some(support),
        PlacedLongMatrix::SupportRefused | PlacedLongMatrix::None => None,
    }
}

pub(crate) fn bind(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    placements: &[DesignPlacementConstruction],
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    for scope in scopes.iter_mut() {
        match place_stored_matrix_outcome(scope, placements) {
            PlacedLongMatrix::Placed(support) => {
                losses.extend(inferred_axis_loss(scope, support));
            }
            PlacedLongMatrix::SupportRefused => {
                losses.push(F3dLossCode::CoilSupportRefusedAssumed.note(format!(
                    "CoilPrimitive {} keeps its local matrix because its support placement was refused.",
                    scope.id
                )));
            }
            PlacedLongMatrix::None => {}
        }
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
        let Some((placement, support)) = placement else {
            continue;
        };
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            let coil = slot.get_or_insert_with(Default::default);
            match placement {
                Bound::Placement(placement) => coil.placement = Some(*placement),
                Bound::Frame(frame) => coil.transform = Some(frame),
            }
            losses.extend(inferred_axis_loss(scope, support));
        }
    }
    Ok(losses)
}

#[cfg(test)]
mod tests;
