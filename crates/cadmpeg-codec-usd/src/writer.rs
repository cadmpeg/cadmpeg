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
//! can leave out the `BrepArray` prims and the `MaterialX` shaders.

mod brep;
mod brep_array;
mod physics;
mod physx;
mod records;
mod shading;
pub(crate) mod text;
mod texture;
mod trims;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{
    edge_ranges::unstated_edge_ranges, target::ResolvedWrite, ArenaCoverage, ArenaDisposition,
    ArenaDispositions, Consumption, EncodeInput, ExportBody, NativeDispositions, WritePath,
};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::display::{DisplayIndex, Look};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::presentation::carriers::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshProperty, Meshed, Tessellation, TessellationMesh,
    TextureCoordinateAddressing,
};
use cadmpeg_ir::topology::{Body, Color, FaceBoundary, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;

use crate::loss::UsdLossCode;
use crate::text::syntax::Value;
use text::{
    asset, float, floats, past_binary32, point32, quoted, real, tuple, tuple32, Constant, Emitter,
    Integers, Names,
};

/// Face target for each of B-rep export and fallback in a batch of bodies.
const AHEAD_FACES: usize = 16384;
/// Most bodies in one batch.
const AHEAD_BODIES: usize = 1024;
/// Name of the root prim.
const ROOT: &str = "World";
/// Name of the abstract prim that holds shared definitions.
const PROTOTYPES: &str = "Prototypes";
/// Name of the scope that holds materials.
const LOOKS: &str = "Looks";
/// Millimetres per metre. Lengths are divided by the millimetres per scene
/// unit, the inverse of the reader's product, so that a second round trip
/// writes the same values.
pub(super) const MILLIMETRES_PER_METRE: f64 = 1000.0;
/// Name of the transform op that turns a root prim to the selected up axis.
const UP_AXIS_OP: &str = "xformOp:rotateX:upAxis";
/// Up axis of a layer whose source states none.
const DEFAULT_UP_AXIS: UpAxis = UpAxis::Z;
/// Family name of the subsets that carry tessellation triangle groups.
const GROUP_FAMILY: &str = "triangleGroup";

/// What the writer does with each model arena.
///
/// Topology, geometry carriers, tessellations, and appearances are
/// `Reported`: [`plan`] charges a loss for each record no prim carries.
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
        drawings: Omitted,
        tessellations: Reported,
        point_clouds: Omitted,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Written,
        mass_properties: Written,
        rigid_bodies: Written,
        colliders: Written,
        articulations: Written,
        physics_scenes: Written,
        solver_settings: Written,
        declared_measures: Omitted,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions {
            scopes: Reported,
            containers: Reported,
            features: Reported,
            ..cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted)
        },
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
};

/// The loss of the design records the writer does not write: design
/// features other than joints, and the design state of scopes. A
/// container only groups features, so its features account for it.
fn design_losses(ir: &CadIr) -> Option<LossNote> {
    let features = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            !matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .count();
    let scopes = ir
        .design
        .scopes
        .iter()
        .filter(|scope| {
            scope.active_configuration.is_some()
                || !scope.active_arrangements.is_empty()
                || !scope.occurrences.is_empty()
        })
        .count();
    let parts: Vec<String> = [
        (features > 0).then(|| format!("{features} design feature(s) other than joints")),
        (scopes > 0).then(|| {
            format!(
                "the configuration, arrangement, and occurrence state of {scopes} design scope(s)"
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| {
        UsdLossCode::ExportDesignNotWritten.note(format!(
            "{} have no UsdPhysics or PhysX form and were not written",
            parts.join(" and ")
        ))
    })
}

/// A package member: its name and its content.
pub(crate) type Member = (String, Vec<u8>);

/// Plans a USDA write in the encode session `ctx`, and returns the members a
/// package holds beside the layer when `packaged`. With `holding`, the
/// layer text holds each numeric array as an index into the values
/// returned beside it ([`Emitter::holding`]).
///
/// # Errors
///
/// Returns [`CodecError::ResourceLimit`] where the session refuses during
/// the write, the tessellation of a face included.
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
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(input.ir);
    let mut range_losses = Vec::new();
    let ranged = state_edge_ranges(
        ctx,
        cageless.as_ref().unwrap_or(input.ir),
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
        if let Some(limit) = ctx.resource_refusal() {
            return Err(CodecError::ResourceLimit(limit));
        }
        let LayerOutcome::Done {
            text,
            spooled,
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
        let body = {
            // A USD layer holds no native record of any format.
            let mut body = ExportBody::new(
                text.map_or_else(Vec::new, String::into_bytes),
                cadmpeg_ir::report::export::EntityCensus {
                    basis: cadmpeg_ir::report::export::CensusBasis::IrArenas,
                    counts: written.census(),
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
                Some(digest) => body.with_spooled(digest),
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

/// States the range of each edge whose curve and vertices fix one
/// (CADIR §3.4): a `BrepArray` edge and a wire curve store the range their
/// curve runs over.
///
/// The direction of every edge is free: a trim curve runs in the direction of
/// its coedge.
fn state_edge_ranges<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Cow<'ir, CadIr>, CodecError> {
    let Some(plan) =
        unstated_edge_ranges(ctx, &ModelIndex::new_model_only(ir), &ir.geometry, |_| {
            false
        })?
    else {
        return Ok(Cow::Borrowed(ir));
    };
    losses.extend(plan.widened_texts(" mm").map(|(vertex, text)| {
        UsdLossCode::ExportVertexToleranceWidened.note(format!("vertex {vertex}: {text}"))
    }));
    losses.extend(plan.assumed_arc_texts().map(|(edge, text)| {
        UsdLossCode::ExportEdgeRangeAssumed.note(format!("edge {edge}: {text}"))
    }));
    losses.extend(plan.off_curve_loss(" mm"));
    let mut ranged = ir.clone();
    plan.apply(&mut ranged);
    Ok(Cow::Owned(ranged))
}

/// The note text of a layer of `metres` metres per unit.
pub(crate) fn units_note(metres: f64) -> String {
    if metres == 1.0 {
        "metre units".to_owned()
    } else {
        format!("{} metres per unit", real(metres))
    }
}

fn canonical_zero(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

/// `vector` turned by the up-axis turn `turn` (degrees about X): a quarter
/// turn about X.
fn turned(turn: Option<f64>, vector: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = vector;
    match turn {
        Some(angle) if angle < 0.0 => [x, z, 0.0 - y],
        Some(_) => [x, 0.0 - z, y],
        None => vector,
    }
}

/// Counts of records no prim carries.
#[derive(Default)]
struct Unwritten {
    tessellated_bodies: usize,
    /// Bodies with a transform of their own and physics, written as a group of
    /// prims: their physics was not written.
    body_physics: Vec<String>,
    /// Bodies with faces and no `BrepArray` prim, with the reason.
    breps: Vec<String>,
    /// Bodies whose `BrepArray` prim has no trim curves.
    untrimmed_breps: Vec<String>,
    /// Bodies whose `BrepArray` prim leaves out poles that have no trim curve.
    pole_breps: Vec<String>,
    curves: usize,
    /// Wire edges and free curves written over the whole of their NURBS curve,
    /// past the range they run over.
    whole_curves: usize,
    channels: usize,
    reduced_appearances: BTreeSet<String>,
    /// Texture paths that the output names but does not hold.
    external_textures: BTreeSet<String>,
    /// Occurrences of an external definition with no path to reference.
    references: BTreeSet<String>,
    rounded_points: usize,
    free_carriers: usize,
    /// Joints with no `UsdPhysics` form or with bodies that are not written
    /// prims.
    joints: usize,
    /// Joint drives on degrees of freedom the joint type does not name.
    joint_drives: usize,
    /// Joint properties with no `UsdPhysics` or `PhysX` attribute.
    joint_properties: usize,
    /// Solver properties with no prim, attribute, or target to write.
    solver_properties: usize,
    /// Faces of bodies with no tessellation that do not mesh, with the
    /// reason.
    unmeshed: Vec<String>,
    /// Faces whose written mesh stopped short of its chord and angle limits.
    coarse: Vec<String>,
    /// Triangle groups that name the face whose triangles they hold. No
    /// `GeomSubset` property states the face.
    group_faces: usize,
    /// Prims left out because their geometry holds a point past the
    /// binary32 range.
    past_range_prims: Vec<String>,
    /// Attributes left out because their value is past the binary32 range.
    past_range_values: Vec<String>,
    /// Link targets left out because they name a prim left out, and prims
    /// left out because they need one.
    cut_links: Vec<String>,
}

/// The placement of a prim: its up-axis turn, transform, per-axis scale,
/// visibility, and prim metadata.
#[derive(Debug, Clone)]
struct Placement<'a> {
    /// The angle in degrees of a turn about the X axis, applied after the
    /// transform.
    turn: Option<f64>,
    transform: Option<&'a Transform>,
    scale: [f64; 3],
    hidden: bool,
    metadata: Vec<String>,
    /// Property lines written after the transform ops.
    properties: Vec<String>,
}

impl Default for Placement<'_> {
    fn default() -> Self {
        Self {
            turn: None,
            transform: None,
            scale: [1.0; 3],
            hidden: false,
            metadata: Vec::new(),
            properties: Vec::new(),
        }
    }
}

/// One geometry prim of a body.
enum Geometry<'ir> {
    /// The exact B-rep of a body.
    Brep(Box<brep_array::BrepPrim>),
    /// Display data linked to an exact B-rep.
    Mesh(&'ir Tessellation),
    /// The mesh of faces of a body, and the triangles
    /// of each face.
    Meshed(
        Option<Box<Tessellation>>,
        cadmpeg_ir::tessellation::TessellationId,
        Vec<brep::FaceTriangles>,
        Option<Box<text::Finished>>,
    ),
    Patch(&'ir cadmpeg_ir::topology::Face, &'ir NurbsSurface),
    Wires(Vec<WireCurve>),
}

/// The NURBS form of a surface carrier, when it has one.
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

/// The binding key of triangle group `group` of `tessellation`.
fn group_key(tessellation: &str, group: &str) -> String {
    format!("{tessellation}#group:{group}")
}

/// Whether `definition` is a part or an assembly document's definition.
fn is_part_definition(definition: &ProductDefinition) -> bool {
    matches!(
        definition.kind,
        Some(ProductDefinitionKind::Part | ProductDefinitionKind::Assembly)
    )
}

type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

/// One wire edge in NURBS form.
struct WireCurve {
    points: Vec<cadmpeg_ir::math::Point3>,
    knots: Vec<f64>,
    weights: Vec<f64>,
    degree: u32,
    range: [f64; 2],
    /// Whether the curve runs past the range of its edge or carrier.
    whole: bool,
}

/// `point` in scene units, and rounded to binary32. Records the point
/// when binary32 rounds it.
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

/// Whether [`Emitter::mesh_with`] needs the tessellation for `property`, beside
/// the text that [`mesh_properties`] makes.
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

enum LayerOutcome {
    Done {
        text: Option<String>,
        spooled: Option<cadmpeg_ir::hash::digest::Sha256Digest>,
        stored: Vec<Value>,
        holds_prims: bool,
    },
    NeedsBufferedRewrite,
}

struct Writer<'ir, 'spool> {
    pending: std::collections::VecDeque<brep_array::QueuedBody<'ir>>,
    prepared: std::collections::VecDeque<brep_array::Prepared<'ir>>,
    definitions: FastMap<&'ir ProductDefinitionId, &'ir ProductDefinition>,
    occurrences: FastMap<&'ir OccurrenceId, &'ir Occurrence>,
    occurrence_bindings: FastMap<&'ir OccurrenceId, &'ir cadmpeg_ir::appearance::AppearanceBinding>,
    /// The colour and the visibility of the bodies, faces, and meshes.
    display: DisplayIndex<'ir>,
    ir: &'ir CadIr,
    /// The carriers that no topology uses and that support no other carrier.
    loose: LooseCarriers<'ir>,
    /// The number of carriers that no topology uses and that do not stand
    /// alone.
    supports: usize,
    /// The header version.
    version: &'static str,
    out: Emitter,
    stream: Option<text::StreamState<'spool>>,
    unwritten: Unwritten,
    /// Material paths by appearance id.
    materials: BTreeMap<String, String>,
    /// The first binding of each triangle group, by its [`group_key`].
    group_bindings: BTreeMap<String, &'ir cadmpeg_ir::appearance::AppearanceBinding>,
    /// Faces whose bound material a written prim carries.
    face_bindings: BTreeSet<String>,
    /// Faces whose colour, another than that of their body, a written prim
    /// carries.
    colored_faces: BTreeSet<String>,
    /// Body display meshes written as B-rep fallback data.
    written_display_meshes: BTreeSet<String>,
    /// Body display meshes in arena order.
    body_tessellations: BTreeMap<&'ir BodyId, Vec<&'ir Tessellation>>,
    /// Definitions placed more than once or, other than the root, by nothing,
    /// with their prototype prim names.
    shared: BTreeMap<ProductDefinitionId, String>,
    /// Bodies some definition owns.
    owned: BTreeSet<BodyId>,
    /// Names of the prims that enclose the prim being written.
    stack: Vec<String>,
    occurrence_active: Vec<bool>,
    ambiguous_occurrences: BTreeSet<OccurrenceId>,
    /// Occurrences written as a prim, whether or not their path is unique.
    written_occurrences: BTreeSet<OccurrenceId>,
    /// The prim path of each written occurrence.
    paths: BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    /// The prim path of each relationship-target placeholder.
    target_paths: BTreeMap<String, String>,
    /// Physics schemas and properties of each occurrence and body.
    physics: physics::Plan,
    /// Meshes the faces of bodies.
    tessellator: cadmpeg_tessellate::Tessellator<'ir>,
    /// The display tessellation limits of each body, once computed.
    mesh_options: BTreeMap<BodyId, cadmpeg_tessellate::Options>,
    /// The identity index of the model.
    index: ModelIndex<'ir>,
    /// The edges that one coedge uses, counted at the first apex loop.
    /// The arena position of each region, shell, face, and edge.
    positions: FastMap<&'ir str, u32>,
    /// The mesh bodies of each definition that states product structure, in
    /// arena order.
    definition_meshes: BTreeMap<&'ir ProductDefinitionId, Vec<&'ir Tessellation>>,
    /// Preformatted mesh property blocks queued ahead of emission.
    preformatted_meshes: std::collections::HashMap<
        &'ir cadmpeg_ir::tessellation::TessellationId,
        text::Finished,
        cadmpeg_ir::index::FastBuildHasher,
    >,
    /// Definitions that place a part, directly or through other definitions.
    above_parts: BTreeSet<ProductDefinitionId>,
    /// The members a package holds beside the root layer, or `None` for a
    /// layer that no package holds.
    package: Option<Vec<Member>>,
    asset_indices: FastMap<&'ir cadmpeg_ir::assets::AssetId, usize>,
    member_indices: FastMap<u64, Vec<usize>>,
    member_names: BTreeSet<String>,
    member_ordinals: BTreeMap<String, usize>,
    /// The source of the files that external assets name.
    assets: Option<&'ir dyn cadmpeg_core::decode::Companions>,
    /// Millimetres per scene unit.
    millimetres_per_unit: f64,
    /// Metres per scene unit.
    metres_per_unit: f64,
    /// The up axis of the layer.
    up_axis: &'static str,
    /// The turn in degrees about the X axis from the up axis of the model
    /// to that of the layer.
    turn: Option<f64>,
    /// Whether bodies with faces get a `BrepArray` prim.
    exact_brep: bool,
    /// Whether materials get a `MaterialX` shader.
    pub(super) materialx: bool,
}

#[derive(Clone, Copy)]
enum MeshTessellation<'a> {
    Loaded(&'a Tessellation),
    Consumed(&'a cadmpeg_ir::tessellation::TessellationId),
}

impl<'ir, 'spool> Writer<'ir, 'spool> {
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
        let mut occurrence_bindings = FastMap::default();
        for binding in &ir.model.appearance_bindings {
            if binding.target.state.is_some() || binding.target.path.is_some() {
                continue;
            }
            match &binding.target.entity {
                AppearanceTarget::Occurrence(id) => {
                    occurrence_bindings.entry(id).or_insert(binding);
                }
                AppearanceTarget::TriangleGroup {
                    tessellation,
                    group,
                } => {
                    group_bindings
                        .entry(group_key(tessellation.as_str(), group))
                        .or_insert(binding);
                }
                _ => {}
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
                // A definition nothing places, other than the root, is a
                // top-level definition the layer holds unplaced.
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
                let name = names.unique(definition.source_name.as_deref().unwrap_or("Prototype"));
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
        // The document root's bodies are the layer's own.
        let owned = cadmpeg_ir::products::stated_definitions(&ir.model.product_definitions)
            .flat_map(|definition| definition.bodies.iter().cloned())
            .collect();
        // A definition is above parts when an occurrence it owns places a
        // part, or places a definition above parts.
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
            group_bindings,
            definitions,
            occurrences,
            occurrence_bindings,
            face_bindings: BTreeSet::new(),
            colored_faces: BTreeSet::new(),
            written_display_meshes: BTreeSet::new(),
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
            ambiguous_occurrences,
            written_occurrences: BTreeSet::new(),
            paths: BTreeMap::new(),
            target_paths: BTreeMap::new(),
            physics: physics::Plan::new(ir, millimetres_per_unit),
            index,
            positions,
            definition_meshes,
            preformatted_meshes: std::collections::HashMap::with_hasher(
                cadmpeg_ir::index::FastBuildHasher::default(),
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
        })
    }

    /// The placement of a root prim: the turn to the layer's up axis.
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

    /// The layer text, the values it holds beside it, and whether it holds
    /// a prim. Every prim writes a record of the document; the layer
    /// metadata is the writer's own.
    #[cfg(test)]
    fn layer_with_workers(&mut self, workers: usize) -> (String, Vec<Value>, bool) {
        match self.layer_with_workers_and_spool(workers, None, false) {
            LayerOutcome::Done {
                text,
                stored,
                holds_prims,
                ..
            } => (text.unwrap_or_default(), stored, holds_prims),
            LayerOutcome::NeedsBufferedRewrite => (String::new(), Vec::new(), false),
        }
    }

    fn layer_with_workers_and_spool(
        &mut self,
        workers: usize,
        spool: Option<&'spool dyn cadmpeg_core::decode::Spool>,
        allow_live_stream: bool,
    ) -> LayerOutcome {
        // A root definition the source names, or one that owns bodies beside
        // stating structure, is written as the root prim; an unnamed one is
        // the layer itself, and its occurrences are the root prims.
        let root_definition = self
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root());
        let root_prim = root_definition
            .filter(|definition| {
                !definition.is_document_root()
                    && (definition.source_name.is_some()
                        || definition.label.is_some()
                        || !definition.bodies.is_empty())
            })
            .and_then(|definition| {
                let id = cadmpeg_ir::ids::OccurrenceId::mint(format!(
                    "{}:root-prim",
                    definition.id.as_str()
                ))
                .ok()?;
                let mut occurrence = Occurrence::new(id, definition.id.clone(), None);
                occurrence.name = definition
                    .label
                    .clone()
                    .or_else(|| definition.source_name.clone());
                Some(occurrence)
            });
        let roots: Vec<&Occurrence> = match (&root_prim, root_definition) {
            (Some(root), _) => vec![root],
            (None, Some(definition)) => self.owned_occurrences(definition),
            (None, None) => Vec::new(),
        };
        self.queue_scene(&roots);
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
        let mut names = Names::default();
        let physics = !self.physics.joints.is_empty()
            || !self.ir.model.physical_materials.is_empty()
            || !self.ir.model.physics_scenes.is_empty();
        // Write the header before any geometry. Resolve the first root name
        // with the same reserved scopes as the scene traversal.
        let first = match roots.as_slice() {
            [root] if !orphans && !self.is_leaf(root) => {
                Some(text::identifier(root.name.as_deref().unwrap_or(ROOT)))
            }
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
                            .map(|mesh| guess.unique(&mesh_name(mesh)))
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
                            .map(|mesh| guess.unique(&mesh_name(mesh)))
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
        let default_prim = match roots.as_slice() {
            [root] if !orphans && !self.is_leaf(root) => {
                let name = text::identifier(root.name.as_deref().unwrap_or(ROOT));
                self.physics.set_parent(&format!("/{name}"));
                self.occurrence(root, &mut names, Some(&name), &[]);
                Some(name)
            }
            _ => {
                if !self.ir.model.appearances.is_empty() {
                    self.looks(None);
                }
                for occurrence in roots {
                    self.occurrence(occurrence, &mut names, None, &[]);
                }
                if root_prim.is_none() {
                    if let Some(definition) = root_definition {
                        for mesh in self.definition_meshes(&definition.id) {
                            let name = names.unique(&mesh_name(mesh));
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
                        let name = names.unique(&mesh_name(tessellation));
                        self.root_mesh(tessellation, &name);
                    }
                }
                self.free_geometry(&mut names);
                self.joints(&mut names);
                names.first().map(str::to_owned)
            }
        };
        if !self.shared.is_empty() {
            self.prototypes_with_workers(workers);
        }
        self.positions.clear();
        self.body_tessellations.clear();
        self.definition_meshes.clear();
        self.mesh_options.clear();
        self.tessellator =
            cadmpeg_tessellate::Tessellator::new(self.ir, cadmpeg_tessellate::Options::default());
        if let Some(mut stream) = self.stream.take() {
            let chunked = std::mem::take(&mut self.out).into_chunks();
            let actual = default_prim.as_ref().filter(|name| {
                let path = format!("/{name}");
                !chunked.meta.prims.contains(&path)
            });
            let header_changed =
                actual != first.as_ref() || kilograms != (physics || !self.physics.is_empty());
            if stream.is_aborted()
                || chunked.stream_rollback
                || chunked.meta.has_physx_placeholders
                || !chunked.meta.prims.is_empty()
                || header_changed
            {
                stream.abort();
                drop(stream);
                return LayerOutcome::NeedsBufferedRewrite;
            }
            self.unwritten.rounded_points = chunked.meta.rounded;
            self.unwritten.past_range_values = chunked.meta.values;
            for chunk in chunked.chunks {
                stream.flush_chunk(chunk);
            }
            let (digest, holds_prims) = stream.finish();
            self.unwritten.solver_properties += self.physics.unwritten_settings;
            self.unwritten.past_range_values.extend(initial.values);
            return LayerOutcome::Done {
                text: None,
                spooled: Some(digest),
                stored: chunked.meta.stored,
                holds_prims,
            };
        }
        if let Some(spool) = spool {
            let mut chunked = std::mem::take(&mut self.out).into_chunks();
            if !chunked.meta.has_physx_placeholders && chunked.meta.prims.is_empty() {
                self.unwritten.rounded_points = chunked.meta.rounded;
                self.unwritten.past_range_values = chunked.meta.values;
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
                let actual = default_prim;
                let header_changed =
                    actual != first || kilograms != (physics || !self.physics.is_empty());
                if header_changed {
                    let corrected =
                        self.header(actual.as_deref(), physics || !self.physics.is_empty());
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
                let mut sink = cadmpeg_ir::codec::write::SpoolSink::new(spool);
                for chunk in chunked.chunks {
                    sink.write_shared(std::sync::Arc::new(chunk.into_bytes()));
                }
                self.unwritten.solver_properties += self.physics.unwritten_settings;
                self.unwritten.past_range_values.extend(initial.values);
                return LayerOutcome::Done {
                    text: None,
                    spooled: Some(sink.finish()),
                    stored: chunked.meta.stored,
                    holds_prims,
                };
            }
            // Rare fallback: reassemble when placeholders or dropped prims require rewrites.
            let total: usize = chunked.chunks.iter().map(String::len).sum();
            let mut prims = String::with_capacity(total);
            for chunk in chunked.chunks {
                prims.push_str(&chunk);
            }
            self.unwritten.rounded_points = chunked.meta.rounded;
            self.unwritten.past_range_values = chunked.meta.values;
            let (prims, unresolved) = if chunked.meta.has_physx_placeholders {
                for (occurrence, path) in &self.paths {
                    if let Some(key) =
                        physx::placeholder(&cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
                            occurrence: occurrence.clone(),
                        })
                    {
                        self.target_paths.insert(key, path.clone());
                    }
                }
                physx::resolve(&prims, &self.target_paths)
            } else {
                (prims, 0)
            };
            let cut = text::cut_links(prims, &chunked.meta.prims);
            let mut prims = cut.text;
            self.unwritten.past_range_prims = chunked.meta.prims;
            self.unwritten.cut_links = cut.links;
            self.unwritten.cut_links.extend(cut.needing.iter().cloned());
            self.unwritten.solver_properties += unresolved + self.physics.unwritten_settings;
            let holds_prims = !prims[initial.text.len()..].trim().is_empty();
            let actual = default_prim.filter(|name| {
                let path = format!("/{name}");
                !self.unwritten.past_range_prims.contains(&path) && !cut.needing.contains(&path)
            });
            if actual != first || kilograms != (physics || !self.physics.is_empty()) {
                let corrected = self.header(actual.as_deref(), physics || !self.physics.is_empty());
                prims.replace_range(..initial.text.len(), &corrected.text);
            }
            self.unwritten.past_range_values.extend(initial.values);
            let mut sink = cadmpeg_ir::codec::write::SpoolSink::new(spool);
            sink.write_shared(std::sync::Arc::new(prims.into_bytes()));
            return LayerOutcome::Done {
                text: None,
                spooled: Some(sink.finish()),
                stored: chunked.meta.stored,
                holds_prims,
            };
        }
        let finished = std::mem::take(&mut self.out).finish();
        self.unwritten.rounded_points = finished.rounded;
        self.unwritten.past_range_values = finished.values;
        let prims = finished.text;
        let (prims, unresolved) = if finished.has_physx_placeholders {
            for (occurrence, path) in &self.paths {
                if let Some(key) =
                    physx::placeholder(&cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
                        occurrence: occurrence.clone(),
                    })
                {
                    self.target_paths.insert(key, path.clone());
                }
            }
            physx::resolve(&prims, &self.target_paths)
        } else {
            (prims, 0)
        };
        let cut = text::cut_links(prims, &finished.prims);
        let mut prims = cut.text;
        self.unwritten.past_range_prims = finished.prims;
        self.unwritten.cut_links = cut.links;
        self.unwritten.cut_links.extend(cut.needing.iter().cloned());
        self.unwritten.solver_properties += unresolved + self.physics.unwritten_settings;
        let holds_prims = !prims[initial.text.len()..].trim().is_empty();
        let actual = default_prim.filter(|name| {
            let path = format!("/{name}");
            !self.unwritten.past_range_prims.contains(&path) && !cut.needing.contains(&path)
        });
        if actual != first || kilograms != (physics || !self.physics.is_empty()) {
            // A missing or out-of-range root can change the default prim.
            let corrected = self.header(actual.as_deref(), physics || !self.physics.is_empty());
            prims.replace_range(..initial.text.len(), &corrected.text);
        }
        self.unwritten.past_range_values.extend(initial.values);
        LayerOutcome::Done {
            text: Some(prims),
            spooled: None,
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

    /// The `Looks` scope with one material per appearance, under the root
    /// prim `root`, or at the layer root.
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
            self.materials
                .insert(appearance.id.to_string(), path.clone());
            self.material(appearance, &name, &path);
        }
        self.out.close();
        self.drain_stream();
    }

    /// The material path bound to triangle group `group` of
    /// `tessellation`.
    fn group_binding_path(&self, tessellation: &str, group: &str) -> Option<String> {
        self.material_path(self.group_bindings.get(&group_key(tessellation, group))?)
    }

    /// The material path bound to `face`, which the caller writes.
    fn face_binding_path(&mut self, face: &cadmpeg_ir::ids::FaceId) -> Option<String> {
        let path = self.binding_path(face)?;
        self.face_bindings.insert(face.to_string());
        Some(path)
    }

    /// The material path that the first binding on the record `id` binds.
    fn binding_path(&self, id: &impl AsRef<Identity>) -> Option<String> {
        self.material_path(self.display.bindings(id).first()?)
    }

    fn material_path(&self, binding: &cadmpeg_ir::appearance::AppearanceBinding) -> Option<String> {
        self.materials.get(binding.appearance.as_str()).cloned()
    }

    fn occurrence_binding(
        &self,
        occurrence: &Occurrence,
    ) -> Option<&cadmpeg_ir::appearance::AppearanceBinding> {
        self.occurrence_bindings.get(&occurrence.id).copied()
    }

    fn occurrence_relationship(&self, occurrence: &Occurrence) -> Option<String> {
        let binding = self.occurrence_binding(occurrence)?;
        let path = self.materials.get(&binding.appearance.to_string())?;
        let strength = match binding.precedence {
            Some(cadmpeg_ir::appearance::AppearancePrecedence::Outer) => "strongerThanDescendants",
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
        let mut effective = std::borrow::Cow::Borrowed(occurrence);
        let mut path = ancestors.to_vec();
        path.push(occurrence);
        let mut expand = !occurrence.overrides.is_empty();
        for (at, ancestor) in ancestors.iter().enumerate().rev() {
            for nested in &ancestor.overrides {
                let ids = nested
                    .path
                    .0
                    .iter()
                    .map(|step| match (&step.occurrence, &step.configuration) {
                        (StepRef::Occurrence(id), None) => Some(id),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>();
                let Some(ids) = ids else { continue };
                let below = &path[at + 1..];
                if ids.len() > below.len() && ids.iter().zip(below).all(|(a, b)| *a == &b.id) {
                    expand = true;
                }
                if ids.len() == below.len() && ids.iter().zip(below).all(|(a, b)| *a == &b.id) {
                    if nested.transform.is_some() {
                        effective.to_mut().transform = nested.transform;
                    }
                    if nested.suppressed.is_some() {
                        effective.to_mut().suppressed = nested.suppressed;
                    }
                    if nested.visible.is_some() {
                        effective.to_mut().visible = nested.visible;
                    }
                }
            }
        }
        (effective, expand, path)
    }

    fn definition_bodies(&self, definition: &ProductDefinition) -> Vec<&'ir Body> {
        definition
            .bodies
            .iter()
            .filter_map(|id| {
                self.index
                    .bodies(id.as_str(), cadmpeg_ir::index::StandardIndex)
            })
            .collect()
    }

    // Follow the same expansion, collapse, and reference rules as occurrence().
    // Each queued body carries its exact enclosing parent depth so parallel
    // formatting hits Emitter::append's O(1) move path without re-indenting.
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
        let (effective, expand, path) = Self::effective(occurrence, ancestors);
        if !expand && self.shared.contains_key(&definition.id) {
            return;
        }
        let bodies = self.definition_bodies(definition);
        let meshes = self.definition_meshes(&occurrence.prototype);
        let children: Vec<&'ir Occurrence> = self
            .owned_occurrences(definition)
            .into_iter()
            .filter(|child| expand || self.arc_reference(child).is_none())
            .collect();
        let collapsed_single_body = !is_root
            && children.is_empty()
            && !self
                .physics
                .has_primitives(Some(&occurrence.id), Some(&occurrence.prototype))
            && matches!(
                (bodies.as_slice(), meshes.as_slice()),
                ([body], [])
                    if self.occurrence_binding(effective.as_ref()).is_none()
                        && named_as(body, effective.name.as_deref().unwrap_or("Occurrence"))
            );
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

    fn queue_scene(&mut self, roots: &[&Occurrence]) {
        let mut queue = std::collections::VecDeque::new();
        for root in roots {
            self.queue_occurrence(root, &[], 0, true, &mut queue);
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
        for (id, name) in &self.shared {
            if let Some(definition) = self.definitions.get(id) {
                let bodies = self.definition_bodies(definition);
                let occurrences = self.owned_occurrences(definition);
                let meshes = self.definition_meshes(&definition.id);
                let primitives = self.physics.has_primitives(None, Some(id));
                let single_body_depth = if !primitives
                    && matches!(bodies.as_slice(), [b] if occurrences.is_empty() && meshes.is_empty() && named_as(b, name))
                {
                    1
                } else {
                    2
                };
                for body in bodies {
                    queue.push_back(brep_array::QueuedBody {
                        body,
                        parent_depth: single_body_depth,
                    });
                }
                for child in occurrences {
                    self.queue_occurrence(child, &[], 2, false, &mut queue);
                }
            }
        }
        self.pending = queue;
    }

    /// Writes an occurrence and its descendants. The root occurrence names
    /// the root prim `root` and holds the `Looks` scope.
    fn occurrence(
        &mut self,
        occurrence: &Occurrence,
        names: &mut Names,
        root: Option<&str>,
        ancestors: &[&Occurrence],
    ) {
        let (mut effective, expand, path) = Self::effective(occurrence, ancestors);
        let definition = self.definitions.get(&occurrence.prototype).copied();
        // The root prim stands for the root definition, which nothing places.
        if definition
            .is_some_and(|prototype| prototype.active == Some(false) && !prototype.is_root())
        {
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
        if active && !self.ambiguous_occurrences.contains(&occurrence.id) {
            self.paths
                .insert(occurrence.id.clone(), format!("/{}", self.stack.join("/")));
        }
        let turn = self.turn.filter(|_| self.stack.len() == 1);
        let (schemas, properties) = self.physics.occurrence(&occurrence.id, turn);
        let mut placement = Placement {
            turn,
            transform: occurrence.transform.as_ref(),
            scale: [1.0; 3],
            hidden: occurrence.visible == Some(false) || !self.display.is_shown(&occurrence.id),
            metadata: schemas,
            properties,
        };
        if occurrence.suppressed == Some(true) {
            placement.metadata.push("active = false".to_owned());
        }
        if occurrence
            .name
            .as_deref()
            .is_some_and(|original| original != name)
        {
            placement.metadata.push(format!(
                "displayName = {}",
                quoted(occurrence.name.as_deref().unwrap_or_default())
            ));
        }
        match definition.map(|definition| &definition.storage) {
            Some(Storage::External(document)) => {
                if let Some(path) = &document.path {
                    let target = document
                        .object
                        .as_ref()
                        .map(cadmpeg_core::text::NonBlankString::as_str)
                        .filter(|object| object.starts_with('/'))
                        .map(|object| format!("<{object}>"))
                        .unwrap_or_default();
                    placement.metadata.push(format!(
                        "prepend references = {}{target}",
                        asset(path.as_str())
                    ));
                } else {
                    self.unwritten
                        .references
                        .insert(occurrence.id.as_str().to_owned());
                }
            }
            Some(_) => {
                if let Some(prototype) = self.shared.get(&occurrence.prototype).filter(|_| !expand)
                {
                    placement
                        .metadata
                        .push(format!("prepend references = </{PROTOTYPES}/{prototype}>"));
                }
            }
            None => {}
        }
        let shared = !expand
            && definition.is_some_and(|definition| self.shared.contains_key(&definition.id));
        // A shared definition's occurrences are written in its prototype.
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
            .map(|d| self.definition_bodies(d))
            .unwrap_or_default();
        let meshes: Vec<&'ir Tessellation> = if shared {
            Vec::new()
        } else {
            self.definition_meshes(&occurrence.prototype)
        };
        let has_binding = self.occurrence_binding(occurrence).is_some();
        if has_binding {
            self.written_occurrences.insert(occurrence.id.clone());
            placement
                .metadata
                .push("prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned());
        }
        if root.is_none() {
            if let Some(relationship) = self.occurrence_relationship(occurrence) {
                placement.properties.push(relationship);
            }
        }
        if root.is_none()
            && children.is_empty()
            && !shared
            && !self
                .physics
                .has_primitives(Some(&occurrence.id), Some(&occurrence.prototype))
        {
            match (bodies.as_slice(), meshes.as_slice()) {
                ([body], []) => {
                    if !has_binding
                        && named_as(body, occurrence.name.as_deref().unwrap_or("Occurrence"))
                    {
                        self.bodies(&bodies, names, &placement, Some(&name));
                        self.stack.pop();
                        self.occurrence_active.pop();
                        return;
                    }
                }
                ([], [mesh])
                    if mesh_named_as(mesh, occurrence.name.as_deref().unwrap_or("Occurrence"))
                        && (!has_binding || self.binding_path(&mesh.id).is_none()) =>
                {
                    placement.hidden |= !self.display.is_shown(&mesh.id);
                    let instance = OccurrencePath(
                        path.iter()
                            .map(|placed| PathStep {
                                occurrence: StepRef::Occurrence(placed.id.clone()),
                                configuration: None,
                            })
                            .collect(),
                    );
                    self.mesh(mesh, &name, None, &placement, None, Some(instance));
                    self.stack.pop();
                    self.occurrence_active.pop();
                    return;
                }
                _ => {}
            }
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
            if let Some(relationship) = self.occurrence_relationship(occurrence) {
                self.out.line(&relationship);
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
            self.occurrence(child, &mut child_names, None, &path);
        }
        if root.is_some() {
            self.joints(&mut child_names);
        }
        self.out.close();
        self.drain_stream();
        self.stack.pop();
        self.occurrence_active.pop();
    }

    /// Whether `occurrence` has no child occurrences and places a definition
    /// of one unshared body that its name names: it is written as that
    /// body's prim.
    fn is_leaf(&self, occurrence: &Occurrence) -> bool {
        self.children(occurrence).is_empty()
            && !self.shared.contains_key(&occurrence.prototype)
            && !self
                .physics
                .has_primitives(Some(&occurrence.id), Some(&occurrence.prototype))
            && self
                .definitions
                .get(&occurrence.prototype)
                .copied()
                .is_some_and(|definition| {
                    !matches!(definition.storage, Storage::External(_))
                        && match (
                            definition.bodies.as_slice(),
                            self.definition_meshes(&definition.id).as_slice(),
                        ) {
                            ([body], []) => self
                                .index
                                .bodies(body.as_str(), cadmpeg_ir::index::StandardIndex)
                                .is_some_and(|body| {
                                    named_as(
                                        body,
                                        occurrence.name.as_deref().unwrap_or("Occurrence"),
                                    )
                                }),
                            ([], [mesh]) => mesh_named_as(
                                mesh,
                                occurrence.name.as_deref().unwrap_or("Occurrence"),
                            ),
                            _ => false,
                        }
                })
    }

    /// The mesh bodies of `definition`, in arena order.
    fn definition_meshes(&self, definition: &ProductDefinitionId) -> Vec<&'ir Tessellation> {
        self.definition_meshes
            .get(definition)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `tessellation` is written at the top of the layer: it displays
    /// no body, and is no mesh body of a definition that states product
    /// structure.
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

    /// Writes `mesh` as the root prim `name`.
    fn root_mesh(&mut self, mesh: &'ir Tessellation, name: &str) {
        let placement = Placement {
            hidden: !self.display.is_shown(&mesh.id),
            ..self.root_placement()
        };
        self.mesh(mesh, name, None, &placement, None, None);
    }

    /// Writes each of `meshes`, mesh bodies of one definition, as a `Mesh` prim
    /// in the definition's prim.
    fn definition_mesh_prims(&mut self, meshes: &[&'ir Tessellation], names: &mut Names) {
        for mesh in meshes {
            let name = names.unique(&mesh_name(mesh));
            let placement = Placement {
                hidden: !self.display.is_shown(&mesh.id),
                ..Placement::default()
            };
            self.mesh(mesh, &name, None, &placement, None, None);
        }
    }

    /// The occurrences `definition` owns, in its order.
    fn owned_occurrences(&self, definition: &ProductDefinition) -> Vec<&'ir Occurrence> {
        definition
            .occurrences
            .iter()
            .filter_map(|id| self.occurrences.get(id).copied())
            .collect()
    }

    /// The child occurrences of `occurrence`: those its prototype owns.
    fn children(&self, occurrence: &Occurrence) -> Vec<&'ir Occurrence> {
        self.definitions
            .get(&occurrence.prototype)
            .copied()
            .map(|definition| self.owned_occurrences(definition))
            .unwrap_or_default()
    }

    /// The reference list item that writes `child` on its parent prim:
    /// an external prototype placed at the identity, with no children of its
    /// own.
    fn arc_reference(&self, child: &Occurrence) -> Option<String> {
        let document = self
            .definitions
            .get(&child.prototype)
            .copied()
            .filter(|definition| definition.active != Some(false))
            .and_then(|definition| match &definition.storage {
                Storage::External(document) => Some(document),
                Storage::Embedded | Storage::File { .. } => None,
            })?;
        let path = document.path.as_ref()?;
        let placed = child.transform.is_some_and(|transform| {
            transform.affine_rows() != Transform::identity().affine_rows()
        }) || child.visible.is_some()
            || child.suppressed == Some(true)
            || !child.overrides.is_empty();
        if placed || self.occurrence_binding(child).is_some() || !self.children(child).is_empty() {
            return None;
        }
        let target = document
            .object
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str)
            .filter(|object| object.starts_with('/'))
            .map(|object| format!("<{object}>"))
            .unwrap_or_default();
        Some(format!("{}{target}", asset(path.as_str())))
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

    /// Writes the prims of primitive colliders, with the guide purpose.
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

    /// Writes the visibility and transform ops of a placement.
    fn placement(&mut self, placement: &Placement<'_>) {
        if placement.hidden {
            self.out.line("token visibility = \"invisible\"");
        }
        let mut order = Vec::new();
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
                    tuple(&[r0[0], r1[0], r2[0], 0.0].map(canonical_zero)),
                    tuple(&[r0[1], r1[1], r2[1], 0.0].map(canonical_zero)),
                    tuple(&[r0[2], r1[2], r2[2], 0.0].map(canonical_zero)),
                    tuple(
                        &[
                            r0[3] / self.millimetres_per_unit,
                            r1[3] / self.millimetres_per_unit,
                            r2[3] / self.millimetres_per_unit,
                            1.0
                        ]
                        .map(canonical_zero)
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
                tuple(&placement.scale)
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

    /// The geometry prims of a body. Records no prim carries are counted
    /// here, once per written body.
    fn geometry(&mut self, body: &'ir Body) -> Vec<Geometry<'ir>> {
        if self.prepared.is_empty() {
            let next: Vec<_> = self.pending.iter().take(AHEAD_BODIES).copied().collect();
            let count = self.mesh_ahead(&next, AHEAD_FACES);
            self.pending.drain(..count);
        }
        let mut prims = match self.prepared.pop_front() {
            Some(prepared) => {
                debug_assert_eq!(prepared.body, &body.id);
                self.unwritten.breps.extend(prepared.breps);
                self.unwritten
                    .untrimmed_breps
                    .extend(prepared.untrimmed_breps);
                self.unwritten.pole_breps.extend(prepared.pole_breps);
                self.unwritten.unmeshed.extend(prepared.faults.unmeshed);
                self.unwritten.coarse.extend(prepared.faults.coarse);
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

    /// Whether the one loop of `face` runs along the boundary of the domain
    /// of its surface `nurbs`: each pcurve is a segment on one side.
    fn whole_domain(&self, face: &cadmpeg_ir::topology::Face, nurbs: &NurbsSurface) -> bool {
        whole_domain_of(&self.index, face, nurbs)
    }

    /// Writes the bodies of one prim or the layer in their given order.
    /// A single body can take the name of its enclosing prim.
    fn bodies(
        &mut self,
        bodies: &[&'ir Body],
        names: &mut Names,
        placement: &Placement<'_>,
        name: Option<&str>,
    ) {
        for body in bodies {
            self.body(body, names, placement, name);
        }
    }

    /// Writes one body. A body of one geometry prim is written as that prim
    /// with `placement`; otherwise an `Xform` prim with `placement` holds the
    /// geometry prims.
    fn body(
        &mut self,
        body: &'ir Body,
        names: &mut Names,
        placement: &Placement<'_>,
        name: Option<&str>,
    ) {
        let mut prims = self.geometry(body);
        if prims.is_empty() && name.is_none() {
            return;
        }
        let name = name.map_or_else(
            || names.unique(body.name.as_deref().unwrap_or("Body")),
            str::to_owned,
        );
        let hidden = placement.hidden || !self.display.is_shown(&body.id);
        let collider = self.physics.collider(&body.id);
        if body.transform.is_none() && prims.len() == 1 {
            let (schemas, properties) = self.physics.body(&body.id, placement.turn);
            let mut placement = Placement {
                hidden,
                ..placement.clone()
            };
            placement.metadata.extend(schemas);
            placement.properties.extend(properties);
            if let Some(prim) = prims.pop() {
                self.geometry_prim(prim, &name, body, &placement, &collider);
            }
            return;
        }
        // The body's own physics goes on the group prim, whose space is the
        // body's when the body has no transform of its own.
        let (schemas, physics) = self.physics.body(&body.id, placement.turn);
        let mut metadata = placement.metadata.clone();
        let mut properties = placement.properties.clone();
        if body.transform.is_none() {
            metadata.extend(schemas);
            properties.extend(physics);
        } else if !schemas.is_empty() || !physics.is_empty() {
            self.unwritten.body_physics.push(name.clone());
        }
        self.prim_head("def Xform", &name, &metadata);
        self.out.open();
        self.placement(&Placement {
            hidden,
            metadata: Vec::new(),
            properties,
            ..placement.clone()
        });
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
                    self.geometry_prim(prim, &name, body, &inner, &collider);
                    continue;
                }
                Geometry::Mesh(_) | Geometry::Meshed(..) => "Mesh",
                Geometry::Patch(..) => "Patch",
                Geometry::Wires(_) => "Curves",
            };
            let mut placement = inner.clone();
            let fallback = !matches!(prim, Geometry::Wires(_));
            if let Some(brep) = brep.as_ref().filter(|_| fallback) {
                placement.metadata.push(format!(
                    "customData = {{ string {} = {} }}",
                    crate::brep::solid::FALLBACK_KEY,
                    quoted(brep)
                ));
            }
            let child = children.unique(base);
            self.geometry_prim(prim, &child, body, &placement, &collider);
        }
        self.out.close();
    }

    fn geometry_prim(
        &mut self,
        prim: Geometry<'ir>,
        name: &str,
        body: &'ir Body,
        placement: &Placement<'_>,
        collider: &physics::PrimPhysics,
    ) {
        match prim {
            Geometry::Brep(brep) => self.brep_array_prim(*brep, name, body, placement),
            Geometry::Mesh(tessellation) => {
                let mut placement = placement.clone();
                placement.metadata.extend(collider.0.iter().cloned());
                placement.properties.extend(collider.1.iter().cloned());
                self.mesh(tessellation, name, Some(body), &placement, None, None);
            }
            Geometry::Meshed(tessellation, tessellation_id, faces, properties) => {
                let mut placement = placement.clone();
                placement.metadata.extend(collider.0.iter().cloned());
                placement.properties.extend(collider.1.iter().cloned());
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
            Geometry::Patch(face, nurbs) => {
                let mut placement = placement.clone();
                placement.metadata.extend(collider.0.iter().cloned());
                placement.properties.extend(collider.1.iter().cloned());
                self.patch(face, nurbs, body, name, &placement);
            }
            Geometry::Wires(curves) => self.wire_prim(&curves, Some(body), name, placement),
        }
        self.drain_stream();
    }

    /// `records` in model arena order, without repeats. Each record is one
    /// of the arena, so each has a position.
    fn ordered<T>(
        &self,
        records: impl Iterator<Item = &'ir T>,
        id: impl Fn(&T) -> &str,
    ) -> Vec<&'ir T> {
        ordered_records(&self.positions, records, id)
    }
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
    let bounds = |knots: &[f64], degree: u32, count: usize| {
        let degree = usize::try_from(degree).ok()?;
        Some([*knots.get(degree)?, *knots.get(count)?])
    };
    let (Some(u), Some(v)) = (
        bounds(
            nurbs.u_knots().as_slice(),
            nurbs.u_degree(),
            nurbs.u_count(),
        ),
        bounds(
            nurbs.v_knots().as_slice(),
            nurbs.v_degree(),
            nurbs.v_count(),
        ),
    ) else {
        return false;
    };
    !loop_.coedges().is_empty()
        && loop_.coedges().iter().all(|coedge| {
            let Some(pcurve) = index
                .coedges(coedge.as_str(), cadmpeg_ir::index::StandardIndex)
                .and_then(|coedge| coedge.pcurves.first())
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

impl<'ir> Writer<'ir, '_> {
    /// The look stated on `face`, where its colour is another than that of its
    /// body. The caller writes the colour.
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

    /// The triangles of each face that shows another colour than its body:
    /// the faces of a mesh the writer made, and the faces that triangle groups
    /// name.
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

    /// Writes the display colour of a mesh of `count` triangles: `base`, or one
    /// indexed value per triangle where `shown` gives some triangles another
    /// colour.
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

    /// Writes the primvar that `head` declares with one index per face.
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

    /// The text of a point of the geometry of the innermost open prim, and
    /// its binary32 coordinates. A point that binary32 rounds is counted in
    /// that prim, and a point past the binary32 range leaves the prim out.
    fn point_text(&mut self, point: cadmpeg_ir::math::Point3) -> (String, [f32; 3]) {
        let (scene, values) = scene_point(&mut self.out, self.millimetres_per_unit, point);
        (point32(&scene), values)
    }

    /// Writes the head of a geometry prim with its placement and its
    /// material binding, and opens its body.
    fn geometry_head(
        &mut self,
        prim_type: &str,
        name: &str,
        placement: &Placement<'_>,
        binding: Option<&str>,
    ) {
        let mut metadata = placement.metadata.clone();
        if binding.is_some() {
            metadata.push("prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned());
        }
        self.prim_head(&format!("def {prim_type}"), name, &metadata);
        self.out.open();
        self.placement(placement);
        if let Some(path) = binding {
            self.out.line(&format!("rel material:binding = <{path}>"));
        }
    }

    /// Writes `tessellation` as a mesh prim. `instance` is the occurrence
    /// the prim stands for when the mesh is written as that occurrence, so
    /// the display color resolves the bindings made on it.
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
                self.ir.effective_display_color(&target).ok().map(|color| {
                    color.or_else(|| {
                        let body = AppearanceTarget::Body(body?.id.clone());
                        let target = cadmpeg_ir::references::InstanceTarget {
                            entity: body,
                            ..target
                        };
                        self.ir.effective_display_color(&target).ok().flatten()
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
        if tessellation.is_some_and(|tessellation| {
            tessellation.stated_properties().any(|property| {
                matches!(
                    property,
                    MeshProperty::Channels | MeshProperty::TextureAssignments
                )
            })
        }) {
            self.unwritten.channels += 1;
        }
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
        // The triangles of the faces that each material binds: the faces of a
        // mesh the writer made, and the faces that triangle groups name. A
        // group bound itself keeps its own material.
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
            // A group with no source identity holds the triangles that the
            // named groups do not; it needs no subset.
            let Some(source) = group.source_id.as_deref() else {
                continue;
            };
            let name = subsets.unique(source.rsplit('/').next().unwrap_or("Group"));
            let family = if binding.is_some() {
                "materialBind"
            } else {
                GROUP_FAMILY
            };
            let metadata = if binding.is_some() {
                vec!["prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned()]
            } else {
                Vec::new()
            };
            self.prim_head("def GeomSubset", &name, &metadata);
            self.out.open();
            self.out.line("uniform token elementType = \"face\"");
            self.out
                .line(&format!("uniform token familyName = {}", quoted(family)));
            self.out.array(
                "int[] indices",
                &group
                    .triangles
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                "",
            );
            if let Some(path) = binding {
                self.out.line(&format!("rel material:binding = <{path}>"));
            }
            self.out.close();
        }
        for (path, triangles) in face_materials {
            let name = subsets.unique(path.rsplit('/').next().unwrap_or("Faces"));
            self.prim_head(
                "def GeomSubset",
                &name,
                &["prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned()],
            );
            self.out.open();
            self.out.line("uniform token elementType = \"face\"");
            self.out.line("uniform token familyName = \"materialBind\"");
            self.out.array(
                "int[] indices",
                &triangles
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                "",
            );
            self.out.line(&format!("rel material:binding = <{path}>"));
            self.out.close();
        }
        self.out.close();
        self.drain_stream();
    }

    /// Writes a face on a NURBS surface as a `NurbsPatch` prim.
    fn patch(
        &mut self,
        face: &cadmpeg_ir::topology::Face,
        nurbs: &NurbsSurface,
        body: &Body,
        name: &str,
        placement: &Placement<'_>,
    ) {
        let binding = self
            .face_binding_path(&face.id)
            .or_else(|| self.binding_path(&body.id));
        self.geometry_head("NurbsPatch", name, placement, binding.as_deref());
        let grid = nurbs.control_grid();
        let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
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
        if let Some(weights) = nurbs.weights() {
            let mut lane = Vec::new();
            for v in 0..v_count {
                for row in &weights {
                    if let Some(weight) = row.get(v) {
                        lane.push(real(weight.get()));
                    }
                }
            }
            self.out.array("double[] pointWeights", &lane, "");
        }
        self.out.array("point3f[] points", &points, "");
        let reversed = nurbs.normal_reversed() != (face.sense == Sense::Reversed);
        if reversed {
            self.out.line("uniform token orientation = \"leftHanded\"");
        }
        if face.loops.boundary().is_none_or(|loops| !loops.is_empty())
            && !self.whole_domain(face, nurbs)
        {
            if let Some(loops) = self.trim_loops(face) {
                self.trim_attributes(&loops);
            }
        }
        let of_body = self.display.color(&body.id);
        let color = self
            .own_face_color(&face.id, of_body)
            .map_or(of_body, |look| look.color);
        self.color_primvars(color);
        self.out.close();
        self.drain_stream();
    }

    /// The wire edges of a body in NURBS form. Edges with no line or NURBS
    /// curve are counted as unwritten.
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

    /// Writes curves as one `NurbsCurves` prim.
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

    /// The NURBS form of a wire edge. An open edge with no range, whose
    /// vertices fix none on its curve, is written on a NURBS curve alone, over
    /// the whole curve.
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
        let range = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
        let open = edge.start() != edge.end();
        let nurbs = matches!(
            curve.geometry.solved().map(SolvedCurveGeometry::unplaced),
            Some(SolvedCurveGeometry::Nurbs(_))
        );
        let whole = || {
            cadmpeg_ir::eval::edge_range::whole_range(&self.index, curve).filter(|_| !open || nurbs)
        };
        let mut written = curve_nurbs(curve, range.or_else(whole), ends)?;
        written.whole |= open && nurbs && range.is_none();
        Some(written)
    }

    /// The loose curves.
    fn free_curves(
        &self,
    ) -> impl DoubleEndedIterator<Item = &'ir cadmpeg_ir::geometry::Curve> + '_ {
        let loose = &self.loose;
        (self.ir.geometry.curves.iter())
            .filter(move |curve| loose.contains(CarrierRef::Curve(&curve.id)))
    }

    /// The loose points.
    fn free_points(&self) -> impl Iterator<Item = &'ir cadmpeg_ir::topology::Point> + '_ {
        let loose = &self.loose;
        (self.ir.geometry.points.iter())
            .filter(move |point| loose.contains(CarrierRef::Point(&point.id)))
    }

    /// Whether the range of the composite `curve` of `segments` ends before
    /// its last piece does. The pieces lie end to end from the start of the
    /// range, each as long as its own whole range.
    fn cuts_pieces(
        &self,
        curve: &cadmpeg_ir::geometry::Curve,
        segments: &cadmpeg_ir::geometry::CompositeCurveSegments,
    ) -> bool {
        let Some([start, end]) = (curve.parameter_range)
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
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

    /// Writes the free curves as one `NurbsCurves` prim and the free points as
    /// one `Points` prim. A composite curve is written as its segments, unless
    /// its range cuts them.
    fn free_geometry(&mut self, names: &mut Names) {
        let points: Vec<_> = self.free_points().collect();
        let mut pending: Vec<_> = self.free_curves().rev().collect();
        let mut met: BTreeSet<_> = pending.iter().map(|curve| &curve.id).collect();
        let mut written = Vec::new();
        while let Some(curve) = pending.pop() {
            if let Some(SolvedCurveGeometry::Composite { segments, .. }) = curve.geometry.solved() {
                if self.cuts_pieces(curve, segments) {
                    self.unwritten.free_carriers += 1;
                    continue;
                }
                for segment in segments.iter().rev() {
                    let query = cadmpeg_ir::index::StandardIndex;
                    match self.index.curves(segment.curve.as_str(), query) {
                        Some(curve) if met.insert(&curve.id) => pending.push(curve),
                        Some(_) => {}
                        None => self.unwritten.free_carriers += 1,
                    }
                }
                continue;
            }
            let range = cadmpeg_ir::eval::edge_range::whole_range(&self.index, curve);
            match curve_nurbs(curve, range, None) {
                Some(nurbs) => {
                    self.unwritten.whole_curves += usize::from(nurbs.whole);
                    written.push(nurbs);
                }
                None => self.unwritten.free_carriers += 1,
            }
        }
        if !written.is_empty() {
            let name = names.unique("Curves");
            self.wire_prim(&written, None, &name, &self.root_placement());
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

    /// The abstract `Prototypes` prim with the shared definitions.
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
                for (id, name) in wave {
                    let Some(definition) = self.definitions.get(id).copied() else {
                        continue;
                    };
                    let bodies = self.definition_bodies(definition);
                    let occurrences = self.owned_occurrences(definition);
                    let meshes = self.definition_meshes(&definition.id);
                    let primitives = self.physics.has_primitives(None, Some(id));
                    let single_mesh = !primitives
                        && matches!(meshes.as_slice(), [m] if bodies.is_empty() && occurrences.is_empty() && mesh_named_as(m, name));
                    if single_mesh {
                        if let Some(&mesh) = meshes.first() {
                            push_job(base_depth, mesh);
                        }
                        continue;
                    }
                    let single_body_depth = if !primitives
                        && matches!(bodies.as_slice(), [b] if occurrences.is_empty() && meshes.is_empty() && named_as(b, name))
                    {
                        base_depth
                    } else {
                        base_depth + 1
                    };
                    for body in &bodies {
                        if let Some(tesses) = self.body_tessellations.get(&body.id) {
                            let d = if body.transform.is_none() && tesses.len() == 1 {
                                single_body_depth
                            } else {
                                single_body_depth + 1
                            };
                            for &t in tesses {
                                push_job(d, t);
                            }
                        }
                    }
                    for &m in &meshes {
                        push_job(base_depth + 1, m);
                    }
                }
                if jobs.len() >= 2 {
                    type MeshSlot<'m> = std::sync::Mutex<
                        Option<Vec<(&'m cadmpeg_ir::tessellation::TessellationId, text::Finished)>>,
                    >;
                    let mm = self.millimetres_per_unit;
                    let chunk_size = jobs.len().div_ceil(workers).max(1);
                    let chunks: Vec<_> = jobs.chunks(chunk_size).collect();
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let results: Vec<MeshSlot<'ir>> = (0..chunks.len())
                        .map(|_| std::sync::Mutex::new(None))
                        .collect();
                    let run = || loop {
                        let ci = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(chunk) = chunks.get(ci) else {
                            break;
                        };
                        let mut out = Vec::with_capacity(chunk.len());
                        for &(depth, tess) in *chunk {
                            if let Some(finished) =
                                text::Emitter::properties_at_depth(depth, false, |em| {
                                    mesh_properties(em, mm, tess);
                                })
                            {
                                out.push((&tess.id, finished));
                            }
                        }
                        if let Ok(mut guard) = results[ci].lock() {
                            *guard = Some(out);
                        }
                    };
                    if chunks.len() > 1 {
                        cadmpeg_core::parallelism::join_pool(chunks.len() - 1, &run, run);
                    } else {
                        run();
                    }
                    for cell in results {
                        if let Some(items) = cell.into_inner().ok().flatten() {
                            for (id, finished) in items {
                                self.preformatted_meshes.entry(id).or_insert(finished);
                            }
                        }
                    }
                }
            }
            for (id, name) in wave {
                let Some(definition) = self.definitions.get(id).copied() else {
                    continue;
                };
                let bodies = self.definition_bodies(definition);
                let occurrences = self.owned_occurrences(definition);
                let meshes = self.definition_meshes(&definition.id);
                let mut names = Names::default();
                let primitives = self.physics.has_primitives(None, Some(id));
                // A body named other than its prototype keeps its name on its
                // own prim inside the prototype prim.
                match (bodies.as_slice(), occurrences.as_slice(), meshes.as_slice()) {
                    _ if primitives => {}
                    ([body], [], []) if named_as(body, name) => {
                        self.bodies(&bodies, &mut names, &Placement::default(), Some(name));
                        continue;
                    }
                    ([], [], [mesh]) if mesh_named_as(mesh, name) => {
                        self.mesh(mesh, name, None, &Placement::default(), None, None);
                        continue;
                    }
                    _ => {}
                }
                self.out.name_next(name);
                self.out.line(&format!("def Xform {}", quoted(name)));
                self.out.open();
                self.stack.extend([PROTOTYPES.to_owned(), name.clone()]);
                self.bodies(&bodies, &mut names, &Placement::default(), None);
                self.definition_mesh_prims(&meshes, &mut names);
                let primitives = self.physics.primitives(None, Some(id));
                self.primitive_prims(&primitives, &mut names);
                for occurrence in occurrences {
                    self.occurrence(occurrence, &mut names, None, &[]);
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

    /// The losses of the write.
    fn losses(&self) -> Vec<LossNote> {
        let mut losses = cadmpeg_ir::codec::write::partial_topology_omitted(
            "USD",
            &self.index.ir().geometry,
            "it is written as its complete faces, with no B-rep solid",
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
        if !self.unwritten.body_physics.is_empty() {
            losses.push(UsdLossCode::ExportPhysicsNotWritten.note(format!(
                "the rigid body, mass, or velocities of {} bodies with a transform of their own \
                 were not written: {}",
                self.unwritten.body_physics.len(),
                self.unwritten.body_physics.join(", ")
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
        for mesh in &self.ir.model.tessellations {
            match mesh.of {
                Meshed::Body { .. } if self.written_display_meshes.contains(mesh.id.as_str()) => {}
                Meshed::Body { .. } | Meshed::Display { .. } | Meshed::Presentation { .. } => {
                    losses.push(
                        UsdLossCode::ExportDisplayMeshNotWritten
                            .note(format!("display mesh '{}' was not written", mesh.id)),
                    );
                }
                Meshed::Unresolved => losses.push(UsdLossCode::ExportMeshRoleUnresolved.note(
                    format!("mesh '{}' was written with an unresolved role", mesh.id),
                )),
                Meshed::Definition { .. } => {}
            }
        }
        let unwritten = &self.unwritten;
        let model = &self.ir.model;
        let geometry = &self.ir.geometry;
        if unwritten.solver_properties > 0 {
            losses.push(UsdLossCode::ExportSolverPropertyNotWritten.note(format!(
                "{} solver properties have no PhysX attribute, prim, or relationship target to \
                 write and were not written",
                unwritten.solver_properties
            )));
        }
        if unwritten.joints > 0 {
            losses.push(UsdLossCode::ExportJointNotWritten.note(format!(
                "{} joints have no UsdPhysics joint type, or connect a body that is not a \
                 written prim, and were not written",
                unwritten.joints
            )));
        }
        if unwritten.joint_properties > 0 {
            losses.push(UsdLossCode::ExportJointNotWritten.note(format!(
                "{} joint properties, such as the ratio of a rack and pinion stated only by \
                 its radii, have no attribute and were not written",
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
        if let Some(note) = design_losses(self.ir) {
            losses.push(note);
        }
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
        if unwritten.tessellated_bodies > 0 {
            losses.push(UsdLossCode::ExportTopologyTessellated.note(format!(
                "{} bodies were written as meshes; their faces, edges, vertices, and carriers \
                 were not written",
                unwritten.tessellated_bodies
            )));
        }
        if !unwritten.breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepNotWritten.note(format!(
                "{} bodies have no BrepArray prim: {}",
                unwritten.breps.len(),
                unwritten.breps.join("; ")
            )));
        }
        if !unwritten.untrimmed_breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepUntrimmed.note(format!(
                "the BrepArray prims of {} bodies have no trim curves, because a pcurve has no \
                 exact image on its NURBS surface: {}",
                unwritten.untrimmed_breps.len(),
                unwritten.untrimmed_breps.join(", ")
            )));
        }
        if !unwritten.pole_breps.is_empty() {
            losses.push(UsdLossCode::ExportBrepPoleNotWritten.note(format!(
                "the BrepArray prims of {} bodies leave out the poles of their edge loops \
                 that have no trim curve: {}",
                unwritten.pole_breps.len(),
                unwritten.pole_breps.join(", ")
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
                 their vertices fix no range on it, or their range crosses its seam",
                unwritten.whole_curves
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
        if unwritten.channels > 0 {
            losses.push(UsdLossCode::ExportChannelNotWritten.note(format!(
                "channels or texture assignments of {} tessellations were not written",
                unwritten.channels
            )));
        }
        if !unwritten.external_textures.is_empty() {
            losses.push(UsdLossCode::ExportTextureExternal.note(format!(
                "{} texture images are named by a path that the output does not hold: {}",
                unwritten.external_textures.len(),
                unwritten
                    .external_textures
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
        let unbound = model
            .appearance_bindings
            .iter()
            .filter(|binding| {
                let first = |bound: Option<&&cadmpeg_ir::appearance::AppearanceBinding>| {
                    bound.is_some_and(|first| first.appearance == binding.appearance)
                };
                binding.target.path.is_some()
                    || binding.target.state.is_some()
                    || match &binding.target.entity {
                        AppearanceTarget::Occurrence(id) => !self.written_occurrences.contains(id),
                        AppearanceTarget::Tessellation(id) => {
                            !first(self.display.bindings(id).first())
                        }
                        AppearanceTarget::Body(id) => !first(self.display.bindings(id).first()),
                        AppearanceTarget::TriangleGroup {
                            tessellation,
                            group,
                        } => !first(
                            self.group_bindings
                                .get(&group_key(tessellation.as_str(), group)),
                        ),
                        AppearanceTarget::Face(id) => {
                            !self.face_bindings.contains(id.as_str())
                                || !first(self.display.bindings(id).first())
                        }
                        _ => true,
                    }
            })
            .count();
        if unbound > 0 {
            losses.push(UsdLossCode::ExportAppearanceReduced.note(format!(
                "{unbound} appearance bindings to faces, edges, carriers, or definitions, to one \
                 instance or state, or behind another binding were not written"
            )));
        }
        // The colour that a face takes from a binding goes with the material,
        // whose losses are counted above.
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
        losses.extend(cadmpeg_ir::codec::write::value_unwritable(
            "USD",
            "leaves out the prims whose geometry holds a point past the binary32 range of its \
             `point3f` coordinates",
            unwritten.past_range_prims.iter().cloned(),
        ));
        losses.extend(cadmpeg_ir::codec::write::value_unwritable(
            "USD",
            "leaves out the attribute values past the binary32 range of their `float` type; \
             each attribute takes its fallback value",
            unwritten.past_range_values.iter().cloned(),
        ));
        losses.extend(cadmpeg_ir::codec::write::value_unwritable(
            "USD",
            "leaves out the relationship targets and connections that name a prim left out, \
             the joints that name one, and the prims whose references or inherits reach one",
            unwritten.cut_links.iter().cloned(),
        ));
        losses
    }
}

/// The number of the curves, surfaces and points of `geometry` that its
/// topology does not use and that are not `loose`. A piece of a composite
/// curve counts with that curve.
fn count_supports(
    geometry: &cadmpeg_ir::document::Topology,
    used: &UsedCarriers<'_>,
    loose: &LooseCarriers<'_>,
) -> usize {
    let pieces: std::collections::HashSet<_> = (geometry.curves.iter())
        .filter_map(|curve| match curve.geometry.solved()?.unplaced() {
            SolvedCurveGeometry::Composite { segments, .. } => Some(segments),
            _ => None,
        })
        .flat_map(|segments| segments.iter().map(|segment| &segment.curve))
        .collect();
    CarrierRef::all(geometry)
        .filter(|(carrier, _)| !used.contains(*carrier) && !loose.contains(*carrier))
        .filter(|(carrier, _)| !matches!(carrier, CarrierRef::Curve(id) if pieces.contains(id)))
        .count()
}

/// The NURBS form of a curve carrier over `range`. A line can run between its
/// end points `ends` in place of a range. A range across the seam of a periodic
/// NURBS curve leaves its knot domain, which the prim does not hold; the curve
/// is then written whole.
fn curve_nurbs(
    curve: &cadmpeg_ir::geometry::Curve,
    range: Option<[f64; 2]>,
    ends: Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Point3)>,
) -> Option<WireCurve> {
    let geometry = match &curve.geometry {
        CurveGeometry::Solved(geometry) => geometry,
        CurveGeometry::Procedural { cache, .. } => cache.as_ref()?,
    };
    let across_seam = match (geometry.unplaced(), range) {
        (SolvedCurveGeometry::Nurbs(_), Some([start, end])) => geometry
            .period()
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            .filter(|[low, high]| start < *low || *high < end),
        _ => None,
    };
    let whole = across_seam.is_some();
    let range = across_seam.or(range);
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let points: Vec<_> = nurbs
                .control_points()
                .iter()
                .map(|point| point.get())
                .collect();
            let weights = nurbs.weights().map_or_else(
                || points.iter().map(|_| 1.0).collect(),
                |weights| weights.iter().map(|weight| weight.get()).collect(),
            );
            Some(WireCurve {
                points,
                knots: nurbs.knots().as_slice().to_vec(),
                weights,
                degree: nurbs.degree(),
                range: range?,
                whole,
            })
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
            Some(WireCurve {
                points: nurbs
                    .points
                    .iter()
                    .map(|[x, y, z]| cadmpeg_ir::math::Point3::new(*x, *y, *z))
                    .collect(),
                knots: nurbs.knots,
                weights: nurbs.weights,
                degree: u32::try_from(nurbs.order.checked_sub(1)?).ok()?,
                range,
                whole,
            })
        }
    }
}

/// Prefix of the metadata item that prepends applied API schemas.
const API_SCHEMAS_PREFIX: &str = "prepend apiSchemas = [";

/// The share of a composite curve by which its range can miss the summed
/// lengths of its pieces through rounding.
const COMPOSITE_RANGE_ROUNDING: f64 = 1.0e-9;

/// `metadata` with its `prepend apiSchemas` items merged into one list, in
/// first-mention order.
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

/// `bounds` grown to hold `point`.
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

/// The prim name of a mesh: a mesh body's name, else `Mesh`.
fn mesh_name(tessellation: &Tessellation) -> String {
    match &tessellation.of {
        Meshed::Definition {
            name: Some(name), ..
        } => name.as_str().to_owned(),
        _ => "Mesh".to_owned(),
    }
}

/// Whether the prim named after `name` can carry `mesh`, a mesh body, under
/// its own name: the mesh has no name, or the same prim name.
fn mesh_named_as(mesh: &Tessellation, name: &str) -> bool {
    match &mesh.of {
        Meshed::Definition {
            name: Some(own), ..
        } => text::identifier(own.as_str()) == text::identifier(name),
        _ => true,
    }
}

/// The arena position of each region, shell, face, and edge of `ir`.
/// Whether the prim named after `name` can carry `body` under its own
/// name: the body has no name, or the same prim name.
fn named_as(body: &Body, name: &str) -> bool {
    body.name
        .as_deref()
        .is_none_or(|own| text::identifier(own) == text::identifier(name))
}

/// The up axis of the model: the document's, or Z where it states none.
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
    let mut out =
        FastMap::with_capacity_and_hasher(total, cadmpeg_ir::index::FastBuildHasher::default());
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
}
