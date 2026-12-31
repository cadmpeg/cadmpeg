// SPDX-License-Identifier: Apache-2.0
//! IR → STEP Part 21 builder.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::convert::Infallible;
use std::io::Write;
use std::ops::Deref;

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::taken_names::TakenNames;
#[cfg(test)]
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::display::{DisplayIndex, Look};
use cadmpeg_ir::eval::approximation::{self, TrimMiss};
use cadmpeg_ir::eval::helix_nurbs::{helix_nurbs, helix_surface_nurbs, HelixNurbsError};
use cadmpeg_ir::eval::swept::{walk_offset_lineage, OffsetStep, MAX_OFFSET_DEPTH};
use cadmpeg_ir::geometry::analytic::{unsigned::UnsignedChart, TorusSurface};
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, EdgeId, FaceId, Identity, LayerId, OccurrenceId,
    ProductDefinitionId, ShellId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::queries::carrier_display::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::queries::placed::top_definitions;
use cadmpeg_ir::references::InstanceTarget;
#[cfg(test)]
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{MeshProperty, Meshed, Tessellation};
use cadmpeg_ir::topology::owners::EntityOwners;
use cadmpeg_ir::topology::{BodyKind, Edge, Face, FaceBoundary, Loop, LoopBoundaryRole};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_lower::solved_form_pcurves::{redrawn_pcurves, undrawn_message};

use crate::dialect::StepSchema;
use crate::geometry;
use crate::loss::{listed, pair, told, StepLossCode};
use crate::options::{RegionShells, ShellRoles, StepWriteOptions};
use crate::writer::{push_ref, refs, string, Emitter, Ref, StepEmit};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum StyleKind {
    Surface,
    Curve,
    Point,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StyleCacheKey<'a> {
    kind: StyleKind,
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

    fn new(kind: StyleKind, name: &'a str, color: cadmpeg_ir::topology::Color) -> Self {
        let alpha_bits = match kind {
            StyleKind::Surface => color.a().to_bits(),
            StyleKind::Curve | StyleKind::Point => 0,
        };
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

pub(crate) mod additive_manufacturing;
pub(crate) mod charges;
mod closed_surfaces;
pub(crate) mod configuration_control;
pub(crate) mod design_recipe;
mod drawing;
mod edge_split;
mod face_emit;
pub(crate) mod harness;
mod implicit_outer;
mod instances;
mod item_names;
pub(crate) mod kinematics;
pub(crate) mod laminate;
pub(crate) mod locally_refined;
mod loss_names;
pub(crate) mod manufacturing;
mod natural_bound;
mod non_manifold;
mod ownership;
mod parallel;
mod part_properties;
mod pmi;
mod representations;
mod seam;
mod sphere_frame;
pub(crate) mod spline_pieces;
pub(crate) mod validation_properties;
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

pub(crate) struct StepWriteOutcome {
    pub(crate) census: cadmpeg_ir::report::export::EntityCensus,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) notes: Vec<String>,
}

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
            locally_refined: &[],
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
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
            locally_refined: &[],
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
        },
        context,
        WriteRun {
            workers,
            collect_refs: false,
            pole_budget: Some(pole_budget),
        },
    )
}

#[derive(Clone, Copy)]
struct WriteRun {
    workers: usize,
    collect_refs: bool,
    #[cfg(test)]
    pole_budget: Option<usize>,
}

impl WriteRun {
    fn new(workers: usize) -> Self {
        Self {
            workers,
            collect_refs: false,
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
    locally_refined: &'a [crate::locally_refined::StepLocallyRefinedSplineRecord],
    manufacturing_histories: &'a [crate::manufacturing::StepManufacturingOperationHistory],
    design_recipes: &'a [crate::design_recipe::StepDesignRecipeRecord],
    configuration_control: &'a [crate::configuration_control::StepConfigurationControlRecord],
    kinematics: &'a [crate::kinematics::StepKinematicsRecord],
    harness: &'a [crate::harness::StepHarnessRecord],
    additive_manufacturing: &'a [crate::additive_manufacturing::StepAdditiveManufacturingRecord],
    laminate: &'a [crate::laminate::StepLaminateRecord],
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
            locally_refined: &[],
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
        },
        context,
        WriteRun::new(cadmpeg_core::parallelism()),
    )
}

#[cfg(test)]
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

#[derive(Clone, Copy)]
pub(crate) struct StepNativeExportData<'a> {
    pub(crate) locally_refined: &'a [crate::locally_refined::StepLocallyRefinedSplineRecord],
    pub(crate) manufacturing_histories:
        &'a [crate::manufacturing::StepManufacturingOperationHistory],
    pub(crate) design_recipes: &'a [crate::design_recipe::StepDesignRecipeRecord],
    pub(crate) configuration_control:
        &'a [crate::configuration_control::StepConfigurationControlRecord],
    pub(crate) kinematics: &'a [crate::kinematics::StepKinematicsRecord],
    pub(crate) harness: &'a [crate::harness::StepHarnessRecord],
    pub(crate) additive_manufacturing:
        &'a [crate::additive_manufacturing::StepAdditiveManufacturingRecord],
    pub(crate) laminate: &'a [crate::laminate::StepLaminateRecord],
}

pub(crate) fn write_step_outcome_overlay_with_native(
    ir: &CadIr,
    w: &mut Vec<u8>,
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    native: StepNativeExportData<'_>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_overlay_sink_with_native(ir, w, schema, opts, overlay, native, context)
}

#[cfg(test)]
pub(crate) fn write_step_outcome_overlay_sink(
    ir: &CadIr,
    w: &mut (impl crate::writer::StepByteSink + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepWriteOutcome, cadmpeg_core::CodecError> {
    write_step_outcome_overlay_sink_with_native(
        ir,
        w,
        schema,
        opts,
        overlay,
        StepNativeExportData {
            locally_refined: &[],
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
        },
        context,
    )
}

pub(crate) fn write_step_outcome_overlay_sink_with_native(
    ir: &CadIr,
    w: &mut (impl crate::writer::StepByteSink + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    native: StepNativeExportData<'_>,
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
            locally_refined: native.locally_refined,
            manufacturing_histories: native.manufacturing_histories,
            design_recipes: native.design_recipes,
            configuration_control: native.configuration_control,
            kinematics: native.kinematics,
            harness: native.harness,
            additive_manufacturing: native.additive_manufacturing,
            laminate: native.laminate,
        },
        context,
        WriteRun::new(cadmpeg_core::parallelism()),
    )
}

pub(crate) struct StepMemberRefs {
    pub(crate) face_refs: FastMap<FaceId, u64>,
    pub(crate) surface_refs: FastMap<cadmpeg_ir::ids::SurfaceId, u64>,
}

pub(crate) struct StepMemberWriteOutcome {
    pub(crate) outcome: StepWriteOutcome,
    pub(crate) refs: StepMemberRefs,
}

pub(crate) fn write_step_member_with_refs(
    ir: &CadIr,
    w: &mut Vec<u8>,
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: EdgeRecoveryOverlay,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<StepMemberWriteOutcome, cadmpeg_core::CodecError> {
    let extra_doc = (!overlay.extra_curves.is_empty()).then(|| {
        let mut doc = CadIr::empty();
        doc.tolerances = ir.tolerances;
        doc.geometry.curves = overlay.extra_curves;
        doc
    });
    let (outcome, refs) = write_step_outcome_core(
        ir,
        w,
        schema,
        opts,
        OverlayInput {
            recovered_edges: overlay.recovered_edges,
            edge_overrides: &overlay.edge_overrides,
            coedge_overrides: &overlay.coedge_overrides,
            extra_curves_doc: extra_doc.as_ref(),
            locally_refined: &[],
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
        },
        context,
        WriteRun {
            collect_refs: true,
            ..WriteRun::new(cadmpeg_core::parallelism())
        },
    )?;
    Ok(StepMemberWriteOutcome {
        outcome,
        refs: refs.unwrap_or(StepMemberRefs {
            face_refs: FastMap::default(),
            surface_refs: FastMap::default(),
        }),
    })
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
    write_step_outcome_core(ir, w, schema, opts, overlay, context, run).map(|(outcome, _)| outcome)
}

fn write_step_outcome_core(
    ir: &CadIr,
    w: &mut (impl crate::writer::StepByteSink + ?Sized),
    schema: StepSchema,
    opts: &StepWriteOptions,
    overlay: OverlayInput<'_>,
    context: &cadmpeg_core::decode::DecodeContext<'_>,
    run: WriteRun,
) -> Result<(StepWriteOutcome, Option<StepMemberRefs>), cadmpeg_core::CodecError> {
    // STEP holds no cage, so a cage body is not written as an empty shell
    // either (§5.6); the cage's `geometry.subd-omitted` loss names both.
    let cage_bodies = cadmpeg_ir::codec::write::cage_bodies(ir);
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(ir);
    let ir = cageless.as_ref().unwrap_or(ir);
    let (ir, dangling) = without_dangling_occurrences(ir);
    let mut redrawn = redrawn_pcurves(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(context),
        &ir,
        |_, definition| {
            !states_construction(
                None,
                definition,
                &FastMap::default(),
                schema.supports_operator_3d(),
            )
        },
    )?;
    let (ir, undrawn) = if !redrawn.undrawn.is_empty()
        || !redrawn.subsets.is_empty()
        || !redrawn.rebound.is_empty()
        || !redrawn.removed_uses.is_empty()
    {
        let mut owned = ir.into_owned();
        let reported = std::mem::take(&mut redrawn).apply(&mut owned);
        (
            std::borrow::Cow::Owned(owned),
            undrawn_message("STEP", &reported),
        )
    } else {
        (ir, None)
    };
    let (ir, edge_overrides, coedge_overrides) = if opts.add_periodic_seams {
        seam::add_periodic_seams(
            ir,
            overlay.edge_overrides,
            overlay.coedge_overrides,
            overlay.extra_curves_doc,
        )
    } else {
        (
            ir,
            std::borrow::Cow::Borrowed(overlay.edge_overrides),
            std::borrow::Cow::Borrowed(overlay.coedge_overrides),
        )
    };
    let mut b = Builder::new_with_overlay(
        &ir,
        schema,
        overlay.recovered_edges,
        &edge_overrides,
        &coedge_overrides,
        overlay.extra_curves_doc,
        context,
    )?;
    if schema.supports_locally_refined_splines() {
        for record in overlay.locally_refined {
            match record.kind {
                crate::locally_refined::LocallyRefinedKind::Volume => {
                    b.locally_refined_volumes.push(record);
                }
                crate::locally_refined::LocallyRefinedKind::Curve
                | crate::locally_refined::LocallyRefinedKind::Surface => {
                    if let Some(carrier_id) = record.carrier_id.as_deref() {
                        b.tables
                            .locally_refined_by_carrier
                            .insert(carrier_id, record);
                    }
                }
            }
        }
    }
    b.manufacturing_histories = overlay.manufacturing_histories;
    b.design_recipes = overlay.design_recipes;
    b.configuration_control = overlay.configuration_control;
    b.kinematics = overlay.kinematics;
    b.harness = overlay.harness;
    b.additive_manufacturing = overlay.additive_manufacturing;
    b.laminate = overlay.laminate;
    b.tables
        .pcurves
        .replace(&redrawn.curves, |pcurve| pcurve.id.as_str());
    #[cfg(test)]
    if let Some(poles) = run.pole_budget {
        b.approximations = b.approximations.with_pole_budget(poles);
    }
    b.model_name = &opts.product_name;
    b.preserve_source_product_ids = opts.preserve_source_product_ids;
    b.region_shells = &opts.region_shells;
    b.cage_bodies = cage_bodies;
    b.losses.extend(dangling);
    b.losses
        .extend(undrawn.map(|message| StepLossCode::PcurveCarrierUnwritable.note(message)));
    b.build_with_workers(run.workers);
    if let Some(error) = b.fatal_error.take() {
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
    let refs = run.collect_refs.then(|| {
        let mut face_refs =
            FastMap::with_capacity_and_hasher(b.face_step_refs.len(), FastBuildHasher::default());
        for face in &ir.geometry.faces {
            if let Some(r) = b.face_step_refs.get(face.id.as_str()) {
                face_refs.insert(face.id.clone(), r.0);
            }
        }
        let mut surface_refs =
            FastMap::with_capacity_and_hasher(b.surface_refs.len(), FastBuildHasher::default());
        for surface in &ir.geometry.surfaces {
            if let Some(ws) = b.surface_refs.get(surface.id.as_str()) {
                surface_refs.insert(surface.id.clone(), ws.reference.0);
            }
        }
        StepMemberRefs {
            face_refs,
            surface_refs,
        }
    });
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
    Ok((outcome, refs))
}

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
    let Some(note) = told(
        StepLossCode::OccurrenceNoLocalProduct,
        "occurrence(s)",
        "were not written to STEP; the document does not hold their prototype",
        &dangling,
    ) else {
        return (std::borrow::Cow::Borrowed(ir), None);
    };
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
        assert!(matches!(
            context.charge_entities(1, "test charge"),
            Err(cadmpeg_core::CodecError::ResourceLimit(_))
        ));
        let surface_id = ir.geometry.surfaces[0].id.as_str();
        let mut builder =
            super::Builder::new(&ir, crate::StepSchema::Ap214, HashSet::new(), &context)
                .expect("builder over the cone cube");
        let written = super::face_emit::emit_surface_with(&mut builder, surface_id);
        assert!(
            written.is_none(),
            "a refused net writes no circular carrier"
        );
        assert!(builder.fatal_error.is_some(), "the refusal is recorded");
    }

    #[test]
    fn a_face_the_section_does_not_hold_keeps_its_construction_inputs_a_warning() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use std::collections::HashSet;

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#input").unwrap();
        ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(
                    cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                    cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))
                        .unwrap(),
                ),
            )),
        ));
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

    #[test]
    fn emit_pcurve_with_propagates_resource_limit() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::examples::unit_cube;
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::ids::PcurveId;
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::DirectedParameterRange;
        use std::collections::HashSet;

        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        let pcurve_id = PcurveId::mint("test:model:pcurve#limit").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        let coedge = &mut ir.geometry.coedges[0];
        let coedge_id = coedge.id.clone();
        let edge_id = coedge.edge.clone();
        coedge.pcurves.push(cadmpeg_ir::topology::PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            ..cadmpeg_ir::topology::PcurveUse::new(pcurve_id)
        });
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let mut builder =
            super::Builder::new(&ir, crate::StepSchema::Ap214, HashSet::new(), &context)
                .expect("builder over the cube");
        assert!(matches!(
            context.charge_entities(1, "test charge"),
            Err(cadmpeg_core::CodecError::ResourceLimit(_))
        ));
        let associated = builder
            .tables
            .edge_coedges
            .get(edge_id.as_str())
            .expect("pcurve use on coedge")
            .clone();
        let use_ = associated
            .into_iter()
            .find(|u| u.coedge == coedge_id.as_str())
            .expect("matching use");
        let edge = builder
            .tables
            .edges
            .get(edge_id.as_str())
            .copied()
            .expect("edge record");
        let written = super::face_emit::emit_pcurve_with(&mut builder, use_, edge);
        assert!(written.is_none());
        assert!(
            builder.fatal_error.is_some(),
            "resource limit from directed_use_range must be recorded"
        );
    }

    #[test]
    fn step_export_rebinds_shared_pcurve_across_different_charts() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::examples::unit_cube;
        use cadmpeg_ir::geometry::analytic::LineCurve;
        use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
        use cadmpeg_ir::geometry::{
            Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
            SolvedSurfaceGeometry, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralSurfaceId};
        use cadmpeg_ir::math::{Point2, Point3, Vector3};
        use cadmpeg_ir::scalar::{DirectedParameterRange, FinitePoint3, UnitVector3};
        use std::collections::HashSet;
        use std::f64::consts::PI;

        let mut ir = unit_cube().expect("unit cube");
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
        for (face_idx, (suffix, end_angle)) in [("a", PI), ("b", 1.0)].into_iter().enumerate() {
            let profile = NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::Polynomial {
                    points: vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 0.0, 10.0)],
                },
                false,
            )
            .unwrap();
            let turn = RationalArc::circular([0.0, end_angle], [0.0, end_angle]).unwrap();
            let directrix = CurveId::mint(format!("test:model:curve#dir_{suffix}")).unwrap();
            ir.geometry.curves.push(Curve::new(
                directrix.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    LineCurve::try_new(Point3::new(10.0, 0.0, 0.0), *axis.as_raw()).unwrap(),
                )),
            ));
            let proc_id =
                ProceduralSurfaceId::mint(format!("test:model:proc#rev_{suffix}")).unwrap();
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                proc_id.clone(),
                ProceduralSurfaceDefinition::Revolution(
                    RevolutionSurfaceConstruction::try_new(
                        directrix,
                        (FinitePoint3::new(origin).unwrap(), axis),
                        [0.0, end_angle],
                        None,
                        Some([0.0, 1.0]),
                        false,
                        None,
                    )
                    .unwrap(),
                ),
                Some(RecordBounds::try_new([Some(0.0), Some(10.0), None, None]).unwrap()),
            ));
            let surf_id = ir.geometry.faces[face_idx].surface.clone();
            ir.geometry
                .surfaces
                .iter_mut()
                .find(|s| s.id == surf_id)
                .unwrap()
                .geometry = SurfaceGeometry::Procedural {
                construction: proc_id,
                cache: Some(SolvedSurfaceGeometry::Nurbs(
                    NurbsSurface::revolved(&profile, origin, axis, turn, false).unwrap(),
                )),
            };
        }
        let shared = PcurveId::mint("test:model:pcurve#shared").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: shared.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(0.5, 0.5)).unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        for face_idx in [0, 1] {
            let loop_id = ir.geometry.faces[face_idx]
                .loops
                .stated()
                .next()
                .unwrap()
                .clone();
            ir.geometry
                .coedges
                .iter_mut()
                .find(|c| c.owner_loop == loop_id)
                .unwrap()
                .pcurves = vec![cadmpeg_ir::topology::PcurveUse {
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                ..cadmpeg_ir::topology::PcurveUse::new(shared.clone())
            }];
        }
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let (owned, undrawn) = {
            let mut redrawn = super::redrawn_pcurves(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(&context),
                &ir,
                |_, definition| {
                    !super::states_construction(
                        None,
                        definition,
                        &super::FastMap::default(),
                        crate::StepSchema::Ap214.supports_operator_3d(),
                    )
                },
            )
            .expect("redrawn_pcurves");
            assert_eq!(redrawn.rebound.len(), 1, "expected one rebound use");
            assert!(redrawn.undrawn.is_empty());
            assert!(redrawn.subsets.is_empty());
            assert!(redrawn.removed_uses.is_empty());
            let mut owned = ir.clone();
            let reported = std::mem::take(&mut redrawn).apply(&mut owned);
            (owned, reported)
        };
        assert!(undrawn.is_empty());
        assert!(owned
            .geometry
            .pcurves
            .iter()
            .any(|p| p.id.as_str() == "test:model:pcurve#shared.chart1"));
        let mut out = Vec::new();
        super::write_step_outcome(
            &ir,
            &mut out,
            crate::StepSchema::Ap214,
            &crate::StepWriteOptions::default(),
            HashSet::new(),
            &context,
        )
        .expect("step export succeeds");
        let text = String::from_utf8(out).expect("utf8 step");
        // The edges are lines, so the splines are the two parameter curves.
        let curves: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("B_SPLINE_CURVE_WITH_KNOTS"))
            .filter_map(|line| line.split_once('=').map(|(_, record)| record))
            .collect();
        assert_eq!(curves.len(), 2, "{text}");
        assert_ne!(
            curves[0], curves[1],
            "each face takes the curve drawn on its own chart"
        );
    }

    #[test]
    fn emit_tessellations_omits_coordinates_list_for_omitted_body() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
        use cadmpeg_ir::examples::unit_cube;
        use cadmpeg_ir::ids::TessellationId;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
        use std::collections::HashSet;

        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        let body = ir.geometry.bodies[0].id.clone();
        ir.model.tessellations.push(
            Tessellation::new(
                TessellationId::mint("test:model:tessellation#omitted").unwrap(),
                TessellationMesh::List {
                    vertices: vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 0.0),
                        Point3::new(0.0, 1.0, 0.0),
                    ],
                    triangles: vec![[0, 1, 2]],
                },
                Vec::new(),
            )
            .expect("one triangle")
            .with_of(Meshed::Body {
                body: body.clone(),
                faces: Vec::new(),
            }),
        );
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let mut builder = super::Builder::new(
            &ir,
            crate::StepSchema::Ap242Edition3,
            HashSet::new(),
            &context,
        )
        .expect("builder over the cube");
        builder.tables.omitted_prototype_bodies.insert(body);
        let graph = super::instances::lower(&ir);
        builder.emit_tessellations(&graph);
        let lines = builder.emitter.into_lines();
        assert!(
            !lines.iter().any(|line| line.contains("COORDINATES_LIST")),
            "dropped mesh must not leave an orphan COORDINATES_LIST: {lines:?}"
        );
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

fn same_style(left: &Appearance, right: &Appearance) -> bool {
    left.base_color == right.base_color && left.name == right.name
}

fn style_name(look: Look<'_>) -> &str {
    look.appearance
        .and_then(|appearance| appearance.name.as_deref())
        .unwrap_or("")
}

enum WrittenAnalyticSurface<'a> {
    Carrier(&'a SolvedSurfaceGeometry),
    DegenerateTorus(&'a TorusSurface),
}

/// The parameters of a surface record against those of its carrier.
#[derive(Clone, Copy, Default)]
enum Chart {
    #[default]
    Carrier,
    Unsigned(UnsignedChart),
    ConeNet(geometry::ConeNetExtent),
    /// A fit, with no closed map from the parameters of the carrier.
    Fitted,
}

/// The chart of a surface record, and whether its normal is the opposite of
/// that of its carrier.
#[derive(Clone, Copy, Default)]
struct Side {
    chart: Chart,
    reversed_normal: bool,
}

#[derive(Clone, Copy)]
struct WrittenSurface {
    reference: Ref,
    side: Side,
}

mod pcurves;

type PcurveEnds = ([f64; 2], [f64; 2]);

#[derive(Clone, Copy)]
struct PcurveUse<'a> {
    use_: &'a cadmpeg_ir::topology::PcurveUse,
    use_index: usize,
    coedge: &'a str,
    surface: &'a str,
    face: &'a str,
}

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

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

    fn fit_tail(
        &mut self,
        workers: usize,
        count: usize,
        fit: impl Fn(&H) -> Result<T, HelixNurbsError> + Sync,
    ) {
        let batch = self
            .pending
            .split_off(self.pending.len() - count.min(self.pending.len()));
        let fitted = Schedule::at_once(workers).map(batch.len(), |at| fit(batch[at].1));
        self.ready
            .extend(batch.into_iter().map(|(name, _)| name).zip(fitted));
    }

    pub(super) fn peek(&self, id: &str) -> Option<&Result<T, HelixNurbsError>> {
        self.ready.get(id)
    }

    fn fit(
        &mut self,
        id: &str,
        helix: &H,
        workers: usize,
        fit: impl Fn(&H) -> Result<T, HelixNurbsError> + Sync,
    ) -> Result<T, HelixNurbsError> {
        if self.ready.is_empty() && self.pending.last().is_some_and(|(next, _)| *next == id) {
            self.fit_tail(workers, workers, &fit);
        }
        self.ready.remove(id).unwrap_or_else(|| fit(helix))
    }
}

#[derive(Clone, Copy)]
pub(super) enum RegionItemKind<'s, 'a> {
    Wire(&'s [ShellId]),
    SurfaceSet(&'s [&'a Face]),
}

#[derive(Clone, Copy)]
struct RegionItem<'a> {
    region: &'a cadmpeg_ir::topology::Region,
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
    cage_bodies: Vec<cadmpeg_ir::ids::BodyId>,
    locally_refined_volumes: Vec<&'a crate::locally_refined::StepLocallyRefinedSplineRecord>,
    manufacturing_histories: &'a [crate::manufacturing::StepManufacturingOperationHistory],
    design_recipes: &'a [crate::design_recipe::StepDesignRecipeRecord],
    configuration_control: &'a [crate::configuration_control::StepConfigurationControlRecord],
    kinematics: &'a [crate::kinematics::StepKinematicsRecord],
    harness: &'a [crate::harness::StepHarnessRecord],
    additive_manufacturing: &'a [crate::additive_manufacturing::StepAdditiveManufacturingRecord],
    laminate: &'a [crate::laminate::StepLaminateRecord],
    emitter: Emitter,
    losses: Vec<LossNote>,

    surface_refs: FastMap<&'a str, WrittenSurface>,
    curve_refs: FastMap<&'a str, Ref>,
    consumed_surfaces: FastMap<&'a str, Ref>,
    consumed_curves: BTreeSet<&'a str>,
    edge_refs: FastMap<&'a str, Vec<Ref>>,
    edge_midpoints: FastMap<&'a str, Ref>,
    context: &'a cadmpeg_core::decode::DecodeContext<'a>,
    fatal_error: Option<cadmpeg_core::CodecError>,
    edge_occurrence_refs: FastMap<(&'a str, usize), Vec<Ref>>,
    vertex_refs: FastMap<&'a str, Ref>,
    point_refs: FastMap<&'a str, Ref>,
    active_surfaces: BTreeSet<&'a str>,
    pub(crate) active_curves: BTreeSet<&'a str>,
    written_procedural_surfaces: BTreeSet<String>,
    written_procedural_curves: BTreeSet<String>,
    fitted_helix_curves: BTreeSet<String>,
    helix_curves: Helices<'a, HelixCurveConstruction, NurbsCurve>,
    helix_surfaces: Helices<'a, HelixSurfaceConstruction, NurbsSurface>,
    fitted_helix_surfaces: BTreeSet<String>,
    failed_helix_fits: BTreeMap<String, &'static str>,
    fitted_surface_pcurves: BTreeSet<String>,
    elliptical_cone_net_pcurves: BTreeSet<String>,
    sampled_surfaces: BTreeSet<String>,
    sampled_curves: BTreeSet<String>,
    written_analytic_surfaces: Vec<WrittenAnalyticSurface<'a>>,

    curveless_edges: BTreeSet<String>,

    point_loop_curves: BTreeSet<String>,

    point_loop_points: BTreeSet<String>,

    boundary_points: BTreeSet<String>,

    unknown_surface_faces: BTreeSet<String>,
    non_finite_carriers: BTreeSet<String>,
    unsplit_open_edges: BTreeSet<String>,
    non_finite_constructions: BTreeSet<String>,

    topology_relation_losses: BTreeSet<String>,
    has_loop_omission_loss: bool,

    face_step_refs: FastMap<&'a str, Ref>,
    referenced_surfaces: FastSet<&'a str>,
    carrier_loss_index: usize,
    /// First emitted exact solid or shell for each body, used by AP242 tessellation links.
    body_step_refs: FastMap<String, Ref>,
    default_product_definition_shape: Option<Ref>,
    definition_shapes: FastMap<String, Ref>,
    /// The `PRODUCT_DEFINITION`s of each definition of the document: its own,
    /// and one for each split instance of it.
    definition_refs: FastMap<String, Vec<Ref>>,
    /// The `PRODUCT_DEFINITION` of a document that states no structure.
    default_product_definition: Option<Ref>,
    shape_representations: FastMap<Ref, Ref>,
    body_shape_refs: FastMap<String, Ref>,
    pub(crate) body_item_refs: FastMap<String, Vec<Ref>>,
    advanced_brep_items: FastSet<Ref>,
    surface_set_items: FastSet<Ref>,
    item_representations: FastMap<Ref, (Ref, Ref)>,
    region_recovery_items: FastSet<Ref>,
    body_step_item_refs: FastMap<String, Vec<Ref>>,
    product_step_refs: FastMap<String, Ref>,
    occurrence_step_refs: FastMap<String, Ref>,
    occurrence_prototypes: FastMap<String, (String, Ref)>,
    /// The `PRODUCT_DEFINITION`s that the usage of each occurrence relates: the
    /// assembly and the component.
    occurrence_definitions: FastMap<String, (Ref, Ref)>,
    occurrence_cdsr_refs: BTreeMap<String, (Ref, Ref)>,
    /// The `REPRESENTATION_RELATIONSHIP` emitted for each occurrence's
    /// `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`.
    occurrence_relationship_refs: FastMap<String, Ref>,
    /// The exact emitted `ProductDefinition` identity placed by each occurrence
    /// (including variant definitions created for scaled/mirrored copies).
    occurrence_child_defs: FastMap<String, String>,
    hidden_occurrences: Vec<OccurrenceId>,
    tessellation_step_refs: FastMap<String, Ref>,
    mesh_step_refs: FastMap<String, Ref>,
    drawn_curve_refs: FastMap<String, Ref>,
    drawn: pmi::Drawn<'a>,
    model_items: Vec<Ref>,
    states_structure: bool,
    scaffolding: usize,
    pmi_step_refs: FastMap<String, Ref>,
    written_appearance_bindings: BTreeSet<AppearanceBindingId>,
    /// The source attributes written as item names or as attributes of parts.
    written_attributes: FastSet<String>,
    member_names: std::sync::OnceLock<FastMap<&'a str, Option<usize>>>,
    topology_targets: std::sync::OnceLock<TopologyTargets<'a>>,
    appearance_binding_target_conflicts:
        BTreeMap<(&'static str, String), BTreeSet<AppearanceBindingId>>,
    instance_appearance_bindings: BTreeSet<AppearanceBindingId>,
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
    power_units: BTreeMap<i8, Ref>,
    geometry_emission_depth: usize,
    loose: LooseCarriers<'a>,
    construction_only: ownership::ConstructionOnly<'a>,
    approximations: approximation::Approximator<'a>,
}

fn distinct_names<'n>(entries: &[(&'n str, Option<&'n str>)]) -> Vec<&'n str> {
    fn key(id: &str) -> &str {
        id.split_once('#').map_or(id, |(_, key)| key)
    }
    let unique = cadmpeg_core::decode::unique_keys(
        entries
            .iter()
            .map(|&(id, name)| name.unwrap_or_else(|| key(id))),
    );
    entries
        .iter()
        .map(|&(id, name)| {
            name.unwrap_or_else(|| {
                let key = key(id);
                if unique.contains(key) {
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
    used: &mut TakenNames,
) -> Vec<String> {
    let candidate = |product: &ProductDefinition, include_label: bool| {
        product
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
                include_label
                    .then_some(product.label.as_deref())
                    .flatten()
                    .and_then(sanitize_neutral_product_id)
            })
    };
    let mut base_ids = HashMap::<&ProductDefinitionId, String>::new();

    if let Some(root_id) = root_product {
        if let Some(root) = products
            .iter()
            .copied()
            .find(|product| &product.id == root_id)
        {
            let base = shared_products.get(&root.id).unwrap_or(&root.id);
            let name = candidate(root, !root.is_root()).unwrap_or_else(|| "root".to_owned());
            let id = used.unique(&name, "-", 2);
            base_ids.insert(base, id);
        }
    }

    let mut unnamed = 1;
    let mut variants = HashMap::<&ProductDefinitionId, u64>::new();
    let mut result = Vec::with_capacity(products.len());

    for &product in products {
        let base = shared_products.get(&product.id).unwrap_or(&product.id);
        if let Some(base_id) = base_ids.get(base) {
            if Some(&product.id) == root_product {
                result.push(base_id.clone());
            } else {
                result.push(
                    used.take_numbered(variants.entry(base).or_insert(2), |number| {
                        format!("{base_id}-variant-{number}")
                    }),
                );
            }
            continue;
        }
        let id = if product.is_root() {
            let name = candidate(product, false).unwrap_or_else(|| "root".to_owned());
            used.unique(&name, "-", 2)
        } else {
            match candidate(product, true) {
                Some(name) => used.unique(&name, "-", 2),
                None => used.take_numbered(&mut unnamed, |number| format!("product-{number}")),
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

        let build_topo_a = || {
            (
                face_emit::ArenaMap::from_slice(&geom.points, |p| p.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.bodies, |b| b.id.as_str()),
                face_emit::ArenaMap::from_slice(&geom.shells, |s| s.id.as_str()),
                geom.child_lists(),
                face_emit::ArenaMap::from_slice(&geom.faces, |f| f.id.as_str()),
            )
        };
        let build_topo_b = || {
            (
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
            )
        };
        let build_geom = || {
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
        };
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let (
            (coedge_faces, edge_coedges),
            (points, bodies, shells, children, faces),
            (loops, vertices, edges, coedges),
            (
                surfaces,
                curves,
                pcurves,
                procedural_surfaces,
                procedural_curves,
                surface_owners,
                curve_owners,
            ),
        ) = if use_parallel_tables {
            let mut slot_coedges = None;
            let mut slot_topo_a = None;
            let mut slot_topo_b = None;
            let mut slot_geom = None;
            std::thread::scope(|scope| {
                scope.spawn(|| slot_coedges = Some(build_coedge_maps()));
                scope.spawn(|| slot_topo_a = Some(build_topo_a()));
                scope.spawn(|| slot_topo_b = Some(build_topo_b()));
                scope.spawn(|| slot_geom = Some(build_geom()));
                scope.spawn(|| {
                    // discarded-value: warms the ModelIndex surface lookup table ahead of parallel queries.
                    let _ = model_index.surfaces("", cadmpeg_ir::index::StandardIndex);
                });
                scope.spawn(|| {
                    // discarded-value: warms the ModelIndex curve lookup table ahead of parallel queries.
                    let _ = model_index.curves("", cadmpeg_ir::index::StandardIndex);
                });
                scope.spawn(|| {
                    // discarded-value: warms the ModelIndex point lookup table ahead of parallel queries.
                    let _ = model_index.points("", cadmpeg_ir::index::StandardIndex);
                });
                scope.spawn(|| {
                    // discarded-value: warms the ModelIndex vertex lookup table ahead of parallel queries.
                    let _ = model_index.vertices("", cadmpeg_ir::index::StandardIndex);
                });
                scope.spawn(|| {
                    model_index.warm_procedural();
                });
            });
            (
                slot_coedges.unwrap_or_else(build_coedge_maps),
                slot_topo_a.unwrap_or_else(build_topo_a),
                slot_topo_b.unwrap_or_else(build_topo_b),
                slot_geom.unwrap_or_else(build_geom),
            )
        } else {
            (
                build_coedge_maps(),
                build_topo_a(),
                build_topo_b(),
                build_geom(),
            )
        };
        let extra_model_index = extra_curves_doc.map(cadmpeg_ir::index::ModelIndex::new_model_only);

        let resolve_carrier = |id: &str| {
            surfaces
                .key_of(id)
                .or_else(|| curves.key_of(id))
                .or_else(|| points.key_of(id))
        };
        let loose_carriers = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
            let used = UsedCarriers::of(geom, WireCarriers::OfTheBody);
            LooseCarriers::of(ctx, geom, &used)
        };
        let mut loose = None;
        let mut construction_only = None;
        if use_parallel_tables && context.resource_refusal().is_none() {
            enum OwnershipPart<'a> {
                Loose(LooseCarriers<'a>),
                Only(ownership::ConstructionOnly<'a>),
            }
            let parts = context.fork_prefix(2, &[0_u8, 1_u8], |fork_ctx, &task| {
                if task == 0 {
                    loose_carriers(fork_ctx).ok().map(OwnershipPart::Loose)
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
            for part in parts {
                match part {
                    OwnershipPart::Loose(carriers) => loose = Some(carriers),
                    OwnershipPart::Only(o) => construction_only = Some(o),
                }
            }
        }
        let loose = match loose {
            Some(carriers) => carriers,
            None => loose_carriers(context)?,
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
            locally_refined_by_carrier: FastMap::default(),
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
            revolved_spheres: FastMap::default(),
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
            locally_refined_volumes: Vec::new(),
            manufacturing_histories: &[],
            design_recipes: &[],
            configuration_control: &[],
            kinematics: &[],
            harness: &[],
            additive_manufacturing: &[],
            laminate: &[],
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
            consumed_surfaces: FastMap::default(),
            consumed_curves: BTreeSet::new(),
            edge_refs: FastMap::with_capacity_and_hasher(
                geom.edges.len(),
                FastBuildHasher::default(),
            ),
            edge_midpoints: FastMap::default(),
            context,
            fatal_error: None,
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
            definition_refs: FastMap::default(),
            default_product_definition: None,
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
            occurrence_definitions: FastMap::default(),
            occurrence_cdsr_refs: BTreeMap::new(),
            occurrence_relationship_refs: FastMap::default(),
            occurrence_child_defs: FastMap::default(),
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
            appearance_binding_target_conflicts: BTreeMap::new(),
            instance_appearance_bindings: BTreeSet::new(),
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
            power_units: BTreeMap::new(),
            geometry_emission_depth: 0,
            loose,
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
        self.tables.revolved_spheres = sphere_frame::revolved_spheres(
            &self.tables,
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.context),
        )?;
        self.tables.collapsed_curveless_coedges = self
            .tables
            .collapsed_curveless_coedges_parallel(self.context, workers, &support_feet)?;
        self.tables.implicit_outer_bounds =
            self.implicit_outer_bounds_parallel(workers, &support_feet)?;
        self.tables.seam_rings =
            self.tables
                .seam_rings_parallel(self.context, workers, &support_feet)?;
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

    fn region_loss(&mut self, region: &str, code: StepLossCode, message: String) {
        self.losses.push(code.note(message).with_entity(region));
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
            self.fatal_error.get_or_insert(limit.into());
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
        self.states_structure =
            cadmpeg_ir::products::stated_definitions(&self.ir.model.product_definitions)
                .next()
                .is_some();
        self.emit_tessellations(&graph);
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
            let origin = self.emit_origin();
            let product_def_shape = self.emit_model_product(self.model_name);
            self.default_product_definition_shape = Some(product_def_shape);
            let representation =
                self.emit_shape_representation("", emitted_items, vec![origin], context);
            self.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{product_def_shape},{representation}"),
            );
            self.shape_representations
                .insert(product_def_shape, representation);
            let meshes = self.written_meshes(|mesh| !self.drawn.meshes.contains(mesh.id.as_str()));
            self.attach_tessellations(representation, &meshes, context);
        }

        self.scaffolding = self.emitter.instance_count();

        self.emit_visibility(context);
        self.emit_presentation(context);
        self.emit_appearance_visibility();
        let drawings = drawing::Plan::of(self.ir, self.schema);
        let placements = self.emit_pmi(context, &drawings);
        self.emit_drawings(drawings, &placements, &graph, context);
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
        self.emit_layers(context);
        self.emit_layer_visibility();
        self.emit_validation_properties(context);
        self.emit_part_properties(context);
        if !self.manufacturing_histories.is_empty() {
            let unit_ref = Some(self.emit_length_unit());
            let pd_ref = self.default_product_definition.or_else(|| {
                self.definition_refs
                    .values()
                    .find_map(|refs| refs.first().copied())
            });
            let histories = self.manufacturing_histories;
            let schema = self.schema;
            self.emitter.write_for(None);
            manufacturing::emit_histories(&mut self.emitter, histories, schema, pd_ref, unit_ref);
        }
        if !self.design_recipes.is_empty() {
            let recipes = self.design_recipes;
            let schema = self.schema;
            self.emitter.write_for(None);
            design_recipe::emit_recipes(&mut self.emitter, recipes, schema, None);
        }
        if !self.configuration_control.is_empty() {
            let records = self.configuration_control;
            let schema = self.schema;
            self.emitter.write_for(None);
            configuration_control::emit_records(&mut self.emitter, records, schema);
        }
        if !self.kinematics.is_empty() {
            let records = self.kinematics;
            let schema = self.schema;
            self.emitter.write_for(None);
            kinematics::emit_records(&mut self.emitter, records, schema);
        }
        if !self.harness.is_empty() {
            let records = self.harness;
            let schema = self.schema;
            self.emitter.write_for(None);
            harness::emit_records(&mut self.emitter, records, schema);
        }
        if !self.additive_manufacturing.is_empty() {
            let records = self.additive_manufacturing;
            let schema = self.schema;
            self.emitter.write_for(None);
            additive_manufacturing::emit_records(&mut self.emitter, records, schema);
        }
        if !self.laminate.is_empty() {
            let records = self.laminate;
            let schema = self.schema;
            self.emitter.write_for(None);
            laminate::emit_records(&mut self.emitter, records, schema);
        }
    }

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
                .is_some_and(|written| self.emitter.holds(written.reference))
                || self
                    .consumed_surfaces
                    .get(surface)
                    .is_some_and(|reference| self.emitter.holds(*reference));
            if !held || !used.insert(surface) {
                continue;
            }
            let Some(procedural) = self.procedural_surfaces.get(surface).copied() else {
                continue;
            };
            let native = self
                .written_procedural_surfaces
                .contains(procedural.id.as_str());
            let definition = procedural.definition();
            let stands = match definition {
                ProceduralSurfaceDefinition::CurveBounded { .. } => {
                    self.referenced_surfaces.contains(surface)
                }
                _ => native,
            };
            let support = face_emit::support_of(definition).filter(|_| stands);
            pending.extend(support.map(cadmpeg_ir::ids::SurfaceId::as_str));
        }
        used
    }

    fn curve_is_stated(&self, id: &str) -> bool {
        self.procedural_curves.get(id).is_none_or(|procedural| {
            let construction = procedural.id.as_str();
            !self.fitted_helix_curves.contains(construction)
                && (!self.sampled_curves.contains(construction)
                    || self.curves.get(id).is_some_and(|curve| {
                        geometry::curve_is_supported(
                            &curve.geometry,
                            self.schema.supports_operator_3d(),
                        )
                    }))
        })
    }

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
                if self.surface_refs.contains_key(owner)
                    || self.consumed_surfaces.contains_key(owner)
                {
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
            |owner| {
                self.surface_refs.contains_key(owner)
                    || self.consumed_surfaces.contains_key(owner)
                    || self.curve_refs.contains_key(owner)
            },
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
        self.losses.extend(told(
            StepLossCode::GeometryConstructionCarrierNotWritten,
            "construction-only geometry carrier(s)",
            "were not written; the written geometry does not depend on them",
            construction_only,
        ));
        self.losses.extend(told(
            StepLossCode::GeometryCarrierNotWritten,
            "geometry carrier(s)",
            "were not written",
            unwritten,
        ));
        self.losses.extend(later);
    }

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

    fn resolve_occurrence_path(&self, path: &OccurrencePath) -> Option<(Vec<Ref>, &str)> {
        if path.0.is_empty() {
            return None;
        }
        let mut relationships = Vec::with_capacity(path.0.len());
        let mut prev_child: Option<Ref> = None;
        let mut last_occ = None;
        for step in &path.0 {
            if step.configuration.is_some() {
                return None;
            }
            let StepRef::Occurrence(occ_id) = &step.occurrence else {
                return None;
            };
            let key = occ_id.as_str();
            let &rel = self.occurrence_relationship_refs.get(key)?;
            let &(parent, child) = self.occurrence_definitions.get(key)?;
            if let Some(prev) = prev_child {
                if parent != prev {
                    return None;
                }
            }
            prev_child = Some(child);
            relationships.push(rel);
            last_occ = Some(key);
        }
        let last_def = self.occurrence_child_defs.get(last_occ?)?;
        Some((relationships, last_def.as_str()))
    }

    fn definition_body_owners(
        &self,
    ) -> (
        FastMap<&'a str, FastSet<&'a str>>,
        std::cell::OnceCell<EntityOwners<'a>>,
    ) {
        let mut def_bodies: FastMap<&'a str, FastSet<&'a str>> = FastMap::default();
        for definition in &self.ir.model.product_definitions {
            if !definition.bodies.is_empty() {
                let entry = def_bodies.entry(definition.id.as_str()).or_default();
                for body in &definition.bodies {
                    entry.insert(body.as_str());
                }
            }
        }
        (def_bodies, std::cell::OnceCell::new())
    }

    fn definition_owns_appearance_target(
        &self,
        def_id: &str,
        target: &AppearanceTarget,
        def_bodies: &FastMap<&str, FastSet<&str>>,
        holders: &std::cell::OnceCell<EntityOwners<'a>>,
    ) -> bool {
        let Some(bodies) = def_bodies.get(def_id) else {
            return match target {
                AppearanceTarget::Tessellation(mesh_id) => self.ir.model.tessellations.iter().any(|mesh| {
                    &mesh.id == mesh_id
                        && matches!(
                            &mesh.of,
                            Meshed::Definition { definition, .. } | Meshed::Display { definition }
                                if definition.as_str() == def_id
                        )
                }),
                _ => false,
            };
        };
        let owned = |owners: &[&str]| owners.iter().any(|owner| bodies.contains(owner));
        let holders =
            || holders.get_or_init(|| EntityOwners::from_topologies(&[&self.ir.geometry]));
        match target {
            AppearanceTarget::Body(id) => bodies.contains(id.as_str()),
            AppearanceTarget::Face(id) => owned(&holders().of_face(id.as_str())),
            AppearanceTarget::Edge(id) => owned(&holders().of_edge(id.as_str())),
            AppearanceTarget::Vertex(id) => owned(&holders().of_vertex(id.as_str())),
            AppearanceTarget::Tessellation(mesh_id) => {
                self.ir.model.tessellations.iter().any(|mesh| {
                    if &mesh.id != mesh_id {
                        return false;
                    }
                    match &mesh.of {
                        Meshed::Definition { definition, .. } | Meshed::Display { definition } => {
                            definition.as_str() == def_id
                        }
                        Meshed::Body { body, .. } => bodies.contains(body.as_str()),
                        Meshed::Presentation { .. } | Meshed::Unresolved => false,
                    }
                })
            }
            AppearanceTarget::Surface(_)
            | AppearanceTarget::Curve(_)
            | AppearanceTarget::Point(_) => true,
            _ => false,
        }
    }

    fn definition_owns_presentation_item(
        &self,
        def_id: &str,
        item: &PresentationItem,
        def_bodies: &FastMap<&str, FastSet<&str>>,
        holders: &std::cell::OnceCell<EntityOwners<'a>>,
    ) -> bool {
        let target = match item {
            PresentationItem::Body { body } => AppearanceTarget::Body(body.clone()),
            PresentationItem::Face { face } => AppearanceTarget::Face(face.clone()),
            PresentationItem::Edge { edge } => AppearanceTarget::Edge(edge.clone()),
            PresentationItem::Vertex { vertex } => AppearanceTarget::Vertex(vertex.clone()),
            PresentationItem::Point { point } => AppearanceTarget::Point(point.clone()),
            PresentationItem::Curve { curve } => AppearanceTarget::Curve(curve.clone()),
            PresentationItem::Surface { surface } => AppearanceTarget::Surface(surface.clone()),
            PresentationItem::Tessellation { tessellation } => {
                AppearanceTarget::Tessellation(tessellation.clone())
            }
            _ => return false,
        };
        self.definition_owns_appearance_target(def_id, &target, def_bodies, holders)
    }

    fn presentation_item_refs(&self, item: &PresentationItem) -> Vec<Ref> {
        match item {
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
                .written_surface_ref(surface.as_str())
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
            PresentationItem::Source { .. } | PresentationItem::PointCloud { .. } => Vec::new(),
            PresentationItem::Tessellation { tessellation } => self
                .mesh_step_refs
                .get(tessellation.as_str())
                .copied()
                .into_iter()
                .collect(),
        }
    }

    fn emit_presentation(&mut self, context: Ref) {
        struct OccurrenceOverride<'a> {
            binding: &'a AppearanceBinding,
            same_style_aliases: Vec<&'a AppearanceBindingId>,
            appearance: &'a Appearance,
            color: cadmpeg_ir::topology::Color,
            style_kind: StyleKind,
            targets: Vec<Ref>,
            relationships: Vec<Ref>,
        }
        let ir = self.ir;
        let display = DisplayIndex::of(ir);
        let (def_bodies, holders) = self.definition_body_owners();
        let hides = |id: &Identity| {
            display
                .bindings(id)
                .iter()
                .any(|binding| binding.visible == Some(false))
        };
        let mut direct = Vec::new();
        let mut occurrence_overrides: Vec<OccurrenceOverride<'_>> = Vec::new();
        let mut override_slots: BTreeMap<(&AppearanceTarget, &OccurrencePath), usize> =
            BTreeMap::new();
        let mut bodies_with_occurrence_overrides: FastSet<&str> = FastSet::default();
        for binding in &ir.model.appearance_bindings {
            let Some(appearance) = display.appearance(binding) else {
                self.dangling_appearance_bindings
                    .insert((binding.id.clone(), binding.appearance.as_str().to_owned()));
                continue;
            };
            let Some(color) = appearance.base_color else {
                self.colorless_appearance_bindings
                    .insert((binding.id.clone(), binding.appearance.as_str().to_owned()));
                continue;
            };
            let target = &binding.target;
            if target.current().is_none() {
                let (Some(path), None) = (&target.path, &target.state) else {
                    self.instance_appearance_bindings.insert(binding.id.clone());
                    continue;
                };
                if !self.schema.supports_occurrence_style_overrides() {
                    self.instance_appearance_bindings.insert(binding.id.clone());
                    continue;
                }
                let Some((relationships, last_def)) = self.resolve_occurrence_path(path) else {
                    self.instance_appearance_bindings.insert(binding.id.clone());
                    continue;
                };
                if !self.definition_owns_appearance_target(
                    last_def,
                    &target.entity,
                    &def_bodies,
                    &holders,
                ) {
                    self.instance_appearance_bindings.insert(binding.id.clone());
                    continue;
                }
                let (kind, id, style_kind, targets): (_, &Identity, _, Vec<Ref>) =
                    match &target.entity {
                        AppearanceTarget::Body(id) => {
                            let mut refs = self
                                .body_item_refs
                                .get(id.as_str())
                                .cloned()
                                .unwrap_or_default();
                            if refs.is_empty() {
                                refs.extend(self.body_shape_refs.get(id.as_str()).copied());
                            }
                            let is_wire = self
                                .bodies
                                .get(id.as_str())
                                .is_some_and(|body| body.kind == BodyKind::Wire);
                            let style_kind = if is_wire {
                                StyleKind::Curve
                            } else {
                                StyleKind::Surface
                            };
                            ("body", id.as_ref(), style_kind, refs)
                        }
                        AppearanceTarget::Face(id) => (
                            "face",
                            id.as_ref(),
                            StyleKind::Surface,
                            self.face_step_refs
                                .get(id.as_str())
                                .copied()
                                .into_iter()
                                .collect(),
                        ),
                        AppearanceTarget::Tessellation(id) => (
                            "tessellation",
                            id.as_ref(),
                            StyleKind::Surface,
                            self.tessellation_step_refs
                                .get(id.as_str())
                                .copied()
                                .into_iter()
                                .collect(),
                        ),
                        AppearanceTarget::Surface(id) => (
                            "surface",
                            id.as_ref(),
                            StyleKind::Surface,
                            self.written_surface_ref(id.as_str()).into_iter().collect(),
                        ),
                        AppearanceTarget::Edge(id) => (
                            "edge",
                            id.as_ref(),
                            StyleKind::Curve,
                            self.edge_refs.get(id.as_str()).cloned().unwrap_or_default(),
                        ),
                        AppearanceTarget::Curve(id) => (
                            "curve",
                            id.as_ref(),
                            StyleKind::Curve,
                            self.curve_refs
                                .get(id.as_str())
                                .copied()
                                .into_iter()
                                .collect(),
                        ),
                        AppearanceTarget::Point(id) => (
                            "point",
                            id.as_ref(),
                            StyleKind::Point,
                            self.point_refs
                                .get(id.as_str())
                                .copied()
                                .into_iter()
                                .collect(),
                        ),
                        AppearanceTarget::Vertex(id) => (
                            "vertex",
                            id.as_ref(),
                            StyleKind::Point,
                            self.vertex_refs
                                .get(id.as_str())
                                .copied()
                                .into_iter()
                                .collect(),
                        ),
                        _ => {
                            self.instance_appearance_bindings.insert(binding.id.clone());
                            continue;
                        }
                    };
                if targets.is_empty() {
                    self.instance_appearance_bindings.insert(binding.id.clone());
                    continue;
                }
                let slot_key = (&target.entity, path);
                if let Some(&existing_idx) = override_slots.get(&slot_key) {
                    if same_style(occurrence_overrides[existing_idx].appearance, appearance) {
                        occurrence_overrides[existing_idx]
                            .same_style_aliases
                            .push(&binding.id);
                    } else {
                        self.appearance_binding_target_conflicts
                            .entry((kind, id.as_str().to_owned()))
                            .or_default()
                            .insert(binding.id.clone());
                    }
                    continue;
                }
                if let AppearanceTarget::Body(body_id) = &target.entity {
                    bodies_with_occurrence_overrides.insert(body_id.as_str());
                }
                override_slots.insert(slot_key, occurrence_overrides.len());
                occurrence_overrides.push(OccurrenceOverride {
                    binding,
                    same_style_aliases: Vec::new(),
                    appearance,
                    color,
                    style_kind,
                    targets,
                    relationships,
                });
                continue;
            }
            let (kind, id, own_item): (_, &Identity, _) = match &target.entity {
                AppearanceTarget::Body(id) => ("body", id.as_ref(), None),
                AppearanceTarget::Face(id) => ("face", id.as_ref(), None),
                AppearanceTarget::Definition(id) => ("definition", id.as_ref(), None),
                AppearanceTarget::Tessellation(id) => {
                    ("tessellation", id.as_ref(), Some(StyleKind::Surface))
                }
                AppearanceTarget::Surface(id) => ("surface", id.as_ref(), Some(StyleKind::Surface)),
                AppearanceTarget::Curve(id) => ("curve", id.as_ref(), Some(StyleKind::Curve)),
                AppearanceTarget::Edge(id) => ("edge", id.as_ref(), Some(StyleKind::Curve)),
                AppearanceTarget::Point(id) => ("point", id.as_ref(), Some(StyleKind::Point)),
                AppearanceTarget::Vertex(id) => ("vertex", id.as_ref(), Some(StyleKind::Point)),
                AppearanceTarget::TriangleGroup { .. }
                | AppearanceTarget::Occurrence(_)
                | AppearanceTarget::Record { .. }
                | AppearanceTarget::Unresolved => continue,
            };
            let shown = display.stated(id).filter(|look| {
                look.appearance
                    .is_some_and(|shown| same_style(shown, appearance))
            });
            let Some(shown) = shown else {
                self.appearance_binding_target_conflicts
                    .entry((kind, id.as_str().to_owned()))
                    .or_default()
                    .insert(binding.id.clone());
                continue;
            };
            if let Some(style) = own_item {
                direct.push((binding, id, shown, color, style));
            }
        }

        // OCCT/VTK viewers read body colors from ADVANCED_FACE and ignore
        // MANIFOLD_SOLID_BREP. Bodies with no face or with an occurrence-scoped
        // body override use the shape carrier so face colors keep precedence
        // and the override applies cleanly to the body in that occurrence.
        let mut style_refs: FastMap<StyleCacheKey<'_>, Ref> = FastMap::default();
        let mut base_styled_items: FastMap<u64, Ref> = FastMap::default();
        let mut styled = Vec::new();
        for mesh in &ir.model.tessellations {
            let Some((_, (own, _))) = cadmpeg_ir::display::mesh_display(mesh) else {
                continue;
            };
            if own.is_none() && !display.bindings(&mesh.id).is_empty() {
                continue;
            }
            let Some(look) = display.look(&mesh.id) else {
                continue;
            };
            let (Some(color), Some(item)) = (
                look.color,
                self.tessellation_step_refs.get(mesh.id.as_str()).copied(),
            ) else {
                continue;
            };
            self.note_written_look(&display, look);
            let style = self.presentation_style(
                StyleKind::Surface,
                color,
                style_name(look),
                &mut style_refs,
            );
            let si = self.emit_styled_item(style, item, hides(mesh.id.as_ref()));
            base_styled_items.entry(item.0).or_insert(si);
            styled.push(si);
        }
        let mut body_cache: FastMap<&Identity, (Option<cadmpeg_ir::display::Look<'_>>, bool)> =
            FastMap::with_capacity_and_hasher(ir.geometry.bodies.len(), FastBuildHasher::default());
        for body in &ir.geometry.bodies {
            let key: &Identity = body.id.as_ref();
            body_cache.insert(key, (display.look(&body.id), hides(key)));
        }
        let mut faces: Vec<(&Face, Ref)> = ir
            .geometry
            .faces
            .iter()
            .filter_map(|face| Some((face, *self.face_step_refs.get(face.id.as_str())?)))
            .collect();
        faces.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        let mut styled_bodies: FastSet<&Identity> = FastSet::default();
        for (face_rec, face) in &faces {
            let face_id = &face_rec.id;
            let (look, body, hidden) =
                if face_rec.color.is_none() && display.bindings(face_id).is_empty() {
                    let Some(body) = display.body(face_id) else {
                        continue;
                    };
                    let (body_look, body_hidden) = *body_cache
                        .entry(body)
                        .or_insert_with(|| (display.look(body), hides(body)));
                    let Some(look) = body_look else {
                        continue;
                    };
                    (look, Some(body), body_hidden)
                } else {
                    let Some(look) = display.look(face_id) else {
                        continue;
                    };
                    let body = display.body(face_id);
                    let hidden = hides(face_id.as_ref()) || body.is_some_and(hides);
                    (look, body, hidden)
                };
            let Some(color) = look.color else {
                continue;
            };
            let own = look.on == AsRef::<Identity>::as_ref(face_id);
            if !own
                && body.is_some_and(|body| bodies_with_occurrence_overrides.contains(body.as_str()))
            {
                continue;
            }
            if own || body.is_some_and(|body| styled_bodies.insert(body)) {
                self.note_written_look(&display, look);
            }
            let style = self.presentation_style(
                StyleKind::Surface,
                color,
                style_name(look),
                &mut style_refs,
            );
            let si = self.emit_styled_item(style, *face, hidden);
            base_styled_items.entry(face.0).or_insert(si);
            styled.push(si);
        }
        let mut direct_unstyled = BTreeSet::new();
        for (binding, id, shown, color, style_kind) in direct {
            if self.written_appearance_bindings.contains(&binding.id) {
                continue;
            }
            let key = id.as_str();
            let targets = match &binding.target.entity {
                AppearanceTarget::Surface(_) => self.written_surface_ref(key).into_iter().collect(),
                AppearanceTarget::Edge(_) => self.edge_refs.get(key).cloned().unwrap_or_default(),
                AppearanceTarget::Curve(_) => {
                    self.curve_refs.get(key).copied().into_iter().collect()
                }
                AppearanceTarget::Point(_) => {
                    self.point_refs.get(key).copied().into_iter().collect()
                }
                AppearanceTarget::Vertex(_) => {
                    self.vertex_refs.get(key).copied().into_iter().collect()
                }
                _ => self
                    .tessellation_step_refs
                    .get(key)
                    .copied()
                    .into_iter()
                    .collect::<Vec<_>>(),
            };
            if targets.is_empty() {
                direct_unstyled.insert(key);
                continue;
            }
            let name = style_name(shown);
            let style = self.presentation_style(style_kind, color, name, &mut style_refs);
            self.note_written_look(&display, shown);
            let hidden = hides(id);
            for target in targets {
                let si = self.emit_styled_item(style, target, hidden);
                base_styled_items.entry(target.0).or_insert(si);
                styled.push(si);
            }
        }
        for body in &ir.geometry.bodies {
            let body_id = body.id.as_str();
            if styled_bodies.contains(AsRef::<Identity>::as_ref(&body.id)) {
                continue;
            }
            let Some(look) = display.look(&body.id) else {
                continue;
            };
            let Some(color) = look.color else {
                continue;
            };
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
            self.note_written_look(&display, look);
            let name = style_name(look);
            let style = if body.kind == BodyKind::Wire {
                let bound = look.appearance.and_then(|appearance| appearance.base_color);
                if color.a() < 1.0 && bound != Some(color) {
                    self.loss(
                        StepLossCode::WireBodyTransparencyOmitted,
                        format!(
                            "wire body '{body_id}' direct color transparency was omitted from STEP CURVE_STYLE"
                        ),
                    );
                }
                self.presentation_style(StyleKind::Curve, color, name, &mut style_refs)
            } else {
                self.presentation_style(StyleKind::Surface, color, name, &mut style_refs)
            };
            let hidden = hides(body.id.as_ref());
            for target in targets {
                let si = self.emit_styled_item(style, target, hidden);
                base_styled_items.entry(target.0).or_insert(si);
                styled.push(si);
            }
            styled_bodies.insert(body.id.as_ref());
        }
        let mut null_style = None;
        for ov in occurrence_overrides {
            let name = ov.appearance.name.as_deref().unwrap_or("");
            let style = self.presentation_style(ov.style_kind, ov.color, name, &mut style_refs);
            let hidden = ov.binding.visible == Some(false);
            for target in ov.targets {
                let base_style = *base_styled_items.entry(target.0).or_insert_with(|| {
                    let psa = *null_style.get_or_insert_with(|| {
                        self.emitter
                            .emit("PRESENTATION_STYLE_ASSIGNMENT", "(NULL_STYLE(.NULL.))")
                    });
                    let base = self
                        .emitter
                        .emit("STYLED_ITEM", &format!("'',({psa}),{target}"));
                    styled.push(base);
                    base
                });
                let cdorsi = self.emitter.emit(
                    "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM",
                    &format!(
                        "'color',({style}),{target},{base_style},{}",
                        refs(&ov.relationships)
                    ),
                );
                if hidden {
                    self.hidden_appearance_items.push(cdorsi);
                }
                styled.push(cdorsi);
            }
            self.written_appearance_bindings
                .insert(ov.binding.id.clone());
            for alias in ov.same_style_aliases {
                self.written_appearance_bindings.insert(alias.clone());
            }
        }
        let unstyled_faces = ir
            .geometry
            .faces
            .iter()
            .filter(|face| {
                !self.face_step_refs.contains_key(face.id.as_str())
                    && display
                        .stated(&face.id)
                        .is_some_and(|look| look.color.is_some())
            })
            .count();
        let unstyled_bodies = ir
            .geometry
            .bodies
            .iter()
            .filter(|body| {
                !styled_bodies.contains(AsRef::<Identity>::as_ref(&body.id))
                    && display
                        .stated(&body.id)
                        .is_some_and(|look| look.color.is_some())
            })
            .count();
        self.unstyled_colors = unstyled_faces + unstyled_bodies + direct_unstyled.len();
        if styled.is_empty() {
            return;
        }
        self.emitter.emit(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
            &format!("'',{},{context}", refs(&styled)),
        );
    }

    fn note_written_look(&mut self, display: &DisplayIndex<'a>, look: Look<'a>) {
        let Some(shown) = look.appearance else {
            return;
        };
        for binding in display.bindings(look.on) {
            if display
                .appearance(binding)
                .is_some_and(|appearance| same_style(shown, appearance))
            {
                self.written_appearance_bindings.insert(binding.id.clone());
            }
        }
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

    fn presentation_style<'s>(
        &mut self,
        kind: StyleKind,
        color: cadmpeg_ir::topology::Color,
        name: &'s str,
        cache: &mut FastMap<StyleCacheKey<'s>, Ref>,
    ) -> Ref {
        let key = StyleCacheKey::new(kind, name, color);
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
        let style = match kind {
            StyleKind::Surface => {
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
                self.emitter
                    .emit("SURFACE_STYLE_USAGE", &format!(".BOTH.,{side}"))
            }
            StyleKind::Curve => {
                let font = self
                    .emitter
                    .emit("DRAUGHTING_PRE_DEFINED_CURVE_FONT", &string("continuous"));
                self.emitter.emit(
                    "CURVE_STYLE",
                    &format!("'',{font},POSITIVE_LENGTH_MEASURE(0.1),{colour}"),
                )
            }
            StyleKind::Point => self.emitter.emit(
                "POINT_STYLE",
                &format!("'',.DOT.,POSITIVE_LENGTH_MEASURE(1.),{colour}"),
            ),
        };
        let assignment = self
            .emitter
            .emit("PRESENTATION_STYLE_ASSIGNMENT", &format!("({style})"));
        cache.insert(key, assignment);
        assignment
    }

    fn emit_layers(&mut self, context: Ref) {
        let hidden: HashSet<LayerId> =
            cadmpeg_ir::presentation::hidden_layers(&self.ir.model.presentation_layers)
                .into_iter()
                .cloned()
                .collect();
        let (def_bodies, holders) = self.definition_body_owners();
        let mut emitted_occurrences_by_def: FastMap<String, BTreeSet<String>> = FastMap::default();
        for (occ_id, child_def) in &self.occurrence_child_defs {
            if self.occurrence_relationship_refs.contains_key(occ_id) {
                emitted_occurrences_by_def
                    .entry(child_def.clone())
                    .or_default()
                    .insert(occ_id.clone());
            }
        }
        let mut null_style = None;
        let mut null_base_styles = BTreeMap::<u64, Ref>::new();
        let mut layer_styled_items = Vec::new();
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
            let mut unsupported = Vec::new();
            let mut widened = Vec::new();
            let mut by_entity: BTreeMap<PresentationItem, Vec<InstanceTarget<PresentationItem>>> =
                BTreeMap::new();
            for item in layer.items {
                by_entity.entry(item.entity.clone()).or_default().push(item);
            }
            for (entity, group) in by_entity {
                let references = self.presentation_item_refs(&entity);
                if references.is_empty() {
                    for _ in &group {
                        unsupported.push(entity.clone());
                    }
                    continue;
                }
                let has_unscoped = group.iter().any(|item| item.path.is_none());
                if has_unscoped {
                    assigned.extend(references.iter().copied());
                    for item in group {
                        if item.path.is_some() {
                            widened.push(item);
                        }
                    }
                    continue;
                }
                // Check whether single-step paths cover every emitted occurrence
                // of the entity's owning definition (collapsed to the shared item).
                let mut single_step_occs: BTreeSet<String> = BTreeSet::new();
                let mut all_valid_paths = Vec::with_capacity(group.len());
                let mut single_owner_def: Option<String> = None;
                let mut can_collapse_all = true;
                let mut all_scoped_writable = self.schema.supports_occurrence_style_overrides();
                for item in &group {
                    let Some(path) = &item.path else {
                        can_collapse_all = false;
                        all_scoped_writable = false;
                        continue;
                    };
                    if item.state.is_some() {
                        can_collapse_all = false;
                        all_scoped_writable = false;
                        continue;
                    }
                    let Some((relationships, last_def)) = self.resolve_occurrence_path(path) else {
                        can_collapse_all = false;
                        all_scoped_writable = false;
                        continue;
                    };
                    let last_def = last_def.to_owned();
                    if !self.definition_owns_presentation_item(
                        &last_def,
                        &entity,
                        &def_bodies,
                        &holders,
                    ) {
                        can_collapse_all = false;
                        all_scoped_writable = false;
                        continue;
                    }
                    if path.0.len() == 1 {
                        if let StepRef::Occurrence(occ_id) = &path.0[0].occurrence {
                            single_step_occs.insert(occ_id.as_str().to_owned());
                            match single_owner_def.as_deref() {
                                None => single_owner_def = Some(last_def),
                                Some(prev) if prev != last_def => can_collapse_all = false,
                                Some(_) => {}
                            }
                        } else {
                            can_collapse_all = false;
                        }
                    } else {
                        can_collapse_all = false;
                    }
                    all_valid_paths.push(relationships);
                }
                let covers_all = can_collapse_all
                    && single_owner_def.as_deref().is_some_and(|def_id| {
                        emitted_occurrences_by_def
                            .get(def_id)
                            .is_some_and(|all| all.len() > 1 && *all == single_step_occs)
                    });
                if covers_all || !all_scoped_writable {
                    assigned.extend(references.iter().copied());
                    widened.extend(group);
                } else {
                    for relationships in all_valid_paths {
                        for &target in &references {
                            let psa = *null_style.get_or_insert_with(|| {
                                self.emitter
                                    .emit("PRESENTATION_STYLE_ASSIGNMENT", "(NULL_STYLE(.NULL.))")
                            });
                            let base_style =
                                *null_base_styles.entry(target.0).or_insert_with(|| {
                                    let base = self
                                        .emitter
                                        .emit("STYLED_ITEM", &format!("'',({psa}),{target}"));
                                    layer_styled_items.push(base);
                                    base
                                });
                            let cdorsi = self.emitter.emit(
                                "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM",
                                &format!(
                                    "'',({psa}),{target},{base_style},{}",
                                    refs(&relationships)
                                ),
                            );
                            layer_styled_items.push(cdorsi);
                            assigned.push(cdorsi);
                        }
                    }
                }
            }
            let mut distinct = FastSet::default();
            assigned.retain(|reference| distinct.insert(*reference));
            if !unsupported.is_empty() {
                self.loss(
                    StepLossCode::LayerItemWithoutCarrier,
                    format!(
                        "layer '{}' has {} item(s) without a writable STEP carrier: {}",
                        layer.name,
                        unsupported.len(),
                        loss_names::layer_items(&unsupported)
                    ),
                );
            }
            if !widened.is_empty() {
                self.loss(
                    StepLossCode::LayerItemInstanceWidened,
                    format!(
                        "layer '{}' has {} item(s) of one placed instance, written for every \
                         instance of their definition: {}",
                        layer.name,
                        widened.len(),
                        loss_names::layer_item_targets(&widened)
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
        if !layer_styled_items.is_empty() {
            self.emitter.emit(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
                &format!("'',{},{context}", refs(&layer_styled_items)),
            );
        }
    }

    fn emit_application_context(&mut self) -> Ref {
        let (application, protocol, year) = self.schema.application_protocol();
        let context = self
            .emitter
            .emit_interned("APPLICATION_CONTEXT", &string(application));
        self.emitter.emit_interned(
            "APPLICATION_PROTOCOL_DEFINITION",
            &format!(
                "{},{},{year},{context}",
                string("international standard"),
                string(protocol)
            ),
        );
        context
    }

    fn emit_product_context(&mut self) -> Ref {
        let context = self.emit_application_context();
        self.emitter.emit_interned(
            "PRODUCT_CONTEXT",
            &format!("'',{context},{}", string("mechanical")),
        )
    }

    fn emit_definition_context(&mut self) -> Ref {
        let context = self.emit_application_context();
        self.emitter.emit_interned(
            "PRODUCT_DEFINITION_CONTEXT",
            &format!(
                "{},{context},{}",
                string("part definition"),
                string("design")
            ),
        )
    }

    /// Writes a product and its one formation.
    fn emit_product(&mut self, id: &str, name: &str, description: &str) -> (Ref, Ref) {
        let context = self.emit_product_context();
        let product = self.emitter.emit(
            "PRODUCT",
            &format!(
                "{},{},{},({context})",
                string(id),
                string(name),
                string(description)
            ),
        );
        let formation = self
            .emitter
            .emit("PRODUCT_DEFINITION_FORMATION", &format!("'','',{product}"));
        (product, formation)
    }

    /// Writes a definition of a formation and the shape of the definition.
    fn emit_product_definition(
        &mut self,
        formation: Ref,
        id: &str,
        description: &str,
    ) -> (Ref, Ref) {
        let context = self.emit_definition_context();
        let definition = self.emitter.emit(
            "PRODUCT_DEFINITION",
            &format!(
                "{},{},{formation},{context}",
                string(id),
                string(description)
            ),
        );
        let shape = self
            .emitter
            .emit("PRODUCT_DEFINITION_SHAPE", &format!("'','',{definition}"));
        (definition, shape)
    }

    /// Writes the product that the model as a whole is, and gives its shape.
    fn emit_model_product(&mut self, id: &str) -> Ref {
        let (_, formation) = self.emit_product(id, self.model_name, "");
        let (definition, shape) = self.emit_product_definition(formation, "design", "");
        self.default_product_definition.get_or_insert(definition);
        shape
    }

    fn emit_origin(&mut self) -> Ref {
        geometry::placement(
            &mut self.emitter,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        )
    }

    /// The written items of the meshes that `chosen` names.
    fn written_meshes(&self, chosen: impl Fn(&Tessellation) -> bool) -> Vec<Ref> {
        self.ir
            .model
            .tessellations
            .iter()
            .filter(|mesh| chosen(mesh))
            .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
            .collect()
    }

    fn emit_product_graph(&mut self, context: Ref, graph: &instances::ProductGraph<'_>) {
        enum OccurrencePlacement {
            Proper { from: Ref, to: Ref },
            Reflected { operator: Ref },
        }

        for occurrence in &graph.suppressed {
            self.loss(
                StepLossCode::OccurrenceSuppressedOmitted,
                format!("suppressed occurrence '{occurrence}' was not written to STEP"),
            );
        }
        for occurrence in &graph.rolled_back {
            self.loss(
                StepLossCode::OccurrenceRolledBackOmitted,
                format!("occurrence '{occurrence}' does not exist at the rollback of its history and was not written to STEP"),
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
        if let Some(loss) = cadmpeg_ir::codec::write::ListedExportLoss::DependencyCycleBroken.note(
            "STEP",
            "breaks cyclic product-definition occurrence references",
            graph.cyclic_occurrences.iter().map(OccurrenceId::as_str),
        ) {
            self.losses.push(loss);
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
        let (unwritable, products): (Vec<_>, Vec<_>) = graph
            .definitions
            .iter()
            .map(|product| &**product)
            .partition(|product| {
                matches!(&product.storage, Storage::External(document)
                    if *document == ExternalDocument::default())
            });
        let unwritable = unwritable
            .into_iter()
            .map(|product| &product.id)
            .collect::<HashSet<_>>();
        let occurrences = graph
            .occurrences
            .iter()
            .map(|occurrence| &**occurrence)
            .collect::<Vec<_>>();
        let unplaceable = occurrences
            .iter()
            .filter(|occurrence| unwritable.contains(&occurrence.prototype))
            .count();
        if unplaceable > 0 {
            self.loss(
                StepLossCode::OccurrenceNoWritableProduct,
                format!("{unplaceable} occurrence(s) have no writable product definition"),
            );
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
        let mut owners = HashMap::<OccurrenceId, (ProductDefinitionId, usize)>::new();
        for product in &graph.definitions {
            for (position, occurrence) in product.occurrences.iter().enumerate() {
                owners
                    .entry(occurrence.clone())
                    .or_insert_with(|| (product.id.clone(), position));
            }
        }
        let tops = top_definitions(&self.ir.model);
        let mut root_products = products
            .iter()
            .map(|product| &product.id)
            .filter(|id| tops.iter().any(|top| top.id == **id))
            .collect::<BTreeSet<_>>();
        let root_product = match root_products.len() {
            1 => root_products.pop_first(),
            _ => None,
        };
        // The product that holds what no definition of the document claims.
        let host = root_product.filter(|id| {
            products.iter().any(|product| {
                product.id == **id
                    && (product.is_root() || !matches!(product.storage, Storage::External(_)))
            })
        });
        let product_names = distinct_names(
            &products
                .iter()
                .map(|product| {
                    let name = product
                        .name()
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
            product_origins.insert(product.id.clone(), self.emit_origin());
        }
        let mut representation_placements = HashMap::<ProductDefinitionId, Vec<Ref>>::new();
        let mut occurrence_placements = HashMap::<OccurrenceId, OccurrencePlacement>::new();
        let mut unplaced_occurrences = Vec::<OccurrenceId>::new();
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
            if occurrence.transform.is_none() {
                unplaced_occurrences.push(occurrence.id.clone());
            }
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
        let mut taken_ids = TakenNames::default();
        let neutral_ids = (!self.preserve_source_product_ids).then(|| {
            neutral_product_ids(
                &products,
                root_product,
                &graph.shared_products,
                &mut taken_ids,
            )
        });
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
                let (product_ref, formation) = self.emit_product(product_id, name, description);
                taken_ids.take(product_id);
                self.product_step_refs
                    .insert(product.id.as_str().to_owned(), product_ref);
                self.product_step_refs
                    .insert(base.as_str().to_owned(), product_ref);
                formations.insert(base.clone(), formation);
                (formation, product_id)
            };
            let (definition, shape) =
                self.emit_product_definition(formation, definition_id, description);
            self.definition_refs
                .entry(base.as_str().to_owned())
                .or_default()
                .push(definition);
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
                    host == Some(&product.id),
                    shows_bodies,
                )
                .into_iter()
                .map(|index| &self.ir.model.tessellations[index])
                .filter_map(|mesh| self.tessellation_step_refs.get(mesh.id.as_str()).copied())
                .collect::<Vec<_>>();
            self.attach_tessellations(representation, &meshes, context);
            if let Storage::External(document) = &product.storage {
                self.emit_external_document(&product.id, document, definition, representation);
            }
            definitions.insert(product.id.clone(), definition);
            representations.insert(product.id.clone(), representation);
            self.shape_representations.insert(shape, representation);
        }

        let owned = graph
            .definitions
            .iter()
            .flat_map(|product| product.bodies.iter())
            .chain(graph.omitted.iter().flat_map(|(_, bodies)| bodies.iter()))
            .collect::<BTreeSet<_>>();
        let extra_id = taken_ids.unique(self.model_name, "-", 2);
        self.emit_unclaimed(
            context,
            host.and_then(|product| representations.get(product))
                .copied(),
            &owned,
            &extra_id,
        );

        let mut emission_order = occurrences
            .iter()
            .zip(&occurrence_names)
            .collect::<Vec<_>>();
        emission_order.sort_by_key(|(occurrence, _)| {
            owners
                .get(&occurrence.id)
                .map_or(0, |(_, position)| *position)
        });
        if let Some(loss) = cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
            "STEP",
            "places occurrences without a stated placement at the origin",
            unplaced_occurrences.iter().map(OccurrenceId::as_str),
        ) {
            self.losses.push(loss);
        }
        let mut child_counts = HashMap::<ProductDefinitionId, usize>::new();
        for product in &products {
            if product.kind == Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly)
                || !product.occurrences.is_empty()
            {
                child_counts.insert(product.id.clone(), 0);
            }
        }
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
            if unwritable.contains(&occurrence.prototype) {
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
            *child_counts.entry(parent_product.clone()).or_default() += 1;
            self.occurrence_step_refs
                .insert(occurrence.id.as_str().to_owned(), usage);
            self.occurrence_definitions.insert(
                occurrence.id.as_str().to_owned(),
                (parent_definition, child_definition),
            );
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
                OccurrencePlacement::Reflected { operator } => {
                    self.loss(
                        StepLossCode::PlacementOperator,
                        format!(
                            "occurrence '{}' states its scale or reflection as a transformation \
                             operator, which some readers do not apply",
                            occurrence.id
                        ),
                    );
                    operator
                }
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
            self.occurrence_relationship_refs
                .insert(occurrence.id.as_str().to_owned(), relationship);
            self.occurrence_child_defs.insert(
                occurrence.id.as_str().to_owned(),
                child_product.as_str().to_owned(),
            );
        }
        for product in &products {
            if let Some((&count, &shape)) = child_counts
                .get(&product.id)
                .zip(self.definition_shapes.get(product.id.as_str()))
            {
                self.emit_child_count(shape, context, count);
            }
        }
    }

    /// Links the file that holds the shape of a part to its product definition
    /// and to its shape representation, by the CAx-IF Recommended Practices for
    /// External References 3.1, section 6.1.
    fn emit_external_document(
        &mut self,
        product: &ProductDefinitionId,
        document: &ExternalDocument,
        definition: Ref,
        representation: Ref,
    ) {
        let [path, own_id, version, stamp, object] = [
            &document.path,
            &document.document_id,
            &document.version,
            &document.stamp,
            &document.object,
        ]
        .map(|field| field.as_ref().map(NonBlankString::as_str));
        let supported = self.schema.supports_external_files();
        let Some(file_path) = path.or(own_id).filter(|_| supported) else {
            let named = path.or(own_id).or(object).unwrap_or_default();
            let reason = if supported {
                "the link names no file"
            } else {
                "the target schema holds no external file"
            };
            self.loss(
                StepLossCode::OccurrenceExternalProduct,
                format!(
                    "external product definition '{product}' was written without its link to \
                     '{named}': {reason}"
                ),
            );
            return;
        };
        let reduced = [
            (
                "its document identity is the file name",
                own_id.filter(|_| path.is_none()),
            ),
            ("its stamp is not written", stamp),
            ("the object it names is not written", object),
        ]
        .into_iter()
        .filter_map(|(what, value)| Some(format!("{what} ('{}')", value?)))
        .collect::<Vec<_>>();
        if !reduced.is_empty() {
            self.loss(
                StepLossCode::ExternalDocumentReduced,
                format!(
                    "the link of external product definition '{product}' to '{file_path}' is reduced: {}",
                    reduced.join("; ")
                ),
            );
        }
        let (folder, name) = file_path.split_at(
            file_path
                .rfind(['/', '\\'])
                .map_or(0, |separator| separator + 1),
        );
        let kind = self
            .emitter
            .emit_interned("DOCUMENT_TYPE", &string("geometry"));
        let file = self.emitter.emit(
            "DOCUMENT_FILE",
            &format!("{},'',$,{kind},'',$", string(own_id.unwrap_or(name))),
        );
        self.emitter.emit(
            "DOCUMENT_REPRESENTATION_TYPE",
            &format!("{},{file}", string("digital")),
        );
        let reference = self.emitter.emit(
            "APPLIED_DOCUMENT_REFERENCE",
            &format!("{file},'',({definition})"),
        );
        let role = self
            .emitter
            .emit_interned("OBJECT_ROLE", &format!("{},$", string("mandatory")));
        self.emitter
            .emit("ROLE_ASSOCIATION", &format!("{role},{reference}"));
        let role = self.emitter.emit_interned(
            "IDENTIFICATION_ROLE",
            &format!("{},$", string("external document id and location")),
        );
        let source = self.emitter.emit_interned(
            "EXTERNAL_SOURCE",
            &format!("IDENTIFIER({})", string(folder)),
        );
        self.emitter.emit(
            "APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT",
            &format!("{},{role},{source},({file})", string(name)),
        );
        if let Some(version) = version {
            let role = self
                .emitter
                .emit_interned("IDENTIFICATION_ROLE", &format!("{},$", string("version")));
            self.emitter.emit(
                "APPLIED_IDENTIFICATION_ASSIGNMENT",
                &format!("{},{role},({file})", string(version)),
            );
        }
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("{},$,{file}", string("external definition")),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    /// Writes the bodies that no definition owns, with their meshes. They go to
    /// the representation `host`, or, where the document has no such one, to
    /// the product `extra_id` together with the meshes of unresolved role.
    fn emit_unclaimed(
        &mut self,
        context: Ref,
        host: Option<Ref>,
        owned: &BTreeSet<&BodyId>,
        extra_id: &str,
    ) {
        let written = self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| !owned.contains(&body.id))
            .filter_map(|body| self.body_item_refs.get(body.id.as_str()))
            .collect::<Vec<_>>();
        let bodies = written.len();
        let items = written.into_iter().flatten().copied().collect::<Vec<_>>();
        let meshes = self.written_meshes(|mesh| match &mesh.of {
            Meshed::Body { body, .. } => !owned.contains(body),
            Meshed::Unresolved => host.is_none(),
            _ => false,
        });
        if items.is_empty() && meshes.is_empty() {
            return;
        }
        let origin = self.emit_origin();
        let name = if items.is_empty() {
            "unresolved meshes"
        } else {
            ""
        };
        let representation = self.emit_shape_representation(name, items, vec![origin], context);
        self.attach_tessellations(representation, &meshes, context);
        if let Some(host) = host {
            self.emitter.emit(
                "SHAPE_REPRESENTATION_RELATIONSHIP",
                &format!("'','',{host},{representation}"),
            );
        } else {
            let shape = self.emit_model_product(extra_id);
            self.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{shape},{representation}"),
            );
        }
        if bodies > 0 {
            let product = match host {
                Some(_) => "the root product".to_owned(),
                None => format!("the added product '{extra_id}'"),
            };
            self.loss(
                StepLossCode::BodyWithoutProductRepresentation,
                format!(
                    "{bodies} body record(s) not assigned to a component were written in {product} in model coordinates"
                ),
            );
        }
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

    /// The unit of an area or a volume: the length unit to the power `exponent`.
    fn emit_power_unit(&mut self, exponent: i8) -> Ref {
        if let Some(unit) = self.power_units.get(&exponent) {
            return *unit;
        }
        let length = self.emit_length_unit();
        let unit = self.emit_derived_unit(&[(length, exponent)]);
        self.power_units.insert(exponent, unit);
        unit
    }

    fn emit_derived_unit(&mut self, elements: &[(Ref, i8)]) -> Ref {
        let elements = elements.iter().map(|(unit, exponent)| {
            self.emitter
                .emit("DERIVED_UNIT_ELEMENT", &format!("{unit},{exponent}."))
        });
        let elements = elements.collect::<Vec<_>>();
        self.emitter.emit("DERIVED_UNIT", &refs(&elements))
    }

    fn emit_ratio_unit(&mut self) -> Ref {
        *self.ratio_unit.get_or_insert_with(|| {
            self.emitter
                .emit_raw("RATIO_UNIT", "( NAMED_UNIT(*) RATIO_UNIT() )")
        })
    }

    fn emit_shape_items(&mut self, context: Ref, workers: usize) -> Vec<Ref> {
        self.emit_shape_items_parallel(context, workers)
    }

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

    fn finish_brep_region(
        &mut self,
        region: &'a cadmpeg_ir::topology::Region,
        plan: &parallel::RegionPlan<'a>,
        written: face_emit::WrittenShells,
        context: Ref,
        items: &mut Vec<Ref>,
    ) {
        let shells = plan.shells();
        let (closed, partial) = (plan.is_closed(), plan.is_partial());
        let face_emit::WrittenShells { outer, voids } = written;
        let solid = closed
            && !partial
            && outer.is_some_and(|(_, shell_closed)| shell_closed)
            && voids.len() == self.written_void_count(shells.get(1..).unwrap_or_default())
            && voids.iter().all(|(_, shell_closed)| *shell_closed);
        let mut shell_refs = outer.iter().map(|(shell, _)| *shell).collect::<Vec<_>>();
        shell_refs.extend(voids.iter().map(|(shell, _)| *shell));
        let Some(first_shell) = shell_refs.first().copied() else {
            self.emit_region_fallback_geometry(region, shells, context, false, items);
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
        let link = if solid { item } else { first_shell };
        self.add_linked_body_item(&region.body, item, link, context, items);
        let wire_written = plan.is_mixed_wire()
            && self.emit_region_item(region, RegionItemKind::Wire(shells), context, items);
        self.emit_region_fallback_geometry(region, shells, context, wire_written, items);
    }

    pub(super) fn emit_region_item(
        &mut self,
        region: &'a cadmpeg_ir::topology::Region,
        kind: RegionItemKind<'_, 'a>,
        context: Ref,
        items: &mut Vec<Ref>,
    ) -> bool {
        let item = match kind {
            RegionItemKind::Wire(shells) => {
                let Some(item) = self.emit_wire_region(region, shells) else {
                    self.empty_wire_regions
                        .insert(region.id.as_str().to_owned());
                    return false;
                };
                item
            }
            RegionItemKind::SurfaceSet(faces) => {
                let Some(item) = self.emit_surface_set(faces) else {
                    return false;
                };
                self.surface_set_items.insert(item);
                item
            }
        };
        self.add_linked_body_item(&region.body, item, item, context, items);
        true
    }

    /// Place `item` in its body as a shape item. `link` names the body in
    /// other records unless an earlier item of the body gave such a link.
    fn add_linked_body_item(
        &mut self,
        body: &BodyId,
        item: Ref,
        link: Ref,
        context: Ref,
        items: &mut Vec<Ref>,
    ) {
        self.add_body_item(body, item, context, items);
        self.body_step_refs
            .entry(body.as_str().to_owned())
            .or_insert(link);
    }

    fn add_body_item(
        &mut self,
        body: &BodyId,
        item: Ref,
        context: Ref,
        items: &mut Vec<Ref>,
    ) -> Ref {
        let shape_item = self.place_body_item(body, item, context);
        items.push(shape_item);
        self.body_shape_refs
            .entry(body.as_str().to_owned())
            .or_insert(shape_item);
        self.body_item_refs
            .entry(body.as_str().to_owned())
            .or_default()
            .push(shape_item);
        self.body_step_item_refs
            .entry(body.as_str().to_owned())
            .or_default()
            .push(item);
        shape_item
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
            if let Some(item) = wire::wireframe_model(&mut self.emitter, &[edges]) {
                self.push_region_recovery_item(region, context, item, items);
            }
        }
        let mut points = Vec::new();
        let mut point_set = FastSet::default();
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
        let shape_item = self.add_body_item(&region.body, item, context, items);
        self.region_recovery_items.insert(shape_item);
    }

    pub(super) fn qualifying_surface_set_faces(&self, shells: &[ShellId]) -> Option<Vec<&'a Face>> {
        let children = &self.children;
        let faces = shells
            .iter()
            .flat_map(|shell| children.stated_shell_faces(shell).iter().copied())
            .collect::<Vec<_>>();
        let whole_bounded = |face: &&Face| {
            face.loops.boundary().is_some_and(FaceBoundary::is_empty)
                && (self.tables.set_member_has_normal_of(face)
                    || !self.implicit_outer_bounds.contains_key(face.id.as_str()))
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
            self.tables.set_member_has_normal_of(face)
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

    fn emit_surface_set(&mut self, faces: &[&'a Face]) -> Option<Ref> {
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
        for face in faces {
            if !self.tables.set_member_has_normal_of(face) {
                self.topology_relation_loss(
                    format!("face:{}:normal", face.id),
                    StepLossCode::FaceNormalNotWritten,
                    format!(
                        "face {} was written with the opposite normal: it has no bounds, and a member of a geometric set states no sense",
                        face.id
                    ),
                );
            }
        }
        self.referenced_surfaces
            .extend(faces.iter().map(|face| face.surface.as_str()));
        Some(
            self.emitter
                .emit("GEOMETRIC_SET", &format!("'',{}", refs(&members))),
        )
    }

    fn set_members_would_split_shared_topology(&self, faces: &[&Face]) -> bool {
        let mut edges: FastSet<&str> = FastSet::default();
        let mut vertices: FastMap<&str, usize> = FastMap::default();
        let mut curves: FastMap<&str, usize> = FastMap::default();
        let face_loops = faces.iter().enumerate().flat_map(|(index, face)| {
            face.loops
                .stated()
                .filter_map(|id| self.loops.get(id.as_str()))
                .map(move |face_loop| (index, face_loop))
        });
        for (ordinal, (index, face_loop)) in face_loops.enumerate() {
            let mut ends: FastMap<&str, usize> = FastMap::default();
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
        let support_id = support;
        let support = self.emit_surface(support_id.as_str())?;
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
            let written = WrittenSurface {
                reference,
                side: face_emit::EmitStore::surface_side(self, support_id.as_str()),
            };
            self.surface_refs.insert(face_rec.surface.as_str(), written);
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
        let unplaced = |builder: &mut Self| {
            builder.loss(
                StepLossCode::BodyNonRigidTransform,
                format!(
                    "body '{body_id}' carries a non-rigid or unsupported transform and was written unplaced at identity"
                ),
            );
            item
        };
        let frame = transform.proper_rigid_frame();
        let similarity = frame.is_none()
            && self.emitter.supports_operator_3d()
            && geometry::states_similarity(&transform);
        if frame.is_none() && !similarity {
            return unplaced(self);
        }
        let origin = self.emit_origin();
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
            return unplaced(self);
        };
        let mapped = self.emitter.emit(
            "MAPPED_ITEM",
            &format!("'cadmpeg body placement',{map},{target}"),
        );
        if self.advanced_brep_items.contains(&item) {
            self.advanced_brep_items.insert(mapped);
        }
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
            let of_hidden_body = mesh
                .of
                .body()
                .and_then(|body| self.bodies.get(body.as_str()))
                .is_some_and(|body| body.visible == Some(false));
            if of_hidden_body {
                hidden.extend(self.mesh_step_refs.get(mesh.id.as_str()).copied());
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
        let mut wires = Vec::new();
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
            wires.push(edges);
        }
        wire::wireframe_model(&mut self.emitter, &wires)
    }

    /// The entity that states the surface `id`: its own, or the sphere that a
    /// face states in its place.
    fn written_surface_ref(&self, id: &str) -> Option<Ref> {
        self.surface_refs
            .get(id)
            .map(|written| written.reference)
            .or_else(|| self.consumed_surfaces.get(id).copied())
    }

    fn emit_standalone_geometry(&mut self) -> Vec<Ref> {
        for surface in &self.ir.geometry.surfaces {
            if !self.surface_refs.contains_key(surface.id.as_str())
                && !self.consumed_surfaces.contains_key(surface.id.as_str())
                && !self.loose.contains(CarrierRef::Surface(&surface.id))
            {
                self.unwritten_geometry_carriers
                    .insert(surface.id.as_str().to_owned());
            }
        }
        // A moved copy stands for a consumed curve, but an edge still needs the
        // curve's own record.
        let used = UsedCarriers::of(&self.ir.geometry, WireCarriers::OfTheBody);
        for curve in self.ir.geometry.curves.iter().chain(
            self.tables
                .extra_model_index
                .iter()
                .flat_map(|idx| idx.ir().geometry.curves.iter()),
        ) {
            if !self.curve_refs.contains_key(curve.id.as_str())
                && !self.point_loop_curves.contains(curve.id.as_str())
                && !self.loose.contains(CarrierRef::Curve(&curve.id))
                && (used.contains(CarrierRef::Curve(&curve.id))
                    || !self.consumed_curves.contains(curve.id.as_str()))
            {
                self.unwritten_geometry_carriers
                    .insert(curve.id.as_str().to_owned());
            }
        }
        for point in &self.ir.geometry.points {
            if !self.point_refs.contains_key(point.id.as_str())
                && !self.point_loop_points.contains(point.id.as_str())
                && !self.boundary_points.contains(point.id.as_str())
                && !self.loose.contains(CarrierRef::Point(&point.id))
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
                    && self.loose.contains(CarrierRef::Surface(&surface.id))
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
                        face_emit::EmitStore::surface_side(self, &surface_id).chart,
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
            .filter(|curve| {
                !self.curve_refs.contains_key(curve.id.as_str())
                    && self.loose.contains(CarrierRef::Curve(&curve.id))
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
                    geometry::trimmed_parameter_curve(
                        &mut self.emitter,
                        reference,
                        start,
                        end,
                        true,
                    )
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
                    && self.loose.contains(CarrierRef::Point(&point.id))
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
        if self.schema.supports_locally_refined_splines() {
            let mut invalid_volume_msgs = Vec::new();
            for volume in &self.locally_refined_volumes {
                self.emitter.write_for(None);
                if let Some(reference) = locally_refined::emit_record(&mut self.emitter, volume) {
                    members.push(reference);
                    has_surfaces = true;
                } else {
                    invalid_volume_msgs.push(format!(
                        "LOCALLY_REFINED_SPLINE_VOLUME '{}' ({}) failed validation on export",
                        volume.name, volume.id
                    ));
                }
            }
            for msg in invalid_volume_msgs {
                self.loss(StepLossCode::LocallyRefinedSplineInvalid, msg);
            }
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
        let mut placed = FastSet::default();
        let mut displayable = FastSet::default();
        if self.states_structure {
            for product in &graph.definitions {
                placed.insert(&product.id);
                placed.extend(graph.shared_products.get(&product.id));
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
            if let Meshed::Definition { definition, .. } = &mesh.of {
                // Like its bodies, the mesh of a definition that has no
                // written occurrence goes with the occurrences left out.
                if self.states_structure && !placed.contains(definition) {
                    continue;
                }
            }
            self.emitter.write_for(Some(mesh.id.as_str()));
            let mut reduced_fields = Vec::new();
            if !mesh.of.faces().is_empty() {
                reduced_fields.push(format!("{} face ownership link(s)", mesh.of.faces().len()));
            }
            for property in mesh.stated_properties() {
                let (code, what) = match property {
                    MeshProperty::FeatureEdges => (
                        StepLossCode::TessellationFeatureEdges,
                        "feature-edge classification is",
                    ),
                    MeshProperty::CornerNormals => (
                        StepLossCode::TessellationCornerNormals,
                        "corner normals are",
                    ),
                    MeshProperty::TriangleGroups => (
                        StepLossCode::TessellationTriangleGroups,
                        "triangle groups are",
                    ),
                    MeshProperty::TextureAssignments => (
                        StepLossCode::TessellationTextureAssignments,
                        "texture assignments are",
                    ),
                    MeshProperty::Channels => {
                        reduced_fields.push(format!("{} data channel(s)", mesh.channels().len()));
                        continue;
                    }
                    MeshProperty::ChordalDeflection
                    | MeshProperty::TextureCoordinates
                    | MeshProperty::Colors => {
                        reduced_fields.push(property.name().to_owned());
                        continue;
                    }
                    MeshProperty::Strips | MeshProperty::SourceObject => continue,
                };
                self.loss(
                    code,
                    format!("tessellation '{}' {what} not represented", mesh.id),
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
                    if self.tables.omitted_prototype_bodies.contains(body) {
                        continue;
                    }
                }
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
            let item = if let Some((kind, link)) = linked_body {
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

    fn emit_rectangular_trim(
        &mut self,
        surface: Ref,
        ranges: [[f64; 2]; 2],
        same_sense: [bool; 2],
        chart: Chart,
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
                        self.tables.schema.supports_operator_3d(),
                    ) {
                        match face_emit::emitted_surface_source(definition) {
                            Some(face_emit::ProceduralCarrier::Curve(curve)) => {
                                self.visit_curve(curve, depth + 1);
                            }
                            Some(face_emit::ProceduralCarrier::Surface(surface)) => {
                                self.visit_surface(surface, depth + 1);
                            }
                            None => {}
                        }
                        return;
                    }
                    if matches!(definition, ProceduralSurfaceDefinition::Helix { .. }) {
                        return;
                    }
                }
                if !solved.is_some_and(|s| {
                    geometry::surface_is_supported(s, self.tables.schema.supports_operator_3d())
                }) {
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
                    if will_emit_procedural_curve(
                        definition,
                        self.tables.schema.supports_operator_3d(),
                    ) {
                        if let Some(source) = face_emit::emitted_curve_source(definition) {
                            self.visit_curve(source, depth + 1);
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
                    if !geometry::curve_is_supported(
                        &carrier.geometry,
                        self.tables.schema.supports_operator_3d(),
                    ) {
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

        let supports_operator_3d = self.schema.supports_operator_3d();
        if self.ir.geometry.procedural_surfaces.is_empty()
            && self.ir.geometry.procedural_curves.is_empty()
            && self.ir.geometry.surfaces.iter().all(|s| {
                s.geometry
                    .solved()
                    .is_some_and(|s| geometry::surface_is_supported(s, supports_operator_3d))
            })
            && self
                .ir
                .geometry
                .curves
                .iter()
                .all(|c| geometry::curve_is_supported(&c.geometry, supports_operator_3d))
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
        if workers > 1 && self.context.resource_refusal().is_none() {
            self.helix_surfaces
                .fit_tail(workers, region_helix_surfaces, |h| {
                    helix_surface_nurbs(h, tolerance)
                });
            self.helix_curves
                .fit_tail(workers, region_helix_curves, |h| {
                    helix_nurbs(h, tolerance).map(|fit| fit.curve)
                });
        }
        self.approximations
            .fit_requests_ahead_with_workers(walker.requests.iter().copied(), workers);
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
        range: Option<cadmpeg_ir::scalar::DirectedParameterRange>,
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

    fn surface_side(&self, surface_id: &str) -> Side {
        self.surface_refs
            .get(surface_id)
            .map_or_else(Side::default, |surface| surface.side)
    }

    fn get_curve(&mut self, id: &'a str) -> Option<Ref> {
        self.curve_refs.get(id).copied()
    }

    fn insert_curve(&mut self, id: &'a str, r: Ref) {
        self.curve_refs.insert(id, r);
    }

    fn note_consumed_surface(&mut self, id: &'a str, reference: Ref) {
        self.consumed_surfaces.insert(id, reference);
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
            builder
                .helix_surfaces
                .fit(id, helix, cadmpeg_core::parallelism(), |h| {
                    helix_surface_nurbs(h, tolerance)
                })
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

    fn trim_miss(&self, surface_id: &str, face_id: &str, pcurve_id: &str) -> Option<TrimMiss> {
        self.approximations
            .trim_miss(surface_id, face_id, pcurve_id)
    }

    fn resolve_unsolved_helix_curve(
        &mut self,
        id: &'a str,
        helix: &'a HelixCurveConstruction,
    ) -> Option<NurbsCurve> {
        self.settle_helix_fit(id, |builder, tolerance| {
            builder
                .helix_curves
                .fit(id, helix, cadmpeg_core::parallelism(), |h| {
                    helix_nurbs(h, tolerance).map(|fit| fit.curve)
                })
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
        } else if geometry::curve_is_supported(geometry, self.schema.supports_operator_3d()) {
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

    fn record_elliptical_cone_net_pcurve(&mut self, id: &'a str) {
        self.elliptical_cone_net_pcurves.insert(id.to_owned());
    }

    fn record_unwritten_pcurve_carrier(&mut self, id: &'a str) {
        self.unwritten_pcurve_carriers.insert(id.to_owned());
    }

    fn record_fatal_error(&mut self, error: cadmpeg_core::CodecError) {
        self.fatal_error.get_or_insert(error);
    }

    fn topology_relation_loss_count(&self) -> usize {
        self.topology_relation_losses.len()
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        Builder::topology_relation_loss(self, identity, code, message);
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

    fn loss(&mut self, code: StepLossCode, message: String) {
        Builder::loss(self, code, message);
    }
}

impl Builder<'_> {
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
        let chunks = reachable_faces
            .chunks(reachable_faces.len().div_ceil(workers).max(64))
            .collect::<Vec<_>>();
        Schedule::at_once(workers)
            .when(reachable_faces.len() >= 512)
            .map(chunks.len(), |at| {
                for &face in chunks[at] {
                    visit_face(face);
                }
            });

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
                matches!(written, WrittenAnalyticSurface::Carrier(SolvedSurfaceGeometry::Cone(cone))
                    if geometry::is_elliptical_cone(cone))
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
        self.losses.extend(told(
            StepLossCode::OpenEdgeUnsplit,
            "open edge(s)",
            "whose ends coincide within the linear tolerance were each written as one EDGE_CURVE: no \
             point of the curve strictly between the ends was found to split it at, so a reader \
             may take the edge as closed",
            &self.unsplit_open_edges,
        ));
        self.losses.extend(told(
            StepLossCode::FaceZeroAreaOmitted,
            "face(s)",
            "were omitted because each of their loops runs one seam edge out and back on one \
             parameter-space curve, so the face encloses no area; their topology remains in the IR",
            &self.tables.zero_area_faces,
        ));
        self.losses.extend(told(
            StepLossCode::UnknownSurfaceFaceOmitted,
            "face(s)",
            "rest on an unknown or STEP-unsupported surface and were omitted from the STEP shell (an \
             ADVANCED_FACE requires a surface); their topology remains in the IR",
            &self.unknown_surface_faces,
        ));
        self.unwritten_geometry_carriers.retain(|id| {
            !self.non_finite_carriers.contains(id)
                && !self.surface_refs.contains_key(id.as_str())
                && !self.consumed_surfaces.contains_key(id.as_str())
                && !self.curve_refs.contains_key(id.as_str())
                && !self.point_refs.contains_key(id.as_str())
        });
        self.carrier_loss_index = self.losses.len();
        self.losses.extend(told(
            StepLossCode::PcurveCarrierUnwritable,
            "coedge pcurve carrier(s)",
            "use geometry or surface references that were not writable",
            &self.unwritten_pcurve_carriers,
        ));
        self.losses.extend(told(
            StepLossCode::AssemblyOccurrenceOmittedNoParentProduct,
            "assembly occurrence(s)",
            "were omitted because their parent has no local product definition",
            &self.missing_parent_products,
        ));
        self.losses.extend(told(
            StepLossCode::RegionNoShellList,
            "region(s)",
            "have no shell list and were not written to STEP",
            &self.empty_regions,
        ));
        self.losses.extend(told(
            StepLossCode::WireRegionNoConnectedEdgeSet,
            "wire region(s)",
            "had no writable connected edge set and were not written as wireframes",
            &self.empty_wire_regions,
        ));
        self.losses.extend(told(
            StepLossCode::WireRegionMissingShell,
            "wire region/shell relation(s)",
            "referenced missing shell records",
            self.missing_wire_shells.iter().map(pair),
        ));
        self.losses.extend(told(
            StepLossCode::HiddenBodyOmitted,
            "hidden body/bodies",
            "had no emitted STEP item and were omitted from INVISIBILITY",
            &self.hidden_bodies_without_items,
        ));
        self.losses.extend(told(
            StepLossCode::HiddenPresentationLayerOmitted,
            "hidden presentation layer(s)",
            "had no emitted STEP assignment and were omitted from INVISIBILITY",
            &self.hidden_presentation_layers_without_items,
        ));
        self.losses.extend(told(
            StepLossCode::AppearanceBindingMissingAsset,
            "appearance binding(s)",
            "reference missing appearance assets and were not written",
            self.dangling_appearance_bindings.iter().map(pair),
        ));
        self.losses.extend(told(
            StepLossCode::AppearanceBindingNoBaseColor,
            "appearance binding(s)",
            "reference appearances without a base color and were not written",
            self.colorless_appearance_bindings.iter().map(pair),
        ));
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
                    listed(&subds),
                    cadmpeg_ir::codec::write::cage_bodies_clause(&self.cage_bodies)
                ),
            );
        }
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
        let features = self.ir.design.features.len() - joints;
        if features > 0 {
            self.loss(
                StepLossCode::ParametricDesignRecordsOmitted,
                format!("{features} design feature(s) were not represented in STEP"),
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
        let titled = self
            .ir
            .model
            .product_definitions
            .iter()
            .filter(|product| product.title.is_some())
            .map(|product| &product.id);
        self.losses.extend(told(
            StepLossCode::ProductTitleOmitted,
            "product title(s)",
            "stated apart from the name were not represented in STEP",
            titled,
        ));
        let non_step = |source: Option<&cadmpeg_ir::SourceObjectAssociation>| {
            source.is_some_and(|source| source.format != cadmpeg_ir::codec_id!("step"))
        };
        let source_object_count = self
            .ir
            .geometry
            .surfaces
            .iter()
            .filter(|surface| non_step(surface.source_object.as_ref()))
            .count()
            + self
                .ir
                .geometry
                .curves
                .iter()
                .filter(|curve| non_step(curve.source_object.as_ref()))
                .count()
            + self
                .ir
                .geometry
                .subds
                .iter()
                .filter(|subd| non_step(subd.source_object.as_ref()))
                .count()
            + self
                .ir
                .model
                .tessellations
                .iter()
                .filter(|tessellation| non_step(tessellation.source_object.as_ref()))
                .count()
            + self
                .ir
                .geometry
                .points
                .iter()
                .filter(|point| non_step(point.source_object.as_ref()))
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
        let conflicts = std::mem::take(&mut self.appearance_binding_target_conflicts);
        for ((target_kind, target_id), bindings) in &conflicts {
            self.loss(
                StepLossCode::AppearanceBindingTargetConflict,
                format!(
                    "appearance binding(s) {} state another style than {target_kind} '{target_id}' shows and were not written",
                    listed(bindings)
                ),
            );
        }
        let instance_bindings = std::mem::take(&mut self.instance_appearance_bindings);
        if !instance_bindings.is_empty() {
            self.loss(
                StepLossCode::AppearanceBindingInstanceOmitted,
                format!(
                    "appearance binding(s) {} hold in one placed instance or one state only and were not written",
                    listed(&instance_bindings)
                ),
            );
        }
        let reported: BTreeSet<&AppearanceBindingId> = conflicts
            .values()
            .flatten()
            .chain(&instance_bindings)
            .collect();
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
                    || !appearance.textures.is_empty()
                    || appearance.library_id.is_some()
                    || !appearance.properties.is_empty()
                    || alpha_unwritable
                    || bindings.is_empty()
                    || bindings.iter().any(|binding| {
                        !self.written_appearance_bindings.contains(&binding.id)
                            && !reported.contains(&binding.id)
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
        let mut lossy_binding_ids: Vec<&str> = self
            .ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| !binding.channels.is_empty() || binding.precedence.is_some())
            .map(|binding| binding.id.as_str())
            .collect();
        if !lossy_binding_ids.is_empty() {
            lossy_binding_ids.sort_unstable();
            self.loss(
                StepLossCode::AppearanceBindingMetadataReduced,
                format!(
                    "{} appearance binding(s) carry source object, channel, or precedence metadata not represented in STEP: {}",
                    lossy_binding_ids.len(),
                    listed(&lossy_binding_ids)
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
            let reduced = listed(reduced_surfaces.iter().chain(&reduced_curves));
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

    fn drop_non_finite(&mut self) {
        let dropped = self.emitter.drop_non_finite();
        let carriers = std::mem::take(&mut self.non_finite_carriers);
        self.losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "STEP",
                "leaves out the geometry carriers that need a non-finite real, which Part 21 \
             cannot state",
                carriers,
            ),
        );
        self.losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "STEP",
                "writes no construction for the procedural geometry that needs a non-finite real, \
             which Part 21 cannot state",
                self.non_finite_constructions.iter().cloned(),
            ),
        );
        let (owned, unowned): (Vec<_>, Vec<_>) = dropped
            .iter()
            .partition(|instance| instance.record.is_some());
        self.losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "STEP",
                "leaves out the records whose instances hold or need a non-finite real, which \
             Part 21 cannot state",
                owned
                    .iter()
                    .filter_map(|instance| instance.record.as_deref())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(str::to_owned),
            ),
        );
        self.losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "STEP",
                "leaves out the instances of the file's own structure that hold or need a \
             non-finite real, which Part 21 cannot state",
                unowned
                    .iter()
                    .map(|instance| format!("#{} {}", instance.name.0, instance.tally)),
            ),
        );
    }

    fn finish(self) -> (StepWriteOutcome, Emitter) {
        let outcome = StepWriteOutcome {
            census: cadmpeg_ir::report::export::EntityCensus {
                counts: cadmpeg_ir::CensusKey::count_map(self.emitter.counts()),
                ..cadmpeg_ir::report::export::EntityCensus::new(
                    cadmpeg_ir::report::export::CensusBasis::TargetRecords,
                )
            },
            losses: self.losses,
            notes: Vec::new(),
        };
        (outcome, self.emitter)
    }
}

fn is_neutral_extrusion(payload: &ExtrusionSurfaceConstruction) -> bool {
    payload.parameter_interval().is_none()
        && payload.native_position().is_none()
        && payload.revision_form().is_none()
}

fn will_emit_procedural_surface<'ir>(
    index: &ModelIndex<'ir>,
    solved: Option<&SolvedSurfaceGeometry>,
    definition: &ProceduralSurfaceDefinition,
    source: Option<&'ir ProceduralSurface>,
    procedural_surfaces: &FastMap<&str, &ProceduralSurface>,
    supports_operator_3d: bool,
) -> bool {
    states_construction(
        solved,
        definition,
        procedural_surfaces,
        supports_operator_3d,
    ) || (matches!(definition, ProceduralSurfaceDefinition::Extrusion(_))
        && matches!(solved, None | Some(SolvedSurfaceGeometry::Unknown { .. }))
        && source
            .is_some_and(|source| approximation::linear_sweep_directrix(index, source).is_some()))
}

fn states_construction(
    solved: Option<&SolvedSurfaceGeometry>,
    definition: &ProceduralSurfaceDefinition,
    procedural_surfaces: &FastMap<&str, &ProceduralSurface>,
    supports_operator_3d: bool,
) -> bool {
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(_)
        | ProceduralSurfaceDefinition::AxisRevolution(_)
        | ProceduralSurfaceDefinition::ParallelOffset(_)
        | ProceduralSurfaceDefinition::Subset(_) => true,
        ProceduralSurfaceDefinition::Extrusion(payload) => is_neutral_extrusion(payload),
        ProceduralSurfaceDefinition::Offset(payload) => {
            payload.asm().is_none()
                && (payload.linear_support_extension() != Some(true)
                    || offsets_a_linear_sweep(payload.support().as_str(), procedural_surfaces))
        }
        ProceduralSurfaceDefinition::Replica { transform, .. } => {
            supports_operator_3d && geometry::states_similarity(transform)
        }
        ProceduralSurfaceDefinition::DegenerateTorus { .. } => {
            matches!(solved, Some(SolvedSurfaceGeometry::Torus(_)))
        }
        _ => false,
    }
}

fn offsets_a_linear_sweep(
    surface: &str,
    procedural_surfaces: &FastMap<&str, &ProceduralSurface>,
) -> bool {
    let Ok(base) = walk_offset_lineage(surface, MAX_OFFSET_DEPTH + 1, |surface| {
        let found = procedural_surfaces.get(surface).copied();
        Ok::<_, Infallible>(match found.map(ProceduralSurface::definition) {
            Some(ProceduralSurfaceDefinition::Offset(offset)) => OffsetStep::Offset {
                support: offset.support().as_str(),
                distance: offset.distance().get(),
            },
            Some(ProceduralSurfaceDefinition::LinearSweep(_)) => OffsetStep::Base(()),
            _ => OffsetStep::Stop,
        })
    });
    base.is_some()
}

fn will_emit_procedural_curve(
    definition: &ProceduralCurveDefinition,
    supports_operator_3d: bool,
) -> bool {
    match definition {
        ProceduralCurveDefinition::Subset(_) | ProceduralCurveDefinition::SpatialOffset(_) => true,
        ProceduralCurveDefinition::Replica { transform, .. } => {
            supports_operator_3d && geometry::states_similarity(transform)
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

#[derive(Clone)]
struct SeamRing<'a> {
    pole: &'a VertexId,
    curves: Vec<&'a str>,
    other_points: Vec<&'a str>,
}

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

fn single_vertex(edge: &Edge) -> Option<&cadmpeg_ir::ids::VertexId> {
    edge.ends
        .as_ref()
        .filter(|ends| ends.start == ends.end)
        .map(|ends| &ends.start)
}
