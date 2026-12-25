// SPDX-License-Identifier: Apache-2.0
//! The neutral model of a composed layer.
//!
//! Each scene prim becomes a product definition and an occurrence of it
//! under its parent's occurrence. Geometry prims add their bodies to their
//! definition, in the prim's local coordinates. The descendants of instance
//! prims that share a prototype share definitions. A reference or payload
//! to another layer is an occurrence of an external prototype.
//!
//! Lengths are scaled from scene units to millimetres (spec §10.1). The up
//! axis is recorded and coordinates are not rotated.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget, BumpMap, TextureAssetId,
    TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveReal};
use cadmpeg_ir::tessellation::{
    MeshColors, Meshed, ShadedTriangle, ShadedVertex, Tessellation, TessellationMesh,
    TessellationTriangleGroup, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Color, Edge, EdgeCarrier, Face, FaceLoops, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpRecord};
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;

use crate::brep::patch::Trims;
use crate::layers::Resource;
use crate::loss::UsdLossCode;
use crate::schema::curves::Batch;
use crate::schema::mesh::{MeshData, Normals};
use crate::schema::patch::PatchData;
use crate::schema::shading::{Bound, SurfaceShader};
use crate::schema::texture::SlotKind;
use crate::schema::xform::{local_transform, XformError};
use crate::schema::Issues;
use crate::stage::{Prim, Stage};
use crate::text::syntax::{Layer, MetaValue, Value};

mod brep;
mod physics;
mod physx;

/// Millimetres per metre.
const MILLIMETRES_PER_METRE: f64 = 1000.0;
/// `metersPerUnit` when a layer does not state it (spec §10.1).
const DEFAULT_METERS_PER_UNIT: f64 = 0.01;
/// Operation that charges prim names the model keeps.
const RETAIN_NAME: &str = "usd_prim_name";
/// Operation that charges tessellation arrays the model keeps.
const RETAIN_MESH: &str = "usd_mesh_arrays";
/// Bytes one tessellation vertex row holds.
const MESH_VERTEX_BYTES: usize = 48;
/// Bytes one tessellation triangle row holds.
const MESH_TRIANGLE_BYTES: usize = 12;
/// Bytes one texture-coordinate value holds.
const MESH_COORDINATE_BYTES: usize = 16;
/// Bytes one mesh color value holds.
const MESH_COLOR_BYTES: usize = 32;

/// The stage metrics of a layer (spec §10.1).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Metrics {
    /// Millimetres per scene unit.
    pub(crate) scale: f64,
    pub(crate) meters_per_unit: f64,
    /// Kilograms per scene mass unit (spec §16.1).
    pub(crate) kilograms_per_unit: f64,
    pub(crate) up_axis: UpAxis,
    pub(crate) default_prim: Option<String>,
    /// `metersPerUnit` is authored and is not a positive finite number.
    pub(crate) malformed_units: bool,
    /// `kilogramsPerUnit` is authored and is not a positive finite number.
    pub(crate) malformed_mass_units: bool,
    /// `upAxis` is authored and is not the token `Y` or `Z`.
    pub(crate) malformed_up_axis: bool,
}

fn layer_value<'l>(layer: &'l Layer, key: &str) -> Option<&'l Value> {
    layer.metadata.iter().rev().find_map(|item| {
        if item.key != key || item.list_op.is_some() {
            return None;
        }
        match &item.value {
            MetaValue::Value(value) => Some(value),
            _ => None,
        }
    })
}

/// The stage metrics `layer` states.
pub(crate) fn metrics(layer: &Layer) -> Metrics {
    let authored = layer_value(layer, "metersPerUnit").map(|value| match value {
        Value::Number(number) => Some(number.float),
        _ => None,
    });
    let (meters_per_unit, malformed_units) = match authored {
        None => (DEFAULT_METERS_PER_UNIT, false),
        Some(Some(value)) if value.is_finite() && value > 0.0 => (value, false),
        Some(_) => (DEFAULT_METERS_PER_UNIT, true),
    };
    let (kilograms_per_unit, malformed_mass_units) = match layer_value(layer, "kilogramsPerUnit") {
        None => (1.0, false),
        Some(Value::Number(number)) if number.float.is_finite() && number.float > 0.0 => {
            (number.float, false)
        }
        Some(_) => (1.0, true),
    };
    let text = |key| match layer_value(layer, key) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let (up_axis, malformed_up_axis) = match layer_value(layer, "upAxis") {
        None => (UpAxis::Y, false),
        Some(Value::String(axis)) if axis == "Y" => (UpAxis::Y, false),
        Some(Value::String(axis)) if axis == "Z" => (UpAxis::Z, false),
        Some(_) => (UpAxis::Y, true),
    };
    Metrics {
        scale: meters_per_unit * MILLIMETRES_PER_METRE,
        meters_per_unit,
        kilograms_per_unit,
        up_axis,
        default_prim: text("defaultPrim"),
        malformed_units,
        malformed_mass_units,
        malformed_up_axis,
    }
}

/// How a prim joins the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A transformable group.
    Group,
    Mesh,
    BasisCurves,
    NurbsCurves,
    NurbsPatch,
    /// A `BrepArray` prim (spec §17).
    BrepArray,
    /// An intrinsic primitive: placed, with no geometry transferred.
    Intrinsic,
    /// A prim the model does not carry: its subtree is skipped.
    Skipped,
    /// A prim another reader consumes: materials, shaders, subsets.
    Consumed,
}

/// The note on `target`, the direct binding of `prim`, where an inherited
/// preview binding takes priority over it.
fn outranked(stage: &Stage<'_>, prim: &Prim<'_>, target: &str) -> Option<String> {
    if crate::schema::shading::states_preview(prim) {
        return None;
    }
    let (preview, ancestor) = crate::schema::shading::inherited_preview(stage, prim, None)?;
    Some(format!(
        "{}: material:binding {target}, preview {preview} from {ancestor} takes priority",
        prim.path
    ))
}

fn role(type_name: Option<&str>) -> Role {
    match type_name {
        None | Some("Xform" | "Scope" | "SkelRoot") => Role::Group,
        Some("Mesh") => Role::Mesh,
        Some("BasisCurves") => Role::BasisCurves,
        Some("NurbsCurves") => Role::NurbsCurves,
        Some("NurbsPatch") => Role::NurbsPatch,
        Some(crate::brep::solid::PRIM_TYPE) => Role::BrepArray,
        Some(
            "Cube" | "Sphere" | "Cylinder" | "Cone" | "Capsule" | "Plane" | "Cylinder_1"
            | "Capsule_1",
        ) => Role::Intrinsic,
        Some("Material" | "Shader" | "NodeGraph" | "GeomSubset") => Role::Consumed,
        Some(_) => Role::Skipped,
    }
}

/// Per-decode counts that become loss notes.
#[derive(Default)]
struct Tallies {
    skipped_types: BTreeMap<String, usize>,
    /// Properties of group prims that no reader carries, by name.
    unread_properties: BTreeMap<String, usize>,
    intrinsic: BTreeMap<String, usize>,
    /// Wire edges and point shells of `BrepArray` prims, by prim.
    brep_elements: BTreeMap<String, usize>,
    /// Geometry subsets of `BrepArray` prims, by prim.
    brep_subsets: BTreeMap<String, usize>,
    /// Faces of `BrepArray` prims stated partial, with the reason.
    unstated_boundaries: Vec<String>,
    /// Transform-op stacks that break the op rules, with the reason.
    xform: Vec<String>,
    /// Transform-op stacks with no affine map that the decoder transfers,
    /// with the reason.
    xform_unread: Vec<String>,
    subdivision: usize,
    rejected_faces: usize,
    approximated_faces: usize,
    dropped_subsets: usize,
    dropped_normals: usize,
    dropped_primvars: BTreeSet<String>,
    rejected_curves: usize,
    unread_curves: usize,
    joint_properties: Vec<String>,
    /// `PhysX` properties that were not carried, by attribute path.
    solver_properties: Vec<String>,
    /// `UsdPhysics` body properties that were not carried, by attribute
    /// path.
    physics_properties: Vec<String>,
    /// Patches whose trim loops do not bound a face, with the reason.
    trims: Vec<String>,
    /// Patches whose trim loop directions disagree with their nesting.
    trim_regions: Vec<String>,
    /// Patches whose faces have no loop, with the reason.
    boundaries: Vec<String>,
    ranges: usize,
    display_colors: BTreeSet<String>,
    materials: BTreeSet<String>,
    binding_drops: BTreeSet<String>,
    /// Surface inputs whose texture coordinates were read in part.
    texture_mappings: BTreeSet<String>,
    /// Texture paths that name no package member or companion file.
    unlocated_textures: BTreeSet<String>,
    external: usize,
    metadata: BTreeMap<String, usize>,
    api_schemas: BTreeMap<String, usize>,
    /// Records given up whole, each named by the id of the record that its
    /// prim would define.
    given_up: Vec<GivenUpRecord>,
    /// The `record.dropped-with` notes of the records dropped only because
    /// they need a given-up record.
    dependents: Vec<LossNote>,
    /// The attribute paths of malformed values that a give-up names.
    charged: BTreeSet<String>,
}

/// Layer metadata keys the model reads (spec §4.3).
const LAYER_KEYS_READ: &[&str] = &[
    "upAxis",
    "metersPerUnit",
    "kilogramsPerUnit",
    "defaultPrim",
    "subLayers",
];
/// Applied API schemas whose properties the model reads.
const API_SCHEMAS_READ: &[&str] = &[
    "MaterialBindingAPI",
    "PhysicsRigidBodyAPI",
    "PhysicsMassAPI",
    "PhysicsCollisionAPI",
    "PhysicsMeshCollisionAPI",
    "PhysicsArticulationRootAPI",
    "PhysicsMaterialAPI",
    crate::brep::solid::VERTEX_POINT_API,
    crate::brep::solid::EDGE_CURVE_API,
    crate::brep::solid::SURFACE_API,
    crate::brep::solid::TRIM_CURVE_API,
];

/// Prefix of the multiple-apply drive schema, whose instances the joint
/// reader reads.
const DRIVE_API_PREFIX: &str = "PhysicsDriveAPI:";

/// Prim metadata keys the model or the stage reads (spec §4.4).
const PRIM_KEYS_READ: &[&str] = &[
    "kind",
    "apiSchemas",
    "active",
    "instanceable",
    "references",
    "payload",
    "inherits",
    "specializes",
    "variants",
    "variantSets",
    "documentation",
    "displayName",
];

struct Builder<'s, 'l, 'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    layers: &'s crate::layers::Layers<'a>,
    stage: &'s Stage<'l>,
    scale: f64,
    kilograms_per_unit: f64,
    ir: &'s mut CadIr,
    issues: Issues,
    tallies: Tallies,
    /// Definitions written, by key.
    definitions: BTreeSet<String>,
    /// The occurrences each definition places, by definition key; the stage's
    /// under `None`.
    owned: BTreeMap<Option<String>, Vec<cadmpeg_ir::ids::OccurrenceId>>,
    /// Definitions of the documents external arcs name, by identity.
    externals: BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, ProductDefinition>,
    /// Group prims folded into the B-rep of one `BrepArray` child, with the
    /// child, by path.
    folded: BTreeMap<String, usize>,
    /// Prototype ordinals by instance key.
    prototypes: BTreeMap<String, usize>,
    appearances: BTreeSet<String>,
    /// Material prims written as physical materials.
    physical_materials: BTreeSet<String>,
    colliders: BTreeSet<cadmpeg_ir::ids::ColliderId>,
    /// The asset of each image, by the identity of its file.
    assets: BTreeMap<String, cadmpeg_ir::assets::AssetId>,
    /// The images so far by the name that their asset identities hold.
    asset_names: BTreeMap<String, usize>,
    /// Definitions that own a body.
    bodied: BTreeSet<String>,
    /// Definitions whose geometry is a mesh.
    meshed: BTreeSet<String>,
    /// Joint prims, resolved after every occurrence exists.
    pending_joints: Vec<physics::PendingJoint>,
    /// The design joint feature stated for each joint.
    joint_features: BTreeMap<cadmpeg_ir::products::JointId, cadmpeg_ir::design::ids::FeatureId>,
    pending_physx: Vec<physx::PendingSettings>,
    admitted: u64,
    transferred: bool,
    /// Whether the stage holds joints that the decode depth leaves out of
    /// the design.
    joints_beyond_depth: bool,
}

/// Writes the model of the root layer stack of `layers` into `ir` and its
/// losses into `body`. Returns whether any geometry was transferred.
pub(crate) fn build<'a>(
    ctx: &DecodeContext<'a>,
    layers: &crate::layers::Layers<'a>,
    metrics: &Metrics,
    ir: &mut CadIr,
    body: &mut DecodeBody,
) -> Result<bool, CodecError> {
    let stage = crate::stage::compose(ctx, layers)?;
    let admitted = u64_from_index(ir.entity_count());
    let mut builder = Builder {
        ctx,
        layers,
        stage: &stage,
        scale: metrics.scale,
        kilograms_per_unit: metrics.kilograms_per_unit,
        ir,
        issues: Issues::default(),
        tallies: Tallies::default(),
        definitions: BTreeSet::new(),
        owned: BTreeMap::new(),
        externals: BTreeMap::new(),
        folded: BTreeMap::new(),
        prototypes: BTreeMap::new(),
        appearances: BTreeSet::new(),
        physical_materials: BTreeSet::new(),
        colliders: BTreeSet::new(),
        assets: BTreeMap::new(),
        asset_names: BTreeMap::new(),
        bodied: BTreeSet::new(),
        meshed: BTreeSet::new(),
        pending_joints: Vec::new(),
        joint_features: BTreeMap::new(),
        pending_physx: Vec::new(),
        admitted,
        transferred: false,
        joints_beyond_depth: false,
    };
    for prim in &stage.prims {
        let preview = crate::schema::shading::states_preview(prim);
        if prim.in_instance.is_some() {
            let outranked = crate::schema::shading::direct_binding(prim)
                .and_then(|(target, _)| outranked(&stage, prim, &target));
            builder.tallies.binding_drops.extend(outranked);
        }
        for name in prim.property_names() {
            if !name.starts_with("material:binding") || name == "material:binding:physics" {
                continue;
            }
            let dropped = name.starts_with("material:binding:")
                && !matches!(
                    name,
                    "material:binding:preview" | "material:binding:physics"
                );
            let mut targets = prim.relationship_targets(name);
            let unmapped = targets.is_empty()
                && matches!(name, "material:binding" | "material:binding:preview");
            if dropped || (preview && name == "material:binding") || unmapped {
                if targets.is_empty() {
                    targets = prim.authored_relationship_targets(name);
                }
                if !targets.is_empty() {
                    builder.tallies.binding_drops.insert(format!(
                        "{}: {name} -> {}",
                        prim.path,
                        joined(targets)
                    ));
                }
            }
        }
    }
    for root in stage.roots.clone() {
        builder.prim(root, None, Transform::identity())?;
    }
    let stated_occurrences: BTreeSet<&str> = builder
        .ir
        .model
        .occurrences
        .iter()
        .map(|record| record.id.as_str())
        .collect();
    let mut stated: BTreeSet<&str> = builder
        .ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| binding.source_entity_id.as_deref())
        .collect();
    stated.extend(
        builder
            .folded
            .values()
            .filter_map(|index| stage.prims.get(*index).map(|prim| prim.path.as_str())),
    );
    for prim in &stage.prims {
        if prim.in_instance.is_some() || stated.contains(prim.path.as_str()) {
            continue;
        }
        if stated_occurrences.contains(crate::ids::occurrence(&prim.path).as_str()) {
            continue;
        }
        if let Some((material, _)) = crate::schema::shading::direct_binding(prim) {
            builder
                .tallies
                .binding_drops
                .insert(format!("{}: material {material}", prim.path));
        }
    }
    builder.own_occurrences()?;
    let pending = std::mem::take(&mut builder.pending_joints);
    builder.joints(pending)?;
    builder.finish_physx()?;
    let transferred = builder.transferred;
    let joints_beyond_depth = builder.joints_beyond_depth;
    let issues = std::mem::take(&mut builder.issues);
    let tallies = std::mem::take(&mut builder.tallies);
    builder.ir.finalize();
    let layer_keys: BTreeSet<&str> = layers
        .root()
        .metadata
        .iter()
        .map(|item| item.key.as_str())
        .filter(|key| !LAYER_KEYS_READ.contains(key))
        .collect();
    if !layer_keys.is_empty() {
        body.losses
            .push(UsdLossCode::MetadataNotTransferred.note(format!(
                "layer metadata was not transferred: {}",
                joined(layer_keys.into_iter().map(str::to_owned))
            )));
    }
    body.losses.extend(layers.losses.iter().cloned());
    if !layers.unavailable.is_empty() {
        body.losses
            .push(UsdLossCode::CompositionLayerUnavailable.note(format!(
            "{} named layers did not open: {}",
            layers.unavailable.len(),
            joined(
                layers
                    .unavailable
                    .iter()
                    .map(|(asset, reason)| format!("{asset} ({reason})"))
            )
        )));
    }
    body.losses.extend(composition_losses(&stage));
    body.losses.extend(tally_losses(&tallies, &issues, metrics));
    if joints_beyond_depth {
        body.source_holds(ArenaClass::Design);
    }
    Ok(transferred)
}

impl Builder<'_, '_, '_, '_> {
    /// Lists each definition's occurrences on it, and adds the stage, which
    /// places the root prims, and the documents external arcs name.
    fn own_occurrences(&mut self) -> Result<(), CodecError> {
        let mut owned = std::mem::take(&mut self.owned);
        let roots = owned.remove(&None);
        let by_id: BTreeMap<_, _> = owned
            .into_iter()
            .filter_map(|(key, occurrences)| Some((crate::ids::definition(&key?), occurrences)))
            .collect();
        for definition in &mut self.ir.model.product_definitions {
            if let Some(occurrences) = by_id.get(&definition.id) {
                definition.occurrences.clone_from(occurrences);
            }
        }
        if let Some(roots) = roots {
            let mut stage =
                ProductDefinition::root(crate::ids::stage(), ExternalDocument::default());
            stage.occurrences = roots;
            self.ir.model.product_definitions.push(stage);
            self.admit("usd_definition")?;
        }
        let externals = std::mem::take(&mut self.externals);
        self.ir
            .model
            .product_definitions
            .extend(externals.into_values());
        Ok(())
    }

    fn admit(&mut self, operation: &'static str) -> Result<(), CodecError> {
        self.ctx.admit_entities(
            u64_from_index(self.ir.entity_count()),
            &mut self.admitted,
            operation,
        )
    }

    /// The definition key of a prim: its path, or for a prim inside an
    /// instance, its prototype and relative path. An instance prim whose own
    /// opinions only place it shares the definition of its prototype.
    fn definition_key(&mut self, prim: &Prim<'_>) -> String {
        let (key, relative) = match (&prim.in_instance, &prim.instance_key) {
            (Some((root, relative)), _) => (
                self.stage
                    .prims
                    .get(*root)
                    .and_then(|root| root.instance_key.clone())
                    .unwrap_or_default(),
                Some(relative.as_str()),
            ),
            (None, Some(key)) if places_only(prim) => (key.clone(), None),
            _ => return prim.path.clone(),
        };
        let next = self.prototypes.len();
        let ordinal = *self.prototypes.entry(key).or_insert(next);
        match relative {
            Some(relative) => format!("prototype{ordinal}/{relative}"),
            None => format!("prototype{ordinal}"),
        }
    }

    /// Adds the occurrence of prim `index`, which the definition `owner` (the
    /// stage when `None`) places, and, the first time its definition is
    /// written, the occurrences of its descendants. Returns whether an
    /// occurrence was added.
    fn prim(
        &mut self,
        index: usize,
        owner: Option<&str>,
        parent_world: Transform,
    ) -> Result<bool, CodecError> {
        let stage = self.stage;
        let Some(prim) = stage.prims.get(index) else {
            return Ok(false);
        };
        if physx::is_scene_type(prim.type_name()) {
            self.scene(prim)?;
            return Ok(false);
        }
        if let Some(kind) = prim
            .type_name()
            .and_then(crate::schema::physics::JointType::of)
        {
            let data = crate::schema::physics::joint(prim, kind, &mut self.issues);
            self.pending_joints.push(physics::PendingJoint {
                path: prim.path.clone(),
                data,
            });
            return Ok(false);
        }
        let role = role(prim.type_name());
        match role {
            Role::Skipped => {
                let name = prim.type_name().unwrap_or("untyped").to_owned();
                *self.tallies.skipped_types.entry(name).or_default() += 1;
                return Ok(false);
            }
            Role::Consumed => return Ok(false),
            Role::Mesh | Role::NurbsPatch if brep::is_fallback(stage, prim, &mut self.issues) => {
                return Ok(false);
            }
            Role::Group if holds_only_shading(stage, prim) => {
                for child in prim.children.clone() {
                    self.collect_unplaced(child)?;
                }
                return Ok(false);
            }
            _ => {}
        }
        if role == Role::Group {
            if let Some(source) = brep::folded(stage, prim, &mut self.issues) {
                self.folded.insert(prim.path.clone(), source);
            }
        }
        let local = match local_transform(prim, &mut self.issues) {
            Ok(local) => local,
            Err(error) => {
                let (tally, reason) = match error {
                    XformError::Malformed(reason) => (&mut self.tallies.xform, reason),
                    XformError::Unread(reason) => (&mut self.tallies.xform_unread, reason),
                };
                tally.push(format!("{}: {reason}", prim.path));
                crate::schema::xform::LocalTransform {
                    matrix: Transform::identity(),
                    resets_stack: false,
                }
            }
        };
        let placement = if local.resets_stack {
            let relative = parent_world
                .try_inverse_affine()
                .and_then(|inverse| inverse.compose(local.matrix));
            relative.unwrap_or_else(|error| {
                self.tallies.xform_unread.push(format!(
                    "{}: the inverse of the parent transform is not usable: {error}",
                    prim.path
                ));
                local.matrix
            })
        } else {
            local.matrix
        };
        let world = parent_world.compose(placement).unwrap_or_else(|_| {
            self.tallies.xform_unread.push(format!(
                "{}: the transform composed with those of its parents is not finite",
                prim.path
            ));
            parent_world
        });
        let transform = self.transform(placement).unwrap_or_else(|| {
            self.tallies
                .xform_unread
                .push(format!("{}: the transform is not finite", prim.path));
            Transform::identity()
        });
        for schema in crate::schema::physx::applied(prim) {
            if !API_SCHEMAS_READ.contains(&schema)
                && !schema.starts_with(DRIVE_API_PREFIX)
                && crate::schema::physx::holder(crate::schema::physx::split(schema).0).is_none()
            {
                *self
                    .tallies
                    .api_schemas
                    .entry(schema.to_owned())
                    .or_default() += 1;
            }
        }
        for site in &prim.sites {
            for item in site.metadata {
                if !PRIM_KEYS_READ.contains(&item.key.as_str()) {
                    *self.tallies.metadata.entry(item.key.clone()).or_default() += 1;
                }
            }
        }
        if let Some(owner) = owner {
            if self.primitive_collider(prim, owner, placement)? {
                return Ok(false);
            }
        }
        let definition = self.definition_key(prim);
        let visibility = crate::schema::token(prim, "visibility", &mut self.issues);
        let purpose = crate::schema::token(prim, "purpose", &mut self.issues);
        let visible = (visibility.as_deref() == Some("invisible")
            || matches!(purpose.as_deref(), Some("guide" | "proxy")))
        .then_some(false);
        let first = self.definitions.insert(definition.clone());
        if first {
            self.definition(prim, role, &definition)?;
        }
        let folded = self.folded.contains_key(&prim.path);
        self.ctx
            .retain_bytes(u64_from_index(prim.name.len()), RETAIN_NAME)?;
        let id = crate::ids::occurrence(&prim.path);
        let mut occurrence = Occurrence::new(
            id.clone(),
            crate::ids::definition(&definition),
            Some(transform),
        );
        occurrence.name = Some(display_name(prim).to_owned());
        occurrence.visible = visible;
        self.ir.model.occurrences.push(occurrence);
        self.owned
            .entry(owner.map(str::to_owned))
            .or_default()
            .push(id);
        self.admit("usd_occurrence")?;
        self.occurrence_material(prim)?;
        let owner = if self.bodied.contains(&definition) {
            physics::PhysicsOwner::Body
        } else if self.meshed.contains(&definition) {
            physics::PhysicsOwner::Mesh
        } else {
            physics::PhysicsOwner::Occurrence
        };
        self.physics_apis(prim, &definition, owner)?;
        // A definition another instance already wrote states its prototype's
        // descendants once, in it.
        if !first {
            return Ok(true);
        }
        for (arc, external) in prim.external.iter().enumerate() {
            let prototype =
                crate::ids::external_definition(&external.asset, external.prim_path.as_deref());
            if !self.externals.contains_key(&prototype) {
                let mut document = ExternalDocument::path(external.asset.clone());
                if let Some(object) = &external.prim_path {
                    document = document.with_object(object.clone());
                }
                let mut definition =
                    ProductDefinition::new(prototype.clone(), Storage::External(document));
                definition.source_name = NonBlankString::new(external.asset.clone())
                    .map(|asset| asset.as_str().to_owned());
                self.externals.insert(prototype.clone(), definition);
                self.admit("usd_definition")?;
            }
            let id = crate::ids::external_occurrence(&prim.path, arc);
            let mut occurrence =
                Occurrence::new(id.clone(), prototype, Some(Transform::identity()));
            occurrence.name = Some(external.asset.clone());
            self.ir.model.occurrences.push(occurrence);
            self.owned
                .entry(Some(definition.clone()))
                .or_default()
                .push(id);
            self.tallies.external += 1;
            self.admit("usd_occurrence")?;
        }
        for child in prim.children.clone() {
            if folded
                && !stage.prims.get(child).is_some_and(|child| {
                    crate::schema::physics::is_primitive_collider(child, &mut self.issues)
                })
            {
                continue;
            }
            self.prim(child, Some(&definition), world)?;
        }
        Ok(true)
    }

    /// An occurrence transform: `matrix` with its translation in millimetres.
    fn transform(&self, matrix: Transform) -> Option<Transform> {
        matrix.scaled_translation(PositiveReal::new(self.scale)?)
    }

    /// The text of a give-up whose record the reads begun at `since` were to
    /// build: `error`, then the malformed values those reads recorded. The
    /// give-up is the one report entry of each such value.
    fn charge_malformed(&mut self, since: usize, error: impl std::fmt::Display) -> String {
        let malformed = self.issues.malformed.get(since..).unwrap_or_default();
        if malformed.is_empty() {
            return error.to_string();
        }
        let text = format!(
            "{error}; these values do not have their declared type: {}",
            joined(
                malformed
                    .iter()
                    .map(|(path, reason)| format!("{path} ({reason})"))
            )
        );
        self.tallies
            .charged
            .extend(malformed.iter().map(|(path, _)| path.clone()));
        text
    }

    fn point(&self, [x, y, z]: [f64; 3]) -> Option<FinitePoint3> {
        FinitePoint3::new(Point3::new(x * self.scale, y * self.scale, z * self.scale))
    }

    /// Writes the definition of `prim` and its geometry.
    fn definition(&mut self, prim: &Prim<'_>, role: Role, key: &str) -> Result<(), CodecError> {
        let kind = match role {
            Role::Mesh
            | Role::BasisCurves
            | Role::NurbsCurves
            | Role::NurbsPatch
            | Role::BrepArray => ProductDefinitionKind::Object,
            _ => match prim.metadata_text("kind") {
                Some("component" | "assembly" | "subcomponent") => ProductDefinitionKind::Part,
                _ => ProductDefinitionKind::Group,
            },
        };
        let bodies = match (role, self.folded.get(&prim.path).copied()) {
            (Role::Group, Some(source)) => {
                let stage = self.stage;
                let mut fallbacks = Vec::new();
                for child in prim.children.iter().copied() {
                    let primitive = stage.prims.get(child).is_some_and(|child| {
                        crate::schema::physics::is_primitive_collider(child, &mut self.issues)
                    });
                    if child != source && !primitive {
                        fallbacks.push(child);
                    }
                }
                match stage.prims.get(source) {
                    Some(source_prim) => {
                        let start = self.ir.geometry.bodies.len();
                        let bodies = self.brep_array(source_prim, &fallbacks, key, true)?;
                        let local = local_transform(source_prim, &mut self.issues)
                            .ok()
                            .filter(|local| local.matrix != Transform::identity())
                            .and_then(|local| self.transform(local.matrix));
                        for body in &mut self.ir.geometry.bodies[start..] {
                            body.transform = local;
                            body.name = Some(definition_name(prim, key).to_owned());
                        }
                        bodies
                    }
                    None => Vec::new(),
                }
            }
            (Role::BrepArray, _) => self.brep_array(prim, &[], key, false)?,
            _ => self.single_body(prim, role, key)?.into_iter().collect(),
        };
        if matches!(
            role,
            Role::Mesh | Role::BasisCurves | Role::NurbsCurves | Role::NurbsPatch
        ) {
            self.unconsumed_primvars(prim, role);
        }
        if role == Role::Group {
            self.unread_group_properties(prim);
        }
        if !bodies.is_empty() {
            self.bodied.insert(key.to_owned());
        }
        self.ir.model.product_definitions.push(ProductDefinition {
            id: crate::ids::definition(key),
            kind: Some(kind),
            source_name: Some(definition_name(prim, key).to_owned()),
            label: None,
            description: prim.metadata_text("documentation").map(str::to_owned),
            part_number: None,
            title: None,
            bom_properties: BTreeMap::new(),
            generated_from: None,
            bodies,
            native_ref: None,
            storage: cadmpeg_ir::products::Storage::Embedded,
            occurrences: Vec::new(),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            units: None,
            general_tolerance: None,
            unstated: None,
            active: None,
        });
        self.admit("usd_definition")
    }

    /// The body of a geometry prim of `role` other than a `BrepArray`.
    fn single_body(
        &mut self,
        prim: &Prim<'_>,
        role: Role,
        key: &str,
    ) -> Result<Option<cadmpeg_ir::ids::BodyId>, CodecError> {
        Ok(match role {
            Role::Mesh => self.mesh(prim, key)?,
            Role::BasisCurves => {
                let since = self.issues.malformed.len();
                let curves = crate::schema::curves::basis_curves(prim, &mut self.issues);
                self.curves(prim, key, curves, since)?
            }
            Role::NurbsCurves => {
                let since = self.issues.malformed.len();
                let curves = crate::schema::curves::nurbs_curves(prim, &mut self.issues);
                self.curves(prim, key, curves, since)?
            }
            Role::NurbsPatch => self.patch(prim, key)?,
            Role::Intrinsic => match crate::schema::intrinsic::records(prim, &mut self.issues) {
                Ok(records) => match self.brep_body(prim, key, &records)? {
                    Ok(body) => Some(body),
                    Err(reason) => {
                        let name = format!("{}: {reason}", prim.path);
                        *self.tallies.intrinsic.entry(name).or_default() += 1;
                        None
                    }
                },
                Err(reason) => {
                    let name = format!("{}: {reason}", prim.path);
                    *self.tallies.intrinsic.entry(name).or_default() += 1;
                    None
                }
            },
            Role::Group | Role::Skipped | Role::Consumed | Role::BrepArray => None,
        })
    }

    /// Tallies the properties of group prim `prim` that no reader carries.
    /// Its primvars join the primvar tally.
    fn unread_group_properties(&mut self, prim: &Prim<'_>) {
        for name in prim.property_names() {
            if group_property_read(prim, name) {
                continue;
            }
            if name.starts_with("primvars:") {
                self.tallies.dropped_primvars.insert(name.to_owned());
            } else {
                *self
                    .tallies
                    .unread_properties
                    .entry(name.to_owned())
                    .or_default() += 1;
            }
        }
    }

    /// Records the primvars of a geometry prim that the model does not carry.
    fn unconsumed_primvars(&mut self, prim: &Prim<'_>, role: Role) {
        let coordinates = if role == Role::Mesh {
            crate::schema::mesh::texture_coordinate_primvars(prim)
        } else {
            Vec::new()
        };
        for name in prim.property_names() {
            let Some(primvar) = name.strip_prefix("primvars:") else {
                continue;
            };
            let consumed = matches!(primvar, "displayColor" | "displayOpacity")
                || (role == Role::Mesh && matches!(primvar, "normals" | "normals:indices"))
                || coordinates.contains(&name);
            if !consumed && !primvar.ends_with(":indices") {
                self.tallies.dropped_primvars.insert(name.to_owned());
            }
        }
        if prim.has_attribute("widths") {
            self.tallies.dropped_primvars.insert("widths".to_owned());
        }
    }

    /// The color space that a gprim's `primvars:displayColor` is stated in.
    fn display_color_space(&mut self, prim: &Prim<'_>) -> crate::color::ColorSpace {
        if prim.has_attribute("primvars:displayColor") {
            crate::color::color_space(self.stage, prim, "primvars:displayColor", &mut self.issues)
        } else {
            crate::color::ColorSpace::Linear
        }
    }

    /// The body color a gprim's constant display color states.
    fn display_color(&mut self, prim: &Prim<'_>) -> Option<Color> {
        let space = self.display_color_space(prim);
        if space == crate::color::ColorSpace::Unsupported {
            return None;
        }
        let (color, dropped) = crate::schema::mesh::display_color(prim, &mut self.issues);
        if dropped {
            self.tallies.display_colors.insert(prim.path.clone());
        }
        color.and_then(|values| color_from_values(values, Some(space)))
    }

    fn body(&mut self, prim: &Prim<'_>, key: &str, kind: BodyKind) {
        let color = self.display_color(prim);
        self.ir.geometry.bodies.push(Body {
            id: crate::ids::body(key),
            kind,
            transform: None,
            name: Some(definition_name(prim, key).to_owned()),
            color,
            visible: None,
            unstated: None,
        });
    }

    fn mesh(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
    ) -> Result<Option<cadmpeg_ir::ids::BodyId>, CodecError> {
        let since = self.issues.malformed.len();
        let mesh = match crate::schema::mesh::read(self.stage, prim, &mut self.issues) {
            Ok(mesh) => mesh,
            Err(cause) => {
                if prim.external.is_empty() {
                    self.give_up_unread_mesh(key, cause, since);
                }
                return Ok(None);
            }
        };
        let Some((tessellation, color)) = self.mesh_tessellation(prim, key, &mesh)? else {
            return Ok(None);
        };
        self.ir
            .model
            .tessellations
            .push(tessellation.with_of(Meshed::Definition {
                definition: crate::ids::definition(key),
                name: None,
                color,
                visible: None,
            }));
        self.meshed.insert(key.to_owned());
        for subset in &mesh.subsets {
            self.subset_material(&subset.path, key)?;
        }
        self.transferred = true;
        self.admit("usd_mesh")?;
        Ok(None)
    }

    /// The tessellation `key` of `mesh`, which mesh `prim` states, with its
    /// constant display color. Charges what the model keeps of the mesh and
    /// records what it does not. A mesh with no tessellation is given up.
    fn mesh_tessellation(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        mesh: &MeshData,
    ) -> Result<Option<(Tessellation, Option<Color>)>, CodecError> {
        let coordinate_values: usize = mesh
            .texture_coordinates
            .iter()
            .map(|set| set.values.len())
            .sum();
        // A color space that no conversion reaches leaves the mesh uncolored.
        let space = match self.display_color_space(prim) {
            crate::color::ColorSpace::Unsupported => None,
            space => Some(space),
        };
        self.ctx.retain_bytes(
            u64_from_index(
                mesh.points.len() * MESH_VERTEX_BYTES
                    + mesh.triangles.len() * MESH_TRIANGLE_BYTES
                    + coordinate_values * MESH_COORDINATE_BYTES
                    + mesh
                        .colors
                        .as_ref()
                        .map_or(0, |(_, values)| values.len() * MESH_COLOR_BYTES),
            ),
            RETAIN_MESH,
        )?;
        for name in &mesh.dropped_texture_coordinates {
            self.tallies
                .dropped_primvars
                .insert(format!("primvars:{name}"));
        }
        self.tallies.rejected_faces += mesh.rejected_faces;
        self.tallies.approximated_faces += mesh.approximated_faces;
        self.tallies.dropped_subsets += mesh.dropped_subsets.len();
        if mesh.dropped_normals {
            self.tallies.dropped_normals += 1;
        }
        if mesh.subdivision.is_some() {
            self.tallies.subdivision += 1;
        }
        let tessellation = match self.tessellation(key, mesh, space) {
            Ok(tessellation) => tessellation,
            Err(reason) => {
                self.give_up_mesh(key, Cause::Undecoded, reason, &mesh.subsets);
                return Ok(None);
            }
        };
        for name in &mesh.dropped_colors {
            self.tallies
                .display_colors
                .insert(format!("{}:primvars:{name}", prim.path));
        }
        let color = mesh
            .color
            .and_then(|values| color_from_values(values, space));
        Ok(Some((tessellation, color)))
    }

    /// Gives up the tessellation `key` of a mesh that states no surface, for
    /// `cause`. The reads begun at `since` read the mesh.
    fn give_up_unread_mesh(&mut self, key: &str, cause: Cause, since: usize) {
        let error = self.charge_malformed(
            since,
            "the mesh states no points, or no face of three points",
        );
        self.give_up_mesh(key, cause, error, &[]);
    }

    /// Gives up the tessellation that a mesh prim would define for `key`,
    /// for `cause` with the text `error`, and drops with it each appearance
    /// binding that would target it.
    fn give_up_mesh(
        &mut self,
        key: &str,
        cause: Cause,
        error: impl std::fmt::Display,
        subsets: &[crate::schema::mesh::Subset],
    ) {
        let tessellation = crate::ids::tessellation(key);
        self.tallies
            .given_up
            .push(GivenUpRecord::new(&tessellation, cause, error));
        for subset in subsets {
            if let Some(prim) = self.stage.find(&subset.path) {
                let binding = crate::ids::subset_binding(key, &subset.path);
                self.drop_binding_with(prim, binding, &tessellation);
            }
        }
    }

    /// Records that the appearance binding `binding`, which the material of
    /// `prim` would state, is dropped with `tessellation`.
    fn drop_binding_with(
        &mut self,
        prim: &Prim<'_>,
        binding: cadmpeg_ir::ids::AppearanceBindingId,
        tessellation: &cadmpeg_ir::tessellation::TessellationId,
    ) {
        let bound = crate::schema::shading::direct_binding(prim).map(|(target, _)| {
            crate::schema::shading::material(self.stage, &target, &mut Issues::default())
        });
        if matches!(bound, Some(Bound::Surface(_))) {
            self.tallies
                .dependents
                .push(dropped_with(binding, tessellation));
        }
    }

    fn tessellation(
        &self,
        key: &str,
        mesh: &MeshData,
        space: Option<crate::color::ColorSpace>,
    ) -> Result<Tessellation, String> {
        let points: Vec<FinitePoint3> = mesh
            .points
            .iter()
            .map(|point| self.point(*point))
            .collect::<Option<_>>()
            .ok_or("a point is not finite")?;
        let normal = |[x, y, z]: [f64; 3]| FiniteVector3::new(Vector3::new(x, y, z));
        let lanes = match &mesh.normals {
            Normals::None => TessellationMesh::List {
                vertices: points,
                triangles: mesh.triangles.clone(),
            },
            Normals::Vertex(normals) => TessellationMesh::ShadedList {
                vertices: points
                    .into_iter()
                    .zip(normals.iter())
                    .map(|(position, value)| {
                        normal(*value).map(|normal| ShadedVertex { position, normal })
                    })
                    .collect::<Option<_>>()
                    .ok_or("a normal is not finite")?,
                triangles: mesh.triangles.clone(),
            },
            Normals::Corner(normals) => TessellationMesh::CornerShadedList {
                vertices: points,
                triangles: mesh
                    .triangles
                    .iter()
                    .zip(normals.chunks_exact(3))
                    .map(|(corners, values)| {
                        Some(ShadedTriangle {
                            corners: *corners,
                            normals: [normal(values[0])?, normal(values[1])?, normal(values[2])?],
                        })
                    })
                    .collect::<Option<_>>()
                    .ok_or("a normal is not finite")?,
            },
        };
        let mut groups: Vec<TessellationTriangleGroup> = mesh
            .subsets
            .iter()
            .map(|subset| {
                TessellationTriangleGroup::new(Some(subset.path.clone()), subset.triangles.clone())
            })
            .collect();
        if !groups.is_empty() {
            // The triangles no subset claims are one unnamed group, so that
            // the groups partition the mesh.
            let claimed: BTreeSet<u32> = groups
                .iter()
                .flat_map(|group| group.triangles.iter().copied())
                .collect();
            let rest: Vec<u32> = (0..u32::try_from(mesh.triangles.len())
                .map_err(|_| "the mesh has more than 2^32 triangles")?)
                .filter(|triangle| !claimed.contains(triangle))
                .collect();
            if !rest.is_empty() {
                groups.push(TessellationTriangleGroup::new(None, rest));
            }
        }
        let coordinates = mesh
            .texture_coordinates
            .iter()
            .map(|set| {
                let name = NonBlankString::new(set.name.clone())
                    .ok_or("a texture-coordinate primvar has an empty name")?;
                let values = set
                    .values
                    .iter()
                    .map(|[u, v]| FinitePoint2::new(Point2::new(*u, *v)))
                    .collect::<Option<_>>()
                    .ok_or("a texture coordinate is not finite")?;
                Ok(TextureCoordinates {
                    name,
                    addressing: if set.per_vertex {
                        TextureCoordinateAddressing::Vertex
                    } else {
                        TextureCoordinateAddressing::Corner
                    },
                    values,
                })
            })
            .collect::<Result<Vec<_>, &str>>()?;
        let colors = match (mesh.colors.as_ref(), space) {
            (Some((addressing, values)), Some(space)) => Some(MeshColors {
                addressing: *addressing,
                values: values
                    .iter()
                    .map(|value| color_from_values(*value, Some(space)))
                    .collect::<Option<_>>()
                    .ok_or("a color is not a unit fraction")?,
            }),
            _ => None,
        };
        Tessellation::from_parts(crate::ids::tessellation(key), lanes, Vec::new())
            .and_then(|tessellation| tessellation.with_triangle_groups(groups))
            .and_then(|tessellation| tessellation.with_texture_coordinates(coordinates))
            .and_then(|tessellation| tessellation.with_colors(colors))
            .map_err(|error| error.to_string())
    }

    fn occurrence_material(&mut self, prim: &Prim<'_>) -> Result<(), CodecError> {
        let Some((path, outer)) = crate::schema::shading::direct_binding(prim) else {
            return Ok(());
        };
        let Some(surface) = self.bound_surface(prim, &path) else {
            return Ok(());
        };
        self.bind_surface(
            &surface,
            crate::ids::appearance_binding(&prim.path),
            AppearanceTarget::Occurrence(crate::ids::occurrence(&prim.path)),
            Some(if outer {
                AppearancePrecedence::Outer
            } else {
                AppearancePrecedence::Nearest
            }),
            &prim.path,
        )
    }

    /// The surface of the material `target`, which `prim` binds. Records the
    /// binding as dropped where an inherited preview binding takes its place,
    /// or where the model reads no surface of the material.
    ///
    /// A preview binding outside the instance that holds `prim` applies to that
    /// instance only, so the definition keeps the binding of `prim`.
    fn bound_surface(&mut self, prim: &Prim<'_>, target: &str) -> Option<SurfaceShader> {
        if let Some(note) = outranked(self.stage, prim, target) {
            self.tallies.binding_drops.insert(note);
            let root = prim.in_instance.as_ref().map(|(root, _)| *root);
            if root.is_none()
                || crate::schema::shading::inherited_preview(self.stage, prim, root).is_some()
            {
                return None;
            }
        }
        match crate::schema::shading::material(self.stage, target, &mut self.issues) {
            Bound::Surface(surface) => Some(surface),
            Bound::Other(path) => {
                self.tallies
                    .binding_drops
                    .insert(format!("{}: material {path}", prim.path));
                None
            }
        }
    }

    /// Whether the binding of `parent`, which is stronger than those of its
    /// descendants, takes the place of the binding of its subset `child` in
    /// one definition. Records the binding that it drops.
    fn covers_subset(&mut self, parent: &Prim<'_>, child: &Prim<'_>) -> bool {
        use crate::schema::shading::{direct_binding, states_preview};
        let (Some((covering, true)), Some((own, _))) =
            (direct_binding(parent), direct_binding(child))
        else {
            return false;
        };
        if states_preview(child) && !states_preview(parent) {
            return false;
        }
        self.tallies.binding_drops.insert(format!(
            "{}: material {own}, material {covering} from {} takes priority",
            child.path, parent.path
        ));
        true
    }

    /// Binds the appearance of `surface` to `target` for the prim at
    /// `source`.
    fn bind_surface(
        &mut self,
        surface: &SurfaceShader,
        id: cadmpeg_ir::ids::AppearanceBindingId,
        target: AppearanceTarget,
        precedence: Option<AppearancePrecedence>,
        source: &str,
    ) -> Result<(), CodecError> {
        let appearance = self.appearance(surface)?;
        self.bind(appearance, id, target, precedence, source)
    }

    /// Binds `appearance` to `target` for the prim at `source`.
    fn bind(
        &mut self,
        appearance: cadmpeg_ir::ids::AppearanceId,
        id: cadmpeg_ir::ids::AppearanceBindingId,
        target: AppearanceTarget,
        precedence: Option<AppearancePrecedence>,
        source: &str,
    ) -> Result<(), CodecError> {
        self.ir.model.appearance_bindings.push(AppearanceBinding {
            precedence,
            source_entity_id: Some(source.to_owned()),
            ..AppearanceBinding::new(id, target, appearance)
        });
        self.admit("usd_appearance")
    }

    /// The appearance of `surface`, added on first use.
    fn appearance(
        &mut self,
        surface: &SurfaceShader,
    ) -> Result<cadmpeg_ir::ids::AppearanceId, CodecError> {
        if !surface.connected.is_empty() {
            self.tallies.materials.insert(surface.material.clone());
        }
        if self.appearances.insert(surface.material.clone()) {
            let mut record = surface_appearance(surface);
            record.textures = self.textures(surface)?;
            record.library_id = self.module(surface);
            self.ir.model.appearances.push(record);
        }
        Ok(crate::ids::appearance(&surface.material))
    }

    /// Binds the material that the geometry subset at `path` binds to its
    /// triangle group of the tessellation of definition `key`.
    fn subset_material(&mut self, path: &str, key: &str) -> Result<(), CodecError> {
        let Some(subset) = self.stage.find(path) else {
            return Ok(());
        };
        let Some((target, _)) = crate::schema::shading::direct_binding(subset) else {
            return Ok(());
        };
        let Some(surface) = self.bound_surface(subset, &target) else {
            return Ok(());
        };
        self.bind_surface(
            &surface,
            crate::ids::subset_binding(key, path),
            AppearanceTarget::TriangleGroup {
                tessellation: crate::ids::tessellation(key),
                group: path.to_owned(),
            },
            None,
            path,
        )
    }

    /// The MDL module of `surface`: the path from the input of the file it
    /// names, or the path as written for a module of a package or of the MDL
    /// search path.
    fn module(&self, surface: &SurfaceShader) -> Option<String> {
        let (path, layer) = surface.module.as_ref()?;
        Some(match self.layers.texture(self.ctx, *layer, path) {
            Resource::Located(_) => self.layers.path_from_input(*layer, path),
            Resource::Unlocated if path.starts_with("./") || path.starts_with("../") => {
                self.layers.path_from_input(*layer, path)
            }
            Resource::Embedded { .. } | Resource::Unlocated => path.clone(),
        })
    }

    /// The texture references of `surface`, with an asset for each image
    /// file that the model does not hold yet.
    fn textures(&mut self, surface: &SurfaceShader) -> Result<Vec<TextureRef>, CodecError> {
        let mut out = Vec::new();
        for slot in &surface.textures {
            let texture = &slot.texture;
            let resource = self.layers.texture(self.ctx, texture.layer, &texture.file);
            let path = self.layers.path_from_input(texture.layer, &texture.file);
            let identity = match &resource {
                Resource::Embedded { id, .. } | Resource::Located(id) => id.clone(),
                Resource::Unlocated => {
                    self.tallies.unlocated_textures.insert(path.clone());
                    path.clone()
                }
            };
            let known = self.assets.get(&identity).cloned();
            let asset = known.clone().unwrap_or_else(|| {
                let name = match &resource {
                    Resource::Embedded { name, .. } => format!("[{name}]"),
                    Resource::Located(_) | Resource::Unlocated => texture.file.clone(),
                };
                let count = self.asset_names.entry(name.clone()).or_default();
                let asset = crate::ids::asset(&name, *count);
                *count += 1;
                self.assets.insert(identity.clone(), asset.clone());
                asset
            });
            if known.is_none() {
                let content = match resource {
                    Resource::Embedded { package, name, .. } => {
                        let bytes = package.snapshot.open(self.ctx, &name)?.window();
                        self.ctx.retain_bytes(
                            u64_from_index(bytes.len()),
                            "retain USD texture image",
                        )?;
                        AssetData::new(bytes.to_vec()).map(|data| AssetContent::Embedded { data })
                    }
                    Resource::Located(_) | Resource::Unlocated => {
                        NonBlankString::new(path).map(|uri| AssetContent::External { uri })
                    }
                };
                let Some(content) = content else {
                    self.tallies.materials.insert(surface.material.clone());
                    continue;
                };
                self.ctx.charge_entities(1, "usd_texture_asset")?;
                let name = texture
                    .file
                    .rsplit(['/', '\\'])
                    .next()
                    .and_then(|name| NonBlankString::new(name.to_owned()));
                self.ir.model.assets.push(Asset {
                    id: asset.clone(),
                    name,
                    media_type: image_media_type(&texture.file)
                        .and_then(|media| NonBlankString::new(media.to_owned())),
                    content,
                    native_ref: None,
                });
            }
            if !texture.mapped {
                self.tallies
                    .texture_mappings
                    .insert(format!("{}.{}", surface.material, slot.slot));
            }
            let slot_name = match (slot.kind, texture.channel) {
                (SlotKind::Scalar, channel) => format!("{}.{}", slot.slot, channel.unwrap_or('r')),
                _ => slot.slot.to_owned(),
            };
            let real = |value: f64| FiniteReal::new(value).unwrap_or(FiniteReal::ZERO);
            out.push(TextureRef {
                asset_guid: TextureAssetId::Asset(asset),
                slot: slot_name,
                schema: texture.node.clone(),
                paths: vec![texture.file.clone()],
                urn: None,
                mapping: TextureMap2d {
                    map_channel: None,
                    uvw_source: None,
                    u_offset: Some(real(texture.transform.translation[0])),
                    v_offset: Some(real(texture.transform.translation[1])),
                    u_scale: Some(real(texture.transform.scale[0])),
                    v_scale: Some(real(texture.transform.scale[1])),
                    rotation: Some(
                        Angle::new(texture.transform.rotation.to_radians()).unwrap_or(Angle::ZERO),
                    ),
                    repeat_u: Some(texture.repeat[0]),
                    repeat_v: Some(texture.repeat[1]),
                    real_world_offset_x: None,
                    real_world_offset_y: None,
                    real_world_scale_x: None,
                    real_world_scale_y: None,
                    coordinates: texture.coordinates.clone().and_then(NonBlankString::new),
                },
                bump: (slot.kind == SlotKind::Normal).then_some(BumpMap {
                    normal_map: Some(true),
                    depth: None,
                    normal_scale: None,
                }),
            });
        }
        Ok(out)
    }

    fn curves(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        curves: Result<Batch, Cause>,
        since: usize,
    ) -> Result<Option<cadmpeg_ir::ids::BodyId>, CodecError> {
        let curves = match curves {
            Ok(curves) => curves,
            Err(cause) => {
                let error = self
                    .charge_malformed(since, "the curve batch states no points or vertex counts");
                self.tallies
                    .given_up
                    .push(GivenUpRecord::new(crate::ids::body(key), cause, error));
                return Ok(None);
            }
        };
        let (mut broken, mut unread) = (curves.broken, curves.unread);
        let mut edges = Vec::new();
        for (ordinal, curve) in curves.curves.iter().enumerate() {
            let mut reject = || {
                if curve.breaks_rules() {
                    broken += 1;
                } else {
                    unread += 1;
                }
            };
            let points: Option<Vec<Point3>> = curve
                .points
                .iter()
                .map(|point| self.point(*point).map(FinitePoint3::get))
                .collect();
            let nurbs = points.ok_or("a point is not finite").and_then(|points| {
                NurbsPoles3::from_lanes(points, curve.weights.clone())
                    .and_then(|poles| {
                        NurbsCurve::new(curve.degree, curve.knots.clone(), poles, false)
                    })
                    .map_err(|_| "the curve is not a valid NURBS curve")
            });
            let Ok(nurbs) = nurbs else {
                reject();
                continue;
            };
            let Some(domain) = curve.range.or_else(|| {
                cadmpeg_ir::eval::nurbs_curve_parameter_domain(&nurbs)
                    .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            }) else {
                reject();
                continue;
            };
            let ends = [
                cadmpeg_ir::eval::finite_or_refusal(
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(self.ctx, &nurbs, domain[0]),
                )?,
                cadmpeg_ir::eval::finite_or_refusal(
                    cadmpeg_ir::eval::decode::nurbs_curve_point_at(self.ctx, &nurbs, domain[1]),
                )?,
            ];
            let [Some(start), Some(end)] = ends else {
                reject();
                continue;
            };
            let closed = start == end;
            let curve_id = crate::ids::curve(key, ordinal);
            let carrier = EdgeCarrier::new(Some(curve_id.clone()), Some(domain));
            let Ok(carrier) = carrier else {
                reject();
                continue;
            };
            let parameter_range = curve
                .range
                .and_then(cadmpeg_ir::topology::IncreasingParameterInterval::new);
            self.ir.geometry.curves.push(Curve {
                id: curve_id,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                parameter_range,
                source_object: None,
            });
            let start_vertex = crate::ids::vertex(key, ordinal, 0);
            let end_vertex = if closed {
                start_vertex.clone()
            } else {
                crate::ids::vertex(key, ordinal, 1)
            };
            for (end, (vertex, position)) in
                [(start_vertex.clone(), start), (end_vertex.clone(), end)]
                    .into_iter()
                    .enumerate()
                    .take(if closed { 1 } else { 2 })
            {
                let point = crate::ids::point(key, ordinal, end);
                self.ir
                    .geometry
                    .points
                    .push(Point::new(point.clone(), position, None));
                self.ir.geometry.vertices.push(Vertex {
                    id: vertex,
                    point,
                    tolerance: None,
                });
            }
            let edge = crate::ids::edge(key, ordinal);
            self.ir.geometry.edges.push(Edge {
                id: edge.clone(),
                carrier,
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    start_vertex,
                    end_vertex,
                )),
                tolerance: None,
            });
            edges.push(edge);
            self.admit("usd_curve")?;
        }
        if edges.is_empty() {
            if broken + unread > 0 {
                let cause = if broken > 0 {
                    Cause::Unreadable
                } else {
                    Cause::Undecoded
                };
                let error = self.charge_malformed(since, "no curve of the batch transfers");
                self.tallies
                    .given_up
                    .push(GivenUpRecord::new(crate::ids::body(key), cause, error));
            }
            return Ok(None);
        }
        self.tallies.rejected_curves += broken;
        self.tallies.unread_curves += unread;
        let region = crate::ids::region(key);
        let shell = Shell::with_members(crate::ids::shell(key), region.clone(), edges, Vec::new());
        self.ir.geometry.shells.push(shell);
        self.ir.geometry.regions.push(Region::new(
            region.clone(),
            crate::ids::body(key),
            vec![crate::ids::shell(key)],
        ));
        self.body(prim, key, BodyKind::Wire);
        self.transferred = true;
        self.admit("usd_curves")?;
        Ok(Some(crate::ids::body(key)))
    }

    fn patch(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
    ) -> Result<Option<cadmpeg_ir::ids::BodyId>, CodecError> {
        let since = self.issues.malformed.len();
        let patch = match crate::schema::patch::read(prim, &mut self.issues) {
            Ok(patch) => patch,
            Err(cause) => {
                let error = self.charge_malformed(
                    since,
                    "the NURBS patch states no counts, orders, knots, and points that agree",
                );
                self.tallies
                    .given_up
                    .push(GivenUpRecord::new(crate::ids::body(key), cause, error));
                return Ok(None);
            }
        };
        let Some(surface) = self.patch_surface(&patch) else {
            let decreasing = |knots: &[f64]| knots.windows(2).any(|pair| pair[1] < pair[0]);
            let cause = if decreasing(&patch.u_knots) || decreasing(&patch.v_knots) {
                Cause::Unreadable
            } else {
                Cause::Undecoded
            };
            let error = self.charge_malformed(
                since,
                "the NURBS patch has a point that is not finite, or knots or weights that no \
                 NURBS surface admits",
            );
            self.tallies
                .given_up
                .push(GivenUpRecord::new(crate::ids::body(key), cause, error));
            return Ok(None);
        };
        let reason = match crate::brep::patch::bounded(&patch) {
            Ok(bounded) => {
                match bounded.trims {
                    Trims::Absent => {}
                    Trims::Read { region_assumed } => {
                        if region_assumed {
                            self.tallies.trim_regions.push(prim.path.clone());
                        }
                    }
                    Trims::Dropped(reason) => {
                        self.tallies.trims.push(format!("{}: {reason}", prim.path));
                    }
                }
                if bounded.range_ignored {
                    self.tallies.ranges += 1;
                }
                match self.brep_body(prim, key, &bounded.brep)? {
                    Ok(body) => return Ok(Some(body)),
                    Err(reason) => reason,
                }
            }
            Err(reason) => reason,
        };
        self.tallies
            .boundaries
            .push(format!("{}: {reason}", prim.path));
        self.unbounded_patch(prim, key, &patch, surface)
    }

    /// Adds the sheet body of `patch` as one face with no loop.
    fn unbounded_patch(
        &mut self,
        prim: &Prim<'_>,
        key: &str,
        patch: &PatchData,
        surface: NurbsSurface,
    ) -> Result<Option<cadmpeg_ir::ids::BodyId>, CodecError> {
        let surface_id = crate::ids::surface(key);
        self.ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            source_object: None,
        });
        let face = crate::ids::face(key);
        let region = crate::ids::region(key);
        let shell = crate::ids::shell(key);
        self.ir.geometry.faces.push(Face {
            id: face.clone(),
            shell: shell.clone(),
            surface: surface_id,
            sense: if patch.left_handed {
                Sense::Reversed
            } else {
                Sense::Forward
            },
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        let shell_record = Shell::new(shell.clone(), region.clone());
        self.ir.geometry.shells.push(shell_record);
        self.ir.geometry.regions.push(Region::new(
            region.clone(),
            crate::ids::body(key),
            vec![shell],
        ));
        self.body(prim, key, BodyKind::Sheet);
        self.transferred = true;
        self.admit("usd_patch")?;
        Ok(Some(crate::ids::body(key)))
    }

    fn patch_surface(&self, patch: &PatchData) -> Option<NurbsSurface> {
        let rows: Vec<Vec<Point3>> = patch
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|point| self.point(*point).map(FinitePoint3::get))
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<_>>()?;
        let poles = NurbsPoleGrid::from_lanes(rows, patch.weights.clone()).ok()?;
        NurbsSurface::new(
            NurbsSurfaceAxis::new(patch.u_degree, patch.u_knots.clone(), false),
            NurbsSurfaceAxis::new(patch.v_degree, patch.v_knots.clone(), false),
            poles,
            false,
        )
        .ok()
    }
}

/// The source name of a definition: the prim name, or for the shared
/// definition of an instance prim, the name of the prim its arc targets.
fn definition_name<'p>(prim: &'p Prim<'_>, key: &str) -> &'p str {
    if key == prim.path {
        return &prim.name;
    }
    prim.sites
        .iter()
        .find(|site| site.origin == crate::stage::Origin::Arc && site.specifier.is_some())
        .and_then(|site| site.spec_path.rsplit('/').next())
        .unwrap_or(&prim.name)
}

/// The name a prim displays: its `displayName`, or its prim name.
fn display_name<'p>(prim: &'p Prim<'_>) -> &'p str {
    prim.metadata_text("displayName").unwrap_or(&prim.name)
}

/// Whether a group prim holds materials, shaders, and joints only: a
/// library, not scene content.
fn holds_only_shading(stage: &Stage<'_>, prim: &Prim<'_>) -> bool {
    !prim.children.is_empty()
        && prim.children.iter().all(|child| {
            stage.prims.get(*child).is_some_and(|child| {
                child
                    .type_name()
                    .and_then(crate::schema::physics::JointType::of)
                    .is_some()
                    || physx::is_scene_type(child.type_name())
                    || match role(child.type_name()) {
                        Role::Consumed => true,
                        Role::Group => holds_only_shading(stage, child),
                        _ => false,
                    }
            })
        })
}

/// Whether a group prim's property is carried, or reported by another
/// reader: placement, material bindings, the physics schemas, and the
/// carried `PhysX` schemas.
fn group_property_read(prim: &Prim<'_>, name: &str) -> bool {
    name.starts_with("xformOp")
        || matches!(name, "visibility" | "purpose")
        || name.starts_with("material:binding")
        || name.starts_with("physics:")
        || name.starts_with("drive:")
        || name.starts_with("limit:")
        || crate::schema::physx::applied(prim).iter().any(|schema| {
            let (base, instance) = crate::schema::physx::split(schema);
            crate::schema::physx::holder(base).is_some()
                && crate::schema::physx::namespace(base, instance)
                    .is_some_and(|prefix| name.starts_with(&prefix))
        })
}

/// Whether the prim's own specifications state only placement properties:
/// transform ops, visibility, and purpose.
fn places_only(prim: &Prim<'_>) -> bool {
    prim.sites
        .iter()
        .filter(|site| site.origin == crate::stage::Origin::Local && site.specifier.is_some())
        .flat_map(|site| site.body.properties.iter())
        .all(|property| {
            let name = property.name();
            name.starts_with("xformOp")
                || matches!(
                    name,
                    "visibility"
                        | "purpose"
                        | "material:binding"
                        | "material:binding:preview"
                        | "material:binding:full"
                )
        })
}

/// The base color and opacity of a surface shader's inputs, with the
/// shader's unauthored values (spec §15.3 to §15.5).
fn base_color(surface: &SurfaceShader) -> ([f64; 3], f64) {
    let color = |name: &str, fallback: [f64; 3]| match surface.input(name) {
        Some([r, g, b]) => [*r, *g, *b],
        _ => fallback,
    };
    let scalar = |name: &str, fallback: f64| match surface.input(name) {
        Some([value]) => *value,
        _ => fallback,
    };
    let scaled = |color: [f64; 3], weight: f64| color.map(|channel| channel * weight);
    let shader = if surface.column == Some(3) {
        "OmniPBR"
    } else {
        surface.shader.as_str()
    };
    match shader {
        "ND_open_pbr_surface_surfaceshader" => (
            scaled(color("base_color", [0.8; 3]), scalar("base_weight", 1.0)),
            scalar("geometry_opacity", 1.0),
        ),
        "ND_standard_surface_surfaceshader" => (
            scaled(color("base_color", [0.8; 3]), scalar("base", 1.0)),
            color("opacity", [1.0; 3])[0],
        ),
        "ND_standard_surface_surfaceshader_100" => (
            scaled(color("base_color", [1.0; 3]), scalar("base", 0.8)),
            color("opacity", [1.0; 3])[0],
        ),
        "OmniPBR" | "OmniPBR_ClearCoat" => {
            let tint = color("diffuse_tint", [1.0; 3]);
            let base = color("diffuse_color_constant", [0.2; 3]);
            let opacity = if surface.input("enable_opacity") == Some(&[1.0][..]) {
                scalar("opacity_constant", 1.0)
            } else {
                1.0
            };
            ([0, 1, 2].map(|k| base[k] * tint[k]), opacity)
        }
        _ => (color("diffuseColor", [0.18; 3]), scalar("opacity", 1.0)),
    }
}

/// The appearance of a surface material.
fn surface_appearance(surface: &SurfaceShader) -> Appearance {
    let ([r, g, b], opacity) = base_color(surface);
    let channel = |value: f64| f64::from(crate::text::value::round_f32(value.clamp(0.0, 1.0)));
    let base_color = (!surface.base_color_unsupported)
        .then(|| {
            let rgb = [r, g, b].map(channel).map(crate::color::encode);
            Color::new(rgb[0], rgb[1], rgb[2], channel(opacity))
        })
        .flatten();
    let mut properties = BTreeMap::new();
    for (input, value) in &surface.inputs {
        let suffixes: &[&str] = match value.len() {
            1 => &[""],
            3 => &[".r", ".g", ".b"],
            _ => continue,
        };
        for (suffix, component) in suffixes.iter().zip(value) {
            if let (Some(key), Some(component)) = (
                NonBlankString::new(format!("{input}{suffix}")),
                FiniteReal::new(*component),
            ) {
                properties.insert(key, component);
            }
        }
    }
    Appearance {
        name: Some(surface.name.clone()),
        schema: Some(surface.shader.clone()),
        base_color,
        properties,
        ..Appearance::new(crate::ids::appearance(&surface.material))
    }
}

/// The media type of an image file, by its extension.
fn image_media_type(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "exr" => "image/x-exr",
        "hdr" => "image/vnd.radiance",
        "tif" | "tiff" => "image/tiff",
        "tga" => "image/x-tga",
        "bmp" => "image/bmp",
        "dds" => "image/vnd-ms.dds",
        "ktx2" => "image/ktx2",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn joined(items: impl IntoIterator<Item = String>) -> String {
    items.into_iter().collect::<Vec<_>>().join(", ")
}

fn composition_losses(stage: &Stage<'_>) -> Vec<LossNote> {
    let tally = &stage.tally;
    let mut losses = Vec::new();
    if !tally.sublayers.is_empty() {
        losses.push(UsdLossCode::CompositionSublayersNotComposed.note(format!(
            "{} sublayers were not composed: {}",
            tally.sublayers.len(),
            joined(tally.sublayers.iter().cloned())
        )));
    }
    if !tally.missing_targets.is_empty() {
        losses.push(UsdLossCode::CompositionTargetMissing.note(format!(
            "references and payloads name {} paths that no prim specification of their \
             layer stack holds: {}",
            tally.missing_targets.len(),
            joined(tally.missing_targets.iter().cloned())
        )));
    }
    if !tally.unresolved_targets.is_empty() {
        losses.push(UsdLossCode::CompositionTargetUnresolved.note(format!(
            "arcs name {} paths that the read layer specifications do not hold, where an \
             unread sublayer, variant, or ancestor arc can hold them: {}",
            tally.unresolved_targets.len(),
            joined(tally.unresolved_targets.iter().cloned())
        )));
    }
    if tally.unselected_variants > 0 {
        losses.push(UsdLossCode::CompositionVariantNotSelected.note(format!(
            "{} variants that no selection names were not composed",
            tally.unselected_variants
        )));
    }
    if !tally.undefined_overs.is_empty() {
        losses.push(UsdLossCode::CompositionOverUndefined.note(format!(
            "{} prims have only `over` specifications in this layer and were not composed: {}",
            tally.undefined_overs.len(),
            joined(tally.undefined_overs.iter().cloned())
        )));
    }
    if !tally.cycles.is_empty() {
        losses.push(UsdLossCode::CompositionCycle.note(format!(
            "arcs of {} prims form a cycle and were not expanded: {}",
            tally.cycles.len(),
            joined(tally.cycles.iter().cloned())
        )));
    }
    if !tally.instance_overrides.is_empty() {
        losses.push(UsdLossCode::CompositionOverrideNotApplied.note(format!(
            "opinions authored under {} instance prims have no effect and were not applied: {}",
            tally.instance_overrides.len(),
            joined(tally.instance_overrides.iter().cloned())
        )));
    }
    losses
}

fn counted(map: &BTreeMap<String, usize>) -> String {
    joined(map.iter().map(|(name, count)| format!("{name} {count}")))
}

fn tally_losses(tallies: &Tallies, issues: &Issues, metrics: &Metrics) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut push = |code: UsdLossCode, condition: bool, message: String| {
        if condition {
            losses.push(code.note(message));
        }
    };
    push(
        UsdLossCode::AttributeValueMalformed,
        metrics.malformed_units,
        "`metersPerUnit` is not a positive number; the layer was read in centimetres".to_owned(),
    );
    push(
        UsdLossCode::AttributeValueMalformed,
        metrics.malformed_mass_units,
        "`kilogramsPerUnit` is not a positive number; masses were read in kilograms".to_owned(),
    );
    push(
        UsdLossCode::AttributeValueMalformed,
        metrics.malformed_up_axis,
        "`upAxis` is not the token `Y` or `Z`; the layer was read with the `Y` axis up".to_owned(),
    );
    push(
        UsdLossCode::CompositionExternalArc,
        tallies.external > 0,
        format!(
            "{} references and payloads to other layers were kept as external prototypes; \
             their content was not loaded",
            tallies.external
        ),
    );
    push(
        UsdLossCode::MetadataNotTransferred,
        !tallies.metadata.is_empty(),
        format!(
            "prim metadata was not transferred: {}",
            counted(&tallies.metadata)
        ),
    );
    push(
        UsdLossCode::MetadataNotTransferred,
        !issues.color_spaces.is_empty(),
        format!(
            "no neutral color was stated for unconverted color spaces: {}",
            joined(issues.color_spaces.iter().cloned())
        ),
    );
    push(
        UsdLossCode::ApiSchemaNotTransferred,
        !tallies.api_schemas.is_empty(),
        format!(
            "properties of these applied API schemas were not transferred: {}",
            counted(&tallies.api_schemas)
        ),
    );
    push(
        UsdLossCode::PropertyNotTransferred,
        !tallies.unread_properties.is_empty(),
        format!(
            "properties of group prims were not transferred: {}",
            counted(&tallies.unread_properties)
        ),
    );
    push(
        UsdLossCode::PrimTypeNotTransferred,
        !tallies.skipped_types.is_empty(),
        format!(
            "prims of these types and their descendants were not transferred: {}",
            counted(&tallies.skipped_types)
        ),
    );
    push(
        UsdLossCode::PrimIntrinsicNotTransferred,
        !tallies.intrinsic.is_empty(),
        format!(
            "intrinsic primitives were placed without geometry: {}",
            counted(&tallies.intrinsic)
        ),
    );
    push(
        UsdLossCode::BrepSubsetNotTransferred,
        !tallies.brep_subsets.is_empty(),
        format!(
            "geometry subsets of BrepArray prims that bind no material to faces or B-reps \
             were not transferred: {}",
            counted(&tallies.brep_subsets)
        ),
    );
    push(
        UsdLossCode::BrepElementNotTransferred,
        !tallies.brep_elements.is_empty(),
        format!(
            "wire edges and point shells of BrepArray prims were not transferred: {}",
            counted(&tallies.brep_elements)
        ),
    );
    push(
        UsdLossCode::TopologyFaceBoundaryUnstated,
        !tallies.unstated_boundaries.is_empty(),
        format!(
            "faces of BrepArray prims do not state their boundary in full and are stated \
             partial: {}",
            joined(tallies.unstated_boundaries.iter().cloned())
        ),
    );
    push(
        UsdLossCode::XformMalformed,
        !tallies.xform.is_empty(),
        format!(
            "{} transform-op stacks break the op rules; each prim was placed at its parent: {}",
            tallies.xform.len(),
            joined(tallies.xform.iter().cloned())
        ),
    );
    push(
        UsdLossCode::XformNotTransferred,
        !tallies.xform_unread.is_empty(),
        format!(
            "{} transform-op stacks have no affine map that the decoder transfers; each prim \
             was placed at its parent: {}",
            tallies.xform_unread.len(),
            joined(tallies.xform_unread.iter().cloned())
        ),
    );
    push(
        UsdLossCode::MeshSubdivisionNotApplied,
        tallies.subdivision > 0,
        format!(
            "{} subdivision meshes were transferred as their control cages",
            tallies.subdivision
        ),
    );
    push(
        UsdLossCode::MeshFaceRejected,
        tallies.rejected_faces > 0,
        format!(
            "{} mesh faces below three vertices or indexing no point were not transferred",
            tallies.rejected_faces
        ),
    );
    push(
        UsdLossCode::MeshFaceCutApproximated,
        tallies.approximated_faces > 0,
        format!(
            "{} mesh faces cross themselves, or are concave with more vertices than the decoder \
             cuts by their shape, and have triangles that cover area outside their outline",
            tallies.approximated_faces
        ),
    );
    push(
        UsdLossCode::MeshNormalsNotTransferred,
        tallies.dropped_normals > 0,
        format!(
            "normals of {} meshes have an interpolation or count that does not map to their \
             triangles and were not transferred",
            tallies.dropped_normals
        ),
    );
    push(
        UsdLossCode::MeshSubsetNotTransferred,
        tallies.dropped_subsets > 0,
        format!(
            "{} geometry subsets that are not disjoint face subsets were not transferred",
            tallies.dropped_subsets
        ),
    );
    push(
        UsdLossCode::MeshPrimvarNotTransferred,
        !tallies.dropped_primvars.is_empty(),
        format!(
            "these primvars were not transferred: {}",
            joined(tallies.dropped_primvars.iter().cloned())
        ),
    );
    push(
        UsdLossCode::CurvesRejected,
        tallies.rejected_curves > 0,
        format!(
            "{} curves break the curve rules and were not transferred",
            tallies.rejected_curves
        ),
    );
    push(
        UsdLossCode::CurvesNotTransferred,
        tallies.unread_curves > 0,
        format!(
            "{} curves have a form with no NURBS reading in the decoder and were not \
             transferred",
            tallies.unread_curves
        ),
    );
    push(
        UsdLossCode::PhysicsPropertyNotTransferred,
        !tallies.physics_properties.is_empty(),
        format!(
            "{} UsdPhysics body properties were not transferred: {}",
            tallies.physics_properties.len(),
            joined(tallies.physics_properties.iter().cloned())
        ),
    );
    push(
        UsdLossCode::SolverPropertyNotTransferred,
        !tallies.solver_properties.is_empty(),
        format!(
            "{} solver properties were not transferred: {}",
            tallies.solver_properties.len(),
            joined(tallies.solver_properties.iter().cloned())
        ),
    );
    push(
        UsdLossCode::JointPropertyNotTransferred,
        !tallies.joint_properties.is_empty(),
        format!(
            "{} joint properties were not transferred: {}",
            tallies.joint_properties.len(),
            joined(tallies.joint_properties.iter().cloned())
        ),
    );
    push(
        UsdLossCode::NurbsTrimNotTransferred,
        !tallies.trims.is_empty(),
        format!(
            "trim curves of {} NURBS patches were not transferred; each face is bounded by \
             the sides of its parameter range: {}",
            tallies.trims.len(),
            joined(tallies.trims.iter().cloned())
        ),
    );
    push(
        UsdLossCode::NurbsTrimRegionAssumed,
        !tallies.trim_regions.is_empty(),
        format!(
            "the trim loops of {} NURBS patches run against the direction of their nesting \
             depth; each face keeps the region inside an odd number of loops: {}",
            tallies.trim_regions.len(),
            joined(tallies.trim_regions.iter().cloned())
        ),
    );
    push(
        UsdLossCode::NurbsBoundaryNotTransferred,
        !tallies.boundaries.is_empty(),
        format!(
            "{} NURBS patches have no boundary; each is one face with no loop: {}",
            tallies.boundaries.len(),
            joined(tallies.boundaries.iter().cloned())
        ),
    );
    push(
        UsdLossCode::NurbsRangeNotTransferred,
        tallies.ranges > 0,
        format!(
            "{} NURBS patches state a range outside their knot domain; each face is bounded \
             by the knot domain on that axis",
            tallies.ranges
        ),
    );
    push(
        UsdLossCode::DisplayColorNotTransferred,
        !tallies.display_colors.is_empty(),
        format!(
            "Display colors or opacities could not be transferred: {}",
            joined(tallies.display_colors.iter().cloned())
        ),
    );
    push(
        UsdLossCode::MaterialNotTransferred,
        !tallies.materials.is_empty(),
        format!(
            "{} materials that are not constant UsdPreviewSurface, MaterialX, or OmniPBR \
             materials, and material bindings of geometry subsets, were not transferred in \
             full: {}",
            tallies.materials.len(),
            joined(tallies.materials.iter().cloned())
        ),
    );
    push(
        UsdLossCode::MaterialNotTransferred,
        !tallies.binding_drops.is_empty(),
        format!(
            "material bindings were not transferred: {}",
            joined(tallies.binding_drops.iter().cloned())
        ),
    );
    push(
        UsdLossCode::TextureMappingApproximated,
        !tallies.texture_mappings.is_empty(),
        format!(
            "{} surface inputs have texture coordinates that shear the image or come from a \
             shader node that the decoder does not read, and keep the part of the mapping \
             that it reads: {}",
            tallies.texture_mappings.len(),
            joined(tallies.texture_mappings.iter().cloned())
        ),
    );
    push(
        UsdLossCode::TextureUnlocated,
        !tallies.unlocated_textures.is_empty(),
        format!(
            "{} texture paths name no package member, and from the folder of the input \
             no file: {}",
            tallies.unlocated_textures.len(),
            joined(tallies.unlocated_textures.iter().cloned())
        ),
    );
    let malformed: BTreeSet<&(String, String)> = issues
        .malformed
        .iter()
        .filter(|(path, _)| !tallies.charged.contains(path))
        .collect();
    push(
        UsdLossCode::AttributeValueMalformed,
        !malformed.is_empty(),
        format!(
            "{} attribute values do not have their declared type: {}",
            malformed.len(),
            joined(
                malformed
                    .iter()
                    .map(|(path, reason)| format!("{path} ({reason})"))
            )
        ),
    );
    push(
        UsdLossCode::AttributeAnimationNotTransferred,
        !issues.animated.is_empty(),
        format!(
            "{} attributes have time samples or splines; each was read at its default value, \
             or its first sample: {}",
            issues.animated.len(),
            joined(issues.animated.iter().cloned())
        ),
    );
    losses.extend(tallies.given_up.iter().cloned().map(GivenUpRecord::loss));
    losses.extend(tallies.dependents.iter().cloned());
    losses
}

/// The CADIR color of `values`, which `space` states. A color space that no
/// conversion reaches has no color.
fn color_from_values(
    [r, g, b, a]: [f64; 4],
    space: Option<crate::color::ColorSpace>,
) -> Option<Color> {
    let channel = |value: f64| f64::from(crate::text::value::round_f32(value.clamp(0.0, 1.0)));
    let mut rgb = [r, g, b].map(channel);
    match space? {
        crate::color::ColorSpace::Linear => rgb = rgb.map(crate::color::encode),
        crate::color::ColorSpace::Srgb => {}
        crate::color::ColorSpace::Unsupported => return None,
    }
    Color::new(rgb[0], rgb[1], rgb[2], channel(a))
}

#[cfg(test)]
mod tests;
