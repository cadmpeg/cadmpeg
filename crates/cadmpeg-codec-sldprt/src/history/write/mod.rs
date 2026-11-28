// SPDX-License-Identifier: Apache-2.0
//! Neutral-to-native history write preparation.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::features::selections::{
    BodySelection, EdgeSelection, FaceSelection, VertexSelection,
};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, FeatureOperation};
use std::collections::{HashMap, HashSet};

use crate::history::configuration::{
    enrich_history_semantic, project_compact_and_generated, HistoryEnrichment,
};
use crate::history::hash::{feature_hash, history_hash, native_parameter_hash};
use crate::history::parameters::expression_identifier_tokens;
use crate::history::project::{project_feature_model, project_features, FeatureProjection};

pub(crate) mod brep_agreement;
pub(crate) mod configurations;
pub(crate) mod edits;
pub(crate) mod features;
pub(crate) mod keywords;
pub(crate) mod parameters;
pub(crate) mod read_back;
pub(crate) mod xml;

use self::edits::SourceEdits;
use self::features::sync_neutral_features;
use self::parameters::rewrite_parameter_expression;

/// Collect retained feature names changed by the neutral model.
pub(crate) fn feature_name_changes(
    ir: &cadmpeg_ir::CadIr,
    native: Option<&crate::native::SldprtNative>,
) -> HashMap<FeatureId, (String, String)> {
    native.map_or_else(HashMap::new, |native| {
        ir.model
            .features
            .iter()
            .filter_map(|feature| {
                let record = native
                    .feature_histories
                    .iter()
                    .flat_map(|history| &history.features)
                    .find(|record| feature.native_ref.as_deref() == Some(record.id.as_str()))?;
                let new_name = feature.name.as_deref().unwrap_or_default();
                (record.name != new_name).then(|| {
                    (
                        feature.id.clone(),
                        (record.name.clone(), new_name.to_string()),
                    )
                })
            })
            .collect()
    })
}

pub(crate) fn native_parameters_match_source(
    digests: &cadmpeg_ir::source_fidelity::CodecDigests,
    native: Option<&crate::native::SldprtNative>,
    hash_ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    Ok(native
        .map(|native| native_parameter_hash(hash_ctx, &native.feature_histories))
        .transpose()?
        .zip(crate::codec_digests::baseline(
            digests,
            "sldprt_native_parameter_sha256",
        ))
        .is_some_and(|(current, baseline)| current == baseline))
}

pub(crate) fn apply_feature_name_changes(
    parameters: &mut [DesignParameter],
    changes: &HashMap<FeatureId, (String, String)>,
) {
    let owners = parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter.owner.clone()))
        .collect::<HashMap<_, _>>();
    for parameter in parameters {
        if let Some((old_owner, new_owner)) = parameter
            .owner
            .as_ref()
            .and_then(|owner| changes.get(owner))
        {
            if let Some(equation_id) = parameter.properties.get_mut("EquationId") {
                if let Some(base) = equation_id.strip_suffix(&format!("@{old_owner}")) {
                    *equation_id = format!("{base}@{new_owner}");
                }
            }
        }
        let dependency_changes = parameter
            .dependencies
            .iter()
            .filter_map(|dependency| owners.get(dependency))
            .filter_map(|owner| owner.as_ref().and_then(|owner| changes.get(owner)))
            .collect::<Vec<_>>();
        let aliases = expression_identifier_tokens(&parameter.expression)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|token| {
                dependency_changes
                    .iter()
                    .find_map(|(old_owner, new_owner)| {
                        token
                            .value()
                            .strip_suffix(&format!("@{old_owner}"))
                            .map(|base| (token.value().to_owned(), format!("{base}@{new_owner}")))
                    })
            })
            .collect::<HashMap<_, _>>();
        if let Some(rewritten) = rewrite_parameter_expression(&parameter.expression, &aliases) {
            parameter.expression = rewritten;
        }
    }
}

/// Resolve neutral/native feature edit authority and update the write history.
///
/// Bitwise comparison against the codec digests the decode recorded in
/// `digests`. Absent digest: sync lanes from the neutral side.
pub(crate) fn prepare_features_for_write(
    ir: &cadmpeg_ir::CadIr,
    digests: &cadmpeg_ir::source_fidelity::CodecDigests,
    native: &mut Option<crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<features::PreparedFeatures, CodecError> {
    let hash_ctx = edits.ctx();

    let neutral_hash = feature_hash(hash_ctx, &ir.model)?;
    let native_hash = native
        .as_ref()
        .map(|value| history_hash(hash_ctx, &value.feature_histories))
        .transpose()?;
    let baseline_neutral =
        crate::codec_digests::baseline(digests, "sldprt_neutral_feature_local_sha256");
    let baseline_native = crate::codec_digests::baseline(digests, "sldprt_native_history_sha256");
    let neutral_changed = baseline_neutral.is_none_or(|hash| hash != neutral_hash);
    let native_changed = !edits.native_unedited()
        && match (&native_hash, baseline_native) {
            (Some(current), Some(baseline)) => current != baseline,
            (Some(_), None) => true,
            (None, Some(_)) => true,
            (None, None) => false,
        };
    let metadata_differs = native.as_ref().is_some_and(|native| {
        ir.model.features.iter().any(|feature| {
            native
                .feature_histories
                .iter()
                .flat_map(|history| &history.features)
                .find(|record| feature.native_ref.as_deref() == Some(record.id.as_str()))
                .is_some_and(|record| {
                    feature.name.as_deref().unwrap_or_default() != record.name
                        || feature
                            .suppressed
                            .is_some_and(|suppressed| suppressed != record.suppressed)
                })
        })
    });
    if !neutral_changed && !metadata_differs {
        return Ok(features::PreparedFeatures::default());
    }
    if neutral_changed
        && native_changed
        && !metadata_differs
        && (baseline_neutral.is_some() || baseline_native.is_some())
    {
        let projected_model = native
            .as_ref()
            .map(|native| project_feature_model_with_native_inputs(native, hash_ctx))
            .transpose()?
            .map(|projection| Ok::<_, CodecError>(projection.into_model()?.0))
            .transpose()?
            .unwrap_or_default();
        if feature_hash(hash_ctx, &projected_model)? == neutral_hash {
            return Ok(features::PreparedFeatures::default());
        }
    }
    let before = native
        .iter()
        .flat_map(|native| &native.feature_histories)
        .flat_map(|history| &history.features)
        .map(|feature| (feature.id.clone(), feature.clone()))
        .collect::<HashMap<_, _>>();
    validate_selection_edits(&ir.model.features, native.as_ref(), edits)?;
    let mut prepared =
        sync_neutral_features(ir, &ir.model.parameters, &ir.geometry.bodies, native, edits)?;
    let after = native
        .iter()
        .flat_map(|native| &native.feature_histories)
        .flat_map(|history| &history.features)
        .map(|feature| (feature.id.as_str(), feature))
        .collect::<HashMap<_, _>>();
    let counterparts = ir
        .model
        .features
        .iter()
        .filter_map(|feature| feature.native_ref.as_deref())
        .collect::<HashSet<_>>();
    let overwritten = before
        .iter()
        .filter(|(id, feature)| {
            counterparts.contains(id.as_str())
                && after
                    .get(id.as_str())
                    .is_none_or(|current| *current != *feature)
        })
        .map(|(id, _)| id.as_str());
    prepared
        .losses
        .extend(cadmpeg_ir::codec::write::edit_dropped(
            cadmpeg_ir::schema::EntityKind::Feature,
            "SLDPRT",
            "writes these native feature records from their neutral counterparts",
            overwritten,
        ));
    Ok(prepared)
}

/// The writer keeps each compact selection, sweep path and embedded helix in
/// the stored feature-input lane. An edit of one is not written: with a decoded
/// source it is reported and the stored lane is kept; a selection equal to the
/// source's is not an edit, whatever form the lane states it in.
fn validate_selection_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    validate_compact_body_selection_edits(features, native, edits)?;
    validate_compact_edge_selection_edits(features, native, edits)?;
    validate_compact_surface_selection_edits(features, native, edits)?;
    validate_surface_sweep_profile_edits(features, native, edits)?;
    validate_embedded_helix_edits(features, native, edits)
}

fn validate_embedded_helix_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    let Some(native) = native else {
        return Ok(());
    };
    let embedded = project_features(&native.feature_histories)?
        .into_iter()
        .filter_map(|feature| {
            matches!(
                feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::HelixNativeAxis { .. })
            )
            .then_some(feature.id)
        })
        .collect::<HashSet<_>>();
    let expected = project_features_with_native_inputs(native, edits.ctx())?
        .into_iter()
        .filter_map(|feature| {
            (embedded.contains(&feature.id)
                && matches!(
                    feature.evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::Helix { .. })
                ))
            .then_some((feature.id, feature.evaluation.definition().clone()))
        })
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(expected) = expected.get(&feature.id) else {
            continue;
        };
        if edits.source_feature(&feature.id).is_some_and(|original| {
            original.evaluation.definition() == feature.evaluation.definition()
        }) {
            continue;
        }
        if feature.evaluation.definition() != expected {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes embedded helix geometry",
                    feature.id
                ),
            )?;
        }
    }
    Ok(())
}

fn validate_surface_sweep_profile_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    fn sweep_inputs(
        feature: &cadmpeg_ir::features::Feature,
    ) -> Option<(
        Option<&cadmpeg_ir::features::profiles::PathRef>,
        Option<&PlanarProfileRef>,
    )> {
        match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Sweep { path, shape, .. }) => {
                Some((path.as_ref(), shape.referenced_profile()))
            }
            _ => None,
        }
    }
    let Some(native) = native else {
        return Ok(());
    };
    let projected = project_features_with_native_inputs(native, edits.ctx())?;
    let expected_paths = projected
        .iter()
        .filter_map(|feature| {
            let FeatureDefinition::Operation(FeatureOperation::Sweep {
                path: Some(path @ cadmpeg_ir::features::profiles::PathRef::Native(reference)),
                ..
            }) = feature.evaluation.definition()
            else {
                return None;
            };
            (reference.starts_with("sldprt:feature-input:component-reference-curve:")
                && !feature.source_properties.contains_key("Path"))
            .then_some((feature.id.clone(), path.clone()))
        })
        .collect::<HashMap<_, _>>();
    let expected = projected
        .iter()
        .filter_map(|feature| {
            let FeatureDefinition::Operation(FeatureOperation::Sweep { shape, .. }) =
                feature.evaluation.definition()
            else {
                return None;
            };
            let profile @ (PlanarProfileRef::Feature(_) | PlanarProfileRef::Generated { .. }) =
                shape.referenced_profile()?
            else {
                return None;
            };
            (matches!(profile, PlanarProfileRef::Generated { .. })
                || !feature.source_properties.contains_key("Profile"))
            .then_some((feature.id.clone(), profile.clone()))
        })
        .collect::<HashMap<_, _>>();
    for feature in features {
        if edits
            .source_feature(&feature.id)
            .is_some_and(|original| sweep_inputs(original) == sweep_inputs(feature))
        {
            continue;
        }
        if let Some(expected_path) = expected_paths.get(&feature.id) {
            let path = match feature.evaluation.definition() {
                FeatureDefinition::Operation(FeatureOperation::Sweep { path, .. }) => path.as_ref(),
                _ => None,
            };
            if path != Some(expected_path) {
                edits.feature_unwritten(
                    &feature.id,
                    format!(
                        "SLDPRT feature {} changes a reference-curve sweep path",
                        feature.id
                    ),
                )?;
                continue;
            }
        }
        let Some(expected) = expected.get(&feature.id) else {
            continue;
        };
        let FeatureDefinition::Operation(FeatureOperation::Sweep { shape, .. }) =
            feature.evaluation.definition()
        else {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a reference-curve sweep profile",
                    feature.id
                ),
            )?;
            continue;
        };
        let Some(profile) = shape.referenced_profile() else {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a reference-curve sweep profile",
                    feature.id
                ),
            )?;
            continue;
        };
        if profile != expected {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a reference-curve sweep profile",
                    feature.id
                ),
            )?;
        }
    }
    Ok(())
}

pub(crate) fn project_features_with_native_inputs(
    native: &crate::native::SldprtNative,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<cadmpeg_ir::features::Feature>, cadmpeg_core::CodecError> {
    Ok(project_feature_model_with_native_inputs(native, ctx)?.features)
}

fn project_feature_model_with_native_inputs(
    native: &crate::native::SldprtNative,
    ctx: &DecodeContext<'_>,
) -> Result<FeatureProjection, cadmpeg_core::CodecError> {
    let mut histories = native.feature_histories.clone();
    enrich_history_semantic(
        ctx,
        &mut histories,
        &native.feature_input_lanes,
        &native.pmi_dimensions,
        HistoryEnrichment::Write,
        None,
    )?;
    let mut projection = project_feature_model(&histories)?;
    let features = &mut projection.features;
    crate::resolved_features::bindings::bind_pattern_inputs(
        features,
        &histories,
        &native.feature_input_lanes,
    )?;
    crate::resolved_features::operations::bind_sweep_operations(
        features,
        &histories,
        &native.feature_input_lanes,
        None,
    );
    project_compact_and_generated(ctx, features, &histories, &native.feature_input_lanes)?;
    crate::resolved_features::operations::bind_revolution_operations(
        features,
        &histories,
        &native.feature_input_lanes,
        None,
    );
    // discarded-value: marking the features is the whole effect on the write route; the collected sketches have a reader only on the decode route
    let _ = crate::resolved_features::markers::spatial_sketches(
        features,
        &histories,
        &native.feature_input_lanes,
    );
    Ok(projection)
}

fn validate_compact_body_selection_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    let Some(native) = native else {
        return Ok(());
    };
    let mut selections = HashMap::<&str, Vec<&crate::records::FeatureInputBodySelection>>::new();
    for selection in native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.body_selections)
    {
        selections
            .entry(selection.feature_ref.as_str())
            .or_default()
            .push(selection);
    }
    for feature in features {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some([selection]) = selections.get(native_ref).map(Vec::as_slice) else {
            continue;
        };
        let FeatureDefinition::Operation(FeatureOperation::DeleteBody { bodies, mode }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if edits.source_feature(&feature.id).is_some_and(|original| {
            matches!(
                original.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::DeleteBody {
                    bodies: original_bodies,
                    mode: original_mode,
                }) if original_bodies == bodies && original_mode == mode
            )
        }) {
            continue;
        }
        let expected = BodySelection::local(
            selection
                .local_body_ids
                .iter()
                .map(u32::to_string)
                .collect(),
            crate::resolved_features::component_paths::compact_body_selection_value(
                &selection.local_body_ids,
            ),
        )
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
        if bodies != &expected {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a compact body selection",
                    feature.id
                ),
            )?;
            continue;
        }
        if selection
            .mode
            .as_ref()
            .is_some_and(|expected| mode != expected)
        {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a compact body retention mode",
                    feature.id
                ),
            )?;
        }
    }
    Ok(())
}

fn validate_compact_edge_selection_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    fn edge_groups(feature: &cadmpeg_ir::features::Feature) -> Option<Vec<&EdgeSelection>> {
        match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Fillet { groups }) => {
                Some(groups.iter().map(|group| &group.edges).collect())
            }
            FeatureDefinition::Operation(FeatureOperation::Chamfer { groups, .. }) => {
                Some(groups.iter().map(|group| &group.edges).collect())
            }
            _ => None,
        }
    }
    let Some(native) = native else {
        return Ok(());
    };
    let mut selections = HashMap::<&str, Vec<&crate::records::FeatureInputEdgeSelection>>::new();
    for selection in native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.edge_selections)
    {
        selections
            .entry(selection.feature_ref.as_str())
            .or_default()
            .push(selection);
    }
    let feature_ids_by_native = features
        .iter()
        .filter_map(|feature| Some((feature.native_ref.as_deref()?, feature.id.clone())))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some(edge_selections) = selections
            .get(native_ref)
            .filter(|selections| !selections.is_empty())
        else {
            continue;
        };
        let Some(groups) = edge_groups(feature) else {
            continue;
        };
        if edits
            .source_feature(&feature.id)
            .is_some_and(|original| edge_groups(original).as_ref() == Some(&groups))
        {
            continue;
        }
        let [edges] = groups.as_slice() else {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} requires exactly one compact edge group",
                    feature.id
                ),
            )?;
            continue;
        };
        let native = crate::resolved_features::component_paths::compact_edge_selection_set_value(
            edge_selections,
        );
        let generated = edge_selections
            .iter()
            .map(|selection| -> Result<Option<_>, CodecError> {
                let Some(native_feature) = selection.terminal_feature_ref.as_deref() else {
                    return Ok(None);
                };
                let Some(feature) = feature_ids_by_native.get(native_feature) else {
                    return Ok(None);
                };
                let feature = feature.clone();
                let local_id = selection
                    .local_edge_ids
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                Ok(cadmpeg_ir::features::selections::GeneratedEdgeRef::new(feature, local_id).ok())
            })
            .collect::<Result<Option<Vec<_>>, CodecError>>()?;
        let expected = match generated.filter(|edges| !edges.is_empty()) {
            Some(edges) => EdgeSelection::generated(edges, native.clone())
                .unwrap_or(EdgeSelection::Native(native)),
            None => EdgeSelection::Native(native),
        };
        if *edges != &expected {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a compact edge selection",
                    feature.id
                ),
            )?;
        }
    }
    Ok(())
}

fn validate_compact_surface_selection_edits(
    features: &[cadmpeg_ir::features::Feature],
    native: Option<&crate::native::SldprtNative>,
    edits: &mut SourceEdits<'_>,
) -> Result<(), CodecError> {
    #[derive(PartialEq)]
    enum SelectionSlot<'a> {
        Face(&'a FaceSelection),
        Vertex(&'a VertexSelection),
    }
    fn surface_slot(feature: &cadmpeg_ir::features::Feature) -> Option<SelectionSlot<'_>> {
        Some(match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Thicken { faces, .. }) => {
                SelectionSlot::Face(faces)
            }
            FeatureDefinition::Operation(FeatureOperation::CosmeticThread { face, .. }) => {
                SelectionSlot::Face(face)
            }
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                extent:
                    ExtrudeExtent::OneSided {
                        side:
                            ExtrudeSide {
                                termination:
                                    LinearTermination::ToFace { face, .. }
                                    | LinearTermination::OffsetFromFace { face, .. },
                                ..
                            },
                    },
                ..
            }) => SelectionSlot::Face(face),
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                extent:
                    ExtrudeExtent::OneSided {
                        side:
                            ExtrudeSide {
                                termination: LinearTermination::ToVertex { vertex },
                                ..
                            },
                    },
                ..
            }) => SelectionSlot::Vertex(vertex),
            _ => return None,
        })
    }
    let Some(native) = native else { return Ok(()) };
    let mut selections = HashMap::<&str, Vec<&crate::records::FeatureInputSurfaceSelection>>::new();
    for selection in native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.surface_selections)
    {
        selections
            .entry(selection.feature_ref.as_str())
            .or_default()
            .push(selection);
    }
    let feature_ids_by_native = features
        .iter()
        .filter_map(|feature| Some((feature.native_ref.as_deref()?, feature.id.clone())))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some([selection]) = selections.get(native_ref).map(Vec::as_slice) else {
            continue;
        };
        let first_component = matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::CosmeticThread { .. })
        );
        let Some(slot) = surface_slot(feature) else {
            continue;
        };
        if edits
            .source_feature(&feature.id)
            .is_some_and(|original| surface_slot(original).as_ref() == Some(&slot))
        {
            continue;
        }
        let native = crate::resolved_features::terminations::compact_surface_selection_value(
            &selection.components,
        );
        let producer = if first_component {
            selection.producer_feature_refs.first().map(String::as_str)
        } else {
            selection.terminal_feature_ref.as_deref()
        };
        let component = if first_component {
            selection.components.first()
        } else {
            selection.components.last()
        };
        let generated = producer
            .and_then(|producer| feature_ids_by_native.get(producer))
            .zip(component)
            .and_then(|(feature, component)| Some((feature, component.local_id?)));
        let changed = match slot {
            SelectionSlot::Face(faces) => {
                let expected = match generated {
                    Some((feature, local_id)) => {
                        match cadmpeg_ir::features::selections::GeneratedFaceRef::new(
                            feature.clone(),
                            local_id.to_string(),
                        ) {
                            Ok(face) => FaceSelection::generated(vec![face], native.clone())
                                .unwrap_or(FaceSelection::Native(native)),
                            Err(_) => FaceSelection::Native(native),
                        }
                    }
                    None => FaceSelection::Native(native),
                };
                faces != &expected
            }
            // Edge-endpoint references keep the endpoint selector native.
            SelectionSlot::Vertex(VertexSelection::Native(value))
                if value.starts_with("sldprt:feature-input:edge-endpoint-ref:") =>
            {
                false
            }
            SelectionSlot::Vertex(vertex) => {
                let expected = match generated {
                    Some((feature, local_id)) => {
                        match cadmpeg_ir::features::selections::GeneratedVertexRef::new(
                            feature.clone(),
                            local_id.to_string(),
                        ) {
                            Ok(vertex) => {
                                match VertexSelection::generated(vertex, native.clone()) {
                                    Ok(selection) => selection,
                                    Err(_) => VertexSelection::native(native)
                                        .unwrap_or(VertexSelection::Unresolved),
                                }
                            }
                            Err(_) => VertexSelection::native(native)
                                .unwrap_or(VertexSelection::Unresolved),
                        }
                    }
                    None => VertexSelection::native(native).unwrap_or(VertexSelection::Unresolved),
                };
                vertex != &expected
            }
        };
        if changed {
            edits.feature_unwritten(
                &feature.id,
                format!(
                    "SLDPRT feature {} changes a compact surface selection",
                    feature.id
                ),
            )?;
        }
    }
    Ok(())
}
