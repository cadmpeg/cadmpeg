// SPDX-License-Identifier: Apache-2.0
//! The USDA 1.0 writer.
//!
//! The layer is in metres, or in the units that the scene options select,
//! and turned to the up axis that they select. A document with one root occurrence that
//! holds child occurrences or several bodies, and nothing outside it, uses
//! that occurrence as the one root prim; otherwise each root occurrence and
//! each body no definition owns is a root prim. Each occurrence becomes an
//! `Xform` prim with a `matrix4d` transform. A definition that more than one
//! occurrence places is written once, with its bodies and the occurrences it
//! owns, under the abstract `Prototypes` prim, and each placement references
//! it. A definition that no occurrence places, other than the root, is
//! written there with no reference. Definition meshes become `Mesh` prims.
//! A body's untrimmed faces on NURBS surfaces become `NurbsPatch` prims,
//! its other faces become a `Mesh` prim, and its wire edges become one
//! `NurbsCurves` prim. A body display mesh is written as fallback data when
//! the body has an exact B-rep. A placement whose content is one geometry prim of a
//! body with no name or the placement's name is written as that prim; a body
//! of another name keeps its name on its own prim under the placement. Appearances become materials with a
//! `UsdPreviewSurface` shader and a `MaterialX` surface shader in a `Looks`
//! scope under the one root prim, or at the layer root. The scene options
//! can leave out the `PrelimBrep` prims and the `MaterialX` shaders.

mod brep;
mod brep_array;
mod design;
mod physics;
mod physx;
mod records;
mod shading;
pub(crate) mod text;
mod texture;
mod trims;

use cadmpeg_ir::math::normalize_zero;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::write::target::ResolvedWrite;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption, EncodeInput, ExportBody,
    NativeDispositions, WritePath,
};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::display::{DisplayIndex, Look};
use cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{AppearanceBindingId, BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::products::{
    InstanceState, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::queries::body_reach::{composite_cycles, composite_segments};
use cadmpeg_ir::queries::carrier_display::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::queries::presence::Presence;
use cadmpeg_ir::queries::DisplayQueries;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshProperty, Meshed, Tessellation, TessellationMesh,
    TextureCoordinateAddressing,
};
use cadmpeg_ir::topology::{Body, Color, FaceBoundary, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;
use cadmpeg_lower::edge_ranges::{state_edge_ranges, EdgeRangeNotes};

use crate::asset_path::asset;
use crate::brep::nurbs::Nurbs;
use crate::loss::UsdLossCode;
use crate::text::syntax::Value;
use text::{
    float, floats, past_binary32, point32, quoted, real, tuple, tuple32, Constant, Emitter,
    Integers, Names, API_SCHEMAS_PREFIX,
};

const AHEAD_FACES: usize = 16384;
const AHEAD_BODIES: usize = 1024;
const ROOT: &str = "World";
const PROTOTYPES: &str = "Prototypes";
const PROTOTYPE: &str = "Prototype";
const LOOKS: &str = "Looks";
const MATERIAL_BINDING_API: &str = "prepend apiSchemas = [\"MaterialBindingAPI\"]";
pub(super) const MILLIMETRES_PER_METRE: f64 =
    cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
const UP_AXIS_OP: &str = "xformOp:rotateX:upAxis";
const DEFAULT_UP_AXIS: UpAxis = UpAxis::Z;
const GROUP_FAMILY: &str = "triangleGroup";

const COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Reported,
        regions: Reported,
        shells: Reported,
        faces: Reported,
        loops: Reported,
        coedges: Reported,
        edges: Reported,
        vertices: Reported,
        points: Reported,
        surfaces: Reported,
        curves: Reported,
        subds: Omitted,
        pcurves: Reported,
        procedural_surfaces: Omitted,
        procedural_curves: Omitted,
        assets: Written,
        product_definitions: Written,
        occurrences: Written,
        drawings: Reported,
        tessellations: Reported,
        point_clouds: Omitted,
        saved_views: Reported,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Reported,
        pmi: Reported,
        presentation_layers: Reported,
        physical_materials: Written,
        mass_properties: Written,
        rigid_bodies: Written,
        colliders: Written,
        articulations: Written,
        physics_scenes: Written,
        solver_settings: Written,
        declared_measures: Reported,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions {
            evaluations: Omitted,
            ..cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Reported)
        },
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Reported),
    }
};

pub(crate) type Member = (String, Vec<u8>);

pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    target: &ResolvedWrite<'_>,
    packaged: bool,
    holding: bool,
    spool: Option<&dyn cadmpeg_core::decode::Spool>,
) -> Result<(ExportBody, Vec<Member>, Vec<Value>), CodecError> {
    type PlanOutput = (ExportBody, Vec<Member>, Vec<Value>);
    let version = target
        .synthesized_row()
        .and_then(|(index, _)| crate::TARGET_VERSIONS.get(index).copied());
    debug_assert!(
        version.is_some(),
        "the USD catalog declares a default and is projected from TARGET_VERSIONS"
    );
    let version = version.unwrap_or("1.0");
    let metres = input
        .scene
        .meters_per_unit
        .map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get);
    // USD holds no cage, so a cage body is not written either (§5.6); the
    // `subds` coverage charges the cage.
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(input.ir());
    let mut range_losses = Vec::new();
    let ranged = state_edge_ranges(
        ctx,
        cageless.as_ref().unwrap_or(input.ir()),
        |_| false,
        " mm",
        &EdgeRangeNotes {
            widened: |text| UsdLossCode::ExportVertexToleranceWidened.note(text),
            assumed: |text| UsdLossCode::ExportEdgeRangeAssumed.note(text),
        },
        &mut range_losses,
    )?;
    let written = ranged.as_ref();
    let run_once = |allow_live_stream: bool| -> Result<Option<PlanOutput>, CodecError> {
        let mut writer = Writer::new(ctx, written, version, input.scene, metres)?;
        if packaged {
            writer.package = Some(Vec::new());
            writer.assets = input.assets;
        }
        if holding {
            writer.out = Emitter::holding();
        }
        let outcome = writer.layer_with_workers_and_spool(
            cadmpeg_core::parallelism(),
            spool,
            allow_live_stream,
        );
        // A face the session refused is no unmeshed face but the session's
        // refusal (§2.5).
        if let Some(limit) = ctx.resource_refusal().or(writer.unwritten.refusal) {
            return Err(CodecError::ResourceLimit(limit));
        }
        let LayerOutcome::Done {
            text,
            stored,
            holds_prims,
        } = outcome
        else {
            return Ok(None);
        };
        let mut losses = writer.losses();
        losses.extend(range_losses.iter().cloned());
        if !holds_prims {
            losses.push(cadmpeg_ir::codec::write::output_empty(
                "the written USD layer holds no prim: the document states no occurrence, body, \
                 mesh, curve, point, material, or physics record this writer encodes",
            ));
        }
        let members = writer.package.take().unwrap_or_default();
        drop(writer);
        let (text, spooled) = match text {
            LayerText::Held(text) => (text.into_bytes(), None),
            LayerText::Spooled(payload) => (Vec::new(), Some(payload)),
        };
        let body = {
            let mut body = ExportBody::new(
                text,
                cadmpeg_ir::report::export::EntityCensus {
                    counts: written.census(),
                    ..cadmpeg_ir::report::export::EntityCensus::new(
                        cadmpeg_ir::report::export::CensusBasis::IrArenas,
                    )
                },
                WritePath::Synthesized {
                    consumption: Consumption::NotConsumed,
                },
                ArenaCoverage::Declared(COVERAGE),
                NativeDispositions::dropped("which the USD writer does not write"),
            );
            body.losses = losses;
            body.notes = vec![format!("USDA {version} text layer, {}", units_note(metres))];
            match spooled {
                Some(payload) => body.with_spooled(payload),
                None => body,
            }
        };
        Ok(Some((body, members, stored)))
    };
    if let Some(result) = run_once(spool.is_some() && !holding)? {
        return Ok(result);
    }
    run_once(false)?
        .ok_or_else(|| CodecError::malformed("USD writer buffered fallback requested rewrite"))
}

pub(crate) fn units_note(metres: f64) -> String {
    if metres == 1.0 {
        "metre units".to_owned()
    } else {
        format!("{} metres per unit", real(metres))
    }
}

fn turned(turn: Option<f64>, vector: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = vector;
    match turn {
        Some(angle) if angle < 0.0 => [x, z, 0.0 - y],
        Some(_) => [x, 0.0 - z, y],
        None => vector,
    }
}

/// The rotation of `angle` degrees about x that [`UP_AXIS_OP`] applies.
fn turn_transform(angle: f64) -> Transform {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let [x, y, z] = axes.map(|axis| {
        let [x, y, z] = turned(Some(angle), axis);
        cadmpeg_ir::math::Vector3::new(x, y, z)
    });
    Transform::from_columns([x, y, z]).unwrap_or_default()
}

#[derive(Default)]
struct Unwritten {
    tessellated_bodies: usize,
    body_physics: BTreeSet<BodyId>,
    colliders: BTreeSet<BodyId>,
    split_approximations: BTreeSet<BodyId>,
    approximations: BTreeSet<cadmpeg_ir::ids::ColliderId>,
    definition_names: BTreeMap<ProductDefinitionId, String>,
    breps: Vec<String>,
    untrimmed_breps: Vec<String>,
    pole_breps: Vec<String>,
    unprojected_guides: usize,
    curves: usize,
    whole_curves: usize,
    reduced_appearances: BTreeSet<String>,
    external_files: BTreeSet<String>,
    references: BTreeSet<String>,
    rounded_points: usize,
    free_carriers: usize,
    joints: usize,
    joint_drives: usize,
    joint_properties: usize,
    physics_properties: usize,
    solver_properties: usize,
    outside_pcurve_ranges: usize,
    unmeshed: Vec<String>,
    refusal: Option<cadmpeg_core::decode::ResourceLimit>,
    coarse: Vec<String>,
    fallback_normals: Vec<String>,
    sense_reversed: Vec<String>,
    group_faces: usize,
    /// Prims left out because their geometry holds a point past the
    /// binary32 range.
    past_range_prims: Vec<String>,
    /// Attributes left out because their value is past the binary32 range.
    past_range_values: Vec<String>,
    cut_links: Vec<String>,
}

#[derive(Debug, Clone)]
struct Placement<'a> {
    /// Whether the prim ignores the transforms of the prims above it.
    resets: bool,
    turn: Option<f64>,
    transform: Option<&'a Transform>,
    scale: [f64; 3],
    hidden: bool,
    metadata: Vec<String>,
    properties: Vec<String>,
}

impl Default for Placement<'_> {
    fn default() -> Self {
        Self {
            resets: false,
            turn: None,
            transform: None,
            scale: [1.0; 3],
            hidden: false,
            metadata: Vec::new(),
            properties: Vec::new(),
        }
    }
}

struct Patch<'ir> {
    face: &'ir cadmpeg_ir::topology::Face,
    surface: &'ir NurbsSurface,
    /// `None` where the face is the whole surface.
    trims: Option<Vec<Vec<Nurbs<2>>>>,
}

enum Geometry<'ir> {
    Brep(Box<brep_array::BrepPrim>),
    Mesh(&'ir Tessellation),
    Meshed(
        Option<Box<Tessellation>>,
        cadmpeg_ir::ids::TessellationId,
        Vec<brep::FaceTriangles>,
        Option<Box<text::Finished>>,
    ),
    Patch(Patch<'ir>),
    Wires(Vec<WireCurve>),
}

fn nurbs_surface(surface: &cadmpeg_ir::geometry::Surface) -> Option<&NurbsSurface> {
    match &surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
        | SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ..
        } => Some(nurbs),
        _ => None,
    }
}

fn group_key(tessellation: &str, group: &str) -> String {
    format!("{tessellation}#group:{group}")
}

fn is_part_definition(definition: &ProductDefinition) -> bool {
    matches!(
        definition.kind,
        Some(ProductDefinitionKind::Part | ProductDefinitionKind::Assembly)
    )
}

type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;

/// The occurrence whose prim is the root prim: the one of a root definition
/// that is more than the document.
fn root_prim(ir: &CadIr) -> Option<Occurrence> {
    let definition = (ir.model.product_definitions.iter())
        .find(|definition| definition.is_root())
        .filter(|definition| {
            !definition.is_document_root()
                && (definition.source_name.is_some()
                    || definition.label.is_some()
                    || !definition.bodies.is_empty())
        })?;
    let id = OccurrenceId::mint(format!("{}:root-prim", definition.id.as_str())).ok()?;
    let mut occurrence = Occurrence::new(id, definition.id.clone(), None);
    occurrence.name = definition.name().map(str::to_owned);
    Some(occurrence)
}

/// What the prim of a shared definition holds.
struct Prototype<'ir> {
    source_name: Option<&'ir str>,
    bodies: Vec<&'ir Body>,
    occurrences: Vec<&'ir Occurrence>,
    meshes: Vec<&'ir Tessellation>,
    /// The one body or mesh is the prim itself, with no `Xform` around it.
    sole: bool,
}

struct WireCurve {
    points: Vec<cadmpeg_ir::math::Point3>,
    knots: Vec<f64>,
    weights: Vec<f64>,
    degree: u32,
    range: [f64; 2],
    whole: bool,
}

impl WireCurve {
    fn from_record(
        record: crate::brep::NurbsCurveRecord<3>,
        range: [f64; 2],
        whole: bool,
    ) -> Option<Self> {
        Some(Self {
            points: record
                .points
                .iter()
                .map(|[x, y, z]| cadmpeg_ir::math::Point3::new(*x, *y, *z))
                .collect(),
            knots: record.knots,
            weights: record.weights,
            degree: u32::try_from(record.order.checked_sub(1)?).ok()?,
            range,
            whole,
        })
    }
}

fn scene_point(
    out: &mut Emitter,
    units: f64,
    point: cadmpeg_ir::math::Point3,
) -> ([f64; 3], [f32; 3]) {
    let scene = [point.x, point.y, point.z].map(|value| value / units);
    let values = scene.map(crate::text::value::round_f32);
    let pairs = || values.iter().zip(scene);
    if pairs().all(|(rounded, original)| rounded.is_finite() || !original.is_finite())
        && pairs()
            .any(|(rounded, original)| original.is_finite() && f64::from(*rounded) != original)
    {
        out.rounded_point();
    }
    (scene, values)
}

fn extent(out: &mut Emitter, bounds: Option<([f32; 3], [f32; 3])>) {
    if let Some((min, max)) = bounds {
        out.line(&format!(
            "float3[] extent = [{}, {}]",
            tuple32(&min),
            tuple32(&max)
        ));
    }
}

const fn read_from_the_mesh(property: MeshProperty) -> bool {
    match property {
        MeshProperty::TriangleGroups
        | MeshProperty::TextureAssignments
        | MeshProperty::TextureCoordinates
        | MeshProperty::Channels
        | MeshProperty::Colors => true,
        MeshProperty::ChordalDeflection
        | MeshProperty::SourceObject
        | MeshProperty::Strips
        | MeshProperty::FeatureEdges
        | MeshProperty::CornerNormals => false,
    }
}

/// The loss of a mesh property that a `Mesh` prim has no attribute for.
const fn unwritten_mesh_property(property: MeshProperty) -> Option<UsdLossCode> {
    match property {
        MeshProperty::Channels | MeshProperty::TextureAssignments => {
            Some(UsdLossCode::ExportChannelNotWritten)
        }
        MeshProperty::ChordalDeflection | MeshProperty::FeatureEdges | MeshProperty::Strips => {
            Some(UsdLossCode::ExportMeshPropertyNotWritten)
        }
        MeshProperty::SourceObject
        | MeshProperty::CornerNormals
        | MeshProperty::TriangleGroups
        | MeshProperty::TextureCoordinates
        | MeshProperty::Colors => None,
    }
}

fn mesh_properties(out: &mut Emitter, units: f64, tessellation: &Tessellation) {
    let mut points = Vec::with_capacity(tessellation.vertex_count());
    let mut points_past_range = false;
    let mut bounds: Option<([f32; 3], [f32; 3])> = None;
    for vertex in tessellation.vertices() {
        let (scene, values) = scene_point(out, units, vertex.get());
        if !points_past_range && scene.into_iter().any(past_binary32) {
            points_past_range = true;
        }
        points.push(values);
        bounds = Some(grow(bounds, values));
    }
    extent(out, bounds);
    let triangles = match tessellation.mesh() {
        TessellationMesh::List { triangles, .. }
        | TessellationMesh::ShadedList { triangles, .. } => triangles,
        _ => &tessellation.triangles(),
    };
    out.values("int[] faceVertexCounts", triangles, "", &Constant(3));
    out.values(
        "int[] faceVertexIndices",
        triangles.as_flattened(),
        "",
        &Integers,
    );
    let normals = match tessellation.mesh() {
        TessellationMesh::ShadedList { .. } | TessellationMesh::ShadedStrips { .. } => {
            Some((tessellation.vertex_normals(), "vertex"))
        }
        TessellationMesh::CornerShadedList { .. } => {
            Some((tessellation.per_corner_normals(), "faceVarying"))
        }
        TessellationMesh::List { .. } | TessellationMesh::Strips { .. } => None,
    };
    if let Some((normals, interpolation)) = normals {
        let normals: Vec<[f64; 3]> = normals
            .iter()
            .map(|normal| {
                let normal = normal.get();
                [normal.x, normal.y, normal.z]
            })
            .collect();
        if normals
            .as_flattened()
            .iter()
            .any(|value| past_binary32(*value))
        {
            let texts: Vec<String> = normals.iter().map(|normal| floats(normal)).collect();
            out.array("normal3f[] normals", &texts, " (");
        } else {
            out.values("normal3f[] normals", &normals, " (", &text::FLOATS_CLEAN);
        }
        out.line(&format!("    interpolation = {}", quoted(interpolation)));
        out.line(")");
    }
    if points_past_range {
        let points_f64: Vec<[f64; 3]> = tessellation
            .vertices()
            .iter()
            .map(|vertex| {
                let point = vertex.get();
                [point.x, point.y, point.z].map(|value| value / units)
            })
            .collect();
        out.values("point3f[] points", &points_f64, "", &text::POINTS);
    } else {
        out.values("point3f[] points", &points, "", &text::POINTS_F32);
    }
}

enum LayerText {
    Held(String),
    Spooled(cadmpeg_ir::hash::spooled::SpooledPayload),
}

fn spool_text(
    spool: &dyn cadmpeg_core::decode::Spool,
    chunks: impl IntoIterator<Item = String>,
) -> LayerText {
    let mut sink = cadmpeg_ir::hash::spooled::SpoolSink::new(spool);
    for chunk in chunks {
        sink.write_shared(std::sync::Arc::new(chunk.into_bytes()));
    }
    LayerText::Spooled(sink.finish())
}

enum LayerOutcome {
    Done {
        text: LayerText,
        stored: Vec<Value>,
        holds_prims: bool,
    },
    NeedsBufferedRewrite,
}

struct Writer<'ir> {
    pending: std::collections::VecDeque<brep_array::QueuedBody<'ir>>,
    prepared: std::collections::VecDeque<brep_array::Prepared<'ir>>,
    definitions: FastMap<&'ir ProductDefinitionId, &'ir ProductDefinition>,
    root_definition: Option<&'ir ProductDefinition>,
    occurrences: FastMap<&'ir OccurrenceId, &'ir Occurrence>,
    display: DisplayIndex<'ir>,
    placed: DisplayQueries<'ir>,
    ir: &'ir CadIr,
    loose: LooseCarriers<'ir>,
    supports: usize,
    version: &'static str,
    out: Emitter,
    stream: Option<text::StreamState>,
    unwritten: Unwritten,
    materials: BTreeMap<String, String>,
    group_bindings: BTreeMap<String, &'ir AppearanceBinding>,
    face_bindings: BTreeSet<String>,
    colored_faces: BTreeSet<String>,
    written_display_meshes: BTreeSet<String>,
    written_bodies: BTreeSet<&'ir BodyId>,
    body_tessellations: BTreeMap<&'ir BodyId, Vec<&'ir Tessellation>>,
    shared: BTreeMap<ProductDefinitionId, String>,
    owned: BTreeSet<BodyId>,
    stack: Vec<String>,
    occurrence_active: Vec<bool>,
    presence: Presence<'ir>,
    ambiguous_occurrences: BTreeSet<OccurrenceId>,
    written_bindings: BTreeSet<&'ir AppearanceBindingId>,
    paths: BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    target_paths: BTreeMap<String, String>,
    physics: physics::Plan,
    /// The occurrence that places the root definition, until the writer
    /// writes it.
    root_prim: Option<Occurrence>,
    tessellator: cadmpeg_tessellate::Tessellator<'ir>,
    mesh_options: BTreeMap<BodyId, cadmpeg_tessellate::Options>,
    index: ModelIndex<'ir>,
    positions: FastMap<&'ir str, u32>,
    definition_meshes: BTreeMap<&'ir ProductDefinitionId, Vec<&'ir Tessellation>>,
    preformatted_meshes: std::collections::HashMap<
        &'ir cadmpeg_ir::ids::TessellationId,
        text::Finished,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    above_parts: BTreeSet<ProductDefinitionId>,
    package: Option<Vec<Member>>,
    asset_indices: FastMap<&'ir cadmpeg_ir::assets::AssetId, usize>,
    member_indices: FastMap<u64, Vec<usize>>,
    member_names: BTreeSet<String>,
    member_ordinals: BTreeMap<String, usize>,
    assets: Option<&'ir dyn cadmpeg_core::decode::Companions>,
    millimetres_per_unit: f64,
    metres_per_unit: f64,
    up_axis: &'static str,
    turn: Option<f64>,
    exact_brep: bool,
    pub(super) materialx: bool,
    ctx: &'ir DecodeContext<'ir>,
    /// Whether the document has records that the design schemas hold.
    tracks: bool,
    scene: design::Scene,
    design: Option<design::Layer>,
    left_out: design::LeftOut,
}

#[derive(Clone, Copy)]
enum MeshTessellation<'a> {
    Loaded(&'a Tessellation),
    Consumed(&'a cadmpeg_ir::ids::TessellationId),
}

impl<'ir> Writer<'ir> {
    fn new(
        ctx: &'ir DecodeContext<'ir>,
        ir: &'ir CadIr,
        version: &'static str,
        scene: cadmpeg_ir::codec::write::SceneOptions,
        metres: f64,
    ) -> Result<Self, CodecError> {
        let used = UsedCarriers::of(&ir.geometry, WireCarriers::OfTheBody);
        let loose = LooseCarriers::of(ctx, &ir.geometry, &used)?;
        let supports = count_supports(&ir.geometry, &used, &loose);
        let millimetres_per_unit = metres * MILLIMETRES_PER_METRE;
        let model_axis = model_up_axis(ir);
        let up_axis = scene.up_axis.unwrap_or(model_axis);
        let turn = match (model_axis, up_axis) {
            (UpAxis::Z, UpAxis::Y) => Some(-90.0),
            (UpAxis::Y, UpAxis::Z) => Some(90.0),
            _ => None,
        };
        let up_axis = match up_axis {
            UpAxis::Y => "Y",
            UpAxis::Z => "Z",
        };
        let mut group_bindings = BTreeMap::new();
        for binding in &ir.model.appearance_bindings {
            if binding.target.current().is_none() {
                continue;
            }
            if let AppearanceTarget::TriangleGroup {
                tessellation,
                group,
            } = &binding.target.entity
            {
                group_bindings
                    .entry(group_key(tessellation.as_str(), group))
                    .or_insert(binding);
            }
        }
        let mut definition_meshes: BTreeMap<&'ir ProductDefinitionId, Vec<&'ir Tessellation>> =
            BTreeMap::new();
        let stated: BTreeSet<&ProductDefinitionId> =
            cadmpeg_ir::products::stated_definitions(&ir.model.product_definitions)
                .map(|definition| &definition.id)
                .collect();
        for tessellation in &ir.model.tessellations {
            if let Meshed::Definition { definition, .. } = &tessellation.of {
                if stated.contains(definition) {
                    definition_meshes
                        .entry(definition)
                        .or_default()
                        .push(tessellation);
                }
            }
        }
        let mut uses: BTreeMap<&ProductDefinitionId, usize> = BTreeMap::new();
        for occurrence in &ir.model.occurrences {
            *uses.entry(&occurrence.prototype).or_default() += 1;
        }
        let mut names = Names::default();
        let shared: BTreeMap<ProductDefinitionId, String> = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| {
                let placements = uses.get(&definition.id).copied().unwrap_or_default();
                let unplaced = placements == 0
                    && !definition.is_root()
                    && !matches!(definition.storage, Storage::External(_));
                (placements > 1 || unplaced)
                    && (!definition.bodies.is_empty()
                        || !definition.occurrences.is_empty()
                        || definition_meshes.contains_key(&definition.id))
            })
            .map(|definition| {
                let name = names.unique(definition.source_name.as_deref().unwrap_or(PROTOTYPE));
                (definition.id.clone(), name)
            })
            .collect();
        let definitions: FastMap<_, _> = ir
            .model
            .product_definitions
            .iter()
            .map(|item| (&item.id, item))
            .collect();
        let occurrences: FastMap<_, _> = ir
            .model
            .occurrences
            .iter()
            .map(|item| (&item.id, item))
            .collect();
        let mut pending: Vec<_> = shared.keys().collect();
        let mut visited = BTreeSet::new();
        let mut ambiguous_occurrences = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            if let Some(definition) = definitions.get(id) {
                for id in &definition.occurrences {
                    ambiguous_occurrences.insert(id.clone());
                    if let Some(occurrence) = occurrences.get(id) {
                        pending.push(&occurrence.prototype);
                    }
                }
            }
        }
        let owned = cadmpeg_ir::products::stated_definitions(&ir.model.product_definitions)
            .flat_map(|definition| {
                definition.bodies.iter().cloned().chain(
                    definition
                        .instance_bodies
                        .iter()
                        .flat_map(|instance| instance.bodies.iter().cloned()),
                )
            })
            .collect();
        let mut placers: BTreeMap<&ProductDefinitionId, Vec<&ProductDefinitionId>> =
            BTreeMap::new();
        for definition in &ir.model.product_definitions {
            for id in &definition.occurrences {
                if let Some(occurrence) = occurrences.get(id) {
                    placers
                        .entry(&occurrence.prototype)
                        .or_default()
                        .push(&definition.id);
                }
            }
        }
        let mut above_parts = BTreeSet::new();
        let mut placing: Vec<&ProductDefinitionId> = placers
            .iter()
            .filter(|(prototype, _)| {
                definitions
                    .get(*prototype)
                    .is_some_and(|definition| is_part_definition(definition))
            })
            .flat_map(|(_, placers)| placers.iter().copied())
            .collect();
        while let Some(id) = placing.pop() {
            if above_parts.insert(id.clone()) {
                placing.extend(placers.get(id).into_iter().flatten().copied());
            }
        }
        let (index, positions) = {
            let geom_count = ir.geometry.regions.len()
                + ir.geometry.shells.len()
                + ir.geometry.faces.len()
                + ir.geometry.edges.len();
            if cadmpeg_core::parallelism() > 1 && geom_count >= 1024 {
                let mut index_slot = None;
                let mut pos_slot = None;
                std::thread::scope(|scope| {
                    scope.spawn(|| {
                        let idx = ModelIndex::new_model_only(ir);
                        idx.warm_geometry();
                        index_slot = Some(idx);
                    });
                    scope.spawn(|| {
                        pos_slot = Some(positions(ir));
                    });
                });
                (
                    index_slot.unwrap_or_else(|| {
                        let idx = ModelIndex::new_model_only(ir);
                        idx.warm_geometry();
                        idx
                    }),
                    pos_slot.unwrap_or_else(|| positions(ir)),
                )
            } else {
                let idx = ModelIndex::new_model_only(ir);
                idx.warm_geometry();
                (idx, positions(ir))
            }
        };
        let root_definition = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root());
        let root_prim = root_prim(ir);
        Ok(Self {
            ir,
            loose,
            supports,
            version,
            out: Emitter::default(),
            stream: None,
            pending: std::collections::VecDeque::new(),
            prepared: std::collections::VecDeque::new(),
            unwritten: Unwritten::default(),
            materials: BTreeMap::new(),
            display: DisplayIndex::of(ir),
            placed: DisplayQueries::of(ir),
            group_bindings,
            definitions,
            root_definition,
            occurrences,
            face_bindings: BTreeSet::new(),
            colored_faces: BTreeSet::new(),
            written_display_meshes: BTreeSet::new(),
            written_bodies: BTreeSet::new(),
            body_tessellations: {
                let mut out: BTreeMap<&'ir BodyId, Vec<&'ir Tessellation>> = BTreeMap::new();
                for mesh in &ir.model.tessellations {
                    if let Some(body) = mesh.of.body() {
                        out.entry(body).or_default().push(mesh);
                    }
                }
                out
            },
            shared,
            owned,
            stack: Vec::new(),
            occurrence_active: Vec::new(),
            presence: Presence::new(ir),
            ambiguous_occurrences,
            written_bindings: BTreeSet::new(),
            paths: BTreeMap::new(),
            target_paths: BTreeMap::new(),
            physics: physics::Plan::new(ir, millimetres_per_unit, root_prim.as_ref()),
            root_prim,
            index,
            positions,
            definition_meshes,
            preformatted_meshes: std::collections::HashMap::with_hasher(
                cadmpeg_ir::identity_hash::FastBuildHasher::default(),
            ),
            mesh_options: BTreeMap::new(),
            tessellator: cadmpeg_tessellate::Tessellator::new(
                ir,
                cadmpeg_tessellate::Options::default(),
            )
            .within(cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx)),
            above_parts,
            package: None,
            asset_indices: ir
                .model
                .assets
                .iter()
                .enumerate()
                .rev()
                .map(|(i, a)| (&a.id, i))
                .collect(),
            member_indices: FastMap::default(),
            member_names: BTreeSet::new(),
            member_ordinals: BTreeMap::new(),
            assets: None,
            millimetres_per_unit,
            metres_per_unit: metres,
            up_axis,
            turn,
            exact_brep: scene.exact_brep,
            materialx: scene.materialx,
            ctx,
            tracks: design::holds_records(ir),
            scene: design::Scene::default(),
            design: None,
            left_out: design::LeftOut::default(),
        })
    }

    fn root_placement(&self) -> Placement<'static> {
        Placement {
            turn: self.turn,
            ..Placement::default()
        }
    }

    /// The model kind of the prim of `occurrence` (spec §4.4): `assembly`
    /// for a part above other parts, `component` for another part, and
    /// `group` for any other occurrence above a part.
    fn model_kind(&self, occurrence: &Occurrence) -> Option<&'static str> {
        let part = self
            .definitions
            .get(&occurrence.prototype)
            .copied()
            .is_some_and(is_part_definition);
        match (part, self.above_parts.contains(&occurrence.prototype)) {
            (true, true) => Some("assembly"),
            (true, false) => Some("component"),
            (false, true) => Some("group"),
            (false, false) => None,
        }
    }

    #[inline]
    fn drain_stream(&mut self) {
        if let Some(stream) = &mut self.stream {
            self.out.drain_to_stream(stream, true);
        }
    }

    #[cfg(test)]
    fn layer_with_workers(&mut self, workers: usize) -> (String, Vec<Value>, bool) {
        match self.layer_with_workers_and_spool(workers, None, false) {
            LayerOutcome::Done {
                text: LayerText::Held(text),
                stored,
                holds_prims,
            } => (text, stored, holds_prims),
            _ => (String::new(), Vec::new(), false),
        }
    }

    fn layer_with_workers_and_spool(
        &mut self,
        workers: usize,
        spool: Option<&dyn cadmpeg_core::decode::Spool>,
        allow_live_stream: bool,
    ) -> LayerOutcome {
        let root_definition = self.root_definition;
        let root_prim = self.root_prim.take();
        let roots: Vec<&Occurrence> = match (&root_prim, root_definition) {
            (Some(root), _) => vec![root],
            (None, Some(definition)) => self.owned_occurrences(definition),
            (None, None) => Vec::new(),
        };
        let orphans = self
            .ir
            .geometry
            .bodies
            .iter()
            .any(|body| !self.owned.contains(&body.id))
            || self
                .ir
                .model
                .tessellations
                .iter()
                .any(|tessellation| self.is_free_mesh(tessellation))
            || (root_prim.is_none()
                && root_definition
                    .is_some_and(|definition| self.definition_meshes.contains_key(&definition.id)))
            || self.free_curves().next().is_some()
            || self.free_points().next().is_some();
        let single_root = matches!(roots.as_slice(), [root] if !orphans && !self.is_leaf(root));
        self.queue_scene(&roots, single_root);
        let mut names = Names::default();
        let physics = !self.physics.joints.is_empty()
            || !self.ir.model.physical_materials.is_empty()
            || !self.ir.model.physics_scenes.is_empty();
        let first = match roots.as_slice() {
            [root] if single_root => Some(text::identifier(root.name.as_deref().unwrap_or(ROOT))),
            _ => {
                if physics {
                    names.reserve(physics::PHYSICS);
                }
                if !self.ir.model.appearances.is_empty() {
                    names.reserve(LOOKS);
                }
                let mut guess = names.clone();
                roots
                    .first()
                    .map(|root| guess.unique(root.name.as_deref().unwrap_or("Occurrence")))
                    .or_else(|| {
                        root_definition
                            .and_then(|d| self.definition_meshes.get(&d.id)?.first())
                            .map(|mesh| guess.unique(mesh_name(mesh)))
                    })
                    .or_else(|| {
                        self.ir
                            .geometry
                            .bodies
                            .iter()
                            .find(|b| !self.owned.contains(&b.id))
                            .map(|b| guess.unique(b.name.as_deref().unwrap_or("Body")))
                    })
                    .or_else(|| {
                        self.ir
                            .model
                            .tessellations
                            .iter()
                            .find(|t| self.is_free_mesh(t))
                            .map(|mesh| guess.unique(mesh_name(mesh)))
                    })
            }
        };
        let kilograms = physics || !self.physics.is_empty();
        let initial = self.header(first.as_deref(), kilograms);
        self.out.begin_layer(&initial.text);
        if allow_live_stream
            && first.is_some()
            && !self.out.holds_arrays()
            && !self.physics.has_placeholders()
        {
            if let Some(spool) = spool {
                self.stream = Some(text::StreamState::new(spool, initial.text.len()));
            }
        }
        if root_prim.is_none() {
            if let Some(definition) = root_definition {
                self.scene.hold_stage(definition.id.as_str());
            }
        }
        let mut root_design_done = false;
        let mut prototypes_written = false;
        let default_prim = match roots.as_slice() {
            [root] if single_root => {
                let name = text::identifier(root.name.as_deref().unwrap_or(ROOT));
                self.physics.set_parent(&format!("/{name}"));
                if self.tracks && !self.shared.is_empty() {
                    self.populate_material_paths(Some(&name));
                    self.prototypes_with_workers(workers);
                    self.out.blank();
                    prototypes_written = true;
                }
                root_design_done = self.root_occurrence(root, &mut names, &name, workers);
                Some(name)
            }
            _ => {
                if !self.ir.model.appearances.is_empty() {
                    self.looks(None);
                }
                for occurrence in roots {
                    self.occurrence(occurrence, &mut names, &[]);
                }
                if root_prim.is_none() {
                    if let Some(definition) = root_definition {
                        for mesh in self.definition_meshes(&definition.id) {
                            let name = names.unique(mesh_name(mesh));
                            self.root_mesh(mesh, &name);
                        }
                    }
                }
                let root = self.root_placement();
                for chunk in self.ir.geometry.bodies.chunks(AHEAD_FACES) {
                    let unowned: Vec<_> = chunk
                        .iter()
                        .filter(|body| !self.owned.contains(&body.id))
                        .collect();
                    self.bodies(&unowned, &mut names, &root, None);
                }
                for tessellation in &self.ir.model.tessellations {
                    if self.is_free_mesh(tessellation) {
                        let name = names.unique(mesh_name(tessellation));
                        self.root_mesh(tessellation, &name);
                    }
                }
                self.free_geometry(&mut names);
                self.joints(&mut names);
                names.first().map(str::to_owned)
            }
        };
        if !prototypes_written && !self.shared.is_empty() {
            self.prototypes_with_workers(workers);
        }
        if !root_design_done {
            self.release_mesh_state();
            self.design_layer(None, self.turn.is_none(), &names);
        }
        self.design_prims("");
        self.release_mesh_state();
        let physics = physics || !self.physics.is_empty();
        let header_changed =
            |actual: Option<&str>| actual != first.as_deref() || kilograms != physics;
        let mut chunked = std::mem::take(&mut self.out).into_chunks();
        let needs_rewrite = chunked.meta.has_physx_placeholders || !chunked.meta.prims.is_empty();
        if let Some(mut stream) = self.stream.take() {
            if stream.is_aborted()
                || chunked.stream_rollback
                || needs_rewrite
                || header_changed(default_prim.as_deref())
            {
                stream.abort();
                drop(stream);
                return LayerOutcome::NeedsBufferedRewrite;
            }
            for chunk in chunked.chunks {
                stream.flush_chunk(chunk);
            }
            let (payload, holds_prims) = stream.finish();
            let text = LayerText::Spooled(payload);
            return self.layer_done(chunked.meta, initial.values, holds_prims, text);
        }
        if let Some(spool) = spool.filter(|_| !needs_rewrite) {
            let mut skip = initial.text.len();
            let mut holds_prims = false;
            for chunk in &chunked.chunks {
                if skip >= chunk.len() {
                    skip -= chunk.len();
                    continue;
                }
                if !chunk[skip..].trim().is_empty() {
                    holds_prims = true;
                    break;
                }
                skip = 0;
            }
            if header_changed(default_prim.as_deref()) {
                let corrected = self.header(default_prim.as_deref(), physics);
                let mut remove = initial.text.len();
                while remove > 0 {
                    let Some(front) = chunked.chunks.first_mut() else {
                        break;
                    };
                    if remove >= front.len() {
                        remove -= front.len();
                        chunked.chunks.remove(0);
                    } else {
                        front.replace_range(..remove, "");
                        remove = 0;
                    }
                }
                chunked.chunks.insert(0, corrected.text);
            }
            let text = spool_text(spool, chunked.chunks);
            return self.layer_done(chunked.meta, initial.values, holds_prims, text);
        }
        let mut finished = chunked.into_text();
        let text = std::mem::take(&mut finished.text);
        let text = if finished.has_physx_placeholders {
            for (occurrence, path) in &self.paths {
                if let Some(key) =
                    physx::placeholder(&cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
                        occurrence: occurrence.clone(),
                    })
                {
                    self.target_paths.insert(key, path.clone());
                }
            }
            let (text, unresolved) = physx::resolve(&text, &self.target_paths);
            self.unwritten.solver_properties += unresolved;
            text
        } else {
            text
        };
        let cut = text::cut_links(text, &finished.prims);
        let mut text = cut.text;
        self.unwritten.cut_links = cut.links;
        self.unwritten.cut_links.extend(cut.needing.iter().cloned());
        let holds_prims = !text[initial.text.len()..].trim().is_empty();
        let actual = default_prim.filter(|name| {
            let path = format!("/{name}");
            !finished.prims.contains(&path) && !cut.needing.contains(&path)
        });
        if header_changed(actual.as_deref()) {
            let corrected = self.header(actual.as_deref(), physics);
            text.replace_range(..initial.text.len(), &corrected.text);
        }
        let text = match spool {
            Some(spool) => spool_text(spool, [text]),
            None => LayerText::Held(text),
        };
        self.layer_done(finished, initial.values, holds_prims, text)
    }

    fn layer_done(
        &mut self,
        finished: text::Finished,
        header_values: Vec<String>,
        holds_prims: bool,
        text: LayerText,
    ) -> LayerOutcome {
        self.unwritten.rounded_points = finished.rounded;
        self.unwritten.past_range_prims = finished.prims;
        self.unwritten.past_range_values = finished.values;
        self.unwritten.past_range_values.extend(header_values);
        self.unwritten.solver_properties += self.physics.unwritten_settings;
        self.unwritten.physics_properties += self.physics.unwritten_properties;
        LayerOutcome::Done {
            text,
            stored: finished.stored,
            holds_prims,
        }
    }

    fn header(&self, default_prim: Option<&str>, physics: bool) -> text::Finished {
        let mut header = Emitter::default();
        header.line(&format!("#usda {}", self.version));
        header.line("(");
        if let Some(name) = default_prim {
            header.line(&format!("    defaultPrim = {}", quoted(name)));
        }
        header.line(&format!(
            "    metersPerUnit = {}",
            real(self.metres_per_unit)
        ));
        if physics {
            header.line("    kilogramsPerUnit = 1");
        }
        header.line(&format!("    upAxis = {}", quoted(self.up_axis)));
        header.line(")");
        header.blank();
        header.finish()
    }

    fn populate_material_paths(&mut self, root: Option<&str>) {
        if self.ir.model.appearances.is_empty() {
            return;
        }
        let scope = match root {
            Some(root) => format!("/{root}/{LOOKS}"),
            None => format!("/{LOOKS}"),
        };
        let mut names = Names::default();
        for appearance in &self.ir.model.appearances {
            let name = names.unique(appearance.name.as_deref().unwrap_or("Material"));
            let path = format!("{scope}/{name}");
            self.scene.hold(
                appearance.id.as_str(),
                &path,
                crate::design::APPEARANCE,
                None,
            );
            self.materials.insert(appearance.id.to_string(), path);
        }
    }

    fn looks(&mut self, root: Option<&str>) {
        if self.ir.model.appearances.is_empty() {
            return;
        }
        let scope = match root {
            Some(root) => format!("/{root}/{LOOKS}"),
            None => format!("/{LOOKS}"),
        };
        self.out.name_next(LOOKS);
        self.out.line(&format!("def Scope {}", quoted(LOOKS)));
        self.out.open();
        let mut names = Names::default();
        for appearance in &self.ir.model.appearances {
            let name = names.unique(appearance.name.as_deref().unwrap_or("Material"));
            let path = format!("{scope}/{name}");
            self.scene.hold(
                appearance.id.as_str(),
                &path,
                crate::design::APPEARANCE,
                None,
            );
            self.materials
                .insert(appearance.id.to_string(), path.clone());
            self.material(appearance, &name, &path);
        }
        self.out.close();
        self.drain_stream();
    }

    fn group_binding_path(&self, tessellation: &str, group: &str) -> Option<String> {
        self.material_path(self.group_bindings.get(&group_key(tessellation, group))?)
    }

    fn face_binding_path(&mut self, face: &cadmpeg_ir::ids::FaceId) -> Option<String> {
        let path = self.binding_path(face)?;
        self.face_bindings.insert(face.to_string());
        Some(path)
    }

    fn binding_path(&self, id: &impl AsRef<Identity>) -> Option<String> {
        self.material_path(self.display.bindings(id).first()?)
    }

    fn material_path(&self, binding: &AppearanceBinding) -> Option<String> {
        self.materials.get(binding.appearance.as_str()).cloned()
    }

    /// The binding that the prim of `occurrence` states: that of the
    /// occurrence, else that of its definition, where no prototype states it.
    fn placed_binding(
        &self,
        occurrence: &Occurrence,
        expand: bool,
    ) -> Option<&'ir AppearanceBinding> {
        let definition = &occurrence.prototype;
        let own = self.display.bindings(&occurrence.id).first();
        own.or_else(|| {
            let inline = expand || !self.shared.contains_key(definition);
            self.display.bindings(definition).first().filter(|_| inline)
        })
        .copied()
    }

    fn binding_line(&mut self, binding: &'ir AppearanceBinding) -> Option<String> {
        let path = self.material_path(binding)?;
        self.written_bindings.insert(&binding.id);
        let strength = match binding.precedence {
            Some(cadmpeg_ir::design::configuration::AppearancePrecedence::Outer) => {
                "strongerThanDescendants"
            }
            _ => "weakerThanDescendants",
        };
        Some(format!(
            "rel material:binding = <{path}> (bindMaterialAs = \"{strength}\")"
        ))
    }

    fn effective<'a>(
        occurrence: &'a Occurrence,
        ancestors: &[&'a Occurrence],
    ) -> (std::borrow::Cow<'a, Occurrence>, bool, Vec<&'a Occurrence>) {
        let mut path = ancestors.to_vec();
        path.push(occurrence);
        let expand = !occurrence.overrides.is_empty()
            || ancestors.iter().enumerate().any(|(at, ancestor)| {
                ancestor.overrides.iter().any(|nested| {
                    let instance = path[at + 1..].iter().map(|step| &step.id);
                    nested
                        .path
                        .past(instance)
                        .is_some_and(|below| !below.is_empty())
                })
            });
        let state = InstanceState::of(&path);
        let mut effective = std::borrow::Cow::Borrowed(occurrence);
        if state != InstanceState::from(occurrence) {
            let effective = effective.to_mut();
            effective.transform = state.transform;
            effective.suppressed = state.suppressed;
            effective.visible = state.visible;
        }
        (effective, expand, path)
    }

    fn effective_bodies(
        &self,
        definition: &ProductDefinition,
        path: &[&Occurrence],
    ) -> Vec<&'ir Body> {
        let bodies = self
            .root_definition
            .and_then(|root| {
                cadmpeg_ir::products::instance_bodies(root, path, |id| {
                    self.definitions.get(id).copied()
                })
            })
            .unwrap_or(definition.bodies.as_slice());
        bodies
            .iter()
            .filter_map(|id| {
                self.index
                    .bodies(id.as_str(), cadmpeg_ir::index::StandardIndex)
            })
            .collect()
    }

    fn has_instance_bodies_on(&self, path: &[&Occurrence]) -> bool {
        self.root_definition.is_some_and(|root| {
            cadmpeg_ir::products::instance::has_instance_bodies_on(root, path, |id| {
                self.definitions.get(id).copied()
            })
        })
    }

    fn queue_occurrence(
        &self,
        occurrence: &Occurrence,
        ancestors: &[&Occurrence],
        depth: usize,
        is_root: bool,
        queue: &mut std::collections::VecDeque<brep_array::QueuedBody<'ir>>,
    ) {
        let Some(definition) = self.definitions.get(&occurrence.prototype) else {
            return;
        };
        let (_, expand, path) = Self::effective(occurrence, ancestors);
        let expand = expand || self.has_instance_bodies_on(&path);
        if !expand && self.shared.contains_key(&definition.id) {
            return;
        }
        let bodies = self.effective_bodies(definition, &path);
        let meshes = self.definition_meshes(&occurrence.prototype);
        let children: Vec<&'ir Occurrence> = self
            .owned_occurrences(definition)
            .into_iter()
            .filter(|child| expand || self.arc_reference(child).is_none())
            .collect();
        let collapsed_single_body = !is_root
            && children.is_empty()
            && self.collapsed_child(
                occurrence,
                definition,
                &bodies,
                &meshes,
                self.placed_binding(occurrence, expand).is_some(),
            ) == Some(SingleChild::Body);
        let inner_depth = if collapsed_single_body {
            depth
        } else {
            depth + 1
        };
        for body in bodies {
            queue.push_back(brep_array::QueuedBody {
                body,
                parent_depth: inner_depth,
            });
        }
        for child in children {
            self.queue_occurrence(child, &path, inner_depth, false, queue);
        }
    }

    fn prototype(&self, id: &ProductDefinitionId) -> Option<Prototype<'ir>> {
        let definition = self.definitions.get(id).copied()?;
        let mut prototype = Prototype {
            source_name: definition.source_name.as_deref(),
            bodies: self.effective_bodies(definition, &[]),
            occurrences: self.owned_occurrences(definition),
            meshes: self.definition_meshes(id),
            sole: false,
        };
        let name = prototype.source_name.unwrap_or(PROTOTYPE);
        prototype.sole = prototype.occurrences.is_empty()
            && single_child(&prototype.bodies, &prototype.meshes, name).is_some()
            && self.display.bindings(id).is_empty()
            && !self.physics.has_primitives(None, Some(id));
        Some(prototype)
    }

    fn queue_scene(&mut self, roots: &[&Occurrence], single_root: bool) {
        let mut queue = std::collections::VecDeque::new();
        let prototypes_first = single_root && self.tracks && !self.shared.is_empty();
        let queue_shared = |this: &Self, queue: &mut std::collections::VecDeque<_>| {
            for id in this.shared.keys() {
                let Some(prototype) = this.prototype(id) else {
                    continue;
                };
                let parent_depth = if prototype.sole { 1 } else { 2 };
                for body in prototype.bodies {
                    queue.push_back(brep_array::QueuedBody { body, parent_depth });
                }
                for child in prototype.occurrences {
                    this.queue_occurrence(child, &[], 2, false, queue);
                }
            }
        };
        if prototypes_first {
            queue_shared(self, &mut queue);
        }
        for root in roots {
            self.queue_occurrence(root, &[], 0, single_root, &mut queue);
        }
        for body in self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| !self.owned.contains(&body.id))
        {
            queue.push_back(brep_array::QueuedBody {
                body,
                parent_depth: 0,
            });
        }
        if !prototypes_first {
            queue_shared(self, &mut queue);
        }
        self.pending = queue;
    }

    fn root_occurrence(
        &mut self,
        root: &Occurrence,
        names: &mut Names,
        name: &str,
        workers: usize,
    ) -> bool {
        self.occurrence_prim(root, names, Some((name, workers)), &[])
    }

    fn occurrence(
        &mut self,
        occurrence: &Occurrence,
        names: &mut Names,
        ancestors: &[&Occurrence],
    ) {
        self.occurrence_prim(occurrence, names, None, ancestors);
    }

    /// Writes the prim of `occurrence`. `root` is the name of the one root
    /// prim and the number of workers. Returns whether root design prims were
    /// emitted inline inside the root prim.
    fn occurrence_prim(
        &mut self,
        occurrence: &Occurrence,
        names: &mut Names,
        root: Option<(&str, usize)>,
        ancestors: &[&Occurrence],
    ) -> bool {
        let root = root.map(|(name, _)| name);
        let (mut effective, expand, path) = Self::effective(occurrence, ancestors);
        let expand = expand || self.has_instance_bodies_on(&path);
        let definition = self.definitions.get(&occurrence.prototype).copied();
        if self.presence.absence(&path).is_some() {
            effective.to_mut().suppressed = Some(true);
        }
        let occurrence = effective.as_ref();
        let active = self.occurrence_active.last().copied().unwrap_or(true)
            && occurrence.suppressed != Some(true);
        self.occurrence_active.push(active);
        let name = match root {
            Some(root) => {
                names.reserve(root);
                root.to_owned()
            }
            None => names.unique(occurrence.name.as_deref().unwrap_or("Occurrence")),
        };
        self.stack.push(name.clone());
        if self.tracks && active {
            let path = format!("{}/{name}", self.out.path());
            self.scene.hold(
                occurrence.id.as_str(),
                &path,
                crate::design::OCCURRENCE,
                None,
            );
            self.scene.hold(
                occurrence.prototype.as_str(),
                &path,
                crate::design::DEFINITION,
                None,
            );
            if let Some(prototype) = self.shared.get(&occurrence.prototype).filter(|_| !expand) {
                self.scene.place(prototype, &path);
            }
        }
        if active && !self.ambiguous_occurrences.contains(&occurrence.id) {
            self.paths
                .insert(occurrence.id.clone(), format!("/{}", self.stack.join("/")));
        }
        // A rigid body inside another one does not move with it.
        let nested = self.paths.contains_key(&occurrence.id)
            && self.physics.is_rigid(&occurrence.id)
            && ancestors
                .iter()
                .any(|above| self.physics.is_rigid(&above.id));
        let above = nested
            .then(|| InstanceState::placement(ancestors, 0))
            .flatten();
        let placed = above.and_then(|above| {
            let placed = above.compose(occurrence.transform.unwrap_or_default());
            placed.ok()
        });
        let turn = self
            .turn
            .filter(|_| self.stack.len() == 1 || placed.is_some());
        let (schemas, properties) = self.physics.occurrence(&occurrence.id, above, turn);
        let mut placement = Placement {
            resets: placed.is_some(),
            turn,
            transform: placed.as_ref().or(occurrence.transform.as_ref()),
            scale: [1.0; 3],
            hidden: occurrence.visible == Some(false) || !self.display.is_shown(&occurrence.id),
            metadata: schemas,
            properties,
        };
        if occurrence.suppressed == Some(true) {
            placement.metadata.push("active = false".to_owned());
        }
        let is_shared = self.shared.contains_key(&occurrence.prototype);
        let prototype = self.shared.get(&occurrence.prototype).filter(|_| !expand);
        let inherited = prototype
            .zip(definition)
            .and_then(|(prototype, definition)| {
                display_name(definition.source_name.as_deref(), prototype)
            });
        let occ_name = occurrence.name.as_deref().filter(|s| !s.trim().is_empty());
        let shown_name = display_name(occurrence.name.as_deref(), &name)
            .or_else(|| inherited.map(|_| display_name_line(&name)))
            .or_else(|| {
                let definition = definition.filter(|definition| {
                    !is_shared && !matches!(definition.storage, Storage::External(_))
                })?;
                display_name(definition.source_name.as_deref(), &name)
            });
        if !is_shared {
            if let (Some(occ_name), Some(definition)) = (occ_name, definition) {
                if !matches!(definition.storage, Storage::External(_)) {
                    if let Some(def_name) = definition
                        .source_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty() && *s != occ_name)
                    {
                        self.unwritten
                            .definition_names
                            .entry(definition.id.clone())
                            .or_insert_with(|| def_name.to_owned());
                    }
                }
            }
        }
        placement.metadata.extend(shown_name);
        match definition.map(|definition| &definition.storage) {
            Some(Storage::External(document)) => {
                if let Some(path) = &document.path {
                    placement.metadata.push(format!(
                        "prepend references = {}",
                        external_reference(path.as_str(), document.object.as_ref())
                    ));
                } else {
                    self.unwritten
                        .references
                        .insert(occurrence.id.as_str().to_owned());
                }
            }
            Some(_) => {
                if let Some(prototype) = prototype {
                    placement
                        .metadata
                        .push(format!("prepend references = </{PROTOTYPES}/{prototype}>"));
                }
            }
            None => {}
        }
        let shared = !expand
            && definition.is_some_and(|definition| self.shared.contains_key(&definition.id));
        let mut children: Vec<&'ir Occurrence> = if shared {
            Vec::new()
        } else {
            self.children(occurrence)
        };
        let mut references = Vec::new();
        children.retain(
            |child| match (!expand).then(|| self.arc_reference(child)).flatten() {
                Some(reference) => {
                    references.push(reference);
                    false
                }
                None => true,
            },
        );
        match references.as_slice() {
            [] => {}
            [reference] => placement
                .metadata
                .push(format!("prepend references = {reference}")),
            _ => placement
                .metadata
                .push(format!("prepend references = [{}]", references.join(", "))),
        }
        let bodies = definition
            .filter(|_| !shared)
            .map(|d| self.effective_bodies(d, &path))
            .unwrap_or_default();
        let meshes: Vec<&'ir Tessellation> = if shared {
            Vec::new()
        } else {
            self.definition_meshes(&occurrence.prototype)
        };
        let binding = self.placed_binding(occurrence, expand);
        let has_binding = binding.is_some();
        if has_binding {
            placement.metadata.push(MATERIAL_BINDING_API.to_owned());
        }
        if root.is_none() {
            let line = binding.and_then(|binding| self.binding_line(binding));
            placement.properties.extend(line);
        }
        let occurrence_approximation = self
            .physics
            .occurrence_approximation(&occurrence.id)
            .cloned();
        if root.is_none() && children.is_empty() && !shared {
            if let Some(child) = definition.and_then(|definition| {
                self.collapsed_child(occurrence, definition, &bodies, &meshes, has_binding)
            }) {
                match child {
                    SingleChild::Body => {
                        self.body(
                            bodies[0],
                            names,
                            &placement,
                            Some(&name),
                            occurrence_approximation.as_ref(),
                        );
                        self.stack.pop();
                        self.occurrence_active.pop();
                        return false;
                    }
                    SingleChild::Mesh => {
                        let mesh = meshes[0];
                        placement.hidden |= !self.display.is_shown(&mesh.id);
                        if let Some((approximation, _)) = occurrence_approximation {
                            attach_approximation(&mut placement, approximation);
                        }
                        let instance = path.iter().map(|placed| placed.id.clone()).collect();
                        self.mesh(mesh, &name, None, &placement, None, Some(instance));
                        self.stack.pop();
                        self.occurrence_active.pop();
                        return false;
                    }
                }
            }
        }
        if let Some((_, ids)) = occurrence_approximation {
            self.unwritten.approximations.extend(ids);
        }
        if let Some(kind) = self.model_kind(occurrence) {
            placement.metadata.push(format!("kind = {}", quoted(kind)));
        }
        let head = if shared {
            placement
                .metadata
                .insert(0, "instanceable = true".to_owned());
            "def"
        } else {
            "def Xform"
        };
        self.prim_head(head, &name, &placement.metadata);
        self.out.open();
        self.placement(&placement);
        if root.is_some() {
            self.looks(root);
        }
        if root.is_some() {
            if let Some(line) = binding.and_then(|binding| self.binding_line(binding)) {
                self.out.line(&line);
            }
        }
        let mut child_names = Names::default();
        child_names.reserve(LOOKS);
        if root.is_some() {
            child_names.reserve(physics::PHYSICS);
        }
        if shared {
            for body in definition
                .map(|definition| definition.bodies.as_slice())
                .unwrap_or_default()
            {
                child_names.reserve(&self.body_name(body));
            }
        }
        self.bodies(&bodies, &mut child_names, &Placement::default(), None);
        self.definition_mesh_prims(&meshes, &mut child_names);
        if !shared {
            let primitives = self
                .physics
                .primitives(Some(&occurrence.id), Some(&occurrence.prototype));
            self.primitive_prims(&primitives, &mut child_names);
        }
        for child in children {
            self.occurrence(child, &mut child_names, &path);
        }
        let mut root_design_done = false;
        if let Some(root) = root {
            self.joints(&mut child_names);
            if self.tracks {
                let unmoved = occurrence
                    .transform
                    .is_none_or(|transform| transform == Transform::identity());
                self.release_mesh_state();
                self.design_layer(Some((root, &occurrence.prototype)), unmoved, &child_names);
                self.design_prims(&format!("/{root}"));
                root_design_done = true;
            }
        }
        self.out.close();
        self.drain_stream();
        self.stack.pop();
        self.occurrence_active.pop();
        root_design_done
    }

    fn collapsed_child(
        &self,
        occurrence: &Occurrence,
        definition: &ProductDefinition,
        bodies: &[&'ir Body],
        meshes: &[&'ir Tessellation],
        has_binding: bool,
    ) -> Option<SingleChild> {
        if matches!(definition.storage, Storage::External(_))
            || self
                .physics
                .has_primitives(Some(&occurrence.id), Some(&occurrence.prototype))
        {
            return None;
        }
        let child = single_child(
            bodies,
            meshes,
            occurrence.name.as_deref().unwrap_or("Occurrence"),
        )?;
        match child {
            SingleChild::Body if !has_binding => Some(SingleChild::Body),
            SingleChild::Mesh
                if meshes.first().is_some_and(|mesh| {
                    !has_binding || self.display.bindings(&mesh.id).is_empty()
                }) =>
            {
                Some(SingleChild::Mesh)
            }
            _ => None,
        }
    }

    fn is_leaf(&self, occurrence: &Occurrence) -> bool {
        let (_, expand, path) = Self::effective(occurrence, &[]);
        let expand = expand || self.has_instance_bodies_on(&path);
        self.children(occurrence).is_empty()
            && (expand || !self.shared.contains_key(&occurrence.prototype))
            && self
                .definitions
                .get(&occurrence.prototype)
                .copied()
                .is_some_and(|definition| {
                    self.collapsed_child(
                        occurrence,
                        definition,
                        &self.effective_bodies(definition, &path),
                        &self.definition_meshes(&definition.id),
                        self.placed_binding(occurrence, expand).is_some(),
                    )
                    .is_some()
                })
    }

    fn release_mesh_state(&mut self) {
        self.positions.clear();
        self.body_tessellations.clear();
        self.definition_meshes.clear();
        self.mesh_options.clear();
        self.tessellator =
            cadmpeg_tessellate::Tessellator::new(self.ir, cadmpeg_tessellate::Options::default());
    }

    fn definition_meshes(&self, definition: &ProductDefinitionId) -> Vec<&'ir Tessellation> {
        self.definition_meshes
            .get(definition)
            .cloned()
            .unwrap_or_default()
    }

    fn is_free_mesh(&self, tessellation: &Tessellation) -> bool {
        match &tessellation.of {
            Meshed::Body { .. } => false,
            Meshed::Definition { definition, .. } => {
                !self.definition_meshes.contains_key(definition)
            }
            Meshed::Display { .. } | Meshed::Presentation { .. } => false,
            Meshed::Unresolved => true,
        }
    }

    fn root_mesh(&mut self, mesh: &'ir Tessellation, name: &str) {
        let placement = Placement {
            hidden: !self.display.is_shown(&mesh.id),
            metadata: display_name(own_mesh_name(mesh), name)
                .into_iter()
                .collect(),
            ..self.root_placement()
        };
        self.mesh(mesh, name, None, &placement, None, None);
    }

    fn definition_mesh_prims(&mut self, meshes: &[&'ir Tessellation], names: &mut Names) {
        for mesh in meshes {
            let name = names.unique(mesh_name(mesh));
            let placement = Placement {
                hidden: !self.display.is_shown(&mesh.id),
                metadata: display_name(own_mesh_name(mesh), &name)
                    .into_iter()
                    .collect(),
                ..Placement::default()
            };
            self.mesh(mesh, &name, None, &placement, None, None);
        }
    }

    fn owned_occurrences(&self, definition: &ProductDefinition) -> Vec<&'ir Occurrence> {
        definition
            .occurrences
            .iter()
            .filter_map(|id| self.occurrences.get(id).copied())
            .collect()
    }

    fn children(&self, occurrence: &Occurrence) -> Vec<&'ir Occurrence> {
        self.definitions
            .get(&occurrence.prototype)
            .copied()
            .map(|definition| self.owned_occurrences(definition))
            .unwrap_or_default()
    }

    fn arc_reference(&self, child: &Occurrence) -> Option<String> {
        let document =
            self.definitions.get(&child.prototype).copied().and_then(
                |definition| match &definition.storage {
                    Storage::External(document) => Some(document),
                    Storage::Embedded | Storage::File { .. } => None,
                },
            )?;
        let path = document.path.as_ref()?;
        let placed = child.transform.is_some_and(|transform| {
            transform.affine_rows() != Transform::identity().affine_rows()
        }) || child.visible.is_some()
            || self.presence.absence(&[child]).is_some()
            || !child.overrides.is_empty();
        if placed
            || self.placed_binding(child, false).is_some()
            || self.physics.has_occurrence(&child.id, &child.prototype)
            || !self.children(child).is_empty()
        {
            return None;
        }
        Some(external_reference(path.as_str(), document.object.as_ref()))
    }

    fn prim_head(&mut self, head: &str, name: &str, metadata: &[String]) {
        self.out.name_next(name);
        let metadata = merged_api_schemas(metadata);
        if metadata.is_empty() {
            self.out.line(&format!("{head} {}", quoted(name)));
            return;
        }
        self.out.line(&format!("{head} {} (", quoted(name)));
        for item in &metadata {
            self.out.line(&format!("    {item}"));
        }
        self.out.line(")");
    }

    fn primitive_prims(&mut self, primitives: &[physics::Primitive], names: &mut Names) {
        for primitive in primitives {
            let name = names.unique("Collider");
            let placement = Placement {
                transform: Some(&primitive.prim.transform),
                scale: primitive.prim.scale,
                properties: primitive.physics.1.clone(),
                ..Placement::default()
            };
            self.prim_head(
                &format!("def {}", primitive.prim.type_name),
                &name,
                &primitive.physics.0,
            );
            self.out.open();
            for line in &primitive.prim.properties {
                self.out.line(line);
            }
            self.out.line("uniform token purpose = \"guide\"");
            self.placement(&placement);
            self.out.close();
        }
    }

    fn placement(&mut self, placement: &Placement<'_>) {
        if placement.hidden {
            self.out.line("token visibility = \"invisible\"");
        }
        let mut order = Vec::new();
        if placement.resets {
            order.push("\"!resetXformStack!\"".to_owned());
        }
        if let Some(angle) = placement.turn {
            self.out
                .line(&format!("double {UP_AXIS_OP} = {}", real(angle)));
            order.push(format!("\"{UP_AXIS_OP}\""));
        }
        if let Some(transform) = placement.transform {
            let rows = transform.affine_rows();
            if rows != Transform::identity().affine_rows() {
                let [r0, r1, r2] = rows;
                let matrix = format!(
                    "({}, {}, {}, {})",
                    tuple(&[r0[0], r1[0], r2[0], 0.0].map(normalize_zero)),
                    tuple(&[r0[1], r1[1], r2[1], 0.0].map(normalize_zero)),
                    tuple(&[r0[2], r1[2], r2[2], 0.0].map(normalize_zero)),
                    tuple(
                        &[
                            r0[3] / self.millimetres_per_unit,
                            r1[3] / self.millimetres_per_unit,
                            r2[3] / self.millimetres_per_unit,
                            1.0
                        ]
                        .map(normalize_zero)
                    ),
                );
                self.out
                    .line(&format!("matrix4d xformOp:transform = {matrix}"));
                order.push("\"xformOp:transform\"".to_owned());
            }
        }
        if placement.scale != [1.0; 3] {
            self.out.line(&format!(
                "double3 xformOp:scale = {}",
                tuple(&placement.scale.map(normalize_zero))
            ));
            order.push("\"xformOp:scale\"".to_owned());
        }
        if !order.is_empty() {
            self.out.line(&format!(
                "uniform token[] xformOpOrder = [{}]",
                order.join(", ")
            ));
        }
        for line in &placement.properties {
            self.out.line(line);
        }
    }

    fn body_name(&self, id: &BodyId) -> String {
        let body = self
            .index
            .bodies(id.as_str(), cadmpeg_ir::index::StandardIndex);
        text::identifier(body.and_then(|body| body.name.as_deref()).unwrap_or("Body"))
    }

    fn geometry(&mut self, body: &'ir Body) -> Vec<Geometry<'ir>> {
        if self.prepared.is_empty() {
            let next: Vec<_> = self.pending.iter().take(AHEAD_BODIES).copied().collect();
            let count = self.mesh_ahead(&next, AHEAD_FACES);
            self.pending.drain(..count);
        }
        let prepared = if self
            .prepared
            .front()
            .is_some_and(|prepared| prepared.body == &body.id)
        {
            self.prepared.pop_front()
        } else {
            let saved = std::mem::take(&mut self.prepared);
            let one = [brep_array::QueuedBody {
                body,
                parent_depth: self.out.current_depth(),
            }];
            self.mesh_ahead(&one, AHEAD_FACES);
            let built = self.prepared.pop_front();
            self.prepared = saved;
            built
        };
        let mut prims = match prepared {
            Some(prepared) => {
                self.unwritten.breps.extend(prepared.breps);
                self.unwritten
                    .untrimmed_breps
                    .extend(prepared.untrimmed_breps);
                self.unwritten.pole_breps.extend(prepared.pole_breps);
                self.unwritten.unprojected_guides += prepared.unprojected_guides;
                self.unwritten.outside_pcurve_ranges += prepared.outside_pcurve_ranges;
                self.unwritten.unmeshed.extend(prepared.faults.unmeshed);
                self.unwritten.refusal = self.unwritten.refusal.or(prepared.refusal);
                self.unwritten.coarse.extend(prepared.faults.coarse);
                self.unwritten
                    .fallback_normals
                    .extend(prepared.faults.fallback_normals);
                self.unwritten
                    .sense_reversed
                    .extend(prepared.faults.sense_reversed);
                self.unwritten.tessellated_bodies += usize::from(prepared.tessellated);
                self.written_display_meshes
                    .extend(prepared.prims.iter().filter_map(|prim| match prim {
                        Geometry::Mesh(mesh) => Some(mesh.id.to_string()),
                        _ => None,
                    }));
                prepared.prims
            }
            None => Vec::new(),
        };
        let wires = self.wire_curves(body);
        if !wires.is_empty() {
            prims.push(Geometry::Wires(wires));
        }
        prims
    }

    fn bodies(
        &mut self,
        bodies: &[&'ir Body],
        names: &mut Names,
        placement: &Placement<'_>,
        name: Option<&str>,
    ) {
        for body in bodies {
            self.body(body, names, placement, name, None);
        }
    }

    fn body(
        &mut self,
        body: &'ir Body,
        names: &mut Names,
        placement: &Placement<'_>,
        name: Option<&str>,
        extra_approximation: Option<&(physics::PrimPhysics, Vec<cadmpeg_ir::ids::ColliderId>)>,
    ) {
        let mut prims = self.geometry(body);
        if prims.is_empty() {
            if name.is_none() {
                return;
            }
        } else {
            self.written_bodies.insert(&body.id);
        }
        let mut placement = placement.clone();
        placement.hidden |= !self.display.is_shown(&body.id);
        let name = name.map_or_else(
            || {
                let name = names.unique(body.name.as_deref().unwrap_or("Body"));
                let shown = display_name(body.name.as_deref(), &name);
                placement.metadata.extend(shown);
                name
            },
            str::to_owned,
        );
        if self.tracks && !prims.is_empty() {
            let path = format!("{}/{name}", self.out.path());
            self.scene
                .hold(body.id.as_str(), &path, crate::design::BODY, None);
        }
        let count =
            |shape: fn(&Geometry<'_>) -> bool| prims.iter().filter(|prim| shape(prim)).count();
        let meshes = count(|prim| matches!(prim, Geometry::Mesh(_) | Geometry::Meshed(..)));
        let patches = count(|prim| matches!(prim, Geometry::Patch(_)));
        let has_collider = !self.physics.collider(&body.id).0.is_empty();
        if has_collider && meshes + patches == 0 {
            self.unwritten.colliders.insert(body.id.clone());
        } else if self.physics.approximation(&body.id).is_some() && (patches > 0 || meshes > 1) {
            self.unwritten.split_approximations.insert(body.id.clone());
        }
        if body.transform.is_none() && prims.len() == 1 {
            let (schemas, properties) = self.physics.body(&body.id, placement.turn);
            placement.metadata.extend(schemas);
            placement.properties.extend(properties);
            if let Some(prim) = prims.pop() {
                if let Some((approximation, ids)) = extra_approximation {
                    if !matches!(prim, Geometry::Mesh(_) | Geometry::Meshed(..)) {
                        self.unwritten.approximations.extend(ids.iter().cloned());
                    } else if self.physics.approximation(&body.id).is_none() {
                        attach_approximation(&mut placement, approximation.clone());
                    } else {
                        self.unwritten.approximations.extend(ids.iter().cloned());
                    }
                }
                self.geometry_prim(prim, &name, body, &placement);
            }
            return;
        }
        if let Some((_, ids)) = extra_approximation {
            self.unwritten.approximations.extend(ids.iter().cloned());
        }
        let (schemas, physics) = self.physics.body(&body.id, placement.turn);
        let mut metadata = std::mem::take(&mut placement.metadata);
        if body.transform.is_none() {
            metadata.extend(schemas);
            placement.properties.extend(physics);
        } else if !schemas.is_empty() || !physics.is_empty() {
            self.unwritten.body_physics.insert(body.id.clone());
        }
        self.prim_head("def Xform", &name, &metadata);
        self.out.open();
        self.placement(&placement);
        let inner = Placement {
            transform: body.transform.as_ref(),
            ..Placement::default()
        };
        let mut children = Names::default();
        let brep = prims
            .iter()
            .any(|prim| matches!(prim, Geometry::Brep(_)))
            .then(|| children.unique(brep_array::PRIM_NAME));
        for prim in prims {
            let base = match &prim {
                Geometry::Brep(_) => {
                    let name = brep.clone().unwrap_or_default();
                    self.geometry_prim(prim, &name, body, &inner);
                    continue;
                }
                Geometry::Mesh(_) | Geometry::Meshed(..) => "Mesh",
                Geometry::Patch(_) => "Patch",
                Geometry::Wires(_) => "Curves",
            };
            let mut placement = inner.clone();
            let fallback = !matches!(prim, Geometry::Wires(_));
            if let Some(brep) = brep.as_ref().filter(|_| fallback) {
                placement.metadata.push(format!(
                    "prepend apiSchemas = [{}]",
                    quoted(crate::brep::solid::MESH_API)
                ));
                placement.properties.push(format!(
                    "rel {} = <{}/{brep}>",
                    crate::brep::solid::MESH_SOURCE,
                    self.out.path()
                ));
            }
            let child = children.unique(base);
            self.geometry_prim(prim, &child, body, &placement);
        }
        self.out.close();
    }

    fn geometry_prim(
        &mut self,
        prim: Geometry<'ir>,
        name: &str,
        body: &'ir Body,
        placement: &Placement<'_>,
    ) {
        let mut placement = placement.clone();
        let is_mesh = matches!(prim, Geometry::Mesh(_) | Geometry::Meshed(..));
        if is_mesh || matches!(prim, Geometry::Patch(_)) {
            let approximation = self.physics.approximation(&body.id).filter(|_| is_mesh);
            let collider = self.physics.collider(&body.id);
            for (schemas, properties) in [&collider].into_iter().chain(approximation) {
                placement.metadata.extend(schemas.iter().cloned());
                placement.properties.extend(properties.iter().cloned());
            }
        }
        match prim {
            Geometry::Brep(brep) => self.brep_array_prim(*brep, name, body, &placement),
            Geometry::Mesh(tessellation) => {
                self.mesh(tessellation, name, Some(body), &placement, None, None);
            }
            Geometry::Meshed(tessellation, tessellation_id, faces, properties) => {
                self.mesh_with(
                    match tessellation.as_deref() {
                        Some(t) => MeshTessellation::Loaded(t),
                        None => MeshTessellation::Consumed(&tessellation_id),
                    },
                    name,
                    Some(body),
                    &placement,
                    Some((&faces, properties)),
                    None,
                );
            }
            Geometry::Patch(patch) => self.patch(&patch, body, name, &placement),
            Geometry::Wires(curves) => self.wire_prim(&curves, Some(body), name, &placement),
        }
        self.drain_stream();
    }

    fn ordered<T>(
        &self,
        records: impl Iterator<Item = &'ir T>,
        id: impl Fn(&T) -> &str,
    ) -> Vec<&'ir T> {
        ordered_records(&self.positions, records, id)
    }
}

/// The parameter range that the knots of `nurbs` give, in U and in V.
fn knot_domain(nurbs: &NurbsSurface) -> Option<[[f64; 2]; 2]> {
    let u = nurbs_pcurve_parameter_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count())?;
    let v = nurbs_pcurve_parameter_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count())?;
    Some([u.endpoints(), v.endpoints()])
}

pub(super) fn whole_domain_of(
    index: &ModelIndex<'_>,
    face: &cadmpeg_ir::topology::Face,
    nurbs: &NurbsSurface,
) -> bool {
    let Some(
        FaceBoundary::Unspecified([loop_id])
        | FaceBoundary::Classified {
            outer: loop_id,
            inner: [],
        },
    ) = face.loops.boundary()
    else {
        return false;
    };
    let Some(loop_) = index.loops(loop_id.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return false;
    };
    let Some([u, v]) = knot_domain(nurbs) else {
        return false;
    };
    !loop_.coedges().is_empty()
        && loop_.coedges().iter().all(|coedge| {
            let Some(pcurve) = index
                .coedges(coedge.as_str(), cadmpeg_ir::index::StandardIndex)
                .and_then(|coedge| match coedge.pcurves.as_slice() {
                    [use_] => Some(use_),
                    _ => None,
                })
                .and_then(|use_| {
                    index.pcurves(use_.pcurve.as_str(), cadmpeg_ir::index::StandardIndex)
                })
            else {
                return false;
            };
            let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs: pcurve } =
                &pcurve.geometry
            else {
                return false;
            };
            let points = pcurve.control_points();
            let [first, last] = [points.first(), points.last()];
            let (Some(first), Some(last)) = (first, last) else {
                return false;
            };
            let (a, b) = (first.get(), last.get());
            let on = |value: f64, range: [f64; 2]| value == range[0] || value == range[1];
            points.len() == 2 && ((a.u == b.u && on(a.u, u)) || (a.v == b.v && on(a.v, v)))
        })
}

pub(super) fn body_faces_of<'ir>(
    index: &ModelIndex<'ir>,
    positions: &FastMap<&'ir str, u32>,
    body: &Body,
) -> Vec<(
    &'ir cadmpeg_ir::topology::Face,
    Option<&'ir cadmpeg_ir::geometry::Surface>,
)> {
    let query = cadmpeg_ir::index::StandardIndex;
    let mut out = Vec::new();
    let lists = index.child_lists();
    for region in ordered_records(
        positions,
        lists.stated_body_regions(&body.id).iter().copied(),
        |region| region.id.as_str(),
    ) {
        for shell in ordered_records(
            positions,
            region
                .stated_shells()
                .filter_map(|shell| index.shells(shell.as_str(), query)),
            |shell| shell.id.as_str(),
        ) {
            for face in ordered_records(
                positions,
                lists.stated_shell_faces(&shell.id).iter().copied(),
                |face| face.id.as_str(),
            ) {
                let surface = index.surfaces(face.surface.as_str(), query);
                out.push((face, surface));
            }
        }
    }
    out
}

pub(super) fn ordered_records<'ir, T>(
    positions: &FastMap<&'ir str, u32>,
    records: impl Iterator<Item = &'ir T>,
    id: impl Fn(&T) -> &str,
) -> Vec<&'ir T> {
    let mut out: Vec<(u32, &'ir T)> = records
        .filter_map(|record| Some((*positions.get(id(record))?, record)))
        .collect();
    out.sort_by_key(|(position, _)| *position);
    out.dedup_by_key(|(position, _)| *position);
    out.into_iter().map(|(_, record)| record).collect()
}

impl<'ir> Writer<'ir> {
    fn own_face_color(
        &mut self,
        face: &cadmpeg_ir::ids::FaceId,
        of_body: Option<Color>,
    ) -> Option<Look<'ir>> {
        let look = self.display.stated(face)?;
        if look.color == of_body {
            return None;
        }
        self.colored_faces.insert(face.to_string());
        Some(look)
    }

    fn face_colors(
        &mut self,
        of_body: Option<Color>,
        faces: &[brep::FaceTriangles],
        groups: &[cadmpeg_ir::tessellation::TessellationTriangleGroup],
    ) -> Vec<(Option<Color>, Vec<usize>)> {
        let mut shown = Vec::new();
        for (face, triangles) in faces {
            if let Some(look) = self.own_face_color(face, of_body) {
                shown.push((look.color, triangles.clone().collect()));
            }
        }
        for group in groups {
            let Some(face) = &group.face else {
                continue;
            };
            if let Some(look) = self.own_face_color(face, of_body) {
                let triangles = group
                    .triangles
                    .iter()
                    .filter_map(|triangle| usize::try_from(*triangle).ok())
                    .collect();
                shown.push((look.color, triangles));
            }
        }
        shown
    }

    fn triangle_color_primvars(
        &mut self,
        base: Option<Color>,
        shown: &[(Option<Color>, Vec<usize>)],
        count: usize,
    ) {
        if shown.is_empty() {
            self.color_primvars(base);
            return;
        }
        let mut colors: Vec<Option<Color>> = vec![base];
        let mut indices: Vec<usize> = std::iter::repeat_n(0, count).collect();
        for (color, triangles) in shown {
            let at = colors
                .iter()
                .position(|held| held == color)
                .unwrap_or_else(|| {
                    colors.push(*color);
                    colors.len() - 1
                });
            for triangle in triangles {
                if let Some(index) = indices.get_mut(*triangle) {
                    *index = at;
                }
            }
        }
        let indices: Vec<_> = indices.iter().map(ToString::to_string).collect();
        let values: Vec<_> = colors
            .iter()
            .map(|color| match color {
                Some(color) => floats(&[
                    crate::color::decode(color.r()),
                    crate::color::decode(color.g()),
                    crate::color::decode(color.b()),
                ]),
                None => floats(&crate::color::UNSTATED),
            })
            .collect();
        self.indexed_primvar("color3f[] primvars:displayColor", &values, &indices);
        let opacity = |color: &Option<Color>| color.map_or(1.0, Color::a);
        if colors.iter().any(|color| opacity(color) < 1.0) {
            let values: Vec<_> = colors.iter().map(|color| float(opacity(color))).collect();
            self.indexed_primvar("float[] primvars:displayOpacity", &values, &indices);
        }
    }

    fn indexed_primvar(&mut self, head: &str, values: &[String], indices: &[String]) {
        self.out.array(head, values, " (");
        self.out.line("    interpolation = \"uniform\"");
        self.out.line(")");
        let name = head.split_once(' ').map_or(head, |(_, name)| name);
        self.out
            .array(&format!("int[] {name}:indices"), indices, "");
    }

    fn color_primvars(&mut self, color: Option<Color>) {
        let Some(color) = color else {
            return;
        };
        self.out.line(&format!(
            "color3f[] primvars:displayColor = [{}] (",
            floats(&[
                crate::color::decode(color.r()),
                crate::color::decode(color.g()),
                crate::color::decode(color.b())
            ])
        ));
        self.out.line("    interpolation = \"constant\"");
        self.out.line(")");
        if color.a() < 1.0 {
            self.out.line(&format!(
                "float[] primvars:displayOpacity = [{}] (",
                float(color.a())
            ));
            self.out.line("    interpolation = \"constant\"");
            self.out.line(")");
        }
    }

    fn point_text(&mut self, point: cadmpeg_ir::math::Point3) -> (String, [f32; 3]) {
        let (scene, values) = scene_point(&mut self.out, self.millimetres_per_unit, point);
        (point32(&scene), values)
    }

    fn geometry_head(
        &mut self,
        prim_type: &str,
        name: &str,
        placement: &Placement<'_>,
        binding: Option<&str>,
    ) {
        let mut metadata = placement.metadata.clone();
        if binding.is_some() {
            metadata.push(MATERIAL_BINDING_API.to_owned());
        }
        self.prim_head(&format!("def {prim_type}"), name, &metadata);
        self.out.open();
        self.placement(placement);
        if let Some(path) = binding {
            self.out.line(&format!("rel material:binding = <{path}>"));
        }
    }

    fn geom_subset<T: ToString>(
        &mut self,
        name: &str,
        family: &str,
        indices: &[T],
        binding: Option<&str>,
    ) {
        let metadata = if binding.is_some() {
            vec![MATERIAL_BINDING_API.to_owned()]
        } else {
            Vec::new()
        };
        self.prim_head("def GeomSubset", name, &metadata);
        self.out.open();
        self.out.line("uniform token elementType = \"face\"");
        self.out
            .line(&format!("uniform token familyName = {}", quoted(family)));
        self.out.array(
            "int[] indices",
            &indices.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "",
        );
        if let Some(path) = binding {
            self.out.line(&format!("rel material:binding = <{path}>"));
        }
        self.out.close();
    }

    fn mesh(
        &mut self,
        tessellation: &Tessellation,
        name: &str,
        body: Option<&Body>,
        placement: &Placement<'_>,
        derived: Option<(&[brep::FaceTriangles], Option<Box<text::Finished>>)>,
        instance: Option<OccurrencePath>,
    ) {
        self.mesh_with(
            MeshTessellation::Loaded(tessellation),
            name,
            body,
            placement,
            derived,
            instance,
        );
    }

    fn mesh_with(
        &mut self,
        source: MeshTessellation<'_>,
        name: &str,
        body: Option<&Body>,
        placement: &Placement<'_>,
        derived: Option<(&[brep::FaceTriangles], Option<Box<text::Finished>>)>,
        instance: Option<OccurrencePath>,
    ) {
        let (tessellation, tessellation_id) = match source {
            MeshTessellation::Loaded(t) => (Some(t), &t.id),
            MeshTessellation::Consumed(id) => (None, id),
        };
        let binding = self
            .binding_path(tessellation_id)
            .or_else(|| body.and_then(|body| self.binding_path(&body.id)));
        self.geometry_head("Mesh", name, placement, binding.as_deref());
        if self.tracks {
            let path = self.out.path();
            self.scene
                .hold(tessellation_id.as_str(), &path, crate::design::MESH, None);
        }
        let (faces, properties) = derived.unwrap_or_default();
        if let Some(properties) = properties {
            self.out.append(*properties);
        } else if let Some(properties) = self.preformatted_meshes.remove(tessellation_id) {
            self.out.append(properties);
        } else if let Some(tessellation) = tessellation {
            mesh_properties(&mut self.out, self.millimetres_per_unit, tessellation);
        }
        let colors = tessellation.and_then(Tessellation::colors);
        if let Some(colors) = colors {
            let interpolation = match colors.addressing {
                ColorAddressing::Vertex => "vertex",
                ColorAddressing::Corner => "faceVarying",
                ColorAddressing::Triangle => "uniform",
            };
            let rgb: Vec<_> = colors
                .values
                .iter()
                .map(|c| {
                    floats(&[
                        crate::color::decode(c.r()),
                        crate::color::decode(c.g()),
                        crate::color::decode(c.b()),
                    ])
                })
                .collect();
            let alpha: Vec<_> = colors.values.iter().map(|c| float(c.a())).collect();
            self.out
                .array("color3f[] primvars:displayColor", &rgb, " (");
            self.out
                .line(&format!("    interpolation = {}", quoted(interpolation)));
            self.out.line(")");
            self.out
                .array("float[] primvars:displayOpacity", &alpha, " (");
            self.out
                .line(&format!("    interpolation = {}", quoted(interpolation)));
            self.out.line(")");
        } else {
            let state = tessellation.and_then(|tessellation| tessellation.state.clone());
            let of_mesh = if instance.is_none() && state.is_none() {
                self.display.look(tessellation_id).map(|look| look.color)
            } else {
                let target = cadmpeg_ir::references::InstanceTarget {
                    entity: AppearanceTarget::Tessellation(tessellation_id.clone()),
                    path: instance,
                    state,
                };
                self.placed.color(&target).ok().map(|color| {
                    color.or_else(|| {
                        let body = AppearanceTarget::Body(body?.id.clone());
                        let target = cadmpeg_ir::references::InstanceTarget {
                            entity: body,
                            ..target
                        };
                        self.placed.color(&target).ok().flatten()
                    })
                })
            };
            match (of_mesh, body) {
                (Some(color), _) => self.color_primvars(color),
                (None, None) => {}
                (None, Some(body)) => {
                    let groups = tessellation.map_or(&[][..], Tessellation::triangle_groups);
                    let of_body = self.display.color(&body.id);
                    let shown = self.face_colors(of_body, faces, groups);
                    let count = tessellation.map_or_else(
                        || faces.iter().map(|(_, range)| range.end).max().unwrap_or(0),
                        Tessellation::triangle_count,
                    );
                    self.triangle_color_primvars(of_body, &shown, count);
                }
            }
        }
        if let Some(tessellation) = tessellation {
            for set in tessellation.texture_coordinates() {
                let values: Vec<String> = set
                    .values
                    .iter()
                    .map(|value| {
                        let point = value.get();
                        floats(&[point.u, point.v])
                    })
                    .collect();
                let interpolation = match set.addressing {
                    TextureCoordinateAddressing::Vertex => "vertex",
                    TextureCoordinateAddressing::Corner => "faceVarying",
                };
                self.out.array(
                    &format!(
                        "texCoord2f[] primvars:{}",
                        text::identifier(set.name.as_str())
                    ),
                    &values,
                    " (",
                );
                self.out
                    .line(&format!("    interpolation = {}", quoted(interpolation)));
                self.out.line(")");
            }
        }
        self.out.line("uniform token subdivisionScheme = \"none\"");
        let tessellation_id_str = tessellation_id.to_string();
        let triangle_groups = tessellation.map_or(&[][..], Tessellation::triangle_groups);
        let bound: Vec<Option<String>> = triangle_groups
            .iter()
            .map(|group| {
                group
                    .source_id
                    .as_deref()
                    .and_then(|id| self.group_binding_path(&tessellation_id_str, id))
            })
            .collect();
        let mut face_materials: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (face, triangles) in faces {
            if let Some(path) = self.face_binding_path(face) {
                face_materials
                    .entry(path)
                    .or_default()
                    .extend(triangles.clone());
            }
        }
        for (group, own) in triangle_groups.iter().zip(&bound) {
            let Some(face) = group.face.as_ref().filter(|_| own.is_none()) else {
                continue;
            };
            if let Some(path) = self.face_binding_path(face) {
                face_materials.entry(path).or_default().extend(
                    group
                        .triangles
                        .iter()
                        .filter_map(|triangle| usize::try_from(*triangle).ok()),
                );
            }
        }
        for triangles in face_materials.values_mut() {
            triangles.sort_unstable();
            triangles.dedup();
        }
        if bound.iter().any(Option::is_some) || !face_materials.is_empty() {
            self.out
                .line("uniform token subsetFamily:materialBind:familyType = \"nonOverlapping\"");
        }
        let mut subsets = Names::default();
        for (group, binding) in triangle_groups.iter().zip(bound) {
            if group.face.is_some() {
                self.unwritten.group_faces += 1;
            }
            let Some(source) = group.source_id.as_deref() else {
                continue;
            };
            let name = subsets.unique(source.rsplit('/').next().unwrap_or("Group"));
            let family = if binding.is_some() {
                "materialBind"
            } else {
                GROUP_FAMILY
            };
            self.geom_subset(&name, family, &group.triangles, binding.as_deref());
        }
        for (path, triangles) in face_materials {
            let name = subsets.unique(path.rsplit('/').next().unwrap_or("Faces"));
            self.geom_subset(&name, "materialBind", &triangles, Some(&path));
        }
        self.out.close();
        self.drain_stream();
    }

    fn patch(
        &mut self,
        Patch {
            face,
            surface: nurbs,
            trims,
        }: &Patch<'_>,
        body: &Body,
        name: &str,
        placement: &Placement<'_>,
    ) {
        let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
        let weights = if let Some(weights) = nurbs.weights() {
            let mut lane = Vec::with_capacity(u_count * v_count);
            for v in 0..v_count {
                for row in &weights {
                    if let Some(weight) = row.get(v) {
                        let Some(positive) = records::positive_weight(*weight) else {
                            self.unwritten
                                .unmeshed
                                .push(format!("{}: non-positive NURBS weight", face.id));
                            return;
                        };
                        lane.push(real(positive));
                    }
                }
            }
            Some(lane)
        } else {
            None
        };
        let binding = self
            .face_binding_path(&face.id)
            .or_else(|| self.binding_path(&body.id));
        self.geometry_head("NurbsPatch", name, placement, binding.as_deref());
        if self.tracks {
            let path = self.out.path();
            self.scene
                .hold(face.id.as_str(), &path, crate::design::FACE, None);
        }
        let grid = nurbs.control_grid();
        let mut points = Vec::new();
        let mut bounds = None;
        for v in 0..v_count {
            for row in &grid {
                if let Some(point) = row.get(v) {
                    let (text, values) = self.point_text(point.get());
                    points.push(text);
                    bounds = Some(grow(bounds, values));
                }
            }
        }
        extent(&mut self.out, bounds);
        self.out.line(&format!("int uVertexCount = {u_count}"));
        self.out.line(&format!("int vVertexCount = {v_count}"));
        self.out
            .line(&format!("int uOrder = {}", u64::from(nurbs.u_degree()) + 1));
        self.out
            .line(&format!("int vOrder = {}", u64::from(nurbs.v_degree()) + 1));
        let knots = |values: &[f64]| values.iter().map(|knot| real(*knot)).collect::<Vec<_>>();
        self.out
            .array("double[] uKnots", &knots(nurbs.u_knots().as_slice()), "");
        self.out
            .array("double[] vKnots", &knots(nurbs.v_knots().as_slice()), "");
        if let Some(lane) = weights {
            self.out.array("double[] pointWeights", &lane, "");
        }
        self.out.array("point3f[] points", &points, "");
        let reversed = nurbs.normal_reversed() != (face.sense == Sense::Reversed);
        if reversed {
            self.out.line("uniform token orientation = \"leftHanded\"");
        }
        if let Some(loops) = trims {
            self.trim_attributes(loops);
        }
        let of_body = self.display.color(&body.id);
        let color = self
            .own_face_color(&face.id, of_body)
            .map_or(of_body, |look| look.color);
        self.color_primvars(color);
        self.out.close();
        self.drain_stream();
    }

    fn wire_curves(&mut self, body: &Body) -> Vec<WireCurve> {
        let query = cadmpeg_ir::index::StandardIndex;
        let index = &self.index;
        let mut edges = Vec::new();
        for region in self.ordered(
            index
                .child_lists()
                .stated_body_regions(&body.id)
                .iter()
                .copied(),
            |region| region.id.as_str(),
        ) {
            for shell in self.ordered(
                region
                    .stated_shells()
                    .filter_map(|shell| index.shells(shell.as_str(), query)),
                |shell| shell.id.as_str(),
            ) {
                edges.extend(
                    self.ordered(
                        shell
                            .wire_edges()
                            .filter_map(|edge| index.edges(edge.as_str(), query)),
                        |edge| edge.id.as_str(),
                    ),
                );
            }
        }
        let mut curves = Vec::new();
        for edge in edges {
            match self.edge_nurbs(edge) {
                Some(curve) => {
                    self.unwritten.whole_curves += usize::from(curve.whole);
                    curves.push(curve);
                }
                None => self.unwritten.curves += 1,
            }
        }
        curves
    }

    fn wire_prim(
        &mut self,
        curves: &[WireCurve],
        body: Option<&Body>,
        name: &str,
        placement: &Placement<'_>,
    ) {
        let mut counts = Vec::new();
        let mut orders = Vec::new();
        let mut knots = Vec::new();
        let mut ranges = Vec::new();
        let mut points = Vec::new();
        let mut weights: Vec<String> = Vec::new();
        let mut rational = false;
        let mut bounds = None;
        for curve in curves {
            counts.push(curve.points.len().to_string());
            orders.push((u64::from(curve.degree) + 1).to_string());
            knots.extend(curve.knots.iter().map(|knot| real(*knot)));
            ranges.push(tuple(&curve.range));
            rational |= curve.weights.iter().any(|weight| *weight != 1.0);
            weights.extend(curve.weights.iter().map(|weight| real(*weight)));
        }
        self.geometry_head("NurbsCurves", name, placement, None);
        for point in curves.iter().flat_map(|curve| &curve.points) {
            let (text, values) = self.point_text(*point);
            points.push(text);
            bounds = Some(grow(bounds, values));
        }
        extent(&mut self.out, bounds);
        self.out.array("int[] curveVertexCounts", &counts, "");
        self.out.array("int[] order", &orders, "");
        self.out.array("double[] knots", &knots, "");
        self.out.array("double2[] ranges", &ranges, "");
        if rational {
            self.out.array("double[] pointWeights", &weights, "");
        }
        self.out.array("point3f[] points", &points, "");
        self.color_primvars(body.and_then(|body| self.display.color(&body.id)));
        self.out.close();
        self.drain_stream();
    }

    fn edge_nurbs(&self, edge: &cadmpeg_ir::topology::Edge) -> Option<WireCurve> {
        let curve = self
            .index
            .curves(edge.curve()?.as_str(), cadmpeg_ir::index::StandardIndex)?;
        let position = |vertex: &cadmpeg_ir::ids::VertexId| {
            let vertex = self
                .index
                .vertices(vertex.as_str(), cadmpeg_ir::index::StandardIndex)?;
            self.index
                .points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(|point| point.position().get())
        };
        let ends = edge
            .start()
            .and_then(&position)
            .zip(edge.end().and_then(&position));
        let range = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get);
        let open = edge.start() != edge.end();
        let nurbs = matches!(
            curve.geometry.solved().map(SolvedCurveGeometry::unplaced),
            Some(SolvedCurveGeometry::Nurbs(_))
        );
        let whole = || {
            cadmpeg_ir::eval::edge_range::whole_range(&self.index, curve).filter(|_| !open || nurbs)
        };
        let mut written = curve_nurbs(curve, range.or_else(whole), ends)?;
        if range.is_none() && open && nurbs {
            if let Some((start, end)) = ends {
                let reach = records::edge_reach(&self.index, edge, self.ir.tolerances.linear.get());
                let placed = crate::brep::nurbs::Nurbs {
                    degree: usize::try_from(written.degree).ok()?,
                    knots: written.knots.clone(),
                    points: written.points.iter().map(|p| [p.x, p.y, p.z]).collect(),
                    weights: written.weights.clone(),
                };
                let (_, start_sq) = placed.nearest_with_distance([start.x, start.y, start.z])?;
                let (_, end_sq) = placed.nearest_with_distance([end.x, end.y, end.z])?;
                if start_sq.sqrt() > reach || end_sq.sqrt() > reach {
                    return None;
                }
            }
        }
        written.whole |= open && nurbs && range.is_none();
        Some(written)
    }

    fn free_curves(
        &self,
    ) -> impl DoubleEndedIterator<Item = &'ir cadmpeg_ir::geometry::Curve> + '_ {
        let loose = &self.loose;
        (self.ir.geometry.curves.iter())
            .filter(move |curve| loose.contains(CarrierRef::Curve(&curve.id)))
    }

    fn free_points(&self) -> impl Iterator<Item = &'ir cadmpeg_ir::topology::Point> + '_ {
        let loose = &self.loose;
        (self.ir.geometry.points.iter())
            .filter(move |point| loose.contains(CarrierRef::Point(&point.id)))
    }

    fn cuts_pieces(
        &self,
        curve: &cadmpeg_ir::geometry::Curve,
        segments: &cadmpeg_ir::geometry::CompositeCurveSegments,
    ) -> bool {
        let Some([start, end]) =
            (curve.parameter_range).map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        else {
            return false;
        };
        let whole: Option<f64> = (segments.iter())
            .map(|segment| {
                let query = cadmpeg_ir::index::StandardIndex;
                let piece = self.index.curves(segment.curve.as_str(), query)?;
                let [low, high] = cadmpeg_ir::eval::edge_range::whole_range(&self.index, piece)?;
                Some(high - low)
            })
            .sum();
        whole.is_some_and(|whole| end - start < whole * (1.0 - COMPOSITE_RANGE_ROUNDING))
    }

    fn free_geometry(&mut self, names: &mut Names) {
        let points: Vec<_> = self.free_points().collect();
        let mut pending: Vec<_> = (self.free_curves().rev())
            .map(|curve| (curve, None::<Transform>))
            .collect();
        // Each curve that is walked, with the placement it is walked in.
        let mut met: BTreeMap<_, _> = pending.iter().map(|(c, at)| (&c.id, *at)).collect();
        let mut written = Vec::new();
        let mut placed: Vec<(Transform, Vec<WireCurve>)> = Vec::new();
        while let Some((curve, outer)) = pending.pop() {
            if let Some(segments) = composite_segments(&curve.geometry) {
                let Some(inner) = placement_of(curve, outer) else {
                    self.unwritten.free_carriers += 1;
                    continue;
                };
                if self.cuts_pieces(curve, segments) {
                    self.unwritten.free_carriers += 1;
                    continue;
                }
                for segment in segments.iter().rev() {
                    let query = cadmpeg_ir::index::StandardIndex;
                    let Some(piece) = self.index.curves(segment.curve.as_str(), query) else {
                        self.unwritten.free_carriers += 1;
                        continue;
                    };
                    match met.get(&piece.id) {
                        None => {
                            met.insert(&piece.id, inner);
                            pending.push((piece, inner));
                        }
                        // One curve is written in one placement.
                        Some(other) if *other != inner => self.unwritten.free_carriers += 1,
                        Some(_) => {}
                    }
                }
                continue;
            }
            let range = cadmpeg_ir::eval::edge_range::whole_range(&self.index, curve);
            match curve_nurbs(curve, range, None) {
                Some(nurbs) => {
                    self.unwritten.whole_curves += usize::from(nurbs.whole);
                    match outer {
                        None => written.push(nurbs),
                        Some(at) => match placed.iter_mut().find(|(group, _)| *group == at) {
                            Some((_, curves)) => curves.push(nurbs),
                            None => placed.push((at, vec![nurbs])),
                        },
                    }
                }
                None => self.unwritten.free_carriers += 1,
            }
        }
        if !written.is_empty() {
            let name = names.unique("Curves");
            self.wire_prim(&written, None, &name, &self.root_placement());
        }
        for (transform, curves) in &placed {
            let name = names.unique("Curves");
            let placement = Placement {
                transform: Some(transform),
                ..self.root_placement()
            };
            self.wire_prim(curves, None, &name, &placement);
        }
        if !points.is_empty() {
            let name = names.unique("Points");
            self.geometry_head("Points", &name, &self.root_placement(), None);
            let mut texts = Vec::new();
            let mut bounds = None;
            for point in points {
                let (text, values) = self.point_text(point.position().get());
                texts.push(text);
                bounds = Some(grow(bounds, values));
            }
            extent(&mut self.out, bounds);
            self.out.array("point3f[] points", &texts, "");
            self.out.close();
            self.drain_stream();
        }
    }

    fn prototypes_with_workers(&mut self, workers: usize) {
        const PROTOTYPE_WAVE: usize = 64;
        const PREFORMAT_MESH_LIMIT: usize = 50_000;
        const PREFORMAT_WAVE_WEIGHT: usize = 256_000;
        self.out.blank();
        self.out.name_next(PROTOTYPES);
        self.out.line(&format!("class {}", quoted(PROTOTYPES)));
        self.out.open();
        let shared: Vec<(ProductDefinitionId, String)> = self
            .shared
            .iter()
            .map(|(id, name)| (id.clone(), name.clone()))
            .collect();
        let holding = self.out.holds_arrays();
        let base_depth = self.out.current_depth();
        for wave in shared.chunks(PROTOTYPE_WAVE) {
            if workers > 1 && !holding {
                let mut jobs: Vec<(usize, &'ir Tessellation)> = Vec::new();
                let mut wave_weight = 0_usize;
                let mut push_job = |depth: usize, tess: &'ir Tessellation| {
                    if let Some(weight) = tess.vertex_count().checked_add(tess.triangle_count()) {
                        if weight <= PREFORMAT_MESH_LIMIT
                            && wave_weight
                                .checked_add(weight)
                                .is_some_and(|w| w <= PREFORMAT_WAVE_WEIGHT)
                        {
                            wave_weight += weight;
                            jobs.push((depth, tess));
                        }
                    }
                };
                for (id, _) in wave {
                    let Some(prototype) = self.prototype(id) else {
                        continue;
                    };
                    let inner_depth = base_depth + usize::from(!prototype.sole);
                    for body in &prototype.bodies {
                        if let Some(tesses) = self.body_tessellations.get(&body.id) {
                            let own_prim = body.transform.is_none() && tesses.len() == 1;
                            for &tess in tesses {
                                push_job(inner_depth + usize::from(!own_prim), tess);
                            }
                        }
                    }
                    for &mesh in &prototype.meshes {
                        push_job(inner_depth, mesh);
                    }
                }
                if jobs.len() >= 2 {
                    let mm = self.millimetres_per_unit;
                    let formatted = Schedule::at_once(workers).map_chunks(
                        &jobs,
                        jobs.len().div_ceil(workers),
                        |&(depth, tess)| {
                            let finished =
                                text::Emitter::properties_at_depth(depth, false, |em| {
                                    mesh_properties(em, mm, tess);
                                })?;
                            Some((&tess.id, finished))
                        },
                    );
                    for (id, finished) in formatted.flatten() {
                        self.preformatted_meshes.entry(id).or_insert(finished);
                    }
                }
            }
            for (id, name) in wave {
                let Some(prototype) = self.prototype(id) else {
                    continue;
                };
                let mut names = Names::default();
                let mut metadata: Vec<_> = display_name(prototype.source_name, name)
                    .into_iter()
                    .collect();
                if prototype.sole {
                    let placement = Placement {
                        metadata,
                        ..Placement::default()
                    };
                    self.bodies(&prototype.bodies, &mut names, &placement, Some(name));
                    if let [mesh] = prototype.meshes.as_slice() {
                        self.mesh(mesh, name, None, &placement, None, None);
                    }
                    continue;
                }
                let binding = self.display.bindings(id).first().copied();
                metadata.extend(binding.map(|_| MATERIAL_BINDING_API.to_owned()));
                self.prim_head("def Xform", name, &metadata);
                self.out.open();
                if let Some(line) = binding.and_then(|binding| self.binding_line(binding)) {
                    self.out.line(&line);
                }
                self.stack.extend([PROTOTYPES.to_owned(), name.clone()]);
                self.bodies(&prototype.bodies, &mut names, &Placement::default(), None);
                self.definition_mesh_prims(&prototype.meshes, &mut names);
                let primitives = self.physics.primitives(None, Some(id));
                self.primitive_prims(&primitives, &mut names);
                for occurrence in prototype.occurrences {
                    self.occurrence(occurrence, &mut names, &[]);
                }
                self.stack.pop();
                self.stack.pop();
                self.out.close();
            }
            self.preformatted_meshes.clear();
            self.drain_stream();
        }
        self.out.close();
        self.drain_stream();
    }

    /// Why no prim states `binding`. `None` where one does.
    fn unwritten_binding(&self, binding: &AppearanceBinding) -> Option<&'static str> {
        const NO_PRIM: &str = "to a record that has no prim of its own";
        if binding.target.path.is_some() {
            return Some("to one instance");
        }
        if binding.target.state.is_some() {
            return Some("to one state");
        }
        let (stated, written) = match &binding.target.entity {
            AppearanceTarget::Occurrence(_) | AppearanceTarget::Definition(_) => {
                let first = self.display.first_on_target(binding);
                let written = first.is_some_and(|first| self.written_bindings.contains(&first.id));
                (first, written)
            }
            AppearanceTarget::Face(id) => (
                self.display.first_on_target(binding),
                self.face_bindings.contains(id.as_str()),
            ),
            AppearanceTarget::Tessellation(_) | AppearanceTarget::Body(_) => {
                (self.display.first_on_target(binding), true)
            }
            AppearanceTarget::TriangleGroup {
                tessellation,
                group,
            } => {
                let key = group_key(tessellation.as_str(), group);
                (self.group_bindings.get(&key).copied(), true)
            }
            _ => return Some(NO_PRIM),
        };
        if !written {
            return Some(NO_PRIM);
        }
        stated
            .is_none_or(|stated| stated.appearance != binding.appearance)
            .then_some("behind another binding to the same record")
    }

    fn losses(&self) -> Vec<LossNote> {
        let mut losses = cadmpeg_ir::codec::write::partial_topology_omitted(
            "USD",
            &self.index.ir().geometry,
            "it is written as its complete faces, with no B-rep solid",
        );
        losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "USD",
                "places occurrences without a stated placement at the origin",
                self.ir
                    .model
                    .occurrences
                    .iter()
                    .filter(|occurrence| occurrence.transform.is_none())
                    .map(|occurrence| occurrence.id.as_str()),
            ),
        );
        for occurrence in &self.ir.model.occurrences {
            for nested in &occurrence.overrides {
                let mut prototype = &occurrence.prototype;
                let resolved = !nested.path.0.is_empty()
                    && nested.path.0.iter().all(|step| {
                        if step.configuration.is_some() {
                            return false;
                        }
                        let StepRef::Occurrence(id) = &step.occurrence else {
                            return false;
                        };
                        let Some(definition) = self.definitions.get(prototype).copied() else {
                            return false;
                        };
                        if !definition.occurrences.contains(id) {
                            return false;
                        }
                        let Some(child) = self.occurrences.get(id).copied() else {
                            return false;
                        };
                        prototype = &child.prototype;
                        true
                    });
                if !resolved {
                    losses.push(UsdLossCode::ExportOccurrenceStateNotWritten.note(format!(
                        "nested override of occurrence '{}' has an unresolved path",
                        occurrence.id
                    )));
                }
            }
        }
        let bodies = &self.ir.geometry.bodies;
        let without_prims: BTreeSet<_> = bodies
            .iter()
            .map(|body| &body.id)
            .filter(|body| !self.written_bodies.contains(*body))
            .collect();
        let has_no_prim = |body: &&BodyId| without_prims.contains(*body);
        let of_bodies = self.physics.body_targets().filter(has_no_prim);
        let of_colliders = self.physics.collider_targets().filter(has_no_prim);
        let named = [
            (
                UsdLossCode::ExportBodyNotWritten,
                without_prims.clone(),
                "bodies have no geometry prim",
            ),
            (
                UsdLossCode::ExportPhysicsNotWritten,
                of_bodies.chain(&self.unwritten.body_physics).collect(),
                "bodies have a rigid body, a mass or a velocity, which was not written: they \
                 have a transform of their own or no geometry prim",
            ),
            (
                UsdLossCode::ExportPhysicsNotWritten,
                of_colliders.chain(&self.unwritten.colliders).collect(),
                "bodies have a collider, which was not written: they have no mesh or patch prim",
            ),
            (
                UsdLossCode::ExportPhysicsNotWritten,
                self.unwritten.split_approximations.iter().collect(),
                "bodies have a collider with an approximation and more than one mesh, or a \
                 patch: each mesh is approximated on its own, and a patch is not",
            ),
        ];
        for (code, bodies, what) in named {
            if !bodies.is_empty() {
                let ids: Vec<_> = bodies.iter().map(|body| body.as_str()).collect();
                losses.push(code.note(format!("{} {what}: {}", ids.len(), ids.join(", "))));
            }
        }
        let approximations: BTreeSet<_> = self
            .unwritten
            .approximations
            .iter()
            .chain(&self.physics.dropped_approximations)
            .collect();
        if !approximations.is_empty() {
            let ids: Vec<_> = approximations
                .into_iter()
                .map(cadmpeg_ir::ids::ColliderId::as_str)
                .collect();
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "{} colliders have an approximation that was not written: their target prim is \
                 not a single mesh or already has an approximation: {}",
                ids.len(),
                ids.join(", ")
            )));
        }
        if !self.unwritten.definition_names.is_empty() {
            let entries: Vec<_> = self
                .unwritten
                .definition_names
                .iter()
                .map(|(id, name)| format!("{id} ({name})"))
                .collect();
            losses.push(UsdLossCode::MetadataNotTransferred.note(format!(
                "the source names of {} unshared definitions differ from their occurrence names \
                 and were not written: {}",
                entries.len(),
                entries.join(", ")
            )));
        }
        let inertias = &self.physics.unwritten_inertias;
        if !inertias.is_empty() {
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "the moments of inertia of {} mass properties are about axes that no rotation \
                 gives and were not written: {}",
                inertias.len(),
                inertias
                    .iter()
                    .map(cadmpeg_ir::ids::MassPropertiesId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        for (definition, schemas) in &self.physics.unplaced {
            let schemas: Vec<_> = schemas.iter().map(String::as_str).collect();
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "no prim places the definition '{definition}', and its {} were not written",
                schemas.join(", ")
            )));
        }
        let primitives = self.physics.unwritten_primitives();
        if !primitives.is_empty() {
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "{} primitive colliders have no target prim that can hold them and were not \
                 written: {}",
                primitives.len(),
                primitives
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let mut mesh_properties: BTreeMap<_, Vec<&str>> = BTreeMap::new();
        for mesh in &self.ir.model.tessellations {
            match mesh.of {
                Meshed::Body { .. } if self.written_display_meshes.contains(mesh.id.as_str()) => {}
                Meshed::Body { .. } | Meshed::Display { .. } | Meshed::Presentation { .. } => {
                    losses.push(
                        UsdLossCode::ExportDisplayMeshNotWritten
                            .note(format!("display mesh '{}' was not written", mesh.id)),
                    );
                    continue;
                }
                Meshed::Unresolved => losses.push(UsdLossCode::ExportMeshRoleUnresolved.note(
                    format!("mesh '{}' was written with an unresolved role", mesh.id),
                )),
                Meshed::Definition { .. } => {}
            }
            for property in mesh.stated_properties() {
                if let Some(code) = unwritten_mesh_property(property) {
                    let meshes = mesh_properties.entry((property, code)).or_default();
                    meshes.push(mesh.id.as_str());
                }
            }
        }
        for ((property, code), meshes) in mesh_properties {
            losses.push(code.note(format!(
                "the {} of {} meshes were not written: {}",
                property.name(),
                meshes.len(),
                meshes.join(", ")
            )));
        }
        let unwritten = &self.unwritten;
        let model = &self.ir.model;
        let geometry = &self.ir.geometry;
        if unwritten.physics_properties > 0 {
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "{} physics values overflowed finite float range after unit scaling and were not written",
                unwritten.physics_properties
            )));
        }
        if unwritten.solver_properties > 0 {
            losses.push(UsdLossCode::ExportSolverPropertyNotWritten.note(format!(
                "{} solver properties have no PhysX attribute, prim, or relationship target to \
                 write and were not written",
                unwritten.solver_properties
            )));
        }
        if unwritten.joints > 0 {
            losses.push(UsdLossCode::ExportJointNotWritten.note(format!(
                "{} joints have no UsdPhysics joint type, connect a body that is not a written \
                 prim, or are displaced by a parameter, and were not written",
                unwritten.joints
            )));
        }
        if unwritten.joint_properties > 0 {
            losses.push(UsdLossCode::ExportJointNotWritten.note(format!(
                "{} joint properties, such as the ratio of a coupling that a parameter holds, \
                 have no attribute and were not written",
                unwritten.joint_properties
            )));
        }
        if unwritten.joint_drives > 0 {
            losses.push(UsdLossCode::ExportJointNotWritten.note(format!(
                "{} joint drives act on a degree of freedom that the joint's UsdPhysics type \
                 does not name and were not written",
                unwritten.joint_drives
            )));
        }
        losses.extend(self.left_out.notes());
        let excluded = self
            .ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.excluded_from_bom == Some(true))
            .count();
        if excluded > 0 {
            losses.push(UsdLossCode::ExportBomExclusionNotWritten.note(format!(
                "the bill-of-materials exclusion of {excluded} occurrence(s) was not written"
            )));
        }
        if !unwritten.unmeshed.is_empty() {
            losses.push(UsdLossCode::ExportFaceNotWritten.note(format!(
                "{} faces do not mesh and were not written: {}",
                unwritten.unmeshed.len(),
                unwritten.unmeshed.join("; ")
            )));
        }
        if !unwritten.coarse.is_empty() {
            losses.push(UsdLossCode::ExportMeshCoarse.note(format!(
                "the meshes of {} faces stopped refining before they met the chord and angle \
                 limits of the writer: {}",
                unwritten.coarse.len(),
                unwritten.coarse.join("; ")
            )));
        }
        if !unwritten.fallback_normals.is_empty() {
            losses.push(UsdLossCode::ExportMeshFallbackNormals.note(format!(
                "the meshes of {} faces emitted a fallback +Z normal for a vertex with no \
                 incident normal: {}",
                unwritten.fallback_normals.len(),
                unwritten.fallback_normals.join("; ")
            )));
        }
        if !unwritten.sense_reversed.is_empty() {
            losses.push(UsdLossCode::ExportMeshSenseReversed.note(format!(
                "the meshes of {} faces reversed the stored face sense to match the declared \
                 outer loop: {}",
                unwritten.sense_reversed.len(),
                unwritten.sense_reversed.join("; ")
            )));
        }
        if unwritten.tessellated_bodies > 0 {
            losses.push(UsdLossCode::ExportTopologyTessellated.note(format!(
                "{} bodies were written as meshes; their faces, edges, vertices, and carriers \
                 were not written",
                unwritten.tessellated_bodies
            )));
        }
        if !unwritten.breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepNotWritten.note(format!(
                "{} bodies have no PrelimBrep prim: {}",
                unwritten.breps.len(),
                unwritten.breps.join("; ")
            )));
        }
        if !unwritten.untrimmed_breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepUntrimmed.note(format!(
                "the PrelimBrep prims of {} bodies have no trim curves, because a pcurve has no \
                 exact image on its NURBS surface: {}",
                unwritten.untrimmed_breps.len(),
                unwritten.untrimmed_breps.join(", ")
            )));
        }
        if !unwritten.pole_breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepPoleNotWritten.note(format!(
                "the PrelimBrep prims of {} bodies leave out the poles of their edge loops \
                 that have no trim curve: {}",
                unwritten.pole_breps.len(),
                unwritten.pole_breps.join(", ")
            )));
        }
        if unwritten.unprojected_guides > 0 {
            losses.push(UsdLossCode::ExportBrepGuideKept.note(format!(
                "{} oriented edges kept their mapped trim guide because projection onto the \
                 NURBS surface failed",
                unwritten.unprojected_guides
            )));
        }
        if unwritten.curves > 0 {
            losses.push(UsdLossCode::ExportCurveNotWritten.note(format!(
                "{} wire edges have no line, conic, or NURBS curve on a stated or derivable range and were not written",
                unwritten.curves
            )));
        }
        if unwritten.whole_curves > 0 {
            losses.push(UsdLossCode::ExportCurveRangeNotWritten.note(format!(
                "{} wire edges and free curves were written over the whole of their NURBS curve: \
                 their vertices fix no range on it, or their range crosses its seam and the \
                 curve is open there",
                unwritten.whole_curves
            )));
        }
        if unwritten.outside_pcurve_ranges > 0 {
            losses.push(UsdLossCode::ExportCurveRangeNotWritten.note(format!(
                "{} pcurve uses had an edge range outside the pcurve domain and were written over \
                 the whole domain",
                unwritten.outside_pcurve_ranges
            )));
        }
        let use_curves = geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.use_curve.is_some())
            .count();
        if use_curves > 0 {
            losses.push(UsdLossCode::ExportCarrierNotWritten.note(format!(
                "{use_curves} coedges state a curve beside the curve of their edge, and it was \
                 not written"
            )));
        }
        let free_surfaces = geometry
            .surfaces
            .iter()
            .filter(|surface| self.loose.contains(CarrierRef::Surface(&surface.id)))
            .count();
        if unwritten.free_carriers + free_surfaces > 0 {
            losses.push(UsdLossCode::ExportCarrierNotWritten.note(format!(
                "{} curves with no line, conic, or NURBS form on a stated or whole range and \
                 {free_surfaces} surfaces that no face and no construction uses were not \
                 written",
                unwritten.free_carriers
            )));
        }
        if self.supports > 0 {
            losses.push(UsdLossCode::ExportCarrierNotWritten.note(format!(
                "{} curves, surfaces and points only support a construction or a parameter \
                 curve, or their source states them as supports, and they were not written",
                self.supports
            )));
        }
        if unwritten.group_faces > 0 {
            losses.push(UsdLossCode::ExportGroupFaceNotWritten.note(format!(
                "{} triangle group faces were not written",
                unwritten.group_faces
            )));
        }
        if !unwritten.external_files.is_empty() {
            losses.push(UsdLossCode::ExportTextureExternal.note(format!(
                "{} texture images and MDL modules are named by a path that the output \
                 does not hold: {}",
                unwritten.external_files.len(),
                unwritten
                    .external_files
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if !unwritten.references.is_empty() {
            losses.push(UsdLossCode::ExportReferenceNotWritten.note(format!(
                "{} occurrences place an external definition with no path, and their \
                 prims reference nothing: {}",
                unwritten.references.len(),
                unwritten
                    .references
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if !unwritten.reduced_appearances.is_empty() {
            losses.push(UsdLossCode::ExportAppearanceReduced.note(format!(
                "properties or textures of {} appearances have no input of a written shader and \
                 were not written",
                unwritten.reduced_appearances.len()
            )));
        }
        let mut unbound: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for binding in &model.appearance_bindings {
            if let Some(reason) = self.unwritten_binding(binding) {
                unbound.entry(reason).or_default().push(binding.id.as_str());
            }
        }
        for (reason, ids) in unbound {
            losses.push(UsdLossCode::ExportAppearanceReduced.note(format!(
                "{} appearance bindings {reason} were not written: {}",
                ids.len(),
                ids.join(", ")
            )));
        }
        let face_colors = geometry
            .faces
            .iter()
            .filter(|face| {
                let of_body = self
                    .display
                    .body(&face.id)
                    .and_then(|body| self.display.color(body));
                let bound = self
                    .display
                    .bindings(&face.id)
                    .first()
                    .and_then(|binding| self.display.appearance(binding))
                    .and_then(|appearance| appearance.base_color);
                face.color.is_some()
                    && face.color != of_body
                    && face.color != bound
                    && !self.colored_faces.contains(face.id.as_str())
            })
            .count();
        if face_colors > 0 {
            losses.push(UsdLossCode::ExportAppearanceReduced.note(format!(
                "the display colors of {face_colors} faces were not written: their prims hold \
                 one display color or name no face"
            )));
        }
        let hidden_faces = geometry
            .faces
            .iter()
            .filter(|face| {
                !self.display.is_shown(&face.id)
                    && self
                        .display
                        .body(&face.id)
                        .is_some_and(|body| self.display.is_shown(body))
            })
            .count();
        if hidden_faces > 0 {
            losses.push(UsdLossCode::ExportAppearanceReduced.note(format!(
                "{hidden_faces} hidden faces of shown bodies were written as shown"
            )));
        }
        if unwritten.rounded_points > 0 {
            losses.push(UsdLossCode::ExportVertexPrecision.note(format!(
                "{} points were written as binary32 coordinates, which round them",
                unwritten.rounded_points
            )));
        }
        losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "USD",
                "leaves out the prims whose geometry holds a point past the binary32 range of its \
             `point3f` coordinates",
                unwritten.past_range_prims.iter().cloned(),
            ),
        );
        losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "USD",
                "leaves out the attribute values past the binary32 range of their `float` type; \
             each attribute takes its fallback value",
                unwritten.past_range_values.iter().cloned(),
            ),
        );
        losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "USD",
                "leaves out the relationship targets and connections that name a prim left out, \
             the joints that name one, and the prims whose references or inherits reach one",
                unwritten.cut_links.iter().cloned(),
            ),
        );
        losses
    }
}

/// The placement of the pieces of the composite `curve`, itself walked in
/// `outer`: `outer` over the placements of `curve`. `None` where they have no
/// composition.
fn placement_of(
    curve: &cadmpeg_ir::geometry::Curve,
    outer: Option<Transform>,
) -> Option<Option<Transform>> {
    let mut placement = outer;
    let mut geometry = curve.geometry.solved();
    while let Some(SolvedCurveGeometry::Transformed(placed)) = geometry {
        let transform = *placed.transform();
        placement = Some(match placement {
            None => transform,
            Some(outer) => outer.compose(transform).ok()?,
        });
        geometry = Some(placed.basis());
    }
    Some(placement)
}

fn count_supports(
    geometry: &cadmpeg_ir::brep::Topology,
    used: &UsedCarriers<'_>,
    loose: &LooseCarriers<'_>,
) -> usize {
    let pieces: std::collections::HashSet<_> = (geometry.curves.iter())
        .filter_map(|curve| composite_segments(&curve.geometry))
        .flat_map(|segments| segments.iter().map(|segment| &segment.curve))
        .collect();
    // Composites that lead back to themselves are pieces of no curve that is
    // written, so they are counted.
    let looped: std::collections::HashSet<_> = (composite_cycles(&geometry.curves).into_iter())
        .flatten()
        .collect();
    CarrierRef::all(geometry)
        .filter(|(carrier, _)| !used.contains(*carrier) && !loose.contains(*carrier))
        .filter(|(carrier, _)| {
            !matches!(carrier, CarrierRef::Curve(id)
                if pieces.contains(id) && !looped.contains(id.as_str()))
        })
        .count()
}

fn curve_nurbs(
    curve: &cadmpeg_ir::geometry::Curve,
    range: Option<[f64; 2]>,
    ends: Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Point3)>,
) -> Option<WireCurve> {
    let geometry = match &curve.geometry {
        CurveGeometry::Solved(geometry) => geometry,
        CurveGeometry::Procedural { cache, .. } => cache.as_ref()?,
    };
    let part = range.and_then(|range| Some((records::part_record(geometry, range)?, range)));
    if let Some((part, range)) = part {
        return WireCurve::from_record(part, range, false);
    }
    let across_seam = match (geometry.unplaced(), range) {
        (SolvedCurveGeometry::Nurbs(_), Some([start, end])) => geometry
            .period()
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
            .filter(|[low, high]| start < *low || *high < end),
        _ => None,
    };
    let whole = across_seam.is_some();
    let range = across_seam.or(range);
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let record = records::nurbs_curve_record(nurbs)?;
            WireCurve::from_record(record, range?, whole)
        }
        SolvedCurveGeometry::Line(line) => {
            let (start, end) = match (ends, range) {
                (Some(ends), _) => ends,
                (None, Some([from, to])) => {
                    let origin = line.origin().get();
                    let direction = cadmpeg_ir::math::Vector3::from(line.direction());
                    let at = |t: f64| {
                        cadmpeg_ir::math::Point3::new(
                            origin.x + t * direction.x,
                            origin.y + t * direction.y,
                            origin.z + t * direction.z,
                        )
                    };
                    (at(from), at(to))
                }
                (None, None) => return None,
            };
            Some(WireCurve {
                points: vec![start, end],
                knots: vec![0.0, 0.0, 1.0, 1.0],
                weights: vec![1.0, 1.0],
                degree: 1,
                range: [0.0, 1.0],
                whole: false,
            })
        }
        other => {
            let (nurbs, range) = records::wire_nurbs(other, range?)?;
            WireCurve::from_record(nurbs, range, whole)
        }
    }
}

/// The share of a composite curve by which its range can miss the summed
/// lengths of its pieces through rounding.
const COMPOSITE_RANGE_ROUNDING: f64 = 1.0e-9;

fn merged_api_schemas(metadata: &[String]) -> Vec<String> {
    let mut schemas: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    let mut position = None;
    for item in metadata {
        match item
            .strip_prefix(API_SCHEMAS_PREFIX)
            .and_then(|rest| rest.strip_suffix(']'))
        {
            Some(list) => {
                position.get_or_insert(out.len());
                for schema in list.split(", ").filter(|schema| !schema.is_empty()) {
                    if !schemas.contains(&schema) {
                        schemas.push(schema);
                    }
                }
            }
            None => out.push(item.clone()),
        }
    }
    if let Some(position) = position {
        out.insert(
            position,
            format!("{API_SCHEMAS_PREFIX}{}]", schemas.join(", ")),
        );
    }
    out
}

fn grow(bounds: Option<([f32; 3], [f32; 3])>, point: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let Some((mut min, mut max)) = bounds else {
        return (point, point);
    };
    // Strict comparisons keep the bound already held when a coordinate
    // equals it, so the sign of a zero bound does not depend on how the
    // platform's `min` and `max` order `0` and `-0`.
    for axis in 0..3 {
        if point[axis] < min[axis] {
            min[axis] = point[axis];
        }
        if point[axis] > max[axis] {
            max[axis] = point[axis];
        }
    }
    (min, max)
}

fn attach_approximation(
    placement: &mut Placement<'_>,
    (schemas, properties): physics::PrimPhysics,
) {
    let schema_at = placement
        .metadata
        .iter()
        .position(|item| item.contains("PhysicsCollisionAPI"))
        .map_or(placement.metadata.len(), |index| index + 1);
    placement.metadata.splice(schema_at..schema_at, schemas);
    let prop_at = placement
        .properties
        .iter()
        .position(|line| {
            line.starts_with("rel material:binding:physics")
                || line.contains("physx")
                || line.contains("newton:")
                || line.contains("mjc:")
        })
        .unwrap_or(placement.properties.len());
    placement.properties.splice(prop_at..prop_at, properties);
}

fn display_name_line(name: &str) -> String {
    format!("displayName = {}", quoted(name))
}

/// The metadata that keeps `original` on a prim that `name` names.
fn display_name(original: Option<&str>, name: &str) -> Option<String> {
    original
        .filter(|original| *original != name && !original.trim().is_empty())
        .map(display_name_line)
}

fn own_mesh_name(tessellation: &Tessellation) -> Option<&str> {
    match &tessellation.of {
        Meshed::Definition { name, .. } => name.as_ref().map(NonBlankString::as_str),
        _ => None,
    }
}

fn mesh_name(tessellation: &Tessellation) -> &str {
    own_mesh_name(tessellation).unwrap_or("Mesh")
}

/// Whether one prim can hold a record of the name `own` and its placement,
/// which `name` names.
fn named_as(own: Option<&str>, name: &str) -> bool {
    own.is_none_or(|own| own == name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SingleChild {
    Body,
    Mesh,
}

fn single_child(bodies: &[&Body], meshes: &[&Tessellation], name: &str) -> Option<SingleChild> {
    match (bodies, meshes) {
        ([body], []) if named_as(body.name.as_deref(), name) => Some(SingleChild::Body),
        ([], [mesh]) if named_as(own_mesh_name(mesh), name) => Some(SingleChild::Mesh),
        _ => None,
    }
}

fn external_reference(path: &str, object: Option<&NonBlankString>) -> String {
    let target = object
        .map(NonBlankString::as_str)
        .filter(|object| object.starts_with('/'))
        .map(|object| format!("<{object}>"))
        .unwrap_or_default();
    format!("{}{target}", asset(path))
}

fn model_up_axis(ir: &CadIr) -> UpAxis {
    ir.up_axis.unwrap_or(DEFAULT_UP_AXIS)
}

fn positions(ir: &CadIr) -> FastMap<&str, u32> {
    let geometry = &ir.geometry;
    let total = geometry
        .regions
        .len()
        .checked_add(geometry.shells.len())
        .and_then(|n| n.checked_add(geometry.faces.len()))
        .and_then(|n| n.checked_add(geometry.edges.len()))
        .unwrap_or(0);
    let mut out = FastMap::with_capacity_and_hasher(
        total,
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for (position, region) in geometry.regions.iter().enumerate() {
        if let Ok(p) = u32::try_from(position) {
            out.insert(region.id.as_str(), p);
        }
    }
    for (position, shell) in geometry.shells.iter().enumerate() {
        if let Ok(p) = u32::try_from(position) {
            out.insert(shell.id.as_str(), p);
        }
    }
    for (position, face) in geometry.faces.iter().enumerate() {
        if let Ok(p) = u32::try_from(position) {
            out.insert(face.id.as_str(), p);
        }
    }
    for (position, edge) in geometry.edges.iter().enumerate() {
        if let Ok(p) = u32::try_from(position) {
            out.insert(edge.id.as_str(), p);
        }
    }
    out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod prototype_parity_tests {
    use super::Writer;
    use crate::test_support::decode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::fmt::Write as _;

    #[test]
    fn usd_parallel_prototypes_byte_identical() {
        let mut defs = String::from("#usda 1.0\n(\n    defaultPrim = \"Root\"\n)\n");
        defs.push_str("class \"Prototypes\"\n{\n");
        for idx in 0..8_usize {
            writeln!(
                defs,
                "    def Mesh \"Part{idx}\"\n    {{\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, {idx}), (1, 0, {idx}), (0, 1, {idx})]\n        uniform token subdivisionScheme = \"none\"\n    }}"
            )
            .unwrap();
        }
        defs.push_str("}\ndef Xform \"Root\"\n{\n");
        for idx in 0..8_usize {
            writeln!(
                defs,
                "    def Xform \"A{idx}\" (references = </Prototypes/Part{idx}>)\n    {{\n    }}\n    def Xform \"B{idx}\" (references = </Prototypes/Part{idx}>)\n    {{\n    }}"
            )
            .unwrap();
        }
        defs.push_str("}\n");
        let source = decode(&defs);
        let ir = source.ir();

        let render = |workers: usize| {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let ctx =
                DecodeContext::new(&arena, &policy, cadmpeg_core::decode::DecodeDepth::Design);
            let mut writer = Writer::new(
                &ctx,
                ir,
                "1.0",
                cadmpeg_ir::codec::write::SceneOptions::default(),
                1.0,
            )
            .unwrap();
            writer.layer_with_workers(workers).0
        };

        let serial = render(1);
        let parallel = render(8);
        assert_eq!(serial, parallel);
    }

    #[test]
    fn losses_emit_fallback_normals_and_sense_reversed() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx = DecodeContext::new(&arena, &policy, cadmpeg_core::decode::DecodeDepth::Design);
        let mut writer = Writer::new(
            &ctx,
            &ir,
            "1.0",
            cadmpeg_ir::codec::write::SceneOptions::default(),
            1.0,
        )
        .unwrap();
        writer
            .unwritten
            .fallback_normals
            .push("face#fallback".to_owned());
        writer
            .unwritten
            .sense_reversed
            .push("face#reversed".to_owned());
        let kinds: Vec<_> = writer.losses().into_iter().map(|loss| loss.code).collect();
        assert!(kinds.contains(&crate::loss::UsdLossCode::ExportMeshFallbackNormals.kind()));
        assert!(kinds.contains(&crate::loss::UsdLossCode::ExportMeshSenseReversed.kind()));
    }
}
