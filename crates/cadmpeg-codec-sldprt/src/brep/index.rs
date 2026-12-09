// SPDX-License-Identifier: Apache-2.0
use super::replay_solves::ReplaySolves;
use super::{
    blend, intersection, offset, parse_carrier, parse_carrier_for_role, sp_curve, spline, subset,
    sweep, Carrier, CurveCarrier, SurfaceCarrier,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::report::loss::LossNote;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// An exact carrier or a derived intersection carrier.
pub(super) enum IndexedCurve {
    Exact(CurveCarrier),
    Derived(intersection::IntersectionCarrier),
}

impl IndexedCurve {
    /// Returns the curve carrier for either provenance variant.
    pub(super) fn carrier(&self) -> &CurveCarrier {
        match self {
            Self::Exact(carrier) => carrier,
            Self::Derived(intersection) => &intersection.carrier,
        }
    }
}

/// The first and last poles of a polynomial NURBS curve.
fn nurbs_ends(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Option<[cadmpeg_ir::math::Point3; 2]> {
    let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows() else {
        return None;
    };
    Some([points.first()?.get(), points.last()?.get()])
}

/// A bounded wrapper of an intersection whose chart is absent: the curve is
/// the intersection of `supports` between the wrapper's two stored ends.
struct TracedWrapper {
    attr: u32,
    offset: usize,
    end: usize,
    supports: [u32; 2],
    ends: [cadmpeg_ir::math::Point3; 2],
}

/// Rolling balls already resolved for one face, keyed by blend attribute and
/// nesting depth.
pub(super) type BlendMemo<'a, 'ctx> =
    RefCell<HashMap<(u32, usize), Option<std::rc::Rc<super::blend_fit::BlendGeometry<'a, 'ctx>>>>>;

/// Blends a rolling-ball support may nest within one another.
// resource-cap: MAX_BLEND_NESTING = 4
const MAX_BLEND_NESTING: usize = 3;
/// Worker threads that refine the intersection charts of one carrier index.
// resource-cap: MAX_CHART_WORKERS = N
const MAX_CHART_WORKERS: usize = 8;

#[derive(Default)]
pub(super) struct CarrierIndex {
    curves: HashMap<u32, IndexedCurve>,
    surfaces: HashMap<u32, SurfaceCarrier>,
    /// Swept/spun surface constructions, resolved to a patch at face binding.
    sweeps: HashMap<u32, sweep::SweepCarrier>,
    /// Constant-radius rolling-ball constructions, resolved at face binding.
    blends: HashMap<u32, blend::BlendCarrier>,
    /// Exact offset-surface constructions, resolved recursively at face binding.
    offsets: HashMap<u32, offset::OffsetCarrier>,
    /// Zero-offset surface pairs referenced by rolling-ball constructions.
    blend_support_pairs: HashMap<u32, blend::SupportPairCarrier>,
    /// Compact curves whose records share one attribute and geometry but not
    /// one orientation marker (spec §7.2).
    marker_conflicts: HashSet<u32>,
    /// Indexes that two different analytic or B-surface readings of one
    /// stream claim (spec §7, GC-09).
    surface_conflicts: HashSet<u32>,
    /// Curve identities whose records in one stream hold differing geometry,
    /// and surface identities whose records differ only in a sense field
    /// (open item GC-08). Surface identities with differing geometry are
    /// `surface_conflicts` instead.
    duplicate_identities: HashSet<u32>,
    /// Blend-boundary records naming one side of a rolling-ball construction.
    blend_bounds: HashMap<u32, blend::BlendBoundCarrier>,
    /// Intersection records whose chart is absent, with their supports.
    chartless_intersections: HashMap<u32, [u32; 2]>,
    /// Bounded wrappers of chartless intersections, traced at refinement.
    traced: Vec<TracedWrapper>,
    /// The stored chordal error of each intersection chart refined onto its
    /// exact intersection.
    stored_chordal_errors: HashMap<u32, f64>,
    /// `SP_CURVE` records whose `b_curve` decodes (spec §7.6).
    sp_curves: HashMap<u32, sp_curve::SpCurve>,
    /// Bounded curves on an `SP_CURVE`, the curves of a tolerant edge's fins.
    surface_curves: HashMap<u32, sp_curve::SurfaceCurveCarrier>,
    /// Spline carriers whose pole and weight lanes do not pair, each a loss
    /// naming its attribute id and the pairing's own refusal.
    pub(super) lane_refusals: Vec<LossNote>,
    /// The exact spines of the rolling-ball blends built over these carriers.
    pub(super) solved_spines: super::blend_fit::SolvedSpines,
}

impl CarrierIndex {
    /// Index `carrier`. It replaces an earlier carrier of its attribute, and
    /// an earlier record of other geometry makes the attribute a duplicate
    /// identity.
    pub(super) fn insert(&mut self, carrier: Carrier) {
        match carrier {
            Carrier::Curve(carrier) => {
                if let Some(IndexedCurve::Exact(known)) = self.curves.get(&carrier.attr) {
                    if known.geometry == carrier.geometry {
                        if known.marker_reversed != carrier.marker_reversed {
                            self.marker_conflicts.insert(carrier.attr);
                        }
                    } else if known.offset != carrier.offset {
                        self.duplicate_identities.insert(carrier.attr);
                    }
                }
                self.curves
                    .insert(carrier.attr, IndexedCurve::Exact(carrier));
            }
            Carrier::Surface(carrier) => {
                if let Some(known) = self.surfaces.get(&carrier.attr) {
                    if known.geometry != carrier.geometry {
                        self.surface_conflicts.insert(carrier.attr);
                    } else if known.orientation_reversed != carrier.orientation_reversed
                        || known.marker_reversed != carrier.marker_reversed
                    {
                        // The records agree on the surface and differ only in
                        // a sense field: the later record supplies the sense,
                        // and the decode charges the assumption.
                        self.duplicate_identities.insert(carrier.attr);
                    }
                }
                self.surfaces.insert(carrier.attr, carrier);
            }
        }
    }

    /// The number of curve and surface identities with records of differing
    /// geometry in one stream.
    pub(super) fn duplicate_identity_count(&self) -> usize {
        self.duplicate_identities.len()
    }

    pub(super) fn curve(&self, attr: u32) -> Option<&IndexedCurve> {
        self.curves.get(&attr)
    }

    /// Whether compact records of `attr` disagree on their marker (spec §7.2).
    pub(super) fn marker_conflict(&self, attr: u32) -> bool {
        self.marker_conflicts.contains(&attr)
    }

    pub(super) fn curve_attrs(&self) -> HashSet<u32> {
        self.curves.keys().copied().collect()
    }

    /// The chordal error a refined intersection chart was stored with.
    pub(super) fn stored_chordal_error(&self, attr: u32) -> Option<f64> {
        self.stored_chordal_errors.get(&attr).copied()
    }

    /// The supports of an intersection record whose chart is absent.
    pub(super) fn chartless_intersection(&self, attr: u32) -> Option<[u32; 2]> {
        self.chartless_intersections.get(&attr).copied()
    }

    fn surface_category_ambiguous(&self, attr: u32) -> bool {
        self.surface_conflicts.contains(&attr) || self.surface_categories_conflict(attr)
    }

    fn surface_categories_conflict(&self, attr: u32) -> bool {
        usize::from(self.surfaces.contains_key(&attr))
            + usize::from(self.sweeps.contains_key(&attr))
            + usize::from(self.blends.contains_key(&attr))
            + usize::from(self.offsets.contains_key(&attr))
            > 1
    }

    pub(super) fn has_surface_category_conflict(&self) -> bool {
        self.surfaces
            .keys()
            .chain(self.sweeps.keys())
            .chain(self.blends.keys())
            .chain(self.offsets.keys())
            .any(|attr| self.surface_categories_conflict(*attr))
    }

    /// Indexes that two different analytic or B-surface readings of one
    /// stream claim, in ascending order.
    pub(super) fn surface_reading_conflicts(&self) -> Vec<u32> {
        let mut attrs: Vec<_> = self.surface_conflicts.iter().copied().collect();
        attrs.sort_unstable();
        attrs
    }

    pub(super) fn surface(&self, attr: u32) -> Option<&SurfaceCarrier> {
        if self.surface_category_ambiguous(attr) {
            None
        } else {
            self.surfaces.get(&attr)
        }
    }

    /// Swept/spun surface construction carried by one attribute.
    pub(super) fn sweep(&self, attr: u32) -> Option<&sweep::SweepCarrier> {
        if self.surface_category_ambiguous(attr) {
            None
        } else {
            self.sweeps.get(&attr)
        }
    }

    /// Whether any `SP_CURVE` record decoded.
    pub(super) fn has_sp_curves(&self) -> bool {
        !self.sp_curves.is_empty()
    }

    /// The `SP_CURVE` record carried by `attr` (spec §7.6).
    pub(super) fn sp_curve(&self, attr: u32) -> Option<&sp_curve::SpCurve> {
        self.sp_curves.get(&attr)
    }

    /// A bounded curve on an `SP_CURVE` carried by `attr` (spec §7.6).
    pub(super) fn surface_curve(&self, attr: u32) -> Option<&sp_curve::SurfaceCurveCarrier> {
        self.surface_curves.get(&attr)
    }

    /// The support of an `SP_CURVE` on carrier `attr`: a surface carrier,
    /// else a swept or spun construction, else an offset of a surface carrier.
    pub(super) fn sp_curve_support(&self, attr: u32) -> Option<sp_curve::ResolvedSupport<'_>> {
        if let Some(surface) = self.surface(attr) {
            return Some(sp_curve::ResolvedSupport::Surface(&surface.geometry));
        }
        self.sweep_support(attr)
            .map(sp_curve::ResolvedSupport::Sweep)
            .or_else(|| {
                self.offset_support(attr)
                    .map(sp_curve::ResolvedSupport::Offset)
            })
    }

    /// The swept or spun construction `attr` as an `SP_CURVE` support: its
    /// profile carrier and its spin or sweep, when the profile decodes.
    pub(super) fn sweep_support(&self, attr: u32) -> Option<sp_curve::SweepSupport> {
        let construction = self.sweep(attr)?;
        let profile = self.curves.get(&construction.profile_attr)?;
        Some(sp_curve::SweepSupport {
            profile: profile.carrier().geometry.clone(),
            kind: construction.kind.clone(),
        })
    }

    pub(super) fn exact_swept_support(
        &self,
        attr: u32,
    ) -> Option<(&sweep::SweepCarrier, &CurveCarrier)> {
        let sweep = self.sweep(attr)?;
        if !sweep.positive_sense || !matches!(sweep.kind, sweep::SweepKind::Swept { .. }) {
            return None;
        }
        let IndexedCurve::Exact(profile) = self.curve(sweep.profile_attr)? else {
            return None;
        };
        sweep::native_profile_parameters(&profile.geometry).then_some((sweep, profile))
    }

    /// The offset `attr` of a surface carrier as an `SP_CURVE` support.
    pub(super) fn offset_support(&self, attr: u32) -> Option<sp_curve::OffsetSupport> {
        let offset = self.offsets.get(&attr)?;
        let base = self.surfaces.get(&offset.support)?;
        Some(sp_curve::OffsetSupport {
            base: base.geometry.clone(),
            distance: offset.distance.get(),
        })
    }

    /// Constant-radius rolling-ball construction carried by `attr`.
    pub(super) fn blend(&self, attr: u32) -> Option<&blend::BlendCarrier> {
        if self.surface_category_ambiguous(attr) {
            None
        } else {
            self.blends.get(&attr)
        }
    }

    /// Exact offset-surface construction carried by `attr`.
    pub(super) fn offset(&self, attr: u32) -> Option<&offset::OffsetCarrier> {
        if self.surface_category_ambiguous(attr) {
            None
        } else {
            self.offsets.get(&attr).filter(|carrier| {
                carrier.transferable
                    && (!carrier.unchecked || self.offset_support_is_typed(carrier.support))
            })
        }
    }

    fn offset_support_is_typed(&self, mut attr: u32) -> bool {
        for _ in 0..=self.offsets.len() {
            if self.surface(attr).is_some() {
                return true;
            }
            if self.sweep(attr).is_some() {
                return self.exact_swept_support(attr).is_some();
            }
            if self.surface_category_ambiguous(attr) {
                return false;
            }
            let Some(offset) = self.offsets.get(&attr).filter(|offset| offset.transferable) else {
                return false;
            };
            attr = offset.support;
        }
        false
    }

    pub(super) fn closed_offset_surface(&self, attr: u32) -> bool {
        let Some(offset) = self.offset(attr) else {
            return false;
        };
        let mut support = offset.support;
        for _ in 0..=self.offsets.len() {
            if let Some(surface) = self.surface(support) {
                return matches!(surface.geometry.solved(), Some(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs)
                ) if nurbs.u_periodic() && nurbs.v_periodic());
            }
            let Some(offset) = self.offset(support) else {
                return false;
            };
            support = offset.support;
        }
        false
    }

    pub(super) fn has_unvalidated_offset(&self) -> bool {
        self.offsets.keys().any(|attr| self.offset(*attr).is_none())
    }

    /// Zero-offset surface pair carried by `attr`.
    pub(super) fn blend_support_pair(&self, attr: u32) -> Option<&blend::SupportPairCarrier> {
        self.blend_support_pairs.get(&attr)
    }

    /// The wedge of the support pair at `attr` about `spine` over the face
    /// with `vertices`, when both its members are surface carriers.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn support_pair_wedge<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        attr: u32,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        vertices: &[cadmpeg_ir::math::Point3],
    ) -> Result<Option<super::blend_fit::Wedge<'a>>, cadmpeg_core::CodecError> {
        let Some(pair) = self.blend_support_pairs.get(&attr) else {
            return Ok(None);
        };
        let [Some(first), Some(second)] = pair.supports.map(|member| self.surfaces.get(&member))
        else {
            return Ok(None);
        };
        super::blend_fit::Wedge::new(ctx, spine, [&first.geometry, &second.geometry], vertices)
    }

    /// Refine each degree-one chart onto the exact intersection of its
    /// supports, and trace each chartless wrapper between its ends. A chart
    /// that does not refine keeps its stored points and chordal error.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn refine_intersections(
        &mut self,
        ctx: &DecodeContext<'_>,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut refined_curves = Vec::new();
        let mut traced_curves = Vec::new();
        {
            let spines: HashSet<u32> = self.blends.values().map(|blend| blend.spine).collect();
            // Attribute order makes the first refusal deterministic. A
            // blend's center solve reproduces its spine chart.
            let mut charts = self
                .curves
                .iter()
                .filter_map(|(attr, curve)| match curve {
                    IndexedCurve::Derived(intersection) if !spines.contains(attr) => {
                        Some((*attr, intersection))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            charts.sort_unstable_by_key(|(attr, _)| *attr);
            let refine = |ctx: &DecodeContext<'_>,
                          &(attr, intersection): &(u32, &intersection::IntersectionCarrier)| {
                Ok::<_, cadmpeg_core::CodecError>(
                    self.refined_chart(ctx, solves, intersection)?
                        .map(|refined| (attr, refined)),
                )
            };
            let workers = cadmpeg_core::parallelism().min(MAX_CHART_WORKERS);
            let forked = ctx.fork_prefix(workers, &charts, |ctx, chart| refine(ctx, chart).ok());
            let committed = forked.len();
            refined_curves.extend(forked.into_iter().flatten());
            for chart in charts.iter().skip(committed) {
                refined_curves.extend(refine(ctx, chart)?);
            }
            for traced in &self.traced {
                let [first, second] = traced.supports;
                let memo: BlendMemo<'_, '_> = RefCell::new(HashMap::new());
                let blends = [
                    self.blend_geometry(ctx, first, &traced.ends, &memo)?,
                    self.blend_geometry(ctx, second, &traced.ends, &memo)?,
                ];
                for blend in memo.borrow().values().flatten() {
                    blend.reset_seed();
                }
                let Some(supports) = self.chart_supports(traced.supports, &blends) else {
                    continue;
                };
                if let Some(refined) =
                    ReplaySolves::trace_chart(solves, ctx, traced.ends, supports)?
                {
                    traced_curves.push((
                        traced.attr,
                        traced.offset,
                        traced.end,
                        traced.supports,
                        refined,
                    ));
                }
            }
        }
        for (attr, refined) in refined_curves {
            if let Some(IndexedCurve::Derived(intersection)) = self.curves.get_mut(&attr) {
                if let Some(stored) = intersection.support_data.fit_tolerance_mm {
                    self.stored_chordal_errors.insert(attr, stored);
                }
                intersection.carrier.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(refined.curve),
                );
                intersection.support_data.fit_tolerance_mm = Some(
                    refined
                        .chord_error_mm
                        .max(super::chart_refine::REFINED_CHORD_TOLERANCE_MM),
                );
            }
        }
        for (attr, offset, end, supports, refined) in traced_curves {
            self.curves.entry(attr).or_insert(IndexedCurve::Derived(
                intersection::IntersectionCarrier {
                    carrier: CurveCarrier {
                        attr,
                        offset,
                        end,
                        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(refined.curve),
                        ),
                        parameter_range: None,
                        marker_reversed: None,
                    },
                    support_data: intersection::IntersectionSupportData {
                        supports,
                        fit_tolerance_mm: Some(
                            refined
                                .chord_error_mm
                                .max(super::chart_refine::REFINED_CHORD_TOLERANCE_MM),
                        ),
                        support_uv: None,
                    },
                },
            ));
        }
        Ok(())
    }

    /// The refinement of one intersection chart onto the exact
    /// intersection of its supports, when its ends and departure lie within
    /// the stored chordal error.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    fn refined_chart(
        &self,
        ctx: &DecodeContext<'_>,
        solves: Option<&ReplaySolves>,
        intersection: &intersection::IntersectionCarrier,
    ) -> Result<Option<super::chart_refine::RefinedChart>, cadmpeg_core::CodecError> {
        let [first, second] = intersection.support_data.supports;
        let ends = match &intersection.carrier.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(stored),
            ) => nurbs_ends(stored),
            _ => None,
        };
        let ends = ends.as_ref().map_or(&[][..], |ends| &ends[..]);
        let memo: BlendMemo<'_, '_> = RefCell::new(HashMap::new());
        let blends = [
            self.blend_geometry(ctx, first, ends, &memo)?,
            self.blend_geometry(ctx, second, ends, &memo)?,
        ];
        for blend in memo.borrow().values().flatten() {
            blend.reset_seed();
        }
        let Some(supports) = self.chart_supports(intersection.support_data.supports, &blends)
        else {
            return Ok(None);
        };
        let Some(tolerance) = intersection.support_data.fit_tolerance_mm else {
            return Ok(None);
        };
        let Some(refined) =
            ReplaySolves::refine_chart(solves, ctx, &intersection.carrier.geometry, supports)?
        else {
            return Ok(None);
        };
        let reaches = match &intersection.carrier.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(stored),
            ) => match (nurbs_ends(stored), nurbs_ends(&refined.curve)) {
                (Some(stored), Some(solved)) => {
                    stored[0].distance(solved[0]) <= tolerance
                        && stored[1].distance(solved[1]) <= tolerance
                }
                _ => false,
            },
            _ => false,
        };
        Ok((reaches && refined.chord_error_mm <= tolerance).then_some(refined))
    }

    /// The two supports of an intersection: a surface carrier, the pipe of a
    /// blend, or a blend side's contact track that a blend-boundary record
    /// names.
    fn chart_supports<'s, 'g, 'ctx>(
        &'s self,
        attrs: [u32; 2],
        blends: &'s [Option<std::rc::Rc<super::blend_fit::BlendGeometry<'g, 'ctx>>>; 2],
    ) -> Option<[super::chart_refine::Support<'s, 'g, 'ctx>; 2]> {
        let support = |slot: usize| -> Option<super::chart_refine::Support<'s, 'g, 'ctx>> {
            let attr = attrs[slot];
            if let Some(surface) = self.surfaces.get(&attr) {
                return Some(super::chart_refine::Support::Analytic(&surface.geometry));
            }
            let blend = blends[slot].as_deref()?;
            match self.blend_bounds.get(&attr) {
                Some(bound) => Some(super::chart_refine::Support::Track(blend, 1 - bound.side)),
                None => Some(super::chart_refine::Support::Pipe(blend)),
            }
        };
        Some([support(0)?, support(1)?])
    }

    /// The rolling ball of the blend carried by `attr`, or of the blend a
    /// blend-boundary record at `attr` names, over the stretch of its spine
    /// that `vertices` span.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    fn blend_geometry<'a, 'ctx>(
        &'a self,
        ctx: &'a DecodeContext<'ctx>,
        attr: u32,
        vertices: &[cadmpeg_ir::math::Point3],
        memo: &BlendMemo<'a, 'ctx>,
    ) -> Result<
        Option<std::rc::Rc<super::blend_fit::BlendGeometry<'a, 'ctx>>>,
        cadmpeg_core::CodecError,
    > {
        self.nested_blend_geometry(ctx, attr, 0, vertices, memo)
    }

    /// The rolling ball of the blend carried by `attr`, `depth` supports
    /// below the blend asked for, when its spine resolves and each support is
    /// analytic or itself such a blend. A support pair takes its wedge over
    /// the face with `vertices`. `memo` shares each blend's rolling ball
    /// between the supports of that face.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    fn nested_blend_geometry<'a, 'ctx>(
        &'a self,
        ctx: &'a DecodeContext<'ctx>,
        attr: u32,
        depth: usize,
        vertices: &[cadmpeg_ir::math::Point3],
        memo: &BlendMemo<'a, 'ctx>,
    ) -> Result<
        Option<std::rc::Rc<super::blend_fit::BlendGeometry<'a, 'ctx>>>,
        cadmpeg_core::CodecError,
    > {
        if depth > MAX_BLEND_NESTING {
            return Ok(None);
        }
        let attr = self
            .blend_bounds
            .get(&attr)
            .map_or(attr, |bound| bound.blend);
        if let Some(known) = memo.borrow().get(&(attr, depth)) {
            return Ok(known.clone());
        }
        let geometry = self.solve_blend_geometry(ctx, attr, depth, vertices, memo)?;
        memo.borrow_mut().insert((attr, depth), geometry.clone());
        Ok(geometry)
    }

    fn solve_blend_geometry<'a, 'ctx>(
        &'a self,
        ctx: &'a DecodeContext<'ctx>,
        attr: u32,
        depth: usize,
        vertices: &[cadmpeg_ir::math::Point3],
        memo: &BlendMemo<'a, 'ctx>,
    ) -> Result<
        Option<std::rc::Rc<super::blend_fit::BlendGeometry<'a, 'ctx>>>,
        cadmpeg_core::CodecError,
    > {
        let Some(blend) = self.blends.get(&attr) else {
            return Ok(None);
        };
        let Some(spine) = self.curves.get(&blend.spine) else {
            return Ok(None);
        };
        let spine = &spine.carrier().geometry;
        let mut sides: [Vec<super::blend_fit::Side<'a, 'ctx>>; 2] = [Vec::new(), Vec::new()];
        for (slot, support) in blend.supports.iter().enumerate() {
            let (blend::BlendSupportRef::Surface(reference)
            | blend::BlendSupportRef::Pair(reference)) = *support;
            let members = match self.blend_support_pairs.get(&reference) {
                Some(pair) => match pair.supports.map(|member| self.surfaces.get(&member)) {
                    [Some(first), Some(second)] => {
                        let Some(wedge) = super::blend_fit::Wedge::new(
                            ctx,
                            spine,
                            [&first.geometry, &second.geometry],
                            vertices,
                        )?
                        else {
                            return Ok(None);
                        };
                        sides[slot].push(super::blend_fit::Side::Wedge(wedge));
                        continue;
                    }
                    _ => pair.supports.to_vec(),
                },
                None => vec![reference],
            };
            for member in members {
                let Some(side) = self.nested_blend_side(ctx, member, depth, vertices, memo)? else {
                    return Ok(None);
                };
                sides[slot].push(side);
            }
        }
        Ok(super::blend_fit::BlendGeometry::new(
            ctx,
            spine,
            sides,
            blend.signed_radius,
            &self.solved_spines,
        )
        .map(std::rc::Rc::new))
    }

    /// The support at `attr` as a blend side of the face with `vertices`: its
    /// surface carrier, or the rolling ball of the blend it carries.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn blend_side<'a, 'ctx>(
        &'a self,
        ctx: &'a DecodeContext<'ctx>,
        attr: u32,
        vertices: &[cadmpeg_ir::math::Point3],
        memo: &BlendMemo<'a, 'ctx>,
    ) -> Result<Option<super::blend_fit::Side<'a, 'ctx>>, cadmpeg_core::CodecError> {
        for blend in memo.borrow().values().flatten() {
            blend.reset_seed();
        }
        self.nested_blend_side(ctx, attr, 0, vertices, memo)
    }

    fn nested_blend_side<'a, 'ctx>(
        &'a self,
        ctx: &'a DecodeContext<'ctx>,
        attr: u32,
        depth: usize,
        vertices: &[cadmpeg_ir::math::Point3],
        memo: &BlendMemo<'a, 'ctx>,
    ) -> Result<Option<super::blend_fit::Side<'a, 'ctx>>, cadmpeg_core::CodecError> {
        match self.surfaces.get(&attr) {
            Some(surface) => Ok(Some(super::blend_fit::Side::Surface(&surface.geometry))),
            None => Ok(self
                .nested_blend_geometry(ctx, attr, depth + 1, vertices, memo)?
                .map(super::blend_fit::Side::Blend)),
        }
    }

    pub(super) fn insert_intersection(&mut self, intersection: intersection::IntersectionCarrier) {
        self.curves
            .entry(intersection.carrier.attr)
            .or_insert(IndexedCurve::Derived(intersection));
    }

    #[cfg(test)]
    pub(super) fn insert_chartless(&mut self, attr: u32, supports: [u32; 2]) {
        self.chartless_intersections.insert(attr, supports);
    }

    #[cfg(test)]
    fn insert_blend_support_pair(&mut self, attr: u32, carrier: blend::SupportPairCarrier) {
        self.blend_support_pairs.insert(attr, carrier);
    }

    /// Drop every carrier whose attribute `attrs` holds.
    /// The attribute of every carrier of `self`.
    pub(super) fn attrs(&self) -> impl Iterator<Item = u32> + '_ {
        self.curves
            .keys()
            .chain(self.surfaces.keys())
            .chain(self.sp_curves.keys())
            .chain(self.surface_curves.keys())
            .chain(self.sweeps.keys())
            .chain(self.blends.keys())
            .chain(self.offsets.keys())
            .chain(self.blend_support_pairs.keys())
            .chain(self.blend_bounds.keys())
            .chain(self.chartless_intersections.keys())
            .copied()
            .chain(self.traced.iter().map(|traced| traced.attr))
    }

    pub(super) fn remove_attrs(&mut self, attrs: &HashSet<u32>) {
        let keep = |attr: &u32| !attrs.contains(attr);
        self.duplicate_identities.retain(keep);
        self.curves.retain(|attr, _| keep(attr));
        self.surfaces.retain(|attr, _| keep(attr));
        self.surface_conflicts.retain(keep);
        self.sp_curves.retain(|attr, _| keep(attr));
        self.surface_curves.retain(|attr, _| keep(attr));
        self.sweeps.retain(|attr, _| keep(attr));
        self.blends.retain(|attr, _| keep(attr));
        self.offsets.retain(|attr, _| keep(attr));
        self.blend_support_pairs.retain(|attr, _| keep(attr));
        self.blend_bounds.retain(|attr, _| keep(attr));
        self.chartless_intersections.retain(|attr, _| keep(attr));
        self.stored_chordal_errors.retain(|attr, _| keep(attr));
        self.traced.retain(|traced| keep(&traced.attr));
    }

    pub(super) fn merge_missing(&mut self, other: Self) {
        for attr in other.marker_conflicts {
            if !self.curves.contains_key(&attr) {
                self.marker_conflicts.insert(attr);
            }
        }
        for attr in other.surface_conflicts {
            if !self.surfaces.contains_key(&attr) {
                self.surface_conflicts.insert(attr);
            }
        }
        for attr in other.duplicate_identities {
            if !self.curves.contains_key(&attr) && !self.surfaces.contains_key(&attr) {
                self.duplicate_identities.insert(attr);
            }
        }
        merge_missing_map(&mut self.curves, other.curves);
        merge_missing_map(&mut self.surfaces, other.surfaces);
        merge_missing_map(&mut self.sp_curves, other.sp_curves);
        merge_missing_map(&mut self.surface_curves, other.surface_curves);
        merge_missing_map(&mut self.sweeps, other.sweeps);
        merge_missing_map(&mut self.blends, other.blends);
        merge_missing_map(&mut self.offsets, other.offsets);
        merge_missing_map(&mut self.blend_support_pairs, other.blend_support_pairs);
        merge_missing_map(&mut self.blend_bounds, other.blend_bounds);
        merge_missing_map(
            &mut self.chartless_intersections,
            other.chartless_intersections,
        );
        let mut known = self
            .traced
            .iter()
            .map(|traced| traced.attr)
            .collect::<HashSet<_>>();
        for traced in other.traced {
            if known.insert(traced.attr) {
                self.traced.push(traced);
            }
        }
        self.lane_refusals.extend(other.lane_refusals);
    }
}

fn merge_missing_map<K: Eq + Hash, V>(target: &mut HashMap<K, V>, source: HashMap<K, V>) {
    for (key, value) in source {
        target.entry(key).or_insert(value);
    }
}

/// Scan the whole stream body for compact analytic carriers, keyed by attribute
/// id. Of the curve records of one family and identity, the record at the
/// largest byte offset is kept, and a B-spline record replaces a compact
/// analytic record of its identity (open item GC-08). Two different surface
/// readings of one identity in one stream define no surface at that identity
/// (GC-09). Cross-stream precedence is applied by [`CarrierIndex::merge_missing`]:
/// the partition carrier remains authoritative and a deltas carrier fills only
/// an absent identity.
pub(super) fn scan_carriers(
    ctx: &DecodeContext<'_>,
    body: &[u8],
) -> Result<CarrierIndex, cadmpeg_core::CodecError> {
    scan_carriers_with_framing(ctx, body, Framing::Scan(None), &HashSet::new())
}

/// Index the carriers of `body` with its compact analytic and NURBS carriers
/// taken from `carriers`, read from the stream's node sequence, leaving out
/// the identities that `exclude` holds.
pub(super) fn index_carriers_with_nodes(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    carriers: NodeCarriers,
    deltas: Option<bool>,
    exclude: &HashSet<u32>,
) -> Result<CarrierIndex, cadmpeg_core::CodecError> {
    scan_carriers_with_framing(
        ctx,
        body,
        Framing::Nodes(Box::new(carriers), deltas),
        exclude,
    )
}

/// The carriers of one stream read from its node sequence. A family that
/// the node sequence does not supply is scanned.
#[derive(Default, Clone)]
pub(super) struct NodeCarriers {
    pub(super) analytic: Option<Vec<Carrier>>,
    pub(super) splines: Option<spline::nodes::NodeSplines>,
    pub(super) offsets: Option<HashMap<u32, offset::OffsetCarrier>>,
    pub(super) blends: Option<blend::BlendCarriers>,
    pub(super) sweeps: Option<HashMap<u32, sweep::SweepCarrier>>,
    pub(super) sp_curves: Option<HashMap<u32, sp_curve::SpCurve>>,
    pub(super) bounded: Option<Vec<subset::Bounded>>,
    pub(super) intersections: Option<intersection::Inputs>,
    pub(super) lane_refusals: Vec<LossNote>,
}

impl NodeCarriers {
    /// Each offset, `SP_CURVE`, and intersection carrier and a surface
    /// identity it names.
    pub(super) fn reference_edges(&self) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        if let Some(offsets) = &self.offsets {
            out.extend(offsets.iter().map(|(attr, offset)| (*attr, offset.support)));
        }
        if let Some(curves) = &self.sp_curves {
            out.extend(curves.iter().map(|(attr, curve)| (*attr, curve.surface)));
        }
        if let Some(inputs) = &self.intersections {
            out.extend(inputs.support_edges());
        }
        out
    }
}

/// The source of the compact analytic and NURBS carriers of one stream body.
enum Framing {
    /// Scan every `00 TT` offset; `Some(deltas)` selects one record framing.
    Scan(Option<bool>),
    /// Carriers read from the node sequence; a family they leave out scans
    /// with the given record framing.
    Nodes(Box<NodeCarriers>, Option<bool>),
}

pub(super) fn scan_carriers_for_role(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    deltas: bool,
    exclude: &HashSet<u32>,
) -> Result<CarrierIndex, cadmpeg_core::CodecError> {
    scan_carriers_with_framing(ctx, body, Framing::Scan(Some(deltas)), exclude)
}

/// Index the carriers of `body`. The identities that `exclude` holds leave
/// each family before a wrapper resolves against it.
fn scan_carriers_with_framing(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    framing: Framing,
    exclude: &HashSet<u32>,
) -> Result<CarrierIndex, cadmpeg_core::CodecError> {
    let mut out = CarrierIndex::default();
    let mut lane_refusals = Vec::new();
    let (nodes, deltas) = match framing {
        Framing::Nodes(carriers, deltas) => (*carriers, deltas),
        Framing::Scan(deltas) => (NodeCarriers::default(), deltas),
    };
    let NodeCarriers {
        analytic: node_analytic,
        splines: node_splines,
        offsets: node_offsets,
        blends: node_blends,
        sweeps: node_sweeps,
        sp_curves: node_sp_curves,
        bounded: node_bounded,
        intersections: node_intersections,
        lane_refusals: node_refusals,
    } = nodes;
    lane_refusals.extend(node_refusals);
    match node_analytic {
        Some(analytic) => {
            for carrier in analytic {
                out.insert(carrier);
            }
        }
        None => {
            let mut i = 0usize;
            while i + 2 <= body.len() {
                if body[i] == 0x00 {
                    let carrier = match deltas {
                        Some(deltas) => parse_carrier_for_role(body, i, deltas),
                        None => parse_carrier(body, i),
                    };
                    if let Some(c) = carrier {
                        out.insert(c);
                    }
                }
                i += 1;
            }
        }
    }
    let scanned_splines = node_splines.is_none();
    let (curves, surfaces) = match node_splines {
        Some(splines) => (
            splines.curves.into_values().collect(),
            splines.surfaces.into_values().collect(),
        ),
        None => (
            spline::scan_curve_carrier_records(body, &mut lane_refusals),
            spline::scan_surface_carrier_records(body, &mut lane_refusals),
        ),
    };
    for carrier in curves {
        out.insert(Carrier::Curve(carrier));
    }
    for carrier in surfaces {
        out.insert(Carrier::Surface(carrier));
    }
    out.remove_attrs(exclude);
    let mut bounded = node_bounded.unwrap_or_else(|| subset::records(body));
    bounded.retain(|record| !exclude.contains(&record.attr()));
    for wrapper in subset::resolve(ctx, &bounded, &out, subset::Pass::Exact)? {
        if let subset::Wrapper::Curve(carrier) = wrapper {
            out.insert(Carrier::Curve(carrier));
        }
    }
    out.sweeps = node_sweeps.unwrap_or_else(|| sweep::scan_sweep_carriers(body));
    let blend::BlendCarriers {
        blends,
        pairs,
        bounds,
    } = node_blends.unwrap_or_else(|| blend::scan(body));
    out.blends = blends;
    out.blend_support_pairs = pairs;
    out.blend_bounds = bounds;
    out.offsets = node_offsets.unwrap_or_else(|| offset::scan(body));
    out.remove_attrs(exclude);
    let mut intersections =
        node_intersections.or_else(|| intersection::scan_inputs(body, &mut lane_refusals));
    if let Some(inputs) = &mut intersections {
        inputs.scan_support_uv(body);
        for carrier in intersection::carriers(inputs, &mut lane_refusals).into_values() {
            out.insert_intersection(carrier);
        }
        out.chartless_intersections = intersection::chartless(inputs);
    }
    for wrapper in subset::resolve(ctx, &bounded, &out, subset::Pass::Intersections)? {
        match wrapper {
            subset::Wrapper::Intersection(intersection) => out.insert_intersection(intersection),
            subset::Wrapper::Traced {
                attr,
                offset,
                end,
                supports,
                start,
                finish,
            } => out.traced.push(TracedWrapper {
                attr,
                offset,
                end,
                supports,
                ends: [start, finish],
            }),
            subset::Wrapper::Curve(_) | subset::Wrapper::SurfaceCurve(_) => {}
        }
    }
    // SP_CURVEs read on the supports indexed above.
    if body.windows(2).any(|tag| tag == [0x00, 0x89]) {
        out.sp_curves = node_sp_curves.unwrap_or_else(|| {
            let mut pcurve_refusals = Vec::new();
            let mut pcurves = spline::scan_pcurve_carriers(body, &mut pcurve_refusals);
            if scanned_splines {
                lane_refusals.append(&mut pcurve_refusals);
            }
            pcurves.retain(|attr, _| !exclude.contains(attr));
            sp_curve::scan(body, &pcurves)
        });
        for wrapper in subset::resolve(ctx, &bounded, &out, subset::Pass::SurfaceCurves)? {
            if let subset::Wrapper::SurfaceCurve(carrier) = wrapper {
                out.surface_curves.insert(carrier.attr, *carrier);
            }
        }
    }
    out.remove_attrs(exclude);
    out.lane_refusals = lane_refusals;
    Ok(out)
}

#[cfg(test)]
mod sp_curve_tests;

#[cfg(test)]
mod tests {
    use super::{blend, CarrierIndex};

    const EPS_SAME_POINT: f64 = 1.0e-6;

    #[test]
    fn an_excluded_curve_resolves_no_bounded_wrapper() {
        use crate::test_support::parasolid::{bounded_curve_wrapper, line_carrier};
        use std::collections::HashSet;
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut body = line_carrier(30, [0.0; 3], [1.0, 0.0, 0.0]);
        body.extend(bounded_curve_wrapper(
            31,
            30,
            [0.0; 3],
            [0.001, 0.0, 0.0],
            0.0,
            0.001,
        ));
        let framing = || super::Framing::Scan(None);
        let all =
            super::scan_carriers_with_framing(&ctx, &body, framing(), &HashSet::new()).unwrap();
        assert!(all.curve_attrs().is_superset(&HashSet::from([30, 31])));
        let excluded =
            super::scan_carriers_with_framing(&ctx, &body, framing(), &HashSet::from([30]))
                .unwrap();
        assert!(excluded.curve_attrs().is_disjoint(&HashSet::from([30, 31])));
    }

    #[test]
    fn merge_retains_zero_offset_blend_support_pairs() {
        let mut base = CarrierIndex::default();
        let mut delta = CarrierIndex::default();
        delta.insert_blend_support_pair(
            9,
            blend::SupportPairCarrier {
                supports: [11, 12],
                intersection: 13,
            },
        );

        base.merge_missing(delta);

        let pair = base.blend_support_pair(9).expect("support pair");
        assert_eq!(pair.supports, [11, 12]);
        assert_eq!(pair.intersection, 13);
    }

    #[test]
    fn removed_attributes_leave_no_carrier() {
        let mut index = CarrierIndex::default();
        for attr in [9, 10] {
            index.insert_blend_support_pair(
                attr,
                blend::SupportPairCarrier {
                    supports: [11, 12],
                    intersection: 13,
                },
            );
        }
        index.remove_attrs(&std::collections::HashSet::from([9]));
        assert!(index.blend_support_pair(9).is_none());
        assert!(index.blend_support_pair(10).is_some());
    }
    fn authored_surface(kind: u8, attr: u16) -> Vec<u8> {
        let mut bytes = vec![0, kind];
        bytes.extend_from_slice(&attr.to_be_bytes());
        bytes.extend_from_slice(&901u32.to_be_bytes());
        for reference in [1u16, 11, 13, 17, 19] {
            bytes.extend_from_slice(&reference.to_be_bytes());
        }
        bytes.push(b'+');
        let values: &[f64] = match kind {
            0x32 => &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
            0x3c => {
                bytes.extend_from_slice(&[b'V', 0]);
                bytes.extend_from_slice(&23u16.to_be_bytes());
                &[0.002]
            }
            0x43 => {
                bytes.extend_from_slice(&23u16.to_be_bytes());
                &[0.0, 0.0, 1.0]
            }
            0x38 => {
                bytes.push(b'R');
                for reference in [23u16, 29, 31] {
                    bytes.extend_from_slice(&reference.to_be_bytes());
                }
                &[0.005, 0.005, 1.0, 1.0]
            }
            _ => panic!("authored category"),
        };
        for value in values {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        if kind == 0x3c {
            bytes.extend_from_slice(&(-31_415_800_000_000.0f64).to_be_bytes());
        }
        bytes.extend_from_slice(&[0; 3]);
        bytes
    }

    fn available_categories(index: &CarrierIndex, attr: u32) -> [bool; 4] {
        [
            index.surface(attr).is_some(),
            index.offset(attr).is_some(),
            index.sweep(attr).is_some(),
            index.blend(attr).is_some(),
        ]
    }

    #[test]
    fn unique_surface_categories_keep_their_typed_carriers() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        for (position, kind) in [0x32, 0x3c, 0x43, 0x38].into_iter().enumerate() {
            let index = super::scan_carriers(&ctx, &authored_surface(kind, 73)).unwrap();
            let mut expected = [false; 4];
            expected[position] = true;
            assert_eq!(available_categories(&index, 73), expected);
            assert_eq!(available_categories(&index, 79), [false; 4]);
        }
    }

    #[test]
    fn compact_records_of_one_curve_with_different_markers_conflict() {
        use crate::test_support::parasolid::circle_carrier;

        let circle = |radius: f64, marker: u8| {
            let mut bytes = circle_carrier(70, [0.0; 3], [0.0, 0.0, 1.0], radius);
            bytes[18] = marker;
            bytes
        };
        let scan = |records: &[Vec<u8>]| {
            super::scan_carriers(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &records.concat(),
            )
            .expect("carrier scan")
        };
        assert!(scan(&[circle(1.0, 0x2b), circle(1.0, 0x2d)]).marker_conflict(70));
        assert!(!scan(&[circle(1.0, 0x2b), circle(1.0, 0x2b)]).marker_conflict(70));
        assert!(!scan(&[circle(1.0, 0x2b), circle(2.0, 0x2d)]).marker_conflict(70));
    }

    #[test]
    fn compact_records_of_one_identity_with_differing_geometry_are_a_duplicate() {
        use crate::test_support::parasolid::circle_carrier;

        let circle = |radius: f64, marker: u8| {
            let mut bytes = circle_carrier(70, [0.0; 3], [0.0, 0.0, 1.0], radius);
            bytes[18] = marker;
            bytes
        };
        let scan = |records: &[Vec<u8>]| {
            super::scan_carriers(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &records.concat(),
            )
            .expect("carrier scan")
        };
        let first = circle(1.0, 0x2b);
        let index = scan(&[first.clone(), circle(2.0, 0x2b)]);
        assert_eq!(index.duplicate_identity_count(), 1);
        assert_eq!(
            index.curve(70).expect("circle").carrier().offset,
            first.len()
        );
        assert_eq!(
            scan(&[circle(1.0, 0x2b), circle(1.0, 0x2b)]).duplicate_identity_count(),
            0
        );
        assert_eq!(
            scan(&[circle(1.0, 0x2b), circle(1.0, 0x2d)]).duplicate_identity_count(),
            0
        );
        assert_eq!(scan(&[circle(1.0, 0x2b)]).duplicate_identity_count(), 0);
    }

    #[test]
    fn the_later_b_spline_record_of_one_identity_supplies_the_carrier() {
        use crate::test_support::parasolid::nurbs_curve_carrier;

        let first = nurbs_curve_carrier(170, 10);
        let mut second = nurbs_curve_carrier(170, 20);
        let half = 0.5f64.to_be_bytes();
        let at = second
            .windows(8)
            .position(|window| window == half)
            .expect("control point coordinate");
        second[at..at + 8].copy_from_slice(&0.25f64.to_be_bytes());
        let index = super::scan_carriers(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &[first.clone(), second].concat(),
        )
        .expect("carrier scan");
        assert_eq!(index.duplicate_identity_count(), 1);
        assert_eq!(
            index.curve(170).expect("B-spline").carrier().offset,
            first.len()
        );
    }

    #[test]
    fn a_deltas_record_of_a_partition_identity_is_no_duplicate() {
        use crate::test_support::parasolid::circle_carrier;

        let scan = |radius: f64| {
            super::scan_carriers(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &circle_carrier(70, [0.0; 3], [0.0, 0.0, 1.0], radius),
            )
            .expect("carrier scan")
        };
        let mut partition = scan(1.0);
        partition.merge_missing(scan(2.0));
        assert_eq!(partition.duplicate_identity_count(), 0);
    }

    /// A degree-one chart on supports 2 and 3 through `poles` in millimetres
    /// at chord-length parameters.
    fn chart(
        attr: u32,
        poles: Vec<cadmpeg_ir::math::Point3>,
        chordal_error: f64,
    ) -> super::intersection::IntersectionCarrier {
        let mut knots = vec![0.0, 0.0];
        let mut length = 0.0;
        for pair in poles.windows(2) {
            length += pair[0].distance(pair[1]);
            knots.push(length);
        }
        knots.push(length);
        super::intersection::IntersectionCarrier {
            carrier: super::CurveCarrier {
                marker_reversed: None,
                attr,
                offset: 0,
                end: 0,
                geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(
                        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                            1, knots, poles, None, false,
                        )
                        .unwrap(),
                    ),
                ),
                parameter_range: None,
            },
            support_data: super::intersection::IntersectionSupportData {
                supports: [2, 3],
                fit_tolerance_mm: Some(chordal_error),
                support_uv: None,
            },
        }
    }

    fn degree(index: &CarrierIndex, attr: u32) -> u32 {
        match index.curve(attr).unwrap().carrier().geometry.solved() {
            Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve)) => curve.degree(),
            _ => panic!("expected a NURBS chart"),
        }
    }

    #[test]
    fn conflicting_surface_categories_have_no_probe_order_winner() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let kinds = [0x32, 0x3c, 0x43, 0x38];
        for first in 0..kinds.len() {
            for second in first + 1..kinds.len() {
                for order in [[first, second], [second, first]] {
                    let mut bytes = authored_surface(kinds[order[0]], 73);
                    bytes.extend(authored_surface(kinds[order[1]], 73));
                    let index = super::scan_carriers(&ctx, &bytes).unwrap();
                    assert_eq!(available_categories(&index, 73), [false; 4]);
                }
            }
        }
    }

    #[test]
    fn merging_surface_categories_cannot_restore_a_conflicting_family() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        for kinds in [[0x32, 0x3c], [0x3c, 0x32]] {
            let mut first = super::scan_carriers(&ctx, &authored_surface(kinds[0], 73)).unwrap();
            let second = super::scan_carriers(&ctx, &authored_surface(kinds[1], 73)).unwrap();
            first.merge_missing(second);
            assert_eq!(available_categories(&first, 73), [false; 4]);
        }
    }
    #[test]
    fn ineligible_offset_claim_prevents_another_category_from_replacing_it() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        for status in *b"IU" {
            let mut raw = authored_surface(0x3c, 73);
            raw[2 + crate::layout::offset_surface_00_3c::DISCRIMINATOR] = status;
            let mut index = super::scan_carriers(&ctx, &raw).unwrap();
            assert!(index.has_unvalidated_offset());
            assert!(index.offset(73).is_none());
            index.merge_missing(super::scan_carriers(&ctx, &authored_surface(0x32, 73)).unwrap());
            assert_eq!(available_categories(&index, 73), [false; 4]);
        }
    }

    #[test]
    fn a_chart_on_analytic_supports_refines_when_it_keeps_its_ends() {
        use crate::test_support::parasolid::{cylinder_carrier, plane_carrier};

        // The floor z = 0 meets the cylinder of radius 10 mm about z on the
        // circle of radius 10. Chart 9 runs on that circle; chart 10 ends
        // 0.2 mm off it, beyond its chordal error; chart 11 is the spine of
        // blend 8.
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut index = super::scan_carriers(
            &ctx,
            &[
                plane_carrier(2, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                cylinder_carrier(3, [0.0; 3], [0.0, 0.0, 1.0], 0.01),
                crate::test_support::parasolid::pair_blend_surface_carrier(8, [2, 3], 11, 0.001),
            ]
            .concat(),
        )
        .unwrap();
        let arc = |radius: f64| {
            (0..=8)
                .map(|k| {
                    let angle = std::f64::consts::FRAC_PI_2 * f64::from(k) / 8.0;
                    let r = if k == 8 { radius } else { 10.0 };
                    cadmpeg_ir::math::Point3::new(r * angle.cos(), r * angle.sin(), 0.0)
                })
                .collect::<Vec<_>>()
        };
        index.insert_intersection(chart(9, arc(10.0), 0.05));
        index.insert_intersection(chart(10, arc(10.2), 0.05));
        index.insert_intersection(chart(11, arc(10.0), 0.05));
        index.refine_intersections(&ctx, None).unwrap();
        assert_eq!(degree(&index, 9), 3);
        assert_eq!(index.stored_chordal_error(9), Some(0.05));
        assert_eq!(
            (degree(&index, 10), index.stored_chordal_error(10)),
            (1, None)
        );
        assert_eq!(
            (degree(&index, 11), index.stored_chordal_error(11)),
            (1, None)
        );
    }

    #[test]
    fn a_blend_boundary_resolves_to_the_rolling_ball_of_its_blend() {
        use crate::test_support::parasolid::{line_carrier, plane_carrier};

        // A 1 mm ball rolls along y between the floor z = 0 and the wall
        // x = 0. Record 21 bounds one side of blend 8.
        let mut bound = vec![0x00, 0x3b];
        bound.extend_from_slice(&21u16.to_be_bytes());
        bound.extend_from_slice(&[0; 14]);
        bound.push(0x2b);
        bound.extend_from_slice(&0u16.to_be_bytes());
        bound.extend_from_slice(&8u16.to_be_bytes());
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let index = super::scan_carriers(
            &ctx,
            &[
                plane_carrier(2, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                plane_carrier(3, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
                line_carrier(5, [0.001, 0.0, 0.001], [0.0, 1.0, 0.0]),
                crate::test_support::parasolid::pair_blend_surface_carrier(8, [2, 3], 5, 0.001),
                bound,
            ]
            .concat(),
        )
        .unwrap();
        let memo: super::BlendMemo<'_, '_> =
            std::cell::RefCell::new(std::collections::HashMap::new());
        assert!(index
            .blend_geometry(&ctx, 21, &[], &memo)
            .unwrap()
            .is_some());
        assert!(memo.borrow().contains_key(&(8, 0)));
        assert!(index
            .blend_geometry(&ctx, 22, &[], &memo)
            .unwrap()
            .is_none());
    }

    fn plane_at(attr: u32, height: f64) -> crate::brep::Carrier {
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        crate::brep::Carrier::Surface(crate::brep::SurfaceCarrier {
            attr,
            offset: 0,
            end: 0,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane fixture"),
            )),
            orientation_reversed: false,
            marker_reversed: false,
        })
    }

    #[test]
    fn two_different_surface_readings_of_one_index_define_no_surface() {
        let mut index = CarrierIndex::default();
        index.insert(plane_at(7, 0.0));
        index.insert(plane_at(7, 1.0));
        index.insert(plane_at(8, 0.0));
        index.insert(plane_at(8, 0.0));
        assert!(index.surface(7).is_none());
        assert!(index.surface(8).is_some());
        assert_eq!(index.surface_reading_conflicts(), [7]);
        assert!(!index.has_surface_category_conflict());
    }

    fn scan_bytes(records: &[Vec<u8>]) -> CarrierIndex {
        super::scan_carriers(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &records.concat(),
        )
        .expect("carrier scan")
    }

    #[test]
    fn plane_records_equal_but_for_a_marker_keep_the_later_surface_and_count_a_duplicate() {
        use crate::test_support::parasolid::plane_carrier;

        let plane = |marker: u8| {
            let mut bytes = plane_carrier(7, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            bytes[18] = marker;
            bytes
        };
        let first = plane(0x2b);
        let index = scan_bytes(&[first.clone(), plane(0x2d)]);
        assert!(index.surface(7).is_some());
        assert!(index.surface_reading_conflicts().is_empty());
        assert_eq!(index.duplicate_identity_count(), 1);
        assert_eq!(index.surface(7).expect("plane").offset, first.len());
        let same = scan_bytes(&[plane(0x2b), plane(0x2b)]);
        assert!(same.surface(7).is_some());
        assert_eq!(same.duplicate_identity_count(), 0);
    }

    #[test]
    fn plane_records_of_different_geometry_define_no_surface_through_a_scan() {
        use crate::test_support::parasolid::plane_carrier;

        let at =
            |height: f64| plane_carrier(7, [0.0, 0.0, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let index = scan_bytes(&[at(0.0), at(1.0)]);
        assert!(index.surface(7).is_none());
        assert_eq!(index.surface_reading_conflicts(), [7]);
        assert_eq!(index.duplicate_identity_count(), 0);
    }

    #[test]
    fn two_b_surface_records_of_one_index_follow_the_same_rule() {
        use crate::test_support::parasolid::nurbs_surface_carrier;

        let first = nurbs_surface_carrier(180, 181, 10);
        let mut moved = nurbs_surface_carrier(180, 191, 20);
        let half = 0.5f64.to_be_bytes();
        let at = moved
            .windows(8)
            .position(|window| window == half)
            .expect("pole coordinate");
        moved[at..at + 8].copy_from_slice(&0.25f64.to_be_bytes());
        let index = scan_bytes(&[first.clone(), moved]);
        assert!(index.surface(180).is_none());
        assert_eq!(index.surface_reading_conflicts(), [180]);

        let mut reversed = nurbs_surface_carrier(180, 191, 20);
        assert_eq!(reversed[18], b'+');
        reversed[18] = b'-';
        // The B-surface sign is part of its geometry (the NURBS normal).
        let index = scan_bytes(&[first.clone(), reversed]);
        assert!(index.surface(180).is_none());
        assert_eq!(index.surface_reading_conflicts(), [180]);

        let same = scan_bytes(&[first, nurbs_surface_carrier(180, 191, 20)]);
        assert!(same.surface(180).is_some());
        assert!(same.surface_reading_conflicts().is_empty());
        assert_eq!(same.duplicate_identity_count(), 0);
    }

    #[test]
    fn a_surface_reading_conflict_merges_only_where_the_base_has_no_surface() {
        let mut base = CarrierIndex::default();
        base.insert(plane_at(7, 0.0));
        let mut delta = CarrierIndex::default();
        for attr in [7, 9] {
            delta.insert(plane_at(attr, 0.0));
            delta.insert(plane_at(attr, 1.0));
        }
        base.merge_missing(delta);
        assert!(base.surface(7).is_some());
        assert!(base.surface(9).is_none());
        assert_eq!(base.surface_reading_conflicts(), [9]);
        base.remove_attrs(&std::collections::HashSet::from([9]));
        assert!(base.surface_reading_conflicts().is_empty());
    }

    #[test]
    fn merge_keeps_one_traced_wrapper_per_attribute() {
        let traced = |attr: u32, offset: usize| super::TracedWrapper {
            attr,
            offset,
            end: offset + 70,
            supports: [2, 3],
            ends: [cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 2],
        };
        let mut base = CarrierIndex::default();
        base.traced.push(traced(9, 0));
        let mut delta = CarrierIndex::default();
        delta
            .traced
            .extend([traced(9, 100), traced(10, 200), traced(10, 300)]);
        base.merge_missing(delta);
        assert_eq!(
            base.traced
                .iter()
                .map(|traced| (traced.attr, traced.offset))
                .collect::<Vec<_>>(),
            [(9, 0), (10, 200)]
        );
    }

    #[test]
    fn a_nested_wedge_takes_its_outside_over_the_face_being_fitted() {
        use crate::brep::{Carrier, CurveCarrier, SurfaceCarrier};
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};

        // Blend 5 rolls a unit ball between the wedge of the floor z = 0 and
        // the wall x = 0, and the plane x = 1.3. Over y = 0 to 2 its spine
        // runs at x = 0.3, z = 0.95, outside the wall. Its chart runs on to
        // x = -1.15 at y = -60, behind the wall.
        let record =
            crate::test_support::parasolid::pair_blend_surface_carrier(5, [9, 20], 7, 1.0e-3);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut carriers = super::scan_carriers(&ctx, &record).expect("carrier scan");
        let plane = |attr: u32, origin: Point3, normal: Vector3, reference: Vector3| {
            Carrier::Surface(SurfaceCarrier {
                attr,
                offset: 0,
                end: 0,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(origin, normal, reference).expect("plane fixture"),
                )),
                orientation_reversed: false,
                marker_reversed: false,
            })
        };
        let x = Vector3::new(1.0, 0.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        carriers.insert(plane(11, Point3::new(0.0, 0.0, 0.0), z, x));
        carriers.insert(plane(12, Point3::new(0.0, 0.0, 0.0), x, z));
        carriers.insert(plane(
            20,
            Point3::new(1.3, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            z,
        ));
        carriers.insert_blend_support_pair(
            9,
            blend::SupportPairCarrier {
                supports: [11, 12],
                intersection: 13,
            },
        );
        carriers.insert(Carrier::Curve(CurveCarrier {
            marker_reversed: None,
            attr: 7,
            offset: 0,
            end: 0,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                    1,
                    vec![0.0, 0.0, 0.06, 0.063, 0.063],
                    cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                        points: vec![
                            Point3::new(-1.15, -60.0, 0.95),
                            Point3::new(0.3, 0.0, 0.95),
                            Point3::new(0.3, 3.0, 0.95),
                        ],
                    },
                    false,
                )
                .expect("polyline fixture"),
            )),
            parameter_range: None,
        }));
        let foot = |vertices: &[Point3]| {
            let memo = std::cell::RefCell::new(std::collections::HashMap::new());
            match carriers
                .blend_side(&ctx, 5, vertices, &memo)
                .expect("blend side")
            {
                Some(super::super::blend_fit::Side::Blend(ball)) => ball
                    .pipe_foot(Point3::new(0.3, 1.0, 3.0))
                    .map(|(foot, _)| foot),
                _ => None,
            }
        };
        let near = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0)];
        let far = [Point3::new(-1.0, -58.0, 0.0), Point3::new(-1.1, -59.0, 0.0)];
        let on_face = foot(&near).expect("ball over the near face");
        assert!(
            on_face.distance(Point3::new(0.3, 1.0, 1.0 + 0.91_f64.sqrt())) < EPS_SAME_POINT,
            "{on_face:?}"
        );
        let mut both = near.to_vec();
        both.extend_from_slice(&far);
        assert!(foot(&both).is_none_or(|other| other.distance(on_face) > 1.0e-3));
    }
    #[test]
    fn unchecked_offset_graph_admission_requires_typed_acyclic_supports() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut index = super::scan_carriers(&ctx, &authored_surface(0x32, 23)).unwrap();
        let offset = |support| super::offset::OffsetCarrier {
            support,
            distance: cadmpeg_ir::scalar::FiniteReal::new(2.5).unwrap(),
            offset: 0,
            transferable: true,
            unchecked: true,
        };
        index.offsets.insert(73, offset(74));
        assert!(index.offset(73).is_none());
        assert!(index.has_unvalidated_offset());
        index.offsets.insert(74, offset(23));
        assert!(index.offset(73).is_some());
        assert!(!index.has_unvalidated_offset());
        index.offsets.get_mut(&74).unwrap().support = 73;
        assert!(index.offset(73).is_none());
        assert!(index.has_unvalidated_offset());
        index.offsets.get_mut(&74).unwrap().support = 23;
        index.offsets.get_mut(&74).unwrap().transferable = false;
        assert!(index.offset(73).is_none());
        index.offsets.get_mut(&74).unwrap().transferable = true;
        index.merge_missing(super::scan_carriers(&ctx, &authored_surface(0x43, 23)).unwrap());
        assert!(index.offset(73).is_none());
        assert!(index.has_unvalidated_offset());
    }
    #[test]
    fn a_whole_offset_requires_both_periodic_support_directions() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        let circle = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        for u_periodic in [false, true] {
            for v_periodic in [false, true] {
                let mut index = CarrierIndex::default();
                let rows = circle
                    .iter()
                    .map(|(x, y)| {
                        circle
                            .iter()
                            .map(|(r, z)| {
                                cadmpeg_ir::math::Point3::new(
                                    (8.0 + 2.0 * r) * x,
                                    (8.0 + 2.0 * r) * y,
                                    2.0 * z,
                                )
                            })
                            .collect()
                    })
                    .collect();
                let weights = (0..9)
                    .map(|u| {
                        (0..9)
                            .map(|v| {
                                let weight = |i| {
                                    if i % 2 == 0 {
                                        1.0
                                    } else {
                                        std::f64::consts::FRAC_1_SQRT_2
                                    }
                                };
                                weight(u) * weight(v)
                            })
                            .collect()
                    })
                    .collect();
                let nurbs = NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(2, knots.clone(), u_periodic),
                    NurbsSurfaceAxis::new(2, knots.clone(), v_periodic),
                    NurbsSurfaceLanes::new(rows, Some(weights)),
                    false,
                )
                .unwrap();
                index.insert(super::Carrier::Surface(super::SurfaceCarrier {
                    attr: 20,
                    offset: 0,
                    end: 0,
                    orientation_reversed: false,
                    marker_reversed: false,
                    geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs),
                    ),
                }));
                index.offsets.insert(
                    3,
                    super::offset::OffsetCarrier {
                        support: 20,
                        distance: cadmpeg_ir::scalar::FiniteReal::new(0.25).unwrap(),
                        offset: 0,
                        transferable: true,
                        unchecked: true,
                    },
                );
                assert_eq!(index.closed_offset_surface(3), u_periodic && v_periodic);
                index.offsets.get_mut(&3).unwrap().support = 3;
                assert!(!index.closed_offset_surface(3));
            }
        }
    }
}
