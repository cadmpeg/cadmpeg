//! Parameter scalar and compact selection projection.

use super::component_paths::{
    compact_body_selection_value, compact_edge_path_value, compact_edge_selection_set_value,
    component_path_feature, component_path_terminal_feature, ComponentPathEnd,
};
use super::drafts::{draft_operands_of, DraftAnchor};
use super::holes::feature_object_byte_ranges;
use super::is_class_token;
use super::parameters::{thin_revolve_scalar_unit, value_only_scalar_offset, ScalarUnit};
use super::relation_geometry::{
    owned_relation_parameters, relation_display_scalar_for_parameter, LaneIds,
    RELATION_DISPLAY_SCALAR_ID_PROPERTY, RELATION_PARAMETER_ID_PROPERTY,
    RELATION_PARAMETER_ROLE_DRIVING, RELATION_PARAMETER_ROLE_PROPERTY,
    RELATION_PARAMETER_ROLE_REFERENCE,
};
use super::relation_loci::same_dimension_length;
use super::scalars::FeatureObjectNames;
use super::selections::{
    cosmetic_thread_cylinder_marker_reference, variable_fillet_control_references,
    variable_fillet_dimension_index_for_feature,
};
use super::terminations::compact_surface_selection_value;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{Sketch, SketchEntity, SketchGeometryDefinition};
use crate::records::{
    FeatureInputEdgeSelection, FeatureInputLane, FeatureInputRelationFamily,
    FeatureInputRelationInstance, FeatureInputScalar, FeatureInputScalarRole,
    FeatureInputSurfaceSelection,
};
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_ir::design::feature::FeatureOperation as DesignOperation;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::features::edge_treatments::{FilletGroup, RadiusSpec, VariableRadius};
use cadmpeg_ir::features::patterns::PatternSeed;
use cadmpeg_ir::features::selections::{BodySelection, EdgeSelection, FaceSelection};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation, ParameterId, UnresolvedFamily};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::topology::Face;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

const EPS_PROJECTIONS_UNIQUE_CYLINDRICAL_FACE_E9: f64 = 1.0e-9;
const EPS_PROJECTIONS_UNIQUE_PLANAR_FACE_E8: f64 = 1.0e-8;
const EPS_PROJECTIONS_UNIQUE_PLANAR_FACE_E9: f64 = 1.0e-9;

fn reference_name(source_name: &str, offset: Option<u64>, suffix: Option<u32>) -> String {
    let offset = offset
        .map(|offset| format!(":{offset}"))
        .unwrap_or_default();
    let suffix = suffix
        .map(|suffix| format!(":{suffix}"))
        .unwrap_or_default();
    format!("{source_name}@reference{offset}{suffix}")
}

/// Design parameter names taken per owner.
#[derive(Default)]
struct ReferenceNames {
    taken: HashMap<cadmpeg_ir::features::FeatureId, HashSet<String>>,
    /// Where the offset search for an owner, source name and offset resumes.
    next_suffixes: HashMap<(cadmpeg_ir::features::FeatureId, String, u64), u32>,
}

impl ReferenceNames {
    fn insert(&mut self, owner: &cadmpeg_ir::features::FeatureId, name: String) {
        self.taken.entry(owner.clone()).or_default().insert(name);
    }

    fn is_taken(&self, owner: &cadmpeg_ir::features::FeatureId, name: &str) -> bool {
        self.taken
            .get(owner)
            .is_some_and(|names| names.contains(name))
    }

    /// The plain reference name for `source_name` if `owner` has not taken it,
    /// else the first free name with `offset`, then with `offset` and suffix
    /// 1, 2, and so on.
    ///
    /// Names are never released, so every name a search passed over stays
    /// taken and the next search for the same key resumes where this one
    /// stopped.
    fn free(
        &mut self,
        owner: &cadmpeg_ir::features::FeatureId,
        source_name: &str,
        offset: u64,
    ) -> Result<String, cadmpeg_core::CodecError> {
        let plain = reference_name(source_name, None, None);
        if !self.is_taken(owner, &plain) {
            return Ok(plain);
        }
        let mut suffix = self
            .next_suffixes
            .get(&(owner.clone(), source_name.to_owned(), offset))
            .copied()
            .unwrap_or(0);
        loop {
            let candidate =
                reference_name(source_name, Some(offset), (suffix != 0).then_some(suffix));
            if !self.is_taken(owner, &candidate) {
                self.next_suffixes
                    .insert((owner.clone(), source_name.to_owned(), offset), suffix);
                return Ok(candidate);
            }
            suffix = suffix.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "SLDPRT reference parameter name suffix overflows u32",
                )
            })?;
        }
    }
}

/// Bind each sketch that `read_from_profiles` admits and whose one profile is
/// one circle to the only sketch feature with a radius or diameter dimension
/// of that circle, and give the sketch that feature's name. A sketch read from
/// a feature's own records already has its feature, so `read_from_profiles`
/// admits only the sketches read from profile streams.
pub(super) fn bind_circular_profile_by_dimension(
    nodes: &mut [Node],
    sketches: &mut [Sketch],
    sketch_entities: &[SketchEntity],
    parameters: &[crate::design_read::parameters::Parameter],
    read_from_profiles: impl Fn(&Sketch) -> bool,
) {
    let mut proposals = Vec::new();
    for (sketch_index, sketch) in sketches.iter().enumerate() {
        if !read_from_profiles(sketch) {
            continue;
        }
        let [profile] = sketch.profiles.as_slice() else {
            continue;
        };
        let [entity_use] = profile.as_slice() else {
            continue;
        };
        let mut geometry = None;
        for entity in sketch_entities.iter().rev() {
            if entity.id() == &entity_use.entity {
                geometry = Some(&entity.geometry);
                break;
            }
        }
        let Some(SketchGeometryDefinition::Circle { radius, .. }) =
            geometry.map(crate::design_read::sketches::SketchGeometry::definition)
        else {
            continue;
        };
        let radius = radius.get();
        let mut matched = None;
        let mut ambiguous = false;
        for (feature_index, node) in nodes.iter().enumerate() {
            if !matches!(node.role, Role::Sketch(_)) {
                continue;
            }
            let mut matches_dimension = false;
            for parameter in parameters {
                if parameter.owner.as_ref() != Some(&node.id) {
                    continue;
                }
                let Some(ParameterValue::Length(value)) = &parameter.value else {
                    continue;
                };
                let expected = match parameter.display {
                    Some(DimensionDisplay::Radius) => value.get(),
                    Some(DimensionDisplay::Diameter) => value.get() * 0.5,
                    None => continue,
                };
                if same_dimension_length(expected, radius) {
                    matches_dimension = true;
                    break;
                }
            }
            if matches_dimension {
                if matched.is_some() {
                    ambiguous = true;
                    break;
                }
                matched = Some(feature_index);
            }
        }
        if !ambiguous {
            if let Some(feature_index) = matched {
                proposals.push((sketch_index, feature_index));
            }
        }
    }
    let mut feature_counts = HashMap::<usize, usize>::new();
    for &(_, feature_index) in &proposals {
        *feature_counts.entry(feature_index).or_default() += 1;
    }
    for (sketch_index, feature_index) in proposals {
        if feature_counts.get(&feature_index) != Some(&1) {
            continue;
        }
        let sketch_id = sketches[sketch_index].id.clone();
        let name_index = sketches.iter().position(|sketch| sketch.id == sketch_id);
        for node in nodes.iter_mut() {
            if node.sketch() == Some(&sketch_id) {
                node.role = Role::Sketch(None);
            }
        }
        let name = nodes[feature_index].name.clone();
        nodes[feature_index].role = Role::Sketch(Some(sketch_id));
        if let Some(index) = name_index {
            sketches[index].name = name;
        }
    }
}

/// Bind neutral parameters to uniquely owned native scalar records.
pub(crate) fn bind_parameter_scalars<'a>(
    parameters: &mut [crate::design_read::parameters::Parameter],
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut neutral_owners = HashMap::new();
    for node in nodes {
        neutral_owners.insert(&node.id, node.native_ref.as_str());
    }
    let native_features = crate::records::HistoryFeatures::new(histories);
    for lane in lanes {
        let mut length_scalars = HashSet::new();
        let mut angle_scalars = HashSet::new();
        let mut detached_scalars = HashSet::new();
        for relation in &lane.relation_instances {
            let Some(id) = relation.parameter_scalar_ref() else {
                continue;
            };
            let family = if relation.family == FeatureInputRelationFamily::Angle {
                &mut angle_scalars
            } else {
                &mut length_scalars
            };
            family.insert(id);
            let mut detached = false;
            for scalar in &lane.scalars {
                if scalar.id == id {
                    detached = scalar.operands.is_empty();
                    break;
                }
            }
            if detached && !detached_scalars.contains(id) {
                detached_scalars.insert(id);
            }
        }
        let mut names_by_id = HashMap::new();
        for name in &lane.names {
            names_by_id.insert(name.id.as_str(), name);
        }
        let object_names = FeatureObjectNames::new(&lane.names);
        let mut starts = Vec::<(Option<u64>, &crate::records::Feature)>::new();
        for feature in native_features.iter() {
            let start = object_names.of(feature).map(|name| name.offset);
            starts.push((start, feature));
        }
        starts.sort_by_key(|left| (left.0.is_none(), left.0));
        for (index, &(start, native_feature)) in starts.iter().enumerate() {
            let end = starts.get(index + 1).and_then(|next| next.0);
            for parameter in parameters.iter_mut() {
                let owner = parameter
                    .owner
                    .as_ref()
                    .and_then(|owner| neutral_owners.get(owner))
                    .copied();
                if owner != Some(native_feature.id.as_str()) || parameter.native_ref.is_some() {
                    continue;
                }
                let thin_unit = thin_revolve_scalar_unit(native_feature, &parameter.name);
                let thin_value_only = |scalar: &crate::records::FeatureInputScalar| {
                    thin_unit.is_some()
                        && names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                            value_only_scalar_offset(&lane.native_payload, name)
                                == usize::try_from(scalar.offset).ok()
                        })
                        && match scalar.archive_class {
                            None => true,
                            Some(crate::records::ArchiveParameterClass::Length) => {
                                thin_unit == Some(ScalarUnit::Length)
                            }
                            Some(crate::records::ArchiveParameterClass::Angle) => {
                                thin_unit == Some(ScalarUnit::Angle)
                            }
                            _ => false,
                        }
                };
                let mut scalars = Vec::new();
                for scalar in &lane.scalars {
                    let owned = match scalar.feature_ref.as_deref() {
                        Some(owner) => owner == native_feature.id,
                        None => {
                            start.is_some_and(|start| scalar.offset > start)
                                && end.is_none_or(|end| scalar.offset < end)
                        }
                    };
                    if !owned {
                        continue;
                    }
                    let name_matches = names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                        name.value == parameter.name
                            && (value_only_scalar_offset(&lane.native_payload, name)
                                != usize::try_from(scalar.offset).ok()
                                || thin_value_only(scalar))
                    });
                    if name_matches {
                        scalars.push(scalar);
                    }
                }
                let mut driving = Vec::new();
                for scalar in &scalars {
                    if scalar.role == FeatureInputScalarRole::Driving {
                        driving.push(*scalar);
                    }
                }
                let mut candidates = Vec::new();
                if driving.is_empty() {
                    for scalar in scalars {
                        if scalar.role == FeatureInputScalarRole::Native {
                            candidates.push(scalar);
                        }
                    }
                } else {
                    candidates = driving;
                }
                let mut compatible = Vec::new();
                for scalar in candidates {
                    let matches_value = thin_value_only(scalar)
                        || match parameter.value.as_ref() {
                            Some(crate::design_read::parameters::ParameterValue::Integer(
                                expected,
                            )) => {
                                let Some(expected) =
                                    crate::history::parameters::eval::exact_integer_f64(*expected)
                                else {
                                    continue;
                                };
                                if length_scalars.contains(scalar.id.as_str())
                                    || angle_scalars.contains(scalar.id.as_str())
                                {
                                    same_dimension_length(scalar.value.get() * 1000.0, expected)
                                } else {
                                    scalar.value.get() == expected
                                }
                            }
                            Some(crate::design_read::parameters::ParameterValue::Boolean(
                                expected,
                            )) => {
                                let expected = if *expected { 1.0 } else { 0.0 };
                                if length_scalars.contains(scalar.id.as_str())
                                    || angle_scalars.contains(scalar.id.as_str())
                                {
                                    same_dimension_length(scalar.value.get() * 1000.0, expected)
                                } else {
                                    scalar.value.get() == expected
                                }
                            }
                            _ => true,
                        };
                    if matches_value {
                        compatible.push(scalar);
                    }
                }
                if let [scalar] = compatible.as_slice() {
                    parameter.native_ref = Some(scalar.id.clone());
                    let scalar_is_detached = detached_scalars.contains(scalar.id.as_str());
                    let scalar_is_untyped_real = matches!(
                        parameter.value,
                        Some(crate::design_read::parameters::ParameterValue::Real(_))
                    ) && !scalar_is_detached;
                    if scalar_is_detached && length_scalars.contains(scalar.id.as_str()) {
                        parameter.expression = crate::history::literals::format_length_mm(
                            cadmpeg_ir::scalar::Length::new(scalar.value.get() * 1000.0)
                                .ok_or_else(|| {
                                    cadmpeg_core::CodecError::Malformed(
                                        "SolidWorks projected length must be finite".into(),
                                    )
                                })?,
                        );
                    } else if scalar_is_detached && angle_scalars.contains(scalar.id.as_str()) {
                        parameter.expression = crate::history::literals::format_angle_rad(
                            cadmpeg_ir::scalar::Angle::from_assigned_real(scalar.value),
                        );
                    }
                    let exact = scalar.archive_class;
                    let evaluated = if exact == Some(crate::records::ArchiveParameterClass::Length)
                        || (thin_value_only(scalar) && thin_unit == Some(ScalarUnit::Length))
                        || (length_scalars.contains(scalar.id.as_str()) && !scalar_is_untyped_real)
                    {
                        Some(crate::design_read::parameters::ParameterValue::Length(
                            cadmpeg_ir::scalar::Length::new(scalar.value.get() * 1000.0)
                                .ok_or_else(|| {
                                    cadmpeg_core::CodecError::Malformed(
                                        "SolidWorks projected length must be finite".into(),
                                    )
                                })?,
                        ))
                    } else if exact == Some(crate::records::ArchiveParameterClass::Angle)
                        || (thin_value_only(scalar) && thin_unit == Some(ScalarUnit::Angle))
                        || (angle_scalars.contains(scalar.id.as_str()) && !scalar_is_untyped_real)
                    {
                        Some(crate::design_read::parameters::ParameterValue::Angle(
                            cadmpeg_ir::scalar::Angle::from_assigned_real(scalar.value),
                        ))
                    } else {
                        match parameter.value.as_ref() {
                            Some(crate::design_read::parameters::ParameterValue::Length(_)) => {
                                Some(crate::design_read::parameters::ParameterValue::Length(
                                    cadmpeg_ir::scalar::Length::new(scalar.value.get() * 1000.0)
                                        .ok_or_else(|| {
                                            cadmpeg_core::CodecError::Malformed(
                                                "SolidWorks projected length must be finite".into(),
                                            )
                                        })?,
                                ))
                            }
                            Some(crate::design_read::parameters::ParameterValue::Angle(_)) => {
                                Some(crate::design_read::parameters::ParameterValue::Angle(
                                    cadmpeg_ir::scalar::Angle::from_assigned_real(scalar.value),
                                ))
                            }
                            Some(crate::design_read::parameters::ParameterValue::Real(_)) => Some(
                                crate::design_read::parameters::ParameterValue::Real(scalar.value),
                            ),
                            _ => None,
                        }
                    };
                    if let Some(evaluated) = evaluated {
                        parameter.value = Some(evaluated);
                    }
                }
            }
        }
    }

    Ok(())
}

/// Materialize evaluated relation dimensions that have no driving scalar.
///
/// A display scalar is a measurement, not a writable native parameter. Keep
/// its relation and scalar identities in parameter properties so later
/// relation projection can join the derived value without assigning a
/// display record to `native_ref`.
pub(crate) fn synthesize_display_relation_parameters<'a>(
    parameters: &mut Vec<Parameter>,
    nodes: &[Node],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut lane_refs = Vec::new();
    for lane in lanes {
        lane_refs.push(lane);
    }
    let owned = owned_relation_parameters(nodes, parameters, lane_refs.iter().copied());
    let mut features_by_native_ref = HashMap::new();
    for node in nodes {
        features_by_native_ref.insert(node.native_ref.as_str(), node);
    }
    let mut relation_ids = HashSet::new();
    let mut parameter_ids = HashSet::new();
    let mut names = ReferenceNames::default();
    let mut next_ordinals = HashMap::<cadmpeg_ir::features::FeatureId, u32>::new();
    for parameter in parameters.iter() {
        if let Some(relation_id) = parameter.properties.get(RELATION_PARAMETER_ID_PROPERTY) {
            if !relation_ids.contains(relation_id.as_str()) {
                relation_ids.insert(relation_id.clone());
            }
        }
        if !parameter_ids.contains(&parameter.id) {
            parameter_ids.insert(parameter.id.clone());
        }
        let Some(owner) = parameter.owner.as_ref() else {
            continue;
        };
        names.insert(owner, parameter.name.clone());
        let next = if parameter.ordinal == u32::MAX {
            parameter.ordinal
        } else {
            parameter.ordinal + 1
        };
        if let Some(current) = next_ordinals.get_mut(owner) {
            *current = (*current).max(next);
        } else {
            next_ordinals.insert(owner.clone(), next);
        }
    }

    for lane in lane_refs {
        // Name lookup keeps the first directory record at a repeated identity.
        let mut names_by_id = HashMap::<&str, &str>::new();
        for name in &lane.names {
            names_by_id
                .entry(name.id.as_str())
                .or_insert(name.value.as_str());
        }
        let ids = LaneIds::new(lane);
        for relation in &lane.relation_instances {
            if relation.parameter_scalar_ref().is_some()
                || owned.get(&relation.id).is_some_and(Option::is_some)
                || relation_ids.contains(&relation.id)
            {
                continue;
            }
            let Some(scalar) = relation_display_scalar_for_parameter(relation, &ids) else {
                continue;
            };
            let Some(feature) = features_by_native_ref.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let Some(source_name) = names_by_id
                .get(scalar.name.as_str())
                .copied()
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let Some((value, display, expression)) =
                relation_display_parameter_value(relation.family, scalar.value.get())
            else {
                continue;
            };
            let owner = &feature.id;
            let current_ordinal = next_ordinals.get(owner).copied().unwrap_or(0);
            let Some(next_ordinal) = current_ordinal.checked_add(1) else {
                continue;
            };
            if let Some(ordinal) = next_ordinals.get_mut(owner) {
                *ordinal = next_ordinal;
            } else {
                next_ordinals.insert(owner.clone(), next_ordinal);
            }
            let candidate = names.free(owner, source_name, relation.offset)?;
            let relation_key = relation
                .id
                .rsplit_once('#')
                .map_or(relation.id.as_str(), |(_, key)| key);
            let Ok(relation_key) = cadmpeg_ir::ids::IdentityKey::try_new(relation_key.to_owned())
            else {
                continue;
            };
            let id_text = format!("sldprt:model:parameter#reference:{relation_key}");
            let Ok(id) = ParameterId::mint(id_text) else {
                continue;
            };
            if parameter_ids.contains(&id) {
                continue;
            }
            parameter_ids.insert(id.clone());
            let mut properties = BTreeMap::new();
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ID_PROPERTY),
                relation.id.clone(),
            );
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_DISPLAY_SCALAR_ID_PROPERTY),
                scalar.id.clone(),
            );
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ROLE_PROPERTY),
                RELATION_PARAMETER_ROLE_REFERENCE.into(),
            );
            properties.insert(
                cadmpeg_core::nonblank_literal!("source_name"),
                source_name.to_string(),
            );
            parameters.push(Parameter {
                id,
                owner: Some(owner.clone()),
                ordinal: current_ordinal,
                name: candidate.clone(),
                expression,
                display,
                value: Some(value),
                dependencies: Vec::new(),
                properties,
                pmi: None,
                native_ref: None,
            });
            names.insert(owner, candidate);
            if !relation_ids.contains(relation.id.as_str()) {
                relation_ids.insert(relation.id.clone());
            }
        }
    }
    Ok(())
}

fn relation_display_parameter_value(
    family: FeatureInputRelationFamily,
    value: f64,
) -> Option<(ParameterValue, Option<DimensionDisplay>, String)> {
    Some(match family {
        FeatureInputRelationFamily::Angle => {
            let angle = Angle::new(value)?;
            (
                ParameterValue::Angle(angle),
                None,
                crate::history::literals::format_angle_rad(angle),
            )
        }
        FeatureInputRelationFamily::CircleDiameter => {
            let millimetres = Length::new(value * 1000.0)?;
            (
                ParameterValue::Length(millimetres),
                Some(DimensionDisplay::Diameter),
                format!(
                    "<MOD-DIAM>{}",
                    crate::history::literals::format_length_mm(millimetres)
                ),
            )
        }
        FeatureInputRelationFamily::LineLineDistance
        | FeatureInputRelationFamily::PointPointDistance
        | FeatureInputRelationFamily::PointLineDistance
        | FeatureInputRelationFamily::PointPointHorizontalDistance
        | FeatureInputRelationFamily::PointPointVerticalDistance => {
            let millimetres = Length::new(value * 1000.0)?;
            (
                ParameterValue::Length(millimetres),
                None,
                crate::history::literals::format_length_mm(millimetres),
            )
        }
    })
}

#[derive(Clone, Copy)]
struct RelationDriver<'a> {
    relation: &'a FeatureInputRelationInstance,
    scalar: &'a FeatureInputScalar,
}

fn owned_driving_scalars<'a>(
    ownership: &HashMap<String, Option<ParameterId>>,
    lanes: &'a [FeatureInputLane],
) -> HashMap<ParameterId, Option<RelationDriver<'a>>> {
    let mut drivers = HashMap::<ParameterId, Option<RelationDriver<'a>>>::new();
    for lane in lanes {
        for relation in &lane.relation_instances {
            let Some(Some(parameter)) = ownership.get(&relation.id) else {
                continue;
            };
            let candidate = (|| {
                let source = relation.parameter_scalar_ref()?;
                let mut matches = lane.scalars.iter().filter(|scalar| scalar.id == source);
                let (Some(scalar), None) = (matches.next(), matches.next()) else {
                    return None;
                };
                (scalar.role == FeatureInputScalarRole::Driving
                    && scalar.feature_ref.as_deref() == Some(relation.feature_ref.as_str())
                    && scalar.parent == lane.id
                    && scalar.value.get() >= 0.0)
                    .then_some(RelationDriver { relation, scalar })
            })();
            drivers
                .entry(parameter.clone())
                .and_modify(|previous| {
                    if !matches!((*previous, candidate), (Some(first), Some(second))
                        if first.scalar.id == second.scalar.id)
                    {
                        *previous = None;
                    }
                })
                .or_insert(candidate);
        }
    }
    drivers
}

/// Apply relation-defined units and evaluated driving values to owned parameters.
pub(crate) fn type_display_relation_parameters(
    parameters: &mut [crate::design_read::parameters::Parameter],
    nodes: &[Node],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let ownership = owned_relation_parameters(nodes, parameters, lanes);
    let drivers = owned_driving_scalars(&ownership, lanes);
    let mut families = HashMap::<&cadmpeg_ir::features::ParameterId, HashSet<_>>::new();
    for relation in lanes.iter().flat_map(|lane| &lane.relation_instances) {
        if let Some(Some(parameter)) = ownership.get(&relation.id) {
            let family_set = families.entry(parameter).or_default();
            family_set.insert(relation.family);
        }
    }
    for parameter in parameters {
        let Some(families) = families.get(&parameter.id) else {
            continue;
        };
        let mut families = families.iter();
        let (Some(&family), None) = (families.next(), families.next()) else {
            continue;
        };
        if matches!(
            family,
            FeatureInputRelationFamily::PointPointDistance
                | FeatureInputRelationFamily::PointLineDistance
        ) && parameter.native_ref.is_none()
            && matches!(parameter.value, Some(ParameterValue::Real(_)))
            && parameter.dependencies.is_empty()
            && parameter
                .expression
                .trim()
                .parse::<f64>()
                .is_ok_and(f64::is_finite)
        {
            if let Some(driver) = drivers
                .get(&parameter.id)
                .copied()
                .flatten()
                .filter(|driver| parameter.value != Some(ParameterValue::Real(driver.scalar.value)))
            {
                if let Some((value, display, expression)) =
                    relation_display_parameter_value(family, driver.scalar.value.get())
                {
                    parameter.value = Some(value);
                    parameter.expression = expression;
                    parameter.native_ref = Some(driver.scalar.id.clone());
                    parameter.display = parameter.display.or(display);
                    parameter.properties.insert(
                        cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ID_PROPERTY),
                        driver.relation.id.clone(),
                    );
                    parameter.properties.insert(
                        cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ROLE_PROPERTY),
                        RELATION_PARAMETER_ROLE_DRIVING.into(),
                    );
                }
            }
        }
        match family {
            FeatureInputRelationFamily::Angle => {
                // Every relation that owns the parameter is an angle relation.
                if let Some(crate::design_read::parameters::ParameterValue::Real(value)) =
                    parameter.value
                {
                    let angle = cadmpeg_ir::scalar::Angle::from_assigned_real(value);
                    parameter.expression = crate::history::literals::format_angle_rad(angle);
                    parameter.value =
                        Some(crate::design_read::parameters::ParameterValue::Angle(angle));
                }
            }
            FeatureInputRelationFamily::LineLineDistance
            | FeatureInputRelationFamily::PointPointDistance
            | FeatureInputRelationFamily::PointLineDistance
            | FeatureInputRelationFamily::PointPointHorizontalDistance
            | FeatureInputRelationFamily::PointPointVerticalDistance
            | FeatureInputRelationFamily::CircleDiameter => {
                if let Some(crate::design_read::parameters::ParameterValue::Real(value)) =
                    parameter.value
                {
                    let value =
                        cadmpeg_ir::scalar::Length::new(value.get() * 1000.0).ok_or_else(|| {
                            cadmpeg_core::CodecError::Malformed(
                                "SolidWorks projected length must be finite".into(),
                            )
                        })?;
                    parameter.expression = if family == FeatureInputRelationFamily::CircleDiameter {
                        format!(
                            "<MOD-DIAM>{}",
                            crate::history::literals::format_length_mm(value)
                        )
                    } else {
                        crate::history::literals::format_length_mm(value)
                    };
                    parameter.value = Some(crate::design_read::parameters::ParameterValue::Length(
                        value,
                    ));
                }
                if let Some(crate::design_read::parameters::ParameterValue::Integer(value)) =
                    parameter.value.as_ref()
                {
                    let Some(value) = crate::history::parameters::eval::exact_integer_f64(*value)
                    else {
                        continue;
                    };
                    let value = cadmpeg_ir::scalar::Length::new(value).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?;
                    parameter.expression = if family == FeatureInputRelationFamily::CircleDiameter {
                        format!(
                            "<MOD-DIAM>{}",
                            crate::history::literals::format_length_mm(value)
                        )
                    } else {
                        crate::history::literals::format_length_mm(value)
                    };
                    parameter.value = Some(crate::design_read::parameters::ParameterValue::Length(
                        value,
                    ));
                }
                if family == FeatureInputRelationFamily::CircleDiameter
                    && matches!(
                        parameter.value,
                        Some(crate::design_read::parameters::ParameterValue::Length(_))
                    )
                    && parameter.display.is_none()
                {
                    parameter.display =
                        Some(crate::design_read::parameters::DimensionDisplay::Diameter);
                }
            }
        }
    }

    Ok(())
}

pub(crate) fn project_compact_body_selections(
    features: &mut [cadmpeg_ir::features::Feature],
    lanes: &[FeatureInputLane],
) {
    for feature in features {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let mut selected = None;
        let mut duplicate = false;
        for selection in lanes.iter().flat_map(|lane| &lane.body_selections) {
            if selection.feature_ref == native_ref && selected.replace(selection).is_some() {
                duplicate = true;
                break;
            }
        }
        let Some(selection) = selected.filter(|_| !duplicate) else {
            continue;
        };
        feature.evaluation.edit(|definition, _| {
            let (bodies, mode) = match definition {
                FeatureDefinition::Operation(FeatureOperation::DeleteBody { bodies, mode }) => {
                    (bodies, Some(mode))
                }
                FeatureDefinition::Operation(FeatureOperation::MoveBody { bodies, .. }) => {
                    (bodies, None)
                }
                _ => return,
            };
            if matches!(
                bodies,
                cadmpeg_ir::features::selections::BodySelection::Unresolved
            ) {
                let mut ids = Vec::new();
                for id in &selection.local_body_ids {
                    ids.push(id.to_string());
                }
                let Ok(selection) = cadmpeg_ir::features::selections::BodySelection::local(
                    ids,
                    compact_body_selection_value(&selection.local_body_ids),
                ) else {
                    return;
                };
                *bodies = selection;
            }
            if let Some(mode) = mode {
                if matches!(
                    *mode,
                    cadmpeg_ir::features::operation_settings::BodyRetentionMode::Unresolved
                ) {
                    if let Some(native_mode) = selection.mode {
                        *mode = crate::history::project::modify::stated_retention(native_mode);
                    }
                }
            }
        });
    }
}

pub(crate) fn project_compact_edge_selections(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let feature_ids_by_native = compact_edge_feature_ids(features);
    project_compact_edge_selections_with_ids(features, &feature_ids_by_native, histories, lanes)
}

/// Feature ids by native ref, for compact edge selection; a repeated native
/// ref keeps its last feature.
pub(crate) fn compact_edge_feature_ids(
    features: &[cadmpeg_ir::features::Feature],
) -> HashMap<String, cadmpeg_ir::features::FeatureId> {
    let mut feature_ids_by_native = HashMap::new();
    for feature in features {
        let Some(native_ref) = feature.native_ref.as_ref() else {
            continue;
        };
        let id = feature.id.clone();
        if let Some(previous) = feature_ids_by_native.get_mut(native_ref) {
            *previous = id;
            continue;
        }
        feature_ids_by_native.insert(native_ref.to_owned(), id);
    }
    feature_ids_by_native
}

/// Project the lanes' compact edge selections into `features`, resolving
/// producer refs through `feature_ids_by_native`, which may cover features
/// outside `features`.
pub(crate) fn project_compact_edge_selections_with_ids(
    features: &mut [cadmpeg_ir::features::Feature],
    feature_ids_by_native: &HashMap<String, cadmpeg_ir::features::FeatureId>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut selections = HashMap::<&str, Vec<&FeatureInputEdgeSelection>>::new();
    for selection in lanes.iter().flat_map(|lane| &lane.edge_selections) {
        let group = selections
            .entry(selection.feature_ref.as_str())
            .or_default();
        group.push(selection);
    }
    let mut fillet_objects = None;
    for feature in features {
        let feature_id = &feature.id;
        let dependencies = &mut feature.dependencies;
        let native_ref = feature.native_ref.as_deref();
        let mut edit_result = Ok(());
        feature.evaluation.edit(|definition, _| {
            edit_result = (|| -> Result<(), cadmpeg_core::CodecError> {
            let Some(native_ref) = native_ref else {
                return Ok(());
            };
            let Some(edge_selections) = selections
                .get(native_ref)
                .filter(|selections| !selections.is_empty())
            else {
                return Ok(());
            };
            let projected_edges = |selections: &[&FeatureInputEdgeSelection]| -> Result<_, cadmpeg_core::CodecError> {
                let selections = operand_selections(selections);
                let native = compact_edge_selection_set_value(&selections);
                match compact_generated_edges(&selections, feature_ids_by_native) {
                    Some(generated) if !generated.is_empty() => {
                        EdgeSelection::generated(generated, native)
                            .map_err(cadmpeg_core::CodecError::malformed)
                    }
                    _ => Ok(EdgeSelection::Native(native)),
                }
            };
            if let Some((existing_edges, tangency_weight)) =
                sole_unresolved_fillet_group(definition)
            {
                let fillet_objects = fillet_objects
                    .get_or_insert_with(|| VariableFilletObjects::new(histories, lanes));
                if let Some(radius_groups) =
                    variable_fillet_radius_groups(native_ref, fillet_objects, edge_selections, None)
                {
                    let unresolved_edges = matches!(existing_edges, EdgeSelection::Unresolved);
                    if unresolved_edges || radius_groups.len() == 1 {
                        let mut replacement_groups = Vec::new();
                        let mut carried_edges = match &mut *definition {
                            FeatureDefinition::Operation(FeatureOperation::Fillet { groups })
                                if !unresolved_edges => groups
                                    .iter_mut()
                                    .next()
                                    .map(|group| std::mem::replace(&mut group.edges, EdgeSelection::Unresolved)),
                            _ => None,
                        };
                        for RadiusSelectionGroup { stations, selections } in radius_groups {
                            let radii = stations.into_iter().map(|station| VariableRadius {
                                parameter: station.position,
                                radius: Length::from(station.radius),
                            });
                            let Ok(points) =
                                cadmpeg_ir::features::edge_treatments::VariableRadii::new(
                                    radii.collect(),
                                )
                            else {
                                return Ok(());
                            };
                            let radius = RadiusSpec::Variable { points };
                            let edges = if unresolved_edges {
                                projected_edges(&selections)?
                            } else {
                                carried_edges.take().ok_or_else(|| {
                                    cadmpeg_core::CodecError::malformed(
                                        "SLDPRT fillet replacement has no carried edges",
                                    )
                                })?
                            };
                            replacement_groups.push(FilletGroup { edges, radius, tangency_weight });
                        }
                        *definition = FeatureDefinition::Operation(FeatureOperation::Fillet {
                            groups: replacement_groups
                                .try_into()
                                .map_err(cadmpeg_core::CodecError::malformed)?,
                        });
                    }
                }
            }
            match &mut *definition {
                FeatureDefinition::Operation(FeatureOperation::Fillet { groups }) => {
                    for group in groups.iter_mut().filter(|group| matches!(group.edges, EdgeSelection::Unresolved)) {
                        group.edges = projected_edges(edge_selections)?;
                    }
                }
                FeatureDefinition::Operation(FeatureOperation::Chamfer { groups, .. }) => {
                    for group in groups.iter_mut() {
                        group.edges = projected_edges(edge_selections)?;
                    }
                }
                _ => return Ok(()),
            }
            for dependency in edge_selections
                .iter()
                .flat_map(|selection| &selection.producer_feature_refs)
                .filter_map(|native| feature_ids_by_native.get(native))
            {
                if dependency != feature_id {
                    dependencies.insert(dependency.clone());
                }
            }
            Ok(())
            })();
        });
        edit_result?;
    }

    Ok(())
}

/// Charge one loss for each fillet or chamfer of `features` that names its
/// edges by generated-edge paths and whose paths do not all settle their
/// generating sketch entities: a path settles when each entry names an end
/// face or a side face that `generators` joins to a profile line.
pub(crate) fn note_blend_edge_generators(
    features: &[cadmpeg_ir::design::feature::Feature],
    lanes: &[crate::records::FeatureInputLane],
    histories: &[crate::records::FeatureHistory],
    generators: &super::side_generators::SideGenerators,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let history = crate::records::HistoryFeatures::new(histories);
    let settled = |feature: &cadmpeg_ir::design::feature::Feature| -> bool {
        let Some(native) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            return false;
        };
        let owned = lanes
            .iter()
            .flat_map(|lane| &lane.edge_selections)
            .filter(|selection| selection.feature_ref == native)
            .collect::<Vec<_>>();
        let operands = operand_selections(&owned);
        !operands.is_empty()
            && operands.iter().all(|selection| {
                let classes = lanes
                    .iter()
                    .find(|lane| lane.id == selection.parent)
                    .and_then(super::side_generators::SurfaceClasses::of);
                let source = selection
                    .terminal_feature_ref
                    .as_deref()
                    .and_then(|record| history.get(record))
                    .and_then(crate::records::Feature::source_value);
                matches!((classes, source), (Some(classes), Some(source))
                    if generators.settle(selection, &classes, source))
            })
    };
    for feature in features {
        let named = match &feature.definition.operation {
            DesignOperation::Fillet(fillet) => fillet.sets.iter().any(|set| {
                matches!(set, FilletSet::Edges { edges, .. }
                    if matches!(edges.picks, Picks::Named(_)))
            }),
            DesignOperation::Chamfer(chamfer) => {
                let mut sets = chamfer.sets.iter();
                sets.any(|set| matches!(set.edges.picks, Picks::Named(_)))
            }
            _ => false,
        };
        if named
            && feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .is_some_and(|native| {
                    let mut owned = lanes
                        .iter()
                        .flat_map(|lane| &lane.edge_selections)
                        .filter(|selection| selection.feature_ref == native)
                        .peekable();
                    owned.peek().is_some() && owned.all(|selection| selection.mark_reference)
                })
        {
            let name = feature
                .name
                .as_deref()
                .or(feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str))
                .unwrap_or(feature.id.as_str());
            losses.push(
                crate::loss::SldprtLossCode::FeatureBlendMarkReferencesAssumed.note(format!(
                    "every edge vector of {name} lies inside a mark record; the record's edge \
                     references are taken as the edges the feature blends"
                )),
            );
        }
        if named && !settled(feature) {
            let name = feature
                .name
                .as_deref()
                .or(feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str))
                .unwrap_or(feature.id.as_str());
            losses.push(
                crate::loss::SldprtLossCode::FeatureBlendEdgeGeneratorUnstated.note(format!(
                    "the edges of {name} are named by feature-local component paths; the sketch \
                     entities that generate some of them are not established"
                )),
            );
        }
    }
}

/// The selections of `selections` that are operands of their feature: those
/// outside a `moPMarkRecord_c`, whose own edge references are the record's.
/// A feature with no selection outside a record keeps them all.
pub(crate) fn operand_selections<'a>(
    selections: &[&'a FeatureInputEdgeSelection],
) -> Vec<&'a FeatureInputEdgeSelection> {
    let operands = selections
        .iter()
        .copied()
        .filter(|selection| !selection.mark_reference)
        .collect::<Vec<_>>();
    if operands.is_empty() {
        selections.to_vec()
    } else {
        operands
    }
}

/// The distinct generated edges a compact selection set names, in selection
/// order, or `None` when a selection names no generated edge.
fn compact_generated_edges(
    selections: &[&FeatureInputEdgeSelection],
    feature_ids_by_native: &HashMap<String, cadmpeg_ir::features::FeatureId>,
) -> Option<Vec<cadmpeg_ir::features::selections::GeneratedEdgeRef>> {
    let mut generated = Vec::new();
    let mut seen = HashSet::new();
    for selection in selections {
        let feature_id = feature_ids_by_native.get(selection.terminal_feature_ref.as_ref()?)?;
        let local_id = compact_edge_path_value(selection);
        if !seen.insert((feature_id, local_id.clone())) {
            continue;
        }
        generated.push(
            cadmpeg_ir::features::selections::GeneratedEdgeRef::new(feature_id.clone(), local_id)
                .ok()?,
        );
    }
    Some(generated)
}

/// One radius of a variable fillet along the chain of its edges: the
/// position, 0 at the start and 1 at the end, and the dimension that holds
/// the radius.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RadiusStation {
    pub(crate) position: f64,
    pub(crate) dimension: String,
    pub(crate) radius: PositiveLength,
}

/// The edges of a variable fillet that share their radii.
#[derive(Debug)]
pub(crate) struct RadiusSelectionGroup<'a> {
    pub(crate) stations: Vec<RadiusStation>,
    pub(crate) selections: Vec<&'a FeatureInputEdgeSelection>,
}

/// Variable fillet records and their histories' lane objects, indexed once
/// for every fillet a projection pass resolves.
pub(crate) struct VariableFilletObjects<'a> {
    lanes: &'a [FeatureInputLane],
    /// The first history holding each record id, and the first variable
    /// fillet with that id in it.
    fillets: HashMap<&'a str, (usize, &'a crate::records::Feature)>,
    /// The named objects, in every lane, of each history that holds a
    /// variable fillet.
    lane_objects: HashMap<usize, Vec<LaneObjects<'a>>>,
}

/// One lane's named history objects sorted by offset, with each record id's
/// first position.
struct LaneObjects<'a> {
    starts: Vec<(u64, &'a crate::records::Feature)>,
    first: HashMap<&'a str, usize>,
}

impl<'a> LaneObjects<'a> {
    fn new(features: &'a [crate::records::Feature], lane: &FeatureInputLane) -> Self {
        let names = FeatureObjectNames::new(&lane.names);
        let mut starts = Vec::new();
        for candidate in features {
            if let Some(name) = names.of(candidate) {
                starts.push((name.offset, candidate));
            }
        }
        starts.sort_unstable_by_key(|(left, _)| *left);
        let mut first = HashMap::new();
        for (index, (_, candidate)) in starts.iter().enumerate() {
            first.entry(candidate.id.as_str()).or_insert(index);
        }
        Self { starts, first }
    }
}

impl<'a> VariableFilletObjects<'a> {
    pub(crate) fn new(
        histories: &'a [crate::records::FeatureHistory],
        lanes: &'a [FeatureInputLane],
    ) -> Self {
        let mut first_history = HashMap::new();
        let mut fillets = HashMap::new();
        for (history_index, history) in histories.iter().enumerate() {
            for feature in &history.features {
                let id = feature.id.as_str();
                if *first_history.entry(id).or_insert(history_index) == history_index
                    && feature.kind.eq_ignore_ascii_case("VarFillet")
                {
                    fillets.entry(id).or_insert((history_index, feature));
                }
            }
        }
        let mut lane_objects = HashMap::new();
        for (index, _) in fillets.values() {
            lane_objects.entry(*index).or_insert_with(|| {
                let features = histories.get(*index).map(|history| &history.features[..]);
                let features = features.unwrap_or_default();
                let objects = lanes.iter().map(|lane| LaneObjects::new(features, lane));
                objects.collect()
            });
        }
        Self {
            lanes,
            fillets,
            lane_objects,
        }
    }

    fn fillet(&self, feature_ref: &str) -> Option<(usize, &'a crate::records::Feature)> {
        self.fillets.get(feature_ref).copied()
    }

    /// Each lane that names `feature_ref` among the history's objects, with
    /// the end of its object: the next object's start, else the payload end.
    fn object_ends(&self, history: usize, feature_ref: &str) -> Vec<(&'a FeatureInputLane, usize)> {
        let objects = self.lane_objects.get(&history).into_iter().flatten();
        self.lanes
            .iter()
            .zip(objects)
            .filter_map(|(lane, objects)| {
                let index = *objects.first.get(feature_ref)?;
                let end = objects
                    .starts
                    .get(index + 1)
                    .and_then(|(offset, _)| usize::try_from(*offset).ok())
                    .unwrap_or(lane.native_payload.len());
                Some((lane, end))
            })
            .collect()
    }
}

pub(crate) fn variable_fillet_radius_groups<'a>(
    feature_ref: &str,
    objects: &VariableFilletObjects<'_>,
    selections: &[&'a FeatureInputEdgeSelection],
    only: Option<&FeatureInputLane>,
) -> Option<Vec<RadiusSelectionGroup<'a>>> {
    let (history, feature) = objects.fillet(feature_ref)?;
    let mut parameter_names = HashSet::new();
    for name in feature.parameters.keys() {
        if variable_fillet_dimension_index_for_feature(feature, name.as_str()).is_some() {
            parameter_names.insert(name);
        }
    }
    if parameter_names.len() != feature.parameters.len() || parameter_names.len() < 2 {
        return None;
    }

    // A legacy VarFillet with exactly the two ordered controls 0 and 1 may
    // omit endpoint markers entirely. Its three-reference edge-control
    // roster supplies one feature-wide radius profile for every selected edge.
    // Require that roster shape and reject any endpoint-bearing reference so a
    // feature with several endpoint-specific profiles cannot enter this path.
    let has_legacy_edge_control_roster = selections.iter().any(|selection| {
        selection.references.len() == 3
            && selection.local_edge_ids.len() == selection.references.len()
            && selection
                .references
                .iter()
                .zip(&selection.local_edge_ids)
                .all(|(reference, local_id)| {
                    let [component] = reference.as_slice() else {
                        return false;
                    };
                    component.local_id == Some(*local_id)
                })
    });
    let has_endpoint_reference = selections
        .iter()
        .flat_map(|selection| selection.references.iter())
        .flat_map(|reference| reference.iter())
        .any(|component| component.instance == Some(0x8083));
    if parameter_names.len() == 2 && has_legacy_edge_control_roster && !has_endpoint_reference {
        let mut ordered_parameters = Vec::new();
        for name in &parameter_names {
            let index = variable_fillet_dimension_index_for_feature(feature, name.as_str())?;
            let radius = feature.parameters.get(*name).and_then(|value| {
                crate::history::literals::parse_positive_dimension_length_mm(value)
            })?;
            ordered_parameters.push((index, name.to_string(), radius));
        }
        ordered_parameters.sort_unstable_by_key(|(left, _, _)| *left);
        if ordered_parameters
            .iter()
            .enumerate()
            .all(|(expected, (actual, _, _))| expected == *actual)
        {
            let mut selections = selections.to_vec();
            selections.sort_unstable_by_key(|left| left.ordinal);
            return Some(vec![RadiusSelectionGroup {
                stations: ordered_stations(ordered_parameters)?,
                selections,
            }]);
        }
    }

    let mut vertex_radii = HashMap::<[u8; 12], (PositiveLength, String)>::new();
    let mut control_names = HashSet::<String>::new();
    let mut non_vertex_control_names = HashSet::<String>::new();
    let mut non_vertex_control_references = Vec::new();
    for (lane, object_end) in objects.object_ends(history, feature_ref) {
        if only.is_some_and(|only| only.id != lane.id) {
            continue;
        }
        let Some(controls) = variable_fillet_control_references(feature, lane, object_end) else {
            continue;
        };
        for super::selections::VariableFilletControl(name, references) in controls {
            let mut vertices = references
                .iter()
                .flat_map(|reference| reference.iter())
                .filter(|component| component.instance == Some(0x8083));
            match (vertices.next(), vertices.next()) {
                (Some(vertex), None) => {
                    if control_names.contains(&name) {
                        return None;
                    }
                    control_names.insert(name.clone());
                    let radius = feature.parameters.get(name.as_str()).and_then(|value| {
                        crate::history::literals::parse_positive_dimension_length_mm(value)
                    })?;
                    match vertex_radii.entry(*vertex.type_signature) {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert((radius, name));
                        }
                        std::collections::hash_map::Entry::Occupied(entry)
                            if !same_dimension_length(entry.get().0.get(), radius.get()) =>
                        {
                            return None;
                        }
                        std::collections::hash_map::Entry::Occupied(_) => {}
                    }
                }
                (None, None) => {
                    if !non_vertex_control_names.insert(name) {
                        return None;
                    }
                    non_vertex_control_references.extend(references);
                }
                _ => return None,
            }
        }
    }
    if vertex_radii.is_empty() {
        if parameter_names.len() != 2
            || !control_names.is_empty()
            || non_vertex_control_names.len() != parameter_names.len()
            || !parameter_names
                .iter()
                .all(|name| non_vertex_control_names.contains(name.as_str()))
            || non_vertex_control_references.is_empty()
        {
            return None;
        }
        let mut ordered_parameters = Vec::new();
        for name in &parameter_names {
            let index = variable_fillet_dimension_index_for_feature(feature, name.as_str())?;
            let radius = feature.parameters.get(*name).and_then(|value| {
                crate::history::literals::parse_positive_dimension_length_mm(value)
            })?;
            ordered_parameters.push((index, name.to_string(), radius));
        }
        ordered_parameters.sort_unstable_by_key(|(left, _, _)| *left);
        if ordered_parameters
            .iter()
            .enumerate()
            .any(|(expected, (actual, _, _))| expected != *actual)
            || selections.iter().any(|selection| {
                selection
                    .references
                    .iter()
                    .flat_map(|reference| reference.iter())
                    .any(|component| component.instance == Some(0x8083))
            })
        {
            return None;
        }
        for reference in &non_vertex_control_references {
            let mut present = false;
            for selected in selections
                .iter()
                .flat_map(|selection| selection.references.iter())
            {
                if selected == reference {
                    present = true;
                    break;
                }
            }
            if !present {
                return None;
            }
        }
        let mut selections = selections.to_vec();
        selections.sort_unstable_by_key(|left| left.ordinal);
        return Some(vec![RadiusSelectionGroup {
            stations: ordered_stations(ordered_parameters)?,
            selections,
        }]);
    }
    if control_names.len() != parameter_names.len()
        || !parameter_names
            .iter()
            .all(|name| control_names.contains(name.as_str()))
    {
        return None;
    }

    for signature in vertex_radii.keys() {
        let mut found = false;
        for component in selections
            .iter()
            .flat_map(|selection| selection.references.iter())
            .flat_map(|reference| reference.iter())
        {
            if component.instance == Some(0x8083) && component.type_signature == (*signature) {
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }

    let mut groups = Vec::<(
        [&(PositiveLength, String); 2],
        Vec<&FeatureInputEdgeSelection>,
    )>::new();
    let mut unassigned = Vec::new();
    for &selection in selections {
        let mut endpoints = selection
            .references
            .iter()
            .flat_map(|reference| reference.iter())
            .filter(|component| component.instance == Some(0x8083))
            .map(|component| component.type_signature);
        let first = endpoints.next();
        let second = endpoints.next();
        let third = endpoints.next();
        match (first, second, third) {
            (Some(first), Some(second), None) => {
                let (Some(first_radius), Some(second_radius)) =
                    (vertex_radii.get(&*first), vertex_radii.get(&*second))
                else {
                    return None;
                };
                let pair = [first_radius, second_radius];
                let same = |candidate: &[&(PositiveLength, String); 2]| {
                    candidate[0].0 == pair[0].0 && candidate[1].0 == pair[1].0
                };
                if let Some((_, grouped)) = groups.iter_mut().find(|(candidate, _)| same(candidate))
                {
                    grouped.push(selection);
                } else {
                    groups.push((pair, vec![selection]));
                }
            }
            (None, None, None) => {
                unassigned.push(selection);
            }
            _ => return None,
        }
    }
    if groups.len() == 1 {
        groups[0].1.append(&mut unassigned);
        groups[0].1.sort_unstable_by_key(|left| left.ordinal);
    } else if !unassigned.is_empty() {
        return None;
    }
    if groups.is_empty() {
        return None;
    }
    Some(
        groups
            .into_iter()
            .map(|(ends, selections)| RadiusSelectionGroup {
                stations: ends
                    .into_iter()
                    .zip([0.0, 1.0])
                    .map(|((radius, dimension), position)| RadiusStation {
                        position,
                        dimension: dimension.clone(),
                        radius: *radius,
                    })
                    .collect(),
                selections,
            })
            .collect(),
    )
}

/// The stations of a fillet whose dimensions are the radii of the two ends of
/// its one chain, in order. The places of more radii are unread.
fn ordered_stations(radii: Vec<(usize, String, PositiveLength)>) -> Option<Vec<RadiusStation>> {
    if radii.len() > 2 {
        return None;
    }
    radii
        .into_iter()
        .enumerate()
        .map(|(position, (_, dimension, radius))| {
            Some(RadiusStation {
                position: f64_from_index(position)?,
                dimension,
                radius,
            })
        })
        .collect()
}

pub(crate) fn project_compact_surface_selections(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    enum SelectionSlot<'a> {
        Face(&'a mut cadmpeg_ir::features::selections::FaceSelection),
        Vertex(&'a mut cadmpeg_ir::features::selections::VertexSelection),
    }
    let mut feature_ids_by_native = HashMap::new();
    for feature in features.iter() {
        let Some(native_ref) = feature.native_ref.as_ref() else {
            continue;
        };
        let id = feature.id.clone();
        if let Some(previous) = feature_ids_by_native.get_mut(native_ref) {
            *previous = id;
            continue;
        }
        feature_ids_by_native.insert(native_ref.to_owned(), id);
    }
    let mut history_features = Vec::new();
    for history in histories {
        for feature in &history.features {
            history_features.push(feature);
        }
    }
    let mut selections = HashMap::<&str, Vec<&FeatureInputSurfaceSelection>>::new();
    for selection in lanes.iter().flat_map(|lane| &lane.surface_selections) {
        let group = selections
            .entry(selection.feature_ref.as_str())
            .or_default();
        group.push(selection);
    }
    for feature in features.iter_mut() {
        let feature_id = &feature.id;
        let native_ref = feature.native_ref.as_deref();
        let dependencies = &mut feature.dependencies;
        let mut edit_result: Result<(), cadmpeg_core::CodecError> = Ok(());
        feature.evaluation.edit(|definition, _| {
            edit_result = (|| {
                'feature_edit: {

                    let Some(native_ref) = native_ref else {
                        break 'feature_edit;
                    };
                    let Some(feature_selections) = selections.get(native_ref).map(Vec::as_slice) else {
                        break 'feature_edit;
                    };
                    if let FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, .. }) =
                        definition
                    {
                        let class = history_features
                            .iter()
                            .find(|record| record.id == native_ref)
                            .and_then(|record| record.input_class.as_deref())
                            .map(crate::classification::native_object_class);
                        if matches!(class, Some(crate::classification::NativeClassKind::LinearPattern
                            | crate::classification::NativeClassKind::MirrorPattern))
                        {
                            // These paths may describe generated provenance and
                            // omit authored seeds. Retain the Native selection;
                            // a typed seed needs an independent complete roster.
                            break 'feature_edit;
                        }
                        if seeds
                            .iter()
                            .any(|seed| matches!(seed, PatternSeed::Feature(_)))
                        {
                            break 'feature_edit;
                        }
                        for selection in feature_selections {
                            let native = compact_surface_selection_value(&selection.components);
                            let generated = component_path_feature(
                                &selection.components,
                                &history_features,
                                &selection.feature_ref,
                                ComponentPathEnd::Trailing,
                            )
                            .and_then(|(component, producer)| {
                                feature_ids_by_native
                                    .get(producer.id.as_str())
                                    .zip(component.local_id.as_ref())
                            });
                            let seed = match generated {
                                Some((producer, local_id)) => {
                                    let producer_id = producer.clone();
                                    let local_id_text = local_id.to_string();
                                    let Ok(face) = cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text) else {
                                        let seed = PatternSeed::Faces(
                                            cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                        );
                                        if !seeds.contains(&seed) {
                                            seeds.push(seed);
                                        }
                                        continue;
                                    };
                                    if seeds.iter().any(|seed| {
                                        matches!(
                                            seed,
                                            PatternSeed::Faces(
                                                cadmpeg_ir::features::selections::FaceSelection::Generated { faces, .. }
                                            ) if faces.contains(&face)
                                        )
                                    }) {
                                        continue;
                                    }
                                    dependencies.insert(producer.clone());
                                    let faces = vec![face];
                                    let native_copy = native.clone();
                                    PatternSeed::Faces(
                                        cadmpeg_ir::features::selections::FaceSelection::generated(faces, native_copy)
                                        .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(native)),
                                    )
                                }
                                None => {
                                    PatternSeed::Faces(cadmpeg_ir::features::selections::FaceSelection::Native(native))
                                }
                            };
                            if !seeds.contains(&seed) {
                                seeds.push(seed);
                            }
                        }
                        break 'feature_edit;
                    }
                    if let FeatureDefinition::Operation(FeatureOperation::SplitFace { targets, .. }) =
                        definition
                    {
                        if !matches!(
                            targets,
                            cadmpeg_ir::features::selections::FaceSelection::Unresolved
                                | cadmpeg_ir::features::selections::FaceSelection::Native(_)
                        ) {
                            break 'feature_edit;
                        }
                        let native = compact_surface_selection_set_value(feature_selections);
                        let mut faces = Vec::new();
                        let mut complete = true;
                        for selection in feature_selections {
                            let generated = selection
                                .terminal_feature_ref
                                .as_ref()
                                .and_then(|producer| feature_ids_by_native.get(producer))
                                .zip(selection.components.last())
                                .and_then(|(producer, component)| Some((producer, component.local_id?)));
                            if let Some((producer, local_id)) = generated {
                                let producer_id = producer.clone();
                                let local_id_text = local_id.to_string();
                                let Ok(face) = cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text) else {
                                    complete = false;
                                    continue;
                                };
                                if !faces.contains(&face) {
                                    faces.push(face);
                                }
                            } else {
                                complete = false;
                            }
                            for producer in selection
                                .producer_feature_refs
                                .iter()
                                .filter_map(|producer| feature_ids_by_native.get(producer))
                                .filter(|producer| *producer != feature_id)
                            {
                                dependencies.insert(producer.clone());
                            }
                        }
                        *targets = if complete && !faces.is_empty() {
                            let native_copy = native.clone();
                            cadmpeg_ir::features::selections::FaceSelection::generated(faces, native_copy)
                                .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(native))
                        } else {
                            cadmpeg_ir::features::selections::FaceSelection::Native(native)
                        };
                        break 'feature_edit;
                    }
                    if let FeatureDefinition::Operation(FeatureOperation::CutWithSurface {
                        targets,
                        tools,
                        ..
                    }) = definition
                    {
                        let Some((target, tool)) = cut_with_surface_selection_pair(feature_selections)
                        else {
                            break 'feature_edit;
                        };
                        let target_native = compact_surface_selection_value(&target.components);
                        let target_producer = target
                            .terminal_feature_ref
                            .as_ref()
                            .and_then(|producer| feature_ids_by_native.get(producer));
                        if let Some(producer) = target_producer {
                            let mut local_id = String::new();
                            for id in target.components.iter().filter_map(|component| component.local_id) {
                                if !local_id.is_empty() {
                                    local_id.push(',');
                                }
                                write!(local_id, "{id}").map_err(|_| {
                                    cadmpeg_core::CodecError::malformed("cannot format SLDPRT surface cut body id")
                                })?;
                            }
                            let producer_id = producer.clone();
                            let Ok(body) =
                                cadmpeg_ir::features::selections::GeneratedBodyRef::new(producer_id, local_id)
                            else {
                                break 'feature_edit;
                            };
                            let bodies = vec![body];
                            let native_copy = target_native.clone();
                            *targets = BodySelection::generated(bodies, native_copy)
                                .unwrap_or(BodySelection::Native(target_native));
                            dependencies.insert(producer.clone());
                        }
                        let tool_native = compact_surface_selection_value(&tool.components);
                        let tool_generated = tool
                            .terminal_feature_ref
                            .as_ref()
                            .and_then(|producer| feature_ids_by_native.get(producer))
                            .zip(tool.components.last())
                            .and_then(|(producer, component)| {
                                component.local_id.map(|local_id| (producer, local_id))
                            });
                        if let Some((producer, local_id)) = tool_generated {
                            let producer_id = producer.clone();
                            let local_id_text = local_id.to_string();
                            let generated_face = cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text);
                            *tools = if let Ok(face) = generated_face {
                                let faces = vec![face];
                                let native_copy = tool_native.clone();
                                FaceSelection::generated(faces, native_copy)
                                    .unwrap_or(FaceSelection::Native(tool_native))
                            } else {
                                FaceSelection::Native(tool_native)
                            };
                            dependencies.insert(producer.clone());
                        }
                        break 'feature_edit;
                    }
                    let unresolved_full_round = match definition {
                        FeatureDefinition::Operation(FeatureOperation::Fillet { groups }) => matches!(
                            groups.as_slice(),
                            [group]
                                if matches!(group.edges, EdgeSelection::Unresolved)
                                    && group.radius.is_unresolved()
                        ),
                        _ => false,
                    };
                    if unresolved_full_round {
                        let Some([center_faces, side_one_faces, side_two_faces]) =
                            full_round_fillet_selection_triple(feature_selections)
                        else {
                            break 'feature_edit;
                        };
                        let [center_faces, side_one_faces, side_two_faces] =
                            [center_faces, side_one_faces, side_two_faces].map(|selection| -> Result<FaceSelection, cadmpeg_core::CodecError> {
                                let native = compact_surface_selection_value(&selection.components);
                                let generated = selection
                                    .terminal_feature_ref
                                    .as_ref()
                                    .and_then(|producer| feature_ids_by_native.get(producer))
                                    .zip(selection.components.last())
                                    .and_then(|(producer, component)| {
                                        Some((producer, component.local_id?))
                                    });
                                let face = match generated {
                                    Some((producer, local_id)) => {
                                        if producer != feature_id
                                        {
                                            dependencies.insert(producer.clone());
                                        }
                                        let local_id_text = local_id.to_string();
                                        match cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer.clone(), local_id_text) {
                                            Ok(face) => {
                                                let faces = vec![face];
                                                let native_copy = native.clone();
                                                cadmpeg_ir::features::selections::FaceSelection::generated(faces, native_copy)
                                                    .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(native))
                                            }
                                            Err(_) => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                        }
                                    }
                                    None => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                };
                                for producer in selection
                                    .producer_feature_refs
                                    .iter()
                                    .filter_map(|producer| feature_ids_by_native.get(producer))
                                    .filter(|producer| *producer != feature_id)
                                {
                                    dependencies.insert(producer.clone());
                                }
                                Ok(face)
                            });
                        let [center_faces, side_one_faces, side_two_faces] =
                            [center_faces?, side_one_faces?, side_two_faces?];
                        *definition = FeatureDefinition::Operation(FeatureOperation::FullRoundFillet {
                            groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(
                                cadmpeg_ir::features::edge_treatments::FullRoundFilletGroup::new(
                                    center_faces,
                                    cadmpeg_ir::features::edge_treatments::FullRoundSideSelection::Explicit(
                                        side_one_faces,
                                    ),
                                    cadmpeg_ir::features::edge_treatments::FullRoundSideSelection::Explicit(
                                        side_two_faces,
                                    ),
                                )
                                .map_err(cadmpeg_core::CodecError::malformed)?,
                            ),
                        });
                        break 'feature_edit;
                    }
                    if matches!(
                        definition,
                        FeatureDefinition::Operation(FeatureOperation::Unresolved {
                            family: UnresolvedFamily::DatumPlane
                        })
                    ) && feature_selections.len() == 2
                    {
                        for selection in feature_selections {
                            for producer in selection
                                .producer_feature_refs
                                .iter()
                                .filter_map(|producer| feature_ids_by_native.get(producer))
                                .filter(|producer| *producer != feature_id)
                            {
                                dependencies.insert(producer.clone());
                            }
                        }
                        break 'feature_edit;
                    }
                    let first_component = matches!(
                        definition,
                        FeatureDefinition::Operation(FeatureOperation::CosmeticThread { .. })
                    );
                    let Some(selection) = (if first_component {
                        cosmetic_thread_surface_selection_consensus(feature_selections)
                    } else {
                        surface_selection_consensus(feature_selections)
                    }) else {
                        break 'feature_edit;
                    };
                    if let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                        reference,
                        ..
                    }) = definition
                    {
                        let native = compact_surface_selection_value(&selection.components);
                        let generated = selection
                            .terminal_feature_ref
                            .as_ref()
                            .and_then(|producer| feature_ids_by_native.get(producer))
                            .zip(selection.components.last())
                            .and_then(|(feature, component)| Some((feature, component.local_id?)));
                        let face = match generated {
                            Some((producer, local_id)) => {
                                dependencies.insert(producer.clone());
                                let producer_id = producer.clone();
                                let local_id_text = local_id.to_string();
                                match cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text) {
                                    Ok(face) => {
                                        let faces = vec![face];
                                        let native_copy = native.clone();
                                        cadmpeg_ir::features::selections::FaceSelection::generated(faces, native_copy)
                                            .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(native))
                                    }
                                    Err(_) => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                }
                            }
                            None => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                        };
                        match reference {
                            Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face { face: existing }) => {
                                *existing = face;
                            }
                            reference @ (None
                            | Some(
                                cadmpeg_ir::features::datums::DatumPlaneReference::ResolvedPlane { .. },
                            )) => {
                                *reference = Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face { face });
                            }
                            Some(cadmpeg_ir::features::datums::DatumPlaneReference::Feature { .. }) => {}
                        }
                        break 'feature_edit;
                    }
                    let slot = match definition {
                        FeatureDefinition::Operation(FeatureOperation::Thicken { faces, .. }) => {
                            SelectionSlot::Face(faces)
                        }
                        FeatureDefinition::Operation(FeatureOperation::Shell { removed_faces, .. }) => {
                            SelectionSlot::Face(removed_faces)
                        }
                        FeatureDefinition::Operation(
                            FeatureOperation::OffsetSurface { faces, .. }
                            | FeatureOperation::KnitSurface { faces, .. }
                            | FeatureOperation::TrimSurface { faces, .. }
                            | FeatureOperation::ExtendSurface { faces, .. }
                            | FeatureOperation::Dome { faces, .. },
                        ) => SelectionSlot::Face(faces),
                        FeatureDefinition::Operation(FeatureOperation::FilledSurface {
                            support_faces,
                            ..
                        }) => SelectionSlot::Face(support_faces),
                        FeatureDefinition::Operation(FeatureOperation::Draft { faces, .. }) => {
                            SelectionSlot::Face(faces)
                        }
                        FeatureDefinition::Operation(FeatureOperation::CosmeticThread { face, .. }) => {
                            SelectionSlot::Face(face)
                        }
                        FeatureDefinition::Operation(FeatureOperation::Extrude {
                            extent:
                                cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                                    side:
                                        cadmpeg_ir::features::extents::ExtrudeSide {
                                            termination:
                                                cadmpeg_ir::features::extents::LinearTermination::ToFace { face, .. }
                                                | cadmpeg_ir::features::extents::LinearTermination::OffsetFromFace {
                                                    face,
                                                    ..
                                                },
                                            ..
                                        },
                                },
                            ..
                        }) => SelectionSlot::Face(face),
                        FeatureDefinition::Operation(FeatureOperation::Extrude {
                            extent:
                                cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                                    side:
                                        cadmpeg_ir::features::extents::ExtrudeSide {
                                            termination:
                                                cadmpeg_ir::features::extents::LinearTermination::ToVertex { vertex },
                                            ..
                                        },
                                },
                            ..
                        }) => SelectionSlot::Vertex(vertex),
                        _ => break 'feature_edit,
                    };
                    let native = compact_surface_selection_value(&selection.components);
                    let producer = if first_component {
                        selection.producer_feature_refs.first()
                    } else {
                        selection.terminal_feature_ref.as_ref()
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
                    match slot {
                        SelectionSlot::Face(faces) => {
                            if matches!(
                                faces,
                                cadmpeg_ir::features::selections::FaceSelection::Unresolved
                                    | cadmpeg_ir::features::selections::FaceSelection::Native(_)
                            ) {
                                *faces = match generated {
                                    Some((feature, local_id)) => {
                                        let producer_id = feature.clone();
                                        let local_id_text = local_id.to_string();
                                        match cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text) {
                                            Ok(face) => {
                                                let generated_faces = vec![face];
                                                let native_copy = native.clone();
                                                cadmpeg_ir::features::selections::FaceSelection::generated(generated_faces, native_copy)
                                                    .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(native))
                                            }
                                            Err(_) => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                        }
                                    }
                                    None => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                                };
                            }
                        }
                        SelectionSlot::Vertex(vertex) => {
                            // Edge-endpoint references keep the endpoint selector native.
                            let retain_native = matches!(
                                &*vertex,
                                cadmpeg_ir::features::selections::VertexSelection::Native(value)
                                    if value.starts_with("sldprt:feature-input:edge-endpoint-ref:")
                            );
                            if !retain_native
                                && matches!(
                                    vertex,
                                    cadmpeg_ir::features::selections::VertexSelection::Unresolved
                                        | cadmpeg_ir::features::selections::VertexSelection::Native(_)
                                )
                            {
                                *vertex = match generated {
                                    Some((feature, local_id)) => {
                                        let producer_id = feature.clone();
                                        let local_id_text = local_id.to_string();
                                        match cadmpeg_ir::features::selections::GeneratedVertexRef::new(producer_id, local_id_text) {
                                            Ok(generated_vertex) => {
                                                let native_copy = native.clone();
                                                match cadmpeg_ir::features::selections::VertexSelection::generated(generated_vertex, native_copy) {
                                                    Ok(selection) => selection,
                                                    Err(_) => cadmpeg_ir::features::selections::VertexSelection::native(native).unwrap_or(
                                                            cadmpeg_ir::features::selections::VertexSelection::Unresolved,
                                                        ),
                                                }
                                            }
                                            Err(_) => cadmpeg_ir::features::selections::VertexSelection::native(native)
                                                .unwrap_or(cadmpeg_ir::features::selections::VertexSelection::Unresolved),
                                        }
                                    }
                                    None => cadmpeg_ir::features::selections::VertexSelection::native(native)
                                        .unwrap_or(cadmpeg_ir::features::selections::VertexSelection::Unresolved),
                                };
                            }
                        }
                    }
                    for producer in selection
                        .producer_feature_refs
                        .iter()
                        .filter_map(|producer| feature_ids_by_native.get(producer))
                        .filter(|producer| *producer != feature_id)
                    {
                        dependencies.insert(producer.clone());
                    }
                }
                Ok(())
            })();
        });
        edit_result?;
    }
    let mut face_aliases = HashMap::new();
    for feature in features.iter() {
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        let FeatureDefinition::Operation(FeatureOperation::CosmeticThread { face, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if matches!(face, FaceSelection::Unresolved | FaceSelection::Native(_)) {
            continue;
        }
        let native_key = native.to_string();
        let face_copy = face.clone();
        face_aliases.insert(native_key, face_copy);
    }
    for feature in features {
        let Some(target) = feature.source_properties.get("ReferenceFaceFeature") else {
            continue;
        };
        if !matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane { .. })
        ) {
            continue;
        }
        let Some(face) = face_aliases.get(target.as_str()) else {
            continue;
        };
        let face = face.clone();
        if let FaceSelection::Generated { faces, .. } = &face {
            for producer in faces.iter().map(|face| &face.feature) {
                if producer != &feature.id {
                    feature.dependencies.insert(producer.clone());
                }
            }
        }
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference, ..
            }) = definition
            else {
                return;
            };
            if let Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face {
                face: existing,
            }) = reference
            {
                *existing = face;
            } else if !matches!(
                reference,
                Some(cadmpeg_ir::features::datums::DatumPlaneReference::Feature { .. })
            ) {
                *reference = Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face { face });
            }
        });
    }

    Ok(())
}

/// The edges and tangency weight of a fillet whose one group has no radius.
fn sole_unresolved_fillet_group(
    definition: &FeatureDefinition,
) -> Option<(&EdgeSelection, Option<cadmpeg_ir::scalar::FiniteReal>)> {
    let FeatureDefinition::Operation(FeatureOperation::Fillet { groups }) = definition else {
        return None;
    };
    let [group] = groups.as_slice() else {
        return None;
    };
    group
        .radius
        .is_unresolved()
        .then_some((&group.edges, group.tangency_weight))
}

fn full_round_fillet_selection_triple<'a>(
    selections: &[&'a FeatureInputSurfaceSelection],
) -> Option<[&'a FeatureInputSurfaceSelection; 3]> {
    let by_lane = surface_selections_by_lane(selections);
    let mut consensus: Option<[&'a FeatureInputSurfaceSelection; 3]> = None;
    for mut lane_selections in by_lane.into_values() {
        lane_selections.sort_unstable_by_key(|left| left.offset);
        let [center, side_one, side_two] = lane_selections.as_slice() else {
            return None;
        };
        if let Some([expected_center, expected_side_one, expected_side_two]) = consensus {
            if !same_surface_selection_semantics(expected_center, center)
                || !same_surface_selection_semantics(expected_side_one, side_one)
                || !same_surface_selection_semantics(expected_side_two, side_two)
            {
                return None;
            }
        } else {
            consensus = Some([*center, *side_one, *side_two]);
        }
    }
    consensus
}

fn surface_selections_by_lane<'a>(
    selections: &[&'a FeatureInputSurfaceSelection],
) -> HashMap<&'a str, Vec<&'a FeatureInputSurfaceSelection>> {
    let mut by_lane = HashMap::<&str, Vec<&FeatureInputSurfaceSelection>>::new();
    for selection in selections {
        let group = by_lane.entry(selection.parent.as_str()).or_default();
        group.push(*selection);
    }
    by_lane
}

pub(crate) fn project_draft_operands(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut feature_ids_by_native = HashMap::new();
    for feature in features.iter() {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        let id = feature.id.clone();
        if let Some(previous) = feature_ids_by_native.get_mut(native_ref) {
            *previous = id;
            continue;
        }
        feature_ids_by_native.insert(native_ref.to_owned(), id);
    }
    let operands = draft_operands_of(histories, lanes)?;
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        let dependencies = &mut feature.dependencies;
        feature.evaluation.edit(|definition, _| {
            let Some(native_ref) = native_ref else {
                return;
            };
            let Some(first) = operands.get(native_ref) else {
                return;
            };
            let pull_direction = first.pull_direction.into();

            let FeatureDefinition::Operation(FeatureOperation::Draft { faces, anchor, .. }) =
                definition
            else {
                return;
            };
            match (&first.anchor, &mut *anchor) {
                (
                    DraftAnchor::NeutralPlane(path),
                    cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane {
                        plane: cadmpeg_ir::features::selections::FaceSelection::Unresolved,
                        pull,
                    },
                ) => {
                    let plane = draft_face_selection(
                        std::slice::from_ref(path),
                        native_ref,
                        histories,
                        &feature_ids_by_native,
                        dependencies,
                    );
                    let pull = pull.take();
                    *anchor = cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane {
                        plane,
                        pull,
                    };
                }
                (
                    DraftAnchor::PartingTool(paths),
                    cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane {
                        plane: cadmpeg_ir::features::selections::FaceSelection::Unresolved,
                        ..
                    },
                ) => {
                    let tool = draft_face_selection(
                        paths,
                        native_ref,
                        histories,
                        &feature_ids_by_native,
                        dependencies,
                    );
                    *anchor = cadmpeg_ir::features::direct_edit::DraftAnchor::PartingLine {
                        tool,
                        pull: cadmpeg_ir::features::direct_edit::DraftPull::new(
                            pull_direction,
                            None,
                        ),
                    };
                }
                _ => {}
            }
            if matches!(
                faces,
                cadmpeg_ir::features::selections::FaceSelection::Unresolved
            ) {
                *faces = draft_face_selection(
                    &first.faces,
                    native_ref,
                    histories,
                    &feature_ids_by_native,
                    dependencies,
                );
            }
            match anchor {
                cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane { pull, .. }
                    if pull.is_none() =>
                {
                    *pull = Some(cadmpeg_ir::features::direct_edit::DraftPull::new(
                        pull_direction,
                        None,
                    ));
                }
                _ => {}
            }
        });
    }
    Ok(())
}

fn draft_face_selection(
    paths: &[Vec<crate::records::FeatureInputComponentPathEntry>],
    consumer_ref: &str,
    histories: &[crate::records::FeatureHistory],
    feature_ids_by_native: &HashMap<String, cadmpeg_ir::features::FeatureId>,
    dependencies: &mut cadmpeg_ir::features::selections::DistinctMembers<
        cadmpeg_ir::features::FeatureId,
    >,
) -> cadmpeg_ir::features::selections::FaceSelection {
    let native = format_surface_path_set(
        paths.len(),
        |index| &paths[index],
        "sldprt:feature-input:draft-surface-vectors:",
    );
    let mut generated = Vec::new();
    let mut generated_dependencies = Vec::new();
    for path in paths {
        let Some((producer, local_id)) = component_path_terminal_feature(
            path,
            histories.iter().flat_map(|history| &history.features),
        )
        .filter(|producer| producer != consumer_ref)
        .and_then(|producer| {
            feature_ids_by_native
                .get(&producer)
                .zip(path.last()?.local_id.as_ref())
        }) else {
            return cadmpeg_ir::features::selections::FaceSelection::Native(native);
        };
        let producer_id = producer.clone();
        let local_id_text = local_id.to_string();
        let Ok(face) =
            cadmpeg_ir::features::selections::GeneratedFaceRef::new(producer_id, local_id_text)
        else {
            return cadmpeg_ir::features::selections::FaceSelection::Native(native);
        };
        if !generated.contains(&face) {
            generated.push(face);
        }
        generated_dependencies.push(producer.clone());
    }
    if generated.is_empty() {
        cadmpeg_ir::features::selections::FaceSelection::Native(native)
    } else {
        for dependency in generated_dependencies {
            dependencies.insert(dependency);
        }
        let native_copy = native.clone();
        cadmpeg_ir::features::selections::FaceSelection::generated(generated, native_copy)
            .unwrap_or(cadmpeg_ir::features::selections::FaceSelection::Native(
                native,
            ))
    }
}

fn compact_surface_selection_set_value(selections: &[&FeatureInputSurfaceSelection]) -> String {
    format_surface_path_set(
        selections.len(),
        |index| &selections[index].components,
        "sldprt:feature-input:surface-selection-vectors:",
    )
}

fn format_surface_path_set<'a>(
    path_count: usize,
    path_at: impl Fn(usize) -> &'a [crate::records::FeatureInputComponentPathEntry],
    set_prefix: &'static str,
) -> String {
    const PATH_PREFIX: &str = "sldprt:feature-input:surface-component-ids:";
    let same_ids = |left: &[crate::records::FeatureInputComponentPathEntry],
                    right: &[crate::records::FeatureInputComponentPathEntry]| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| left.local_id == right.local_id)
    };
    let is_duplicate =
        |index: usize| (0..index).any(|previous| same_ids(path_at(previous), path_at(index)));
    let unique_count = (0..path_count)
        .filter(|&index| !is_duplicate(index))
        .count();
    let mut value = String::new();
    if unique_count != 1 {
        value.push_str(set_prefix);
    }
    let mut emitted = 0usize;
    for index in 0..path_count {
        if is_duplicate(index) {
            continue;
        }
        if emitted != 0 {
            value.push(';');
        }
        value.push_str(PATH_PREFIX);
        for (component_index, component) in path_at(index).iter().enumerate() {
            if component_index != 0 {
                value.push(',');
            }
            match component.local_id {
                Some(local_id) => value.push_str(&local_id.to_string()),
                None => value.push('_'),
            }
        }
        emitted += 1;
    }
    value
}

fn surface_selection_consensus<'a>(
    selections: &[&'a FeatureInputSurfaceSelection],
) -> Option<&'a FeatureInputSurfaceSelection> {
    let first = selections.first().copied()?;
    selections
        .iter()
        .all(|selection| same_surface_selection_semantics(first, selection))
        .then_some(first)
}

/// Configuration lanes repeat a cosmetic-thread cylinder reference, but only
/// its first typed component identifies the attached face.  The remaining
/// components retain the owning path and can vary with the lane's instance
/// path.  Reject only when the attached-face component itself disagrees.
fn cosmetic_thread_surface_selection_consensus<'a>(
    selections: &[&'a FeatureInputSurfaceSelection],
) -> Option<&'a FeatureInputSurfaceSelection> {
    let first = selections.first().copied()?;
    let first_component = first.components.first()?;
    selections
        .iter()
        .all(|selection| {
            selection.components.first().is_some_and(|component| {
                component.local_id == first_component.local_id
                    && component.type_signature[4..8] == first_component.type_signature[4..8]
            })
        })
        .then_some(first)
}

fn same_surface_selection_semantics(
    left: &FeatureInputSurfaceSelection,
    right: &FeatureInputSurfaceSelection,
) -> bool {
    left.producer_feature_refs == right.producer_feature_refs
        && left.terminal_feature_ref == right.terminal_feature_ref
        && left.components.len() == right.components.len()
        && left
            .components
            .iter()
            .zip(&right.components)
            .all(|(left, right)| {
                left.local_id == right.local_id
                    && left.type_signature[4..8] == right.type_signature[4..8]
            })
}

/// Return the ordered target/tool pair retained by each `SurfaceCut` lane.
///
/// The role-02 vectors are ordered in the native object: the target-body
/// reference list precedes the `moCompSurfaceBody_c` cutting-surface vector.
/// Their low selector byte is a lane-local subtype and cannot identify the
/// semantic role.  Configuration lanes must agree on both ordered paths.
fn cut_with_surface_selection_pair<'a>(
    selections: &[&'a FeatureInputSurfaceSelection],
) -> Option<(
    &'a FeatureInputSurfaceSelection,
    &'a FeatureInputSurfaceSelection,
)> {
    let by_lane = surface_selections_by_lane(selections);
    let mut consensus = None;
    for mut lane_selections in by_lane.into_values() {
        if lane_selections.len() != 2 {
            return None;
        }
        lane_selections.sort_unstable_by_key(|left| left.offset);
        let pair = (lane_selections[0], lane_selections[1]);
        if let Some((target, tool)) = consensus {
            if !same_surface_selection_semantics(target, pair.0)
                || !same_surface_selection_semantics(tool, pair.1)
            {
                return None;
            }
        } else {
            consensus = Some(pair);
        }
    }
    consensus
}

/// Resolve an attached thread face when its persistent cylinder reference
/// cannot bind directly to a generated face.
pub(crate) fn project_unbound_cosmetic_thread_faces(
    ctx: &DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    faces: &[Face],
    surfaces: &[Surface],
) -> Result<(), cadmpeg_core::CodecError> {
    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut history_features = Vec::new();
    for native_feature in histories.iter().flat_map(|history| &history.features) {
        history_features.push(native_feature);
    }
    let mut feature_ids_by_native = HashMap::new();
    for feature in features.iter() {
        let Some(native_ref) = feature.native_ref.as_deref() else {
            continue;
        };
        feature_ids_by_native.insert(native_ref.to_owned(), feature.id.clone());
    }
    let mut lane_ranges = None;
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        let feature_id = &feature.id;
        let dependencies = &mut feature.dependencies;
        let mut edit_result: Result<(), cadmpeg_core::CodecError> = Ok(());
        feature.evaluation.edit(|definition, _| {
            edit_result = (|| {
                let Some(native_ref) = native_ref else {
                    return Ok(());
                };
                let Some(native_feature) = native_features.get(native_ref) else {
                    return Ok(());
                };
                let FeatureDefinition::Operation(FeatureOperation::CosmeticThread {
                    face,
                    diameter,
                    ..
                }) = definition
                else {
                    return Ok(());
                };
                if !matches!(
                    face,
                    cadmpeg_ir::features::selections::FaceSelection::Unresolved
                        | cadmpeg_ir::features::selections::FaceSelection::Native(_)
                ) {
                    return Ok(());
                }
                let mut references = Vec::<(
                    String,
                    Option<std::borrow::Cow<'_, [crate::records::FeatureInputComponentPathEntry]>>,
                    Option<&str>,
                )>::new();
                for lane in lanes {
                    let lane_key = lane
                        .id
                        .rsplit_once('#')
                        .map_or(lane.id.as_str(), |(_, key)| key);
                    for selection in &lane.surface_selections {
                        if selection.feature_ref != native_feature.id {
                            continue;
                        }
                        references.push((
                            format!("{lane_key}:{}", selection.offset),
                            Some(std::borrow::Cow::Borrowed(selection.components.as_slice())),
                            selection.producer_feature_refs.first().map(String::as_str),
                        ));
                    }
                }
                let lane_ranges = lane_ranges.get_or_insert_with(|| {
                    lanes
                        .iter()
                        .map(|lane| feature_object_byte_ranges(histories, lane))
                        .collect::<Vec<_>>()
                });
                for (lane, ranges) in lanes.iter().zip(lane_ranges.iter()) {
                    let Some((_, start, end)) = ranges.get(native_feature.id.as_str()).copied()
                    else {
                        continue;
                    };
                    let mut cylinder_tokens = HashSet::new();
                    for class in &lane.classes {
                        if class.name != "moCylinderRef_w" {
                            continue;
                        }
                        let token = usize::try_from(class.offset)
                            .ok()
                            .and_then(|offset| {
                                class
                                    .name
                                    .len()
                                    .checked_add(6)
                                    .and_then(|width| offset.checked_add(width))
                            })
                            .and_then(|body| View::u16_le_at(&lane.native_payload, body))
                            .filter(|token| is_class_token(*token));
                        let Some(token) = token else {
                            continue;
                        };
                        cylinder_tokens.insert(token);
                    }
                    let lane_key = lane
                        .id
                        .rsplit_once('#')
                        .map_or(lane.id.as_str(), |(_, key)| key);
                    for super::selections::CylinderMarkerReference(marker, components) in
                        cosmetic_thread_cylinder_marker_reference(
                            ctx,
                            native_feature,
                            lane,
                            start,
                            end,
                            &cylinder_tokens,
                        )?
                    {
                        references.push((
                            format!("{lane_key}:{marker}"),
                            components.map(std::borrow::Cow::Owned),
                            None,
                        ));
                    }
                }
                references.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let native = if references.is_empty() {
                    None
                } else {
                    const PREFIX: &str = "sldprt:feature-input:cylinder-reference:";
                    let mut native = PREFIX.to_owned();
                    let mut last = None;
                    for (reference, _, _) in &references {
                        if last == Some(reference.as_str()) {
                            continue;
                        }
                        if last.is_some() {
                            native.push(',');
                        }
                        native.push_str(reference);
                        last = Some(reference.as_str());
                    }
                    Some(native)
                };
                let mut generated = None;
                let mut complete = true;
                for (_, components, explicit_producer) in &references {
                    let candidate = match components.as_deref() {
                        None => None,
                        Some(components) => {
                            let explicit = explicit_producer.as_deref().and_then(|producer_ref| {
                                let producer = history_features
                                    .iter()
                                    .copied()
                                    .find(|candidate| candidate.id.as_str() == producer_ref)?;
                                let component = components.first()?;
                                component
                                    .local_id
                                    .is_some()
                                    .then_some((component, producer))
                            });
                            let selected = match explicit {
                                Some(selected) => Some(selected),
                                None => component_path_feature(
                                    components,
                                    &history_features,
                                    native_feature.id.as_str(),
                                    ComponentPathEnd::Leading,
                                ),
                            };
                            selected.and_then(|(component, producer)| {
                                Some((
                                    feature_ids_by_native.get(producer.id.as_str())?,
                                    component.local_id?,
                                ))
                            })
                        }
                    };
                    let Some(candidate) = candidate else {
                        complete = false;
                        break;
                    };
                    if let Some(previous) = generated {
                        if previous != candidate {
                            complete = false;
                            break;
                        }
                    } else {
                        generated = Some(candidate);
                    }
                }
                if let Some((producer, local_id)) = generated.filter(|_| complete) {
                    let Some(native) = native else {
                        return Ok(());
                    };
                    let producer_id = producer.clone();
                    let local_id_text = local_id.to_string();
                    *face = match cadmpeg_ir::features::selections::GeneratedFaceRef::new(
                        producer_id,
                        local_id_text,
                    ) {
                        Ok(generated_face) => {
                            let faces = vec![generated_face];
                            let native_copy = native.clone();
                            cadmpeg_ir::features::selections::FaceSelection::generated(
                                faces,
                                native_copy,
                            )
                            .unwrap_or(
                                cadmpeg_ir::features::selections::FaceSelection::Native(native),
                            )
                        }
                        Err(_) => cadmpeg_ir::features::selections::FaceSelection::Native(native),
                    };
                    if producer != feature_id {
                        dependencies.insert(producer.clone());
                    }
                    return Ok(());
                }
                let Some(diameter) = diameter else {
                    return Ok(());
                };
                let diameter = diameter.get();

                let selected = match unique_cylindrical_face(diameter * 0.5, faces, surfaces) {
                    Some(selected) => Some(selected),
                    None if native.is_some() => {
                        unique_topological_cylindrical_face(faces, surfaces)
                    }
                    None => None,
                };
                let Some(selected) = selected else {
                    return Ok(());
                };
                let selected_faces = vec![selected];
                *face = match native {
                    Some(native) => cadmpeg_ir::features::selections::FaceSelection::Resolved {
                        faces: selected_faces,
                        native,
                    },
                    None => cadmpeg_ir::features::selections::FaceSelection::Faces(selected_faces),
                };
                Ok(())
            })();
        });
        edit_result?;
    }
    Ok(())
}

fn unique_cylindrical_face(radius: f64, faces: &[Face], surfaces: &[Surface]) -> Option<FaceId> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let tolerance = (radius.abs() * EPS_PROJECTIONS_UNIQUE_CYLINDRICAL_FACE_E9)
        .max(EPS_PROJECTIONS_UNIQUE_CYLINDRICAL_FACE_E9);
    unique_matching_face(faces, surfaces, |surface| match surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            (cylinder_surface.radius().get() - radius).abs() <= tolerance
        }
        _ => false,
    })
}

fn unique_matching_face(
    faces: &[Face],
    surfaces: &[Surface],
    mut matches_surface: impl FnMut(&Surface) -> bool,
) -> Option<FaceId> {
    let mut selected = None;
    for face in faces {
        for surface in surfaces {
            if face.surface != surface.id || !matches_surface(surface) {
                continue;
            }
            if selected.is_some() {
                return None;
            }
            selected = Some(&face.id);
            break;
        }
    }
    selected.cloned()
}

fn unique_topological_cylindrical_face(faces: &[Face], surfaces: &[Surface]) -> Option<FaceId> {
    unique_matching_face(faces, surfaces, |surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        )
    })
}

/// Resolve frame-only offset-plane supports when exactly one B-rep face lies
/// on the serialized support plane.
pub(crate) fn project_unbound_offset_plane_faces(
    features: &mut [cadmpeg_ir::features::Feature],
    faces: &[Face],
    surfaces: &[Surface],
) {
    for feature in features {
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference, ..
            }) = definition
            else {
                return;
            };
            let (origin, normal) = match reference.as_ref() {
                Some(cadmpeg_ir::features::datums::DatumPlaneReference::ResolvedPlane {
                    frame,
                }) => (frame.origin(), frame.normal().get()),
                _ => return,
            };
            let Some(selected) = unique_planar_face(origin.get(), normal, faces, surfaces) else {
                return;
            };
            *reference = Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face {
                face: cadmpeg_ir::features::selections::FaceSelection::Faces(vec![selected]),
            });
        });
    }
}

fn unique_planar_face(
    origin: Point3,
    normal: Vector3,
    faces: &[Face],
    surfaces: &[Surface],
) -> Option<FaceId> {
    let normal_length = normal.norm();
    if !normal_length.is_finite() || normal_length <= f64::EPSILON {
        return None;
    }
    let normal = Vector3::new(
        normal.x / normal_length,
        normal.y / normal_length,
        normal.z / normal_length,
    );
    let tolerance = EPS_PROJECTIONS_UNIQUE_PLANAR_FACE_E8
        * origin
            .x
            .abs()
            .max(origin.y.abs())
            .max(origin.z.abs())
            .max(1.0);
    unique_matching_face(faces, surfaces, |surface| match surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let candidate_origin = plane_surface.origin().get();
            let candidate_normal = *plane_surface.frame().axis().as_raw();
            let candidate_length = candidate_normal.norm();
            if !candidate_length.is_finite() || candidate_length <= f64::EPSILON {
                return false;
            }
            let alignment = (normal.x * candidate_normal.x
                + normal.y * candidate_normal.y
                + normal.z * candidate_normal.z)
                / candidate_length;
            let displacement = Vector3::new(
                candidate_origin.x - origin.x,
                candidate_origin.y - origin.y,
                candidate_origin.z - origin.z,
            );
            let distance =
                displacement.x * normal.x + displacement.y * normal.y + displacement.z * normal.z;
            (alignment.abs() - 1.0).abs() <= EPS_PROJECTIONS_UNIQUE_PLANAR_FACE_E9
                && distance.abs() <= tolerance
        }
        _ => false,
    })
}

#[cfg(test)]
mod projections_tests;
