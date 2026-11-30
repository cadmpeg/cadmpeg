// SPDX-License-Identifier: Apache-2.0
//! Transfer of `FCStd` construction history into neutral design entities.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, PlanarCurve};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::spreadsheet::Spreadsheet as DesignSpreadsheet;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::binders::{
    BinderConstruction, BinderCopyOnChange, BinderLifecycle, BinderOffset, BinderOffsetJoin,
    BinderPlacement, BinderSource, BinderTarget,
};
use cadmpeg_ir::features::direct_edit::{ScaleCenter, ScaleFactors};
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeExtent, ExtrudeSide, ExtrusionDirectionSource, LinearTermination,
};
use cadmpeg_ir::features::holes::{
    HoleBottom, HoleConstruction, HoleKind, HoleProfileFilter, HoleSpecification, HoleThreadDepth,
    ThreadHand,
};
use cadmpeg_ir::features::operation_settings::{
    BooleanOp, FuzzyTolerance, GeometryImportFormat, RuledCurveOrientation, ShellJoin, ShellMode,
};
use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::patterns::{
    PatternKind, PatternScaleCenter, PatternSeed, PatternStage, PatternTransform,
};
use cadmpeg_ir::features::primitives::{PrimitiveSolid, PrimitiveSolidKind};
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::{
    RevolutionAxis, RevolutionFuseOrder, RevolveConstruction, RevolveExtent,
};
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers, EdgeSelection};
use cadmpeg_ir::features::surface_inputs::SurfaceProjectionMode;
use cadmpeg_ir::features::sweeps::{
    FaceMaker, HelicalSweepConstruction, HelicalSweepLaw, HelixConstructionStyle, InnerWireTaper,
    SweepOrientation, SweepTransformation, SweepTransition,
};
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
};
use cadmpeg_ir::geometry::nurbs::KnotVector;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroReal, PositiveLength, PositiveReal};
use cadmpeg_ir::sketches::{
    Sketch, SketchAxis, SketchConstraint, SketchConstraintDefinitionInput, SketchConstraintId,
    SketchEntity, SketchEntityId, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    SketchId, SketchLocus, SketchNativeOperand, SketchPlacement,
};
use cadmpeg_ir::spreadsheets::{
    CellAddress, Spreadsheet, SpreadsheetCell, SpreadsheetDimension, SpreadsheetId,
    SpreadsheetRange,
};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};

use crate::layout::fillet_edge_item;

use self::v11::sketches::{
    OperandTarget, StoredAlignment, StoredConstraint, StoredEntity, StoredExternal, StoredOperand,
    StoredSketch, StoredSketches,
};
use crate::brep::ShapePayloadRecord;
use crate::native::{malformed, EntryRecord, ObjectRecord, PropertyRecord};

mod cell_content;
mod first_feature;
mod offset_parameters;
pub(crate) mod primitive_placement;
mod sketch_cache;
mod stored;
pub(crate) mod v11;

pub(crate) use stored::FileParameters;
use stored::{StoredParameter, StoredSheet, StoredValue};

// resource-cap: MAX_SKETCH_RECORDS = 2
const MAX_SKETCH_RECORDS: usize = 1_000_000;
/// Endpoint relations that profile chaining may examine in one
/// sketch. A sketch whose chaining passes it keeps no profiles and reports
/// `sketch.profile-matching-bounded`; later sketches start a new count.
// resource-cap: MAX_PROFILE_ENDPOINT_CANDIDATES = 4
const MAX_PROFILE_ENDPOINT_CANDIDATES: usize = 1 << 24;
const EXTERNAL_GEO_AXIS_COUNT: usize = 2;
/// `ExternalGeometryExtension` flag: the external geometry builds the
/// sketch's shape.
const EXTERNAL_GEOMETRY_DEFINING_FLAG: u64 = 1;
/// `ExternalGeometryExtension` flag: the external geometry keeps its shape
/// when its source changes.
const EXTERNAL_GEOMETRY_FROZEN_FLAG: u64 = 1 << 1;
/// `ExternalGeometryExtension` flag: the source of the external geometry is
/// missing.
const EXTERNAL_GEOMETRY_MISSING_FLAG: u64 = 1 << 3;
const DEFAULT_HELICAL_SWEEP_TOLERANCE: f64 = 0.1;
const DEFAULT_PART_SPIRAL_SEGMENT_TURNS: f64 = 1.0;
const U64_UPPER_EXCLUSIVE: f64 = 18_446_744_073_709_551_616.0;

macro_rules! required {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

#[derive(Clone, Copy)]
pub(crate) struct DesignObjects<'a> {
    pub(crate) objects: &'a [ObjectRecord],
    pub(crate) extensions: &'a [crate::native::ExtensionRecord],
    pub(crate) products: &'a [crate::native::ProductNodeRecord],
}

#[derive(Clone, Copy)]
struct DesignReferenceGraph<'a> {
    objects: &'a [ObjectRecord],
    properties_by_owner: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
}

/// The parameter arena record of `stored`. The arena is what the writers that
/// still read it see; the design builder reads `stored`.
fn arena_parameter(stored: &StoredParameter) -> DesignParameter {
    DesignParameter {
        product_definition: None,
        id: stored.id.clone(),
        owner: stored.owner.clone(),
        ordinal: stored.position,
        name: stored.name.clone(),
        expression: stored.expression.clone(),
        display: None,
        value: stored.value.as_ref().map(arena_value),
        dependencies: DistinctMembers::default(),
        properties: stored.properties.clone(),
        pmi: None,
        native_ref: stored.native_ref.clone(),
    }
}

fn arena_value(value: &StoredValue) -> ParameterValue {
    match value {
        StoredValue::Length(value) => ParameterValue::Length(*value),
        StoredValue::Angle(value) => ParameterValue::Angle(*value),
        StoredValue::Real(value) => ParameterValue::Real(*value),
        StoredValue::Integer(value) => ParameterValue::Integer(*value),
        StoredValue::String(value) => ParameterValue::String(value.clone()),
    }
}

/// Pushes `stored` onto the parameter arena and keeps it for the design
/// builder. The arena copy is the one `bind_parameter_dependencies` rewrites.
fn admit_parameter(
    parameters: &mut Vec<DesignParameter>,
    reads: &mut Vec<StoredParameter>,
    stored: StoredParameter,
) {
    parameters.push(arena_parameter(&stored));
    reads.push(stored);
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: DesignObjects<'_>,
    properties: &[PropertyRecord],
    payloads: &[ShapePayloadRecord],
    entries: &[EntryRecord],
    program_version: Option<&str>,
) -> Result<
    (
        BTreeSet<String>,
        Vec<cadmpeg_ir::report::loss::LossNote>,
        StoredSketches,
        FileParameters,
    ),
    CodecError,
> {
    let mut stored_sketches = StoredSketches::default();
    let mut reads = Vec::new();
    let mut sheets = Vec::new();
    let DesignObjects {
        objects,
        extensions,
        products,
    } = graph;
    let attachment_owners = extensions
        .iter()
        .filter(|extension| {
            matches!(
                extension.type_name.as_str(),
                "Part::AttachExtension" | "Part::AttachExtensionPython"
            )
        })
        .map(|extension| extension.owner.as_str())
        .collect::<HashSet<_>>();
    let mut losses = Vec::new();
    let mut properties_by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        if !properties_by_owner.contains_key(property.owner.as_str()) {
            properties_by_owner.insert(property.owner.as_str(), Vec::new());
        }
        if let Some(owned) = properties_by_owner.get_mut(property.owner.as_str()) {
            owned.push(property);
        }
    }
    let parent_map = crate::product::ParentMap::new(products, objects, &properties_by_owner);
    let reference_graph = DesignReferenceGraph {
        objects,
        properties_by_owner: &properties_by_owner,
    };
    let expression_objects = ExpressionObjects::new(objects, &properties_by_owner);
    let mut feature_ids = HashMap::new();
    for object in objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
    {
        feature_ids.insert(object.id().as_str(), feature_id(object)?);
    }
    let mut parent_by_member = HashMap::new();
    for body in objects.iter().filter(|object| is_body(&object.type_name)) {
        let Some(property) = properties_by_owner
            .get(body.id().as_str())
            .and_then(|properties| body_membership_property(properties))
        else {
            continue;
        };
        for member in property
            .links()
            .iter()
            .flatten()
            .filter_map(crate::native::LinkTarget::object)
            .filter(|member| parent_map.coordinate(member) == Some(body.id().as_str()))
        {
            parent_by_member.insert(member, feature_id(body)?);
        }
    }
    let mut sketch_ids = HashMap::new();
    for object in objects.iter().filter(|object| is_sketch(&object.type_name)) {
        let id = SketchId::mint(design_identity_text("sketch", object, format_args!("")))
            .map_err(CodecError::malformed)?;
        sketch_ids.insert(object.id().as_str(), id);
    }
    let mut body_ids = Vec::new();
    for body in &ir.geometry.bodies {
        body_ids.push(body.id.clone());
    }
    let mut sorted_body_ids = body_ids
        .iter()
        .enumerate()
        .map(|(index, body)| (body.as_str(), index))
        .collect::<Vec<_>>();
    sorted_body_ids.sort_unstable();
    let mut payloads_by_property = HashMap::<&str, Vec<usize>>::new();
    for (index, payload) in payloads.iter().enumerate() {
        payloads_by_property
            .entry(payload.property.as_str())
            .or_default()
            .push(index);
    }
    let (feature_ordinals, mut cycle_affected) = feature_ordinals(
        objects,
        &properties_by_owner,
        &parent_by_member,
        &attachment_owners,
    )?;
    let mut ordinal_by_feature = HashMap::new();
    for object in objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
    {
        ordinal_by_feature.insert(feature_id(object)?, feature_ordinals[object.id().as_str()]);
    }
    let profile_dependencies = preceding_profile_feature_dependencies(
        objects,
        &properties_by_owner,
        payloads,
        &ir.geometry.bodies,
        ProfileFeatureOrder {
            feature_ids: &feature_ids,
            ordinals: &feature_ordinals,
        },
        &cycle_affected,
        &attachment_owners,
    );

    for object in objects {
        if !is_design_object(&object.type_name) {
            continue;
        }
        let source = properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut owned = Vec::new();
        owned.extend_from_slice(source);
        let id = feature_id(object)?;
        let mut definition = if is_spreadsheet(&object.type_name) {
            ir.model.spreadsheets.push(append_spreadsheet(
                ctx,
                &mut ir.model.parameters,
                &mut reads,
                &mut sheets,
                object,
                &owned,
            )?);
            FeatureDefinition::Operation(FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::Equations,
                children: TreeChildren::default(),
            })
        } else if is_body(&object.type_name) {
            body_definition(object.id(), &owned, &feature_ids, &parent_map)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_datum(&object.type_name) {
            datum_definition(&object.type_name, &owned)
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_sketch(&object.type_name) {
            let profile_work = WorkBudget::new(MAX_PROFILE_ENDPOINT_CANDIDATES);
            let decoded = parse_sketch(ctx, object, &owned, &profile_work, &mut losses)?;
            let sketch = decoded.sketch;
            let sketch_id = sketch.id.clone();
            sketch_ids.insert(object.id().as_str(), sketch_id.clone());

            ir.model.sketches.push(sketch);
            ir.model.sketch_entities.extend(decoded.entities);
            ir.model.sketch_constraints.extend(decoded.constraints);
            for parameter in decoded.parameters {
                admit_parameter(&mut ir.model.parameters, &mut reads, parameter);
            }
            stored_sketches.sketches.push(decoded.stored);
            stored_sketches.externals.extend(decoded.externals);
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch_id)),
            })
        } else if is_stored_geometry_feature(&object.type_name) {
            FeatureDefinition::Operation(FeatureOperation::StoredGeometry {})
        } else if object.type_name == "PartDesign::FeatureBase" {
            feature_base_definition(&owned, &feature_ids)
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_imported_geometry(&object.type_name) {
            imported_geometry_definition(ctx, &object.type_name, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_part_construction_geometry(&object.type_name) {
            part_construction_geometry_definition(ctx, &object.type_name, &owned, entries)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_primitive(&object.type_name) {
            match primitive_definition(ctx, &object.type_name, &owned)? {
                Some(mut definition) => {
                    match primitive_placement::resolve(object, &parent_map, &properties_by_owner)? {
                        Some(frame) => {
                            if let FeatureDefinition::Operation(FeatureOperation::Primitive {
                                placement,
                                ..
                            }) = &mut definition
                            {
                                *placement = Some(frame);
                            }
                            definition
                        }
                        None => {
                            losses.push(
                                crate::loss::FreecadLossCode::FeaturePrimitivePlacementUnresolved
                                    .note(format!(
                                        "{} has no resolved primitive frame",
                                        object.id()
                                    )),
                            );
                            if primitive_placement::carries_frame(&owned) {
                                native_definition(ctx, &object.type_name, &owned)?
                            } else {
                                definition
                            }
                        }
                    }
                }
                None => native_definition(ctx, &object.type_name, &owned)?,
            }
        } else if is_boolean(&object.type_name) {
            boolean_definition(ctx, &object.type_name, &owned)?
                .or_else(|| {
                    (object.type_name != "PartDesign::Boolean")
                        .then(|| cached_shape_definition(&owned))
                        .flatten()
                })
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_loft(&object.type_name) {
            loft_definition(
                ctx,
                &object.type_name,
                object.id(),
                &owned,
                &sketch_ids,
                &profile_dependencies,
            )?
            .or_else(|| cached_shape_definition(&owned))
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_sweep(&object.type_name) {
            sweep_definition(
                ctx,
                &object.type_name,
                object.id(),
                &owned,
                &sketch_ids,
                &profile_dependencies,
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_helical_sweep(&object.type_name) {
            helical_sweep_definition(
                ctx,
                &object.type_name,
                object.id(),
                &owned,
                &sketch_ids,
                &profile_dependencies,
                reference_graph,
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if matches!(object.type_name.as_str(), "Part::Helix" | "Part::Spiral") {
            parametric_helix_definition(ctx, &object.type_name, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_binder(&object.type_name) {
            binder_definition(ctx, &object.type_name, &owned, &feature_ids)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_pattern(&object.type_name) {
            pattern_definition(
                ctx,
                &object.type_name,
                object.id(),
                &owned,
                &feature_ids,
                PatternSources {
                    objects,
                    properties_by_owner: &properties_by_owner,
                    entries,
                },
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "Part::Scale" {
            scale_definition(ctx, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_hole(&object.type_name) {
            hole_definition(
                ctx,
                object.id(),
                &owned,
                &sketch_ids,
                &profile_dependencies,
                reference_graph,
                program_version,
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_extrusion(&object.type_name) {
            let profile = match profile_ref(object.id(), &owned, &sketch_ids, &profile_dependencies)
            {
                ProfileRef::Planar(PlanarProfileRef::Unresolved(_)) => {
                    ["Profile", "Sketch", "Base", "Source"]
                        .iter()
                        .find_map(|name| property(&owned, name))
                        .map_or_else(
                            || {
                                ProfileRef::Planar(PlanarProfileRef::Unresolved(
                                    object.id().clone(),
                                ))
                            },
                            |property| {
                                ProfileRef::Planar(PlanarProfileRef::Native(property.id.clone()))
                            },
                        )
                }
                profile => profile,
            };
            let profile_normal = profile_target(&owned)
                .and_then(|(_, target)| {
                    objects.iter().find(|object| object.id().as_str() == target)
                })
                .and_then(|profile_object| {
                    let profile_properties = properties_by_owner
                        .get(profile_object.id().as_str())
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    sketch_frame(profile_properties).map(|frame| frame.1)
                });
            extrusion_definition(
                ctx,
                &object.type_name,
                &owned,
                profile,
                profile_normal,
                &ir.model.sketches,
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_revolution(&object.type_name) {
            revolution_definition(
                ctx,
                &object.type_name,
                object.id(),
                &owned,
                &sketch_ids,
                &profile_dependencies,
            )?
            .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if matches!(
            object.type_name.as_str(),
            "PartDesign::Thickness" | "Part::Thickness"
        ) {
            thickness_definition(ctx, &object.type_name, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if matches!(object.type_name.as_str(), "Part::Offset" | "Part::Offset2D") {
            offset_shape_definition(ctx, &object.type_name, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if matches!(
            object.type_name.as_str(),
            "Part::Compound" | "Part::Compound2" | "Part::Refine" | "Part::Reverse"
        ) {
            derived_shape_definition(&object.type_name, &owned)
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "Part::RuledSurface" {
            ruled_surface_definition(ctx, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "Part::Section" {
            section_shape_definition(ctx, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "Part::Mirroring" {
            mirror_shape_definition(ctx, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "Part::ProjectOnSurface" {
            project_on_surface_definition(ctx, &owned)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if object.type_name == "PartDesign::Draft" {
            draft_definition(ctx, &owned, objects, &properties_by_owner)?
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_fillet(&object.type_name) {
            fillet_definition(ctx, &object.type_name, &owned, entries)?
                .or_else(|| cached_shape_definition(&owned))
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else if is_chamfer(&object.type_name) {
            chamfer_definition(ctx, &object.type_name, &owned, entries, program_version)?
                .or_else(|| cached_shape_definition(&owned))
                .map_or_else(|| native_definition(ctx, &object.type_name, &owned), Ok)?
        } else {
            native_definition(ctx, &object.type_name, &owned)?
        };
        if cycle_affected.contains(object.id().as_str()) {
            definition = native_definition(ctx, &object.type_name, &owned)?;
        }
        let mut semantic_dependencies = Vec::new();
        if let FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, .. }) = &definition {
            for seed in seeds {
                if let PatternSeed::Feature(feature) = seed {
                    semantic_dependencies.push(feature.clone());
                }
            }
        }
        let definition = post_processed_definition(ctx, definition, &object.type_name, &owned)?;
        append_operation_parameters(ctx, &mut ir.model.parameters, &mut reads, object, &owned)?;
        let mut shape_payloads = owned
            .iter()
            .filter(|property| property.name == "Shape")
            .filter_map(|property| payloads_by_property.get(property.id.as_str()))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        shape_payloads.sort_unstable();
        shape_payloads.dedup();
        let mut outputs = Vec::new();
        for payload in shape_payloads {
            let prefix = crate::native::model_id("body", &payloads[payload].id, "");
            let start = sorted_body_ids.partition_point(|(body, _)| *body < prefix.as_str());
            let mut matched = sorted_body_ids[start..]
                .iter()
                .take_while(|(body, _)| body.starts_with(&prefix))
                .map(|(_, index)| *index)
                .collect::<Vec<_>>();
            matched.sort_unstable();
            outputs.extend(matched.into_iter().map(|index| body_ids[index].clone()));
        }
        let cycle_affected = cycle_affected.contains(object.id().as_str());
        let dependencies = if cycle_affected {
            // The native object and property arenas retain the exact cycle.
            // A neutral edge would require a decoder-owned cycle break and
            // would change when persisted declaration order changes.
            Vec::new()
        } else {
            let mut dependency_objects = Vec::new();
            if !is_body(&object.type_name) {
                dependency_objects.extend(object.dependencies.iter().map(String::as_str));
                dependency_objects.extend(
                    owned
                        .iter()
                        .copied()
                        .filter(|property| dependency_link(object, property, &attachment_owners))
                        .flat_map(PropertyRecord::links)
                        .filter_map(|link| link.as_ref()?.object()),
                );
            }
            dependency_objects.extend(expression_dependency_objects(
                object,
                &owned,
                &expression_objects,
            ));
            let mut seen_dependencies = BTreeSet::new();
            let mut dependencies = Vec::new();
            for dependency in dependency_objects {
                if seen_dependencies.insert(dependency) {
                    if let Some(feature) = feature_ids.get(dependency) {
                        dependencies.push(feature.clone());
                    }
                }
            }
            for dependency in semantic_dependencies {
                if !dependencies.contains(&dependency)
                    && ordinal_by_feature
                        .get(&dependency)
                        .is_some_and(|ordinal| *ordinal < feature_ordinals[object.id().as_str()])
                {
                    dependencies.push(dependency);
                }
            }
            dependencies
        };
        let mut dependency_members = DistinctMembers::default();
        dependency_members.extend(dependencies);
        ir.model.features.push(Feature {
            product_definition: None,
            id,
            ordinal: feature_ordinals[object.id().as_str()],
            name: Some(object.name().to_owned()),
            suppressed: bool_property(ctx, &owned, "Suppressed")?,
            dependencies: dependency_members,
            source_properties: feature_state(ctx, object.id(), &owned)?,
            source_tag: Some(object.type_name.clone()),
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::new(
                definition,
                cadmpeg_ir::features::selections::DistinctMembers::try_from(outputs)
                    .map_err(cadmpeg_core::CodecError::from)?,
            ),
            native_ref: Some(object.id().to_owned()),
        });
    }
    first_feature::bind_first_features(ir, objects, &properties_by_owner, &mut losses);
    let mut initial_cycle_affected_features = BTreeSet::new();
    for object in objects
        .iter()
        .filter(|object| cycle_affected.contains(object.id().as_str()))
    {
        initial_cycle_affected_features.insert(feature_id(object)?);
    }
    append_placement_expression_parameters(
        &mut ir.model.parameters,
        &mut reads,
        objects,
        &properties_by_owner,
    )?;
    offset_parameters::append(
        &mut ir.model.parameters,
        &mut reads,
        objects,
        &properties_by_owner,
    )?;
    let read = FileParameters {
        parameters: reads,
        sheets,
    };
    let parameter_cycle_features = bind_parameter_dependencies(
        &mut ir.model.parameters,
        objects,
        properties,
        &initial_cycle_affected_features,
    )?;
    for object in objects {
        if !parameter_cycle_features.contains(&feature_id(object)?) {
            continue;
        }
        cycle_affected.insert(object.id().to_owned());
        if let Some(feature) = ir
            .model
            .features
            .iter_mut()
            .find(|feature| feature.native_ref.as_deref() == Some(object.id().as_str()))
        {
            feature.evaluation.set_definition(native_definition(
                ctx,
                &object.type_name,
                properties_by_owner
                    .get(object.id().as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            )?);
            feature.dependencies.clear();
        }
    }
    Ok((cycle_affected, losses, stored_sketches, read))
}

pub(crate) fn body_membership_property<'a>(
    properties: &'a [&PropertyRecord],
) -> Option<&'a PropertyRecord> {
    match (property(properties, "Group"), property(properties, "Model")) {
        (Some(group), None) | (None, Some(group)) if group.type_name == "App::PropertyLinkList" => {
            Some(group)
        }
        _ => None,
    }
}

fn body_membership_carrier_is_valid(properties: &[&PropertyRecord]) -> bool {
    match (property(properties, "Group"), property(properties, "Model")) {
        (None, None) => true,
        (Some(group), None) | (None, Some(group)) => group.type_name == "App::PropertyLinkList",
        (Some(_), Some(_)) => false,
    }
}

/// The tree node of Body `body`: the features it holds, of those its
/// membership list names, and its `Tip` where the Body holds it.
fn body_definition(
    body: &str,
    properties: &[&PropertyRecord],
    feature_ids: &HashMap<&str, FeatureId>,
    parent_map: &crate::product::ParentMap<'_>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    if !body_membership_carrier_is_valid(properties) {
        return Ok(None);
    }
    let mut children = Vec::new();
    if let Some(property) = body_membership_property(properties) {
        for target in property
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
            .filter(|target| parent_map.coordinate(target) == Some(body))
        {
            if let Some(feature) = feature_ids.get(target) {
                children.push(feature.clone());
            }
        }
    }
    let active_child = match body_tip(properties, feature_ids)? {
        BodyTipResolution::Valid(active_child) => {
            active_child.filter(|child| children.contains(child))
        }
        BodyTipResolution::Invalid => return Ok(None),
    };
    Ok(
        cadmpeg_ir::features::tree::TreeChildren::new(children, active_child)
            .ok()
            .map(|children| {
                FeatureDefinition::Operation(FeatureOperation::TreeNode {
                    role: FeatureTreeNodeRole::SolidBodies,
                    children,
                })
            }),
    )
}

enum BodyTipResolution {
    Valid(Option<FeatureId>),
    Invalid,
}

fn body_tip(
    properties: &[&PropertyRecord],
    feature_ids: &HashMap<&str, FeatureId>,
) -> Result<BodyTipResolution, CodecError> {
    let Some(property) = property(properties, "Tip") else {
        return Ok(BodyTipResolution::Valid(None));
    };
    if property.type_name != "App::PropertyLink" {
        return Ok(BodyTipResolution::Invalid);
    }
    Ok(match property.links() {
        [] | [None] => BodyTipResolution::Valid(None),
        [Some(link)]
            if link.subelements().is_empty()
                && link.document().is_none()
                && link.document_attribute().is_none() =>
        {
            let Some(target) = link.object() else {
                return Ok(BodyTipResolution::Valid(None));
            };
            match feature_ids.get(target) {
                Some(feature) => BodyTipResolution::Valid(Some(feature.clone())),
                None => BodyTipResolution::Invalid,
            }
        }
        _ => BodyTipResolution::Invalid,
    })
}

fn feature_ordinals<'a>(
    objects: &'a [ObjectRecord],
    properties_by_owner: &HashMap<&'a str, Vec<&'a PropertyRecord>>,
    parent_by_member: &HashMap<&'a str, FeatureId>,
    attachment_owners: &HashSet<&str>,
) -> Result<(HashMap<&'a str, u64>, BTreeSet<String>), CodecError> {
    let mut design_objects = Vec::new();
    design_objects.extend(
        objects
            .iter()
            .filter(|object| is_design_object(&object.type_name)),
    );
    let expression_objects = ExpressionObjects::new(objects, properties_by_owner);
    let mut object_by_feature = HashMap::new();

    let mut source_ordinals = Vec::new();
    for object in &design_objects {
        object_by_feature.insert(feature_id(object)?, object.id().as_str());
        source_ordinals.push(cadmpeg_core::decode::u64_from_index(object.order));
    }
    source_ordinals.sort_unstable_by(Ord::cmp);
    let unresolved_cycle = || {
        CodecError::malformed(
            "design object ordering lost an un-emitted object while resolving a cycle",
        )
    };
    let mut position_by_id = HashMap::new();
    for (position, object) in design_objects.iter().enumerate() {
        position_by_id.insert(object.id().as_str(), position);
    }
    if position_by_id.len() != design_objects.len() {
        return Err(unresolved_cycle());
    }

    // Kahn's algorithm. `waiting` counts the distinct design objects that must
    // still be emitted before each object is ready.
    let mut waiting = Vec::new();
    let mut dependents = Vec::new();
    dependents.resize_with(design_objects.len(), Vec::new);
    for (position, object) in design_objects.iter().enumerate() {
        let dependencies = design_object_dependencies(
            object,
            properties_by_owner,
            parent_by_member,
            &object_by_feature,
            &expression_objects,
            &position_by_id,
            attachment_owners,
        );
        waiting.push(dependencies.len());
        for dependency in dependencies {
            dependents[dependency].push(position);
        }
    }
    let mut ready = BinaryHeap::new();
    for (position, object) in design_objects.iter().enumerate() {
        if waiting[position] == 0 {
            ready.push(Reverse((object.order, position)));
        }
    }
    let mut by_source_order = (0..design_objects.len()).collect::<Vec<_>>();
    by_source_order.sort_unstable_by_key(|&position| (design_objects[position].order, position));
    let mut cycle_candidates = by_source_order.into_iter();
    let mut emitted = Vec::new();
    emitted.resize(design_objects.len(), false);
    let mut ordinals = HashMap::new();
    let mut cycle_affected = BTreeSet::new();

    for ordinal in source_ordinals {
        // The ready object earliest in source order is emitted next. When none
        // is ready, every un-emitted object is cycle-affected and the earliest
        // one is emitted anyway.
        let next = if let Some(Reverse((_, position))) = ready.pop() {
            position
        } else {
            if cycle_affected.is_empty() {
                for (position, object) in design_objects.iter().enumerate() {
                    if !emitted[position] {
                        cycle_affected.insert(object.id().to_owned());
                    }
                }
            }
            cycle_candidates
                .by_ref()
                .find(|&position| !emitted[position])
                .ok_or_else(unresolved_cycle)?
        };
        emitted[next] = true;
        ordinals.insert(design_objects[next].id().as_str(), ordinal);
        for &dependent in &dependents[next] {
            let Some(remaining) = waiting[dependent].checked_sub(1) else {
                continue;
            };
            waiting[dependent] = remaining;
            if remaining == 0 && !emitted[dependent] {
                ready.push(Reverse((design_objects[dependent].order, dependent)));
            }
        }
    }

    Ok((ordinals, cycle_affected))
}

/// Positions of the design objects that must be emitted before `object`.
fn design_object_dependencies(
    object: &ObjectRecord,
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
    parent_by_member: &HashMap<&str, FeatureId>,
    object_by_feature: &HashMap<FeatureId, &str>,
    expression_objects: &ExpressionObjects<'_>,
    position_by_id: &HashMap<&str, usize>,
    attachment_owners: &HashSet<&str>,
) -> BTreeSet<usize> {
    let id = object.id().as_str();
    let properties = properties_by_owner.get(id).map_or(&[][..], Vec::as_slice);
    let mut dependencies = BTreeSet::new();
    if let Some(parent) = parent_by_member
        .get(id)
        .and_then(|parent| object_by_feature.get(parent))
    {
        dependencies.extend(position_by_id.get(parent).copied());
    }
    if !is_body(&object.type_name) {
        for dependency in &object.dependencies {
            dependencies.extend(position_by_id.get(dependency.as_str()).copied());
        }
    }
    for dependency in expression_dependency_objects(object, properties, expression_objects) {
        dependencies.extend(position_by_id.get(dependency).copied());
    }
    if is_body(&object.type_name) {
        return dependencies;
    }
    for property in properties
        .iter()
        .copied()
        .filter(|property| dependency_link(object, property, attachment_owners))
    {
        for target in property
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
        {
            dependencies.extend(position_by_id.get(target).copied());
        }
    }
    dependencies
}

struct ExpressionObjects<'a> {
    names: HashMap<&'a str, &'a ObjectRecord>,
    labels: HashMap<String, Option<&'a ObjectRecord>>,
}

impl<'a> ExpressionObjects<'a> {
    fn new(
        objects: &'a [ObjectRecord],
        properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
    ) -> Self {
        let names = objects
            .iter()
            .map(|object| (object.name().as_str(), object))
            .collect();
        let mut labels = HashMap::new();
        for object in objects {
            let Some(properties) = properties_by_owner.get(object.id().as_str()) else {
                continue;
            };
            let Some(label) = property(properties, "Label")
                .filter(|property| property.type_name == "App::PropertyString")
                .and_then(|property| property.values().iter().find(|value| value.tag == "String"))
                .and_then(|value| value.attributes.get("value"))
            else {
                continue;
            };
            labels
                .entry(label.clone())
                .and_modify(|object| *object = None)
                .or_insert(Some(object));
        }
        Self { names, labels }
    }
}

fn expression_dependency_objects<'a>(
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    objects: &ExpressionObjects<'a>,
) -> BTreeSet<&'a str> {
    properties
        .iter()
        .filter(|property| property.type_name == "App::PropertyExpressionEngine")
        .flat_map(|property| property.values())
        .filter(|value| value.tag == "Expression")
        .filter_map(|value| value.attributes.get("expression"))
        .flat_map(|expression| expression_object_tokens(expression))
        .filter_map(|(owner, label)| {
            if label {
                objects.labels.get(owner).copied().flatten()
            } else {
                objects.names.get(owner).copied()
            }
        })
        .filter(|dependency| dependency.id() != object.id())
        .map(|dependency| dependency.id().as_str())
        .collect()
}

fn expression_object_tokens(expression: &str) -> Vec<(&str, bool)> {
    let bytes = expression.as_bytes();
    let mut cursor = 0;
    let mut owners = Vec::new();
    while cursor < bytes.len() {
        if matches!(bytes[cursor], b'\'' | b'"') {
            let quote = bytes[cursor];
            cursor += 1;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\\' {
                    cursor += 1;
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                } else if bytes[cursor] == quote {
                    cursor += 1;
                    break;
                } else {
                    cursor += 1;
                }
            }
            continue;
        }
        if bytes[cursor..].starts_with(b"<<") {
            let start = cursor + 2;
            let Some(end) = expression[start..].find(">>").map(|offset| start + offset) else {
                break;
            };
            cursor = end + 2;
            if bytes.get(cursor) == Some(&b'.') && (start == 2 || bytes[start - 3] != b'#') {
                owners.push((&expression[start..end], true));
            }
            continue;
        }
        if bytes[cursor].is_ascii_alphabetic() || bytes[cursor] == b'_' {
            let start = cursor;
            cursor += 1;
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_')
            {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b'.')
                && (start == 0 || !matches!(bytes[start - 1], b'#' | b'.'))
            {
                owners.push((&expression[start..cursor], false));
            }
            continue;
        }
        cursor += 1;
    }
    owners
}

fn dependency_link(
    object: &ObjectRecord,
    property: &PropertyRecord,
    attachment_owners: &HashSet<&str>,
) -> bool {
    if object.type_name == "PartDesign::SubShapeBinder"
        && matches!(property.name.as_str(), "Context" | "_CopiedLink")
    {
        return false;
    }
    if property.name == "BaseAttachment" && attachment_owners.contains(object.id().as_str()) {
        return false;
    }
    property.family == crate::native::PropertyFamily::Link
        && !matches!(
            property.type_name.as_str(),
            "App::PropertyLinkHidden"
                | "App::PropertyLinkListHidden"
                | "App::PropertyLinkSubHidden"
                | "App::PropertyLinkSubListHidden"
                | "App::PropertyXLinkSubHidden"
        )
}

/// Apply an operation's shape-refinement and boolean-tolerance controls.
fn post_processed_definition(
    ctx: &DecodeContext<'_>,
    definition: FeatureDefinition,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<FeatureDefinition, CodecError> {
    Ok(match post_process_controls(ctx, properties)? {
        PostProcessControlState::Absent => definition,
        PostProcessControlState::Valid {
            refine,
            fuzzy_tolerance,
        } => match definition {
            FeatureDefinition::Operation(operation) => FeatureDefinition::PostProcess {
                operation,
                refine,
                fuzzy_tolerance,
            },
            FeatureDefinition::PostProcess { .. } => native_definition(ctx, kind, properties)?,
        },
        PostProcessControlState::Malformed => native_definition(ctx, kind, properties)?,
    })
}

enum PostProcessControlState {
    Absent,
    Valid {
        refine: bool,
        fuzzy_tolerance: FuzzyTolerance,
    },
    Malformed,
}

/// Resolve the exact persisted controls an operation carries.
fn post_process_controls(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<PostProcessControlState, CodecError> {
    let refine = match unique_named_property(properties, "Refine") {
        NamedProperty::Present(property) => match direct_bool_value(ctx, property)? {
            Some(value) => Some(value),
            None => return Ok(PostProcessControlState::Malformed),
        },
        NamedProperty::Absent => None,
        NamedProperty::Duplicate => return Ok(PostProcessControlState::Malformed),
    };
    let fuzzy_tolerance = match unique_named_property(properties, "FuzzyTolerance") {
        NamedProperty::Present(property) => match direct_fuzzy_tolerance(ctx, property)? {
            Some(value) => Some(value),
            None => return Ok(PostProcessControlState::Malformed),
        },
        NamedProperty::Absent => None,
        NamedProperty::Duplicate => return Ok(PostProcessControlState::Malformed),
    };
    if refine.is_none() && fuzzy_tolerance.is_none() {
        return Ok(PostProcessControlState::Absent);
    }
    Ok(PostProcessControlState::Valid {
        refine: refine.unwrap_or(false),
        fuzzy_tolerance: fuzzy_tolerance.unwrap_or(FuzzyTolerance::KernelDefault),
    })
}

enum NamedProperty<'a> {
    Absent,
    Present(&'a PropertyRecord),
    Duplicate,
}

fn unique_named_property<'a>(properties: &[&'a PropertyRecord], name: &str) -> NamedProperty<'a> {
    match crate::native::unique_property(properties.iter().copied(), |property| {
        property.name == name
    }) {
        Ok(Some(property)) => NamedProperty::Present(property),
        Ok(None) => NamedProperty::Absent,
        Err(_) => NamedProperty::Duplicate,
    }
}

fn direct_spreadsheet_value<'a, 'input: 'a>(
    xml: &'a roxmltree::Document<'input>,
    tag: &str,
    property_id: &str,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    let total = xml
        .descendants()
        .filter(|node| node.has_tag_name(tag))
        .count();
    if total == 0 {
        return Err(CodecError::malformed(format_args!(
            "{property_id} has no {tag} value"
        )));
    }
    if total > 1 {
        return Err(CodecError::malformed(format_args!(
            "{property_id} has multiple {tag} values"
        )));
    }
    xml.root_element()
        .children()
        .find(|node| node.has_tag_name(tag))
        .ok_or_else(|| {
            CodecError::malformed(format_args!("{property_id} has no direct {tag} value"))
        })
}

/// The value a spreadsheet cell states by itself: the text of a text cell,
/// the length, angle, or real of a value cell (`cell_content`), or a number
/// with an optional length or angle unit written as the whole `=` formula. A
/// cell computed from other cells or functions, and a value of another
/// quantity, has no stated value.
const MILLIMETRES_PER_NANOMETRE: f64 = 1.0e-6;
const MILLIMETRES_PER_MICROMETRE: f64 = 1.0e-3;

fn spreadsheet_cell_value(content: &str) -> Option<StoredValue> {
    use cadmpeg_ir::design::units::Quantity;
    use cell_content::{CellContent, CellKind};
    let text = match cell_content::read(content) {
        CellContent::Formula(formula) => formula,
        CellContent::Text(text) => return Some(StoredValue::String(text.to_owned())),
        CellContent::Value(value) => {
            return match value.kind {
                CellKind::Quantity(Quantity::LENGTH) => {
                    Length::new(value.number).map(StoredValue::Length)
                }
                CellKind::Quantity(Quantity::ANGLE) => {
                    cadmpeg_ir::scalar::Angle::new(value.number).map(StoredValue::Angle)
                }
                CellKind::Quantity(Quantity::REAL) => {
                    cadmpeg_ir::scalar::FiniteReal::new(value.number).map(StoredValue::Real)
                }
                CellKind::Quantity(_) | CellKind::Native(_) => None,
            }
        }
    };
    let text = text.trim();
    let number_end = text
        .find(|character: char| !(character.is_ascii_digit() || "+-.eE".contains(character)))
        .unwrap_or(text.len());
    let number = text[..number_end]
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    let unit = text[number_end..].trim();
    // Millimetres per length unit and radians per angle unit.
    let length = match unit {
        "nm" => Some(MILLIMETRES_PER_NANOMETRE),
        "um" | "µm" => Some(MILLIMETRES_PER_MICROMETRE),
        "mm" => Some(1.0),
        "cm" => Some(10.0),
        "dm" => Some(100.0),
        "m" => Some(1000.0),
        "km" => Some(1.0e6),
        "in" | "\"" => Some(25.4),
        "ft" | "'" => Some(304.8),
        "thou" | "mil" => Some(0.0254),
        "yd" => Some(914.4),
        _ => None,
    };
    let angle = match unit {
        "deg" | "°" => Some(std::f64::consts::PI / 180.0),
        "rad" => Some(1.0),
        _ => None,
    };
    if unit.is_empty() {
        cadmpeg_ir::scalar::FiniteReal::new(number).map(StoredValue::Real)
    } else if let Some(scale) = length {
        Length::new(number * scale).map(StoredValue::Length)
    } else if let Some(scale) = angle {
        cadmpeg_ir::scalar::Angle::new(number * scale).map(StoredValue::Angle)
    } else {
        None
    }
}

fn append_spreadsheet(
    ctx: &DecodeContext<'_>,
    parameters: &mut Vec<DesignParameter>,
    reads: &mut Vec<StoredParameter>,
    sheets: &mut Vec<StoredSheet>,
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
) -> Result<Spreadsheet, CodecError> {
    let property = crate::native::unique_property(properties.iter().copied(), |property| {
        property.name == "cells" && property.type_name == "Spreadsheet::PropertySheet"
    })
    .map_err(|_| malformed("spreadsheet has multiple cells properties"))?
    .ok_or_else(|| {
        CodecError::malformed(format_args!(
            "spreadsheet {} has no cells property",
            object.id()
        ))
    })?;
    let xml = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!("invalid spreadsheet {}: {error}", property.id))
        })?;
    let cells = direct_spreadsheet_value(xml.tree(), "Cells", &property.id)?;
    let declared = cells
        .attribute("Count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!("{} has invalid Cells Count", property.id))
        })?;
    if declared > MAX_SKETCH_RECORDS {
        return Err(CodecError::malformed(format_args!(
            "{} cell count exceeds {MAX_SKETCH_RECORDS}",
            property.id
        )));
    }
    let found = cells
        .children()
        .filter(|node| node.has_tag_name("Cell"))
        .count();
    if declared != found {
        return Err(CodecError::malformed(format_args!(
            "{} declares {declared} cells but contains {}",
            property.id, found
        )));
    }
    let mut cell_ids = Vec::new();
    let mut merged_ranges: Vec<SpreadsheetRange> = Vec::new();
    for (index, cell) in cells
        .children()
        .filter(|node| node.has_tag_name("Cell"))
        .enumerate()
    {
        let address = cell.attribute("address").ok_or_else(|| {
            CodecError::malformed(format_args!("{} cell has no address", property.id))
        })?;
        let content = cell.attribute("content").unwrap_or_default();
        let name = cell.attribute("alias").unwrap_or(address);
        let mut retained = BTreeMap::new();
        retained.insert(
            cadmpeg_core::nonblank_literal!("address"),
            address.to_owned(),
        );
        for attribute in [
            cadmpeg_core::nonblank_literal!("alias"),
            cadmpeg_core::nonblank_literal!("alignment"),
            cadmpeg_core::nonblank_literal!("style"),
            cadmpeg_core::nonblank_literal!("foregroundColor"),
            cadmpeg_core::nonblank_literal!("backgroundColor"),
            cadmpeg_core::nonblank_literal!("displayUnit"),
            cadmpeg_core::nonblank_literal!("rowSpan"),
            cadmpeg_core::nonblank_literal!("colSpan"),
        ] {
            if let Some(value) = cell.attribute(attribute.as_str()) {
                retained.insert(attribute, value.to_owned());
            }
        }
        let cell_address = CellAddress::parse(address).ok_or_else(|| {
            CodecError::malformed(format_args!("{} cell has invalid address", property.id))
        })?;
        let address_key = cadmpeg_ir::ids::IdentityKey::encode_segment(address);
        let id = ParameterId::mint(design_identity_text(
            "parameter",
            object,
            format_args!(":cell:{address_key}"),
        ))
        .map_err(CodecError::malformed)?;
        cell_ids.push(SpreadsheetCell {
            address: cell_address,
            parameter: id.clone(),
        });
        if let Some(range) = merged_range(cell)? {
            if !merged_ranges
                .iter()
                .any(|existing| existing.contains(range.start()))
            {
                merged_ranges.push(range);
            }
        }
        admit_parameter(
            parameters,
            reads,
            StoredParameter {
                id,
                owner: Some(feature_id(object)?),
                position: u32::try_from(index).map_err(|_| {
                    CodecError::malformed(format_args!("FreeCAD ordinal {index} exceeds u32"))
                })?,
                name: name.to_owned(),
                expression: content.to_owned(),
                value: spreadsheet_cell_value(content),
                properties: retained,
                native_ref: Some(property.id.clone()),
            },
        );
    }
    let column_widths = spreadsheet_dimensions(
        ctx,
        properties,
        "Spreadsheet::PropertyColumnWidths",
        "columnWidths",
        "ColumnInfo",
        "Column",
        "width",
    )?;
    let row_heights = spreadsheet_dimensions(
        ctx,
        properties,
        "Spreadsheet::PropertyRowHeights",
        "rowHeights",
        "RowInfo",
        "Row",
        "height",
    )?;
    let id = SpreadsheetId::mint(design_identity_text(
        "spreadsheet",
        object,
        format_args!(""),
    ))
    .map_err(CodecError::malformed)?;
    let feature = feature_id(object)?;
    let native_ref = Some(object.id().to_owned());
    sheets.push(StoredSheet {
        feature: feature.clone(),
        sheet: DesignSpreadsheet::new(
            id.clone(),
            cell_ids.clone(),
            column_widths.clone(),
            row_heights.clone(),
            merged_ranges.clone(),
            native_ref.clone(),
        )
        .map_err(CodecError::malformed)?,
    });
    Spreadsheet::new(
        id,
        feature,
        cell_ids,
        column_widths,
        row_heights,
        merged_ranges,
        native_ref,
    )
    .map_err(CodecError::malformed)
}

fn spreadsheet_dimensions(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    type_name: &str,
    property_name: &str,
    container: &str,
    element: &str,
    value_name: &str,
) -> Result<Vec<SpreadsheetDimension>, CodecError> {
    let Some(property) = crate::native::unique_property(properties.iter().copied(), |property| {
        property.name == property_name && property.type_name == type_name
    })
    .map_err(|_| {
        CodecError::malformed(format_args!(
            "spreadsheet has multiple {property_name} properties"
        ))
    })?
    else {
        return Ok(Vec::new());
    };
    let xml = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid spreadsheet dimension {}: {error}",
                property.id
            ))
        })?;
    let root = direct_spreadsheet_value(xml.tree(), container, &property.id)?;
    let found = root
        .children()
        .filter(|node| node.has_tag_name(element))
        .count();
    let declared = root
        .attribute("Count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!("{} has invalid dimension count", property.id))
        })?;
    if declared != found || declared > MAX_SKETCH_RECORDS {
        return Err(CodecError::malformed(format_args!(
            "{} dimension count does not match its records",
            property.id
        )));
    }
    let mut dimensions = Vec::new();
    for record in root.children().filter(|node| node.has_tag_name(element)) {
        let name = record.attribute("name").ok_or_else(|| {
            CodecError::malformed(format_args!("{} dimension has no name", property.id))
        })?;
        let pixels = record
            .attribute(value_name)
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("{} dimension has invalid size", property.id))
            })?;
        let index = if element == "Column" {
            CellAddress::parse(&format!("{name}1"))
                .map(cadmpeg_ir::CellAddress::col)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "{} dimension has invalid column {name}",
                        property.id
                    ))
                })?
        } else {
            name.parse::<u32>()
                .ok()
                .filter(|row| *row > 0)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "{} dimension has invalid row {name}",
                        property.id
                    ))
                })?
        };
        let index = std::num::NonZeroU32::new(index).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} dimension index must be nonzero",
                property.id
            ))
        })?;
        dimensions.push(SpreadsheetDimension { index, pixels });
    }
    Ok(dimensions)
}

fn merged_range(cell: roxmltree::Node<'_, '_>) -> Result<Option<SpreadsheetRange>, CodecError> {
    let rows = cell
        .attribute("rowSpan")
        .map_or(Ok(1_i32), str::parse::<i32>)
        .map_err(|_| CodecError::Malformed("spreadsheet cell has invalid row span".into()))?;
    let columns = cell
        .attribute("colSpan")
        .map_or(Ok(1_i32), str::parse::<i32>)
        .map_err(|_| CodecError::Malformed("spreadsheet cell has invalid column span".into()))?;
    if rows < 1 || columns < 1 {
        return Ok(None);
    }
    if rows == 1 && columns == 1 {
        return Ok(None);
    }
    let start = cell
        .attribute("address")
        .ok_or_else(|| CodecError::Malformed("spreadsheet cell has no address".into()))?;
    let end = offset_cell_address(
        start,
        u32::try_from(rows - 1)
            .map_err(|_| CodecError::Malformed("spreadsheet cell span is out of range".into()))?,
        u32::try_from(columns - 1)
            .map_err(|_| CodecError::Malformed("spreadsheet cell span is out of range".into()))?,
    )
    .ok_or_else(|| CodecError::Malformed("spreadsheet cell span is out of range".into()))?;
    let start = CellAddress::parse(start)
        .ok_or_else(|| CodecError::Malformed("spreadsheet cell has invalid address".into()))?;
    let end = CellAddress::parse(&end)
        .ok_or_else(|| CodecError::Malformed("spreadsheet cell span is out of range".into()))?;
    SpreadsheetRange::new(start, end)
        .ok_or_else(|| CodecError::Malformed("spreadsheet cell span is out of range".into()))
        .map(Some)
}

fn offset_cell_address(address: &str, rows: u32, columns: u32) -> Option<String> {
    let (row, mut column) = cell_address(address)?;
    let row = row.checked_add(rows)?;
    column = column.checked_add(columns)?;
    // Seven base-26 letters hold every nonzero u32 column index.
    let mut label = [0_u8; 7];
    let mut start = label.len();
    while column > 0 {
        start = start.checked_sub(1)?;
        column -= 1;
        label[start] = b'A' + u8::try_from(column % 26).ok()?;
        column /= 26;
    }
    let letters = std::str::from_utf8(&label[start..]).ok()?;
    Some(format!("{letters}{row}"))
}

fn cell_address(address: &str) -> Option<(u32, u32)> {
    let split = address.find(|character: char| character.is_ascii_digit())?;
    let column = address[..split].bytes().try_fold(0_u32, |value, byte| {
        byte.is_ascii_uppercase().then(|| {
            value
                .checked_mul(26)?
                .checked_add(u32::from(byte - b'A' + 1))
        })?
    })?;
    let row = address[split..].parse::<u32>().ok()?;
    if row == 0 || column == 0 {
        return None;
    }
    Some((row, column))
}

#[cfg(test)]
fn range_contains_address(range: &SpreadsheetRange, address: &str) -> bool {
    CellAddress::parse(address).is_some_and(|address| range.contains(address))
}

fn append_operation_parameters(
    ctx: &DecodeContext<'_>,
    parameters: &mut Vec<DesignParameter>,
    reads: &mut Vec<StoredParameter>,
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
) -> Result<(), CodecError> {
    const NAMES: &[&str] = &[
        "Angle",
        "Angle2",
        "Radius",
        "Size",
        "Size2",
        "Length",
        "Length2",
        "Offset",
        "Offset2",
        "TaperAngle",
        "TaperAngle2",
        "Value",
        "Diameter",
        "Depth",
        "HoleCutDiameter",
        "HoleCutDepth",
        "HoleCutCountersinkAngle",
        "DrillPointAngle",
        "TaperedAngle",
        "ThreadPitch",
        "ThreadDiameter",
        "ThreadDepth",
        "CustomThreadClearance",
        "LengthFwd",
        "LengthRev",
        "TaperAngleRev",
        "Width",
        "Height",
        "Radius1",
        "Radius2",
        "Radius3",
        "Angle1",
        "Angle3",
        "Circumradius",
        "Polygon",
        "Xmin",
        "Ymin",
        "Zmin",
        "X2min",
        "Z2min",
        "Xmax",
        "Ymax",
        "Zmax",
        "X2max",
        "Z2max",
        "MaxDegree",
        "Occurrences",
        "Occurrences2",
        "Factor",
    ];
    let owner = feature_id(object)?;
    for property in properties
        .iter()
        .copied()
        .filter(|property| NAMES.contains(&property.name.as_str()))
    {
        if matches!(
            property.name.as_str(),
            "Offset" | "Offset2" | "TaperAngle" | "TaperAngle2"
        ) && !matches!(
            object.type_name.as_str(),
            "PartDesign::Pad" | "PartDesign::Pocket" | "Part::Extrusion"
        ) && !is_pattern(&object.type_name)
        {
            continue;
        }
        if matches!(
            property.name.as_str(),
            "LengthFwd" | "LengthRev" | "TaperAngleRev"
        ) && object.type_name != "Part::Extrusion"
        {
            continue;
        }
        if matches!(
            property.name.as_str(),
            "Width"
                | "Height"
                | "Radius1"
                | "Radius2"
                | "Radius3"
                | "Angle1"
                | "Angle3"
                | "Circumradius"
                | "Polygon"
                | "Xmin"
                | "Ymin"
                | "Zmin"
                | "X2min"
                | "Z2min"
                | "Xmax"
                | "Ymax"
                | "Zmax"
                | "X2max"
                | "Z2max"
        ) && !is_primitive(&object.type_name)
        {
            continue;
        }
        if property.name == "MaxDegree"
            && !matches!(
                object.type_name.as_str(),
                "Part::Loft" | "PartDesign::AdditiveLoft" | "PartDesign::SubtractiveLoft"
            )
        {
            continue;
        }
        if matches!(
            property.name.as_str(),
            "Occurrences" | "Occurrences2" | "Factor"
        ) && !is_pattern(&object.type_name)
        {
            continue;
        }
        if reads.iter().any(|parameter| {
            parameter.owner.as_ref() == Some(&owner) && parameter.name == property.name
        }) {
            continue;
        }
        let Some(value) = scalar_value(ctx, property)? else {
            continue;
        };
        let binding = expression_binding(properties, &property.name);
        let (engine, expression) = match binding {
            Some((engine, expression)) => (Some(engine), expression),
            None => match scalar_text(ctx, property, str::to_owned)? {
                Some(text) => (None, text),
                None => (None, format!("{}", value.get())),
            },
        };
        let mut parameter =
            property_parameter(object, owner.clone(), property, value, expression, engine)?;
        if matches!(
            property.type_name.as_str(),
            "App::PropertyInteger" | "App::PropertyIntegerConstraint"
        ) {
            parameter.value = scalar_text(ctx, property, str::parse::<i64>)?
                .and_then(Result::ok)
                .map(StoredValue::Integer);
        } else if property.name == "Factor" && is_pattern(&object.type_name) {
            parameter.value = Some(StoredValue::Real(value));
        }
        admit_parameter(parameters, reads, parameter);
    }
    Ok(())
}

/// The parameter of scalar property `property` of `object`, owned by
/// `owner`: its stored value `value`, a length or, for an angle carrier, an
/// angle stored in degrees, and its expression `expression`, which the
/// `ExpressionEngine` property `engine` binds where it is `Some`.
fn property_parameter(
    object: &ObjectRecord,
    owner: FeatureId,
    property: &PropertyRecord,
    value: FiniteReal,
    expression: String,
    engine: Option<String>,
) -> Result<StoredParameter, CodecError> {
    let is_angle = property.type_name.contains("Angle")
        || (object.type_name == "Part::Revolution" && property.name == "Angle");
    let mut retained = BTreeMap::new();
    if let Some(native_ref) = engine {
        retained.insert(
            cadmpeg_core::nonblank_literal!("expression_native_ref"),
            native_ref,
        );
    }
    Ok(StoredParameter {
        id: ParameterId::mint(design_identity_text(
            "parameter",
            object,
            format_args!(
                ":{}",
                cadmpeg_ir::ids::IdentityKey::encode_segment(&property.name)
            ),
        ))
        .map_err(CodecError::malformed)?,
        owner: Some(owner),
        position: u32::try_from(property.order).map_err(|_| {
            CodecError::malformed(format_args!(
                "FreeCAD ordinal {} exceeds u32",
                property.order
            ))
        })?,
        name: property.name.clone(),
        expression,
        value: if is_angle {
            cadmpeg_ir::scalar::Angle::new(value.get().to_radians()).map(StoredValue::Angle)
        } else {
            Some(StoredValue::Length(Length::from_assigned_real(value)))
        },
        properties: retained,
        native_ref: Some(property.id.clone()),
    })
}

struct SketchTransfer {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    constraints: Vec<SketchConstraint>,
    parameters: Vec<StoredParameter>,
    stored: StoredSketch,
    externals: BTreeMap<SketchEntityId, StoredExternal>,
}

fn sketch_carrier<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
) -> Option<roxmltree::Node<'a, 'input>> {
    let mut carriers = node.children().filter(|child| {
        child.is_element()
            && !matches!(
                child.tag_name().name(),
                "Construction" | "GeoExtensions" | "UID"
            )
    });
    let carrier = carriers.next()?;
    carriers.next().is_none().then_some(carrier)
}

fn validate_sketch_carrier(
    kind: &str,
    carrier: &roxmltree::Node<'_, '_>,
    ordinal: usize,
) -> Result<(), CodecError> {
    let Some(expected) = (match kind {
        "Part::GeomLine" => Some("GeomLine"),
        "Part::GeomLineSegment" => Some("LineSegment"),
        "Part::GeomCircle" => Some("Circle"),
        "Part::GeomArcOfCircle" => Some("ArcOfCircle"),
        "Part::GeomEllipse" => Some("Ellipse"),
        "Part::GeomArcOfEllipse" => Some("ArcOfEllipse"),
        "Part::GeomHyperbola" => Some("Hyperbola"),
        "Part::GeomArcOfHyperbola" => Some("ArcOfHyperbola"),
        "Part::GeomParabola" => Some("Parabola"),
        "Part::GeomArcOfParabola" => Some("ArcOfParabola"),
        "Part::GeomPoint" => Some("GeomPoint"),
        "Part::GeomBSplineCurve" => Some("BSplineCurve"),
        _ => None,
    }) else {
        return Ok(());
    };
    if carrier.tag_name().name() == expected {
        return Ok(());
    }
    Err(CodecError::malformed(format_args!(
        "sketch Geometry record {ordinal} declares {kind} but carries <{}>, expected <{expected}>",
        carrier.tag_name().name()
    )))
}

/// An external geometry's reference, its reference index, and its
/// `ExternalGeometryExtension` flags.
type ExternalGeometryMetadata = (Option<String>, Option<usize>, Option<u64>);

fn external_geometry_metadata(
    node: roxmltree::Node<'_, '_>,
    ordinal: usize,
) -> Result<ExternalGeometryMetadata, CodecError> {
    let mut extensions = node
        .children()
        .filter(|child| child.has_tag_name("GeoExtensions"))
        .flat_map(|container| container.children())
        .filter(|child| {
            child.has_tag_name("GeoExtension")
                && child.attribute("type") == Some("Sketcher::ExternalGeometryExtension")
        });
    let extension = extensions.next();
    if extensions.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "sketch ExternalGeo Geometry record {ordinal} has multiple ExternalGeometryExtension values"
        )));
    }
    let extension_ref = extension.and_then(|extension| extension.attribute("Ref"));
    let geometry_ref = node.attribute("ref");
    if let (Some(extension_ref), Some(geometry_ref)) = (extension_ref, geometry_ref) {
        if extension_ref != geometry_ref {
            return Err(CodecError::malformed(format_args!(
                "sketch ExternalGeo Geometry record {ordinal} has conflicting Ref and ref values"
            )));
        }
    }
    let reference = extension_ref
        .or(geometry_ref)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    let parse_index = |value: &str| {
        let index = value.parse::<i64>().map_err(|_| {
            CodecError::malformed(format_args!(
                "sketch ExternalGeo Geometry record {ordinal} has invalid reference index"
            ))
        })?;
        match index {
            -1 => Ok(None),
            _ => usize::try_from(index).map(Some).map_err(|_| {
                CodecError::malformed(format_args!(
                "sketch ExternalGeo Geometry record {ordinal} has invalid reference index {index}"
            ))
            }),
        }
    };
    let extension_index = extension
        .and_then(|extension| extension.attribute("RefIndex"))
        .map(parse_index)
        .transpose()?;
    let geometry_index = node.attribute("refIndex").map(parse_index).transpose()?;
    if let (Some(extension_index), Some(geometry_index)) = (extension_index, geometry_index) {
        if extension_index != geometry_index {
            return Err(CodecError::malformed(format_args!(
                "sketch ExternalGeo Geometry record {ordinal} has conflicting RefIndex and refIndex values"
            )));
        }
    }
    let reference_index = extension_index.or(geometry_index).flatten();

    let extension_flags = extension
        .and_then(|extension| extension.attribute("Flags"))
        .map(|value| {
            value.parse::<u64>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "sketch ExternalGeo Geometry record {ordinal} has invalid Flags"
                ))
            })
        })
        .transpose()?;
    let geometry_flags = node
        .attribute("flags")
        .map(|value| {
            value.parse::<u64>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "sketch ExternalGeo Geometry record {ordinal} has invalid flags"
                ))
            })
        })
        .transpose()?;
    if let (Some(extension_flags), Some(geometry_flags)) = (extension_flags, geometry_flags) {
        if extension_flags != geometry_flags {
            return Err(CodecError::malformed(format_args!(
                "sketch ExternalGeo Geometry record {ordinal} has conflicting Flags and flags values"
            )));
        }
    }
    Ok((
        reference,
        reference_index,
        extension_flags.or(geometry_flags),
    ))
}

fn validate_external_geo_prefix(
    records: &[roxmltree::Node<'_, '_>],
    owner: &str,
) -> Result<(), CodecError> {
    if records.len() < EXTERNAL_GEO_AXIS_COUNT {
        return Err(CodecError::malformed(format_args!(
            "{owner} must contain the two reserved ExternalGeo axis records"
        )));
    }
    for (index, (expected_value, expected_label)) in
        [(-1_i64, "-1"), (-2_i64, "-2")].into_iter().enumerate()
    {
        let node = records[index];
        let id = node.attribute("id").ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{owner} reserved ExternalGeo record {} has no id",
                index + 1
            ))
        })?;
        if id.parse::<i64>().ok() != Some(expected_value) {
            return Err(CodecError::malformed(format_args!(
                "{owner} reserved ExternalGeo record {} has id {id}, expected {expected_label}",
                index + 1
            )));
        }
        let (reference, reference_index, _) = external_geometry_metadata(node, index + 1)?;
        if reference.is_some() || reference_index.is_some() {
            return Err(CodecError::malformed(format_args!(
                "{owner} reserved ExternalGeo record {} has an external reference",
                index + 1
            )));
        }
    }
    Ok(())
}

fn external_link_key(reference: &crate::native::LinkTarget) -> Result<Option<String>, CodecError> {
    let Some(object) = reference.object() else {
        return Ok(None);
    };
    let [subelement] = reference.subelements() else {
        return Err(CodecError::malformed(format_args!(
            "sketch ExternalGeometry link to {object} requires exactly one subelement"
        )));
    };
    Ok(Some(format!(
        "{}.{subelement}",
        crate::native::id_key(object)
    )))
}

struct ExternalLinkIndices {
    current: HashMap<String, usize>,
    legacy: HashMap<String, Option<usize>>,
}

impl ExternalLinkIndices {
    fn get(&self, key: &str) -> Option<usize> {
        self.current
            .get(key)
            .copied()
            .or_else(|| self.legacy.get(key).copied().flatten())
    }
}

fn external_link_indices(
    references: Option<&PropertyRecord>,
) -> Result<ExternalLinkIndices, CodecError> {
    let mut current = HashMap::new();
    let mut legacy = HashMap::new();
    if let Some(references) = references {
        let values = references
            .values()
            .iter()
            .filter(|value| value.tag == "Link")
            .collect::<Vec<_>>();
        for (index, reference) in references.links().iter().enumerate() {
            let Some(reference) = reference else {
                continue;
            };
            let Some(live_key) = external_link_key(reference)? else {
                continue;
            };
            let prefix = reference
                .object()
                .map(crate::native::id_key)
                .unwrap_or_default();
            let value = values.get(index);
            let shadow = value.and_then(|value| {
                value
                    .attributes
                    .get("shadowed")
                    .or_else(|| value.attributes.get("shadow"))
            });
            let selector = shadow.map_or(reference.subelements()[0].as_str(), String::as_str);
            let mapped = match selector.rsplit_once('.') {
                Some((path, _))
                    if path
                        .rsplit('.')
                        .next()
                        .is_some_and(|segment| segment.starts_with(';')) =>
                {
                    path
                }
                _ => selector,
            };
            let current_key = format!("{prefix}.{mapped}");
            if current.insert(current_key.clone(), index).is_some() {
                return Err(CodecError::malformed(format_args!(
                    "sketch ExternalGeometry links contain duplicate current key {current_key}"
                )));
            }
            let mut aliases = vec![live_key];
            if let Some(old) = value.and_then(|value| value.attributes.get("sub")) {
                aliases.push(format!("{prefix}.{old}"));
            }
            for alias in aliases {
                legacy
                    .entry(alias)
                    .and_modify(|previous| {
                        if *previous != Some(index) {
                            *previous = None;
                        }
                    })
                    .or_insert(Some(index));
            }
        }
    }
    Ok(ExternalLinkIndices { current, legacy })
}

fn sketch_attributes(carrier: Option<roxmltree::Node<'_, '_>>) -> BTreeMap<String, String> {
    let mut attributes = BTreeMap::new();
    if let Some(carrier) = carrier {
        for attribute in carrier.attributes() {
            attributes.insert(attribute.name().to_owned(), attribute.value().to_owned());
        }
    }
    attributes
}

fn parse_sketch(
    ctx: &DecodeContext<'_>,
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    profile_work: &WorkBudget,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<SketchTransfer, CodecError> {
    let id = SketchId::mint(design_identity_text("sketch", object, format_args!("")))
        .map_err(CodecError::malformed)?;
    let mut entities = Vec::new();
    let mut externals = BTreeMap::new();
    let mut matched_references = BTreeSet::new();
    if let Some(geometry) = property(properties, "Geometry") {
        if geometry.type_name != "Part::PropertyGeometryList" {
            return Err(CodecError::malformed(format_args!(
                "{} has runtime type {}, expected Part::PropertyGeometryList",
                geometry.id, geometry.type_name
            )));
        }
        let xml = ctx
            .parse_xml(geometry.xml.text(), "FreeCAD XML tree")
            .map_err(|error| {
                let CodecError::Malformed(error) = error else {
                    return error;
                };
                CodecError::malformed(format_args!(
                    "invalid sketch geometry {}: {error}",
                    geometry.id
                ))
            })?;
        let records = direct_counted_records(xml.tree(), "GeometryList", "Geometry", &geometry.id)?;
        for (index, node) in records.into_iter().enumerate() {
            let carrier = sketch_carrier(node);
            if let (Some(kind), Some(carrier)) = (node.attribute("type"), carrier.as_ref()) {
                validate_sketch_carrier(kind, carrier, index + 1)?;
            }
            let native_kind = node
                .attribute("type")
                .or_else(|| carrier.map(|child| child.tag_name().name()))
                .unwrap_or("unknown");
            let native_kind = native_kind.to_owned();
            let attributes = sketch_attributes(carrier);
            let geometry_value = match carrier
                .map(|carrier| sketch_nurbs(&native_kind, carrier))
                .transpose()?
                .flatten()
            {
                Some(nurbs) => nurbs,
                None => sketch_geometry(&native_kind, &attributes)?,
            };
            entities.push(
                SketchEntity::new(
                    SketchEntityId::mint(design_identity_text(
                        "sketch-entity",
                        object,
                        format_args!(":{}", index + 1),
                    ))
                    .map_err(CodecError::malformed)?,
                    id.clone(),
                    geometry_value,
                )
                .with_construction(node.descendants().any(|child| {
                    child.has_tag_name("Construction")
                        && child.attribute("value").is_some_and(|value| value != "0")
                }))
                .with_native_ref(Some(geometry.id.clone())),
            );
        }
    }
    if let Some(external_geometry) = property(properties, "ExternalGeo") {
        match sketch_cache::project(
            ctx,
            object,
            &id,
            external_geometry,
            property(properties, "ExternalGeometry"),
        ) {
            Ok(cache) => {
                entities.extend(cache.entities);
                externals.extend(cache.externals);
                matched_references = cache.matched_references;
                losses.extend(cache.losses);
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                losses.push(crate::loss::FreecadLossCode::SketchExternalCacheUnresolved.note(
                    format!("sketch {} external geometry cache was not projected: {error}; live geometry and links retained", object.name())));
            }
        }
    }
    if let Some(references) = property(properties, "ExternalGeometry") {
        for (external_index, reference) in references.links().iter().enumerate() {
            if matched_references.contains(&external_index) {
                continue;
            }
            let Some(reference) = reference.as_ref() else {
                continue;
            };
            let Some(target_object) = reference.object() else {
                continue;
            };
            let numeric_suffix = format!(":external:{external_index}");
            let entity_kind = if entities
                .iter()
                .any(|entity| entity.id().as_str().ends_with(&numeric_suffix))
            {
                "external-link"
            } else {
                "external"
            };
            let entity_id = SketchEntityId::mint(design_identity_text(
                "sketch-entity",
                object,
                format_args!(":{entity_kind}:{external_index}"),
            ))
            .map_err(CodecError::malformed)?;
            externals.insert(
                entity_id.clone(),
                StoredExternal {
                    flags: None,
                    link: Some((target_object.to_owned(), reference.subelements().to_vec())),
                },
            );
            entities.push(
                SketchEntity::new(
                    entity_id,
                    id.clone(),
                    SketchGeometry::try_from(SketchGeometryDefinition::ExternalReference {
                        document: reference.document_name().map(ToOwned::to_owned),
                        object: cadmpeg_core::text::NonBlankString::new(target_object.to_owned())
                            .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("object must not be empty")
                        })?,
                        subelements: reference.subelements().to_vec(),
                    })
                    .map_err(CodecError::malformed)?,
                )
                .with_construction(true)
                .with_native_ref(Some(references.id.clone()))
                .with_geometry_ref(Some(references.id.clone()))
                .with_endpoint_refs(reference.subelements().to_vec()),
            );
        }
    }
    let (horizontal_axis, vertical_axis, root_point) = builtin_reference_usage(ctx, properties)?;
    if horizontal_axis {
        entities.push(
            SketchEntity::new(
                SketchEntityId::mint(design_identity_text(
                    "sketch-entity",
                    object,
                    format_args!(":reference-horizontal-axis"),
                ))
                .map_err(CodecError::malformed)?,
                id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::ReferenceLine {
                    origin: Point2::new(0.0, 0.0),
                    direction: Point2::new(1.0, 0.0),
                })
                .map_err(CodecError::malformed)?,
            )
            .with_construction(true)
            .with_native_ref(Some(object.id().to_owned())),
        );
    }
    if vertical_axis {
        entities.push(
            SketchEntity::new(
                SketchEntityId::mint(design_identity_text(
                    "sketch-entity",
                    object,
                    format_args!(":reference-vertical-axis"),
                ))
                .map_err(CodecError::malformed)?,
                id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::ReferenceLine {
                    origin: Point2::new(0.0, 0.0),
                    direction: Point2::new(0.0, 1.0),
                })
                .map_err(CodecError::malformed)?,
            )
            .with_construction(true)
            .with_native_ref(Some(object.id().to_owned())),
        );
    }
    if root_point {
        entities.push(
            SketchEntity::new(
                SketchEntityId::mint(design_identity_text(
                    "sketch-entity",
                    object,
                    format_args!(":reference-root-point"),
                ))
                .map_err(CodecError::malformed)?,
                id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(0.0, 0.0),
                })
                .map_err(CodecError::malformed)?,
            )
            .with_construction(true)
            .with_native_ref(Some(object.id().to_owned())),
        );
    }
    let ParsedConstraints {
        constraints,
        stored: stored_constraints,
        parameters,
    } = parse_constraints(ctx, object, properties, &id, &entities, losses)?;
    let profiles = build_profiles(&entities, &constraints, profile_work).unwrap_or_else(|| {
        losses.push(
            crate::loss::FreecadLossCode::SketchProfileMatchingBounded.note(format!(
                "sketch {} profiles are not chained: endpoint matching reached \
                 MAX_PROFILE_ENDPOINT_CANDIDATES ({MAX_PROFILE_ENDPOINT_CANDIDATES} candidates \
                 per sketch); sketch entities and constraints are retained",
                object.name()
            )),
        );
        Vec::new()
    });
    let placement = match sketch_frame(properties) {
        Some((origin, normal, u_axis)) => SketchPlacement::try_resolved(origin, normal, u_axis)
            .map_err(cadmpeg_core::CodecError::malformed)?,
        None => SketchPlacement::Unresolved {},
    };
    let stored = StoredSketch {
        id: id.clone(),
        feature: feature_id(object)?,
        name: object.name().to_owned(),
        native_ref: Some(object.id().to_owned()),
        frame: stated_frame(placement),
        entities: entities.iter().map(stated_entity).collect(),
        constraints: stored_constraints,
    };
    Ok(SketchTransfer {
        sketch: Sketch {
            id,
            name: Some(object.name().to_owned()),
            configuration: None,
            visible: None,
            placement,
            profiles: cadmpeg_ir::sketches::SketchProfiles::try_from(profiles)
                .map_err(cadmpeg_core::CodecError::malformed)?,
            native_ref: Some(object.id().to_owned()),
        },
        entities,
        constraints,
        parameters,
        stored,
        externals,
    })
}

/// The frame `placement` stores, where its axes normalize: its `x` axis the
/// stored `u` axis and its `z` axis the stored normal.
fn stated_frame(placement: SketchPlacement) -> Option<FrameValue> {
    let (origin, normal, u_axis) = placement.resolved()?;
    let z_axis = UnitVector3::normalized_nonzero(normal)?;
    let x_axis = UnitVector3::normalized_nonzero(u_axis)?;
    let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis,
    })
}

/// The stored entity of one admitted geometry element.
fn stated_entity(entity: &SketchEntity) -> StoredEntity {
    StoredEntity {
        id: entity.id().clone(),
        curve: stated_curve(&entity.geometry),
        native_kind: stated_kind(&entity.geometry),
        construction: entity.construction,
        native_ref: entity.native_ref.clone(),
    }
}

/// The planar curve of an admitted sketch geometry, where the geometry is a
/// point, a line, a circle, an arc, a conic, or a NURBS curve whose
/// directions have a length.
fn stated_curve(geometry: &SketchGeometry) -> Option<PlanarCurve> {
    Some(match geometry.definition() {
        SketchGeometryDefinition::Point { position } => PlanarCurve::Point(*position),
        SketchGeometryDefinition::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        SketchGeometryDefinition::ReferenceLine { origin, direction } => {
            let [u, v] = [direction.get().u, direction.get().v];
            let length = u.portable_hypot(v);
            PlanarCurve::InfiniteLine {
                through: *origin,
                direction: UnitVector2::new([u / length, v / length])?,
            }
        }
        SketchGeometryDefinition::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        },
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Ellipse {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [radii.major(), radii.minor()],
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Hyperbola {
            center,
            major_angle,
            major_radius,
            minor_radius,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Hyperbola {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [*major_radius, *minor_radius],
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Parabola {
            vertex,
            axis_angle,
            focal_length,
            bounds,
        } => {
            let (sin, cos) = axis_angle.get().portable_sin_cos();
            PlanarCurve::Parabola {
                vertex: *vertex,
                axis: UnitVector2::new([cos, sin])?,
                focal: *focal_length,
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        SketchGeometryDefinition::Text { .. }
        | SketchGeometryDefinition::ExternalReference { .. }
        | SketchGeometryDefinition::Native { .. } => return None,
    })
}

/// The kind of an entity with no planar curve, named `fcstd:<class>`.
fn stated_kind(geometry: &SketchGeometry) -> NonBlankString {
    let codec = cadmpeg_core::nonblank_literal!("fcstd");
    let name = match geometry.definition() {
        SketchGeometryDefinition::Native { native_kind } => native_kind.as_str(),
        SketchGeometryDefinition::Point { .. } => "point",
        SketchGeometryDefinition::Line { .. } => "line",
        SketchGeometryDefinition::ReferenceLine { .. } => "reference_line",
        SketchGeometryDefinition::Circle { .. } => "circle",
        SketchGeometryDefinition::Arc { .. } => "arc",
        SketchGeometryDefinition::Ellipse { .. } => "ellipse",
        SketchGeometryDefinition::Hyperbola { .. } => "hyperbola",
        SketchGeometryDefinition::Parabola { .. } => "parabola",
        SketchGeometryDefinition::Nurbs { .. } => "nurbs",
        SketchGeometryDefinition::Text { .. } => "text",
        SketchGeometryDefinition::ExternalReference { .. } => "external_reference",
    };
    match name
        .strip_prefix(codec.as_str())
        .filter(|tail| tail.starts_with(':'))
    {
        Some(tail) => codec.with_suffix(tail),
        None => codec.with_suffix(&format!(":{name}")),
    }
}

/// The role an internal alignment gives its helper, with the
/// `InternalAlignmentType` name and the pole or knot index.
fn stored_alignment(definition: &SketchConstraintDefinitionInput) -> Option<StoredAlignment> {
    use cadmpeg_ir::sketches::SketchInternalAlignment as Alignment;
    let SketchConstraintDefinitionInput::InternalAlignment {
        helper,
        parent,
        alignment,
    } = definition
    else {
        return None;
    };
    let (name, index, role) = match alignment {
        Alignment::EllipseMajorDiameter => ("EllipseMajorDiameter", None, DefiningRole::MajorAxis),
        Alignment::EllipseMinorDiameter => ("EllipseMinorDiameter", None, DefiningRole::MinorAxis),
        Alignment::EllipseFocus1 => ("EllipseFocus1", None, DefiningRole::Focus(1)),
        Alignment::EllipseFocus2 => ("EllipseFocus2", None, DefiningRole::Focus(2)),
        Alignment::HyperbolaMajor => ("HyperbolaMajor", None, DefiningRole::MajorAxis),
        Alignment::HyperbolaMinor => ("HyperbolaMinor", None, DefiningRole::MinorAxis),
        Alignment::HyperbolaFocus => ("HyperbolaFocus", None, DefiningRole::Focus(1)),
        Alignment::ParabolaFocus => ("ParabolaFocus", None, DefiningRole::Focus(1)),
        Alignment::BsplineControlPoint(index) => (
            "BSplineControlPoint",
            Some(*index),
            DefiningRole::Pole(*index),
        ),
        Alignment::BsplineKnotPoint(index) => {
            ("BSplineKnotPoint", Some(*index), DefiningRole::Knot(*index))
        }
        Alignment::ParabolaFocalAxis => (
            "ParabolaFocalAxis",
            None,
            DefiningRole::Native(cadmpeg_core::nonblank_literal!("fcstd:parabola_focal_axis")),
        ),
    };
    Some(StoredAlignment {
        helper: helper.clone(),
        parent: parent.clone(),
        name,
        index,
        role,
    })
}

fn builtin_reference_usage(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<(bool, bool, bool), CodecError> {
    let Some(property) = property(properties, "Constraints") else {
        return Ok((false, false, false));
    };
    let xml = match ctx.parse_xml(property.xml.text(), "FreeCAD XML tree") {
        Ok(tree) => tree,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => {
            return Ok((false, false, false));
        }
    };
    let mut horizontal = false;
    let mut vertical = false;
    let mut root = false;
    for node in xml
        .descendants()
        .filter(|node| node.has_tag_name("Constrain"))
    {
        let type_code = int_attr(node, "Type");
        let Ok(operands) = constraint_operands(node) else {
            continue;
        };
        root |= matches!(type_code, Some(7 | 8)) && operands.len() == 1;
        for (entity, position) in operands {
            if type_code == Some(9) {
                horizontal |= entity == -1;
                vertical |= entity == -2;
                if matches!(entity, -1 | -2) {
                    continue;
                }
            }
            horizontal |= entity == -1 && position == 0;
            root |= matches!(entity, -1 | -2) && position == 1;
            vertical |= entity == -2 && position == 0;
        }
    }
    Ok((horizontal, vertical, root))
}

/// Lanes of a sketch B-spline record, as the source states them.
struct SketchNurbsLanes {
    degree: u32,
    knots: Vec<FiniteReal>,
    control_points: Vec<FinitePoint2>,
    weights: Option<Vec<NonZeroReal>>,
    periodic: bool,
}

fn sketch_nurbs(
    kind: &str,
    node: roxmltree::Node<'_, '_>,
) -> Result<Option<SketchGeometry>, CodecError> {
    if matches!(kind, "Part::GeomBSplineCurve" | "BSplineCurve")
        || node.has_tag_name("BSplineCurve")
    {
        for (attribute, tag) in [("PolesCount", "Pole"), ("KnotsCount", "Knot")] {
            if let Some(raw_count) = node.attribute(attribute) {
                let count = raw_count.parse::<usize>().map_err(|_| {
                    CodecError::malformed(format_args!(
                        "sketch B-spline {attribute} is not a count"
                    ))
                })?;
                if count == 0
                    || count
                        != node
                            .children()
                            .filter(|child| child.has_tag_name(tag))
                            .count()
                {
                    return Err(CodecError::malformed(format_args!(
                        "sketch B-spline {attribute} disagrees with {tag} records"
                    )));
                }
            }
        }
        for knot in node.children().filter(|child| child.has_tag_name("Knot")) {
            if knot
                .attribute("Mult")
                .and_then(|value| value.parse::<usize>().ok())
                == Some(0)
            {
                return Err(CodecError::malformed(
                    "sketch B-spline knot multiplicity is zero",
                ));
            }
        }
    }
    let Some(lanes) = sketch_nurbs_lanes(kind, node) else {
        return Ok(None);
    };
    let degree = usize::try_from(lanes.degree)
        .map_err(|_| CodecError::malformed("sketch B-spline degree exceeds usize"))?;
    let padding = if lanes.periodic {
        crate::brep::periodic_knot_padding(&lanes.knots, lanes.degree)?
    } else {
        0
    };
    let expected = lanes
        .control_points
        .len()
        .checked_add(degree + 1 - padding)
        .ok_or_else(|| CodecError::malformed("sketch B-spline knot count overflow"))?;
    if lanes.knots.len() != expected {
        return Err(CodecError::malformed(format_args!(
            "sketch B-spline multiplicities must sum to {expected}, found {}",
            lanes.knots.len()
        )));
    }
    let knots = if lanes.periodic {
        let Some(knots) = crate::brep::extend_periodic_knots(&lanes.knots, padding) else {
            return Ok(None);
        };
        knots
    } else {
        lanes.knots
    };
    let mut control_points = lanes.control_points;
    control_points.extend_from_within(..padding);
    let mut weights = lanes.weights;
    if let Some(weights) = &mut weights {
        weights.extend_from_within(..padding);
    }
    Ok(Some(SketchGeometry::nurbs(
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_checked_lanes(
            lanes.degree,
            KnotVector::from_finite_lanes(knots)?,
            control_points,
            weights,
            lanes.periodic,
        )?,
    )))
}

fn sketch_nurbs_lanes(kind: &str, node: roxmltree::Node<'_, '_>) -> Option<SketchNurbsLanes> {
    if !matches!(kind, "Part::GeomBSplineCurve" | "BSplineCurve")
        && !node.has_tag_name("BSplineCurve")
    {
        return None;
    }
    let degree = node.attribute("Degree")?.parse::<u32>().ok()?;
    let periodic = match node.attribute("IsPeriodic")? {
        "1" | "true" | "True" => true,
        "0" | "false" | "False" => false,
        _ => return None,
    };
    let pole_count = node.attribute("PolesCount")?.parse::<usize>().ok()?;
    let knot_count = node.attribute("KnotsCount")?.parse::<usize>().ok()?;
    if pole_count == 0
        || knot_count == 0
        || pole_count > MAX_SKETCH_RECORDS
        || knot_count > MAX_SKETCH_RECORDS
    {
        return None;
    }
    if node
        .children()
        .filter(|child| child.has_tag_name("Pole"))
        .count()
        != pole_count
    {
        return None;
    }
    let mut poles = Vec::new();
    for pole in node.children().filter(|child| child.has_tag_name("Pole")) {
        let point = FinitePoint2::new(Point2::new(
            pole.attribute("X")?.parse().ok()?,
            pole.attribute("Y")?.parse().ok()?,
        ))?;
        let z = FiniteReal::new(pole.attribute("Z")?.parse::<f64>().ok()?)?;
        if z.get() != 0.0 {
            return None;
        }
        let weight = PositiveReal::new(pole.attribute("Weight")?.parse::<f64>().ok()?)?;
        poles.push((point, weight));
    }
    if node
        .children()
        .filter(|child| child.has_tag_name("Knot"))
        .count()
        != knot_count
    {
        return None;
    }
    let mut knots = Vec::new();
    for knot in node.children().filter(|child| child.has_tag_name("Knot")) {
        knots.push((
            FiniteReal::new(knot.attribute("Value")?.parse::<f64>().ok()?)?,
            knot.attribute("Mult")?.parse::<usize>().ok()?,
        ));
    }
    if poles.len() != pole_count
        || knots.len() != knot_count
        || degree == 0
        || usize::try_from(degree)
            .ok()
            .is_none_or(|degree| degree >= pole_count)
        || knots
            .iter()
            .any(|(_, multiplicity)| *multiplicity == 0 || *multiplicity > MAX_SKETCH_RECORDS)
        || knots
            .windows(2)
            .any(|pair| pair[0].0.get() >= pair[1].0.get())
    {
        return None;
    }
    let expanded_count = knots.iter().try_fold(0_usize, |count, (_, multiplicity)| {
        count.checked_add(*multiplicity)
    })?;
    if expanded_count > MAX_SKETCH_RECORDS {
        return None;
    }
    let mut full_knots = Vec::new();
    full_knots.extend(
        knots.iter().flat_map(|(value, multiplicity)| {
            std::iter::repeat_with(|| *value).take(*multiplicity)
        }),
    );
    let mut control_points = Vec::new();
    control_points.extend(poles.iter().map(|(point, _)| *point));
    let mut weights = Vec::new();
    weights.extend(poles.iter().map(|(_, weight)| *weight));
    let weights = if weights.iter().any(|weight| weight.get() != 1.0) {
        let mut converted = Vec::new();
        converted.extend(weights.into_iter().map(NonZeroReal::from));
        Some(converted)
    } else {
        None
    };
    Some(SketchNurbsLanes {
        degree,
        knots: full_knots,
        control_points,
        weights,
        periodic,
    })
}

/// The frame of a sketch: its `Placement`, else its `AttachmentOffset`, else
/// the identity. `None` where the carrier is stored in a form the decoder
/// cannot read; the product layer gives that carrier up.
fn sketch_frame(properties: &[&PropertyRecord]) -> Option<(Point3, Vector3, Vector3)> {
    let Some(property) =
        property(properties, "Placement").or_else(|| property(properties, "AttachmentOffset"))
    else {
        return Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ));
    };
    if property.type_name != "App::PropertyPlacement"
        || property.values().len() != 1
        || property.values()[0].tag != "PropertyPlacement"
    {
        return None;
    }
    placement_frame(properties).map(|(origin, normal, x_axis, _)| (origin, normal, x_axis))
}

fn placement_frame(properties: &[&PropertyRecord]) -> Option<(Point3, Vector3, Vector3, Vector3)> {
    let property =
        property(properties, "Placement").or_else(|| property(properties, "AttachmentOffset"))?;
    let matrix = crate::placement::placement_matrix_unreported(property)?.rows();
    let column = |index| Vector3::new(matrix[0][index], matrix[1][index], matrix[2][index]);
    Some((
        Point3::new(matrix[0][3], matrix[1][3], matrix[2][3]),
        column(2),
        column(0),
        column(1),
    ))
}

fn feature_state(
    ctx: &DecodeContext<'_>,
    object: &str,
    properties: &[&PropertyRecord],
) -> Result<BTreeMap<NonBlankString, String>, CodecError> {
    const STATE_NAMES: &[&str] = &[
        "Active",
        "Frozen",
        "Invalid",
        "MapMode",
        "Support",
        "Suppressed",
        "Tip",
        "Touched",
        "Visibility",
    ];
    let mut state = BTreeMap::new();
    for property in properties
        .iter()
        .filter(|property| STATE_NAMES.contains(&property.name.as_str()))
    {
        let value = if let Some(link) = property
            .links()
            .first()
            .and_then(|link| link.as_ref()?.object())
        {
            link.to_owned()
        } else if let Some(value) = scalar_text(ctx, property, str::to_owned)? {
            value
        } else {
            property.xml.text().to_owned()
        };
        let name = property.name.clone();
        let Some(name) = NonBlankString::new(name) else {
            return Err(CodecError::malformed(format_args!(
                "{object} states a property with a blank key"
            )));
        };
        if state.contains_key(&name) {
            return Err(CodecError::malformed(format_args!(
                "{object} states the property {name} a second time"
            )));
        }
        state.insert(name, value);
    }
    Ok(state)
}

fn bool_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<bool>, CodecError> {
    Ok(required!(scalar_text(
        ctx,
        required!(property(properties, name)),
        |value| {
            if value == "1" || value.eq_ignore_ascii_case("true") {
                Some(true)
            } else if value == "0" || value.eq_ignore_ascii_case("false") {
                Some(false)
            } else {
                None
            }
        }
    )?))
}

/// Read an operation enumeration while keeping absence distinct from malformed persistence.
/// `FreeCAD` constructors provide the legacy default for an absent property; a present property
/// must use the exact enumeration carrier before its value can select neutral semantics.
fn enumeration_selector(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    absent_default: u64,
) -> Result<Option<u64>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(Some(absent_default));
    };
    if property.type_name != "App::PropertyEnumeration" {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        "Integer",
        "value",
        str::parse::<i64>
    )?)
    .ok());
    Ok(u64::try_from(value).ok())
}

/// Read a persisted boolean while keeping absence distinct from malformed persistence.
/// `FreeCAD` constructors provide the legacy default for an absent property; a present property
/// must use the exact boolean carrier before its value can select neutral semantics.
fn bool_selector(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    absent_default: bool,
) -> Result<Option<bool>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(Some(absent_default));
    };
    direct_bool_value(ctx, property)
}

fn finite_float_selector(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    runtime_type: &str,
    absent_default: FiniteReal,
) -> Result<Option<FiniteReal>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(Some(absent_default));
    };
    if property.type_name != runtime_type {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        "Float",
        "value",
        str::parse::<f64>
    )?)
    .ok());
    Ok(FiniteReal::new(value))
}

fn direct_bool_value(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<bool>, CodecError> {
    if property.type_name != "App::PropertyBool" {
        return Ok(None);
    }
    Ok(required!(direct_root_value(
        ctx,
        property,
        "Bool",
        "value",
        |value| match value {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    )?))
}

fn direct_fuzzy_tolerance(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<FuzzyTolerance>, CodecError> {
    if property.type_name != "App::PropertyFloatConstraint" {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        "Float",
        "value",
        str::parse::<f64>
    )?)
    .ok()
    .and_then(FiniteReal::new));
    Ok(Some(
        match cadmpeg_ir::scalar::PositiveLength::from_assigned_real(value) {
            Some(explicit) => FuzzyTolerance::Explicit(explicit),
            None if value.get() < 0.0 => FuzzyTolerance::Automatic,
            None => FuzzyTolerance::KernelDefault,
        },
    ))
}

struct ParsedConstraints {
    constraints: Vec<SketchConstraint>,
    stored: Vec<StoredConstraint>,
    parameters: Vec<StoredParameter>,
}

fn parse_constraints(
    ctx: &DecodeContext<'_>,
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    sketch: &SketchId,
    entities: &[SketchEntity],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<ParsedConstraints, CodecError> {
    let Some(property) = property(properties, "Constraints") else {
        return Ok(ParsedConstraints {
            constraints: Vec::new(),
            stored: Vec::new(),
            parameters: Vec::new(),
        });
    };
    if property.type_name != "Sketcher::PropertyConstraintList" {
        return Err(CodecError::malformed(format_args!(
            "{} has runtime type {}, expected Sketcher::PropertyConstraintList",
            property.id, property.type_name
        )));
    }
    let xml = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid sketch constraints {}: {error}",
                property.id
            ))
        })?;
    let records = direct_counted_records(xml.tree(), "ConstraintList", "Constrain", &property.id)?;
    // `FreeCAD` resolves a constraint name to the first constraint of the
    // list that stores it.
    let mut first_named = BTreeMap::<&str, usize>::new();
    for (index, node) in records.iter().enumerate() {
        if let Some(name) = node.attribute("Name").filter(|name| !name.is_empty()) {
            first_named.entry(name).or_insert(index);
        }
    }
    let mut constraints = Vec::new();
    let mut stored_constraints = Vec::new();
    let mut parameters = Vec::new();
    for (index, node) in records.into_iter().enumerate() {
        let (type_code, native_kind) = match node.attribute("Type") {
            None => (None, "missing_type".to_owned()),
            Some(value) => match value.parse::<i64>() {
                Ok(type_code) => (Some(type_code), constraint_kind(type_code).to_owned()),
                Err(_) => (None, "malformed_type".to_owned()),
            },
        };
        let operands = constraint_operands(node).map_err(|error| match error {
            CodecError::Malformed(message) => CodecError::malformed(format_args!(
                "{} constraint {}: {message}",
                property.id,
                index + 1
            )),
            error => error,
        })?;
        let resolve = |entity, position| {
            if type_code == Some(9) {
                match entity {
                    -1 => return resolve_operand(-1, 0, entities),
                    -2 => return resolve_operand(-2, 0, entities),
                    _ => {}
                }
            }
            resolve_operand(entity, position, entities)
        };
        let mut resolved = Vec::new();
        for (entity, position) in &operands {
            if let Some(locus) = resolve(*entity, *position)? {
                resolved.push(locus);
            }
        }
        let all_resolved = resolved.len() == operands.len();
        if matches!(type_code, Some(7 | 8)) && operands.len() == 1 && resolved.len() == 1 {
            if let Some(root) = entities
                .iter()
                .find(|entity| entity.id().as_str().ends_with(":reference-root-point"))
            {
                resolved.insert(0, SketchLocus::Entity(root.id().clone()));
            }
        }
        let parameter = if matches!(type_code, Some(6..=9 | 11 | 16 | 18 | 19)) {
            node.attribute("Value")
                .and_then(|value| value.parse::<f64>().ok())
                .map(|value| {
                    let id = ParameterId::mint(design_identity_text(
                        "parameter",
                        object,
                        format_args!(":constraint:{}", index + 1),
                    ))
                    .map_err(CodecError::malformed)?;
                    let value = match type_code {
                        Some(9) => {
                            StoredValue::Angle(cadmpeg_ir::scalar::Angle::new(value).ok_or_else(
                                || CodecError::malformed("constraint angle must be finite"),
                            )?)
                        }
                        Some(16 | 19) => StoredValue::Real(
                            cadmpeg_ir::scalar::FiniteReal::new(value).ok_or_else(|| {
                                CodecError::malformed("constraint real must be finite")
                            })?,
                        ),
                        _ => StoredValue::Length(Length::new(value).ok_or_else(|| {
                            CodecError::malformed("constraint length must be finite")
                        })?),
                    };
                    let path = format!("Constraints[{index}]");
                    let indexed = expression_binding(properties, &path);
                    let named = node
                        .attribute("Name")
                        .filter(|name| first_named.get(name) == Some(&index))
                        .and_then(|name| {
                            expression_binding(properties, &format!(".Constraints.{name}"))
                        });
                    let expression = match (indexed, named) {
                        (Some(_), Some(_)) => {
                            losses.push(
                                crate::loss::FreecadLossCode::SketchConstraintBindingConflict.note(
                                    format!(
                                        "{} constraint {index} has index and name bindings",
                                        property.id
                                    ),
                                ),
                            );
                            None
                        }
                        (indexed, named) => indexed.or(named),
                    };
                    let mut parameter_properties = BTreeMap::new();
                    parameter_properties.insert(
                        cadmpeg_core::nonblank_literal!("is_driving"),
                        (node.attribute("IsDriving").unwrap_or("1")).to_owned(),
                    );
                    if let Some(name) = node.attribute("Name").filter(|name| !name.is_empty()) {
                        parameter_properties.insert(
                            if first_named.get(name) == Some(&index) {
                                cadmpeg_core::nonblank_literal!("source_name")
                            } else {
                                cadmpeg_core::nonblank_literal!("shadowed_name")
                            },
                            name.to_owned(),
                        );
                    }
                    if !parameter_properties.contains_key("source_name") {
                        parameter_properties.insert(
                            cadmpeg_core::nonblank_literal!("generated_name"),
                            "1".to_owned(),
                        );
                    }
                    if let Some((native_ref, _)) = &expression {
                        parameter_properties.insert(
                            cadmpeg_core::nonblank_literal!("expression_native_ref"),
                            native_ref.to_owned(),
                        );
                    }
                    let expression = match expression {
                        Some((_, expression)) => expression,
                        None => node.attribute("Value").unwrap_or_default().to_owned(),
                    };
                    parameters.push(StoredParameter {
                        id: id.clone(),
                        owner: Some(feature_id(object)?),
                        position: u32::try_from(index).map_err(|_| {
                            CodecError::malformed(format_args!(
                                "FreeCAD ordinal {index} exceeds u32"
                            ))
                        })?,
                        name: format!("Constraint{}", index + 1),
                        expression,
                        value: Some(value),
                        properties: parameter_properties,
                        native_ref: Some(property.id.clone()),
                    });
                    Ok::<_, CodecError>(id)
                })
                .transpose()?
        } else {
            None
        };
        let internal_alignment =
            || -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
                use cadmpeg_ir::sketches::SketchInternalAlignment as Alignment;
                let alignment = (|| {
                    let index = || {
                        node.attribute("InternalAlignmentIndex")
                            .and_then(|value| value.parse::<u32>().ok())
                    };
                    Some(match int_attr(node, "InternalAlignmentType")? {
                        1 => Alignment::EllipseMajorDiameter,
                        2 => Alignment::EllipseMinorDiameter,
                        3 => Alignment::EllipseFocus1,
                        4 => Alignment::EllipseFocus2,
                        5 => Alignment::HyperbolaMajor,
                        6 => Alignment::HyperbolaMinor,
                        7 => Alignment::HyperbolaFocus,
                        8 => Alignment::ParabolaFocus,
                        9 => Alignment::BsplineControlPoint(index()?),
                        10 => Alignment::BsplineKnotPoint(index()?),
                        11 => Alignment::ParabolaFocalAxis,
                        _ => return None,
                    })
                })();
                let Some(alignment) = alignment else {
                    return Ok(None);
                };
                let Some(helper) = resolved.first() else {
                    return Ok(None);
                };
                let Some(parent) = resolved.get(1) else {
                    return Ok(None);
                };
                Ok(Some(SketchConstraintDefinitionInput::InternalAlignment {
                    helper: locus_entity(helper).clone(),
                    parent: locus_entity(parent).clone(),
                    alignment,
                }))
            };
        let grouped_geometry = || -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
            if !all_resolved || resolved.is_empty() {
                return Ok(None);
            }
            match type_code {
                Some(20) => Ok(Some(SketchConstraintDefinitionInput::Group {
                    elements: copy_constraint_loci(&resolved),
                })),
                Some(21) => {
                    let Some(metadata) = node.attribute("MetaData") else {
                        return Ok(None);
                    };
                    let metadata = match ctx
                        .parse_json_value(metadata, "fcstd constraint text metadata parse")
                    {
                        Ok(metadata) => metadata,
                        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                        Err(_) => return Ok(None),
                    };
                    let Some(text) = metadata.get("text").and_then(serde_json::Value::as_str)
                    else {
                        return Ok(None);
                    };
                    Ok(Some(SketchConstraintDefinitionInput::Text {
                        elements: copy_constraint_loci(&resolved),
                        text: text.to_owned(),
                        font: metadata
                            .get("font")
                            .and_then(serde_json::Value::as_str)
                            .map(ToOwned::to_owned),
                        is_text_height: metadata
                            .get("isTextHeight")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true),
                    }))
                }
                _ => Ok(None),
            }
        };
        let native_kind = cadmpeg_core::text::NonBlankString::new(native_kind)
            .ok_or_else(|| CodecError::malformed("empty native constraint kind"))?;
        let mut native_operands = Vec::new();
        for (entity, position) in &operands {
            if *entity >= 0 && resolve(*entity, *position)?.is_some() {
                continue;
            }
            let native_kind =
                cadmpeg_core::text::NonBlankString::new(format!("position:{position}"))
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "{} constraint {} has an empty source operand kind",
                            property.id,
                            index + 1
                        ))
                    })?;

            native_operands.push(SketchNativeOperand {
                native_kind,
                field: None,
                object_index: u32::try_from(*entity).ok(),
                native_ref: None,
            });
        }
        let mut definition = if type_code == Some(15) && all_resolved {
            internal_alignment()?
        } else {
            None
        };
        if definition.is_none() {
            definition = grouped_geometry()?;
        }
        if definition.is_none() {
            definition = type_code
                .map(|kind| midpoint_constraint(kind, &operands, entities))
                .transpose()?
                .flatten();
        }
        if definition.is_none() && type_code == Some(14) && all_resolved {
            definition = symmetry_constraint(&resolved, entities);
        }
        if definition.is_none() {
            if let Some(type_code) = type_code {
                definition =
                    neutral_constraint(type_code, &resolved, parameter.as_ref(), all_resolved)?;
            }
        }
        let definition = if let Some(definition) = definition {
            definition
        } else {
            let mut entities = Vec::new();
            for locus in &resolved {
                entities.push(locus_entity(locus).clone());
            }
            SketchConstraintDefinitionInput::Native {
                native_kind,
                native_state: None,
                native_flags: None,
                native_properties: std::collections::BTreeMap::new(),
                entities,
                parameter: parameter.clone(),
                operands: native_operands,
            }
        };
        let id = SketchConstraintId::mint(design_identity_text(
            "sketch-constraint",
            object,
            format_args!(":{}", index + 1),
        ))
        .map_err(CodecError::malformed)?;
        let mut stored_operands = Vec::new();
        for (entity, position) in &operands {
            let target = match (type_code, *entity, *position) {
                (Some(9), -1, _) | (_, -1, 0) => OperandTarget::Frame(PrincipalEntity::XAxis),
                (Some(9), -2, _) | (_, -2, 0) => OperandTarget::Frame(PrincipalEntity::YAxis),
                (_, -1 | -2, 1) => OperandTarget::Frame(PrincipalEntity::Origin),
                _ => resolve_operand(*entity, *position, entities)?
                    .map_or(OperandTarget::Unresolved(*entity), OperandTarget::Locus),
            };
            stored_operands.push(StoredOperand {
                position: *position,
                target,
            });
        }
        stored_constraints.push(StoredConstraint {
            id: id.clone(),
            code: type_code,
            operands: stored_operands,
            parameter: parameter.clone(),
            value: node
                .attribute("Value")
                .and_then(|value| value.parse::<f64>().ok()),
            name: nonempty_attr(node, "Name"),
            active: bool_attr(node, "IsActive"),
            orientation: node
                .attribute("Orientation")
                .and_then(|value| value.parse().ok()),
            metadata: nonempty_attr(node, "MetaData"),
            visible: bool_attr(node, "IsVisible"),
            virtual_space: bool_attr(node, "IsInVirtualSpace"),
            label_distance: stated_label(node, "LabelDistance"),
            label_position: stated_label(node, "LabelPosition"),
            native_ref: Some(property.id.clone()),
            alignment: stored_alignment(&definition),
        });
        constraints.push(SketchConstraint {
            id,
            sketch: sketch.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(definition)
                .map_err(cadmpeg_core::CodecError::malformed)?,
            name: nonempty_attr(node, "Name"),
            driving: bool_attr(node, "IsDriving"),
            active: bool_attr(node, "IsActive"),
            virtual_space: bool_attr(node, "IsInVirtualSpace"),
            visible: bool_attr(node, "IsVisible"),
            orientation: node
                .attribute("Orientation")
                .and_then(|value| value.parse().ok()),
            label_distance: label_attr(node, "LabelDistance"),
            label_position: label_attr(node, "LabelPosition"),
            metadata: nonempty_attr(node, "MetaData"),
            native_ref: Some(property.id.clone()),
        });
    }
    Ok(ParsedConstraints {
        constraints,
        stored: stored_constraints,
        parameters,
    })
}

/// A finite label distance or position.
fn stated_label(node: roxmltree::Node<'_, '_>, name: &str) -> Option<FiniteReal> {
    FiniteReal::new(label_attr(node, name)?.get())
}

fn symmetry_constraint(
    loci: &[SketchLocus],
    entities: &[SketchEntity],
) -> Option<SketchConstraintDefinitionInput> {
    let [first, second, third] = loci else {
        return None;
    };
    let entity = entities
        .iter()
        .find(|candidate| candidate.id() == locus_entity(third))?;
    let first = copy_constraint_locus(first);
    let second = copy_constraint_locus(second);
    match third {
        SketchLocus::Entity(axis)
            if matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
                    | SketchGeometryDefinition::ReferenceLine { .. }
            ) =>
        {
            Some(SketchConstraintDefinitionInput::Symmetric {
                first,
                second,
                axis: axis.clone(),
            })
        }
        SketchLocus::Entity(_)
            if !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            ) =>
        {
            None
        }
        // A line segment's mid position and a closed curve's endpoints are
        // not neutral loci.
        SketchLocus::Center(_)
            if !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
                    | SketchGeometryDefinition::Arc { .. }
                    | SketchGeometryDefinition::Ellipse { .. }
                    | SketchGeometryDefinition::ExternalReference { .. }
                    | SketchGeometryDefinition::Native { .. }
            ) =>
        {
            None
        }
        SketchLocus::Start(_) | SketchLocus::End(_)
            if matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
            ) =>
        {
            None
        }
        _ => Some(SketchConstraintDefinitionInput::PointSymmetric {
            first,
            second,
            center: copy_constraint_locus(third),
        }),
    }
}

fn midpoint_constraint(
    kind: i64,
    operands: &[(i64, i64)],
    entities: &[SketchEntity],
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    if kind != 1 || operands.len() != 2 {
        return Ok(None);
    }
    for (midpoint_index, point_index) in [(0, 1), (1, 0)] {
        let (entity, position) = operands[midpoint_index];
        if position != 3 {
            continue;
        }
        let Some(midpoint) = resolve_operand(entity, position, entities)? else {
            return Ok(None);
        };
        let Some(bounded) = entities
            .iter()
            .find(|candidate| candidate.id() == locus_entity(&midpoint))
        else {
            return Ok(None);
        };
        if !matches!(
            *bounded.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
        ) {
            continue;
        }
        let (entity, position) = operands[point_index];
        let Some(point) = resolve_operand(entity, position, entities)? else {
            return Ok(None);
        };
        let Some(point_entity) = entities
            .iter()
            .find(|candidate| candidate.id() == locus_entity(&point))
        else {
            return Ok(None);
        };
        if !matches!(
            *point_entity.geometry.definition(),
            SketchGeometryDefinition::Point { .. }
        ) {
            continue;
        }
        return Ok(Some(SketchConstraintDefinitionInput::Midpoint {
            point,
            entity: bounded.id().clone(),
        }));
    }
    Ok(None)
}

fn bool_attr(node: roxmltree::Node<'_, '_>, name: &str) -> Option<bool> {
    let value = node.attribute(name)?;
    if value == "1" || value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value == "0" || value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn label_attr(
    node: roxmltree::Node<'_, '_>,
    name: &str,
) -> Option<cadmpeg_ir::sketches::SketchLabelValue> {
    node.attribute(name)
        .and_then(|value| value.parse::<f64>().ok())
        .and_then(|value| cadmpeg_ir::sketches::SketchLabelValue::try_from(value).ok())
}

fn nonempty_attr(node: roxmltree::Node<'_, '_>, name: &str) -> Option<String> {
    node.attribute(name)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn expression_binding(properties: &[&PropertyRecord], path: &str) -> Option<(String, String)> {
    let engine = property(properties, "ExpressionEngine")?;
    let value = engine.values().iter().find(|value| {
        value.tag == "Expression"
            && value
                .attributes
                .get("path")
                .is_some_and(|value| value == path)
    });
    let expression = value.and_then(|value| value.attributes.get("expression"))?;
    Some((engine.id.clone(), expression.to_owned()))
}

struct PlacementExpressionParameter<'a> {
    object: &'a ObjectRecord,
    axis: &'static str,
    expression: Option<(String, String)>,
}

fn append_placement_expression_parameters(
    parameters: &mut Vec<DesignParameter>,
    reads: &mut Vec<StoredParameter>,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<(), CodecError> {
    let objects_by_name = objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
        .map(|object| (object.name().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut needs = Vec::<PlacementExpressionParameter<'_>>::new();
    let mut positions = HashMap::<(&str, &'static str), usize>::new();

    for object in objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
    {
        let owned = properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some(engine) = property(owned, "ExpressionEngine") else {
            continue;
        };
        for value in engine
            .values()
            .iter()
            .filter(|value| value.tag == "Expression")
        {
            let (Some(path), Some(expression)) = (
                value.attributes.get("path"),
                value.attributes.get("expression"),
            ) else {
                continue;
            };
            if let Some(axis) = path
                .strip_prefix(".Placement.Base.")
                .and_then(|axis| match axis {
                    "x" => Some("x"),
                    "y" => Some("y"),
                    "z" => Some("z"),
                    _ => None,
                })
            {
                request_placement_expression_parameter(
                    &mut needs,
                    &mut positions,
                    object,
                    axis,
                    Some((engine.id.as_str(), expression)),
                );
            }
            for (object_name, axis) in placement_component_references(expression) {
                let Some(referenced_object) = objects_by_name.get(object_name).copied() else {
                    continue;
                };
                request_placement_expression_parameter(
                    &mut needs,
                    &mut positions,
                    referenced_object,
                    axis,
                    None,
                );
            }
        }
    }

    let mut last_ordinals = HashMap::<FeatureId, u32>::new();
    let mut existing_parameters = HashSet::<(FeatureId, String)>::new();
    for parameter in reads.iter() {
        let Some(owner) = parameter.owner.as_ref() else {
            continue;
        };
        last_ordinals
            .entry(owner.clone())
            .and_modify(|ordinal| *ordinal = (*ordinal).max(parameter.position))
            .or_insert(parameter.position);
        if parameter.name.starts_with("Placement.Base.") {
            existing_parameters.insert((owner.clone(), parameter.name.clone()));
        }
    }
    for need in needs {
        let object = need.object;
        let owner = feature_id(object)?;
        let name = format!("Placement.Base.{}", need.axis);
        if !existing_parameters.insert((owner.clone(), name.clone())) {
            continue;
        }
        let Some(owned) = properties_by_owner.get(object.id().as_str()) else {
            continue;
        };
        let Some(placement) = property(owned, "Placement") else {
            continue;
        };
        let Some(frame) = crate::placement::placement_matrix_unreported(placement) else {
            continue;
        };
        let component = match need.axis {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return Err(CodecError::malformed("unknown placement expression axis")),
        };
        let raw_name = ["Px", "Py", "Pz"][component];
        let Some(raw_value) = placement
            .values()
            .first()
            .and_then(|value| value.attributes.get(raw_name))
        else {
            continue;
        };
        let Some(value) = Length::new(frame.rows()[component][3]) else {
            continue;
        };
        let ordinal = last_ordinals
            .get(&owner)
            .map_or(Some(0), |ordinal| ordinal.checked_add(1))
            .ok_or_else(|| CodecError::malformed("FreeCAD parameter ordinal overflow"))?;
        last_ordinals.insert(owner.clone(), ordinal);
        let mut retained = BTreeMap::new();
        if let Some((native_ref, _)) = &need.expression {
            retained.insert(
                cadmpeg_core::nonblank_literal!("expression_native_ref"),
                native_ref.clone(),
            );
        }
        admit_parameter(
            parameters,
            reads,
            StoredParameter {
                id: ParameterId::mint(design_identity_text(
                    "parameter",
                    object,
                    format_args!(":{}", cadmpeg_ir::ids::IdentityKey::encode_segment(&name)),
                ))
                .map_err(CodecError::malformed)?,
                owner: Some(owner),
                position: ordinal,
                name,
                expression: need
                    .expression
                    .map_or_else(|| raw_value.clone(), |(_, expression)| expression),
                value: Some(StoredValue::Length(value)),
                properties: retained,
                native_ref: Some(placement.id.clone()),
            },
        );
    }
    Ok(())
}

fn request_placement_expression_parameter<'a>(
    needs: &mut Vec<PlacementExpressionParameter<'a>>,
    positions: &mut HashMap<(&'a str, &'static str), usize>,
    object: &'a ObjectRecord,
    axis: &'static str,
    expression: Option<(&str, &str)>,
) {
    let key = (object.id().as_str(), axis);
    if let Some(index) = positions.get(&key).copied() {
        if let Some((native_ref, expression)) = expression {
            if needs[index].expression.is_none() {
                needs[index].expression = Some((native_ref.to_owned(), expression.to_owned()));
            }
        }
        return;
    }
    let expression =
        expression.map(|(native_ref, expression)| (native_ref.to_owned(), expression.to_owned()));
    positions.insert(key, needs.len());
    needs.push(PlacementExpressionParameter {
        object,
        axis,
        expression,
    });
}

fn placement_component_references(
    expression: &str,
) -> impl Iterator<Item = (&str, &'static str)> + '_ {
    expression_identifiers(expression)
        .into_iter()
        .filter_map(|identifier| {
            [
                ("x", ".Placement.Base.x"),
                ("y", ".Placement.Base.y"),
                ("z", ".Placement.Base.z"),
            ]
            .into_iter()
            .find_map(|(axis, suffix)| identifier.strip_suffix(suffix).map(|object| (object, axis)))
        })
}

fn bind_parameter_dependencies(
    parameters: &mut Vec<DesignParameter>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    cycle_affected_features: &BTreeSet<FeatureId>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let mut object_names = HashMap::new();
    for object in objects {
        object_names.insert(feature_id(object)?, object.name().as_str());
    }
    let constraint_lists = properties
        .iter()
        .filter(|property| property.type_name == "Sketcher::PropertyConstraintList")
        .map(|property| property.id.as_str())
        .collect::<HashSet<_>>();
    let mut candidates = Vec::new();
    for parameter in parameters.iter() {
        let source_name = parameter.properties.get("source_name");
        let mut names = Vec::new();
        names.push(parameter.name.clone());
        // An expression names an aliased cell by its alias or its address.
        if let Some(address) = parameter
            .properties
            .get("address")
            .filter(|address| **address != parameter.name)
        {
            names.push(address.to_owned());
        }
        if let Some(source_name) = source_name {
            if source_name != &parameter.name {
                names.push(source_name.to_owned());
            }
            if parameter
                .native_ref
                .as_deref()
                .is_some_and(|id| constraint_lists.contains(id))
            {
                names.push(format!("Constraints.{source_name}"));
            }
        }
        candidates.push((parameter.id.clone(), parameter.owner.clone(), names));
    }
    let mut local_candidates = HashMap::<(FeatureId, String), Vec<ParameterId>>::new();
    let mut qualified_candidates = HashMap::<String, Vec<ParameterId>>::new();
    for (id, owner, names) in &candidates {
        let Some(owner) = owner else { continue };
        for name in names {
            let key = (owner.clone(), name.to_owned());
            let bucket = local_candidates.entry(key).or_default();
            bucket.push(id.clone());
            if let Some(object) = object_names.get(owner) {
                let key = format!("{object}.{name}");
                let bucket = qualified_candidates.entry(key).or_default();
                bucket.push(id.clone());
            }
        }
    }
    let mut local = HashMap::new();
    for (key, ids) in local_candidates {
        if ids.len() == 1 {
            local.insert(
                key,
                ids.into_iter().next().ok_or_else(|| {
                    CodecError::malformed("singleton local candidate lost its identity")
                })?,
            );
        }
    }
    let mut qualified = HashMap::new();
    for (key, ids) in qualified_candidates {
        if ids.len() == 1 {
            qualified.insert(
                key,
                ids.into_iter().next().ok_or_else(|| {
                    CodecError::malformed("singleton qualified candidate lost its identity")
                })?,
            );
        }
    }
    for parameter in parameters.iter_mut() {
        let mut dependencies = Vec::new();
        // A spreadsheet cell without a leading `=` is a literal and names nothing.
        let literal_cell = parameter.properties.contains_key("address")
            && parameter
                .native_ref
                .as_deref()
                .is_some_and(|native| native.ends_with(":cells"))
            && !parameter.expression.starts_with('=');
        for identifier in expression_identifiers(&parameter.expression)
            .into_iter()
            .filter(|_| !literal_cell)
        {
            let dependency = if let Some(qualified) = qualified.get(identifier) {
                Some(qualified)
            } else if let Some(owner) = parameter.owner.as_ref() {
                local.get(&(owner.clone(), identifier.to_owned()))
            } else {
                None
            };
            if let Some(dependency) = dependency.filter(|id| **id != parameter.id) {
                if !dependencies.contains(dependency) {
                    dependencies.push(dependency.clone());
                }
            }
        }
        parameter.dependencies = if parameter
            .owner
            .as_ref()
            .is_some_and(|owner| cycle_affected_features.contains(owner))
        {
            // The native property record retains the expression. A neutral
            // parameter edge would create an invented evaluation order for
            // a history that FreeCAD itself could not topologically sort.
            DistinctMembers::default()
        } else {
            DistinctMembers::try_from(dependencies).map_err(CodecError::from)?
        };
    }
    let mut owner_ordinals = HashMap::<Option<FeatureId>, Vec<u32>>::new();
    for parameter in parameters.iter() {
        let owner = parameter.owner.clone();
        let ordinals = owner_ordinals.entry(owner).or_default();
        ordinals.push(parameter.ordinal);
    }
    for ordinals in owner_ordinals.values_mut() {
        ordinals.sort_unstable_by(Ord::cmp);
    }
    let parameter_cycle_features = order_parameters_by_dependencies(parameters);
    for parameter in parameters.iter_mut() {
        if parameter
            .owner
            .as_ref()
            .is_some_and(|owner| parameter_cycle_features.contains(owner))
        {
            // The native property record retains the expression. A neutral
            // parameter edge would create an invented evaluation order for
            // a history that FreeCAD itself could not topologically sort.
            parameter.dependencies.clear();
        }
    }
    let mut next_ordinal = HashMap::<Option<FeatureId>, usize>::new();
    for parameter in parameters {
        let owner = parameter.owner.clone();
        let index = next_ordinal.entry(owner).or_default();
        parameter.ordinal = owner_ordinals[&parameter.owner][*index];
        *index += 1;
    }
    Ok(parameter_cycle_features)
}

/// Order parameters so each follows the parameters it depends on.
///
/// The earliest ready parameter in the current order is emitted next. A
/// dependency on an id is met once any parameter with that id is emitted.
/// When none is ready, the rest keep their order after the emitted ones and
/// their owners are returned as cycle-affected.
fn order_parameters_by_dependencies(parameters: &mut Vec<DesignParameter>) -> BTreeSet<FeatureId> {
    let mut dependents = BTreeMap::<&ParameterId, Vec<usize>>::new();
    for parameter in parameters.iter() {
        dependents.entry(&parameter.id).or_default();
    }
    for (position, parameter) in parameters.iter().enumerate() {
        for dependency in &parameter.dependencies {
            if let Some(waiters) = dependents.get_mut(dependency) {
                waiters.push(position);
            }
        }
    }
    let mut waiting = parameters
        .iter()
        .map(|parameter| {
            parameter
                .dependencies
                .iter()
                .filter(|dependency| dependents.contains_key(dependency))
                .count()
        })
        .collect::<Vec<_>>();
    let mut ready = BinaryHeap::new();
    for (position, &count) in waiting.iter().enumerate() {
        if count == 0 {
            ready.push(Reverse(position));
        }
    }
    let mut emitted_ids = BTreeSet::new();
    let mut emitted = Vec::new();
    emitted.resize(parameters.len(), false);
    let mut order = Vec::new();
    while let Some(Reverse(position)) = ready.pop() {
        emitted[position] = true;
        order.push(position);
        let id = &parameters[position].id;
        if !emitted_ids.insert(id) {
            continue;
        }
        for &dependent in dependents.get(id).into_iter().flatten() {
            let Some(remaining) = waiting[dependent].checked_sub(1) else {
                continue;
            };
            waiting[dependent] = remaining;
            if remaining == 0 && !emitted[dependent] {
                ready.push(Reverse(dependent));
            }
        }
    }
    let mut cycle_features = BTreeSet::new();
    for (position, parameter) in parameters.iter().enumerate() {
        if !emitted[position] {
            order.push(position);
            if let Some(owner) = &parameter.owner {
                cycle_features.insert(owner.clone());
            }
        }
    }
    let mut slots = std::mem::take(parameters)
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    for position in order {
        parameters.extend(slots[position].take());
    }
    cycle_features
}

fn expression_identifiers(expression: &str) -> Vec<&str> {
    let bytes = expression.as_bytes();
    let mut identifiers = Vec::new();
    let mut cursor = 0;
    let identifier_len = |text: &str| {
        text.find(|character: char| !character.is_alphanumeric() && !matches!(character, '_' | '.'))
            .unwrap_or(text.len())
    };
    while cursor < bytes.len() {
        if matches!(bytes[cursor], b'\'' | b'"') {
            let quote = bytes[cursor];
            cursor += 1;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\\' {
                    cursor += 1;
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                } else if bytes[cursor] == quote {
                    cursor += 1;
                    break;
                } else {
                    cursor += 1;
                }
            }
            continue;
        }
        if bytes[cursor..].starts_with(b"<<") {
            let Some(end) = expression[cursor + 2..]
                .find(">>")
                .map(|offset| cursor + 2 + offset)
            else {
                break;
            };
            cursor = end + 2;
            if bytes.get(cursor) == Some(&b'.') {
                cursor += 1;
                cursor += identifier_len(&expression[cursor..]);
            }
            continue;
        }
        let Some(character) = expression[cursor..].chars().next() else {
            break;
        };
        if character.is_alphabetic() || character == '_' {
            let start = cursor;
            cursor += identifier_len(&expression[cursor..]);
            identifiers.push(&expression[start..cursor]);
            continue;
        }
        cursor += character.len_utf8();
    }
    identifiers
}

fn neutral_constraint(
    kind: i64,
    loci: &[SketchLocus],
    parameter: Option<&ParameterId>,
    complete: bool,
) -> Result<Option<SketchConstraintDefinitionInput>, CodecError> {
    if !complete {
        return Ok(None);
    }
    let entity = |index| loci.get(index).map(|locus| locus_entity(locus).clone());
    let locus = |index| loci.get(index).map(copy_constraint_locus);
    let pair = || -> Result<Option<(SketchEntityId, SketchEntityId)>, CodecError> {
        let Some(first) = entity(0) else {
            return Ok(None);
        };
        let Some(second) = entity(1) else {
            return Ok(None);
        };
        Ok(Some((first, second)))
    };
    let parameter = || parameter.cloned();
    Ok(Some(match kind {
        0 => SketchConstraintDefinitionInput::Disabled {},
        1 => SketchConstraintDefinitionInput::CoincidentLoci {
            loci: copy_constraint_loci(loci),
        },
        2 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Horizontal { entity }
        }
        3 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Vertical { entity }
        }
        4 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Parallel { first, second }
        }
        5 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Tangent { first, second }
        }
        10 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Perpendicular { first, second }
        }
        12 => {
            let Some((first, second)) = pair()? else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Equal { first, second }
        }
        13 => {
            let Some(point) = locus(0) else {
                return Ok(None);
            };
            let Some(entity) = entity(1) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::PointOnObject { point, entity }
        }
        17 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Fixed { entity }
        }
        6 if loci.len() == 2 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::DistanceLoci {
                first,
                second,
                parameter,
            }
        }
        6 => {
            let mut entities = Vec::new();
            for locus in loci {
                entities.push(locus_entity(locus).clone());
            }
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Distance {
                entities,
                parameter,
            }
        }
        7 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::HorizontalDistance {
                first,
                second,
                parameter,
            }
        }
        8 => {
            let Some(first) = locus(0) else {
                return Ok(None);
            };
            let Some(second) = locus(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::VerticalDistance {
                first,
                second,
                parameter,
            }
        }
        9 if loci.len() == 2 && sketch_axis(&loci[0]).is_some() => {
            let Some(entity) = entity(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            let Some(axis) = sketch_axis(&loci[0]) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis,
                parameter,
            }
        }
        9 if loci.len() == 2 && sketch_axis(&loci[1]).is_some() => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            let Some(axis) = sketch_axis(&loci[1]) else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis,
                parameter,
            }
        }
        9 if loci.len() == 1 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::AngleToAxis {
                entity,
                axis: SketchAxis::Horizontal,
                parameter,
            }
        }
        9 => {
            let Some(first) = entity(0) else {
                return Ok(None);
            };
            let Some(second) = entity(1) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Angle {
                first,
                second,
                parameter,
            }
        }
        11 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Radius { entity, parameter }
        }
        18 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Diameter { entity, parameter }
        }
        16 => {
            let Some(incident) = locus(0) else {
                return Ok(None);
            };
            let Some(refracted) = locus(1) else {
                return Ok(None);
            };
            let Some(interface) = entity(2) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::SnellsLaw {
                incident,
                refracted,
                interface,
                parameter,
            }
        }
        19 => {
            let Some(entity) = entity(0) else {
                return Ok(None);
            };
            let Some(parameter) = parameter() else {
                return Ok(None);
            };
            SketchConstraintDefinitionInput::Weight { entity, parameter }
        }
        _ => return Ok(None),
    }))
}

fn sketch_axis(locus: &SketchLocus) -> Option<SketchAxis> {
    let id = locus_entity(locus);
    if id.as_str().ends_with(":reference-horizontal-axis") {
        Some(SketchAxis::Horizontal)
    } else if id.as_str().ends_with(":reference-vertical-axis") {
        Some(SketchAxis::Vertical)
    } else {
        None
    }
}

fn constraint_operands(node: roxmltree::Node<'_, '_>) -> Result<Vec<(i64, i64)>, CodecError> {
    match (
        node.attribute("ElementIds"),
        node.attribute("ElementPositions"),
    ) {
        (Some(ids), Some(positions)) => {
            let ids = split_ints(ids)?;
            let positions = split_ints(positions)?;
            if ids.len() != positions.len() {
                return Err(CodecError::malformed(
                    "ElementIds and ElementPositions counts differ",
                ));
            }
            let mut operands = Vec::new();
            operands.extend(
                ids.into_iter()
                    .zip(positions)
                    .filter(|(entity, _)| *entity != -2000),
            );
            return Ok(operands);
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err(CodecError::malformed(
                "ElementIds and ElementPositions must both be present",
            ));
        }
        (None, None) => {}
    }
    let mut operands = Vec::new();
    for (entity_name, position_name) in [
        ("First", "FirstPos"),
        ("Second", "SecondPos"),
        ("Third", "ThirdPos"),
    ] {
        match (node.attribute(entity_name), node.attribute(position_name)) {
            (None, None) => {}
            (Some(entity), Some(position)) => {
                let entity = entity
                    .parse::<i64>()
                    .map_err(|_| CodecError::malformed("constraint entity is not an integer"))?;
                let position = position
                    .parse::<i64>()
                    .map_err(|_| CodecError::malformed("constraint position is not an integer"))?;
                if entity != -2000 {
                    operands.push((entity, position));
                }
            }
            _ => {
                return Err(CodecError::malformed(
                    "constraint entity and position must both be present",
                ));
            }
        }
    }
    Ok(operands)
}

fn direct_counted_records<'a, 'input>(
    xml: &'a roxmltree::Document<'input>,
    container_tag: &str,
    record_tag: &str,
    owner: &str,
) -> Result<Vec<roxmltree::Node<'a, 'input>>, CodecError> {
    let mut containers = xml
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.has_tag_name(container_tag));
    let Some(container) = containers.next() else {
        return Err(CodecError::malformed(format_args!(
            "{owner} must contain exactly one direct {container_tag} value"
        )));
    };
    if containers.next().is_some()
        || xml
            .descendants()
            .filter(|node| node.has_tag_name(container_tag))
            .count()
            != 1
    {
        return Err(CodecError::malformed(format_args!(
            "{owner} must contain exactly one direct {container_tag} value"
        )));
    }
    let declared = container
        .attribute("count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!("{owner} has an invalid record count"))
        })?;
    if declared > MAX_SKETCH_RECORDS {
        return Err(CodecError::malformed(format_args!(
            "{owner} record count exceeds {MAX_SKETCH_RECORDS}"
        )));
    }
    let found = container
        .children()
        .filter(roxmltree::Node::is_element)
        .count();
    if container
        .children()
        .filter(roxmltree::Node::is_element)
        .any(|node| !node.has_tag_name(record_tag))
    {
        return Err(CodecError::malformed(format_args!(
            "{owner} has a non-{record_tag} direct child"
        )));
    }
    if xml
        .descendants()
        .filter(|node| node.has_tag_name(record_tag))
        .count()
        != found
    {
        return Err(CodecError::malformed(format_args!(
            "{owner} has nested {record_tag} records"
        )));
    }
    if declared != found {
        return Err(CodecError::malformed(format_args!(
            "{owner} declares {declared} records but contains {found}"
        )));
    }
    let mut records = Vec::new();
    records.extend(container.children().filter(roxmltree::Node::is_element));
    Ok(records)
}

fn split_ints(value: &str) -> Result<Vec<i64>, CodecError> {
    if value.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut values = Vec::new();
    for group in value.split(',') {
        if group.trim().is_empty() {
            return Err(CodecError::malformed(
                "constraint integer list has an empty item",
            ));
        }
        for part in group.split_ascii_whitespace() {
            values.push(part.parse::<i64>().map_err(|_| {
                CodecError::malformed("constraint integer list has an invalid integer")
            })?);
        }
    }
    Ok(values)
}

fn int_attr(node: roxmltree::Node<'_, '_>, name: &str) -> Option<i64> {
    node.attribute(name)?.parse().ok()
}

fn resolve_operand(
    entity: i64,
    position: i64,
    entities: &[SketchEntity],
) -> Result<Option<SketchLocus>, CodecError> {
    let reference = |suffix: &str| {
        entities
            .iter()
            .find(|candidate| candidate.id().as_str().ends_with(suffix))
            .map(|candidate| {
                SketchEntityId::mint(candidate.id().as_str().to_owned())
                    .map_err(CodecError::malformed)
                    .map(SketchLocus::Entity)
            })
            .transpose()
    };
    match (entity, position) {
        (-1, 0) => return reference(":reference-horizontal-axis"),
        (-1, 1) => return reference(":reference-root-point"),
        (-2, 0) => return reference(":reference-vertical-axis"),
        (-2, 1) => return reference(":reference-root-point"),
        _ => {}
    }
    if entity <= -3 {
        let Some(external_index) = entity
            .checked_neg()
            .and_then(|value| value.checked_sub(3))
            .and_then(|value| usize::try_from(value).ok())
        else {
            return Ok(None);
        };
        let suffix = format!(":external:{external_index}");
        let Some(entity) = entities
            .iter()
            .find(|candidate| candidate.id().as_str().ends_with(&suffix))
        else {
            return Ok(None);
        };
        return sketch_locus(entity, position);
    }
    let Some(entity) = usize::try_from(entity)
        .ok()
        .and_then(|index| entities.get(index))
    else {
        return Ok(None);
    };
    sketch_locus(entity, position)
}

fn sketch_locus(entity: &SketchEntity, position: i64) -> Result<Option<SketchLocus>, CodecError> {
    if !matches!(position, 0..=3) {
        return Ok(None);
    }
    let id = entity.id().clone();
    if matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Point { .. }
    ) {
        return Ok(Some(SketchLocus::Entity(id)));
    }
    Ok(Some(match position {
        0 => SketchLocus::Entity(id),
        1 => SketchLocus::Start(id),
        2 => SketchLocus::End(id),
        3 => SketchLocus::Center(id),
        _ => return Ok(None),
    }))
}

fn locus_entity(locus: &SketchLocus) -> &SketchEntityId {
    match locus {
        SketchLocus::Entity(entity)
        | SketchLocus::Start(entity)
        | SketchLocus::End(entity)
        | SketchLocus::Center(entity) => entity,
    }
}

fn copy_constraint_locus(locus: &SketchLocus) -> SketchLocus {
    let entity = locus_entity(locus).clone();
    match locus {
        SketchLocus::Entity(_) => SketchLocus::Entity(entity),
        SketchLocus::Start(_) => SketchLocus::Start(entity),
        SketchLocus::End(_) => SketchLocus::End(entity),
        SketchLocus::Center(_) => SketchLocus::Center(entity),
    }
}

fn copy_constraint_loci(loci: &[SketchLocus]) -> Vec<SketchLocus> {
    let mut copies = Vec::new();
    for locus in loci {
        copies.push(copy_constraint_locus(locus));
    }
    copies
}

fn constraint_kind(kind: i64) -> &'static str {
    match kind {
        0 => "none",
        1 => "coincident",
        2 => "horizontal",
        3 => "vertical",
        4 => "parallel",
        5 => "tangent",
        6 => "distance",
        7 => "distance_x",
        8 => "distance_y",
        9 => "angle",
        10 => "perpendicular",
        11 => "radius",
        12 => "equal",
        13 => "point_on_object",
        14 => "symmetric",
        15 => "internal_alignment",
        16 => "snells_law",
        17 => "block",
        18 => "diameter",
        19 => "weight",
        20 => "group",
        21 => "text",
        _ => "unknown_future_constraint",
    }
}

fn sketch_geometry(
    kind: &str,
    attributes: &BTreeMap<String, String>,
) -> Result<SketchGeometry, CodecError> {
    if !kind.chars().any(|character| !character.is_whitespace()) {
        return Err(CodecError::malformed("native_kind must not be empty"));
    }
    let number = |name: &str| attributes.get(name).and_then(|value| value.parse().ok());
    let native = || -> Result<SketchGeometry, CodecError> {
        let native_kind = cadmpeg_core::text::NonBlankString::new(kind.to_owned())
            .ok_or_else(|| CodecError::malformed("native_kind must not be empty"))?;
        Ok(SketchGeometry::native(native_kind))
    };
    if matches!(kind, "Part::GeomArcOfCircle" | "ArcOfCircle") {
        let frame_angle = number("AngleXU").unwrap_or(0.0);
        let admitted = (|| {
            let center = FinitePoint2::from_coordinates(
                FiniteReal::new(number("CenterX")?)?,
                FiniteReal::new(number("CenterY")?)?,
            );
            let radius = PositiveLength::new(number("Radius")?)?;
            let start =
                FiniteReal::new(number("StartAngle").or_else(|| number("FirstParameter"))?)?;
            let end = FiniteReal::new(number("EndAngle").or_else(|| number("LastParameter"))?)?;
            let frame_angle = FiniteReal::new(frame_angle)?;
            SketchGeometry::from_parts(SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle: cadmpeg_ir::scalar::Angle::new(start.get() + frame_angle.get())?,
                end_angle: cadmpeg_ir::scalar::Angle::new(end.get() + frame_angle.get())?,
            })
            .ok()
        })();
        return match admitted {
            Some(geometry) => Ok(geometry),
            None => native(),
        };
    }
    let project = || {
        Some(
            if matches!(
                kind,
                "Part::GeomLine" | "Part::GeomLineSegment" | "Line" | "LineSegment"
            ) {
                match (
                    number("StartX"),
                    number("StartY"),
                    number("EndX"),
                    number("EndY"),
                ) {
                    (Some(start_x), Some(start_y), Some(end_x), Some(end_y)) => {
                        SketchGeometryDefinition::Line {
                            start: Point2::new(start_x, start_y),
                            end: Point2::new(end_x, end_y),
                        }
                    }
                    _ => return None,
                }
            } else if matches!(
                kind,
                "Part::GeomEllipse" | "Part::GeomArcOfEllipse" | "Ellipse" | "ArcOfEllipse"
            ) {
                let major_angle = number("MajorAngle")
                    .or_else(|| number("AngleXU"))
                    .or_else(|| Some(number("MajorAxisY")?.atan2(number("MajorAxisX")?)));
                let bounds = if matches!(kind, "Part::GeomArcOfEllipse" | "ArcOfEllipse") {
                    number("StartAngle")
                        .or_else(|| number("FirstParameter"))
                        .zip(number("EndAngle").or_else(|| number("LastParameter")))
                        .map(|(start, end)| Some([start, end]))
                } else {
                    Some(None)
                };
                match (
                    number("CenterX"),
                    number("CenterY"),
                    major_angle,
                    number("MajorRadius"),
                    number("MinorRadius"),
                    bounds,
                ) {
                    (Some(x), Some(y), Some(angle), Some(major), Some(minor), Some(bounds))
                        if major > 0.0 && minor > 0.0 =>
                    {
                        SketchGeometryDefinition::Ellipse {
                            center: Point2::new(x, y),
                            major_angle: cadmpeg_ir::scalar::Angle::new(angle)?,
                            radii: cadmpeg_ir::sketches::EllipseRadii {
                                major_radius: Length::new(major)?,
                                minor_radius: Length::new(minor)?,
                            },
                            bounds: match bounds {
                                Some([start, end]) => Some([
                                    cadmpeg_ir::scalar::Angle::new(start)?,
                                    cadmpeg_ir::scalar::Angle::new(end)?,
                                ]),
                                None => None,
                            },
                        }
                    }
                    _ => return None,
                }
            } else if matches!(
                kind,
                "Part::GeomHyperbola" | "Part::GeomArcOfHyperbola" | "Hyperbola" | "ArcOfHyperbola"
            ) {
                let bounds = if matches!(kind, "Part::GeomArcOfHyperbola" | "ArcOfHyperbola") {
                    number("StartAngle")
                        .or_else(|| number("FirstParameter"))
                        .zip(number("EndAngle").or_else(|| number("LastParameter")))
                        .map(|(start, end)| Some([start, end]))
                } else {
                    Some(None)
                };
                match (
                    number("CenterX"),
                    number("CenterY"),
                    number("AngleXU").or_else(|| number("MajorAngle")),
                    number("MajorRadius"),
                    number("MinorRadius"),
                    bounds,
                ) {
                    (Some(x), Some(y), Some(angle), Some(major), Some(minor), Some(bounds))
                        if major > 0.0 && minor > 0.0 =>
                    {
                        SketchGeometryDefinition::Hyperbola {
                            center: Point2::new(x, y),
                            major_angle: cadmpeg_ir::scalar::Angle::new(angle)?,
                            major_radius: Length::new(major)?,
                            minor_radius: Length::new(minor)?,
                            bounds,
                        }
                    }
                    _ => return None,
                }
            } else if matches!(
                kind,
                "Part::GeomParabola" | "Part::GeomArcOfParabola" | "Parabola" | "ArcOfParabola"
            ) {
                let bounds = if matches!(kind, "Part::GeomArcOfParabola" | "ArcOfParabola") {
                    number("StartAngle")
                        .or_else(|| number("FirstParameter"))
                        .zip(number("EndAngle").or_else(|| number("LastParameter")))
                        .map(|(start, end)| Some([start, end]))
                } else {
                    Some(None)
                };
                match (
                    number("CenterX"),
                    number("CenterY"),
                    number("AngleXU").or_else(|| number("AxisAngle")),
                    number("Focal"),
                    bounds,
                ) {
                    (Some(x), Some(y), Some(angle), Some(focal), Some(bounds)) if focal > 0.0 => {
                        SketchGeometryDefinition::Parabola {
                            vertex: Point2::new(x, y),
                            axis_angle: cadmpeg_ir::scalar::Angle::new(angle)?,
                            focal_length: Length::new(focal)?,
                            bounds,
                        }
                    }
                    _ => return None,
                }
            } else if matches!(kind, "Part::GeomCircle" | "Circle") {
                match (number("CenterX"), number("CenterY"), number("Radius")) {
                    (Some(x), Some(y), Some(radius)) if radius > 0.0 => {
                        SketchGeometryDefinition::Circle {
                            center: Point2::new(x, y),
                            radius: Length::new(radius)?,
                        }
                    }
                    (Some(x), Some(y), Some(0.0)) => SketchGeometryDefinition::Point {
                        position: Point2::new(x, y),
                    },
                    _ => return None,
                }
            } else if kind == "Part::GeomPoint" {
                match (number("X"), number("Y")) {
                    (Some(x), Some(y)) => SketchGeometryDefinition::Point {
                        position: Point2::new(x, y),
                    },
                    _ => return None,
                }
            } else {
                return None;
            },
        )
    };
    match project() {
        Some(definition) => SketchGeometry::try_from(definition).map_err(CodecError::malformed),
        None => native(),
    }
}

/// Derive chains from the sketch's active coincident endpoint constraints.
///
/// `None` means endpoint matching exhausted `work`; no profile is chained then.
fn build_profiles(
    entities: &[SketchEntity],
    constraints: &[SketchConstraint],
    work: &WorkBudget,
) -> Option<std::vec::Vec<std::vec::Vec<cadmpeg_ir::SketchEntityUse>>> {
    // Internal entities arrive in GeometryList order; appended external and built-in reference
    // entities are construction entries. Indices therefore preserve the persisted ordinal for
    // every eligible profile entity.
    let profile_entities = entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| !entity.construction)
        .map(|(index, _)| index)
        .collect::<BTreeSet<_>>();
    let mut unused = profile_entities.clone();
    let explicit_relations = explicit_endpoint_relations(&profile_entities, entities, constraints);
    let mut ambiguous = BTreeSet::new();
    for &entity in &unused {
        for start in [true, false] {
            let matches = endpoint_candidates(
                EndpointLocus { entity, start },
                &unused,
                &explicit_relations,
                work,
            )?;
            if matches.len() > 1 {
                ambiguous.insert(entity);
                for candidate in matches {
                    ambiguous.insert(candidate.entity);
                }
            }
        }
    }
    let mut profiles = Vec::new();
    // FreeCAD persists no profile seed. CADIR selects the first remaining persisted ordinal.
    while let Some(first) = unused.pop_first() {
        let mut chain = VecDeque::new();
        chain.push_back(SketchEntityUse {
            entity: entities[first].id().clone(),
            reversed: false,
        });
        if ambiguous.contains(&first) {
            profiles.push(chain.into());
            continue;
        }
        if !has_profile_endpoints(&entities[first]) {
            profiles.push(chain.into());
            continue;
        }
        let mut head = EndpointLocus {
            entity: first,
            start: true,
        };
        let mut tail = EndpointLocus {
            entity: first,
            start: false,
        };
        loop {
            let mut candidates = endpoint_candidates(tail, &unused, &explicit_relations, work)?;
            candidates.retain(|candidate| !ambiguous.contains(&candidate.entity));
            let Some(candidate) = (candidates.len() == 1).then(|| candidates[0]) else {
                break;
            };
            let (reversed, next_tail) = if candidate.start {
                (
                    false,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: false,
                    },
                )
            } else {
                (
                    true,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: true,
                    },
                )
            };
            unused.remove(&candidate.entity);
            chain.push_back(SketchEntityUse {
                entity: entities[candidate.entity].id().clone(),
                reversed,
            });
            tail = next_tail;
        }
        loop {
            let mut candidates = endpoint_candidates(head, &unused, &explicit_relations, work)?;
            candidates.retain(|candidate| !ambiguous.contains(&candidate.entity));
            let Some(candidate) = (candidates.len() == 1).then(|| candidates[0]) else {
                break;
            };
            let (reversed, next_head) = if candidate.start {
                (
                    true,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: false,
                    },
                )
            } else {
                (
                    false,
                    EndpointLocus {
                        entity: candidate.entity,
                        start: true,
                    },
                )
            };
            unused.remove(&candidate.entity);
            chain.push_front(SketchEntityUse {
                entity: entities[candidate.entity].id().clone(),
                reversed,
            });
            head = next_head;
        }
        profiles.push(chain.into());
    }
    Some(profiles)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct EndpointLocus {
    entity: usize,
    start: bool,
}

fn endpoint_candidates(
    endpoint: EndpointLocus,
    available: &BTreeSet<usize>,
    explicit_relations: &BTreeMap<EndpointLocus, BTreeSet<EndpointLocus>>,
    work: &WorkBudget,
) -> Option<Vec<EndpointLocus>> {
    let mut matches = Vec::new();
    if let Some(explicit) = explicit_relations.get(&endpoint) {
        for candidate in explicit {
            if !work.charge() {
                return None;
            }
            if candidate.entity != endpoint.entity && available.contains(&candidate.entity) {
                matches.push(*candidate);
            }
        }
    }
    Some(matches)
}

fn explicit_endpoint_relations(
    profile_entities: &BTreeSet<usize>,
    entities: &[SketchEntity],
    constraints: &[SketchConstraint],
) -> BTreeMap<EndpointLocus, BTreeSet<EndpointLocus>> {
    let entity_indices = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id().as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut relations = BTreeMap::new();
    for constraint in constraints {
        if constraint.active == Some(false) {
            continue;
        }
        let SketchConstraintDefinitionInput::CoincidentLoci { loci } = constraint.definition.kind()
        else {
            continue;
        };
        let endpoints = loci
            .iter()
            .filter_map(|locus| match locus {
                SketchLocus::Start(entity) => Some(EndpointLocus {
                    entity: entity_indices.get(entity.as_str()).copied()?,
                    start: true,
                }),
                SketchLocus::End(entity) => Some(EndpointLocus {
                    entity: entity_indices.get(entity.as_str()).copied()?,
                    start: false,
                }),
                _ => None,
            })
            .filter(|locus| {
                profile_entities.contains(&locus.entity)
                    && has_profile_endpoints(&entities[locus.entity])
            })
            .collect::<BTreeSet<_>>();
        for first in endpoints.iter().copied() {
            for candidate in endpoints
                .iter()
                .copied()
                .filter(|candidate| *candidate != first)
            {
                let related = relations.entry(first).or_insert_with(BTreeSet::new);
                related.insert(candidate);
            }
        }
    }
    relations
}

fn has_profile_endpoints(entity: &SketchEntity) -> bool {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Line { .. }
        | SketchGeometryDefinition::Arc { .. }
        | SketchGeometryDefinition::Ellipse {
            bounds: Some(_), ..
        }
        | SketchGeometryDefinition::Hyperbola {
            bounds: Some(_), ..
        }
        | SketchGeometryDefinition::Parabola {
            bounds: Some(_), ..
        } => true,
        SketchGeometryDefinition::Nurbs { curve } => !curve.periodic(),
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct ProfileFeatureOrder<'a> {
    feature_ids: &'a HashMap<&'a str, FeatureId>,
    ordinals: &'a HashMap<&'a str, u64>,
}

fn preceding_profile_feature_dependencies<'a>(
    objects: &'a [ObjectRecord],
    properties_by_owner: &HashMap<&'a str, Vec<&'a PropertyRecord>>,
    payloads: &[ShapePayloadRecord],
    bodies: &[cadmpeg_ir::topology::Body],
    feature_order: ProfileFeatureOrder<'a>,
    cycle_affected: &BTreeSet<String>,
    attachment_owners: &HashSet<&str>,
) -> HashMap<(&'a str, &'a str), FeatureId> {
    #[derive(Clone, Copy)]
    struct WireProfileOutput {
        roots: Option<usize>,
        bodies: usize,
        all_wires: bool,
    }

    let mut payload_states = payloads
        .iter()
        .map(|payload| WireProfileOutput {
            roots: crate::brep::Tables::from_payload(payload).map(|tables| tables.roots.len()),
            bodies: 0,
            all_wires: true,
        })
        .collect::<Vec<_>>();
    let mut payload_by_property = HashMap::<&str, Option<usize>>::with_capacity(payloads.len());
    let mut payload_by_body_prefix =
        HashMap::<String, Option<usize>>::with_capacity(payloads.len());
    for (index, payload) in payloads.iter().enumerate() {
        match payload_by_property.entry(payload.property.as_str()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(index));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
        let prefix = crate::native::model_id("body", &payload.id, "");
        match payload_by_body_prefix.entry(prefix) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(index));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    for body in bodies {
        let body_id = body.id.as_str();
        let Some(separator) = body_id.rfind(':') else {
            continue;
        };
        let prefix = &body_id[..=separator];
        let Some(Some(index)) = payload_by_body_prefix.get(prefix) else {
            continue;
        };
        let state = &mut payload_states[*index];
        state.bodies += 1;
        state.all_wires &= body.kind == cadmpeg_ir::topology::BodyKind::Wire;
    }

    let mut shape_property_by_owner = HashMap::with_capacity(properties_by_owner.len());
    for (owner, properties) in properties_by_owner {
        let mut selected = None;
        let mut duplicate = false;
        for property in properties
            .iter()
            .filter(|property| property.name == "Shape")
        {
            if selected.is_some() {
                duplicate = true;
                break;
            }
            selected = Some(*property);
        }
        if !duplicate {
            if let Some(property) = selected {
                shape_property_by_owner.insert(*owner, property);
            }
        }
    }

    let mut wire_features = HashMap::with_capacity(feature_order.feature_ids.len());
    for object in objects {
        let Some(feature) = feature_order.feature_ids.get(object.id().as_str()) else {
            continue;
        };
        let owner = object.id().as_str();
        let Some(shape) = shape_property_by_owner.get(owner) else {
            continue;
        };
        let Some(Some(payload_index)) = payload_by_property.get(shape.id.as_str()) else {
            continue;
        };
        let state = payload_states[*payload_index];
        let Some(root_count) = state.roots else {
            continue;
        };
        if root_count > 0 && state.bodies == root_count && state.all_wires {
            wire_features.insert(object.id().as_str(), feature.clone());
        }
    }
    let mut result = HashMap::with_capacity(objects.len());
    for object in objects {
        let owner = object.id().as_str();
        if cycle_affected.contains(owner) {
            continue;
        }
        let Some(owner_ordinal) = feature_order.ordinals.get(owner) else {
            continue;
        };
        {
            let mut add_target = |target: &'a str| {
                let Some(feature) = wire_features.get(target) else {
                    return;
                };
                if cycle_affected.contains(target)
                    || feature_order
                        .ordinals
                        .get(target)
                        .is_none_or(|target_ordinal| target_ordinal >= owner_ordinal)
                {
                    return;
                }
                result
                    .entry((owner, target))
                    .or_insert_with(|| feature.clone());
            };
            for target in object.dependencies.iter().map(String::as_str) {
                add_target(target);
            }
            if let Some(properties) = properties_by_owner.get(owner) {
                for property in properties
                    .iter()
                    .filter(|property| dependency_link(object, property, attachment_owners))
                {
                    for target in property
                        .links()
                        .iter()
                        .flatten()
                        .filter_map(|link| link.object())
                    {
                        add_target(target);
                    }
                }
            }
        }
    }
    result
}

fn profile_ref(
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    dependencies: &HashMap<(&str, &str), FeatureId>,
) -> ProfileRef {
    let Some((property, target)) = profile_target(properties) else {
        return ProfileRef::Planar(PlanarProfileRef::Unresolved(owner.to_owned()));
    };
    let profile = if let Some(sketch) = sketches.get(target) {
        PlanarProfileRef::Sketch(sketch.clone())
    } else if let Some(feature) = dependencies.get(&(owner, target)) {
        PlanarProfileRef::Feature(feature.clone())
    } else {
        PlanarProfileRef::Native(property.id.clone())
    };
    ProfileRef::Planar(profile)
}

fn profile_target<'a>(properties: &'a [&PropertyRecord]) -> Option<(&'a PropertyRecord, &'a str)> {
    let mut selected = None;
    for name in ["Profile", "Sketch", "Base", "Source"] {
        let Some(property) = property(properties, name) else {
            continue;
        };
        let Some(link) = scalar_link(property) else {
            if name == "Base" && !is_link_property_type(property.type_name.as_str()) {
                continue;
            }
            return None;
        };
        let target = link.object()?;
        if target.is_empty() || selected.is_some() {
            return None;
        }
        selected = Some((property, target));
    }
    selected
}

fn revolution_axis(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<RevolutionAxis>, CodecError> {
    Ok(Some(RevolutionAxis {
        origin: if property(properties, "Base").is_some() {
            required!(vector_property(ctx, properties, "Base")?).as_point()
        } else {
            cadmpeg_ir::features::geometry::FinitePoint3::ZERO
        },
        direction: required!(cadmpeg_ir::features::geometry::FeatureDirection3::new(
            required!(vector_property(ctx, properties, "Axis")?).get(),
        )),
        reference: None,
    }))
}

fn revolution_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let face_maker_class = if kind == "Part::Revolution" {
        match property(properties, "FaceMakerClass") {
            Some(property) => string_property_value(ctx, property)?,
            None => None,
        }
    } else {
        None
    };
    let profile = match profile_ref(owner, properties, sketches, profile_dependencies) {
        ProfileRef::Planar(PlanarProfileRef::Unresolved(_)) => None,
        profile => Some(profile),
    };
    let Some(mut axis) = revolution_axis(ctx, properties)? else {
        return Ok(None);
    };
    let Some(direction) = cadmpeg_ir::units::UnitVector3::normalized(*axis.direction) else {
        return Ok(None);
    };
    axis.direction = cadmpeg_ir::features::geometry::FeatureDirection3::from(direction);
    let angle = || -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, "Angle")?
            .filter(|angle| angle.get() > 0.0)
            .and_then(|angle| cadmpeg_ir::scalar::PositiveAngle::new(angle.get().to_radians())))
    };
    let Some(mode) = enumeration_selector(ctx, properties, "Type", 0)? else {
        return Ok(None);
    };
    let midplane = if kind.starts_with("PartDesign::") {
        let Some(midplane) = bool_selector(ctx, properties, "Midplane", false)? else {
            return Ok(None);
        };
        if mode != 0 && midplane {
            return Ok(None);
        }
        midplane
    } else {
        false
    };
    let extent = if kind == "Part::Revolution" {
        let Some(angle) = angle()? else {
            return Ok(None);
        };
        let Some(symmetric) = bool_selector(ctx, properties, "Symmetric", false)? else {
            return Ok(None);
        };
        if symmetric {
            RevolveExtent::Symmetric {
                termination: AngularTermination::Angle { angle },
            }
        } else {
            RevolveExtent::OneSided {
                termination: AngularTermination::Angle { angle },
            }
        }
    } else {
        match mode {
            0 => {
                let Some(angle) = angle()? else {
                    return Ok(None);
                };
                if midplane {
                    RevolveExtent::Symmetric {
                        termination: AngularTermination::Angle { angle },
                    }
                } else {
                    RevolveExtent::OneSided {
                        termination: AngularTermination::Angle { angle },
                    }
                }
            }
            1 => RevolveExtent::OneSided {
                termination: if kind == "PartDesign::Groove" {
                    AngularTermination::ThroughAll {}
                } else {
                    AngularTermination::ToLast {}
                },
            },
            2 => RevolveExtent::OneSided {
                termination: AngularTermination::ToFirst {},
            },
            3 => {
                let Some(face) = singular_operand(properties, "UpToFace") else {
                    return Ok(None);
                };
                RevolveExtent::OneSided {
                    termination: AngularTermination::ToFace {
                        face: cadmpeg_ir::features::selections::FaceSelection::Native(
                            face.id.clone(),
                        ),
                        offset: None,
                    },
                }
            }
            4 => {
                let Some(first) = angle()? else {
                    return Ok(None);
                };
                let Some(second) = scalar_named(ctx, properties, "Angle2")?
                    .filter(|angle| angle.get() > 0.0)
                    .and_then(|angle| {
                        cadmpeg_ir::scalar::PositiveAngle::new(angle.get().to_radians())
                    })
                else {
                    return Ok(None);
                };
                RevolveExtent::TwoSided {
                    first: AngularTermination::Angle { angle: first },
                    second: AngularTermination::Angle { angle: second },
                }
            }
            _ => return Ok(None),
        }
    };
    if !extent.angles_within_turn() {
        return Ok(None);
    }
    let reversed = if kind.starts_with("PartDesign::") {
        let Some(reversed) = bool_selector(ctx, properties, "Reversed", false)? else {
            return Ok(None);
        };
        reversed
    } else {
        false
    };
    if reversed {
        axis.direction = axis.direction.reversed();
    }
    let axis_link = property(properties, "AxisLink");
    let reference_axis = property(properties, "ReferenceAxis");
    axis.reference = match (axis_link, reference_axis) {
        (None, None) => None,
        (Some(property), None) | (None, Some(property)) => {
            if property
                .links()
                .iter()
                .any(|link| nonempty_link(link.as_ref()))
            {
                if singular_reference_link(property).is_none() {
                    return Ok(None);
                }
                Some(PathRef::Native(property.id.clone()))
            } else {
                None
            }
        }
        (Some(_), Some(_)) => return Ok(None),
    };
    let face_maker =
        if kind == "Part::Revolution" && property(properties, "FaceMakerClass").is_some() {
            let Some(face_maker_class) = face_maker_class else {
                return Ok(None);
            };
            let Some(face_maker) = FaceMaker::new(face_maker_class) else {
                return Ok(None);
            };
            Some(face_maker)
        } else {
            None
        };
    let fuse_order =
        if kind.starts_with("PartDesign::") && property(properties, "FuseOrder").is_some() {
            let Some(value) = integer_property(ctx, properties, "FuseOrder")? else {
                return Ok(None);
            };
            Some(match value {
                0 => RevolutionFuseOrder::BaseFirst,
                1 => RevolutionFuseOrder::FeatureFirst,
                _ => return Ok(None),
            })
        } else {
            None
        };
    let profile = profile.and_then(|profile| match profile {
        ProfileRef::Planar(profile) => Some(profile),
        _ => None,
    });
    let solid = Some(if kind == "Part::Revolution" {
        let Some(solid) = bool_selector(ctx, properties, "Solid", false)? else {
            return Ok(None);
        };
        solid
    } else {
        true
    });
    let allow_multi_profile_faces = if kind.starts_with("PartDesign::") {
        let Some(allow) = bool_selector(ctx, properties, "AllowMultiFace", false)? else {
            return Ok(None);
        };
        Some(allow)
    } else {
        None
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Revolve {
            construction: match profile {
                Some(profile) => RevolveConstruction::Resolved {
                    profile,
                    axis,
                    extent,
                    solid,
                    face_maker,
                    fuse_order,
                    allow_multi_profile_faces,
                },
                None => RevolveConstruction::Unresolved(
                    cadmpeg_ir::features::revolve::PartialRevolveConstruction::Profile {
                        axis: Some(axis),
                        extent: Some(extent),
                        solid,
                        face_maker,
                        fuse_order,
                        allow_multi_profile_faces,
                    },
                ),
            },
            op: if kind == "Part::Revolution" {
                BooleanOp::NewBody
            } else if kind.contains("Groove") {
                BooleanOp::Cut
            } else {
                BooleanOp::Join
            },
        },
    )))
}

fn vector_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<cadmpeg_ir::features::geometry::FiniteVector3>, CodecError> {
    let property = required!(property(properties, name));
    if !is_vector_property_type(&property.type_name) {
        return Ok(None);
    }
    Ok(required!(direct_root(
        ctx,
        property,
        "PropertyVector",
        |root| {
            let component = |name: &str| {
                root.attribute(name)?
                    .parse::<f64>()
                    .ok()
                    .and_then(FiniteReal::new)
            };
            Some(
                cadmpeg_ir::features::geometry::FiniteVector3::from_components(
                    component("valueX")?,
                    component("valueY")?,
                    component("valueZ")?,
                ),
            )
        }
    )?))
}

fn vector_list_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    entries: &[EntryRecord],
) -> Result<Option<Vec<cadmpeg_ir::features::geometry::FinitePoint3>>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(None);
    };
    if property.type_name != "App::PropertyVectorList" {
        return Ok(None);
    }
    direct_root(
        ctx,
        property,
        "VectorList",
        |root| -> Result<_, CodecError> {
            let Some(file) = root.attribute("file") else {
                return Ok(None);
            };
            if file.is_empty() {
                return Ok(property.side_entries().is_empty().then(Vec::new));
            }
            if property.side_entries() != [file] {
                return Ok(None);
            }
            let Some(data) = entries
                .iter()
                .find(|entry| entry.name() == file)
                .map(crate::native::EntryRecord::data)
            else {
                return Ok(None);
            };
            let mut view = View::over_retained(data);
            let Some(count) = view.u32_le().and_then(|count| usize::try_from(count).ok()) else {
                return Ok(None);
            };
            if count > MAX_SKETCH_RECORDS
                || view
                    .counted(cadmpeg_core::decode::u64_from_index(count), 24)
                    .is_none()
            {
                return Ok(None);
            }
            let mut points = Vec::new();
            for _ in 0..count {
                let Some(point) = (|| {
                    cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
                        view.f64_le()?,
                        view.f64_le()?,
                        view.f64_le()?,
                    ))
                })() else {
                    return Ok(None);
                };
                points.push(point);
            }
            Ok(view.is_empty().then_some(points))
        },
    )?
    .unwrap_or(Ok(None))
}

fn part_construction_geometry_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let polygon_points = if kind == "Part::Polygon" {
        vector_list_property(ctx, properties, "Nodes", entries)?
    } else {
        None
    };
    let face_maker_class = if kind == "Part::Face" {
        match property(properties, "FaceMakerClass") {
            Some(property) => string_property_value(ctx, property)?,
            None => None,
        }
    } else {
        None
    };
    if kind == "Part::Face" {
        let Some(sources) = property(properties, "Sources") else {
            return Ok(None);
        };
        if sources.links().is_empty() {
            return Ok(None);
        }
        let Some(face_maker_class) = face_maker_class else {
            return Ok(None);
        };
        let Some(face_maker) = FaceMaker::new(face_maker_class) else {
            return Ok(None);
        };
        return Ok(Some(FeatureDefinition::Operation(
            FeatureOperation::FaceFromShapes {
                sources: BodySelection::Native(sources.id.clone()),
                face_maker,
            },
        )));
    }
    let point = |x: &str, y: &str, z: &str| -> Result<_, CodecError> {
        Ok(Some(
            cadmpeg_ir::features::geometry::FinitePoint3::from_coordinates(
                required!(scalar_named(ctx, properties, x)?),
                required!(scalar_named(ctx, properties, y)?),
                required!(scalar_named(ctx, properties, z)?),
            ),
        ))
    };
    let angle = |name: &str| -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, name)?
            .and_then(|value| cadmpeg_ir::scalar::Angle::new(value.get().to_radians())))
    };
    Ok(match kind {
        "Part::Vertex" => Some(FeatureDefinition::Operation(
            FeatureOperation::PointGeometry {
                position: required!(point("X", "Y", "Z")?),
            },
        )),
        "Part::Line" => Some(FeatureDefinition::Operation(
            FeatureOperation::LineSegment {
                segment: required!(
                    cadmpeg_ir::features::geometry::FeatureLineSegment::from_parts(
                        required!(point("X1", "Y1", "Z1")?),
                        required!(point("X2", "Y2", "Z2")?),
                    )
                ),
            },
        )),
        "Part::Circle" => {
            let legacy_angles = property(properties, "Angle0").is_some();
            Some(FeatureDefinition::Operation(
                FeatureOperation::CircularArc {
                    arc: cadmpeg_ir::features::geometry::FeatureCircularArc::from_parts(
                        cadmpeg_ir::features::geometry::FinitePoint3::ZERO,
                        cadmpeg_ir::features::geometry::FeatureDirection3::Z_AXIS,
                        required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                            required!(scalar_named(ctx, properties, "Radius",)?)
                        )),
                        required!(
                            cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::from_angle_endpoints([
                                required!(angle(if legacy_angles { "Angle0" } else { "Angle1" })?),
                                required!(angle(if legacy_angles { "Angle1" } else { "Angle2" })?),
                            ])
                            .ok()
                        ),
                    ),
                },
            ))
        }
        "Part::Ellipse" => Some(FeatureDefinition::Operation(
            FeatureOperation::EllipticArc {
                arc: required!(cadmpeg_ir::features::geometry::FeatureEllipticArc::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    [
                        required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                            required!(scalar_named(ctx, properties, "MajorRadius")?),
                        )),
                        required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                            required!(scalar_named(ctx, properties, "MinorRadius")?),
                        )),
                    ],
                    required!(
                        cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::from_angle_endpoints([
                            required!(angle("Angle1")?),
                            required!(angle("Angle2")?),
                        ])
                        .ok()
                    ),
                )),
            },
        )),
        "Part::Polygon" => {
            let points = required!(polygon_points);
            let closed = bool_property(ctx, properties, "Close")?.unwrap_or(false);
            Some(FeatureDefinition::Operation(FeatureOperation::Polyline {
                chain: required!(cadmpeg_ir::features::geometry::FeaturePolyline::from_parts(
                    points, closed
                )),
            }))
        }
        "Part::RegularPolygon" => Some(FeatureDefinition::Operation(
            FeatureOperation::RegularPolygonCurve {
                sides: required!(cadmpeg_ir::features::parameters::PolygonSideCount::new(
                    required!(u32::try_from(required!(integer_property(
                        ctx, properties, "Polygon"
                    )?))
                    .ok()),
                )),
                circumradius: required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                    required!(scalar_named(ctx, properties, "Circumradius")?),
                )),
            },
        )),
        "Part::Plane" => Some(FeatureDefinition::Operation(
            FeatureOperation::PlanarPatch {
                length: required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                    required!(scalar_named(ctx, properties, "Length",)?)
                )),
                width: required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
                    required!(scalar_named(ctx, properties, "Width",)?)
                )),
            },
        )),
        _ => None,
    })
}

fn parametric_helix_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let radius = required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
        required!(scalar_named(ctx, properties, "Radius",)?)
    ));
    let segment_default = if kind == "Part::Spiral" {
        DEFAULT_PART_SPIRAL_SEGMENT_TURNS
    } else {
        0.0
    };
    let segment_value = required!(finite_float_selector(
        ctx,
        properties,
        "SegmentLength",
        "App::PropertyQuantityConstraint",
        required!(FiniteReal::new(segment_default)),
    )?);
    if segment_value.get() < 0.0 {
        return Ok(None);
    }
    let segment_turns = required!((segment_value.get() > 0.0)
        .then(|| cadmpeg_ir::scalar::PositiveReal::try_from(segment_value))
        .transpose()
        .ok());
    let (shape, revolutions, clockwise, construction_style) = if kind == "Part::Helix" {
        let pitch = required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
            required!(scalar_named(ctx, properties, "Pitch",)?)
        ));
        let height = required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
            required!(scalar_named(ctx, properties, "Height",)?)
        ));
        let angle = scalar_named(ctx, properties, "Angle")?.map_or(0.0, FiniteReal::get);
        if angle.abs() >= 90.0 {
            return Ok(None);
        }
        let clockwise = match required!(enumeration_selector(ctx, properties, "LocalCoord", 0)?) {
            0 => false,
            1 => true,
            _ => return Ok(None),
        };
        let construction_style = match required!(enumeration_selector(ctx, properties, "Style", 0)?)
        {
            0 => Some(HelixConstructionStyle::Legacy),
            1 => Some(HelixConstructionStyle::Corrected),
            _ => return Ok(None),
        };
        let shape = if angle == 0.0 {
            cadmpeg_ir::features::sweeps::HelixShape::Cylindrical {
                pitch: pitch.into(),
            }
        } else {
            cadmpeg_ir::features::sweeps::HelixShape::Conical {
                pitch: pitch.into(),
                cone_angle: required!(cadmpeg_ir::scalar::SlopeAngle::new(angle.to_radians())),
            }
        };
        (
            shape,
            required!(cadmpeg_ir::scalar::PositiveReal::new(
                height.get() / pitch.get()
            )),
            clockwise,
            construction_style,
        )
    } else {
        let growth = required!(
            cadmpeg_ir::scalar::NonNegativeLength::from_finite_assigned_real(required!(
                scalar_named(ctx, properties, "Growth")?
            ),)
        );
        let revolutions = required!(cadmpeg_ir::scalar::PositiveReal::from_finite(required!(
            scalar_named(ctx, properties, "Rotations")?
        )));
        (
            cadmpeg_ir::features::sweeps::HelixShape::Spiral {
                radial_growth: growth.into(),
            },
            revolutions,
            false,
            None,
        )
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Helix {
            axis_origin: cadmpeg_ir::features::geometry::FinitePoint3::ZERO,
            axis_direction: cadmpeg_ir::features::geometry::FeatureDirection3::Z_AXIS,
            radius,
            shape,
            revolutions,
            start_angle: cadmpeg_ir::scalar::Angle::ZERO,
            clockwise,
            segment_turns,
            construction_style,
        },
    )))
}

/// The draft angles an extrude states, one per native taper property.
///
/// `taper` and `taper_reverse` are read for every extrude. `taper_second` is
/// read only when the extent is two-sided, because `TaperAngle2` belongs to the
/// second side and a one-sided or midplane extent states no second side; on
/// those the field is `None` without the property being parsed.
struct ExtrudeDrafts {
    /// `TaperAngle`: the draft of the first (or only, or symmetric) side.
    taper: Option<cadmpeg_ir::scalar::SlopeAngle>,
    /// `TaperAngleRev`: the draft of the reverse side of a `Part::Extrusion`.
    taper_reverse: Option<cadmpeg_ir::scalar::SlopeAngle>,
    /// `TaperAngle2`: the draft of the second side of a two-sided extent.
    taper_second: Option<cadmpeg_ir::scalar::SlopeAngle>,
}

/// The draft angle the extrude states under `key`, in canonical radians.
///
/// `FreeCAD` writes every taper property unconditionally and spells "no draft"
/// with the native sentinel `0`, so a stated zero decodes to absence. A stated
/// non-zero angle is degrees; `SlopeAngle` admits it after the conversion to
/// radians and refuses a value that is not finite or whose magnitude is not
/// strictly below half pi, which is the draft that folds the drafted face onto
/// the sweep direction. That refusal is reported, not swallowed: dropping it
/// would delete the whole feature over one property.
fn taper_angle(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    key: &str,
) -> Result<Option<cadmpeg_ir::scalar::SlopeAngle>, CodecError> {
    let Some(degrees) = scalar_named(ctx, properties, key)?.filter(|angle| angle.get() != 0.0)
    else {
        return Ok(None);
    };
    cadmpeg_ir::scalar::SlopeAngle::try_from(degrees.get().to_radians())
        .map(Some)
        .map_err(|error| CodecError::malformed(format_args!("{key}: {error}")))
}

/// Whether the record states the legacy two-length extent.
fn legacy_two_length_extent(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<bool, CodecError> {
    Ok(property(properties, "SideType").is_none()
        && enumeration_selector(ctx, properties, "Type", 0)? == Some(4))
}

/// The extent kind the extrude record states: 0 one-sided, 1 two-sided,
/// 2 midplane.
fn extrude_side_type(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<u64>, CodecError> {
    Ok(if legacy_two_length_extent(ctx, properties)? {
        Some(1)
    } else if required!(bool_selector(ctx, properties, "Midplane", false)?) {
        Some(2)
    } else if property(properties, "SideType").is_some() {
        enumeration_selector(ctx, properties, "SideType", 0)?
    } else {
        Some(0)
    })
}

fn extrusion_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    profile: ProfileRef,
    profile_normal: Option<Vector3>,
    sketches: &[Sketch],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let face_maker_class = if kind == "Part::Extrusion" {
        match property(properties, "FaceMakerClass") {
            Some(property) => string_property_value(ctx, property)?,
            None => None,
        }
    } else {
        None
    };
    // `TaperAngle2` states the draft of a second, independent side. The
    // property set an extrude record means depends on its extent kind, so the
    // reader decides the kind first and reads the second side's draft only
    // for the kind that carries one. A one-sided or midplane extrude has no
    // second side: reading a property its kind does not carry is over-reach,
    // and refusing the whole feature over it deletes what the record states.
    let taper_second = if extrude_side_type(ctx, properties)? == Some(1) {
        taper_angle(ctx, properties, "TaperAngle2")?
    } else {
        None
    };
    let drafts = ExtrudeDrafts {
        taper: taper_angle(ctx, properties, "TaperAngle")?,
        taper_reverse: taper_angle(ctx, properties, "TaperAngleRev")?,
        taper_second,
    };
    extrusion_shape(
        ctx,
        kind,
        properties,
        (profile, profile_normal),
        sketches,
        &drafts,
        face_maker_class,
    )
}

fn extrusion_shape(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    profile_and_normal: (ProfileRef, Option<Vector3>),
    sketches: &[Sketch],
    drafts: &ExtrudeDrafts,
    face_maker_class: Option<String>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let (profile, profile_normal) = profile_and_normal;
    if kind == "Part::Extrusion" {
        let raw_direction = vector_property(ctx, properties, "Dir")?;
        let direction_magnitude = raw_direction.map(|direction| direction.get().norm());
        let direction_mode = required!(enumeration_selector(ctx, properties, "DirMode", 0)?);
        let (direction, direction_source) = match direction_mode {
            0 => (
                Some(required!(cadmpeg_ir::units::UnitVector3::normalized(
                    required!(raw_direction).get()
                ))),
                ExtrusionDirectionSource::Custom {},
            ),
            1 => {
                let reference = required!(property(properties, "DirLink"));
                if reference.links().len() != 1 {
                    return Ok(None);
                }
                (
                    Some(required!(cadmpeg_ir::units::UnitVector3::normalized(
                        required!(raw_direction).get()
                    ))),
                    ExtrusionDirectionSource::Edge {
                        reference: PathRef::Native(reference.id.clone()),
                    },
                )
            }
            // `FreeCAD` stores the profile normal it computes in `Dir`.
            2 => (
                match &profile {
                    ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)) => sketches
                        .iter()
                        .find(|sketch| sketch.id == *sketch_id)
                        .and_then(Sketch::resolved_placement)
                        .map(|(_, normal, _)| normal.get())
                        .or(profile_normal),
                    _ => profile_normal,
                }
                .or(raw_direction.map(cadmpeg_ir::features::geometry::FiniteVector3::get))
                .and_then(cadmpeg_ir::units::UnitVector3::normalized),
                ExtrusionDirectionSource::ProfileNormal {},
            ),
            _ => return Ok(None),
        };
        let signed_length = |name| -> Result<_, CodecError> {
            Ok(match scalar_named(ctx, properties, name)? {
                Some(value) => Some(value),
                None => Some(FiniteReal::ZERO),
            })
        };
        let mut forward = required!(signed_length("LengthFwd")?).get();
        let reverse = required!(signed_length("LengthRev")?).get();
        if forward == 0.0 && reverse == 0.0 {
            forward =
                required!(direction_magnitude.filter(|value| value.is_finite() && *value > 0.0));
        }
        let symmetric = required!(bool_selector(ctx, properties, "Symmetric", false)?);
        let (extent, reverse_direction) = if symmetric {
            // A symmetric extent mirrors one side across the profile plane, so
            // its single side carries the taper once (from `TaperAngle`).
            (
                ExtrudeExtent::Symmetric {
                    side: ExtrudeSide {
                        termination: LinearTermination::Blind {
                            length: required!(cadmpeg_ir::scalar::NonZeroLength::new(required!(
                                (forward != 0.0).then_some(forward.abs())
                            ),)),
                        },
                        draft: drafts.taper,
                    },
                },
                false,
            )
        } else {
            let forward_travel = (forward != 0.0).then_some((forward, drafts.taper));
            let reverse_travel = (reverse != 0.0).then_some((-reverse, drafts.taper_reverse));
            let same_side = forward_travel
                .zip(reverse_travel)
                .is_some_and(|((first, _), (second, _))| first.signum() == second.signum());
            if same_side && drafts.taper != drafts.taper_reverse {
                return Ok(None);
            }
            let farthest = |positive: bool| {
                [forward_travel, reverse_travel]
                    .into_iter()
                    .flatten()
                    .filter(|(travel, _)| (*travel > 0.0) == positive)
                    .max_by(|left, right| left.0.abs().total_cmp(&right.0.abs()))
            };
            let positive = farthest(true);
            let negative = farthest(false);
            match (positive, negative) {
                (Some((length, draft)), None) => (
                    ExtrudeExtent::OneSided {
                        side: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: required!(cadmpeg_ir::scalar::NonZeroLength::new(length)),
                            },
                            draft,
                        },
                    },
                    false,
                ),
                (None, Some((length, draft))) => (
                    ExtrudeExtent::OneSided {
                        side: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: required!(cadmpeg_ir::scalar::NonZeroLength::new(-length)),
                            },
                            draft,
                        },
                    },
                    true,
                ),
                (Some((first, first_draft)), Some((second, second_draft))) => (
                    ExtrudeExtent::TwoSided {
                        first: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: required!(cadmpeg_ir::scalar::NonZeroLength::new(first)),
                            },
                            draft: first_draft,
                        },
                        second: ExtrudeSide {
                            termination: LinearTermination::Blind {
                                length: required!(cadmpeg_ir::scalar::NonZeroLength::new(-second)),
                            },
                            draft: second_draft,
                        },
                    },
                    false,
                ),
                (None, None) => return Ok(None),
            }
        };
        let reversed =
            reverse_direction ^ required!(bool_selector(ctx, properties, "Reversed", false)?);
        let direction = match direction {
            Some(direction) => cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                vector: cadmpeg_ir::features::geometry::FeatureDirection3::from(if reversed {
                    direction.reversed()
                } else {
                    direction
                }),
                source: Some(direction_source),
            },
            None if reversed => {
                cadmpeg_ir::features::extents::ExtrudeDirection::ReversedProfileNormal {}
            }
            None => cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {},
        };
        let face_maker = if property(properties, "FaceMakerClass").is_some() {
            let maker = required!(FaceMaker::new(required!(face_maker_class)));
            if property(properties, "FaceMakerMode").is_some()
                && required!(u32::try_from(required!(integer_property(
                    ctx,
                    properties,
                    "FaceMakerMode"
                )?))
                .ok())
                    != maker.mode()
            {
                return Ok(None);
            }
            Some(maker)
        } else {
            None
        };
        let inner_wire_taper = if property(properties, "InnerWireTaper").is_some() {
            Some(
                match required!(integer_property(ctx, properties, "InnerWireTaper")?) {
                    0 => InnerWireTaper::Inverted,
                    1 => InnerWireTaper::SameAsOuter,
                    _ => return Ok(None),
                },
            )
        } else {
            None
        };
        return Ok(Some(FeatureDefinition::Operation(
            FeatureOperation::Extrude {
                profile,
                direction,
                start: cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {},
                extent,
                op: BooleanOp::NewBody,
                solid: Some(required!(bool_selector(ctx, properties, "Solid", false)?)),
                face_maker,
                inner_wire_taper,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            },
        )));
    }
    let legacy_two_lengths = legacy_two_length_extent(ctx, properties)?;
    let termination = |side: u8| -> Result<Option<LinearTermination>, CodecError> {
        let suffix = if side == 1 { "" } else { "2" };
        let type_name = format!("Type{suffix}");
        let length_name = format!("Length{suffix}");
        let offset_name = format!("Offset{suffix}");
        let face_name = format!("UpToFace{suffix}");
        let shape_name = format!("UpToShape{suffix}");
        let termination_type = if legacy_two_lengths {
            0
        } else {
            required!(enumeration_selector(ctx, properties, &type_name, 0)?)
        };
        let offset = if property(properties, &offset_name).is_some() {
            Some(Length::from_assigned_real(required!(scalar_named(
                ctx,
                properties,
                &offset_name,
            )?)))
        } else {
            None
        };
        Ok(match termination_type {
            0 => Some(LinearTermination::Blind {
                length: required!(cadmpeg_ir::scalar::NonZeroLength::from_assigned_real(
                    required!(scalar_named(ctx, properties, &length_name,)?)
                )),
            }),
            1 if kind.contains("Pocket") => Some(LinearTermination::ThroughAll {}),
            1 => Some(LinearTermination::ToLast {}),
            2 => Some(LinearTermination::ToFirst {}),
            3 => Some(LinearTermination::ToFace {
                face: cadmpeg_ir::features::selections::FaceSelection::Native(
                    required!(singular_operand(properties, &face_name))
                        .id
                        .clone(),
                ),
                offset,
            }),
            5 => Some(LinearTermination::ToShape {
                target: cadmpeg_ir::features::selections::FaceSelection::Native(
                    required!(singular_operand(properties, &shape_name))
                        .id
                        .clone(),
                ),
            }),
            _ => None,
        })
    };
    let side_type = required!(extrude_side_type(ctx, properties)?);
    // `TaperAngle2` describes a second, independent side and reaches the IR
    // only when the extent actually carries one (`SideType` 1 / two-sided). A
    // symmetric (Midplane) pad mirrors side one, so it has no second side to
    // receive it; the native property remains retained but maps nowhere.
    let extent = match side_type {
        0 => ExtrudeExtent::OneSided {
            side: ExtrudeSide {
                termination: required!(termination(1)?),
                draft: drafts.taper,
            },
        },
        1 => ExtrudeExtent::TwoSided {
            first: ExtrudeSide {
                termination: required!(termination(1)?),
                draft: drafts.taper,
            },
            second: ExtrudeSide {
                termination: required!(termination(2)?),
                draft: drafts.taper_second,
            },
        },
        2 => ExtrudeExtent::Symmetric {
            side: ExtrudeSide {
                termination: required!(termination(1)?),
                draft: drafts.taper,
            },
        },
        _ => return Ok(None),
    };
    let use_custom = required!(bool_selector(ctx, properties, "UseCustomVector", false)?);
    let is_nonempty_link = |link: Option<&crate::native::LinkTarget>| {
        link.is_some_and(|link| link.document().is_some() || link.object().is_some())
    };
    let reference_axis = property(properties, "ReferenceAxis").filter(|property| {
        property
            .links()
            .iter()
            .any(|link| is_nonempty_link(link.as_ref()))
    });
    if reference_axis.is_some_and(|property| {
        property
            .links()
            .iter()
            .filter(|link| is_nonempty_link(link.as_ref()))
            .count()
            != 1
    }) {
        return Ok(None);
    }
    let mut direction = if use_custom {
        cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
            vector: cadmpeg_ir::features::geometry::FeatureDirection3::from(required!(
                cadmpeg_ir::units::UnitVector3::normalized(
                    required!(vector_property(ctx, properties, "Direction")?).get(),
                )
            )),
            source: Some(ExtrusionDirectionSource::Custom {}),
        }
    } else if let Some(reference_axis) = reference_axis {
        cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
            vector: cadmpeg_ir::features::geometry::FeatureDirection3::from(required!(
                cadmpeg_ir::units::UnitVector3::normalized(
                    required!(vector_property(ctx, properties, "Direction")?).get(),
                )
            )),
            source: Some(ExtrusionDirectionSource::Edge {
                reference: PathRef::Native(reference_axis.id.clone()),
            }),
        }
    } else {
        let normal = match &profile {
            ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)) => sketches
                .iter()
                .find(|sketch| sketch.id == *sketch_id)
                .and_then(Sketch::resolved_placement)
                .map(|(_, normal, _)| normal.get())
                .or(profile_normal),
            ProfileRef::Planar(PlanarProfileRef::Native(_)) => profile_normal,
            _ => return Ok(None),
        }
        .and_then(cadmpeg_ir::units::UnitVector3::normalized);
        match normal {
            Some(vector) => cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                vector: cadmpeg_ir::features::geometry::FeatureDirection3::from(vector),
                source: Some(ExtrusionDirectionSource::ProfileNormal {}),
            },
            None => cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {},
        }
    };
    // A Pocket cuts against the sketch normal unless `Reversed`; a Pad goes
    // along it unless `Reversed`. A custom `Direction` is used as stored, and
    // a `ReferenceAxis` direction is stored already negated for a Pocket, so
    // only the sketch-normal direction of a non-symmetric Pocket flips here.
    let from_profile_normal = !use_custom && reference_axis.is_none();
    let pocket_flip = kind.contains("Pocket") && side_type != 2 && from_profile_normal;
    if pocket_flip ^ required!(bool_selector(ctx, properties, "Reversed", false)?) {
        use cadmpeg_ir::features::extents::ExtrudeDirection;
        match &mut direction {
            ExtrudeDirection::Explicit { vector, .. } => *vector = vector.reversed(),
            ExtrudeDirection::ProfileNormal {} => {
                direction = ExtrudeDirection::ReversedProfileNormal {};
            }
            ExtrudeDirection::ReversedProfileNormal {} => {
                direction = ExtrudeDirection::ProfileNormal {};
            }
            ExtrudeDirection::Unresolved {} => return Ok(None),
        }
    }
    let length_along_profile_normal = Some(required!(bool_selector(
        ctx,
        properties,
        "AlongSketchNormal",
        true
    )?));
    let allow_multi_profile_faces = Some(required!(bool_selector(
        ctx,
        properties,
        "AllowMultiFace",
        false
    )?));
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Extrude {
            profile,
            direction,
            start: cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {},
            extent,
            op: if kind.contains("Pocket") {
                BooleanOp::Cut
            } else {
                BooleanOp::Join
            },
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal,
            allow_multi_profile_faces,
        },
    )))
}

pub(crate) fn resolve_operation_selections(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
    occurrences: &[crate::topology_transfer::TopologyOccurrence],
    cycle_affected: &BTreeSet<String>,
    intermediate: &HashSet<&str>,
) -> Result<(), CodecError> {
    let mut dress_up_bases = HashSet::new();
    let mut face_selection = false;
    let mut body_selection = false;
    let mut path_selection = false;
    for feature in &ir.model.features {
        let (FeatureDefinition::Operation(operation)
        | FeatureDefinition::PostProcess { operation, .. }) = feature.evaluation.definition();
        match operation {
            FeatureOperation::Shell { removed_faces, .. }
            | FeatureOperation::Draft {
                faces: removed_faces,
                ..
            } => {
                face_selection |= matches!(
                    removed_faces,
                    cadmpeg_ir::features::selections::FaceSelection::Native(_)
                );
            }
            FeatureOperation::MirrorShape { source, .. } => {
                body_selection |= matches!(source, BodySelection::Native(_));
            }
            FeatureOperation::Sweep {
                path, orientation, ..
            } => {
                path_selection |= matches!(path, Some(PathRef::Native(_)))
                    || matches!(
                        orientation,
                        Some(SweepOrientation::Auxiliary {
                            path: PathRef::Native(_),
                            ..
                        })
                    );
            }
            FeatureOperation::Fillet { groups } => {
                for group in groups.as_slice() {
                    if let EdgeSelection::Native(native) = &group.edges {
                        dress_up_bases.insert(native.clone());
                    }
                }
            }
            FeatureOperation::Chamfer { groups, .. } => {
                for group in groups.as_slice() {
                    if let EdgeSelection::Native(native) = &group.edges {
                        dress_up_bases.insert(native.clone());
                    }
                }
            }
            _ => {}
        }
    }
    if dress_up_bases.is_empty() && !face_selection && !body_selection && !path_selection {
        return Ok(());
    }
    let features_by_native = ir
        .model
        .features
        .iter()
        .filter_map(|feature| {
            feature.native_ref.as_deref().map(|native| {
                (
                    native.to_owned(),
                    (
                        feature.id.clone(),
                        feature.ordinal,
                        feature.evaluation.outputs().clone(),
                        feature.dependencies.iter().cloned().collect::<Vec<_>>(),
                    ),
                )
            })
        })
        .collect::<HashMap<_, _>>();
    let precedes = |owner: &str, target: &str| {
        if cycle_affected.contains(owner) || cycle_affected.contains(target) {
            return false;
        }
        let Some(owner_feature) = features_by_native.get(owner) else {
            return false;
        };
        let Some(target_feature) = features_by_native.get(target) else {
            return false;
        };
        target_feature.1 < owner_feature.1
            && owner_feature
                .3
                .iter()
                .any(|dependency| dependency == &target_feature.0)
    };
    let occurrence_index = index_occurrences(occurrences);
    let mut bases = HashMap::new();
    for base in properties.iter().filter(|property| property.name == "Base") {
        match bases.entry(base.owner.as_str()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(base));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    let mut part_indices = HashMap::new();
    for property in properties.iter().filter(|property| {
        property.name == "Edges" && property.type_name == "Part::PropertyFilletEdges"
    }) {
        if !bases
            .get(property.owner.as_str())
            .copied()
            .flatten()
            .is_some_and(|base| dress_up_bases.contains(&base.id))
        {
            continue;
        }
        let indices = part_fillet_edge_values(ctx, &[property], entries)?.and_then(|values| {
            let distinct = values
                .iter()
                .map(|value| value.index)
                .collect::<BTreeSet<_>>();
            (!values.is_empty()
                && distinct.len() == values.len()
                && values.iter().all(|value| value.index > 0))
            .then_some(values)
        });
        match part_indices.entry(property.owner.as_str()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(indices);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    let resolve = |native: &str, indexed_name: &str| -> Option<Vec<String>> {
        let selection = properties.iter().find(|property| property.id == native)?;
        let mut ids = Vec::new();
        for link in selection.links() {
            let link = link.as_ref()?;
            let object = link.object()?;
            if link.document().is_some()
                || link.subelements().is_empty()
                || !precedes(selection.owner.as_str(), object)
            {
                return None;
            }
            let shape = properties
                .iter()
                .find(|property| property.owner == object && property.name == "Shape")?;
            for subelement in link.subelements() {
                // A mapped name ends with its indexed name after the last `.`.
                let indexed = subelement.rsplit('.').next()?;
                let index = indexed.strip_prefix(indexed_name)?.parse::<usize>().ok()?;
                ids.push(
                    occurrence_index
                        .get(&(shape.id.as_str(), indexed_name, index))?
                        .as_ref()?
                        .to_string(),
                );
            }
        }
        (!ids.is_empty()).then_some(ids)
    };
    // A selection resolves only into the current model: the records of an
    // intermediate payload belong to a state of its Body or to the object's
    // native record, not to the geometry (§5.4, §5.5).
    let current =
        |id: &str| crate::native::payload_of(id, |key| intermediate.contains(key)).is_none();
    let face_ids = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .filter(|id| current(id))
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    let edge_ids = ir
        .geometry
        .edges
        .iter()
        .map(|edge| edge.id.as_str())
        .filter(|id| current(id))
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    let faces = |selection: &mut cadmpeg_ir::features::selections::FaceSelection| {
        let cadmpeg_ir::features::selections::FaceSelection::Native(native) = selection else {
            return;
        };
        let Some(faces) = resolve(native, "Face")
            .filter(|ids| ids.iter().all(|id| face_ids.contains(id)))
            .and_then(|ids| {
                ids.into_iter()
                    .map(|id| cadmpeg_ir::ids::FaceId::mint(id).ok())
                    .collect::<Option<Vec<_>>>()
            })
        else {
            return;
        };
        *selection = cadmpeg_ir::features::selections::FaceSelection::Resolved {
            faces,
            native: native.clone(),
        };
    };
    let edges = |selection: &mut EdgeSelection| {
        let EdgeSelection::Native(native) = selection else {
            return;
        };
        let part_edges = || -> Option<Vec<String>> {
            let base = properties.iter().find(|property| property.id == *native)?;
            if base.name != "Base" || base.type_name != "App::PropertyLink" {
                return None;
            }
            let indices = part_indices.get(base.owner.as_str())?.as_ref()?;
            let [Some(link)] = base.links() else {
                return None;
            };
            let target = link.object()?;
            if link.document().is_some()
                || !link.subelements().is_empty()
                || !precedes(base.owner.as_str(), target)
            {
                return None;
            }
            let shape = crate::native::unique_property(properties.iter(), |property| {
                Some(property.owner.as_str()) == Some(target) && property.name == "Shape"
            })
            .ok()
            .flatten()?;
            indices
                .iter()
                .map(|edge| {
                    occurrence_index
                        .get(&(shape.id.as_str(), "Edge", usize::try_from(edge.index).ok()?))?
                        .as_ref()
                        .map(ToString::to_string)
                })
                .collect()
        };
        let Some(edges) = resolve(native, "Edge")
            .or_else(part_edges)
            .filter(|ids| ids.iter().all(|id| edge_ids.contains(id)))
            .and_then(|ids| {
                ids.into_iter()
                    .map(|id| cadmpeg_ir::ids::EdgeId::mint(id).ok())
                    .collect::<Option<Vec<_>>>()
            })
        else {
            return;
        };
        *selection = EdgeSelection::Resolved {
            edges,
            native: native.clone(),
        };
    };
    let body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| current(id))
        .collect::<HashSet<_>>();
    let bodies = |selection: &mut BodySelection, owner: &str| {
        let BodySelection::Native(native) = selection else {
            return;
        };
        let Some(property) = properties
            .iter()
            .find(|property| property.id == *native && property.owner.as_str() == owner)
        else {
            return;
        };
        let mut resolved = Vec::new();
        for link in property.links() {
            let Some(link) = link.as_ref() else {
                return;
            };
            let Some(target) = link.object() else {
                return;
            };
            if link.document().is_some()
                || !link.subelements().is_empty()
                || !precedes(owner, target)
            {
                return;
            }
            let Some((_, _, outputs, _)) = features_by_native.get(target) else {
                return;
            };
            if outputs.is_empty() || outputs.iter().any(|body| !body_ids.contains(body.as_str())) {
                return;
            }
            resolved.extend(outputs.iter().cloned());
        }
        let Ok(bodies) = DistinctMembers::try_from(resolved) else {
            return;
        };
        *selection = BodySelection::Resolved {
            bodies,
            native: native.clone(),
        };
    };
    let paths = |path: &mut PathRef| {
        let PathRef::Native(native) = path else {
            return;
        };
        let Some(edges) = resolve(native, "Edge")
            .filter(|ids| ids.iter().all(|id| edge_ids.contains(id)))
            .and_then(|ids| {
                ids.into_iter()
                    .map(|id| cadmpeg_ir::ids::EdgeId::mint(id).ok())
                    .collect::<Option<Vec<_>>>()
            })
        else {
            return;
        };
        *path = PathRef::Edges(edges);
    };
    for feature in &mut ir.model.features {
        let owner = feature.native_ref.clone();
        feature.evaluation.edit(|definition, _| {
            let operation = match definition {
                FeatureDefinition::PostProcess { operation, .. }
                | FeatureDefinition::Operation(operation) => operation,
            };
            match operation {
                FeatureOperation::Shell { removed_faces, .. } => faces(removed_faces),
                FeatureOperation::Draft {
                    faces: selection, ..
                } => faces(selection),
                FeatureOperation::Fillet { groups, .. } => {
                    *groups = groups.clone().map(|mut group| {
                        edges(&mut group.edges);
                        group
                    });
                }
                FeatureOperation::Chamfer { groups, .. } => {
                    *groups = groups.clone().map(|mut group| {
                        edges(&mut group.edges);
                        group
                    });
                }
                FeatureOperation::Sweep {
                    path, orientation, ..
                } => {
                    if let Some(path) = path {
                        paths(path);
                    }
                    if let Some(SweepOrientation::Auxiliary { path, .. }) = orientation {
                        paths(path);
                    }
                }
                FeatureOperation::MirrorShape { source, .. } => {
                    if let Some(owner) = owner.as_deref() {
                        bodies(source, owner);
                    }
                }
                _ => {}
            }
        });
    }
    Ok(())
}

fn index_occurrences(
    occurrences: &[crate::topology_transfer::TopologyOccurrence],
) -> HashMap<(&str, &str, usize), Option<&str>> {
    let mut index = HashMap::new();
    for occurrence in occurrences {
        let key = (
            occurrence.property.as_str(),
            occurrence.indexed_name,
            occurrence.source_index,
        );
        let id = occurrence.topology_id.as_str();
        match index.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(id));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) if *entry.get() != Some(id) => {
                entry.insert(None);
            }
            std::collections::hash_map::Entry::Occupied(_) => {}
        }
    }
    index
}

fn dress_up_edge_selection(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<EdgeSelection>, CodecError> {
    let use_all_edges = if matches!(kind, "PartDesign::Fillet" | "PartDesign::Chamfer") {
        let Some(value) = bool_selector(ctx, properties, "UseAllEdges", false)? else {
            return Ok(None);
        };
        value
    } else {
        false
    };
    if use_all_edges {
        return Ok(Some(EdgeSelection::All));
    }
    Ok(Some(match property(properties, "Base") {
        Some(property) => EdgeSelection::Native(property.id.clone()),
        None => EdgeSelection::Unresolved,
    }))
}

fn scale_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(base) = singular_operand(properties, "Base") else {
        return Ok(None);
    };
    let factor = |name| -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, name)?
            .and_then(cadmpeg_ir::scalar::NonZeroReal::from_finite))
    };
    let Some(uniform) = bool_selector(ctx, properties, "Uniform", true)? else {
        return Ok(None);
    };
    let factors = if uniform {
        let Some(factor) = factor("UniformScale")? else {
            return Ok(None);
        };
        ScaleFactors::Uniform { factor }
    } else {
        let Some(x) = factor("XScale")? else {
            return Ok(None);
        };
        let Some(y) = factor("YScale")? else {
            return Ok(None);
        };
        let Some(z) = factor("ZScale")? else {
            return Ok(None);
        };
        ScaleFactors::PerAxis { factors: [x, y, z] }
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Scale {
            bodies: BodySelection::Native(base.id.clone()),
            center: Some(ScaleCenter::ModelOrigin),
            factors,
        },
    )))
}

fn fillet_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(edges) = dress_up_edge_selection(ctx, kind, properties)? else {
        return Ok(None);
    };
    if matches!(edges, EdgeSelection::Unresolved) {
        return Ok(None);
    }
    let part_values = if kind == "Part::Fillet" {
        part_fillet_edge_values(ctx, properties, entries)?
    } else {
        None
    };
    let radius = if kind == "Part::Fillet" {
        let values = required!(part_values);
        let radius = required!(cadmpeg_ir::scalar::PositiveLength::new(
            required!(values.first()).values[0]
        ));
        required!(values
            .iter()
            .all(|edge| edge.values[0] == radius.get() && edge.values[1] == radius.get())
            .then_some(()));
        radius
    } else {
        required!(cadmpeg_ir::scalar::PositiveLength::from_assigned_real(
            required!(scalar_named(ctx, properties, "Radius",)?)
        ))
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Fillet {
            groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(
                cadmpeg_ir::features::edge_treatments::FilletGroup {
                    edges,
                    radius: RadiusSpec::Constant { radius },
                    tangency_weight: None,
                },
            ),
        },
    )))
}

fn chamfer_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &[EntryRecord],
    program_version: Option<&str>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(edges) = dress_up_edge_selection(ctx, kind, properties)? else {
        return Ok(None);
    };
    if matches!(edges, EdgeSelection::Unresolved) {
        return Ok(None);
    }
    let part_values = if kind == "Part::Chamfer" {
        part_fillet_edge_values(ctx, properties, entries)?
    } else {
        None
    };
    let spec = if kind == "Part::Chamfer" {
        let values = required!(part_values);
        let [first_raw, second_raw] = required!(values.first()).values;
        let first = required!(cadmpeg_ir::scalar::PositiveLength::new(first_raw));
        let second = required!(cadmpeg_ir::scalar::PositiveLength::new(second_raw));
        if !values
            .iter()
            .all(|edge| edge.values[0] == first.get() && edge.values[1] == second.get())
        {
            return Ok(None);
        }
        if first == second {
            ChamferSpec::Distance { distance: first }
        } else {
            ChamferSpec::TwoDistances { first, second }
        }
    } else {
        required!(chamfer_spec(ctx, properties)?)
    };
    let flip_direction = if kind == "PartDesign::Chamfer" {
        required!(bool_selector(ctx, properties, "FlipDirection", false)?)
    } else {
        false
    };
    let legacy_flip = kind == "PartDesign::Chamfer"
        && program_version.is_some_and(|version| version.starts_with('0'))
        && property(properties, "ChamferType")
            .map(|property| scalar_value(ctx, property))
            .transpose()?
            .flatten()
            .is_some_and(|value| value.get() == 1.0 || value.get() == 2.0);
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Chamfer {
            groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(
                cadmpeg_ir::features::edge_treatments::ChamferGroup { edges, spec },
            ),
            flip_direction: if legacy_flip {
                !flip_direction
            } else {
                flip_direction
            },
        },
    )))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PartFilletEdge {
    index: i32,
    values: [f64; 2],
}

fn part_fillet_edge_values(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Option<Vec<PartFilletEdge>>, CodecError> {
    let Some(property) = property(properties, "Edges") else {
        return Ok(None);
    };
    let Some(entry_name) = property.side_entries().first() else {
        return Ok(None);
    };
    let Some(data) = entries
        .iter()
        .find(|entry| entry.name() == *entry_name)
        .map(crate::native::EntryRecord::data)
    else {
        return Ok(None);
    };
    let mut view = View::over_retained(data);
    let Some(count) = view.u32_le() else {
        return Ok(None);
    };
    let count_usize = usize::try_from(count)
        .map_err(|_| CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize")))?;
    if count_usize > MAX_SKETCH_RECORDS {
        return Ok(None);
    }
    if view
        .counted(u64::from(count), fillet_edge_item::LEN)
        .is_none()
    {
        return Ok(None);
    }
    let mut values = ctx.alloc_filled(
        count_usize,
        PartFilletEdge {
            index: 0,
            values: [0.0; 2],
        },
        "freecad fillet edges",
    )?;
    for value in &mut values {
        let Some((index, first, second)) =
            (|| Some((view.i32_le()?, view.f64_le()?, view.f64_le()?)))()
        else {
            return Ok(None);
        };
        *value = PartFilletEdge {
            index,
            values: [first, second],
        };
    }
    Ok(view.is_empty().then_some(values))
}

fn shell_mode(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ShellMode>, CodecError> {
    let absent_default = u64::from(kind == "Part::Offset2D");
    Ok(
        match required!(enumeration_selector(
            ctx,
            properties,
            "Mode",
            absent_default
        )?) {
            0 => Some(ShellMode::Skin),
            1 => Some(ShellMode::Pipe),
            2 if kind != "Part::Offset2D" => Some(ShellMode::BothSides),
            _ => None,
        },
    )
}

fn shell_join(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ShellJoin>, CodecError> {
    Ok(
        match required!(enumeration_selector(ctx, properties, "Join", 0)?) {
            0 => Some(ShellJoin::Arc),
            1 if kind == "PartDesign::Thickness" => Some(ShellJoin::Intersection),
            1 => Some(ShellJoin::Tangent),
            2 => Some(ShellJoin::Intersection),
            _ => None,
        },
    )
}

fn thickness_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(thickness) = scalar_named(ctx, properties, "Value")? else {
        return Ok(None);
    };
    if thickness.get() == 0.0 {
        return Ok(None);
    }
    let source_name = if kind == "Part::Thickness" {
        "Faces"
    } else {
        "Base"
    };
    let Some(selection) = property(properties, source_name) else {
        return Ok(None);
    };
    if selection.links().is_empty() {
        return Ok(None);
    }
    let outward = thickness.get() > 0.0;
    let Some(thickness) = cadmpeg_ir::scalar::PositiveLength::from_assigned_real(thickness.abs())
    else {
        return Ok(None);
    };
    let Some(mode) = shell_mode(ctx, kind, properties)? else {
        return Ok(None);
    };
    let Some(join) = shell_join(ctx, kind, properties)? else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Shell {
            bodies: None,
            removed_faces: cadmpeg_ir::features::selections::FaceSelection::Native(
                selection.id.clone(),
            ),
            thickness: Some(thickness),
            outward: Some(if kind == "Part::Thickness" {
                outward
            } else {
                !bool_property(ctx, properties, "Reversed")?.unwrap_or(false)
            }),
            mode: Some(mode),
            join: Some(join),
            resolve_intersections: Some(
                bool_property(ctx, properties, "Intersection")?.unwrap_or(false),
            ),
            allow_self_intersections: Some(
                bool_property(ctx, properties, "SelfIntersection")?.unwrap_or(false),
            ),
        },
    )))
}

fn offset_shape_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(source) = singular_operand(properties, "Source") else {
        return Ok(None);
    };
    let Some(distance) = scalar_named(ctx, properties, "Value")?
        .and_then(cadmpeg_ir::scalar::NonZeroLength::from_assigned_real)
    else {
        return Ok(None);
    };
    let Some(mode) = shell_mode(ctx, kind, properties)? else {
        return Ok(None);
    };
    if kind == "Part::Offset2D" && mode == ShellMode::BothSides {
        return Ok(None);
    }
    let Some(join) = shell_join(ctx, kind, properties)? else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::OffsetShape {
            source: BodySelection::Native(source.id.clone()),
            distance,
            mode,
            join,
            resolve_intersections: bool_property(ctx, properties, "Intersection")?.unwrap_or(false),
            allow_self_intersections: bool_property(ctx, properties, "SelfIntersection")?
                .unwrap_or(false),
            fill: bool_property(ctx, properties, "Fill")?.unwrap_or(false),
            planar: kind == "Part::Offset2D",
        },
    )))
}

fn derived_shape_definition(
    kind: &str,
    properties: &[&PropertyRecord],
) -> Option<FeatureDefinition> {
    match kind {
        "Part::Compound" | "Part::Compound2" => {
            let Some(links) = property(properties, "Links") else {
                return property(properties, "Shape")
                    .map(|_| FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}));
            };
            if links.links().is_empty() {
                return None;
            }
            Some(FeatureDefinition::Operation(FeatureOperation::Compound {
                members: BodySelection::Native(links.id.clone()),
            }))
        }
        "Part::Refine" | "Part::Reverse" => {
            let source = property(properties, "Source")?;
            if source.links().len() != 1 {
                return None;
            }
            let source = BodySelection::Native(source.id.clone());
            Some(if kind == "Part::Refine" {
                FeatureDefinition::Operation(FeatureOperation::RefineShape { source })
            } else {
                FeatureDefinition::Operation(FeatureOperation::ReverseShape { source })
            })
        }
        _ => None,
    }
}

fn cached_shape_definition(properties: &[&PropertyRecord]) -> Option<FeatureDefinition> {
    property(properties, "Shape")
        .filter(|shape| !shape.side_entries().is_empty())
        .map(|_| FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}))
}

fn ruled_surface_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(first) = property(properties, "Curve1").filter(|property| property.links().len() == 1)
    else {
        return Ok(None);
    };
    let Some(second) =
        property(properties, "Curve2").filter(|property| property.links().len() == 1)
    else {
        return Ok(None);
    };
    let orientation = match integer_property(ctx, properties, "Orientation")?.unwrap_or(0) {
        0 => RuledCurveOrientation::Automatic,
        1 => RuledCurveOrientation::Forward,
        2 => RuledCurveOrientation::Reversed,
        _ => return Ok(None),
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::RuledBetweenCurves {
            first: PathRef::Native(first.id.clone()),
            second: PathRef::Native(second.id.clone()),
            orientation,
        },
    )))
}

fn section_shape_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(base) = property(properties, "Base").filter(|property| property.links().len() == 1)
    else {
        return Ok(None);
    };
    let Some(tool) = property(properties, "Tool").filter(|property| property.links().len() == 1)
    else {
        return Ok(None);
    };
    let base = BodySelection::Native(base.id.clone());
    let tool = BodySelection::Native(tool.id.clone());
    cadmpeg_ir::features::SectionOperands::new(base, tool)
        .ok()
        .map(|operands| -> Result<_, CodecError> {
            Ok(FeatureDefinition::Operation(
                FeatureOperation::SectionShape {
                    operands,
                    approximate: Some(
                        bool_property(ctx, properties, "Approximation")?.unwrap_or(false),
                    ),
                },
            ))
        })
        .transpose()
}

fn mirror_shape_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(source) = property(properties, "Source") else {
        return Ok(None);
    };
    if source.links().len() != 1 {
        return Ok(None);
    }
    let Some(origin) = vector_property(ctx, properties, "Base")? else {
        return Ok(None);
    };
    let plane_reference = property(properties, "MirrorPlane").filter(|property| {
        property
            .links()
            .iter()
            .any(|link| nonempty_link(link.as_ref()))
    });
    let Some(plane_normal) = vector_property(ctx, properties, "Normal")?
        .and_then(|normal| cadmpeg_ir::units::UnitVector3::normalized(normal.get()))
    else {
        return Ok(None);
    };
    let plane_reference = plane_reference.map(|property| {
        cadmpeg_ir::features::selections::FaceSelection::Native(property.id.clone())
    });
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::MirrorShape {
            source: BodySelection::Native(source.id.clone()),
            plane_origin: origin.as_point(),
            plane_normal,
            plane_reference,
        },
    )))
}

fn project_on_surface_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(sources) = property(properties, "Projection") else {
        return Ok(None);
    };
    if sources.links().is_empty() {
        return Ok(None);
    }
    let Some(support) = property(properties, "SupportFace") else {
        return Ok(None);
    };
    if support.links().len() != 1 {
        return Ok(None);
    }
    let Some(mode_selector) = enumeration_selector(ctx, properties, "Mode", 0)? else {
        return Ok(None);
    };
    let mode = match mode_selector {
        0 => SurfaceProjectionMode::All,
        1 => SurfaceProjectionMode::Faces,
        2 => SurfaceProjectionMode::Edges,
        _ => return Ok(None),
    };
    let height = if property(properties, "Height").is_some() {
        let Some(value) = scalar_named(ctx, properties, "Height")?
            .and_then(cadmpeg_ir::scalar::NonNegativeLength::from_finite_assigned_real)
        else {
            return Ok(None);
        };
        value
    } else {
        cadmpeg_ir::scalar::NonNegativeLength::ZERO
    };
    let offset = if property(properties, "Offset").is_some() {
        let Some(value) = scalar_named(ctx, properties, "Offset")? else {
            return Ok(None);
        };
        Length::from_assigned_real(value)
    } else {
        Length::ZERO
    };
    let Some(direction) = vector_property(ctx, properties, "Direction")?
        .and_then(|value| cadmpeg_ir::units::UnitVector3::normalized(value.get()))
    else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::ProjectOnSurface {
            sources: PathRef::Native(sources.id.clone()),
            support_face: cadmpeg_ir::features::selections::FaceSelection::Native(
                support.id.clone(),
            ),
            direction,
            mode,
            height,
            offset,
        },
    )))
}

fn draft_definition(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(faces) = property(properties, "Base") else {
        return Ok(None);
    };
    let Some(neutral_plane) = property(properties, "NeutralPlane") else {
        return Ok(None);
    };
    let plane_normal = plane_reference(properties, "NeutralPlane", objects, properties_by_owner)
        .map(|(_, normal)| normal);
    let pull_direction = if property(properties, "PullDirection").is_some_and(|property| {
        property
            .links()
            .iter()
            .any(|link| nonempty_link(link.as_ref()))
    }) {
        axis_reference(
            ctx,
            properties,
            "PullDirection",
            objects,
            properties_by_owner,
        )?
        .map(|(_, direction)| direction)
    } else {
        plane_normal
    };
    let reversed = bool_property(ctx, properties, "Reversed")?.unwrap_or(false);
    let Some(angle) = scalar_named(ctx, properties, "Angle")? else {
        return Ok(None);
    };
    let Some(angle) = cadmpeg_ir::scalar::SlopeAngle::new(
        if reversed { -angle.get() } else { angle.get() }.to_radians(),
    ) else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Draft {
            faces: cadmpeg_ir::features::selections::FaceSelection::Native(faces.id.clone()),
            anchor: cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane {
                plane: cadmpeg_ir::features::selections::FaceSelection::Native(
                    neutral_plane.id.clone(),
                ),
                pull: pull_direction.map(|direction| {
                    cadmpeg_ir::features::direct_edit::DraftPull::new(
                        cadmpeg_ir::features::geometry::FeatureDirection3::from(direction),
                        None,
                    )
                }),
            },
            angle: Some(angle),
            outward: Some(reversed),
            second_side: None,
        },
    )))
}

fn chamfer_spec(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ChamferSpec>, CodecError> {
    let mode = required!(property(properties, "ChamferType")
        .map(|property| -> Result<_, CodecError> {
            Ok(
                scalar_value(ctx, property)?.and_then(|value| match value.get() {
                    value if value > -1.0 && value < 1.0 => Some(0),
                    value if (1.0..2.0).contains(&value) => Some(1),
                    value if (2.0..3.0).contains(&value) => Some(2),
                    _ => None,
                }),
            )
        })
        .transpose()?
        .unwrap_or(Some(0)));
    let first = property(properties, "Size")
        .map(|property| scalar_value(ctx, property))
        .transpose()?
        .flatten()
        .and_then(cadmpeg_ir::scalar::PositiveLength::from_assigned_real);
    Ok(match (mode, first) {
        (0, Some(distance)) => Some(ChamferSpec::Distance { distance }),
        (1, Some(first)) => property(properties, "Size2")
            .map(|property| scalar_value(ctx, property))
            .transpose()?
            .flatten()
            .and_then(cadmpeg_ir::scalar::PositiveLength::from_assigned_real)
            .map(|second| ChamferSpec::TwoDistances { first, second }),
        (2, Some(distance)) => property(properties, "Angle")
            .map(|property| scalar_value(ctx, property))
            .transpose()?
            .flatten()
            .filter(|angle| angle.get() > 0.0 && angle.get() < 180.0)
            .and_then(|angle| {
                Some(ChamferSpec::DistanceAngle {
                    distance,
                    angle: cadmpeg_ir::scalar::InteriorAngle::new(angle.get().to_radians())?,
                })
            }),
        _ => None,
    })
}

fn property<'a>(properties: &'a [&PropertyRecord], name: &str) -> Option<&'a PropertyRecord> {
    properties
        .iter()
        .copied()
        .find(|property| property.name == name)
}

fn nonempty_link(link: Option<&crate::native::LinkTarget>) -> bool {
    link.is_some_and(|link| {
        link.document().is_some() || link.object().is_some_and(|object| !object.is_empty())
    })
}

fn singular_operand<'a>(
    properties: &'a [&PropertyRecord],
    name: &str,
) -> Option<&'a PropertyRecord> {
    let property = property(properties, name)?;
    let [Some(link)] = property.links() else {
        return None;
    };
    link.object().map(|_| property)
}

fn is_vector_property_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyVector"
            | "App::PropertyVectorDistance"
            | "App::PropertyPosition"
            | "App::PropertyDirection"
    )
}

fn scalar_value_tag(type_name: &str) -> Option<&'static str> {
    match type_name {
        "App::PropertyBool" => Some("Bool"),
        "App::PropertyEnumeration"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent" => Some("Integer"),
        "App::PropertyFloat"
        | "App::PropertyFloatConstraint"
        | "App::PropertyPrecision"
        | "App::PropertyAcceleration"
        | "App::PropertyAmountOfSubstance"
        | "App::PropertyAngle"
        | "App::PropertyArea"
        | "App::PropertyCompressiveStrength"
        | "App::PropertyCurrentDensity"
        | "App::PropertyDensity"
        | "App::PropertyDissipationRate"
        | "App::PropertyDistance"
        | "App::PropertyDynamicViscosity"
        | "App::PropertyElectricalCapacitance"
        | "App::PropertyElectricalConductance"
        | "App::PropertyElectricalConductivity"
        | "App::PropertyElectricalInductance"
        | "App::PropertyElectricalResistance"
        | "App::PropertyElectricCharge"
        | "App::PropertySurfaceChargeDensity"
        | "App::PropertyVolumeChargeDensity"
        | "App::PropertyElectricCurrent"
        | "App::PropertyElectricPotential"
        | "App::PropertyElectromagneticPotential"
        | "App::PropertyFrequency"
        | "App::PropertyForce"
        | "App::PropertyHeatFlux"
        | "App::PropertyInverseArea"
        | "App::PropertyInverseLength"
        | "App::PropertyInverseVolume"
        | "App::PropertyKinematicViscosity"
        | "App::PropertyLength"
        | "App::PropertyLuminousIntensity"
        | "App::PropertyMagneticFieldStrength"
        | "App::PropertyMagneticFlux"
        | "App::PropertyMagneticFluxDensity"
        | "App::PropertyMagnetization"
        | "App::PropertyMass"
        | "App::PropertyMoment"
        | "App::PropertyPressure"
        | "App::PropertyPower"
        | "App::PropertyQuantity"
        | "App::PropertyQuantityConstraint"
        | "App::PropertyShearModulus"
        | "App::PropertySpecificEnergy"
        | "App::PropertySpecificHeat"
        | "App::PropertySpeed"
        | "App::PropertyStiffness"
        | "App::PropertyStiffnessDensity"
        | "App::PropertyStress"
        | "App::PropertyTemperature"
        | "App::PropertyThermalConductivity"
        | "App::PropertyThermalExpansionCoefficient"
        | "App::PropertyThermalTransferCoefficient"
        | "App::PropertyTime"
        | "App::PropertyUltimateTensileStrength"
        | "App::PropertyVacuumPermittivity"
        | "App::PropertyVelocity"
        | "App::PropertyVolume"
        | "App::PropertyVolumeFlowRate"
        | "App::PropertyVolumetricThermalExpansionCoefficient"
        | "App::PropertyWork"
        | "App::PropertyYieldStrength"
        | "App::PropertyYoungsModulus" => Some("Float"),
        _ => None,
    }
}

fn text_value_tag(type_name: &str) -> Option<&'static str> {
    scalar_value_tag(type_name).or(match type_name {
        "App::PropertyBoolList" => Some("BoolList"),
        "App::PropertyFile"
        | "App::PropertyFont"
        | "App::PropertyPersistentObject"
        | "App::PropertyString" => Some("String"),
        "App::PropertyFileIncluded" => Some("FileIncluded"),
        "App::PropertyPath" => Some("Path"),
        "App::PropertyUUID" => Some("Uuid"),
        _ => None,
    })
}

fn scalar_value(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<FiniteReal>, CodecError> {
    let tag = required!(scalar_value_tag(&property.type_name));
    if tag == "Bool" {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        tag,
        "value",
        str::parse::<f64>
    )?)
    .ok());
    Ok(FiniteReal::new(value))
}

fn scalar_text<T>(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    use_value: impl FnOnce(&str) -> T,
) -> Result<Option<T>, CodecError> {
    let tag = required!(text_value_tag(&property.type_name));
    direct_root_value(ctx, property, tag, "value", use_value)
}

fn direct_root_value<T>(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    expected_tag: &str,
    attribute: &str,
    use_value: impl FnOnce(&str) -> T,
) -> Result<Option<T>, CodecError> {
    Ok(required!(direct_root(
        ctx,
        property,
        expected_tag,
        |root| { root.attribute(attribute).map(use_value) }
    )?))
}

fn direct_root<T>(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    expected_tag: &str,
    use_root: impl FnOnce(roxmltree::Node<'_, '_>) -> T,
) -> Result<Option<T>, CodecError> {
    let document = match ctx.parse_xml(property.xml.text(), "FreeCAD direct property XML tree") {
        Ok(tree) => tree,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let mut roots = document
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.has_tag_name(expected_tag));
    let root = required!(roots.next());
    if roots.next().is_some()
        || document
            .descendants()
            .filter(|node| node.has_tag_name(expected_tag))
            .count()
            != 1
    {
        return Ok(None);
    }
    Ok(Some(use_root(root)))
}

fn native_parameters(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<BTreeMap<NonBlankString, String>, CodecError> {
    let mut parameters = BTreeMap::new();
    for property in properties {
        let Some(value) = scalar_text(ctx, property, str::to_owned)? else {
            continue;
        };
        let Some(name) = NonBlankString::new(property.name.clone()) else {
            continue;
        };
        parameters.insert(name, value);
    }
    Ok(parameters)
}

fn native_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<FeatureDefinition, CodecError> {
    Ok(FeatureDefinition::Operation(FeatureOperation::Native {
        kind: kind.to_owned().into(),
        parameters: native_parameters(ctx, properties)?,
    }))
}

fn primitive_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let length = |name: &str| -> Result<_, CodecError> {
        Ok(property(properties, name)
            .map(|property| scalar_value(ctx, property))
            .transpose()?
            .flatten()
            .map(Length::from_assigned_real))
    };
    let angle = |name: &str| -> Result<_, CodecError> {
        Ok(property(properties, name)
            .map(|property| scalar_value(ctx, property))
            .transpose()?
            .flatten()
            .and_then(|value| cadmpeg_ir::scalar::Angle::new(value.get().to_radians())))
    };
    let solid = if kind.ends_with("Box") {
        PrimitiveSolidKind::Box {
            length: required!(length("Length")?),
            width: required!(length("Width")?),
            height: required!(length("Height")?),
        }
    } else if kind.ends_with("Cylinder") {
        PrimitiveSolidKind::Cylinder {
            radius: required!(length("Radius")?),
            height: required!(length("Height")?),
            angle: required!(angle("Angle")?),
        }
    } else if kind.ends_with("Cone") {
        let radius1 = required!(length("Radius1")?);
        let radius2 = required!(length("Radius2")?);
        PrimitiveSolidKind::Cone {
            radius1,
            radius2,
            height: required!(length("Height")?),
            angle: required!(angle("Angle")?),
        }
    } else if kind.ends_with("Sphere") {
        PrimitiveSolidKind::Sphere {
            radius: required!(length("Radius")?),
            latitude1: required!(angle("Angle1")?),
            latitude2: required!(angle("Angle2")?),
            longitude: required!(angle("Angle3")?),
        }
    } else if kind.ends_with("Ellipsoid") {
        let x_radius = required!(length("Radius2")?);
        let y_radius = required!(length("Radius3")?);
        PrimitiveSolidKind::Ellipsoid {
            x_radius,
            y_radius: if y_radius.get() == 0.0 {
                x_radius
            } else {
                y_radius
            },
            z_radius: required!(length("Radius1")?),
            latitude1: required!(angle("Angle1")?),
            latitude2: required!(angle("Angle2")?),
            longitude: required!(angle("Angle3")?),
        }
    } else if kind.ends_with("Torus") {
        PrimitiveSolidKind::Torus {
            major_radius: required!(length("Radius1")?),
            minor_radius: required!(length("Radius2")?),
            latitude1: required!(angle("Angle1")?),
            latitude2: required!(angle("Angle2")?),
            longitude: required!(angle("Angle3")?),
        }
    } else if kind.ends_with("Prism") {
        PrimitiveSolidKind::Prism {
            sides: required!(u32::try_from(required!(integer_property(
                ctx, properties, "Polygon"
            )?))
            .ok()),
            circumradius: required!(length("Circumradius")?),
            height: required!(length("Height")?),
        }
    } else if kind.ends_with("Wedge") {
        PrimitiveSolidKind::Wedge {
            xmin: required!(length("Xmin")?),
            ymin: required!(length("Ymin")?),
            zmin: required!(length("Zmin")?),
            x2min: required!(length("X2min")?),
            z2min: required!(length("Z2min")?),
            xmax: required!(length("Xmax")?),
            ymax: required!(length("Ymax")?),
            zmax: required!(length("Zmax")?),
            x2max: required!(length("X2max")?),
            z2max: required!(length("Z2max")?),
        }
    } else {
        return Ok(None);
    };
    let op = if kind.contains("Subtractive") {
        BooleanOp::Cut
    } else if kind.contains("Additive") {
        BooleanOp::Join
    } else {
        BooleanOp::NewBody
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Primitive {
            solid: required!(PrimitiveSolid::new(solid).ok()),
            placement: None,
            op,
        },
    )))
}

fn datum_definition(kind: &str, properties: &[&PropertyRecord]) -> Option<FeatureDefinition> {
    let (origin, z_axis, x_axis, y_axis) = placement_frame(properties)?;
    Some(match kind {
        "PartDesign::Plane" => FeatureDefinition::Operation(FeatureOperation::DatumPlane {
            frame: cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
                origin, z_axis, x_axis,
            )?,
        }),
        "PartDesign::Line" => FeatureDefinition::Operation(FeatureOperation::datum_axis(
            cadmpeg_ir::features::geometry::FinitePoint3::new(origin)?,
            cadmpeg_ir::features::geometry::FeatureDirection3::new(z_axis)?,
        )),
        "PartDesign::Point" => FeatureDefinition::Operation(FeatureOperation::DatumPoint {
            position: cadmpeg_ir::features::geometry::FinitePoint3::new(origin)?,
            construction: None,
        }),
        "PartDesign::CoordinateSystem" => {
            FeatureDefinition::Operation(FeatureOperation::DatumCoordinateSystem {
                frame: cadmpeg_ir::features::geometry::FeatureCoordinateFrame::new(
                    origin, x_axis, y_axis, z_axis,
                )?,
            })
        }
        _ => return None,
    })
}

fn boolean_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let op = if kind == "PartDesign::Boolean" {
        let Some(selector) = enumeration_selector(ctx, properties, "Type", 0)? else {
            return Ok(None);
        };
        match selector {
            0 => cadmpeg_ir::features::operation_settings::BooleanKind::Join,
            1 => cadmpeg_ir::features::operation_settings::BooleanKind::Cut,
            2 => cadmpeg_ir::features::operation_settings::BooleanKind::Intersect,
            _ => return Ok(None),
        }
    } else if kind.ends_with("Cut") {
        cadmpeg_ir::features::operation_settings::BooleanKind::Cut
    } else if kind.ends_with("Common") || kind.ends_with("MultiCommon") {
        cadmpeg_ir::features::operation_settings::BooleanKind::Intersect
    } else if kind.ends_with("Fuse") || kind.ends_with("MultiFuse") {
        cadmpeg_ir::features::operation_settings::BooleanKind::Join
    } else {
        return Ok(None);
    };
    let (target, tools) = if kind == "PartDesign::Boolean" {
        let Some(group) = property(properties, "Group") else {
            return Ok(None);
        };
        if group.links().is_empty() {
            return Ok(None);
        }
        if property(properties, "BaseFeature").is_some_and(|property| {
            property
                .links()
                .iter()
                .any(|link| nonempty_link(link.as_ref()))
        }) {
            let Some(base) = singular_operand(properties, "BaseFeature") else {
                return Ok(None);
            };
            (
                BodySelection::Native(base.id.clone()),
                BodySelection::Native(group.id.clone()),
            )
        } else {
            let last = group.links().len() - 1;
            (
                BodySelection::Native(format!("{}:link:{last}", group.id)),
                BodySelection::Native(format!("{}:links:0..{last}", group.id)),
            )
        }
    } else if property(properties, "Base").is_some() || property(properties, "Tool").is_some() {
        let Some(base) = singular_operand(properties, "Base") else {
            return Ok(None);
        };
        let Some(tool) = singular_operand(properties, "Tool") else {
            return Ok(None);
        };
        (
            BodySelection::Native(base.id.clone()),
            BodySelection::Native(tool.id.clone()),
        )
    } else {
        let Some(shapes) = property(properties, "Shapes") else {
            return Ok(None);
        };
        if shapes.links().len() < 2 {
            return Ok(None);
        }
        (
            BodySelection::Native(format!("{}:link:0", shapes.id)),
            BodySelection::Native(format!("{}:links:1..{}", shapes.id, shapes.links().len())),
        )
    };
    let Some(operands) = cadmpeg_ir::features::CombineOperands::new(target, tools).ok() else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Combine {
            operands,
            op,
            keep_tools: false,

            destination: cadmpeg_ir::features::operation_settings::CombineDestination::default(),
        },
    )))
}

fn loft_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let profiles = linked_planar_profiles(owner, properties, sketches, profile_dependencies)
        .into_iter()
        .map(ProfileRef::Planar)
        .collect::<Vec<_>>();
    if profiles.len() < 2 {
        return Ok(None);
    }
    let max_degree = if property(properties, "MaxDegree").is_some() {
        let Some(value) = integer_property(ctx, properties, "MaxDegree")?
            .and_then(|value| u32::try_from(value).ok())
            .and_then(std::num::NonZeroU32::new)
        else {
            return Ok(None);
        };
        Some(value)
    } else {
        None
    };
    let part_design = kind.starts_with("PartDesign::");
    let Some(closed) = bool_selector(ctx, properties, "Closed", false)? else {
        return Ok(None);
    };
    let solid = if part_design {
        true
    } else {
        let Some(value) = bool_selector(ctx, properties, "Solid", true)? else {
            return Ok(None);
        };
        value
    };
    let Some(ruled) = bool_selector(ctx, properties, "Ruled", false)? else {
        return Ok(None);
    };
    let linearize = if part_design {
        false
    } else {
        let Some(value) = bool_selector(ctx, properties, "Linearize", false)? else {
            return Ok(None);
        };
        value
    };
    let allow_multi_profile_faces = if part_design {
        let Some(value) = bool_selector(ctx, properties, "AllowMultiFace", false)? else {
            return Ok(None);
        };
        Some(value)
    } else {
        None
    };
    let mut sections = Vec::new();
    sections.extend(
        profiles
            .into_iter()
            .map(cadmpeg_ir::features::profiles::LoftSection::Profile),
    );
    Ok(Some(FeatureDefinition::Operation(FeatureOperation::Loft {
        sections,
        guidance: cadmpeg_ir::features::LoftGuidance::Guides(Vec::new()),
        op: operation_boolean(kind),
        closed,
        solid,
        ruled,
        linearize,
        max_degree,
        allow_multi_profile_faces,
    })))
}

fn sweep_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let mut profiles = linked_planar_profiles(owner, properties, sketches, profile_dependencies)
        .into_iter()
        .map(ProfileRef::Planar)
        .collect::<Vec<_>>();
    profiles.dedup();
    if profiles.is_empty() {
        return Ok(None);
    }
    let profile = profiles.remove(0);
    let Some(path_property) = property(properties, "Spine")
        .or_else(|| property(properties, "Path"))
        .filter(|property| singular_operand(properties, &property.name).is_some())
    else {
        return Ok(None);
    };
    let part_design = kind.starts_with("PartDesign::");
    let solid = if part_design {
        true
    } else {
        let Some(value) = bool_selector(ctx, properties, "Solid", true)? else {
            return Ok(None);
        };
        value
    };
    let path_tangent = if part_design {
        let Some(value) = bool_selector(ctx, properties, "SpineTangent", false)? else {
            return Ok(None);
        };
        value
    } else {
        false
    };
    let auxiliary_spine_tangent = if part_design {
        let Some(value) = bool_selector(ctx, properties, "AuxiliarySpineTangent", false)? else {
            return Ok(None);
        };
        value
    } else {
        false
    };
    let auxiliary_curvilinear = if part_design {
        let Some(value) = bool_selector(ctx, properties, "AuxiliaryCurvilinear", true)? else {
            return Ok(None);
        };
        value
    } else {
        true
    };
    let transition = match integer_property(ctx, properties, "Transition")?
        .unwrap_or(u64::from(kind == "Part::Sweep"))
    {
        0 => SweepTransition::Transformed,
        1 => SweepTransition::RightCorner,
        2 => SweepTransition::RoundCorner,
        _ => return Ok(None),
    };
    let orientation = if kind == "Part::Sweep" {
        let Some(frenet) = bool_selector(ctx, properties, "Frenet", true)? else {
            return Ok(None);
        };
        if frenet {
            SweepOrientation::Frenet {}
        } else {
            SweepOrientation::CorrectedFrenet {}
        }
    } else {
        match integer_property(ctx, properties, "Mode")?.unwrap_or(0) {
            0 => SweepOrientation::CorrectedFrenet {},
            1 => SweepOrientation::Fixed {},
            2 => SweepOrientation::Frenet {},
            3 => {
                let Some(auxiliary) = singular_operand(properties, "AuxiliarySpine") else {
                    return Ok(None);
                };
                SweepOrientation::Auxiliary {
                    path: PathRef::Native(auxiliary.id.clone()),
                    tangent: auxiliary_spine_tangent,
                    curvilinear: auxiliary_curvilinear,
                }
            }
            4 => SweepOrientation::Binormal {
                direction: match vector_property(ctx, properties, "Binormal")?
                    .and_then(|value| cadmpeg_ir::units::UnitVector3::normalized(value.get()))
                {
                    Some(direction) => direction,
                    None => return Ok(None),
                },
            },
            _ => return Ok(None),
        }
    };
    let transformation = if kind == "Part::Sweep" {
        SweepTransformation::Constant
    } else {
        match integer_property(ctx, properties, "Transformation")?.unwrap_or(0) {
            0 => SweepTransformation::Constant,
            1 => SweepTransformation::MultiSection,
            2 => SweepTransformation::Linear,
            3 => SweepTransformation::SShape,
            4 => SweepTransformation::Interpolation,
            _ => return Ok(None),
        }
    };
    let linearize = if kind == "Part::Sweep" {
        let Some(value) = bool_selector(ctx, properties, "Linearize", false)? else {
            return Ok(None);
        };
        value
    } else {
        false
    };
    let allow_multi_profile_faces = if part_design {
        let Some(value) = bool_selector(ctx, properties, "AllowMultiFace", false)? else {
            return Ok(None);
        };
        Some(value)
    } else {
        None
    };
    let ProfileRef::Planar(primary) = profile else {
        return Ok(None);
    };
    let shape = if solid {
        let Some(op) = operation_boolean(kind).try_into().ok() else {
            return Ok(None);
        };
        let mut sections: Vec<cadmpeg_ir::features::sweeps::SweepSection> = Vec::new();
        for profile in profiles {
            let ProfileRef::Planar(planar) = profile else {
                return Ok(None);
            };
            sections.push(cadmpeg_ir::features::sweeps::SweepSection::Profile(planar));
        }
        cadmpeg_ir::features::sweeps::SweepShape::Solid {
            op,
            section: cadmpeg_ir::features::sweeps::SweepSection::Profile(primary),
            sections,
        }
    } else {
        let mut sections: Vec<cadmpeg_ir::features::sweeps::SheetSweepSection> = Vec::new();
        for profile in profiles {
            let ProfileRef::Planar(planar) = profile else {
                return Ok(None);
            };
            sections.push(cadmpeg_ir::features::sweeps::SweepSection::Profile(planar));
        }
        cadmpeg_ir::features::sweeps::SweepShape::Surface {
            section: cadmpeg_ir::features::sweeps::SweepSection::Profile(primary),
            sections,
        }
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Sweep {
            shape,
            path: Some(PathRef::Native(path_property.id.clone())),
            orientation: Some(orientation),
            transition: Some(transition),
            transformation: Some(transformation),
            path_tangent,
            linearize,
            twist: None,
            path_extent: None,
            guide_rail: None,
            taper: None,
            scale: None,
            allow_multi_profile_faces,
        },
    )))
}

fn linked_planar_profiles(
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Vec<PlanarProfileRef> {
    let mut profiles = Vec::new();
    for property in property(properties, "Profile")
        .into_iter()
        .chain(property(properties, "Sections"))
    {
        for link in property.links().iter().flatten() {
            if link.document().is_some() {
                profiles.push(PlanarProfileRef::Native(property.id.clone()));
                continue;
            }
            let Some(object) = link.object() else {
                continue;
            };
            let profile = match (
                sketches.get(object),
                profile_dependencies.get(&(owner, object)),
            ) {
                (Some(sketch), _) => PlanarProfileRef::Sketch(sketch.clone()),
                (None, Some(feature)) => PlanarProfileRef::Feature(feature.clone()),
                (None, None) => PlanarProfileRef::Native(object.to_owned()),
            };
            profiles.push(profile);
        }
    }
    profiles
}

fn hole_definition(
    ctx: &DecodeContext<'_>,
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
    references: DesignReferenceGraph<'_>,
    program_version: Option<&str>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let profile = profile_ref(owner, properties, sketches, profile_dependencies);
    let (designation_label, class_label, fit_label) = if enumeration_selector(
        ctx,
        properties,
        "ThreadType",
        0,
    )?
    .is_some_and(|value| value != 0)
    {
        let designation = enumeration_label(ctx, properties, "ThreadSize")?;
        match bool_selector(ctx, properties, "Threaded", false)? {
            Some(true) => (
                designation,
                enumeration_label(ctx, properties, "ThreadClass")?,
                None,
            ),
            Some(false) => (
                designation,
                None,
                enumeration_label(ctx, properties, "ThreadFit")?,
            ),
            None => (designation, None, None),
        }
    } else {
        (None, None, None)
    };
    let ProfileRef::Planar(planar_profile) = profile else {
        return Ok(None);
    };
    if matches!(&planar_profile, PlanarProfileRef::Unresolved(_)) {
        return Ok(None);
    }
    let filter_bits = required!(integer_selector(ctx, properties, "BaseProfileType", 6)?);
    let profile_filter = match filter_bits & 7 {
        1 => HoleProfileFilter::Points,
        2 => HoleProfileFilter::Circles,
        3 => HoleProfileFilter::PointsAndCircles,
        4 => HoleProfileFilter::Arcs,
        5 => HoleProfileFilter::PointsAndArcs,
        6 => HoleProfileFilter::CirclesAndArcs,
        7 => HoleProfileFilter::All,
        _ => return Ok(None),
    };
    let positive = |name| -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, name)?.and_then(PositiveReal::from_finite))
    };
    let diameter = required!(positive("Diameter")?);
    let cut_angle = || -> Result<_, CodecError> {
        Ok(positive("HoleCutCountersinkAngle")?
            .filter(|value| value.get() < 180.0)
            .and_then(|value| cadmpeg_ir::scalar::InteriorAngle::new(value.get().to_radians())))
    };
    let legacy_cut_types = program_version
        .and_then(freecad_program_version)
        .is_some_and(|version| version < (0, 21));
    let kind = match required!(enumeration_selector(ctx, properties, "HoleCutType", 0)?) {
        0 => HoleKind::Simple,
        1 => HoleKind::Counterbore {
            diameter: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDiameter")?
            )),
            depth: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDepth",)?
            )),
        },
        2 => HoleKind::Countersink {
            diameter: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDiameter")?
            )),
            angle: required!(cut_angle()?),
        },
        3 if !legacy_cut_types => HoleKind::Counterdrill {
            diameters: required!(cadmpeg_ir::features::holes::CounterdrillDiameters::new(
                cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                    positive("HoleCutDiameter",)?
                )),
                None,
            )
            .ok()),

            depth: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDepth",)?
            )),
            angle: required!(cut_angle()?),
        },
        3 | 5 if legacy_cut_types => HoleKind::Counterbore {
            diameter: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDiameter")?
            )),
            depth: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDepth",)?
            )),
        },
        4 if legacy_cut_types => HoleKind::Countersink {
            diameter: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("HoleCutDiameter")?
            )),
            angle: required!(cut_angle()?),
        },
        _ => return Ok(None),
    };
    let extent = match required!(enumeration_selector(ctx, properties, "DepthType", 0)?) {
        0 => LinearTermination::Blind {
            length: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                positive("Depth",)?
            ))
            .into(),
        },
        1 => LinearTermination::ThroughAll {},
        _ => return Ok(None),
    };
    let bottom = match required!(enumeration_selector(ctx, properties, "DrillPoint", 1)?) {
        0 => HoleBottom::Flat,
        1 => HoleBottom::Angled {
            included_angle: required!(cadmpeg_ir::scalar::InteriorAngle::new(
                required!(positive("DrillPointAngle")?).get().to_radians(),
            )),
            depth_to_tip: required!(bool_selector(ctx, properties, "DrillForDepth", false)?),
        },
        _ => return Ok(None),
    };
    let tapered = required!(bool_selector(ctx, properties, "Tapered", false)?);
    let taper_angle = tapered
        .then(|| -> Result<_, CodecError> {
            Ok(positive("TaperedAngle")?
                .filter(|value| value.get() < 180.0)
                .and_then(|value| cadmpeg_ir::scalar::InteriorAngle::new(value.get().to_radians())))
        })
        .transpose()?
        .flatten();
    if tapered && taper_angle.is_none() {
        return Ok(None);
    }
    let thread_type = required!(enumeration_selector(ctx, properties, "ThreadType", 0)?);
    let specification = if thread_type == 0 {
        None
    } else {
        let threaded = required!(bool_selector(ctx, properties, "Threaded", false)?);
        let standard = required!(cadmpeg_core::text::NonBlankString::new(required!(
            thread_standard(thread_type)
        )));
        let designation = designation_label;
        let modeled = if property(properties, "ModelThread").is_some() {
            required!(bool_selector(ctx, properties, "ModelThread", false)?)
        } else {
            required!(bool_selector(ctx, properties, "ModelActualThread", false)?)
        };
        let cosmetic = required!(bool_selector(ctx, properties, "CosmeticThread", false)?);
        let hand = match required!(enumeration_selector(ctx, properties, "ThreadDirection", 0)?) {
            0 => ThreadHand::Right,
            1 => ThreadHand::Left,
            _ => return Ok(None),
        };
        let depth = match required!(enumeration_selector(ctx, properties, "ThreadDepthType", 0)?) {
            0 => HoleThreadDepth::HoleDepth,
            1 => HoleThreadDepth::Blind {
                depth: cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(required!(
                    positive("ThreadDepth")?
                )),
            },
            2 => HoleThreadDepth::TappedStandard,
            _ => return Ok(None),
        };
        let clearance = if required!(bool_selector(
            ctx,
            properties,
            "UseCustomThreadClearance",
            false
        )?) {
            Some(Length::from_assigned_real(required!(scalar_named(
                ctx,
                properties,
                "CustomThreadClearance",
            )?)))
        } else {
            None
        };
        Some(Box::new(if threaded {
            HoleSpecification::Threaded {
                standard,
                designation,
                class: class_label,
                modeled,
                cosmetic,
                pitch: positive("ThreadPitch")?
                    .map(cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real),
                major_diameter: positive("ThreadDiameter")?
                    .map(cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real),
                hand,
                depth,
                clearance,
            }
        } else {
            HoleSpecification::Clearance {
                standard,
                designation,
                fit: fit_label,
                modeled,
                cosmetic,
                hand,
                depth,
                clearance,
            }
        }))
    };
    // A hole drills against its profile's normal, into the support; `Reversed`
    // drills along the normal.
    let reversed = required!(bool_selector(ctx, properties, "Reversed", false)?);
    let direction = axis_reference(
        ctx,
        properties,
        "Profile",
        references.objects,
        references.properties_by_owner,
    )?
    .map(|(_, direction)| {
        let normal = cadmpeg_ir::features::geometry::FeatureDirection3::from(direction);
        if reversed {
            normal
        } else {
            normal.reversed()
        }
    });
    Ok(Some(FeatureDefinition::Operation(FeatureOperation::Hole {
        profile: Some(planar_profile),
        profile_filter: Some(profile_filter),
        face: None,
        direction,
        placements: None,
        shape: required!(cadmpeg_ir::features::holes::HoleShape::new(
            HoleConstruction::Form {
                kind,
                specification,
            },
            None,
            Some(cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(diameter)),
        )
        .ok()),

        extent: Some(extent),
        bottom: Some(bottom),
        taper_angle,
        allow_multi_profile_faces: Some(required!(bool_selector(
            ctx,
            properties,
            "AllowMultiFace",
            false
        )?)),
    })))
}

fn freecad_program_version(value: &str) -> Option<(u64, u64)> {
    value
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .filter(|part| part.contains('.'))
        .find_map(|part| {
            let mut components = part.split('.');
            Some((
                components.next()?.parse().ok()?,
                components.next()?.parse().ok()?,
            ))
        })
}

fn thread_standard(value: u64) -> Option<&'static str> {
    [
        "None",
        "ISO metric",
        "ISO metric fine",
        "UNC",
        "UNF",
        "UNEF",
        "NPT",
        "BSP",
        "BSW",
        "BSF",
        "ISO tyre",
    ]
    .get(usize::try_from(value).ok()?)
    .copied()
}

fn helical_sweep_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    profile_dependencies: &HashMap<(&str, &str), FeatureId>,
    references: DesignReferenceGraph<'_>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some((law, axis_origin, axis_direction)) = (|| -> Result<_, CodecError> {
        let law = match required!(enumeration_selector(ctx, properties, "Mode", 0)?) {
            0 => HelicalSweepLaw::PitchHeightAngle,
            1 => HelicalSweepLaw::PitchTurnsAngle,
            2 => HelicalSweepLaw::HeightTurnsAngle,
            3 => HelicalSweepLaw::HeightTurnsGrowth,
            _ => return Ok(None),
        };
        let (axis_origin, axis_direction) = match vector_property(ctx, properties, "Base")?
            .zip(vector_property(ctx, properties, "Axis")?)
        {
            Some((origin, direction)) => (
                origin.as_point().get(),
                required!(cadmpeg_ir::units::UnitVector3::normalized(direction.get())),
            ),
            None => required!(axis_reference(
                ctx,
                properties,
                "ReferenceAxis",
                references.objects,
                references.properties_by_owner
            )?),
        };
        Ok(Some((law, axis_origin, axis_direction)))
    })()?
    else {
        return Ok(None);
    };
    let profile = profile_ref(owner, properties, sketches, profile_dependencies);
    let ProfileRef::Planar(planar_profile) = profile else {
        return Ok(None);
    };
    if matches!(&planar_profile, PlanarProfileRef::Unresolved(_)) {
        return Ok(None);
    }
    let construction = HelicalSweepConstruction {
        profile: planar_profile,
        axis_origin: required!(cadmpeg_ir::features::geometry::FinitePoint3::new(
            axis_origin
        )),
        axis_direction,
        law,
        pitch: required!(
            cadmpeg_ir::scalar::NonNegativeLength::from_finite_assigned_real(required!(
                scalar_named(ctx, properties, "Pitch",)?
            ))
        ),
        travel: required!(cadmpeg_ir::features::sweeps::HelicalSweepTravel::new(
            Length::from_assigned_real(required!(scalar_named(ctx, properties, "Height")?)),
            Length::from_assigned_real(required!(scalar_named(ctx, properties, "Growth")?)),
        )),
        turns: required!(cadmpeg_ir::scalar::PositiveReal::from_finite(required!(
            scalar_named(ctx, properties, "Turns",)?
        ))),
        cone_angle: required!(cadmpeg_ir::scalar::Angle::new(
            required!(scalar_named(ctx, properties, "Angle")?)
                .get()
                .to_radians(),
        )),
        left_handed: required!(bool_selector(ctx, properties, "LeftHanded", false)?),
        reversed: required!(bool_selector(ctx, properties, "Reversed", false)?),
        tolerance: Some(required!(cadmpeg_ir::scalar::PositiveReal::from_finite(
            required!(finite_float_selector(
                ctx,
                properties,
                "Tolerance",
                "App::PropertyFloatConstraint",
                required!(FiniteReal::new(DEFAULT_HELICAL_SWEEP_TOLERANCE)),
            )?),
        ))),
        allow_multi_profile_faces: Some(required!(bool_selector(
            ctx,
            properties,
            "AllowMultiFace",
            false
        )?)),
    };
    let op = if kind.ends_with("SubtractiveHelix") {
        if required!(bool_selector(ctx, properties, "Outside", false)?) {
            BooleanOp::Intersect
        } else {
            BooleanOp::Cut
        }
    } else {
        BooleanOp::Join
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::HelicalSweep { construction, op },
    )))
}

fn binder_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    features: &HashMap<&str, FeatureId>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let Some(support) = property(properties, "Support") else {
        return Ok(None);
    };
    let source_links = || {
        support
            .links()
            .iter()
            .flatten()
            .filter(|link| link.object().is_some())
    };
    let mut sources = Vec::new();
    for link in source_links() {
        let Some(target) = binder_target(link, features)? else {
            return Ok(None);
        };
        let mut subelements = Vec::new();
        for selector in link_selectors(link) {
            let Some(selector) = cadmpeg_core::text::NonBlankString::new(selector.to_owned())
            else {
                return Ok(None);
            };
            subelements.push(selector);
        }
        sources.push(BinderSource {
            target,
            subelements,
        });
    }
    let construction = if kind == "PartDesign::ShapeBinder" {
        let Some(trace_support) = bool_selector(ctx, properties, "TraceSupport", false)? else {
            return Ok(None);
        };
        BinderConstruction::Shape { trace_support }
    } else {
        let Some(distance) = finite_float_selector(
            ctx,
            properties,
            "Offset",
            "App::PropertyFloat",
            FiniteReal::ZERO,
        )?
        else {
            return Ok(None);
        };
        let Some(offset_join) = enumeration_selector(ctx, properties, "OffsetJoinType", 0)? else {
            return Ok(None);
        };
        let Some(offset_fill) = bool_selector(ctx, properties, "OffsetFill", false)? else {
            return Ok(None);
        };
        let Some(offset_open_result) = bool_selector(ctx, properties, "OffsetOpenResult", false)?
        else {
            return Ok(None);
        };
        let Some(offset_intersection) =
            bool_selector(ctx, properties, "OffsetIntersection", false)?
        else {
            return Ok(None);
        };
        let offset = if distance.get() == 0.0 {
            None
        } else {
            let Some(distance) = cadmpeg_ir::scalar::NonZeroLength::from_assigned_real(distance)
            else {
                return Ok(None);
            };
            Some(BinderOffset {
                distance,
                join: match offset_join {
                    0 => BinderOffsetJoin::Arcs,
                    1 => BinderOffsetJoin::Tangent,
                    2 => BinderOffsetJoin::Intersection,
                    _ => return Ok(None),
                },
                fill: offset_fill,
                open_result: offset_open_result,
                intersection: offset_intersection,
            })
        };
        let mut context_properties = properties
            .iter()
            .filter(|property| property.name == "Context");
        let context = if let Some(property) = context_properties.next() {
            if context_properties.next().is_some()
                || property.type_name != "App::PropertyXLink"
                || property.links().len() != 1
                || !property.links()[0]
                    .as_ref()
                    .is_none_or(|link| link.subelements().is_empty())
            {
                return Ok(None);
            }
            match property
                .links()
                .first()
                .and_then(Option::as_ref)
                .filter(|link| link.object().is_some_and(|object| !object.is_empty()))
            {
                Some(link) => binder_target(link, features)?,
                None => None,
            }
        } else {
            None
        };
        let Some(lifecycle) = enumeration_selector(ctx, properties, "BindMode", 0)? else {
            return Ok(None);
        };
        let Some(relative) = bool_selector(ctx, properties, "Relative", true)? else {
            return Ok(None);
        };
        let Some(copy_on_change) = enumeration_selector(ctx, properties, "BindCopyOnChange", 0)?
        else {
            return Ok(None);
        };
        let Some(claim_children) = bool_selector(ctx, properties, "ClaimChildren", false)? else {
            return Ok(None);
        };
        let Some(fuse) = bool_selector(ctx, properties, "Fuse", false)? else {
            return Ok(None);
        };
        let Some(make_face) = bool_selector(ctx, properties, "MakeFace", true)? else {
            return Ok(None);
        };
        let Some(partial_load) = bool_selector(ctx, properties, "PartialLoad", false)? else {
            return Ok(None);
        };
        let Some(refine) = bool_selector(ctx, properties, "Refine", true)? else {
            return Ok(None);
        };
        BinderConstruction::SubShape {
            lifecycle: match lifecycle {
                0 => BinderLifecycle::Synchronized,
                1 => BinderLifecycle::Frozen,
                2 => BinderLifecycle::Detached,
                _ => return Ok(None),
            },
            placement: if relative {
                BinderPlacement::Relative
            } else {
                BinderPlacement::Global
            },
            copy_on_change: match copy_on_change {
                0 => BinderCopyOnChange::Disabled,
                1 => BinderCopyOnChange::Enabled,
                2 => BinderCopyOnChange::Mutated,
                _ => return Ok(None),
            },
            claim_children,
            fuse,
            make_face,
            partial_load,
            refine,
            offset,
            context,
        }
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Binder {
            sources,
            construction,
        },
    )))
}

fn binder_target(
    link: &crate::native::LinkTarget,
    features: &HashMap<&str, FeatureId>,
) -> Result<Option<BinderTarget>, CodecError> {
    let Some(object) = link.object() else {
        return Ok(None);
    };
    if let Some(document) = link.document() {
        let Some(document) = cadmpeg_core::text::NonBlankString::new(document.as_str().to_owned())
        else {
            return Ok(None);
        };
        let Some(object) = cadmpeg_core::text::NonBlankString::new(object.to_owned()) else {
            return Ok(None);
        };
        return Ok(Some(BinderTarget::External { document, object }));
    }
    Ok(Some(match features.get(object) {
        Some(feature) => BinderTarget::Feature {
            feature: feature.clone(),
        },
        None => BinderTarget::Native {
            reference: match cadmpeg_core::text::NonBlankString::new(object.to_owned()) {
                Some(reference) => reference,
                None => return Ok(None),
            },
        },
    }))
}

fn enumeration_label(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<String>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(None);
    };
    if property.type_name != "App::PropertyEnumeration" {
        return Ok(None);
    }
    let document = match ctx.parse_xml(property.xml.text(), "FreeCAD XML tree") {
        Ok(tree) => tree,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => {
            return Ok(None);
        }
    };
    let root = document.root_element();
    if !root.has_tag_name("Property") {
        return Ok(None);
    }
    let mut values = root.children().filter(roxmltree::Node::is_element);
    let Some(integer) = values.next().filter(|value| value.has_tag_name("Integer")) else {
        return Ok(None);
    };
    let custom_list = values.next();
    if values.next().is_some()
        || custom_list.is_some_and(|value| !value.has_tag_name("CustomEnumList"))
    {
        return Ok(None);
    }
    if integer.children().any(|child| child.is_element()) {
        return Ok(None);
    }
    let custom = match integer.attribute("CustomEnum") {
        None => false,
        Some("true") => true,
        Some(_) => return Ok(None),
    };
    if custom != custom_list.is_some() {
        return Ok(None);
    }
    let Some(index) = integer
        .attribute("value")
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return Ok(None);
    };
    let Some(custom_list) = custom_list else {
        return Ok(None);
    };
    let Some(count) = custom_list
        .attribute("count")
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return Ok(None);
    };
    let mut selected = None;
    let mut actual = 0usize;
    for value in custom_list.children().filter(roxmltree::Node::is_element) {
        if !value.has_tag_name("Enum") || value.children().any(|child| child.is_element()) {
            return Ok(None);
        }
        let Some(label) = value.attribute("value") else {
            return Ok(None);
        };
        if actual == index {
            selected = Some(label);
        }
        actual += 1;
    }
    if actual != count {
        return Ok(None);
    }
    Ok(selected.map(ToOwned::to_owned))
}

#[derive(Clone, Copy)]
struct PatternSources<'a, 'b> {
    objects: &'a [ObjectRecord],
    properties_by_owner: &'a HashMap<&'b str, Vec<&'b PropertyRecord>>,
    entries: &'a [EntryRecord],
}

fn pattern_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    features: &HashMap<&str, FeatureId>,
    sources: PatternSources<'_, '_>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    let PatternSources {
        objects,
        properties_by_owner,
        ..
    } = sources;
    let originals = property(properties, "Originals")
        .filter(|property| !property.links().is_empty())
        .or_else(|| {
            property(properties, "BaseFeature").filter(|property| {
                property
                    .links()
                    .iter()
                    .flatten()
                    .any(|link| link.object().is_some_and(|object| !object.is_empty()))
            })
        });
    let seeds = if let Some(originals) = originals {
        let linked_objects = || {
            originals
                .links()
                .iter()
                .filter_map(|link| link.as_ref()?.object())
        };
        let mut count = 0usize;
        for target in linked_objects() {
            if features.contains_key(target) {
                count += 1;
            } else if !objects.iter().any(|object| {
                object.id().as_str() == target
                    && matches!(
                        object.type_name.as_str(),
                        "App::Line" | "App::Plane" | "App::Point" | "App::CoordinateSystem"
                    )
            }) {
                return Ok(None);
            }
        }
        if count == 0 {
            return Ok(None);
        }
        let mut seeds = Vec::new();
        for target in linked_objects() {
            if let Some(feature) = features.get(target) {
                seeds.push(feature.clone());
            }
        }
        seeds
    } else if let Some(seeds) =
        multi_transform_stage_seeds(owner, features, objects, properties_by_owner)
    {
        seeds
    } else {
        let Some(feature) =
            implicit_body_predecessor(owner, features, objects, properties_by_owner)
        else {
            return Ok(None);
        };
        vec![feature.clone()]
    };

    let pattern =
        if kind.ends_with("MultiTransform") {
            let Some(transformations) = property(properties, "Transformations") else {
                return Ok(None);
            };
            if transformations.links().is_empty() {
                return Ok(None);
            }

            let mut stages = Vec::new();
            for link in transformations.links() {
                let Some((object, owned)) = (|| {
                    let target = link.as_ref()?.object()?;
                    let object = objects
                        .iter()
                        .find(|object| object.id().as_str() == target)?;
                    let owned = properties_by_owner.get(target).map(Vec::as_slice)?;
                    Some((object, owned))
                })() else {
                    return Ok(None);
                };
                let Some(pattern) = pattern_kind::<
                    cadmpeg_ir::features::patterns::NoNestedComposite,
                >(ctx, &object.type_name, owned, sources)?
                else {
                    return Ok(None);
                };
                stages.push(PatternStage {
                    pattern: Box::new(pattern),
                });
            }
            let Some(pattern) = cadmpeg_ir::features::patterns::CompositePattern::new(stages).ok()
            else {
                return Ok(None);
            };
            let Some(pattern) =
                PatternKind::new(PatternTransform::Composite { stages: pattern }).ok()
            else {
                return Ok(None);
            };
            pattern
        } else {
            let Some(pattern) = pattern_kind(ctx, kind, properties, sources)? else {
                return Ok(None);
            };
            pattern
        };
    let mut pattern_seeds = Vec::new();
    pattern_seeds.extend(seeds.into_iter().map(PatternSeed::Feature));
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::Pattern {
            seeds: pattern_seeds,
            pattern,
        },
    )))
}

fn multi_transform_stage_seeds(
    stage: &str,
    features: &HashMap<&str, FeatureId>,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Option<Vec<FeatureId>> {
    for consumer in objects {
        let Some(owned) = properties_by_owner.get(consumer.id().as_str()) else {
            continue;
        };
        let Some(transformations) = property(owned, "Transformations") else {
            continue;
        };
        if !transformations
            .links()
            .iter()
            .any(|link| link.as_ref().and_then(crate::native::LinkTarget::object) == Some(stage))
        {
            continue;
        }
        let Some(originals) = property(owned, "Originals")
            .filter(|property| !property.links().is_empty())
            .or_else(|| property(owned, "BaseFeature"))
        else {
            continue;
        };
        let linked_objects = || {
            originals
                .links()
                .iter()
                .filter_map(|link| link.as_ref()?.object())
        };
        if linked_objects().any(|object| !features.contains_key(object)) {
            continue;
        }
        let count = linked_objects().count();
        if count == 0 {
            continue;
        }
        let mut seeds = Vec::new();
        for object in linked_objects() {
            let Some(feature) = features.get(object) else {
                continue;
            };
            seeds.push(feature.clone());
        }
        return Some(seeds);
    }
    None
}

fn implicit_body_predecessor<'a>(
    owner: &str,
    features: &'a HashMap<&str, FeatureId>,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Option<&'a FeatureId> {
    objects.iter().find_map(|object| {
        let owned = properties_by_owner.get(object.id().as_str())?;
        let members = body_membership_property(owned)?;
        let position = members.links().iter().position(|link| {
            link.as_ref().and_then(crate::native::LinkTarget::object) == Some(owner)
        })?;
        members.links()[..position]
            .iter()
            .rev()
            .filter_map(|link| link.as_ref()?.object())
            .find_map(|member| features.get(member))
    })
}

fn pattern_kind<C: cadmpeg_ir::features::patterns::CompositeStages>(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    sources: PatternSources<'_, '_>,
) -> Result<Option<PatternKind<C>>, CodecError> {
    let PatternSources {
        objects,
        properties_by_owner,
        entries,
    } = sources;
    if kind.ends_with("Mirrored") {
        if let Some((plane_origin, plane_normal)) =
            plane_reference(properties, "MirrorPlane", objects, properties_by_owner)
        {
            let Some(plane_origin) =
                cadmpeg_ir::features::geometry::FinitePoint3::new(plane_origin)
            else {
                return Ok(None);
            };
            return Ok(PatternKind::new(PatternTransform::Mirror {
                plane_origin,
                plane_normal: cadmpeg_ir::features::geometry::FeatureDirection3::from(plane_normal),
            })
            .ok());
        }
        let Some(plane) = property(properties, "MirrorPlane") else {
            return Ok(None);
        };
        return Ok(PatternKind::new(PatternTransform::MirrorReference {
            plane: cadmpeg_ir::features::selections::FaceSelection::Native(plane.id.clone()),
        })
        .ok());
    }

    let Some(count) = (if kind.ends_with("Scaled") {
        integer_selector(ctx, properties, "Occurrences", 2)?
    } else {
        let absent_default = if kind.ends_with("PolarPattern") { 3 } else { 2 };
        integer_constraint_selector(ctx, properties, "Occurrences", absent_default, true)?
    }) else {
        return Ok(None);
    };
    if count == 0 || count > cadmpeg_core::decode::u64_from_index(MAX_SKETCH_RECORDS) {
        return Ok(None);
    }
    let count = u32::try_from(count)
        .map_err(|_| CodecError::Malformed("pattern count exceeds u32".into()))?;
    let Some(mode) = enumeration_selector(ctx, properties, "Mode", 0)? else {
        return Ok(None);
    };

    if kind.ends_with("Scaled") {
        let final_factor = required!(cadmpeg_ir::scalar::PositiveReal::from_finite(required!(
            scalar_named(ctx, properties, "Factor")?
        )));
        return Ok(
            (count >= 2).then_some(required!(PatternKind::new(PatternTransform::Scale {
                center: PatternScaleCenter::FirstSeedCentroid,
                final_factor,
                count,
            })
            .ok())),
        );
    }

    let pattern = if kind.ends_with("LinearPattern") {
        let Some(first) = linear_pattern_axis(ctx, properties, "", count, mode, sources)? else {
            return Ok(None);
        };
        let Some(count2) = integer_constraint_selector(ctx, properties, "Occurrences2", 1, false)?
        else {
            return Ok(None);
        };
        if count2 == 0 || count2 > cadmpeg_core::decode::u64_from_index(MAX_SKETCH_RECORDS) {
            return Ok(None);
        }
        if count2 > 1 {
            let Some(mode2) = enumeration_selector(ctx, properties, "Mode2", 0)? else {
                return Ok(None);
            };
            let Some(second) = linear_pattern_axis(
                ctx,
                properties,
                "2",
                u32::try_from(count2)
                    .map_err(|_| CodecError::Malformed("pattern count exceeds u32".into()))?,
                mode2,
                sources,
            )?
            else {
                return Ok(None);
            };
            let Some(pattern) = (|| {
                PatternKind::new(PatternTransform::Composite {
                    stages: C::rebuild(vec![
                        PatternStage {
                            pattern: Box::new(first),
                        },
                        PatternStage {
                            pattern: Box::new(second),
                        },
                    ])
                    .ok()?,
                })
                .ok()
            })() else {
                return Ok(None);
            };
            pattern
        } else {
            first.widen()
        }
    } else if kind.ends_with("PolarPattern") {
        let Some((axis_origin, mut axis_dir)) =
            axis_reference(ctx, properties, "Axis", objects, properties_by_owner)?
        else {
            return Ok(None);
        };
        let Some(reversed) = bool_selector(ctx, properties, "Reversed", false)? else {
            return Ok(None);
        };
        if reversed {
            axis_dir = axis_dir.reversed();
        }
        let Some(axis_origin) = cadmpeg_ir::features::geometry::FinitePoint3::new(axis_origin)
        else {
            return Ok(None);
        };
        let Some(angles) = pattern_locations(
            ctx,
            properties,
            "",
            count,
            mode,
            ("Angle", "Offset"),
            entries,
        )?
        else {
            return Ok(None);
        };
        if let Some(step) = uniform_step(&angles) {
            let Some(angle) = cadmpeg_ir::scalar::PositiveAngle::new(
                (step.get() * f64::from(count - 1)).to_radians(),
            ) else {
                return Ok(None);
            };
            let Some(pattern) = PatternKind::new(PatternTransform::Circular {
                axis_origin,
                axis_dir: cadmpeg_ir::features::geometry::FeatureDirection3::from(axis_dir),
                angle,
                count,
            })
            .ok() else {
                return Ok(None);
            };
            pattern
        } else {
            let mut converted = Vec::new();
            for angle in angles {
                let Some(angle) = cadmpeg_ir::scalar::Angle::new(angle.get().to_radians()) else {
                    return Ok(None);
                };
                converted.push(angle);
            }
            let Some(pattern) = PatternKind::new(PatternTransform::CircularAngles {
                axis_origin,
                axis_dir,
                angles: converted,
            })
            .ok() else {
                return Ok(None);
            };
            pattern
        }
    } else {
        return Ok(None);
    };
    Ok(Some(pattern))
}

fn linear_pattern_axis(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    suffix: &str,
    count: u32,
    mode: u64,
    sources: PatternSources<'_, '_>,
) -> Result<Option<cadmpeg_ir::features::patterns::StagePatternKind>, CodecError> {
    let PatternSources {
        objects,
        properties_by_owner,
        entries,
    } = sources;
    let name = |base: &str| format!("{base}{suffix}");
    let mut direction = axis_reference(
        ctx,
        properties,
        &name("Direction"),
        objects,
        properties_by_owner,
    )?
    .map(|(_, direction)| direction);
    let Some(reversed) = bool_selector(ctx, properties, &name("Reversed"), false)? else {
        return Ok(None);
    };
    if reversed {
        direction = direction.map(cadmpeg_ir::units::UnitVector3::reversed);
    }
    let direction = direction.map(cadmpeg_ir::features::geometry::FeatureDirection3::from);
    let Some(offsets) = pattern_locations(
        ctx,
        properties,
        suffix,
        count,
        mode,
        ("Length", "Offset"),
        entries,
    )?
    else {
        return Ok(None);
    };
    if let Some(spacing) = uniform_step(&offsets) {
        let Some(spacing) = cadmpeg_ir::scalar::PositiveLength::from_assigned_real(spacing) else {
            return Ok(None);
        };
        Ok(PatternKind::new(PatternTransform::Linear {
            direction,
            spacing,
            count,
            second: None,
            omitted_instances: Vec::new(),
            symmetric: false,
        })
        .ok())
    } else {
        let mut converted = Vec::new();
        converted.extend(offsets.into_iter().map(Length::from_assigned_real));
        Ok(PatternKind::new(PatternTransform::LinearOffsets {
            direction,
            offsets: converted,
        })
        .ok())
    }
}

fn pattern_locations(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    suffix: &str,
    count: u32,
    mode: u64,
    value_fields: (&str, &str),
    entries: &[EntryRecord],
) -> Result<Option<Vec<FiniteReal>>, CodecError> {
    let (extent_base, offset_base) = value_fields;
    if count == 0 {
        return Ok(None);
    }
    if count == 1 {
        return Ok(Some(ctx.alloc_filled(
            1,
            FiniteReal::ZERO,
            "freecad pattern locations",
        )?));
    }
    let name = |base: &str| format!("{base}{suffix}");
    let intervals = match mode {
        0 => {
            let Some(extent) = scalar_named(ctx, properties, &name(extent_base))? else {
                return Ok(None);
            };
            let Some(interval) = FiniteReal::new(extent.get() / f64::from(count - 1)) else {
                return Ok(None);
            };
            ctx.alloc_filled(
                usize::try_from(count).map_err(|_| {
                    CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize"))
                })? - 1,
                interval,
                "freecad pattern intervals",
            )?
        }
        1 => {
            let Some(fallback) = scalar_named(ctx, properties, &name(offset_base))? else {
                return Ok(None);
            };
            let spacings = match property(properties, &name("Spacings")) {
                Some(property) => numeric_list(ctx, property, entries)?,
                None => Some(Vec::new()),
            };
            let Some(spacings) = spacings else {
                return Ok(None);
            };
            let pattern = match property(properties, &name("SpacingPattern")) {
                Some(property) => numeric_list(ctx, property, entries)?,
                None => Some(Vec::new()),
            };
            let Some(pattern) = pattern else {
                return Ok(None);
            };
            if !spacings.is_empty()
                && spacings.len()
                    != usize::try_from(count).map_err(|_| {
                        CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize"))
                    })? - 1
            {
                return Ok(None);
            }
            let mut intervals = Vec::new();
            for index in 0..usize::try_from(count).map_err(|_| {
                CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize"))
            })? - 1
            {
                let explicit = spacings
                    .get(index)
                    .copied()
                    .filter(|value| value.get() != -1.0);
                intervals.push(if let Some(explicit) = explicit {
                    explicit
                } else if pattern.len() > 1 {
                    pattern[index % pattern.len()]
                } else {
                    fallback
                });
            }
            intervals
        }
        _ => return Ok(None),
    };

    let mut locations = Vec::new();
    locations.push(FiniteReal::ZERO);
    let mut location = FiniteReal::ZERO;
    for interval in intervals {
        let Some(interval) = cadmpeg_ir::scalar::PositiveReal::from_finite(interval) else {
            return Ok(None);
        };
        let Some(next) = FiniteReal::new(location.get() + interval.get()) else {
            return Ok(None);
        };
        location = next;
        locations.push(location);
    }
    Ok(Some(locations))
}

fn uniform_step(locations: &[FiniteReal]) -> Option<FiniteReal> {
    let step = *locations.get(1)?;
    locations
        .windows(2)
        .all(|pair| {
            (pair[1].get() - pair[0].get() - step.get()).abs() <= f64::EPSILON * step.get().abs()
        })
        .then_some(step)
}

fn axis_reference(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<Option<(Point3, cadmpeg_ir::units::UnitVector3)>, CodecError> {
    if let Some(direction) = vector_property(ctx, properties, name)? {
        return Ok(Some((
            Point3::new(0.0, 0.0, 0.0),
            required!(cadmpeg_ir::units::UnitVector3::normalized(direction.get())),
        )));
    }
    let (link, selector) = required!(singular_reference_link(required!(property(
        properties, name
    ))));
    let target = required!(link.object());
    let object = required!(objects.iter().find(|object| object.id().as_str() == target));
    let owned = required!(properties_by_owner.get(target).map(Vec::as_slice));
    let (origin, z_axis, x_axis, y_axis) = required!(placement_frame(owned));
    let direction = match object.type_name.as_str() {
        // `App::Line` has base direction (1,0,0); `PartDesign::Line` (0,0,1).
        "App::Line" => x_axis,
        "PartDesign::Line" => z_axis,
        "PartDesign::Plane" | "App::Plane" => z_axis,
        "PartDesign::CoordinateSystem" => match selector {
            Some("X_Axis" | "XAxis" | "X") => x_axis,
            Some("Y_Axis" | "YAxis" | "Y") => y_axis,
            Some("Z_Axis" | "ZAxis" | "Z") | None => z_axis,
            _ => return Ok(None),
        },
        kind if is_sketch(kind) => match selector {
            Some("H_Axis") => x_axis,
            Some("V_Axis") => y_axis,
            Some("N_Axis") | None => z_axis,
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    Ok(Some((
        origin,
        required!(cadmpeg_ir::units::UnitVector3::normalized(direction)),
    )))
}

fn plane_reference(
    properties: &[&PropertyRecord],
    name: &str,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Option<(Point3, cadmpeg_ir::units::UnitVector3)> {
    let (link, selector) = singular_reference_link(property(properties, name)?)?;
    let target = link.object()?;
    let object = objects
        .iter()
        .find(|object| object.id().as_str() == target)?;
    let owned = properties_by_owner.get(target).map(Vec::as_slice)?;
    let (origin, z_axis, x_axis, y_axis) = placement_frame(owned)?;
    let normal = match object.type_name.as_str() {
        "PartDesign::Plane" | "App::Plane" => z_axis,
        "PartDesign::CoordinateSystem" => match selector {
            Some("XY_Plane" | "XYPlane" | "XY") | None => z_axis,
            Some("XZ_Plane" | "XZPlane" | "XZ") => y_axis,
            Some("YZ_Plane" | "YZPlane" | "YZ") => x_axis,
            _ => return None,
        },
        kind if is_sketch(kind) => match selector {
            None | Some("N_Axis") => z_axis,
            Some("H_Axis") => y_axis,
            Some("V_Axis") => x_axis,
            _ => return None,
        },
        _ => return None,
    };
    Some((origin, cadmpeg_ir::units::UnitVector3::normalized(normal)?))
}

fn link_selectors(link: &crate::native::LinkTarget) -> impl Iterator<Item = &str> {
    link.subelements()
        .iter()
        .flat_map(|selector| selector.split_ascii_whitespace())
        .filter(|selector| !selector.is_empty())
}

fn singular_reference_link(
    property: &PropertyRecord,
) -> Option<(&crate::native::LinkTarget, Option<&str>)> {
    let link = scalar_link(property)?;
    let object = link.object()?;
    if object.is_empty() {
        return None;
    }
    let mut selectors = link_selectors(link);
    let selector = selectors.next();
    if selectors.next().is_some() {
        return None;
    }
    Some((link, selector))
}

fn scalar_link(property: &PropertyRecord) -> Option<&crate::native::LinkTarget> {
    if !matches!(
        property.type_name.as_str(),
        "App::PropertyLink"
            | "App::PropertyLinkChild"
            | "App::PropertyLinkGlobal"
            | "App::PropertyLinkHidden"
            | "App::PropertyLinkSub"
            | "App::PropertyLinkSubChild"
            | "App::PropertyLinkSubGlobal"
            | "App::PropertyLinkSubHidden"
    ) {
        return None;
    }
    let [link] = property.links() else {
        return None;
    };
    link.as_ref()
}

fn is_link_property_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyLink"
            | "App::PropertyLinkChild"
            | "App::PropertyLinkGlobal"
            | "App::PropertyLinkHidden"
            | "App::PropertyLinkList"
            | "App::PropertyLinkListChild"
            | "App::PropertyLinkListGlobal"
            | "App::PropertyLinkListHidden"
            | "App::PropertyLinkSub"
            | "App::PropertyLinkSubChild"
            | "App::PropertyLinkSubGlobal"
            | "App::PropertyLinkSubHidden"
            | "App::PropertyLinkSubList"
            | "App::PropertyLinkSubListChild"
            | "App::PropertyLinkSubListGlobal"
            | "App::PropertyLinkSubListHidden"
            | "App::PropertyXLink"
            | "App::PropertyXLinkList"
            | "App::PropertyXLinkSub"
            | "App::PropertyXLinkSubHidden"
            | "App::PropertyXLinkSubList"
    )
}

fn scalar_named(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<FiniteReal>, CodecError> {
    Ok(property(properties, name)
        .map(|property| scalar_value(ctx, property))
        .transpose()?
        .flatten())
}

fn string_property_value(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<String>, CodecError> {
    if property.type_name != "App::PropertyString" {
        return Ok(None);
    }
    direct_root_value(ctx, property, "String", "value", str::to_owned)
}

fn integer_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<u64>, CodecError> {
    let value = required!(scalar_named(ctx, properties, name)?);
    let value = value.get();
    if value < 0.0 || value.fract() != 0.0 {
        return Ok(None);
    }
    Ok(Some(if value >= U64_UPPER_EXCLUSIVE {
        u64::MAX
    } else {
        required!(cadmpeg_core::convert::truncate_f64_to_u64(value))
    }))
}

fn integer_selector(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    absent_default: u64,
) -> Result<Option<u64>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(Some(absent_default));
    };
    if property.type_name != "App::PropertyInteger" {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        "Integer",
        "value",
        str::parse::<i64>
    )?)
    .ok());
    Ok(u64::try_from(value).ok())
}

fn integer_constraint_selector(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    absent_default: u64,
    accept_legacy_integer: bool,
) -> Result<Option<u64>, CodecError> {
    let Some(property) = property(properties, name) else {
        return Ok(Some(absent_default));
    };
    if property.type_name != "App::PropertyIntegerConstraint"
        && !(accept_legacy_integer && property.type_name == "App::PropertyInteger")
    {
        return Ok(None);
    }
    let value = required!(required!(direct_root_value(
        ctx,
        property,
        "Integer",
        "value",
        str::parse::<i64>
    )?)
    .ok());
    Ok(u64::try_from(value).ok())
}

fn numeric_list(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord],
) -> Result<Option<Vec<FiniteReal>>, CodecError> {
    if property.type_name != "App::PropertyFloatList" {
        return Ok(None);
    }
    direct_root(
        ctx,
        property,
        "FloatList",
        |root| -> Result<_, CodecError> {
            let Some(file) = root.attribute("file") else {
                return Ok(None);
            };
            if file.is_empty() {
                return Ok(property.side_entries().is_empty().then(Vec::new));
            }
            if property.side_entries() != [file] {
                return Ok(None);
            }
            let Some(data) = entries
                .iter()
                .find(|entry| entry.name() == file)
                .map(crate::native::EntryRecord::data)
            else {
                return Ok(None);
            };
            let mut view = View::over_retained(data);
            let Some(count) = view.u32_le().and_then(|count| usize::try_from(count).ok()) else {
                return Ok(None);
            };
            if count > MAX_SKETCH_RECORDS
                || view
                    .counted(cadmpeg_core::decode::u64_from_index(count), 8)
                    .is_none()
            {
                return Ok(None);
            }
            let mut values = Vec::new();
            for _ in 0..count {
                let Some(value) = view.f64_le().and_then(FiniteReal::new) else {
                    return Ok(None);
                };
                values.push(value);
            }
            Ok(view.is_empty().then_some(values))
        },
    )?
    .unwrap_or(Ok(None))
}

fn operation_boolean(kind: &str) -> BooleanOp {
    if kind.contains("Subtractive") {
        BooleanOp::Cut
    } else if kind.contains("Additive") {
        BooleanOp::Join
    } else {
        BooleanOp::NewBody
    }
}

fn feature_id(object: &ObjectRecord) -> Result<FeatureId, CodecError> {
    FeatureId::mint(design_identity_text("feature", object, format_args!("")))
        .map_err(CodecError::malformed)
}

fn design_identity_text(
    kind: &str,
    object: &ObjectRecord,
    tail: std::fmt::Arguments<'_>,
) -> String {
    format!(
        "fcstd:design:{kind}#{}{tail}",
        crate::native::id_key(object.id())
    )
}

fn feature_base_definition(
    properties: &[&PropertyRecord],
    feature_ids: &HashMap<&str, FeatureId>,
) -> Option<FeatureDefinition> {
    let mut base_properties = properties
        .iter()
        .filter(|property| property.name == "BaseFeature")
        .copied();
    let property = base_properties.next()?;
    if base_properties.next().is_some() {
        return None;
    }
    if property.type_name != "App::PropertyLink" || property.links().len() != 1 {
        return None;
    }
    let source = property.links()[0]
        .as_ref()
        .and_then(crate::native::LinkTarget::object)?;
    let feature = feature_ids.get(source)?;
    Some(FeatureDefinition::Operation(
        FeatureOperation::DerivedGeometry {
            source: feature.clone(),
        },
    ))
}

fn imported_geometry_definition(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<FeatureDefinition>, CodecError> {
    let path = match property(properties, "FileName") {
        Some(property) => string_property_value(ctx, property)?,
        None => None,
    };
    let Some(path) = path else { return Ok(None) };
    if path.is_empty() {
        return Ok(None);
    }
    let format = match kind {
        "Part::ImportStep" => GeometryImportFormat::Step,
        "Part::ImportIges" => GeometryImportFormat::Iges,
        "Part::ImportBrep" | "Part::CurveNet" => GeometryImportFormat::Brep,
        _ => return Ok(None),
    };
    let Some(path) = path.try_into().ok() else {
        return Ok(None);
    };
    Ok(Some(FeatureDefinition::Operation(
        FeatureOperation::ImportedGeometry { path, format },
    )))
}

fn is_sketch(kind: &str) -> bool {
    kind == "Sketcher::SketchObject"
}
fn is_datum(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::Plane"
            | "PartDesign::Line"
            | "PartDesign::Point"
            | "PartDesign::CoordinateSystem"
    )
}
fn is_extrusion(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::Pad" | "PartDesign::Pocket" | "Part::Extrusion"
    )
}
fn is_hole(kind: &str) -> bool {
    kind == "PartDesign::Hole"
}
fn is_revolution(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::Revolution" | "PartDesign::Groove" | "Part::Revolution"
    )
}
pub(crate) fn is_primitive(kind: &str) -> bool {
    matches!(
        kind,
        "Part::Box"
            | "Part::Cylinder"
            | "Part::Cone"
            | "Part::Sphere"
            | "Part::Ellipsoid"
            | "Part::Torus"
            | "Part::Prism"
            | "Part::Wedge"
            | "PartDesign::Box"
            | "PartDesign::AdditiveBox"
            | "PartDesign::SubtractiveBox"
            | "PartDesign::Cylinder"
            | "PartDesign::AdditiveCylinder"
            | "PartDesign::SubtractiveCylinder"
            | "PartDesign::Cone"
            | "PartDesign::AdditiveCone"
            | "PartDesign::SubtractiveCone"
            | "PartDesign::Sphere"
            | "PartDesign::AdditiveSphere"
            | "PartDesign::SubtractiveSphere"
            | "PartDesign::Ellipsoid"
            | "PartDesign::AdditiveEllipsoid"
            | "PartDesign::SubtractiveEllipsoid"
            | "PartDesign::Torus"
            | "PartDesign::AdditiveTorus"
            | "PartDesign::SubtractiveTorus"
            | "PartDesign::Prism"
            | "PartDesign::AdditivePrism"
            | "PartDesign::SubtractivePrism"
            | "PartDesign::Wedge"
            | "PartDesign::AdditiveWedge"
            | "PartDesign::SubtractiveWedge"
    )
}
fn is_part_construction_geometry(kind: &str) -> bool {
    matches!(
        kind,
        "Part::Vertex"
            | "Part::Line"
            | "Part::Circle"
            | "Part::Ellipse"
            | "Part::Polygon"
            | "Part::RegularPolygon"
            | "Part::Plane"
            | "Part::Face"
    )
}
fn is_stored_geometry_feature(kind: &str) -> bool {
    matches!(
        kind,
        "Part::Feature"
            | "Part::FeatureExt"
            | "Part::FeatureGeometrySet"
            | "Part::Spline"
            | "Part::Part2DObject"
            | "PartDesign::Feature"
    )
}
fn is_imported_geometry(kind: &str) -> bool {
    matches!(
        kind,
        "Part::ImportStep" | "Part::ImportIges" | "Part::ImportBrep" | "Part::CurveNet"
    )
}
fn is_boolean(kind: &str) -> bool {
    if kind == "PartDesign::Boolean" {
        return true;
    }
    ["Cut", "Fuse", "MultiFuse", "Common", "MultiCommon"]
        .iter()
        .any(|operation| kind == format!("Part::{operation}"))
}
fn is_loft(kind: &str) -> bool {
    kind == "Part::Loft"
        || matches!(
            kind,
            "PartDesign::AdditiveLoft" | "PartDesign::SubtractiveLoft"
        )
}
fn is_sweep(kind: &str) -> bool {
    kind == "Part::Sweep"
        || matches!(
            kind,
            "PartDesign::AdditivePipe" | "PartDesign::SubtractivePipe"
        )
}
fn is_helical_sweep(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::AdditiveHelix" | "PartDesign::SubtractiveHelix"
    )
}
fn is_parametric_helix(kind: &str) -> bool {
    matches!(kind, "Part::Helix" | "Part::Spiral")
}
fn is_binder(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::ShapeBinder" | "PartDesign::SubShapeBinder"
    )
}
fn is_pattern(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::LinearPattern"
            | "PartDesign::PolarPattern"
            | "PartDesign::Mirrored"
            | "PartDesign::Scaled"
            | "PartDesign::MultiTransform"
    )
}
fn is_dress_up(kind: &str) -> bool {
    is_fillet(kind)
        || is_chamfer(kind)
        || matches!(
            kind,
            "PartDesign::Thickness" | "PartDesign::Draft" | "Part::Thickness"
        )
}
fn is_fillet(kind: &str) -> bool {
    matches!(kind, "Part::Fillet" | "PartDesign::Fillet")
}
fn is_chamfer(kind: &str) -> bool {
    matches!(kind, "Part::Chamfer" | "PartDesign::Chamfer")
}
/// A shape payload the document keeps beside its current model: a
/// feature's tool shape (any shape property other than `Shape`), the `Shape`
/// of every member of a `PartDesign::Body`, including its `Tip`, and the
/// `Shape` of a datum, which is its display shape (§6.2). A Body shows its
/// `Tip` result through its own `Shape`.
pub(crate) struct IntermediatePayload<'a> {
    /// The payload.
    pub(crate) payload: &'a ShapePayloadRecord,
    /// The object that stores it.
    pub(crate) owner: &'a str,
    /// The name of its shape property.
    pub(crate) property: &'a str,
}

/// The document's intermediate payloads, in payload order.
pub(crate) fn intermediate_payloads<'a>(
    objects: &'a [ObjectRecord],
    properties: &'a [PropertyRecord],
    payloads: &'a [ShapePayloadRecord],
) -> Vec<IntermediatePayload<'a>> {
    let mut properties_by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    let mut property_by_id = HashMap::<&str, &PropertyRecord>::new();
    for property in properties {
        properties_by_owner
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
        property_by_id
            .entry(property.id.as_str())
            .or_insert(property);
    }
    let mut members = HashSet::new();
    for object in objects {
        if is_datum(&object.type_name) {
            members.insert(object.id().as_str());
        }
        if !is_body(&object.type_name) {
            continue;
        }
        let owned = properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        if let Some(group) = body_membership_property(owned) {
            members.extend(
                group
                    .links()
                    .iter()
                    .filter_map(|link| link.as_ref()?.object()),
            );
        }
    }
    payloads
        .iter()
        .filter_map(|payload| {
            let property = property_by_id.get(payload.property.as_str())?;
            (property.name != "Shape" || members.contains(property.owner.as_str())).then_some(
                IntermediatePayload {
                    payload,
                    owner: property.owner.as_str(),
                    property: property.name.as_str(),
                },
            )
        })
        .collect()
}

/// Mark the bodies of the intermediate payloads as not displayed. This runs
/// after GUI transfer, so these structural roles win over stored member
/// visibility.
pub(crate) fn hide_intermediate_bodies(
    ir: &mut cadmpeg_ir::CadIr,
    intermediate: &[IntermediatePayload<'_>],
) {
    let hidden = crate::gui::select_shape_bodies(
        ir,
        intermediate
            .iter()
            .map(|intermediate| intermediate.payload.id.as_str()),
    )
    .into_iter()
    .collect::<HashSet<_>>();
    for body in &mut ir.geometry.bodies {
        if hidden.contains(&body.id) {
            body.visible = Some(false);
        }
    }
}

/// Whether an object of type `kind` stores in `AddSubShape` the tool body it
/// combines with the state it enters (§5.4): an additive or subtractive
/// feature or a hole. A dress-up's and a pattern's `AddSubShape` hold other
/// material.
pub(crate) fn stores_tool_body(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::Pad"
            | "PartDesign::Pocket"
            | "PartDesign::Revolution"
            | "PartDesign::Groove"
            | "PartDesign::Hole"
    ) || kind.starts_with("PartDesign::Additive")
        || kind.starts_with("PartDesign::Subtractive")
}

pub(crate) fn is_datum_object(kind: &str) -> bool {
    is_datum(kind)
}

fn is_body(kind: &str) -> bool {
    kind == "PartDesign::Body"
}
fn is_spreadsheet(kind: &str) -> bool {
    kind == "Spreadsheet::Sheet"
}
fn is_design_object(kind: &str) -> bool {
    is_spreadsheet(kind)
        || is_body(kind)
        || is_datum(kind)
        || is_sketch(kind)
        || is_primitive(kind)
        || is_part_construction_geometry(kind)
        || is_stored_geometry_feature(kind)
        || is_imported_geometry(kind)
        || is_boolean(kind)
        || is_loft(kind)
        || is_sweep(kind)
        || is_helical_sweep(kind)
        || is_parametric_helix(kind)
        || is_binder(kind)
        || is_pattern(kind)
        || kind == "Part::Scale"
        || is_hole(kind)
        || is_extrusion(kind)
        || is_revolution(kind)
        || is_dress_up(kind)
        || matches!(kind, "Part::Offset" | "Part::Offset2D")
        || matches!(
            kind,
            "Part::Compound" | "Part::Compound2" | "Part::Refine" | "Part::Reverse"
        )
        || matches!(
            kind,
            "Part::RuledSurface" | "Part::Section" | "Part::Mirroring" | "Part::ProjectOnSurface"
        )
        || kind == "PartDesign::FeatureBase"
}

#[cfg(test)]
mod profile_tests {
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::sketches::{
        SketchConstraint, SketchConstraintDefinitionInput, SketchConstraintId, SketchEntity,
        SketchEntityUse, SketchGeometry, SketchGeometryDefinition, SketchId, SketchLocus,
    };
    use cadmpeg_ir::spreadsheets::{CellAddress, SpreadsheetRange};

    use super::{cell_address, merged_range, offset_cell_address, range_contains_address};

    fn build_profiles(
        entities: &[SketchEntity],
        constraints: &[SketchConstraint],
    ) -> Vec<Vec<SketchEntityUse>> {
        super::build_profiles(
            entities,
            constraints,
            &WorkBudget::new(super::MAX_PROFILE_ENDPOINT_CANDIDATES),
        )
        .expect("profile matching within the sketch limit")
    }

    #[test]
    fn ignores_nonpositive_spans_in_the_neutral_spreadsheet_projection() {
        for xml in [
            r#"<Cell address="A1" rowSpan="0" colSpan="2"/>"#,
            r#"<Cell address="A1" rowSpan="2" colSpan="-7"/>"#,
        ] {
            let document = roxmltree::Document::parse(xml).expect("cell XML");
            assert_eq!(merged_range(document.root_element()).unwrap(), None);
        }
    }

    #[test]
    fn detects_cells_covered_by_a_merged_range() {
        let range = SpreadsheetRange::new(
            CellAddress::parse("A1").expect("A1"),
            CellAddress::parse("I2").expect("I2"),
        )
        .expect("A1:I2");

        assert!(range_contains_address(&range, "B1"));
        assert!(range_contains_address(&range, "I2"));
        assert!(!range_contains_address(&range, "J1"));
        assert!(!range_contains_address(&range, "A3"));
    }

    #[test]
    fn spreadsheet_column_label_holds_maximum_u32_index() {
        let address = offset_cell_address("A1", 0, u32::MAX - 1).expect("valid column offset");
        assert_eq!(cell_address(&address), Some((1, u32::MAX)));
    }

    fn entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
        SketchEntity::new(
            cadmpeg_ir::sketches::SketchEntityId::mint(id).unwrap(),
            SketchId::mint("test:test:sketch#curved").unwrap(),
            geometry,
        )
    }

    #[test]
    fn unconstrained_curves_keep_separate_profiles() {
        let entities = [
            entity(
                "test:test:entity#line",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(-1.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#arc",
                SketchGeometry::try_from(SketchGeometryDefinition::Arc {
                    center: Point2::new(0.0, 0.0),
                    radius: Length::new(1.0).unwrap(),
                    start_angle: cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
                    end_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#line-after-arc",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 1.0),
                    end: Point2::new(1.0, 1.0),
                })
                .unwrap(),
            ),
        ];
        let profiles = build_profiles(&entities, &[]);
        assert_eq!(profiles.len(), 3);
        assert!(profiles.iter().all(|profile| profile.len() == 1));
    }

    #[test]
    fn disconnected_profile_seeds_follow_persisted_entity_order() {
        let entities = (1..=11)
            .map(|ordinal| {
                entity(
                    &format!("test:test:entity#{ordinal}"),
                    SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: Point2::new(f64::from(ordinal) * 10.0, 0.0),
                        end: Point2::new(f64::from(ordinal) * 10.0 + 1.0, 0.0),
                    })
                    .unwrap(),
                )
            })
            .collect::<Vec<_>>();

        let profiles = build_profiles(&entities, &[]);

        assert_eq!(profiles.len(), entities.len());
        assert!(profiles
            .iter()
            .zip(&entities)
            .all(|(profile, entity)| profile[0].entity == entity.id().clone()));
    }

    #[test]
    fn disconnected_profile_seeds_skip_construction_in_persisted_order() {
        let mut construction = entity(
            "test:test:entity#1",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(-1.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        );
        construction.construction = true;
        let entities = vec![
            construction,
            entity(
                "test:test:entity#2",
                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                    center: Point2::new(0.0, 0.0),
                    radius: Length::new(2.0).unwrap(),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#3",
                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                    center: Point2::new(10.0, 0.0),
                    radius: Length::new(2.0).unwrap(),
                })
                .unwrap(),
            ),
        ];

        let profiles = build_profiles(&entities, &[]);

        assert_eq!(
            profiles
                .iter()
                .map(|profile| profile[0].entity.clone())
                .collect::<Vec<_>>(),
            vec![entities[1].id().clone(), entities[2].id().clone()]
        );
    }

    #[test]
    fn coincident_constraint_connects_numerically_separate_endpoints() {
        let entities = [
            entity(
                "test:test:entity#1",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#2",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(2.0, 0.0),
                    end: Point2::new(3.0, 0.0),
                })
                .unwrap(),
            ),
        ];
        let constraint = SketchConstraint {
            id: SketchConstraintId::mint("test:test:constraint#1").unwrap(),
            sketch: entities[0].sketch.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::CoincidentLoci {
                    loci: vec![
                        SketchLocus::End(entities[0].id().clone()),
                        SketchLocus::Start(entities[1].id().clone()),
                    ],
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        };

        let profiles = build_profiles(&entities, &[constraint]);

        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].len(), 2);
    }

    #[test]
    fn explicit_endpoint_relations_precede_nearby_geometry() {
        let entities = [
            entity(
                "test:test:entity#anchor",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(-1.0, 0.0),
                    end: Point2::new(0.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#nearby",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(32.0 * f64::EPSILON, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#constrained",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(2.0, 0.0),
                    end: Point2::new(3.0, 0.0),
                })
                .unwrap(),
            ),
        ];
        let constraint = SketchConstraint {
            id: SketchConstraintId::mint("test:test:constraint#explicit-precedence").unwrap(),
            sketch: entities[0].sketch.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::CoincidentLoci {
                    loci: vec![
                        SketchLocus::End(entities[0].id().clone()),
                        SketchLocus::Start(entities[2].id().clone()),
                    ],
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        };

        let profiles = build_profiles(&entities, &[constraint]);

        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].len(), 2);
        assert_eq!(profiles[0][0].entity, entities[0].id().clone());
        assert_eq!(profiles[0][1].entity, entities[2].id().clone());
        assert_eq!(
            profiles[1],
            vec![SketchEntityUse {
                entity: entities[1].id().clone(),
                reversed: false,
            }]
        );
    }

    #[test]
    fn unconstrained_equal_and_nearby_endpoints_do_not_join() {
        let entities = |gap| {
            [
                entity(
                    "test:test:entity#anchor",
                    SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: Point2::new(0.0, 0.0),
                        end: Point2::new(1.0, 0.0),
                    })
                    .unwrap(),
                ),
                entity(
                    "test:test:entity#continuation",
                    SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: Point2::new(1.0 + gap, 0.0),
                        end: Point2::new(2.0, 0.0),
                    })
                    .unwrap(),
                ),
            ]
        };

        for gap in [0.0, 32.0 * f64::EPSILON, 128.0 * f64::EPSILON] {
            let profiles = build_profiles(&entities(gap), &[]);
            assert_eq!(profiles.len(), 2);
            assert!(profiles.iter().all(|profile| profile.len() == 1));
        }
    }

    #[test]
    fn multiple_explicit_coincident_continuations_remain_separate_seeds() {
        let entities = [
            entity(
                "test:test:entity#anchor",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(-1.0, 0.0),
                    end: Point2::new(0.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#first-continuation",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#second-continuation",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(0.0, 1.0),
                })
                .unwrap(),
            ),
        ];
        let constraint = SketchConstraint {
            id: SketchConstraintId::mint("test:test:constraint#ambiguous-explicit").unwrap(),
            sketch: entities[0].sketch.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::CoincidentLoci {
                    loci: vec![
                        SketchLocus::End(entities[0].id().clone()),
                        SketchLocus::Start(entities[1].id().clone()),
                        SketchLocus::Start(entities[2].id().clone()),
                    ],
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        };

        let profiles = build_profiles(&entities, &[constraint]);

        assert_eq!(profiles.len(), 3);
        assert!(profiles.iter().all(|profile| profile.len() == 1));
    }

    #[test]
    fn ambiguous_profile_junctions_remain_separate() {
        let entities = (0..3)
            .map(|ordinal| {
                entity(
                    &format!("test:test:entity#{}", ordinal + 1),
                    SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: Point2::new(0.0, 0.0),
                        end: Point2::new(f64::from(ordinal) + 1.0, 1.0),
                    })
                    .unwrap(),
                )
            })
            .collect::<Vec<_>>();

        let profiles = build_profiles(&entities, &[]);

        assert_eq!(profiles.len(), 3);
        assert!(profiles.iter().all(|profile| profile.len() == 1));
    }

    fn line(id: &str, start: Point2, end: Point2) -> SketchEntity {
        entity(
            id,
            SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
        )
    }

    fn coincidence(entities: &[SketchEntity], index: usize, start: bool) -> SketchConstraint {
        SketchConstraint {
            id: SketchConstraintId::mint(format!("test:test:constraint#{index}")).unwrap(),
            sketch: entities[0].sketch.clone(),
            definition: SketchConstraintDefinitionInput::CoincidentLoci {
                loci: vec![
                    SketchLocus::End(entities[index].id().clone()),
                    if start {
                        SketchLocus::Start(entities[index + 1].id().clone())
                    } else {
                        SketchLocus::End(entities[index + 1].id().clone())
                    },
                ],
            }
            .try_into()
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        }
    }

    #[test]
    fn explicit_endpoint_chain_reverses_the_matching_end() {
        let entities = [
            line(
                "test:test:entity#a",
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            ),
            line(
                "test:test:entity#b",
                Point2::new(2.0, 0.0),
                Point2::new(1.0, 0.0),
            ),
        ];
        let profiles = build_profiles(&entities, &[coincidence(&entities, 0, false)]);
        assert_eq!(profiles.len(), 1);
        assert!(!profiles[0][0].reversed);
        assert!(profiles[0][1].reversed);
    }

    #[test]
    fn inactive_endpoint_constraint_does_not_join() {
        let entities = [
            line(
                "test:test:entity#a",
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            ),
            line(
                "test:test:entity#b",
                Point2::new(1.0, 0.0),
                Point2::new(2.0, 0.0),
            ),
        ];
        let mut constraint = coincidence(&entities, 0, true);
        constraint.active = Some(false);
        assert_eq!(build_profiles(&entities, &[constraint]).len(), 2);
    }

    #[test]
    fn coincident_coordinate_population_does_not_require_pairwise_matching() {
        let entities = (0..1024)
            .map(|ordinal| {
                line(
                    &format!("test:test:entity#{ordinal}"),
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                )
            })
            .collect::<Vec<_>>();
        let profiles = super::build_profiles(&entities, &[], &WorkBudget::new(0)).unwrap();
        assert_eq!(profiles.len(), entities.len());
    }

    #[test]
    fn profile_chaining_stops_when_the_work_limit_is_spent() {
        let entities = (0..4)
            .map(|ordinal| {
                line(
                    &format!("test:test:entity#{ordinal}"),
                    Point2::new(f64::from(ordinal), 0.0),
                    Point2::new(f64::from(ordinal) + 1.0, 0.0),
                )
            })
            .collect::<Vec<_>>();
        let constraints = (0..3)
            .map(|index| coincidence(&entities, index, true))
            .collect::<Vec<_>>();
        assert!(super::build_profiles(&entities, &constraints, &WorkBudget::new(2)).is_none());
        assert_eq!(build_profiles(&entities, &constraints).len(), 1);
    }
}

#[cfg(test)]
pub(crate) mod tests;
