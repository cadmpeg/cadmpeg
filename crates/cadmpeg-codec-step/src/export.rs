// SPDX-License-Identifier: Apache-2.0
//! IR → STEP Part 21 builder.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::ops::Deref;

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::write::approximation;
#[cfg(test)]
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::eval::helix_nurbs::{helix_nurbs, helix_surface_nurbs, HelixNurbsError};
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, EdgeId, LayerId, OccurrenceId, ProductDefinitionId,
    ShellId, VertexId,
};
use cadmpeg_ir::index::{FastBuildHasher, ModelIndex};
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{ProductDefinition, Storage};
#[cfg(test)]
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{BodyKind, Edge, Face, FaceBoundary, Loop, LoopBoundaryRole, Sense};
use cadmpeg_ir::CadIr;

use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::{RegionShells, ShellRoles, StepSchema, StepWriteOptions};
use crate::writer::{push_ref, refs, string, Emitter, Ref, StepEmit};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StyleCacheKey<'a> {
    kind: u8,
    name: &'a str,
    rgba_bits: [u64; 4],
}

impl<'a> StyleCacheKey<'a> {
    #[inline]
    fn real_key_bits(v: f64) -> u64 {
        if v.is_finite() {
            v.to_bits()
        } else {
            f64::NAN.to_bits()
        }
    }

    fn surface(name: &'a str, color: cadmpeg_ir::topology::Color) -> Self {
        Self::of(0, name, color, color.a().to_bits())
    }

    fn curve(name: &'a str, color: cadmpeg_ir::topology::Color) -> Self {
        Self::of(1, name, color, 0)
    }

    fn point(name: &'a str, color: cadmpeg_ir::topology::Color) -> Self {
        Self::of(2, name, color, 0)
    }

    fn of(kind: u8, name: &'a str, color: cadmpeg_ir::topology::Color, alpha_bits: u64) -> Self {
        Self {
            kind,
            name,
            rgba_bits: [
                Self::real_key_bits(color.r()),
                Self::real_key_bits(color.g()),
                Self::real_key_bits(color.b()),
                alpha_bits,
            ],
        }
    }
}

mod closed_surfaces;
mod drawing;
mod edge_split;
mod face_emit;
mod implicit_outer;
mod instances;
mod item_names;
mod non_manifold;
mod ownership;
mod parallel;
mod pmi;
mod representations;
mod sphere_frame;
mod validation_properties;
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
#[cfg(test)]
pub(crate) fn write_step_outcome_with_workers(
    ir: &CadIr,
    mut w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    recovered_edges: HashSet<EdgeId>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
    workers: usize,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_inner(
        ir,
        &mut w,
        schema,
        opts,
        OverlayInput {
            recovered_edges,
            edge_overrides: &[],
            coedge_overrides: &[],
            extra_curves_doc: None,
        },
        context,
        WriteRun::new(workers),
    )
}

#[cfg(test)]
pub(crate) fn write_step_outcome_with_workers_and_pole_budget(
    ir: &CadIr,
    mut w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
    workers: usize,
    pole_budget: usize,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_inner(
        ir,
        &mut w,
        schema,
        opts,
        OverlayInput {
            recovered_edges: HashSet::new(),
            edge_overrides: &[],
            coedge_overrides: &[],
            extra_curves_doc: None,
        },
        context,
        WriteRun {
            workers,
            pole_budget: Some(pole_budget),
        },
    )
}

#[derive(Clone, Copy)]
struct WriteRun {
    workers: usize,
    #[cfg(test)]
    pole_budget: Option<usize>,
}

impl WriteRun {
    fn new(workers: usize) -> Self {
        Self {
            workers,
            #[cfg(test)]
            pole_budget: None,
        }
    }
}

pub(crate) struct EdgeRecoveryOverlay {
    pub(crate) recovered_edges: HashSet<EdgeId>,
    pub(crate) edge_overrides: Vec<Edge>,
    pub(crate) coedge_overrides: Vec<cadmpeg_ir::topology::Coedge>,
    pub(crate) extra_curves: Vec<cadmpeg_ir::geometry::Curve>,
}

struct OverlayInput<'a> {
    recovered_edges: HashSet<EdgeId>,
    edge_overrides: &'a [Edge],
    coedge_overrides: &'a [cadmpeg_ir::topology::Coedge],
    extra_curves_doc: Option<&'a CadIr>,
}

#[cfg(test)]
pub(crate) fn write_step_outcome(
    ir: &CadIr,
    mut w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    recovered_edges: HashSet<EdgeId>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_inner(
        ir,
        &mut w,
        schema,
        opts,
        OverlayInput {
            recovered_edges,
            edge_overrides: &[],
            coedge_overrides: &[],
            extra_curves_doc: None,
        },
        context,
        WriteRun::new(cadmpeg_core::parallelism()),
    )
}

pub(crate) fn write_step_outcome_overlay(
    ir: &CadIr,
    w: &mut Vec<u8>,
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_overlay_sink(ir, w, schema, opts, overlay, context)
}

pub(crate) fn write_step_outcome_overlay_sink(
    ir: &CadIr,
    w: &mut (impl crate::writer::StepByteSink + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    let extra_doc = (!overlay.extra_curves.is_empty()).then(|| {
        let mut doc = CadIr::empty();
        doc.tolerances = ir.tolerances;
        doc.geometry.curves = overlay.extra_curves;
        doc
    });
    write_step_outcome_inner(
        ir,
        w,
        schema,
        opts,
        OverlayInput {
            recovered_edges: overlay.recovered_edges,
            edge_overrides: &overlay.edge_overrides,
            coedge_overrides: &overlay.coedge_overrides,
            extra_curves_doc: extra_doc.as_ref(),
        },
        context,
        WriteRun::new(cadmpeg_core::parallelism()),
    )
}

fn write_step_outcome_inner(
    ir: &CadIr,
    w: &mut (impl crate::writer::StepByteSink + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: OverlayInput<'_>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
    run: WriteRun,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    // STEP holds no cage, so a cage body is not written as an empty shell
    // either (§5.6); the cage's `geometry.subd-omitted` loss names both.
    let cage_bodies = cadmpeg_ir::codec::write::cage_bodies(ir);
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(ir);
    let ir = cageless.as_ref().unwrap_or(ir);
    let (ir, dangling) = without_dangling_occurrences(ir);
    let mut b = Builder::new_with_overlay(
        &ir,
        schema,
        overlay.recovered_edges,
        overlay.edge_overrides,
        overlay.coedge_overrides,
        overlay.extra_curves_doc,
        context,
    )?;
    #[cfg(test)]
    if let Some(poles) = run.pole_budget {
        b.approximations = b.approximations.with_pole_budget(poles);
    }
    b.model_name = &opts.product_name;
    b.preserve_source_product_ids = opts.preserve_source_product_ids;
    b.region_shells = &opts.region_shells;
    b.cage_bodies = cage_bodies;
    if let Some(note) = dangling {
        b.losses.push(note);
    }
    b.build_with_workers(run.workers);
    if let Some(error) = b.precompute_error.take() {
        return Err(error);
    }
    if let Some(error) = b.edge_split_error.take() {
        return Err(error);
    }
    if let Some(error) = b.surface_error.take() {
        return Err(error);
    }
    if let Some(limit) = b.approximations.resource_limit() {
        return Err(limit.into());
    }
    if b.emitter.has_span_overflow() {
        return Err(cadmpeg_core::CodecError::InvalidInput(
            "STEP emitter offset or entity identifier exceeded u32::MAX".to_owned(),
        ));
    }
    b.drop_non_finite();
    b.note_written();
    let (outcome, emitter) = b.finish();

    w.reserve_hint(
        emitter
            .estimated_output_bytes()
            .checked_add(4096)
            .unwrap_or(0),
    );
    write_header(w, schema, opts)?;
    writeln!(w, "DATA;")?;
    emitter.write_data_with_workers(run.workers, w)?;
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
    fn helix_batch_keeps_later_fits_until_the_writer_requests_them() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let mut batch = super::Helices::new();
        batch.pending = vec![("third", &3), ("second", &2), ("first", &1)];
        let value = batch.fit(&context, "first", &1, 2, |&v| Ok(v)).unwrap();
        assert_eq!(value, 1);
        assert_eq!(batch.ready.len(), 1);
        let second = batch
            .fit(&context, "second", &2, 2, |_| panic!("refitted"))
            .unwrap();
        assert_eq!(second, 2);
        assert_eq!(batch.pending.len(), 1);
    }

    #[test]
    fn triangle_index_widens_before_one_based_conversion() {
        assert_eq!(super::step_triangle_index(0), 1);
        assert_eq!(super::step_triangle_index(u32::MAX), 4_294_967_296);
    }

    /// A resource limit that refuses the elliptical cone net propagates out
    /// of the surface emission instead of reducing the cone to a circular
    /// carrier.
    #[test]
    fn a_refused_elliptical_cone_net_propagates_its_limit() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::examples::unit_cube;
        use cadmpeg_ir::geometry::analytic::ConeSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use std::collections::HashSet;

        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                0.4,
                0.5,
            )
            .expect("finite elliptical cone"),
        ));
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        assert!(context.charge_entities(1, "test charge").is_err());
        let surface_id = ir.geometry.surfaces[0].id.as_str();
        let mut builder =
            super::Builder::new(&ir, crate::StepSchema::Ap214, HashSet::new(), &context)
                .expect("builder over the cone cube");
        let written = super::face_emit::emit_surface_with(&mut builder, surface_id);
        assert!(
            written.is_none(),
            "a refused net writes no circular carrier"
        );
        assert!(builder.surface_error.is_some(), "the refusal is recorded");
    }

    /// A face whose instance the section no longer holds is not written, so
    /// the inputs of its surface are not construction-only.
    #[test]
    fn a_face_the_section_does_not_hold_keeps_its_construction_inputs_a_warning() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use std::collections::HashSet;

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#input").unwrap();
        ir.geometry.curves.push(Curve {
            id: id.clone(),
            parameter_range: None,
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                    cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))
                        .unwrap(),
                ),
            )),
        });
        let surface = ir.geometry.faces[0].surface.clone();
        ir.geometry
            .add_procedural_surface(
                &surface,
                ProceduralSurface::new(
                    "test:model:procedural_surface#input".try_into().unwrap(),
                    ProceduralSurfaceDefinition::Ruled {
                        first: id.clone(),
                        second: id,
                        cache: None,
                    },
                    None,
                ),
            )
            .unwrap();
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let mut builder =
            super::Builder::new(&ir, crate::StepSchema::Ap214, HashSet::new(), &context)
                .expect("builder over the cube");
        builder.build();
        builder
            .face_step_refs
            .insert(ir.geometry.faces[0].id.as_str(), super::Ref(u64::MAX));
        builder.note_written();
        assert!(builder.losses.iter().any(|loss| {
            loss.code == crate::loss::StepLossCode::GeometryCarrierNotWritten.kind()
                && loss.message.contains("test:model:curve#input")
        }));
    }
}

fn write_header(
    w: &mut (impl Write + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
) -> std::io::Result<()> {
    let ts = opts.timestamp.as_deref().unwrap_or("1970-01-01T00:00:00");
    let descriptions = if opts.file_description.is_empty() {
        string("CAD model exported by cadmpeg")
    } else {
        opts.file_description
            .iter()
            .map(|entry| string(entry))
            .collect::<Vec<_>>()
            .join(",")
    };
    writeln!(w, "ISO-10303-21;")?;
    writeln!(w, "HEADER;")?;
    writeln!(w, "FILE_DESCRIPTION(({descriptions}),'2;1');")?;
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
    use_index: usize,
    coedge: &'a str,
    surface: &'a str,
    face: &'a str,
}

/// A map keyed by text or ids the export writes, hashed with the
/// document's deterministic identity hasher.
type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
/// A set of text or ids the export writes, hashed like [`FastMap`].
type FastSet<T> = HashSet<T, FastBuildHasher>;

/// A bounded batch of fitted helices. Defer error reporting and entity
/// allocation until the writer reaches the construction.
pub(super) struct Helices<'a, H, T> {
    pending: Vec<(&'a str, &'a H)>,
    ready: FastMap<&'a str, Result<T, HelixNurbsError>>,
}

impl<H: Sync, T: Send> Helices<'_, H, T> {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
            ready: FastMap::default(),
        }
    }

    fn pre_fit_tail(
        &mut self,
        context: &cadmpeg_core::decode::DecodeContext<'_>,
        workers: usize,
        count: usize,
        fit: impl Fn(&H) -> Result<T, HelixNurbsError> + Sync,
    ) {
        if workers < 2 || count == 0 || context.resource_refusal().is_some() {
            return;
        }
        let split_at = if count < self.pending.len() {
            self.pending.len() - count
        } else {
            0
        };
        let batch = self.pending.split_off(split_at);
        let jobs: Vec<_> = batch.into_iter().rev().collect();
        let forks = context.fork_each(workers, &jobs, |_, &(_, h)| Some(fit(h)));
        for (&(name, _), fork) in jobs.iter().zip(forks) {
            if !context.commit_fork(&fork) {
                break;
            }
            self.ready.insert(name, fork.value);
        }
    }

    pub(super) fn peek(&self, id: &str) -> Option<&Result<T, HelixNurbsError>> {
        self.ready.get(id)
    }

    fn fit(
        &mut self,
        context: &cadmpeg_core::decode::DecodeContext<'_>,
        id: &str,
        helix: &H,
        workers: usize,
        fit: impl Fn(&H) -> Result<T, HelixNurbsError> + Sync,
    ) -> Result<T, HelixNurbsError> {
        if self.ready.is_empty() && self.pending.last().is_some_and(|(next, _)| *next == id) {
            let count = self.pending.len().min(workers);
            let batch = self.pending.split_off(self.pending.len() - count);
            let jobs: Vec<_> = batch.into_iter().rev().collect();
            let forks = context.fork_each(workers, &jobs, |_, &(_, h)| Some(fit(h)));
            for (&(name, _), fork) in jobs.iter().zip(forks) {
                if !context.commit_fork(&fork) {
                    break;
                }
                self.ready.insert(name, fork.value);
            }
        }
        self.ready.remove(id).unwrap_or_else(|| fit(helix))
    }
}

/// One shape item to write: a region, or one solid of a region whose shell
/// roles the caller states.
#[derive(Clone, Copy)]
struct RegionItem<'a> {
    region: &'a cadmpeg_ir::topology::Region,
    /// The outer shell and the voids of the solid.
    solid: Option<&'a [ShellId]>,
}

impl<'a> RegionItem<'a> {
    fn complete_shells(
        &self,
        children: &cadmpeg_ir::topology::ChildLists<'a>,
    ) -> Option<&'a [ShellId]> {
        self.solid.or_else(|| children.complete_shells(self.region))
    }
}

/// Whether `solids` lists each of `shells` once and no solid is empty.
fn lists_every_shell_once(solids: &[Vec<ShellId>], shells: &[ShellId]) -> bool {
    let listed: BTreeSet<&ShellId> = solids.iter().flatten().collect();
    solids.iter().all(|solid| !solid.is_empty())
        && solids.iter().map(Vec::len).sum::<usize>() == listed.len()
        && listed == shells.iter().collect()
}

pub(crate) struct Builder<'a> {
    tables: face_emit::ModelTables<'a>,
    model_name: &'a str,
    preserve_source_product_ids: bool,
    region_shells: &'a [RegionShells],
    /// The bodies of the input that hold only the omitted cages.
    cage_bodies: Vec<cadmpeg_ir::ids::BodyId>,
    emitter: Emitter,
    losses: Vec<LossNote>,

    surface_refs: FastMap<&'a str, WrittenSurface>,
    curve_refs: FastMap<&'a str, Ref>,
    /// Curves a written record states in another chart, so no record of
    /// their own stands in `curve_refs`.
    consumed_curves: BTreeSet<&'a str>,
    edge_refs: FastMap<&'a str, Vec<Ref>>,
    edge_midpoints: FastMap<&'a str, Ref>,
    /// The encode's evaluation session, under the caller's limits.
    context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    precompute_error: Option<cadmpeg_core::CodecError>,
    edge_split_error: Option<cadmpeg_core::CodecError>,
    surface_error: Option<cadmpeg_core::CodecError>,
    edge_occurrence_refs: FastMap<(&'a str, usize), Vec<Ref>>,
    vertex_refs: FastMap<&'a str, Ref>,
    point_refs: FastMap<&'a str, Ref>,
    active_surfaces: BTreeSet<&'a str>,
    pub(crate) active_curves: BTreeSet<&'a str>,
    written_procedural_surfaces: BTreeSet<String>,
    written_procedural_curves: BTreeSet<String>,
    /// Helix constructions written as fitted B-splines because they carry no
    /// solved carrier.
    fitted_helix_curves: BTreeSet<String>,
    helix_curves: Helices<'a, HelixCurveConstruction, NurbsCurve>,
    helix_surfaces: Helices<'a, HelixSurfaceConstruction, NurbsSurface>,
    /// Helix surface constructions written as fitted B-spline surfaces
    /// because they carry no solved carrier.
    fitted_helix_surfaces: BTreeSet<String>,
    /// Helix constructions without a solved carrier whose B-spline fit
    /// failed, with the reason.
    failed_helix_fits: BTreeMap<String, &'static str>,
    /// Pcurves omitted because their surface is a fitted helix surface.
    fitted_surface_pcurves: BTreeSet<String>,
    /// Elliptical cone surfaces written as rational nets, whose u parameter
    /// is not the stored section angle.
    elliptical_cone_net_surfaces: BTreeSet<String>,
    /// Pcurves omitted because their surface is an elliptical cone net.
    elliptical_cone_net_pcurves: BTreeSet<String>,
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
    has_loop_omission_loss: bool,

    face_step_refs: FastMap<&'a str, Ref>,
    /// Surfaces that a written record uses other than through a face
    /// instance: the members of a geometric set.
    referenced_surfaces: FastSet<&'a str>,
    /// Position in `losses` of the unwritten-carrier losses, which are charged
    /// once the file's instances are settled.
    carrier_loss_index: usize,
    /// First emitted exact solid or shell for each body, used by AP242 tessellation links.
    body_step_refs: FastMap<String, Ref>,
    default_product_definition_shape: Option<Ref>,
    definition_shapes: FastMap<String, Ref>,
    /// The representation of each product definition shape.
    shape_representations: FastMap<Ref, Ref>,
    body_shape_refs: FastMap<String, Ref>,
    pub(crate) body_item_refs: FastMap<String, Vec<Ref>>,
    advanced_brep_items: FastSet<Ref>,
    /// Geometric sets of bounded surfaces that stand for sheet bodies.
    surface_set_items: FastSet<Ref>,
    /// The representation that holds each shape item, and the
    /// representation of the product definition shape it is written for.
    item_representations: FastMap<Ref, (Ref, Ref)>,
    /// Points and wires that stand for topology a region lost.
    region_recovery_items: FastSet<Ref>,
    body_step_item_refs: FastMap<String, Vec<Ref>>,
    product_step_refs: FastMap<String, Ref>,
    occurrence_step_refs: FastMap<String, Ref>,
    /// The definition of the document that each occurrence places, and the
    /// shape that its usage states for it.
    occurrence_prototypes: FastMap<String, (String, Ref)>,
    occurrence_cdsr_refs: BTreeMap<String, (Ref, Ref)>,
    hidden_occurrences: Vec<OccurrenceId>,
    tessellation_step_refs: FastMap<String, Ref>,
    /// The record of each mesh that the reader identifies it by.
    mesh_step_refs: FastMap<String, Ref>,
    /// The curve that each carrier in `drawn` is written as.
    drawn_curve_refs: FastMap<String, Ref>,
    drawn: pmi::Drawn<'a>,
    /// The shape items [`Self::build`] wrote for bodies and standalone
    /// geometry.
    model_items: Vec<Ref>,
    /// Whether the document states a product definition.
    states_structure: bool,
    /// The number of instances written before the first that states a
    /// record of the document other than its geometry and structure.
    scaffolding: usize,
    pmi_step_refs: FastMap<String, Ref>,
    written_appearance_bindings: BTreeSet<AppearanceBindingId>,
    /// The source attributes written as item names.
    written_attributes: FastSet<String>,
    member_names: std::sync::OnceLock<FastMap<&'a str, Option<usize>>>,
    topology_targets: std::sync::OnceLock<TopologyTargets<'a>>,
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
    length_unit: Option<Ref>,
    angle_unit: Option<Ref>,
    ratio_unit: Option<Ref>,
    geometry_emission_depth: usize,
    construction_supports: FastSet<&'a str>,
    construction_only: ownership::ConstructionOnly<'a>,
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

const KNOWN_CODEC_PREFIXES: &[&str] = &[
    "alibre",
    "cadir",
    "catia",
    "creo",
    "edrawings",
    "f3d",
    "fcstd",
    "iges",
    "inventor",
    "ironcad",
    "nx",
    "onshape",
    "parasolid",
    "pvz",
    "rhino",
    "sat",
    "sldasm",
    "sldprt",
    "solidcraft",
    "solidedge",
    "step",
    "test",
    "usd",
    "xt",
];

fn is_source_scoped_product_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if cadmpeg_ir::ids::is_valid_identity(trimmed) {
        return true;
    }
    trimmed.split_once(':').is_some_and(|(prefix, _)| {
        KNOWN_CODEC_PREFIXES
            .iter()
            .any(|known| prefix.eq_ignore_ascii_case(known))
    })
}

fn sanitize_neutral_product_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_source_scoped_product_id(trimmed) {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut pending_sep = false;
    for ch in trimmed.chars() {
        if ch.is_control() || matches!(ch, '#' | ':') {
            if !out.is_empty() {
                pending_sep = true;
            }
            continue;
        }
        if pending_sep {
            if !ch.is_whitespace()
                && ch != '-'
                && ch != '_'
                && !out.ends_with(char::is_whitespace)
                && !out.ends_with('-')
                && !out.ends_with('_')
            {
                out.push('-');
            }
            pending_sep = false;
        }
        out.push(ch);
    }
    let cleaned = out.trim().trim_matches('-').trim().to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn make_unique_id(candidate: String, used: &mut HashSet<String>) -> String {
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut suffix = 2_usize;
    loop {
        let next = format!("{candidate}-{suffix}");
        if used.insert(next.clone()) {
            return next;
        }
        suffix += 1;
    }
}

fn next_counter_id(counter: &mut usize, used: &mut HashSet<String>) -> String {
    loop {
        let index = *counter;
        *counter += 1;
        let candidate = format!("product-{index}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// The meshes of the document by what they display, as indices into the
/// tessellation arena.
#[derive(Default)]
struct MeshOwners<'a> {
    geometry: HashMap<&'a ProductDefinitionId, Vec<usize>>,
    display: HashMap<&'a ProductDefinitionId, Vec<usize>>,
    bodies: HashMap<&'a BodyId, Vec<usize>>,
    unresolved: Vec<usize>,
}

impl<'a> MeshOwners<'a> {
    fn new(meshes: &'a [Tessellation]) -> Self {
        let mut owners = Self::default();
        for (index, mesh) in meshes.iter().enumerate() {
            match &mesh.of {
                Meshed::Definition { definition, .. } => {
                    owners.geometry.entry(definition).or_default().push(index);
                }
                Meshed::Display { definition } => {
                    owners.display.entry(definition).or_default().push(index);
                }
                Meshed::Body { body, .. } => owners.bodies.entry(body).or_default().push(index),
                Meshed::Unresolved => owners.unresolved.push(index),
                Meshed::Presentation { .. } => {}
            }
        }
        owners
    }

    /// The meshes `product` shows, in arena order. `shared` is the
    /// definition whose product it defines, `is_root` admits the unresolved
    /// meshes, and `shows_bodies` the display meshes.
    fn of_product(
        &self,
        product: &ProductDefinition,
        shared: Option<&ProductDefinitionId>,
        is_root: bool,
        shows_bodies: bool,
    ) -> BTreeSet<usize> {
        let definitions = || std::iter::once(&product.id).chain(shared);
        let geometry = definitions().filter_map(|id| self.geometry.get(id));
        let display = definitions()
            .filter(|_| shows_bodies)
            .filter_map(|id| self.display.get(id));
        let bodies = product.bodies.iter().filter_map(|id| self.bodies.get(id));
        geometry
            .chain(display)
            .chain(bodies)
            .chain(is_root.then_some(&self.unresolved))
            .flatten()
            .copied()
            .collect()
    }
}

fn neutral_product_ids(
    products: &[&ProductDefinition],
    root_product: Option<&ProductDefinitionId>,
    shared_products: &HashMap<ProductDefinitionId, ProductDefinitionId>,
) -> Vec<String> {
    let mut used = HashSet::<String>::new();
    let mut base_ids = HashMap::<&ProductDefinitionId, String>::new();

    if let Some(root_id) = root_product {
        if let Some(root) = products
            .iter()
            .copied()
            .find(|product| &product.id == root_id)
        {
            let base = shared_products.get(&root.id).unwrap_or(&root.id);
            let candidate = root
                .part_number
                .as_deref()
                .and_then(sanitize_neutral_product_id)
                .or_else(|| {
                    root.source_name
                        .as_deref()
                        .and_then(sanitize_neutral_product_id)
                })
                .unwrap_or_else(|| "root".to_owned());
            let id = make_unique_id(candidate, &mut used);
            base_ids.insert(base, id);
        }
    }

    let mut counter = 1_usize;
    let mut variant_counts = HashMap::<&ProductDefinitionId, usize>::new();
    let mut result = Vec::with_capacity(products.len());

    for &product in products {
        let base = shared_products.get(&product.id).unwrap_or(&product.id);
        if let Some(base_id) = base_ids.get(base) {
            if Some(&product.id) == root_product {
                result.push(base_id.clone());
            } else {
                let ordinal = variant_counts
                    .entry(base)
                    .and_modify(|count| *count += 1)
                    .or_insert(2);
                result.push(format!("{base_id}-variant-{ordinal}"));
            }
            continue;
        }
        let id = if product.is_root() {
            let candidate = product
                .part_number
                .as_deref()
                .and_then(sanitize_neutral_product_id)
                .or_else(|| {
                    product
                        .source_name
                        .as_deref()
                        .and_then(sanitize_neutral_product_id)
                })
                .unwrap_or_else(|| "root".to_owned());
            make_unique_id(candidate, &mut used)
        } else {
            let candidate = product
                .part_number
                .as_deref()
                .and_then(sanitize_neutral_product_id)
                .or_else(|| {
                    product
                        .source_name
                        .as_deref()
                        .and_then(sanitize_neutral_product_id)
                })
                .or_else(|| {
                    product
                        .label
                        .as_deref()
                        .and_then(sanitize_neutral_product_id)
                });
            match candidate {
                Some(name) => make_unique_id(name, &mut used),
                None => next_counter_id(&mut counter, &mut used),
            }
        };
        base_ids.insert(base, id.clone());
        result.push(id);
    }

    result
}

impl<'a> Deref for Builder<'a> {
    type Target = face_emit::ModelTables<'a>;

    fn deref(&self) -> &Self::Target {
        &self.tables
    }
}

impl<'a> Builder<'a> {
    #[cfg(test)]
    pub(crate) fn new(
        ir: &'a CadIr,
        schema: StepSchema,
        recovered_edges: HashSet<EdgeId>,
        context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        Self::new_with_overlay(ir, schema, recovered_edges, &[], &[], None, context)
    }

    pub(crate) fn new_with_overlay(
        ir: &'a CadIr,
        schema: StepSchema,
        recovered_edges: HashSet<EdgeId>,
        edge_overrides: &'a [Edge],
        coedge_overrides: &'a [cadmpeg_ir::topology::Coedge],
        extra_curves_doc: Option<&'a CadIr>,
        context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let geom = &ir.geometry;
        let extra_curves: &'a [cadmpeg_ir::geometry::Curve] =
            extra_curves_doc.map_or(&[], |doc| doc.geometry.curves.as_slice());
        let coedge_override_map: FastMap<&'a str, &'a cadmpeg_ir::topology::Coedge> =
            if coedge_overrides.is_empty() {
                FastMap::default()
            } else {
                let mut map = FastMap::with_capacity_and_hasher(
                    coedge_overrides.len(),
                    FastBuildHasher::default(),
                );
                for coedge in coedge_overrides {
                    map.insert(coedge.id.as_str(), coedge);
                }
                map
            };
        let use_parallel_tables =
            cadmpeg_core::parallelism() > 1 && geom.faces.len() + geom.edges.len() >= 512;

        let build_coedge_maps = || {
            let mut loop_faces =
                FastMap::with_capacity_and_hasher(geom.loops.len(), FastBuildHasher::default());
            for face in &geom.faces {
                for loop_id in face.loops.stated() {
                    loop_faces.insert(loop_id.as_str(), face);
                }
            }
            let mut coedge_faces =
                FastMap::with_capacity_and_hasher(geom.coedges.len(), FastBuildHasher::default());
            for loop_ in &geom.loops {
                let Some(face) = loop_faces.get(loop_.id.as_str()).copied() else {
                    continue;
                };
                for coedge in loop_.coedges() {
                    coedge_faces.insert(coedge.as_str(), (face.surface.as_str(), face.id.as_str()));
                }
            }
            let mut edge_coedges = FastMap::<&'a str, Vec<PcurveUse<'a>>>::with_capacity_and_hasher(
                geom.edges.len(),
                FastBuildHasher::default(),
            );
            for coedge in &geom.coedges {
                let coedge = coedge_override_map
                    .get(coedge.id.as_str())
                    .copied()
                    .unwrap_or(coedge);
                let Some((surface, face)) = coedge_faces.get(coedge.id.as_str()) else {
                    continue;
                };
                for (use_index, pcurve) in coedge.pcurves.iter().enumerate() {
                    edge_coedges
                        .entry(coedge.edge.as_str())
                        .or_default()
                        .push(PcurveUse {
                            use_: pcurve,
                            use_index,
                            coedge: coedge.id.as_str(),
                            surface,
                            face,
                        });
                }
            }
            (coedge_faces, edge_coedges)
        };

        let (
            (coedge_faces, edge_coedges),
            points,
            bodies,
            shells,
            children,
            faces,
            loops,
            vertices,
            edges,
            coedges,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            surface_owners,
            curve_owners,
            model_index,
        ) = if use_parallel_tables {
            let mut slot_coedges = None;
            let mut slot_topo_a = None;
            let mut slot_topo_b = None;
            let mut slot_geom = None;
            let mut slot_index = None;
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    slot_coedges = Some(build_coedge_maps());
                });
                scope.spawn(|| {
                    slot_topo_a = Some((
                        face_emit::ArenaMap::from_slice(&geom.points, |p| p.id.as_str()),
                        face_emit::ArenaMap::from_slice(&geom.bodies, |b| b.id.as_str()),
                        face_emit::ArenaMap::from_slice(&geom.shells, |s| s.id.as_str()),
                        geom.child_lists(),
                        face_emit::ArenaMap::from_slice(&geom.faces, |f| f.id.as_str()),
                    ));
                });
                scope.spawn(|| {
                    slot_topo_b = Some((
                        face_emit::ArenaMap::from_slice(&geom.loops, |l| l.id.as_str()),
                        face_emit::ArenaMap::from_slice(&geom.vertices, |v| v.id.as_str()),
                        face_emit::ArenaMap::from_slice_with_overrides(
                            &geom.edges,
                            edge_overrides,
                            |e| e.id.as_str(),
                        ),
                        face_emit::ArenaMap::from_slice_with_overrides(
                            &geom.coedges,
                            coedge_overrides,
                            |c| c.id.as_str(),
                        ),
                    ));
                });
                scope.spawn(|| {
                    let surface_owners = geom.procedural_surface_owners();
                    let curve_owners = geom.procedural_curve_owners();
                    let mut procedural_surfaces = FastMap::with_capacity_and_hasher(
                        geom.procedural_surfaces.len(),
                        FastBuildHasher::default(),
                    );
                    for surface in &geom.procedural_surfaces {
                        if let Some(owner) = surface_owners.get(surface.id.as_str()) {
                            procedural_surfaces.insert(owner.as_str(), surface);
                        }
                    }
                    let mut procedural_curves = FastMap::with_capacity_and_hasher(
                        geom.procedural_curves.len(),
                        FastBuildHasher::default(),
                    );
                    for curve in &geom.procedural_curves {
                        if let Some(owner) = curve_owners.get(curve.id.as_str()) {
                            procedural_curves.insert(owner.as_str(), curve);
                        }
                    }
                    slot_geom = Some((
                        face_emit::ArenaMap::from_slice(&geom.surfaces, |s| s.id.as_str()),
                        face_emit::ArenaMap::from_slice_with_extras(
                            &geom.curves,
                            extra_curves,
                            |c| c.id.as_str(),
                        ),
                        face_emit::ArenaMap::from_slice(&geom.pcurves, |p| p.id.as_str()),
                        procedural_surfaces,
                        procedural_curves,
                        surface_owners,
                        curve_owners,
                    ));
                });
                scope.spawn(|| {
                    let idx = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
                    idx.warm_geometry();
                    slot_index = Some(idx);
                });
            });
            let model_index = slot_index.unwrap_or_else(|| {
                let idx = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
                idx.warm_geometry();
                idx
            });
            let (coedge_faces, edge_coedges) = slot_coedges.unwrap_or_else(build_coedge_maps);
            let (points, bodies, shells, children, faces) = slot_topo_a.unwrap_or_else(|| {
                (
                    face_emit::ArenaMap::from_slice(&geom.points, |p| p.id.as_str()),
                    face_emit::ArenaMap::from_slice(&geom.bodies, |b| b.id.as_str()),
                    face_emit::ArenaMap::from_slice(&geom.shells, |s| s.id.as_str()),
                    geom.child_lists(),
                    face_emit::ArenaMap::from_slice(&geom.faces, |f| f.id.as_str()),
                )
            });
            let (loops, vertices, edges, coedges) = slot_topo_b.unwrap_or_else(|| {
                (
                    face_emit::ArenaMap::from_slice(&geom.loops, |l| l.id.as_str()),
                    face_emit::ArenaMap::from_slice(&geom.vertices, |v| v.id.as_str()),
                    face_emit::ArenaMap::from_slice_with_overrides(
                        &geom.edges,
                        edge_overrides,
                        |e| e.id.as_str(),
                    ),
                    face_emit::ArenaMap::from_slice_with_overrides(
                        &geom.coedges,
                        coedge_overrides,
                        |c| c.id.as_str(),
                    ),
                )
            });
            let (
                surfaces,
                curves,
                pcurves,
                procedural_surfaces,
                procedural_curves,
                surface_owners,
                curve_owners,
            ) = slot_geom.unwrap_or_else(|| {
                let surface_owners = geom.procedural_surface_owners();
                let curve_owners = geom.procedural_curve_owners();
                let mut procedural_surfaces = FastMap::with_capacity_and_hasher(
                    geom.procedural_surfaces.len(),
                    FastBuildHasher::default(),
                );
                for surface in &geom.procedural_surfaces {
                    if let Some(owner) = surface_owners.get(surface.id.as_str()) {
                        procedural_surfaces.insert(owner.as_str(), surface);
                    }
                }
                let mut procedural_curves = FastMap::with_capacity_and_hasher(
                    geom.procedural_curves.len(),
                    FastBuildHasher::default(),
                );
                for curve in &geom.procedural_curves {
                    if let Some(owner) = curve_owners.get(curve.id.as_str()) {
                        procedural_curves.insert(owner.as_str(), curve);
                    }
                }
                (
                    face_emit::ArenaMap::from_slice(&geom.surfaces, |s| s.id.as_str()),
                    face_emit::ArenaMap::from_slice_with_extras(&geom.curves, extra_curves, |c| {
                        c.id.as_str()
                    }),
                    face_emit::ArenaMap::from_slice(&geom.pcurves, |p| p.id.as_str()),
                    procedural_surfaces,
                    procedural_curves,
                    surface_owners,
                    curve_owners,
                )
            });
            (
                (coedge_faces, edge_coedges),
                points,
                bodies,
                shells,
                children,
                faces,
                loops,
                vertices,
                edges,
                coedges,
                surfaces,
                curves,
                pcurves,
                procedural_surfaces,
                procedural_curves,
                surface_owners,
                curve_owners,
                model_index,
            )
        } else {
            let (coedge_faces, edge_coedges) = build_coedge_maps();
            let surface_owners = geom.procedural_surface_owners();
            let curve_owners = geom.procedural_curve_owners();
            let mut procedural_surfaces = FastMap::with_capacity_and_hasher(
                geom.procedural_surfaces.len(),
                FastBuildHasher::default(),
            );
            for surface in &geom.procedural_surfaces {
                if let Some(owner) = surface_owners.get(surface.id.as_str()) {
                    procedural_surfaces.insert(owner.as_str(), surface);
                }
            }
            let mut procedural_curves = FastMap::with_capacity_and_hasher(
                geom.procedural_curves.len(),
                FastBuildHasher::default(),
            );
            for curve in &geom.procedural_curves {
                if let Some(owner) = curve_owners.get(curve.id.as_str()) {
                    procedural_curves.insert(owner.as_str(), curve);
                }
            }
            (
                (coedge_faces, edge_coedges),
                face_emit::ArenaMap::from_slice(&geom.points, |p| p.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.bodies, |b| b.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.shells, |s| s.id.as_str()),
                geom.child_lists(),
                face_emit::ArenaMap::from_slice(&geom.faces, |f| f.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.loops, |l| l.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.vertices, |v| v.id.as_str()),
                face_emit::ArenaMap::from_slice_with_overrides(&geom.edges, edge_overrides, |e| {
                    e.id.as_str()
                }),
                face_emit::ArenaMap::from_slice_with_overrides(
                    &geom.coedges,
                    coedge_overrides,
                    |c| c.id.as_str(),
                ),
                face_emit::ArenaMap::from_slice(&geom.surfaces, |s| s.id.as_str()),
                face_emit::ArenaMap::from_slice_with_extras(&geom.curves, extra_curves, |c| {
                    c.id.as_str()
                }),
                face_emit::ArenaMap::from_slice(&geom.pcurves, |p| p.id.as_str()),
                procedural_surfaces,
                procedural_curves,
                surface_owners,
                curve_owners,
                cadmpeg_ir::index::ModelIndex::new_model_only(ir),
            )
        };
        let extra_model_index = extra_curves_doc.map(cadmpeg_ir::index::ModelIndex::new_model_only);

        let resolve_carrier = |id: &str| {
            surfaces
                .key_of(id)
                .or_else(|| curves.key_of(id))
                .or_else(|| points.key_of(id))
        };
        let mut construction_supports = None;
        let mut construction_only = None;
        if use_parallel_tables && context.resource_refusal().is_none() {
            enum OwnershipPart<'a> {
                Supports(FastSet<&'a str>),
                Only(ownership::ConstructionOnly<'a>),
            }
            let forks = context.fork_each(2, &[0_u8, 1_u8], |fork_ctx, &task| {
                if task == 0 {
                    ownership::construction_supports(ir, fork_ctx, resolve_carrier)
                        .ok()
                        .map(OwnershipPart::Supports)
                } else {
                    ownership::ConstructionOnly::new(
                        ir,
                        fork_ctx,
                        resolve_carrier,
                        &curve_owners,
                        &surface_owners,
                    )
                    .ok()
                    .map(OwnershipPart::Only)
                }
            });
            for forked in forks {
                if !context.commit_fork(&forked) {
                    break;
                }
                match forked.value {
                    OwnershipPart::Supports(s) => construction_supports = Some(s),
                    OwnershipPart::Only(o) => construction_only = Some(o),
                }
            }
        }
        let construction_supports = match construction_supports {
            Some(s) => s,
            None => ownership::construction_supports(ir, context, resolve_carrier)?,
        };
        let construction_only = match construction_only {
            Some(o) => o,
            None => ownership::ConstructionOnly::new(
                ir,
                context,
                resolve_carrier,
                &curve_owners,
                &surface_owners,
            )?,
        };
        drop(curve_owners);
        drop(surface_owners);

        let tables = face_emit::ModelTables {
            ir,
            schema,
            recovered_edges,
            points,
            bodies,
            shells,
            children,
            faces,
            loops,
            vertices,
            edges,
            coedges,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            edge_coedges,
            coedge_faces,
            model_index,
            extra_model_index,
            coedge_edge_occurrences: FastMap::default(),
            edge_occurrence_pcurves: FastMap::default(),
            split_edges: BTreeSet::new(),
            pcurve_period_shifts: FastMap::default(),
            implicit_outer_bounds: FastMap::default(),
            seam_rings: FastMap::default(),
            turned_spheres: FastMap::default(),
            collapsed_curveless_coedges: BTreeSet::new(),
            zero_area_faces: BTreeSet::new(),
            omitted_prototype_bodies: FastSet::default(),
            precomputed_directed_ranges: FastMap::default(),
            surface_faces: std::sync::OnceLock::new(),
        };
        let builder = Builder {
            tables,
            approximations: approximation::Approximator::new(ir, context),
            model_name: "cadmpeg_model",
            preserve_source_product_ids: false,
            region_shells: &[],
            cage_bodies: Vec::new(),
            emitter: Emitter::for_schema(schema),
            losses: Vec::new(),
            surface_refs: FastMap::with_capacity_and_hasher(
                geom.surfaces.len(),
                FastBuildHasher::default(),
            ),
            curve_refs: FastMap::with_capacity_and_hasher(
                geom.curves.len(),
                FastBuildHasher::default(),
            ),
            consumed_curves: BTreeSet::new(),
            edge_refs: FastMap::with_capacity_and_hasher(
                geom.edges.len(),
                FastBuildHasher::default(),
            ),
            edge_midpoints: FastMap::default(),
            context,
            precompute_error: None,
            edge_split_error: None,
            surface_error: None,
            edge_occurrence_refs: FastMap::default(),
            vertex_refs: FastMap::with_capacity_and_hasher(
                geom.vertices.len(),
                FastBuildHasher::default(),
            ),
            point_refs: FastMap::with_capacity_and_hasher(
                geom.points.len(),
                FastBuildHasher::default(),
            ),
            active_surfaces: BTreeSet::new(),
            active_curves: BTreeSet::new(),
            written_procedural_surfaces: BTreeSet::new(),
            written_procedural_curves: BTreeSet::new(),
            fitted_helix_curves: BTreeSet::new(),
            helix_curves: Helices::new(),
            helix_surfaces: Helices::new(),
            fitted_helix_surfaces: BTreeSet::new(),
            failed_helix_fits: BTreeMap::new(),
            fitted_surface_pcurves: BTreeSet::new(),
            elliptical_cone_net_surfaces: BTreeSet::new(),
            elliptical_cone_net_pcurves: BTreeSet::new(),
            sampled_surfaces: BTreeSet::new(),
            sampled_curves: BTreeSet::new(),
            written_analytic_surfaces: Vec::new(),
            curveless_edges: BTreeSet::new(),
            point_loop_curves: BTreeSet::new(),
            point_loop_points: BTreeSet::new(),
            boundary_points: BTreeSet::new(),
            unknown_surface_faces: BTreeSet::new(),
            non_finite_carriers: BTreeSet::new(),
            unsplit_open_edges: BTreeSet::new(),
            non_finite_constructions: BTreeSet::new(),
            topology_relation_losses: BTreeSet::new(),
            has_loop_omission_loss: false,
            face_step_refs: FastMap::with_capacity_and_hasher(
                geom.faces.len(),
                FastBuildHasher::default(),
            ),
            body_step_refs: FastMap::with_capacity_and_hasher(
                geom.bodies.len(),
                FastBuildHasher::default(),
            ),
            default_product_definition_shape: None,
            definition_shapes: FastMap::default(),
            shape_representations: FastMap::default(),
            body_shape_refs: FastMap::with_capacity_and_hasher(
                geom.bodies.len(),
                FastBuildHasher::default(),
            ),
            body_item_refs: FastMap::with_capacity_and_hasher(
                geom.bodies.len(),
                FastBuildHasher::default(),
            ),
            advanced_brep_items: FastSet::default(),
            surface_set_items: FastSet::default(),
            item_representations: FastMap::default(),
            region_recovery_items: FastSet::default(),
            body_step_item_refs: FastMap::with_capacity_and_hasher(
                geom.bodies.len(),
                FastBuildHasher::default(),
            ),
            product_step_refs: FastMap::default(),
            occurrence_step_refs: FastMap::default(),
            occurrence_prototypes: FastMap::default(),
            occurrence_cdsr_refs: BTreeMap::new(),
            hidden_occurrences: Vec::new(),
            tessellation_step_refs: FastMap::default(),
            mesh_step_refs: FastMap::default(),
            drawn_curve_refs: FastMap::default(),
            drawn: pmi::Drawn::default(),
            model_items: Vec::new(),
            states_structure: false,
            scaffolding: 0,
            pmi_step_refs: FastMap::default(),
            written_appearance_bindings: BTreeSet::new(),
            written_attributes: FastSet::default(),
            member_names: std::sync::OnceLock::new(),
            topology_targets: std::sync::OnceLock::new(),
            conflicted_appearance_bindings: BTreeSet::new(),
            appearance_binding_target_conflicts: BTreeMap::new(),
            hidden_appearance_items: Vec::new(),
            hidden_presentation_layer_items: Vec::new(),
            unstyled_colors: 0,
            unwritten_geometry_carriers: BTreeSet::new(),
            unwritten_pcurve_carriers: BTreeSet::new(),
            referenced_surfaces: FastSet::default(),
            carrier_loss_index: 0,
            missing_parent_products: BTreeSet::new(),
            empty_regions: BTreeSet::new(),
            empty_wire_regions: BTreeSet::new(),
            missing_wire_shells: BTreeSet::new(),
            hidden_bodies_without_items: BTreeSet::new(),
            hidden_presentation_layers_without_items: BTreeSet::new(),
            dangling_appearance_bindings: BTreeSet::new(),
            colorless_appearance_bindings: BTreeSet::new(),
            length_unit: None,
            angle_unit: None,
            ratio_unit: None,
            geometry_emission_depth: 0,
            construction_supports,
            construction_only,
        };
        Ok(builder)
    }

    pub(crate) fn precompute_tables(
        &mut self,
        workers: usize,
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        let support_feet =
            std::sync::Arc::<cadmpeg_ir::eval::nurbs_projection::SupportFeet>::default();
        self.tables
            .precompute_directed_ranges_with(self.context, workers, &support_feet);
        self.tables.pcurve_period_shifts =
            self.tables
                .loop_pcurve_period_shifts_parallel(self.context, workers, &support_feet)?;
        self.tables.implicit_outer_bounds =
            self.implicit_outer_bounds_parallel(workers, &support_feet)?;
        self.tables.seam_rings =
            self.tables
                .seam_rings_parallel(self.context, workers, &support_feet)?;
        self.tables.collapsed_curveless_coedges = self
            .tables
            .collapsed_curveless_coedges_parallel(self.context, workers, &support_feet)?;
        self.tables.zero_area_faces = self.tables.find_zero_area_faces();
        self.tables.turned_spheres = sphere_frame::turned_spheres(&self.tables);
        Ok(())
    }

    fn loss(&mut self, code: StepLossCode, message: String) {
        self.losses.push(code.note(message));
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        if matches!(
            code,
            StepLossCode::FaceOmittedOuterLoop
                | StepLossCode::FaceOmittedInnerLoop
                | StepLossCode::FaceOmittedUnclassifiedLoop
        ) {
            self.has_loop_omission_loss = true;
        }
        if self.topology_relation_losses.insert(identity) {
            self.loss(code, message);
        }
    }

    /// Records a loss about one region, which the note names by its id.
    fn region_loss(&mut self, region: &str, code: StepLossCode, message: String) {
        self.losses.push(code.note(message).with_entity(region));
    }

    fn region_relation_loss(
        &mut self,
        region: &str,
        identity: String,
        code: StepLossCode,
        message: String,
    ) {
        if self.topology_relation_losses.insert(identity) {
            self.region_loss(region, code, message);
        }
    }

    #[cfg(test)]
    pub(crate) fn build(&mut self) {
        self.build_with_workers(cadmpeg_core::parallelism());
    }

    fn build_with_workers(&mut self, workers: usize) {
        let graph = instances::lower(self.ir);
        self.tables.omitted_prototype_bodies = graph
            .omitted
            .iter()
            .flat_map(|(_, bodies)| bodies.iter().cloned())
            .collect();
        self.fit_ahead(workers);
        if let Err(limit) = self.precompute_tables(workers) {
            self.precompute_error = Some(limit.into());
            return;
        }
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
            .collect::<FastSet<_>>();
        let mut wire_edges = FastSet::default();
        let mut free_vertices = FastSet::default();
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

        self.drawn = pmi::Drawn::of(self.ir, self.schema);
        let mut emitted_items = self.emit_shape_items(context, workers);
        let standalone_items = self.emit_standalone_geometry();
        emitted_items.extend(standalone_items.iter().copied());
        self.model_items.clone_from(&emitted_items);
        self.emit_tessellations(&graph);
        self.states_structure =
            cadmpeg_ir::products::stated_definitions(&self.ir.model.product_definitions)
                .next()
                .is_some();
        if self.states_structure {
            self.emit_product_graph(context, &graph);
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
            self.shape_representations
                .insert(product_def_shape, representation);
            let meshes = self
                .ir
                .model
                .tessellations
                .iter()
                .filter(|mesh| !self.drawn.meshes.contains(mesh.id.as_str()))
                .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
                .collect::<Vec<_>>();
            self.attach_tessellations(representation, &meshes, context);
        }

        // Every instance emitted from here on writes a record of the
        // document. Before it, a document that states no structure has only
        // the writer's context and default product structure in the file.
        self.scaffolding = self.emitter.instance_count();

        self.emit_visibility(context);
        self.emit_presentation(context);
        self.emit_appearance_visibility();
        let drawings = drawing::Plan::of(self.ir, self.schema);
        let placements = self.emit_pmi(context, &drawings);
        self.emit_drawings(drawings, &placements, context);
        for mesh in &self.ir.model.tessellations {
            if let cadmpeg_ir::tessellation::Meshed::Presentation { presentation } = &mesh.of {
                if !self.pmi_step_refs.contains_key(presentation.as_str())
                    || !self.tessellation_step_refs.contains_key(mesh.id.as_str())
                {
                    self.loss(
                        StepLossCode::TessellationPmiUnwritable,
                        format!("PMI mesh '{}' was not written as an annotation", mesh.id),
                    );
                }
            }
        }
        self.emit_layers();
        self.emit_layer_visibility();
        self.emit_validation_properties(context);
    }

    /// The surfaces that a written face or geometric set uses, directly or as
    /// the support of a written construction.
    fn used_surfaces(&self) -> FastSet<&'a str> {
        let mut pending: Vec<&'a str> = self
            .ir
            .geometry
            .faces
            .iter()
            .filter(|face| {
                self.face_step_refs
                    .get(face.id.as_str())
                    .is_some_and(|reference| self.emitter.holds(*reference))
            })
            .map(|face| face.surface.as_str())
            .chain(self.referenced_surfaces.iter().copied())
            .collect();
        let mut used = FastSet::default();
        while let Some(surface) = pending.pop() {
            let held = self
                .surface_refs
                .get(surface)
                .is_some_and(|written| self.emitter.holds(written.reference));
            if !held || !used.insert(surface) {
                continue;
            }
            let Some(procedural) = self.procedural_surfaces.get(surface).copied() else {
                continue;
            };
            let native = self
                .written_procedural_surfaces
                .contains(procedural.id.as_str());
            let support = match procedural.definition() {
                ProceduralSurfaceDefinition::ParallelOffset(payload) if native => {
                    Some(payload.support())
                }
                ProceduralSurfaceDefinition::Offset(payload) if native => Some(payload.support()),
                ProceduralSurfaceDefinition::Subset(payload) if native => Some(payload.support()),
                ProceduralSurfaceDefinition::Replica { source, .. } if native => Some(source),
                ProceduralSurfaceDefinition::CurveBounded { support, .. }
                    if self.referenced_surfaces.contains(surface) =>
                {
                    Some(support)
                }
                _ => None,
            };
            pending.extend(support.map(cadmpeg_ir::ids::SurfaceId::as_str));
        }
        used
    }

    /// Whether the written curve `id` is a STEP construction or comes from a
    /// solved carrier, and not only from a fit of its construction.
    fn curve_is_stated(&self, id: &str) -> bool {
        self.procedural_curves.get(id).is_none_or(|procedural| {
            let construction = procedural.id.as_str();
            !self.fitted_helix_curves.contains(construction)
                && (!self.sampled_curves.contains(construction)
                    || self
                        .curves
                        .get(id)
                        .is_some_and(|curve| geometry::curve_is_supported(&curve.geometry)))
        })
    }

    /// Charges the carriers that the settled section does not hold, apart from
    /// those only a construction of written geometry names.
    fn charge_unwritten_carriers(&mut self) {
        if self.unwritten_geometry_carriers.is_empty() {
            return;
        }
        let edge_curves: FastMap<&str, &str> = self
            .ir
            .geometry
            .edges
            .iter()
            .filter_map(|edge| Some((edge.id.as_str(), edge.carrier.curve()?.as_str())))
            .collect();
        let used_surfaces = self.used_surfaces();
        let curve_written = |curve: &str| {
            self.curve_refs
                .get(curve)
                .is_some_and(|reference| self.emitter.holds(*reference))
        };
        let written_around = self.construction_only.written_around(
            |owner| {
                if self.surface_refs.contains_key(owner) {
                    used_surfaces.contains(owner)
                        && self
                            .procedural_surfaces
                            .get(owner)
                            .is_none_or(|procedural| {
                                let construction = procedural.id.as_str();
                                !self.sampled_surfaces.contains(construction)
                                    && !self.fitted_helix_surfaces.contains(construction)
                            })
                } else {
                    curve_written(owner) && self.curve_is_stated(owner)
                }
            },
            |owner| self.surface_refs.contains_key(owner) || self.curve_refs.contains_key(owner),
            curve_written,
            |edge| {
                self.edge_refs
                    .get(edge)
                    .is_some_and(|refs| refs.iter().all(|r| self.emitter.holds(*r)))
                    .then(|| edge_curves.get(edge).copied())
                    .flatten()
            },
        );
        let (construction_only, unwritten): (BTreeSet<String>, BTreeSet<String>) =
            std::mem::take(&mut self.unwritten_geometry_carriers)
                .into_iter()
                .partition(|id| written_around.contains(id.as_str()));
        let later = self.losses.split_off(self.carrier_loss_index);
        if !construction_only.is_empty() {
            let carriers = construction_only
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::GeometryConstructionCarrierNotWritten,
                format!(
                    "{} construction-only geometry carrier(s) were not written; the written \
                     geometry does not depend on them: {carriers}",
                    construction_only.len()
                ),
            );
        }
        if !unwritten.is_empty() {
            let carriers = unwritten
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::GeometryCarrierNotWritten,
                format!(
                    "{} geometry carrier(s) were not written: {carriers}",
                    unwritten.len()
                ),
            );
        }
        self.losses.extend(later);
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
        self.charge_unwritten_carriers();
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
        let mut body_candidates: BTreeMap<&str, Vec<(ColorSpec<'_>, &AppearanceBindingId)>> =
            BTreeMap::new();
        let mut face_candidates: BTreeMap<&str, Vec<(ColorSpec<'_>, &AppearanceBindingId)>> =
            BTreeMap::new();
        let mut dangling_appearance_bindings = BTreeSet::new();
        let mut colorless_appearance_bindings = BTreeSet::new();
        let mut colored = std::collections::HashSet::new();
        let mut resolved = Vec::new();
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
            if let AppearanceTarget::Tessellation(id) = &binding.target.entity {
                colored.insert(id.as_str());
            }
            let hidden = hidden_binding_ids.contains(binding.id.as_str());
            resolved.push((binding, appearance, color, hidden));
            let spec = ColorSpec {
                color,
                appearance: Some(appearance),
                hidden,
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

        let mut body_colors: BTreeMap<&str, ColorSpec<'_>> = BTreeMap::new();
        let mut face_colors: BTreeMap<&str, ColorSpec<'_>> = BTreeMap::new();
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

        let mut face_body: FastMap<&str, &str> =
            FastMap::with_capacity_and_hasher(ir.geometry.faces.len(), FastBuildHasher::default());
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

        // OCCT/VTK viewers read body colors from ADVANCED_FACE and ignore
        // MANIFOLD_SOLID_BREP. Bodies with no face use the shape carrier.
        let mut style_refs: FastMap<StyleCacheKey<'_>, Ref> = FastMap::default();
        let mut styled = Vec::new();
        for mesh in &ir.model.tessellations {
            let Meshed::Definition {
                color: Some(color), ..
            } = &mesh.of
            else {
                continue;
            };
            if colored.contains(mesh.id.as_str()) {
                continue;
            }
            if let Some(item) = self.tessellation_step_refs.get(mesh.id.as_str()).copied() {
                let style = self.surface_style(*color, "", &mut style_refs);
                styled.push(self.emit_styled_item(style, item, false));
            }
        }
        let mut faces: Vec<(&str, Ref)> = self
            .face_step_refs
            .iter()
            .map(|(id, r)| (*id, *r))
            .collect();
        faces.sort_by(|a, b| a.0.cmp(b.0));
        let mut styled_bodies: BTreeSet<&str> = BTreeSet::new();
        for (face_id, face) in &faces {
            if conflicting_face_targets.contains(*face_id) {
                continue;
            }
            let own = face_colors.get(*face_id).copied();
            let body = face_body.get(*face_id).copied();
            let inherited = body.and_then(|b| body_colors.get(b).copied());
            let Some(spec) = own.or(inherited) else {
                continue;
            };
            // The body color is only counted as represented when a face without
            // its own override receives it.
            let body_first_styled = own.is_none() && body.is_some_and(|b| styled_bodies.insert(b));
            if own.is_some() {
                if let Some(binding_ids) = face_candidates.get(*face_id) {
                    self.written_appearance_bindings
                        .extend(binding_ids.iter().map(|(_, id)| (*id).clone()));
                }
            } else if body_first_styled {
                if let Some(body_id) = body {
                    if let Some(binding_ids) = body_candidates.get(body_id) {
                        self.written_appearance_bindings
                            .extend(binding_ids.iter().map(|(_, id)| (*id).clone()));
                    }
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
        for (binding, appearance, color, hidden) in resolved {
            if self.written_appearance_bindings.contains(&binding.id)
                || self.conflicted_appearance_bindings.contains(&binding.id)
            {
                continue;
            }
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
                styled.push(self.emit_styled_item(style, target, hidden));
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
        let mut unstyled_targets = face_colors
            .keys()
            .filter(|id| !self.face_step_refs.contains_key(**id))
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
        let item = self.emitter.emit_entity("STYLED_ITEM", |out| {
            out.push_str("'color',(");
            push_ref(out, style);
            out.push_str("),");
            push_ref(out, target);
        });
        if hidden {
            self.hidden_appearance_items.push(item);
        }
        item
    }

    fn surface_style<'s>(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &'s str,
        cache: &mut FastMap<StyleCacheKey<'s>, Ref>,
    ) -> Ref {
        let key = StyleCacheKey::surface(name, color);
        if let Some(style) = cache.get(&key) {
            return *style;
        }
        let rgb = format!(
            "{},{},{}",
            Emitter::real(color.r()),
            Emitter::real(color.g()),
            Emitter::real(color.b())
        );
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

    fn curve_style<'s>(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &'s str,
        cache: &mut FastMap<StyleCacheKey<'s>, Ref>,
    ) -> Ref {
        let key = StyleCacheKey::curve(name, color);
        self.colour_style(key, color, name, cache, |emitter, colour| {
            let font = emitter.emit("DRAUGHTING_PRE_DEFINED_CURVE_FONT", &string("continuous"));
            emitter.emit(
                "CURVE_STYLE",
                &format!("'',{font},POSITIVE_LENGTH_MEASURE(0.1),{colour}"),
            )
        })
    }

    fn point_style<'s>(
        &mut self,
        color: cadmpeg_ir::topology::Color,
        name: &'s str,
        cache: &mut FastMap<StyleCacheKey<'s>, Ref>,
    ) -> Ref {
        let key = StyleCacheKey::point(name, color);
        self.colour_style(key, color, name, cache, |emitter, colour| {
            emitter.emit(
                "POINT_STYLE",
                &format!("'',.DOT.,POSITIVE_LENGTH_MEASURE(1.),{colour}"),
            )
        })
    }

    /// The style assignment for `name` in `color`, written once per `key`.
    /// `style` writes the style record over the `COLOUR_RGB` record.
    fn colour_style<'s>(
        &mut self,
        key: StyleCacheKey<'s>,
        color: cadmpeg_ir::topology::Color,
        name: &str,
        cache: &mut FastMap<StyleCacheKey<'s>, Ref>,
        style: impl FnOnce(&mut Emitter, Ref) -> Ref,
    ) -> Ref {
        if let Some(style) = cache.get(&key) {
            return *style;
        }
        let rgb = format!(
            "{},{},{}",
            Emitter::real(color.r()),
            Emitter::real(color.g()),
            Emitter::real(color.b())
        );
        let colour = self
            .emitter
            .emit("COLOUR_RGB", &format!("{},{rgb}", string(name)));
        let style = style(&mut self.emitter, colour);
        let assignment = self
            .emitter
            .emit("PRESENTATION_STYLE_ASSIGNMENT", &format!("({style})"));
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

    fn emit_product_graph(&mut self, context: Ref, graph: &instances::ProductGraph<'_>) {
        enum OccurrencePlacement {
            Proper { from: Ref, to: Ref },
            Reflected { operator: Ref },
        }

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

        for occurrence in &graph.suppressed {
            self.loss(
                StepLossCode::OccurrenceSuppressedOmitted,
                format!("suppressed occurrence '{occurrence}' was not written to STEP"),
            );
        }
        for occurrence in &graph.occurrences {
            if occurrence.visible == Some(false) {
                self.hidden_occurrences.push(occurrence.id.clone());
            }
        }
        for occurrence in &graph.occurrences {
            if occurrence.excluded_from_bom == Some(true) {
                self.loss(
                    StepLossCode::OccurrenceMetadataOmitted,
                    format!(
                        "bill-of-materials exclusion of occurrence '{}' was not represented in STEP",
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
        // Whether each external definition names no document; the first
        // definition of an id decides it.
        let mut external_unnamed = HashMap::<&ProductDefinitionId, Option<bool>>::new();
        for product in &graph.definitions {
            external_unnamed
                .entry(&product.id)
                .or_insert_with(|| match &product.storage {
                    Storage::External(document) => {
                        Some(*document == cadmpeg_ir::products::ExternalDocument::default())
                    }
                    _ => None,
                });
        }
        for (code, empty) in [
            (StepLossCode::OccurrenceExternalProduct, false),
            (StepLossCode::OccurrenceNoWritableProduct, true),
        ] {
            let count = occurrences
                .iter()
                .filter(|occurrence| {
                    external_unnamed.get(&occurrence.prototype) == Some(&Some(empty))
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
        let mut occurrence_placements = HashMap::<OccurrenceId, OccurrencePlacement>::new();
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
            if let Some(frame) = transform.proper_rigid_frame() {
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
                occurrence_placements.insert(
                    occurrence.id.clone(),
                    OccurrencePlacement::Proper { from, to },
                );
            } else if self.emitter.supports_operator_3d() && geometry::states_similarity(&transform)
            {
                if let Some(operator) =
                    geometry::transformation_operator(&mut self.emitter, transform)
                {
                    representation_placements
                        .entry(parent_product.clone())
                        .or_default()
                        .push(operator);
                    occurrence_placements.insert(
                        occurrence.id.clone(),
                        OccurrencePlacement::Reflected { operator },
                    );
                }
            }
        }
        let neutral_ids = (!self.preserve_source_product_ids)
            .then(|| neutral_product_ids(&products, root_product, &graph.shared_products));
        let mut definitions = HashMap::<ProductDefinitionId, Ref>::new();
        let mut representations = HashMap::<ProductDefinitionId, Ref>::new();
        let mut formations = HashMap::<ProductDefinitionId, Ref>::new();
        let mesh_owners = MeshOwners::new(&self.ir.model.tessellations);
        for (index, (&product, &name)) in products.iter().zip(&product_names).enumerate() {
            let product_id = if let Some(ids) = neutral_ids.as_ref() {
                ids[index].as_str()
            } else {
                product
                    .part_number
                    .as_deref()
                    .or(product.source_name.as_deref())
                    .unwrap_or(product.id.as_str())
            };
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
                let split_id = if let Some(ids) = neutral_ids.as_ref() {
                    ids[index].as_str()
                } else {
                    product.id.as_str()
                };
                (formation, split_id)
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
            self.definition_shapes
                .insert(product.id.as_str().to_owned(), shape);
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
            let shows_bodies = product.bodies.iter().any(|body| {
                self.body_item_refs
                    .get(body.as_str())
                    .is_some_and(|items| !items.is_empty())
            });
            let meshes = mesh_owners
                .of_product(
                    product,
                    graph.shared_products.get(&product.id),
                    root_product == Some(&product.id),
                    shows_bodies,
                )
                .into_iter()
                .map(|index| &self.ir.model.tessellations[index])
                .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
                .collect::<Vec<_>>();
            self.attach_tessellations(representation, &meshes, context);
            definitions.insert(product.id.clone(), definition);
            representations.insert(product.id.clone(), representation);
            self.shape_representations.insert(shape, representation);
        }

        let root_representation = root_product
            .or_else(|| (occurrences.is_empty() && products.len() == 1).then(|| &products[0].id))
            .and_then(|product| representations.get(product))
            .copied();
        if root_product.is_none() {
            let meshes = self
                .ir
                .model
                .tessellations
                .iter()
                .filter(|mesh| matches!(mesh.of, Meshed::Unresolved))
                .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
                .collect::<Vec<_>>();
            if !meshes.is_empty() {
                let shape = self.emit_product_structure();
                let origin = geometry::placement(
                    &mut self.emitter,
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::units::UnitVector3::Z_AXIS,
                    cadmpeg_ir::units::UnitVector3::X_AXIS,
                );
                let representation = self.emit_shape_representation(
                    "unresolved meshes",
                    Vec::new(),
                    vec![origin],
                    context,
                );
                self.emitter.emit(
                    "SHAPE_DEFINITION_REPRESENTATION",
                    &format!("{shape},{representation}"),
                );
                self.attach_tessellations(representation, &meshes, context);
            }
        }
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
            if !(transform.is_proper_rigid()
                || (self.emitter.supports_operator_3d() && geometry::states_similarity(&transform)))
            {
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
            if let Some(&shape) = self.definition_shapes.get(child_product.as_str()) {
                let prototype = graph
                    .shared_products
                    .get(child_product)
                    .unwrap_or(child_product);
                self.occurrence_prototypes.insert(
                    occurrence.id.as_str().to_owned(),
                    (prototype.as_str().to_owned(), shape),
                );
            }
            let usage_shape = self
                .emitter
                .emit("PRODUCT_DEFINITION_SHAPE", &format!("'','',{usage}"));
            let Some(placement) = occurrence_placements.get(&occurrence.id) else {
                continue;
            };
            let transform_ref = match *placement {
                OccurrencePlacement::Proper { from, to } => self
                    .emitter
                    .emit("ITEM_DEFINED_TRANSFORMATION", &format!("'','',{from},{to}")),
                OccurrencePlacement::Reflected { operator } => operator,
            };
            let relationship = self.emitter.emit_raw(
                "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
                &format!(
                    "( REPRESENTATION_RELATIONSHIP('','',{child_representation},{parent_representation}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION({transform_ref}) SHAPE_REPRESENTATION_RELATIONSHIP() )"
                ),
            );
            let cdsr = self.emitter.emit(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
                &format!("{relationship},{usage_shape}"),
            );
            if let Some(&child_origin) = product_origins.get(child_product) {
                self.occurrence_cdsr_refs
                    .insert(occurrence.id.as_str().to_owned(), (cdsr, child_origin));
            }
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
        let meshes = self
            .ir
            .model
            .tessellations
            .iter()
            .filter(|mesh| {
                mesh.of
                    .body()
                    .is_some_and(|id| bodies.iter().any(|body| &body.id == id))
            })
            .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
            .collect::<Vec<_>>();
        self.attach_tessellations(representation, &meshes, context);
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
        *self.length_unit.get_or_insert_with(|| {
            self.emitter.emit_raw(
                "LENGTH_UNIT",
                "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )",
            )
        })
    }

    fn emit_angle_unit(&mut self) -> Ref {
        *self.angle_unit.get_or_insert_with(|| {
            self.emitter.emit_raw(
                "PLANE_ANGLE_UNIT",
                "( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )",
            )
        })
    }

    fn emit_ratio_unit(&mut self) -> Ref {
        *self.ratio_unit.get_or_insert_with(|| {
            self.emitter
                .emit_raw("RATIO_UNIT", "( NAMED_UNIT(*) RATIO_UNIT() )")
        })
    }

    /// Emit one shape item per region; visibility is represented separately
    /// when the target application protocol supports `INVISIBILITY`.
    fn emit_shape_items(&mut self, context: Ref, workers: usize) -> Vec<Ref> {
        self.emit_shape_items_parallel(context, workers)
    }

    /// The shape items of the document in region order. A solid region whose
    /// shell roles are stated gives one item for each of its solids.
    fn region_items(&mut self) -> Vec<RegionItem<'a>> {
        let regions = &self.tables.ir.geometry.regions;
        let stated: FastMap<&str, &'a ShellRoles> = self
            .region_shells
            .iter()
            .map(|entry| (entry.region.as_str(), &entry.roles))
            .collect();
        let mut items = Vec::with_capacity(regions.len());
        for region in regions {
            let whole = RegionItem {
                region,
                solid: None,
            };
            let written_as_solid = !self.omitted_prototype_bodies.contains(&region.body)
                && self
                    .bodies
                    .get(region.body.as_str())
                    .is_some_and(|body| body.kind == BodyKind::Solid);
            let roles = stated.get(region.id.as_str()).copied();
            let reason = match roles {
                Some(ShellRoles::Solids(solids) | ShellRoles::AssumedVoids { solids, .. })
                    if written_as_solid =>
                {
                    if self
                        .children
                        .complete_shells(region)
                        .is_some_and(|shells| lists_every_shell_once(solids, shells))
                    {
                        items.extend(solids.iter().map(|solid| RegionItem {
                            region,
                            solid: Some(solid),
                        }));
                        if let Some(ShellRoles::AssumedVoids { reason, .. }) = roles {
                            self.loss(
                                StepLossCode::RegionVoidOwnerAssumed,
                                format!("region {}: {reason}", region.id),
                            );
                        }
                        continue;
                    }
                    "the stated solids do not list each shell of the region once"
                }
                Some(ShellRoles::Undecided(reason)) if written_as_solid => reason.as_str(),
                _ => {
                    items.push(whole);
                    continue;
                }
            };
            self.loss(
                StepLossCode::RegionShellOrderAssumed,
                format!(
                    "region {} was written with its first shell as the outer shell and each later shell as a void, because {reason}",
                    region.id
                ),
            );
            items.push(whole);
        }
        items
    }

    fn emit_shape_items_serial(&mut self, regions: &[RegionItem<'a>], context: Ref) -> Vec<Ref> {
        let mut items = Vec::new();
        for item in regions {
            let region = item.region;
            self.emitter.write_for(Some(region.body.as_str()));
            if self.omitted_prototype_bodies.contains(&region.body) {
                continue;
            }
            // §3.4: a region that is marked, or that holds a marked shell or
            // a partial face, is written as its stated shells and never as a
            // solid.
            let complete = item.complete_shells(&self.children);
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
            self.emit_brep_region_serial(
                region,
                region_shells,
                complete.is_none(),
                context,
                &mut items,
            );
        }
        self.emitter.write_for(None);
        items
    }

    pub(super) fn emit_brep_region_serial(
        &mut self,
        region: &'a cadmpeg_ir::topology::Region,
        region_shells: &[ShellId],
        partial: bool,
        context: Ref,
        items: &mut Vec<Ref>,
    ) {
        let body_kind = self
            .bodies
            .get(region.body.as_str())
            .map_or(BodyKind::General, |body| body.kind);
        let has_wire_topology = region_shells.iter().any(|shell_id| {
            self.shells
                .get(shell_id.as_str())
                .is_some_and(|shell| !shell.members.is_empty())
        });
        let mixed_wire = body_kind == BodyKind::General && has_wire_topology;
        let closed = body_kind == BodyKind::Solid;

        let Some((outer_id, void_ids)) = region_shells.split_first() else {
            self.empty_regions.insert(region.id.as_str().to_owned());
            return;
        };
        if closed && !partial {
            self.split_non_manifold_edges(region_shells);
        }
        let outer = face_emit::emit_shell_with(self, outer_id.as_str(), closed, false);
        if outer.is_none() && !self.is_zero_area_shell(outer_id.as_str()) {
            self.region_relation_loss(
                region.id.as_str(),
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
            if let Some(void) =
                face_emit::emit_shell_with(self, sid.as_str(), closed, void_reversed)
            {
                voids.push(void);
            } else if !self.is_zero_area_shell(sid.as_str()) {
                self.region_relation_loss(
                    region.id.as_str(),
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
            && voids.len() == self.written_void_count(void_ids)
            && voids.iter().all(|(_, shell_closed)| *shell_closed);
        let mut shell_refs = outer.iter().map(|(shell, _)| *shell).collect::<Vec<_>>();
        shell_refs.extend(voids.iter().map(|(shell, _)| *shell));
        let Some(first_shell) = shell_refs.first().copied() else {
            self.emit_region_fallback_geometry(region, region_shells, context, false, items);
            return;
        };
        if closed && !solid && !partial {
            self.region_loss(
                region.id.as_str(),
                StepLossCode::RegionSolidReducedToSheet,
                format!(
                    "region {} was written as a surface model because its solid shells are incomplete or open",
                    region.id
                ),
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
        self.emit_region_fallback_geometry(region, region_shells, context, wire_written, items);
    }

    fn emit_region_fallback_geometry(
        &mut self,
        region: &cadmpeg_ir::topology::Region,
        shells: &[ShellId],
        context: Ref,
        wire_written: bool,
        items: &mut Vec<Ref>,
    ) {
        if !self.has_loop_omission_loss
            && shells.iter().all(|shell_id| {
                self.shells.get(shell_id.as_str()).is_some_and(|shell| {
                    shell.free_vertices().next().is_none()
                        && shell.wire_edges().next().is_none()
                        && self
                            .children
                            .stated_shell_faces(&shell.id)
                            .iter()
                            .all(|face| {
                                self.face_step_refs.contains_key(face.id.as_str())
                                    || self.is_zero_area_face(face.id.as_str())
                            })
                })
            })
        {
            return;
        }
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
                if self.is_zero_area_face(face_id.as_str()) {
                    continue;
                }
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
            self.region_loss(
                region.id.as_str(),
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
                self.point_refs.insert(point.id.as_str(), reference);
                reference
            };
            if point_set.insert(reference) {
                points.push(reference);
            }
        }
        if points.is_empty() {
            return;
        }
        self.region_loss(
            region.id.as_str(),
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
        self.region_recovery_items.insert(shape_item);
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

    /// The qualifying faces for a `GEOMETRIC_SET` of a region whose faces are
    /// whole bounded surfaces: forward faces with no loops on a surface with no
    /// procedural construction whose solved geometry is NURBS, or on a
    /// rectangular parameter subset. An exact NURBS can be written wider than
    /// its face, and a sub-surface is written by its solved carrier, not a
    /// trim to its ranges, so neither qualifies.
    fn qualifying_surface_set_faces(&self, shells: &[ShellId]) -> Option<Vec<&'a Face>> {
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
        Some(faces)
    }

    fn emit_surface_set_region(&mut self, shells: &[ShellId]) -> Option<Ref> {
        let faces = self.qualifying_surface_set_faces(shells)?;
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
        self.referenced_surfaces
            .extend(faces.iter().map(|face| face.surface.as_str()));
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
        let ir = self.ir;
        let targets = self.topology_targets.get_or_init(|| {
            let mut targets = TopologyTargets::default();
            for annotation in &ir.model.pmi {
                for target in &annotation.targets {
                    targets.insert(&target.entity);
                }
                if let PmiDefinition::GeometricTolerance { zones, .. } = &annotation.definition {
                    for target in zones
                        .iter()
                        .flat_map(|zone| &zone.projections)
                        .flat_map(cadmpeg_ir::pmi::zones::ToleranceProjection::targets)
                    {
                        targets.insert(&target.entity);
                    }
                }
            }
            targets
        });
        if targets.faces.contains(face.id.as_str()) {
            return true;
        }
        if targets.edges.is_empty() && targets.vertices.is_empty() && targets.points.is_empty() {
            return false;
        }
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
            if targets.edges.contains(edge.id.as_str()) {
                return true;
            }
            for vertex in edge.vertices() {
                if targets.vertices.contains(vertex.as_str())
                    || self
                        .vertices
                        .get(vertex.as_str())
                        .is_some_and(|v| targets.points.contains(v.point.as_str()))
                {
                    return true;
                }
            }
        }
        false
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
            if let Some(curve) = self.tables.curves.get(boundary.as_str()).copied() {
                self.curve_refs.insert(curve.id.as_str(), member);
            }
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
        if let Some(face_rec) = self.tables.faces.get(face.id.as_str()).copied() {
            self.surface_refs.insert(
                face_rec.surface.as_str(),
                WrittenSurface {
                    reference,
                    chart: None,
                    reversed_normal: false,
                },
            );
        }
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
        let frame = transform.proper_rigid_frame();
        let similarity = frame.is_none()
            && self.emitter.supports_operator_3d()
            && geometry::states_similarity(&transform);
        if frame.is_none() && !similarity {
            self.loss(
                StepLossCode::BodyNonRigidTransform,
                format!("body '{body_id}' carries a non-rigid transform"),
            );
            return item;
        }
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
        let target = if let Some(frame) = frame {
            let rows = transform.rows();
            geometry::placement(
                &mut self.emitter,
                cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]),
                *frame.axis(),
                *frame.reference(),
            )
        } else if let Some(operator) =
            geometry::transformation_operator(&mut self.emitter, transform)
        {
            operator
        } else {
            self.loss(
                StepLossCode::BodyNonRigidTransform,
                format!("body '{body_id}' carries a non-rigid transform"),
            );
            return item;
        };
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

    fn emit_visibility(&mut self, context: Ref) {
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
            for occurrence_id in std::mem::take(&mut self.hidden_occurrences) {
                self.loss(
                    StepLossCode::OccurrenceMetadataOmitted,
                    format!(
                        "visibility of occurrence '{occurrence_id}' was not represented in STEP"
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
        for mesh in &self.ir.model.tessellations {
            if matches!(
                mesh.of,
                Meshed::Definition {
                    visible: Some(false),
                    ..
                }
            ) {
                if let Some(item) = self.tessellation_step_refs.get(mesh.id.as_str()).copied() {
                    hidden.push(item);
                }
            }
        }
        self.hidden_bodies_without_items
            .extend(hidden_without_items);
        let mut null_style = None;
        let mut base_styles = BTreeMap::<u64, Ref>::new();
        let mut occurrence_styled_items = Vec::new();
        for occurrence_id in std::mem::take(&mut self.hidden_occurrences) {
            if let Some(&(cdsr, child_origin)) =
                self.occurrence_cdsr_refs.get(occurrence_id.as_str())
            {
                let style_assignment = *null_style.get_or_insert_with(|| {
                    self.emitter
                        .emit("PRESENTATION_STYLE_ASSIGNMENT", "(NULL_STYLE(.NULL.))")
                });
                let base_style = *base_styles.entry(child_origin.0).or_insert_with(|| {
                    let item = self.emitter.emit(
                        "STYLED_ITEM",
                        &format!("'',({style_assignment}),{child_origin}"),
                    );
                    occurrence_styled_items.push(item);
                    item
                });
                let overriding = self.emitter.emit(
                    "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM",
                    &format!("'',({style_assignment}),{child_origin},{base_style},({cdsr})"),
                );
                occurrence_styled_items.push(overriding);
                hidden.push(overriding);
            } else {
                self.loss(
                    StepLossCode::OccurrenceMetadataOmitted,
                    format!(
                        "visibility of occurrence '{occurrence_id}' was not represented in STEP"
                    ),
                );
            }
        }
        if !occurrence_styled_items.is_empty() {
            self.emitter.emit(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
                &format!("'',{},{context}", refs(&occurrence_styled_items)),
            );
        }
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
        let code = StepLossCode::HiddenAppearanceVisibilityUnsupported;
        if self.writes_visibility(hidden_bindings, code, "appearance binding")
            && !self.hidden_appearance_items.is_empty()
        {
            self.emitter
                .emit("INVISIBILITY", &refs(&self.hidden_appearance_items));
        }
    }

    fn emit_layer_visibility(&mut self) {
        let hidden_layers =
            cadmpeg_ir::presentation::hidden_layers(&self.ir.model.presentation_layers).len();
        let code = StepLossCode::HiddenPresentationLayerVisibilityUnsupported;
        if self.writes_visibility(hidden_layers, code, "presentation layer")
            && !self.hidden_presentation_layer_items.is_empty()
        {
            self.emitter
                .emit("INVISIBILITY", &refs(&self.hidden_presentation_layer_items));
        }
    }

    /// Whether to write the invisibility of `hidden` assignments of `subject`.
    /// A target that cannot state it takes the loss `code`.
    fn writes_visibility(&mut self, hidden: usize, code: StepLossCode, subject: &str) -> bool {
        if hidden == 0 {
            return false;
        }
        let supported = self.schema.supports_visibility();
        if !supported {
            self.loss(
                code,
                format!(
                    "{hidden} hidden {subject} visibility assignment(s) are unsupported by {}; \
                     this write target does not emit INVISIBILITY",
                    self.schema.file_schema()
                ),
            );
        }
        supported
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
        let owned_surfaces: FastSet<_> = self
            .ir
            .geometry
            .faces
            .iter()
            .map(|face| face.surface.as_str())
            .collect();
        let owned_curves: FastSet<_> = self
            .ir
            .geometry
            .edges
            .iter()
            .map(|edge| {
                self.tables
                    .edges
                    .get(edge.id.as_str())
                    .copied()
                    .unwrap_or(edge)
            })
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
        let owned_points: FastSet<_> = self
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
        for curve in self.ir.geometry.curves.iter().chain(
            self.tables
                .extra_model_index
                .iter()
                .flat_map(|idx| idx.ir().geometry.curves.iter()),
        ) {
            if !self.curve_refs.contains_key(curve.id.as_str())
                && !self.point_loop_curves.contains(curve.id.as_str())
                && (owned_curves.contains(curve.id.as_str())
                    // A moved copy stands for a support curve. An edge
                    // still needs the curve's own record.
                    || (!self.consumed_curves.contains(curve.id.as_str())
                        && ownership::is_support(
                            curve.id.as_str(),
                            curve.source_object.as_ref(),
                            &self.construction_supports,
                        )))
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
                members.push(self.name_member(&surface_id, reference));
                has_surfaces = true;
                if let Some(surface) = self.tables.surfaces.get(surface_id.as_str()).copied() {
                    self.referenced_surfaces.insert(surface.id.as_str());
                }
            } else {
                self.unwritten_geometry_carriers.insert(surface_id);
            }
        }
        let curve_ids = self
            .ir
            .geometry
            .curves
            .iter()
            .chain(
                self.tables
                    .extra_model_index
                    .iter()
                    .flat_map(|idx| idx.ir().geometry.curves.iter()),
            )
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
                if self.drawn.curves.contains(curve_id.as_str()) {
                    self.drawn_curve_refs.insert(curve_id, reference);
                } else {
                    members.push(self.name_member(&curve_id, reference));
                }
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
            .map(|point| point.id.as_str())
            .collect::<Vec<_>>();
        for point_id in point_ids {
            self.emitter.write_for(Some(point_id));
            let Some(point) = self.points.get(point_id).copied() else {
                continue;
            };
            let reference = geometry::point(&mut self.emitter, point.position().get());
            let reference = self.name_member(point_id, reference);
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

    fn emit_tessellations(&mut self, graph: &instances::ProductGraph<'_>) {
        if self.ir.model.tessellations.is_empty() {
            return;
        }
        if !self.schema.supports_tessellation() {
            for mesh in &self.ir.model.tessellations {
                self.loss(StepLossCode::TessellationRequiresAp242, format!(
                    "tessellation '{}' requires an AP242 target; {} does not carry tessellated geometry",
                    mesh.id, self.schema.file_schema()
                ));
            }
            return;
        }

        let ir = self.ir;
        let has_structure = cadmpeg_ir::products::stated_definitions(&ir.model.product_definitions)
            .next()
            .is_some();
        let mut displayable = std::collections::HashSet::new();
        if has_structure {
            for product in &graph.definitions {
                if !matches!(product.storage, Storage::External(_))
                    && product.bodies.iter().any(|body| {
                        self.body_item_refs
                            .get(body.as_str())
                            .is_some_and(|items| !items.is_empty())
                    })
                {
                    displayable.insert(&product.id);
                    displayable.extend(graph.shared_products.get(&product.id));
                }
            }
        }
        for mesh in &ir.model.tessellations {
            let omit_display = match &mesh.of {
                Meshed::Display { definition } => !displayable.contains(definition),
                Meshed::Presentation { .. } => !self.drawn.meshes.contains(mesh.id.as_str()),
                _ => false,
            };
            if omit_display {
                self.loss(
                    StepLossCode::TessellationDisplayOmitted,
                    format!("display mesh '{}' was not written", mesh.id),
                );
                continue;
            }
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
                    continue;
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
            let mesh_name = match &mesh.of {
                Meshed::Definition {
                    name: Some(name), ..
                } => name.as_str(),
                _ => mesh.id.as_str(),
            };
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
                        string(mesh_name),
                        mesh_vertices.len()
                    ),
                );
                self.mesh_step_refs.insert(mesh.id.to_string(), face);
                self.emitter.emit(
                    if kind == BodyKind::Solid {
                        "TESSELLATED_SOLID"
                    } else {
                        "TESSELLATED_SHELL"
                    },
                    &format!("{},({face}),{link}", string(mesh_name)),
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
                        string(mesh_name),
                        mesh_vertices.len()
                    ),
                )
            };
            if matches!(mesh.of, Meshed::Unresolved) {
                self.loss(
                    StepLossCode::TessellationRoleUnresolved,
                    format!("mesh '{}' was written with an unresolved role", mesh.id),
                );
            }
            self.tessellation_step_refs
                .insert(mesh.id.to_string(), item);
            self.mesh_step_refs
                .entry(mesh.id.to_string())
                .or_insert(item);
        }
        self.emitter.write_for(None);
    }

    fn attach_tessellations(&mut self, representation: Ref, items: &[Ref], context: Ref) {
        if !items.is_empty() {
            let tessellated = self.emitter.emit(
                "TESSELLATED_SHAPE_REPRESENTATION",
                &format!("'',{},{context}", refs(items)),
            );
            self.emitter.emit(
                "SHAPE_REPRESENTATION_RELATIONSHIP",
                &format!("'','',{representation},{tessellated}"),
            );
        }
    }

    /// Assign each coedge of an edge that these closed shells use more than
    /// twice to a forward and reversed use pair written as its own edge.
    fn split_non_manifold_edges(&mut self, shells: &[ShellId]) {
        parallel::split_non_manifold_edges_into(&mut self.tables, shells);
    }

    fn emit_edge(&mut self, edge_id: &str) -> Option<Vec<Ref>> {
        let key = self.tables.edges.get(edge_id).copied()?.id.as_str();
        face_emit::emit_edge_with(self, key)
    }

    fn emit_surface(&mut self, surface_id: &str) -> Option<Ref> {
        let key = self.tables.surfaces.get(surface_id).copied()?.id.as_str();
        face_emit::emit_surface_with(self, key)
    }

    fn surface_chart(&self, surface_id: &str) -> Option<geometry::WrittenChart> {
        face_emit::EmitStore::surface_chart(self, surface_id)
    }

    fn emit_rectangular_trim(
        &mut self,
        surface: Ref,
        ranges: [[f64; 2]; 2],
        same_sense: [bool; 2],
        chart: Option<geometry::WrittenChart>,
    ) -> Ref {
        face_emit::emit_rectangular_trim_with(self, surface, ranges, same_sense, chart)
    }

    fn emit_composite(
        &mut self,
        entity: &'static str,
        segments: &[cadmpeg_ir::geometry::CompositeCurveSegment],
        self_intersect: Option<bool>,
    ) -> Option<Ref> {
        face_emit::emit_composite_with(self, entity, segments, self_intersect)
    }

    pub(crate) fn emit_curve(&mut self, curve_id: &str) -> Option<Ref> {
        let key = self.tables.curves.get(curve_id).copied()?.id.as_str();
        face_emit::emit_curve_with(self, key)
    }

    fn fit_ahead(&mut self, workers: usize) {
        struct AheadWalker<'a, 'b> {
            tables: &'b face_emit::ModelTables<'a>,
            requests: Vec<approximation::AheadRequest<'a>>,
            seen_surfaces: FastSet<&'a str>,
            seen_curves: FastSet<&'a str>,
            seen_helix_surfaces: FastSet<&'a str>,
            seen_helix_curves: FastSet<&'a str>,
            helix_surfaces: Vec<(&'a str, &'a HelixSurfaceConstruction)>,
            helix_curves: Vec<(&'a str, &'a HelixCurveConstruction)>,
        }

        impl<'a> AheadWalker<'a, '_> {
            fn visit_surface(&mut self, surface: &'a str, depth: usize) {
                if depth >= 256 || !self.seen_surfaces.insert(surface) {
                    return;
                }
                if let Some((id, helix)) = self.tables.unsolved_helix_surface(surface) {
                    if self.seen_helix_surfaces.insert(id) {
                        self.helix_surfaces.push((id, helix));
                    }
                    return;
                }
                let Some(carrier) = self.tables.surfaces.get(surface).copied() else {
                    return;
                };
                let solved = carrier.geometry.solved();
                if let Some(procedural) = self.tables.procedural_surfaces.get(surface).copied() {
                    let definition = procedural.definition();
                    if will_emit_procedural_surface(
                        &self.tables.model_index,
                        solved,
                        definition,
                        Some(procedural),
                        &self.tables.procedural_surfaces,
                    ) {
                        match definition {
                            ProceduralSurfaceDefinition::LinearSweep(payload) => {
                                self.visit_curve(payload.directrix().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::Extrusion(payload) => {
                                self.visit_curve(payload.directrix().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                                self.visit_curve(payload.directrix().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::ParallelOffset(payload) => {
                                self.visit_surface(payload.support().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::Offset(payload) => {
                                self.visit_surface(payload.support().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::Subset(payload) => {
                                self.visit_surface(payload.support().as_str(), depth + 1);
                            }
                            ProceduralSurfaceDefinition::Replica { source, .. } => {
                                self.visit_surface(source.as_str(), depth + 1);
                            }
                            _ => {}
                        }
                        return;
                    }
                    if matches!(definition, ProceduralSurfaceDefinition::Helix { .. }) {
                        return;
                    }
                }
                if !solved.is_some_and(geometry::surface_is_supported) {
                    self.requests
                        .push(approximation::AheadRequest::Surface(surface));
                }
            }

            fn visit_curve(&mut self, curve: &'a str, depth: usize) {
                if depth >= 256 || !self.seen_curves.insert(curve) {
                    return;
                }
                let Some(carrier) = self.tables.curves.get(curve).copied() else {
                    return;
                };
                if let Some(procedural) = self.tables.procedural_curves.get(curve).copied() {
                    let definition = procedural.definition();
                    if let Some((id, helix)) = self.tables.unsolved_helix(curve) {
                        if self.seen_helix_curves.insert(id) {
                            self.helix_curves.push((id, helix));
                        }
                        return;
                    }
                    if will_emit_procedural_curve(definition) {
                        match definition {
                            ProceduralCurveDefinition::Subset(payload) => {
                                self.visit_curve(payload.source().as_str(), depth + 1);
                            }
                            ProceduralCurveDefinition::Replica { source, .. } => {
                                self.visit_curve(source.as_str(), depth + 1);
                            }
                            ProceduralCurveDefinition::SpatialOffset(payload) => {
                                self.visit_curve(payload.source().as_str(), depth + 1);
                            }
                            _ => {}
                        }
                        return;
                    }
                    if let CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                        segments, ..
                    }) = &carrier.geometry
                    {
                        for segment in segments {
                            self.visit_curve(segment.curve.as_str(), depth + 1);
                        }
                        return;
                    }
                    let constructed = matches!(definition, ProceduralCurveDefinition::Helix(_));
                    if constructed {
                        return;
                    }
                    if matches!(definition, ProceduralCurveDefinition::Intersection { .. }) {
                        self.requests
                            .push(approximation::AheadRequest::ExactIntersection(curve));
                    }
                    if !geometry::curve_is_supported(&carrier.geometry) {
                        self.requests
                            .push(approximation::AheadRequest::Sampled(curve));
                    }
                } else if let CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                    segments,
                    ..
                }) = &carrier.geometry
                {
                    for segment in segments {
                        self.visit_curve(segment.curve.as_str(), depth + 1);
                    }
                }
            }
        }

        if self.ir.geometry.procedural_surfaces.is_empty()
            && self.ir.geometry.procedural_curves.is_empty()
            && self.ir.geometry.surfaces.iter().all(|s| {
                s.geometry
                    .solved()
                    .is_some_and(geometry::surface_is_supported)
            })
            && self
                .ir
                .geometry
                .curves
                .iter()
                .all(|c| geometry::curve_is_supported(&c.geometry))
        {
            return;
        }

        let mut walker = AheadWalker {
            tables: &self.tables,
            requests: Vec::new(),
            seen_surfaces: FastSet::default(),
            seen_curves: FastSet::default(),
            seen_helix_surfaces: FastSet::default(),
            seen_helix_curves: FastSet::default(),
            helix_surfaces: Vec::new(),
            helix_curves: Vec::new(),
        };

        for region in &self.ir.geometry.regions {
            if self.omitted_prototype_bodies.contains(&region.body) {
                continue;
            }
            let complete = self.children.complete_shells(region);
            let stated: Vec<ShellId>;
            let region_shells = match complete {
                Some(shells) => shells,
                None => {
                    stated = region.stated_shells().cloned().collect();
                    stated.as_slice()
                }
            };
            for shell_id in region_shells {
                let Some(shell) = self.shells.get(shell_id.as_str()).copied() else {
                    continue;
                };
                for face in self.children.stated_shell_faces(&shell.id) {
                    if face.loops.is_partial() {
                        continue;
                    }
                    let outer_bound = self.tables.implicit_outer_bounds.get(face.id.as_str());
                    if matches!(outer_bound, Some(implicit_outer::OuterBound::Unwritable(_))) {
                        continue;
                    }
                    let is_spindle = matches!(
                        outer_bound,
                        Some(implicit_outer::OuterBound::Closed(bound))
                            if matches!(bound.as_ref(), closed_surfaces::ClosedBound::Spindle(_))
                    );
                    if !is_spindle {
                        walker.visit_surface(face.surface.as_str(), 0);
                    }
                    if let Some(boundary) = face.loops.boundary() {
                        for loop_id in boundary {
                            let Some(lp) = self.loops.get(loop_id.as_str()).copied() else {
                                continue;
                            };
                            for coedge_id in lp.coedges() {
                                let Some(coedge) = self.coedges.get(coedge_id.as_str()).copied()
                                else {
                                    continue;
                                };
                                let edge_id = coedge.edge.as_str();
                                let Some(edge) = self.edges.get(edge_id).copied() else {
                                    continue;
                                };
                                if let Some(curve) = edge.curve() {
                                    walker.visit_curve(curve.as_str(), 0);
                                }
                                // `emit_pcurve_with` resolves each associated pcurve's surface.
                                if let Some(occ) =
                                    self.tables.coedge_edge_occurrences.get(coedge.id.as_str())
                                {
                                    if let Some(uses) =
                                        self.tables.edge_occurrence_pcurves.get(&(edge_id, *occ))
                                    {
                                        for use_ in uses {
                                            walker.visit_surface(use_.surface, 0);
                                        }
                                    }
                                } else if let Some(uses) = self.tables.edge_coedges.get(edge_id) {
                                    for use_ in uses {
                                        walker.visit_surface(use_.surface, 0);
                                    }
                                }
                            }
                        }
                    }
                }
                for edge_id in shell.wire_edges() {
                    if let Some(edge) = self.edges.get(edge_id.as_str()).copied() {
                        if let Some(curve) = edge.curve() {
                            walker.visit_curve(curve.as_str(), 0);
                        }
                    }
                }
            }
        }
        let region_helix_surfaces = walker.helix_surfaces.len();
        let region_helix_curves = walker.helix_curves.len();
        for face in &self.ir.geometry.faces {
            walker.visit_surface(face.surface.as_str(), 0);
        }
        for surface in &self.ir.geometry.surfaces {
            walker.visit_surface(surface.id.as_str(), 0);
        }
        for edge in &self.ir.geometry.edges {
            let edge = self
                .tables
                .edges
                .get(edge.id.as_str())
                .copied()
                .unwrap_or(edge);
            if let Some(curve) = edge.curve() {
                walker.visit_curve(curve.as_str(), 0);
            }
        }
        for curve in &self.ir.geometry.curves {
            walker.visit_curve(curve.id.as_str(), 0);
        }

        walker.helix_surfaces.reverse();
        walker.helix_curves.reverse();
        self.helix_surfaces.pending = walker.helix_surfaces;
        self.helix_curves.pending = walker.helix_curves;
        let tolerance = self.tables.ir.tolerances.linear;
        self.helix_surfaces
            .pre_fit_tail(self.context, workers, region_helix_surfaces, |h| {
                helix_surface_nurbs(h, tolerance)
            });
        self.helix_curves
            .pre_fit_tail(self.context, workers, region_helix_curves, |h| {
                helix_nurbs(h, tolerance)
            });
        self.approximations
            .fit_requests_ahead_with_workers(&walker.requests, workers);
    }

    #[cfg(test)]
    pub(super) fn emit_coedge_edge(
        &mut self,
        coedge: &'a cadmpeg_ir::topology::Coedge,
    ) -> Option<Vec<Ref>> {
        face_emit::emit_coedge_edge_with(self, coedge)
    }

    #[cfg(test)]
    pub(super) fn directed_use_range(
        &self,
        pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        range: Option<cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange>,
        surface: &str,
        edge: &Edge,
    ) -> Result<Option<[f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
        self.tables
            .directed_use_range(self.context, pcurve, range, surface, edge)
    }

    #[cfg(test)]
    pub(super) fn coedge_pcurve_ends(
        &self,
        coedge: &str,
    ) -> Result<Option<PcurveEnds>, cadmpeg_core::decode::ResourceLimit> {
        self.tables.coedge_pcurve_ends(self.context, coedge)
    }
}

impl<'a> face_emit::EmitStore<'a> for Builder<'a> {
    type Emitter = Emitter;

    fn emitter(&mut self) -> &mut Self::Emitter {
        &mut self.emitter
    }

    fn tables(&self) -> &face_emit::ModelTables<'a> {
        &self.tables
    }

    fn context(&self) -> &cadmpeg_core::decode::DecodeContext<'_> {
        self.context
    }

    fn get_surface(&mut self, id: &'a str) -> Option<WrittenSurface> {
        self.surface_refs.get(id).copied()
    }

    fn insert_surface(&mut self, id: &'a str, written: WrittenSurface) {
        self.surface_refs.insert(id, written);
    }

    fn surface_chart(&self, surface_id: &str) -> Option<geometry::WrittenChart> {
        self.surface_refs
            .get(surface_id)
            .and_then(|surface| surface.chart)
    }

    fn surface_normal_reversed(&self, surface_id: &str) -> bool {
        self.surface_refs
            .get(surface_id)
            .is_some_and(|surface| surface.reversed_normal)
    }

    fn surface_is_fitted_helix(&self, surface_id: &str) -> bool {
        self.tables
            .procedural_surfaces
            .get(surface_id)
            .is_some_and(|procedural| self.fitted_helix_surfaces.contains(procedural.id.as_str()))
    }

    fn surface_is_elliptical_cone_net(&self, surface_id: &str) -> bool {
        self.elliptical_cone_net_surfaces.contains(surface_id)
    }

    fn get_curve(&mut self, id: &'a str) -> Option<Ref> {
        self.curve_refs.get(id).copied()
    }

    fn insert_curve(&mut self, id: &'a str, r: Ref) {
        self.curve_refs.insert(id, r);
    }

    fn note_consumed_curve(&mut self, id: &'a str) {
        self.consumed_curves.insert(id);
    }

    fn get_edge(&mut self, id: &'a str) -> Option<Vec<Ref>> {
        self.edge_refs.get(id).cloned()
    }

    fn insert_edge(&mut self, id: &'a str, refs: Vec<Ref>) {
        self.edge_refs.insert(id, refs);
    }

    fn get_edge_occ(&mut self, id: &'a str, occ: usize) -> Option<Vec<Ref>> {
        self.edge_occurrence_refs.get(&(id, occ)).cloned()
    }

    fn insert_edge_occ(&mut self, id: &'a str, occ: usize, refs: Vec<Ref>) {
        self.edge_occurrence_refs.insert((id, occ), refs);
    }

    fn get_edge_midpoint(&mut self, id: &'a str) -> Option<Ref> {
        self.edge_midpoints.get(id).copied()
    }

    fn insert_edge_midpoint(&mut self, id: &'a str, r: Ref) {
        self.edge_midpoints.insert(id, r);
    }

    fn get_vertex(&mut self, id: &'a str) -> Option<Ref> {
        self.vertex_refs.get(id).copied()
    }

    fn insert_vertex(&mut self, id: &'a str, r: Ref) {
        self.vertex_refs.insert(id, r);
    }

    fn insert_point(&mut self, id: &'a str, r: Ref) {
        self.point_refs.insert(id, r);
    }

    fn insert_face(&mut self, id: &'a str, r: Ref) {
        self.face_step_refs.insert(id, r);
    }

    fn depth(&self) -> usize {
        self.geometry_emission_depth
    }

    fn set_depth(&mut self, depth: usize) {
        self.geometry_emission_depth = depth;
    }

    fn insert_active_surface(&mut self, id: &'a str) -> bool {
        self.active_surfaces.insert(id)
    }

    fn remove_active_surface(&mut self, id: &str) {
        self.active_surfaces.remove(id);
    }

    fn insert_active_curve(&mut self, id: &'a str) -> bool {
        self.active_curves.insert(id)
    }

    fn remove_active_curve(&mut self, id: &str) {
        self.active_curves.remove(id);
    }

    fn resolve_unsolved_helix_surface(
        &mut self,
        id: &'a str,
        helix: &'a HelixSurfaceConstruction,
    ) -> Option<NurbsSurface> {
        self.settle_helix_fit(id, |builder, tolerance| {
            builder.helix_surfaces.fit(
                builder.context,
                id,
                helix,
                cadmpeg_core::parallelism(),
                |h| helix_surface_nurbs(h, tolerance),
            )
        })
    }

    fn resolve_approx_surface(
        &mut self,
        surface_id: &'a str,
    ) -> Option<(&'a str, SolvedSurfaceGeometry)> {
        let procedural = self.tables.procedural_surfaces.get(surface_id)?.id.as_str();
        let surface = self.approximations.surface(surface_id)?;
        Some((procedural, surface))
    }

    fn resolve_unsolved_helix_curve(
        &mut self,
        id: &'a str,
        helix: &'a HelixCurveConstruction,
    ) -> Option<NurbsCurve> {
        self.settle_helix_fit(id, |builder, tolerance| {
            builder.helix_curves.fit(
                builder.context,
                id,
                helix,
                cadmpeg_core::parallelism(),
                |h| helix_nurbs(h, tolerance),
            )
        })
    }

    fn resolve_curve_fallback(
        &mut self,
        curve_id: &'a str,
        geometry: &'a CurveGeometry,
    ) -> Option<(SolvedCurveGeometry, Option<&'a str>)> {
        if let Some(exact) = self.approximations.exact_intersection(curve_id) {
            let procedural = self.tables.procedural_curves.get(curve_id)?.id.as_str();
            Some((exact, Some(procedural)))
        } else if let Some(chart) = self.approximations.chart_on_edge_vertices(curve_id) {
            Some((chart, None))
        } else if geometry::curve_is_supported(geometry) {
            geometry.solved().cloned().map(|g| (g, None))
        } else {
            let procedural = self.tables.procedural_curves.get(curve_id)?.id.as_str();
            let curve = self.approximations.curve(curve_id)?;
            Some((curve, Some(procedural)))
        }
    }

    fn push_analytic_surface(&mut self, surface: WrittenAnalyticSurface<'a>) {
        self.written_analytic_surfaces.push(surface);
    }

    fn record_written_procedural_surface(&mut self, id: &'a str) {
        self.written_procedural_surfaces.insert(id.to_owned());
    }

    fn record_written_procedural_curve(&mut self, id: &'a str) {
        self.written_procedural_curves.insert(id.to_owned());
    }

    fn record_fitted_helix_surface(&mut self, id: &'a str) {
        self.fitted_helix_surfaces.insert(id.to_owned());
    }

    fn record_fitted_helix_curve(&mut self, id: &'a str) {
        self.fitted_helix_curves.insert(id.to_owned());
    }

    fn record_sampled_surface(&mut self, id: &'a str) {
        self.sampled_surfaces.insert(id.to_owned());
    }

    fn record_sampled_curve(&mut self, id: &'a str) {
        self.sampled_curves.insert(id.to_owned());
    }

    fn record_non_finite_carrier(&mut self, id: &'a str) {
        self.non_finite_carriers.insert(id.to_owned());
    }

    fn record_non_finite_construction(&mut self, id: &'a str) {
        self.non_finite_constructions.insert(id.to_owned());
    }

    fn record_curveless_edge(&mut self, id: &'a str) {
        self.curveless_edges.insert(id.to_owned());
    }

    fn record_point_loop_curve(&mut self, id: &'a str) {
        self.point_loop_curves.insert(id.to_owned());
    }

    fn record_point_loop_point(&mut self, id: &'a str) {
        self.point_loop_points.insert(id.to_owned());
    }

    fn record_unknown_surface_face(&mut self, id: &'a str) {
        self.unknown_surface_faces.insert(id.to_owned());
    }

    fn record_unsplit_open_edge(&mut self, id: &'a str) {
        self.unsplit_open_edges.insert(id.to_owned());
    }

    fn record_fitted_surface_pcurve(&mut self, id: &'a str) {
        self.fitted_surface_pcurves.insert(id.to_owned());
    }

    fn record_elliptical_cone_net_surface(&mut self, id: &'a str) {
        self.elliptical_cone_net_surfaces.insert(id.to_owned());
    }

    fn record_elliptical_cone_net_pcurve(&mut self, id: &'a str) {
        self.elliptical_cone_net_pcurves.insert(id.to_owned());
    }

    fn record_unwritten_pcurve_carrier(&mut self, id: &'a str) {
        self.unwritten_pcurve_carriers.insert(id.to_owned());
    }

    fn record_edge_split_error(&mut self, error: cadmpeg_core::CodecError) {
        self.edge_split_error.get_or_insert(error);
    }

    fn record_surface_error(&mut self, error: cadmpeg_core::CodecError) {
        self.surface_error.get_or_insert(error);
    }

    fn topology_relation_loss_count(&self) -> usize {
        self.topology_relation_losses.len()
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        Builder::topology_relation_loss(self, identity, code, message);
    }

    fn loss(&mut self, code: StepLossCode, message: String) {
        Builder::loss(self, code, message);
    }
}

impl Builder<'_> {
    /// Runs the helix fit for `id` unless it failed before, and records a
    /// failure for the loss report.
    fn settle_helix_fit<T>(
        &mut self,
        id: &str,
        fit: impl FnOnce(
            &mut Self,
            cadmpeg_ir::scalar::PositiveLength,
        ) -> Result<T, cadmpeg_ir::eval::helix_nurbs::HelixNurbsError>,
    ) -> Option<T> {
        if self.failed_helix_fits.contains_key(id) {
            return None;
        }
        let tolerance = self.tables.ir.tolerances.linear;
        match fit(self, tolerance) {
            Ok(fitted) => Some(fitted),
            Err(error) => {
                self.failed_helix_fits
                    .insert(id.to_owned(), helix_fit_failure(&error));
                None
            }
        }
    }

    fn note_unrepresented(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};

        fn count_omitted<'a, T>(
            items: &'a [T],
            map: &face_emit::ArenaMap<'a, T>,
            seen: &[AtomicBool],
            id: impl Fn(&'a T) -> &'a str,
        ) -> usize {
            let dense = map.len() == items.len();
            items
                .iter()
                .enumerate()
                .filter(|(idx, item)| {
                    let was_seen = if dense {
                        seen[*idx].load(Ordering::Relaxed)
                    } else {
                        map.index_of(id(item))
                            .is_some_and(|mapped| seen[mapped].load(Ordering::Relaxed))
                    };
                    !was_seen
                })
                .count()
        }

        let geometry = &self.ir.geometry;
        let seen_shells: Vec<AtomicBool> = (0..self.shells.len())
            .map(|_| AtomicBool::new(false))
            .collect();
        let seen_faces: Vec<AtomicBool> = (0..self.faces.len())
            .map(|_| AtomicBool::new(false))
            .collect();
        let seen_loops: Vec<AtomicBool> = (0..self.loops.len())
            .map(|_| AtomicBool::new(false))
            .collect();
        let seen_coedges: Vec<AtomicBool> = (0..self.coedges.len())
            .map(|_| AtomicBool::new(false))
            .collect();
        let seen_edges: Vec<AtomicBool> = (0..self.edges.len())
            .map(|_| AtomicBool::new(false))
            .collect();
        let seen_vertices: Vec<AtomicBool> = (0..self.vertices.len())
            .map(|_| AtomicBool::new(false))
            .collect();

        let tables = &self.tables;
        let mut reachable_faces = Vec::new();
        for region in &geometry.regions {
            for shell_id in region.stated_shells() {
                let Some((sidx, shell)) = tables.shells.get_indexed(shell_id.as_str()) else {
                    continue;
                };
                if seen_shells[sidx].swap(true, Ordering::Relaxed) {
                    continue;
                }
                for edge_id in shell.wire_edges() {
                    if let Some((eidx, edge)) = tables.edges.get_indexed(edge_id.as_str()) {
                        seen_edges[eidx].store(true, Ordering::Relaxed);
                        for vid in edge.vertices() {
                            if let Some(vidx) = tables.vertices.index_of(vid.as_str()) {
                                seen_vertices[vidx].store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
                for vid in shell.free_vertices() {
                    if let Some(vidx) = tables.vertices.index_of(vid.as_str()) {
                        seen_vertices[vidx].store(true, Ordering::Relaxed);
                    }
                }
                for &face in tables.children.stated_shell_faces(&shell.id) {
                    if let Some(fidx) = tables.faces.index_of(face.id.as_str()) {
                        if !seen_faces[fidx].swap(true, Ordering::Relaxed) {
                            reachable_faces.push(face);
                        }
                    }
                }
            }
        }

        let visit_face = |face: &Face| {
            for loop_id in face.loops.stated() {
                let Some((lidx, loop_)) = tables.loops.get_indexed(loop_id.as_str()) else {
                    continue;
                };
                if seen_loops[lidx].swap(true, Ordering::Relaxed) {
                    continue;
                }
                for vid in loop_.vertices() {
                    if let Some(vidx) = tables.vertices.index_of(vid.as_str()) {
                        seen_vertices[vidx].store(true, Ordering::Relaxed);
                    }
                }
                for vertex_use in loop_.anchored_vertex_uses() {
                    if let Some(cidx) = tables.coedges.index_of(vertex_use.after.as_str()) {
                        seen_coedges[cidx].store(true, Ordering::Relaxed);
                    }
                }
                for coedge_id in loop_.coedges() {
                    let Some((cidx, coedge)) = tables.coedges.get_indexed(coedge_id.as_str())
                    else {
                        continue;
                    };
                    if seen_coedges[cidx].swap(true, Ordering::Relaxed) {
                        continue;
                    }
                    if let Some((eidx, edge)) = tables.edges.get_indexed(coedge.edge.as_str()) {
                        seen_edges[eidx].store(true, Ordering::Relaxed);
                        for vid in edge.vertices() {
                            if let Some(vidx) = tables.vertices.index_of(vid.as_str()) {
                                seen_vertices[vidx].store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        };

        let workers = cadmpeg_core::parallelism();
        let chunks = (workers > 1 && reachable_faces.len() >= 512).then(|| {
            let chunk_size = reachable_faces.len().div_ceil(workers).max(64);
            reachable_faces.chunks(chunk_size).collect::<Vec<_>>()
        });
        if let Some(chunks) = chunks.filter(|chunks| chunks.len() > 1) {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let work = || loop {
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some(chunk) = chunks.get(idx) else {
                    break;
                };
                for &face in *chunk {
                    visit_face(face);
                }
            };
            cadmpeg_core::parallelism::join_pool(workers.min(chunks.len()) - 1, &work, work);
        } else {
            for &face in &reachable_faces {
                visit_face(face);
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
        let omitted_shells = count_omitted(&geometry.shells, &tables.shells, &seen_shells, |s| {
            s.id.as_str()
        });
        let omitted_faces = count_omitted(&geometry.faces, &tables.faces, &seen_faces, |f| {
            f.id.as_str()
        });
        let omitted_loops = count_omitted(&geometry.loops, &tables.loops, &seen_loops, |l| {
            l.id.as_str()
        });
        let omitted_coedges =
            count_omitted(&geometry.coedges, &tables.coedges, &seen_coedges, |c| {
                c.id.as_str()
            });
        let omitted_edges = count_omitted(&geometry.edges, &tables.edges, &seen_edges, |e| {
            e.id.as_str()
        });
        let omitted_vertices =
            count_omitted(&geometry.vertices, &tables.vertices, &seen_vertices, |v| {
                v.id.as_str()
            });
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
                    minor_radius < 0.0
                        || minor_radius.abs() > major_radius.abs()
                        || torus_surface.parameter_frame_reversed()
                }
                // `DEGENERATE_TOROIDAL_SURFACE` holds a tube radius larger than
                // the major radius, so only the tube radius sign is normalized.
                WrittenAnalyticSurface::DegenerateTorus(torus_surface) => {
                    torus_surface.minor_radius().get() < 0.0
                        || torus_surface.parameter_frame_reversed()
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
                    "{elliptical_cones} elliptical cone surface(s) state no writable exact net \
                     and were reduced to circular STEP CONICAL_SURFACE carriers"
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
        if !self.tables.zero_area_faces.is_empty() {
            let faces = self
                .tables
                .zero_area_faces
                .iter()
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            self.loss(
                StepLossCode::FaceZeroAreaOmitted,
                format!(
                    "{} face(s) were omitted because each of their loops runs one seam edge \
                     out and back on one parameter-space curve, so the face encloses no area; \
                     their topology remains in the IR: {faces}",
                    self.tables.zero_area_faces.len(),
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
        self.carrier_loss_index = self.losses.len();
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
        let mut bindings_by_appearance =
            FastMap::<&AppearanceId, Vec<&AppearanceBinding>>::default();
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
        let unwritten_attributes = self
            .ir
            .model
            .attributes
            .iter()
            .filter(|attribute| !self.written_attributes.contains(attribute.id.as_str()))
            .count();
        if unwritten_attributes > 0 {
            self.loss(
                StepLossCode::SourceAttributeNotWritten,
                format!(
                    "{unwritten_attributes} source attribute record(s) were not written to STEP"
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
                    "{} procedural curve definition(s) and {} procedural surface definition(s) without another STEP carrier were written as B-splines with sampled residuals of at most {}",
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
        if !self.elliptical_cone_net_pcurves.is_empty() {
            self.loss(
                StepLossCode::PcurveOnEllipticalConeNet,
                format!(
                    "{} pcurve(s) on elliptical cone surfaces written as rational nets were not written; the net parameter is not the stored section angle",
                    self.elliptical_cone_net_pcurves.len()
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

    fn finish(self) -> (StepWriteOutcome, Emitter) {
        let outcome = StepWriteOutcome {
            census: cadmpeg_ir::report::export::EntityCensus {
                basis: cadmpeg_ir::report::export::CensusBasis::TargetRecords,
                counts: cadmpeg_ir::CensusKey::count_map(self.emitter.counts()),
            },
            losses: self.losses,
            notes: Vec::new(),
        };
        (outcome, self.emitter)
    }
}

/// Whether `payload` states no source field that could move its chart away from
/// its directrix.
fn is_neutral_extrusion(payload: &ExtrusionSurfaceConstruction) -> bool {
    payload.parameter_interval().is_none()
        && payload.native_position().is_none()
        && payload.revision_form().is_none()
}

/// Whether `Builder::emit_procedural_surface` states `definition`, over the
/// carrier's `solved` geometry, as a STEP construction. A replica under a
/// transform that is not a similarity has no `SURFACE_REPLICA`; the solved
/// carrier is written in its place, or the face is left out as on an
/// unsupported surface.
fn will_emit_procedural_surface<'ir>(
    index: &ModelIndex<'ir>,
    solved: Option<&SolvedSurfaceGeometry>,
    definition: &ProceduralSurfaceDefinition,
    source: Option<&'ir ProceduralSurface>,
    procedural_surfaces: &FastMap<&str, &ProceduralSurface>,
) -> bool {
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(_)
        | ProceduralSurfaceDefinition::AxisRevolution(_)
        | ProceduralSurfaceDefinition::ParallelOffset(_)
        | ProceduralSurfaceDefinition::Subset(_) => true,
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            // A source extrusion is a STEP sweep when it has no solved carrier,
            // which has its own chart, and its directrix can be stated in the
            // chart the model evaluator uses.
            is_neutral_extrusion(payload)
                || (matches!(solved, None | Some(SolvedSurfaceGeometry::Unknown { .. }))
                    && source.is_some_and(|source| {
                        approximation::linear_sweep_directrix(index, source).is_some()
                    }))
        }
        ProceduralSurfaceDefinition::Offset(payload) => {
            // The linear extension continues a B-spline support past its knot
            // rectangle, so it states nothing on a linear sweep.
            payload.asm().is_none()
                && (payload.linear_support_extension() != Some(true)
                    || offsets_a_linear_sweep(payload.support().as_str(), procedural_surfaces))
        }
        ProceduralSurfaceDefinition::Replica { transform, .. } => {
            geometry::states_similarity(transform)
        }
        ProceduralSurfaceDefinition::DegenerateTorus { .. } => {
            matches!(solved, Some(SolvedSurfaceGeometry::Torus(_)))
        }
        _ => false,
    }
}

/// Whether `surface`, through any offsets, is a linear sweep.
fn offsets_a_linear_sweep<'a>(
    mut surface: &'a str,
    procedural_surfaces: &FastMap<&str, &'a ProceduralSurface>,
) -> bool {
    for _ in 0..procedural_surfaces.len() {
        let found = procedural_surfaces.get(surface).copied();
        match found.map(ProceduralSurface::definition) {
            Some(ProceduralSurfaceDefinition::Offset(offset)) => {
                surface = offset.support().as_str();
            }
            definition => {
                return matches!(
                    definition,
                    Some(ProceduralSurfaceDefinition::LinearSweep(_))
                )
            }
        }
    }
    false
}

/// Whether `Builder::emit_procedural_curve` states `definition` as a STEP construction. A
/// replica under a transform that is not a similarity is written as a surface replica is: the
/// solved carrier, or no edge.
fn will_emit_procedural_curve(definition: &ProceduralCurveDefinition) -> bool {
    match definition {
        ProceduralCurveDefinition::Subset(_) | ProceduralCurveDefinition::SpatialOffset(_) => true,
        ProceduralCurveDefinition::Replica { transform, .. } => {
            geometry::states_similarity(transform)
        }
        _ => false,
    }
}

#[derive(Default)]
struct TopologyTargets<'a> {
    faces: FastSet<&'a str>,
    edges: FastSet<&'a str>,
    vertices: FastSet<&'a str>,
    points: FastSet<&'a str>,
}

impl<'a> TopologyTargets<'a> {
    fn insert(&mut self, entity: &'a PmiTarget) {
        match entity {
            PmiTarget::Face { face } => self.faces.insert(face.as_str()),
            PmiTarget::Edge { edge } => self.edges.insert(edge.as_str()),
            PmiTarget::Vertex { vertex } => self.vertices.insert(vertex.as_str()),
            PmiTarget::Point { point } => self.points.insert(point.as_str()),
            _ => return,
        };
    }
}

/// Whether a loop's coedge curves run on `segment_curves` one to one, in
/// their order or its reverse.
fn runs_on_segments(loop_curves: &[&str], segment_curves: &[&str]) -> bool {
    loop_curves == segment_curves || loop_curves.iter().rev().eq(segment_curves.iter())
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
mod parallel_tests;
#[cfg(test)]
mod partial_tests;
#[cfg(test)]
mod shell_role_tests;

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
