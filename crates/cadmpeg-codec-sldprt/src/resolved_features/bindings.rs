//! Pattern, sweep and scalar operand lane binding.

use super::assembly::is_supplemental_config_lane;
use super::component_paths::is_dissected_profile_feature;
use super::endpoints::{
    alternate_current_indexed_curve_endpoint_indices, compact_indexed_curve_endpoint_indices,
    compact_legacy_curve_endpoint_indices, extended_compact_indexed_curve_endpoint_indices,
    marker_is_selected_construction_line, wide_indexed_curve_endpoint_indices,
};
use super::markers::{
    current_reverse_incidence_endpoint_offsets, linked_profile_point, relation_bindings,
};
use super::operands::resolve_scalar_operand_markers;
use super::patterns::{pattern_operands, PatternOperands};
use super::relation_records::{feature_intervals, relation_instances};
use super::scalars::FeatureObjectNames;
use super::selections::{
    compact_body_selections, compact_edge_selections, compact_surface_selections,
    coordinate_marker_local_links, generated_surface_identities, marker_local_links,
    unique_marker_candidate,
};
use super::typed_relations::{legacy_terminal_indexed_profile_line, marker_curve_endpoint_markers};
use crate::brep::feature_source::FeatureSourceId;
use crate::classification::{native_object_class, NativeClassKind};
use crate::history::classify::HistoryMetadata;
use crate::history::literals::parse_positive_angle_rad;
use crate::history::project::pattern::parse_count;
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind, SketchInputLink};
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::patterns::{
    LinearPatternDirection, PatternForm, PatternKind, PatternSeed, PatternTransform,
};
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::UnitVector3;
use std::collections::{HashMap, HashSet};

const EPS_BINDINGS_BIND_DETACHED_SPATIAL_RELATION_OBJECTS_E9: f64 = 1e-9;

pub(super) fn history_metadata_ids(histories: &[crate::records::FeatureHistory]) -> HashSet<&str> {
    let mut ids = HashSet::new();
    for history in histories {
        let metadata = HistoryMetadata::new(&history.features);
        for feature in &history.features {
            if metadata.contains(feature) {
                ids.insert(feature.id.as_str());
            }
        }
    }
    ids
}

/// Bind pattern operands carried by feature-input objects.
pub(crate) fn bind_pattern_inputs(
    model_features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut model_by_native = HashMap::new();
    for (index, feature) in model_features.iter().enumerate() {
        if let Some(native) = &feature.native_ref {
            model_by_native.insert(native.clone(), index);
        }
    }
    let patterns = pattern_operands(histories, lanes)?;
    for record in histories.iter().flat_map(|history| &history.features) {
        let Some((operands, &index)) = patterns
            .get(&record.id)
            .zip(model_by_native.get(&record.id))
        else {
            continue;
        };
        let FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, pattern }) =
            model_features[index].evaluation.definition()
        else {
            continue;
        };
        let open_path = match pattern.definition() {
            PatternTransform::CurveDriven { path, .. } => path.is_none(),
            _ if record.input_class.as_deref() == Some("moCurvePattern_c") => continue,
            _ => false,
        };
        let modeled = |record: &crate::records::Feature| {
            let index = model_by_native.get(&record.id)?;
            Some(&model_features[*index])
        };
        let seed = match operands.seeds[..] {
            [seed] if seeds.is_empty() => modeled(seed).map(|seed| seed.id.clone()),
            _ => None,
        };
        let path = match operands.paths[..] {
            [path] if open_path => modeled(path).and_then(|feature| {
                let FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
                }) = feature.evaluation.definition()
                else {
                    return None;
                };
                Some((feature.id.clone(), PathRef::Sketch(sketch.clone())))
            }),
            _ => None,
        };
        let bound = bound_pattern(pattern, operands, record)?;
        let feature = &mut model_features[index];
        feature.dependencies.extend(seed.clone());
        let (dependency, path) = path.unzip();
        feature.dependencies.extend(dependency);
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, pattern }) =
                definition
            else {
                return;
            };
            seeds.extend(seed.map(PatternSeed::Feature));
            if let Some(bound) = bound {
                *pattern = bound;
            }
            if let (Some(path), Some(slot)) = (path, pattern.curve_path_mut()) {
                *slot = Some(path);
            }
        });
    }
    Ok(())
}

/// The layout of `pattern`, whose record is `record`, with the operands that
/// it lacks.
fn bound_pattern(
    pattern: &PatternKind,
    operands: &PatternOperands<'_>,
    record: &crate::records::Feature,
) -> Result<Option<PatternKind>, cadmpeg_core::CodecError> {
    let text = |name: &str| record.parameters.get(name).map(String::as_str);
    let linear = |spacing, count, second: &Option<LinearPatternDirection>| {
        let run = text("D4")
            .and_then(crate::history::literals::parse_positive_dimension_length_mm)
            .zip(text("D2").and_then(|text| text.parse::<u32>().ok()));
        let (direction, second) = match (&operands.directions[..], second, run) {
            ([first], second, _) => (Some(*first), second.clone()),
            ([first, direction], None, Some((spacing, count))) => (
                Some(*first),
                Some(LinearPatternDirection {
                    direction: *direction,
                    spacing,
                    count,
                    symmetric: false,
                }),
            ),
            (_, second, _) => (None, second.clone()),
        };
        (direction, spacing, count, second)
    };
    let transform = match pattern.definition() {
        PatternTransform::Linear {
            direction: None,
            spacing,
            count,
            second,
            omitted_instances,
            symmetric,
        } => {
            let (direction, spacing, count, second) = linear(*spacing, *count, second);
            PatternTransform::Linear {
                direction,
                spacing,
                count,
                second,
                omitted_instances: omitted_instances.clone(),
                symmetric: *symmetric,
            }
        }
        PatternTransform::Unresolved { form } => match (form, operands.run) {
            (Some(PatternForm::Linear), Some(run)) => {
                let (direction, spacing, count, second) = linear(run.spacing.1, run.count.1, &None);
                PatternTransform::Linear {
                    direction,
                    spacing,
                    count,
                    second,
                    omitted_instances: Vec::new(),
                    symmetric: false,
                }
            }
            (Some(PatternForm::Circular), _) => {
                let ([(axis_origin, axis_dir)], Some(angle), Some(count)) = (
                    &operands.axes[..],
                    text("Angle").and_then(parse_positive_angle_rad),
                    text("Count").and_then(parse_count),
                ) else {
                    return Ok(None);
                };
                PatternTransform::Circular {
                    axis_origin: *axis_origin,
                    axis_dir: FeatureDirection3::from(*axis_dir),
                    angle,
                    count,
                }
            }
            _ => {
                let [(origin, normal, _)] = operands.planes[..] else {
                    return Ok(None);
                };
                PatternTransform::Mirror {
                    plane_origin: admitted_point(origin)?,
                    plane_normal: admitted_direction(normal)?,
                }
            }
        },
        _ => return Ok(None),
    };
    PatternKind::new(transform)
        .map(Some)
        .map_err(|message| cadmpeg_core::CodecError::Malformed(message.into()))
}

/// Admits a pattern axis or plane point read from solved `SolidWorks` geometry.
fn admitted_point(
    point: Point3,
) -> Result<cadmpeg_ir::features::geometry::FinitePoint3, cadmpeg_core::CodecError> {
    cadmpeg_ir::features::geometry::FinitePoint3::new(point).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed("SolidWorks pattern point must be finite".into())
    })
}

/// Admits a pattern direction or plane normal read from solved `SolidWorks` geometry.
fn admitted_direction(
    direction: Vector3,
) -> Result<cadmpeg_ir::features::geometry::FeatureDirection3, cadmpeg_core::CodecError> {
    cadmpeg_ir::features::geometry::FeatureDirection3::new(direction).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed(
            "SolidWorks pattern direction must have a finite nonzero norm".into(),
        )
    })
}

fn mirror_plane_from_surface(
    geometry: &SolvedSurfaceGeometry,
) -> Option<(cadmpeg_ir::features::geometry::FinitePoint3, UnitVector3)> {
    match geometry {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            Some((plane_surface.origin(), *plane_surface.frame().axis()))
        }
        SolvedSurfaceGeometry::Transformed(placed) if placed.transform().is_proper_rigid() => {
            let (origin, normal) = mirror_plane_from_surface(placed.basis())?;
            let transform = placed.transform();
            Some((
                transform.apply_point(origin.get())?,
                transform.apply_unit_normal(normal)?,
            ))
        }
        _ => None,
    }
}

/// Bind mirror planes selected by persistent feature-local face identity.
pub(crate) fn bind_mirror_surface_planes(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    face_identities: &[(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)],
    faces: &[cadmpeg_ir::topology::Face],
    surfaces: &[cadmpeg_ir::geometry::Surface],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut mirror_native_refs = HashSet::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| {
            native_object_class(feature.input_class.as_deref().unwrap_or_default())
                == NativeClassKind::MirrorPattern
        })
    {
        mirror_native_refs.insert(feature.id.as_str());
    }
    let mut faces_by_identity = HashMap::<(FeatureSourceId, u32), Vec<&str>>::new();
    for (face, identity) in face_identities {
        let candidates = faces_by_identity
            .entry((identity.feature_source_id, identity.local_id))
            .or_default();
        if !candidates.contains(&face.as_str()) {
            candidates.push(face.as_str());
        }
    }
    let mut faces_by_id = HashMap::new();
    for face in faces {
        faces_by_id.insert(face.id.as_str(), face);
    }
    let mut surfaces_by_id = HashMap::new();
    for surface in surfaces {
        surfaces_by_id.insert(surface.id.as_str(), surface);
    }

    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        let mut edit_result = Ok(());
        feature.evaluation.edit(|definition, _| {
            edit_result = (|| {
                'feature_edit: {
                    let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
                        definition
                    else {
                        break 'feature_edit;
                    };
                    if !pattern.is_unresolved() {
                        break 'feature_edit;
                    }
                    let Some(native_ref) = native_ref else {
                        break 'feature_edit;
                    };
                    if !mirror_native_refs.contains(native_ref) {
                        break 'feature_edit;
                    }
                    let mut candidates = Vec::new();
                    for selection in lanes
                        .iter()
                        .filter(|lane| !is_supplemental_config_lane(lane))
                        .flat_map(|lane| &lane.surface_selections)
                        .filter(|selection| selection.feature_ref == native_ref)
                    {
                        let Some(component) = selection.components.last() else {
                            continue;
                        };
                        let Some(source) = View::u32_le_at(component.type_signature.as_ref(), 4)
                            .and_then(|source| FeatureSourceId::try_from(source).ok())
                        else {
                            continue;
                        };
                        let Some(local) = component.local_id else {
                            continue;
                        };
                        let Some([face_id]) =
                            faces_by_identity.get(&(source, local)).map(Vec::as_slice)
                        else {
                            continue;
                        };
                        let Some(surface) = faces_by_id
                            .get(face_id)
                            .and_then(|face| surfaces_by_id.get(face.surface.as_str()))
                        else {
                            continue;
                        };
                        let Some(plane) = mirror_plane_from_surface(
                            surface.geometry.solved().ok_or_else(|| {
                                cadmpeg_core::CodecError::NotImplemented(
                                    "carrier has no solved geometry".into(),
                                )
                            })?,
                        ) else {
                            continue;
                        };
                        if !candidates.contains(&plane) {
                            candidates.push(plane);
                        }
                    }
                    let [(origin, normal)] = candidates.as_slice() else {
                        break 'feature_edit;
                    };
                    if let Ok(admitted) = PatternKind::new(PatternTransform::Mirror {
                        plane_origin: *origin,
                        plane_normal: cadmpeg_ir::features::geometry::FeatureDirection3::from(
                            *normal,
                        ),
                    }) {
                        *pattern = admitted;
                    }
                }
                Ok::<_, cadmpeg_core::CodecError>(())
            })();
        });
        edit_result?;
    }

    Ok(())
}

pub(crate) fn bind_sweep_profile_inputs(model_features: &mut [cadmpeg_ir::features::Feature]) {
    use cadmpeg_ir::features::profiles::PlanarProfileRef;
    let mut represented = HashMap::new();
    for feature in model_features.iter() {
        let Some(native) = &feature.native_ref else {
            continue;
        };
        let profile = match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            }) => Some((feature.id.clone(), sketch.clone())),
            _ => None,
        };
        represented
            .entry(native.clone())
            .and_modify(|value| *value = None)
            .or_insert(profile);
    }
    for feature in model_features {
        let mut dependency = None;
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Sweep { shape, .. }) = definition
            else {
                return;
            };
            let Some(profile) = shape.referenced_profile_mut() else {
                return;
            };
            let PlanarProfileRef::Native(native) = profile else {
                return;
            };
            let Some(Some((owner, sketch))) = represented.get(native.as_str()) else {
                return;
            };
            *profile = PlanarProfileRef::Sketch(sketch.clone());
            dependency = Some(owner.clone());
        });
        if let Some(dependency) = dependency {
            if dependency != feature.id {
                feature.dependencies.insert(dependency);
            }
        }
    }
}

/// Binds the scalar operands and relation instances of `lanes` under the
/// part's linear tolerance `linear`, and returns the loss notes of their
/// sketch dimensions that form no relation instance.
pub(crate) fn bind_scalar_operands(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &mut [FeatureInputLane],
    linear: PositiveLength,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut notes = Vec::new();
    let represented_sketches = represented_sketch_features(histories, lanes);
    let metadata_ids = history_metadata_ids(histories);
    let features_by_id = crate::records::HistoryFeatures::new(histories);
    for lane in lanes {
        for entity in &mut lane.sketch_entities {
            entity.feature_ref = None;
            entity.links = None;
        }
        let names = FeatureObjectNames::new(&lane.names);
        let mut starts = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
            .filter_map(|feature| Some((names.of(feature)?.offset, feature.id.as_str())))
            .collect::<Vec<_>>();
        starts.sort_unstable_by_key(|left| left.0);
        for (index, &(start, feature_id)) in starts.iter().enumerate() {
            let end = starts.get(index + 1).map(|next| next.0);
            for entity in lane.sketch_entities.iter_mut().filter(|entity| {
                entity.offset() > start && end.is_none_or(|end| entity.offset() < end)
            }) {
                entity.feature_ref = Some(feature_id.to_owned());
            }
            for reference in lane.references.iter_mut().filter(|reference| {
                reference.offset > start && end.is_none_or(|end| reference.offset < end)
            }) {
                reference.feature_ref = Some(feature_id.to_owned());
            }
            for scalar in lane
                .scalars
                .iter_mut()
                .filter(|scalar| scalar.offset > start && end.is_none_or(|end| scalar.offset < end))
            {
                scalar.feature_ref = Some(feature_id.to_owned());
            }
        }
        bind_detached_legacy_sketch_objects(ctx, histories, &represented_sketches, lane)?;
        for pair in starts.windows(2) {
            let [(_, parent_id), (child_start, child_id)] = pair else {
                continue;
            };
            let (Some(parent), Some(child)) =
                (features_by_id.get(parent_id), features_by_id.get(child_id))
            else {
                continue;
            };
            if native_object_class(parent.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::Extrusion
                && !matches!(parent.xml_tag.as_str(), "Extrusion" | "Cut")
            {
                continue;
            }
            if !is_dissected_profile_feature(child) {
                continue;
            }
            let child_end = starts
                .iter()
                .find(|(offset, _)| offset > child_start)
                .map(|(offset, _)| *offset);
            for scalar in lane.scalars.iter_mut().filter(|scalar| {
                scalar.offset > *child_start
                    && child_end.is_none_or(|end| scalar.offset < end)
                    && scalar.feature_ref.as_deref() == Some(*child_id)
            }) {
                scalar.feature_ref = Some((*parent_id).to_owned());
            }
        }
        notes.extend(finalize_lane_bindings(ctx, histories, lane, linear)?);
    }
    Ok(notes)
}

/// Completes the bindings of `lane` under the part's linear tolerance
/// `linear`, and returns the loss notes of its sketch dimensions that form no
/// relation instance.
pub(crate) fn finalize_lane_bindings(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lane: &mut FeatureInputLane,
    linear: PositiveLength,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    normalize_indexed_curve_entities(lane);
    let mut marker_ids = HashMap::<String, HashMap<u32, Vec<(String, bool)>>>::new();
    for entity in &lane.sketch_entities {
        if let (Some(feature), Some(local_id)) = (&entity.feature_ref, entity.local_id()) {
            if !marker_ids.contains_key(feature.as_str()) {
                marker_ids.insert(feature.to_owned(), HashMap::new());
            }
            if let Some(by_local) = marker_ids.get_mut(feature.as_str()) {
                let candidates = by_local.entry(local_id).or_default();
                candidates.push((entity.id().to_owned(), entity.coordinates_m.is_some()));
            }
        }
    }
    for entity in &mut lane.sketch_entities {
        let Ok(offset) = usize::try_from(entity.offset()) else {
            continue;
        };
        let local_links =
            if let Some((local_ids, selector)) = marker_local_links(&lane.native_payload, offset) {
                let mut links = Vec::new();
                links.extend(local_ids);
                Some((links, selector))
            } else {
                coordinate_marker_local_links(&lane.native_payload, offset)
            };
        let Some((local_ids, selector)) = local_links else {
            continue;
        };
        let Some(owner) = &entity.feature_ref else {
            continue;
        };
        let mut links = Vec::new();
        for local_id in local_ids {
            let Some(entity_ref) = marker_ids
                .get(owner.as_str())
                .and_then(|by_local| by_local.get(&u32::from(local_id)))
                .and_then(|candidates| unique_marker_candidate(candidates))
            else {
                continue;
            };
            links.push(SketchInputLink {
                local_id,
                entity_ref: entity_ref.to_owned(),
            });
        }
        if let Some(links) = crate::records::SketchInputLinks::new(selector, links) {
            entity.links = Some(links);
        }
    }
    bind_resolved_curve_vertices(lane);
    let mut entities_by_feature = HashMap::<&str, Vec<&SketchInputEntity>>::new();
    for entity in &lane.sketch_entities {
        if let Some(feature) = entity.feature_ref.as_deref() {
            let entities = entities_by_feature.entry(feature).or_default();
            entities.push(entity);
        }
    }
    for scalar in &mut lane.scalars {
        let Some(entities) = scalar
            .feature_ref
            .as_deref()
            .and_then(|feature| entities_by_feature.get(feature))
        else {
            continue;
        };
        let resolved = resolve_scalar_operand_markers(entities.iter().copied(), &scalar.operands);
        for (operand, resolved) in scalar.operands.iter_mut().zip(resolved) {
            operand.entity_ref = resolved.map(|entity| entity.id().to_owned());
        }
    }
    let mut scalar_owners = HashMap::new();
    for scalar in &lane.scalars {
        scalar_owners.insert(scalar.id.as_str(), scalar.feature_ref.as_deref());
    }
    for binding in &mut lane.relation_bindings {
        binding.feature_ref = scalar_owners
            .get(binding.scalar_ref.as_str())
            .copied()
            .flatten()
            .map(str::to_owned);
    }
    let intervals = feature_intervals(histories, lane);
    lane.relation_bindings = relation_bindings(&lane.id, &lane.classes, &lane.scalars, &intervals)?;
    let relations = relation_instances(histories, lane, linear)?;
    lane.relation_instances = relations.instances;
    lane.body_selections = compact_body_selections(histories, lane)?;
    lane.edge_selections = compact_edge_selections(ctx, histories, lane)?;
    lane.surface_selections = compact_surface_selections(ctx, histories, lane)?;
    lane.generated_surface_identities = generated_surface_identities(lane)?;
    Ok(relations.notes)
}

fn represented_sketch_features(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashSet<String> {
    let metadata_ids = history_metadata_ids(histories);
    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut represented = HashSet::new();
    for lane in lanes {
        if is_supplemental_config_lane(lane) {
            continue;
        }
        let names = FeatureObjectNames::new(&lane.names);
        let mut objects = features
            .iter()
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
            .filter_map(|feature| Some((names.of(feature)?.offset, *feature)))
            .collect::<Vec<_>>();
        objects.sort_unstable_by_key(|(left, _)| *left);
        for (index, &(start, feature)) in objects.iter().enumerate() {
            if feature.xml_tag != "Sketch" {
                continue;
            }
            let end = objects.get(index + 1).map(|next| next.0);
            if lane.sketch_entities.iter().any(|entity| {
                entity.offset() > start
                    && end.is_none_or(|end| entity.offset() < end)
                    && entity.coordinates_m.is_some()
            }) {
                represented.insert(feature.id.clone());
            }
        }
    }
    represented
}

/// Binds the detached sketch objects of the supplemental lanes in `lanes`
/// again under the part's linear tolerance `linear`, and returns the loss
/// notes of their sketch dimensions that form no relation instance.
pub(crate) fn bind_unresolved_detached_sketch_objects(
    ctx: &DecodeContext<'_>,
    model_features: &[cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &mut [FeatureInputLane],
    linear: PositiveLength,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut unresolved = HashSet::new();
    for feature in model_features {
        if matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Unresolved
                    | cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
                ..
            })
        ) {
            if let Some(native) = feature.native_ref.as_deref() {
                unresolved.insert(native);
            }
        }
    }
    let mut represented = HashSet::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.xml_tag == "Sketch" && !unresolved.contains(feature.id.as_str()))
    {
        represented.insert(feature.id.clone());
    }
    let mut notes = Vec::new();
    for lane in lanes
        .iter_mut()
        .filter(|lane| is_supplemental_config_lane(lane))
    {
        bind_detached_legacy_sketch_objects(ctx, histories, &represented, lane)?;
        notes.extend(finalize_lane_bindings(ctx, histories, lane, linear)?);
    }
    Ok(notes)
}

pub(super) fn bind_detached_legacy_sketch_objects(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    represented: &HashSet<String>,
    lane: &mut FeatureInputLane,
) -> Result<(), cadmpeg_core::CodecError> {
    const OBJECT_GAP: u64 = 4096;

    if !is_supplemental_config_lane(lane) {
        return Ok(());
    }
    let limit = lane
        .classes
        .iter()
        .find(|class| class.name == "moFeatureDimHandle_c")
        .map_or_else(
            || u64_from_index(lane.native_payload.len()),
            |class| class.offset,
        );
    let relation_bindings = bind_detached_spatial_relation_objects(histories, represented, lane);
    let markers = lane
        .sketch_entities
        .iter()
        .filter(|entity| entity.offset() < limit)
        .filter(|entity| {
            relation_bindings
                .iter()
                .all(|(start, end, _)| entity.offset() < *start || entity.offset() >= *end)
        })
        .map(crate::records::SketchInputEntity::offset)
        .collect::<Vec<_>>();
    let Some(&first) = markers.first() else {
        return Ok(());
    };
    let mut starts = ctx.alloc_filled(1, first, "collect SLDPRT detached sketch starts")?;
    for pair in markers.windows(2) {
        if pair[1] >= pair[0] && pair[1] - pair[0] >= OBJECT_GAP {
            starts.push(pair[1]);
        }
    }

    let mut owners = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.xml_tag == "Sketch")
        .filter(|feature| {
            native_object_class(feature.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::OriginProfileFeature
        })
        .filter(|feature| !represented.contains(&feature.id))
        .filter(|feature| {
            relation_bindings
                .iter()
                .all(|(_, _, owner)| owner != &feature.id)
        })
        .filter_map(|feature| Some((feature.source_value()?, feature)))
        .collect::<Vec<_>>();
    owners.sort_unstable_by_key(|(left, _)| *left);
    if starts.len() != owners.len() {
        return Ok(());
    }

    for (index, (&start, (_, owner))) in starts.iter().zip(owners).enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(limit);
        for entity in lane
            .sketch_entities
            .iter_mut()
            .filter(|entity| entity.offset() >= start && entity.offset() < end)
        {
            entity.feature_ref = Some(owner.id.clone());
        }
        for reference in lane
            .references
            .iter_mut()
            .filter(|reference| reference.offset >= start && reference.offset < end)
        {
            reference.feature_ref = Some(owner.id.clone());
        }
        for scalar in lane
            .scalars
            .iter_mut()
            .filter(|scalar| scalar.offset >= start && scalar.offset < end)
        {
            scalar.feature_ref = Some(owner.id.clone());
        }
    }
    Ok(())
}

pub(super) fn spatial_relation_manager_ranges(lane: &FeatureInputLane) -> Vec<(u64, u64)> {
    let mut ranges = spatial_relation_manager_candidates(lane).collect::<Vec<_>>();
    ranges.sort_unstable_by(Ord::cmp);
    ranges.dedup();
    ranges
}

fn spatial_relation_manager_candidates(
    lane: &FeatureInputLane,
) -> impl Iterator<Item = (u64, u64)> + '_ {
    lane.classes
        .iter()
        .filter(|class| class.name == "sg3DPlaneHandle")
        .filter_map(|plane| {
            let start = lane
                .classes
                .iter()
                .filter(|class| class.name == "moRelMgr_c" && class.offset < plane.offset)
                .max_by_key(|class| class.offset)?
                .offset;
            let end = lane
                .classes
                .iter()
                .filter(|class| class.name == "suObList" && class.offset > plane.offset)
                .min_by_key(|class| class.offset)?
                .offset;
            (start < plane.offset && plane.offset < end).then_some((start, end))
        })
}

fn bind_detached_spatial_relation_objects(
    histories: &[crate::records::FeatureHistory],
    represented: &HashSet<String>,
    lane: &mut FeatureInputLane,
) -> Vec<(u64, u64, String)> {
    let ranges = spatial_relation_manager_ranges(lane);
    if ranges.is_empty() {
        return Vec::new();
    }
    let mut names = HashMap::new();
    for name in &lane.names {
        names.insert(name.id.as_str(), name.value.as_str());
    }
    let is_dimension_name = |name: &str| {
        name.strip_prefix('D').is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
    };
    let mut owners = Vec::new();
    'owner: for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("mo3DProfileFeature_c"))
        .filter(|feature| !represented.contains(&feature.id))
    {
        let mut dimensions = Vec::new();
        for (name, value) in feature
            .parameters
            .iter()
            .filter(|(name, _)| is_dimension_name(name.as_str()))
        {
            let Some(value) = crate::history::literals::parse_dimension_length_mm(value) else {
                continue 'owner;
            };
            dimensions.push((name.as_str(), value));
        }
        if dimensions.len() >= 3 {
            owners.push((feature, dimensions));
        }
    }
    let mut candidates = Vec::new();
    for &(start, end) in &ranges {
        let scalars = lane
            .scalars
            .iter()
            .filter(|scalar| scalar.offset > start && scalar.offset < end)
            .filter(|scalar| scalar.role != crate::records::FeatureInputScalarRole::Display)
            .filter_map(|scalar| {
                Some((
                    names.get(scalar.name.as_str()).copied()?,
                    scalar.value.get(),
                ))
            })
            .filter(|(name, _)| is_dimension_name(name))
            .collect::<Vec<_>>();
        for (owner, dimensions) in &owners {
            if !scalars
                .iter()
                .all(|(name, _)| dimensions.iter().any(|(candidate, _)| candidate == name))
                || !dimensions
                    .iter()
                    .all(|(name, _)| scalars.iter().any(|(candidate, _)| candidate == name))
            {
                continue;
            }
            let mut exact = true;
            for (name, expected_mm) in dimensions {
                if !scalars.iter().any(|(candidate, value_m)| {
                    candidate == name
                        && (value_m * 1000.0 - expected_mm.get()).abs()
                            <= expected_mm.get().abs().max(1.0)
                                * EPS_BINDINGS_BIND_DETACHED_SPATIAL_RELATION_OBJECTS_E9
                }) {
                    exact = false;
                    break;
                }
            }
            if exact {
                candidates.push((start, end, owner.id.as_str()));
            }
        }
    }
    let mut bound = Vec::new();
    for &(start, end, owner) in &candidates {
        if candidates
            .iter()
            .filter(|(candidate_start, candidate_end, _)| {
                *candidate_start == start && *candidate_end == end
            })
            .count()
            != 1
        {
            continue;
        }
        if candidates
            .iter()
            .filter(|(_, _, candidate_owner)| *candidate_owner == owner)
            .count()
            == 1
        {
            bound.push((start, end, owner.to_owned()));
        }
    }
    for (start, end, owner) in &bound {
        for entity in lane
            .sketch_entities
            .iter_mut()
            .filter(|entity| entity.offset() > *start && entity.offset() < *end)
        {
            entity.feature_ref = Some(owner.to_owned());
        }
        for reference in lane
            .references
            .iter_mut()
            .filter(|reference| reference.offset > *start && reference.offset < *end)
        {
            reference.feature_ref = Some(owner.to_owned());
        }
        for scalar in lane
            .scalars
            .iter_mut()
            .filter(|scalar| scalar.offset > *start && scalar.offset < *end)
        {
            scalar.feature_ref = Some(owner.to_owned());
        }
    }
    bound
}

pub(super) fn normalize_indexed_curve_entities(lane: &mut FeatureInputLane) {
    let terminal_lines = {
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let mut terminal = HashSet::new();
        for curve in &markers {
            if legacy_terminal_indexed_profile_line(&lane.native_payload, curve, &markers) {
                terminal.insert(curve.id().to_owned());
            }
        }
        terminal
    };
    for marker in &mut lane.sketch_entities {
        if terminal_lines.contains(marker.id()) {
            marker.reclassify(SketchInputKind::LineOrCircle);
        }
    }
    let mut endpoints = HashMap::<String, HashSet<u32>>::new();
    for curve in &lane.sketch_entities {
        let Some(feature) = curve.feature_ref.as_deref() else {
            continue;
        };
        let Some(offset) = index_from_u64(curve.offset()) else {
            continue;
        };
        let Some(indices) = wide_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            .or_else(|| compact_indexed_curve_endpoint_indices(&lane.native_payload, offset))
            .or_else(|| {
                extended_compact_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            })
            .or_else(|| compact_legacy_curve_endpoint_indices(&lane.native_payload, offset))
            .or_else(|| {
                alternate_current_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            })
        else {
            continue;
        };
        if !endpoints.contains_key(feature) {
            endpoints.insert(feature.to_owned(), HashSet::new());
        }
        if let Some(by_index) = endpoints.get_mut(feature) {
            for index in indices {
                by_index.insert(index);
            }
        }
    }
    let linked_endpoint_coordinates = {
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let mut coordinates = HashMap::new();
        for curve in &lane.sketch_entities {
            let Some(offsets) =
                current_reverse_incidence_endpoint_offsets(&lane.native_payload, curve, &markers)
            else {
                continue;
            };
            for offset in offsets {
                let Ok(native_offset) = usize::try_from(offset) else {
                    continue;
                };
                let Some((point, _)) = linked_profile_point(&lane.native_payload, native_offset)
                else {
                    continue;
                };
                coordinates.insert(offset, point);
            }
        }
        coordinates
    };
    for marker in &mut lane.sketch_entities {
        let Some((feature, index)) = marker.feature_ref.as_deref().zip(marker.object_index())
        else {
            continue;
        };
        if marker.coordinates_m.is_none() {
            marker.coordinates_m = linked_endpoint_coordinates.get(&marker.offset()).copied();
        }
        if (endpoints
            .get(feature)
            .is_some_and(|indices| indices.contains(&index))
            || linked_endpoint_coordinates.contains_key(&marker.offset()))
            && marker.coordinates_m.is_some()
        {
            marker.reclassify(SketchInputKind::Point);
        }
    }
}

fn bind_resolved_curve_vertices(lane: &mut FeatureInputLane) {
    let selected_axis_endpoints = {
        let mut markers_by_id = HashMap::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
        }
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(markers);
        let mut selected = HashSet::new();
        for curve in markers.iter().copied().filter(|curve| {
            index_from_u64(curve.offset()).is_some_and(|offset| {
                marker_is_selected_construction_line(&lane.native_payload, offset)
            })
        }) {
            for marker in
                marker_curve_endpoint_markers(&lane.native_payload, curve, &markers_by_id, &markers)
                    .into_iter()
                    .filter(|marker| marker.coordinates_m.is_some())
            {
                selected.insert(marker.id().to_owned());
            }
        }
        selected
    };
    for marker in &mut lane.sketch_entities {
        if selected_axis_endpoints.contains(marker.id()) {
            marker.reclassify(SketchInputKind::Point);
        }
    }
    loop {
        let mut markers_by_id = HashMap::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
        }
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(markers);
        let mut resolved_curves = HashSet::new();
        let mut resolved_endpoints = HashSet::new();
        for curve in markers.iter().copied().filter(|marker| {
            matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
        }) {
            let endpoints = marker_curve_endpoint_markers(
                &lane.native_payload,
                curve,
                &markers_by_id,
                &markers,
            );
            if endpoints.len() == 2 {
                resolved_curves.insert(curve.id().to_owned());
            }
            for marker in endpoints
                .into_iter()
                .filter(|marker| marker.coordinates_m.is_some())
            {
                resolved_endpoints.insert(marker.id().to_owned());
            }
        }
        let mut changed = false;
        for marker in &mut lane.sketch_entities {
            if marker.kind() != SketchInputKind::Point
                && resolved_endpoints.contains(marker.id())
                && !resolved_curves.contains(marker.id())
            {
                marker.reclassify(SketchInputKind::Point);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

#[cfg(test)]
mod bindings_tests;
