// SPDX-License-Identifier: Apache-2.0
//! Edge, edge-treatment vertex, and edge identity operands.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::extrude_selections::parse_edge_identity_member;
use super::face_sources::OperandHeaderIndex;
use super::recipe_operands::{parse_edge_operand, parse_vertex_recipe};
use crate::container::ContainerScan;
use crate::design::decode::dimension_frames::bind_recipe_reference_candidates;
use crate::design::decode::record::{recover, DesignRecord};
use crate::design::decode::scopes::position::has_no_references;
use crate::design::decode::text::design_record_id;
use crate::design::scope_members::ScopeGroups;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::loss::F3dLossCode;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternConstruction;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfaceOffsetSupport;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::{
    DesignEdgeIdentityOperand, DesignEdgeOperand,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct RecordLimits {
    ends: Vec<u64>,
    /// Offsets of the Position scopes without ordered references, which do not
    /// end it (f3d-open-items.md DR-4471).
    passed: Vec<u64>,
}

impl RecordLimits {
    fn first_after(offsets: &[u64], start: u64) -> Option<u64> {
        offsets
            .get(offsets.partition_point(|offset| *offset <= start))
            .copied()
    }
}

fn record_limits<'a>(
    headers: &'a [DesignRecordHeader],
    scopes: &'a [DesignParameterScope],
) -> HashMap<&'a str, RecordLimits> {
    let passed: HashSet<_> = scopes
        .iter()
        .filter(|scope| has_no_references(scope))
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.byte_offset())))
        .collect();
    let mut limits: HashMap<&str, RecordLimits> = HashMap::new();
    for header in headers {
        if let Some(stream) = native_stream(&header.id) {
            let limits = limits.entry(stream).or_default();
            if passed.contains(&(stream, header.byte_offset)) {
                limits.passed.push(header.byte_offset);
            } else {
                limits.ends.push(header.byte_offset);
            }
        }
    }
    for limits in limits.values_mut() {
        limits.ends.sort_unstable();
        limits.passed.sort_unstable();
    }
    limits
}

pub(crate) fn decode_edge_operands(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    (headers, header_index, types): (
        &[DesignRecordHeader],
        &OperandHeaderIndex,
        &[cadmpeg_f3d_native::records::entity_header::SegmentType],
    ),
    recipes: &[ConstructionRecipe],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignEdgeOperand>, CodecError> {
    let mut terminal_group_members = HashSet::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(member) = group.members().last() else {
            continue;
        };
        let key = (stream, group.scope_record_index, member.value);
        terminal_group_members.insert(key);
    }
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        if let Some(direction) = scope
            .rectangular_pattern_construction()
            .and_then(|construction| construction.directions().last())
        {
            terminal_group_members.insert((
                stream,
                scope.record_index,
                direction.selection_record_index,
            ));
        }
    }
    let limits = record_limits(headers, scopes);
    let groups_of_scope = ScopeGroups::of(groups);
    let mut past_a_position = BTreeMap::<&str, usize>::new();
    let mut out = Vec::new();
    for scope in scopes
        .iter()
        .filter(|scope| has_edge_recipe_operands(&scope.kind()))
    {
        let mut member_indices = HashSet::new();
        let datum_scope = matches!(
            scope.kind(),
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkPlane
                | cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkAxis
        );
        if datum_scope {
            member_indices.extend(scope.reference_members().values().copied());
        }
        for group in groups_of_scope.of_scope(scope) {
            for member in group.members() {
                member_indices.insert(member.value);
            }
        }
        if let Some(operation) = scope.surface_extend_operation() {
            for &index in &operation.edge_record_indices {
                member_indices.insert(index);
            }
        }
        if let Some(operation) = scope.surface_offset_operation() {
            if let DesignSurfaceOffsetSupport::BoundaryCarrier {
                edge_record_indices,
                ..
            } = &operation.support
            {
                for &index in edge_record_indices {
                    member_indices.insert(index);
                }
            }
        }
        if let Some(construction) = scope.work_point_construction() {
            for input in construction.rule.inputs() {
                member_indices.insert(input.record_index());
            }
        }
        if let Some(construction) = scope.hole_construction() {
            for location in &construction.locations {
                member_indices.extend(location.edge.as_ref().map(|edge| edge.record_index));
            }
        }
        if let Some(cut) = scope.rip_operation().and_then(|rip| rip.cut.as_ref()) {
            member_indices.extend(cut.points.iter().map(|point| point.selection));
        }
        if let Some(construction) = scope.rectangular_pattern_construction() {
            for direction in construction.directions() {
                member_indices.insert(direction.selection_record_index);
            }
        }
        member_indices.extend(
            scope
                .circular_pattern_construction()
                .and_then(DesignCircularPatternConstruction::axis_selection),
        );
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        let datum_types = datum_scope
            .then(|| crate::design::decode::meta::stream_types_by_entity(types, &entry.name));
        for (ordinal, record_index) in scope.reference_members().values().copied().enumerate() {
            if datum_types.as_ref().is_some_and(|types| {
                !types.get(u64::from(record_index)).is_some_and(|(guid, _)| {
                    guid.eq_ignore_ascii_case(
                        cadmpeg_f3d_native::records::feature::path_features::pipe::RECIPE_GUID,
                    )
                })
            }) {
                continue;
            }
            if !member_indices.contains(&record_index) {
                continue;
            }
            let Ok(ordinal) = u32::try_from(ordinal) else {
                continue;
            };
            let Some(header) = header_index.get(&(stream, record_index)) else {
                continue;
            };
            let terminal_group_member =
                terminal_group_members.contains(&(stream, scope.record_index, header.record_index));
            let stream_end = u64::try_from(bytes.len()).map_err(|_| {
                CodecError::malformed("Fusion Design BulkStream exceeds the addressable range")
            })?;
            let member_end = limits
                .get(stream)
                .and_then(|limits| RecordLimits::first_after(&limits.ends, header.byte_offset))
                .unwrap_or(stream_end);
            let parse = |limit| {
                parse_edge_operand(
                    ctx,
                    bytes,
                    &records,
                    scope,
                    (ordinal, header),
                    recipes,
                    (Some(limit), terminal_group_member),
                )
            };
            let Some(operand) = parse(member_end) else {
                continue;
            };
            let passed = limits
                .get(stream)
                .and_then(|limits| RecordLimits::first_after(&limits.passed, header.byte_offset))
                .filter(|position| *position < member_end);
            let Some(operand) = recover(
                operand,
                losses,
                Cause::Unreadable,
                {
                    let record = DesignRecord::entity(&entry.name, header.record_index);
                    usize::try_from(header.byte_offset)
                        .ok()
                        .map_or(record, |offset| record.at(offset))
                },
                format_args!(
                    "Edge operand record {} in {}",
                    header.record_index, entry.name
                ),
            )?
            else {
                continue;
            };
            if passed.is_some_and(|position| parse(position).is_none()) {
                let count = past_a_position.entry(stream).or_default();
                *count = count.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("edge operand position count overflowed")
                })?;
            }

            out.push(operand);
        }
    }
    for (stream, count) in past_a_position {
        losses.push(F3dLossCode::FeatureEdgeOperandIntervalAssumed.note(format!(
            "{count} edge operand(s) in {stream} are read past a Position scope without ordered references between their records (f3d-open-items.md DR-4471)."
        )));
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub(crate) fn treatment_vertex_operand_id(stream: &str, offset: u64) -> String {
    format!("{stream}:edge-treatment-vertex-operand#{offset}")
}

pub(crate) fn decode_edge_treatment_vertex_operands(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    header_index: &OperandHeaderIndex,
    recipes: &[ConstructionRecipe],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignEdgeTreatmentVertexOperand>, CodecError> {
    let groups = ScopeGroups::of(groups);
    let mut out = Vec::new();
    for scope in scopes
        .iter()
        .filter(|scope| has_edge_recipe_operands(&scope.kind()))
    {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        for (scope_reference_ordinal, record_index) in
            scope.reference_members().values().copied().enumerate()
        {
            let mut matches = groups.of_scope(scope).iter().filter_map(|group| {
                let mut ordinals = group
                    .members()
                    .iter()
                    .map(|member| &member.value)
                    .enumerate()
                    .filter(|(_, member)| **member == record_index);
                let (ordinal, _) = ordinals.next()?;
                ordinals.next().is_none().then_some((group, ordinal))
            });
            let Some((group, group_member_ordinal)) = matches.next() else {
                continue;
            };
            if matches.next().is_some() {
                continue;
            }
            let Some(header) = header_index.get(&(stream, record_index)) else {
                continue;
            };
            let Some(recipe) = parse_vertex_recipe(bytes, &records, stream, header, recipes) else {
                continue;
            };
            let record = DesignRecord::entity(&entry.name, header.record_index);
            let Some(recipe) = recover(
                recipe,
                losses,
                Cause::Unreadable,
                usize::try_from(header.byte_offset)
                    .ok()
                    .map_or(record, |offset| record.at(offset)),
                format_args!(
                    "Edge treatment vertex record {} in {}",
                    header.record_index, entry.name
                ),
            )?
            else {
                continue;
            };
            let (Ok(scope_reference_ordinal), Ok(group_member_ordinal)) = (
                u32::try_from(scope_reference_ordinal),
                u32::try_from(group_member_ordinal),
            ) else {
                continue;
            };

            out.push(DesignEdgeTreatmentVertexOperand {
                id: treatment_vertex_operand_id(stream, header.byte_offset),
                scope_record_index: scope.record_index,
                scope_reference_ordinal,
                group_record_index: group.record_index,
                group_member_ordinal,
                recipe,
            });
        }
    }
    out.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(out)
}

pub(crate) fn bind_vertex_recipe_candidates(
    scopes: &mut [DesignParameterScope],
    tags: &[PersistentSubentityTag],
) {
    for scope in scopes {
        let scope_id = scope.id.clone();
        if let Some(construction) = scope.work_plane_construction_mut() {
            for reference in construction.recipe_references_mut() {
                bind_recipe_reference_candidates(reference, tags, Some(&scope_id));
            }
        }
        let Some(construction) = scope.work_point_construction_mut() else {
            continue;
        };
        for recipe in construction.rule.vertex_recipes_mut() {
            for reference in &mut recipe.recipe_references {
                bind_recipe_reference_candidates(reference, tags, Some(&scope_id));
            }
        }
    }
}

pub(crate) fn bind_edge_treatment_vertex_candidates(
    operands: &mut [DesignEdgeTreatmentVertexOperand],
    tags: &[PersistentSubentityTag],
) {
    for operand in operands {
        for reference in &mut operand.recipe.recipe_references {
            bind_recipe_reference_candidates(reference, tags, Some(&operand.id));
        }
    }
}

pub(crate) fn has_edge_recipe_operands(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
) -> bool {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    matches!(
        design_feature_family(kind),
        Some(
            DesignFeatureFamily::Fillet
                | DesignFeatureFamily::Chamfer
                | DesignFeatureFamily::Revolve
                | DesignFeatureFamily::Loft
                | DesignFeatureFamily::Sweep
                | DesignFeatureFamily::Pipe
                | DesignFeatureFamily::SurfacePatch
                | DesignFeatureFamily::SurfaceExtend
                | DesignFeatureFamily::SurfaceOffset
                | DesignFeatureFamily::SurfaceRuled
                | DesignFeatureFamily::CircularPattern
        )
    ) || matches!(
        kind,
        Kind::EdgeFlange
            | Kind::Hem
            | Kind::Rip
            | Kind::CornerClosure
            | Kind::Hole
            | Kind::RPattern
            | Kind::RectangularPattern
            | Kind::PathPattern
            | Kind::WorkPoint
            | Kind::WorkPlane
            | Kind::WorkAxis
            | Kind::SurfaceUntrim
    )
}

pub(crate) fn is_surface_untrim_face_group(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
) -> bool {
    scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceUntrim
        && group.role() == DesignOperandRole::ROLE_0X9
}

pub(crate) fn edge_recipe_terminal_delta(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
) -> u32 {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    match design_feature_family(kind) {
        Some(DesignFeatureFamily::Sweep) => 7,
        Some(DesignFeatureFamily::RectangularPattern | DesignFeatureFamily::CircularPattern) => 5,
        _ if matches!(kind, Kind::PathPattern) => 7,
        _ if matches!(kind, Kind::WorkPoint | Kind::Hole | Kind::Rip) => 5,
        _ => 4,
    }
}

pub(crate) fn two_clause_recipe_structure(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    program: &[i32],
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
) -> Option<cadmpeg_f3d_native::records::topology::edge_recipe::DesignSurfacePatchRecipeStructure> {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    let admitted = match kind {
        Kind::SurfacePatch => true,
        Kind::SurfaceExtend => program.get(5..7) == Some(&[2, -1]),
        _ => false,
    };
    if !admitted {
        return None;
    }
    super::recipe_structure::surface_patch_recipe_structure(
        program,
        cadmpeg_f3d_native::records::dimensions::reference_lanes(references).len(),
    )
}

pub(crate) fn edge_recipe_terminal_delta_admitted(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    delta: u32,
) -> bool {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    delta == edge_recipe_terminal_delta(kind) || (matches!(kind, Kind::WorkPlane) && delta == 5)
}

pub(crate) fn decode_edge_identity_operands(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    header_index: &OperandHeaderIndex,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignEdgeIdentityOperand>, CodecError> {
    let mut out = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(scope) = scopes.iter().find(|scope| {
            native_stream(&scope.id) == Some(stream)
                && scope.record_index == group.scope_record_index
                && matches!(
                    design_feature_family(&scope.kind()),
                    Some(DesignFeatureFamily::Fillet | DesignFeatureFamily::Chamfer)
                )
        }) else {
            continue;
        };
        if scope.full_rounds().is_some() {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for (ordinal, record_index) in group
            .members()
            .iter()
            .map(|member| member.value)
            .enumerate()
        {
            let Some(header) = header_index.get(&(stream, record_index)) else {
                continue;
            };
            let Ok(start) = usize::try_from(header.byte_offset) else {
                continue;
            };
            let Some(parsed) = parse_edge_identity_member(bytes, start) else {
                continue;
            };
            let Ok(group_member_ordinal) = u32::try_from(ordinal) else {
                continue;
            };
            let (Ok(asset_id), Ok(context_id)) = (
                cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(parsed.asset_id),
                cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    parsed.context_id,
                ),
            ) else {
                continue;
            };

            let Some(operand) = recover(
                DesignEdgeIdentityOperand::try_new(
                    cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperandDraft {
                        id: design_record_id(
                            &entry.name,
                            ":design-edge-identity-operand#",
                            header.byte_offset,
                        ),
                        scope_record_index: scope.record_index,
                        group_record_index: group.record_index,
                        group_member_ordinal,
                        record_index,
                        byte_offset: header.byte_offset,
                        class_tag: header.class_tag.clone(),
                        layout: parsed.layout,
                        local_id: parsed.local_id,
                        asset_id,
                        asset_id_offset: parsed.asset_id_offset,
                        context_id,
                        context_id_offset: parsed.context_id_offset,
                        historical: None,
                        treatment_radius_candidates: Vec::new(),
                        transition_edge_candidates: Vec::new(),
                        resolved_edge_slots: Vec::new(),
                        resolved_edge_slot: None,
                        resolution_identity_id: None,
                    },
                )
                .map_err(CodecError::Malformed),
                losses,
                Cause::Unreadable,
                DesignRecord::entity(&entry.name, record_index).at(start),
                format_args!(
                    "Edge identity operand record {record_index} in {}",
                    entry.name
                ),
            )?
            else {
                continue;
            };
            out.push(operand);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::record_limits;
    use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    #[test]
    fn a_record_number_with_two_headers_names_neither() {
        let header = |record_index: u32, byte_offset: u64| DesignRecordHeader {
            id: format!("f3d:stream:design-record-header#{byte_offset}"),
            record_index,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset,
        };
        let headers = [header(1, 100), header(1, 500), header(2, 900)];
        let index =
            crate::design::decode::operands::face_sources::indexed_operand_headers(&headers);
        assert_eq!(
            index.keys().copied().collect::<Vec<_>>(),
            [("f3d:stream", 2)]
        );
    }

    #[test]
    fn a_position_without_references_does_not_end_a_terminal_member() {
        let header = |record_index: u32, byte_offset: u64| DesignRecordHeader {
            id: format!("f3d:stream:design-record-header#{byte_offset}"),
            record_index,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset,
        };
        let headers = [header(3, 900), header(2, 500), header(1, 100)];
        for (kind, members, ends, passed) in [
            ("Position", Vec::new(), vec![100, 900], vec![500]),
            ("Position", vec![7], vec![100, 500, 900], Vec::new()),
            ("Extrude", vec![7], vec![100, 500, 900], Vec::new()),
        ] {
            let mut scope = DesignParameterScope::try_empty(
                "f3d:stream:design-parameter-scope#500",
                DesignFeatureKind::native(kind),
                2,
            )
            .unwrap();
            scope
                .try_edit(|draft| {
                    draft.byte_offset = 500;
                    draft.reference_count_offset = 509;
                    draft.reference_members = ReferenceRun::unlocated(members);
                    draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                    draft.layout_fixture_frame();
                })
                .unwrap();
            let scopes = [scope];
            let limits = &record_limits(&headers, &scopes)["f3d:stream"];
            assert_eq!(limits.ends, ends, "{kind}");
            assert_eq!(limits.passed, passed, "{kind}");
        }
    }
}
