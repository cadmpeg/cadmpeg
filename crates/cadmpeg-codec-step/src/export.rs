// SPDX-License-Identifier: Apache-2.0
//! IR → STEP Part 21 builder.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::write::approximation;
#[cfg(test)]
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{FitDeviations, Tolerance};
use cadmpeg_ir::eval::helix_nurbs::{helix_nurbs, helix_surface_nurbs};
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, EdgeId, LayerId, LoopId, OccurrenceId, ProductDefinitionId,
    ShellId, VertexId,
};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{
    AngleSelection, DatumTargetForm, DimensionModifier, FitStandard, FitZone,
    GeometricToleranceKind, Placement, PmiDefinition, PmiDimensionKind, PmiQuantity, PmiTarget,
    PmiValue,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::Storage;
#[cfg(test)]
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    Body, BodyKind, ChildLists, Coedge, Edge, Face, FaceBoundary, Loop, LoopBoundaryRole, Point,
    Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::{StepSchema, StepWriteOptions};
use crate::writer::{refs, string, Emitter, Ref};

mod closed_surfaces;
mod edge_split;
mod implicit_outer;
mod instances;
mod non_manifold;
mod ownership;
mod representations;
mod wire;

const EPS_IDENTITY: f64 = 1.0e-12;

/// Serializes an IR document as an ISO 10303-21 STEP Part 21 file declaring
/// `schema`.
///
/// The output declares that schema and a millimetre length unit. Coordinate
/// values are not rescaled. The IR linear tolerance becomes the representation
/// context's uncertainty value.
///
/// Geometry conversion completes before this function writes the header. The
/// function streams the header, DATA instances, and closing records to `w`. An
/// I/O error can therefore leave a partial file and returns no report.
///
/// On success, the report contains DATA entity counts and loss notes for
/// reductions that the selected schema cannot carry.
#[cfg(test)]
pub(crate) fn write_step(
    ir: &CadIr,
    w: &mut impl Write,
    schema: StepSchema,
    opts: &StepWriteOptions,
) -> std::io::Result<ExportReport> {
    let plan = crate::StepCodec {
        options: opts.clone(),
    }
    .plan(
        EncodeInput::new(ir, None)
            .with_target(TargetRequest::Explicit(schema.descriptor().id.as_str())),
    )
    .map_err(std::io::Error::other)?;
    plan.write_to(w).map_err(std::io::Error::other)
}

/// Report components produced by the STEP writer before the caller fixes its
/// fidelity and source-target context.
pub(crate) struct StepWriteOutcome {
    pub(crate) census: cadmpeg_ir::report::export::EntityCensus,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) notes: Vec<String>,
}

/// Writes STEP bytes and returns the facts measured by the writer.
///
/// An occurrence whose prototype the document does not hold is left out with
/// `occurrence.no-local-product`. A real the writer computes that is not
/// finite is left out with the instances that need it
/// (`export:value.unwritable`): Part 21 states no such number.
pub(crate) fn write_step_outcome(
    ir: &CadIr,
    w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    recovered_edges: HashSet<EdgeId>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    // STEP holds no cage, so a cage body is not written as an empty shell
    // either (§5.6); the cage's `geometry.subd-omitted` loss names both.
    let cage_bodies = cadmpeg_ir::codec::write::cage_bodies(ir);
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(ir);
    let ir = cageless.as_ref().unwrap_or(ir);
    let (ir, dangling) = without_dangling_occurrences(ir);
    let mut b = Builder::new(&ir, schema, recovered_edges, context)?;
    b.model_name = &opts.product_name;
    b.cage_bodies = cage_bodies;
    if let Some(note) = dangling {
        b.losses.push(note);
    }
    b.build();
    if let Some(error) = b.edge_split_error.take() {
        return Err(error);
    }
    if let Some(limit) = b.approximations.resource_limit() {
        return Err(limit.into());
    }
    b.drop_non_finite();
    b.note_written();
    let outcome = b.finish_outcome();
    let lines = b.emitter.into_lines();

    write_header(w, schema, opts)?;
    writeln!(w, "DATA;")?;
    for line in &lines {
        writeln!(w, "{line}")?;
    }
    writeln!(w, "ENDSEC;")?;
    writeln!(w, "END-ISO-10303-21;")?;
    Ok(outcome)
}

/// `ir` without the occurrences whose prototype it does not hold, and the
/// `occurrence.no-local-product` note naming them. No STEP product holds
/// such an occurrence: `NEXT_ASSEMBLY_USAGE_OCCURRENCE` relates two product
/// definitions. The definitions that list one stop listing it.
fn without_dangling_occurrences(ir: &CadIr) -> (std::borrow::Cow<'_, CadIr>, Option<LossNote>) {
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .map(|product| &product.id)
        .collect::<BTreeSet<_>>();
    let dangling = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| !definitions.contains(&occurrence.prototype))
        .map(|occurrence| occurrence.id.clone())
        .collect::<BTreeSet<_>>();
    if dangling.is_empty() {
        return (std::borrow::Cow::Borrowed(ir), None);
    }
    let note = StepLossCode::OccurrenceNoLocalProduct.note(format!(
        "STEP writes no occurrence whose prototype the document does not hold ({}): {}",
        dangling.len(),
        dangling
            .iter()
            .map(OccurrenceId::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let mut written = ir.clone();
    written
        .model
        .occurrences
        .retain(|occurrence| !dangling.contains(&occurrence.id));
    for definition in &mut written.model.product_definitions {
        definition
            .occurrences
            .retain(|occurrence| !dangling.contains(occurrence));
    }
    (std::borrow::Cow::Owned(written), Some(note))
}

fn step_triangle_index(index: u32) -> u64 {
    u64::from(index) + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn triangle_index_widens_before_one_based_conversion() {
        assert_eq!(super::step_triangle_index(0), 1);
        assert_eq!(super::step_triangle_index(u32::MAX), 4_294_967_296);
    }
}

fn write_header(
    w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
) -> std::io::Result<()> {
    let ts = opts.timestamp.as_deref().unwrap_or("1970-01-01T00:00:00");
    writeln!(w, "ISO-10303-21;")?;
    writeln!(w, "HEADER;")?;
    writeln!(
        w,
        "FILE_DESCRIPTION(({}),'2;1');",
        string("CAD model exported by cadmpeg")
    )?;
    writeln!(
        w,
        "FILE_NAME({},{},({}),({}),{},{},{});",
        string(&opts.product_name),
        string(ts),
        string(&opts.author),
        string(&opts.organization),
        string("cadmpeg-step"),
        string(&opts.originating_system),
        string("")
    )?;
    writeln!(w, "FILE_SCHEMA(({}));", string(schema.file_schema()))?;
    writeln!(w, "ENDSEC;")?;
    Ok(())
}

#[derive(Clone, Copy)]
struct ColorSpec<'a> {
    color: cadmpeg_ir::topology::Color,
    appearance: Option<&'a Appearance>,
    hidden: bool,
}

fn equivalent_style_spec(left: ColorSpec<'_>, right: ColorSpec<'_>) -> bool {
    left.color == right.color
        && left.hidden == right.hidden
        && left
            .appearance
            .and_then(|appearance| appearance.name.as_deref())
            == right
                .appearance
                .and_then(|appearance| appearance.name.as_deref())
}

struct LoopSegment {
    coedge_id: String,
    start_vertex: String,
    end_vertex: String,
}

/// An analytic surface record in the emitted file, held as the IR carrier whose
/// values that record carries. The export census counts these, so it states
/// what the file holds and not what the document holds.
enum WrittenAnalyticSurface<'a> {
    /// Written by `geometry::surface`, which takes a sphere radius and a torus
    /// tube radius through `abs()` and reverses a negative cone's axis. A
    /// `Transformed` carrier is held here through its emitted basis.
    Carrier(&'a SolvedSurfaceGeometry),
    /// Written as `DEGENERATE_TOROIDAL_SURFACE`, which represents a tube radius
    /// larger than the major radius and takes both radii through `abs()`.
    DegenerateTorus(&'a TorusSurface),
}

#[derive(Clone, Copy)]
struct WrittenSurface {
    reference: Ref,
    chart: Option<geometry::WrittenChart>,
    /// The written record's natural normal is opposite the carrier's
    /// oriented normal.
    reversed_normal: bool,
}

mod pcurves;

/// A pcurve's parameter-space start and end.
type PcurveEnds = ([f64; 2], [f64; 2]);

/// One coedge's parameter-space use, including its own parameter interval.
#[derive(Clone, Copy)]
struct PcurveUse<'a> {
    use_: &'a cadmpeg_ir::topology::PcurveUse,
    coedge: &'a str,
    surface: &'a str,
    face: &'a str,
}

pub(crate) struct Builder<'a> {
    ir: &'a CadIr,
    schema: StepSchema,
    recovered_edges: HashSet<EdgeId>,
    model_name: &'a str,
    /// The bodies of the input that hold only the omitted cages.
    cage_bodies: Vec<cadmpeg_ir::ids::BodyId>,
    emitter: Emitter,
    losses: Vec<LossNote>,

    points: HashMap<&'a str, &'a Point>,
    bodies: HashMap<&'a str, &'a Body>,
    shells: HashMap<&'a str, &'a Shell>,
    children: ChildLists<'a>,
    faces: HashMap<&'a str, &'a Face>,
    loops: HashMap<&'a str, &'a Loop>,
    vertices: HashMap<&'a str, &'a Vertex>,
    edges: HashMap<&'a str, &'a Edge>,
    coedges: HashMap<&'a str, &'a Coedge>,
    surfaces: HashMap<&'a str, &'a Surface>,
    curves: HashMap<&'a str, &'a Curve>,
    pcurves: HashMap<&'a str, &'a Pcurve>,
    procedural_surfaces: HashMap<&'a str, &'a ProceduralSurface>,
    procedural_curves: HashMap<&'a str, &'a ProceduralCurve>,
    edge_coedges: HashMap<&'a str, Vec<PcurveUse<'a>>>,
    coedge_faces: HashMap<&'a str, (&'a str, &'a str)>,

    surface_refs: HashMap<String, WrittenSurface>,
    curve_refs: HashMap<String, Ref>,
    edge_refs: HashMap<String, Vec<Ref>>,
    edge_midpoints: HashMap<String, Ref>,
    model_index: cadmpeg_ir::index::ModelIndex<'a>,
    /// The encode's evaluation session, under the caller's limits.
    context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    edge_split_error: Option<cadmpeg_core::CodecError>,
    /// Written edge occurrence of each coedge whose edge a closed shell uses
    /// more than twice. A STEP closed shell admits two uses per edge, so each
    /// forward and reversed use pair gets its own `EDGE_CURVE`.
    coedge_edge_occurrences: HashMap<&'a str, usize>,
    /// Pcurve uses of each split edge occurrence.
    edge_occurrence_pcurves: HashMap<(&'a str, usize), Vec<PcurveUse<'a>>>,
    edge_occurrence_refs: HashMap<(&'a str, usize), Vec<Ref>>,
    split_edges: BTreeSet<&'a str>,
    vertex_refs: HashMap<String, Ref>,
    point_refs: HashMap<String, Ref>,
    pcurve_context: Option<Ref>,
    active_surfaces: BTreeSet<String>,
    pub(crate) active_curves: BTreeSet<String>,
    written_procedural_surfaces: BTreeSet<String>,
    written_procedural_curves: BTreeSet<String>,
    /// Whole-period parameter-space shift per coedge that joins its pcurve to
    /// the previous pcurve of its loop, computed once over every face.
    pcurve_period_shifts: HashMap<&'a str, [f64; 2]>,
    /// The outer bound of each face whose outer boundary is implicit,
    /// computed once over every face.
    implicit_outer_bounds: HashMap<&'a str, implicit_outer::OuterBound>,
    /// Helix constructions written as fitted B-splines because they carry no
    /// solved carrier.
    fitted_helix_curves: BTreeSet<String>,
    /// Helix surface constructions written as fitted B-spline surfaces
    /// because they carry no solved carrier.
    fitted_helix_surfaces: BTreeSet<String>,
    /// Helix constructions without a solved carrier whose B-spline fit
    /// failed, with the reason.
    failed_helix_fits: BTreeMap<String, &'static str>,
    /// Pcurves omitted because their surface is a fitted helix surface.
    fitted_surface_pcurves: BTreeSet<String>,
    /// Procedural surface constructions written as sampled B-spline
    /// carriers.
    sampled_surfaces: BTreeSet<String>,
    /// Procedural curve constructions written as sampled B-spline carriers.
    sampled_curves: BTreeSet<String>,
    /// Analytic surface records the writer put in the file, in emission order.
    written_analytic_surfaces: Vec<WrittenAnalyticSurface<'a>>,

    /// Edges skipped because they carry no attributed 3D curve, deduplicated
    /// (a shared edge is reached once per coedge) and aggregated into a single
    /// counted loss note.
    curveless_edges: BTreeSet<String>,

    /// Degenerate carriers of point edges that need no curve record: those
    /// written as `VERTEX_LOOP` vertices, and those of collapsed edges left
    /// out of a loop that has edges with extent.
    point_loop_curves: BTreeSet<String>,

    /// Points of poles that a seam ring written as a `VERTEX_LOOP` at another
    /// pole leaves without a vertex.
    point_loop_points: BTreeSet<String>,

    /// Vertex points of faces written as `CURVE_BOUNDED_SURFACE`s, which
    /// their boundary curves imply.
    boundary_points: BTreeSet<String>,

    /// Rings that are only a seam and edges collapsed at its poles, by loop.
    seam_rings: HashMap<&'a str, SeamRing<'a>>,

    /// Coedges of edges with no 3D curve whose pcurves lift to the edge's
    /// one vertex: collapsed edges a loop with extent leaves out.
    collapsed_curveless_coedges: BTreeSet<&'a str>,

    /// Faces skipped because their surface geometry is unknown (opaque), so no
    /// STEP surface exists to build an `ADVANCED_FACE` on. Deduplicated (a face
    /// is reached once per shell) and aggregated into a single counted loss.
    unknown_surface_faces: BTreeSet<String>,
    /// Surface, curve and pcurve carriers left out because a real they need
    /// is not finite.
    non_finite_carriers: BTreeSet<String>,
    /// Open edges whose ends coincide, written as one `EDGE_CURVE` because no
    /// point of their curve between the ends was found.
    unsplit_open_edges: BTreeSet<String>,
    /// Procedural constructions left out because a real the construction
    /// needs is not finite.
    non_finite_constructions: BTreeSet<String>,

    /// Individual enclosing topology relations that could not be emitted.
    topology_relation_losses: BTreeSet<String>,

    face_step_refs: HashMap<String, Ref>,
    /// First emitted exact solid or shell for each body, used by AP242 tessellation links.
    body_step_refs: HashMap<String, Ref>,
    default_product_definition_shape: Option<Ref>,
    body_shape_refs: HashMap<String, Ref>,
    /// Bodies of definitions that only split instances placed and that no
    /// written definition shows: charged once, and written nowhere.
    omitted_prototype_bodies: HashSet<cadmpeg_ir::ids::BodyId>,
    pub(crate) body_item_refs: HashMap<String, Vec<Ref>>,
    advanced_brep_items: std::collections::HashSet<Ref>,
    /// Geometric sets of bounded surfaces that stand for sheet bodies.
    surface_set_items: std::collections::HashSet<Ref>,
    body_step_item_refs: HashMap<String, Vec<Ref>>,
    product_step_refs: HashMap<String, Ref>,
    occurrence_step_refs: HashMap<String, Ref>,
    tessellation_step_refs: HashMap<String, Ref>,
    /// The shape items [`Self::build`] wrote for bodies and standalone
    /// geometry.
    model_items: Vec<Ref>,
    /// Whether the document states a product definition.
    states_structure: bool,
    /// The number of instances written before the first that states a
    /// record of the document other than its geometry and structure.
    scaffolding: usize,
    pmi_step_refs: HashMap<String, Ref>,
    written_appearance_bindings: BTreeSet<AppearanceBindingId>,
    conflicted_appearance_bindings: BTreeSet<AppearanceBindingId>,
    appearance_binding_target_conflicts: BTreeMap<(String, String), BTreeSet<AppearanceBindingId>>,
    hidden_appearance_items: Vec<Ref>,
    hidden_presentation_layer_items: Vec<Ref>,
    unstyled_colors: usize,
    unwritten_geometry_carriers: BTreeSet<String>,
    unwritten_pcurve_carriers: BTreeSet<String>,
    missing_parent_products: BTreeSet<String>,
    empty_regions: BTreeSet<String>,
    empty_wire_regions: BTreeSet<String>,
    missing_wire_shells: BTreeSet<(String, String)>,
    hidden_bodies_without_items: BTreeSet<String>,
    hidden_presentation_layers_without_items: BTreeSet<String>,
    dangling_appearance_bindings: BTreeSet<(AppearanceBindingId, String)>,
    colorless_appearance_bindings: BTreeSet<(AppearanceBindingId, String)>,
    written_pmi: usize,
    assumed_dimension_kinds: usize,
    length_unit: Option<Ref>,
    angle_unit: Option<Ref>,
    ratio_unit: Option<Ref>,
    geometry_emission_depth: usize,
    construction_supports: BTreeSet<String>,
    approximations: approximation::Approximator<'a>,
}

/// STEP names for entities that carry an id and an optional source name.
///
/// A source name is kept as written. An unnamed entity takes the key of its
/// identity (`part-0` from `...#part-0`) when no other entry uses that text as a
/// name or key, and an empty name otherwise. Every fallback name therefore
/// identifies exactly one entity, or is absent.
fn distinct_names<'n>(entries: &[(&'n str, Option<&'n str>)]) -> Vec<&'n str> {
    fn key(id: &str) -> &str {
        id.split_once('#').map_or(id, |(_, key)| key)
    }
    let mut uses = HashMap::<&str, usize>::new();
    for &(id, name) in entries {
        *uses.entry(name.unwrap_or_else(|| key(id))).or_default() += 1;
    }
    entries
        .iter()
        .map(|&(id, name)| {
            name.unwrap_or_else(|| {
                let key = key(id);
                if uses.get(key) == Some(&1) {
                    key
                } else {
                    ""
                }
            })
        })
        .collect()
}

impl<'a> Builder<'a> {
    pub(crate) fn new(
        ir: &'a CadIr,
        schema: StepSchema,
        recovered_edges: HashSet<EdgeId>,
        context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let construction_supports = ownership::construction_supports(ir, context)?;
        let loop_faces = ir
            .geometry
            .faces
            .iter()
            .flat_map(|face| {
                face.loops
                    .stated()
                    .map(move |loop_id| (loop_id.as_str(), face))
            })
            .collect::<HashMap<_, _>>();
        let coedge_faces: HashMap<&str, (&str, &str)> =
            ir.geometry
                .loops
                .iter()
                .filter_map(|loop_| loop_faces.get(loop_.id.as_str()).map(|face| (loop_, *face)))
                .flat_map(|(loop_, face)| {
                    loop_.coedges().iter().map(move |coedge| {
                        (coedge.as_str(), (face.surface.as_str(), face.id.as_str()))
                    })
                })
                .collect();
        let mut edge_coedges = HashMap::<&str, Vec<PcurveUse<'_>>>::new();
        for coedge in &ir.geometry.coedges {
            let Some((surface, face)) = coedge_faces.get(coedge.id.as_str()) else {
                continue;
            };
            for pcurve in &coedge.pcurves {
                edge_coedges
                    .entry(coedge.edge.as_str())
                    .or_default()
                    .push(PcurveUse {
                        use_: pcurve,
                        coedge: coedge.id.as_str(),
                        surface,
                        face,
                    });
            }
        }
        let mut builder = Builder {
            approximations: approximation::Approximator::new(ir, context),
            ir,
            schema,
            recovered_edges,
            model_name: "cadmpeg_model",
            cage_bodies: Vec::new(),
            emitter: Emitter::for_schema(schema),
            losses: Vec::new(),
            points: ir
                .geometry
                .points
                .iter()
                .map(|p| (p.id.as_str(), p))
                .collect(),
            bodies: ir
                .geometry
                .bodies
                .iter()
                .map(|body| (body.id.as_str(), body))
                .collect(),
            shells: ir
                .geometry
                .shells
                .iter()
                .map(|shell| (shell.id.as_str(), shell))
                .collect(),
            children: ir.geometry.child_lists(),
            faces: ir
                .geometry
                .faces
                .iter()
                .map(|face| (face.id.as_str(), face))
                .collect(),
            loops: ir
                .geometry
                .loops
                .iter()
                .map(|loop_| (loop_.id.as_str(), loop_))
                .collect(),
            vertices: ir
                .geometry
                .vertices
                .iter()
                .map(|v| (v.id.as_str(), v))
                .collect(),
            edges: ir
                .geometry
                .edges
                .iter()
                .map(|e| (e.id.as_str(), e))
                .collect(),
            coedges: ir
                .geometry
                .coedges
                .iter()
                .map(|c| (c.id.as_str(), c))
                .collect(),
            surfaces: ir
                .geometry
                .surfaces
                .iter()
                .map(|s| (s.id.as_str(), s))
                .collect(),
            curves: ir
                .geometry
                .curves
                .iter()
                .map(|c| (c.id.as_str(), c))
                .collect(),
            pcurves: ir
                .geometry
                .pcurves
                .iter()
                .map(|p| (p.id.as_str(), p))
                .collect(),
            procedural_surfaces: ir
                .geometry
                .procedural_surfaces
                .iter()
                .filter_map(|surface| {
                    Some((
                        ir.geometry.procedural_surface_owner(&surface.id)?.as_str(),
                        surface,
                    ))
                })
                .collect(),
            procedural_curves: ir
                .geometry
                .procedural_curves
                .iter()
                .filter_map(|curve| {
                    Some((
                        ir.geometry.procedural_curve_owner(&curve.id)?.as_str(),
                        curve,
                    ))
                })
                .collect(),
            edge_coedges,
            coedge_faces,
            surface_refs: HashMap::new(),
            curve_refs: HashMap::new(),
            edge_refs: HashMap::new(),
            edge_midpoints: HashMap::new(),
            model_index: cadmpeg_ir::index::ModelIndex::new_model_only(ir),
            context,
            edge_split_error: None,
            coedge_edge_occurrences: HashMap::new(),
            edge_occurrence_pcurves: HashMap::new(),
            edge_occurrence_refs: HashMap::new(),
            split_edges: BTreeSet::new(),
            vertex_refs: HashMap::new(),
            point_refs: HashMap::new(),
            pcurve_context: None,
            active_surfaces: BTreeSet::new(),
            active_curves: BTreeSet::new(),
            written_procedural_surfaces: BTreeSet::new(),
            written_procedural_curves: BTreeSet::new(),
            pcurve_period_shifts: HashMap::new(),
            implicit_outer_bounds: HashMap::new(),
            fitted_helix_curves: BTreeSet::new(),
            fitted_helix_surfaces: BTreeSet::new(),
            failed_helix_fits: BTreeMap::new(),
            fitted_surface_pcurves: BTreeSet::new(),
            sampled_surfaces: BTreeSet::new(),
            sampled_curves: BTreeSet::new(),
            written_analytic_surfaces: Vec::new(),
            curveless_edges: BTreeSet::new(),
            point_loop_curves: BTreeSet::new(),
            point_loop_points: BTreeSet::new(),
            boundary_points: BTreeSet::new(),
            collapsed_curveless_coedges: BTreeSet::new(),
            seam_rings: HashMap::new(),
            unknown_surface_faces: BTreeSet::new(),
            non_finite_carriers: BTreeSet::new(),
            unsplit_open_edges: BTreeSet::new(),
            non_finite_constructions: BTreeSet::new(),
            topology_relation_losses: BTreeSet::new(),
            face_step_refs: HashMap::new(),
            body_step_refs: HashMap::new(),
            default_product_definition_shape: None,
            body_shape_refs: HashMap::new(),
            omitted_prototype_bodies: HashSet::new(),
            body_item_refs: HashMap::new(),
            advanced_brep_items: std::collections::HashSet::new(),
            surface_set_items: std::collections::HashSet::new(),
            body_step_item_refs: HashMap::new(),
            product_step_refs: HashMap::new(),
            occurrence_step_refs: HashMap::new(),
            tessellation_step_refs: HashMap::new(),
            model_items: Vec::new(),
            states_structure: false,
            scaffolding: 0,
            pmi_step_refs: HashMap::new(),
            written_appearance_bindings: BTreeSet::new(),
            conflicted_appearance_bindings: BTreeSet::new(),
            appearance_binding_target_conflicts: BTreeMap::new(),
            hidden_appearance_items: Vec::new(),
            hidden_presentation_layer_items: Vec::new(),
            unstyled_colors: 0,
            unwritten_geometry_carriers: BTreeSet::new(),
            unwritten_pcurve_carriers: BTreeSet::new(),
            missing_parent_products: BTreeSet::new(),
            empty_regions: BTreeSet::new(),
            empty_wire_regions: BTreeSet::new(),
            missing_wire_shells: BTreeSet::new(),
            hidden_bodies_without_items: BTreeSet::new(),
            hidden_presentation_layers_without_items: BTreeSet::new(),
            dangling_appearance_bindings: BTreeSet::new(),
            colorless_appearance_bindings: BTreeSet::new(),
            written_pmi: 0,
            assumed_dimension_kinds: 0,
            length_unit: None,
            angle_unit: None,
            ratio_unit: None,
            geometry_emission_depth: 0,
            construction_supports,
        };
        builder.pcurve_period_shifts = builder.loop_pcurve_period_shifts()?;
        builder.implicit_outer_bounds = builder.implicit_outer_bounds()?;
        builder.seam_rings = builder.seam_rings()?;
        builder.collapsed_curveless_coedges = builder.collapsed_curveless_coedges()?;
        Ok(builder)
    }

    fn loss(&mut self, code: StepLossCode, message: String) {
        self.losses.push(code.note(message));
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        if self.topology_relation_losses.insert(identity) {
            self.loss(code, message);
        }
    }

    pub(crate) fn build(&mut self) {
        self.losses
            .extend(cadmpeg_ir::codec::write::partial_topology_omitted(
                "STEP",
                &self.ir.geometry,
                "it is written as a shell-based surface model of its stated shells",
            ));
        let surface_regions = self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| matches!(body.kind, BodyKind::Solid | BodyKind::Sheet))
            .flat_map(|body| self.children.stated_body_regions(&body.id))
            .map(|region| &region.id)
            .collect::<BTreeSet<_>>();
        let mut wire_edges = BTreeSet::new();
        let mut free_vertices = BTreeSet::new();
        for shell in &self.ir.geometry.shells {
            if surface_regions.contains(&shell.region) {
                wire_edges.extend(shell.wire_edges());
                free_vertices.extend(shell.free_vertices());
            }
        }
        if !wire_edges.is_empty() || !free_vertices.is_empty() {
            self.loss(StepLossCode::SurfaceShellWireTopologyOmitted, format!(
                "{} wire edge record(s) and {} free vertex record(s) are not retained in their solid or sheet shells",
                wire_edges.len(), free_vertices.len()
            ));
        }
        let context = self.emit_context();

        self.omitted_prototype_bodies = instances::lower(self.ir)
            .omitted
            .into_iter()
            .flat_map(|(_, bodies)| bodies)
            .collect();
        let mut emitted_items = self.emit_shape_items(context);
        let standalone_items = self.emit_standalone_geometry();
        emitted_items.extend(standalone_items.iter().copied());
        self.model_items.clone_from(&emitted_items);
        self.states_structure =
            cadmpeg_ir::products::stated_definitions(&self.ir.model.product_definitions)
                .next()
                .is_some();
        if self.states_structure {
            self.emit_product_graph(context);
            if !standalone_items.is_empty() {
                self.emit_shape_representation(
                    "standalone geometry",
                    standalone_items,
                    Vec::new(),
                    context,
                );
            }
        } else {
            let origin = geometry::placement(
                &mut self.emitter,
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::units::UnitVector3::Z_AXIS,
                cadmpeg_ir::units::UnitVector3::X_AXIS,
            );
            let product_def_shape = self.emit_product_structure();
            self.default_product_definition_shape = Some(product_def_shape);
            let representation =
                self.emit_shape_representation("", emitted_items, vec![origin], context);
            self.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{product_def_shape},{representation}"),
            );
        }

        // Every instance emitted from here on writes a record of the
        // document. Before it, a document that states no structure has only
        // the writer's context and default product structure in the file.
        self.scaffolding = self.emitter.instance_count();

        self.emit_visibility();
        self.emit_tessellations(context);
        self.emit_presentation(context);
        self.emit_appearance_visibility();
        self.emit_pmi(context);
        self.emit_layers();
        self.emit_layer_visibility();
    }

    /// Charges what the section [`Self::build`] wrote leaves out of the
    /// document, after [`Self::drop_non_finite`]: a file whose records of
    /// the document were all left out, at any stage, is empty.
    fn note_written(&mut self) {
        let holds_geometry = self
            .model_items
            .iter()
            .chain(self.tessellation_step_refs.values())
            .any(|item| self.emitter.holds(*item));
        if !holds_geometry {
            if !self.ir.geometry.bodies.is_empty() {
                self.loss(
                    StepLossCode::NoExportableSolids,
                    "no body geometry could be placed in a STEP representation".to_string(),
                );
            }
            if self.states_structure || self.emitter.holds_after(self.scaffolding) {
                self.loss(
                    StepLossCode::NoGeometryWritten,
                    "no geometry was written to a STEP representation".to_string(),
                );
            } else {
                self.losses.push(cadmpeg_ir::codec::write::output_empty(
                    "the written STEP file holds no record of the document: it states no \
                     geometry, tessellation, product structure, presentation, PMI, or layer \
                     this writer encodes",
                ));
            }
        }
        self.note_unrepresented();
    }

    fn emit_presentation(&mut self, context: Ref) {
        enum StyleKind {
            Surface,
            Curve,
            Point,
        }

        let ir = self.ir;
        let appearances: HashMap<&str, &Appearance> = ir
            .model
            .appearances
            .iter()
            .map(|appearance| (appearance.id.as_str(), appearance))
            .collect();
        let hidden_binding_ids = ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.visible == Some(false))
            .map(|binding| binding.id.as_str())
            .collect::<BTreeSet<_>>();
        let mut body_candidates: HashMap<&str, Vec<(ColorSpec<'_>, &AppearanceBindingId)>> =
            HashMap::new();
        let mut face_candidates: HashMap<&str, Vec<(ColorSpec<'_>, &AppearanceBindingId)>> =
            HashMap::new();
        let mut dangling_appearance_bindings = BTreeSet::new();
        let mut colorless_appearance_bindings = BTreeSet::new();
        for binding in &ir.model.appearance_bindings {
            let Some(appearance) = appearances.get(binding.appearance.as_str()).copied() else {
                dangling_appearance_bindings
                    .insert((binding.id.clone(), binding.appearance.as_str().to_owned()));
                continue;
            };
            let Some(color) = appearance.base_color else {
                colorless_appearance_bindings
                    .insert((binding.id.clone(), binding.appearance.as_str().to_owned()));
                continue;
            };
            let spec = ColorSpec {
                color,
                appearance: Some(appearance),
                hidden: hidden_binding_ids.contains(binding.id.as_str()),
            };
            match &binding.target.entity {
                AppearanceTarget::Body(id) => {
                    body_candidates
                        .entry(id.as_str())
                        .or_default()
                        .push((spec, &binding.id));
                }
                AppearanceTarget::Face(id) => {
                    face_candidates
                        .entry(id.as_str())
                        .or_default()
                        .push((spec, &binding.id));
                }
                AppearanceTarget::Surface(_)
                | AppearanceTarget::Curve(_)
                | AppearanceTarget::Point(_)
                | AppearanceTarget::Edge(_)
                | AppearanceTarget::Vertex(_)
                | AppearanceTarget::Tessellation(_)
                | AppearanceTarget::TriangleGroup { .. }
                | AppearanceTarget::Occurrence(_)
                | AppearanceTarget::Definition(_)
                | AppearanceTarget::Record { .. }
                | AppearanceTarget::Unresolved => {}
            }
        }
        self.dangling_appearance_bindings
            .extend(dangling_appearance_bindings);
        self.colorless_appearance_bindings
            .extend(colorless_appearance_bindings);

        let mut body_colors: HashMap<&str, ColorSpec<'_>> = HashMap::new();
        let mut face_colors: HashMap<&str, ColorSpec<'_>> = HashMap::new();
        let mut conflicting_body_targets = BTreeSet::new();
        let mut conflicting_face_targets = BTreeSet::new();
        let mut conflicted_binding_ids = BTreeSet::new();
        let mut target_conflicts = BTreeMap::new();
        for (&target, candidates) in &body_candidates {
            let Some((first, _)) = candidates.first().copied() else {
                continue;
            };
            if candidates
                .iter()
                .copied()
                .any(|(candidate, _)| !equivalent_style_spec(first, candidate))
            {
                conflicting_body_targets.insert(target.to_string());
                let ids = candidates
                    .iter()
                    .map(|(_, id)| (*id).clone())
                    .collect::<BTreeSet<_>>();
                conflicted_binding_ids.extend(ids.iter().cloned());
                target_conflicts.insert(("body".into(), target.into()), ids);
            } else {
                body_colors.insert(target, first);
            }
        }
        for (&target, candidates) in &face_candidates {
            let Some((first, _)) = candidates.first().copied() else {
                continue;
            };
            if candidates
                .iter()
                .copied()
                .any(|(candidate, _)| !equivalent_style_spec(first, candidate))
            {
                conflicting_face_targets.insert(target.to_string());
                let ids = candidates
                    .iter()
                    .map(|(_, id)| (*id).clone())
                    .collect::<BTreeSet<_>>();
                conflicted_binding_ids.extend(ids.iter().cloned());
                target_conflicts.insert(("face".into(), target.into()), ids);
            } else {
                face_colors.insert(target, first);
            }
        }
        self.conflicted_appearance_bindings
            .extend(conflicted_binding_ids);
        self.appearance_binding_target_conflicts
            .extend(target_conflicts);
        for body in &ir.geometry.bodies {
            if !conflicting_body_targets.contains(body.id.as_str()) {
                if let Some(color) = body.color {
                    body_colors.entry(body.id.as_str()).or_insert(ColorSpec {
                        color,
                        appearance: None,
                        hidden: false,
                    });
                }
            }
        }
        for face in &ir.geometry.faces {
            if !conflicting_face_targets.contains(face.id.as_str()) {
                if let Some(color) = face.color {
                    face_colors.entry(face.id.as_str()).or_insert(ColorSpec {
                        color,
                        appearance: None,
                        hidden: false,
                    });
                }
            }
        }

        let mut face_body: HashMap<&str, &str> = HashMap::new();
        for region in &ir.geometry.regions {
            let body = region.body.as_str();
            for shell_id in region.stated_shells() {
                let Some(shell) = self.shells.get(shell_id.as_str()).copied() else {
                    continue;
                };
                for face in self.children.stated_shell_faces(&shell.id) {
                    face_body.insert(face.id.as_str(), body);
                }
            }
        }

        // Face-level STYLED_ITEM only: OCCT/VTK viewers read colors from
        // ADVANCED_FACE and ignore MANIFOLD_SOLID_BREP. Bodies with no face use
        // the shape carrier for whole-body color.
        let mut style_refs: HashMap<String, Ref> = HashMap::new();
        let mut styled = Vec::new();
        let mut faces: Vec<(String, Ref)> = self
            .face_step_refs
            .iter()
            .map(|(id, r)| (id.clone(), *r))
            .collect();
        faces.sort_by(|a, b| a.0.cmp(&b.0));
        let mut styled_bodies: BTreeSet<&str> = BTreeSet::new();
        for (face_id, face) in &faces {
            if conflicting_face_targets.contains(face_id) {
                continue;
            }
            let own = face_colors.get(face_id.as_str()).copied();
            let body = face_body.get(face_id.as_str()).copied();
            let inherited = body.and_then(|b| body_colors.get(b).copied());
            let Some(spec) = own.or(inherited) else {
                continue;
            };
            // The body color is only counted as represented when a face without
            // its own override receives it.
            if own.is_none() {
                if let Some(b) = body {
                    styled_bodies.insert(b);
                }
            }
            if own.is_some() {
                if let Some(binding_ids) = face_candidates.get(face_id.as_str()) {
                    self.written_appearance_bindings
                        .extend(binding_ids.iter().map(|(_, id)| (*id).clone()));
                }
            } else if let Some(body_id) = body {
                if let Some(binding_ids) = body_candidates.get(body_id) {
                    self.written_appearance_bindings
                        .extend(binding_ids.iter().map(|(_, id)| (*id).clone()));
                }
            }
            let name = spec
                .appearance
                .and_then(|appearance| appearance.name.as_deref())
                .unwrap_or("");
            let style = self.surface_style(spec.color, name, &mut style_refs);
            styled.push(self.emit_styled_item(style, *face, spec.hidden));
        }
        let mut direct_unstyled = BTreeSet::new();
        for binding in &ir.model.appearance_bindings {
            if self.written_appearance_bindings.contains(&binding.id)
                || self.conflicted_appearance_bindings.contains(&binding.id)
            {
                continue;
            }
            let Some(appearance) = appearances.get(binding.appearance.as_str()).copied() else {
                continue;
            };
            let Some(color) = appearance.base_color else {
                continue;
            };
            let (target, style_kind) = match &binding.target.entity {
                AppearanceTarget::Face(id) => (
                    self.face_step_refs.get(id.as_str()).copied(),
                    StyleKind::Surface,
                ),
                AppearanceTarget::Surface(id) => (
                    self.surface_refs
                        .get(id.as_str())
                        .map(|surface| surface.reference),
                    StyleKind::Surface,
                ),
                AppearanceTarget::Curve(id) => {
                    (self.curve_refs.get(id.as_str()).copied(), StyleKind::Curve)
                }
                AppearanceTarget::Edge(id) => (
                    self.edge_refs
                        .get(id.as_str())
                        .and_then(|edges| edges.first())
                        .copied(),
                    StyleKind::Curve,
                ),
                AppearanceTarget::Point(id) => {
                    (self.point_refs.get(id.as_str()).copied(), StyleKind::Point)
                }
                AppearanceTarget::Vertex(id) => {
                    (self.vertex_refs.get(id.as_str()).copied(), StyleKind::Point)
                }
                AppearanceTarget::Tessellation(id) => (
                    self.tessellation_step_refs.get(id.as_str()).copied(),
                    StyleKind::Surface,
                ),
                AppearanceTarget::Body(_)
                | AppearanceTarget::TriangleGroup { .. }
                | AppearanceTarget::Occurrence(_)
                | AppearanceTarget::Definition(_)
                | AppearanceTarget::Record { .. }
                | AppearanceTarget::Unresolved => continue,
            };
            let Some(target) = target else {
                let target_id = match &binding.target.entity {
                    AppearanceTarget::Face(id) => id.as_str().to_owned(),
                    AppearanceTarget::Surface(id) => id.as_str().to_owned(),
                    AppearanceTarget::Curve(id) => id.as_str().to_owned(),
                    AppearanceTarget::Edge(id) => id.as_str().to_owned(),
                    AppearanceTarget::Point(id) => id.as_str().to_owned(),
                    AppearanceTarget::Vertex(id) => id.as_str().to_owned(),
                    AppearanceTarget::Tessellation(id) => id.as_str().to_owned(),
                    AppearanceTarget::Body(_)
                    | AppearanceTarget::TriangleGroup { .. }
                    | AppearanceTarget::Occurrence(_)
                    | AppearanceTarget::Definition(_)
                    | AppearanceTarget::Record { .. }
                    | AppearanceTarget::Unresolved => continue,
                };
                direct_unstyled.insert(target_id);
                continue;
            };
            let name = appearance.name.as_deref().unwrap_or("");
            let style = match style_kind {
                StyleKind::Surface => self.surface_style(color, name, &mut style_refs),
                StyleKind::Curve => self.curve_style(color, name, &mut style_refs),
                StyleKind::Point => self.point_style(color, name, &mut style_refs),
            };
            self.written_appearance_bindings.insert(binding.id.clone());
            let targets = match &binding.target.entity {
                AppearanceTarget::Edge(id) => {
                    self.edge_refs.get(id.as_str()).cloned().unwrap_or_default()
                }
                _ => vec![target],
            };
            for target in targets {
                styled.push(self.emit_styled_item(
                    style,
                    target,
                    hidden_binding_ids.contains(binding.id.as_str()),
                ));
            }
        }
        for body in &ir.geometry.bodies {
            let body_id = body.id.as_str();
            let Some(spec) = body_colors.get(body_id) else {
                continue;
            };
            if styled_bodies.contains(body_id) {
                continue;
            }
            let mut targets = self
                .body_item_refs
                .get(body_id)
                .cloned()
                .unwrap_or_default();
            if targets.is_empty() {
                targets.extend(self.body_shape_refs.get(body_id).copied());
            }
            if targets.is_empty() {
                continue;
            }
            if let Some(binding_ids) = body_candidates.get(body_id) {
                self.written_appearance_bindings
                    .extend(binding_ids.iter().map(|(_, id)| (*id).clone()));
            }
            let name = spec
                .appearance
                .and_then(|appearance| appearance.name.as_deref())
                .unwrap_or("");
            let style = if body.kind == BodyKind::Wire {
                if spec.appearance.is_none() && spec.color.a() < 1.0 {
                    self.loss(
                        StepLossCode::WireBodyTransparencyOmitted,
                        format!(
                            "wire body '{body_id}' direct color transparency was omitted from STEP CURVE_STYLE"
                        ),
                    );
                }
                self.curve_style(spec.color, name, &mut style_refs)
            } else {
                self.surface_style(spec.color, name, &mut style_refs)
            };
            styled.extend(
                targets
                    .into_iter()
                    .map(|target| self.emit_styled_item(style, target, spec.hidden)),
            );
            styled_bodies.insert(body_id);
        }
        // A color is unrepresented when no emitted ADVANCED_FACE could carry it:
        // a face override whose face was skipped, or a body whose faces were all
        // skipped (hidden bodies or faces without an explicit STEP surface),
        // and no whole-body carrier was emitted.
        let emitted: BTreeSet<&str> = self.face_step_refs.keys().map(String::as_str).collect();
        let mut unstyled_targets = face_colors
            .keys()
            .filter(|id| !emitted.contains(*id))
            .map(|id| (*id).to_string())
            .collect::<BTreeSet<_>>();
        unstyled_targets.extend(
            body_colors
                .keys()
                .filter(|id| !styled_bodies.contains(*id))
                .map(|id| (*id).to_string()),
        );
        unstyled_targets.extend(direct_unstyled);
        self.unstyled_colors = unstyled_targets.len();
        if styled.is_empty() {
            return;
        }
        self.emitter.emit(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
            &format!("'',{},{context}", refs(&styled)),
        );
    }

    fn emit_styled_item(&mut self, style: Ref, target: Ref, hidden: bool) -> Ref {
        let item = self
            .emitter
            .emit("STYLED_ITEM", &format!("'color',({style}),{target}"));
        if hidden {
            self.hidden_appearance_items.push(item);
        }
        item
    }

    fn surface_style(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &str,
        cache: &mut HashMap<String, Ref>,
    ) -> Ref {
        let rgb = format!(
            "{},{},{}",
            Emitter::real(color.r()),
            Emitter::real(color.g()),
            Emitter::real(color.b())
        );
        let key = format!("surface:{name}:{rgb}:{}", color.a().to_bits());
        if let Some(style) = cache.get(&key) {
            return *style;
        }
        let colour = self
            .emitter
            .emit("COLOUR_RGB", &format!("{},{rgb}", string(name)));
        let fill_colour = self
            .emitter
            .emit("FILL_AREA_STYLE_COLOUR", &format!("'',{colour}"));
        let fill = self
            .emitter
            .emit("FILL_AREA_STYLE", &format!("'',({fill_colour})"));
        let style_fill = self
            .emitter
            .emit("SURFACE_STYLE_FILL_AREA", &fill.to_string());
        let mut styles = vec![style_fill];
        if color.a() < 1.0 {
            let transparency = self
                .emitter
                .emit("SURFACE_STYLE_TRANSPARENT", &Emitter::real(1.0 - color.a()));
            let rendering = self.emitter.emit(
                "SURFACE_STYLE_RENDERING_WITH_PROPERTIES",
                &format!(".CONSTANT_SHADING.,{colour},{}", refs(&[transparency])),
            );
            styles.push(rendering);
        }
        let side = self
            .emitter
            .emit("SURFACE_SIDE_STYLE", &format!("'',{}", refs(&styles)));
        let usage = self
            .emitter
            .emit("SURFACE_STYLE_USAGE", &format!(".BOTH.,{side}"));
        let assignment = self
            .emitter
            .emit("PRESENTATION_STYLE_ASSIGNMENT", &format!("({usage})"));
        cache.insert(key, assignment);
        assignment
    }

    fn curve_style(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &str,
        cache: &mut HashMap<String, Ref>,
    ) -> Ref {
        let rgb = format!(
            "{},{},{}",
            Emitter::real(color.r()),
            Emitter::real(color.g()),
            Emitter::real(color.b())
        );
        let key = format!("curve:{name}:{rgb}");
        if let Some(style) = cache.get(&key) {
            return *style;
        }
        let colour = self
            .emitter
            .emit("COLOUR_RGB", &format!("{},{rgb}", string(name)));
        let font = self
            .emitter
            .emit("DRAUGHTING_PRE_DEFINED_CURVE_FONT", &string("continuous"));
        let curve = self.emitter.emit(
            "CURVE_STYLE",
            &format!("'',{font},POSITIVE_LENGTH_MEASURE(0.1),{colour}"),
        );
        let assignment = self
            .emitter
            .emit("PRESENTATION_STYLE_ASSIGNMENT", &format!("({curve})"));
        cache.insert(key, assignment);
        assignment
    }

    fn point_style(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &str,
        cache: &mut HashMap<String, Ref>,
    ) -> Ref {
        let rgb = format!(
            "{},{},{}",
            Emitter::real(color.r()),
            Emitter::real(color.g()),
            Emitter::real(color.b())
        );
        let key = format!("point:{name}:{rgb}");
        if let Some(style) = cache.get(&key) {
            return *style;
        }
        let colour = self
            .emitter
            .emit("COLOUR_RGB", &format!("{},{rgb}", string(name)));
        let point = self.emitter.emit(
            "POINT_STYLE",
            &format!("'',.DOT.,POSITIVE_LENGTH_MEASURE(1.),{colour}"),
        );
        let assignment = self
            .emitter
            .emit("PRESENTATION_STYLE_ASSIGNMENT", &format!("({point})"));
        cache.insert(key, assignment);
        assignment
    }

    fn emit_layers(&mut self) {
        let hidden: HashSet<LayerId> =
            cadmpeg_ir::presentation::hidden_layers(&self.ir.model.presentation_layers)
                .into_iter()
                .cloned()
                .collect();
        for layer in self.ir.model.presentation_layers.clone() {
            let layer_hidden = hidden.contains(&layer.id);
            if layer.parent.is_some() {
                self.loss(
                    StepLossCode::LayerHierarchyFlattened,
                    format!(
                        "layer '{}' is a sublayer; STEP holds no layer hierarchy, so it is \
                         written as a top-level layer, hidden where a layer above it is hidden",
                        layer.name
                    ),
                );
            }
            let mut assigned = Vec::new();
            let mut unsupported = 0usize;
            for item in layer.items {
                let references = match &item.entity {
                    PresentationItem::Body { body } => self
                        .body_item_refs
                        .get(body.as_str())
                        .cloned()
                        .filter(|references| !references.is_empty())
                        .or_else(|| {
                            self.body_shape_refs
                                .get(body.as_str())
                                .copied()
                                .map(|reference| vec![reference])
                        })
                        .unwrap_or_default(),
                    PresentationItem::Face { face } => self
                        .face_step_refs
                        .get(face.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Edge { edge } => self
                        .edge_refs
                        .get(edge.as_str())
                        .cloned()
                        .unwrap_or_default(),
                    PresentationItem::Vertex { vertex } => self
                        .vertex_refs
                        .get(vertex.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Curve { curve } => self
                        .curve_refs
                        .get(curve.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Surface { surface } => self
                        .surface_refs
                        .get(surface.as_str())
                        .map(|surface| surface.reference)
                        .into_iter()
                        .collect(),
                    PresentationItem::Product { product } => self
                        .product_step_refs
                        .get(product.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Occurrence { occurrence } => self
                        .occurrence_step_refs
                        .get(occurrence.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Pmi { annotation } => self
                        .pmi_step_refs
                        .get(annotation.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Point { point } => self
                        .point_refs
                        .get(point.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                    PresentationItem::Source { .. } | PresentationItem::PointCloud { .. } => {
                        Vec::new()
                    }
                    PresentationItem::Tessellation { tessellation } => self
                        .tessellation_step_refs
                        .get(tessellation.as_str())
                        .copied()
                        .into_iter()
                        .collect(),
                };
                if references.is_empty() {
                    unsupported += 1;
                } else {
                    assigned.extend(references);
                }
            }
            if unsupported > 0 {
                self.loss(
                    StepLossCode::LayerItemWithoutCarrier,
                    format!(
                        "layer '{}' has {unsupported} item(s) without a writable STEP carrier",
                        layer.name
                    ),
                );
            }
            if assigned.is_empty() {
                if layer_hidden {
                    self.hidden_presentation_layers_without_items
                        .insert(layer.id.as_str().to_owned());
                }
            } else {
                let assignment = self.emitter.emit(
                    "PRESENTATION_LAYER_ASSIGNMENT",
                    &format!(
                        "{},{},{}",
                        string(&layer.name),
                        string(layer.description.as_deref().unwrap_or("")),
                        refs(&assigned)
                    ),
                );
                if layer_hidden {
                    self.hidden_presentation_layer_items.push(assignment);
                }
            }
        }
    }

    fn emit_product_structure(&mut self) -> Ref {
        let name = self.model_name;

        let (application, protocol, year) = self.schema.application_protocol();
        let app_ctx = self
            .emitter
            .emit("APPLICATION_CONTEXT", &string(application));
        self.emitter.emit(
            "APPLICATION_PROTOCOL_DEFINITION",
            &format!(
                "{},{},{year},{app_ctx}",
                string("international standard"),
                string(protocol)
            ),
        );
        let prod_ctx = self.emitter.emit(
            "PRODUCT_CONTEXT",
            &format!("'',{app_ctx},{}", string("mechanical")),
        );
        let product = self.emitter.emit(
            "PRODUCT",
            &format!("{},{},'',({prod_ctx})", string(name), string(name)),
        );
        let formation = self
            .emitter
            .emit("PRODUCT_DEFINITION_FORMATION", &format!("'','',{product}"));
        let pd_ctx = self.emitter.emit(
            "PRODUCT_DEFINITION_CONTEXT",
            &format!(
                "{},{app_ctx},{}",
                string("part definition"),
                string("design")
            ),
        );
        let product_def = self.emitter.emit(
            "PRODUCT_DEFINITION",
            &format!("{},'',{formation},{pd_ctx}", string("design")),
        );
        self.emitter
            .emit("PRODUCT_DEFINITION_SHAPE", &format!("'','',{product_def}"))
    }

    fn emit_product_graph(&mut self, context: Ref) {
        let (application, protocol, year) = self.schema.application_protocol();
        let app_context = self
            .emitter
            .emit("APPLICATION_CONTEXT", &string(application));
        self.emitter.emit(
            "APPLICATION_PROTOCOL_DEFINITION",
            &format!(
                "{},{},{year},{app_context}",
                string("international standard"),
                string(protocol)
            ),
        );
        let product_context = self.emitter.emit(
            "PRODUCT_CONTEXT",
            &format!("'',{app_context},{}", string("mechanical")),
        );
        let definition_context = self.emitter.emit(
            "PRODUCT_DEFINITION_CONTEXT",
            &format!(
                "{},{app_context},{}",
                string("part definition"),
                string("design")
            ),
        );

        let ir = self.ir;
        let graph = instances::lower(ir);
        for occurrence in &graph.suppressed {
            self.loss(
                StepLossCode::OccurrenceSuppressedOmitted,
                format!("suppressed occurrence '{occurrence}' was not written to STEP"),
            );
        }
        for occurrence in &graph.occurrences {
            if occurrence.visible == Some(false) {
                self.loss(
                    StepLossCode::OccurrenceMetadataOmitted,
                    format!(
                        "visibility of occurrence '{}' was not represented in STEP",
                        occurrence.id
                    ),
                );
            }
        }
        for path in &graph.metadata {
            self.loss(
                StepLossCode::OccurrenceMetadataOmitted,
                format!("visibility of instance '{path}' was not represented in STEP"),
            );
        }
        for (_, path) in &graph.split {
            self.loss(
                StepLossCode::InstanceDefinitionSplit,
                format!("instance '{path}' was written as an occurrence of a product definition of its own"),
            );
        }
        for path in &graph.unresolved {
            self.loss(
                StepLossCode::InstancePathUnresolved,
                format!("instance path '{path}' names no occurrence of the document; its bodies and placement were not applied"),
            );
        }
        for (definition, bodies) in &graph.omitted {
            if !bodies.is_empty() && !graph.suppressed_definitions.contains(definition) {
                self.loss(
                    StepLossCode::InstancePrototypeBodiesOmitted,
                    format!(
                        "definition '{definition}' is placed only by instances that show bodies of their own; its {} body record(s) were not written in a product",
                        bodies.len()
                    ),
                );
            }
        }
        // A definition of a document that was not read has no product here.
        let (external_products, products): (Vec<_>, Vec<_>) = graph
            .definitions
            .iter()
            .map(|product| &**product)
            .partition(|product| matches!(product.storage, Storage::External(_)));
        let external_products = external_products
            .into_iter()
            .map(|product| &product.id)
            .collect::<HashSet<_>>();
        let occurrences = graph
            .occurrences
            .iter()
            .map(|occurrence| &**occurrence)
            .collect::<Vec<_>>();
        for (code, empty) in [
            (StepLossCode::OccurrenceExternalProduct, false),
            (StepLossCode::OccurrenceNoWritableProduct, true),
        ] {
            let count = occurrences
                .iter()
                .filter(|occurrence| {
                    graph
                        .definitions
                        .iter()
                        .find(|product| product.id == occurrence.prototype)
                        .is_some_and(|product| match &product.storage {
                            Storage::External(document) => {
                                (*document == cadmpeg_ir::products::ExternalDocument::default())
                                    == empty
                            }
                            _ => false,
                        })
                })
                .count();
            if count > 0 {
                let reason = if empty {
                    "have no writable product definition"
                } else {
                    "reference external product definitions and were not represented in STEP"
                };
                self.loss(code, format!("{count} occurrence(s) {reason}"));
            }
        }
        let emitted_product_definitions = products
            .iter()
            .map(|product| product.id.clone())
            .collect::<HashSet<_>>();
        let occurrence_products = occurrences
            .iter()
            .filter(|occurrence| emitted_product_definitions.contains(&occurrence.prototype))
            .map(|occurrence| (occurrence.id.clone(), occurrence.prototype.clone()))
            .collect::<HashMap<OccurrenceId, ProductDefinitionId>>();
        // Each occurrence's owning definition and its place among the
        // definition's occurrences.
        let mut owners = HashMap::<OccurrenceId, (ProductDefinitionId, usize)>::new();
        for product in &graph.definitions {
            for (position, occurrence) in product.occurrences.iter().enumerate() {
                owners
                    .entry(occurrence.clone())
                    .or_insert_with(|| (product.id.clone(), position));
            }
        }
        let mut root_products = products
            .iter()
            .filter(|product| product.is_root())
            .map(|product| &product.id)
            .collect::<BTreeSet<_>>();
        let root_product = match root_products.len() {
            1 => root_products.pop_first(),
            _ => None,
        };
        let product_names = distinct_names(
            &products
                .iter()
                .map(|product| {
                    let name = product
                        .label
                        .as_deref()
                        .or(product.source_name.as_deref())
                        .or(product.part_number.as_deref())
                        .or_else(|| (root_product == Some(&product.id)).then_some(self.model_name));
                    (product.id.as_str(), name)
                })
                .collect::<Vec<_>>(),
        );
        let occurrence_names = distinct_names(
            &occurrences
                .iter()
                .map(|occurrence| (occurrence.id.as_str(), occurrence.name.as_deref()))
                .collect::<Vec<_>>(),
        );
        let mut product_origins = HashMap::<ProductDefinitionId, Ref>::new();
        for product in &products {
            product_origins.insert(
                product.id.clone(),
                geometry::placement(
                    &mut self.emitter,
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::units::UnitVector3::Z_AXIS,
                    cadmpeg_ir::units::UnitVector3::X_AXIS,
                ),
            );
        }
        let mut representation_placements = HashMap::<ProductDefinitionId, Vec<Ref>>::new();
        let mut occurrence_placements = HashMap::<OccurrenceId, (Ref, Ref)>::new();
        for occurrence in &occurrences {
            let Some(parent_product) = owners
                .get(&occurrence.id)
                .map(|(owner, _)| owner)
                .filter(|owner| emitted_product_definitions.contains(*owner))
            else {
                continue;
            };
            let Some(child_product) = occurrence_products.get(&occurrence.id) else {
                continue;
            };
            let Some(&from) = product_origins.get(child_product) else {
                continue;
            };
            let transform = occurrence.transform.unwrap_or_default();
            let Some(frame) = transform.proper_rigid_frame() else {
                continue;
            };
            let rows = transform.rows();
            let to = geometry::placement(
                &mut self.emitter,
                cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]),
                *frame.axis(),
                *frame.reference(),
            );
            representation_placements
                .entry(parent_product.clone())
                .or_default()
                .push(to);
            occurrence_placements.insert(occurrence.id.clone(), (from, to));
        }
        let mut definitions = HashMap::<ProductDefinitionId, Ref>::new();
        let mut representations = HashMap::<ProductDefinitionId, Ref>::new();
        let mut formations = HashMap::<ProductDefinitionId, Ref>::new();
        for (&product, &name) in products.iter().zip(&product_names) {
            let product_id = product
                .part_number
                .as_deref()
                .or(product.source_name.as_deref())
                .unwrap_or(product.id.as_str());
            let description = product.description.as_deref().unwrap_or("");
            // A split instance's definition is a further definition of its
            // prototype's product.
            // When every instance of the prototype was split, the first of
            // those definitions states the product and keeps its identifier.
            let base = graph
                .shared_products
                .get(&product.id)
                .unwrap_or(&product.id);
            let (formation, definition_id) = if let Some(&formation) = formations.get(base) {
                (formation, product.id.as_str())
            } else {
                let product_ref = self.emitter.emit(
                    "PRODUCT",
                    &format!(
                        "{},{},{},({product_context})",
                        string(product_id),
                        string(name),
                        string(description)
                    ),
                );
                self.product_step_refs
                    .insert(product.id.as_str().to_owned(), product_ref);
                self.product_step_refs
                    .insert(base.as_str().to_owned(), product_ref);
                let formation = self.emitter.emit(
                    "PRODUCT_DEFINITION_FORMATION",
                    &format!("'','',{product_ref}"),
                );
                formations.insert(base.clone(), formation);
                (formation, product_id)
            };
            let definition = self.emitter.emit(
                "PRODUCT_DEFINITION",
                &format!(
                    "{},{},{formation},{definition_context}",
                    string(definition_id),
                    string(description)
                ),
            );
            let shape = self
                .emitter
                .emit("PRODUCT_DEFINITION_SHAPE", &format!("'','',{definition}"));
            self.default_product_definition_shape.get_or_insert(shape);
            let body_items = product
                .bodies
                .iter()
                .flat_map(|body| {
                    self.body_item_refs
                        .get(body.as_str())
                        .into_iter()
                        .flatten()
                        .copied()
                })
                .collect::<Vec<_>>();
            let mut placements = product_origins
                .get(&product.id)
                .copied()
                .into_iter()
                .collect::<Vec<_>>();
            if let Some(child_placements) = representation_placements.get(&product.id) {
                placements.extend(child_placements);
            }
            let representation =
                self.emit_shape_representation(name, body_items, placements, context);
            self.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{shape},{representation}"),
            );
            definitions.insert(product.id.clone(), definition);
            representations.insert(product.id.clone(), representation);
        }

        let root_representation = root_product
            .or_else(|| (occurrences.is_empty() && products.len() == 1).then(|| &products[0].id))
            .and_then(|product| representations.get(product))
            .copied();
        // An omitted prototype's bodies are charged below, not written at
        // the root.
        let owned = graph
            .definitions
            .iter()
            .flat_map(|product| product.bodies.iter().cloned())
            .chain(
                graph
                    .omitted
                    .iter()
                    .flat_map(|(_, bodies)| bodies.iter().cloned()),
            )
            .collect::<BTreeSet<_>>();
        self.emit_unclaimed_body_representation(context, root_representation, &owned);

        let mut emission_order = occurrences
            .iter()
            .zip(&occurrence_names)
            .collect::<Vec<_>>();
        emission_order.sort_by_key(|(occurrence, _)| {
            owners
                .get(&occurrence.id)
                .map_or(0, |(_, position)| *position)
        });
        for (occurrence, &occurrence_name) in emission_order {
            let Some((parent_product, _)) = owners.get(&occurrence.id) else {
                self.loss(
                    StepLossCode::OccurrenceUnresolvedParent,
                    format!("occurrence '{}' has no owning definition", occurrence.id),
                );
                continue;
            };
            if !emitted_product_definitions.contains(parent_product) {
                self.missing_parent_products
                    .insert(occurrence.id.as_str().to_owned());
                continue;
            }
            let Some(parent) = definitions
                .get(parent_product)
                .copied()
                .zip(representations.get(parent_product).copied())
            else {
                continue;
            };
            let (parent_definition, parent_representation) = parent;
            if external_products.contains(&occurrence.prototype) {
                // Charged once, by the external-product summary.
                continue;
            }
            let Some(child_product) = occurrence_products.get(&occurrence.id) else {
                self.loss(
                    StepLossCode::OccurrenceNoLocalProduct,
                    format!(
                        "occurrence '{}' has no local product definition",
                        occurrence.id
                    ),
                );
                continue;
            };
            let Some((&child_definition, &child_representation)) = definitions
                .get(child_product)
                .zip(representations.get(child_product))
            else {
                continue;
            };
            let transform = occurrence.transform.unwrap_or_default();
            if !transform.is_proper_rigid() {
                self.loss(
                    StepLossCode::OccurrencePlacementNotRigid,
                    format!("occurrence '{}' placement is not rigid", occurrence.id),
                );
                continue;
            }
            let usage = self.emitter.emit(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
                &format!(
                    "{},{},'',{parent_definition},{child_definition},$",
                    string(occurrence.id.as_str()),
                    string(occurrence_name)
                ),
            );
            self.occurrence_step_refs
                .insert(occurrence.id.as_str().to_owned(), usage);
            let usage_shape = self
                .emitter
                .emit("PRODUCT_DEFINITION_SHAPE", &format!("'','',{usage}"));
            let Some(&(from, to)) = occurrence_placements.get(&occurrence.id) else {
                continue;
            };
            let transform = self
                .emitter
                .emit("ITEM_DEFINED_TRANSFORMATION", &format!("'','',{from},{to}"));
            let relationship = self.emitter.emit_raw(
                "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
                &format!(
                    "( REPRESENTATION_RELATIONSHIP('','',{child_representation},{parent_representation}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION({transform}) SHAPE_REPRESENTATION_RELATIONSHIP() )"
                ),
            );
            self.emitter.emit(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
                &format!("{relationship},{usage_shape}"),
            );
        }
    }

    fn emit_unclaimed_body_representation(
        &mut self,
        context: Ref,
        root: Option<Ref>,
        owned: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    ) {
        let bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| !owned.contains(&body.id))
            .filter(|body| self.body_item_refs.contains_key(body.id.as_str()))
            .collect::<Vec<_>>();
        if bodies.is_empty() {
            return;
        }
        let items = bodies
            .iter()
            .flat_map(|body| &self.body_item_refs[body.id.as_str()])
            .copied()
            .collect::<Vec<_>>();
        let origin = geometry::placement(
            &mut self.emitter,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        );
        let representation = self.emit_shape_representation("", items, vec![origin], context);
        if let Some(root) = root {
            self.emitter.emit(
                "SHAPE_REPRESENTATION_RELATIONSHIP",
                &format!("'','',{root},{representation}"),
            );
        } else {
            let shape = self.emit_product_structure();
            self.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{shape},{representation}"),
            );
        }
        self.loss(
            StepLossCode::BodyWithoutProductRepresentation,
            format!(
                "{} body record(s) not assigned to a component were written in the root product in model coordinates",
                bodies.len()
            ),
        );
    }

    fn emit_context(&mut self) -> Ref {
        let len = self.emit_length_unit();
        let angle = self.emit_angle_unit();
        let solid = self.emitter.emit_raw(
            "SOLID_ANGLE_UNIT",
            "( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )",
        );
        let unc = self.emitter.emit(
            "UNCERTAINTY_MEASURE_WITH_UNIT",
            &format!(
                "LENGTH_MEASURE({}),{len},{},{}",
                Emitter::real(self.ir.tolerances.linear.get()),
                string("distance_accuracy_value"),
                string("maximum model space distance")
            ),
        );
        self.emitter.emit_raw(
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            &format!(
                "( GEOMETRIC_REPRESENTATION_CONTEXT(3) \
                 GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({unc})) \
                 GLOBAL_UNIT_ASSIGNED_CONTEXT(({len},{angle},{solid})) \
                 REPRESENTATION_CONTEXT('Context','3D') )"
            ),
        )
    }

    fn emit_length_unit(&mut self) -> Ref {
        if let Some(unit) = self.length_unit {
            return unit;
        }
        let unit = self.emitter.emit_raw(
            "LENGTH_UNIT",
            "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )",
        );
        self.length_unit = Some(unit);
        unit
    }

    fn emit_angle_unit(&mut self) -> Ref {
        if let Some(unit) = self.angle_unit {
            return unit;
        }
        let unit = self.emitter.emit_raw(
            "PLANE_ANGLE_UNIT",
            "( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )",
        );
        self.angle_unit = Some(unit);
        unit
    }

    fn emit_ratio_unit(&mut self) -> Ref {
        if let Some(unit) = self.ratio_unit {
            return unit;
        }
        let unit = self
            .emitter
            .emit_raw("RATIO_UNIT", "( NAMED_UNIT(*) RATIO_UNIT() )");
        self.ratio_unit = Some(unit);
        unit
    }

    /// Emit one shape item per region; visibility is represented separately
    /// when the target application protocol supports `INVISIBILITY`.
    fn emit_shape_items(&mut self, context: Ref) -> Vec<Ref> {
        let mut items = Vec::new();
        let ir = self.ir;
        for region in &ir.geometry.regions {
            self.emitter.write_for(Some(region.body.as_str()));
            if self.omitted_prototype_bodies.contains(&region.body) {
                continue;
            }
            // §3.4: a region that is marked, or that holds a marked shell or
            // a partial face, is written as its stated shells and never as a
            // solid.
            let complete = self.children.complete_shells(region);
            let partial = complete.is_none();
            let stated: Vec<ShellId>;
            let region_shells = match complete {
                Some(shells) => shells,
                None => {
                    stated = region.stated_shells().cloned().collect();
                    stated.as_slice()
                }
            };
            let body_kind = self
                .bodies
                .get(region.body.as_str())
                .map_or(BodyKind::General, |body| body.kind);
            let has_surface_topology = region_shells.iter().any(|shell_id| {
                self.shells
                    .get(shell_id.as_str())
                    .is_some_and(|shell| !self.children.stated_shell_faces(&shell.id).is_empty())
            });
            let has_wire_topology = region_shells.iter().any(|shell_id| {
                self.shells
                    .get(shell_id.as_str())
                    .is_some_and(|shell| !shell.members.is_empty())
            });
            let mixed_wire = body_kind == BodyKind::General && has_wire_topology;
            if body_kind == BodyKind::Wire
                || (body_kind == BodyKind::General && !has_surface_topology)
            {
                let wire_written = if let Some(item) = self.emit_wire_region(region, region_shells)
                {
                    let shape_item = self.place_body_item(&region.body, item, context);
                    items.push(shape_item);
                    self.body_shape_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(shape_item);
                    self.body_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(shape_item);
                    self.body_step_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(item);
                    self.body_step_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(item);
                    true
                } else {
                    self.empty_wire_regions
                        .insert(region.id.as_str().to_owned());
                    false
                };
                self.emit_region_fallback_geometry(
                    region,
                    region_shells,
                    context,
                    wire_written,
                    &mut items,
                );
                continue;
            }
            let closed = body_kind == BodyKind::Solid;
            if let Some(item) = (!closed && !mixed_wire)
                .then(|| self.emit_surface_set_region(region_shells))
                .flatten()
            {
                self.surface_set_items.insert(item);
                let shape_item = self.place_body_item(&region.body, item, context);
                items.push(shape_item);
                self.body_shape_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(shape_item);
                self.body_step_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(item);
                self.body_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(shape_item);
                self.body_step_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(item);
                continue;
            }
            let Some((outer_id, void_ids)) = region_shells.split_first() else {
                self.empty_regions.insert(region.id.as_str().to_owned());
                continue;
            };
            if let (true, Some(shells)) = (closed, complete) {
                self.split_non_manifold_edges(shells);
            }
            let outer = self.emit_shell(outer_id.as_str(), closed, false);
            if outer.is_none() {
                self.topology_relation_loss(
                    format!("region:{}:outer-shell:{}", region.id, outer_id),
                    StepLossCode::RegionNoWritableOuterShell,
                    format!("region {} has no writable outer shell", region.id),
                );
            }
            let mut voids = Vec::new();
            // A solid void is the base shell of an `ORIENTED_CLOSED_SHELL`
            // with orientation false, so its base faces carry the reverse of
            // the CADIR face use.
            let void_reversed = closed;
            for sid in void_ids {
                if let Some(void) = self.emit_shell(sid.as_str(), closed, void_reversed) {
                    voids.push(void);
                } else {
                    self.topology_relation_loss(
                        format!("region:{}:void-shell:{}", region.id, sid),
                        StepLossCode::RegionOmittedVoidShell,
                        format!(
                            "region {} omitted void shell {} because it has no writable faces",
                            region.id, sid
                        ),
                    );
                }
            }
            let solid = closed
                && !partial
                && outer.is_some_and(|(_, shell_closed)| shell_closed)
                && voids.len() == void_ids.len()
                && voids.iter().all(|(_, shell_closed)| *shell_closed);
            let mut shell_refs = outer.iter().map(|(shell, _)| *shell).collect::<Vec<_>>();
            shell_refs.extend(voids.iter().map(|(shell, _)| *shell));
            let Some(first_shell) = shell_refs.first().copied() else {
                self.emit_region_fallback_geometry(
                    region,
                    region_shells,
                    context,
                    false,
                    &mut items,
                );
                continue;
            };
            if closed && !solid && !partial {
                self.loss(
                    StepLossCode::RegionSolidReducedToSheet,
                    format!("region {} was written as a surface model because its solid shells are incomplete or open", region.id),
                );
            }
            let name = string(
                self.bodies
                    .get(region.body.as_str())
                    .and_then(|body| body.name.as_deref())
                    .unwrap_or(""),
            );
            let item = if !solid {
                self.emitter.emit(
                    "SHELL_BASED_SURFACE_MODEL",
                    &format!("{name},{}", refs(&shell_refs)),
                )
            } else if voids.is_empty() {
                self.emitter
                    .emit("MANIFOLD_SOLID_BREP", &format!("{name},{first_shell}"))
            } else {
                let void_refs: Vec<Ref> = voids
                    .iter()
                    .map(|(s, _)| {
                        self.emitter
                            .emit("ORIENTED_CLOSED_SHELL", &format!("'',*,{s},.F."))
                    })
                    .collect();
                self.emitter.emit(
                    "BREP_WITH_VOIDS",
                    &format!("{name},{first_shell},{}", refs(&void_refs)),
                )
            };
            if solid {
                self.advanced_brep_items.insert(item);
            }
            let shape_item = self.place_body_item(&region.body, item, context);
            items.push(shape_item);
            self.body_shape_refs
                .entry(region.body.as_str().to_owned())
                .or_insert(shape_item);
            self.body_item_refs
                .entry(region.body.as_str().to_owned())
                .or_default()
                .push(shape_item);
            self.body_step_item_refs
                .entry(region.body.as_str().to_owned())
                .or_default()
                .push(item);
            self.body_step_refs
                .entry(region.body.as_str().to_owned())
                .or_insert(if solid { item } else { first_shell });
            let mut wire_written = false;
            if mixed_wire {
                if let Some(item) = self.emit_wire_region(region, region_shells) {
                    let shape_item = self.place_body_item(&region.body, item, context);
                    items.push(shape_item);
                    self.body_shape_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(shape_item);
                    self.body_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(shape_item);
                    self.body_step_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(item);
                    self.body_step_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(item);
                    wire_written = true;
                } else {
                    self.empty_wire_regions
                        .insert(region.id.as_str().to_owned());
                }
            }
            self.emit_region_fallback_geometry(
                region,
                region_shells,
                context,
                wire_written,
                &mut items,
            );
        }
        self.emitter.write_for(None);
        items
    }

    fn emit_region_fallback_geometry(
        &mut self,
        region: &cadmpeg_ir::topology::Region,
        shells: &[ShellId],
        context: Ref,
        wire_written: bool,
        items: &mut Vec<Ref>,
    ) {
        let mut missing = BTreeSet::new();
        let mut retained = BTreeSet::new();
        let mut missing_edges = BTreeSet::new();
        let mut retained_edges = BTreeSet::new();
        for shell_id in shells {
            let Some(shell) = self.shells.get(shell_id.as_str()) else {
                continue;
            };
            missing.extend(shell.free_vertices().cloned());
            for edge_id in shell.wire_edges() {
                if let Some(edge) = self.edges.get(edge_id.as_str()) {
                    let vertices = if wire_written && self.edge_refs.contains_key(edge_id.as_str())
                    {
                        retained_edges.insert(edge_id.clone());
                        &mut retained
                    } else {
                        missing_edges.insert(edge_id.clone());
                        &mut missing
                    };
                    vertices.extend(edge.vertices().cloned());
                }
            }
            for face in self.children.stated_shell_faces(&shell.id) {
                let face_id = &face.id;
                for loop_id in face.loops.stated() {
                    let Some(lp) = self.loops.get(loop_id.as_str()) else {
                        continue;
                    };
                    let written = self.face_step_refs.contains_key(face_id.as_str())
                        && !self
                            .topology_relation_losses
                            .contains(&format!("face:{face_id}:loop:{loop_id}"));
                    let vertices = if written { &mut retained } else { &mut missing };
                    if let cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } = &lp.boundary
                    {
                        vertices.insert(vertex.clone());
                    }
                    for coedge_id in lp.coedges() {
                        if let Some(edge) = self
                            .coedges
                            .get(coedge_id.as_str())
                            .and_then(|coedge| self.edges.get(coedge.edge.as_str()))
                        {
                            if written {
                                retained_edges.insert(edge.id.clone());
                            } else {
                                missing_edges.insert(edge.id.clone());
                            }
                            vertices.extend(edge.vertices().cloned());
                        }
                    }
                }
            }
        }
        let mut edges = Vec::new();
        for edge_id in missing_edges.difference(&retained_edges) {
            let Some(edge) = self.edges.get(edge_id.as_str()).copied() else {
                continue;
            };
            if edge.curve().is_none() {
                continue;
            }
            if let Some(reference) = self.emit_edge(edge_id.as_str()) {
                retained.extend(edge.vertices().cloned());
                edges.extend(reference.into_iter().map(|reference| (reference, edge)));
            }
        }
        if !edges.is_empty() {
            self.loss(
                StepLossCode::RegionEdgesRecovered,
                format!(
                    "region {} retained {} edges as wire geometry outside their original topology",
                    region.id,
                    edges.len()
                ),
            );
            let mut components = Vec::new();
            for component in wire::connected_components(&edges) {
                components.push(
                    self.emitter
                        .emit("CONNECTED_EDGE_SET", &format!("'',{}", refs(&component))),
                );
            }
            let item = self.emitter.emit(
                "EDGE_BASED_WIREFRAME_MODEL",
                &format!("'',{}", refs(&components)),
            );
            self.push_region_recovery_item(region, context, item, items);
        }
        let mut points = Vec::new();
        let mut point_set = std::collections::HashSet::new();
        for vertex_id in missing.difference(&retained) {
            let Some(point) = self
                .vertices
                .get(vertex_id.as_str())
                .and_then(|vertex| self.points.get(vertex.point.as_str()))
                .copied()
            else {
                continue;
            };
            let reference = if let Some(reference) = self.point_refs.get(point.id.as_str()) {
                *reference
            } else {
                let reference = geometry::point(&mut self.emitter, point.position().get());
                self.point_refs
                    .insert(point.id.as_str().to_owned(), reference);
                reference
            };
            if point_set.insert(reference) {
                points.push(reference);
            }
        }
        if points.is_empty() {
            return;
        }
        self.loss(
            StepLossCode::RegionVerticesRecovered,
            format!(
                "region {} retained {} vertices as points after their topology was omitted",
                region.id,
                points.len()
            ),
        );
        let item = self
            .emitter
            .emit("GEOMETRIC_CURVE_SET", &format!("'',{}", refs(&points)));
        self.push_region_recovery_item(region, context, item, items);
    }

    fn push_region_recovery_item(
        &mut self,
        region: &cadmpeg_ir::topology::Region,
        context: Ref,
        item: Ref,
        items: &mut Vec<Ref>,
    ) {
        let shape_item = self.place_body_item(&region.body, item, context);
        items.push(shape_item);
        self.body_shape_refs
            .entry(region.body.as_str().to_owned())
            .or_insert(shape_item);
        self.body_item_refs
            .entry(region.body.as_str().to_owned())
            .or_default()
            .push(shape_item);
        self.body_step_item_refs
            .entry(region.body.as_str().to_owned())
            .or_default()
            .push(item);
    }

    /// A `GEOMETRIC_SET` of the surfaces of a region whose faces are whole
    /// bounded surfaces: forward faces with no loops on a surface with no
    /// procedural construction whose solved geometry is NURBS, or on a
    /// rectangular parameter subset. An exact NURBS can be written wider than
    /// its face, and a sub-surface is written by its solved carrier, not a
    /// trim to its ranges, so neither qualifies.
    fn emit_surface_set_region(&mut self, shells: &[ShellId]) -> Option<Ref> {
        let children = &self.children;
        let faces = shells
            .iter()
            .flat_map(|shell| children.stated_shell_faces(shell).iter().copied())
            .collect::<Vec<_>>();
        let whole_bounded = |face: &&Face| {
            face.loops.boundary().is_some_and(FaceBoundary::is_empty)
                && face.sense == Sense::Forward
                && match self.procedural_surfaces.get(face.surface.as_str()) {
                    Some(procedural) => matches!(
                        procedural.definition(),
                        ProceduralSurfaceDefinition::Subset(_)
                    ),
                    None => self
                        .surfaces
                        .get(face.surface.as_str())
                        .and_then(|surface| surface.geometry.solved())
                        .is_some_and(|geometry| {
                            matches!(geometry, SolvedSurfaceGeometry::Nurbs(_))
                        }),
                }
        };
        let curve_bounded = |face: &&Face| {
            face.sense == Sense::Forward
                && face.name.is_none()
                && !self.implicit_outer_bounds.contains_key(face.id.as_str())
                && self.bounded_by_its_boundaries(face)
                && !self.pmi_targets_topology_of(face)
        };
        if faces.is_empty()
            || !faces
                .iter()
                .all(|face| whole_bounded(face) || curve_bounded(face))
            || self.set_members_would_split_shared_topology(&faces)
        {
            return None;
        }
        let members = faces
            .iter()
            .map(|face| {
                if face.loops.boundary().is_some_and(FaceBoundary::is_empty) {
                    self.emit_surface(face.surface.as_str())
                } else {
                    self.emit_curve_bounded_member(face)
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(
            self.emitter
                .emit("GEOMETRIC_SET", &format!("'',{}", refs(&members))),
        )
    }

    /// Whether the members of a geometric set of `faces` would split
    /// topology that the faces share. A set member states its own boundaries
    /// and no edge or vertex, so the members read back with their own shells,
    /// each boundary segment with its own edge, and each boundary with one
    /// vertex per segment. So the faces qualify only when no edge is used
    /// twice, by one loop or by two, no vertex is used by two loops, no loop
    /// passes through a vertex twice, and no two faces share the curve of an
    /// edge. A closed loop reaches each vertex it passes through by two
    /// edge ends, so a vertex is used more than once by a loop when more
    /// than two of the loop's edge ends name it.
    fn set_members_would_split_shared_topology(&self, faces: &[&Face]) -> bool {
        let mut edges: HashSet<&str> = HashSet::new();
        let mut vertices: HashMap<&str, usize> = HashMap::new();
        let mut curves: HashMap<&str, usize> = HashMap::new();
        let face_loops = faces.iter().enumerate().flat_map(|(index, face)| {
            face.loops
                .stated()
                .filter_map(|id| self.loops.get(id.as_str()))
                .map(move |face_loop| (index, face_loop))
        });
        for (ordinal, (index, face_loop)) in face_loops.enumerate() {
            let mut ends: HashMap<&str, usize> = HashMap::new();
            for coedge in face_loop.coedges() {
                let Some(edge) = self
                    .coedges
                    .get(coedge.as_str())
                    .and_then(|coedge| self.edges.get(coedge.edge.as_str()))
                else {
                    continue;
                };
                if !edges.insert(edge.id.as_str()) {
                    return true;
                }
                for vertex in edge.vertices() {
                    if *vertices.entry(vertex.as_str()).or_insert(ordinal) != ordinal {
                        return true;
                    }
                    let count = ends.entry(vertex.as_str()).or_insert(0);
                    *count += 1;
                    if *count > 2 {
                        return true;
                    }
                }
                if let Some(curve) = edge.curve() {
                    if *curves.entry(curve.as_str()).or_insert(index) != index {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether `face` has a curve-bounded surface whose boundary curves
    /// pair one to one with its loops: each loop has one coedge per segment
    /// of its boundary, on that segment's curve, in the segments'
    /// order or its reverse. A coedge with a pcurve keeps the face out, as a
    /// set member writes no coedge and so no pcurve.
    fn bounded_by_its_boundaries(&self, face: &Face) -> bool {
        let Some(ProceduralSurfaceDefinition::CurveBounded { boundaries, .. }) = self
            .procedural_surfaces
            .get(face.surface.as_str())
            .map(|procedural| procedural.definition())
        else {
            return false;
        };
        let Some(face_loops) = face.loops.boundary() else {
            return false;
        };
        if face_loops.len() != boundaries.len() {
            return false;
        }
        let mut loop_curves = Vec::new();
        for loop_id in face_loops {
            let Some(face_loop) = self.loops.get(loop_id.as_str()) else {
                return false;
            };
            let mut curves = Vec::new();
            for coedge in face_loop.coedges() {
                let Some(coedge) = self.coedges.get(coedge.as_str()) else {
                    return false;
                };
                if !coedge.pcurves.is_empty() {
                    return false;
                }
                let Some(curve) = self
                    .edges
                    .get(coedge.edge.as_str())
                    .and_then(|edge| edge.curve())
                else {
                    return false;
                };
                curves.push(curve.as_str());
            }
            loop_curves.push(Some(curves));
        }
        for boundary in boundaries {
            let Some(SolvedCurveGeometry::Composite { segments, .. }) = self
                .curves
                .get(boundary.as_str())
                .and_then(|curve| curve.geometry.solved())
            else {
                return false;
            };
            let segment_curves: Vec<&str> = segments
                .iter()
                .map(|segment| segment.curve.as_str())
                .collect();
            let Some(paired) = loop_curves.iter_mut().find(|curves| {
                curves
                    .as_deref()
                    .is_some_and(|curves| runs_on_segments(curves, &segment_curves))
            }) else {
                return false;
            };
            *paired = None;
        }
        true
    }

    /// Whether a PMI annotation targets `face`, an edge of its loops, a
    /// vertex of those edges, or the point of such a vertex. A
    /// `CURVE_BOUNDED_SURFACE` member states none of them as an item that
    /// the annotation can name.
    fn pmi_targets_topology_of(&self, face: &Face) -> bool {
        let mut edges = BTreeSet::new();
        let mut vertices = BTreeSet::new();
        let mut points = BTreeSet::new();
        for coedge in face
            .loops
            .stated()
            .filter_map(|id| self.loops.get(id.as_str()))
            .flat_map(|face_loop| face_loop.coedges())
        {
            let Some(edge) = self
                .coedges
                .get(coedge.as_str())
                .and_then(|coedge| self.edges.get(coedge.edge.as_str()))
            else {
                continue;
            };
            edges.insert(edge.id.as_str());
            for vertex in edge.vertices() {
                vertices.insert(vertex.as_str());
                if let Some(vertex) = self.vertices.get(vertex.as_str()) {
                    points.insert(vertex.point.as_str());
                }
            }
        }
        self.ir.model.pmi.iter().any(|annotation| {
            let zone_targets = match &annotation.definition {
                PmiDefinition::GeometricTolerance { zones, .. } => zones
                    .iter()
                    .flat_map(|zone| &zone.projections)
                    .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            annotation
                .targets
                .iter()
                .chain(zone_targets)
                .any(|target| match &target.entity {
                    PmiTarget::Face { face: target } => target == &face.id,
                    PmiTarget::Edge { edge } => edges.contains(edge.as_str()),
                    PmiTarget::Vertex { vertex } => vertices.contains(vertex.as_str()),
                    PmiTarget::Point { point } => points.contains(point.as_str()),
                    _ => false,
                })
        })
    }

    /// A face bounded by the boundary curves of its curve-bounded surface,
    /// as a `CURVE_BOUNDED_SURFACE`. A boundary that shares a curve with the
    /// face's outer loop is its `OUTER_BOUNDARY_CURVE`.
    fn emit_curve_bounded_member(&mut self, face: &Face) -> Option<Ref> {
        let ProceduralSurfaceDefinition::CurveBounded {
            support,
            boundaries,
            implicit_outer,
            ..
        } = self
            .procedural_surfaces
            .get(face.surface.as_str())?
            .definition()
            .clone()
        else {
            return None;
        };
        let outer_curves: BTreeSet<String> = face
            .loops
            .boundary()?
            .iter()
            .filter(|id| face.loop_role(id) == LoopBoundaryRole::Outer)
            .filter_map(|id| self.loops.get(id.as_str()))
            .flat_map(|face_loop| face_loop.coedges().to_vec())
            .filter_map(|coedge| self.coedges.get(coedge.as_str()))
            .filter_map(|coedge| self.edges.get(coedge.edge.as_str()))
            .filter_map(|edge| edge.curve())
            .map(|curve| curve.as_str().to_owned())
            .collect();
        let support = self.emit_surface(support.as_str())?;
        let mut members = Vec::new();
        for boundary in &boundaries {
            let Some(SolvedCurveGeometry::Composite {
                segments,
                self_intersect,
            }) = self
                .curves
                .get(boundary.as_str())
                .and_then(|curve| curve.geometry.solved())
                .cloned()
            else {
                return None;
            };
            let outer = segments
                .iter()
                .any(|segment| outer_curves.contains(segment.curve.as_str()));
            let entity = if outer {
                "OUTER_BOUNDARY_CURVE"
            } else {
                "BOUNDARY_CURVE"
            };
            let member = self.emit_composite(entity, &segments, self_intersect)?;
            self.curve_refs.insert(boundary.as_str().to_owned(), member);
            members.push(member);
        }
        let reference = self.emitter.emit(
            "CURVE_BOUNDED_SURFACE",
            &format!(
                "'',{support},{},{}",
                refs(&members),
                if implicit_outer { ".T." } else { ".F." }
            ),
        );
        self.surface_refs.insert(
            face.surface.as_str().to_owned(),
            WrittenSurface {
                reference,
                chart: None,
                reversed_normal: false,
            },
        );
        let points: Vec<String> = face
            .loops
            .boundary()?
            .iter()
            .filter_map(|id| self.loops.get(id.as_str()))
            .flat_map(|face_loop| face_loop.coedges().to_vec())
            .filter_map(|coedge| self.coedges.get(coedge.as_str()))
            .filter_map(|coedge| self.edges.get(coedge.edge.as_str()))
            .flat_map(|edge| edge.vertices().cloned().collect::<Vec<_>>())
            .filter_map(|vertex| self.vertices.get(vertex.as_str()))
            .map(|vertex| vertex.point.as_str().to_owned())
            .collect();
        self.boundary_points.extend(points);
        Some(reference)
    }

    fn place_body_item(
        &mut self,
        body_id: &cadmpeg_ir::ids::BodyId,
        item: Ref,
        context: Ref,
    ) -> Ref {
        let transform = self
            .bodies
            .get(body_id.as_str())
            .and_then(|body| body.transform);
        let Some(transform) = transform.filter(|transform| !is_identity(&transform.rows())) else {
            return item;
        };
        let Some(frame) = transform.proper_rigid_frame() else {
            self.loss(
                StepLossCode::BodyNonRigidTransform,
                format!("body '{body_id}' carries a non-rigid transform"),
            );
            return item;
        };
        let origin = geometry::placement(
            &mut self.emitter,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        );
        let representation =
            self.emit_shape_representation("body-local", vec![item], Vec::new(), context);
        let map = self
            .emitter
            .emit("REPRESENTATION_MAP", &format!("{origin},{representation}"));
        let rows = transform.rows();
        let target = geometry::placement(
            &mut self.emitter,
            cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]),
            *frame.axis(),
            *frame.reference(),
        );
        let mapped = self.emitter.emit(
            "MAPPED_ITEM",
            &format!("'cadmpeg body placement',{map},{target}"),
        );
        if self.advanced_brep_items.contains(&item) {
            self.advanced_brep_items.insert(mapped);
        }
        // A placed set's mapped item stays in the product's plain shape
        // representation: its map already names the bounded-surface one.
        mapped
    }

    fn emit_visibility(&mut self) {
        if !self.schema.supports_visibility() {
            let hidden = self
                .ir
                .geometry
                .bodies
                .iter()
                .filter(|body| body.visible == Some(false))
                .count();
            if hidden != 0 {
                self.loss(
                    StepLossCode::HiddenBodyVisibilityUnsupported,
                    format!(
                        "{hidden} hidden body visibility assignment(s) are unsupported by \
                         {}; this write target does not emit INVISIBILITY",
                        self.schema.file_schema()
                    ),
                );
            }
            return;
        }
        let mut hidden = Vec::new();
        let mut hidden_without_items = Vec::new();
        for body in &self.ir.geometry.bodies {
            if body.visible != Some(false) {
                continue;
            }
            if let Some(references) = self.body_step_item_refs.get(body.id.as_str()) {
                if !references.is_empty() {
                    hidden.extend(references.iter().copied());
                    continue;
                }
            }
            if let Some(reference) = self.body_step_refs.get(body.id.as_str()).copied() {
                hidden.push(reference);
            } else {
                hidden_without_items.push(body.id.as_str().to_owned());
            }
        }
        self.hidden_bodies_without_items
            .extend(hidden_without_items);
        if !hidden.is_empty() {
            self.emitter.emit("INVISIBILITY", &refs(&hidden));
        }
    }

    fn emit_appearance_visibility(&mut self) {
        let hidden_bindings = self
            .ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.visible == Some(false))
            .count();
        if hidden_bindings == 0 {
            return;
        }
        if !self.schema.supports_visibility() {
            self.loss(
                StepLossCode::HiddenAppearanceVisibilityUnsupported,
                format!(
                    "{hidden_bindings} hidden appearance binding visibility assignment(s) \
                     are unsupported by {}; this write target does not emit INVISIBILITY",
                    self.schema.file_schema()
                ),
            );
            return;
        }
        if !self.hidden_appearance_items.is_empty() {
            self.emitter
                .emit("INVISIBILITY", &refs(&self.hidden_appearance_items));
        }
    }

    fn emit_layer_visibility(&mut self) {
        let hidden_layers =
            cadmpeg_ir::presentation::hidden_layers(&self.ir.model.presentation_layers).len();
        if hidden_layers == 0 {
            return;
        }
        if !self.schema.supports_visibility() {
            self.loss(
                StepLossCode::HiddenPresentationLayerVisibilityUnsupported,
                format!(
                    "{hidden_layers} hidden presentation layer visibility assignment(s) are \
                     unsupported by {}; this write target does not emit INVISIBILITY",
                    self.schema.file_schema()
                ),
            );
            return;
        }
        if !self.hidden_presentation_layer_items.is_empty() {
            self.emitter
                .emit("INVISIBILITY", &refs(&self.hidden_presentation_layer_items));
        }
    }

    fn emit_wire_region(
        &mut self,
        region: &cadmpeg_ir::topology::Region,
        region_shells: &[ShellId],
    ) -> Option<Ref> {
        let mut shells = Vec::new();
        for shell_id in region_shells {
            if let Some(shell) = self.shells.get(shell_id.as_str()).copied().cloned() {
                shells.push(shell);
            } else {
                self.missing_wire_shells
                    .insert((region.id.as_str().to_owned(), shell_id.as_str().to_owned()));
            }
        }
        let mut connected_sets = Vec::new();
        for shell in shells {
            if shell.free_vertices().next().is_some() {
                self.loss(
                    StepLossCode::WireShellFreeVertices,
                    format!(
                        "wire shell '{}' has {} free vertex/vertices without an edge-based STEP carrier",
                        shell.id,
                        shell.free_vertices().count()
                    ),
                );
            }
            let edges = shell
                .wire_edges()
                .flat_map(|id| {
                    let emitted = self.emit_edge(id.as_str()).unwrap_or_default();
                    let edge = self.edges.get(id.as_str()).copied();
                    emitted
                        .into_iter()
                        .filter_map(move |reference| edge.map(|edge| (reference, edge)))
                })
                .collect::<Vec<_>>();
            for component in wire::connected_components(&edges) {
                connected_sets.push(
                    self.emitter
                        .emit("CONNECTED_EDGE_SET", &format!("'',{}", refs(&component))),
                );
            }
        }
        if connected_sets.is_empty() {
            return None;
        }
        Some(self.emitter.emit(
            "EDGE_BASED_WIREFRAME_MODEL",
            &format!("'',{}", refs(&connected_sets)),
        ))
    }

    fn emit_standalone_geometry(&mut self) -> Vec<Ref> {
        // Ownership is a property of the source/model graph, not of successful
        // emission. A failed face must never expose its full support as a root.
        let owned_surfaces: BTreeSet<_> = self
            .ir
            .geometry
            .faces
            .iter()
            .map(|face| face.surface.as_str())
            .collect();
        let owned_curves: BTreeSet<_> = self
            .ir
            .geometry
            .edges
            .iter()
            .filter_map(|edge| edge.carrier.curve())
            .map(cadmpeg_ir::ids::CurveId::as_str)
            .chain(
                self.ir
                    .geometry
                    .coedges
                    .iter()
                    .filter_map(|coedge| coedge.use_curve.as_ref())
                    .map(|use_| use_.curve.as_str()),
            )
            .collect();
        let owned_points: BTreeSet<_> = self
            .ir
            .geometry
            .vertices
            .iter()
            .map(|vertex| vertex.point.as_str())
            .collect();
        for surface in &self.ir.geometry.surfaces {
            if !self.surface_refs.contains_key(surface.id.as_str())
                && (owned_surfaces.contains(surface.id.as_str())
                    || ownership::is_support(
                        surface.id.as_str(),
                        surface.source_object.as_ref(),
                        &self.construction_supports,
                    ))
            {
                self.unwritten_geometry_carriers
                    .insert(surface.id.as_str().to_owned());
            }
        }
        for curve in &self.ir.geometry.curves {
            if !self.curve_refs.contains_key(curve.id.as_str())
                && !self.point_loop_curves.contains(curve.id.as_str())
                && (owned_curves.contains(curve.id.as_str())
                    || ownership::is_support(
                        curve.id.as_str(),
                        curve.source_object.as_ref(),
                        &self.construction_supports,
                    ))
            {
                self.unwritten_geometry_carriers
                    .insert(curve.id.as_str().to_owned());
            }
        }
        for point in &self.ir.geometry.points {
            if !self.point_refs.contains_key(point.id.as_str())
                && !self.point_loop_points.contains(point.id.as_str())
                && !self.boundary_points.contains(point.id.as_str())
                && (owned_points.contains(point.id.as_str())
                    || ownership::is_support(
                        point.id.as_str(),
                        point.source_object.as_ref(),
                        &self.construction_supports,
                    ))
            {
                self.unwritten_geometry_carriers
                    .insert(point.id.as_str().to_owned());
            }
        }
        let surface_ids = self
            .ir
            .geometry
            .surfaces
            .iter()
            .filter(|surface| {
                !self.surface_refs.contains_key(surface.id.as_str())
                    && !owned_surfaces.contains(surface.id.as_str())
                    && !ownership::is_support(
                        surface.id.as_str(),
                        surface.source_object.as_ref(),
                        &self.construction_supports,
                    )
            })
            .map(|surface| surface.id.as_str().to_owned())
            .collect::<Vec<_>>();
        let mut members = Vec::new();
        let mut has_surfaces = false;
        for surface_id in surface_ids {
            self.emitter.write_for(Some(&surface_id));
            if let Some(reference) = self.emit_surface(&surface_id) {
                let ranges =
                    self.procedural_surfaces
                        .get(surface_id.as_str())
                        .and_then(|procedural| match procedural.definition() {
                            ProceduralSurfaceDefinition::Exact(payload) => payload
                                .parameter_ranges()
                                .map(cadmpeg_ir::scalar::FiniteReal::raw_grid),
                            _ => None,
                        });
                let reference = match ranges {
                    Some(ranges) => self.emit_rectangular_trim(
                        reference,
                        ranges,
                        [true, true],
                        self.surface_chart(&surface_id),
                    ),
                    None => reference,
                };
                members.push(reference);
                has_surfaces = true;
            } else {
                self.unwritten_geometry_carriers.insert(surface_id);
            }
        }
        let curve_ids = self
            .ir
            .geometry
            .curves
            .iter()
            .filter(|curve| {
                !self.curve_refs.contains_key(curve.id.as_str())
                    && !owned_curves.contains(curve.id.as_str())
                    && !ownership::is_support(
                        curve.id.as_str(),
                        curve.source_object.as_ref(),
                        &self.construction_supports,
                    )
            })
            .map(|curve| curve.id.as_str().to_owned())
            .collect::<Vec<_>>();
        for curve_id in curve_ids {
            self.emitter.write_for(Some(&curve_id));
            if let Some(reference) = self.emit_curve(&curve_id) {
                let reference = if let Some(range) = self
                    .curves
                    .get(curve_id.as_str())
                    .and_then(|curve| curve.parameter_range)
                {
                    let [start, end] = range.endpoints();
                    self.emitter.emit("TRIMMED_CURVE", &format!("'',{reference},(PARAMETER_VALUE({})),(PARAMETER_VALUE({})),.T.,.PARAMETER.", Emitter::real(start), Emitter::real(end)))
                } else {
                    reference
                };
                members.push(reference);
            } else {
                self.unwritten_geometry_carriers.insert(curve_id);
            }
        }
        let point_ids = self
            .ir
            .geometry
            .points
            .iter()
            .filter(|point| {
                !self.point_refs.contains_key(point.id.as_str())
                    && !owned_points.contains(point.id.as_str())
                    && !ownership::is_support(
                        point.id.as_str(),
                        point.source_object.as_ref(),
                        &self.construction_supports,
                    )
            })
            .map(|point| point.id.as_str().to_owned())
            .collect::<Vec<_>>();
        for point_id in point_ids {
            self.emitter.write_for(Some(&point_id));
            let Some(point) = self.points.get(point_id.as_str()).copied() else {
                continue;
            };
            let reference = geometry::point(&mut self.emitter, point.position().get());
            self.point_refs.insert(point_id, reference);
            members.push(reference);
        }
        self.emitter.write_for(None);
        if members.is_empty() {
            Vec::new()
        } else {
            vec![self.emitter.emit(
                if has_surfaces {
                    "GEOMETRIC_SET"
                } else {
                    "GEOMETRIC_CURVE_SET"
                },
                &format!("'',{}", refs(&members)),
            )]
        }
    }

    fn emit_tessellations(&mut self, context: Ref) {
        if self.ir.model.tessellations.is_empty() {
            return;
        }
        if !self.schema.supports_tessellation() {
            self.loss(
                StepLossCode::TessellationRequiresAp242,
                format!(
                    "{} tessellation(s) require an AP242 target; {} does not carry \
                     tessellated geometry",
                    self.ir.model.tessellations.len(),
                    self.schema.file_schema()
                ),
            );
            return;
        }

        let ir = self.ir;
        let mut representation_items = Vec::new();
        for mesh in &ir.model.tessellations {
            self.emitter.write_for(Some(mesh.id.as_str()));
            if !mesh.feature_edges().is_empty() {
                self.loss(
                    StepLossCode::TessellationFeatureEdges,
                    format!(
                        "tessellation '{}' feature-edge classification is not represented",
                        mesh.id
                    ),
                );
            }
            if !mesh.per_corner_normals().is_empty() {
                self.loss(
                    StepLossCode::TessellationCornerNormals,
                    format!(
                        "tessellation '{}' corner normals are not represented",
                        mesh.id
                    ),
                );
            }
            if !mesh.triangle_groups().is_empty() {
                self.loss(
                    StepLossCode::TessellationTriangleGroups,
                    format!(
                        "tessellation '{}' triangle groups are not represented",
                        mesh.id
                    ),
                );
            }
            if !mesh.texture_assignments().is_empty() {
                self.loss(
                    StepLossCode::TessellationTextureAssignments,
                    format!(
                        "tessellation '{}' texture assignments are not represented",
                        mesh.id
                    ),
                );
            }
            let mesh_vertices = mesh.vertices();
            let mesh_triangles = mesh.triangles();
            let mesh_normals = mesh.vertex_normals();
            if mesh_vertices.is_empty()
                || mesh_triangles.is_empty()
                || mesh_triangles.iter().flatten().any(|index| {
                    cadmpeg_core::decode::index_from_u32(*index) >= mesh_vertices.len()
                })
                || (!mesh_normals.is_empty() && mesh_normals.len() != mesh_vertices.len())
            {
                self.loss(
                    StepLossCode::TessellationInvalidCardinality,
                    format!(
                        "tessellation '{}' has invalid vertex/index/normal cardinality",
                        mesh.id
                    ),
                );
                continue;
            }
            let coordinates = mesh_vertices
                .iter()
                .map(|point| {
                    format!(
                        "({},{},{})",
                        Emitter::real(point.x),
                        Emitter::real(point.y),
                        Emitter::real(point.z)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let coordinates = self.emitter.emit(
                "COORDINATES_LIST",
                &format!(
                    "{}, {},({coordinates})",
                    string(mesh.id.as_str()),
                    mesh_vertices.len()
                ),
            );
            let normals = if mesh_normals.is_empty() {
                "$".to_string()
            } else {
                format!(
                    "({})",
                    mesh_normals
                        .iter()
                        .map(|normal| format!(
                            "({},{},{})",
                            Emitter::real(normal.x),
                            Emitter::real(normal.y),
                            Emitter::real(normal.z)
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            };
            let point_indices = (1..=mesh_vertices.len())
                .map(|index| index.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let linked_body = mesh.of.body().and_then(|body| {
                let link = self.body_step_refs.get(body.as_str()).copied()?;
                let mut kind = self.bodies.get(body.as_str())?.kind;
                if kind == BodyKind::Solid && !self.advanced_brep_items.contains(&link) {
                    kind = BodyKind::Sheet;
                }
                matches!(kind, BodyKind::Solid | BodyKind::Sheet).then_some((kind, link))
            });
            if let Some(body) = mesh.of.body() {
                if linked_body.is_none() {
                    self.loss(
                        StepLossCode::TessellationBodyLinkUnwritable,
                        format!(
                            "tessellation '{}' body '{}' has no writable AP242 tessellation link",
                            mesh.id, body
                        ),
                    );
                }
            }
            let mut reduced_fields = Vec::new();
            if !mesh.of.faces().is_empty() {
                reduced_fields.push(format!("{} face ownership link(s)", mesh.of.faces().len()));
            }
            if mesh.chordal_deflection().is_some() {
                reduced_fields.push("chordal deflection".to_string());
            }
            if !mesh.channels().is_empty() {
                reduced_fields.push(format!("{} data channel(s)", mesh.channels().len()));
            }
            if !reduced_fields.is_empty() {
                self.loss(
                    StepLossCode::TessellationMetadataReduced,
                    format!(
                        "tessellation '{}' reduced unsupported metadata: {}",
                        mesh.id,
                        reduced_fields.join(", ")
                    ),
                );
            }
            let item = if let Some((kind, link)) = linked_body {
                let triangles = mesh_triangles
                    .iter()
                    .map(|triangle| {
                        format!(
                            "({},{},{})",
                            step_triangle_index(triangle[0]),
                            step_triangle_index(triangle[1]),
                            step_triangle_index(triangle[2])
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let face = self.emitter.emit(
                    "TRIANGULATED_FACE",
                    &format!(
                        "{},{coordinates},{},{normals},$,({point_indices}),({triangles})",
                        string(mesh.id.as_str()),
                        mesh_vertices.len()
                    ),
                );
                self.emitter.emit(
                    if kind == BodyKind::Solid {
                        "TESSELLATED_SOLID"
                    } else {
                        "TESSELLATED_SHELL"
                    },
                    &format!("{},({face}),{link}", string(mesh.id.as_str())),
                )
            } else {
                let triangles = mesh_triangles
                    .iter()
                    .map(|triangle| {
                        format!(
                            "({},{},{})",
                            step_triangle_index(triangle[0]),
                            step_triangle_index(triangle[1]),
                            step_triangle_index(triangle[2])
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                self.emitter.emit(
                    "TRIANGULATED_SURFACE_SET",
                    &format!(
                        "{},{coordinates},{},{normals},({point_indices}),({triangles})",
                        string(mesh.id.as_str()),
                        mesh_vertices.len()
                    ),
                )
            };
            self.tessellation_step_refs
                .insert(mesh.id.to_string(), item);
            representation_items.push(item);
        }
        self.emitter.write_for(None);
        if !representation_items.is_empty() {
            self.emitter.emit(
                "TESSELLATED_SHAPE_REPRESENTATION",
                &format!("'',{},{context}", refs(&representation_items)),
            );
        }
    }

    /// Assign each coedge of an edge that these closed shells use more than
    /// twice to a forward and reversed use pair written as its own edge.
    fn split_non_manifold_edges(&mut self, shells: &'a [ShellId]) {
        let mut uses = BTreeMap::<&'a str, Vec<&'a Coedge>>::new();
        for shell in shells {
            let Some(shell) = self.shells.get(shell.as_str()).copied() else {
                continue;
            };
            for face in self.children.stated_shell_faces(&shell.id).to_vec() {
                for loop_id in face.loops.stated() {
                    let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                        continue;
                    };
                    for coedge in lp.coedges() {
                        if let Some(coedge) = self.coedges.get(coedge.as_str()).copied() {
                            uses.entry(coedge.edge.as_str()).or_default().push(coedge);
                        }
                    }
                }
            }
        }
        for (edge, coedges) in uses {
            if coedges.len() <= 2 {
                continue;
            }
            let Some(pairs) = non_manifold::use_pairs(&coedges) else {
                continue;
            };
            for (occurrence, pair) in pairs.into_iter().enumerate() {
                let mut pcurves = Vec::new();
                for coedge in pair {
                    self.coedge_edge_occurrences
                        .insert(coedge.id.as_str(), occurrence);
                    if let Some((surface, face)) = self.coedge_faces.get(coedge.id.as_str()) {
                        pcurves.extend(coedge.pcurves.iter().map(|pcurve| PcurveUse {
                            use_: pcurve,
                            coedge: coedge.id.as_str(),
                            surface,
                            face,
                        }));
                    }
                }
                self.edge_occurrence_pcurves
                    .insert((edge, occurrence), pcurves);
            }
            self.split_edges.insert(edge);
        }
    }

    fn emit_shell(&mut self, shell_id: &str, closed: bool, reversed: bool) -> Option<(Ref, bool)> {
        let shell = self.shells.get(shell_id).copied()?;
        let face_ids: Vec<String> = self
            .children
            .stated_shell_faces(&shell.id)
            .iter()
            .map(|f| f.id.as_str().to_owned())
            .collect();
        let mut face_refs = Vec::new();
        let prior_losses = self.topology_relation_losses.len();
        for fid in &face_ids {
            if let Some(r) = self.emit_face(fid, reversed) {
                face_refs.push(r);
            } else if !self
                .faces
                .get(fid.as_str())
                .is_some_and(|face| face.loops.is_partial())
            {
                let code = match self.faces.get(fid.as_str()).map(|face| &face.loops) {
                    Some(cadmpeg_ir::topology::FaceLoops::Classified { .. }) => {
                        StepLossCode::ShellOmittedOuterFace
                    }
                    _ => StepLossCode::ShellOmittedUnclassifiedFace,
                };
                self.topology_relation_loss(
                    format!("shell:{shell_id}:face:{fid}"),
                    code,
                    format!(
                        "shell {shell_id} omitted face {fid} because the face has no writable topology"
                    ),
                );
            }
        }
        if face_refs.is_empty() {
            return None;
        }
        let closed = closed
            && face_refs.len() == face_ids.len()
            && self.topology_relation_losses.len() == prior_losses
            && self.shell_is_closed(shell);
        Some((
            self.emitter.emit(
                if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" },
                &format!("'',{}", refs(&face_refs)),
            ),
            closed,
        ))
    }

    fn shell_is_closed(&self, shell: &Shell) -> bool {
        let mut uses: BTreeMap<&str, [usize; 2]> = BTreeMap::new();
        let Some(shell_faces) = self.children.complete_shell_faces(&shell.id) else {
            return false;
        };
        for face in shell_faces {
            let Some(face_loops) = face.loops.boundary() else {
                return false;
            };
            for loop_id in face_loops {
                let Some(lp) = self.loops.get(loop_id.as_str()) else {
                    return false;
                };
                for coedge_id in lp.coedges() {
                    let Some(coedge) = self.coedges.get(coedge_id.as_str()) else {
                        return false;
                    };
                    let Some(edge) = self.edges.get(coedge.edge.as_str()) else {
                        return false;
                    };
                    let degenerate = single_vertex(edge).is_some()
                        && (self
                            .collapsed_curveless_coedges
                            .contains(coedge_id.as_str())
                            || edge
                                .curve()
                                .and_then(|id| self.curves.get(id.as_str()))
                                .is_some_and(|curve| {
                                    matches!(
                                        curve.geometry.solved(),
                                        Some(SolvedCurveGeometry::Degenerate(_))
                                    )
                                }));
                    if !degenerate {
                        let count = uses.entry(edge.id.as_str()).or_default();
                        count[usize::from(coedge.sense == Sense::Reversed)] += 1;
                    }
                }
            }
        }
        (!uses.is_empty()
            || (shell_faces.len() == 1
                && self
                    .implicit_outer_bounds
                    .get(shell_faces[0].id.as_str())
                    .is_some_and(|bound| matches!(bound, implicit_outer::OuterBound::Closed(_)))))
            && uses.values().all(|[forward, reversed]| forward == reversed)
    }

    /// Writes the face use, or its reverse when `reversed` is set: the
    /// reverse flips the face `same_sense` and the orientation of every bound.
    fn emit_face(&mut self, face_id: &str, reversed: bool) -> Option<Ref> {
        let face = self.faces.get(face_id).copied()?;
        if face.loops.is_partial() {
            return None;
        }
        let surface_id = face.surface.as_str();
        let same_sense = matches!(face.sense, Sense::Forward) != reversed;
        let bound_flag = if reversed { ".F." } else { ".T." };
        let rectangle = match self.implicit_outer_bounds.get(face_id).cloned() {
            None => None,
            Some(implicit_outer::OuterBound::Rectangle(rectangle)) => Some(*rectangle),
            Some(implicit_outer::OuterBound::Closed(_)) => None,
            Some(implicit_outer::OuterBound::Unwritable(reason)) => {
                self.implicit_outer_loss(face_id, reason);
                return None;
            }
        };

        // Surface emission admits either a writable construction or a solved
        // carrier. An absent or opaque solved cache cannot veto a construction.
        let spindle = match self.implicit_outer_bounds.get(face_id).cloned() {
            Some(implicit_outer::OuterBound::Closed(bound)) => match *bound {
                closed_surfaces::ClosedBound::Spindle(spindle) => Some(spindle),
                _ => None,
            },
            _ => None,
        };
        let surface = if let Some(spindle) = spindle {
            self.emit_spindle_surface(surface_id, &spindle)
        } else {
            self.emit_surface(surface_id)
        };
        let Some(surf_ref) = surface else {
            self.unknown_surface_faces.insert(face_id.to_string());
            return None;
        };

        let mut bound_refs = match self.implicit_outer_bounds.get(face_id).cloned() {
            Some(implicit_outer::OuterBound::Closed(bound)) => {
                self.emit_closed_bound(*bound, surf_ref, bound_flag)?
            }
            _ => Vec::new(),
        };
        if let Some(rectangle) = rectangle {
            let Some(bound) = self.emit_parameter_rectangle(rectangle, surf_ref, bound_flag) else {
                self.implicit_outer_loss(
                    face_id,
                    "a side of the parameter rectangle is not writable",
                );
                return None;
            };
            bound_refs.push(bound);
        }
        // A seam ring becomes a vertex loop only beside a bound that is
        // written, so the seam rings come after the other loops.
        let face_loops = face.loops.boundary()?;
        let loop_ids: Vec<&LoopId> = face_loops.iter().collect();
        let seam_ring: Vec<bool> = loop_ids
            .iter()
            .map(|loop_id| self.seam_rings.contains_key(loop_id.as_str()))
            .collect();
        let mut face_bounds = vec![None; loop_ids.len()];
        let mut incomplete = false;
        for index in (0..loop_ids.len())
            .filter(|index| !seam_ring[*index])
            .chain((0..loop_ids.len()).filter(|index| seam_ring[*index]))
        {
            let loop_id = loop_ids[index];
            let lid = loop_id.as_str();
            let beside_a_bound = !bound_refs.is_empty() || face_bounds.iter().any(Option::is_some);
            if let Some(loop_ref) = self.emit_loop(lid, beside_a_bound) {
                let kind = if face.loop_role(loop_id) == LoopBoundaryRole::Outer {
                    "FACE_OUTER_BOUND"
                } else {
                    "FACE_BOUND"
                };
                face_bounds[index] = Some(
                    self.emitter
                        .emit(kind, &format!("'',{loop_ref},{bound_flag}")),
                );
            } else {
                incomplete = true;
                let code = match face.loop_role(loop_id) {
                    LoopBoundaryRole::Outer => StepLossCode::FaceOmittedOuterLoop,
                    LoopBoundaryRole::Inner => StepLossCode::FaceOmittedInnerLoop,
                    LoopBoundaryRole::Unspecified => StepLossCode::FaceOmittedUnclassifiedLoop,
                };
                self.topology_relation_loss(
                    format!("face:{face_id}:loop:{lid}"),
                    code,
                    format!(
                        "face {face_id} omitted loop {lid} because the loop has no writable topology"
                    ),
                );
            }
        }
        bound_refs.extend(face_bounds.into_iter().flatten());
        if bound_refs.is_empty() {
            self.topology_relation_loss(
                format!("face:{face_id}:bound-list"),
                StepLossCode::FaceNoWritableBounds,
                format!("face {face_id} has no writable bounds"),
            );
            return None;
        }
        if incomplete {
            self.topology_relation_loss(
                format!("face:{face_id}:incomplete-bounds"),
                StepLossCode::FaceIncompleteBounds,
                format!("face {face_id} was omitted because a boundary could not be written"),
            );
            return None;
        }
        let flag = if same_sense == self.surface_normal_reversed(surface_id) {
            ".F."
        } else {
            ".T."
        };
        let advanced_face = self.emitter.emit(
            "ADVANCED_FACE",
            &format!(
                "{},{},{surf_ref},{flag}",
                string(face.name.as_deref().unwrap_or("")),
                refs(&bound_refs)
            ),
        );
        self.face_step_refs
            .insert(face_id.to_string(), advanced_face);
        Some(advanced_face)
    }

    fn implicit_outer_loss(&mut self, face_id: &str, reason: &str) {
        self.topology_relation_loss(
            format!("face:{face_id}:implicit-outer"),
            StepLossCode::FaceImplicitOuterBoundUnwritable,
            format!(
                "face {face_id} was omitted because STEP has no bound for its implicit outer boundary: {reason}"
            ),
        );
    }

    /// A seam ring is written as a `VERTEX_LOOP` only `beside_a_bound`. As a
    /// face's only bound it keeps its seam edges, which bound the whole
    /// closed surface.
    fn emit_loop(&mut self, loop_id: &str, beside_a_bound: bool) -> Option<Ref> {
        let Some(lp) = self.loops.get(loop_id).copied() else {
            self.topology_relation_loss(
                format!("loop:{loop_id}:record"),
                StepLossCode::LoopRecordMissing,
                format!("loop {loop_id} was omitted because its record is missing"),
            );
            return None;
        };
        let singular = match &lp.boundary {
            cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } => {
                Some((vertex, Vec::new(), Vec::new()))
            }
            cadmpeg_ir::topology::LoopBoundary::Ring(_) => self
                .point_loop(lp)
                .map(|(vertex, curves)| (vertex, curves, Vec::new()))
                .or_else(|| {
                    beside_a_bound
                        .then(|| self.seam_rings.get(loop_id).cloned())
                        .flatten()
                        .map(|ring| (ring.pole, ring.curves, ring.other_points))
                }),
        };
        if let Some((vertex, point_curves, other_poles)) = singular {
            let vertex_id = vertex.as_str();
            let Some(vertex) = self.emit_vertex(vertex_id) else {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:vertex:{vertex_id}"),
                    StepLossCode::LoopVertexMissing,
                    format!("loop {loop_id} was omitted because vertex {vertex_id} is missing"),
                );
                return None;
            };
            self.point_loop_curves
                .extend(point_curves.into_iter().map(str::to_owned));
            self.point_loop_points
                .extend(other_poles.into_iter().map(str::to_owned));
            return Some(self.emitter.emit("VERTEX_LOOP", &format!("'',{vertex}")));
        }
        let coedge_ids = self.ordered_loop_coedges(loop_id, lp)?;
        let mut oe_refs = Vec::new();
        for cid in &coedge_ids {
            let Some(coedge) = self.coedges.get(cid.as_str()).copied() else {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:coedge:{cid}"),
                    StepLossCode::LoopCoedgeRecordMissing,
                    format!("loop {loop_id} omitted coedge {cid} because its record is missing"),
                );
                return None;
            };
            let orientation = matches!(coedge.sense, Sense::Forward);
            let Some(mut edge_refs) = self.emit_coedge_edge(coedge) else {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:edge:{}", coedge.edge),
                    StepLossCode::LoopEdgeNotWritable,
                    format!(
                        "loop {loop_id} omitted edge {} because the edge is not writable",
                        coedge.edge
                    ),
                );
                return None;
            };
            let flag = if orientation { ".T." } else { ".F." };
            if !orientation {
                edge_refs.reverse();
            }
            for edge_ref in edge_refs {
                let oe = self
                    .emitter
                    .emit("ORIENTED_EDGE", &format!("'',*,*,{edge_ref},{flag}"));
                oe_refs.push(oe);
            }
        }
        if oe_refs.is_empty() {
            self.topology_relation_loss(
                format!("loop:{loop_id}:edge-list"),
                StepLossCode::LoopNoWritableEdges,
                format!("loop {loop_id} has no writable edges"),
            );
            return None;
        }
        Some(
            self.emitter
                .emit("EDGE_LOOP", &format!("'',{}", refs(&oe_refs))),
        )
    }

    /// The vertex and carriers of a ring made only of point edges on
    /// degenerate carriers at one vertex, with no coedge geometry. STEP writes
    /// it as a `VERTEX_LOOP`, whose vertex is the whole boundary.
    fn point_loop(&self, lp: &Loop) -> Option<(&'a cadmpeg_ir::ids::VertexId, Vec<&'a str>)> {
        let mut vertex = None;
        let mut curves = Vec::new();
        for coedge_id in lp.coedges() {
            let coedge = self.coedges.get(coedge_id.as_str()).copied()?;
            if !coedge.pcurves.is_empty() || coedge.use_curve.is_some() {
                return None;
            }
            let edge = self.edges.get(coedge.edge.as_str()).copied()?;
            let curve = self.curves.get(edge.curve()?.as_str()).copied()?;
            let start = single_vertex(edge)?;
            if !matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
            ) || vertex.is_some_and(|vertex| vertex != start)
            {
                return None;
            }
            vertex = Some(start);
            curves.push(curve.id.as_str());
        }
        Some((vertex?, curves))
    }

    /// The rings that are only a seam and edges collapsed at its poles.
    fn seam_rings(
        &self,
    ) -> Result<HashMap<&'a str, SeamRing<'a>>, cadmpeg_core::decode::ResourceLimit> {
        let mut rings = HashMap::new();
        for (loop_id, lp) in &self.loops {
            if matches!(lp.boundary, cadmpeg_ir::topology::LoopBoundary::Ring(_))
                && self.point_loop(lp).is_none()
            {
                if let Some(ring) = self.seam_loop(lp)? {
                    rings.insert(*loop_id, ring);
                }
            }
        }
        Ok(rings)
    }

    /// The coedges of edges with no 3D curve that start and end at one vertex
    /// and whose pcurves lift to it.
    fn collapsed_curveless_coedges(
        &self,
    ) -> Result<BTreeSet<&'a str>, cadmpeg_core::decode::ResourceLimit> {
        let mut collapsed = BTreeSet::new();
        for (coedge_id, coedge) in &self.coedges {
            let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() else {
                continue;
            };
            if edge.curve().is_none()
                && single_vertex(edge).is_some()
                && self.pcurves_collapse_to(coedge, edge)?
            {
                collapsed.insert(*coedge_id);
            }
        }
        Ok(collapsed)
    }

    /// The pole, carriers, and other pole points of a ring made only of seam
    /// edges, each used once in each direction, and edges collapsed at the
    /// singular points of the surface, as on a sphere face that keeps its
    /// poles. STEP writes it as a `VERTEX_LOOP` at the first pole: the seam
    /// alone bounds no area.
    fn seam_loop(
        &self,
        lp: &Loop,
    ) -> Result<Option<SeamRing<'a>>, cadmpeg_core::decode::ResourceLimit> {
        let mut poles: Vec<&'a VertexId> = Vec::new();
        let mut uses: HashMap<&str, [usize; 2]> = HashMap::new();
        let mut curves = Vec::new();
        for coedge_id in lp.coedges() {
            let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied() else {
                return Ok(None);
            };
            let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() else {
                return Ok(None);
            };
            let curve = edge
                .curve()
                .and_then(|curve_id| self.curves.get(curve_id.as_str()).copied());
            let degenerate = curve.is_some_and(|curve| {
                matches!(
                    curve.geometry.solved(),
                    Some(SolvedCurveGeometry::Degenerate(_))
                )
            });
            let pole = single_vertex(edge);
            let collapsed = pole.is_some()
                && (degenerate
                    || (edge.curve().is_none() && self.pcurves_collapse_to(coedge, edge)?));
            if let (true, Some(pole)) = (collapsed, pole) {
                if !poles.contains(&pole) {
                    poles.push(pole);
                }
            } else {
                let count = uses.entry(edge.id.as_str()).or_default();
                count[usize::from(matches!(coedge.sense, Sense::Reversed))] += 1;
            }
            curves.extend(curve.map(|curve| curve.id.as_str()));
        }
        if uses.is_empty() || uses.values().any(|count| *count != [1, 1]) {
            return Ok(None);
        }
        let Some((pole, others)) = poles.split_first() else {
            return Ok(None);
        };
        let other_points = others
            .iter()
            .filter_map(|vertex| self.vertices.get(vertex.as_str()))
            .map(|vertex| vertex.point.as_str())
            .collect();
        Ok(Some(SeamRing {
            pole,
            curves,
            other_points,
        }))
    }

    /// Whether every pcurve of `coedge` on its face lifts, at the middle of
    /// its use interval or else its own interval, to `edge`'s one vertex: the
    /// edge has no length.
    fn pcurves_collapse_to(
        &self,
        coedge: &Coedge,
        edge: &Edge,
    ) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
        use cadmpeg_ir::eval::admission::EvaluationAdmission;
        use cadmpeg_ir::eval::finite_or_refusal;
        let Some(surface) = self
            .coedge_faces
            .get(coedge.id.as_str())
            .and_then(|(surface, _)| self.surfaces.get(surface))
        else {
            return Ok(false);
        };
        let Some(vertex) = edge
            .start()
            .and_then(|start| self.vertices.get(start.as_str()))
            .and_then(|vertex| self.points.get(vertex.point.as_str()))
            .map(|point| point.position().get())
        else {
            return Ok(false);
        };
        let tolerance = edge
            .tolerance
            .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)
            .max(self.ir.tolerances.linear.get());
        if coedge.pcurves.is_empty() {
            return Ok(false);
        }
        for use_ in &coedge.pcurves {
            let Some(pcurve) = self.pcurves.get(use_.pcurve.as_str()) else {
                return Ok(false);
            };
            let Some([first, second]) = use_
                .parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
                .or_else(|| {
                    pcurve
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                })
            else {
                return Ok(false);
            };
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                EvaluationAdmission::Write(self.context),
                &pcurve.geometry,
                0.5 * (first + second),
            ))?
            else {
                return Ok(false);
            };
            let uv = uv.get();
            let Some(point) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Write(self.context),
                &self.model_index,
                &surface.geometry,
                uv.u,
                uv.v,
            ))?
            else {
                return Ok(false);
            };
            if point.get().distance(vertex) > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn ordered_loop_coedges(&mut self, loop_id: &str, lp: &Loop) -> Option<Vec<String>> {
        let mut segments = Vec::new();
        let mut seen = BTreeSet::new();
        // An edge has extent when its ends differ or its carrier is not
        // degenerate: a closed edge on a circle starts and ends at one vertex.
        let has_extent = lp.coedges().iter().any(|coedge_id| {
            self.coedges
                .get(coedge_id.as_str())
                .and_then(|coedge| self.edges.get(coedge.edge.as_str()))
                .is_some_and(|edge| {
                    single_vertex(edge).is_none()
                        || edge
                            .curve()
                            .and_then(|curve_id| self.curves.get(curve_id.as_str()))
                            .is_some_and(|curve| {
                                !matches!(
                                    curve.geometry.solved(),
                                    Some(SolvedCurveGeometry::Degenerate(_))
                                )
                            })
                })
        });

        for coedge_id in lp.coedges() {
            let coedge_key = coedge_id.as_str();
            if !seen.insert(coedge_key) {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:duplicate-coedge:{coedge_id}"),
                    StepLossCode::LoopDuplicateCoedge,
                    format!(
                        "loop {loop_id} cannot be ordered because coedge {coedge_id} occurs more than once"
                    ),
                );
                return None;
            }
            let Some(coedge) = self.coedges.get(coedge_key).copied() else {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:coedge:{coedge_id}"),
                    StepLossCode::LoopCoedgeMissingForOrder,
                    format!(
                        "loop {loop_id} cannot be ordered because coedge {coedge_id} is missing"
                    ),
                );
                return None;
            };
            let edge_key = coedge.edge.as_str();
            let Some(edge) = self.edges.get(edge_key).copied() else {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:edge:{edge_key}"),
                    StepLossCode::LoopEdgeMissingForOrder,
                    format!("loop {loop_id} cannot be ordered because edge {edge_key} is missing"),
                );
                return None;
            };
            let Some(curve_id) = edge.curve() else {
                if has_extent && self.collapsed_curveless_coedges.contains(coedge_key) {
                    continue;
                }
                self.curveless_edges.insert(edge_key.to_string());
                self.topology_relation_loss(
                    format!("edge:{edge_key}:curve"),
                    StepLossCode::EdgeNo3dCurve,
                    format!("edge {edge_key} was omitted because it has no 3D curve"),
                );
                continue;
            };
            let Some(curve) = self.curves.get(curve_id.as_str()).copied() else {
                self.topology_relation_loss(
                    format!("edge:{edge_key}:curve:{curve_id}"),
                    StepLossCode::EdgeCurveNotWritable,
                    format!("edge {edge_key} was omitted because curve {curve_id} is not writable"),
                );
                continue;
            };
            if !self.curve_is_writable(curve) {
                self.curveless_edges.insert(edge_key.to_string());
                self.topology_relation_loss(
                    format!("edge:{edge_key}:unsupported-curve:{curve_id}"),
                    StepLossCode::EdgeCurveUnsupported,
                    format!("edge {edge_key} was omitted because curve {curve_id} is unsupported"),
                );
                continue;
            }
            // An edge collapsed to its one vertex has no length to bound the
            // face with.  It exists to close the loop in parameter space at
            // a singular point of the surface, which a STEP reader does for
            // itself; the loop is continuous through the vertex without it.
            // A loop of nothing else keeps them: they are all it has.
            if matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Degenerate(_))
            ) && single_vertex(edge).is_some()
                && has_extent
            {
                self.point_loop_curves.insert(curve.id.as_str().to_owned());
                continue;
            }
            let (start_vertex, end_vertex) = match (&edge.ends, coedge.sense) {
                (None, _) => (edge.id.as_str(), edge.id.as_str()),
                (Some(ends), Sense::Forward) => (ends.start.as_str(), ends.end.as_str()),
                (Some(ends), Sense::Reversed) => (ends.end.as_str(), ends.start.as_str()),
            };
            segments.push(LoopSegment {
                coedge_id: coedge_id.as_str().to_owned(),
                start_vertex: start_vertex.to_owned(),
                end_vertex: end_vertex.to_owned(),
            });
        }

        let mut outgoing: HashMap<String, Vec<usize>> = HashMap::new();
        let mut incoming: HashMap<&str, usize> = HashMap::new();
        for (index, segment) in segments.iter().enumerate() {
            outgoing
                .entry(segment.start_vertex.clone())
                .or_default()
                .push(index);
            *incoming.entry(segment.end_vertex.as_str()).or_default() += 1;
        }
        if segments.iter().any(|segment| {
            outgoing.get(&segment.start_vertex).map_or(0, Vec::len)
                != incoming
                    .get(segment.start_vertex.as_str())
                    .copied()
                    .unwrap_or(0)
        }) {
            self.topology_relation_loss(
                format!("loop:{loop_id}:continuity"),
                StepLossCode::LoopNoContinuousOrdering,
                format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
            );
            return None;
        }

        // The IR coedge list and its next/previous links are not sufficient to
        // establish the STEP path order. Build an Eulerian circuit from the
        // oriented edge endpoints instead; this also handles repeated vertices
        // without choosing a geometric edge by position in the source list.
        for candidates in outgoing.values_mut() {
            candidates.reverse();
        }
        let first_start = segments.first()?.start_vertex.clone();
        let mut vertex_stack = vec![first_start.clone()];
        let mut edge_stack = Vec::new();
        let mut circuit = Vec::new();
        while let Some(vertex) = vertex_stack.last().cloned() {
            let next_edge = outgoing.get_mut(&vertex).and_then(Vec::pop);
            if let Some(edge_index) = next_edge {
                vertex_stack.push(segments[edge_index].end_vertex.clone());
                edge_stack.push(edge_index);
            } else {
                vertex_stack.pop();
                if let Some(edge_index) = edge_stack.pop() {
                    circuit.push(edge_index);
                }
            }
        }
        circuit.reverse();

        if circuit.len() != segments.len() {
            self.topology_relation_loss(
                format!("loop:{loop_id}:continuity"),
                StepLossCode::LoopNoContinuousOrdering,
                format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
            );
            return None;
        }

        if let Some(first_index) = circuit.iter().position(|index| *index == 0) {
            circuit.rotate_left(first_index);
        }
        let mut current_vertex = segments.first()?.start_vertex.as_str();
        for edge_index in &circuit {
            let segment = &segments[*edge_index];
            if segment.start_vertex != current_vertex {
                self.topology_relation_loss(
                    format!("loop:{loop_id}:continuity"),
                    StepLossCode::LoopNoContinuousOrdering,
                    format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
                );
                return None;
            }
            current_vertex = segment.end_vertex.as_str();
        }
        if current_vertex != first_start {
            self.topology_relation_loss(
                format!("loop:{loop_id}:continuity"),
                StepLossCode::LoopNoContinuousOrdering,
                format!("loop {loop_id} has no continuous vertex-to-vertex coedge ordering"),
            );
            return None;
        }

        Some(
            circuit
                .into_iter()
                .map(|index| segments[index].coedge_id.clone())
                .collect(),
        )
    }

    /// The written edge a coedge uses: its own use pair's edge when its edge
    /// was split, else the edge shared by all its uses.
    fn emit_coedge_edge(&mut self, coedge: &'a Coedge) -> Option<Vec<Ref>> {
        let edge_id = coedge.edge.as_str();
        let Some(occurrence) = self.coedge_edge_occurrences.get(coedge.id.as_str()) else {
            return self.emit_edge(edge_id);
        };
        let key = (edge_id, *occurrence);
        if let Some(r) = self.edge_occurrence_refs.get(&key) {
            return Some(r.clone());
        }
        let associated = self
            .edge_occurrence_pcurves
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let r = self.emit_edge_curve(edge_id, associated)?;
        self.edge_occurrence_refs.insert(key, r.clone());
        self.edge_refs
            .entry(edge_id.to_owned())
            .or_insert_with(|| r.clone());
        Some(r)
    }

    fn emit_edge(&mut self, edge_id: &str) -> Option<Vec<Ref>> {
        if let Some(r) = self.edge_refs.get(edge_id) {
            return Some(r.clone());
        }
        let associated = self.edge_coedges.get(edge_id).cloned().unwrap_or_default();
        let r = self.emit_edge_curve(edge_id, associated)?;
        self.edge_refs.insert(edge_id.to_string(), r.clone());
        Some(r)
    }

    fn emit_edge_curve(
        &mut self,
        edge_id: &str,
        associated: Vec<PcurveUse<'a>>,
    ) -> Option<Vec<Ref>> {
        let Some(edge) = self.edges.get(edge_id).copied() else {
            self.topology_relation_loss(
                format!("edge:{edge_id}:record"),
                StepLossCode::EdgeRecordMissing,
                format!("edge {edge_id} was omitted because its record is missing"),
            );
            return None;
        };
        let Some(ends) = &edge.ends else {
            self.topology_relation_loss(
                format!("edge:{edge_id}:vertices"),
                StepLossCode::EdgeNoVertex,
                format!("edge {edge_id} was omitted because it has no vertex"),
            );
            return None;
        };
        let Some(v1) = self.emit_vertex(ends.start.as_str()) else {
            self.topology_relation_loss(
                format!("edge:{edge_id}:start-vertex:{}", ends.start),
                StepLossCode::EdgeStartVertexMissing,
                format!(
                    "edge {edge_id} was omitted because start vertex {} is missing",
                    ends.start
                ),
            );
            return None;
        };
        let Some(v2) = self.emit_vertex(ends.end.as_str()) else {
            self.topology_relation_loss(
                format!("edge:{edge_id}:end-vertex:{}", ends.end),
                StepLossCode::EdgeEndVertexMissing,
                format!(
                    "edge {edge_id} was omitted because end vertex {} is missing",
                    ends.end
                ),
            );
            return None;
        };
        let Some(curve_id) = edge.curve() else {
            self.curveless_edges.insert(edge_id.to_string());
            self.topology_relation_loss(
                format!("edge:{edge_id}:curve"),
                StepLossCode::EdgeNo3dCurve,
                format!("edge {edge_id} was omitted because it has no 3D curve"),
            );
            return None;
        };
        let unwritable = self
            .curves
            .get(curve_id.as_str())
            .copied()
            .is_some_and(|curve| !self.curve_is_writable(curve));
        if unwritable {
            self.curveless_edges.insert(edge_id.to_string());
            self.topology_relation_loss(
                format!("edge:{edge_id}:unsupported-curve:{curve_id}"),
                StepLossCode::EdgeCurveUnsupported,
                format!("edge {edge_id} was omitted because curve {curve_id} is unsupported"),
            );
            return None;
        }
        let Some(basis_curve) = self.emit_curve(curve_id.as_str()) else {
            self.topology_relation_loss(
                format!("edge:{edge_id}:curve:{curve_id}"),
                StepLossCode::EdgeCurveNotWritable,
                format!("edge {edge_id} was omitted because curve {curve_id} is not writable"),
            );
            return None;
        };
        let mut pcurve_refs = Vec::new();
        for use_ in associated {
            let pcurve_id = use_.use_.pcurve.as_str();
            let surface_id = use_.surface;
            let face_id = use_.face;
            let mark = self.emitter.non_finite_mark();
            let pcurve = self.emit_pcurve(use_, edge);
            if self.emitter.take_non_finite_since(mark) {
                self.non_finite_carriers.insert(pcurve_id.to_string());
            } else if let Some(pcurve) = pcurve {
                pcurve_refs.push(pcurve);
            } else if self.surface_is_fitted_helix(surface_id) {
                self.fitted_surface_pcurves.insert(pcurve_id.to_string());
            } else if self.surface_chart(surface_id).is_some() {
                self.loss(
                    StepLossCode::PcurveCarrierUnwritable,
                    format!(
                        "face {face_id} pcurve {pcurve_id} was omitted because its geometry or surface reference could not be mapped to the written chart of its normalized surface"
                    ),
                );
            } else if self.pcurves.contains_key(pcurve_id) {
                self.unwritten_pcurve_carriers.insert(pcurve_id.to_string());
            }
        }
        let curve_ref = if pcurve_refs.is_empty() {
            basis_curve
        } else {
            self.emitter.emit(
                "SURFACE_CURVE",
                &format!("'',{basis_curve},{},.CURVE_3D.", refs(&pcurve_refs)),
            )
        };
        let midpoint = if let Some(vertex) = self.edge_midpoints.get(edge_id) {
            Some(*vertex)
        } else {
            match edge_split::midpoint(&self.model_index, edge, self.context) {
                Ok(edge_split::Split::At(point)) => {
                    let point = geometry::point(&mut self.emitter, point);
                    let vertex = self.emitter.emit("VERTEX_POINT", &format!("'',{point}"));
                    self.edge_midpoints.insert(edge_id.to_owned(), vertex);
                    Some(vertex)
                }
                Ok(edge_split::Split::Whole) => None,
                Ok(edge_split::Split::Unsplittable) => {
                    self.unsplit_open_edges.insert(edge_id.to_owned());
                    None
                }
                Err(error) => {
                    self.edge_split_error.get_or_insert(error);
                    return None;
                }
            }
        };
        Some(self.emit_edge_segments([v1, v2], curve_ref, midpoint))
    }

    fn emit_edge_segments(
        &mut self,
        [start, end]: [Ref; 2],
        curve: Ref,
        midpoint: Option<Ref>,
    ) -> Vec<Ref> {
        let ends = match midpoint {
            Some(middle) => vec![[start, middle], [middle, end]],
            None => vec![[start, end]],
        };
        ends.into_iter()
            .map(|[start, end]| {
                self.emitter
                    .emit("EDGE_CURVE", &format!("'',{start},{end},{curve},.T."))
            })
            .collect()
    }

    fn emit_pcurve(&mut self, use_: PcurveUse<'a>, edge: &Edge) -> Option<Ref> {
        let pcurve_id = use_.use_.pcurve.as_str();
        let surface_id = use_.surface;
        let pcurve = self.pcurves.get(pcurve_id).copied()?;
        self.curves.get(edge.curve()?.as_str())?;
        let surface = self.emit_surface(surface_id)?;
        if self.surface_is_fitted_helix(surface_id) {
            return None;
        }
        let range = self
            .directed_use_range(
                &pcurve.geometry,
                use_.use_.parameter_range,
                surface_id,
                edge,
            )
            .ok()
            .flatten();
        let lowered = pcurves::lower_placed_conic(&pcurve.geometry, use_.use_.parameter_range);
        let aligned = match lowered.as_ref() {
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line)
                if self.recovered_edges.contains(&edge.id) =>
            {
                std::borrow::Cow::Owned(pcurves::align_line_to_edge(line, range, edge)?)
            }
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. } => {
                pcurves::align_spline_to_edge(&lowered, range, edge)
            }
            _ if !self.recovered_edges.contains(&edge.id) || pcurves::ranges_match(range, edge) => {
                std::borrow::Cow::Borrowed(lowered.as_ref())
            }
            _ => std::borrow::Cow::Owned(pcurves::align_placed_line_to_edge(
                lowered.as_ref(),
                range,
                edge,
            )?),
        };
        let active_trim = if range.is_some()
            && (matches!(aligned, std::borrow::Cow::Owned(_)) || pcurves::ranges_match(range, edge))
            && edge.tolerance.is_some_and(|edge_tolerance| {
                edge.vertices().into_iter().any(|id| {
                    self.vertices
                        .get(id.as_str())
                        .and_then(|vertex| vertex.tolerance)
                        .is_some_and(|tolerance| tolerance > edge_tolerance)
                })
            }) {
            pcurves::bounded_spline_use(aligned.as_ref(), edge)
        } else {
            None
        };
        let shift = self
            .pcurve_period_shifts
            .get(use_.coedge)
            .copied()
            .unwrap_or([0.0; 2]);
        let aligned = match pcurves::shifted(aligned.as_ref(), shift) {
            Some(moved) if shift != [0.0, 0.0] => std::borrow::Cow::Owned(moved),
            _ => aligned,
        };
        let curve = match self.surface_chart(surface_id) {
            Some(chart) => geometry::pcurve_in_chart(&mut self.emitter, chart, &aligned)?,
            None => geometry::pcurve(&mut self.emitter, &aligned)?,
        };
        let curve = if let Some([start, end]) = active_trim {
            self.emitter.emit(
                "TRIMMED_CURVE",
                &format!(
                    "'',{curve},(PARAMETER_VALUE({})),(PARAMETER_VALUE({})),.T.,.PARAMETER.",
                    Emitter::real(start),
                    Emitter::real(end),
                ),
            )
        } else {
            curve
        };
        let context = self.pcurve_context();
        let representation = self.emitter.emit(
            "DEFINITIONAL_REPRESENTATION",
            &format!("'',({curve}),{context}"),
        );
        Some(
            self.emitter
                .emit("PCURVE", &format!("'',{surface},{representation}")),
        )
    }

    /// The parameter-space representation context shared by every pcurve.
    fn pcurve_context(&mut self) -> Ref {
        if let Some(context) = self.pcurve_context {
            return context;
        }
        let context = self.emitter.emit_raw(
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            "( GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('uv','2D') )",
        );
        self.pcurve_context = Some(context);
        context
    }

    /// The nonzero pcurve period shifts of every loop on a periodic surface.
    fn loop_pcurve_period_shifts(
        &self,
    ) -> Result<HashMap<&'a str, [f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
        let mut shifts = HashMap::new();
        for face in self.faces.values() {
            let Some(surface) = self
                .surfaces
                .get(face.surface.as_str())
                .and_then(|surface| surface.geometry.solved())
            else {
                continue;
            };
            let periods = pcurves::surface_periods(surface);
            if periods == [None, None] {
                continue;
            }
            for loop_id in face.loops.stated() {
                let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                let Some(ends) = lp
                    .coedges()
                    .iter()
                    .map(|coedge_id| self.coedge_pcurve_ends(coedge_id.as_str()))
                    .collect::<Result<Option<Vec<_>>, _>>()?
                else {
                    continue;
                };
                for (coedge_id, shift) in lp
                    .coedges()
                    .iter()
                    .zip(pcurves::loop_period_shifts(&ends, periods))
                {
                    if shift != [0.0, 0.0] {
                        shifts.insert(coedge_id.as_str(), shift);
                    }
                }
            }
        }
        Ok(shifts)
    }

    /// The parameter-space start and end of `coedge`'s spline pcurve on its
    /// edge's range, in the coedge's direction.
    fn coedge_pcurve_ends(
        &self,
        coedge: &str,
    ) -> Result<Option<PcurveEnds>, cadmpeg_core::decode::ResourceLimit> {
        let Some(coedge) = self.coedges.get(coedge).copied() else {
            return Ok(None);
        };
        let (Some(use_), Some(edge)) = (
            coedge.pcurves.first(),
            self.edges.get(coedge.edge.as_str()).copied(),
        ) else {
            return Ok(None);
        };
        let Some(pcurve) = self.pcurves.get(use_.pcurve.as_str()).copied() else {
            return Ok(None);
        };
        let Some(range) = edge.param_range() else {
            return Ok(None);
        };
        let lowered = pcurves::lower_placed_conic(&pcurve.geometry, use_.parameter_range);
        if !matches!(
            lowered.as_ref(),
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. }
        ) {
            return Ok(None);
        }
        let Some((surface, _)) = self.coedge_faces.get(coedge.id.as_str()).copied() else {
            return Ok(None);
        };
        let directed =
            self.directed_use_range(&pcurve.geometry, use_.parameter_range, surface, edge)?;
        let aligned = pcurves::align_spline_to_edge(&lowered, directed, edge);
        let at = |parameter: f64| {
            Ok::<_, cadmpeg_core::decode::ResourceLimit>(
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.context),
                    aligned.as_ref(),
                    parameter,
                ))?
                .map(|point| {
                    let point = point.get();
                    [point.u, point.v]
                }),
            )
        };
        let [start, end] = range.get();
        let (Some(start), Some(end)) = (at(start)?, at(end)?) else {
            return Ok(None);
        };
        Ok(Some(match coedge.sense {
            Sense::Forward => (start, end),
            Sense::Reversed => (end, start),
        }))
    }

    /// A pcurve use interval directed from `edge`'s start to its end. The IR
    /// states a use interval in either order, so the end whose surface image
    /// lies nearer the edge's start vertex starts it. The two ends of a closed
    /// edge lift to one vertex, so only an increasing interval is directed
    /// there.
    fn directed_use_range(
        &self,
        pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        range: Option<cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange>,
        surface: &str,
        edge: &Edge,
    ) -> Result<Option<[f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
        use cadmpeg_ir::eval::admission::EvaluationAdmission;
        use cadmpeg_ir::eval::finite_or_refusal;
        let Some([first, second]) =
            range.map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
        else {
            return Ok(None);
        };
        let position = |vertex: &cadmpeg_ir::ids::VertexId| {
            let vertex = self.vertices.get(vertex.as_str())?;
            Some(self.points.get(vertex.point.as_str())?.position().get())
        };
        let (Some(surface), Some(start), Some(end)) = (
            self.surfaces.get(surface),
            edge.start().and_then(position),
            edge.end().and_then(position),
        ) else {
            return Ok(None);
        };
        let lift = |parameter: f64| {
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                EvaluationAdmission::Write(self.context),
                pcurve,
                parameter,
            ))?
            else {
                return Ok(None);
            };
            let uv = uv.get();
            finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Write(self.context),
                &self.model_index,
                &surface.geometry,
                uv.u,
                uv.v,
            ))
            .map(|point| point.map(cadmpeg_ir::features::geometry::FinitePoint3::get))
        };
        let (Some(at_first), Some(at_second)) = (lift(first)?, lift(second)?) else {
            return Ok(None);
        };
        let forward = at_first.distance(start).max(at_second.distance(end));
        let backward = at_first.distance(end).max(at_second.distance(start));
        Ok(if forward < backward {
            Some([first, second])
        } else if backward < forward {
            Some([second, first])
        } else {
            (first <= second).then_some([first, second])
        })
    }

    fn emit_vertex(&mut self, vertex_id: &str) -> Option<Ref> {
        if let Some(r) = self.vertex_refs.get(vertex_id) {
            return Some(*r);
        }
        let vertex = self.vertices.get(vertex_id).copied()?;
        let pt = self.points.get(vertex.point.as_str()).copied()?;
        let cp = geometry::point(&mut self.emitter, pt.position().get());
        self.point_refs.insert(vertex.point.as_str().to_owned(), cp);
        let r = self.emitter.emit("VERTEX_POINT", &format!("'',{cp}"));
        self.vertex_refs.insert(vertex_id.to_string(), r);
        Some(r)
    }

    fn emit_surface(&mut self, surface_id: &str) -> Option<Ref> {
        if let Some(written) = self.surface_refs.get(surface_id) {
            return Some(written.reference);
        }
        if self.geometry_emission_depth >= 256
            || !self.active_surfaces.insert(surface_id.to_string())
        {
            return None;
        }
        self.geometry_emission_depth += 1;
        let mark = self.emitter.non_finite_mark();
        let result = (|| {
            let surf = self.surfaces.get(surface_id).copied()?;
            let procedural = self.procedural_surfaces.get(surface_id).map(|procedural| {
                (
                    procedural.id.as_str().to_owned(),
                    procedural.definition().clone(),
                )
            });
            let solved = surf.geometry.solved();
            let emitted = procedural.and_then(|(id, definition)| {
                // A replica under a transform that is not a similarity has
                // no `SURFACE_REPLICA`; the solved carrier is written in its
                // place, or the face is left out as on an unsupported surface.
                if let ProceduralSurfaceDefinition::Replica { transform, .. } = &definition {
                    if !geometry::states_similarity(transform) {
                        return None;
                    }
                }
                let mark = self.emitter.non_finite_mark();
                let reference = self.emit_procedural_surface(solved, &definition);
                if self.emitter.take_non_finite_since(mark) {
                    self.non_finite_constructions.insert(id);
                    return None;
                }
                let reference = reference?;
                let chart = match &definition {
                    ProceduralSurfaceDefinition::ParallelOffset(payload) => {
                        self.surface_chart(payload.support().as_str())
                    }
                    // The emitted trim maps its support ranges; its own local
                    // chart remains unchanged.
                    ProceduralSurfaceDefinition::Subset(_) => None,
                    ProceduralSurfaceDefinition::Replica { source, .. } => {
                        self.surface_chart(source.as_str())
                    }
                    ProceduralSurfaceDefinition::DegenerateTorus { .. } => {
                        solved.and_then(geometry::WrittenChart::of)
                    }
                    _ => None,
                };
                // An offset or a replica keeps the normal side of its
                // written support.
                let reversed_normal = match &definition {
                    ProceduralSurfaceDefinition::ParallelOffset(payload) => {
                        self.surface_normal_reversed(payload.support().as_str())
                    }
                    ProceduralSurfaceDefinition::Replica { source, .. } => {
                        self.surface_normal_reversed(source.as_str())
                    }
                    _ => false,
                };
                Some((id, reference, chart, reversed_normal))
            });
            let (r, chart, reversed_normal) = if let Some((id, reference, chart, reversed_normal)) =
                emitted
            {
                self.written_procedural_surfaces.insert(id);
                (reference, chart, reversed_normal)
            } else if let Some((id, helix)) = self.unsolved_helix_surface(surface_id) {
                if self.failed_helix_fits.contains_key(id) {
                    return None;
                }
                let fitted = match helix_surface_nurbs(helix, self.ir.tolerances.linear) {
                    Ok(fitted) => fitted,
                    Err(error) => {
                        self.failed_helix_fits
                            .insert(id.to_owned(), helix_fit_failure(&error));
                        return None;
                    }
                };
                let reference =
                    geometry::surface(&mut self.emitter, &SolvedSurfaceGeometry::Nurbs(fitted))?;
                self.fitted_helix_surfaces.insert(id.to_owned());
                (reference, None, false)
            } else if let Some(solved) =
                solved.filter(|solved| geometry::surface_is_supported(solved))
            {
                // The basis is taken before the record is emitted, so the
                // census cannot miss a record the writer put in the file.
                let basis = geometry::emitted_basis(solved);
                let reference = geometry::surface(&mut self.emitter, solved)?;
                self.written_analytic_surfaces
                    .push(WrittenAnalyticSurface::Carrier(basis));
                let chart = geometry::WrittenChart::of(basis);
                let reversed_normal = chart.is_some_and(geometry::WrittenChart::reverses_normal)
                    || matches!(basis, SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed());
                (reference, chart, reversed_normal)
            } else {
                let procedural = self.procedural_surfaces.get(surface_id)?.id.to_string();
                let surface = self.approximations.surface(surface_id)?;
                let reference = geometry::surface(&mut self.emitter, &surface)?;
                self.sampled_surfaces.insert(procedural);
                (reference, None, false)
            };
            Some((r, chart, reversed_normal))
        })();
        self.active_surfaces.remove(surface_id);
        self.geometry_emission_depth -= 1;
        if self.emitter.take_non_finite_since(mark) {
            self.non_finite_carriers.insert(surface_id.to_owned());
            return None;
        }
        if let Some((r, chart, reversed_normal)) = result {
            self.surface_refs.insert(
                surface_id.to_string(),
                WrittenSurface {
                    reference: r,
                    chart,
                    reversed_normal,
                },
            );
            return Some(r);
        }
        None
    }

    fn surface_normal_reversed(&self, surface_id: &str) -> bool {
        self.surface_refs
            .get(surface_id)
            .is_some_and(|surface| surface.reversed_normal)
    }

    fn surface_chart(&self, surface_id: &str) -> Option<geometry::WrittenChart> {
        self.surface_refs
            .get(surface_id)
            .and_then(|surface| surface.chart)
    }

    fn emit_procedural_surface(
        &mut self,
        solved: Option<&'a SolvedSurfaceGeometry>,
        definition: &ProceduralSurfaceDefinition,
    ) -> Option<Ref> {
        let logical = |value: Option<bool>| match value {
            Some(true) => ".T.",
            Some(false) => ".F.",
            None => ".U.",
        };
        match definition {
            ProceduralSurfaceDefinition::LinearSweep(definition_payload) => {
                let direction = definition_payload.direction();
                let directrix = self.emit_curve(definition_payload.directrix().as_str())?;
                let direction_ref = geometry::direction(&mut self.emitter, *direction);
                let vector = self.emitter.emit(
                    "VECTOR",
                    &format!("'',{direction_ref},{}", Emitter::real(direction.norm())),
                );
                Some(self.emitter.emit(
                    "SURFACE_OF_LINEAR_EXTRUSION",
                    &format!("'',{directrix},{vector}"),
                ))
            }
            ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => {
                let directrix = self.emit_curve(definition_payload.directrix().as_str())?;
                let origin =
                    geometry::point(&mut self.emitter, definition_payload.axis_origin().get());
                let direction = geometry::direction(
                    &mut self.emitter,
                    definition_payload.axis_direction().into(),
                );
                let axis = self
                    .emitter
                    .emit("AXIS1_PLACEMENT", &format!("'',{origin},{direction}"));
                Some(
                    self.emitter
                        .emit("SURFACE_OF_REVOLUTION", &format!("'',{directrix},{axis}")),
                )
            }
            ProceduralSurfaceDefinition::ParallelOffset(definition_payload) => {
                let support = definition_payload.support();
                let distance = definition_payload.distance();
                let self_intersect = definition_payload.self_intersect();
                {
                    let support_id = support.as_str();
                    let support = self.emit_surface(support_id)?;
                    // The record offsets along the written support's normal.
                    let distance = if self.surface_normal_reversed(support_id) {
                        -distance.get()
                    } else {
                        distance.get()
                    };
                    Some(self.emitter.emit(
                        "OFFSET_SURFACE",
                        &format!(
                            "'',{support},{},{}",
                            Emitter::real(distance),
                            logical(*self_intersect)
                        ),
                    ))
                }
            }
            ProceduralSurfaceDefinition::Subset(payload) => {
                let support = payload.support();
                let parameter_ranges = payload.parameter_ranges().map(
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints,
                );
                let u_sense = payload.u_sense().as_ref()?;
                let v_sense = payload.v_sense().as_ref()?;
                let support = self.emit_surface(support.as_str())?;
                let chart = self.surface_chart(payload.support().as_str());
                Some(self.emit_rectangular_trim(
                    support,
                    parameter_ranges,
                    [*u_sense, *v_sense],
                    chart,
                ))
            }
            ProceduralSurfaceDefinition::Replica { source, transform } => {
                let source = self.emit_surface(source.as_str())?;
                let operator = geometry::transformation_operator(&mut self.emitter, *transform)?;
                Some(
                    self.emitter
                        .emit("SURFACE_REPLICA", &format!("'',{source},{operator}")),
                )
            }
            ProceduralSurfaceDefinition::DegenerateTorus { select_outer } => {
                let Some(SolvedSurfaceGeometry::Torus(torus_surface)) = solved else {
                    return None;
                };
                let center = torus_surface.center().get();
                let axis = *torus_surface.frame().axis();
                let ref_direction = *torus_surface.frame().reference();
                let major_radius = torus_surface.major_radius().get();
                let minor_radius = torus_surface.minor_radius().get();
                let placement = geometry::placement(&mut self.emitter, center, axis, ref_direction);
                let reference = self.emitter.emit(
                    "DEGENERATE_TOROIDAL_SURFACE",
                    &format!(
                        "'',{placement},{},{},{}",
                        Emitter::real(major_radius.abs()),
                        Emitter::real(minor_radius.abs()),
                        if *select_outer { ".T." } else { ".F." }
                    ),
                );
                self.written_analytic_surfaces
                    .push(WrittenAnalyticSurface::DegenerateTorus(torus_surface));
                Some(reference)
            }
            _ => None,
        }
    }

    fn emit_rectangular_trim(
        &mut self,
        support: Ref,
        mut ranges: [[f64; 2]; 2],
        senses: [bool; 2],
        chart: Option<geometry::WrittenChart>,
    ) -> Ref {
        let mut reversed = [false; 2];
        if let Some(chart) = chart {
            for axis in 0..2 {
                (ranges[axis], reversed[axis]) = chart.range(axis, ranges[axis]);
            }
        }
        self.emitter.emit(
            "RECTANGULAR_TRIMMED_SURFACE",
            &format!(
                "'',{support},{},{},{},{},{},{}",
                Emitter::real(ranges[0][0]),
                Emitter::real(ranges[0][1]),
                Emitter::real(ranges[1][0]),
                Emitter::real(ranges[1][1]),
                if senses[0] == reversed[0] {
                    ".F."
                } else {
                    ".T."
                },
                if senses[1] == reversed[1] {
                    ".F."
                } else {
                    ".T."
                },
            ),
        )
    }

    /// A composite curve of `segments` as an `entity` of the composite-curve
    /// family.
    fn emit_composite(
        &mut self,
        entity: &'static str,
        segments: &[cadmpeg_ir::geometry::CompositeCurveSegment],
        self_intersect: Option<bool>,
    ) -> Option<Ref> {
        let mut segment_refs = Vec::new();
        for segment in segments {
            let curve = self.emit_curve(segment.curve.as_str())?;
            let transition = match segment.transition {
                cadmpeg_ir::geometry::CompositeCurveTransition::Discontinuous => ".DISCONTINUOUS.",
                cadmpeg_ir::geometry::CompositeCurveTransition::Continuous => ".CONTINUOUS.",
                cadmpeg_ir::geometry::CompositeCurveTransition::ContSameGradient => {
                    ".CONTSAMEGRADIENT."
                }
                cadmpeg_ir::geometry::CompositeCurveTransition::ContSameGradientSameCurvature => {
                    ".CONTSAMEGRADIENTSAMECURVATURE."
                }
            };
            segment_refs.push(self.emitter.emit(
                "COMPOSITE_CURVE_SEGMENT",
                &format!(
                    "{transition},{},{curve}",
                    if segment.same_sense { ".T." } else { ".F." }
                ),
            ));
        }
        Some(self.emitter.emit(
            entity,
            &format!(
                "'',{},{}",
                refs(&segment_refs),
                match self_intersect {
                    Some(true) => ".T.",
                    Some(false) => ".F.",
                    None => ".U.",
                }
            ),
        ))
    }

    pub(crate) fn emit_curve(&mut self, curve_id: &str) -> Option<Ref> {
        if let Some(r) = self.curve_refs.get(curve_id) {
            return Some(*r);
        }
        if self.geometry_emission_depth >= 256 || !self.active_curves.insert(curve_id.to_string()) {
            return None;
        }
        self.geometry_emission_depth += 1;
        let mark = self.emitter.non_finite_mark();
        let result = (|| {
            let geometry = self.curves.get(curve_id)?.geometry.clone();
            let procedural = self.procedural_curves.get(curve_id).map(|procedural| {
                (
                    procedural.id.as_str().to_owned(),
                    procedural.definition().clone(),
                )
            });
            let emitted = procedural.and_then(|(id, definition)| {
                // As a surface replica: the solved carrier, or no edge.
                if let ProceduralCurveDefinition::Replica { transform, .. } = &definition {
                    if !geometry::states_similarity(transform) {
                        return None;
                    }
                }
                let mark = self.emitter.non_finite_mark();
                let reference = self.emit_procedural_curve(&definition);
                if self.emitter.take_non_finite_since(mark) {
                    self.non_finite_constructions.insert(id);
                    return None;
                }
                reference.map(|reference| (id, reference))
            });
            let r = if let Some((id, reference)) = emitted {
                self.written_procedural_curves.insert(id);
                reference
            } else if let CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments,
                self_intersect,
            }) = &geometry
            {
                self.emit_composite("COMPOSITE_CURVE", segments, *self_intersect)?
            } else if let Some((id, helix)) = self.unsolved_helix(curve_id) {
                if self.failed_helix_fits.contains_key(id) {
                    return None;
                }
                let fitted = match helix_nurbs(helix, self.ir.tolerances.linear) {
                    Ok(fitted) => fitted,
                    Err(error) => {
                        self.failed_helix_fits
                            .insert(id.to_owned(), helix_fit_failure(&error));
                        return None;
                    }
                };
                let reference =
                    geometry::curve(&mut self.emitter, &SolvedCurveGeometry::Nurbs(fitted))?;
                self.fitted_helix_curves.insert(id.to_owned());
                reference
            } else if let Some(exact) = self.approximations.exact_intersection(curve_id) {
                let procedural = self.procedural_curves.get(curve_id)?.id.to_string();
                let reference = geometry::curve(&mut self.emitter, &exact)?;
                self.sampled_curves.insert(procedural);
                reference
            } else if let Some(chart) = self.approximations.chart_on_edge_vertices(curve_id) {
                geometry::curve(&mut self.emitter, &chart)?
            } else if geometry::curve_is_supported(&geometry) {
                geometry::curve(&mut self.emitter, geometry.solved()?)?
            } else {
                let procedural = self.procedural_curves.get(curve_id)?.id.to_string();
                let curve = self.approximations.curve(curve_id)?;
                let reference = geometry::curve(&mut self.emitter, &curve)?;
                self.sampled_curves.insert(procedural);
                reference
            };
            Some(r)
        })();
        self.active_curves.remove(curve_id);
        self.geometry_emission_depth -= 1;
        if self.emitter.take_non_finite_since(mark) {
            self.non_finite_carriers.insert(curve_id.to_owned());
            return None;
        }
        if let Some(r) = result {
            self.curve_refs.insert(curve_id.to_string(), r);
        }
        result
    }

    /// Whether `curve` has a STEP carrier: a supported solved carrier, a
    /// helix construction the writer fits, a procedural curve the writer
    /// samples, or a subset of a writable source, which [`Self::emit_curve`]
    /// writes as a `TRIMMED_CURVE` whatever its cache.
    fn curve_is_writable(&mut self, curve: &Curve) -> bool {
        let mut visited = BTreeSet::new();
        let mut current = curve;
        loop {
            if geometry::curve_is_supported(&current.geometry)
                || self.unsolved_helix(current.id.as_str()).is_some()
                || self.approximations.curve(current.id.as_str()).is_some()
            {
                return true;
            }
            let Some(ProceduralCurveDefinition::Subset(subset)) = self
                .procedural_curves
                .get(current.id.as_str())
                .copied()
                .map(ProceduralCurve::definition)
            else {
                return false;
            };
            if !visited.insert(current.id.clone()) {
                return false;
            }
            let Some(source) = self.curves.get(subset.source().as_str()).copied() else {
                return false;
            };
            current = source;
        }
    }

    /// The construction id and helix of a curve whose helix construction
    /// carries no solved carrier.
    fn unsolved_helix(&self, curve_id: &str) -> Option<(&'a str, &'a HelixCurveConstruction)> {
        let curve = self.curves.get(curve_id)?;
        if curve.geometry.solved().is_some() {
            return None;
        }
        let procedural = self.procedural_curves.get(curve_id)?;
        match procedural.definition() {
            ProceduralCurveDefinition::Helix(helix) => Some((procedural.id.as_str(), helix)),
            _ => None,
        }
    }

    /// The construction id and helix of a surface whose helix construction
    /// carries no solved carrier.
    fn unsolved_helix_surface(
        &self,
        surface_id: &str,
    ) -> Option<(&'a str, &'a HelixSurfaceConstruction)> {
        let surface = self.surfaces.get(surface_id)?;
        if surface.geometry.solved().is_some() {
            return None;
        }
        let procedural = self.procedural_surfaces.get(surface_id)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::Helix { construction } => {
                Some((procedural.id.as_str(), construction))
            }
            _ => None,
        }
    }

    /// Whether the writer wrote `surface_id` as a fitted helix surface.
    fn surface_is_fitted_helix(&self, surface_id: &str) -> bool {
        self.procedural_surfaces
            .get(surface_id)
            .is_some_and(|procedural| self.fitted_helix_surfaces.contains(procedural.id.as_str()))
    }

    fn emit_procedural_curve(&mut self, definition: &ProceduralCurveDefinition) -> Option<Ref> {
        match definition {
            ProceduralCurveDefinition::Subset(definition_payload) => {
                let source = definition_payload.source();
                let [start, end] = definition_payload.parameter_range().endpoints();
                let sense = definition_payload.sense();
                {
                    let source = self.emit_curve(source.as_str())?;
                    let (start, end) = if *sense { (start, end) } else { (end, start) };
                    Some(self.emitter.emit(
                        "TRIMMED_CURVE",
                        &format!(
                        "'',{source},(PARAMETER_VALUE({})),(PARAMETER_VALUE({})),{},.PARAMETER.",
                        Emitter::real(start),
                        Emitter::real(end),
                        if *sense { ".T." } else { ".F." }
                    ),
                    ))
                }
            }
            ProceduralCurveDefinition::Replica { source, transform } => {
                let source = self.emit_curve(source.as_str())?;
                let operator = geometry::transformation_operator(&mut self.emitter, *transform)?;
                Some(
                    self.emitter
                        .emit("CURVE_REPLICA", &format!("'',{source},{operator}")),
                )
            }
            ProceduralCurveDefinition::SpatialOffset(definition_payload) => {
                let source = definition_payload.source();
                let distance = definition_payload.distance();
                let reference_direction = definition_payload.reference_direction();
                let self_intersect = definition_payload.self_intersect();
                {
                    let source = self.emit_curve(source.as_str())?;
                    let direction =
                        geometry::direction(&mut self.emitter, (*reference_direction).into());
                    let self_intersect = match self_intersect {
                        Some(true) => ".T.",
                        Some(false) => ".F.",
                        None => ".U.",
                    };
                    Some(self.emitter.emit(
                        "OFFSET_CURVE_3D",
                        &format!(
                            "'',{source},{},{self_intersect},{direction}",
                            Emitter::real(distance.get())
                        ),
                    ))
                }
            }
            _ => None,
        }
    }

    fn pmi_target_refs(&self, target: &PmiTarget) -> Vec<Ref> {
        if let PmiTarget::Edge { edge } = target {
            return self
                .edge_refs
                .get(edge.as_str())
                .cloned()
                .unwrap_or_default();
        }
        let reference = match target {
            PmiTarget::Body { body } => self
                .body_step_refs
                .get(body.as_str())
                .copied()
                .or_else(|| self.body_shape_refs.get(body.as_str()).copied()),
            PmiTarget::Face { face } => self.face_step_refs.get(face.as_str()).copied(),
            PmiTarget::Edge { .. } => None,
            PmiTarget::Vertex { vertex } => self.vertex_refs.get(vertex.as_str()).copied(),
            PmiTarget::Point { point } => self.point_refs.get(point.as_str()).copied(),
            PmiTarget::Curve { curve } => self.curve_refs.get(curve.as_str()).copied(),
            PmiTarget::Product { .. }
            | PmiTarget::Occurrence { .. }
            | PmiTarget::Surface { .. }
            | PmiTarget::Subd { .. }
            | PmiTarget::Tessellation { .. }
            | PmiTarget::Annotation { .. }
            | PmiTarget::Feature { .. }
            | PmiTarget::ViewElement { .. }
            | PmiTarget::External { .. }
            | PmiTarget::Unresolved { .. } => None,
        };
        reference.into_iter().collect()
    }

    /// One aspect that identifies every item of `targets`, or the aspect of
    /// the one unresolved target. A target with no item gives none.
    fn emit_pmi_side(
        &mut self,
        targets: &[cadmpeg_ir::references::InstanceTarget<PmiTarget>],
        pds: Ref,
        representation: Option<Ref>,
        unresolved: &HashMap<String, Ref>,
    ) -> Option<Ref> {
        if let [target] = targets {
            if let Some(source_id) = target.entity.unresolved_text() {
                return unresolved.get(source_id).copied();
            }
        }
        let representation = representation?;
        let items = targets
            .iter()
            .map(|target| self.pmi_target_refs(&target.entity))
            .collect::<Vec<_>>();
        if items.is_empty() || items.iter().any(Vec::is_empty) {
            return None;
        }
        let aspect = self
            .emitter
            .emit("SHAPE_ASPECT", &format!("'','',{pds},.T."));
        for item in items.into_iter().flatten() {
            self.emitter.emit(
                "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                &format!("'','',{aspect},{representation},{item}"),
            );
        }
        Some(aspect)
    }

    fn emit_datum_target(
        &mut self,
        pds: Ref,
        annotation: &cadmpeg_ir::PmiAnnotation,
        form: Option<&DatumTargetForm>,
        identification: Option<&cadmpeg_core::text::NonBlankString>,
    ) -> Ref {
        self.emitter.emit(
            "DATUM_TARGET",
            &format!(
                "{},{},{pds},.F.,{}",
                string(annotation.name.as_deref().unwrap_or("")),
                string(form.map_or("", datum_target_form_text)),
                string(identification.map_or("", |value| value.as_str()))
            ),
        )
    }

    fn emit_pmi(&mut self, context: Ref) {
        if self.ir.model.pmi.is_empty() || !self.schema.supports_semantic_pmi() {
            return;
        }
        let annotations = self.ir.model.pmi.clone();
        let general_definitions = if self.ir.model.pmi.iter().any(|annotation| {
            matches!(
                &annotation.definition,
                PmiDefinition::Dimension(dimension)
                    if matches!(dimension.tolerance, Some(Tolerance::General))
            )
        }) {
            cadmpeg_ir::validate::general_tolerance_contexts(self.ir)
        } else {
            HashMap::new()
        };
        let Some(pds) = self.default_product_definition_shape else {
            return;
        };
        let mut annotation_refs = HashMap::new();
        let mut aspects = HashMap::<String, Ref>::new();
        for annotation in &annotations {
            let zone_targets = match &annotation.definition {
                PmiDefinition::GeometricTolerance { zones, .. } => zones
                    .iter()
                    .flat_map(|zone| &zone.projections)
                    .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            for target in annotation.targets.iter().chain(zone_targets) {
                let Some(source_id) = target.entity.unresolved_text() else {
                    continue;
                };
                aspects.entry(source_id.to_string()).or_insert_with(|| {
                    self.emitter.emit(
                        "SHAPE_ASPECT",
                        &format!("{},'',{pds},.T.", string(source_id)),
                    )
                });
            }
        }
        let mut datum_target_refs = HashMap::<cadmpeg_ir::ids::PmiId, Ref>::new();
        for annotation in &annotations {
            let PmiDefinition::DatumTarget {
                form,
                identification,
                ..
            } = &annotation.definition
            else {
                continue;
            };
            let target_ref =
                self.emit_datum_target(pds, annotation, form.as_ref(), identification.as_ref());
            datum_target_refs.insert(annotation.id.clone(), target_ref);
        }
        let fallback_aspect = self
            .emitter
            .emit("SHAPE_ASPECT", &format!("'PMI target','',{pds},.T."));
        let source_target_ref = |annotation: &cadmpeg_ir::PmiAnnotation| {
            annotation.targets.iter().find_map(|target| {
                target
                    .entity
                    .unresolved_text()
                    .and_then(|source_id| aspects.get(source_id).copied())
            })
        };
        let mut target_items = Vec::new();
        for annotation in &annotations {
            if matches!(&annotation.definition, PmiDefinition::Presentation(_)) {
                continue;
            }
            let further: Vec<_> = match &annotation.definition {
                PmiDefinition::DatumTarget { basis, .. } => basis.iter().collect(),
                PmiDefinition::GeometricTolerance { zones, .. } => zones
                    .iter()
                    .flat_map(|zone| &zone.projections)
                    .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                    .collect(),
                _ => Vec::new(),
            };
            for target in annotation.targets.iter().chain(further) {
                for target_ref in self.pmi_target_refs(&target.entity) {
                    if !target_items.contains(&target_ref) {
                        target_items.push(target_ref);
                    }
                }
            }
        }
        let target_representation = (!target_items.is_empty()).then(|| {
            self.emitter.emit(
                "SHAPE_REPRESENTATION",
                &format!("'PMI geometric targets',{},{context}", refs(&target_items)),
            )
        });
        let mut annotation_aspects = HashMap::new();
        let mut all_around_annotations = HashSet::new();
        let mut unsupported_all_around = HashSet::new();
        for annotation in &annotations {
            if is_location(annotation) {
                continue;
            }
            let modifiers = match &annotation.definition {
                PmiDefinition::GeometricTolerance { modifiers, .. } => modifiers.as_slice(),
                PmiDefinition::Dimension(_)
                | PmiDefinition::Datum { .. }
                | PmiDefinition::DatumTarget { .. } => &[],
                _ => continue,
            };
            let entity = match &annotation.definition {
                PmiDefinition::Datum { .. } => "DATUM_FEATURE",
                _ => "SHAPE_ASPECT",
            };
            let mut components = Vec::new();
            let mut seen = HashSet::new();
            for target in annotation.targets.iter().map(|target| &target.entity) {
                for item in self.pmi_target_refs(target) {
                    if seen.insert(item) {
                        components.push(item);
                    }
                }
            }
            if modifiers
                .iter()
                .any(|modifier| modifier.eq_ignore_ascii_case("all_around"))
            {
                all_around_annotations.insert(annotation.id.clone());
                let Some(representation) = target_representation.filter(|_| components.len() >= 2)
                else {
                    unsupported_all_around.insert(annotation.id.clone());
                    self.loss(StepLossCode::PmiAllAroundComponentsUnresolved, format!(
                        "all-around tolerance '{}' has fewer than two distinct writable geometric components",
                        annotation.id,
                    ));
                    continue;
                };
                let scope = self.emitter.emit(
                    "ALL_AROUND_SHAPE_ASPECT",
                    &format!(
                        "{},'',{pds},.T.",
                        string(annotation.name.as_deref().unwrap_or(""))
                    ),
                );
                for item in components {
                    let member = self
                        .emitter
                        .emit("SHAPE_ASPECT", &format!("'','',{pds},.T."));
                    self.emitter.emit(
                        "SHAPE_ASPECT_RELATIONSHIP",
                        &format!("'','',{scope},{member}"),
                    );
                    self.emitter.emit(
                        "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                        &format!("'','',{member},{representation},{item}"),
                    );
                }
                annotation_aspects.insert(annotation.id.clone(), scope);
            } else if !components.is_empty() && source_target_ref(annotation).is_none() {
                let aspect = self.emitter.emit(
                    entity,
                    &format!(
                        "{},'',{pds},.T.",
                        string(annotation.name.as_deref().unwrap_or(""))
                    ),
                );
                annotation_aspects.insert(annotation.id.clone(), aspect);
            }
        }
        let target_ref = |annotation: &cadmpeg_ir::PmiAnnotation| {
            annotation_aspects
                .get(&annotation.id)
                .copied()
                .or_else(|| source_target_ref(annotation))
        };
        let mut targets_exact_by_annotation = HashMap::new();
        for annotation in &annotations {
            let semantic = !matches!(&annotation.definition, PmiDefinition::Presentation(_));
            let definition = target_ref(annotation).unwrap_or(fallback_aspect);
            let mut exact = annotation.unstated.is_none();
            for target in annotation.targets.iter().map(|target| &target.entity) {
                if matches!(target, PmiTarget::Annotation { .. }) && annotation.targets.len() == 1 {
                    continue;
                }
                let identified_items = self.pmi_target_refs(target);
                if identified_items.is_empty() {
                    if !matches!(target, PmiTarget::Unresolved { .. }) {
                        exact = false;
                    }
                    continue;
                }
                let Some(used_representation) = target_representation else {
                    exact = false;
                    continue;
                };
                if is_location(annotation) {
                    continue;
                }
                if semantic && !all_around_annotations.contains(&annotation.id) {
                    for identified_item in identified_items {
                        self.emitter.emit(
                            "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                            &format!("'','',{definition},{used_representation},{identified_item}"),
                        );
                    }
                } else if !semantic {
                    exact = false;
                }
            }
            if let PmiDefinition::DatumTarget { basis, .. } = &annotation.definition {
                let datum_target = datum_target_refs.get(&annotation.id).copied();
                if let (Some(feature), Some(datum_target)) = (target_ref(annotation), datum_target)
                {
                    self.emitter.emit(
                        "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP",
                        &format!("'','',{feature},{datum_target}"),
                    );
                }
                for target in basis {
                    let items = self.pmi_target_refs(&target.entity);
                    exact &= !items.is_empty();
                    for item in items {
                        let (Some(datum_target), Some(representation)) =
                            (datum_target, target_representation)
                        else {
                            continue;
                        };
                        self.emitter.emit(
                            "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                            &format!("'','',{datum_target},{representation},{item}"),
                        );
                    }
                }
            }
            targets_exact_by_annotation.insert(annotation.id.clone(), exact);
        }
        let targets_exact = |annotation: &cadmpeg_ir::PmiAnnotation| {
            targets_exact_by_annotation
                .get(&annotation.id)
                .copied()
                .unwrap_or(false)
        };

        for annotation in &annotations {
            if let PmiDefinition::Datum { identification } = &annotation.definition {
                let datum = self.emitter.emit(
                    "DATUM",
                    &format!(
                        "{},$,{pds},.F.,{}",
                        string(annotation.name.as_deref().unwrap_or("")),
                        string(identification.as_ref().map_or("", |value| value.as_str()))
                    ),
                );
                if let Some(feature) = target_ref(annotation) {
                    self.emitter.emit(
                        "SHAPE_ASPECT_RELATIONSHIP",
                        &format!("'','',{feature},{datum}"),
                    );
                }
                annotation_refs.insert(annotation.id.clone(), datum);
                self.written_pmi += usize::from(targets_exact(annotation));
            }
        }
        for annotation in &annotations {
            let PmiDefinition::DatumTarget {
                form,
                datum,
                placement,
                movable,
                ..
            } = &annotation.definition
            else {
                continue;
            };
            let named = datum
                .as_ref()
                .map(|datum| annotation_refs.get(datum).copied());
            if let (Some(Some(datum)), Some(target)) =
                (named, datum_target_refs.get(&annotation.id))
            {
                self.emitter.emit(
                    "SHAPE_ASPECT_RELATIONSHIP",
                    &format!("'','datum target',{target},{datum}"),
                );
            }
            let exact = named != Some(None)
                && placement.is_none()
                && movable.is_none()
                && form.as_ref().is_none_or(datum_target_form_is_unsized);
            self.written_pmi += usize::from(exact && targets_exact(annotation));
        }
        for annotation in &annotations {
            if let PmiDefinition::DatumSystem { references } = &annotation.definition {
                let mut groups = BTreeMap::<(u32, Option<u32>), Vec<_>>::new();
                for reference in references.as_slice() {
                    groups
                        .entry((reference.precedence.get(), reference.common_group))
                        .or_default()
                        .push(reference);
                }
                let compartments = groups
                    .values()
                    .filter_map(|group| {
                        let first = group.first()?;
                        let datum_refs = group
                            .iter()
                            .map(|reference| annotation_refs.get(&reference.datum).copied())
                            .collect::<Option<Vec<_>>>()?;
                        let (datum, modifiers) = if first.common_group.is_some() {
                            let elements = group
                                .iter()
                                .zip(datum_refs)
                                .map(|(reference, datum)| {
                                    let modifiers =
                                        self.emit_datum_modifiers(&reference.modifiers)?;
                                    Some(self.emitter.emit(
                                        "DATUM_REFERENCE_ELEMENT",
                                        &format!("'',$,{pds},.F.,{datum},({modifiers})"),
                                    ))
                                })
                                .collect::<Option<Vec<_>>>()?;
                            (
                                format!("COMMON_DATUM_LIST({})", refs(&elements)),
                                String::new(),
                            )
                        } else {
                            (
                                datum_refs.first()?.to_string(),
                                self.emit_datum_modifiers(&first.modifiers)?,
                            )
                        };
                        Some(self.emitter.emit(
                            "DATUM_REFERENCE_COMPARTMENT",
                            &format!("'',$,{pds},.F.,{datum},({modifiers})"),
                        ))
                    })
                    .collect::<Vec<_>>();
                let complete = compartments.len() == groups.len();
                if compartments.is_empty() {
                    continue;
                }
                let system = self.emitter.emit(
                    "DATUM_SYSTEM",
                    &format!(
                        "{},'',{pds},.F.,{}",
                        string(annotation.name.as_deref().unwrap_or("")),
                        refs(&compartments)
                    ),
                );
                annotation_refs.insert(annotation.id.clone(), system);
                self.written_pmi += usize::from(targets_exact(annotation) && complete);
            }
        }
        let is_dimension = |annotation: &&cadmpeg_ir::PmiAnnotation| {
            matches!(annotation.definition, PmiDefinition::Dimension(_))
        };
        let dimensions = annotations.iter().filter(is_dimension);
        let others = annotations
            .iter()
            .filter(|annotation| !is_dimension(annotation));
        for annotation in dimensions.chain(others) {
            match &annotation.definition {
                PmiDefinition::Dimension(relation) => {
                    let dimension = &relation.dimension;
                    let nominal = relation.literal_nominal();
                    let tolerance = relation.tolerance.as_ref();
                    let quantity = relation.quantity().unwrap_or(PmiQuantity::Length);
                    // An area is not a length. Ordinate and extent have no
                    // characteristic entity mapped here. Angular is written as
                    // ANGULAR_SIZE until the size-or-location map exists.
                    if quantity == PmiQuantity::Area
                        || matches!(
                            dimension,
                            PmiDimensionKind::Ordinate
                                | PmiDimensionKind::Extent
                                | PmiDimensionKind::Area { .. }
                        )
                    {
                        continue;
                    }
                    let aspect = target_ref(annotation).unwrap_or(fallback_aspect);
                    let mut sides = None;
                    if is_location(annotation) {
                        let divided = relation
                            .first_side
                            .and_then(|side| usize::try_from(side.get()).ok())
                            .and_then(|side| annotation.targets.split_at_checked(side));
                        let Some((first, second)) = divided else {
                            continue;
                        };
                        let mut side = |targets| {
                            self.emit_pmi_side(targets, pds, target_representation, &aspects)
                        };
                        let (Some(first), Some(second)) = (side(first), side(second)) else {
                            continue;
                        };
                        sides = Some((first, second));
                    }
                    let (relating, related) = sides.unwrap_or((aspect, aspect));
                    let name = annotation.name.as_deref().unwrap_or("");
                    let (entity, assumed) = match dimension {
                        PmiDimensionKind::Size => ("DIMENSIONAL_SIZE", false),
                        PmiDimensionKind::Location => ("DIMENSIONAL_LOCATION", false),
                        PmiDimensionKind::DirectedLocation => {
                            ("DIRECTED_DIMENSIONAL_LOCATION", false)
                        }
                        PmiDimensionKind::Angular => ("ANGULAR_SIZE", true),
                        PmiDimensionKind::AngularSize => (
                            "ANGULAR_SIZE",
                            relation.angle_selection != Some(AngleSelection::Small),
                        ),
                        PmiDimensionKind::AngularLocation => (
                            "ANGULAR_LOCATION",
                            relation.angle_selection != Some(AngleSelection::Small),
                        ),
                        PmiDimensionKind::Linear
                        | PmiDimensionKind::CurveLength { .. }
                        | PmiDimensionKind::Other(_) => ("DIMENSIONAL_SIZE", true),
                        // AP242 represents diameter and radius as a
                        // DIMENSIONAL_SIZE whose name identifies the size
                        // category; DIAMETER_SIZE and RADIUS_SIZE are not
                        // entity types.
                        PmiDimensionKind::Diameter
                        | PmiDimensionKind::Radius
                        | PmiDimensionKind::SphericalDiameter
                        | PmiDimensionKind::SphericalRadius => ("DIMENSIONAL_SIZE", false),
                        PmiDimensionKind::Ordinate
                        | PmiDimensionKind::Extent
                        | PmiDimensionKind::Area { .. } => continue,
                    };
                    let characteristic_name = match dimension {
                        PmiDimensionKind::Diameter => "diameter",
                        PmiDimensionKind::Radius => "radius",
                        PmiDimensionKind::SphericalDiameter => "spherical diameter",
                        PmiDimensionKind::SphericalRadius => "spherical radius",
                        _ => name,
                    };
                    let parameters = match dimension {
                        PmiDimensionKind::Location | PmiDimensionKind::DirectedLocation => {
                            format!("{},$,{relating},{related}", string(characteristic_name))
                        }
                        PmiDimensionKind::Angular | PmiDimensionKind::AngularSize => {
                            format!("{aspect},{},.SMALL.", string(characteristic_name))
                        }
                        PmiDimensionKind::AngularLocation => {
                            format!(
                                "{},$,{relating},{related},.SMALL.",
                                string(characteristic_name)
                            )
                        }
                        _ => format!("{aspect},{}", string(characteristic_name)),
                    };
                    let characteristic = self.emitter.emit(entity, &parameters);
                    let limits_display = annotation
                        .source_settings
                        .get("step:tolerance_display")
                        .is_some_and(|value| {
                            matches!(value, NativeOption::Text(Dimension::Literal(text)) if text.as_str() == "limits")
                        });
                    let mut items = match (nominal, tolerance) {
                        (Some(value), Some(Tolerance::Deviations(deviations)))
                            if limits_display =>
                        {
                            let limit = |deviation: cadmpeg_ir::scalar::FiniteReal| {
                                PmiValue::new(value.value.get() + deviation.get(), quantity)
                            };
                            let mut items =
                                vec![self
                                    .emit_pmi_measure_representation_item(value, "nominal value")];
                            if let (Some(lower), Some(upper)) =
                                (limit(deviations.lower), limit(deviations.upper))
                            {
                                items.push(
                                    self.emit_pmi_measure_representation_item(lower, "lower limit"),
                                );
                                items.push(
                                    self.emit_pmi_measure_representation_item(upper, "upper limit"),
                                );
                            }
                            items
                        }
                        _ => {
                            let mut items: Vec<_> = nominal
                                .map(|value| self.emit_pmi_measure_representation_item(value, name))
                                .into_iter()
                                .collect();
                            let native_limit = |key: &str| match annotation.native_options.get(key)
                            {
                                Some(NativeOption::Length(Dimension::Literal(value))) => {
                                    PmiValue::new(value.get(), PmiQuantity::Length)
                                }
                                Some(NativeOption::Angle(Dimension::Literal(value))) => {
                                    PmiValue::new(value.get(), PmiQuantity::Angle)
                                }
                                Some(NativeOption::Real(Dimension::Literal(value))) => {
                                    Some(PmiValue::from_parts(*value, PmiQuantity::Ratio))
                                }
                                _ => None,
                            };
                            if let (None, Some(lower), Some(upper)) = (
                                nominal,
                                native_limit("step:lower_limit"),
                                native_limit("step:upper_limit"),
                            ) {
                                items.push(
                                    self.emit_pmi_measure_representation_item(lower, "lower limit"),
                                );
                                items.push(
                                    self.emit_pmi_measure_representation_item(upper, "upper limit"),
                                );
                            }
                            items
                        }
                    };
                    if matches!(tolerance, Some(Tolerance::Basic)) {
                        items.push(self.emitter.emit(
                            "DESCRIPTIVE_REPRESENTATION_ITEM",
                            "'dimensional note','theoretical'",
                        ));
                    }
                    let mut secondary_modifiers = Vec::new();
                    for modifier in &relation.modifiers {
                        let note = match modifier {
                            DimensionModifier::Reference => "auxiliary",
                            DimensionModifier::Statistical => "statistical",
                            DimensionModifier::ControlledRadius => "controlled radius",
                            DimensionModifier::Envelope => "envelope requirement",
                            DimensionModifier::Independency => "independency",
                            DimensionModifier::Other(text) => text.as_str(),
                        };
                        let item = self.emitter.emit(
                            "DESCRIPTIVE_REPRESENTATION_ITEM",
                            &format!("'dimensional note',{}", string(note)),
                        );
                        if matches!(modifier, DimensionModifier::Reference) {
                            items.push(item);
                        } else {
                            secondary_modifiers.push(item);
                        }
                    }
                    if !secondary_modifiers.is_empty() {
                        items.push(self.emitter.emit(
                            "COMPOUND_REPRESENTATION_ITEM",
                            &format!("'dimensional note',{}", refs(&secondary_modifiers)),
                        ));
                    }
                    if !items.is_empty() {
                        let representation = self.emitter.emit(
                            "SHAPE_DIMENSION_REPRESENTATION",
                            &format!("'',{},{context}", refs(&items)),
                        );
                        self.emitter.emit(
                            "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION",
                            &format!("{characteristic},{representation}"),
                        );
                    }
                    let deviations = match tolerance {
                        Some(Tolerance::Deviations(deviations)) if !limits_display => {
                            Some(deviations)
                        }
                        Some(Tolerance::Fit {
                            deviations:
                                Some(
                                    FitDeviations::Cell(deviations)
                                    | FitDeviations::Own(deviations)
                                    | FitDeviations::Unchecked(deviations),
                                ),
                            ..
                        }) => Some(deviations),
                        _ => None,
                    };
                    if let Some(deviations) = deviations {
                        let upper_first = annotation
                            .source_settings
                            .get("step:tol_order")
                            .is_some_and(|value| {
                                matches!(value, NativeOption::Text(Dimension::Literal(text)) if text.as_str() == "upper_lower")
                            });
                        let (first, second) = if upper_first {
                            (deviations.upper, deviations.lower)
                        } else {
                            (deviations.lower, deviations.upper)
                        };
                        let first = self.emit_pmi_measure(PmiValue::from_parts(first, quantity));
                        let second = self.emit_pmi_measure(PmiValue::from_parts(second, quantity));
                        let tolerance = self
                            .emitter
                            .emit("TOLERANCE_VALUE", &format!("{first},{second}"));
                        self.emitter.emit(
                            "PLUS_MINUS_TOLERANCE",
                            &format!("{tolerance},{characteristic}"),
                        );
                    }
                    if let Some(Tolerance::Fit { fit, .. }) = tolerance {
                        let form_variance = match fit.zone {
                            FitZone::Hole => fit.form_variance.as_str().to_ascii_uppercase(),
                            FitZone::Shaft => fit.form_variance.as_str().to_ascii_lowercase(),
                        };
                        let zone_variance =
                            match annotation.native_options.get("step:zone_variance") {
                                Some(NativeOption::Text(Dimension::Literal(text))) => text.as_str(),
                                _ => "",
                            };
                        let source = match &fit.source {
                            Some(FitStandard::Iso286) => "ISO 286",
                            Some(FitStandard::AnsiB41) => "ANSI B4.1",
                            Some(FitStandard::Native(name)) => name.as_str(),
                            None => "",
                        };
                        let fit = self.emitter.emit(
                            "LIMITS_AND_FITS",
                            &format!(
                                "{},{},{},{}",
                                string(&form_variance),
                                string(zone_variance),
                                string(fit.grade.as_str()),
                                string(source)
                            ),
                        );
                        self.emitter
                            .emit("PLUS_MINUS_TOLERANCE", &format!("{fit},{characteristic}"));
                    }
                    if let Some(Tolerance::General) = tolerance {
                        self.losses
                            .push(cadmpeg_ir::codec::write::general_tolerance_dropped(
                                "STEP",
                                annotation.id.as_str(),
                                general_definitions.get(annotation.id.as_str()).copied(),
                            ));
                    }
                    annotation_refs.insert(annotation.id.clone(), characteristic);
                    let nominal_exact = relation.nominal.is_none() || nominal.is_some();
                    let sides_written = relation.first_side.is_none() || is_location(annotation);
                    let written_whole = sides_written
                        && relation.decimals.is_none()
                        && relation.along.is_none()
                        && matches!(relation.angle_selection, None | Some(AngleSelection::Small))
                        && !matches!(dimension, PmiDimensionKind::CurveLength { path } if !path.is_empty());
                    self.written_pmi +=
                        usize::from(targets_exact(annotation) && nominal_exact && written_whole);
                    self.assumed_dimension_kinds += usize::from(assumed);
                }
                PmiDefinition::GeometricTolerance {
                    tolerance,
                    magnitude,
                    defined_unit,
                    defined_area_unit,
                    defined_area_second_unit,
                    datum_system,
                    modifiers,
                    displacement,
                    maximum_upper,
                    composite_of,
                    zones,
                } => {
                    if unsupported_all_around.contains(&annotation.id) {
                        continue;
                    }
                    if zones
                        .iter()
                        .flat_map(|zone| &zone.projections)
                        .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                        .any(|target| {
                            let unresolved = target.entity.unresolved_text();
                            unresolved.is_some_and(|source_id| !aspects.contains_key(source_id))
                        })
                    {
                        continue;
                    }
                    let kind_exact = !matches!(tolerance, GeometricToleranceKind::Other(value) if value.as_str() != "geometric_tolerance");
                    let entity = match tolerance {
                        GeometricToleranceKind::Straightness => "STRAIGHTNESS_TOLERANCE",
                        GeometricToleranceKind::Flatness => "FLATNESS_TOLERANCE",
                        GeometricToleranceKind::Roundness => "ROUNDNESS_TOLERANCE",
                        GeometricToleranceKind::Cylindricity => "CYLINDRICITY_TOLERANCE",
                        GeometricToleranceKind::Coaxiality => "COAXIALITY_TOLERANCE",
                        GeometricToleranceKind::LineProfile => "LINE_PROFILE_TOLERANCE",
                        GeometricToleranceKind::SurfaceProfile => "SURFACE_PROFILE_TOLERANCE",
                        GeometricToleranceKind::Angularity => "ANGULARITY_TOLERANCE",
                        GeometricToleranceKind::Perpendicularity => "PERPENDICULARITY_TOLERANCE",
                        GeometricToleranceKind::Parallelism => "PARALLELISM_TOLERANCE",
                        GeometricToleranceKind::Position => "POSITION_TOLERANCE",
                        GeometricToleranceKind::Concentricity => "CONCENTRICITY_TOLERANCE",
                        GeometricToleranceKind::Symmetry => "SYMMETRY_TOLERANCE",
                        GeometricToleranceKind::CircularRunout => "CIRCULAR_RUNOUT_TOLERANCE",
                        GeometricToleranceKind::TotalRunout => "TOTAL_RUNOUT_TOLERANCE",
                        GeometricToleranceKind::Other(_) => continue,
                    };
                    let aspect = match &annotation.targets[..] {
                        [cadmpeg_ir::references::InstanceTarget {
                            entity: PmiTarget::Annotation { annotation },
                            ..
                        }] => annotation_refs.get(annotation).copied(),
                        targets => target_ref(annotation).or_else(|| {
                            let elsewhere = targets.iter().any(|target| {
                                matches!(
                                    target.entity,
                                    PmiTarget::Annotation { .. } | PmiTarget::Tessellation { .. }
                                )
                            });
                            (!elsewhere).then_some(fallback_aspect)
                        }),
                    };
                    let Some(aspect) = aspect else {
                        continue;
                    };
                    let modifier_values = Self::emit_geometric_tolerance_modifiers(modifiers);
                    let has_modifiers = modifiers
                        .iter()
                        .any(|modifier| !modifier.eq_ignore_ascii_case("all_around"));
                    if has_modifiers && modifier_values.is_none() {
                        continue;
                    }
                    let area_unit =
                        Self::emit_geometric_tolerance_area_unit(defined_area_unit.as_deref());
                    if defined_area_unit.is_some() && area_unit.is_none()
                        || defined_area_second_unit.is_some() && area_unit.is_none()
                    {
                        continue;
                    }
                    let datum_ref = datum_system
                        .as_ref()
                        .and_then(|id| annotation_refs.get(id).copied());
                    if datum_system.is_some() && datum_ref.is_none() {
                        continue;
                    }
                    let measure = self.emit_pmi_measure(magnitude.get());
                    let tolerance_ref = if datum_ref.is_none()
                        && !has_modifiers
                        && defined_unit.is_none()
                        && area_unit.is_none()
                        && displacement.is_none()
                        && maximum_upper.is_none()
                    {
                        self.emitter.emit(
                            entity,
                            &format!(
                                "{},'',{measure},{aspect}",
                                string(annotation.name.as_deref().unwrap_or(""))
                            ),
                        )
                    } else {
                        let mut parts = vec![format!(
                            "GEOMETRIC_TOLERANCE({},{},{measure},{aspect})",
                            string(annotation.name.as_deref().unwrap_or("")),
                            "''"
                        )];
                        if area_unit.is_some() || defined_unit.is_some() {
                            let defined_unit = defined_unit.as_ref().map_or_else(
                                || "$".into(),
                                |unit| self.emit_pmi_measure(*unit).to_string(),
                            );
                            parts.push(format!(
                                "GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT({defined_unit})"
                            ));
                        }
                        if let Some(area_unit) = area_unit {
                            let second_unit = defined_area_second_unit.as_ref().map_or_else(
                                || "$".into(),
                                |unit| self.emit_pmi_measure(*unit).to_string(),
                            );
                            parts.push(format!(
                                "GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT(.{area_unit}.,{second_unit})"
                            ));
                        }
                        if let Some(datum) = datum_ref {
                            parts.push(format!(
                                "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE(({datum}))"
                            ));
                        }
                        if let Some(modifiers) = modifier_values {
                            parts
                                .push(format!("GEOMETRIC_TOLERANCE_WITH_MODIFIERS(({modifiers}))"));
                        }
                        if let Some(displacement) = displacement {
                            let value = self.emit_pmi_measure(PmiValue::from_parts(
                                displacement.magnitude(),
                                PmiQuantity::Length,
                            ));
                            parts.push(format!("UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE({value})"));
                        }
                        if let Some(maximum) = maximum_upper {
                            let value = self.emit_pmi_measure(PmiValue::from_parts(
                                maximum.magnitude(),
                                PmiQuantity::Length,
                            ));
                            parts.push(format!(
                                "GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE({value})"
                            ));
                        }
                        parts.push(format!("{entity}()"));
                        parts.sort();
                        self.emitter
                            .emit_raw("GEOMETRIC_TOLERANCE", &format!("({})", parts.join(" ")))
                    };
                    annotation_refs.insert(annotation.id.clone(), tolerance_ref);
                    let mut projections_exact = true;
                    for zone in zones {
                        let form_name = match &zone.form {
                            ToleranceZoneForm::CylindricalOrCircular => "cylindrical or circular",
                            ToleranceZoneForm::Spherical => "spherical",
                            ToleranceZoneForm::Other(name) => name.as_str(),
                        };
                        let form = self.emitter.emit("TOLERANCE_ZONE_FORM", &string(form_name));
                        let zone_ref = self.emitter.emit(
                            "TOLERANCE_ZONE",
                            &format!("'','',{pds},.F.,({tolerance_ref}),{form}"),
                        );
                        for projection in &zone.projections {
                            let mut side = |targets| {
                                self.emit_pmi_side(targets, pds, target_representation, &aspects)
                            };
                            let boundaries = projection.boundaries.chunks(1).map(&mut side);
                            let boundaries = boundaries.collect::<Option<Vec<_>>>();
                            let (Some(boundaries), Some(end)) = (boundaries, side(&projection.end))
                            else {
                                projections_exact = false;
                                continue;
                            };
                            let length = self.emit_pmi_measure(PmiValue::from_parts(
                                projection.length.magnitude(),
                                PmiQuantity::Length,
                            ));
                            let mut args =
                                format!("{zone_ref},{},{end},{length}", refs(&boundaries));
                            let entity = if let Some(offset) = projection.offset {
                                let offset = self.emit_pmi_measure(PmiValue::from_parts(
                                    offset.magnitude(),
                                    PmiQuantity::Length,
                                ));
                                args.push(',');
                                args.push_str(&offset.to_string());
                                "PROJECTED_ZONE_DEFINITION_WITH_OFFSET"
                            } else {
                                "PROJECTED_ZONE_DEFINITION"
                            };
                            self.emitter.emit(entity, &args);
                        }
                    }
                    self.written_pmi += usize::from(
                        targets_exact(annotation)
                            && kind_exact
                            && projections_exact
                            && composite_of.is_none(),
                    );
                }
                PmiDefinition::Datum { .. }
                | PmiDefinition::DatumSystem { .. }
                | PmiDefinition::DatumTarget { .. }
                | PmiDefinition::Presentation(_) => {}
            }
        }
        let mut presentation_items = Vec::new();
        let mut presentation_semantics = Vec::new();
        let mut hidden_presentation_items = Vec::new();
        for annotation in &annotations {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            let (Some(text), Some(Placement::Plane { plane, .. })) = (
                presentation.text.as_deref(),
                presentation.placement.as_ref(),
            ) else {
                continue;
            };
            if !annotation.targets.is_empty() {
                continue;
            }
            let Some(frame) = plane.proper_rigid_frame() else {
                continue;
            };
            let rows = plane.rows();
            let placement = geometry::placement(
                &mut self.emitter,
                cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]),
                *frame.axis(),
                *frame.reference(),
            );
            let font_source = self.emitter.emit("EXTERNAL_SOURCE", "'ISO 3098'");
            let font = self.emitter.emit(
                "EXTERNALLY_DEFINED_TEXT_FONT",
                &format!("IDENTIFIER('ISO 3098'),{font_source}"),
            );
            let literal = self.emitter.emit(
                "TEXT_LITERAL",
                &format!("{},{placement},'left',.RIGHT.,{font}", string(text)),
            );
            let semantic_refs = presentation
                .semantics
                .iter()
                .filter_map(|semantic| annotation_refs.get(semantic).copied())
                .collect::<Vec<_>>();
            if semantic_refs.len() != presentation.semantics.len() {
                continue;
            }
            let style = self
                .emitter
                .emit("PRESENTATION_STYLE_ASSIGNMENT", "(.NULL.)");
            let occurrence = self.emitter.emit(
                "ANNOTATION_TEXT_OCCURRENCE",
                &format!(
                    "{},{},{literal}",
                    string(annotation.name.as_deref().unwrap_or("")),
                    refs(&[style])
                ),
            );
            presentation_items.push(occurrence);
            if annotation.visible == Some(false) {
                hidden_presentation_items.push(occurrence);
            }
            presentation_semantics.push((occurrence, semantic_refs));
            annotation_refs.insert(annotation.id.clone(), occurrence);
            self.written_pmi += usize::from(annotation.unstated.is_none());
        }
        if !presentation_items.is_empty() {
            let model = self.emitter.emit(
                "DRAUGHTING_MODEL",
                &format!(
                    "'PMI presentation',{}, {context}",
                    refs(&presentation_items)
                ),
            );
            for (occurrence, semantics) in presentation_semantics {
                for semantic in semantics {
                    self.emitter.emit(
                        "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                        &format!("'','',{semantic},{model},{occurrence}"),
                    );
                }
            }
        }
        if !hidden_presentation_items.is_empty() {
            if self.schema.supports_visibility() {
                self.emitter
                    .emit("INVISIBILITY", &refs(&hidden_presentation_items));
            } else {
                self.loss(
                    StepLossCode::HiddenPmiVisibilityUnsupported,
                    format!(
                        "{} hidden PMI annotation visibility assignment(s) are unsupported \
                         by {}; this write target does not emit INVISIBILITY",
                        hidden_presentation_items.len(),
                        self.schema.file_schema()
                    ),
                );
            }
        }
        for (annotation, reference) in annotation_refs {
            self.pmi_step_refs
                .insert(annotation.into_string(), reference);
        }
    }

    fn emit_datum_modifiers(&mut self, source: &[String]) -> Option<String> {
        const SIMPLE: &[&str] = &[
            "free_state",
            "basic",
            "translation",
            "least_material_requirement",
            "maximum_material_requirement",
            "point",
            "line",
            "plane",
            "orientation",
            "any_cross_section",
            "any_longitudinal_section",
            "contacting_feature",
            "distance_variable",
            "degree_of_freedom_constraint_x",
            "degree_of_freedom_constraint_y",
            "degree_of_freedom_constraint_z",
            "degree_of_freedom_constraint_u",
            "degree_of_freedom_constraint_v",
            "degree_of_freedom_constraint_w",
            "minor_diameter",
            "major_diameter",
            "pitch_diameter",
        ];
        const WITH_VALUE: &[&str] = &[
            "circular_or_cylindrical",
            "spherical",
            "distance",
            "projected",
        ];
        enum Modifier {
            Simple(String),
            WithValue {
                kind: String,
                value: cadmpeg_ir::PmiValue,
            },
        }
        let parsed = source
            .iter()
            .map(|modifier| {
                if let Some((kind, value)) = modifier.split_once(':') {
                    let kind = kind.to_ascii_lowercase();
                    let value = cadmpeg_ir::PmiValue::new(
                        value.parse::<f64>().ok()?,
                        cadmpeg_ir::PmiQuantity::Length,
                    )?;
                    WITH_VALUE
                        .contains(&kind.as_str())
                        .then_some(Modifier::WithValue { kind, value })
                } else {
                    let modifier = modifier.to_ascii_lowercase();
                    SIMPLE
                        .contains(&modifier.as_str())
                        .then_some(Modifier::Simple(modifier))
                }
            })
            .collect::<Option<Vec<_>>>()?;
        let mut modifiers = Vec::new();
        for modifier in parsed {
            match modifier {
                Modifier::WithValue { kind, value } => {
                    let measure = self.emit_pmi_measure(value);
                    modifiers.push(
                        self.emitter
                            .emit(
                                "DATUM_REFERENCE_MODIFIER_WITH_VALUE",
                                &format!(".{}.,{measure}", kind.to_ascii_uppercase()),
                            )
                            .to_string(),
                    );
                }
                Modifier::Simple(modifier) => {
                    modifiers.push(format!(".{}.", modifier.to_ascii_uppercase()));
                }
            }
        }
        Some(modifiers.join(","))
    }

    fn emit_geometric_tolerance_modifiers(source: &[String]) -> Option<String> {
        const SUPPORTED: &[&str] = &[
            "any_cross_section",
            "associated_least_square_feature",
            "associated_maximum_inscribed_feature",
            "associated_minimum_inscribed_feature",
            "associated_minmax_feature",
            "associated_tangent_feature",
            "circle_a",
            "common_zone",
            "continuous_features",
            "derived_feature",
            "each_element",
            "each_radial_element",
            "free_state",
            "individually",
            "least_material_requirement",
            "line_element",
            "major_diameter",
            "maximum_material_requirement",
            "minor_diameter",
            "not_convex",
            "offset_zone",
            "peak_height",
            "pitch_diameter",
            "reciprocity_requirement",
            "reference_least_square_feature_with_external_material_constraint",
            "reference_least_square_feature_with_internal_material_constraint",
            "reference_least_square_feature_without_constraint",
            "reference_maximum_inscribed_feature",
            "reference_minimax_feature_with_external_material_constraint",
            "reference_minimax_feature_with_internal_material_constraint",
            "reference_minimax_feature_without_constraint",
            "reference_minimum_circumscribed_feature",
            "separate_requirement",
            "separate_zones",
            "standard_deviation",
            "statistical_tolerance",
            "stock",
            "tangent_plane",
            "total_range_deviations",
            "united_feature",
            "unspecified_angular_tolerance_zone_offset",
            "unspecified_linear_tolerance_zone_offset",
            "valley_depth",
            "variable_angle",
        ];
        source
            .iter()
            .filter(|modifier| !modifier.eq_ignore_ascii_case("all_around"))
            .map(|modifier| {
                let normalized = modifier.to_ascii_lowercase();
                SUPPORTED
                    .contains(&normalized.as_str())
                    .then(|| format!(".{}.", normalized.to_ascii_uppercase()))
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|modifiers| (!modifiers.is_empty()).then(|| modifiers.join(",")))
    }

    fn emit_geometric_tolerance_area_unit(source: Option<&str>) -> Option<String> {
        let source = source?;
        matches!(
            source.to_ascii_lowercase().as_str(),
            "circular" | "square" | "rectangular" | "cylindrical" | "spherical"
        )
        .then(|| source.to_ascii_lowercase())
    }

    fn emit_pmi_measure(&mut self, value: cadmpeg_ir::PmiValue) -> Ref {
        let (entity, typed, unit) = match value.quantity {
            PmiQuantity::Length => (
                "LENGTH_MEASURE_WITH_UNIT",
                "LENGTH_MEASURE",
                self.emit_length_unit(),
            ),
            PmiQuantity::Angle => (
                "PLANE_ANGLE_MEASURE_WITH_UNIT",
                "PLANE_ANGLE_MEASURE",
                self.emit_angle_unit(),
            ),
            PmiQuantity::Ratio => ("MEASURE_WITH_UNIT", "RATIO_MEASURE", self.emit_ratio_unit()),
            PmiQuantity::Area => {
                let length = self.emit_length_unit();
                let element = self
                    .emitter
                    .emit("DERIVED_UNIT_ELEMENT", &format!("{length},2."));
                (
                    "MEASURE_WITH_UNIT",
                    "AREA_MEASURE",
                    self.emitter.emit("DERIVED_UNIT", &format!("({element})")),
                )
            }
        };
        self.emitter.emit(
            entity,
            &format!("{typed}({}),{unit}", Emitter::real(value.value.get())),
        )
    }

    fn emit_pmi_measure_representation_item(
        &mut self,
        value: cadmpeg_ir::PmiValue,
        name: &str,
    ) -> Ref {
        let (typed, unit) = match value.quantity {
            PmiQuantity::Length => ("LENGTH_MEASURE", self.emit_length_unit()),
            PmiQuantity::Angle => ("PLANE_ANGLE_MEASURE", self.emit_angle_unit()),
            PmiQuantity::Ratio => ("RATIO_MEASURE", self.emit_ratio_unit()),
            PmiQuantity::Area => {
                let length = self.emit_length_unit();
                let element = self
                    .emitter
                    .emit("DERIVED_UNIT_ELEMENT", &format!("{length},2."));
                (
                    "AREA_MEASURE",
                    self.emitter.emit("DERIVED_UNIT", &format!("({element})")),
                )
            }
        };
        self.emitter.emit(
            "MEASURE_REPRESENTATION_ITEM",
            &format!(
                "{},{typed}({}),{unit}",
                string(name),
                Emitter::real(value.value.get())
            ),
        )
    }

    fn note_unrepresented(&mut self) {
        let mut referenced_shells = BTreeSet::new();
        let mut referenced_faces = BTreeSet::new();
        let mut referenced_loops = BTreeSet::new();
        let mut referenced_coedges = BTreeSet::new();
        let mut referenced_edges = BTreeSet::new();
        let mut referenced_vertices = BTreeSet::new();
        for region in &self.ir.geometry.regions {
            for shell_id in region.stated_shells() {
                if !referenced_shells.insert(shell_id.as_str()) {
                    continue;
                }
                let Some(shell) = self.shells.get(shell_id.as_str()).copied() else {
                    continue;
                };
                for edge_id in shell.wire_edges() {
                    referenced_edges.insert(edge_id.as_str());
                    if let Some(edge) = self.edges.get(edge_id.as_str()).copied() {
                        referenced_vertices
                            .extend(edge.vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                    }
                }
                referenced_vertices
                    .extend(shell.free_vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                for face in self.children.stated_shell_faces(&shell.id) {
                    if !referenced_faces.insert(face.id.as_str()) {
                        continue;
                    }
                    for loop_id in face.loops.stated() {
                        if !referenced_loops.insert(loop_id.as_str()) {
                            continue;
                        }
                        let Some(loop_) = self.loops.get(loop_id.as_str()).copied() else {
                            continue;
                        };
                        referenced_vertices
                            .extend(loop_.vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                        for vertex_use in loop_.anchored_vertex_uses() {
                            referenced_coedges.insert(vertex_use.after.as_str());
                        }
                        for coedge_id in loop_.coedges() {
                            if !referenced_coedges.insert(coedge_id.as_str()) {
                                continue;
                            }
                            let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied() else {
                                continue;
                            };
                            referenced_edges.insert(coedge.edge.as_str());
                            if let Some(edge) = self.edges.get(coedge.edge.as_str()).copied() {
                                referenced_vertices
                                    .extend(edge.vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                            }
                        }
                    }
                }
            }
        }
        let omitted_bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| {
                !self.body_shape_refs.contains_key(body.id.as_str())
                    && !self.omitted_prototype_bodies.contains(&body.id)
            })
            .count();
        let omitted_shells = self
            .ir
            .geometry
            .shells
            .iter()
            .filter(|shell| !referenced_shells.contains(shell.id.as_str()))
            .count();
        let omitted_faces = self
            .ir
            .geometry
            .faces
            .iter()
            .filter(|face| !referenced_faces.contains(face.id.as_str()))
            .count();
        let omitted_loops = self
            .ir
            .geometry
            .loops
            .iter()
            .filter(|loop_| !referenced_loops.contains(loop_.id.as_str()))
            .count();
        let omitted_coedges = self
            .ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !referenced_coedges.contains(coedge.id.as_str()))
            .count();
        let omitted_edges = self
            .ir
            .geometry
            .edges
            .iter()
            .filter(|edge| !referenced_edges.contains(edge.id.as_str()))
            .count();
        let omitted_vertices = self
            .ir
            .geometry
            .vertices
            .iter()
            .filter(|vertex| !referenced_vertices.contains(vertex.id.as_str()))
            .count();
        let omitted_topology = [
            ("body", omitted_bodies),
            ("shell", omitted_shells),
            ("face", omitted_faces),
            ("loop", omitted_loops),
            ("coedge", omitted_coedges),
            ("edge", omitted_edges),
            ("vertex", omitted_vertices),
        ];
        if omitted_topology.iter().any(|(_, count)| *count > 0) {
            let details = omitted_topology
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}(s)"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::TopologyUnreachableFromRegion,
                format!("topology not reachable from any emitted region shape item: {details}"),
            );
        }
        let nonstandard_analytic_surfaces = self
            .written_analytic_surfaces
            .iter()
            .filter(|written| match written {
                WrittenAnalyticSurface::Carrier(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
                    let radius = sphere_surface.radius().get();
                    radius < 0.0
                }
                WrittenAnalyticSurface::Carrier(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                    let major_radius = torus_surface.major_radius().get();
                    let minor_radius = torus_surface.minor_radius().get();
                    minor_radius < 0.0 || minor_radius.abs() > major_radius.abs()
                }
                // `DEGENERATE_TOROIDAL_SURFACE` holds a tube radius larger than
                // the major radius, so only the tube radius sign is normalized.
                WrittenAnalyticSurface::DegenerateTorus(torus_surface) => {
                    torus_surface.minor_radius().get() < 0.0
                }
                WrittenAnalyticSurface::Carrier(_) => false,
            })
            .count();
        if nonstandard_analytic_surfaces > 0 {
            self.loss(
                StepLossCode::AnalyticSurfaceNormalized,
                format!(
                    "{nonstandard_analytic_surfaces} signed or self-intersecting analytic \
                     surface(s) were normalized to positive STEP radii"
                ),
            );
        }
        let elliptical_cones = self
            .written_analytic_surfaces
            .iter()
            .filter(|written| {
                matches!(written, WrittenAnalyticSurface::Carrier(SolvedSurfaceGeometry::Cone(cone_surface))
                if {
                    let ratio = cone_surface.ratio().get();
                    ratio != 1.0 && geometry::written_half_angle(cone_surface) != 0.0
                })
            })
            .count();
        if elliptical_cones > 0 {
            self.loss(
                StepLossCode::EllipticalConeReduced,
                format!(
                    "{elliptical_cones} elliptical cone surface(s) were reduced to circular STEP CONICAL_SURFACE carriers"
                ),
            );
        }
        if !self.curveless_edges.is_empty() {
            self.loss(
                StepLossCode::CurvelessEdgeOmitted,
                format!(
                    "{} edge(s) have no typed 3D curve or carry a STEP-unsupported transform and were omitted from \
                     their edge loops (STEP EDGE_CURVE requires a 3D curve)",
                    self.curveless_edges.len()
                ),
            );
        }
        if !self.split_edges.is_empty() {
            self.loss(
                StepLossCode::NonManifoldEdgeSplit,
                format!(
                    "{} non-manifold edge(s) of closed shells were each written as one coincident \
                     EDGE_CURVE per forward and reversed use pair (a STEP closed shell admits two \
                     uses per edge)",
                    self.split_edges.len()
                ),
            );
        }
        if !self.unsplit_open_edges.is_empty() {
            self.loss(
                StepLossCode::OpenEdgeUnsplit,
                format!(
                    "{} open edge(s) whose ends coincide within the linear tolerance were each \
                     written as one EDGE_CURVE: no point of the curve strictly between the ends \
                     was found to split it at, so a reader may take the edge as closed: {}",
                    self.unsplit_open_edges.len(),
                    self.unsplit_open_edges
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        if !self.unknown_surface_faces.is_empty() {
            self.loss(
                StepLossCode::UnknownSurfaceFaceOmitted,
                format!(
                    "{} face(s) rest on an unknown or STEP-unsupported surface and were omitted \
                     from the STEP shell (an ADVANCED_FACE requires a surface); their \
                     topology remains in the IR: {}",
                    self.unknown_surface_faces.len(),
                    self.unknown_surface_faces
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        self.unwritten_geometry_carriers.retain(|id| {
            !self.non_finite_carriers.contains(id)
                && !self.surface_refs.contains_key(id.as_str())
                && !self.curve_refs.contains_key(id.as_str())
                && !self.point_refs.contains_key(id.as_str())
        });
        if !self.unwritten_geometry_carriers.is_empty() {
            let carriers = self
                .unwritten_geometry_carriers
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::GeometryCarrierNotWritten,
                format!(
                    "{} geometry carrier(s) were not written: {carriers}",
                    self.unwritten_geometry_carriers.len()
                ),
            );
        }
        if !self.unwritten_pcurve_carriers.is_empty() {
            let pcurves = self
                .unwritten_pcurve_carriers
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::PcurveCarrierUnwritable,
                format!(
                    "{} coedge pcurve carrier(s) use geometry or surface references that were not writable: {pcurves}",
                    self.unwritten_pcurve_carriers.len()
                ),
            );
        }
        if !self.missing_parent_products.is_empty() {
            let occurrences = self
                .missing_parent_products
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::AssemblyOccurrenceOmittedNoParentProduct,
                format!(
                    "{} assembly occurrence(s) were omitted because their parent has no local product definition: {occurrences}",
                    self.missing_parent_products.len()
                ),
            );
        }
        if !self.empty_regions.is_empty() {
            let regions = self
                .empty_regions
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::RegionNoShellList,
                format!(
                    "{} region(s) have no shell list and were not written to STEP: {regions}",
                    self.empty_regions.len()
                ),
            );
        }
        if !self.empty_wire_regions.is_empty() {
            let regions = self
                .empty_wire_regions
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::WireRegionNoConnectedEdgeSet,
                format!(
                    "{} wire region(s) had no writable connected edge set and were not written as wireframes: {regions}",
                    self.empty_wire_regions.len()
                ),
            );
        }
        if !self.missing_wire_shells.is_empty() {
            let shells = self
                .missing_wire_shells
                .iter()
                .map(|(region, shell)| format!("'{region}' -> '{shell}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::WireRegionMissingShell,
                format!(
                    "{} wire region/shell relation(s) referenced missing shell records: {shells}",
                    self.missing_wire_shells.len()
                ),
            );
        }
        if !self.hidden_bodies_without_items.is_empty() {
            let bodies = self
                .hidden_bodies_without_items
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::HiddenBodyOmitted,
                format!(
                    "{} hidden body/bodies had no emitted STEP item and were omitted from INVISIBILITY: {bodies}",
                    self.hidden_bodies_without_items.len()
                ),
            );
        }
        if !self.hidden_presentation_layers_without_items.is_empty() {
            let layers = self
                .hidden_presentation_layers_without_items
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::HiddenPresentationLayerOmitted,
                format!(
                    "{} hidden presentation layer(s) had no emitted STEP assignment and were omitted from INVISIBILITY: {layers}",
                    self.hidden_presentation_layers_without_items.len()
                ),
            );
        }
        if !self.dangling_appearance_bindings.is_empty() {
            let bindings = self
                .dangling_appearance_bindings
                .iter()
                .map(|(binding, appearance)| format!("'{binding}' -> '{appearance}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::AppearanceBindingMissingAsset,
                format!(
                    "{} appearance binding(s) reference missing appearance assets and were not written: {bindings}",
                    self.dangling_appearance_bindings.len()
                ),
            );
        }
        if !self.colorless_appearance_bindings.is_empty() {
            let bindings = self
                .colorless_appearance_bindings
                .iter()
                .map(|(binding, appearance)| format!("'{binding}' -> '{appearance}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::AppearanceBindingNoBaseColor,
                format!(
                    "{} appearance binding(s) reference appearances without a base color and were not written: {bindings}",
                    self.colorless_appearance_bindings.len()
                ),
            );
        }
        let missing_pcurve_count = self
            .ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .filter(|use_| !self.pcurves.contains_key(use_.pcurve.as_str()))
            .count();
        if missing_pcurve_count > 0 {
            self.loss(
                StepLossCode::CoedgePcurveNoGeometry,
                format!(
                    "{missing_pcurve_count} coedge pcurve reference(s) have no geometry and were not written"
                ),
            );
        }
        let reduced_pcurve_count = self
            .ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .filter_map(|use_| self.pcurves.get(use_.pcurve.as_str()))
            .filter(|pcurve| {
                pcurve.wrapper_reversed().is_some()
                    || pcurve.native_tail_flags().is_some()
                    || pcurve.parameter_range().is_some()
                    || pcurve.uv_offset().is_some()
                    || pcurve.fit_tolerance().is_some()
            })
            .count();
        if reduced_pcurve_count > 0 {
            self.loss(
                StepLossCode::CoedgePcurveNativeMetadata,
                format!(
                    "{reduced_pcurve_count} emitted coedge pcurve(s) carry native-only metadata not represented in STEP"
                ),
            );
        }
        let pcurve_use_metadata_count = self
            .ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .chain(self.ir.geometry.loops.iter().flat_map(Loop::vertex_pcurves))
            .filter(|use_| use_.isoparametric.is_some() || use_.parameter_range.is_some())
            .count();
        if pcurve_use_metadata_count > 0 {
            self.loss(
                StepLossCode::PcurveUseNativeMetadata,
                format!(
                    "{pcurve_use_metadata_count} pcurve use(s) carry native-only parameter metadata not represented in STEP"
                ),
            );
        }
        let coedge_use_curve_metadata_count = self
            .ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.use_curve.is_some())
            .count();
        if coedge_use_curve_metadata_count > 0 {
            self.loss(
                StepLossCode::CoedgeUseCurveNotRepresented,
                format!(
                    "{coedge_use_curve_metadata_count} coedge-local 3D curve use(s) were not represented in STEP"
                ),
            );
        }
        // EDGE_CURVE carries its bounded domain through the two vertex
        // endpoints. The IR parameter interval is a derived parameterization
        // detail, not a separate STEP attribute, so it is not a loss here.
        // The file states one global uncertainty, so the largest dropped
        // tolerance is how far a reader can be wrong to take the geometry as exact.
        let census = |tolerances: Vec<f64>| {
            let largest = tolerances.iter().copied().fold(0.0, f64::max);
            (tolerances.len(), largest)
        };
        let topology_metadata = [
            (
                "face tolerance",
                census(
                    self.ir
                        .geometry
                        .faces
                        .iter()
                        .filter_map(|face| face.tolerance)
                        .map(cadmpeg_ir::scalar::PositiveLength::get)
                        .collect(),
                ),
            ),
            (
                "edge tolerance",
                census(
                    self.ir
                        .geometry
                        .edges
                        .iter()
                        .filter_map(|edge| edge.tolerance)
                        .map(cadmpeg_ir::scalar::PositiveLength::get)
                        .collect(),
                ),
            ),
            (
                "vertex tolerance",
                census(
                    self.ir
                        .geometry
                        .vertices
                        .iter()
                        .filter_map(|vertex| vertex.tolerance)
                        .map(cadmpeg_ir::scalar::PositiveLength::get)
                        .collect(),
                ),
            ),
        ];
        let topology_metadata_count = topology_metadata
            .iter()
            .map(|(_, (count, _))| count)
            .sum::<usize>();
        if topology_metadata_count > 0 {
            let details = topology_metadata
                .iter()
                .filter(|(_, (count, _))| *count > 0)
                .map(|(kind, (count, largest))| format!("{kind}={count} (largest {largest} mm)"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::TopologyMetadataNotRepresented,
                format!(
                    "{topology_metadata_count} topology metadata value(s) were not represented in STEP: {details}"
                ),
            );
        }
        if !self.ir.geometry.subds.is_empty() {
            let ir = self.ir;
            let mut subds = ir
                .geometry
                .subds
                .iter()
                .map(|subd| subd.id.as_str())
                .collect::<Vec<_>>();
            subds.sort_unstable();
            self.loss(
                StepLossCode::SubdOmitted,
                format!(
                    "{} subdivision surface(s) were omitted because this STEP writer \
                     does not encode SubD control cages: {}{}",
                    subds.len(),
                    subds.join(", "),
                    cadmpeg_ir::codec::write::cage_bodies_clause(&self.cage_bodies)
                ),
            );
        }
        // Count `design`, which a CADIR JSON rewrite keeps. The old model
        // arenas are not on that wire, so a count of them made a direct write
        // and a JSON write disagree. Feature input and result topologies have
        // no design arena.
        let joints = self
            .ir
            .design
            .features
            .iter()
            .filter(|feature| {
                matches!(
                    feature.definition.operation,
                    cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
                )
            })
            .count();
        let design_arenas = [
            ("scope", self.ir.design.scopes.len()),
            ("container", self.ir.design.containers.len()),
            ("feature", self.ir.design.features.len() - joints),
            ("sketch", self.ir.design.sketches.len()),
            ("sketch entity", self.ir.design.sketch_entities.len()),
            ("sketch constraint", self.ir.design.sketch_constraints.len()),
            ("spatial sketch", self.ir.design.spatial_sketches.len()),
            (
                "spatial sketch entity",
                self.ir.design.spatial_sketch_entities.len(),
            ),
            (
                "spatial sketch constraint",
                self.ir.design.spatial_sketch_constraints.len(),
            ),
            ("parameter", self.ir.design.parameters.len()),
            ("spreadsheet", self.ir.design.spreadsheets.len()),
            ("sheet metal rule", self.ir.design.sheet_metal_rules.len()),
            ("configuration", self.ir.design.configurations.len()),
            ("arrangement", self.ir.design.arrangements.len()),
            ("evaluation", self.ir.design.evaluations.len()),
        ];
        let design_record_count = design_arenas.iter().map(|(_, count)| count).sum::<usize>();
        if design_record_count > 0 {
            let details = design_arenas
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{kind}={count}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::ParametricDesignRecordsOmitted,
                format!(
                    "{design_record_count} parametric/design record(s) were not represented in STEP: {details}"
                ),
            );
        }
        let presentation_arenas = [("drawing", self.ir.model.drawings.len())];
        let presentation_record_count = presentation_arenas
            .iter()
            .map(|(_, count)| count)
            .sum::<usize>();
        if presentation_record_count > 0 {
            let details = presentation_arenas
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{kind}={count}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::DrawingPresentationRecordsOmitted,
                format!(
                    "{presentation_record_count} drawing/presentation record(s) were not represented in STEP: {details}"
                ),
            );
        }
        if !self.ir.model.semantic_annotations.is_empty() {
            self.loss(
                StepLossCode::SemanticAnnotationOmitted,
                format!(
                    "{} semantic annotation(s) were not represented in STEP",
                    self.ir.model.semantic_annotations.len()
                ),
            );
        }
        if !self.ir.model.assets.is_empty() {
            self.loss(
                StepLossCode::DocumentAssetOmitted,
                format!(
                    "{} document asset(s) were not represented in STEP",
                    self.ir.model.assets.len()
                ),
            );
        }
        if joints > 0 {
            self.loss(
                StepLossCode::AssemblyJointOmitted,
                format!("{joints} joint(s) were not represented in STEP"),
            );
        }
        let non_part_products = self
            .ir
            .model
            .product_definitions
            .iter()
            .filter(|product| {
                !matches!(
                    &product.kind,
                    None | Some(
                        cadmpeg_ir::products::ProductDefinitionKind::Part
                            | cadmpeg_ir::products::ProductDefinitionKind::Assembly
                    )
                )
            })
            .count();
        if non_part_products > 0 {
            self.loss(
                StepLossCode::ProductNonPartKind,
                format!(
                    "{non_part_products} product definition(s) use a non-part kind not represented in STEP"
                ),
            );
        }
        let bom_property_count = self
            .ir
            .model
            .product_definitions
            .iter()
            .map(|product| product.bom_properties.len())
            .sum::<usize>();
        if bom_property_count > 0 {
            self.loss(
                StepLossCode::ProductBomPropertyOmitted,
                format!(
                    "{bom_property_count} product BOM property value(s) were not represented in STEP"
                ),
            );
        }
        if let Some(unwritten_pmi) = self.ir.model.pmi.len().checked_sub(self.written_pmi) {
            if unwritten_pmi > 0 {
                // Naming the target that would carry these is only honest when the
                // schema gate is why they were dropped. A target that supports
                // semantic PMI and still left annotations unwritten dropped them for
                // some other reason, and pointing at another target would misdirect.
                let message = if self.schema.supports_semantic_pmi() {
                    format!("{unwritten_pmi} PMI annotation(s) were not written to STEP")
                } else {
                    format!(
                        "{unwritten_pmi} PMI annotation(s) were not written to STEP; {} does not carry semantic PMI, which requires an AP242 edition target",
                        self.schema.file_schema()
                    )
                };
                self.loss(StepLossCode::PmiAnnotationNotWritten, message);
            }
        }
        if self.assumed_dimension_kinds > 0 {
            let assumed = self.assumed_dimension_kinds;
            self.loss(
                StepLossCode::PmiDimensionKindAssumed,
                format!(
                    "{assumed} PMI dimension(s) were written under an assumed or restated characteristic"
                ),
            );
        }
        // STEP-native source associations identify records already represented
        // by the writer's own STEP graph. They are not lossy foreign-source
        // metadata. Keep strict-mode rejection for associations from other
        // codecs, which this writer cannot reproduce.
        let source_object_count = self
            .ir
            .geometry
            .surfaces
            .iter()
            .filter(|surface| {
                surface
                    .source_object
                    .as_ref()
                    .is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
            })
            .count()
            + self
                .ir
                .geometry
                .curves
                .iter()
                .filter(|curve| {
                    curve
                        .source_object
                        .as_ref()
                        .is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
                })
                .count()
            + self
                .ir
                .geometry
                .subds
                .iter()
                .filter(|subd| {
                    subd.source_object
                        .as_ref()
                        .is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
                })
                .count()
            + self
                .ir
                .model
                .tessellations
                .iter()
                .filter(|tessellation| {
                    tessellation
                        .source_object
                        .as_ref()
                        .is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
                })
                .count();
        let source_object_count = source_object_count
            + self
                .ir
                .geometry
                .points
                .iter()
                .filter(|point| {
                    point
                        .source_object
                        .as_ref()
                        .is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
                })
                .count();
        if source_object_count > 0 {
            self.loss(
                StepLossCode::SourceAssociationOmitted,
                format!(
                    "{source_object_count} source-object association(s) were not represented in STEP"
                ),
            );
        }
        if self.unstyled_colors > 0 {
            self.loss(
                StepLossCode::DisplayColorUnstyled,
                format!(
                    "{} display color(s) had no emitted STEP item and were not written \
                     to STEP presentation",
                    self.unstyled_colors
                ),
            );
        }
        let appearance_binding_target_conflicts = self.appearance_binding_target_conflicts.clone();
        for ((target_kind, target_id), bindings) in appearance_binding_target_conflicts {
            let binding_ids = bindings
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::AppearanceBindingTargetConflict,
                format!(
                    "appearance bindings {binding_ids} have conflicting target style projections for {target_kind} '{target_id}' and were not written"
                ),
            );
        }
        let mut bindings_by_appearance = HashMap::<&AppearanceId, Vec<&AppearanceBinding>>::new();
        for binding in &self.ir.model.appearance_bindings {
            bindings_by_appearance
                .entry(&binding.appearance)
                .or_default()
                .push(binding);
        }
        let lossy_appearances = self
            .ir
            .model
            .appearances
            .iter()
            .filter(|appearance| {
                let bindings = bindings_by_appearance
                    .get(&appearance.id)
                    .map_or(&[][..], Vec::as_slice);
                let alpha_unwritable = appearance.base_color.is_some_and(|color| {
                    color.a() != 1.0
                        && bindings.iter().any(|binding| match &binding.target.entity {
                            AppearanceTarget::Curve(_)
                            | AppearanceTarget::Edge(_)
                            | AppearanceTarget::Point(_)
                            | AppearanceTarget::Vertex(_) => true,
                            AppearanceTarget::Body(body) => self
                                .bodies
                                .get(body.as_str())
                                .is_some_and(|body| body.kind == BodyKind::Wire),
                            _ => false,
                        })
                });
                appearance.asset_guid.is_some()
                    || appearance.visual_guid.is_some()
                    || appearance.physical_token.is_some()
                    || appearance
                        .schema
                        .as_deref()
                        .is_some_and(|schema| schema != "step_surface_style")
                    || appearance.category.is_some()
                    || !appearance.properties.is_empty()
                    || alpha_unwritable
                    || bindings.is_empty()
                    || bindings.iter().any(|binding| {
                        !self.written_appearance_bindings.contains(&binding.id)
                            && !self.conflicted_appearance_bindings.contains(&binding.id)
                    })
            })
            .count();
        if lossy_appearances > 0 {
            self.loss(
                StepLossCode::AppearanceReducedToBaseColor,
                format!(
                    "{lossy_appearances} appearance asset(s) were reduced to STYLED_ITEM base colors; \
                     unsupported schemas, textures, and shader properties were not written to STEP"
                ),
            );
        }
        let lossy_binding_metadata = self
            .ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| !binding.channels.is_empty())
            .count();
        if lossy_binding_metadata > 0 {
            self.loss(
                StepLossCode::AppearanceBindingMetadataReduced,
                format!(
                    "{lossy_binding_metadata} appearance binding(s) carry source object or channel metadata not represented in STEP"
                ),
            );
        }
        if !self.ir.model.attributes.is_empty() {
            self.loss(
                StepLossCode::SourceAttributeNotWritten,
                format!(
                    "{} source attribute record(s) were not written to STEP",
                    self.ir.model.attributes.len()
                ),
            );
        }
        let reduced_surfaces: BTreeSet<_> = self
            .procedural_surfaces
            .iter()
            .filter(|(owner, procedural)| {
                self.surface_refs
                    .get::<str>(owner)
                    .is_some_and(|written| self.emitter.holds(written.reference))
                    && !self
                        .written_procedural_surfaces
                        .contains(procedural.id.as_str())
                    && !self.fitted_helix_surfaces.contains(procedural.id.as_str())
                    && !self.sampled_surfaces.contains(procedural.id.as_str())
            })
            .map(|(_, procedural)| procedural.id.as_str())
            .collect();
        let reduced_curves: BTreeSet<_> = self
            .procedural_curves
            .iter()
            .filter(|(owner, procedural)| {
                self.curve_refs
                    .get::<str>(owner)
                    .is_some_and(|written| self.emitter.holds(*written))
                    && !self
                        .written_procedural_curves
                        .contains(procedural.id.as_str())
                    && !self.fitted_helix_curves.contains(procedural.id.as_str())
                    && !self.sampled_curves.contains(procedural.id.as_str())
            })
            .map(|(_, procedural)| procedural.id.as_str())
            .collect();
        let omitted_surface_count = self
            .ir
            .geometry
            .procedural_surfaces
            .iter()
            .filter(|procedural| {
                !self
                    .written_procedural_surfaces
                    .contains(procedural.id.as_str())
                    && !self.fitted_helix_surfaces.contains(procedural.id.as_str())
                    && !self.failed_helix_fits.contains_key(procedural.id.as_str())
                    && !self.sampled_surfaces.contains(procedural.id.as_str())
                    && !reduced_surfaces.contains(procedural.id.as_str())
                    && !self
                        .non_finite_constructions
                        .contains(procedural.id.as_str())
            })
            .count();
        let omitted_curve_count = self
            .ir
            .geometry
            .procedural_curves
            .iter()
            .filter(|procedural| {
                !self
                    .written_procedural_curves
                    .contains(procedural.id.as_str())
                    && !self.fitted_helix_curves.contains(procedural.id.as_str())
                    && !self.failed_helix_fits.contains_key(procedural.id.as_str())
                    && !self.sampled_curves.contains(procedural.id.as_str())
                    && !reduced_curves.contains(procedural.id.as_str())
                    && !self
                        .non_finite_constructions
                        .contains(procedural.id.as_str())
            })
            .count();
        let procedural_surface_count = reduced_surfaces.len();
        let procedural_curve_count = reduced_curves.len();
        if procedural_surface_count > 0 || procedural_curve_count > 0 {
            let reduced = reduced_surfaces
                .iter()
                .chain(&reduced_curves)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::ProceduralReducedToCarrier,
                format!(
                    "{procedural_surface_count} procedural surface definition(s) and {procedural_curve_count} procedural curve definition(s) were reduced to their solved STEP carriers: {reduced}"
                ),
            );
        }
        if !self.fitted_helix_curves.is_empty() || !self.fitted_helix_surfaces.is_empty() {
            self.loss(
                StepLossCode::HelixFittedToBspline,
                format!(
                    "{} helix curve definition(s) and {} helix surface definition(s) without a solved carrier were written as B-splines within the linear tolerance",
                    self.fitted_helix_curves.len(),
                    self.fitted_helix_surfaces.len()
                ),
            );
        }
        if !self.sampled_curves.is_empty() || !self.sampled_surfaces.is_empty() {
            self.loss(
                StepLossCode::ProceduralSampledToBspline,
                format!(
                    "{} procedural curve definition(s) and {} procedural surface definition(s) without another STEP carrier were written as sampled cubic B-splines with sampled residuals of at most {}",
                    self.sampled_curves.len(),
                    self.sampled_surfaces.len(),
                    self.approximations.residual_limit()
                ),
            );
        }
        let (free_form_blends, free_form_residual) = self.approximations.free_form_blend_fits();
        if free_form_blends > 0 {
            self.loss(
                StepLossCode::ProceduralSampledToBspline,
                format!(
                    "{free_form_blends} of those procedural surfaces are blends on free-form supports, sampled within {free_form_residual} instead"
                ),
            );
        }
        let (analytic_blends, analytic_residual) = self.approximations.analytic_blend_fits();
        if analytic_blends > 0 {
            self.loss(
                StepLossCode::ProceduralSampledToBspline,
                format!(
                    "{analytic_blends} of those procedural surfaces are blends on analytic supports, sampled within {analytic_residual} instead"
                ),
            );
        }
        let (free_form_curves, free_form_curve_residual) =
            self.approximations.free_form_curve_fits();
        if free_form_curves > 0 {
            self.loss(
                StepLossCode::ProceduralSampledToBspline,
                format!(
                    "{free_form_curves} of those procedural curves lie on free-form surfaces, sampled within {free_form_curve_residual} instead"
                ),
            );
        }
        if !self.failed_helix_fits.is_empty() {
            let mut reasons = BTreeMap::<&str, usize>::new();
            for reason in self.failed_helix_fits.values() {
                *reasons.entry(reason).or_default() += 1;
            }
            let reasons = reasons
                .into_iter()
                .map(|(reason, count)| format!("{count} {reason}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::HelixFitFailed,
                format!(
                    "{} helix definition(s) without a solved carrier were not written because no B-spline fit succeeded: {reasons}",
                    self.failed_helix_fits.len()
                ),
            );
        }
        if !self.fitted_surface_pcurves.is_empty() {
            self.loss(
                StepLossCode::PcurveOnFittedHelixSurface,
                format!(
                    "{} pcurve(s) on fitted helix surfaces were not written; the fitted surface does not keep the native profile parameter",
                    self.fitted_surface_pcurves.len()
                ),
            );
        }
        if omitted_surface_count > 0 || omitted_curve_count > 0 {
            self.loss(
                StepLossCode::ProceduralDefinitionNotWritten,
                format!("{omitted_surface_count} procedural surface definition(s) and {omitted_curve_count} procedural curve definition(s) had no emitted STEP construction or solved carrier"),
            );
        }
    }

    /// Leaves out the instances that hold a non-finite real, with the
    /// instances that need them, and charges `export:value.unwritable`
    /// naming the carriers and constructions left out, and the document
    /// record any other instance left out was written for.
    fn drop_non_finite(&mut self) {
        let dropped = self.emitter.drop_non_finite();
        let carriers = std::mem::take(&mut self.non_finite_carriers);
        self.losses
            .extend(cadmpeg_ir::codec::write::value_unwritable(
                "STEP",
                "leaves out the geometry carriers that need a non-finite real, which Part 21 \
             cannot state",
                carriers,
            ));
        self.losses
            .extend(cadmpeg_ir::codec::write::value_unwritable(
                "STEP",
                "writes no construction for the procedural geometry that needs a non-finite real, \
             which Part 21 cannot state",
                self.non_finite_constructions.iter().cloned(),
            ));
        let (owned, unowned): (Vec<_>, Vec<_>) = dropped
            .iter()
            .partition(|instance| instance.record.is_some());
        self.losses
            .extend(cadmpeg_ir::codec::write::value_unwritable(
                "STEP",
                "leaves out the records whose instances hold or need a non-finite real, which \
             Part 21 cannot state",
                owned
                    .iter()
                    .filter_map(|instance| instance.record.as_deref())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(str::to_owned),
            ));
        self.losses
            .extend(cadmpeg_ir::codec::write::value_unwritable(
                "STEP",
                "leaves out the instances of the file's own structure that hold or need a \
             non-finite real, which Part 21 cannot state",
                unowned
                    .iter()
                    .map(|instance| format!("#{} {}", instance.name.0, instance.tally)),
            ));
    }

    fn finish_outcome(&self) -> StepWriteOutcome {
        StepWriteOutcome {
            census: cadmpeg_ir::report::export::EntityCensus {
                basis: cadmpeg_ir::report::export::CensusBasis::TargetRecords,
                counts: cadmpeg_ir::CensusKey::count_map(self.emitter.counts()),
            },
            losses: self.losses.clone(),
            notes: Vec::new(),
        }
    }
}

/// Whether a loop's coedge curves run on `segment_curves` one to one, in
/// their order or its reverse.
fn runs_on_segments(loop_curves: &[&str], segment_curves: &[&str]) -> bool {
    loop_curves == segment_curves || loop_curves.iter().rev().eq(segment_curves.iter())
}

fn is_location(annotation: &cadmpeg_ir::PmiAnnotation) -> bool {
    matches!(
        &annotation.definition,
        PmiDefinition::Dimension(dimension) if matches!(
            dimension.dimension,
            PmiDimensionKind::Location
                | PmiDimensionKind::DirectedLocation
                | PmiDimensionKind::AngularLocation
        )
    )
}

fn datum_target_form_is_unsized(form: &DatumTargetForm) -> bool {
    match form {
        DatumTargetForm::Line { length } => length.is_none(),
        DatumTargetForm::Rectangle { length, width } => length.is_none() && width.is_none(),
        DatumTargetForm::Circle { diameter } | DatumTargetForm::CircularCurve { diameter } => {
            diameter.is_none()
        }
        DatumTargetForm::Point
        | DatumTargetForm::Area
        | DatumTargetForm::Curve
        | DatumTargetForm::Other(_) => true,
    }
}

fn datum_target_form_text(form: &DatumTargetForm) -> &str {
    match form {
        DatumTargetForm::Point => "point",
        DatumTargetForm::Line { .. } => "line",
        DatumTargetForm::Rectangle { .. } => "rectangle",
        DatumTargetForm::Circle { .. } => "circle",
        DatumTargetForm::CircularCurve { .. } => "circular curve",
        DatumTargetForm::Area => "area",
        DatumTargetForm::Curve => "curve",
        DatumTargetForm::Other(value) => value.as_str(),
    }
}

fn is_identity(rows: &[[f64; 4]; 4]) -> bool {
    for (i, row) in rows.iter().enumerate() {
        for (j, &v) in row.iter().enumerate() {
            let expect = if i == j { 1.0 } else { 0.0 };
            if (v - expect).abs() > EPS_IDENTITY {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod accounting_tests;
#[cfg(test)]
mod construction_tests;
#[cfg(test)]
mod design_counts;
#[cfg(test)]
mod non_manifold_tests;
#[cfg(test)]
mod partial_tests;

/// A seam ring written as a `VERTEX_LOOP`: its pole, the carriers it leaves
/// out, and the points of its other poles.
#[derive(Clone)]
struct SeamRing<'a> {
    pole: &'a VertexId,
    curves: Vec<&'a str>,
    other_points: Vec<&'a str>,
}

/// Why a helix B-spline fit failed, for the loss report.
fn helix_fit_failure(error: &cadmpeg_ir::eval::helix_nurbs::HelixNurbsError) -> &'static str {
    match error {
        cadmpeg_ir::eval::helix_nurbs::HelixNurbsError::NotFinite => {
            "with a non-finite point or tangent"
        }
        cadmpeg_ir::eval::helix_nurbs::HelixNurbsError::ToleranceNotMet => {
            "beyond the linear tolerance at the segment bound"
        }
        cadmpeg_ir::eval::helix_nurbs::HelixNurbsError::Refused(_) => "with a refused evaluation",
    }
}

/// The one vertex an edge starts and ends at.
fn single_vertex(edge: &Edge) -> Option<&cadmpeg_ir::ids::VertexId> {
    edge.ends
        .as_ref()
        .filter(|ends| ends.start == ends.end)
        .map(|ends| &ends.start)
}
