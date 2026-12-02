use super::project_face_selection;
use super::selected_work_planes;
use super::DesignConstructionOperandGroup;
use super::DesignFaceOperand;
use super::DesignOperandRole;
use super::DesignParameterScope;
use crate::design::feature_project::direct_face::resolved_split_face_path;
use crate::design::feature_project::draft::selected_historical_face_selection;
use cadmpeg_ir::features::surfaces::SplitFaceMethod;

pub(super) fn project_split_face(
    scope: &DesignParameterScope,
    scopes: &[DesignParameterScope],
    construction_groups: &[DesignConstructionOperandGroup],
    entity_selection_operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    face_operands: &[DesignFaceOperand],
    histories: &[crate::history_records::AsmHistory],
    types: &[crate::records::entity_header::SegmentType],
) -> cadmpeg_ir::features::FeatureDefinition {
    use crate::records::feature::split_face::{
        DesignSplitFaceDirectionReference, DesignSplitFaceMethod,
    };
    use cadmpeg_ir::features::direct_edit::SplitFaceTool;
    use cadmpeg_ir::features::geometry::FiniteVector3;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let method = match scope.split_face_operation() {
        Some(operation) => match operation.method() {
            DesignSplitFaceMethod::SurfaceIntersection { extend } => {
                SplitFaceMethod::SurfaceIntersection { extend }
            }
            DesignSplitFaceMethod::ClosestPoint => SplitFaceMethod::ClosestPoint {},
            DesignSplitFaceMethod::AlongVector => {
                let direction = operation.direction.as_ref().and_then(|value| {
                    value
                        .value
                        .map(|[x, y, z]| FiniteVector3::from_components(x, y, z))
                });
                let stream =
                    crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
                let reference_label = |reference: &DesignSplitFaceDirectionReference| {
                    let inline = match reference {
                        DesignSplitFaceDirectionReference::Local {
                            inline_type_guid, ..
                        }
                        | DesignSplitFaceDirectionReference::CrossSegment {
                            inline_type_guid,
                            ..
                        }
                        | DesignSplitFaceDirectionReference::CrossDocument {
                            inline_type_guid,
                            ..
                        } => inline_type_guid.as_deref(),
                        _ => None,
                    };
                    let label = match reference {
                    DesignSplitFaceDirectionReference::Unavailable | DesignSplitFaceDirectionReference::Null => None,
                    DesignSplitFaceDirectionReference::Local { target, .. } => {
                        Some(format!("{stream}:design-record#{}", target.value))
                    }
                    DesignSplitFaceDirectionReference::CrossSegment {
                        target,
                        segment,
                        same_document_asset,
                        ..
                    } => {
                        Some(match same_document_asset {
                                Some(asset) => format!("{stream}:asset#{}:segment#{segment}:design-record#{}", crate::ids::identity_key_component(asset), target.value),
                                None => format!("{stream}:segment#{segment}:design-record#{}", target.value),
                        })
                    }
                    DesignSplitFaceDirectionReference::CrossDocument {
                        target,
                        segment,
                        asset_guid,
                        target_type_guid,
                        link_name,
                        version,
                        ..
                    } => Some(format!(
                            "{stream}:asset#{}:segment#{segment}:type#{target_type_guid}:link#{}:version#{}:record#{}",
                            crate::ids::identity_key_component(asset_guid),
                            crate::ids::identity_key_component(link_name),
                            crate::ids::identity_key_component(&format!("{version:?}")),
                            target.value
                        )) ,
                    };
                    label.map(|label| match inline {
                        Some(guid) => format!("{label}:inline-type#{guid}"),
                        None => label,
                    })
                };
                let native_carrier = reference_label(&operation.direction_reference);
                let native_inputs = operation
                    .inputs
                    .iter()
                    .map(|input| reference_label(&input.value))
                    .collect::<Vec<_>>();
                SplitFaceMethod::AlongVector {
                    direction,
                    native_carrier,
                    native_inputs,
                    native_input_count: operation.input_count.map(|count| count.value),
                    native_inputs_complete: operation.inputs_complete,
                }
            }
            DesignSplitFaceMethod::Unresolved => SplitFaceMethod::Unresolved {},
        },
        None => SplitFaceMethod::Unresolved {},
    };
    let stream = crate::ids::native_stream(&scope.id);
    let mut groups = construction_groups
        .iter()
        .filter(|group| {
            stream.is_some()
                && crate::ids::native_stream(&group.id) == stream
                && group.scope_record_index == scope.record_index
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| group.scope_reference_ordinal);

    let at_tool_ordinal = groups
        .iter()
        .copied()
        .filter(|group| group.scope_reference_ordinal == 0)
        .collect::<Vec<_>>();
    let role_tool_groups = groups
        .iter()
        .copied()
        .filter(|group| {
            matches!(
                group.role(),
                DesignOperandRole::ROLE_0X9 | DesignOperandRole::ROLE_0X21
            )
        })
        .collect::<Vec<_>>();
    let tool_group = match at_tool_ordinal.as_slice() {
        [group] => Some(*group),
        [] => match role_tool_groups.as_slice() {
            [group] => Some(*group),
            _ => None,
        },
        _ => None,
    };
    let target_groups = groups
        .iter()
        .copied()
        .filter(|group| {
            group.role() == DesignOperandRole::ROLE_0X10
                && tool_group.is_none_or(|tool| tool.record_index != group.record_index)
        })
        .collect::<Vec<_>>();
    let target_group = match target_groups.as_slice() {
        [group] => Some(*group),
        _ => None,
    };

    let (targets, tool) = {
        let project_faces = |group: &DesignConstructionOperandGroup| match project_face_selection(
            scope,
            group,
            face_operands,
            histories,
        ) {
            Ok(selection) => selection,
            Err(_) => FaceSelection::Native(group.id.clone()),
        };
        let targets = match target_group {
            Some(group) => project_faces(group),
            None => FaceSelection::Native(scope.id.clone()),
        };
        let tool = match tool_group {
            Some(group) if group.role() == DesignOperandRole::ROLE_0X9 => {
                SplitFaceTool::Faces(project_faces(group))
            }
            Some(group) if group.role() == DesignOperandRole::ROLE_0X21 => {
                let resolved =
                    resolved_split_face_path(scope, group, entity_selection_operands, histories)
                        .map(SplitFaceTool::Path)
                        .or_else(|| {
                            selected_work_planes(scope, group, entity_selection_operands, scopes)
                                .map(|planes| {
                                    let planes = planes
                                        .into_iter()
                                        .map(crate::ids::neutral_feature_id)
                                        .collect::<Vec<_>>();
                                    match planes.as_slice() {
                                        [plane] => SplitFaceTool::Plane {
                                            plane: plane.clone(),
                                        },
                                        _ => match planes.try_into() {
                                            Ok(planes) => SplitFaceTool::Planes { planes },
                                            Err(_) => SplitFaceTool::Native(group.id.clone()),
                                        },
                                    }
                                })
                        })
                        .or_else(|| {
                            selected_historical_face_selection(
                                scope,
                                group,
                                entity_selection_operands,
                                histories,
                                types,
                            )
                            .map(SplitFaceTool::Faces)
                        });
                resolved.unwrap_or_else(|| SplitFaceTool::Native(group.id.clone()))
            }
            Some(group) => SplitFaceTool::Native(group.id.clone()),
            None => SplitFaceTool::Native(scope.id.clone()),
        };
        (targets, tool)
    };
    FeatureDefinition::Operation(FeatureOperation::SplitFace {
        targets,
        tool,
        method,
    })
}
