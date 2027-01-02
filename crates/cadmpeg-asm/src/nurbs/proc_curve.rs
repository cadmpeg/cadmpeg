// SPDX-License-Identifier: Apache-2.0
//! Procedural curve embedded types, decoders, resolving-ref walkers, and the token positions of the fields that an edit writes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::analytic;
use crate::nurbs::core::{
    curve_block, owned_curve_cache_resolving_refs, owned_surface_cache_resolving_refs,
    solved_curve_and_next,
};
use crate::nurbs::pcurve::pcurve_block_with_end;
use crate::nurbs::proc_surface::{
    ellipse_over, law_formula, nullable_embedded_pcurve, DecodedProceduralSurface,
    DecodedProceduralSurfaceDefinition, EmbeddedLawFormula,
};
use crate::nurbs::reader::{normalized, Nullable};
use crate::nurbs::support_chart::SupportChart;
use crate::nurbs::toks::{self, Cur, SubtypeTable};
use crate::sab::Token;
use crate::units::{millimetres, LEN_TO_MM};
use cadmpeg_ir::geometry::helix::HelixSurfaceConstruction;
use cadmpeg_ir::geometry::isoline::Isoline;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, SurfaceParameterAxis};
use cadmpeg_ir::geometry::procedural_curves::IntersectionAsm;
use cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm;
use cadmpeg_ir::geometry::{
    pcurve::PcurveNurbs, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveI64};
use std::ops::Range;

const EPS_PARAMETER_AGREEMENT: f64 = 1.0e-12;
const EPS_HELIX_RADIAL_PLANE_SINE: f64 = 1.0e-10;
/// The part of a turn by which the stored bounds of a conic can exceed one
/// turn through rounding.
const EPS_CONIC_TURN_RELATIVE: f64 = 1.0e-9;

/// Source curve and tail fields decoded from an `offset_int_cur` construction.
pub type VectorOffsetDefinition = (
    NurbsCurve,
    [f64; 2],
    Vector3,
    cadmpeg_ir::geometry::procedural_curves::VectorOffsetRoles,
);

/// Parent curve and retained range decoded from a `subset_int_cur` construction.
pub type SubsetDefinition = (NurbsCurve, [f64; 2]);

/// Parameter arrays and child curves decoded from a `comp_int_cur` construction.
#[derive(Clone)]
pub struct CompoundDefinition {
    /// Leading native parameter array.
    pub parameters: Vec<f64>,
    /// Ordered child curves and their construction scalars.
    pub components: Vec<cadmpeg_ir::geometry::procedural_curves::CompoundComponent<NurbsCurve>>,
}

/// Embedded freeform support carriers and tail fields of an `off_int_cur`.
#[derive(Clone)]
pub struct EmbeddedTwoSidedOffset {
    /// Two ordered embedded support surfaces.
    pub surfaces: [Option<SurfaceGeometry>; 2],
    /// Two ordered embedded NURBS parameter curves.
    pub pcurves: [Option<PcurveNurbs>; 2],
    /// Shared native parameter interval.
    pub parameter_range: [f64; 2],
    /// Three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
    /// The boolean serialized after the discontinuity arrays.
    pub discontinuity_flag: bool,
    /// Signed side offsets in document length units.
    pub offsets: [f64; 2],
}

/// Operand curves and base point of a cacheless `sumsur` support surface whose
/// chart matches its native pcurve.
#[derive(Clone)]
pub struct EmbeddedSumSupport {
    /// First operand curve in document units.
    pub first: CurveGeometry,
    /// Second operand curve in document units.
    pub second: CurveGeometry,
    /// Base point subtracted from the sum of the two curves.
    pub basepoint: Vector3,
    /// Optional revision-gated metadata when serialized with a revision header.
    pub revision_form: Option<cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm>,
}

/// Supports, spine, and radius offsets of a cacheless `rbblnsur` rolling-ball
/// blend support surface. Native pcurves use `(u = cross-section, v = spine)`
/// while the neutral `Blend` chart uses `(u = spine, v = cross-section)`, so
/// pcurves on this slot are transposed via [`SupportChart::Swapped`].
#[derive(Clone)]
pub struct EmbeddedBlendSupport {
    /// Ordered blend support surfaces.
    pub supports: [Option<SurfaceGeometry>; 2],
    /// Rolling-ball spine curve.
    pub spine: NurbsCurve,
    /// Signed radius offsets in millimetres.
    pub radius_offsets: [f64; 2],
    /// Cross-section shape.
    pub cross_section: cadmpeg_ir::geometry::blends::BlendCrossSection,
}

/// Cacheless revision-gated `cyl_spl_sur` extrusion support whose `(u, v)`
/// chart is settled directly against the directrix parameter and direction.
#[derive(Clone)]
pub struct EmbeddedExtrusionSupport {
    /// Directrix curve of the extrusion.
    pub directrix: NurbsCurve,
    /// Parameter interval on the extrusion axis.
    pub parameter_interval: [f64; 2],
    /// Extrusion direction vector in document units.
    pub direction: Vector3,
    /// Native stored position in document units.
    pub native_position: Point3,
    /// Revision-gated metadata carrying the directrix reversal flag.
    pub revision_form: cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm,
}

/// Native support presence and its optional standalone geometry cache.
#[derive(Clone)]
pub enum SupportSlot {
    /// The native slot has no support.
    Absent,
    /// A valid native support has no standalone geometry cache.
    DeclaredOnly,
    /// The support has a standalone geometry cache.
    Surface(SurfaceGeometry),
    /// A cacheless helix surface whose chart is settled. Its `u` is the arc
    /// length of a line profile or the angle of a circle profile, and its `v`
    /// is the path angle, as its pcurves store them.
    Helix(Box<HelixSurfaceConstruction>),
    /// A cacheless sum surface whose `(u, v)` parameterization matches its
    /// native pcurve directly.
    Sum(Box<EmbeddedSumSupport>),
    /// A cacheless rolling-ball blend surface whose native `(u, v)` pcurve
    /// coordinates are transposed into neutral `(spine, cross-section)` order.
    Blend(Box<EmbeddedBlendSupport>),
    /// A cacheless revision-gated extrusion surface whose `(u, v)` chart
    /// matches the directrix parameter (with optional reversal) and extrusion
    /// distance directly.
    Extrusion(Box<EmbeddedExtrusionSupport>),
}

impl SupportSlot {
    pub(crate) fn into_surface(self) -> Option<SurfaceGeometry> {
        match self {
            Self::Surface(surface) => Some(surface),
            Self::Absent
            | Self::DeclaredOnly
            | Self::Helix(_)
            | Self::Sum(_)
            | Self::Blend(_)
            | Self::Extrusion(_) => None,
        }
    }
}

/// Embedded support carriers and shared fields of an `int_int_cur`.
#[derive(Clone)]
pub struct EmbeddedIntersection {
    /// Two ordered native support slots.
    pub surfaces: [SupportSlot; 2],
    /// Two ordered embedded NURBS parameter curves.
    pub pcurves: [Option<PcurveNurbs>; 2],
    /// Shared native parameter interval.
    pub parameter_range: [f64; 2],
    /// Three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
}

/// A surface-curve context selected by its native layout.
#[derive(Clone)]
pub enum EmbeddedSurfaceCurveLayout<F> {
    /// The explicit context-first fields.
    ContextFirst(EmbeddedIntersection),
    /// The cache-first source fields and family flags.
    CacheFirst {
        /// The cache-first context.
        context: CacheFirstCurveContext,
        /// The family flags.
        flags: F,
    },
}

impl<F> EmbeddedSurfaceCurveLayout<F> {
    fn selected_pcurve(&self, slot: usize) -> Option<&PcurveNurbs> {
        let (surfaces, pcurves) = match self {
            Self::ContextFirst(context) => (&context.surfaces, &context.pcurves),
            Self::CacheFirst { context, .. } => (&context.surfaces, &context.pcurves),
        };
        selected_support_pcurve(surfaces, pcurves, slot)
    }

    fn try_map_flags<G>(
        self,
        map: impl FnOnce(F) -> Option<G>,
    ) -> Option<EmbeddedSurfaceCurveLayout<G>> {
        Some(match self {
            Self::ContextFirst(context) => EmbeddedSurfaceCurveLayout::ContextFirst(context),
            Self::CacheFirst { context, flags } => EmbeddedSurfaceCurveLayout::CacheFirst {
                context,
                flags: map(flags)?,
            },
        })
    }
}

/// The family-selected surface curve construction.
#[derive(Clone)]
pub enum EmbeddedSurfaceCurve {
    /// The blend family.
    Blend(EmbeddedSurfaceCurveLayout<bool>),
    /// The surface-constrained family.
    SurfaceConstrained(EmbeddedSurfaceCurveLayout<bool>),
    /// The parametric family.
    Parametric(
        EmbeddedSurfaceCurveLayout<
            cadmpeg_ir::geometry::surface_curves::ParametricSurfaceCurveFlags,
        >,
    ),
    /// The skin family.
    Skin(EmbeddedSurfaceCurveLayout<bool>),
}

impl EmbeddedSurfaceCurve {
    fn selected_pcurve(&self, slot: usize) -> Option<&PcurveNurbs> {
        match self {
            Self::Blend(layout) | Self::SurfaceConstrained(layout) | Self::Skin(layout) => {
                layout.selected_pcurve(slot)
            }
            Self::Parametric(layout) => layout.selected_pcurve(slot),
        }
    }
}

struct SupportPair<S, P> {
    surfaces: [S; 2],
    pcurves: [P; 2],
}

fn required_support_pair(cur: &mut Cur<'_>) -> Option<SupportPair<SurfaceGeometry, PcurveNurbs>> {
    let first = embedded_support(cur)?;
    let second = embedded_support(cur)?;
    Some(SupportPair {
        pcurves: [
            take_support_pcurve(cur, Some(first.chart))?.value()?,
            take_support_pcurve(cur, Some(second.chart))?.value()?,
        ],
        surfaces: [first.surface, second.surface],
    })
}

/// Three ordered support carriers and selector of an `sss_int_cur`.
#[derive(Clone)]
pub struct EmbeddedThreeSurfaceIntersection {
    /// Three ordered embedded support surfaces.
    pub surfaces: [SurfaceGeometry; 3],
    /// Three ordered embedded NURBS parameter curves.
    pub pcurves: [PcurveNurbs; 3],
    /// Shared native parameter interval.
    pub parameter_range: [f64; 2],
    /// Three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
    /// The integer selector serialized after the discontinuity arrays.
    pub selector: i64,
}

/// Embedded support context, source curve, and tail of a `proj_int_cur`.
#[derive(Clone)]
pub struct EmbeddedProjection {
    /// Two ordered embedded support surfaces.
    pub surfaces: [SurfaceGeometry; 2],
    /// Two ordered embedded NURBS parameter curves.
    pub pcurves: [PcurveNurbs; 2],
    /// Shared native parameter interval.
    pub parameter_range: [f64; 2],
    /// Three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
    /// The boolean serialized after the discontinuity arrays.
    pub discontinuity_flag: bool,
    /// The embedded projected source curve.
    pub source: NurbsCurve,
    /// Neutral tail fields decoded after the source curve.
    pub tail: cadmpeg_ir::geometry::surface_curves::ProjectionTail,
}

/// Shared context and tail fields of a silhouette intcurve.
#[derive(Clone)]
pub struct EmbeddedSilhouette {
    /// Two ordered support surfaces.
    pub surfaces: [SurfaceGeometry; 2],
    /// Two ordered parameter curves.
    pub pcurves: [PcurveNurbs; 2],
    /// The shared parameter interval.
    pub parameter_range: [f64; 2],
    /// The three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
    /// The silhouette family the subtype name selects.
    pub silhouette: cadmpeg_ir::geometry::surface_curves::SilhouetteKind,
    /// The embedded surface the silhouette is cast on.
    pub cast_surface: SurfaceGeometry,
    /// The projection direction of the silhouette light.
    pub light_direction: cadmpeg_ir::scalar::UnitVector3,
}

/// Shared context and tail fields of an `off_surf_int_cur`.
#[derive(Clone)]
pub struct EmbeddedSurfaceOffset {
    /// The native field layout.
    pub layout: EmbeddedSurfaceOffsetLayout,
    /// U parameter interval of the base surface.
    pub base_u_range: [f64; 2],
    /// V parameter interval of the base surface.
    pub base_v_range: [f64; 2],
    /// The embedded base curve the offset follows.
    pub base: NurbsCurve,
    /// Native parameter interval of the base curve.
    pub base_range: [f64; 2],
    /// Signed offset distance in document length units.
    pub distance: f64,
    /// The shift value serialized after the distance.
    pub shift: f64,
    /// The scale value serialized after the shift.
    pub scale: f64,
}

/// The mutually exclusive surface-offset curve layouts.
#[derive(Clone)]
pub enum EmbeddedSurfaceOffsetLayout {
    /// The support context precedes the cache.
    ContextFirst {
        /// The explicit support context.
        context: Box<EmbeddedIntersection>,
        /// The flag after the discontinuity arrays.
        discontinuity_flag: bool,
    },
    /// The solved cache precedes the support context.
    CacheFirst {
        /// The cache-first source context.
        context: Box<CacheFirstCurveContext>,
        /// The base curve endpoint bounds.
        base_endpoints: [Option<f64>; 2],
    },
}

/// One context-first spring support slot.
#[derive(Clone)]
pub enum EmbeddedSpringSupport {
    /// Embedded support surface.
    Surface(SurfaceGeometry),
    /// U/V ranges stored in place of a null support.
    Ranges([[f64; 2]; 2]),
}

/// First context-first spring pcurve slot.
#[derive(Clone)]
pub enum EmbeddedSpringPcurve {
    /// Embedded pcurve.
    Pcurve(PcurveNurbs),
    /// Parameter range stored in place of a null pcurve.
    Range([f64; 2]),
}

/// Structurally selected spring layout.
#[derive(Clone)]
pub enum EmbeddedSpringLayout {
    /// Context-first form with inline replacement ranges.
    ContextFirst {
        /// Ordered support slots.
        supports: Box<[EmbeddedSpringSupport; 2]>,
        /// First pcurve slot.
        first_pcurve: Box<EmbeddedSpringPcurve>,
        /// Nullable second pcurve slot.
        second_pcurve: Option<PcurveNurbs>,
        /// Shared parameter interval.
        parameter_range: [f64; 2],
        /// Three discontinuity arrays.
        discontinuities: [Vec<f64>; 3],
        /// Boolean following the discontinuity arrays.
        discontinuity_flag: bool,
    },
    /// Cache-first form with no inline replacement ranges.
    CacheFirst {
        /// Shared embedded support context.
        context: Box<CacheFirstCurveContext>,
    },
}

/// Spring construction and direction enum.
#[derive(Clone)]
pub struct EmbeddedSpring {
    /// Context-first or cache-first payload.
    pub layout: EmbeddedSpringLayout,
    /// The direction enum serialized at the construction tail.
    pub direction: i64,
}

/// Embedded support context and recursive formulas of a `law_int_cur`.
#[derive(Clone)]
pub struct EmbeddedLawCurve {
    /// The ordered support slots.
    pub surfaces: [SupportSlot; 2],
    /// The ordered parameter curves.
    pub pcurves: [Option<PcurveNurbs>; 2],
    /// The three discontinuity arrays.
    pub discontinuities: [Vec<f64>; 3],
    /// The source parameter range and serializer layout.
    pub layout: EmbeddedLawCurveLayout,
    /// The extension enum serialized before the primary formula.
    pub extension: i64,
    /// The law formula that drives the curve.
    pub primary: EmbeddedLawFormula,
    /// Additional law formulas serialized after the primary.
    pub additional: Vec<EmbeddedLawFormula>,
}

/// The legacy and version-stamped law curve layouts.
#[derive(Clone)]
pub enum EmbeddedLawCurveLayout {
    /// The explicit legacy parameter interval.
    Legacy([f64; 2]),
    /// The version fields and optional source bounds.
    Version {
        /// The serializer version stamp.
        stamp: i64,
        /// The enum after the stamp.
        post_enum: i64,
        /// The optional parameter bounds.
        parameter_range: [Option<f64>; 2],
    },
}

/// Mode-discriminated payload of a `defm_int_cur` construction.
#[derive(Clone)]
pub enum EmbeddedDeformableData {
    /// The vector-field payload: four frame vectors and a parameter-pair list.
    VectorField {
        /// Four ordered frame vectors.
        vectors: [Vector3; 4],
        /// Counted list of parameter pairs.
        parameter_pairs: Vec<[f64; 2]>,
    },
    /// The mode-3 payload: leading frame, trailing frame, and scalar tail.
    Mode3 {
        /// Four ordered leading frame vectors.
        leading_vectors: [Vector3; 4],
        /// The parameter serialized after the leading vectors.
        leading_parameter: f64,
        /// Three booleans serialized after the leading parameter.
        leading_flags: [bool; 3],
        /// The point that anchors the trailing frame.
        trailing_point: Point3,
        /// Two ordered trailing frame vectors.
        trailing_vectors: [Vector3; 2],
        /// The parameter serialized after the trailing vectors.
        frame_parameter: f64,
        /// Two booleans serialized after the frame parameter.
        frame_flags: [bool; 2],
        /// Three scalar parameters of the tail.
        parameters: [f64; 3],
        /// Five booleans serialized after the tail parameters.
        trailing_flags: [bool; 5],
        /// The parameter serialized after the trailing flags.
        trailing_parameter: f64,
        /// The integer serialized at the payload end.
        trailing_value: i64,
    },
}

/// Embedded bend curve and discriminator payload of a `defm_int_cur`.
#[derive(Clone)]
pub struct EmbeddedDeformable {
    /// The cache-first source context.
    pub context: Box<CacheFirstCurveContext>,
    /// The source the deformation bends.
    pub source: EmbeddedDeformableSource,
    /// Optional parameter bounds of the source; `None` marks an unbounded end.
    pub source_parameter_range: [Option<f64>; 2],
    /// The mode-discriminated payload.
    pub data: EmbeddedDeformableData,
}

/// The source a `defm_int_cur` deformation bends.
#[derive(Clone)]
pub enum EmbeddedDeformableSource {
    /// An embedded source curve.
    Curve(NurbsCurve),
    /// A flag and index referencing a curve serialized elsewhere in the stream.
    NativeReference {
        /// The boolean serialized before the index.
        flag: bool,
        /// The native reference index.
        index: i64,
    },
}

/// Native helix construction without an approximation cache.
#[derive(Clone)]
pub struct HelixDefinition {
    /// Native angular interval.
    pub angle_range: [f64; 2],
    /// Helix center in document length units.
    pub center: Point3,
    /// Major radial vector.
    pub major: Vector3,
    /// Minor radial vector.
    pub minor: Vector3,
    /// Pitch vector.
    pub pitch: Vector3,
    /// Apex factor.
    pub apex_factor: f64,
    /// Axis direction.
    pub axis: Vector3,
}

impl HelixDefinition {
    /// Whether the record stores the zero vector as its axis.
    #[must_use]
    pub fn stores_zero_axis(&self) -> bool {
        self.axis == Vector3::new(0.0, 0.0, 0.0)
    }

    fn stated_axis(&self) -> Vector3 {
        if !self.stores_zero_axis() {
            return self.axis;
        }
        helix_radial_plane_normal(self.major, self.minor).unwrap_or(self.axis)
    }

    pub(crate) fn into_definition(
        self,
    ) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, &'static str>
    {
        let axis = self.stated_axis();
        Ok(
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(
                cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                    self.angle_range,
                    cadmpeg_ir::geometry::helix::HelixFrame {
                        center: self.center,
                        major: self.major,
                        minor: self.minor,
                        pitch: self.pitch,
                        axis,
                    },
                    self.apex_factor,
                    None,
                )?,
            ),
        )
    }
}

pub(crate) fn helix_radial_plane_normal(major: Vector3, minor: Vector3) -> Option<Vector3> {
    let normal = major.unit()?.cross(minor.unit()?);
    if normal.norm() > EPS_HELIX_RADIAL_PLANE_SINE {
        normal.unit()
    } else {
        None
    }
}

/// The single construction selected by a procedural curve's native subtype.
#[derive(Clone)]
pub enum ProceduralCurveConstruction {
    /// An exact curve cache.
    Exact,
    /// Native helix parameters.
    Helix(HelixDefinition),
    /// Source curve and vector-offset fields.
    VectorOffset(VectorOffsetDefinition),
    /// Source curve and bounded subset interval.
    Subset(SubsetDefinition),
    /// Ordered child curves and their parameter arrays.
    Compound(CompoundDefinition),
    /// Two-sided offset support context.
    TwoSidedOffset(EmbeddedTwoSidedOffset),
    /// Intersection support context and discontinuity flag.
    Intersection(EmbeddedIntersection, Option<IntersectionAsm>),
    /// Three ordered surface-intersection supports.
    ThreeSurface(EmbeddedThreeSurfaceIntersection),
    /// A surface-constrained curve family.
    SurfaceCurve(EmbeddedSurfaceCurve),
    /// Silhouette support and projection fields.
    Silhouette(EmbeddedSilhouette),
    /// Support context and surface-offset fields.
    SurfaceOffset(EmbeddedSurfaceOffset),
    /// Spring support context and direction.
    Spring(EmbeddedSpring),
    /// Deformation source and fields.
    Deformable(EmbeddedDeformable),
    /// Projection support and source.
    Projection(EmbeddedProjection),
    /// Support context and recursive law formulas.
    Law(EmbeddedLawCurve),
    /// A retained native construction with no decoded payload.
    Unknown(String),
}

/// A procedural curve cache and its selected native construction.
#[derive(Clone)]
pub struct DecodedProceduralCurve {
    /// The cached B-spline curve in document length units.
    pub curve: NurbsCurve,
    /// The layout-specific construction fields.
    pub construction: ProceduralCurveConstruction,
    /// The cached block's fit tolerance, when present.
    pub cache_fit_tolerance: Option<f64>,
}

/// Decode a procedural 3D curve cache while following subtype-table references.
pub fn procedural_curve_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<DecodedProceduralCurve, cadmpeg_core::CodecError>> {
    toks::first_through_refs(
        (toks, table),
        || ctx.enter_nested("resolve ASM procedural curve reference"),
        |toks| {
            Ok(solved_procedural_curve(ctx, toks, table)
                .transpose()?
                .into())
        },
    )
}

/// Resolve the signed pcurve slot carried by an `intcurve` reference.
///
/// A typed construction owns its pcurves alongside the corresponding support
/// surfaces. A plain generated `intcurve` has one direct UV block, which is
/// the second slot in the ref-form grammar. The selector's sign is handled by
/// the owning PCURVE decoder because it composes with the intcurve sense bit.
///
/// Returns whether the pcurve remains in the standalone face surface's
/// native parameter chart.
pub fn pcurve_for_selector_with_chart(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    selector: i64,
    table: &SubtypeTable,
) -> Option<Result<(PcurveNurbs, bool), cadmpeg_core::CodecError>> {
    pcurve_for_selector_with_construction(ctx, toks, selector, table, &|| {
        procedural_curve_resolving_refs(ctx, toks, table)
    })
}

pub(crate) fn pcurve_for_selector_with_construction(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    selector: i64,
    table: &SubtypeTable,
    construction: &DecodeConstruction<'_>,
) -> Option<Result<(PcurveNurbs, bool), cadmpeg_core::CodecError>> {
    let slot = match selector {
        1 | -1 => 0,
        2 | -2 => 1,
        _ => return None,
    };
    pcurve_for_selector_recursive(
        ctx,
        toks,
        slot,
        table,
        construction,
        &mut toks::SmallSeen::default(),
    )
}

type DecodeConstruction<'a> =
    dyn Fn() -> Option<Result<DecodedProceduralCurve, cadmpeg_core::CodecError>> + 'a;

fn pcurve_for_selector_recursive(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    slot: usize,
    table: &SubtypeTable,
    construction: &DecodeConstruction<'_>,
    seen: &mut toks::SmallSeen,
) -> Option<Result<(PcurveNurbs, bool), cadmpeg_core::CodecError>> {
    let _depth = propagate_resource!(ctx.enter_nested("resolve ASM pcurve reference"));
    if let Some(index) = direct_subtype_reference(toks) {
        if seen.insert(index) {
            if let Some(target) = table.span(index) {
                let target = target.tokens();
                if let Some(result) = pcurve_for_selector_recursive(
                    ctx,
                    target,
                    slot,
                    table,
                    &|| procedural_curve_resolving_refs(ctx, target, table),
                    seen,
                ) {
                    return Some(result);
                }
            }
        }
    }
    if let Some(stated) = par_int_cur_supports(ctx, toks, Some(table)) {
        if let (StatedCache::Summary(_), supports) = propagate_resource!(stated) {
            let on_spline = matches!(
                supports.surfaces.get(slot)?,
                SupportSlot::Surface(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)))
            );
            if let Some(pcurve) = supports
                .pcurves
                .into_iter()
                .nth(slot)?
                .filter(|_| on_spline)
            {
                return Some(Ok((pcurve, true)));
            }
        }
    }
    let decoded = propagate_resource!(construction().transpose());
    if let Some(pcurve) = decoded
        .as_ref()
        .and_then(|decoded| selected_pcurve(decoded, slot))
    {
        return Some(Ok((pcurve.clone(), false)));
    }
    let typed = match decoded.map(|decoded| decoded.construction) {
        Some(ProceduralCurveConstruction::Unknown(kind)) => kind != "intcurve",
        Some(_) => true,
        None => toks::owned_construction_subtype(toks).is_some(),
    };
    if !typed {
        return (slot == 1)
            .then(|| direct_pcurve_after_curve(toks))?
            .map(|pcurve| Ok((pcurve, true)));
    }
    let supports = propagate_resource!(declared_supports(ctx, toks, table)?);
    if matches!(supports.surfaces.get(slot)?, SupportSlot::Absent) {
        return None;
    }
    supports
        .pcurves
        .into_iter()
        .nth(slot)?
        .map(|pcurve| Ok((pcurve, false)))
}

/// The supports of a cache-first record whose construction is not decoded.
fn declared_supports(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<CacheFirstSupports, cadmpeg_core::CodecError>> {
    let (marker, _) = toks::find_owned_subtype_marker(
        toks,
        &[
            "int_int_cur",
            "surf_surf_int_cur",
            "surfintcur",
            "par_int_cur",
            "parcur",
            "surf_int_cur",
            "surfcur",
            "blend_int_cur",
            "bldcur",
            "proj_int_cur",
            "projcur",
            "off_int_cur",
            "offintcur",
            "exact_int_cur",
            "exactcur",
            "spring_int_cur",
            "blndsprngcur",
        ],
    )?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    stated_cache(&mut cur)?;
    stored_supports(&mut cur)?.resolve(ctx, table)
}

/// The definition that `toks` names in its one top-level subtype scope.
fn direct_subtype_reference(toks: &[Token]) -> Option<usize> {
    let mut position = 0;
    let mut alias = None;
    while let Some(token) = toks.get(position) {
        position = position.checked_add(match token {
            Token::SubtypeOpen => {
                let scope = toks::subtype_span(toks, position)?;
                if alias.replace(scope.alias()?).is_some() {
                    return None;
                }
                scope.tokens().len()
            }
            Token::SubtypeClose => return None,
            _ => 1,
        })?;
    }
    alias
}

fn selected_support_pcurve<'a>(
    surfaces: &[SupportSlot; 2],
    pcurves: &'a [Option<PcurveNurbs>; 2],
    slot: usize,
) -> Option<&'a PcurveNurbs> {
    match surfaces.get(slot)? {
        SupportSlot::Surface(_)
        | SupportSlot::Helix(_)
        | SupportSlot::Sum(_)
        | SupportSlot::Blend(_)
        | SupportSlot::Extrusion(_) => pcurves.get(slot)?.as_ref(),
        SupportSlot::Absent | SupportSlot::DeclaredOnly => None,
    }
}

fn selected_optional_pcurve<'a>(
    surfaces: &[Option<SurfaceGeometry>; 2],
    pcurves: &'a [Option<PcurveNurbs>; 2],
    slot: usize,
) -> Option<&'a PcurveNurbs> {
    surfaces.get(slot)?.as_ref()?;
    pcurves.get(slot)?.as_ref()
}

fn selected_pcurve(decoded: &DecodedProceduralCurve, slot: usize) -> Option<&PcurveNurbs> {
    match &decoded.construction {
        ProceduralCurveConstruction::TwoSidedOffset(context) => {
            selected_optional_pcurve(&context.surfaces, &context.pcurves, slot)
        }
        ProceduralCurveConstruction::Intersection(context, _) => {
            match context.surfaces.get(slot)? {
                SupportSlot::Absent => return None,
                SupportSlot::DeclaredOnly
                | SupportSlot::Surface(_)
                | SupportSlot::Helix(_)
                | SupportSlot::Sum(_)
                | SupportSlot::Blend(_)
                | SupportSlot::Extrusion(_) => {}
            }
            context.pcurves.get(slot)?.as_ref()
        }
        ProceduralCurveConstruction::ThreeSurface(context) => context.pcurves.get(slot),
        ProceduralCurveConstruction::SurfaceCurve(surface_curve) => {
            surface_curve.selected_pcurve(slot)
        }
        ProceduralCurveConstruction::Silhouette(context) => context.pcurves.get(slot),
        ProceduralCurveConstruction::SurfaceOffset(offset) => match &offset.layout {
            EmbeddedSurfaceOffsetLayout::ContextFirst { context, .. } => {
                selected_support_pcurve(&context.surfaces, &context.pcurves, slot)
            }
            EmbeddedSurfaceOffsetLayout::CacheFirst { context, .. } => {
                selected_support_pcurve(&context.surfaces, &context.pcurves, slot)
            }
        },
        ProceduralCurveConstruction::Spring(context) => match &context.layout {
            EmbeddedSpringLayout::CacheFirst { context, .. } => {
                selected_support_pcurve(&context.surfaces, &context.pcurves, slot)
            }
            EmbeddedSpringLayout::ContextFirst {
                supports,
                first_pcurve,
                second_pcurve,
                ..
            } => matches!(supports.get(slot), Some(EmbeddedSpringSupport::Surface(_)))
                .then(|| match slot {
                    0 => match first_pcurve.as_ref() {
                        EmbeddedSpringPcurve::Pcurve(pcurve) => Some(pcurve),
                        EmbeddedSpringPcurve::Range(_) => None,
                    },
                    1 => second_pcurve.as_ref(),
                    _ => None,
                })
                .flatten(),
        },
        ProceduralCurveConstruction::Deformable(embedded) => {
            selected_support_pcurve(&embedded.context.surfaces, &embedded.context.pcurves, slot)
        }
        ProceduralCurveConstruction::Projection(context) => context.pcurves.get(slot),
        ProceduralCurveConstruction::Law(context) => {
            selected_support_pcurve(&context.surfaces, &context.pcurves, slot)
        }
        ProceduralCurveConstruction::Exact
        | ProceduralCurveConstruction::Helix(_)
        | ProceduralCurveConstruction::VectorOffset(_)
        | ProceduralCurveConstruction::Subset(_)
        | ProceduralCurveConstruction::Compound(_)
        | ProceduralCurveConstruction::Unknown(_) => None,
    }
}

fn direct_pcurve_after_curve(toks: &[Token]) -> Option<PcurveNurbs> {
    let position = toks::first_owned_marker_balanced(toks)?;
    let (_, end) = curve_block(toks, position)?;
    pcurve_block_with_end(toks, end).map(|(pcurve, _)| pcurve)
}

/// Decode an exact procedural curve construction that has no solved cache.
pub fn cacheless_procedural_curve_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<HelixDefinition, cadmpeg_core::CodecError>> {
    toks::first_through_refs(
        (toks, table),
        || ctx.enter_nested("resolve ASM cacheless curve reference"),
        |toks| Ok(helix_definition(toks).map(|(helix, _)| helix).into()),
    )
}

fn solved_procedural_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<DecodedProceduralCurve, cadmpeg_core::CodecError>> {
    const B_VEC_OFFSET: u32 = 1 << 0;
    const B_SUBSET: u32 = 1 << 1;
    const B_COMPOUND: u32 = 1 << 2;
    const B_TWO_SIDED_OFF: u32 = 1 << 3;
    const B_INTERSECTION: u32 = 1 << 4;
    const B_THREE_SURF: u32 = 1 << 5;
    const B_SURF_CURVE: u32 = 1 << 6;
    const B_SILHOUETTE: u32 = 1 << 7;
    const B_SURF_OFFSET: u32 = 1 << 8;
    const B_SPRING: u32 = 1 << 9;
    const B_DEFORMABLE: u32 = 1 << 10;
    const B_PROJECTION: u32 = 1 << 11;
    const B_LAW: u32 = 1 << 12;
    const B_HELIX: u32 = 1 << 13;

    let owned = toks::OwnedDefs::collect(toks)?;
    let mut present = 0_u32;
    for def in owned.as_slice() {
        present |= match def.name {
            "offset_int_cur" | "offsetintcur" => B_VEC_OFFSET,
            "subset_int_cur" | "subsetintcur" => B_SUBSET,
            "comp_int_cur" => B_COMPOUND,
            "off_int_cur" | "offintcur" => B_TWO_SIDED_OFF,
            "int_int_cur" | "surf_surf_int_cur" | "surfintcur" => B_INTERSECTION,
            "sss_int_cur" => B_THREE_SURF,
            "blend_int_cur" | "bldcur" | "surf_int_cur" | "surfcur" | "par_int_cur" | "parcur"
            | "skin_int_cur" | "d5c2_cur" => B_SURF_CURVE,
            "silh_int_cur" | "para_silh_int_cur" | "parasil" | "taper_silh_int_cur" => B_SILHOUETTE,
            "off_surf_int_cur" | "offsurfintcur" => B_SURF_OFFSET,
            "spring_int_cur" | "blndsprngcur" => B_SPRING,
            "defm_int_cur" => B_DEFORMABLE,
            "proj_int_cur" | "projcur" => B_PROJECTION,
            "law_int_cur" | "lawintcur" => B_LAW,
            "helix_int_cur" => B_HELIX,
            _ => 0,
        };
    }
    let vector_offset = (present & B_VEC_OFFSET != 0)
        .then(|| vector_offset_definition(toks))
        .flatten()
        .map(|(definition, _)| definition);
    let subset = (present & B_SUBSET != 0)
        .then(|| subset_definition(toks))
        .flatten()
        .map(|(definition, _)| definition);
    let compound = (present & B_COMPOUND != 0)
        .then(|| compound_definition(toks))
        .flatten()
        .map(|(definition, _)| definition);
    let (curve, next) = solved_curve_and_next(toks, &owned)?;
    let cache_fit_tolerance = match next {
        Some(Token::Double(value)) => Some(*value * LEN_TO_MM),
        _ => None,
    };
    let construction = vector_offset
        .map(ProceduralCurveConstruction::VectorOffset)
        .map(Ok)
        .or_else(|| subset.map(ProceduralCurveConstruction::Subset).map(Ok))
        .or_else(|| {
            (present & B_TWO_SIDED_OFF != 0)
                .then(|| {
                    embedded_two_sided_offset(toks).map(|(construction, _)| {
                        Ok(ProceduralCurveConstruction::TwoSidedOffset(construction))
                    })
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_INTERSECTION != 0)
                .then(|| {
                    embedded_intersection(ctx, toks, &curve, table).map(|result| {
                        result.map(|(context, asm)| {
                            ProceduralCurveConstruction::Intersection(context, asm)
                        })
                    })
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_THREE_SURF != 0)
                .then(|| {
                    embedded_three_surface_intersection(toks).map(|(construction, _)| {
                        Ok(ProceduralCurveConstruction::ThreeSurface(construction))
                    })
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_SURF_CURVE != 0)
                .then(|| {
                    embedded_surface_curve(ctx, toks, table)
                        .map(|result| result.map(ProceduralCurveConstruction::SurfaceCurve))
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_SILHOUETTE != 0)
                .then(|| {
                    embedded_silhouette(toks).map(|(construction, _)| {
                        Ok(ProceduralCurveConstruction::Silhouette(construction))
                    })
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_SURF_OFFSET != 0)
                .then(|| {
                    embedded_surface_offset(ctx, toks, table)
                        .map(|result| result.map(ProceduralCurveConstruction::SurfaceOffset))
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_SPRING != 0)
                .then(|| {
                    embedded_spring(ctx, toks, table)
                        .map(|result| result.map(ProceduralCurveConstruction::Spring))
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_DEFORMABLE != 0)
                .then(|| {
                    embedded_deformable(ctx, toks, table)
                        .map(|result| result.map(ProceduralCurveConstruction::Deformable))
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_PROJECTION != 0)
                .then(|| {
                    embedded_projection(toks).map(|(construction, _)| {
                        Ok(ProceduralCurveConstruction::Projection(construction))
                    })
                })
                .flatten()
        })
        .or_else(|| {
            (present & B_LAW != 0)
                .then(|| {
                    embedded_law_curve(ctx, toks)
                        .map(|result| result.map(ProceduralCurveConstruction::Law))
                })
                .flatten()
        })
        .or_else(|| compound.map(ProceduralCurveConstruction::Compound).map(Ok))
        .unwrap_or_else(|| {
            let native_kind = owned
                .construction_subtype()
                .unwrap_or_else(|| "intcurve".to_string());
            if native_kind == "exact_int_cur" {
                Ok(ProceduralCurveConstruction::Exact)
            } else {
                Ok((present & B_HELIX != 0)
                    .then(|| helix_definition(toks))
                    .flatten()
                    .map(|(helix, _)| ProceduralCurveConstruction::Helix(helix))
                    .unwrap_or(ProceduralCurveConstruction::Unknown(native_kind)))
            }
        });
    let construction = match construction {
        Ok(construction) => construction,
        Err(error) => return Some(Err(error)),
    };
    Some(Ok(DecodedProceduralCurve {
        curve,
        construction,
        cache_fit_tolerance,
    }))
}

fn embedded_deformable(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedDeformable, cadmpeg_core::CodecError>> {
    let (marker, _) = toks::find_owned_subtype_marker(toks, &["defm_int_cur"])?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let context = propagate_resource!(cache_first_curve_context(ctx, &mut cur, table)?);
    let (source, source_parameter_range) = take_bounded_base_curve(&mut cur)?;
    let unresolved = match &source {
        BaseCurve::Scope { scope, reversed } => match scope.interior() {
            [Token::Ident(name), Token::Long(index)] if name == "ref" => {
                Some(EmbeddedDeformableSource::NativeReference {
                    flag: *reversed,
                    index: *index,
                })
            }
            _ => None,
        },
        _ => None,
    };
    let source = source
        .nurbs(source_parameter_range, table)
        .map(EmbeddedDeformableSource::Curve)
        .or(unresolved)?;
    let mode = cur.take_long()?;
    let data = match mode {
        8 => {
            let mut vectors = [Vector3::new(0.0, 0.0, 0.0); 4];
            for vector in &mut vectors {
                let value = cur.take_vector3()?;
                *vector = Vector3::new(value[0], value[1], value[2]);
            }
            let count = cur.take_long()?;
            let count = usize::try_from(count).ok()?;
            let mut parameter_pairs = Vec::new();
            for _ in 0..count {
                parameter_pairs.push([cur.take_f64()?, cur.take_f64()?]);
            }
            EmbeddedDeformableData::VectorField {
                vectors,
                parameter_pairs,
            }
        }
        3 => {
            let crate::nurbs::proc_surface::DeformableMode3 {
                leading_vectors,
                leading_parameter,
                leading_flags,
                trailing_point,
                trailing_vectors,
                frame_parameter,
                frame_flags,
                parameters,
                trailing_flags,
                trailing_parameter,
                trailing_value,
            } = crate::nurbs::proc_surface::take_deformable_mode3(&mut cur)?;
            EmbeddedDeformableData::Mode3 {
                leading_vectors,
                leading_parameter,
                leading_flags,
                trailing_point,
                trailing_vectors,
                frame_parameter,
                frame_flags,
                parameters,
                trailing_flags,
                trailing_parameter,
                trailing_value,
            }
        }
        _ => return None,
    };
    matches!(toks.get(cur.pos()), Some(Token::SubtypeClose)).then_some(Ok(EmbeddedDeformable {
        context: Box::new(context),
        source,
        source_parameter_range,
        data,
    }))
}

/// Consume one version-form interval bound: a bare `false` unbounded sentinel
/// or a `true`-prefixed double. Any other encoding fails the strict match so
/// the record falls back to verbatim retention.
fn law_version_bound(cur: &mut Cur<'_>) -> Option<Nullable<f64>> {
    match cur.peek()? {
        Token::False => {
            cur.bump();
            Some(Nullable::Null)
        }
        Token::True => {
            cur.bump();
            cur.take_f64().map(Nullable::Value)
        }
        _ => None,
    }
}

fn embedded_law_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
) -> Option<Result<EmbeddedLawCurve, cadmpeg_core::CodecError>> {
    let marker = toks::find_owned_intcurve_subtype(toks, "law_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    // The stamped serializer form opens with an integer stamp and an enum
    // before the solved cache; the legacy form opens directly with the cache
    // marker.
    let stamp_start = cur.pos();
    let stamp = matches!(cur.peek(), Some(Token::Long(_)))
        .then(|| {
            let stamp = cur.take_long()?;
            let post_enum = cur.take_enum()?;
            Some((stamp, post_enum))
        })
        .flatten();
    if stamp.is_none() {
        cur.set_pos(stamp_start);
    }
    cur.take_curve_block()?;
    cur.take_f64()?;
    let SupportPair { surfaces, pcurves } = optional_supports(&mut cur)?;
    let layout = if let Some((stamp, post_enum)) = stamp {
        EmbeddedLawCurveLayout::Version {
            stamp,
            post_enum,
            parameter_range: [
                law_version_bound(&mut cur)?.value(),
                law_version_bound(&mut cur)?.value(),
            ],
        }
    } else {
        EmbeddedLawCurveLayout::Legacy(cur.take_range()?.0)
    };
    let discontinuities = cur.take_float_arrays()?;
    let extension = cur.take_long()?;
    let primary = propagate_resource!(law_formula(ctx, &mut cur)?);
    let count = cur.take_count()?;
    let mut additional = Vec::new();
    for _ in 0..count {
        additional.push(propagate_resource!(law_formula(ctx, &mut cur)?));
    }
    Some(Ok(EmbeddedLawCurve {
        surfaces: surfaces.map(|surface| surface.map_or(SupportSlot::Absent, SupportSlot::Surface)),
        pcurves,
        discontinuities,
        layout,
        extension,
        primary,
        additional,
    }))
}

fn embedded_spring(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSpring, cadmpeg_core::CodecError>> {
    let marker = toks::find_owned_intcurve_subtype(toks, "spring_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    if !cur.at_integer() {
        return context_first_spring(&mut cur).map(|(spring, _)| Ok(spring));
    }
    let (context, fields) = stored_context(&mut cur)?;
    let direction = cur.take_enum()?;
    Some(
        context
            .resolve(ctx, fields, table)?
            .map(|context| EmbeddedSpring {
                layout: EmbeddedSpringLayout::CacheFirst {
                    context: Box::new(context),
                },
                direction,
            }),
    )
}

pub(crate) struct SpringFields {
    pub(crate) context: ContextFields,
    pub(crate) direction: usize,
}

pub(crate) fn spring_fields(toks: &[Token]) -> Option<SpringFields> {
    let marker = toks::find_owned_intcurve_subtype(toks, "spring_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    if !cur.at_integer() {
        return context_first_spring(&mut cur).map(|(_, fields)| fields);
    }
    let (_, context) = stored_context(&mut cur)?;
    let direction = cur.pos();
    cur.take_enum()?;
    Some(SpringFields { context, direction })
}

struct SpringSupports {
    supports: [EmbeddedSpringSupport; 2],
    first_pcurve: EmbeddedSpringPcurve,
    second_pcurve: Option<PcurveNurbs>,
}

fn spring_supports(cur: &mut Cur<'_>) -> Option<SpringSupports> {
    let mut take_support = || {
        if cur.take_word("null_surface") {
            let ranges = [cur.take_range()?.0, cur.take_range()?.0];
            return Some((
                EmbeddedSpringSupport::Ranges(ranges),
                SupportChart::Canonical,
            ));
        }
        let EmbeddedSupport { surface, chart } = embedded_support(cur)?;
        Some((EmbeddedSpringSupport::Surface(surface), chart))
    };
    let [(first, first_chart), (second, second_chart)] = [take_support()?, take_support()?];
    let first_pcurve = match take_support_pcurve(cur, Some(first_chart))? {
        Nullable::Null => EmbeddedSpringPcurve::Range(cur.take_range()?.0),
        Nullable::Value(pcurve) => EmbeddedSpringPcurve::Pcurve(pcurve),
    };
    Some(SpringSupports {
        supports: [first, second],
        first_pcurve,
        second_pcurve: take_support_pcurve(cur, Some(second_chart))?.value(),
    })
}

fn context_first_spring(cur: &mut Cur<'_>) -> Option<(EmbeddedSpring, SpringFields)> {
    let SpringSupports {
        supports,
        first_pcurve,
        second_pcurve,
    } = spring_supports(cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        fields: context,
    } = context_tail(cur)?;
    let (discontinuity_flag, context) = context.take_flag(cur)?;
    let fields = SpringFields {
        context,
        direction: cur.pos(),
    };
    let direction = cur.take_enum()?;
    let spring = EmbeddedSpring {
        layout: EmbeddedSpringLayout::ContextFirst {
            supports: Box::new(supports),
            first_pcurve: Box::new(first_pcurve),
            second_pcurve,
            parameter_range,
            discontinuities,
            discontinuity_flag,
        },
        direction,
    };
    Some((spring, fields))
}

/// Token positions of the numbers that a support context states.
#[derive(Default)]
pub(crate) struct ContextFields {
    /// The interval ends. An unstated end is that of `solved_domain`.
    pub(crate) parameter_range: [Option<usize>; 2],
    pub(crate) solved_domain: Option<[f64; 2]>,
    pub(crate) discontinuities: [Range<usize>; 3],
    /// The boolean after the arrays, where the layout stores one.
    pub(crate) discontinuity_flag: Option<usize>,
    /// The cache-first fields around the context and the position of the
    /// extension integer.
    pub(crate) cache_first: Option<(CacheFirstCurveForm, usize)>,
}

impl ContextFields {
    fn take_flag(self, cur: &mut Cur<'_>) -> Option<(bool, Self)> {
        let discontinuity_flag = Some(cur.pos());
        let fields = Self {
            discontinuity_flag,
            ..self
        };
        Some((cur.take_bool()?, fields))
    }
}

struct ContextTail {
    parameter_range: [f64; 2],
    discontinuities: [Vec<f64>; 3],
    fields: ContextFields,
}

type DiscontinuityArrays = ([Vec<f64>; 3], [Range<usize>; 3]);

fn discontinuity_arrays(cur: &mut Cur<'_>) -> Option<DiscontinuityArrays> {
    let mut arrays = [const { Vec::new() }; 3];
    let mut fields = [const { 0..0 }; 3];
    for (values, fields) in arrays.iter_mut().zip(&mut fields) {
        *values = cur.take_float_array()?;
        *fields = cur.pos().checked_sub(values.len())?..cur.pos();
    }
    Some((arrays, fields))
}

fn context_tail(cur: &mut Cur<'_>) -> Option<ContextTail> {
    let (parameter_range, range_fields) = cur.take_range()?;
    let (discontinuities, array_fields) = discontinuity_arrays(cur)?;
    Some(ContextTail {
        parameter_range,
        discontinuities,
        fields: ContextFields {
            parameter_range: range_fields.map(Some),
            discontinuities: array_fields,
            ..ContextFields::default()
        },
    })
}

/// The stored fields of a construction operand curve, before its parameter
/// bounds select the solved shape.
pub(super) enum BaseCurve<'a> {
    Block(NurbsCurve),
    Scope {
        scope: toks::SubtypeScope<'a>,
        reversed: bool,
    },
    Line(StoredLine),
    Conic(StoredConic),
    Point([f64; 3]),
}

/// The line `origin + t * direction`, with the explicit parameter scale of the
/// record applied to `direction`.
pub(super) struct StoredLine {
    pub(super) origin: [f64; 3],
    pub(super) direction: [f64; 3],
}

impl StoredLine {
    pub(super) fn origin_and_direction_mm(&self) -> Option<(Vector3, Vector3)> {
        let origin = Vector3::new(
            self.origin[0] * LEN_TO_MM,
            self.origin[1] * LEN_TO_MM,
            self.origin[2] * LEN_TO_MM,
        );
        let direction = Vector3::new(
            self.direction[0] * LEN_TO_MM,
            self.direction[1] * LEN_TO_MM,
            self.direction[2] * LEN_TO_MM,
        );
        [
            origin.x,
            origin.y,
            origin.z,
            direction.x,
            direction.y,
            direction.z,
        ]
        .iter()
        .all(|v| v.is_finite())
        .then_some((origin, direction))
    }

    pub(super) fn over(&self, [low, high]: [f64; 2]) -> Option<NurbsCurve> {
        let [start, unit] = [self.origin, self.direction].map(millimetres);
        let at = |t: f64| {
            Point3::new(
                start.x + unit.x * t,
                start.y + unit.y * t,
                start.z + unit.z * t,
            )
        };
        exact_line_nurbs(at(low), at(high), [low, high])
    }
}

pub(super) struct StoredConic {
    center: [f64; 3],
    normal: [f64; 3],
    major: [f64; 3],
    ratio: f64,
}

impl StoredConic {
    pub(super) fn frame_mm(&self) -> Option<(Vector3, Vector3, Vector3)> {
        let major_len = self.major[0].hypot(self.major[1]).hypot(self.major[2]);
        if !major_len.is_finite() || major_len <= 0.0 || !self.ratio.is_finite() {
            return None;
        }
        let minor_dir = [
            self.normal[1] * self.major[2] - self.normal[2] * self.major[1],
            self.normal[2] * self.major[0] - self.normal[0] * self.major[2],
            self.normal[0] * self.major[1] - self.normal[1] * self.major[0],
        ];
        let minor_len = minor_dir[0].hypot(minor_dir[1]).hypot(minor_dir[2]);
        if !minor_len.is_finite() || minor_len <= 0.0 {
            return None;
        }
        let scale = self.ratio * major_len / minor_len * LEN_TO_MM;
        let center = Vector3::new(
            self.center[0] * LEN_TO_MM,
            self.center[1] * LEN_TO_MM,
            self.center[2] * LEN_TO_MM,
        );
        let major = Vector3::new(
            self.major[0] * LEN_TO_MM,
            self.major[1] * LEN_TO_MM,
            self.major[2] * LEN_TO_MM,
        );
        let minor = Vector3::new(
            minor_dir[0] * scale,
            minor_dir[1] * scale,
            minor_dir[2] * scale,
        );
        [
            center.x, center.y, center.z, major.x, major.y, major.z, minor.x, minor.y, minor.z,
        ]
        .iter()
        .all(|v| v.is_finite())
        .then_some((center, major, minor))
    }

    pub(super) fn geometry(&self, bounds: [Option<f64>; 2]) -> Option<CurveGeometry> {
        // A curve whose second semiaxis is the larger one keeps the stored
        // parameters as a spline: the analytic ellipse starts at its major axis.
        analytic::ellipse(self.center, self.normal, self.major, self.ratio)
            .filter(|(_, shift)| *shift == 0.0)
            .map(|(conic, _)| conic)
            .or_else(|| self.nurbs(bounds).map(SolvedCurveGeometry::Nurbs))
            .map(CurveGeometry::Solved)
    }

    pub(super) fn nurbs(&self, bounds: [Option<f64>; 2]) -> Option<NurbsCurve> {
        let range = conic_range(bounds);
        ellipse_over(
            self.center,
            self.normal,
            self.major,
            self.ratio,
            [range, range],
        )
    }
}

/// Whether the next token names the kind of an operand curve.
pub(super) fn at_named_base_curve(cur: &Cur<'_>) -> bool {
    matches!(cur.peek(), Some(Token::Ident(kind))
        if matches!(kind.as_str(), "straight" | "ellipse" | "intcurve" | "degenerate_curve"))
}

/// Consume one operand curve ([spec §6.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#63-analytic-curve-byte-layouts)).
/// Some revision-gated owners omit the `intcurve` identifier before the sense.
pub(super) fn take_base_curve<'a>(cur: &mut Cur<'a>) -> Option<BaseCurve<'a>> {
    if toks::marker_at(cur.toks(), cur.pos()).is_some() {
        return cur.take_curve_block().map(BaseCurve::Block);
    }
    let kind = if matches!(cur.peek(), Some(Token::True | Token::False)) {
        "intcurve"
    } else {
        cur.take_ident()?
    };
    Some(match kind {
        "intcurve" => {
            let reversed = cur.take_bool()?;
            let scope = toks::subtype_span(cur.toks(), cur.pos())?;
            cur.set_pos(cur.pos().checked_add(scope.tokens().len())?);
            BaseCurve::Scope { scope, reversed }
        }
        "straight" => {
            let origin = cur.take_position()?;
            let direction = cur.take_vector3()?;
            // A present bound starts with a boolean, so a number is the scale.
            let scale = cur.take_f64().unwrap_or(1.0);
            (scale.is_finite() && scale > 0.0).then_some(())?;
            BaseCurve::Line(StoredLine {
                origin,
                direction: direction.map(|component| component * scale),
            })
        }
        "ellipse" => BaseCurve::Conic(StoredConic {
            center: cur.take_position()?,
            normal: cur.take_vector3()?,
            major: cur.take_vector3()?,
            ratio: cur.take_f64()?,
        }),
        "degenerate_curve" => BaseCurve::Point(cur.take_position()?),
        _ => return None,
    })
}

impl BaseCurve<'_> {
    /// The solved shape over the parameter that `bounds` states. A reversed
    /// construction runs over the negated parameter of its cache.
    pub(super) fn nurbs(
        self,
        bounds: [Option<f64>; 2],
        table: &SubtypeTable,
    ) -> Option<NurbsCurve> {
        match self {
            Self::Block(curve) => Some(curve),
            Self::Scope { scope, reversed } => {
                let mut curve = owned_curve_cache_resolving_refs(scope, table)?;
                if reversed {
                    curve.reverse_parameterization();
                }
                Some(curve)
            }
            Self::Line(line) => line.over(match bounds {
                [Some(low), Some(high)] if low < high => [low, high],
                _ => [0.0, 1.0],
            }),
            Self::Conic(conic) => conic.nurbs(bounds),
            Self::Point(point) => {
                let at = millimetres(point);
                exact_line_nurbs(at, at, [0.0, 1.0])
            }
        }
    }

    /// The solved shape, with a conic as its analytic carrier.
    pub(super) fn geometry(
        self,
        bounds: [Option<f64>; 2],
        table: &SubtypeTable,
    ) -> Option<CurveGeometry> {
        match self {
            Self::Conic(conic) => conic.geometry(bounds),
            other => other
                .nurbs(bounds, table)
                .map(|curve| CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))),
        }
    }
}

pub(super) fn take_bounded_base_curve<'a>(
    cur: &mut Cur<'a>,
) -> Option<(BaseCurve<'a>, [Option<f64>; 2])> {
    Some((take_base_curve(cur)?, cur.take_optional_range()?))
}

pub(super) fn bounded_base_nurbs(
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<(NurbsCurve, [Option<f64>; 2])> {
    let (curve, bounds) = take_bounded_base_curve(cur)?;
    Some((curve.nurbs(bounds, table)?, bounds))
}

pub(crate) fn conic_range(bounds: [Option<f64>; 2]) -> [f64; 2] {
    let turn = std::f64::consts::TAU;
    let [low, high] = [bounds[0].unwrap_or(0.0), bounds[1].unwrap_or(turn)];
    if low < high && high - low <= turn * (1.0 + EPS_CONIC_TURN_RELATIVE) {
        [low, high]
    } else {
        [low, low + turn]
    }
}

/// The fields of an `off_surf_int_cur` as the record stores them.
struct StoredSurfaceOffset<'a> {
    context: StoredOffsetContext<'a>,
    base_u_range: [f64; 2],
    base_v_range: [f64; 2],
    base: BaseCurve<'a>,
    base_endpoints: [Option<f64>; 2],
    base_range: [f64; 2],
    scalars: [f64; 3],
}

enum StoredOffsetContext<'a> {
    ContextFirst(EmbeddedIntersection, bool),
    CacheFirst(StoredContext<'a>),
}

fn stored_surface_offset(toks: &[Token]) -> Option<(StoredSurfaceOffset<'_>, SurfaceOffsetFields)> {
    let marker = toks::find_owned_intcurve_subtype(toks, "off_surf_int_cur")?;
    let cur = &mut Cur::at(toks, marker.checked_add(2)?);
    let cache_first = cur.at_integer();
    let (context, context_fields) = if cache_first {
        let (context, fields) = stored_context(cur)?;
        (StoredOffsetContext::CacheFirst(context), fields)
    } else {
        let (context, fields) = context_first_context(cur)?;
        let (flag, fields) = fields.take_flag(cur)?;
        (StoredOffsetContext::ContextFirst(context, flag), fields)
    };
    let (base_u_range, u_fields) = cur.take_range()?;
    let (base_v_range, v_fields) = cur.take_range()?;
    let (base, (base_endpoints, endpoint_fields)) = if cache_first {
        (take_base_curve(cur)?, cur.take_optional_range_fields()?)
    } else {
        (
            BaseCurve::Block(cur.take_curve_block()?),
            Default::default(),
        )
    };
    let (base_range, base_fields) = cur.take_range()?;
    let fields = SurfaceOffsetFields {
        context: context_fields,
        base_u_range: u_fields,
        base_v_range: v_fields,
        base_endpoints: endpoint_fields,
        base_range: base_fields,
        scalars: cur.pos()..cur.pos().checked_add(3)?,
    };
    let offset = StoredSurfaceOffset {
        context,
        base_u_range,
        base_v_range,
        base,
        base_endpoints,
        base_range,
        scalars: [cur.take_f64()?, cur.take_f64()?, cur.take_f64()?],
    };
    Some((offset, fields))
}

fn embedded_surface_offset(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceOffset, cadmpeg_core::CodecError>> {
    let (stored, fields) = stored_surface_offset(toks)?;
    let layout = match stored.context {
        StoredOffsetContext::ContextFirst(context, discontinuity_flag) => {
            EmbeddedSurfaceOffsetLayout::ContextFirst {
                context: Box::new(context),
                discontinuity_flag,
            }
        }
        StoredOffsetContext::CacheFirst(context) => EmbeddedSurfaceOffsetLayout::CacheFirst {
            context: Box::new(propagate_resource!(context.resolve(
                ctx,
                fields.context,
                table
            )?)),
            base_endpoints: stored.base_endpoints,
        },
    };
    let [distance, shift, scale] = stored.scalars;
    Some(Ok(EmbeddedSurfaceOffset {
        layout,
        base_u_range: stored.base_u_range,
        base_v_range: stored.base_v_range,
        base: stored.base.nurbs(stored.base_endpoints, table)?,
        base_range: stored.base_range,
        distance: distance * LEN_TO_MM,
        shift,
        scale,
    }))
}

/// Token positions of the numbers of an `off_surf_int_cur`.
pub(crate) struct SurfaceOffsetFields {
    pub(crate) context: ContextFields,
    pub(crate) base_u_range: [usize; 2],
    pub(crate) base_v_range: [usize; 2],
    pub(crate) base_endpoints: [Option<usize>; 2],
    pub(crate) base_range: [usize; 2],
    pub(crate) scalars: Range<usize>,
}

pub(crate) fn surface_offset_fields(toks: &[Token]) -> Option<SurfaceOffsetFields> {
    stored_surface_offset(toks).map(|(_, fields)| fields)
}

pub(crate) struct SilhouetteFields {
    pub(crate) light_direction: usize,
    pub(crate) draft_factor: Option<usize>,
}

pub(crate) fn embedded_silhouette(
    toks: &[Token],
) -> Option<(EmbeddedSilhouette, SilhouetteFields)> {
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    let names = [
        ("silh_int_cur", SilhouetteKind::Standard {}),
        ("para_silh_int_cur", SilhouetteKind::Parametric {}),
        ("parasil", SilhouetteKind::Parametric {}),
        (
            "taper_silh_int_cur",
            SilhouetteKind::Taper {
                draft_factor: FiniteReal::ZERO,
            },
        ),
    ];
    let candidates: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
    let (marker, name) = toks::find_owned_subtype_marker(toks, &candidates)?;
    let mut silhouette = names
        .iter()
        .find_map(|(candidate, silhouette)| (*candidate == name).then(|| silhouette.clone()))?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let SupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        ..
    } = context_tail(&mut cur)?;
    let cast_surface = embedded_surface(&mut cur)?;
    let mut fields = SilhouetteFields {
        light_direction: cur.pos(),
        draft_factor: None,
    };
    let light = cur.take_vector3()?;
    let light_direction = normalized(light)?;
    if matches!(silhouette, SilhouetteKind::Taper { .. }) {
        fields.draft_factor = Some(cur.pos());
        silhouette = SilhouetteKind::Taper {
            draft_factor: FiniteReal::new(cur.take_f64()?)?,
        };
    }
    let silhouette = EmbeddedSilhouette {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        silhouette,
        cast_surface,
        light_direction,
    };
    Some((silhouette, fields))
}

fn surface_curve_start(
    toks: &[Token],
) -> Option<(
    usize,
    cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
)> {
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind;
    let names = [
        ("blend_int_cur", SurfaceCurveFamilyKind::Blend),
        ("bldcur", SurfaceCurveFamilyKind::Blend),
        ("surf_int_cur", SurfaceCurveFamilyKind::SurfaceConstrained),
        ("surfcur", SurfaceCurveFamilyKind::SurfaceConstrained),
        ("par_int_cur", SurfaceCurveFamilyKind::Parametric),
        ("parcur", SurfaceCurveFamilyKind::Parametric),
        ("skin_int_cur", SurfaceCurveFamilyKind::Skin),
        ("d5c2_cur", SurfaceCurveFamilyKind::Skin),
    ];
    let candidates: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
    let (marker, name) = toks::find_owned_subtype_marker(toks, &candidates)?;
    let family = names
        .iter()
        .find_map(|(candidate, family)| (*candidate == name).then_some(*family))?;
    Some((marker.checked_add(2)?, family))
}

fn embedded_surface_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceCurve, cadmpeg_core::CodecError>> {
    let (position, family) = surface_curve_start(toks)?;
    let mut cur = Cur::at(toks, position);
    if !cur.at_integer() {
        let (context, _) = context_first_context(&mut cur)?;
        let layout = EmbeddedSurfaceCurveLayout::ContextFirst(context);
        return embedded_surface_curve_from_parts(family, layout).map(Ok);
    }
    let context = propagate_resource!(cache_first_curve_context(ctx, &mut cur, table)?);
    let flags = (cur.take_bool()?, cur.take_bool());
    let layout = EmbeddedSurfaceCurveLayout::CacheFirst { context, flags };
    embedded_surface_curve_from_parts(family, layout).map(Ok)
}

pub(crate) fn surface_curve_fields(
    toks: &[Token],
) -> Option<(
    cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
    ContextFields,
)> {
    let (position, family) = surface_curve_start(toks)?;
    let mut cur = Cur::at(toks, position);
    let fields = if cur.at_integer() {
        stored_context(&mut cur)?.1
    } else {
        context_first_context(&mut cur)?.1
    };
    Some((family, fields))
}

pub(crate) fn par_int_cur_isoline(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &[Token],
    reference_context: Option<&SubtypeTable>,
) -> Option<Result<NurbsCurve, cadmpeg_core::CodecError>> {
    let (_, supports) = propagate_resource!(par_int_cur_supports(ctx, scope, reference_context)?);
    let SupportPair { surfaces, pcurves } = supports;
    let occupied: Vec<usize> = (0..2)
        .filter(|slot| !matches!(surfaces[*slot], SupportSlot::Absent) || pcurves[*slot].is_some())
        .collect();
    let [slot] = occupied.as_slice() else {
        return None;
    };
    let (SupportSlot::Surface(SurfaceGeometry::Solved(support)), Some(pcurve)) =
        (&surfaces[*slot], &pcurves[*slot])
    else {
        return None;
    };
    match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) => surface_isoline_along(ctx.into(), nurbs, pcurve)
            .transpose()
            .map(|result| result.map_err(Into::into)),
        other => analytic_surface_isoline_along(other, pcurve).map(Ok),
    }
}

#[derive(Clone)]
pub(crate) struct CachelessCurveSupports {
    pub(crate) surfaces: [Option<SurfaceGeometry>; 2],
    pub(crate) pcurves: [Option<PcurveNurbs>; 2],
    pub(crate) parameter_range: Option<[f64; 2]>,
}

pub(crate) fn cacheless_curve_supports_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<CachelessCurveSupports, cadmpeg_core::CodecError>> {
    toks::first_through_refs(
        (toks, table),
        || ctx.enter_nested("resolve ASM cacheless curve supports"),
        |toks| {
            Ok(cacheless_curve_supports(ctx, toks, table)
                .transpose()?
                .into())
        },
    )
}

fn cacheless_curve_supports(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<CachelessCurveSupports, cadmpeg_core::CodecError>> {
    let (marker, name) = toks::find_owned_subtype_marker(
        toks,
        &[
            "int_int_cur",
            "surf_surf_int_cur",
            "surfintcur",
            "blend_int_cur",
            "bldcur",
            "surf_int_cur",
            "surfcur",
            "par_int_cur",
            "parcur",
            "skin_int_cur",
            "d5c2_cur",
            "off_surf_int_cur",
            "offsurfintcur",
            "spring_int_cur",
            "blndsprngcur",
            "defm_int_cur",
            "exact_int_cur",
            "exactcur",
            "off_int_cur",
            "offintcur",
            "proj_int_cur",
            "projcur",
            "sss_int_cur",
            "law_int_cur",
            "lawintcur",
            "silh_int_cur",
            "para_silh_int_cur",
            "parasil",
            "taper_silh_int_cur",
        ],
    )?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    if matches!(cur.peek(), Some(Token::Long(1..) | Token::Enum(1))) {
        let interval = match stated_cache(&mut cur)? {
            StatedCache::Solved { .. } => return None,
            StatedCache::Summary(interval) | StatedCache::Parameterized(interval) => interval,
        };
        let SupportPair { surfaces, pcurves } =
            propagate_resource!(stored_supports(&mut cur)?.resolve(ctx, table)?);
        let [start, end] = cur.take_optional_range()?;
        return Some(Ok(CachelessCurveSupports {
            surfaces: surfaces.map(SupportSlot::into_surface),
            pcurves,
            parameter_range: start.zip(end).map(<[f64; 2]>::from).or(interval),
        }));
    }
    match name {
        "off_int_cur" | "offintcur" => {
            let SupportPair { surfaces, pcurves } = optional_supports(&mut cur)?;
            Some(Ok(CachelessCurveSupports {
                surfaces,
                pcurves,
                parameter_range: Some(cur.take_range()?.0),
            }))
        }
        "spring_int_cur" | "blndsprngcur" => {
            let SpringSupports {
                supports,
                first_pcurve,
                second_pcurve,
            } = spring_supports(&mut cur)?;
            let first_pcurve = match first_pcurve {
                EmbeddedSpringPcurve::Pcurve(pcurve) => Some(pcurve),
                EmbeddedSpringPcurve::Range(_) => None,
            };
            Some(Ok(CachelessCurveSupports {
                surfaces: supports.map(|support| match support {
                    EmbeddedSpringSupport::Surface(surface) => Some(surface),
                    EmbeddedSpringSupport::Ranges(_) => None,
                }),
                pcurves: [first_pcurve, second_pcurve],
                parameter_range: Some(cur.take_range()?.0),
            }))
        }
        "law_int_cur" | "lawintcur" | "exact_int_cur" | "exactcur" | "defm_int_cur" => None,
        _ => {
            let SupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
            let parameter_range = Some(cur.take_range()?.0);
            Some(Ok(CachelessCurveSupports {
                surfaces: surfaces.map(Some),
                pcurves: pcurves.map(Some),
                parameter_range,
            }))
        }
    }
}

pub(crate) fn exact_line_nurbs(start: Point3, end: Point3, domain: [f64; 2]) -> Option<NurbsCurve> {
    if !(domain[0].is_finite() && domain[1].is_finite() && domain[0] < domain[1]) {
        return None;
    }
    NurbsCurve::new(
        1,
        vec![domain[0], domain[0], domain[1], domain[1]],
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
            points: vec![start, end],
        },
        false,
    )
    .ok()
}

const CONIC_EDGE_QUARTER_TURNS: u32 = 16;
const EMPTY_CONIC_ARC: f64 = 1.0e-12;

pub(crate) fn conic_edge_arc(angles: [f64; 2], domain: [f64; 2]) -> Option<RationalArc> {
    if (angles[1] - angles[0]).abs() <= EMPTY_CONIC_ARC {
        return None;
    }
    RationalArc::circular(angles, domain).filter(|arc| arc.spans() <= CONIC_EDGE_QUARTER_TURNS)
}

pub(crate) fn analytic_surface_isoline_along(
    support: &SolvedSurfaceGeometry,
    pcurve: &PcurveNurbs,
) -> Option<NurbsCurve> {
    if let SolvedSurfaceGeometry::Plane(plane) = support {
        return pcurve.lift(|uv| plane.point(uv)).ok();
    }
    let poles = pcurve.pole_rows();
    if pcurve.degree() != 1 || poles.count() != 2 || poles.weight_at(0).is_some() {
        return None;
    }
    let start = poles.point_at(0)?.get();
    let end = poles.point_at(1)?.get();
    let domain = [*pcurve.knots().first()?, *pcurve.knots().last()?];
    let v_scale = match support {
        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => {
            start.v.abs().max(end.v.abs()).max(1.0)
        }
        _ => std::f64::consts::TAU,
    };
    let (fixed, at, travel) = if agree(start.u, end.u, std::f64::consts::TAU) {
        (SurfaceParameterAxis::U, start.u, [start.v, end.v])
    } else if agree(start.v, end.v, v_scale) {
        (SurfaceParameterAxis::V, start.v, [start.u, end.u])
    } else {
        return None;
    };
    let isoline = Isoline::of(support, fixed, at)?;
    match isoline {
        Isoline::Line { .. } => {
            exact_line_nurbs(isoline.point(travel[0]), isoline.point(travel[1]), domain)
        }
        Isoline::Conic {
            center,
            frame,
            semiaxes: [first, second],
        } => conic_edge_arc(travel, domain)?
            .curve(
                center,
                frame.reference().as_raw().scale(first),
                frame.binormal().as_raw().scale(second),
            )
            .ok(),
    }
}

/// The supports of a parametric curve without a solved shape.
fn par_int_cur_supports(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &[Token],
    reference_context: Option<&SubtypeTable>,
) -> Option<Result<(StatedCache, CacheFirstSupports), cadmpeg_core::CodecError>> {
    let (start, _) = toks::find_owned_subtype_marker(scope, &["par_int_cur", "parcur"])?;
    let mut cur = Cur::at(scope, start.checked_add(2)?);
    let cache = stated_cache(&mut cur)?;
    if matches!(cache, StatedCache::Solved { .. }) {
        return None;
    }
    let empty = SubtypeTable::from_definitions(Vec::new());
    let table = reference_context.unwrap_or(&empty);
    let supports = propagate_resource!(stored_supports(&mut cur)?.resolve(ctx, table)?);
    Some(Ok((cache, supports)))
}

fn surface_isoline_along(
    admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
    support: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pcurve: &PcurveNurbs,
) -> Result<Option<NurbsCurve>, cadmpeg_core::decode::ResourceLimit> {
    let Some((fixed, at, domain, backward)) = (|| {
        let poles = pcurve.pole_rows();
        (pcurve.degree() == 1 && poles.count() == 2 && poles.weight_at(0).is_none())
            .then_some(())?;
        let start = poles.point_at(0)?.get();
        let end = poles.point_at(1)?.get();
        let domain = [*pcurve.knots().first()?, *pcurve.knots().last()?];
        let u_domain = [*support.u_knots().first()?, *support.u_knots().last()?];
        let v_domain = [*support.v_knots().first()?, *support.v_knots().last()?];
        let (fixed, at, free_domain, travel) = if agree(start.u, end.u, width(u_domain)) {
            (SurfaceParameterAxis::U, start.u, v_domain, [start.v, end.v])
        } else if agree(start.v, end.v, width(v_domain)) {
            (SurfaceParameterAxis::V, start.v, u_domain, [start.u, end.u])
        } else {
            return None;
        };
        let spans = |range: [f64; 2]| {
            let scale = width(free_domain);
            agree(range[0], domain[0], scale) && agree(range[1], domain[1], scale)
        };
        let backward = spans([travel[1], travel[0]]);
        (spans(free_domain) && (backward || spans(travel))).then_some(())?;
        let domain = [FiniteReal::new(domain[0])?, FiniteReal::new(domain[1])?];
        Some((fixed, at, domain, backward))
    })() else {
        return Ok(None);
    };
    let isocurve = cadmpeg_ir::eval::nurbs_surface_isocurve(admission, support, fixed, at)?;
    Ok(isocurve.and_then(|mut curve| {
        if backward {
            curve.reverse_parameterization_in_range(domain[0], domain[1])?;
        }
        Some(curve)
    }))
}

fn width(domain: [f64; 2]) -> f64 {
    (domain[1] - domain[0]).abs()
}

fn agree(left: f64, right: f64, scale: f64) -> bool {
    (left - right).abs() <= EPS_PARAMETER_AGREEMENT * scale
}

/// Shared cache-first intcurve context: revision, cache form, two bounded supports, two nullable pcurves, two optional
/// solved-interval endpoints, three discontinuity arrays, and one extension.
#[derive(Clone)]
pub struct CacheFirstCurveContext {
    pub(super) form: CacheFirstCurveForm,
    pub(super) surfaces: [SupportSlot; 2],
    pub(super) pcurves: [Option<PcurveNurbs>; 2],
    discontinuities: [Vec<f64>; 3],
}

impl CacheFirstCurveContext {
    pub(crate) fn into_intersection(
        self,
        domain: [f64; 2],
    ) -> (EmbeddedIntersection, CacheFirstCurveForm) {
        let parameter_range =
            std::array::from_fn(|index| self.form.solved_range[index].unwrap_or(domain[index]));
        (
            EmbeddedIntersection {
                surfaces: self.surfaces,
                pcurves: self.pcurves,
                parameter_range,
                discontinuities: self.discontinuities,
            },
            self.form,
        )
    }
}

enum CurveCacheForm {
    Revision {
        cache: cadmpeg_ir::geometry::revision_forms::RevisionCacheForm<
            cadmpeg_ir::geometry::surface_curves::CacheFirstCurveParameterization,
        >,
        solved_domain: Option<[f64; 2]>,
    },
    Summary([f64; 2]),
}

fn cache_first_form(cur: &mut Cur<'_>) -> Option<(PositiveI64, CurveCacheForm)> {
    use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
    let revision = PositiveI64::new(cur.take_long()?)?;
    let form = match cur.take_enum()? {
        0 => CurveCacheForm::Revision {
            solved_domain: nurbs_curve_parameter_domain(&cur.take_curve_block()?),
            cache: RevisionCacheForm::SolvedCache {
                fit_tolerance: cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(
                    cur.take_f64()? * LEN_TO_MM,
                )
                .ok()?,
            },
        },
        1 => {
            cur.take_long()?;
            cur.take_long()?;
            let interval = [cur.take_f64()?, cur.take_f64()?];
            cur.take_f64()?;
            cur.take_enum()?;
            CurveCacheForm::Summary(interval)
        }
        2 => CurveCacheForm::Revision {
            solved_domain: None,
            cache: RevisionCacheForm::Parameterization(
                cadmpeg_ir::geometry::surface_curves::CacheFirstCurveParameterization {
                    interval: cur.take_optional_range()?,
                    closed_form: cur.take_enum()?,
                },
            ),
        },
        _ => return None,
    };
    Some((revision, form))
}

/// What a cache-first record states about its solved shape, with the parameter
/// interval of a record that has none.
enum StatedCache {
    Solved { domain: Option<[f64; 2]> },
    Summary(Option<[f64; 2]>),
    Parameterized(Option<[f64; 2]>),
}

/// Consume the fields of a cache-first record before its supports, in the
/// revision-gated layout or in the layout without a revision integer.
fn stated_cache(cur: &mut Cur<'_>) -> Option<StatedCache> {
    use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
    let finite = |[low, high]: [f64; 2]| low.is_finite() && high.is_finite();
    if cur.at_integer() {
        return Some(match cache_first_form(cur)?.1 {
            CurveCacheForm::Summary(interval) => {
                StatedCache::Summary(Some(interval).filter(|&interval| finite(interval)))
            }
            CurveCacheForm::Revision {
                cache: RevisionCacheForm::Parameterization(form),
                ..
            } => {
                let [low, high] = form.interval;
                StatedCache::Parameterized(low.zip(high).map(<[f64; 2]>::from))
            }
            CurveCacheForm::Revision {
                cache: RevisionCacheForm::SolvedCache { .. },
                solved_domain: domain,
            } => StatedCache::Solved { domain },
        });
    }
    if matches!(cur.peek(), Some(Token::Enum(1))) {
        cur.take_enum()?;
        let samples = cur.take_float_array()?;
        cur.take_f64()?;
        cur.take_enum()?;
        let interval = samples.first().copied().zip(samples.last().copied());
        return Some(StatedCache::Summary(
            interval
                .map(<[f64; 2]>::from)
                .filter(|&[low, high]| finite([low, high]) && low < high),
        ));
    }
    if let Some(form) = cur.take_enum() {
        (form == 0).then_some(())?;
    }
    let domain = nurbs_curve_parameter_domain(&cur.take_curve_block()?);
    cur.take_f64()?;
    Some(StatedCache::Solved { domain })
}

type CacheFirstSupports = SupportPair<SupportSlot, Option<PcurveNurbs>>;

/// Two nullable bounded supports and their nullable pcurves as a cache-first
/// record stores them.
struct StoredSupports<'a> {
    supports: [(StoredSupport<'a>, [Option<f64>; 4]); 2],
    pcurves: [Option<PcurveNurbs>; 2],
}

fn stored_supports<'a>(cur: &mut Cur<'a>) -> Option<StoredSupports<'a>> {
    Some(StoredSupports {
        supports: [take_bounded_support(cur)?, take_bounded_support(cur)?],
        pcurves: [
            nullable_embedded_pcurve(cur)?.value(),
            nullable_embedded_pcurve(cur)?.value(),
        ],
    })
}

impl StoredSupports<'_> {
    fn resolve(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        table: &SubtypeTable,
    ) -> Option<Result<CacheFirstSupports, cadmpeg_core::CodecError>> {
        let [first, second] = self.supports;
        let first = propagate_resource!(resolve_support(ctx, first, table)?);
        let second = propagate_resource!(resolve_support(ctx, second, table)?);
        let mut pcurves = self.pcurves;
        // A pcurve without a chart stays in the parameter of its construction,
        // and its support keeps no surface.
        for (support, pcurve) in [&first, &second].into_iter().zip(&mut pcurves) {
            if let (Some(chart), Some(pcurve)) = (support.chart, pcurve) {
                chart.normalize(pcurve)?;
            }
        }
        Some(Ok(SupportPair {
            surfaces: [
                first.into_curve_support(pcurves[0].is_some()),
                second.into_curve_support(pcurves[1].is_some()),
            ],
            pcurves,
        }))
    }
}

/// The context of a cache-first record as the record stores it.
struct StoredContext<'a> {
    supports: StoredSupports<'a>,
    discontinuities: [Vec<f64>; 3],
}

fn stored_context<'a>(cur: &mut Cur<'a>) -> Option<(StoredContext<'a>, ContextFields)> {
    let (
        revision,
        CurveCacheForm::Revision {
            cache,
            solved_domain,
        },
    ) = cache_first_form(cur)?
    else {
        return None;
    };
    let supports = stored_supports(cur)?;
    let (solved_range, parameter_range) = cur.take_optional_range_fields()?;
    let (arrays, discontinuities) = discontinuity_arrays(cur)?;
    let extension_field = cur.pos();
    let form = CacheFirstCurveForm {
        revision,
        cache,
        support_bounds: supports.supports.each_ref().map(|(_, bounds)| *bounds),
        solved_range,
        extension: cur.take_long()?,
    };
    let context = StoredContext {
        supports,
        discontinuities: arrays,
    };
    let fields = ContextFields {
        parameter_range,
        solved_domain,
        discontinuities,
        discontinuity_flag: None,
        cache_first: Some((form, extension_field)),
    };
    Some((context, fields))
}

impl StoredContext<'_> {
    fn resolve(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        fields: ContextFields,
        table: &SubtypeTable,
    ) -> Option<Result<CacheFirstCurveContext, cadmpeg_core::CodecError>> {
        let (form, _) = fields.cache_first?;
        let SupportPair { surfaces, pcurves } =
            propagate_resource!(self.supports.resolve(ctx, table)?);
        Some(Ok(CacheFirstCurveContext {
            form,
            surfaces,
            pcurves,
            discontinuities: self.discontinuities,
        }))
    }
}

fn cache_first_curve_context(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<Result<CacheFirstCurveContext, cadmpeg_core::CodecError>> {
    let (context, fields) = stored_context(cur)?;
    context.resolve(ctx, fields, table)
}

fn embedded_surface_curve_from_parts(
    family: cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
    layout: EmbeddedSurfaceCurveLayout<(bool, Option<bool>)>,
) -> Option<EmbeddedSurfaceCurve> {
    use cadmpeg_ir::geometry::surface_curves::{
        ParametricSurfaceCurveFlags, SurfaceCurveFamilyKind,
    };
    let single = |(flag, second): (bool, Option<bool>)| second.is_none().then_some(flag);
    Some(match family {
        SurfaceCurveFamilyKind::Blend => EmbeddedSurfaceCurve::Blend(layout.try_map_flags(single)?),
        SurfaceCurveFamilyKind::SurfaceConstrained => {
            EmbeddedSurfaceCurve::SurfaceConstrained(layout.try_map_flags(single)?)
        }
        SurfaceCurveFamilyKind::Parametric => {
            EmbeddedSurfaceCurve::Parametric(layout.try_map_flags(|(flag, second_flag)| {
                Some(ParametricSurfaceCurveFlags {
                    second_flag,
                    ..ParametricSurfaceCurveFlags::new(flag)
                })
            })?)
        }
        SurfaceCurveFamilyKind::Skin => EmbeddedSurfaceCurve::Skin(layout.try_map_flags(single)?),
    })
}

pub(crate) struct ThreeSurfaceFields {
    pub(crate) context: ContextFields,
    pub(crate) selector: usize,
}

pub(crate) fn embedded_three_surface_intersection(
    toks: &[Token],
) -> Option<(EmbeddedThreeSurfaceIntersection, ThreeSurfaceFields)> {
    let (marker, _) = toks::find_owned_subtype_marker(toks, &["sss_int_cur"])?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let SupportPair {
        surfaces: [first, second],
        pcurves: [first_pcurve, second_pcurve],
    } = required_support_pair(&mut cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        fields: context,
    } = context_tail(&mut cur)?;
    let fields = ThreeSurfaceFields {
        context,
        selector: cur.pos(),
    };
    let selector = cur.take_long()?;
    let third = embedded_support(&mut cur)?;
    let third_pcurve = take_support_pcurve(&mut cur, Some(third.chart))?.value()?;
    let intersection = EmbeddedThreeSurfaceIntersection {
        surfaces: [first, second, third.surface],
        pcurves: [first_pcurve, second_pcurve, third_pcurve],
        parameter_range,
        discontinuities,
        selector,
    };
    Some((intersection, fields))
}

pub(crate) enum ProjectionTailFields {
    EarlyClose {
        flag: usize,
    },
    Ranged {
        flag: usize,
        parameter_range: [usize; 2],
        role: usize,
    },
}

pub(crate) struct ProjectionFields {
    pub(crate) context: ContextFields,
    pub(crate) tail: ProjectionTailFields,
}

pub(crate) fn embedded_projection(
    toks: &[Token],
) -> Option<(EmbeddedProjection, ProjectionFields)> {
    use cadmpeg_ir::geometry::surface_curves::{ProjectionRole, ProjectionTail};
    let marker = toks::find_owned_intcurve_subtype(toks, "proj_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let SupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        fields: context,
    } = context_tail(&mut cur)?;
    let (discontinuity_flag, context) = context.take_flag(&mut cur)?;
    let source = cur.take_curve_block()?;
    let tail_field = cur.pos();
    let flag = cur.take_bool()?;
    let (tail, tail_fields) = if matches!(cur.peek(), Some(Token::SubtypeClose)) {
        (
            ProjectionTail::EarlyClose { flag },
            ProjectionTailFields::EarlyClose { flag: tail_field },
        )
    } else {
        let (parameter_range, range_fields) = cur.take_range()?;
        let role = cur.pos();
        (
            ProjectionTail::Ranged {
                flag,
                parameter_range,
                role: ProjectionRole::parse(cur.take_str()?)?,
            },
            ProjectionTailFields::Ranged {
                flag: tail_field,
                parameter_range: range_fields,
                role,
            },
        )
    };
    let projection = EmbeddedProjection {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        discontinuity_flag,
        source,
        tail,
    };
    let fields = ProjectionFields {
        context,
        tail: tail_fields,
    };
    Some((projection, fields))
}

fn intersection_start(toks: &[Token]) -> Option<usize> {
    let names = ["int_int_cur", "surf_surf_int_cur", "surfintcur"];
    toks::find_owned_subtype_marker(toks, &names).and_then(|(marker, _)| marker.checked_add(2))
}

fn embedded_intersection(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    solved: &NurbsCurve,
    table: &SubtypeTable,
) -> Option<Result<(EmbeddedIntersection, Option<IntersectionAsm>), cadmpeg_core::CodecError>> {
    let mut cur = Cur::at(toks, intersection_start(toks)?);
    if cur.at_integer() {
        let context = propagate_resource!(cache_first_curve_context(ctx, &mut cur, table)?);
        let (context, form) = context.into_intersection(nurbs_curve_parameter_domain(solved)?);
        return Some(Ok((context, IntersectionAsm::cache_first(form))));
    }
    if let Some((context, discontinuity_flag, _)) = context_first_intersection(&mut cur.clone()) {
        let asm = IntersectionAsm::DiscontinuityFlag(discontinuity_flag);
        return Some(Ok((context, Some(asm))));
    }
    let (context, solved_range, _) = unstamped_intersection(&mut cur)?;
    let SupportPair { surfaces, pcurves } =
        propagate_resource!(context.supports.resolve(ctx, table)?);
    let domain = nurbs_curve_parameter_domain(solved)?;
    let context = EmbeddedIntersection {
        surfaces,
        pcurves,
        parameter_range: std::array::from_fn(|end| solved_range[end].unwrap_or(domain[end])),
        discontinuities: context.discontinuities,
    };
    Some(Ok((context, None)))
}

/// A cache-first intersection without a revision integer. It ends after the
/// supports, after the solved range, or after the discontinuity arrays.
fn unstamped_intersection<'a>(
    cur: &mut Cur<'a>,
) -> Option<(StoredContext<'a>, [Option<f64>; 2], ContextFields)> {
    let has_discontinuities = matches!(cur.peek(), Some(Token::Enum(_)));
    let solved_domain = match stated_cache(cur)? {
        StatedCache::Solved { domain } => domain,
        StatedCache::Summary(_) | StatedCache::Parameterized(_) => None,
    };
    let supports = stored_supports(cur)?;
    let closed = |cur: &Cur<'_>| matches!(cur.peek(), Some(Token::SubtypeClose));
    let (solved_range, parameter_range) = if closed(cur) {
        Default::default()
    } else {
        cur.take_optional_range_fields()?
    };
    let (arrays, discontinuities) = if has_discontinuities {
        discontinuity_arrays(cur)?
    } else {
        Default::default()
    };
    closed(cur).then_some(())?;
    let context = StoredContext {
        supports,
        discontinuities: arrays,
    };
    let fields = ContextFields {
        parameter_range,
        solved_domain,
        discontinuities,
        ..ContextFields::default()
    };
    Some((context, solved_range, fields))
}

fn context_first_context(cur: &mut Cur<'_>) -> Option<(EmbeddedIntersection, ContextFields)> {
    let SupportPair { surfaces, pcurves } = required_support_pair(cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        fields,
    } = context_tail(cur)?;
    let context = EmbeddedIntersection {
        surfaces: surfaces.map(SupportSlot::Surface),
        pcurves: pcurves.map(Some),
        parameter_range,
        discontinuities,
    };
    Some((context, fields))
}

pub(crate) fn intersection_fields(toks: &[Token]) -> Option<ContextFields> {
    let mut cur = Cur::at(toks, intersection_start(toks)?);
    if cur.at_integer() {
        return stored_context(&mut cur).map(|(_, fields)| fields);
    }
    context_first_intersection(&mut cur.clone())
        .map(|(_, _, fields)| fields)
        .or_else(|| unstamped_intersection(&mut cur).map(|(_, _, fields)| fields))
}

fn context_first_intersection(
    cur: &mut Cur<'_>,
) -> Option<(EmbeddedIntersection, bool, ContextFields)> {
    let (context, fields) = context_first_context(cur)?;
    let (discontinuity_flag, fields) = fields.take_flag(cur)?;
    Some((context, discontinuity_flag, fields))
}

pub(crate) struct TwoSidedOffsetFields {
    pub(crate) context: ContextFields,
    pub(crate) offsets: [usize; 2],
}

pub(crate) fn embedded_two_sided_offset(
    toks: &[Token],
) -> Option<(EmbeddedTwoSidedOffset, TwoSidedOffsetFields)> {
    let marker = toks::find_owned_intcurve_subtype(toks, "off_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let SupportPair { surfaces, pcurves } = optional_supports(&mut cur)?;
    let ContextTail {
        parameter_range,
        discontinuities,
        fields: context,
    } = context_tail(&mut cur)?;
    let (discontinuity_flag, context) = context.take_flag(&mut cur)?;
    let (offsets, offset_fields) = cur.take_range()?;
    let offset = EmbeddedTwoSidedOffset {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        discontinuity_flag,
        offsets: offsets.map(|offset| offset * LEN_TO_MM),
    };
    let fields = TwoSidedOffsetFields {
        context,
        offsets: offset_fields,
    };
    Some((offset, fields))
}

pub(super) fn embedded_surface(cur: &mut Cur<'_>) -> Option<SurfaceGeometry> {
    embedded_support(cur).map(|support| support.surface)
}

#[derive(Clone)]
pub(super) struct EmbeddedSupport {
    pub(super) surface: SurfaceGeometry,
    pub(super) chart: SupportChart,
}

/// Consume a support surface of a layout without parameter bounds. A curved
/// analytic support still stores its four absent bounds there.
pub(super) fn embedded_support(cur: &mut Cur<'_>) -> Option<EmbeddedSupport> {
    let flat = matches!(cur.peek(), Some(Token::Ident(kind))
        if matches!(kind.as_str(), "plane" | "spline"));
    let support = support_carrier(cur)?;
    if !flat {
        cur.take_optional_bounds()?;
    }
    Some(support)
}

fn support_carrier(cur: &mut Cur<'_>) -> Option<EmbeddedSupport> {
    let kind = cur.take_ident()?;
    let (surface, chart) = if kind == "spline" {
        let surface = SolvedSurfaceGeometry::Nurbs(cur.take_surface_block()?);
        (SurfaceGeometry::Solved(surface), SupportChart::Canonical)
    } else {
        analytic_support(kind, cur)?
    };
    Some(EmbeddedSupport { surface, chart })
}

/// Consume two nullable supports without parameter bounds and their nullable
/// pcurves.
fn optional_supports(
    cur: &mut Cur<'_>,
) -> Option<SupportPair<Option<SurfaceGeometry>, Option<PcurveNurbs>>> {
    let mut take_support = || {
        if cur.take_word("null_surface") {
            return Some((None, SupportChart::Canonical));
        }
        let support = embedded_support(cur)?;
        Some((Some(support.surface), support.chart))
    };
    let [(first, first_chart), (second, second_chart)] = [take_support()?, take_support()?];
    let pcurves = [
        take_support_pcurve(cur, Some(first_chart))?.value(),
        take_support_pcurve(cur, Some(second_chart))?.value(),
    ];
    Some(SupportPair {
        surfaces: [first, second],
        pcurves,
    })
}

/// Consume a nullable pcurve on a support and restate it in the chart of the
/// decoded surface. Without a chart, the decoded surface has another parameter
/// than the pcurve, and the pcurve is dropped.
pub(super) fn take_support_pcurve(
    cur: &mut Cur<'_>,
    chart: Option<SupportChart>,
) -> Option<Nullable<PcurveNurbs>> {
    let Nullable::Value(mut pcurve) = nullable_embedded_pcurve(cur)? else {
        return Some(Nullable::Null);
    };
    let Some(chart) = chart else {
        cur.drop_pcurve();
        return Some(Nullable::Null);
    };
    chart.normalize(&mut pcurve)?;
    Some(Nullable::Value(pcurve))
}

/// A support surface slot as a record stores it.
pub(super) enum StoredSupport<'a> {
    Absent,
    Scope(toks::SubtypeScope<'a>),
    Carrier(EmbeddedSupport),
}

/// Consume a nullable support surface and the four optional U/V bounds of a
/// present one.
pub(super) fn take_bounded_support<'a>(
    cur: &mut Cur<'a>,
) -> Option<(StoredSupport<'a>, [Option<f64>; 4])> {
    let start = cur.pos();
    let kind = cur.take_ident()?;
    let support = if kind == "null_surface" {
        return Some((StoredSupport::Absent, [None; 4]));
    } else if kind == "spline" && toks::marker_at(cur.toks(), cur.pos()).is_none() {
        cur.take_bool();
        let scope = toks::subtype_span(cur.toks(), cur.pos())?;
        cur.set_pos(cur.pos().checked_add(scope.tokens().len())?);
        StoredSupport::Scope(scope)
    } else {
        cur.set_pos(start);
        StoredSupport::Carrier(support_carrier(cur)?)
    };
    Some((support, cur.take_optional_bounds()?))
}

/// The construction that a subtype scope states or names.
fn named_construction<'a>(
    scope: toks::SubtypeScope<'a>,
    table: Option<&'a SubtypeTable>,
) -> Option<toks::SubtypeScope<'a>> {
    match scope.alias() {
        Some(index) => table?.span(index),
        None => Some(scope),
    }
}

/// The chart of the pcurves on a spline support against its solved cache. The
/// cache of a revolved surface and of an extruded ellipse has another parameter
/// than the construction that the pcurves use.
pub(super) fn cache_chart(
    scope: toks::SubtypeScope<'_>,
    table: Option<&SubtypeTable>,
) -> Option<SupportChart> {
    let interior = named_construction(scope, table).map_or(&[][..], |scope| scope.interior());
    let reparameterized = match interior {
        [Token::Ident(name) | Token::SubIdent(name), ..]
            if matches!(name.as_str(), "rot_spl_sur" | "rotsur") =>
        {
            true
        }
        [Token::Ident(name) | Token::SubIdent(name), Token::Long(revision), Token::Ident(profile) | Token::SubIdent(profile), ..] => {
            matches!(name.as_str(), "cyl_spl_sur" | "cylsur")
                && *revision > 0
                && profile == "ellipse"
        }
        _ => false,
    };
    (!reparameterized).then_some(SupportChart::Canonical)
}

/// Consume the two bounds of a cone record that has no chart, where it states
/// them. A record without bounds has its sine and cosine here, which a bare
/// bound value would take: the bounds are read only where a sine and cosine
/// follow them.
fn skip_stated_cone_bounds(cur: &mut Cur<'_>) {
    let mark = cur.pos();
    let bounded = cur.take_optional_range().is_some();
    let after = cur.pos();
    let followed = bounded
        && cur
            .take_f64()
            .zip(cur.take_f64())
            .is_some_and(|(sine, cosine)| (sine.hypot(cosine) - 1.0).abs() <= UNIT_PAIR_EPSILON);
    cur.set_pos(if followed { after } else { mark });
}

/// How far the hypotenuse of a stored sine and cosine may be from one.
const UNIT_PAIR_EPSILON: f64 = 1.0e-6;

/// Decode the ordered fields of an analytic surface `kind` from its origin
/// through its last geometric scalar (and sense logical when `with_chart` is
/// set) ([spec §6.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#62-analytic-surface-byte-layouts)).
pub(crate) fn parse_analytic_surface(
    kind: &str,
    cur: &mut Cur<'_>,
    with_chart: bool,
) -> Option<(
    cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    bool,
    Option<SupportChart>,
)> {
    let origin = cur.take_position()?;
    Some(match kind {
        "plane" => {
            let normal = cur.take_vector3()?;
            let reference = cur.take_vector3()?;
            let scale = Vector3::from(reference).norm();
            let surface = analytic::plane(origin, normal, reference)?;
            let chart = with_chart
                .then(|| SupportChart::plane(cur.take_bool()?, scale))
                .map(|c| c.ok_or(()))
                .transpose()
                .ok()?;
            (surface, false, chart)
        }
        "cone" => {
            let axis = cur.take_vector3()?;
            let major = cur.take_vector3()?;
            let (ratio, sine, cosine, u_scale) = if with_chart {
                let ratio = cur.take_f64()?;
                cur.take_optional_range()?;
                let sine = cur.take_f64()?;
                let cosine = cur.take_f64()?;
                let u_scale = cur.take_f64()?;
                (ratio, sine, cosine, Some(u_scale))
            } else {
                let ratio = cur.take_f64().unwrap_or(1.0);
                // Short/legacy cone records omit optional bound flags and `u_scale`.
                skip_stated_cone_bounds(cur);
                let sine = cur.take_f64().unwrap_or(0.0);
                let cosine = cur.take_f64().unwrap_or(1.0);
                (ratio, sine, cosine, None)
            };
            let surface = analytic::cone(origin, axis, major, ratio, [sine, cosine])?;
            let chart = with_chart
                .then(|| SupportChart::cone(sine, cosine, ratio, u_scale?, cur.take_bool()?))
                .map(|c| c.ok_or(()))
                .transpose()
                .ok()?;
            (surface, cosine < 0.0, chart)
        }
        "sphere" => {
            let radius = cur.take_f64()?;
            let reference = cur.take_vector3()?;
            let axis = cur.take_vector3()?;
            let surface = analytic::sphere(origin, axis, reference, radius)?;
            let chart = if with_chart {
                Some(SupportChart::sphere(radius, cur.take_bool()?))
            } else {
                None
            };
            (surface, false, chart)
        }
        "torus" => {
            let axis = cur.take_vector3()?;
            let major_radius = cur.take_f64()?;
            let minor_radius = cur.take_f64()?;
            let reference = cur.take_vector3()?;
            let surface = analytic::torus(origin, axis, reference, major_radius, minor_radius)?;
            let chart = if with_chart {
                Some(SupportChart::torus(
                    major_radius,
                    minor_radius,
                    cur.take_bool()?,
                ))
            } else {
                None
            };
            let inward = (minor_radius < 0.0)
                != (major_radius < 0.0 && major_radius.abs() < minor_radius.abs());
            (surface, inward, chart)
        }
        _ => return None,
    })
}

/// Decode the fields of an analytic support `kind` from its origin through its
/// sense logical into the neutral surface and the native chart of the pcurves
/// on it ([spec §6.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#62-analytic-surface-byte-layouts)).
/// The four trailing parameter bounds are not read.
pub(crate) fn analytic_support(
    kind: &str,
    cur: &mut Cur<'_>,
) -> Option<(SurfaceGeometry, SupportChart)> {
    let (surface, _, chart) = parse_analytic_surface(kind, cur, true)?;
    Some((SurfaceGeometry::Solved(surface), chart?))
}

#[derive(Clone)]
pub(super) struct EmbeddedSurfaceWithBounds {
    pub(super) surface: SupportSlot,
    pub(super) chart: Option<SupportChart>,
    pub(super) bounds: [Option<f64>; 4],
}

impl EmbeddedSurfaceWithBounds {
    fn into_curve_support(self, has_pcurve: bool) -> SupportSlot {
        if has_pcurve && self.chart.is_none() {
            SupportSlot::DeclaredOnly
        } else {
            self.surface
        }
    }
}

fn cacheless_support(decoded: DecodedProceduralSurface) -> SupportSlot {
    match decoded.into_parts().0 {
        DecodedProceduralSurfaceDefinition::Helix(construction)
            if construction.chart_is_settled() =>
        {
            SupportSlot::Helix(construction)
        }
        DecodedProceduralSurfaceDefinition::Sum {
            first,
            second,
            basepoint,
            revision_form,
        } => SupportSlot::Sum(Box::new(EmbeddedSumSupport {
            first,
            second,
            basepoint,
            revision_form,
        })),
        DecodedProceduralSurfaceDefinition::Blend {
            supports,
            spine: Some(spine),
            radius_offsets,
            cross_section,
            native: None,
        } if supports.iter().all(Option::is_some) => {
            SupportSlot::Blend(Box::new(EmbeddedBlendSupport {
                supports: *supports,
                spine,
                radius_offsets,
                cross_section,
            }))
        }
        DecodedProceduralSurfaceDefinition::Extrusion {
            directrix,
            parameter_interval,
            direction,
            native_position,
            revision_form: Some(revision_form),
        } if matches!(
            revision_form.cache,
            cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(_)
        ) && revision_form.flags.len() == 1 =>
        {
            SupportSlot::Extrusion(Box::new(EmbeddedExtrusionSupport {
                directrix,
                parameter_interval,
                direction,
                native_position,
                revision_form,
            }))
        }
        _ => SupportSlot::DeclaredOnly,
    }
}

pub(super) fn optional_embedded_surface_with_bounds(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceWithBounds, cadmpeg_core::CodecError>> {
    resolve_support(ctx, take_bounded_support(cur)?, table)
}

fn resolve_support(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    (support, bounds): (StoredSupport<'_>, [Option<f64>; 4]),
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceWithBounds, cadmpeg_core::CodecError>> {
    let (surface, chart) = match support {
        StoredSupport::Absent => (SupportSlot::Absent, Some(SupportChart::Canonical)),
        StoredSupport::Carrier(EmbeddedSupport { surface, chart }) => {
            (SupportSlot::Surface(surface), Some(chart))
        }
        StoredSupport::Scope(scope) => {
            let surface = match named_construction(scope, Some(table)) {
                None => SupportSlot::Absent,
                Some(target) => {
                    let slot = propagate_resource!(spline_support(ctx, target, table).transpose());
                    // A named construction without a solved shape is declared.
                    let declared = scope.alias().map(|_| SupportSlot::DeclaredOnly);
                    slot.or(declared)?
                }
            };
            let chart = if matches!(surface, SupportSlot::Blend(_)) {
                Some(SupportChart::Swapped)
            } else {
                cache_chart(scope, Some(table))
            };
            (surface, chart)
        }
    };
    Some(Ok(EmbeddedSurfaceWithBounds {
        surface,
        chart,
        bounds,
    }))
}

fn spline_support(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    construction: toks::SubtypeScope<'_>,
    table: &SubtypeTable,
) -> Option<Result<SupportSlot, cadmpeg_core::CodecError>> {
    if let Some(surface) = owned_surface_cache_resolving_refs(ctx, construction, table) {
        return Some(surface.map(|surface| {
            SupportSlot::Surface(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                surface,
            )))
        }));
    }
    let tokens = construction.tokens();
    crate::nurbs::proc_surface::procedural_surface_resolving_refs(ctx, tokens, table)
        .map(|decoded| decoded.map(cacheless_support))
}
pub(crate) struct CompoundFields {
    pub(crate) parameters: Range<usize>,
    pub(crate) component_parameters: Range<usize>,
}

pub(crate) fn compound_definition(toks: &[Token]) -> Option<(CompoundDefinition, CompoundFields)> {
    let (marker, _) = toks::find_owned_subtype_marker(toks, &["comp_int_cur"])?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let parameters = cur.take_float_array()?;
    let parameter_fields = cur.pos().checked_sub(parameters.len())?..cur.pos();
    let count = usize::try_from(cur.take_long()?).ok()?;
    if count == 0 {
        return None;
    }
    let mut component_parameters = Vec::new();
    for _ in 0..count {
        component_parameters.push(cur.take_f64()?);
    }
    let fields = CompoundFields {
        parameters: parameter_fields,
        component_parameters: cur.pos().checked_sub(count)?..cur.pos(),
    };
    if !matches!(cur.peek(), Some(Token::True | Token::False)) {
        return None;
    }
    cur.bump();
    let mut components = Vec::new();
    for parameter in component_parameters {
        components.push(cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
            parameter,
            component: cur.take_curve_block()?,
        });
    }
    let definition = CompoundDefinition {
        parameters,
        components,
    };
    Some((definition, fields))
}

pub(crate) fn subset_definition(toks: &[Token]) -> Option<(SubsetDefinition, [usize; 2])> {
    let marker = toks::find_owned_intcurve_subtype(toks, "subset_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    let source = cur.take_curve_block()?;
    let (range, fields) = cur.take_range()?;
    Some(((source, range), fields))
}

pub(crate) struct VectorOffsetFields {
    pub(crate) parameter_range: [usize; 2],
    pub(crate) offset: usize,
}

pub(crate) fn vector_offset_definition(
    toks: &[Token],
) -> Option<(VectorOffsetDefinition, VectorOffsetFields)> {
    let marker = toks::find_owned_intcurve_subtype(toks, "offset_int_cur")?;
    let mut cur = Cur::at(toks, marker.checked_add(2)?);
    cur.take_bool()?;
    let source = cur.take_curve_block()?;
    let fields = VectorOffsetFields {
        parameter_range: [cur.pos(), cur.pos().checked_add(1)?],
        offset: cur.pos().checked_add(2)?,
    };
    let parameter_range = [cur.take_f64()?, cur.take_f64()?];
    let offset = cur.take_vector3()?;
    let first_label = cur.take_str()?;
    let first_code = cur.take_long()?;
    let second_label = cur.take_str()?;
    let second_code = cur.take_long()?;
    if first_label != "source" || second_label != "offset" {
        return None;
    }
    let definition = (
        source,
        parameter_range,
        Vector3::new(
            offset[0] * LEN_TO_MM,
            offset[1] * LEN_TO_MM,
            offset[2] * LEN_TO_MM,
        ),
        cadmpeg_ir::geometry::procedural_curves::VectorOffsetRoles {
            source: first_code,
            offset: second_code,
        },
    );
    Some((definition, fields))
}

pub(crate) struct HelixFields {
    pub(crate) angle_range: [usize; 2],
    pub(crate) frame_vectors: Range<usize>,
    pub(crate) apex_factor: usize,
    pub(crate) axis: usize,
}

pub(crate) fn helix_definition(toks: &[Token]) -> Option<(HelixDefinition, HelixFields)> {
    let (marker, _) = toks::find_owned_subtype_marker(toks, &["helix_int_cur"])?;
    helix_fields(&mut Cur::at(toks, marker.checked_add(2)?))
}

pub(super) fn embedded_cacheless_helix(
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<HelixDefinition> {
    (cur.take_ident()? == "intcurve" && !cur.take_bool()?).then_some(())?;
    let scope = toks::subtype_span(cur.toks(), cur.pos())?;
    cur.set_pos(cur.pos().checked_add(scope.tokens().len())?);
    let scope = named_construction(scope, Some(table))?;
    let mut fields = Cur::at(scope.tokens(), 1);
    (fields.take_ident()? == "helix_int_cur").then_some(())?;
    let (definition, _) = helix_fields(&mut fields)?;
    if !matches!(fields.peek(), Some(Token::SubtypeClose)) {
        for null in ["null_surface", "null_surface", "nullbs", "nullbs"] {
            (fields.take_ident()? == null).then_some(())?;
        }
    }
    (fields.at_scope_end() && !definition.stores_zero_axis()).then_some(definition)
}

fn helix_fields(cur: &mut Cur<'_>) -> Option<(HelixDefinition, HelixFields)> {
    let current_layout = optional_helix_revision(cur)?;
    let (angle_range, range_fields) = cur.take_range()?;
    let fields = HelixFields {
        angle_range: range_fields,
        frame_vectors: cur.pos()..cur.pos().checked_add(4)?,
        apex_factor: cur.pos().checked_add(4)?,
        axis: cur.pos().checked_add(5)?,
    };
    let center = cur.take_position()?;
    let take_frame_vector = |cur: &mut Cur<'_>| {
        if current_layout {
            cur.take_vector3()
        } else {
            cur.take_position()
        }
    };
    let major = take_frame_vector(cur)?;
    let minor = take_frame_vector(cur)?;
    let pitch = take_frame_vector(cur)?;
    let apex_factor = cur.take_f64()?;
    let axis = cur.take_vector3()?;
    let definition = HelixDefinition {
        angle_range,
        center: Point3::new(
            center[0] * LEN_TO_MM,
            center[1] * LEN_TO_MM,
            center[2] * LEN_TO_MM,
        ),
        major: Vector3::new(
            major[0] * LEN_TO_MM,
            major[1] * LEN_TO_MM,
            major[2] * LEN_TO_MM,
        ),
        minor: Vector3::new(
            minor[0] * LEN_TO_MM,
            minor[1] * LEN_TO_MM,
            minor[2] * LEN_TO_MM,
        ),
        pitch: Vector3::new(
            pitch[0] * LEN_TO_MM,
            pitch[1] * LEN_TO_MM,
            pitch[2] * LEN_TO_MM,
        ),
        apex_factor,
        axis: Vector3::new(axis[0], axis[1], axis[2]),
    };
    Some((definition, fields))
}

pub(super) fn optional_helix_revision(cur: &mut Cur<'_>) -> Option<bool> {
    if !matches!(cur.peek(), Some(Token::Long(_))) {
        return Some(false);
    }
    let revision = cur.take_long()?;
    (20_000..=99_999).contains(&revision).then_some(true)
}

/// Four optional U/V parameter bounds following a surface record's first
/// top-level subtype scope, or `None` when the record stores no bound fields.
/// `toks` is the record's payload tokens.
pub fn record_trailing_surface_bounds(toks: &[Token]) -> Option<[Option<f64>; 4]> {
    let mut position = 0usize;
    while toks.get(position).is_some_and(Token::is_payload_ident) {
        position = position.checked_add(1)?;
    }
    if !matches!(toks.get(position), Some(Token::Ref(_))) {
        return None;
    }
    position = position.checked_add(1)?;
    if !matches!(toks.get(position), Some(Token::Long(_))) {
        return None;
    }
    position = position.checked_add(1)?;
    if !matches!(toks.get(position), Some(Token::Ref(_))) {
        return None;
    }
    position = position.checked_add(1)?;
    if !matches!(toks.get(position), Some(Token::True | Token::False)) {
        return None;
    }
    position = position.checked_add(1)?;
    if !matches!(toks.get(position), Some(Token::SubtypeOpen)) {
        return None;
    }
    let scope = toks::subtype_span(toks, position)?.tokens();
    position = position.checked_add(scope.len())?;
    if !matches!(toks.get(position), Some(Token::True | Token::False)) {
        return None;
    }
    let mut cur = Cur::at(toks, position);
    let bounds = cur.take_optional_bounds()?;
    Some(bounds)
}

pub(crate) fn nurbs_curve_parameter_domain(curve: &NurbsCurve) -> Option<[f64; 2]> {
    nurbs_domain_knots(curve.degree(), curve.knots(), curve.pole_rows().count())
}

#[cfg(test)]
mod cache_form_tests {
    use crate::nurbs::toks::Cur;
    use crate::sab::Token;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn conic_extrusion_support_preserves_distinct_parameter_charts() {
        use crate::nurbs::toks::SubtypeTable;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

        let poles = [
            [-2.0, 0.0],
            [-2.0, -1.0],
            [0.0, -1.0],
            [2.0, -1.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [0.0, 1.0],
            [-2.0, 1.0],
            [-2.0, 0.0],
        ];
        let knots = [(-PI, 2), (-FRAC_PI_2, 2), (0.0, 2), (FRAC_PI_2, 2), (PI, 2)];
        for conic in [false, true] {
            for name in ["cyl_spl_sur", "cylsur"] {
                let mut definition = vec![
                    Token::SubtypeOpen,
                    Token::Ident(name.into()),
                    Token::Long(22_800),
                ];
                if conic {
                    definition.extend([
                        Token::Ident("ellipse".into()),
                        Token::Position([0.0; 3]),
                        Token::Vector3([0.0, 0.0, 1.0]),
                        Token::Vector3([2.0, 0.0, 0.0]),
                        Token::Double(0.5),
                    ]);
                } else {
                    definition.extend([
                        Token::Ident("intcurve".into()),
                        Token::False,
                        Token::SubtypeOpen,
                        Token::Ident("exact_int_cur".into()),
                        Token::Ident("nurbs".into()),
                        Token::Long(2),
                        Token::Enum(1),
                        Token::Long(5),
                    ]);
                    for (knot, multiplicity) in knots {
                        definition.extend([Token::Double(knot), Token::Long(multiplicity)]);
                    }
                    for (index, [x, y]) in poles.iter().enumerate() {
                        let weight = if index % 2 == 0 { 1.0 } else { 1.0 / SQRT_2 };
                        definition.extend([
                            Token::Double(*x),
                            Token::Double(*y),
                            Token::Double(0.0),
                            Token::Double(weight),
                        ]);
                    }
                    definition.extend([Token::Double(0.0), Token::SubtypeClose]);
                }
                definition.extend([
                    Token::False,
                    Token::False,
                    Token::Vector3([0.0, 0.0, 1.0]),
                    Token::Position([0.0; 3]),
                    Token::Enum(0),
                    Token::Ident("nurbs".into()),
                    Token::Long(2),
                    Token::Long(1),
                    Token::Enum(1),
                    Token::Enum(0),
                    Token::Enum(0),
                    Token::Enum(0),
                    Token::Long(5),
                    Token::Long(2),
                ]);
                for (knot, multiplicity) in knots {
                    definition.extend([Token::Double(knot), Token::Long(multiplicity)]);
                }
                definition.extend([
                    Token::Double(0.0),
                    Token::Long(1),
                    Token::Double(1.0),
                    Token::Long(1),
                ]);
                for z in [0.0, 1.0] {
                    for (index, [x, y]) in poles.iter().enumerate() {
                        let weight = if index % 2 == 0 { 1.0 } else { 1.0 / SQRT_2 };
                        definition.extend([
                            Token::Double(*x),
                            Token::Double(*y),
                            Token::Double(z),
                            Token::Double(weight),
                        ]);
                    }
                }
                definition.push(Token::Double(0.0));
                definition.extend(std::array::from_fn::<_, 6, _>(|_| Token::Long(0)));
                definition.extend([Token::False, Token::SubtypeClose]);
                let table = SubtypeTable::from_definitions(vec![(definition.clone().into(), 0)]);
                for reference in 0..3 {
                    for has_pcurve in [false, true] {
                        let mut tokens = vec![Token::Ident("spline".into()), Token::False];
                        match reference {
                            0 => tokens.extend(definition.clone()),
                            1 => tokens.extend([
                                Token::SubtypeOpen,
                                Token::Ident("ref".into()),
                                Token::Long(0),
                                Token::SubtypeClose,
                            ]),
                            _ => tokens.extend([
                                Token::SubtypeOpen,
                                Token::Long(0),
                                Token::SubtypeClose,
                            ]),
                        }
                        tokens.extend([Token::False, Token::False, Token::False, Token::False]);
                        let arena = DecodeArena::new();
                        let (ctx, _) =
                            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                                .unwrap();
                        let mut cur = Cur::at(&tokens, 0);
                        let support =
                            super::optional_embedded_surface_with_bounds(&ctx, &mut cur, &table)
                                .unwrap()
                                .unwrap();
                        assert_eq!(cur.pos(), tokens.len());
                        let super::SupportSlot::Surface(geometry) = &support.surface else {
                            panic!("solved extrusion cache");
                        };
                        let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface)) =
                            geometry.solved()
                        else {
                            panic!("rational extrusion cache");
                        };
                        assert_eq!(surface.u_count(), 9);
                        assert_eq!(surface.v_count(), 2);
                        assert_eq!(surface.poles()[0].get(), Point3::new(-20.0, 0.0, 0.0));
                        assert_eq!(support.bounds, [None; 4]);
                        if conic {
                            const MIN_CHART_SEPARATION_MM: f64 = 0.1;
                            let u = -7.0 * PI / 8.0;
                            let cached = cadmpeg_ir::eval::decode::surface_point(
                                &ctx,
                                geometry.solved().unwrap(),
                                u,
                                0.5,
                            )
                            .unwrap()
                            .get();
                            let angular = Point3::new(20.0 * u.cos(), 10.0 * u.sin(), 5.0);
                            assert!(cached.distance(angular) > MIN_CHART_SEPARATION_MM);
                        }
                        let support = support.into_curve_support(has_pcurve);
                        assert_eq!(
                            matches!(support, super::SupportSlot::DeclaredOnly),
                            conic && has_pcurve,
                        );
                        assert_eq!(
                            matches!(support, super::SupportSlot::Surface(_)),
                            !(conic && has_pcurve),
                        );
                        ctx.finish_session().unwrap();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
