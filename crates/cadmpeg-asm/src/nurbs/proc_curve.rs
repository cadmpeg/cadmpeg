// SPDX-License-Identifier: Apache-2.0
//! Procedural curve embedded types, decoders, resolving-ref walkers, and writer-facing patch layouts.

use crate::kernel_header::RefWidth;
use crate::nurbs::blend::{
    decode_optional_rolling_ball_surface, decode_rolling_ball_side, optional_rolling_ball_surface,
    surface_ranges,
};
use crate::nurbs::core::{
    curve_block, decode_curve_block, decode_surface_block, owned_curve_cache_resolving_refs,
    owned_surface_cache_resolving_refs, surface_block,
};
use crate::nurbs::pcurve::{decode_pcurve_block_with_end, pcurve_block_with_end};
use crate::nurbs::proc_surface::{
    decode_nullable_embedded_pcurve, ellipse_to_nurbs, law_formula, nullable_embedded_pcurve,
    EmbeddedLawFormula,
};
use crate::nurbs::reader::{
    normalized, take_bool, take_double_payload, take_float_array_payloads, take_native_ident,
    take_native_string, take_native_vec3, take_range_value, take_tagged_int, Nullable, LEN_TO_MM,
};
use crate::nurbs::subtypes::{
    find_owned_intcurve_subtype, find_owned_subtype_marker, subtype_span,
};
use crate::nurbs::support_chart::{cone_axis_reversed, cone_is_circular_cylinder, SupportChart};
use crate::nurbs::toks::{Cur, SubtypeTable};
use crate::sab::Token;
use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::{
    nurbs::NurbsCurve, pcurve::PcurveNurbs, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, NonNegativeLength, NonZeroLength, PositiveI64, PositiveLength, PositiveReal,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

const EPS_PARAMETER_AGREEMENT: f64 = 1.0e-12;
/// Least sine of the angle between a helix major and minor vector that span a
/// radial plane.
const EPS_HELIX_RADIAL_PLANE_SINE: f64 = 1.0e-10;

macro_rules! propagate_resource {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        }
    };
}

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

/// Native support presence and its optional standalone geometry cache.
#[derive(Clone)]
pub enum SupportSlot {
    /// The native slot has no support.
    Absent,
    /// A valid native support has no standalone geometry cache.
    DeclaredOnly,
    /// The support has a standalone geometry cache.
    Surface(SurfaceGeometry),
}

impl SupportSlot {
    pub(crate) fn into_surface(self) -> Option<SurfaceGeometry> {
        match self {
            Self::Surface(surface) => Some(surface),
            Self::Absent | Self::DeclaredOnly => None,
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

struct RequiredSupportPair {
    surfaces: [SurfaceGeometry; 2],
    pcurves: [PcurveNurbs; 2],
}

fn required_support_pair(cur: &mut Cur<'_>) -> Option<RequiredSupportPair> {
    let first = embedded_support(cur)?;
    let second = embedded_support(cur)?;
    let (mut first_pcurve, first_end) = pcurve_block_with_end(cur.toks(), cur.pos())?;
    cur.set_pos(first_end);
    let (mut second_pcurve, second_end) = pcurve_block_with_end(cur.toks(), cur.pos())?;
    cur.set_pos(second_end);
    first.chart.normalize(&mut first_pcurve)?;
    second.chart.normalize(&mut second_pcurve)?;
    Some(RequiredSupportPair {
        surfaces: [first.surface, second.surface],
        pcurves: [first_pcurve, second_pcurve],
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
    pub light_direction: cadmpeg_ir::units::UnitVector3,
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

    /// The stored axis, or the unit normal `major x minor` of the radial plane
    /// for a record that stores the zero vector.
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

/// The unit vector of `major x minor` for vectors that span a radial plane.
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
    Intersection(EmbeddedIntersection, bool),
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
    procedural_curve_recursive(
        ctx,
        toks,
        table,
        &mut crate::nurbs::toks::SmallSeen::default(),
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

/// [`pcurve_for_selector_with_chart`] with `construction` in place of
/// [`procedural_curve_resolving_refs`] of `toks`.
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
        &mut crate::nurbs::toks::SmallSeen::default(),
    )
}

/// Decodes the procedural curve of one token run.
type DecodeConstruction<'a> =
    dyn Fn() -> Option<Result<DecodedProceduralCurve, cadmpeg_core::CodecError>> + 'a;

fn pcurve_for_selector_recursive(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    slot: usize,
    table: &SubtypeTable,
    construction: &DecodeConstruction<'_>,
    seen: &mut crate::nurbs::toks::SmallSeen,
) -> Option<Result<(PcurveNurbs, bool), cadmpeg_core::CodecError>> {
    let _depth = propagate_resource!(ctx.enter_nested("resolve ASM pcurve reference"));
    // A record-level intcurve wrapper can carry only a compact `{ref N}`
    // scope. Follow that one construction reference before decoding the
    // wrapper. Typed constructions may contain support references, but their
    // own ordered slots remain authoritative and must not be searched here.
    if let Some(index) = direct_subtype_reference(toks) {
        if seen.insert(index) {
            // Not the search refusal the four `for` loops over
            // `subtype_refs` state. This is the single record-level
            // delegation, and the wrapper's own routes below run whenever the
            // delegation yields no pcurve, including when it yields one from a
            // resolvable target. An index the table does not hold takes the
            // same route as a target that states no pcurve.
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
    if let Some(context) = par_int_cur_supports(ctx, toks, Some(table), true) {
        let context = propagate_resource!(context);
        if matches!(
            context.supports.get(slot),
            Some(Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                _
            ))))
        ) {
            if let Some(pcurve) = context.pcurves.get(slot)?.as_ref() {
                return Some(Ok((pcurve.clone(), true)));
            }
        }
    }
    let has_typed_construction = crate::nurbs::toks::owned_construction_subtype(toks).is_some();
    if let Some(decoded) = construction() {
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(error) => return Some(Err(error)),
        };
        if let Some(pcurve) = selected_pcurve(&decoded, slot) {
            let pcurve = pcurve.clone();
            return Some(Ok((pcurve, false)));
        }
        if !matches!(&decoded.construction, ProceduralCurveConstruction::Unknown(kind) if kind == "intcurve")
        {
            // Modern exact curves can carry the same cache-first support
            // context as the surface-related intcurve families. Their
            // construction remains exact, but the pcurve selector still
            // names one of that context's ordered support slots. Parse the
            // context only from the exact-intcurve marker; do not search
            // arbitrary BS2/BS3 blocks in the record.
            if let Some(marker) =
                crate::nurbs::toks::find_owned_intcurve_subtype(toks, "exact_int_cur")
            {
                let mut cur = Cur::at(toks, marker + 2);
                if let Some(context) = cache_first_curve_context(ctx, &mut cur, table) {
                    let context = match context {
                        Ok(context) => context,
                        Err(error) => return Some(Err(error)),
                    };
                    if let Some(pcurve) =
                        selected_support_pcurve(&context.surfaces, &context.pcurves, slot)
                    {
                        let pcurve = pcurve.clone();
                        return Some(Ok((pcurve, false)));
                    }
                }
            }
            return spring_spline_support_pcurve(toks, slot, table)
                .map(|pcurve| Ok((pcurve, false)));
        }
    }
    if has_typed_construction {
        return spring_spline_support_pcurve(toks, slot, table).map(|pcurve| Ok((pcurve, false)));
    }
    (slot == 1)
        .then(|| direct_pcurve_after_curve(toks))?
        .map(|pcurve| Ok((pcurve, true)))
}

/// The pcurve in `slot` of a cache-first spring curve whose support in that
/// slot is a spline that the record names by subtype-table index.
///
/// The record states the pcurve in the parameters of that spline, also when
/// the spline has no decoded carrier and the members after the two pcurves do
/// not read.
fn spring_spline_support_pcurve(
    toks: &[Token],
    slot: usize,
    table: &SubtypeTable,
) -> Option<PcurveNurbs> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "spring_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    PositiveI64::new(cur.take_long()?)?;
    if cur.take_enum()? != 0 {
        return None;
    }
    let (_, end) = curve_block(toks, cur.pos())?;
    cur.set_pos(end);
    cur.take_f64()?;
    let mut spline_supports = [false; 2];
    for spline in &mut spline_supports {
        match cur.take_ident()? {
            "null_surface" => {}
            "spline" => {
                cur.take_bool()?;
                let scope = crate::nurbs::toks::subtype_span(toks, cur.pos())?;
                let [Token::Ident(name), Token::Long(index)] = scope.interior() else {
                    return None;
                };
                if name != "ref" {
                    return None;
                }
                table.span(usize::try_from(*index).ok()?)?;
                cur.set_pos(cur.pos() + scope.tokens().len());
                for _ in 0..4 {
                    cur.take_optional_range_value()?;
                }
                *spline = true;
            }
            _ => return None,
        }
    }
    let pcurves = [
        nullable_embedded_pcurve(&mut cur)?.value(),
        nullable_embedded_pcurve(&mut cur)?.value(),
    ];
    spline_supports.get(slot)?.then_some(())?;
    pcurves.into_iter().nth(slot)?
}

/// Return the sole record-level subtype-table reference of an untyped wrapper.
///
/// A nested reference inside a typed construction is deliberately excluded:
/// its owner has a structural pcurve slot, while an untyped wrapper has no
/// carrier of its own and delegates the complete construction.
fn direct_subtype_reference(toks: &[Token]) -> Option<usize> {
    if crate::nurbs::toks::owned_construction_subtype(toks).is_some() {
        return None;
    }
    let mut depth = 0usize;
    let mut candidate = None;
    for (position, token) in toks.iter().enumerate() {
        match token {
            Token::SubtypeOpen => {
                if depth == 0 {
                    let scope = crate::nurbs::toks::subtype_span(toks, position)?.tokens();
                    let index = match scope {
                        [Token::SubtypeOpen, Token::Long(index), Token::SubtypeClose]
                            if *index >= 0 =>
                        {
                            usize::try_from(*index).ok()
                        }
                        [Token::SubtypeOpen, Token::Ident(name), Token::Long(index), Token::SubtypeClose]
                            if name == "ref" && *index >= 0 =>
                        {
                            usize::try_from(*index).ok()
                        }
                        _ => None,
                    }?;
                    if candidate.replace(index).is_some() {
                        return None;
                    }
                }
                depth += 1;
            }
            Token::SubtypeClose => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    candidate
}

fn selected_support_pcurve<'a>(
    surfaces: &[SupportSlot; 2],
    pcurves: &'a [Option<PcurveNurbs>; 2],
    slot: usize,
) -> Option<&'a PcurveNurbs> {
    match surfaces.get(slot)? {
        SupportSlot::Surface(_) => pcurves.get(slot)?.as_ref(),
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
                SupportSlot::DeclaredOnly | SupportSlot::Surface(_) => {}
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
    let position = crate::nurbs::toks::owned_marker_positions(toks)?
        .into_iter()
        .next()?;
    let (_, end) = curve_block(toks, position)?;
    pcurve_block_with_end(toks, end).map(|(pcurve, _)| pcurve)
}

/// Decode an exact procedural curve construction that has no solved cache.
pub fn cacheless_procedural_curve_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<HelixDefinition, cadmpeg_core::CodecError>> {
    cacheless_procedural_curve_recursive(
        ctx,
        toks,
        table,
        &mut crate::nurbs::toks::SmallSeen::default(),
    )
}

fn cacheless_procedural_curve_recursive(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
    seen: &mut crate::nurbs::toks::SmallSeen,
) -> Option<Result<HelixDefinition, cadmpeg_core::CodecError>> {
    let _depth = propagate_resource!(ctx.enter_nested("resolve ASM cacheless curve reference"));
    if let Some(definition) = helix_definition(toks) {
        return Some(Ok(definition));
    }
    for index in crate::nurbs::toks::subtype_refs(toks) {
        if !seen.insert(index) {
            continue;
        }
        // The doc states what the index means. `docs/formats/asm.md`: "A named
        // `ref N` scope or compact `0x0F LONG N 0x10` scope nested inside a
        // surface, curve, or pcurve body indexes a per-file subtype table, not
        // a byte offset. Each subtype definition -- a `0x0F` opening followed
        // by a `0x0d`/`0x0e` name token other than `ref` -- contributes one
        // table entry in stream order." An index at or beyond the table's
        // length therefore names no definition the stream states. What the
        // decoder does about it is the decoder's decision: the search refuses
        // the stream rather than skipping the reference and reading the one
        // behind it.
        let target = table.span(index)?;
        if let Some(decoded) =
            cacheless_procedural_curve_recursive(ctx, target.tokens(), table, seen)
        {
            return Some(decoded);
        }
    }
    None
}

fn procedural_curve_recursive(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
    seen: &mut crate::nurbs::toks::SmallSeen,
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

    let _depth = propagate_resource!(ctx.enter_nested("resolve ASM procedural curve reference"));
    let owned = crate::nurbs::toks::OwnedDefs::collect(toks)?;
    let mut present = 0_u32;
    for &(_, name) in owned.as_slice() {
        present |= match name {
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
        .flatten();
    let subset = (present & B_SUBSET != 0)
        .then(|| subset_definition(toks))
        .flatten();
    let compound = (present & B_COMPOUND != 0)
        .then(|| compound_definition(toks))
        .flatten();
    // Wrapper constructions serialize their source curves before the record's
    // own cache, so the cache is the last decodable curve block. Every other
    // intcurve opens with its cache — the first block, followed by the fit
    // tolerance; later blocks belong to nested construction machinery
    // (support surfaces, blend spines, progenitors) and are not the carrier.
    let cache_scope = crate::nurbs::toks::cache_scope_from_owned(toks, &owned)?;
    let positions = crate::nurbs::toks::owned_marker_positions(cache_scope)?;
    let solved = if vector_offset.is_some() || subset.is_some() || compound.is_some() {
        positions
            .into_iter()
            .rev()
            .find_map(|position| curve_block(cache_scope, position))
    } else {
        positions
            .into_iter()
            .find_map(|position| curve_block(cache_scope, position))
    };
    if let Some(decoded) = solved {
        let (curve, end) = decoded;
        let cache_fit_tolerance = match cache_scope.get(end) {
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
                        embedded_two_sided_offset(toks)
                            .map(ProceduralCurveConstruction::TwoSidedOffset)
                            .map(Ok)
                    })
                    .flatten()
            })
            .or_else(|| {
                (present & B_INTERSECTION != 0)
                    .then(|| {
                        embedded_intersection(ctx, toks, &curve, table).map(|result| {
                            result.map(|(context, flag)| {
                                ProceduralCurveConstruction::Intersection(context, flag)
                            })
                        })
                    })
                    .flatten()
            })
            .or_else(|| {
                (present & B_THREE_SURF != 0)
                    .then(|| {
                        embedded_three_surface_intersection(toks)
                            .map(ProceduralCurveConstruction::ThreeSurface)
                            .map(Ok)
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
                        embedded_silhouette(toks)
                            .map(ProceduralCurveConstruction::Silhouette)
                            .map(Ok)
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
                        embedded_projection(toks)
                            .map(ProceduralCurveConstruction::Projection)
                            .map(Ok)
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
                        .map(ProceduralCurveConstruction::Helix)
                        .unwrap_or(ProceduralCurveConstruction::Unknown(native_kind)))
                }
            });
        let construction = match construction {
            Ok(construction) => construction,
            Err(error) => return Some(Err(error)),
        };
        return Some(Ok(DecodedProceduralCurve {
            curve,
            construction,
            cache_fit_tolerance,
        }));
    }
    for index in crate::nurbs::toks::subtype_refs(toks) {
        if !seen.insert(index) {
            continue;
        }
        // The doc states what the index means. `docs/formats/asm.md`: "A named
        // `ref N` scope or compact `0x0F LONG N 0x10` scope nested inside a
        // surface, curve, or pcurve body indexes a per-file subtype table, not
        // a byte offset. Each subtype definition -- a `0x0F` opening followed
        // by a `0x0d`/`0x0e` name token other than `ref` -- contributes one
        // table entry in stream order." An index at or beyond the table's
        // length therefore names no definition the stream states. What the
        // decoder does about it is the decoder's decision: the search refuses
        // the stream rather than skipping the reference and reading the one
        // behind it.
        let target = table.span(index)?;
        if let Some(decoded) = procedural_curve_recursive(ctx, target.tokens(), table, seen) {
            return Some(decoded);
        }
    }
    None
}

fn embedded_deformable(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedDeformable, cadmpeg_core::CodecError>> {
    let (marker, _) = crate::nurbs::toks::find_owned_subtype_marker(toks, &["defm_int_cur"])?;
    let mut cur = Cur::at(toks, marker + 2);
    let context = match cache_first_curve_context(ctx, &mut cur, table)? {
        Ok(context) => context,
        Err(error) => return Some(Err(error)),
    };
    let source_start = cur.pos();
    let source = if let Some(curve) = embedded_base_curve_resolving_refs(&mut cur, table) {
        EmbeddedDeformableSource::Curve(curve)
    } else {
        cur.set_pos(source_start);
        (cur.take_ident()? == "intcurve").then_some(())?;
        let flag = cur.take_bool()?;
        let reference = cur.pos();
        matches!(toks.get(reference), Some(Token::SubtypeOpen)).then_some(())?;
        matches!(toks.get(reference + 1), Some(Token::Ident(name)) if name == "ref")
            .then_some(())?;
        let Some(Token::Long(index)) = toks.get(reference + 2) else {
            return None;
        };
        let reference_span = crate::nurbs::toks::subtype_span(toks, reference)?.tokens();
        cur.set_pos(reference + reference_span.len());
        EmbeddedDeformableSource::NativeReference {
            flag,
            index: *index,
        }
    };
    let source_parameter_range = [
        cur.take_optional_range_value()?.value(),
        cur.take_optional_range_value()?.value(),
    ];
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
            let mut leading_vectors = [Vector3::new(0.0, 0.0, 0.0); 4];
            for vector in &mut leading_vectors {
                let value = cur.take_vector3()?;
                *vector = Vector3::new(value[0], value[1], value[2]);
            }
            let leading_parameter = cur.take_f64()?;
            let leading_flags = [cur.take_bool()?, cur.take_bool()?, cur.take_bool()?];
            let value = cur.take_position()?;
            let trailing_point = Point3::new(
                value[0] * LEN_TO_MM,
                value[1] * LEN_TO_MM,
                value[2] * LEN_TO_MM,
            );
            let mut trailing_vectors = [Vector3::new(0.0, 0.0, 0.0); 2];
            for vector in &mut trailing_vectors {
                let value = cur.take_vector3()?;
                *vector = Vector3::new(value[0], value[1], value[2]);
            }
            let frame_parameter = cur.take_f64()?;
            let frame_flags = [cur.take_bool()?, cur.take_bool()?];
            let parameters = [cur.take_f64()?, cur.take_f64()?, cur.take_f64()?];
            let trailing_flags = [
                cur.take_bool()?,
                cur.take_bool()?,
                cur.take_bool()?,
                cur.take_bool()?,
                cur.take_bool()?,
            ];
            let trailing_parameter = cur.take_f64()?;
            let trailing_value = cur.take_long()?;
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

/// Decode one law support surface, mapping the `null_surface` sentinel to an
/// absent side.
fn nullable_law_surface(cur: &mut Cur<'_>) -> Option<Nullable<EmbeddedSupport>> {
    let saved = cur.pos();
    if cur.take_ident() == Some("null_surface") {
        return Some(Nullable::Null);
    }
    cur.set_pos(saved);
    Some(Nullable::Value(embedded_support(cur)?))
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
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "law_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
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
        // Restore any tokens consumed by a partially-matched stamp prefix so
        // the legacy path (and, on its failure, verbatim retention) sees the
        // record from the cache marker rather than mid-prefix.
        cur.set_pos(stamp_start);
    }
    let (_, solved_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(solved_end);
    cur.take_f64()?;
    let supports = [
        nullable_law_surface(&mut cur)?.value(),
        nullable_law_surface(&mut cur)?.value(),
    ];
    let mut pcurves = [
        nullable_embedded_pcurve(&mut cur)?.value(),
        nullable_embedded_pcurve(&mut cur)?.value(),
    ];
    for (pcurve, support) in pcurves.iter_mut().zip(&supports) {
        if let (Some(pcurve), Some(support)) = (pcurve, support) {
            support.chart.normalize(pcurve)?;
        }
    }
    let surfaces = supports.map(|support| support.map(|support| support.surface));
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
        EmbeddedLawCurveLayout::Legacy([cur.take_range_value()?, cur.take_range_value()?])
    };
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let extension = cur.take_long()?;
    let primary = propagate_resource!(law_formula(ctx, &mut cur)?);
    let count = usize::try_from(cur.take_long()?).ok()?;
    if count > 100_000 {
        return None;
    }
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
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "spring_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    if matches!(cur.peek(), Some(Token::Long(_))) {
        let context = match cache_first_curve_context(ctx, &mut cur, table)? {
            Ok(context) => context,
            Err(error) => return Some(Err(error)),
        };
        let direction = cur.take_enum()?;
        return Some(Ok(EmbeddedSpring {
            layout: EmbeddedSpringLayout::CacheFirst {
                context: Box::new(context),
            },
            direction,
        }));
    }
    let mut take_support = || -> Option<Result<_, cadmpeg_core::CodecError>> {
        let saved = cur.pos();
        if cur.take_ident() == Some("null_surface") {
            Some(Ok((
                EmbeddedSpringSupport::Ranges([
                    [cur.take_range_value()?, cur.take_range_value()?],
                    [cur.take_range_value()?, cur.take_range_value()?],
                ]),
                SupportChart::Canonical,
            )))
        } else {
            cur.set_pos(saved);
            let EmbeddedSupport { surface, chart, .. } = embedded_support(&mut cur)?;
            Some(Ok((EmbeddedSpringSupport::Surface(surface), chart)))
        }
    };
    let [(first_support, first_chart), (second_support, second_chart)] = [
        propagate_resource!(take_support()?),
        propagate_resource!(take_support()?),
    ];
    let saved = cur.pos();
    let mut first_pcurve = if cur.take_ident() == Some("nullbs") {
        EmbeddedSpringPcurve::Range([cur.take_range_value()?, cur.take_range_value()?])
    } else {
        cur.set_pos(saved);
        let (pcurve, end) = pcurve_block_with_end(toks, cur.pos())?;
        cur.set_pos(end);
        EmbeddedSpringPcurve::Pcurve(pcurve)
    };
    let saved = cur.pos();
    let second_pcurve = if cur.take_ident() == Some("nullbs") {
        None
    } else {
        cur.set_pos(saved);
        let (pcurve, end) = pcurve_block_with_end(toks, cur.pos())?;
        cur.set_pos(end);
        Some(pcurve)
    };
    if let EmbeddedSpringPcurve::Pcurve(pcurve) = &mut first_pcurve {
        first_chart.normalize(pcurve)?;
    }
    let mut second_pcurve = second_pcurve;
    if let Some(pcurve) = &mut second_pcurve {
        second_chart.normalize(pcurve)?;
    }
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_bool()?;
    let direction = cur.take_enum()?;
    Some(Ok(EmbeddedSpring {
        layout: EmbeddedSpringLayout::ContextFirst {
            supports: Box::new([first_support, second_support]),
            first_pcurve: Box::new(first_pcurve),
            second_pcurve,
            parameter_range,
            discontinuities,
            discontinuity_flag,
        },
        direction,
    }))
}

/// Writable fields in the shared context tail of a `spring_int_cur` subtype.
pub struct SpringPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the boolean after the discontinuity arrays.
    pub discontinuity_flag: usize,
    /// Byte offset of the direction enum.
    pub direction: usize,
}

/// Locate spring context fields by walking the subtype grammar at `int_width`.
pub fn spring_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<SpringPatchLayout> {
    let (marker, name_len) = find_owned_intcurve_subtype(bytes, b"spring_int_cur", int_width)?;
    let mut position = marker + name_len + 3;
    for _ in 0..2 {
        let saved = position;
        if take_native_ident(bytes, &mut position).as_deref() == Some("null_surface") {
            for _ in 0..4 {
                take_double_payload(bytes, &mut position)?;
            }
        } else {
            position = saved;
            decode_embedded_surface(bytes, &mut position, int_width)?;
        }
    }
    let saved = position;
    if take_native_ident(bytes, &mut position).as_deref() == Some("nullbs") {
        take_double_payload(bytes, &mut position)?;
        take_double_payload(bytes, &mut position)?;
    } else {
        position = decode_pcurve_block_with_end(bytes, saved, int_width)?.1;
    }
    let saved = position;
    if take_native_ident(bytes, &mut position).as_deref() != Some("nullbs") {
        position = decode_pcurve_block_with_end(bytes, saved, int_width)?.1;
    }
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let discontinuity_flag = position;
    take_bool(bytes, &mut position)?;
    let direction = position;
    take_tagged_int(bytes, &mut position, 0x15, int_width)?;
    Some(SpringPatchLayout {
        parameter_range,
        discontinuities,
        discontinuity_flag,
        direction,
    })
}

/// Writable radius-law payloads in a rolling-ball blend surface subtype.
pub struct RollingBallPatchLayout {
    /// Byte offsets of the two radius-law doubles.
    pub radii: [usize; 2],
}

/// Writable leading fields in a translational-extrusion surface subtype.
pub struct ExtrusionPatchLayout {
    /// Byte offsets of the two parameter-interval doubles.
    pub parameter_interval: [usize; 2],
    /// Byte offset of the extrusion direction vector.
    pub direction: usize,
    /// Byte offset of the native position triple.
    pub native_position: usize,
}

/// Writable construction fields in a `helix_int_cur` subtype.
pub struct HelixPatchLayout {
    /// Byte offsets of the two angle-range doubles.
    pub angle_range: [usize; 2],
    /// Byte offsets of the four frame vectors.
    pub frame_vectors: [usize; 4],
    /// Byte offset of the apex factor double.
    pub apex_factor: usize,
    /// Byte offset of the axis vector.
    pub axis: usize,
}

/// Writable fields following the source cache in an `offset_int_cur` subtype.
pub struct VectorOffsetPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offset of the offset vector.
    pub offset: usize,
}

/// Writable parameter range following the parent curve in `subset_int_cur`.
pub struct SubsetPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
}

/// Writable parameter arrays in a `comp_int_cur` subtype.
pub struct CompoundPatchLayout {
    /// Byte offsets of the values in the parameter array.
    pub parameters: Vec<usize>,
    /// Byte offsets of the values in the component-parameter array.
    pub component_parameters: Vec<usize>,
}

/// Locate both compound parameter arrays from their native counts.
pub fn compound_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<CompoundPatchLayout> {
    let name = b"comp_int_cur";
    let marker = find_owned_subtype_marker(bytes, &[name], int_width).map(|(marker, _)| marker)?;
    subtype_span(bytes, marker, int_width)?;
    let mut position = marker + name.len() + 3;
    let parameters = take_float_array_payloads(bytes, &mut position, int_width)?;
    let component_count =
        usize::try_from(take_tagged_int(bytes, &mut position, 0x04, int_width)?).ok()?;
    if component_count == 0 {
        return None;
    }
    let mut component_parameters = Vec::new();
    for _ in 0..component_count {
        component_parameters.push(take_double_payload(bytes, &mut position)?);
    }
    Some(CompoundPatchLayout {
        parameters,
        component_parameters,
    })
}

/// Locate the subset range by consuming the subtype-owned parent curve.
pub fn subset_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<SubsetPatchLayout> {
    let name = b"subset_int_cur";
    let marker = find_owned_subtype_marker(bytes, &[name], int_width).map(|(marker, _)| marker)?;
    subtype_span(bytes, marker, int_width)?;
    let mut position = marker + name.len() + 3;
    position = decode_curve_block(bytes, position, int_width)?.end();
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    Some(SubsetPatchLayout { parameter_range })
}

/// Locate vector-offset fields by consuming the wrapper flag and source curve.
pub fn vector_offset_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<VectorOffsetPatchLayout> {
    let name = b"offset_int_cur";
    let marker = find_owned_subtype_marker(bytes, &[name], int_width).map(|(marker, _)| marker)?;
    subtype_span(bytes, marker, int_width)?;
    let mut position = marker + name.len() + 3;
    take_bool(bytes, &mut position)?;
    position = decode_curve_block(bytes, position, int_width)?.end();
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let offset = position + 1;
    take_native_vec3(bytes, &mut position, 0x14)?;
    Some(VectorOffsetPatchLayout {
        parameter_range,
        offset,
    })
}

/// Locate helix fields by consuming the subtype prefix grammar.
pub fn helix_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<HelixPatchLayout> {
    let name = b"helix_int_cur";
    let marker = find_owned_subtype_marker(bytes, &[name], int_width).map(|(marker, _)| marker)?;
    subtype_span(bytes, marker, int_width)?;
    let mut position = marker + name.len() + 3;
    let current_layout = take_optional_helix_revision(bytes, &mut position, int_width)?;
    let take_range_payload = |position: &mut usize| {
        if matches!(bytes.get(*position), Some(0x0a | 0x0b)) {
            *position += 1;
        }
        take_double_payload(bytes, position)
    };
    let angle_range = [
        take_range_payload(&mut position)?,
        take_range_payload(&mut position)?,
    ];
    let mut frame_vectors = [0usize; 4];
    let frame_tags = if current_layout {
        [0x13, 0x14, 0x14, 0x14]
    } else {
        [0x13; 4]
    };
    for (offset, tag) in frame_vectors.iter_mut().zip(frame_tags) {
        *offset = position + 1;
        take_native_vec3(bytes, &mut position, tag)?;
    }
    let apex_factor = take_double_payload(bytes, &mut position)?;
    let axis = position + 1;
    take_native_vec3(bytes, &mut position, 0x14)?;
    Some(HelixPatchLayout {
        angle_range,
        frame_vectors,
        apex_factor,
        axis,
    })
}

/// Locate extrusion fields from the `cyl_spl_sur` subtype header.
pub fn extrusion_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<ExtrusionPatchLayout> {
    let names: [&[u8]; 2] = [b"cyl_spl_sur", b"cylsur"];
    let (start, name_len) = find_owned_subtype_marker(bytes, &names, int_width)
        .map(|(start, name)| (start, name.len()))?;
    subtype_span(bytes, start, int_width)?;
    let mut position = start + name_len + 3;
    let parameter_interval = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let direction = position + 1;
    take_native_vec3(bytes, &mut position, 0x14)?;
    let native_position = position + 1;
    take_native_vec3(bytes, &mut position, 0x13)?;
    Some(ExtrusionPatchLayout {
        parameter_interval,
        direction,
        native_position,
    })
}

/// Locate the rolling-ball radius pair by walking both supports and the slice curve.
pub fn rolling_ball_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<Result<RollingBallPatchLayout, cadmpeg_core::decode::ResourceLimit>> {
    let names: [&[u8]; 6] = [
        b"rb_blend_spl_sur",
        b"rbblnsur",
        b"pipe_spl_sur",
        b"pipesur",
        b"sss_blend_spl_sur",
        b"sssblndsur",
    ];
    let (start, name_len) = find_owned_subtype_marker(bytes, &names, int_width)
        .map(|(start, name)| (start, name.len()))?;
    let span = subtype_span(bytes, start, int_width)?.bytes();
    let payload_start = name_len + 3;
    let radii = (|| {
        let mut position = payload_start;
        take_tagged_int(span, &mut position, 0x04, int_width)?;
        for _ in 0..2 {
            match decode_rolling_ball_side(span, &mut position, int_width)? {
                Ok(_) => {}
                Err(limit) => return Some(Err(limit)),
            }
        }
        position = decode_curve_block(span, position, int_width)?.end();
        Some(Ok([
            start + take_double_payload(span, &mut position)?,
            start + take_double_payload(span, &mut position)?,
        ]))
    })()
    .or_else(|| {
        let mut position = payload_start;
        for _ in 0..2 {
            take_native_string(span, &mut position, int_width)?;
            let support_kind = take_native_ident(span, &mut position)?;
            if !matches!(support_kind.as_str(), "plane" | "sphere" | "cone" | "torus") {
                return None;
            }
            position = decode_surface_block(span, position, int_width)?.end();
        }
        position = decode_curve_block(span, position, int_width)?.end();
        Some(Ok([
            start + take_double_payload(span, &mut position)?,
            start + take_double_payload(span, &mut position)?,
        ]))
    })?;
    Some(radii.map(|radii| RollingBallPatchLayout { radii }))
}

/// Embedded cache-first base curve: a direct NURBS block, an analytic
/// `straight`, or a referenced `intcurve` resolved to its solved cache.
pub(super) fn embedded_base_curve_resolving_refs(
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<NurbsCurve> {
    let toks = cur.toks();
    if let Some(decoded) = curve_block(toks, cur.pos()) {
        let (curve, end) = decoded;
        cur.set_pos(end);
        return Some(curve);
    }
    let saved = cur.pos();
    // Some revision-gated owners omit the redundant `intcurve` identifier and
    // store only its sense followed by the compact subtype-table reference.
    if matches!(cur.peek(), Some(Token::True | Token::False)) {
        cur.take_bool()?;
        let reference = cur.pos();
        if matches!(toks.get(reference), Some(Token::SubtypeOpen)) {
            let scope = crate::nurbs::toks::subtype_span(toks, reference)?;
            if let Some(curve) = owned_curve_cache_resolving_refs(scope, table) {
                cur.set_pos(reference + scope.tokens().len());
                return Some(curve);
            }
        }
        cur.set_pos(saved);
    }
    match cur.take_ident()? {
        "straight" => {
            let origin = cur.take_position()?;
            let direction = cur.take_vector3()?;
            let start = Point3::new(
                origin[0] * LEN_TO_MM,
                origin[1] * LEN_TO_MM,
                origin[2] * LEN_TO_MM,
            );
            let end = Point3::new(
                (origin[0] + direction[0]) * LEN_TO_MM,
                (origin[1] + direction[1]) * LEN_TO_MM,
                (origin[2] + direction[2]) * LEN_TO_MM,
            );
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: vec![start, end],
                },
                false,
            )
            .ok()
        }
        "ellipse" => {
            let center = cur.take_position()?;
            let normal = cur.take_vector3()?;
            let major = cur.take_vector3()?;
            let ratio = cur.take_f64()?;
            ellipse_to_nurbs(center, normal, major, ratio)
        }
        "degenerate_curve" => {
            let point = cur.take_position()?;
            let at = Point3::new(
                point[0] * LEN_TO_MM,
                point[1] * LEN_TO_MM,
                point[2] * LEN_TO_MM,
            );
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: vec![at, at],
                },
                false,
            )
            .ok()
        }
        "intcurve" => {
            cur.take_bool()?;
            let reference = cur.pos();
            let compact_ref = matches!(toks.get(reference), Some(Token::SubtypeOpen))
                && matches!(toks.get(reference + 1), Some(Token::Ident(name)) if name == "ref")
                && matches!(toks.get(reference + 2), Some(Token::Long(_)));
            if !compact_ref {
                if matches!(toks.get(reference), Some(Token::SubtypeOpen)) {
                    // Inline subtype scope: resolve its solved curve cache.
                    let scope = crate::nurbs::toks::subtype_span(toks, reference)?;
                    let curve = owned_curve_cache_resolving_refs(scope, table)?;
                    cur.set_pos(reference + scope.tokens().len());
                    return Some(curve);
                }
                cur.set_pos(saved);
                return None;
            }
            let Some(Token::Long(index)) = toks.get(reference + 2) else {
                return None;
            };
            let index = usize::try_from(*index).ok()?;
            let reference_span = crate::nurbs::toks::subtype_span(toks, reference)?.tokens();
            cur.set_pos(reference + reference_span.len());
            table
                .span(index)
                .and_then(|target| owned_curve_cache_resolving_refs(target, table))
        }
        _ => {
            cur.set_pos(saved);
            None
        }
    }
}

fn embedded_surface_offset(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceOffset, cadmpeg_core::CodecError>> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "off_surf_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    if matches!(cur.peek(), Some(Token::Long(_))) {
        let context = match cache_first_curve_context(ctx, &mut cur, table)? {
            Ok(context) => context,
            Err(error) => return Some(Err(error)),
        };
        let base_u_range = [
            cur.take_optional_range_value()?.value()?,
            cur.take_optional_range_value()?.value()?,
        ];
        let base_v_range = [
            cur.take_optional_range_value()?.value()?,
            cur.take_optional_range_value()?.value()?,
        ];
        let base = embedded_base_curve_resolving_refs(&mut cur, table)?;
        let base_endpoints = [
            cur.take_optional_range_value()?.value(),
            cur.take_optional_range_value()?.value(),
        ];
        let base_range = [
            cur.take_optional_range_value()?.value()?,
            cur.take_optional_range_value()?.value()?,
        ];
        return Some(Ok(EmbeddedSurfaceOffset {
            layout: EmbeddedSurfaceOffsetLayout::CacheFirst {
                context: Box::new(context),
                base_endpoints,
            },
            base_u_range,
            base_v_range,
            base,
            base_range,
            distance: cur.take_f64()? * LEN_TO_MM,
            shift: cur.take_f64()?,
            scale: cur.take_f64()?,
        }));
    }
    let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_bool()?;
    let base_u_range = [cur.take_range_value()?, cur.take_range_value()?];
    let base_v_range = [cur.take_range_value()?, cur.take_range_value()?];
    let (base, base_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(base_end);
    let base_range = [cur.take_range_value()?, cur.take_range_value()?];
    Some(Ok(EmbeddedSurfaceOffset {
        layout: EmbeddedSurfaceOffsetLayout::ContextFirst {
            context: Box::new(EmbeddedIntersection {
                surfaces: surfaces.map(SupportSlot::Surface),
                pcurves: pcurves.map(Some),
                parameter_range,
                discontinuities,
            }),
            discontinuity_flag,
        },
        base_u_range,
        base_v_range,
        base,
        base_range,
        distance: cur.take_f64()? * LEN_TO_MM,
        shift: cur.take_f64()?,
        scale: cur.take_f64()?,
    }))
}

/// Writable scalar fields in an `off_surf_int_cur` subtype.
pub struct SurfaceOffsetPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the boolean after the discontinuity arrays.
    pub discontinuity_flag: usize,
    /// Byte offsets of the two base-surface U-range doubles.
    pub base_u_range: [usize; 2],
    /// Byte offsets of the two base-surface V-range doubles.
    pub base_v_range: [usize; 2],
    /// Byte offsets of the two base-curve range doubles.
    pub base_range: [usize; 2],
    /// Byte offset of the offset-distance double.
    pub distance: usize,
    /// Byte offset of the shift double.
    pub shift: usize,
    /// Byte offset of the scale double.
    pub scale: usize,
}

/// Locate surface-offset fields by walking supports and the base curve.
pub fn surface_offset_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<SurfaceOffsetPatchLayout> {
    let (marker, name_len) = find_owned_intcurve_subtype(bytes, b"off_surf_int_cur", int_width)?;
    let mut position = marker + name_len + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let discontinuity_flag = position;
    take_bool(bytes, &mut position)?;
    let base_u_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let base_v_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    position = decode_curve_block(bytes, position, int_width)?.end();
    let base_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let distance = take_double_payload(bytes, &mut position)?;
    let shift = take_double_payload(bytes, &mut position)?;
    let scale = take_double_payload(bytes, &mut position)?;
    Some(SurfaceOffsetPatchLayout {
        parameter_range,
        discontinuities,
        discontinuity_flag,
        base_u_range,
        base_v_range,
        base_range,
        distance,
        shift,
        scale,
    })
}

/// Draft factor of the marker template, replaced by the native tail value.
const ZERO_DRAFT_FACTOR: cadmpeg_ir::scalar::FiniteReal = cadmpeg_ir::scalar::FiniteReal::ZERO;

fn embedded_silhouette(toks: &[Token]) -> Option<EmbeddedSilhouette> {
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    let names = [
        ("silh_int_cur", SilhouetteKind::Standard {}),
        ("para_silh_int_cur", SilhouetteKind::Parametric {}),
        ("parasil", SilhouetteKind::Parametric {}),
        (
            "taper_silh_int_cur",
            SilhouetteKind::Taper {
                draft_factor: ZERO_DRAFT_FACTOR,
            },
        ),
    ];
    let candidates: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
    let (marker, name) = crate::nurbs::toks::find_owned_subtype_marker(toks, &candidates)?;
    let mut silhouette = names
        .iter()
        .find_map(|(candidate, silhouette)| (*candidate == name).then(|| silhouette.clone()))?;
    let mut cur = Cur::at(toks, marker + 2);
    let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let cast_surface = embedded_surface(&mut cur)?;
    let light = cur.take_vector3()?;
    let light_direction = normalized(light)?;
    if matches!(silhouette, SilhouetteKind::Taper { .. }) {
        silhouette = SilhouetteKind::Taper {
            draft_factor: cadmpeg_ir::scalar::FiniteReal::new(cur.take_f64()?)?,
        };
    }
    Some(EmbeddedSilhouette {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        silhouette,
        cast_surface,
        light_direction,
    })
}

/// Writable light and optional taper fields in a silhouette subtype.
pub struct SilhouettePatchLayout {
    /// Byte offset of the light-direction vector.
    pub light_direction: usize,
    /// Byte offset of the draft-factor double, for tapered silhouettes.
    pub draft_factor: Option<usize>,
}

/// Locate silhouette fields by walking its context and cast surface.
pub fn silhouette_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
    silhouette: &cadmpeg_ir::geometry::surface_curves::SilhouetteKind,
) -> Option<SilhouettePatchLayout> {
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    let (names, tapered): (&[&[u8]], bool) = match silhouette {
        SilhouetteKind::Standard {} => (&[b"silh_int_cur"], false),
        SilhouetteKind::Parametric {} => (&[b"para_silh_int_cur", b"parasil"], false),
        SilhouetteKind::Taper { .. } => (&[b"taper_silh_int_cur"], true),
    };
    let (marker, name) = find_owned_subtype_marker(bytes, names, int_width)?;
    let mut position = marker + name.len() + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    take_double_payload(bytes, &mut position)?;
    take_double_payload(bytes, &mut position)?;
    for _ in 0..3 {
        take_float_array_payloads(bytes, &mut position, int_width)?;
    }
    decode_embedded_surface(bytes, &mut position, int_width)?;
    (*bytes.get(position)? == 0x14).then_some(())?;
    let light_direction = position + 1;
    bytes.get(light_direction..light_direction + 24)?;
    position = light_direction + 24;
    let draft_factor = if tapered {
        Some(take_double_payload(bytes, &mut position)?)
    } else {
        None
    };
    Some(SilhouettePatchLayout {
        light_direction,
        draft_factor,
    })
}

fn embedded_surface_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceCurve, cadmpeg_core::CodecError>> {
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
    let (marker, name) = crate::nurbs::toks::find_owned_subtype_marker(toks, &candidates)?;
    let family = names
        .iter()
        .find_map(|(candidate, family)| (*candidate == name).then_some(*family))?;
    let position = marker + 2;
    context_first_surface_curve(toks, position, family)
        .map(Ok)
        .or_else(|| cache_first_surface_curve(ctx, toks, position, family, table))
}

/// Decode a form-2 `par_int_cur` scope into the curve it denotes.
///
/// Form 2 replaces the solved cache and its fit tolerance with a bool-gated
/// curve interval and a closed-form enum; the members from the supports onward
/// are the shared cache-first context. The construction is therefore the
/// occupied support surface restricted to the parameter curve in the matching
/// slot.
///
/// Only a pcurve that holds one surface parameter constant across the support's
/// whole domain in the other is decoded: that restriction is exactly a NURBS
/// curve of the support's degree over the support's knot vector. Any other
/// pcurve denotes a curve a NURBS cache can only approximate, so it is refused.
pub fn decode_par_int_cur_isoline(
    scope: &[u8],
    int_width: RefWidth,
) -> Option<Result<NurbsCurve, cadmpeg_core::decode::ResourceLimit>> {
    let names: [&[u8]; 2] = [b"par_int_cur", b"parcur"];
    let (start, name) = find_owned_subtype_marker(scope, &names, int_width)?;
    let mut position = start + name.len() + 3;
    (take_tagged_int(scope, &mut position, 0x04, int_width)? > 0).then_some(())?;
    (take_tagged_int(scope, &mut position, 0x15, int_width)? == 2).then_some(())?;
    take_range_value(scope, &mut position)?;
    take_range_value(scope, &mut position)?;
    take_tagged_int(scope, &mut position, 0x15, int_width)?;
    let supports = [
        decode_optional_rolling_ball_surface(scope, &mut position, int_width)?
            .value()
            .map(|support| support.surface),
        decode_optional_rolling_ball_surface(scope, &mut position, int_width)?
            .value()
            .map(|support| support.surface),
    ];
    let pcurves = [
        decode_nullable_embedded_pcurve(scope, &mut position, int_width)?.value(),
        decode_nullable_embedded_pcurve(scope, &mut position, int_width)?.value(),
    ];
    // The support-slot selector puts the parametric support and its parameter
    // curve in the same slot and nulls the other; a support without its pcurve,
    // or two occupied slots, is not this construction.
    let occupied: Vec<usize> = (0..2)
        .filter(|slot| supports[*slot].is_some() || pcurves[*slot].is_some())
        .collect();
    let [slot] = occupied.as_slice() else {
        return None;
    };
    let (Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support))), Some(pcurve)) =
        (&supports[*slot], &pcurves[*slot])
    else {
        return None;
    };
    surface_isoline_along(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        support,
        pcurve,
    )
    .transpose()
}

/// Decode a form-1 or form-2 `par_int_cur` scope into the curve it denotes.
/// Token-space counterpart of [`decode_par_int_cur_isoline`], extended with
/// analytic support isolines and planar linear pcurves.
pub(crate) fn par_int_cur_isoline(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &[Token],
    reference_context: Option<&SubtypeTable>,
) -> Option<Result<NurbsCurve, cadmpeg_core::CodecError>> {
    let ParametricCurveSupports { supports, pcurves } =
        propagate_resource!(par_int_cur_supports(ctx, scope, reference_context, false)?);
    // The support-slot selector puts the parametric support and its parameter
    // curve in the same slot and nulls the other; a support without its pcurve,
    // or two occupied slots, is not this construction.
    let occupied: Vec<usize> = (0..2)
        .filter(|slot| supports[*slot].is_some() || pcurves[*slot].is_some())
        .collect();
    let [slot] = occupied.as_slice() else {
        return None;
    };
    let (Some(SurfaceGeometry::Solved(support)), Some(pcurve)) =
        (&supports[*slot], &pcurves[*slot])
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

/// Embedded support surfaces, normalized pcurves, and optional parameter range
/// extracted from a cacheless procedural `intcurve` construction.
#[derive(Clone)]
pub(crate) struct CachelessCurveSupports {
    pub(crate) surfaces: [Option<SurfaceGeometry>; 2],
    pub(crate) pcurves: [Option<PcurveNurbs>; 2],
    pub(crate) parameter_range: Option<[f64; 2]>,
}

/// Extract embedded support surfaces and pcurves from a cacheless procedural
/// `intcurve` record, following subtype-table references.
pub(crate) fn cacheless_curve_supports_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<CachelessCurveSupports, cadmpeg_core::CodecError>> {
    cacheless_curve_supports_recursive(
        ctx,
        toks,
        table,
        &mut crate::nurbs::toks::SmallSeen::default(),
    )
}

fn cacheless_curve_supports_recursive(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
    seen: &mut crate::nurbs::toks::SmallSeen,
) -> Option<Result<CachelessCurveSupports, cadmpeg_core::CodecError>> {
    let _depth = propagate_resource!(ctx.enter_nested("resolve ASM cacheless curve supports"));
    if let Some(supports) = cacheless_curve_supports(ctx, toks, table) {
        return Some(supports);
    }
    for index in crate::nurbs::toks::subtype_refs(toks) {
        if !seen.insert(index) {
            continue;
        }
        let target = table.span(index)?;
        if let Some(decoded) = cacheless_curve_supports_recursive(ctx, target.tokens(), table, seen)
        {
            return Some(decoded);
        }
    }
    None
}

fn cacheless_curve_supports(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<Result<CachelessCurveSupports, cadmpeg_core::CodecError>> {
    let (marker, name) = crate::nurbs::toks::find_owned_subtype_marker(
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
    let mut cur = Cur::at(toks, marker + 2);
    // Cache-first forms begin with a positive revision integer and a leading
    // cache-form enum (1 = summary, 2 = parameterization without a solved cache).
    if matches!(cur.peek(), Some(Token::Long(rev)) if *rev > 0) {
        cur.take_long()?;
        let cache_enum = cur.take_enum()?;
        let cache_interval = match cache_enum {
            1 => {
                cur.take_long()?;
                cur.take_long()?;
                let lo = cur.take_f64()?;
                let hi = cur.take_f64()?;
                cur.take_f64()?;
                cur.take_enum()?;
                (lo.is_finite() && hi.is_finite()).then_some([lo, hi])
            }
            2 => {
                let lo = cur.take_optional_range_value()?.value();
                let hi = cur.take_optional_range_value()?.value();
                cur.take_enum()?;
                lo.zip(hi).map(|(a, b)| [a, b])
            }
            _ => return None,
        };
        let first =
            propagate_resource!(optional_embedded_surface_with_bounds(ctx, &mut cur, table)?);
        let second =
            propagate_resource!(optional_embedded_surface_with_bounds(ctx, &mut cur, table)?);
        let mut pcurves = [
            nullable_embedded_pcurve(&mut cur)?.value(),
            nullable_embedded_pcurve(&mut cur)?.value(),
        ];
        for (pcurve, chart) in pcurves.iter_mut().zip([first.chart, second.chart]) {
            if let Some(pcurve) = pcurve {
                chart.normalize(pcurve)?;
            }
        }
        let solved_range = [
            cur.take_optional_range_value()?.value(),
            cur.take_optional_range_value()?.value(),
        ];
        let parameter_range = solved_range[0]
            .zip(solved_range[1])
            .map(|(a, b)| [a, b])
            .or(cache_interval);
        let surfaces = [
            first
                .into_curve_support(pcurves[0].is_some())
                .into_surface(),
            second
                .into_curve_support(pcurves[1].is_some())
                .into_surface(),
        ];
        return Some(Ok(CachelessCurveSupports {
            surfaces,
            pcurves,
            parameter_range,
        }));
    }
    match name {
        "off_int_cur" | "offintcur" => {
            let supports = [
                optional_embedded_surface(&mut cur)?.value(),
                optional_embedded_surface(&mut cur)?.value(),
            ];
            let mut pcurves = [
                optional_pcurve(&mut cur)?.value(),
                optional_pcurve(&mut cur)?.value(),
            ];
            for (pcurve, support) in pcurves.iter_mut().zip(&supports) {
                if let (Some(pcurve), Some(support)) = (pcurve, support) {
                    support.chart.normalize(pcurve)?;
                }
            }
            let parameter_range = Some([cur.take_range_value()?, cur.take_range_value()?]);
            Some(Ok(CachelessCurveSupports {
                surfaces: supports.map(|s| s.map(|s| s.surface)),
                pcurves,
                parameter_range,
            }))
        }
        "spring_int_cur" | "blndsprngcur" => {
            let mut take_support = || -> Option<(Option<SurfaceGeometry>, SupportChart)> {
                let saved = cur.pos();
                if cur.take_ident() == Some("null_surface") {
                    for _ in 0..4 {
                        cur.take_range_value()?;
                    }
                    Some((None, SupportChart::Canonical))
                } else {
                    cur.set_pos(saved);
                    let EmbeddedSupport { surface, chart, .. } = embedded_support(&mut cur)?;
                    Some((Some(surface), chart))
                }
            };
            let [(s0, c0), (s1, c1)] = [take_support()?, take_support()?];
            let saved = cur.pos();
            let p0 = if cur.take_ident() == Some("nullbs") {
                cur.take_range_value()?;
                cur.take_range_value()?;
                None
            } else {
                cur.set_pos(saved);
                let (mut p, end) = pcurve_block_with_end(toks, cur.pos())?;
                cur.set_pos(end);
                c0.normalize(&mut p)?;
                Some(p)
            };
            let saved = cur.pos();
            let p1 = if cur.take_ident() == Some("nullbs") {
                None
            } else {
                cur.set_pos(saved);
                let (mut p, end) = pcurve_block_with_end(toks, cur.pos())?;
                cur.set_pos(end);
                c1.normalize(&mut p)?;
                Some(p)
            };
            let parameter_range = Some([cur.take_range_value()?, cur.take_range_value()?]);
            Some(Ok(CachelessCurveSupports {
                surfaces: [s0, s1],
                pcurves: [p0, p1],
                parameter_range,
            }))
        }
        "law_int_cur" | "lawintcur" | "exact_int_cur" | "exactcur" | "defm_int_cur" => None,
        _ => {
            let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
            let parameter_range = Some([cur.take_range_value()?, cur.take_range_value()?]);
            Some(Ok(CachelessCurveSupports {
                surfaces: surfaces.map(Some),
                pcurves: pcurves.map(Some),
                parameter_range,
            }))
        }
    }
}

/// Build an exact degree-1 NURBS line segment over `[domain[0], domain[1]]`.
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

/// Build an exact degree-2 rational NURBS arc for `C(theta) = center + cos(theta)*major + sin(theta)*minor`
/// as `theta` sweeps linearly from `theta0` to `theta1` over `[domain[0], domain[1]]`.
pub(crate) fn exact_conic_arc_nurbs(
    center: Point3,
    major: Vector3,
    minor: Vector3,
    theta0: f64,
    theta1: f64,
    domain: [f64; 2],
) -> Option<NurbsCurve> {
    const EPS_CONIC_ARC_MIN: f64 = 1.0e-12;
    if !(domain[0].is_finite()
        && domain[1].is_finite()
        && domain[0] < domain[1]
        && theta0.is_finite()
        && theta1.is_finite())
    {
        return None;
    }
    let delta = theta1 - theta0;
    if !delta.is_finite() || delta.abs() <= EPS_CONIC_ARC_MIN {
        return None;
    }
    let spans = (1_usize..=16).find(|&k| {
        f64::from(u32::try_from(k).unwrap_or(16)) * std::f64::consts::FRAC_PI_2
            >= delta.abs() - EPS_CONIC_ARC_MIN
    })?;
    let span_angle = delta / f64::from(u32::try_from(spans).ok()?);
    let half_angle = 0.5 * span_angle;
    let w_mid = cadmpeg_ir::scalar::NonZeroReal::new(half_angle.cos())?;
    let w_end = cadmpeg_ir::scalar::NonZeroReal::ONE;
    let eval = |angle: f64| {
        let (s, c) = angle.sin_cos();
        Point3::new(
            center.x + c * major.x + s * minor.x,
            center.y + c * major.y + s * minor.y,
            center.z + c * major.z + s * minor.z,
        )
    };
    let mut poles = Vec::with_capacity(2 * spans + 1);
    let mut knots = Vec::with_capacity(2 * spans + 4);
    knots.push(domain[0]);
    knots.push(domain[0]);
    knots.push(domain[0]);
    poles.push(cadmpeg_ir::geometry::nurbs::WeightedPole3 {
        point: eval(theta0),
        weight: w_end,
    });
    let span_count = f64::from(u32::try_from(spans).ok()?);
    for k in 0..spans {
        let a = theta0 + span_angle * f64::from(u32::try_from(k).ok()?);
        let b = theta0 + span_angle * f64::from(u32::try_from(k + 1).ok()?);
        let mid = 0.5 * (a + b);
        let (sm, cm) = mid.sin_cos();
        let inv_w = 1.0 / w_mid.get();
        poles.push(cadmpeg_ir::geometry::nurbs::WeightedPole3 {
            point: Point3::new(
                center.x + (cm * major.x + sm * minor.x) * inv_w,
                center.y + (cm * major.y + sm * minor.y) * inv_w,
                center.z + (cm * major.z + sm * minor.z) * inv_w,
            ),
            weight: w_mid,
        });
        poles.push(cadmpeg_ir::geometry::nurbs::WeightedPole3 {
            point: eval(b),
            weight: w_end,
        });
        let knot = if k + 1 == spans {
            domain[1]
        } else {
            domain[0]
                + (domain[1] - domain[0]) * (f64::from(u32::try_from(k + 1).ok()?) / span_count)
        };
        knots.push(knot);
        knots.push(knot);
    }
    knots.push(domain[1]);
    NurbsCurve::new(
        2,
        knots,
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points: poles },
        false,
    )
    .ok()
}

/// Exact 3D curve of a linear 2-pole pcurve along an analytic surface (plane
/// line, or constant-parameter ruling / circle / ellipse on cylinder, cone,
/// sphere, or torus).
pub(crate) fn analytic_surface_isoline_along(
    support: &SolvedSurfaceGeometry,
    pcurve: &PcurveNurbs,
) -> Option<NurbsCurve> {
    let poles = pcurve.pole_rows();
    if pcurve.degree() != 1 || poles.count() != 2 || poles.weight_at(0).is_some() {
        return None;
    }
    let start = poles.point_at(0)?.get();
    let end = poles.point_at(1)?.get();
    let domain = [*pcurve.knots().first()?, *pcurve.knots().last()?];
    if !(domain[0].is_finite() && domain[1].is_finite() && domain[0] < domain[1]) {
        return None;
    }
    match support {
        SolvedSurfaceGeometry::Plane(plane) => {
            let u_axis = *plane.frame().reference().as_raw();
            let v_axis = plane.frame().axis().as_raw().cross(u_axis);
            let origin = plane.origin().get();
            let at = |u: f64, v: f64| {
                Point3::new(
                    origin.x + u * u_axis.x + v * v_axis.x,
                    origin.y + u * u_axis.y + v * v_axis.y,
                    origin.z + u * u_axis.z + v * v_axis.z,
                )
            };
            exact_line_nurbs(at(start.u, start.v), at(end.u, end.v), domain)
        }
        SolvedSurfaceGeometry::Cylinder(cyl) => {
            let axis = *cyl.frame().axis().as_raw();
            let ref_dir = *cyl.frame().reference().as_raw();
            let v_dir = axis.cross(ref_dir);
            let r = cyl.radius().get();
            let origin = cyl.origin().get();
            if agree(start.u, end.u, std::f64::consts::TAU) {
                let (su, cu) = start.u.sin_cos();
                let at = |v: f64| {
                    Point3::new(
                        origin.x + r * (cu * ref_dir.x + su * v_dir.x) + v * axis.x,
                        origin.y + r * (cu * ref_dir.y + su * v_dir.y) + v * axis.y,
                        origin.z + r * (cu * ref_dir.z + su * v_dir.z) + v * axis.z,
                    )
                };
                exact_line_nurbs(at(start.v), at(end.v), domain)
            } else if agree(start.v, end.v, start.v.abs().max(end.v.abs()).max(1.0)) {
                let center = Point3::new(
                    origin.x + start.v * axis.x,
                    origin.y + start.v * axis.y,
                    origin.z + start.v * axis.z,
                );
                let major = Vector3::new(r * ref_dir.x, r * ref_dir.y, r * ref_dir.z);
                let minor = Vector3::new(r * v_dir.x, r * v_dir.y, r * v_dir.z);
                exact_conic_arc_nurbs(center, major, minor, start.u, end.u, domain)
            } else {
                None
            }
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let axis = *cone.frame().axis().as_raw();
            let ref_dir = *cone.frame().reference().as_raw();
            let v_dir = axis.cross(ref_dir);
            let origin = cone.origin().get();
            let tan_half = cone.half_angle().get().tan();
            let base_r = cone.radius().get();
            let ratio = cone.ratio().get();
            if agree(start.u, end.u, std::f64::consts::TAU) {
                let (su, cu) = start.u.sin_cos();
                let at = |v: f64| {
                    let lr = base_r + v * tan_half;
                    Point3::new(
                        origin.x + lr * (cu * ref_dir.x + ratio * su * v_dir.x) + v * axis.x,
                        origin.y + lr * (cu * ref_dir.y + ratio * su * v_dir.y) + v * axis.y,
                        origin.z + lr * (cu * ref_dir.z + ratio * su * v_dir.z) + v * axis.z,
                    )
                };
                exact_line_nurbs(at(start.v), at(end.v), domain)
            } else if agree(start.v, end.v, start.v.abs().max(end.v.abs()).max(1.0)) {
                let lr = base_r + start.v * tan_half;
                let center = Point3::new(
                    origin.x + start.v * axis.x,
                    origin.y + start.v * axis.y,
                    origin.z + start.v * axis.z,
                );
                let major = Vector3::new(lr * ref_dir.x, lr * ref_dir.y, lr * ref_dir.z);
                let minor = Vector3::new(
                    lr * ratio * v_dir.x,
                    lr * ratio * v_dir.y,
                    lr * ratio * v_dir.z,
                );
                exact_conic_arc_nurbs(center, major, minor, start.u, end.u, domain)
            } else {
                None
            }
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let axis = *sphere.frame().axis().as_raw();
            let ref_dir = *sphere.frame().reference().as_raw();
            let v_dir = axis.cross(ref_dir);
            let r = sphere.radius().get();
            let center = sphere.center().get();
            if agree(start.u, end.u, std::f64::consts::TAU) {
                let (su, cu) = start.u.sin_cos();
                let radial = Vector3::new(
                    r * (cu * ref_dir.x + su * v_dir.x),
                    r * (cu * ref_dir.y + su * v_dir.y),
                    r * (cu * ref_dir.z + su * v_dir.z),
                );
                let minor = Vector3::new(r * axis.x, r * axis.y, r * axis.z);
                exact_conic_arc_nurbs(center, radial, minor, start.v, end.v, domain)
            } else if agree(start.v, end.v, std::f64::consts::PI) {
                let (sv, cv) = start.v.sin_cos();
                let ring_r = r * cv;
                let ring_center = Point3::new(
                    center.x + r * sv * axis.x,
                    center.y + r * sv * axis.y,
                    center.z + r * sv * axis.z,
                );
                let major =
                    Vector3::new(ring_r * ref_dir.x, ring_r * ref_dir.y, ring_r * ref_dir.z);
                let minor = Vector3::new(ring_r * v_dir.x, ring_r * v_dir.y, ring_r * v_dir.z);
                exact_conic_arc_nurbs(ring_center, major, minor, start.u, end.u, domain)
            } else {
                None
            }
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let (u0, v0, u1, v1) = if torus.parameter_frame_reversed() {
                (
                    start.u + std::f64::consts::PI,
                    std::f64::consts::PI - start.v,
                    end.u + std::f64::consts::PI,
                    std::f64::consts::PI - end.v,
                )
            } else {
                (start.u, start.v, end.u, end.v)
            };
            let axis = *torus.frame().axis().as_raw();
            let ref_dir = *torus.frame().reference().as_raw();
            let v_dir = axis.cross(ref_dir);
            let center = torus.center().get();
            let major_r = torus.major_radius().get();
            let minor_r = torus.minor_radius().get();
            if agree(u0, u1, std::f64::consts::TAU) {
                let (su, cu) = u0.sin_cos();
                let radial_unit = Vector3::new(
                    cu * ref_dir.x + su * v_dir.x,
                    cu * ref_dir.y + su * v_dir.y,
                    cu * ref_dir.z + su * v_dir.z,
                );
                let tube_center = Point3::new(
                    center.x + major_r * radial_unit.x,
                    center.y + major_r * radial_unit.y,
                    center.z + major_r * radial_unit.z,
                );
                let major = Vector3::new(
                    minor_r * radial_unit.x,
                    minor_r * radial_unit.y,
                    minor_r * radial_unit.z,
                );
                let minor = Vector3::new(minor_r * axis.x, minor_r * axis.y, minor_r * axis.z);
                exact_conic_arc_nurbs(tube_center, major, minor, v0, v1, domain)
            } else if agree(v0, v1, std::f64::consts::TAU) {
                let (sv, cv) = v0.sin_cos();
                let ring_r = major_r + minor_r * cv;
                let ring_center = Point3::new(
                    center.x + minor_r * sv * axis.x,
                    center.y + minor_r * sv * axis.y,
                    center.z + minor_r * sv * axis.z,
                );
                let major =
                    Vector3::new(ring_r * ref_dir.x, ring_r * ref_dir.y, ring_r * ref_dir.z);
                let minor = Vector3::new(ring_r * v_dir.x, ring_r * v_dir.y, ring_r * v_dir.z);
                exact_conic_arc_nurbs(ring_center, major, minor, u0, u1, domain)
            } else {
                None
            }
        }
        _ => None,
    }
}

struct ParametricCurveSupports {
    supports: [Option<SurfaceGeometry>; 2],
    pcurves: [Option<PcurveNurbs>; 2],
}

fn par_int_cur_supports(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &[Token],
    reference_context: Option<&SubtypeTable>,
    summary_only: bool,
) -> Option<Result<ParametricCurveSupports, cadmpeg_core::CodecError>> {
    let (start, _) =
        crate::nurbs::toks::find_owned_subtype_marker(scope, &["par_int_cur", "parcur"])?;
    let mut cur = Cur::at(scope, start + 2);
    (cur.take_long()? > 0).then_some(())?;
    match (cur.take_enum()?, summary_only) {
        (1, _) => {
            cur.take_long()?;
            cur.take_long()?;
            cur.take_f64()?;
            cur.take_f64()?;
            cur.take_f64()?;
        }
        (2, false) => {
            cur.take_range_value()?;
            cur.take_range_value()?;
        }
        _ => return None,
    }
    cur.take_enum()?;
    let supports = [
        propagate_resource!(optional_rolling_ball_surface(
            ctx,
            &mut cur,
            reference_context
        )?)
        .value()
        .map(|(support, _)| support.surface),
        propagate_resource!(optional_rolling_ball_surface(
            ctx,
            &mut cur,
            reference_context
        )?)
        .value()
        .map(|(support, _)| support.surface),
    ];
    let pcurves = [
        nullable_embedded_pcurve(&mut cur)?.value(),
        nullable_embedded_pcurve(&mut cur)?.value(),
    ];
    Some(Ok(ParametricCurveSupports { supports, pcurves }))
}

/// The support isoline a uv pcurve selects, or `None` when the pcurve is not an
/// isoline of the support's full domain.
fn surface_isoline_along(
    admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
    support: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pcurve: &PcurveNurbs,
) -> Result<Option<NurbsCurve>, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::eval::IsolineDirection;
    let Some((direction, at)) = (|| {
        let poles = pcurve.pole_rows();
        (pcurve.degree() == 1 && poles.count() == 2 && poles.weight_at(0).is_none())
            .then_some(())?;
        let start = poles.point_at(0)?.get();
        let end = poles.point_at(1)?.get();
        let domain = [*pcurve.knots().first()?, *pcurve.knots().last()?];
        let u_domain = [*support.u_knots().first()?, *support.u_knots().last()?];
        let v_domain = [*support.v_knots().first()?, *support.v_knots().last()?];
        let (direction, at, free_domain, travel) = if agree(start.u, end.u, width(u_domain)) {
            (
                IsolineDirection::ConstantU,
                start.u,
                v_domain,
                [start.v, end.v],
            )
        } else if agree(start.v, end.v, width(v_domain)) {
            (
                IsolineDirection::ConstantV,
                start.v,
                u_domain,
                [start.u, end.u],
            )
        } else {
            return None;
        };
        // The pcurve's free coordinate must be the support parameter itself, and
        // must run the support's whole domain: anything shorter is a trim, which the
        // support's own knot vector cannot express.
        let scale = width(free_domain);
        (agree(travel[0], domain[0], scale)
            && agree(travel[1], domain[1], scale)
            && agree(free_domain[0], domain[0], scale)
            && agree(free_domain[1], domain[1], scale))
        .then_some(())?;
        Some((direction, at))
    })() else {
        return Ok(None);
    };
    cadmpeg_ir::eval::nurbs_surface_isoline(admission, support, direction, at)
}

/// Span of a parameter domain.
fn width(domain: [f64; 2]) -> f64 {
    (domain[1] - domain[0]).abs()
}

/// Two parameters name the same value at `scale`'s representable precision.
fn agree(left: f64, right: f64, scale: f64) -> bool {
    (left - right).abs() <= EPS_PARAMETER_AGREEMENT * scale
}

/// Shared cache-first intcurve context: revision, enum zero, solved cache and
/// fit tolerance, two bounded supports, two nullable pcurves, two optional
/// solved-interval endpoints, three discontinuity arrays, and one extension.
#[derive(Clone)]
pub struct CacheFirstCurveContext {
    pub(super) form: cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm,
    pub(super) surfaces: [SupportSlot; 2],
    pub(super) pcurves: [Option<PcurveNurbs>; 2],
    discontinuities: [Vec<f64>; 3],
}

impl CacheFirstCurveContext {
    pub(crate) fn into_intersection(
        self,
        domain: [f64; 2],
    ) -> (
        EmbeddedIntersection,
        cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm,
    ) {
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

fn cache_first_curve_context(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<Result<CacheFirstCurveContext, cadmpeg_core::CodecError>> {
    let revision = PositiveI64::new(cur.take_long()?)?;
    // The leading enum selects the approximation-cache form. `0` stores the
    // solved curve cache and its fit tolerance; `2` stores neither and instead
    // stores a bool-gated curve interval and a closed-form enum. No other value
    // has a defined grammar, so it fails and the containing record is retained
    // verbatim.
    let cache_enum = cur.take_enum()?;
    let cache = match cache_enum {
        0 => {
            let (_, end) = curve_block(cur.toks(), cur.pos())?;
            cur.set_pos(end);
            cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache {
                fit_tolerance: cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(
                    cur.take_f64()? * LEN_TO_MM,
                )
                .ok()?,
            }
        }
        2 => cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(
            cadmpeg_ir::geometry::surface_curves::CacheFirstCurveParameterization {
                interval: [
                    cur.take_optional_range_value()?.value(),
                    cur.take_optional_range_value()?.value(),
                ],
                closed_form: cur.take_enum()?,
            },
        ),
        _ => return None,
    };
    let first = match optional_embedded_surface_with_bounds(ctx, cur, table)? {
        Ok(surface) => surface,
        Err(error) => return Some(Err(error)),
    };
    let second = match optional_embedded_surface_with_bounds(ctx, cur, table)? {
        Ok(surface) => surface,
        Err(error) => return Some(Err(error)),
    };
    let mut pcurves = [
        nullable_embedded_pcurve(cur)?.value(),
        nullable_embedded_pcurve(cur)?.value(),
    ];
    for (pcurve, chart) in pcurves.iter_mut().zip([first.chart, second.chart]) {
        if let Some(pcurve) = pcurve {
            chart.normalize(pcurve)?;
        }
    }
    let solved_range = [
        cur.take_optional_range_value()?.value(),
        cur.take_optional_range_value()?.value(),
    ];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let extension = cur.take_long()?;
    Some(Ok(CacheFirstCurveContext {
        form: cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm {
            revision,
            cache,
            support_bounds: [first.bounds, second.bounds],
            solved_range,
            extension,
        },
        surfaces: [
            first.into_curve_support(pcurves[0].is_some()),
            second.into_curve_support(pcurves[1].is_some()),
        ],
        pcurves,
        discontinuities,
    }))
}

fn context_first_surface_curve(
    toks: &[Token],
    position: usize,
    family: cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
) -> Option<EmbeddedSurfaceCurve> {
    let mut cur = Cur::at(toks, position);
    let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    embedded_surface_curve_from_parts(
        family,
        EmbeddedSurfaceCurveLayout::ContextFirst(EmbeddedIntersection {
            surfaces: surfaces.map(SupportSlot::Surface),
            pcurves: pcurves.map(Some),
            parameter_range,
            discontinuities,
        }),
    )
}

fn cache_first_surface_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    position: usize,
    family: cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceCurve, cadmpeg_core::CodecError>> {
    let mut cur = Cur::at(toks, position);
    let context = match cache_first_curve_context(ctx, &mut cur, table)? {
        Ok(context) => context,
        Err(error) => return Some(Err(error)),
    };
    let flag = cur.take_bool()?;
    let second_flag = matches!(cur.peek(), Some(Token::True | Token::False))
        .then(|| cur.take_bool())
        .flatten();
    embedded_surface_curve_from_parts(
        family,
        EmbeddedSurfaceCurveLayout::CacheFirst {
            context,
            flags: (flag, second_flag),
        },
    )
    .map(Ok)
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
                Some(ParametricSurfaceCurveFlags { flag, second_flag })
            })?)
        }
        SurfaceCurveFamilyKind::Skin => EmbeddedSurfaceCurve::Skin(layout.try_map_flags(single)?),
    })
}

/// Writable shared-context fields in a surface-related `intcurve` subtype.
pub struct SurfaceCurvePatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
}

/// Locate a surface-curve context by walking its two ordered support pairs.
pub fn surface_curve_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
    family: cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind,
) -> Option<SurfaceCurvePatchLayout> {
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind;
    let names: &[&[u8]] = match family {
        SurfaceCurveFamilyKind::Blend => &[b"blend_int_cur", b"bldcur"],
        SurfaceCurveFamilyKind::SurfaceConstrained => &[b"surf_int_cur", b"surfcur"],
        SurfaceCurveFamilyKind::Parametric => &[b"par_int_cur", b"parcur"],
        SurfaceCurveFamilyKind::Skin => &[b"skin_int_cur", b"d5c2_cur"],
    };
    let (marker, name) = find_owned_subtype_marker(bytes, names, int_width)?;
    let mut position = marker + name.len() + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    Some(SurfaceCurvePatchLayout {
        parameter_range,
        discontinuities,
    })
}

fn embedded_three_surface_intersection(toks: &[Token]) -> Option<EmbeddedThreeSurfaceIntersection> {
    let (marker, _) = crate::nurbs::toks::find_owned_subtype_marker(toks, &["sss_int_cur"])?;
    let mut cur = Cur::at(toks, marker + 2);
    let RequiredSupportPair {
        surfaces: [first, second],
        pcurves: [first_pcurve, second_pcurve],
    } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let selector = cur.take_long()?;
    let third = embedded_support(&mut cur)?;
    let (mut third_pcurve, _) = pcurve_block_with_end(toks, cur.pos())?;
    third.chart.normalize(&mut third_pcurve)?;
    Some(EmbeddedThreeSurfaceIntersection {
        surfaces: [first, second, third.surface],
        pcurves: [first_pcurve, second_pcurve, third_pcurve],
        parameter_range,
        discontinuities,
        selector,
    })
}

/// Writable context fields in an `sss_int_cur` subtype.
pub struct ThreeSurfacePatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the selector integer.
    pub selector: usize,
}

/// Locate three-surface intersection fields by walking all three support pairs.
pub fn three_surface_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<ThreeSurfacePatchLayout> {
    let (marker, name_len) = find_owned_intcurve_subtype(bytes, b"sss_int_cur", int_width)?;
    let mut position = marker + name_len + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let selector = position;
    take_tagged_int(bytes, &mut position, 0x04, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_pcurve_block_with_end(bytes, position, int_width)?;
    Some(ThreeSurfacePatchLayout {
        parameter_range,
        discontinuities,
        selector,
    })
}

fn embedded_projection(toks: &[Token]) -> Option<EmbeddedProjection> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "proj_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_bool()?;
    let (source, source_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(source_end);
    let flag = cur.take_bool()?;
    let tail = if matches!(cur.peek(), Some(Token::SubtypeClose)) {
        cadmpeg_ir::geometry::surface_curves::ProjectionTail::EarlyClose { flag }
    } else {
        cadmpeg_ir::geometry::surface_curves::ProjectionTail::Ranged {
            flag,
            parameter_range: [cur.take_range_value()?, cur.take_range_value()?],
            role: cadmpeg_ir::geometry::surface_curves::ProjectionRole::parse(cur.take_str()?)?,
        }
    };
    Some(EmbeddedProjection {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        discontinuity_flag,
        source,
        tail,
    })
}

/// A parsed five-byte projection role slot.
#[derive(Clone)]
pub struct ProjectionRoleSlot(usize);

impl ProjectionRoleSlot {
    fn parse(bytes: &[u8], position: usize) -> Option<Self> {
        let encoded = bytes.get(position..position.checked_add(7)?)?;
        matches!(encoded, b"\x07\x05surf1" | b"\x07\x05surf2").then_some(Self(position + 2))
    }

    /// Byte range of the fixed-width role payload.
    pub fn range(&self) -> std::ops::Range<usize> {
        self.0..self.0 + 5
    }

    /// Write a projection role into its five-byte payload.
    pub fn write(
        &self,
        bytes: &mut [u8],
        role: cadmpeg_ir::geometry::surface_curves::ProjectionRole,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let payload: &[u8; 5] = match role {
            cadmpeg_ir::geometry::surface_curves::ProjectionRole::Surf1 => b"surf1",
            cadmpeg_ir::geometry::surface_curves::ProjectionRole::Surf2 => b"surf2",
        };
        let target = bytes.get_mut(self.range()).ok_or_else(|| {
            cadmpeg_core::CodecError::Malformed("projection role payload is truncated".into())
        })?;
        target.copy_from_slice(payload);
        Ok(())
    }
}

/// Writable tail shape of a `proj_int_cur` subtype.
pub enum ProjectionTailPatchLayout {
    /// The tail closes directly after the flag.
    EarlyClose {
        /// Byte offset of the tail flag boolean.
        flag: usize,
    },
    /// The tail carries a parameter range and a role identifier.
    Ranged {
        /// Byte offset of the tail flag boolean.
        flag: usize,
        /// Byte offsets of the two tail parameter-range doubles.
        parameter_range: [usize; 2],
        /// Byte range of the role identifier payload.
        role: ProjectionRoleSlot,
    },
}

/// Writable shared-context and tail fields in a `proj_int_cur` subtype.
pub struct ProjectionPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the boolean after the discontinuity arrays.
    pub discontinuity_flag: usize,
    /// Writable tail shape.
    pub tail: ProjectionTailPatchLayout,
}

/// Locate projection fields by walking supports, source curve, and selected tail.
pub fn projection_patch_layout(bytes: &[u8], int_width: RefWidth) -> Option<ProjectionPatchLayout> {
    let (marker, name_len) = find_owned_intcurve_subtype(bytes, b"proj_int_cur", int_width)?;
    let mut position = marker + name_len + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let discontinuity_flag = position;
    take_bool(bytes, &mut position)?;
    position = decode_curve_block(bytes, position, int_width)?.end();
    let tail_flag = position;
    take_bool(bytes, &mut position)?;
    let tail = if bytes.get(position) == Some(&0x10) {
        ProjectionTailPatchLayout::EarlyClose { flag: tail_flag }
    } else {
        let parameter_range = [
            take_double_payload(bytes, &mut position)?,
            take_double_payload(bytes, &mut position)?,
        ];
        let role = ProjectionRoleSlot::parse(bytes, position)?;
        ProjectionTailPatchLayout::Ranged {
            flag: tail_flag,
            parameter_range,
            role,
        }
    };
    Some(ProjectionPatchLayout {
        parameter_range,
        discontinuities,
        discontinuity_flag,
        tail,
    })
}

fn embedded_intersection(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    solved: &NurbsCurve,
    table: &SubtypeTable,
) -> Option<Result<(EmbeddedIntersection, bool), cadmpeg_core::CodecError>> {
    let names = ["int_int_cur", "surf_surf_int_cur", "surfintcur"];
    let (marker, _) = crate::nurbs::toks::find_owned_subtype_marker(toks, &names)?;
    let position = marker + 2;
    context_first_intersection(toks, position)
        .map(Ok)
        .or_else(|| cache_first_intersection(ctx, toks, position, solved, table))
}

fn context_first_intersection(
    toks: &[Token],
    position: usize,
) -> Option<(EmbeddedIntersection, bool)> {
    let mut cur = Cur::at(toks, position);
    let RequiredSupportPair { surfaces, pcurves } = required_support_pair(&mut cur)?;
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_bool()?;
    Some((
        EmbeddedIntersection {
            surfaces: surfaces.map(SupportSlot::Surface),
            pcurves: pcurves.map(Some),
            parameter_range,
            discontinuities,
        },
        discontinuity_flag,
    ))
}

fn cache_first_intersection(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    position: usize,
    solved: &NurbsCurve,
    table: &SubtypeTable,
) -> Option<Result<(EmbeddedIntersection, bool), cadmpeg_core::CodecError>> {
    let mut cur = Cur::at(toks, position);
    (cur.take_long()? > 0).then_some(())?;
    (cur.take_enum()? == 0).then_some(())?;
    let (_, cache_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(cache_end);
    cur.take_f64()?;
    let first = match optional_embedded_surface_with_bounds(ctx, &mut cur, table)? {
        Ok(surface) => surface,
        Err(error) => return Some(Err(error)),
    };
    let second = match optional_embedded_surface_with_bounds(ctx, &mut cur, table)? {
        Ok(surface) => surface,
        Err(error) => return Some(Err(error)),
    };
    let mut pcurves = [
        nullable_embedded_pcurve(&mut cur)?.value(),
        nullable_embedded_pcurve(&mut cur)?.value(),
    ];
    for (pcurve, chart) in pcurves.iter_mut().zip([first.chart, second.chart]) {
        if let Some(pcurve) = pcurve {
            chart.normalize(pcurve)?;
        }
    }
    let surfaces = [
        first.into_curve_support(pcurves[0].is_some()),
        second.into_curve_support(pcurves[1].is_some()),
    ];
    let domain = nurbs_curve_parameter_domain(solved)?;
    let parameter_range = [
        cur.take_optional_range_value()?
            .value()
            .unwrap_or(domain[0]),
        cur.take_optional_range_value()?
            .value()
            .unwrap_or(domain[1]),
    ];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_long()? != 0;
    Some(Ok((
        EmbeddedIntersection {
            surfaces,
            pcurves,
            parameter_range,
            discontinuities,
        },
        discontinuity_flag,
    )))
}

/// Writable shared-context fields in an `int_int_cur` subtype.
pub struct IntersectionPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the boolean after the discontinuity arrays.
    pub discontinuity_flag: usize,
}

/// Locate an intersection context by walking both ordered support pairs.
pub fn intersection_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<IntersectionPatchLayout> {
    let names: [&[u8]; 3] = [b"int_int_cur", b"surf_surf_int_cur", b"surfintcur"];
    let (marker, name) = find_owned_subtype_marker(bytes, &names, int_width)?;
    let mut position = marker + name.len() + 3;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    decode_embedded_surface(bytes, &mut position, int_width)?;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    position = decode_pcurve_block_with_end(bytes, position, int_width)?.1;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let discontinuity_flag = position;
    take_bool(bytes, &mut position)?;
    Some(IntersectionPatchLayout {
        parameter_range,
        discontinuities,
        discontinuity_flag,
    })
}

fn embedded_two_sided_offset(toks: &[Token]) -> Option<EmbeddedTwoSidedOffset> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "off_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    let supports = [
        optional_embedded_surface(&mut cur)?.value(),
        optional_embedded_surface(&mut cur)?.value(),
    ];
    let first_pcurve = optional_pcurve(&mut cur)?.value();
    let second_pcurve = optional_pcurve(&mut cur)?.value();
    let mut pcurves = [first_pcurve, second_pcurve];
    for (pcurve, support) in pcurves.iter_mut().zip(&supports) {
        if let (Some(pcurve), Some(support)) = (pcurve, support) {
            support.chart.normalize(pcurve)?;
        }
    }
    let surfaces = supports.map(|support| support.map(|support| support.surface));
    let parameter_range = [cur.take_range_value()?, cur.take_range_value()?];
    let discontinuities = [
        cur.take_float_array()?,
        cur.take_float_array()?,
        cur.take_float_array()?,
    ];
    let discontinuity_flag = cur.take_bool()?;
    let offsets = [
        cur.take_range_value()? * LEN_TO_MM,
        cur.take_range_value()? * LEN_TO_MM,
    ];
    Some(EmbeddedTwoSidedOffset {
        surfaces,
        pcurves,
        parameter_range,
        discontinuities,
        discontinuity_flag,
        offsets,
    })
}

fn optional_embedded_surface(cur: &mut Cur<'_>) -> Option<Nullable<EmbeddedSupport>> {
    let start = cur.pos();
    if cur.take_ident()? == "null_surface" {
        return Some(Nullable::Null);
    }
    cur.set_pos(start);
    embedded_support(cur).map(Nullable::Value)
}

fn optional_pcurve(cur: &mut Cur<'_>) -> Option<Nullable<PcurveNurbs>> {
    let start = cur.pos();
    if cur.take_ident()? == "nullbs" {
        return Some(Nullable::Null);
    }
    let (pcurve, end) = pcurve_block_with_end(cur.toks(), start)?;
    cur.set_pos(end);
    Some(Nullable::Value(pcurve))
}

/// Writable scalar locations in a retained `off_int_cur` construction.
pub struct TwoSidedOffsetPatchLayout {
    /// Byte offsets of the two parameter-range doubles.
    pub parameter_range: [usize; 2],
    /// Byte offsets of the values in each discontinuity array.
    pub discontinuities: [Vec<usize>; 3],
    /// Byte offset of the boolean after the discontinuity arrays.
    pub discontinuity_flag: usize,
    /// Byte offsets of the two side-offset doubles.
    pub offsets: [usize; 2],
}

/// Locates the fixed-width scalar payloads after variable embedded supports.
pub fn two_sided_offset_patch_layout(
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<TwoSidedOffsetPatchLayout> {
    let name = b"off_int_cur";
    let (marker, name_len) = find_owned_intcurve_subtype(bytes, name, int_width)?;
    let mut position = marker + name_len + 3;
    skip_offset_support_surface(bytes, &mut position, int_width)?;
    skip_offset_support_surface(bytes, &mut position, int_width)?;
    skip_offset_support_pcurve(bytes, &mut position, int_width)?;
    skip_offset_support_pcurve(bytes, &mut position, int_width)?;
    let parameter_range = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    let discontinuities = [
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
        take_float_array_payloads(bytes, &mut position, int_width)?,
    ];
    let discontinuity_flag = position;
    take_bool(bytes, &mut position)?;
    let offsets = [
        take_double_payload(bytes, &mut position)?,
        take_double_payload(bytes, &mut position)?,
    ];
    Some(TwoSidedOffsetPatchLayout {
        parameter_range,
        discontinuities,
        discontinuity_flag,
        offsets,
    })
}

fn skip_offset_support_surface(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<()> {
    let start = *position;
    if take_native_ident(bytes, position)?.as_str() == "null_surface" {
        return Some(());
    }
    *position = start;
    decode_embedded_surface(bytes, position, int_width)?;
    Some(())
}

fn skip_offset_support_pcurve(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<()> {
    let start = *position;
    if take_native_ident(bytes, position)?.as_str() == "nullbs" {
        return Some(());
    }
    *position = decode_pcurve_block_with_end(bytes, start, int_width)?.1;
    Some(())
}

fn decode_embedded_surface(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<SurfaceGeometry> {
    decode_embedded_surface_fields(bytes, position, int_width, false).map(|support| support.surface)
}

/// Decode one embedded analytic or spline support surface.
pub(super) fn embedded_surface(cur: &mut Cur<'_>) -> Option<SurfaceGeometry> {
    embedded_surface_fields(cur, false).map(|value| value.surface)
}

/// An embedded support surface, the native chart of the pcurves on it, and
/// its four trailing U/V range fields.
#[derive(Clone)]
pub(super) struct EmbeddedSupport {
    pub(super) surface: SurfaceGeometry,
    pub(super) chart: SupportChart,
    pub(super) ranges: [[Option<f64>; 2]; 2],
}

/// [`embedded_surface`] with the native chart of its pcurves. The range
/// fields are not preserved.
pub(super) fn embedded_support(cur: &mut Cur<'_>) -> Option<EmbeddedSupport> {
    embedded_surface_fields(cur, false)
}

/// [`embedded_support`], preserving the four trailing U/V range fields.
pub(super) fn embedded_surface_with_ranges(cur: &mut Cur<'_>) -> Option<EmbeddedSupport> {
    embedded_surface_fields(cur, true)
}

fn admitted_placement(
    point: Point3,
    axis: UnitVector3,
    reference: UnitVector3,
) -> Option<(FinitePoint3, OrthonormalFrame3)> {
    let frame = OrthonormalFrame3::from_units(axis, reference)?;
    let point = FinitePoint3::new(point)?;
    Some((point, frame))
}

/// Skip one cone interval bound: `TRUE` and a `DOUBLE`, or a bare `FALSE`.
fn skip_cone_bound(cur: &mut Cur<'_>) -> Option<()> {
    if cur.take_bool()? {
        cur.take_f64()?;
    }
    Some(())
}

/// Decode the fields of an analytic support `kind` from its origin through its
/// sense logical into the neutral surface and the native chart of the pcurves
/// on it ([spec §6.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#62-analytic-surface-byte-layouts)).
/// The four trailing parameter bounds are not read.
pub(crate) fn analytic_support(
    kind: &str,
    cur: &mut Cur<'_>,
) -> Option<(SurfaceGeometry, SupportChart)> {
    let point = cur.take_position()?;
    let point = Point3::new(
        point[0] * LEN_TO_MM,
        point[1] * LEN_TO_MM,
        point[2] * LEN_TO_MM,
    );
    match kind {
        "plane" => {
            let normal = normalized(cur.take_vector3()?)?;
            let reference = cur.take_vector3()?;
            let u_axis = normalized(reference)?;
            let scale = reference[0].hypot(reference[1]).hypot(reference[2]);
            let chart = SupportChart::plane(cur.take_bool()?, scale)?;
            let (origin, frame) = admitted_placement(point, normal, u_axis)?;
            Some((
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
                    origin, frame,
                ))),
                chart,
            ))
        }
        "cone" => {
            let native_axis = normalized(cur.take_vector3()?)?;
            let major = cur.take_vector3()?;
            let radius = major[0].hypot(major[1]).hypot(major[2]) * LEN_TO_MM;
            let ref_direction = normalized(major)?;
            let ratio = cur.take_f64()?;
            skip_cone_bound(cur)?;
            skip_cone_bound(cur)?;
            let sine = cur.take_f64()?;
            let cosine = cur.take_f64()?;
            let u_scale = cur.take_f64()?;
            let chart = SupportChart::cone(sine, cosine, ratio, u_scale, cur.take_bool()?)?;
            let surface = if cone_is_circular_cylinder(sine, ratio) {
                let (origin, frame) = admitted_placement(point, native_axis, ref_direction)?;
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(CylinderSurface::new(
                    origin,
                    frame,
                    PositiveLength::new(radius)?,
                )))
            } else {
                let axis = if cone_axis_reversed(sine, cosine, ratio) {
                    native_axis.negated()
                } else {
                    native_axis
                };
                let (origin, frame) = admitted_placement(point, axis, ref_direction)?;
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(ConeSurface::new(
                    origin,
                    frame,
                    NonNegativeLength::new(radius)?,
                    PositiveReal::new(ratio)?,
                    Angle::new(sine.abs().atan2(cosine.abs()))?,
                )))
            };
            Some((surface, chart))
        }
        "sphere" => {
            let radius = cur.take_f64()? * LEN_TO_MM;
            let ref_direction = normalized(cur.take_vector3()?)?;
            let axis = normalized(cur.take_vector3()?)?;
            let chart = SupportChart::sphere(radius, cur.take_bool()?);
            let (center, frame) = admitted_placement(point, axis, ref_direction)?;
            Some((
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(SphereSurface::new(
                    center,
                    frame,
                    NonZeroLength::new(radius)?,
                ))),
                chart,
            ))
        }
        "torus" => {
            let axis = normalized(cur.take_vector3()?)?;
            let major_radius = cur.take_f64()? * LEN_TO_MM;
            let minor_radius = cur.take_f64()? * LEN_TO_MM;
            let ref_direction = normalized(cur.take_vector3()?)?;
            let chart = SupportChart::torus(major_radius, minor_radius, cur.take_bool()?);
            let (center, frame) = admitted_placement(point, axis, ref_direction)?;
            Some((
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(TorusSurface::new(
                    center,
                    frame,
                    PositiveLength::new(major_radius.abs())?,
                    NonZeroLength::new(minor_radius)?,
                ))),
                chart,
            ))
        }
        _ => None,
    }
}

fn embedded_surface_fields(cur: &mut Cur<'_>, preserve_ranges: bool) -> Option<EmbeddedSupport> {
    let no_ranges = [[None, None], [None, None]];
    let kind = cur.take_ident()?;
    if kind == "spline" {
        let (decoded, end) = surface_block(cur.toks(), cur.pos())?;
        cur.set_pos(end);
        let ranges = if preserve_ranges {
            surface_ranges(cur)?
        } else {
            no_ranges
        };
        return Some(EmbeddedSupport {
            surface: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(decoded)),
            chart: SupportChart::Canonical,
            ranges,
        });
    }
    let (surface, chart) = analytic_support(kind, cur)?;
    let ranges = if preserve_ranges {
        surface_ranges(cur)?
    } else {
        // A plane leaves its bounds to the caller; the other carriers
        // consume four absent bounds.
        if kind != "plane" {
            for _ in 0..4 {
                cur.take_bool()?;
            }
        }
        no_ranges
    };
    Some(EmbeddedSupport {
        surface,
        chart,
        ranges,
    })
}

/// [`embedded_surface_with_ranges`] over the bytes at `position`, advanced
/// past the support.
pub(super) fn decode_embedded_surface_with_ranges(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<(SurfaceGeometry, [[Option<f64>; 2]; 2])> {
    decode_embedded_surface_fields(bytes, position, int_width, true)
        .map(|support| (support.surface, support.ranges))
}

/// Lex the payload at `position` and read one embedded support with the token
/// grammar of [`embedded_surface_fields`], advancing `position` past it.
fn decode_embedded_surface_fields(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
    preserve_ranges: bool,
) -> Option<EmbeddedSupport> {
    let (tokens, offsets) = crate::sab::lex_payload(bytes, *position, int_width);
    let mut cur = Cur::at(&tokens, 0);
    let support = embedded_surface_fields(&mut cur, preserve_ranges)?;
    *position = *offsets.get(cur.pos())?;
    Some(support)
}

/// Native support presence, standalone geometry, the native chart of the
/// pcurves on it, and four optional U/V bounds.
#[derive(Clone)]
pub(super) struct EmbeddedSurfaceWithBounds {
    pub(super) surface: SupportSlot,
    pub(super) chart: SupportChart,
    pub(super) bounds: [Option<f64>; 4],
    cache_chart_matches_construction: bool,
}

impl EmbeddedSurfaceWithBounds {
    fn into_curve_support(self, has_pcurve: bool) -> SupportSlot {
        if has_pcurve && !self.cache_chart_matches_construction {
            SupportSlot::DeclaredOnly
        } else {
            self.surface
        }
    }
}

/// Parse an optional embedded support surface and its U/V bounds.
pub(super) fn optional_embedded_surface_with_bounds(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<Result<EmbeddedSurfaceWithBounds, cadmpeg_core::CodecError>> {
    let toks = cur.toks();
    let saved = cur.pos();
    let kind = cur.take_ident();
    if kind == Some("null_surface") {
        return Some(Ok(EmbeddedSurfaceWithBounds {
            surface: SupportSlot::Absent,
            chart: SupportChart::Canonical,
            bounds: [None; 4],
            cache_chart_matches_construction: true,
        }));
    }
    if kind == Some("spline") {
        if matches!(cur.peek(), Some(Token::True | Token::False)) {
            cur.take_bool()?;
        }
        if let Some(scope) = crate::nurbs::toks::subtype_span(toks, cur.pos()) {
            let reference = match scope.interior() {
                [Token::Ident(name), Token::Long(index)] if name == "ref" => {
                    Some(usize::try_from(*index).ok()?)
                }
                [Token::Long(index)] => Some(usize::try_from(*index).ok()?),
                _ => None,
            };
            let target = match reference {
                Some(index) => table.span(index),
                None => Some(scope),
            };
            let cache_chart_matches_construction = target.as_ref().is_none_or(|target| {
                !matches!(target.interior().first(), Some(Token::Ident(name) | Token::SubIdent(name))
                    if matches!(name.as_str(), "rot_spl_sur" | "rotsur"))
                    && !matches!(target.interior(),
                        [Token::Ident(name) | Token::SubIdent(name), Token::Long(revision), Token::Ident(profile) | Token::SubIdent(profile), ..]
                        if matches!(name.as_str(), "cyl_spl_sur" | "cylsur")
                            && *revision > 0 && profile == "ellipse")
            });
            let surface = if let Some(target) = target {
                if let Some(surface) = owned_surface_cache_resolving_refs(ctx, target, table) {
                    SupportSlot::Surface(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                        propagate_resource!(surface),
                    )))
                } else if propagate_resource!(
                    crate::nurbs::proc_surface::procedural_surface_resolving_refs(
                        ctx,
                        target.tokens(),
                        table,
                    )
                    .transpose()
                )
                .is_some()
                {
                    SupportSlot::DeclaredOnly
                } else if reference.is_some() {
                    SupportSlot::Absent
                } else {
                    return None;
                }
            } else {
                SupportSlot::Absent
            };
            cur.set_pos(cur.pos() + scope.tokens().len());
            let mut bounds = [None; 4];
            for bound in &mut bounds {
                *bound = cur.take_optional_range_value()?.value();
            }
            return Some(Ok(EmbeddedSurfaceWithBounds {
                surface,
                chart: SupportChart::Canonical,
                bounds,
                cache_chart_matches_construction,
            }));
        }
    }
    cur.set_pos(saved);
    let EmbeddedSupport { surface, chart, .. } = embedded_support(cur)?;
    let mut bounds = [None; 4];
    if kind == Some("plane") || kind == Some("spline") {
        for bound in &mut bounds {
            *bound = cur.take_optional_range_value()?.value();
        }
    }
    Some(Ok(EmbeddedSurfaceWithBounds {
        surface: SupportSlot::Surface(surface),
        chart,
        bounds,
        cache_chart_matches_construction: true,
    }))
}

fn compound_definition(toks: &[Token]) -> Option<CompoundDefinition> {
    let (marker, _) = crate::nurbs::toks::find_owned_subtype_marker(toks, &["comp_int_cur"])?;
    let mut cur = Cur::at(toks, marker + 2);
    let parameters = cur.take_float_array()?;
    let count = usize::try_from(cur.take_long()?).ok()?;
    if count == 0 {
        return None;
    }
    let mut component_parameters = Vec::new();
    for _ in 0..count {
        component_parameters.push(cur.take_f64()?);
    }
    if !matches!(cur.peek(), Some(Token::True | Token::False)) {
        return None;
    }
    cur.bump();
    let mut components = Vec::new();
    for parameter in component_parameters {
        let (curve, end) = curve_block(toks, cur.pos())?;
        components.push(cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
            parameter,
            component: curve,
        });
        cur.set_pos(end);
    }
    Some(CompoundDefinition {
        parameters,
        components,
    })
}

fn subset_definition(toks: &[Token]) -> Option<SubsetDefinition> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "subset_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    let (source, source_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(source_end);
    let range = [cur.take_range_value()?, cur.take_range_value()?];
    Some((source, range))
}

fn vector_offset_definition(toks: &[Token]) -> Option<VectorOffsetDefinition> {
    let marker = crate::nurbs::toks::find_owned_intcurve_subtype(toks, "offset_int_cur")?;
    let mut cur = Cur::at(toks, marker + 2);
    cur.take_bool()?;
    let (source, source_end) = curve_block(toks, cur.pos())?;
    cur.set_pos(source_end);
    if !matches!(toks.get(cur.pos()), Some(Token::Double(_)))
        || !matches!(toks.get(cur.pos() + 1), Some(Token::Double(_)))
    {
        return None;
    }
    let parameter_range = [cur.take_f64()?, cur.take_f64()?];
    let offset = cur.take_vector3()?;
    let first_label = cur.take_str()?;
    let first_code = cur.take_long()?;
    let second_label = cur.take_str()?;
    let second_code = cur.take_long()?;
    if first_label != "source" || second_label != "offset" {
        return None;
    }
    Some((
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
    ))
}

/// Decode the `helix_int_cur` construction fields. Token-space counterpart of
/// the byte helix walk retained by [`helix_patch_layout`].
pub(super) fn helix_definition(toks: &[Token]) -> Option<HelixDefinition> {
    let (marker, _) = crate::nurbs::toks::find_owned_subtype_marker(toks, &["helix_int_cur"])?;
    helix_fields(&mut Cur::at(toks, marker + 2))
}

/// A cacheless `helix_int_cur` in an embedded curve field: `intcurve`, the
/// forward sense, and the subtype scope or its table reference.
///
/// Refused, with the cursor then unspecified, are a reversed sense, a scope
/// that stores anything after the construction but the two null surfaces and
/// null pcurves, and a zero axis vector.
pub(super) fn embedded_cacheless_helix(
    cur: &mut Cur<'_>,
    table: &SubtypeTable,
) -> Option<HelixDefinition> {
    (cur.take_ident()? == "intcurve" && !cur.take_bool()?).then_some(())?;
    let mut scope = crate::nurbs::toks::subtype_span(cur.toks(), cur.pos())?.tokens();
    cur.set_pos(cur.pos() + scope.len());
    match scope {
        [Token::SubtypeOpen, Token::Ident(name), Token::Long(index), Token::SubtypeClose]
            if name == "ref" =>
        {
            scope = table.span(usize::try_from(*index).ok()?)?.tokens();
        }
        _ => {}
    }
    let mut fields = Cur::at(scope, 1);
    (fields.take_ident()? == "helix_int_cur").then_some(())?;
    let definition = helix_fields(&mut fields)?;
    if !matches!(fields.peek(), Some(Token::SubtypeClose)) {
        for null in ["null_surface", "null_surface", "nullbs", "nullbs"] {
            (fields.take_ident()? == null).then_some(())?;
        }
    }
    (fields.at_scope_end() && !definition.stores_zero_axis()).then_some(definition)
}

fn helix_fields(cur: &mut Cur<'_>) -> Option<HelixDefinition> {
    let current_layout = optional_helix_revision(cur)?;
    let lower = cur.take_range_value()?;
    let upper = cur.take_range_value()?;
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
    Some(HelixDefinition {
        angle_range: [lower, upper],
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
    })
}

/// Consume the current helix subtype's ASM release word when present. The
/// earlier form begins directly with an optional range-bound flag or double.
fn take_optional_helix_revision(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<bool> {
    if bytes.get(*position) != Some(&0x04) {
        return Some(false);
    }
    let revision = take_tagged_int(bytes, position, 0x04, int_width)?;
    (20_000..=99_999).contains(&revision).then_some(true)
}

/// Consume the current helix subtype's ASM release word when present. The
/// earlier form begins directly with an optional range-bound flag or double.
/// Token-space counterpart of [`take_optional_helix_revision`].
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
    // Walk the fixed spline-record header: any leading payload identifiers,
    // attrib ref, history int, geometry ref, sense boolean, then the subtype
    // scope.
    let mut position = 0usize;
    while toks.get(position).is_some_and(Token::is_payload_ident) {
        position += 1;
    }
    if !matches!(toks.get(position), Some(Token::Ref(_))) {
        return None;
    }
    position += 1;
    if !matches!(toks.get(position), Some(Token::Long(_))) {
        return None;
    }
    position += 1;
    if !matches!(toks.get(position), Some(Token::Ref(_))) {
        return None;
    }
    position += 1;
    if !matches!(toks.get(position), Some(Token::True | Token::False)) {
        return None;
    }
    position += 1;
    if !matches!(toks.get(position), Some(Token::SubtypeOpen)) {
        return None;
    }
    let scope = crate::nurbs::toks::subtype_span(toks, position)?.tokens();
    position += scope.len();
    if !matches!(toks.get(position), Some(Token::True | Token::False)) {
        return None;
    }
    let mut cur = Cur::at(toks, position);
    let mut bounds = [None; 4];
    for bound in &mut bounds {
        *bound = cur.take_optional_range_value()?.value();
    }
    Some(bounds)
}

pub(crate) fn nurbs_curve_parameter_domain(curve: &NurbsCurve) -> Option<[f64; 2]> {
    let degree = usize::try_from(curve.degree()).ok()?;
    Some([
        *curve.knots().get(degree)?,
        *curve.knots().get(curve.pole_rows().count())?,
    ])
}

#[cfg(test)]
mod cache_form_tests {
    use super::{cache_first_curve_context, nurbs_curve_parameter_domain, ProjectionRoleSlot};
    use crate::kernel_header::RefWidth;
    use crate::nurbs::toks::Cur;
    use crate::sab::Token;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn summary_parametric_curve_exposes_its_support_pcurve() {
        use crate::nurbs::toks::SubtypeTable;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::math::Point2;

        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("parcur".into()),
            Token::Long(1),
            Token::Enum(1),
            Token::Long(0),
            Token::Long(0),
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(0.0),
            Token::Enum(0),
            Token::Ident("spline".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(2),
        ];
        for _ in 0..2 {
            tokens.extend([
                Token::Double(0.0),
                Token::Long(1),
                Token::Double(1.0),
                Token::Long(1),
            ]);
        }
        for point in [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.extend([
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::Ident("null_surface".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
            Token::Double(0.0),
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(0.0),
            Token::Ident("nullbs".into()),
            Token::False,
            Token::False,
            Token::SubtypeClose,
        ]);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let table = SubtypeTable::from_records(&[]);
        let (curve, native_chart) = super::pcurve_for_selector_with_chart(&ctx, &tokens, 1, &table)
            .unwrap()
            .unwrap();
        assert!(native_chart);
        assert_eq!(
            curve
                .control_points()
                .into_iter()
                .map(cadmpeg_ir::units::FinitePoint2::get)
                .collect::<Vec<_>>(),
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)]
        );
        assert!(super::pcurve_for_selector_with_chart(&ctx, &tokens, 2, &table).is_none());
        ctx.finish_session().unwrap();
    }

    #[test]
    fn cache_first_support_decodes_the_solved_nurbs_support() {
        use crate::nurbs::toks::SubtypeTable;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        const AXIS_POLES: u32 = 16;
        let mut support = vec![
            Token::Ident("spline".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(i64::from(AXIS_POLES)),
            Token::Long(i64::from(AXIS_POLES)),
        ];
        for _ in 0..2 {
            for knot in 0..AXIS_POLES {
                support.extend([Token::Double(f64::from(knot)), Token::Long(1)]);
            }
        }
        for v in 0..AXIS_POLES {
            for u in 0..AXIS_POLES {
                support.extend([
                    Token::Double(f64::from(u)),
                    Token::Double(f64::from(v)),
                    Token::Double(0.0),
                ]);
            }
        }
        support.extend([
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::Ident("null_surface".into()),
            Token::Ident("nullbs".into()),
            Token::Ident("nullbs".into()),
            Token::False,
            Token::False,
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(7),
        ]);
        for intersection in [false, true] {
            let mut tokens = if intersection {
                vec![
                    Token::Long(23_100),
                    Token::Enum(0),
                    Token::Ident("nubs".into()),
                    Token::Long(1),
                    Token::Enum(0),
                    Token::Long(2),
                    Token::Double(0.0),
                    Token::Long(1),
                    Token::Double(1.0),
                    Token::Long(1),
                    Token::Double(0.0),
                    Token::Double(0.0),
                    Token::Double(0.0),
                    Token::Double(1.0),
                    Token::Double(0.0),
                    Token::Double(0.0),
                    Token::Double(0.0),
                ]
            } else {
                vec![
                    Token::Long(23_100),
                    Token::Enum(2),
                    Token::False,
                    Token::False,
                    Token::Enum(0),
                ]
            };
            tokens.extend(support.clone());
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
            let table = SubtypeTable::from_records(&[]);
            let surfaces = if intersection {
                super::cache_first_intersection(&ctx, &tokens, 0, &solved_curve(), &table)
                    .unwrap()
                    .unwrap()
                    .0
                    .surfaces
            } else {
                let mut cur = Cur::at(&tokens, 0);
                let context = cache_first_curve_context(&ctx, &mut cur, &table)
                    .unwrap()
                    .unwrap();
                assert_eq!(cur.pos(), tokens.len());
                context.surfaces
            };
            let [super::SupportSlot::Surface(surface), super::SupportSlot::Absent] = surfaces
            else {
                panic!("one solved support and one absent support");
            };
            let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface)) =
                surface.solved()
            else {
                panic!("solved NURBS support");
            };
            assert_eq!(surface.u_count(), usize::try_from(AXIS_POLES).unwrap());
            assert_eq!(surface.v_count(), usize::try_from(AXIS_POLES).unwrap());
            assert_eq!(surface.poles()[0].get(), Point3::new(0.0, 0.0, 0.0));
            assert_eq!(surface.poles()[255].get(), Point3::new(150.0, 150.0, 0.0));
            ctx.finish_session().unwrap();
        }
    }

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
                            let cached = cadmpeg_ir::eval::decode::surface_point_solved(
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

    #[test]
    fn projection_role_slot_rejects_a_truncated_payload() {
        let original = b"\x07\x05surf1";
        let slot = ProjectionRoleSlot::parse(original, 0).unwrap();
        let mut bytes = original[..6].to_vec();
        let before = bytes.clone();
        let error = slot
            .write(
                &mut bytes,
                cadmpeg_ir::geometry::surface_curves::ProjectionRole::Surf2,
            )
            .unwrap_err();
        assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
        assert_eq!(bytes, before);
    }

    /// A tagged integer field.
    fn push_int(bytes: &mut Vec<u8>, tag: u8, value: i64, int_width: RefWidth) {
        bytes.push(tag);
        match int_width {
            RefWidth::Eight => bytes.extend_from_slice(&value.to_le_bytes()),
            RefWidth::Four => bytes.extend_from_slice(
                &(i32::try_from(value).expect("test integer fits")).to_le_bytes(),
            ),
        }
    }

    /// A native identifier.
    fn push_ident(bytes: &mut Vec<u8>, value: &str) {
        bytes.push(0x0d);
        bytes.push(u8::try_from(value.len()).expect("short identifier"));
        bytes.extend_from_slice(value.as_bytes());
    }

    /// The shared cache-first intcurve context after its leading enum: two null
    /// supports, two null pcurves, two absent solved-interval endpoints, three
    /// empty discontinuity arrays, and the ASM extension integer.
    fn push_cache_first_remainder(bytes: &mut Vec<u8>, int_width: RefWidth) {
        push_ident(bytes, "null_surface");
        push_ident(bytes, "null_surface");
        push_ident(bytes, "nullbs");
        push_ident(bytes, "nullbs");
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        for _ in 0..3 {
            push_int(bytes, 0x04, 0, int_width);
        }
        push_int(bytes, 0x04, 7, int_width);
    }

    /// A degree-one solved curve whose parameter domain is `[0, 1]`.
    fn solved_curve() -> NurbsCurve {
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .unwrap()
    }

    /// Cache form `2` stores no `bs3_curve` and no fit tolerance: the leading
    /// enum is followed by the bool-gated curve interval and the closed-form
    /// enum, and the rest of the context continues unchanged.
    #[test]
    fn parameterized_cache_form_reads_the_interval_and_closed_form_enum() {
        let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
        let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &asm_decode_arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("test decode context");
        for int_width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = Vec::new();
            push_int(&mut bytes, 0x04, 23_100, int_width);
            push_int(&mut bytes, 0x15, 2, int_width);
            bytes.push(0x0a);
            bytes.push(0x06);
            bytes.extend_from_slice(&0.125f64.to_le_bytes());
            bytes.push(0x0b);
            push_int(&mut bytes, 0x15, 1, int_width);
            push_cache_first_remainder(&mut bytes, int_width);

            let solved = solved_curve();
            let toks = crate::nurbs::toks::lex_test_span(&bytes, int_width)
                .expect("valid single-record byte fixture");
            let table = crate::nurbs::toks::test_table(&bytes, int_width)
                .expect("valid single-record byte fixture");
            let mut cur = Cur::at(&toks, 0);
            let context = cache_first_curve_context(&asm_decode_ctx, &mut cur, &table)
                .transpose()
                .expect("decode the cache-first curve context")
                .unwrap_or_else(|| {
                    panic!("parameterized cache-first context at width {int_width}")
                });
            // Every field of the context is read: the walk ends on the last
            // token of the ASM extension integer.
            assert_eq!(cur.pos(), toks.len());
            assert_eq!(context.form.revision.get(), 23_100);
            assert!(context.form.cache.parameterization().is_some());
            let (context, form) =
                context.into_intersection(nurbs_curve_parameter_domain(&solved).unwrap());
            let parameterization = match form.cache {
                cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(
                    value,
                ) => value,
                cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache { .. } => {
                    panic!("parameterized cache-first context")
                }
            };
            assert_eq!(parameterization.interval, [Some(0.125), None]);
            assert_eq!(parameterization.closed_form, 1);
            assert_eq!(form.extension, 7);
            assert_eq!(form.solved_range, [None, None]);
            // Absent solved-interval endpoints inherit the solved domain.
            assert_eq!(context.parameter_range, [0.0, 1.0]);
        }
    }

    /// A cache form with no defined grammar fails, so the containing record is
    /// retained verbatim rather than misparsed.
    #[test]
    fn undefined_cache_form_is_rejected_for_verbatim_retention() {
        let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
        let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &asm_decode_arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("test decode context");
        for int_width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = Vec::new();
            push_int(&mut bytes, 0x04, 23_100, int_width);
            push_int(&mut bytes, 0x15, 1, int_width);
            push_cache_first_remainder(&mut bytes, int_width);

            let toks = crate::nurbs::toks::lex_test_span(&bytes, int_width)
                .expect("valid single-record byte fixture");
            let table = crate::nurbs::toks::test_table(&bytes, int_width)
                .expect("valid single-record byte fixture");
            let mut cur = Cur::at(&toks, 0);
            assert!(cache_first_curve_context(&asm_decode_ctx, &mut cur, &table)
                .transpose()
                .expect("decode the cache-first curve context")
                .is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve_nubs_tokens() -> Vec<Token> {
        vec![
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
            Token::Double(0.0),
            Token::Double(0.0),
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(0.0),
            Token::Double(0.0),
        ]
    }

    #[test]
    fn single_pass_dispatch_matches_all_constructions() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_recursion_depth = 8;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test ctx");

        // Legacy alias `exactcur` with owned `nubs` cache inside its scope + `ref 1` delegation.
        let mut exact_scope = vec![Token::SubtypeOpen, Token::Ident("exactcur".into())];
        exact_scope.extend(curve_nubs_tokens());
        exact_scope.push(Token::Double(0.01));
        exact_scope.push(Token::SubtypeClose);
        let ref_wrapper = vec![
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(0),
            Token::SubtypeClose,
        ];
        let table = SubtypeTable::from_definitions(vec![(exact_scope.clone().into(), 0)]);

        for toks in [&exact_scope, &ref_wrapper] {
            let decoded = procedural_curve_resolving_refs(&ctx, toks, &table)
                .expect("curve candidate")
                .expect("curve decodes");
            assert!(matches!(
                decoded.construction,
                ProceduralCurveConstruction::Exact
            ));
        }

        // Unbalanced tokens return None while restoring headroom.
        let before = ctx.nesting_headroom();
        assert!(procedural_curve_resolving_refs(&ctx, &[Token::SubtypeClose], &table).is_none());
        assert_eq!(ctx.nesting_headroom(), before);
    }

    /// `intcurve`, the sense, and a `helix_int_cur` scope with the given axis
    /// and the given fields after it.
    fn embedded_helix_tokens(
        reversed: bool,
        release: bool,
        axis: [f64; 3],
        after: &[Token],
    ) -> Vec<Token> {
        let mut tokens = vec![
            Token::Ident("intcurve".into()),
            if reversed { Token::True } else { Token::False },
            Token::SubtypeOpen,
            Token::Ident("helix_int_cur".into()),
        ];
        if release {
            tokens.push(Token::Long(22_601));
        }
        let vector = |value: [f64; 3]| {
            if release {
                Token::Vector3(value)
            } else {
                Token::Position(value)
            }
        };
        tokens.extend([
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(6.0),
            Token::Position([1.0, 2.0, 3.0]),
            vector([2.0, 0.0, 0.0]),
            vector([0.0, 2.0, 0.0]),
            vector([0.0, 0.0, 4.0]),
            Token::Double(0.0),
            Token::Vector3(axis),
        ]);
        tokens.extend_from_slice(after);
        tokens.push(Token::SubtypeClose);
        tokens
    }

    fn helix_nulls() -> [Token; 4] {
        ["null_surface", "null_surface", "nullbs", "nullbs"].map(|name| Token::Ident(name.into()))
    }

    fn read_embedded_helix(tokens: &[Token], table: &SubtypeTable) -> Option<HelixDefinition> {
        embedded_cacheless_helix(&mut Cur::at(tokens, 0), table)
    }

    #[test]
    fn embedded_cacheless_helix_reads_inline_and_referenced_scopes() {
        let empty = SubtypeTable::from_definitions(Vec::new());
        let axis = [0.0, 0.0, 1.0];
        for (release, after) in [(true, helix_nulls().to_vec()), (false, Vec::new())] {
            let tokens = embedded_helix_tokens(false, release, axis, &after);
            let mut cur = Cur::at(&tokens, 0);
            let helix = embedded_cacheless_helix(&mut cur, &empty).expect("inline helix");
            assert_eq!(cur.pos(), tokens.len());
            assert_eq!(helix.angle_range, [0.0, 6.0]);
            assert_eq!(helix.center, Point3::new(10.0, 20.0, 30.0));
            assert_eq!(helix.pitch, Vector3::new(0.0, 0.0, 40.0));
        }

        let inline = embedded_helix_tokens(false, true, axis, &helix_nulls());
        let table = SubtypeTable::from_definitions(vec![(inline[2..].to_vec().into(), 0)]);
        let referenced = [
            Token::Ident("intcurve".into()),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(0),
            Token::SubtypeClose,
        ];
        let helix = read_embedded_helix(&referenced, &table).expect("referenced helix");
        assert_eq!(helix.angle_range, [0.0, 6.0]);
        assert!(read_embedded_helix(&referenced, &empty).is_none());
    }

    #[test]
    fn embedded_cacheless_helix_refuses_what_it_cannot_state() {
        let empty = SubtypeTable::from_definitions(Vec::new());
        let axis = [0.0, 0.0, 1.0];
        let refused = [
            embedded_helix_tokens(true, true, axis, &helix_nulls()),
            embedded_helix_tokens(false, true, [0.0; 3], &helix_nulls()),
            embedded_helix_tokens(false, true, axis, &curve_nubs_tokens()),
            embedded_helix_tokens(false, true, axis, &helix_nulls()[..2]),
        ];
        for tokens in refused {
            assert!(read_embedded_helix(&tokens, &empty).is_none());
        }
        let mut other = embedded_helix_tokens(false, true, axis, &helix_nulls());
        other[3] = Token::Ident("exact_int_cur".into());
        assert!(read_embedded_helix(&other, &empty).is_none());
    }
}
