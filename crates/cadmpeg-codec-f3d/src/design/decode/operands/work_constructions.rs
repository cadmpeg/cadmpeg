// SPDX-License-Identifier: Apache-2.0
//! Work point, hole location, work plane, and vertex recipe bindings.

use super::entity_selections::{
    parse_entity_selection_frame, parse_work_point_sketch_point_frame, WorkPointSketchPointFrame,
};
use super::recipe_operands::parse_vertex_recipe;
use crate::container::ContainerScan;
use crate::design::decode::placement_construction::work_planes::{
    has_operand, solved_frame, unique_placement, ANGLE_REF_TYPE, TANGENT_REF_TYPE,
    THREE_POINT_REF_TYPE,
};
use crate::design::decode::record::{recover, DesignRecord};
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::hole::DesignHoleConstruction;
use crate::records::feature::scope::{
    DesignParameterScope, DesignScopePayloadMut, DesignWorkPlaneTransform,
};
use crate::records::feature::work_axes::DesignWorkAxisSketchPoint;
use crate::records::feature::work_geometry::{
    DesignWorkPlaneConstruction, DesignWorkPointInputCarrier, DesignWorkPointOriginPlaneSelection,
    DesignWorkPointOriginPlaneSelectionDraft, DesignWorkPointPlaneSelection, DesignWorkPointRule,
    DesignWorkPointSketchPointSelection,
};
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::placement_construction::{DesignPlacementConstruction, PlacementReference};
use crate::records::recipes::ConstructionRecipe;
use crate::records::sketch_geometry::SketchPoint;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;
use std::collections::{BTreeSet, HashMap};

/// Read-only decoded tables consulted while binding `WorkPoint` input carriers.
#[derive(Clone, Copy)]
pub(crate) struct WorkPointCarrierInputs<'a> {
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) edge_operands: &'a [DesignEdgeOperand],
    pub(crate) sketch_points: &'a [SketchPoint],
    pub(crate) types: &'a [crate::records::entity_header::SegmentType],
}

/// Bind each `WorkPoint` input to its exact edge, vertex, `WorkPlane`, or origin-plane carrier.
pub(crate) fn bind_work_point_input_carriers(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    inputs: WorkPointCarrierInputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let WorkPointCarrierInputs {
        headers,
        recipes,
        edge_operands,
        sketch_points,
        types,
    } = inputs;
    let mut header_index = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        let key = (stream, header.record_index);
        header_index.insert(key, header);
    }
    let mut work_planes: HashMap<String, HashMap<u32, u32>> = HashMap::new();
    for scope in scopes.iter().filter(|scope| {
        scope.kind() == crate::records::feature::scope::DesignFeatureKind::WorkPlane
    }) {
        let (Some(stream), Some(preceding_index)) =
            (native_stream(&scope.id), scope.record_index.checked_sub(1))
        else {
            continue;
        };
        work_planes
            .entry(stream.to_owned())
            .or_default()
            .insert(preceding_index, scope.record_index);
    }
    for scope in scopes.iter_mut().filter(|scope| {
        scope.kind() == crate::records::feature::scope::DesignFeatureKind::WorkPoint
    }) {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let scope_record_index = scope.record_index;
        let scope_byte_offset = scope.byte_offset();
        let Some(construction) = scope.work_point_construction_mut() else {
            continue;
        };
        let mut inputs = construction.rule.inputs().to_vec();
        for input in &mut inputs {
            let input_index = input.record_index();
            let input_header = header_index.get(&(stream.as_str(), input_index)).copied();
            let input_record = || {
                let record = DesignRecord::entity(&entry.name, input_index);
                input_header
                    .and_then(|header| usize::try_from(header.byte_offset).ok())
                    .map_or(record, |offset| record.at(offset))
            };
            let bind_input = (|| -> Result<(), CodecError> {
                let mut edge_matches = edge_operands.iter().filter(|operand| {
                    native_stream(&operand.id) == Some(stream.as_str())
                        && operand.scope_record_index == scope_record_index
                        && operand.record_index() == input_index
                });
                let edge_match = edge_matches.next();
                if let Some(operand) = edge_match.filter(|_| edge_matches.next().is_none()) {
                    input
                        .try_set_carrier(Some(Box::new(DesignWorkPointInputCarrier::EdgeRecipe {
                            operand_id: operand.id.clone(),
                        })))
                        .map_err(CodecError::Malformed)?;
                    return Ok(());
                }
                let Some(header) = input_header else {
                    return Ok(());
                };
                if let Some(recipe) = parse_vertex_recipe(bytes, &records, &stream, header, recipes)
                {
                    input
                        .try_set_carrier(Some(Box::new(
                            DesignWorkPointInputCarrier::VertexRecipe { recipe },
                        )))
                        .map_err(CodecError::Malformed)?;
                    return Ok(());
                }
                if let Some(frame) =
                    parse_work_point_sketch_point_frame(bytes, input_index, header.byte_offset)
                {
                    if let Some(selection) = resolve_sketch_point_selection(
                        frame,
                        header,
                        input_index,
                        &stream,
                        sketch_points,
                    )? {
                        input
                            .try_set_carrier(Some(Box::new(
                                DesignWorkPointInputCarrier::SketchPoint { selection },
                            )))
                            .map_err(CodecError::Malformed)?;
                    }
                    return Ok(());
                }
                let Some(selection) = parse_entity_selection_frame(
                    bytes,
                    input_index,
                    header.byte_offset,
                    header.class_tag.as_str(),
                ) else {
                    return Ok(());
                };
                if selection.secondary.is_some() {
                    return Ok(());
                }
                let origin_plane = crate::design::decode::meta::sole_origin(types, &stream)
                    .get(&selection.primary_identity)
                    .copied()
                    .and_then(|entity| match entity {
                        crate::design::decode::meta::OriginEntity::Plane(plane) => {
                            u8::try_from(plane).ok()
                        }
                        crate::design::decode::meta::OriginEntity::Axis(_) => None,
                    });
                let work_plane_scope_record_index = u32::try_from(selection.primary_identity)
                    .ok()
                    .and_then(|primary_identity| {
                        work_planes
                            .get(stream.as_str())
                            .and_then(|indices| indices.get(&primary_identity))
                            .copied()
                    });
                let (Ok(asset_id), Ok(context_id)) = (
                    crate::records::mesh::DesignRelaxedGuidText::try_from(selection.asset_id),
                    crate::records::mesh::DesignRelaxedGuidText::try_from(selection.context_id),
                ) else {
                    return Ok(());
                };
                if let Some(work_plane_scope_record_index) = work_plane_scope_record_index {
                    input
                        .try_set_carrier(Some(Box::new(DesignWorkPointInputCarrier::WorkPlane {
                            selection: DesignWorkPointPlaneSelection::try_new(
                                input_index,
                                crate::records::feature::work_geometry::DesignWorkPointPlaneSelectionDraft {
                                    class_tag: header.class_tag.clone(),
                                    asset_id,
                                    asset_id_offset: selection.asset_id_offset,
                                    context_id,
                                    context_id_offset: selection.context_id_offset,
                                    serialization_form: selection.serialization_form,
                                    identity_record_index: selection.identity_record_index,
                                    identity_record_offset: selection.identity_record_offset,
                                    primary_identity: selection.primary_identity,
                                    primary_identity_offset: selection.primary_identity_offset,
                                    work_plane_scope_record_index,
                                    next_record_index: selection.next_record_index,
                                    next_byte_offset: selection.next_byte_offset,
                                },
                            )
                            .map_err(CodecError::Malformed)?,
                        })))
                        .map_err(CodecError::Malformed)?;
                } else if let Some(plane) = origin_plane {
                    input
                        .try_set_carrier(Some(Box::new(DesignWorkPointInputCarrier::OriginPlane {
                            selection: DesignWorkPointOriginPlaneSelection::try_new(
                                input_index,
                                DesignWorkPointOriginPlaneSelectionDraft {
                                    class_tag: header.class_tag.clone(),
                                    asset_id,
                                    asset_id_offset: selection.asset_id_offset,
                                    context_id,
                                    context_id_offset: selection.context_id_offset,
                                    serialization_form: selection.serialization_form,
                                    identity_record_index: selection.identity_record_index,
                                    identity_record_offset: selection.identity_record_offset,
                                    primary_identity: selection.primary_identity,
                                    primary_identity_offset: selection.primary_identity_offset,
                                    plane,
                                    next_record_index: selection.next_record_index,
                                    next_byte_offset: selection.next_byte_offset,
                                },
                            )
                            .map_err(CodecError::Malformed)?,
                        })))
                        .map_err(CodecError::Malformed)?;
                }
                Ok(())
            })();
            recover(
                bind_input,
                losses,
                Cause::Unreadable,
                input_record(),
                format_args!("WorkPoint input record {input_index} in {}", entry.name),
            )?;
        }
        let scope_record = DesignRecord::entity(&entry.name, scope_record_index);
        let scope_record = usize::try_from(scope_byte_offset)
            .ok()
            .map_or(scope_record, |offset| scope_record.at(offset));
        if let Some(rule) = recover(
            DesignWorkPointRule::from_serialized(construction.rule.reference_type(), inputs)
                .map_err(CodecError::Malformed),
            losses,
            Cause::Unreadable,
            scope_record,
            format_args!(
                "WorkPoint scope record {scope_record_index} in {}",
                entry.name
            ),
        )? {
            construction.rule = rule;
        }
    }
    Ok(())
}

/// Type of the tracked identity record that follows a selection's three
/// nested records.
const TRACKED_ENTITY_IDENTITY_TYPE_GUID: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
/// Type of the first nested record of a recipe-selection envelope.
const RECIPE_SELECTION_FIRST_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
/// Type of the second nested record of a recipe-selection envelope.
const RECIPE_SELECTION_SECOND_TYPE_GUID: &str = "5FBE538E-139B-46D4-BCAF-CC796D1E1F78";
/// Type of the record of a recipe-selection envelope that holds its recipe.
const RECIPE_RECORD_TYPE_GUID: &str = "7ACC2A03-0261-4879-A14A-A93D661A5BDC";

/// Record, on the frame of each `WorkPlane` whose placement has `refType` 3,
/// the persistent entity selections among its reference-table members, with
/// the primary identity each selects, as `work_plane_input_selection` reads
/// them, and on the frame of each `WorkPlane` whose placement has `refType`
/// 11 the face and vertex recipe selections among them, as
/// `work_plane_recipe_input` reads them. A frame with no such member keeps no
/// list.
pub(crate) fn bind_work_plane_input_selections(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    types: &[crate::records::entity_header::SegmentType],
    placements: &[crate::records::placement_construction::DesignPlacementConstruction],
    recipes: &[ConstructionRecipe],
) -> Result<(), CodecError> {
    let mut header_index = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        header_index.insert((stream, header.record_index), header);
    }
    for scope in scopes.iter_mut() {
        if scope.kind() != crate::records::feature::scope::DesignFeatureKind::WorkPlane
            || scope.work_plane_frame().is_none()
        {
            continue;
        }
        let Some(ref_type) =
            crate::design::decode::placement_construction::work_planes::unique_placement(
                scope, placements,
            )
            .map(|placement| placement.fields.ref_type.value)
            .filter(|ref_type| {
                [
                    ANGLE_REF_TYPE,
                    TANGENT_REF_TYPE,
                    crate::design::decode::placement_construction::work_planes::PATH_REF_TYPE,
                ]
                .contains(ref_type)
            })
        else {
            continue;
        };
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let registrations = stream_registrations(types, &entry.name);
        let records = scan.design_record_offsets(&entry.name)?;
        let member_headers = scope
            .reference_members()
            .values()
            .filter_map(|record_index| header_index.get(&(stream.as_str(), *record_index)))
            .copied()
            .collect::<Vec<_>>();
        let selections = member_headers
            .iter()
            .filter_map(|header| {
                if ref_type == ANGLE_REF_TYPE {
                    return work_plane_input_selection(bytes, &registrations, header)
                        .map(crate::records::feature::scope::DesignWorkPlaneInput::Entity)
                        .or_else(|| {
                            work_plane_path_curve_selection(bytes, &registrations, header).map(
                                crate::records::feature::scope::DesignWorkPlaneInput::SketchCurve,
                            )
                        });
                }
                if ref_type
                    == crate::design::decode::placement_construction::work_planes::PATH_REF_TYPE
                {
                    return work_plane_path_curve_selection(bytes, &registrations, header)
                        .map(crate::records::feature::scope::DesignWorkPlaneInput::SketchCurve);
                }
                let limit = member_headers
                    .iter()
                    .map(|other| other.byte_offset)
                    .filter(|offset| *offset > header.byte_offset)
                    .min()
                    .or_else(|| u64::try_from(bytes.len()).ok())?;
                work_plane_recipe_input(
                    bytes,
                    &records,
                    &stream,
                    header,
                    (recipes, &registrations),
                    limit,
                )
                .map(crate::records::feature::scope::DesignWorkPlaneInput::Recipe)
            })
            .collect::<Vec<_>>();
        if let Some(frame) = scope.work_plane_frame_mut() {
            frame.input_selections = (!selections.is_empty()).then_some(selections);
        }
    }
    Ok(())
}

/// Whether `registrations` lists `record` only as a recipe selection of
/// version 2 or 3, and its next three records only as the nested types of a
/// recipe envelope, the last of them the recipe record.
pub(crate) fn registered_recipe_selection(registrations: &Registrations<'_>, record: u32) -> bool {
    let registered = |delta: u32, guid: &str, versions: &[u32]| {
        record.checked_add(delta).is_some_and(|record| {
            matches!(
                registrations.get(&u64::from(record)).map(Vec::as_slice),
                Some([(registered, version)])
                    if registered.eq_ignore_ascii_case(guid) && versions.contains(version)
            )
        })
    };
    registered(
        0,
        crate::records::feature::path_features::pipe::RECIPE_GUID,
        &[2, 3],
    ) && registered(1, RECIPE_SELECTION_FIRST_TYPE_GUID, &[1])
        && registered(2, RECIPE_SELECTION_SECOND_TYPE_GUID, &[0])
        && registered(3, RECIPE_RECORD_TYPE_GUID, &[3])
}

/// The offset of the first indexed record after the recipe record of the
/// envelope that `header` opens, when the indexed records that follow
/// `header` are its paired record N, then N+1, N+2, and the recipe record
/// N+3, with no other indexed record between.
fn recipe_envelope_end(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    header: &DesignRecordHeader,
) -> Option<u64> {
    let headers = records.headers();
    let mut position = usize::try_from(header.byte_offset)
        .ok()?
        .checked_add(crate::layout::indexed_design_record_header::LEN)?;
    for delta in 0..=3 {
        let next = headers.get(headers.partition_point(|indexed| indexed.offset < position))?;
        if next.record_index != header.record_index.checked_add(delta)? {
            return None;
        }
        position = next
            .offset
            .checked_add(crate::layout::indexed_design_record_header::LEN)?;
    }
    crate::metastream::next_indexed_record_offset(bytes, position)
        .and_then(|next| u64::try_from(next).ok())
}

/// The recipe input of the record that `header` opens, when
/// `registered_recipe_selection` holds for it, its paired record, N+1, N+2,
/// and recipe record N+3 are the next indexed records, and its envelope,
/// which ends at the first indexed record after its recipe record, at or
/// before `limit`,
/// holds no indexed record after its recipe record, and that record holds
/// exactly one recipe of a recipe family, of the face kind or of the vertex
/// kind.
pub(in crate::design::decode) fn work_plane_recipe_input(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    stream: &str,
    header: &DesignRecordHeader,
    (recipes, registrations): (&[ConstructionRecipe], &Registrations<'_>),
    limit: u64,
) -> Option<crate::records::feature::scope::DesignWorkPlaneRecipeInput> {
    use crate::records::recipes::ConstructionRecipeKind;
    if !registered_recipe_selection(registrations, header.record_index) {
        return None;
    }
    let limit = limit.min(recipe_envelope_end(bytes, records, header)?);
    let mut read = [ConstructionRecipeKind::Face, ConstructionRecipeKind::Vertex]
        .into_iter()
        .filter_map(|kind| {
            super::recipe_operands::parse_recipe_operand(
                bytes,
                records,
                stream,
                header,
                recipes,
                (
                    kind,
                    super::recipe_operands::RecipeOperandTerminator::NextIndexedAfterRecipe {
                        limit,
                    },
                ),
            )
            .filter(|parsed| {
                usize::try_from(parsed.recipe_record_byte_offset)
                    .ok()
                    .and_then(|at| at.checked_add(crate::layout::indexed_design_record_header::LEN))
                    .and_then(|after| crate::metastream::next_indexed_record_offset(bytes, after))
                    .and_then(|next| u64::try_from(next).ok())
                    == Some(parsed.next_byte_offset)
                    && recipes
                        .iter()
                        .filter(|recipe| {
                            native_stream(&recipe.id) == Some(stream)
                                && recipe.byte_offset > parsed.recipe_record_byte_offset
                                && recipe.byte_offset < parsed.next_byte_offset
                        })
                        .count()
                        == 1
            })
            .map(|parsed| (kind, parsed.recipe_id))
        });
    let (recipe_kind, recipe_id) = read.next()?;
    read.next()
        .is_none()
        .then_some(crate::records::feature::scope::DesignWorkPlaneRecipeInput {
            record_index: header.record_index,
            recipe_id,
            recipe_kind,
        })
}

/// The type GUID and version of each registration, by entity.
pub(crate) type Registrations<'a> = HashMap<u64, Vec<(&'a str, u32)>>;

/// The type and version of each registration of each entity in the type table
/// of the bulk stream `bulk_entry_name`.
pub(crate) fn stream_registrations<'a>(
    types: &'a [crate::records::entity_header::SegmentType],
    bulk_entry_name: &str,
) -> Registrations<'a> {
    let mut registrations = Registrations::new();
    for design_type in crate::design::decode::meta::bulk_stream_types(types, bulk_entry_name) {
        for &entity in design_type.entities.values() {
            registrations
                .entry(entity)
                .or_default()
                .push((design_type.type_guid.as_str(), design_type.version));
        }
    }
    registrations
}

/// Whether `registrations` lists `record` only as an entity selection of
/// version 1 and its fourth record only as `identity_type` of version 0.
fn registered_selection(
    registrations: &Registrations<'_>,
    record: u32,
    identity_type: &str,
) -> bool {
    let registered = |record: u32, guid: &str, version: u32| {
        matches!(
            registrations.get(&u64::from(record)).map(Vec::as_slice),
            Some([(registered, registered_version)])
                if registered.eq_ignore_ascii_case(guid) && *registered_version == version
        )
    };
    registered(
        record,
        crate::records::feature::path_features::pipe::PERSISTENT_GUID,
        1,
    ) && record
        .checked_add(3)
        .is_some_and(|identity| registered(identity, identity_type, 0))
}

/// Whether `registrations` lists `record` only as an entity selection of
/// version 1 and its fourth record only as a tracked identity of version 0.
pub(crate) fn registered_input_selection(registrations: &Registrations<'_>, record: u32) -> bool {
    registered_selection(registrations, record, TRACKED_ENTITY_IDENTITY_TYPE_GUID)
}

/// The selection of the record that `header` opens, when
/// `registered_input_selection` holds for it and its frame stores one
/// identity and ends at the fifth record.
pub(in crate::design::decode) fn work_plane_input_selection(
    bytes: &[u8],
    registrations: &Registrations<'_>,
    header: &DesignRecordHeader,
) -> Option<crate::records::feature::scope::DesignWorkPlaneInputSelection> {
    let record_index = header.record_index;
    if !registered_input_selection(registrations, record_index) {
        return None;
    }
    let frame = parse_entity_selection_frame(
        bytes,
        record_index,
        header.byte_offset,
        header.class_tag.as_str(),
    )
    .filter(|frame| {
        frame.secondary.is_none()
            && (Some(frame.next_record_index) == record_index.checked_add(4)
                || frame.primary_identity_offset.checked_add(8) == Some(frame.next_byte_offset))
    })?;
    Some(
        crate::records::feature::scope::DesignWorkPlaneInputSelection {
            record_index,
            primary_identity: frame.primary_identity,
            primary_identity_offset: frame.primary_identity_offset,
        },
    )
}

/// Type of the sketch-curve identity record that follows a path selection's
/// three nested records.
const PATH_CURVE_IDENTITY_TYPE_GUID: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";

/// Whether `registrations` lists `record` only as an entity selection of
/// version 1 and its fourth record only as a sketch-curve identity of version 0.
pub(crate) fn registered_path_curve_selection(
    registrations: &Registrations<'_>,
    record: u32,
) -> bool {
    registered_selection(registrations, record, PATH_CURVE_IDENTITY_TYPE_GUID)
}

/// The persistent sketch-curve selection of the record that `header` opens,
/// when `registered_path_curve_selection` holds for it and its 45-byte identity
/// record stores a non-zero sketch placement record and curve persistent id
/// with no curve secondary identity.
fn work_plane_path_curve_selection(
    bytes: &[u8],
    registrations: &Registrations<'_>,
    header: &DesignRecordHeader,
) -> Option<crate::records::feature::scope::DesignWorkPlaneSketchCurveInput> {
    let record_index = header.record_index;
    if !registered_path_curve_selection(registrations, record_index) {
        return None;
    }
    let frame = parse_entity_selection_frame(
        bytes,
        record_index,
        header.byte_offset,
        header.class_tag.as_str(),
    )?;
    let secondary = frame.secondary.as_ref()?;
    if secondary.curve_identity.is_some()
        || frame.primary_identity == 0
        || secondary.identity.value == 0
        || frame.primary_identity_offset.checked_add(16) != Some(frame.next_byte_offset)
    {
        return None;
    }
    Some(
        crate::records::feature::scope::DesignWorkPlaneSketchCurveInput {
            record_index,
            sketch_placement_record: frame.primary_identity,
            curve_identity: secondary.identity.value,
            sketch_placement_offset: frame.primary_identity_offset,
        },
    )
}

/// Bind each input of a `WorkAxis` that is a direct sketch-point envelope to
/// the sketch point it names.
pub(crate) fn bind_work_axis_sketch_points(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    sketch_points: &[SketchPoint],
) -> Result<(), CodecError> {
    for scope in scopes.iter_mut() {
        let Some(stream) = native_stream(&scope.id).map(ToOwned::to_owned) else {
            continue;
        };
        let Some(axis) = scope.work_axis_construction_mut() else {
            continue;
        };
        let inputs = axis.input_records();
        if inputs.is_empty() {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        axis.sketch_points = axis_sketch_points(bytes, &records, &stream, &inputs, sketch_points);
    }
    Ok(())
}

/// The sketch point of each of the axis inputs `inputs` that is a direct
/// sketch-point envelope.
pub(super) fn axis_sketch_points(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream: &str,
    inputs: &BTreeSet<u32>,
    sketch_points: &[SketchPoint],
) -> Vec<DesignWorkAxisSketchPoint> {
    inputs
        .iter()
        .filter_map(|&record_index| {
            let start = u64::try_from(*records.offsets(record_index).first()?).ok()?;
            let frame = parse_work_point_sketch_point_frame(bytes, record_index, start)?;
            Some(DesignWorkAxisSketchPoint {
                record_index,
                point_native_id: named_sketch_point(&frame, stream, sketch_points)?
                    .id
                    .clone(),
            })
        })
        .collect()
}

/// The one decoded sketch point of `stream` that `frame` names by its Sketch
/// record and persistent id.
fn named_sketch_point<'a>(
    frame: &WorkPointSketchPointFrame,
    stream: &str,
    sketch_points: &'a [SketchPoint],
) -> Option<&'a SketchPoint> {
    let mut matches = sketch_points.iter().filter(|point| {
        native_stream(&point.id) == Some(stream)
            && point.owner_reference == Some(frame.sketch_record_index)
            && point.persistent_id() == Some(frame.point_persistent_id)
    });
    matches.next().filter(|_| matches.next().is_none())
}

/// Bind each vertex-rule input of a `Hole` location that is a direct
/// sketch-point envelope to the sketch point it names.
pub(crate) fn bind_hole_location_sketch_points(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    sketch_points: &[SketchPoint],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut header_index = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        header_index.insert((stream, header.record_index), header);
    }
    for scope in scopes.iter_mut() {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(construction) = scope.hole_construction_mut() else {
            continue;
        };
        if construction
            .locations
            .iter()
            .all(|location| location.vertex_input.is_none())
        {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        bind_hole_construction_sketch_points(
            bytes,
            &entry.name,
            &stream,
            construction,
            &header_index,
            sketch_points,
            losses,
        )?;
    }
    Ok(())
}

pub(super) fn bind_hole_construction_sketch_points(
    bytes: &[u8],
    entry_name: &str,
    stream: &str,
    construction: &mut DesignHoleConstruction,
    headers: &HashMap<(&str, u32), &DesignRecordHeader>,
    sketch_points: &[SketchPoint],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for input in construction
        .locations
        .iter_mut()
        .filter_map(|location| location.vertex_input.as_mut())
    {
        let input_index = input.record_index();
        let Some(header) = headers.get(&(stream, input_index)) else {
            continue;
        };
        let Some(frame) =
            parse_work_point_sketch_point_frame(bytes, input_index, header.byte_offset)
        else {
            continue;
        };
        let record = DesignRecord::entity(entry_name, input_index);
        let record = usize::try_from(header.byte_offset)
            .ok()
            .map_or(record, |offset| record.at(offset));
        let bound = (|| -> Result<(), CodecError> {
            if let Some(selection) =
                resolve_sketch_point_selection(frame, header, input_index, stream, sketch_points)?
            {
                input
                    .try_set_carrier(Some(Box::new(DesignWorkPointInputCarrier::SketchPoint {
                        selection,
                    })))
                    .map_err(CodecError::Malformed)?;
            }
            Ok(())
        })();
        recover(
            bound,
            losses,
            Cause::Unreadable,
            record,
            format_args!("Hole location input record {input_index} in {entry_name}"),
        )?;
    }
    Ok(())
}

/// The selection of the one decoded sketch point that a direct sketch-point
/// envelope at input `record_index` names by its Sketch record and
/// persistent id.
pub(super) fn resolve_sketch_point_selection(
    frame: WorkPointSketchPointFrame,
    header: &DesignRecordHeader,
    record_index: u32,
    stream: &str,
    sketch_points: &[SketchPoint],
) -> Result<Option<DesignWorkPointSketchPointSelection>, CodecError> {
    let Some(point) = named_sketch_point(&frame, stream, sketch_points) else {
        return Ok(None);
    };
    let (Ok(asset_id), Ok(context_id)) = (
        crate::records::mesh::DesignRelaxedGuidText::try_from(frame.asset_id),
        crate::records::mesh::DesignRelaxedGuidText::try_from(frame.context_id),
    ) else {
        return Ok(None);
    };
    DesignWorkPointSketchPointSelection::try_new(
        record_index,
        crate::records::feature::work_geometry::DesignWorkPointSketchPointSelectionDraft {
            class_tag: header.class_tag.clone(),
            asset_id,
            asset_id_offset: frame.asset_id_offset,
            context_id,
            context_id_offset: frame.context_id_offset,
            serialization_form: frame.serialization_form,
            identity_record_index: frame.identity_record_index,
            identity_record_offset: frame.identity_record_offset,
            identity_form: frame.identity_form,
            sketch_record_index: frame.sketch_record_index,
            sketch_record_index_offset: frame.sketch_record_index_offset,
            point_persistent_id: frame.point_persistent_id,
            point_persistent_id_offset: frame.point_persistent_id_offset,
            point_native_id: point.id.clone(),
            next_record_index: frame.next_record_index,
            next_byte_offset: frame.next_byte_offset,
        },
    )
    .map(Some)
    .map_err(CodecError::Malformed)
}

/// The construction reference of a `WorkPlane` whose frame comes from its
/// placement construction: the local `extraOffset` target of the one placement
/// construction that the scope names, when that placement is the scope's first
/// reference, has the three-point `refType`, and names no plane, edge, or value
/// reference.
pub(crate) fn placement_reference(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<u32> {
    let placement = unique_placement(scope, placements)?;
    let first = scope.reference_members().values().next()?;
    let fields = &placement.fields;
    if placement.record_index != u64::from(*first)
        || fields.ref_type.value != THREE_POINT_REF_TYPE
        || fields.plane_references.count.value != 0
        || fields
            .edge_references
            .as_ref()
            .is_some_and(|edges| edges.count.value != 0)
        || fields.values.count.value != 0
    {
        return None;
    }
    placement
        .fields
        .extra_offset
        .as_ref()
        .and_then(PlacementReference::local_target)
        .and_then(|target| u32::try_from(target).ok())
}

/// Give `scope`, whose frame comes from its placement construction, that
/// solved frame with `construction`; else the loss of the withheld
/// construction.
pub(crate) fn bind_placement_three_point(
    scope: &mut DesignParameterScope,
    placements: &[DesignPlacementConstruction],
    construction: DesignWorkPlaneConstruction,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let Some(frame) = solved_frame(scope, placements) else {
        return Some(crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.note(format!(
            "WorkPlane {} withholds the three-point construction of its placement because no unique checked solved frame binds its placement.",
            scope.id
        )));
    };
    if let DesignScopePayloadMut::WorkPlane(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPlaneTransform {
            work_plane_construction: Some(construction),
            ..frame
        });
    }
    None
}

/// Bind the exact three-vertex construction carried by a `WorkPlane` scope. A
/// scope whose frame comes from its placement construction takes that solved
/// frame with the construction. Returns the losses of the constructions that
/// no solved frame takes.
pub(crate) fn bind_work_plane_constructions(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    recipes: &[ConstructionRecipe],
    owners: &[DesignParameterOwner],
    parameters: &[DesignParameter],
    placements: &[DesignPlacementConstruction],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    let mut header_index = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        let key = (stream, header.record_index);
        header_index.insert(key, header);
    }
    for scope in scopes.iter_mut().filter(|scope| {
        scope.kind() == crate::records::feature::scope::DesignFeatureKind::WorkPlane
    }) {
        if let Some(frame) = scope.work_plane_frame_mut() {
            frame.work_plane_construction = None;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let Some([placement_record_index, first, second, third, extra_offset]) =
            scope.reference_members().values_array()
        else {
            continue;
        };
        let typed = has_operand(scope, placements);
        let reference = if typed {
            placement_reference(scope, placements)
        } else {
            scope.work_plane_reference()
        };
        if (!typed && scope.work_plane_frame().is_none()) || reference != Some(*extra_offset) {
            continue;
        }
        let Some(owner) = owners.iter().find(|owner| {
            native_stream(owner.id()) == Some(stream.as_str())
                && owner.record_index() == *extra_offset
                && owner.scope_record_index() == scope.record_index
                && owner.evaluated_value().get() == 0.0
        }) else {
            continue;
        };
        if !parameters.iter().any(|parameter| {
            native_stream(&parameter.id) == Some(stream.as_str())
                && parameter.record_index == owner.parameter_record_index()
                && parameter.owner_record_index() == Some(owner.record_index())
                && parameter.source_kind() == "ExtraOffset"
                && parameter.evaluated_value().get() == 0.0
        }) {
            continue;
        }
        let [Some(first_input), Some(second_input), Some(third_input)] = [first, second, third]
            .map(|record_index| {
                parse_vertex_recipe(
                    bytes,
                    &records,
                    &stream,
                    header_index.get(&(stream.as_str(), *record_index))?,
                    recipes,
                )
            })
        else {
            continue;
        };
        let inputs = [first_input, second_input, third_input];
        let scope_record = DesignRecord::entity(&entry.name, scope.record_index);
        let scope_record = usize::try_from(scope.byte_offset())
            .ok()
            .map_or(scope_record, |offset| scope_record.at(offset));
        let Some(construction) = recover(
            DesignWorkPlaneConstruction::try_new(*placement_record_index, Box::new(inputs))
                .map_err(CodecError::malformed),
            &mut losses,
            Cause::Unreadable,
            scope_record,
            format_args!(
                "WorkPlane construction scope record {} in {}",
                scope.record_index, entry.name
            ),
        )?
        else {
            continue;
        };
        if typed {
            losses.extend(bind_placement_three_point(scope, placements, construction));
        } else if let Some(frame) = scope.work_plane_frame_mut() {
            frame.work_plane_construction = Some(construction);
        }
    }
    Ok(losses)
}

/// Type of a sketch-profile selection (`4BD53E5A` v0).
pub(crate) const SKETCH_PROFILE_TYPE_GUID: &str = "4BD53E5A-0B3E-45E5-AE8B-02044306485A";

/// Whether `registrations` lists `record` only as a `4BD53E5A` v0 sketch
/// profile selection.
pub(crate) fn registered_sketch_profile(registrations: &Registrations<'_>, record: u32) -> bool {
    matches!(
        registrations.get(&u64::from(record)).map(Vec::as_slice),
        Some([(registered, 0)]) if registered.eq_ignore_ascii_case(SKETCH_PROFILE_TYPE_GUID)
    )
}

/// Parse the owning sketch record from the 77-byte nested record `record + 1`
/// following a `4BD53E5A` v0 sketch-profile selection header.
fn work_plane_sketch_profile_input(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    registrations: &Registrations<'_>,
    header: &DesignRecordHeader,
) -> Option<crate::records::feature::scope::DesignWorkPlaneSketchProfileInput> {
    const PREFIX: [u8; 20] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0];
    let record_index = header.record_index;
    if !registered_sketch_profile(registrations, record_index) {
        return None;
    }
    let nested_index = record_index.checked_add(1)?;
    let headers = records.headers();
    let after_header = usize::try_from(header.byte_offset)
        .ok()?
        .checked_add(crate::layout::indexed_design_record_header::LEN)?;
    let paired = headers.get(headers.partition_point(|indexed| indexed.offset < after_header))?;
    if paired.record_index != record_index {
        return None;
    }
    let after_paired = paired
        .offset
        .checked_add(crate::layout::indexed_design_record_header::LEN)?;
    let nested = headers.get(headers.partition_point(|indexed| indexed.offset < after_paired))?;
    if nested.record_index != nested_index {
        return None;
    }
    let n1_at = nested.offset;
    let next_at = crate::metastream::next_indexed_record_offset(bytes, n1_at + 11)?;
    if next_at.checked_sub(n1_at) != Some(77)
        || bytes.get(n1_at + 11..n1_at + 31) != Some(&PREFIX)
        || bytes.get(n1_at + 69..n1_at + 77) != Some(&[0; 8])
    {
        return None;
    }
    let mut cursor = n1_at + 31;
    let (sketch_target, sketch_guid) =
        crate::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    if sketch_guid.is_some() || cursor != n1_at + 42 {
        return None;
    }
    let mut backlink_cursor = n1_at + 50;
    let (backlink_target, backlink_guid) =
        crate::bytes::take_reference(bytes, &mut backlink_cursor)?.into_local()?;
    if backlink_guid.is_some()
        || backlink_cursor != n1_at + 61
        || backlink_target != u64::from(record_index)
    {
        return None;
    }
    let sketch_record_index = u32::try_from(sketch_target).ok().filter(|idx| *idx != 0)?;
    Some(
        crate::records::feature::scope::DesignWorkPlaneSketchProfileInput {
            record_index,
            sketch_record_index,
            sketch_record_offset: u64::try_from(n1_at + 32).ok()?,
        },
    )
}

/// Bind on the frame of each `WorkPlane` whose placement has `refType` 2 every
/// reference member that `work_plane_input_selection` reads as an entity
/// selection or `work_plane_sketch_profile_input` reads as a sketch-profile
/// selection, in table order. A frame with no such member keeps no list.
pub(crate) fn bind_offset_plane_parent_selections(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &[DesignRecordHeader],
    types: &[crate::records::entity_header::SegmentType],
    placements: &[crate::records::placement_construction::DesignPlacementConstruction],
) -> Result<(), CodecError> {
    use crate::design::decode::placement_construction::work_planes::OFFSET_REF_TYPE;
    use crate::records::feature::scope::DesignWorkPlaneInput;
    let mut header_index = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        header_index.insert((stream, header.record_index), header);
    }
    for scope in scopes.iter_mut() {
        if scope.kind() != crate::records::feature::scope::DesignFeatureKind::WorkPlane
            || scope.work_plane_frame().is_none()
            || unique_placement(scope, placements)
                .is_none_or(|placement| placement.fields.ref_type.value != OFFSET_REF_TYPE)
        {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let stream = stream.to_owned();
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, &stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let registrations = stream_registrations(types, &entry.name);
        let selections = scope
            .reference_members()
            .values()
            .filter_map(|record_index| header_index.get(&(stream.as_str(), *record_index)))
            .filter_map(|header| {
                work_plane_input_selection(bytes, &registrations, header)
                    .map(DesignWorkPlaneInput::Entity)
                    .or_else(|| {
                        work_plane_sketch_profile_input(bytes, &records, &registrations, header)
                            .map(DesignWorkPlaneInput::SketchProfile)
                    })
            })
            .collect::<Vec<_>>();
        if let Some(frame) = scope.work_plane_frame_mut() {
            frame.input_selections = (!selections.is_empty()).then_some(selections);
        }
    }
    Ok(())
}
