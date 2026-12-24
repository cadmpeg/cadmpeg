// SPDX-License-Identifier: Apache-2.0
//! Nonrectangular loop lifting on source-owned carrier charts.

use crate::families::b2::records::B2ParameterPointPayload;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap};

mod joint_recovery;
mod shell_edges;
mod trim_curve;

use cadmpeg_core::decode::View;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, TrimmedPcurve};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FinitePoint2;

use crate::families::a5a8::records::{
    a39_guide_and_limits, a5_extended_rolling_curve, a5_owned_rolling_curves,
    a5_rolling_curve_on_construction_radius,
};
use crate::families::b2::records::{
    b2_circles_from_records, b2_spheres_from_records, owned_cone_charts, owned_edge_nodes,
    owned_parameter_points, owned_torus_charts,
};
use crate::families::chamfer::{ChamferParameters, ChamferResultKind};
use crate::nurbs::LaneRefusals;
use crate::wire::bytes::{
    allocation_reference, compact_int, AllocationReference, AllocationReferenceEncoding,
};
use crate::wire::records::{
    owned_pcurve_from_record, ConsolidatedFamily as Family, ConsolidatedFrameFlag as Flag,
    ConsolidatedRecord,
};

use super::super::rolling_ball_patch::{fit_edge_with_error, fit_lifted_edge};
use super::super::{consolidated_jet_pcurve, ConsolidatedCarrierChart};
use super::curve_gauge::CurveGauge;
use super::extrusion::{self, Extrusion};
use super::ruled::{self, Ruled};
use super::sheet_carrier::{
    analytic_bridge, carrier_bridge, offset_bridge, offset_cache, Carrier, SpatialCylinder,
    SpatialPlane, SPHERE_BRIDGE_RADIUS_RELATIVE_TOLERANCE,
};
use super::stations;
use super::trim_curves;
use super::{
    bridge_radius, curve_point, edge_alignment, interval_parameter, line_pcurve, payload,
    rolling_ball, CadIr, InferredEdgeAccuracy, Member, Patch, Use, GAP_MM,
};
use trim_curve::TrimCurve;

const UV_JOIN: f64 = 1.0e-5;
const TWO_EDGE_RING_JOIN_MM: f64 = 1.0e-4;
const PARALLEL_SINE: f64 = 1.0e-10;
const UNIT_LINE_TOLERANCE: f64 = 1.0e-12;
const ROOT_STEPS: u32 = 32;
const UV_AREA: f64 = 1.0e-10;
const CHART_SLACK: f64 = 1.0e-5;
const ROLLING_TRANSVERSE_CHART_SLACK: f64 = 5.0e-5;
const TRIM_STEPS: u32 = 64;
// resource-cap: MAX_CARRIER_DEPTH = 2
const MAX_CARRIER_DEPTH: usize = 32;
const ORTHOGONALITY_TOLERANCE: f64 = 1.0e-9;

struct CarrierState<'s> {
    carriers: &'s BTreeMap<usize, usize>,
    refusal: &'s mut LaneRefusals,
    visiting: &'s mut BTreeSet<usize>,
}
// resource-cap: MAX_ROLLING_BOUNDARY_EXCURSION = N
const MAX_ROLLING_BOUNDARY_EXCURSION: f64 = 0.001;

#[derive(Clone)]
struct Trim {
    edge: usize,
    source: usize,
    vertices: [usize; 2],
    pcurve: TrimCurve,
    range: [f64; 2],
    mapped_range: Option<[f64; 2]>,
    affine_map: bool,
    spline_range: Option<[f64; 2]>,
    stations: [Option<f64>; 2],
    primary_stations: [Option<f64>; 2],
    sphere_circle: Option<trim_curves::SphereCircle>,
    alternate_line: Option<LinePcurve>,
    bound_origin_alternative: bool,
    symmetric_line: bool,
    inferred_accuracy: Option<InferredEdgeAccuracy>,
}

impl Trim {
    fn uv(&self, t: f64) -> Option<[f64; 2]> {
        self.pcurve.uv(t)
    }

    fn sample(&self, step: u32, forward: bool) -> f64 {
        let f = f64::from(if forward { step } else { TRIM_STEPS - step }) / f64::from(TRIM_STEPS);
        interval_parameter(self.range, f)
    }
}

/// Cached rolling-ball support walks for one [`Source`].
#[derive(Default)]
pub(super) struct RollingSupports {
    /// `(base_radius, offset_sum)` from a support record to its terminal
    /// class-`37` construction.
    primary: RefCell<HashMap<usize, Option<(f64, f64)>>>,
    /// Radius of a support record after corroborating each intermediate
    /// class-`32` curve.
    corroborated: RefCell<HashMap<usize, Option<f64>>>,
}

pub(super) struct Source<'a, R, P> {
    pub(super) bytes: &'a [u8],
    pub(super) records: &'a [ConsolidatedRecord],
    pub(super) resolve: R,
    pub(super) physical: P,
    pub(super) tensors: &'a BTreeMap<usize, NurbsSurface>,
    pub(super) rolling: RollingSupports,
}

impl<R, P> Source<'_, R, P>
where
    R: Fn(usize, AllocationReference) -> Option<usize>,
    P: Fn(usize) -> Option<usize>,
{
    fn target(&self, index: usize, bytes: &[u8], at: &mut usize, class: u8) -> Option<usize> {
        let target = (self.resolve)(index, allocation_reference(bytes, at)?)?;
        let record = self.records.get(target)?;
        (record.class() == class && (record.family() == Family::B || class == 0x62))
            .then_some(target)
    }

    fn carrier<'a>(
        &'a self,
        ir: &'a CadIr,
        support: usize,
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
    ) -> Option<Carrier<'a>> {
        let mut visiting = BTreeSet::new();
        self.carrier_inner(ir, support, carriers, refusal, &mut visiting)
    }

    fn carrier_inner<'a>(
        &'a self,
        ir: &'a CadIr,
        support: usize,
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
        visiting: &mut BTreeSet<usize>,
    ) -> Option<Carrier<'a>> {
        if visiting.len() >= MAX_CARRIER_DEPTH || !visiting.insert(support) {
            return None;
        }
        let result = self.resolve_carrier(ir, support, carriers, refusal, visiting);
        visiting.remove(&support);
        result
    }

    fn resolve_carrier<'a>(
        &'a self,
        ir: &'a CadIr,
        support: usize,
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
        visiting: &mut BTreeSet<usize>,
    ) -> Option<Carrier<'a>> {
        let record = self.records.get(support)?;
        let bytes = payload(self.bytes, record)?;
        match (record.family(), record.class()) {
            (Family::A, 0x34) => self.tensor(ir, record, carriers),
            (Family::B, 0x2e) => {
                let mut at = 0;
                let reference = allocation_reference(bytes, &mut at)?;
                if at != bytes.len() {
                    return None;
                }
                let target = self.records.get((self.resolve)(support, reference)?)?;
                if target.family() != Family::A || target.class() != 0x34 {
                    return None;
                }
                self.tensor(ir, target, carriers)
            }
            (Family::B, 0x30) => {
                let bridge = offset_bridge(bytes)?;
                let index = (self.resolve)(support, bridge.result)?;
                let target = self.records.get(index)?;
                let bytes = payload(self.bytes, target)?;
                let bounds = bridge.bounds;
                match (bridge.kind, target.family(), target.class()) {
                    (0x15, Family::B, 0x27) => Some(Carrier::Plane(SpatialPlane::from_record(
                        self.bytes, target,
                    )?)),
                    (0x05, Family::B, 0x28) => {
                        Some(Carrier::Cylinder(SpatialCylinder::read(bytes)?))
                    }
                    (0x09, Family::B, 0x2a) => Some(Carrier::Sphere(
                        b2_spheres_from_records(self.bytes, std::slice::from_ref(target)).next()?,
                    )),
                    (0x0d, Family::B, 0x2b) => {
                        let (torus, reversed) =
                            owned_torus_charts(self.bytes, std::slice::from_ref(target)).next()?;
                        Some(Carrier::Torus(torus, reversed))
                    }
                    (0x11, Family::B, 0x29) => {
                        let (cone, reversed) =
                            owned_cone_charts(self.bytes, std::slice::from_ref(target)).next()?;
                        Some(Carrier::Cone(cone, reversed))
                    }
                    (0x21, Family::B, 0x2c) => {
                        let chart = Extrusion::read(bytes, bounds)?;
                        let mut state = CarrierState {
                            carriers,
                            refusal,
                            visiting,
                        };
                        self.offset_extrusion(ir, index, &chart, None, &mut state)
                    }
                    (0x01, Family::B, 0x31) => {
                        let (reference, distance) = offset_cache(bytes, bounds)?;
                        let base_index = (self.resolve)(index, reference)?;
                        let base = self.records.get(base_index)?;
                        if base.family() == Family::A && base.class() == 0x39 {
                            let (guide, limits) = a39_guide_and_limits(self.bytes, &[], base)?;
                            return Some(Carrier::Ruled(Ruled::offset(
                                &guide,
                                limits.guides,
                                bounds,
                                distance,
                            )?));
                        }
                        if base.family() != Family::A || base.class() != 0x34 {
                            return None;
                        }
                        let surface = self.tensor_geometry(ir, base, carriers)?;
                        Some(if distance == 0.0 {
                            Carrier::CachedTensor(surface)
                        } else {
                            Carrier::OffsetTensor(surface, bounds, distance)
                        })
                    }
                    (0x19, Family::A, 0x32) => {
                        let basis = (self.resolve)(support, bridge.support)?;
                        let native =
                            a5_owned_rolling_curves(self.bytes, std::slice::from_ref(target))
                                .next();
                        if native.as_ref().is_some_and(|jet| jet.tail_flag_inferred) {
                            refusal.push_rolling_tail_flag_inferred(target.byte_offset());
                        }
                        let chart_end = native.as_ref().map_or(bounds[1][1], |jet| jet.chart_v_end);
                        let cached = (self.physical)(target.byte_offset())
                            .and_then(|position| carriers.get(&position));
                        let decode = |radius| {
                            if let Some(definition) =
                                cached.and_then(|&i| rolling_ball(ir, i, radius))
                            {
                                Some(Carrier::OwnedRollingBall {
                                    definition: Box::new(Cow::Borrowed(definition)),
                                    chart_end,
                                    native_v_upper: None,
                                    variable_radius: false,
                                    result_bounds: Some(bounds),
                                    max_rail_shift_mm: 0.0,
                                })
                            } else {
                                native.as_ref().and_then(|jet| {
                                    Carrier::rolling_ball_at_radius(jet.clone(), radius, chart_end)
                                        .map(|carrier| carrier.with_result_bounds(bounds))
                                })
                            }
                        };
                        let primary = [bridge.distance, -bridge.distance]
                            .into_iter()
                            .filter_map(|distance| self.rolling_support_radius(basis, distance))
                            .find_map(&decode);
                        let carrier = if let Some(carrier) = primary {
                            carrier
                        } else {
                            let radius = self.corroborated_rolling_support_radius(basis)?;
                            let carrier = [radius + bridge.distance, radius - bridge.distance]
                                .into_iter()
                                .filter(|radius| radius.is_finite() && *radius > 0.0)
                                .find_map(decode)?;
                            refusal.push_rolling_offset_reading(record.byte_offset());
                            carrier
                        };
                        if !super::near(bounds[1][0], 0.0) || !super::near(bounds[1][1], chart_end)
                        {
                            refusal.push_rolling_result_window(
                                record.byte_offset(),
                                bounds[1],
                                chart_end,
                            );
                        }
                        Some(carrier)
                    }
                    _ => None,
                }
            }
            (Family::B, 0x27) => Some(Carrier::Plane(SpatialPlane::from_record(
                self.bytes, record,
            )?)),
            (Family::B, 0x28) => Some(Carrier::Cylinder(SpatialCylinder::read(bytes)?)),
            (Family::B, 0x29) => {
                let (cone, reversed) =
                    owned_cone_charts(self.bytes, std::slice::from_ref(record)).next()?;
                Some(Carrier::Cone(cone, reversed))
            }
            (Family::B, 0x2a) => Some(Carrier::Sphere(
                b2_spheres_from_records(self.bytes, std::slice::from_ref(record)).next()?,
            )),
            (Family::B, 0x2b) => {
                let (torus, reversed) =
                    owned_torus_charts(self.bytes, std::slice::from_ref(record)).next()?;
                Some(Carrier::Torus(torus, reversed))
            }
            (Family::B, 0x2c) => {
                let ext = extrusion::DirectExtrusion::read(bytes)?;
                let directrix_idx = (self.resolve)(support, ext.directrix)?;
                let mut state = CarrierState {
                    carriers,
                    refusal,
                    visiting,
                };
                let (curve, fitted) =
                    self.directrix_or_profile_curve(ir, directrix_idx, support, false, &mut state)?;
                let surface = ext.nurbs_curve_surface(&curve)?;
                Some(if fitted {
                    Carrier::Extrusion(Box::new(surface))
                } else {
                    Carrier::OwnedTensor(Box::new(surface))
                })
            }
            (Family::B, 0x2d) => {
                let (profile_ref, chart) =
                    super::sheet_carrier::RevolvedSphere::read_revolution(bytes)?;
                let profile_idx = (self.resolve)(support, profile_ref)?;
                let profile_rec = self.records.get(profile_idx)?;
                if profile_rec.family() == Family::B && profile_rec.class() == 0x0f {
                    let sphere = super::sheet_carrier::RevolvedSphere::from_arc_profile(
                        &chart,
                        payload(self.bytes, profile_rec)?,
                    )?;
                    return Some(Carrier::RevolvedSphere(sphere));
                }
                let mut state = CarrierState {
                    carriers,
                    refusal,
                    visiting,
                };
                let (profile, fitted) =
                    self.directrix_or_profile_curve(ir, profile_idx, support, true, &mut state)?;
                let turn = crate::nurbs::bounded_arc(
                    chart.ang_bounds.map(|bound| bound / chart.angular_scale),
                    chart.ang_bounds,
                )?;
                let surface = crate::families::b5::transfer::surfaces::revolve_nurbs(
                    &profile,
                    (chart.origin, chart.axis),
                    turn,
                    &self.records[support].byte_offset(),
                    refusal,
                )?;
                Some(Carrier::Revolution {
                    surface: Box::new(surface),
                    turn,
                    fitted,
                })
            }
            (Family::B, 0x3d) => {
                self.affine_surface_copy(ir, support, bytes, carriers, refusal, visiting)
            }
            (Family::B, 0x38) => {
                if let Some([guide, profile]) = ruled::bridge(bytes) {
                    let guide = self.records.get((self.resolve)(support, guide)?)?;
                    let profile = self.records.get((self.resolve)(support, profile)?)?;
                    if !matches!(
                        (profile.family(), profile.class()),
                        (Family::A | Family::B, 0x20) | (Family::B, 0x18)
                    ) {
                        return None;
                    }
                    let (guide, limits) = a39_guide_and_limits(self.bytes, &[], guide)?;
                    return Some(Carrier::Ruled(Ruled::new(&guide, limits.guides)?));
                }
                let (reference, class) = carrier_bridge(bytes)?;
                let carrier = (self.resolve)(support, reference)?;
                self.analytic_result(carrier, class)
            }
            (Family::B, 0x3b) => {
                if bytes.first()? != &0x85 {
                    return None;
                }
                let mut at = 1;
                let carrier = (self.resolve)(support, allocation_reference(bytes, &mut at)?)?;
                for _ in 0..2 {
                    let target = (self.resolve)(support, allocation_reference(bytes, &mut at)?)?;
                    let record = &self.records[target];
                    if !matches!(record.class(), 0x27 | 0x28 | 0x29 | 0x30 | 0x38)
                        && (record.family(), record.class()) != (Family::B, 0x2e)
                    {
                        return None;
                    }
                }
                for _ in 0..2 {
                    let target = (self.resolve)(support, allocation_reference(bytes, &mut at)?)?;
                    if !matches!(self.records[target].class(), 0x18 | 0x19 | 0x20 | 0x21) {
                        return None;
                    }
                }
                let tail_bytes = bytes.get(at..)?;
                if tail_bytes.len() == 29 {
                    let mut tail = View::over_retained(tail_bytes);
                    let class = match tail.u16_le()? {
                        1 => 0x29,
                        2 => 0x27,
                        _ => return None,
                    };
                    if !matches!(tail.u16_le()?, 0 | 1)
                        || tail.u8()? != 1
                        || !matches!(tail.i16_le()?, -1 | 1)
                        || !matches!(tail.i16_le()?, -1 | 1)
                        || tail.u32_le()? != 4
                    {
                        return None;
                    }
                    let _a = FiniteReal::new(tail.f64_le()?)?;
                    let _b = FiniteReal::new(tail.f64_le()?)?;
                    if !tail.is_empty() {
                        return None;
                    }
                    return self.analytic_result(carrier, class);
                }
                let mut tail = View::over_retained(tail_bytes);
                let controls = tail.take(6)?.try_into().ok()?;
                let scalars = [
                    FiniteReal::new(tail.f64_le()?)?,
                    FiniteReal::new(tail.f64_le()?)?,
                ];
                if !tail.is_empty() {
                    return None;
                }
                let class = match ChamferParameters::decode(controls, scalars)?.result_kind {
                    ChamferResultKind::Cone => 0x29,
                    ChamferResultKind::Plane => 0x27,
                    ChamferResultKind::Ruled => return None,
                };
                self.analytic_result(carrier, class)
            }
            (Family::B, 0x37) => {
                if bytes.first() == Some(&0x87) {
                    return self.extended_rolling_carrier(support, bytes, refusal);
                }
                if bytes.first() == Some(&0x88) {
                    return self
                        .mapped_rolling_carrier(support, bytes, refusal)
                        .or_else(|| {
                            let carrier =
                                self.referenced_rolling_carrier(support, bytes, refusal)?;
                            refusal.push_referenced_rolling_construction(record.byte_offset());
                            Some(carrier)
                        })
                        .or_else(|| self.mapped_sphere_carrier(support, bytes));
                }
                if let Some((reference, radius)) = bridge_radius(bytes, true) {
                    let carrier = self.records.get((self.resolve)(support, reference)?)?;
                    if carrier.family() != Family::A || carrier.class() != 0x32 {
                        return None;
                    }
                    if let Some(definition) = (self.physical)(carrier.byte_offset())
                        .and_then(|position| carriers.get(&position))
                        .and_then(|&index| rolling_ball(ir, index, radius))
                    {
                        return Some(Carrier::RollingBall(definition, radius));
                    }
                    let mut build = |jet: crate::families::a5a8::records::A5FreeformCurve| {
                        if jet.tail_flag_inferred {
                            refusal.push_rolling_tail_flag_inferred(jet.pos);
                        }
                        let v_end = jet.chart_v_end;
                        Carrier::rolling_ball_at_radius(jet, radius, v_end)
                    };
                    return a5_owned_rolling_curves(self.bytes, std::slice::from_ref(carrier))
                        .next()
                        .and_then(&mut build)
                        .or_else(|| {
                            a5_rolling_curve_on_construction_radius(self.bytes, carrier, radius)
                                .and_then(&mut build)
                        });
                }
                let (reference, class, radius) = analytic_bridge(bytes)?;
                let carrier = self.records.get((self.resolve)(support, reference)?)?;
                if carrier.family() != Family::B || carrier.class() != class {
                    return None;
                }
                if class == 0x2b {
                    let (torus, reversed) =
                        owned_torus_charts(self.bytes, std::slice::from_ref(carrier)).next()?;
                    return super::near(torus.minor_radius.get(), radius)
                        .then_some(Carrier::Torus(torus, reversed));
                }
                if class == 0x2a {
                    let sphere = b2_spheres_from_records(self.bytes, std::slice::from_ref(carrier))
                        .next()?;
                    let expected = sphere.construction_radius.get();
                    return ((expected - radius).abs()
                        <= SPHERE_BRIDGE_RADIUS_RELATIVE_TOLERANCE
                            * expected.abs().max(radius.abs()))
                    .then_some(Carrier::Sphere(sphere));
                }
                let cylinder = SpatialCylinder::read(payload(self.bytes, carrier)?)?;
                cylinder
                    .matches_radius(radius)
                    .then_some(Carrier::Cylinder(cylinder))
            }
            _ => None,
        }
    }

    fn directrix_or_profile_curve(
        &self,
        ir: &CadIr,
        directrix_idx: usize,
        owner_idx: usize,
        line_knots_from_range: bool,
        state: &mut CarrierState<'_>,
    ) -> Option<(cadmpeg_ir::geometry::nurbs::NurbsCurve, bool)> {
        let directrix_rec = self.records.get(directrix_idx)?;
        let (curve_idx, curve_rec, wrapper_range) = if matches!(directrix_rec.class(), 0x23..=0x25)
        {
            let (pcurve_ref, range) = extrusion::DirectExtrusion::wrapper_curve_ref(
                directrix_rec.family(),
                payload(self.bytes, directrix_rec)?,
            )?;
            let pcurve_idx = (self.resolve)(directrix_idx, pcurve_ref)?;
            let pcurve_rec = self.records.get(pcurve_idx)?;
            (pcurve_idx, pcurve_rec, range)
        } else {
            (directrix_idx, directrix_rec, None)
        };
        if curve_rec.class() == 0x16 {
            let raw = payload(self.bytes, curve_rec)?;
            let curve = extrusion::compact_3d_curve(raw)
                .or_else(|| extrusion::uncompressed_3d_curve(raw))?;
            return Some((curve, false));
        }
        if curve_rec.class() == 0x15 {
            let curve = extrusion::uncompressed_3d_jet(payload(self.bytes, curve_rec)?)?;
            return Some((curve, false));
        }
        if !matches!(directrix_rec.class(), 0x23..=0x25) {
            return None;
        }
        let pcurve_bytes = payload(self.bytes, curve_rec)?;
        let mut at = 0;
        let support_ref = allocation_reference(pcurve_bytes, &mut at)?;
        let support_idx = (self.resolve)(curve_idx, support_ref)?;
        let support_rec = self.records.get(support_idx)?;
        if support_idx == owner_idx || matches!(support_rec.class(), 0x2c | 0x2d) {
            return None;
        }
        if support_rec.class() == 0x30 {
            let bridge = offset_bridge(payload(self.bytes, support_rec)?)?;
            let bridge_result = (self.resolve)(support_idx, bridge.result)?;
            if matches!(self.records.get(bridge_result)?.class(), 0x2c | 0x2d) {
                return None;
            }
        }
        let support_carrier = self.carrier_inner(
            ir,
            support_idx,
            state.carriers,
            state.refusal,
            state.visiting,
        )?;
        let (pcurve, pcurve_range) = match curve_rec.class() {
            0x18 => {
                let single = std::slice::from_ref(curve_rec);
                let (points, range) = uncompressed_line_pcurve(pcurve_bytes)
                    .map(|(pts, r, _)| (pts, r))
                    .or_else(|| {
                        bounded_axis_line(pcurve_bytes, &support_carrier)
                            .map(|(pts, _, _)| (pts, [0.0, 1.0]))
                    })
                    .or_else(|| {
                        owned_parameter_points(self.bytes, single)
                            .next()
                            .and_then(|line| line.axis_line())
                            .map(|pts| (pts, [0.0, 1.0]))
                    })
                    .or_else(|| {
                        oblique_line(pcurve_bytes, support_carrier.bounds()?)
                            .map(|(pts, r, _, _)| (pts, r))
                    })?;
                (PcurveGeometry::Line(line_geometry(points)?), range)
            }
            0x19 => {
                let single = std::slice::from_ref(curve_rec);
                b2_circles_from_records(self.bytes, single)
                    .next()
                    .and_then(|circle| trim_curves::circle(&circle))
                    .or_else(|| trim_curves::owned_circle(pcurve_bytes))
                    .or_else(|| trim_curves::plain_circle(pcurve_bytes))?
            }
            0x21 => self.spline_pcurve(curve_rec, state.refusal)?,
            0x20 => {
                let rec = owned_pcurve_from_record(self.bytes, curve_rec)?;
                let range = rec.range.endpoints();
                let pcurve = consolidated_jet_pcurve(
                    &rec,
                    &ConsolidatedCarrierChart::Identity,
                    state.refusal,
                )?;
                (pcurve, range)
            }
            _ => return None,
        };
        if matches!(support_carrier, Carrier::Plane(_)) {
            match &pcurve {
                PcurveGeometry::Nurbs { nurbs } => {
                    let control_points = nurbs
                        .control_points()
                        .into_iter()
                        .map(|p| support_carrier.evaluate([p.get().u, p.get().v]))
                        .collect::<Option<Vec<_>>>()?;
                    let weights = nurbs.weights().map(|ws| {
                        ws.into_iter()
                            .map(cadmpeg_ir::scalar::NonZeroReal::get)
                            .collect()
                    });
                    let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                        nurbs.degree(),
                        nurbs.knots().as_slice().to_vec(),
                        control_points,
                        weights,
                        false,
                    )
                    .ok()?;
                    return Some((curve, false));
                }
                PcurveGeometry::Line(_) => {
                    let uv0 = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &pcurve, 0.0)
                        .ok()?
                        .get();
                    let uv1 = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &pcurve, 1.0)
                        .ok()?
                        .get();
                    let p0 = support_carrier.evaluate([uv0.u, uv0.v])?;
                    let p1 = support_carrier.evaluate([uv1.u, uv1.v])?;
                    let [k0, k1] = if line_knots_from_range {
                        wrapper_range.unwrap_or(pcurve_range)
                    } else {
                        [0.0, 1.0]
                    };
                    let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                        1,
                        vec![k0, k0, k1, k1],
                        vec![p0, p1],
                        None,
                        false,
                    )
                    .ok()?;
                    return Some((curve, false));
                }
                _ => {}
            }
        }
        let line_range = if matches!(pcurve, PcurveGeometry::Line(_)) && line_knots_from_range {
            wrapper_range.unwrap_or(pcurve_range)
        } else {
            [0.0, 1.0]
        };
        let fit_range = if matches!(pcurve, PcurveGeometry::Line(_)) {
            line_range
        } else {
            wrapper_range.unwrap_or(pcurve_range)
        };
        if !fit_range[0].is_finite() || !fit_range[1].is_finite() || fit_range[0] >= fit_range[1] {
            return None;
        }
        let eval_3d = |t: f64| {
            let param = if matches!(pcurve, PcurveGeometry::Line(_)) && line_range != [0.0, 1.0] {
                (t - line_range[0]) / (line_range[1] - line_range[0])
            } else {
                t
            };
            let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &pcurve, param)
                .ok()?
                .get();
            let p = support_carrier.evaluate([uv.u, uv.v])?;
            Some([p.x, p.y, p.z])
        };
        let curve = fit_edge_with_error(fit_range, eval_3d, 0.00015)
            .or_else(|| fit_edge_with_error(fit_range, eval_3d, GAP_MM))?;
        let mut max_err_mm = 0.0_f64;
        for step in 0..=64 {
            let t = interval_parameter(fit_range, f64::from(step) / 64.0);
            let target = eval_3d(t)?;
            let fitted =
                eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t)
                    .ok()?
                    .get();
            let d = (fitted.x - target[0])
                .hypot(fitted.y - target[1])
                .hypot(fitted.z - target[2]);
            max_err_mm = max_err_mm.max(d);
        }
        let kind = match &support_carrier {
            Carrier::Plane(_) => "plane",
            Carrier::Cylinder(_) => "cylinder",
            Carrier::Cone(..) => "cone",
            Carrier::Sphere(_) | Carrier::RevolvedSphere(_) => "sphere",
            Carrier::Torus(..) => "torus",
            _ => "surface",
        };
        let role = if self.records[owner_idx].class() == 0x2d {
            "revolution profile curve"
        } else {
            "extrusion directrix curve"
        };
        state.refusal.push_directrix_curve_fitted(
            role,
            "offset",
            cadmpeg_core::decode::u64_from_index(self.records[owner_idx].byte_offset()),
            max_err_mm,
            kind,
        );
        Some((curve, true))
    }

    fn affine_surface_copy<'a>(
        &'a self,
        ir: &'a CadIr,
        support: usize,
        bytes: &[u8],
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
        visiting: &mut BTreeSet<usize>,
    ) -> Option<Carrier<'a>> {
        let mut at = 0;
        let base_ref = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        let u0 = view.f64_le()?;
        let v0 = view.f64_le()?;
        let u1 = view.f64_le()?;
        let v1 = view.f64_le()?;
        let ords = [
            view.u32_le()?,
            view.u32_le()?,
            view.u32_le()?,
            view.u32_le()?,
        ];
        let mut read_vec = || -> Option<[f64; 3]> {
            let v = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
            v.iter().all(|c| c.is_finite()).then_some(v)
        };
        let img0 = read_vec()?;
        let img1 = read_vec()?;
        let img2 = read_vec()?;
        let tr = read_vec()?;
        let lens = [img0, img1, img2].map(|v| v[0].hypot(v[1]).hypot(v[2]));
        if !view.is_empty()
            || !u0.is_finite()
            || !v0.is_finite()
            || !u1.is_finite()
            || !v1.is_finite()
            || u0 >= u1
            || v0 >= v1
            || ords.contains(&0)
            || lens.iter().any(|&len| !len.is_finite() || len <= 0.0)
        {
            return None;
        }
        let unit = |v: [f64; 3], len: f64| v.map(|c| c / len);
        let units = [
            unit(img0, lens[0]),
            unit(img1, lens[1]),
            unit(img2, lens[2]),
        ];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0].mul_add(b[0], a[1].mul_add(b[1], a[2] * b[2]));
        let det = units[0][0] * (units[1][1] * units[2][2] - units[1][2] * units[2][1])
            - units[0][1] * (units[1][0] * units[2][2] - units[1][2] * units[2][0])
            + units[0][2] * (units[1][0] * units[2][1] - units[1][1] * units[2][0]);
        let orthogonal = (0..3)
            .all(|i| (i + 1..3).all(|j| dot(units[i], units[j]).abs() <= ORTHOGONALITY_TOLERANCE));
        if !orthogonal || !det.is_finite() || det.abs() < 0.5 {
            return None;
        }
        let base_idx = (self.resolve)(support, base_ref)?;
        let base_rec = self.records.get(base_idx)?;
        if base_idx == support || base_rec.class() == 0x3d {
            return None;
        }
        let base = self.carrier_inner(ir, base_idx, carriers, refusal, visiting)?;
        let transform = |p: Point3| {
            Point3::new(
                tr[0] + p.x * img0[0] + p.y * img1[0] + p.z * img2[0],
                tr[1] + p.x * img0[1] + p.y * img1[1] + p.z * img2[1],
                tr[2] + p.x * img0[2] + p.y * img1[2] + p.z * img2[2],
            )
        };
        let (mut surface, turn) = match base {
            Carrier::Tensor(surface) | Carrier::CachedTensor(surface) => (surface.clone(), None),
            Carrier::OwnedTensor(surface) | Carrier::Extrusion(surface) => (*surface, None),
            Carrier::Revolution { surface, turn, .. } => (*surface, Some(turn)),
            _ => return None,
        };
        surface
            .try_map_control_points(|_, point| {
                cadmpeg_ir::units::FinitePoint3::new(transform(point.get())).ok_or(())
            })
            .ok()?;
        refusal.push_surface_copy_assumed(self.records[support].byte_offset());
        let surface = Box::new(surface);
        Some(match turn {
            Some(turn) => Carrier::Revolution {
                surface,
                turn,
                fitted: false,
            },
            None => Carrier::OwnedTensor(surface),
        })
    }

    fn mapped_rolling_carrier(
        &self,
        support: usize,
        bytes: &[u8],
        refusal: &mut LaneRefusals,
    ) -> Option<Carrier<'_>> {
        let mut at = 1;
        let reference = allocation_reference(bytes, &mut at)?;
        let carrier = (self.resolve)(support, reference)?;
        let record = self.records.get(carrier)?;
        if reference.encoding != AllocationReferenceEncoding::BackwardDistance
            || reference.value != 1
            || support.checked_sub(1)? != carrier
            || (record.family(), record.class()) != (Family::A, 0x32)
            || !crate::wire::records::records_are_contiguous(
                self.records.get(support.checked_sub(1)?..=support)?,
            )
        {
            return None;
        }
        for _ in 0..7 {
            allocation_reference(bytes, &mut at)?;
        }
        let ([0x11, 0x09, 3, 3, zero @ .., 1, 5] | [0x11, 0x09, 5, 5, zero @ .., 1, 5]) =
            bytes.get(at..)?
        else {
            return None;
        };
        if zero != [0; 8] {
            return None;
        }
        let jet = a5_extended_rolling_curve(self.bytes, record)?;
        (jet.extended_v_end == Some(jet.chart_v_end)).then_some(())?;
        if jet.tail_flag_inferred {
            refusal.push_rolling_tail_flag_inferred(jet.pos);
        }
        Carrier::extended_rolling_ball(&jet)
    }

    fn referenced_rolling_carrier(
        &self,
        support: usize,
        bytes: &[u8],
        refusal: &mut LaneRefusals,
    ) -> Option<Carrier<'_>> {
        let mut at = 1;
        let reference = allocation_reference(bytes, &mut at)?;
        let record = self.records.get((self.resolve)(support, reference)?)?;
        if (record.family(), record.class()) != (Family::A, 0x32) {
            return None;
        }
        for (families, classes) in [
            (&[Family::B][..], &[0x30, 0x37][..]),
            (&[Family::A], &[0x34]),
            (&[Family::A, Family::B], &[0x20]),
            (&[Family::A, Family::B], &[0x20]),
            (&[Family::A], &[0x15]),
            (&[Family::B], &[0x48]),
            (&[Family::A], &[0x48]),
        ] {
            let reference = allocation_reference(bytes, &mut at)?;
            let target = self.records.get((self.resolve)(support, reference)?)?;
            if !families.contains(&target.family()) || !classes.contains(&target.class()) {
                return None;
            }
        }
        let [0x11, 0x09, 3 | 5, 3 | 5, zero @ .., 1, 5] = bytes.get(at..)? else {
            return None;
        };
        if zero != [0; 8] {
            return None;
        }
        let jet = a5_extended_rolling_curve(self.bytes, record)?;
        (jet.extended_v_end == Some(jet.chart_v_end)).then_some(())?;
        if jet.tail_flag_inferred {
            refusal.push_rolling_tail_flag_inferred(jet.pos);
        }
        Carrier::extended_rolling_ball(&jet)
    }

    fn offset_extrusion(
        &self,
        ir: &CadIr,
        result: usize,
        chart: &Extrusion,
        trim_bounds: Option<[[f64; 2]; 2]>,
        state: &mut CarrierState<'_>,
    ) -> Option<Carrier<'_>> {
        let record = |index: usize, class| {
            let record = self.records.get(index)?;
            (record.family() == Family::B && record.class() == class).then_some(record)
        };
        let directrix = (self.resolve)(result, chart.directrix)?;
        let (source, offset) = chart.offset(payload(self.bytes, record(directrix, 0x14)?)?)?;
        let map = (self.resolve)(directrix, source)?;
        let [first, second] =
            extrusion::identity_source(payload(self.bytes, record(map, 0x23)?)?, offset.from)?;
        let [first, second] = [first, second].map(|reference| (self.resolve)(map, reference));
        let first = first?;
        let second = second?;
        let curve = owned_pcurve_from_record(self.bytes, self.records.get(first)?)?;
        let companion = owned_pcurve_from_record(self.bytes, self.records.get(second)?)?;
        if curve.range.endpoints() != offset.from || companion.range != curve.range {
            return None;
        }
        let source = payload(self.bytes, self.records.get(first)?)?;
        let base = (self.resolve)(first, allocation_reference(source, &mut 0)?)?;
        if offset_bridge(payload(self.bytes, record(base, 0x30)?)?)?.kind != 0x01 {
            return None;
        }
        let carrier =
            self.carrier_inner(ir, base, state.carriers, state.refusal, state.visiting)?;
        let uv =
            consolidated_jet_pcurve(&curve, &ConsolidatedCarrierChart::Identity, state.refusal)?;
        let trim_chart = trim_bounds.map(|bounds| chart.expanded_to_include(bounds));
        let chart = trim_chart.as_ref().unwrap_or(chart);
        let knot_domain = [
            curve.sites.first()?.knot.get(),
            curve.sites.last()?.knot.get(),
        ];
        let extended_base = match &carrier {
            Carrier::OffsetTensor(surface, _, distance)
                if trim_chart.is_some()
                    || offset.maps_result()
                    || chart.extends_source(&offset) =>
            {
                let bounds = Carrier::Tensor(surface).bounds()?;
                Some(Carrier::OffsetTensor(surface, bounds, *distance))
            }
            _ => None,
        };
        let used_extended_base = std::cell::Cell::new(false);
        let build = |reading: &extrusion::DirectrixOffset| {
            chart.surface(reading, knot_domain, |t| {
                let p = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &uv, t)
                    .ok()?
                    .get();
                let uv = [p.u, p.v];
                if let Some(point) = clamp_chart(&carrier, uv).and_then(|uv| carrier.evaluate(uv)) {
                    return Some(point);
                }
                let full = extended_base.as_ref()?;
                let point = full.evaluate(clamp_chart(full, uv)?)?;
                used_extended_base.set(true);
                Some(point)
            })
        };
        let mut identity_continuation = false;
        let surface = build(&offset).or_else(|| {
            if !offset.maps_result() {
                return None;
            }
            used_extended_base.set(false);
            let surface = build(&offset.identity_continuation())?;
            identity_continuation = true;
            Some(surface)
        })?;
        if trim_chart.is_some() || offset.maps_result() || used_extended_base.get() {
            state.refusal.push_extrusion_parameter_map(
                (self.physical)(self.records[directrix].byte_offset())?,
                offset.from,
                offset.result,
                trim_bounds,
                used_extended_base.get(),
                identity_continuation,
            );
        }
        Some(Carrier::Extrusion(Box::new(surface)))
    }

    fn extended_rolling_carrier(
        &self,
        support: usize,
        bytes: &[u8],
        refusal: &mut LaneRefusals,
    ) -> Option<Carrier<'_>> {
        let mut at = 1;
        let reference = allocation_reference(bytes, &mut at)?;
        let record = self.records.get((self.resolve)(support, reference)?)?;
        for classes in [
            &[0x2e, 0x38][..],
            &[0x27, 0x30],
            &[0x18, 0x20],
            &[0x18, 0x20],
            &[0x2e, 0x37, 0x38],
            &[0x18, 0x20],
        ] {
            let reference = allocation_reference(bytes, &mut at)?;
            let target = self.records.get((self.resolve)(support, reference)?)?;
            if target.family() != Family::B || !classes.contains(&target.class()) {
                return None;
            }
        }
        if !matches!(
            bytes.get(at..)?,
            [
                0x11,
                0x0d,
                3 | 5,
                3 | 5,
                3 | 5,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                1,
                5
            ]
        ) {
            return None;
        }
        let jet = a5_extended_rolling_curve(self.bytes, record)?;
        if jet.tail_flag_inferred {
            refusal.push_rolling_tail_flag_inferred(jet.pos);
        }
        Carrier::extended_rolling_ball(&jet)
    }

    fn mapped_sphere_carrier(&self, support: usize, bytes: &[u8]) -> Option<Carrier<'_>> {
        let mut at = 1;
        let first = allocation_reference(bytes, &mut at)?;
        let result = self.records.get((self.resolve)(support, first)?)?;
        if (result.family(), result.class()) != (Family::B, 0x2a) {
            return None;
        }
        for _ in 0..7 {
            allocation_reference(bytes, &mut at)?;
        }
        let [0x0d, 0x09, 3 | 5, 3 | 5, zero @ .., 5, 9] = bytes.get(at..)? else {
            return None;
        };
        if zero != [0; 8] {
            return None;
        }
        Some(Carrier::Sphere(
            b2_spheres_from_records(self.bytes, std::slice::from_ref(result)).next()?,
        ))
    }

    fn rolling_support_radius(&self, support: usize, distance: f64) -> Option<f64> {
        let mut cache = self.rolling.primary.borrow_mut();
        let mut passed = Vec::new();
        let mut current = support;
        let base = loop {
            match cache.entry(current) {
                Entry::Occupied(known) => break *known.get(),
                Entry::Vacant(place) => {
                    place.insert(None);
                }
            }
            let record = self.records.get(current)?;
            let bytes = payload(self.bytes, record)?;
            match (record.family(), record.class()) {
                (Family::B, 0x37) => {
                    let radius = bridge_radius(bytes, true)?.1;
                    cache.insert(current, Some((radius, 0.0)));
                    break Some((radius, 0.0));
                }
                (Family::B, 0x30) => {
                    let bridge = offset_bridge(bytes)?;
                    if bridge.kind != 0x19 {
                        return None;
                    }
                    passed.push((current, bridge.distance));
                    current = (self.resolve)(current, bridge.support)?;
                }
                _ => return None,
            }
        };
        if let Some((base_radius, mut sum)) = base {
            for (node, step) in passed.into_iter().rev() {
                sum += step;
                if !sum.is_finite() {
                    break;
                }
                cache.insert(node, Some((base_radius, sum)));
            }
        }
        let (base_radius, sum) = cache.get(&support).copied().flatten()?;
        let radius = base_radius + (distance + sum);
        (radius.is_finite() && radius > 0.0).then_some(radius)
    }

    fn corroborated_rolling_support_radius(&self, support: usize) -> Option<f64> {
        let mut cache = self.rolling.corroborated.borrow_mut();
        let mut passed = Vec::new();
        let mut current = support;
        let mut radius = loop {
            match cache.entry(current) {
                Entry::Occupied(known) => {
                    let radius = (*known.get())?;
                    break radius;
                }
                Entry::Vacant(place) => {
                    place.insert(None);
                }
            }
            let record = self.records.get(current)?;
            let bytes = payload(self.bytes, record)?;
            match (record.family(), record.class()) {
                (Family::B, 0x37) => {
                    let radius = bridge_radius(bytes, true)?.1;
                    cache.insert(current, Some(radius));
                    break radius;
                }
                (Family::B, 0x30) => {
                    let bridge = offset_bridge(bytes)?;
                    let result = self.records.get((self.resolve)(current, bridge.result)?)?;
                    if bridge.kind != 0x19 || (result.family(), result.class()) != (Family::A, 0x32)
                    {
                        return None;
                    }
                    passed.push((current, bridge.distance, result));
                    current = (self.resolve)(current, bridge.support)?;
                }
                _ => return None,
            }
        };
        for (node, distance, result) in passed.into_iter().rev() {
            let native =
                a5_owned_rolling_curves(self.bytes, std::slice::from_ref(result)).next()?;
            radius = [radius + distance, radius - distance]
                .into_iter()
                .filter(|radius| radius.is_finite() && *radius > 0.0)
                .find(|radius| native.clone().definition_at_radius(*radius).is_some())?;
            cache.insert(node, Some(radius));
        }
        Some(radius)
    }

    fn analytic_result(&self, index: usize, class: u8) -> Option<Carrier<'_>> {
        let record = self.records.get(index)?;
        if (record.family(), record.class()) != (Family::B, class) {
            return None;
        }
        match class {
            0x27 => Some(Carrier::Plane(SpatialPlane::from_record(
                self.bytes, record,
            )?)),
            0x29 => {
                let (cone, reversed) =
                    owned_cone_charts(self.bytes, std::slice::from_ref(record)).next()?;
                Some(Carrier::Cone(cone, reversed))
            }
            _ => None,
        }
    }

    fn tensor<'a>(
        &'a self,
        ir: &'a CadIr,
        record: &ConsolidatedRecord,
        carriers: &BTreeMap<usize, usize>,
    ) -> Option<Carrier<'a>> {
        Some(Carrier::Tensor(self.tensor_geometry(ir, record, carriers)?))
    }

    fn tensor_geometry<'a>(
        &'a self,
        ir: &'a CadIr,
        record: &ConsolidatedRecord,
        carriers: &BTreeMap<usize, usize>,
    ) -> Option<&'a NurbsSurface> {
        let cached = (self.physical)(record.byte_offset())
            .and_then(|position| carriers.get(&position))
            .and_then(|&index| ir.geometry.surfaces.get(index));
        if let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))) =
            cached.map(|s| &s.geometry)
        {
            return Some(surface);
        }
        self.tensors.get(&record.byte_offset())
    }

    fn spline_pcurve(
        &self,
        record: &ConsolidatedRecord,
        refusal: &mut LaneRefusals,
    ) -> Option<(PcurveGeometry, [f64; 2])> {
        let bytes = payload(self.bytes, record)?;
        trim_curves::spline(bytes).or_else(|| {
            let curve = trim_curves::padded_spline(bytes)?;
            refusal.push_pcurve_terminal_reading((self.physical)(record.byte_offset())?, 2);
            Some(curve)
        })
    }

    fn trim(
        &self,
        owner: usize,
        bytes: &[u8],
        at: &mut usize,
        carrier: &Carrier<'_>,
        refusal: &mut LaneRefusals,
        sampled_vertex: Option<usize>,
    ) -> Option<Trim> {
        let p = (self.resolve)(owner, allocation_reference(bytes, at)?)?;
        let edge = self.target(owner, bytes, at, 0x5e)?;
        let (edge_pos, curve_map_ref, vertex_refs, selector_refs) =
            if let Some(node) = owned_edge_nodes(self.bytes, &self.records[edge..=edge]).next() {
                (
                    node.pos,
                    Some(AllocationReference {
                        value: node.curve_ref,
                        encoding: node.reference_encodings[0],
                    }),
                    [
                        AllocationReference {
                            value: node.start_vertex_ref,
                            encoding: node.reference_encodings[1],
                        },
                        AllocationReference {
                            value: node.end_vertex_ref,
                            encoding: node.reference_encodings[2],
                        },
                    ],
                    [
                        AllocationReference {
                            value: node.start_parameter_ref,
                            encoding: node.reference_encodings[3],
                        },
                        AllocationReference {
                            value: node.end_parameter_ref,
                            encoding: node.reference_encodings[4],
                        },
                    ],
                )
            } else {
                let refs = uncompressed_edge_node(payload(self.bytes, &self.records[edge])?)?;
                (
                    self.records[edge].byte_offset(),
                    None,
                    [refs[0], refs[1]],
                    [refs[2], refs[3]],
                )
            };
        let vertex = |reference| {
            let i = (self.resolve)(edge, reference)?;
            let record = self.records.get(i)?;
            if record.family() != Family::B || record.class() != 0x5d {
                return None;
            }
            Some(i)
        };
        let vertices = [vertex(vertex_refs[0])?, vertex(vertex_refs[1])?];
        let records = &self.records[p..=p];
        let mut knots = None;
        let mut extended_spline_range = None;
        let mut extrapolation_sites = 0;
        let mut sphere_circle = None;
        let mut alternate_line = None;
        let mut bound_origin_alternative = false;
        let mut symmetric_line = false;
        let (mut pcurve, mut range, source_range) = match self.records[p].class() {
            0x18 => {
                let raw = payload(self.bytes, &records[0])?;
                let mut inferred_interval = None;
                let (points, source_range, alternative, symmetric) = uncompressed_line_pcurve(raw)
                    .or_else(|| {
                        let candidate = bounded_axis_line(raw, carrier)?;
                        bound_origin_alternative = candidate.2.is_some();
                        let mut at = 0;
                        compact_int(raw, &mut at)?;
                        if matches!(raw.get(at), Some(0x0d | 0x0e)) {
                            inferred_interval = Some(candidate.1);
                        }
                        Some(candidate)
                    })
                    .map(|(points, range, alternative)| (points, range, alternative, false))
                    .or_else(|| {
                        owned_parameter_points(self.bytes, records)
                            .next()
                            .and_then(|line| {
                                let [a, b] = line.axis_line().or_else(|| {
                                    if !matches!(line.control, 0x0d | 0x0e) {
                                        return None;
                                    }
                                    let B2ParameterPointPayload::Scalar { value } = line.payload
                                    else {
                                        return None;
                                    };
                                    let bounds = match carrier {
                                        Carrier::Plane(plane) => plane.bounds?,
                                        Carrier::Cylinder(_) => carrier.bounds()?,
                                        _ => return None,
                                    };
                                    let axis = usize::from(line.control & 3 == 1);
                                    inferred_interval = Some(bounds[axis]);
                                    Some(bounds[axis].map(|varying| {
                                        if axis == 1 {
                                            [value.get(), varying]
                                        } else {
                                            [varying, value.get()]
                                        }
                                    }))
                                })?;
                                let index = usize::from(line.control & 3 == 1);
                                Some(([a, b], [a[index], b[index]], None, false))
                            })
                    })
                    .or_else(|| {
                        if !matches!(carrier, Carrier::Cylinder(_))
                            || compact_line_control(self.bytes, &records[0])? != 0x1d
                        {
                            return None;
                        }
                        let [_, axial] = carrier.bounds()?;
                        Some((axial.map(|v| [0.0, v]), axial, None, false))
                    })
                    .or_else(|| {
                        oblique_line(payload(self.bytes, &records[0])?, carrier.bounds()?)
                    })?;
                if let Some(bounds) = inferred_interval {
                    refusal.push_trim_interval_from_carrier_bounds(
                        (self.physical)(records[0].byte_offset())?,
                        bounds,
                    );
                }
                let line = line_geometry(points)?;
                alternate_line = alternative.and_then(line_geometry);
                symmetric_line = symmetric;
                (PcurveGeometry::Line(line), [0.0, 1.0], source_range)
            }
            0x20 => {
                let record = owned_pcurve_from_record(self.bytes, &records[0])?;
                let range = record.range.endpoints();
                let decoded_knots = record
                    .sites
                    .iter()
                    .map(|site| site.knot.get())
                    .collect::<Vec<_>>();
                extrapolation_sites = stations::leading_extrapolation_sites(
                    &decoded_knots,
                    record.extrapolation_sites,
                );
                knots = Some(decoded_knots);
                let pcurve =
                    consolidated_jet_pcurve(&record, &ConsolidatedCarrierChart::Identity, refusal)?;
                (pcurve, range, range)
            }
            0x19 => {
                let raw = payload(self.bytes, &records[0])?;
                let (pcurve, range) = b2_circles_from_records(self.bytes, records)
                    .next()
                    .and_then(|circle| trim_curves::circle(&circle))
                    .or_else(|| trim_curves::owned_circle(raw))
                    .or_else(|| trim_curves::plain_circle(raw))?;
                (pcurve, range, range)
            }
            0x21 => {
                let (pcurve, range) = self.spline_pcurve(&records[0], refusal)?;
                if let PcurveGeometry::Nurbs { nurbs } = &pcurve {
                    let native_knots = nurbs.knots();
                    let full = [*native_knots.first()?, *native_knots.last()?];
                    if full != range {
                        extended_spline_range = Some(full);
                    }
                    let mut distinct = Vec::new();
                    for &k in nurbs.knots() {
                        if distinct.last().copied() != Some(k) {
                            distinct.push(k);
                        }
                    }
                    extrapolation_sites = distinct
                        .iter()
                        .position(|&k| super::near(k, range[0]))
                        .unwrap_or(0);
                    knots = Some(distinct);
                }
                (pcurve, range, range)
            }
            0x1d => {
                let Carrier::Sphere(sphere) = carrier else {
                    return None;
                };
                let circle = trim_curves::sphere_circle(
                    payload(self.bytes, &records[0])?,
                    sphere.construction_radius.get(),
                )?;
                sphere_circle = Some(circle);
                (
                    circle.fit(circle.range)?,
                    circle.range,
                    circle.native_range()?,
                )
            }
            _ => return None,
        };
        let resolve_map = || {
            if let Some(reference) = curve_map_ref {
                return (self.resolve)(edge, reference);
            }
            let next = edge.checked_add(1)?;
            let candidate = self.records.get(next)?;
            matches!(candidate.class(), 0x23..=0x25).then_some(next)
        };
        let inferred_accuracy = (|| {
            let map = resolve_map()?;
            let bound_mm =
                stations::mapped_fit_tolerance(self.bytes, self.records, map, p, &self.resolve)?;
            Some(InferredEdgeAccuracy {
                source: (self.physical)(self.records[map].byte_offset())?,
                bound_mm,
            })
        })();
        let spline_range = knots
            .as_ref()
            .and_then(|knots| Some([*knots.first()?, *knots.last()?]))
            .or(extended_spline_range);
        let mapped = (|| {
            let map = resolve_map()?;
            let (mut range, affine) =
                stations::mapped_range(self.bytes, self.records, map, p, &self.resolve)?;
            if let Some(circle) = sphere_circle {
                range = range.map(|t| circle.chart_station(t));
                if range[0] > range[1] {
                    range.reverse();
                }
            }
            if matches!(pcurve, PcurveGeometry::Line(_)) {
                let mut range =
                    range.map(|t| (t - source_range[0]) / (source_range[1] - source_range[0]));
                if range[0] > range[1] {
                    range.reverse();
                }
                return Some((range, affine));
            }
            let chart_range = sphere_circle.map_or(source_range, |circle| circle.range);
            let [lo, hi] = spline_range.unwrap_or(chart_range);
            if range[0] < lo - CHART_SLACK || range[1] > hi + CHART_SLACK {
                return None;
            }
            let range = [range[0].max(lo), range[1].min(hi)];
            (range[0] < range[1]).then_some((range, affine))
        })();
        let affine_map = mapped.is_some_and(|(_, affine)| affine);
        let mut mapped_range = mapped.map(|(range, _)| range);
        let domain = stations::Domain {
            range: source_range,
            knots: knots.as_deref().and_then(|knots| {
                let first_arc = if self.records[p].class() == 0x21 {
                    1
                } else {
                    stations::spline_first_arc(payload(self.bytes, &records[0])?, knots)?
                };
                Some((knots, first_arc, extrapolation_sites))
            }),
            line: matches!(pcurve, PcurveGeometry::Line(_)),
        };
        let mut primary_stations = [None; 2];
        let mut stations = std::array::from_fn(|endpoint| {
            let index = vertices[endpoint];
            let station = (self.resolve)(edge, selector_refs[endpoint]);
            let mapped_station = |primary_station: &mut Option<f64>,
                                  allow_spline_companion,
                                  refusal: &mut LaneRefusals| {
                let map = resolve_map()?;
                let (t, primary) = stations::mapped_station(
                    self.bytes,
                    self.records,
                    [index, map, p, station?],
                    allow_spline_companion,
                    &self.resolve,
                    refusal,
                )?;
                let t = if domain.line {
                    t
                } else {
                    let [lo, hi] = spline_range.unwrap_or(source_range);
                    (t >= lo - CHART_SLACK && t <= hi + CHART_SLACK).then_some(t.clamp(lo, hi))?
                };
                if primary {
                    *primary_station = Some(if domain.line {
                        (t - source_range[0]) / (source_range[1] - source_range[0])
                    } else {
                        t
                    });
                }
                Some(t)
            };
            let t = station
                .and_then(|station| {
                    let (t, arc_station) = stations::edge_station(
                        self.bytes,
                        self.records,
                        station,
                        p,
                        domain,
                        &self.resolve,
                        refusal,
                    )?;
                    if arc_station {
                        primary_stations[endpoint] = Some(t);
                    }
                    Some(t)
                })
                .or_else(|| mapped_station(&mut primary_stations[endpoint], domain.line, refusal))
                .or_else(|| {
                    stations::parameter(
                        self.bytes,
                        self.records,
                        index,
                        p,
                        domain,
                        &self.resolve,
                        refusal,
                    )
                })
                .or_else(|| {
                    let map = resolve_map()?;
                    if self.records[p].class() == 0x20 {
                        return stations::mapped_spline_parameter(
                            self.bytes,
                            self.records,
                            [index, map, p],
                            source_range,
                            &self.resolve,
                            refusal,
                        );
                    }
                    if self.records[p].class() != 0x19 || !matches!(carrier, Carrier::Plane(_)) {
                        return None;
                    }
                    stations::mapped_circle_endpoint(
                        self.bytes,
                        self.records,
                        [station?, map, p],
                        endpoint,
                        source_range,
                        &self.resolve,
                    )
                })
                .or_else(|| {
                    if domain.line {
                        None
                    } else {
                        mapped_station(&mut primary_stations[endpoint], true, refusal)
                    }
                })
                .or_else(|| {
                    let vertex = sampled_vertex?;
                    if !domain.line || (self.physical)(self.records[index].byte_offset())? != vertex
                    {
                        return None;
                    }
                    let map = resolve_map()?;
                    let t = stations::sampled_line_station(
                        self.bytes,
                        self.records,
                        [map, p, station?],
                        &self.resolve,
                        refusal,
                    )?;
                    primary_stations[endpoint] =
                        Some((t - source_range[0]) / (source_range[1] - source_range[0]));
                    Some(t)
                })
                .or_else(|| {
                    stations::wide_parameter(
                        self.bytes,
                        self.records,
                        index,
                        p,
                        domain,
                        &self.resolve,
                        refusal,
                    )
                })?;
            if matches!(pcurve, PcurveGeometry::Line(_)) {
                Some((t - source_range[0]) / (source_range[1] - source_range[0]))
            } else {
                Some(t)
            }
        });
        if let Some(circle) = sphere_circle {
            stations = stations.map(|station| station.map(|t| circle.chart_station(t)));
            primary_stations =
                primary_stations.map(|station| station.map(|t| circle.chart_station(t)));
        }
        if domain.line {
            let [lo, hi] = stations
                .into_iter()
                .flatten()
                .fold(range, |[lo, hi], t| [lo.min(t), hi.max(t)]);
            if [lo, hi] != range {
                let extend = |line: &PcurveGeometry| {
                    let points = [lo, hi].map(|t| {
                        eval::decode::pcurve_uv(EvaluationAdmission::Standard, line, t)
                            .ok()
                            .map(|uv| [uv.get().u, uv.get().v])
                    });
                    line_geometry([points[0]?, points[1]?])
                };
                pcurve = PcurveGeometry::Line(extend(&pcurve)?);
                alternate_line =
                    alternate_line.and_then(|line| extend(&PcurveGeometry::Line(line)));
                stations = stations.map(|t| t.map(|t| (t - lo) / (hi - lo)));
                primary_stations = primary_stations.map(|t| t.map(|t| (t - lo) / (hi - lo)));
                mapped_range = mapped_range.map(|range| range.map(|t| (t - lo) / (hi - lo)));
            }
        } else if knots.is_some() {
            range = stations
                .into_iter()
                .flatten()
                .fold(range, |[lo, hi], t| [lo.min(t), hi.max(t)]);
        }
        Some(Trim {
            edge: (self.physical)(edge_pos)?,
            source: p,
            vertices: [
                (self.physical)(self.records[vertices[0]].byte_offset())?,
                (self.physical)(self.records[vertices[1]].byte_offset())?,
            ],
            pcurve: pcurve.into(),
            range,
            mapped_range,
            affine_map,
            spline_range,
            stations,
            primary_stations,
            sphere_circle,
            alternate_line,
            bound_origin_alternative,
            symmetric_line,
            inferred_accuracy,
        })
    }

    pub(super) fn record_referenced_tensors(&self, face: usize, out: &mut BTreeSet<usize>) {
        let Some(record) = self.records.get(face) else {
            return;
        };
        let Some(bytes) = payload(self.bytes, record) else {
            return;
        };
        let mut at = match bytes.first().copied() {
            Some(0x08) => 2,
            Some(lead) if lead >= 0x81 => 1,
            _ => return,
        };
        let Some(support_ref) = allocation_reference(bytes, &mut at) else {
            return;
        };
        let Some(support) = (self.resolve)(face, support_ref) else {
            return;
        };
        self.record_support_tensors(support, out, 0);
    }

    fn record_support_tensors(&self, support: usize, out: &mut BTreeSet<usize>, depth: u8) {
        if depth > 4 {
            return;
        }
        let Some(record) = self.records.get(support) else {
            return;
        };
        let Some(bytes) = payload(self.bytes, record) else {
            return;
        };
        match (record.family(), record.class()) {
            (Family::A, 0x34) => {
                if let Some(pos) = (self.physical)(record.byte_offset()) {
                    out.insert(pos);
                }
            }
            (Family::B, 0x2e) => {
                let mut at = 0;
                if let Some(reference) = allocation_reference(bytes, &mut at) {
                    if at == bytes.len() {
                        if let Some(target) = (self.resolve)(support, reference) {
                            self.record_support_tensors(target, out, depth + 1);
                        }
                    }
                }
            }
            (Family::B, 0x30) => {
                if let Some(bridge) = offset_bridge(bytes) {
                    if let Some(index) = (self.resolve)(support, bridge.result) {
                        if bridge.kind == 0x01 {
                            if let Some(target) = self.records.get(index) {
                                if target.family() == Family::B && target.class() == 0x31 {
                                    if let Some((base_ref, _)) = payload(self.bytes, target)
                                        .and_then(|b| offset_cache(b, bridge.bounds))
                                    {
                                        if let Some(base_idx) = (self.resolve)(index, base_ref) {
                                            self.record_support_tensors(base_idx, out, depth + 1);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(base_support) = (self.resolve)(support, bridge.support) {
                        self.record_support_tensors(base_support, out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn extrusion_ring_carrier(
        &self,
        ir: &CadIr,
        support: usize,
        owner: usize,
        current: [[f64; 2]; 2],
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
    ) -> Option<Carrier<'_>> {
        let ring = self.records.get(owner)?;
        let bytes = payload(self.bytes, ring)?;
        let (refs, mut at) = match (ring.family(), *bytes.first()?) {
            (Family::A, 0x08) => (usize::from(*bytes.get(1)?), 2),
            (Family::A | Family::B, lead) => (usize::from(lead.checked_sub(0x80)?), 1),
        };
        if refs < 5 || refs % 2 != 1 {
            return None;
        }
        for _ in 0..refs {
            allocation_reference(bytes, &mut at)?;
        }
        let bounds = ring_tail(bytes.get(at..)?, refs / 2, false)?
            .bounds()?
            .chart;
        if current
            .into_iter()
            .zip(bounds)
            .all(|([a, b], [lo, hi])| lo >= a - CHART_SLACK && hi <= b + CHART_SLACK)
        {
            return None;
        }
        let record = self.records.get(support)?;
        if (record.family(), record.class()) != (Family::B, 0x30) {
            return None;
        }
        let bridge = offset_bridge(payload(self.bytes, record)?)?;
        if bridge.kind != 0x21 {
            return None;
        }
        let result = (self.resolve)(support, bridge.result)?;
        let target = self.records.get(result)?;
        if (target.family(), target.class()) != (Family::B, 0x2c) {
            return None;
        }
        let chart = Extrusion::read(payload(self.bytes, target)?, bridge.bounds)?;
        let mut visiting = BTreeSet::from([support]);
        let mut state = CarrierState {
            carriers,
            refusal,
            visiting: &mut visiting,
        };
        self.offset_extrusion(ir, result, &chart, Some(bounds), &mut state)
    }

    pub(super) fn decode<'a>(
        &'a self,
        ir: &'a CadIr,
        face: usize,
        member: Member,
        carriers: &BTreeMap<usize, usize>,
        refusal: &mut LaneRefusals,
    ) -> Option<DecodedFace<'a>> {
        let record = &self.records[face];
        let face_pos = (self.physical)(record.byte_offset())?;
        let bytes = payload(self.bytes, record)?;
        let (count, mut at) = match *bytes.first()? {
            0x08 => (bytes.get(1)?.checked_sub(1)?, 2),
            lead => (lead.checked_sub(0x81)?, 1),
        };
        if count == 0 {
            return None;
        }
        let support = (self.resolve)(face, allocation_reference(bytes, &mut at)?)?;
        let owner = self.target(face, bytes, &mut at, 0x62)?;
        let inner = (1..count)
            .map(|_| self.target(face, bytes, &mut at, 0x62))
            .collect::<Option<Vec<_>>>()?;
        if !matches!(
            bytes.get(at..)?,
            [0x03 | 0x05] | [0x01, 0x00] | [0xff, 0xff]
        ) {
            return None;
        }
        let carrier = self.carrier(ir, support, carriers, refusal)?;
        let carrier = if matches!(carrier, Carrier::Extrusion(_)) {
            self.extrusion_ring_carrier(ir, support, owner, carrier.bounds()?, carriers, refusal)
                .unwrap_or(carrier)
        } else {
            carrier
        };
        let outer = self.ring(owner, support, &carrier, false, refusal)?;
        let inner = inner
            .into_iter()
            .map(|owner| self.ring(owner, support, &carrier, true, refusal))
            .collect::<Option<Vec<_>>>()?;
        Some(DecodedFace {
            face_pos,
            member,
            carrier,
            outer,
            inner,
            failed_sites: BTreeMap::new(),
        })
    }

    fn ring(
        &self,
        owner: usize,
        support: usize,
        carrier: &Carrier<'_>,
        inner: bool,
        refusal: &mut LaneRefusals,
    ) -> Option<Ring> {
        let record = &self.records[owner];
        if record.flag() != Flag::Flag03 {
            return None;
        }
        let bytes = payload(self.bytes, record)?;
        let (refs, mut at) = match (record.family(), *bytes.first()?) {
            (Family::A | Family::B, 0x18) => (usize::from(View::u16_le_at(bytes, 1)?), 3),
            (Family::A | Family::B, 0x08) => (usize::from(*bytes.get(1)?), 2),
            (Family::A | Family::B, lead) => (usize::from(lead.checked_sub(0x80)?), 1),
        };
        let count = refs / 2;
        if refs % 2 != 1 || count < 2 || refs > bytes.len().checked_sub(at)? {
            return None;
        }
        let rolling = matches!(
            carrier,
            Carrier::RollingBall(..) | Carrier::OwnedRollingBall { .. }
        );
        let mut positions = Vec::new();
        let mut trims = (0..count)
            .map(|_| {
                if rolling {
                    positions.push(at);
                }
                self.trim(owner, bytes, &mut at, carrier, refusal, None)
            })
            .collect::<Option<Vec<_>>>()?;
        if (self.resolve)(owner, allocation_reference(bytes, &mut at)?)? != support {
            return None;
        }
        let tail = bytes.get(at..)?;
        let bounds = ring_tail(tail, count, inner)?.bounds();
        if matches!(carrier, Carrier::Cylinder(_)) {
            let controls =
                |trim: &Trim| compact_line_control(self.bytes, &self.records[trim.source]);
            if trims.iter().any(|trim| controls(trim) == Some(0x1d)) {
                let [_, axial] = carrier.bounds()?;
                // discarded-value: Restoration is optional; ring fitting decides whether the retained trims close.
                let _ = restore_cylinder_lower_trim(&mut trims, axial, controls);
            }
        }
        if rolling {
            for i in 0..trims.len() {
                let j = (i + 1) % trims.len();
                let Some((vertex, a, b)) = split_line_junction(&trims[i], &trims[j]) else {
                    continue;
                };
                let refit = |index, refusal: &mut LaneRefusals| {
                    let mut at = positions[index];
                    self.trim(owner, bytes, &mut at, carrier, refusal, Some(vertex))
                };
                let (Some(first), Some(second)) = (refit(i, refusal), refit(j, refusal)) else {
                    continue;
                };
                let point = |trim: &Trim, endpoint: usize| {
                    carrier.evaluate(clamp_chart(
                        carrier,
                        trim.uv(trim.primary_stations[endpoint]?)?,
                    )?)
                };
                if point(&first, a)
                    .zip(point(&second, b))
                    .is_some_and(|(p, q)| p.distance(q) <= GAP_MM)
                {
                    trims[i] = first;
                    trims[j] = second;
                }
            }
        }
        Some(Ring { trims, bounds })
    }
}

fn split_line_junction(first: &Trim, second: &Trim) -> Option<(usize, usize, usize)> {
    if first.source != second.source || !matches!(*first.pcurve, PcurveGeometry::Line(_)) {
        return None;
    }
    let mut pairs = first.vertices.iter().enumerate().filter_map(|(a, vertex)| {
        let b = second.vertices.iter().position(|other| other == vertex)?;
        Some((*vertex, a, b))
    });
    let (vertex, a, b) = pairs.next()?;
    (pairs.next().is_none()
        && first.stations[a].is_none()
        && second.stations[b].is_none()
        && first.stations[1 - a].is_some()
        && second.stations[1 - b].is_some())
    .then_some((vertex, a, b))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RingBounds {
    chart: [[f64; 2]; 2],
    model: [[f64; 2]; 3],
}

struct Ring {
    trims: Vec<Trim>,
    bounds: Option<RingBounds>,
}

#[derive(Debug, PartialEq)]
enum RingTail {
    Unbounded,
    Bounded(RingBounds),
}

impl RingTail {
    fn bounds(self) -> Option<RingBounds> {
        match self {
            Self::Unbounded => None,
            Self::Bounded(bounds) => Some(bounds),
        }
    }
}

/// Bytes from the model-box marker of a ring tail to its end.
const MODEL_BOX_LEN: usize = 25;

fn ring_tail(bytes: &[u8], count: usize, inner: bool) -> Option<RingTail> {
    let mut view = View::over_retained(bytes);
    let stored_count = match view.u8()? {
        0x08 => usize::from(view.u8()?),
        lead => usize::from(lead.checked_sub(0x80)?),
    };
    if stored_count != count
        || !matches!(
            (inner, view.u8()?),
            (true, 0x50 | 0xd0) | (false, 0x41 | 0xc1)
        )
    {
        return None;
    }
    view.skip((3 * count).div_ceil(8))?;
    let bounds = match view.u8()? {
        0x01 if view.is_empty() => RingTail::Unbounded,
        0x00 if view.u8()? == 0x00 => RingTail::Unbounded,
        0x01 | 0x03 if !inner && view.remaining() == 74 && view.u8()? == 0x00 => {
            let lower = [view.f64_le()?, view.f64_le()?];
            let upper = [view.f64_le()?, view.f64_le()?];
            let chart = [
                IncreasingParameterInterval::new([lower[0], upper[0]])?.endpoints(),
                IncreasingParameterInterval::new([lower[1], upper[1]])?.endpoints(),
            ];
            let first_span = [view.u32_le()?, view.u32_le()?];
            let last_span = [view.u32_le()?, view.u32_le()?];
            if first_span[0] > last_span[0] || first_span[1] > last_span[1] {
                return None;
            }
            if view.u8()? != 0x01 {
                return None;
            }
            let mut bounds = [[0.0; 2]; 3];
            for axis in &mut bounds {
                let [lo, hi] = [view.f32_le()?, view.f32_le()?];
                if !lo.is_finite() || !hi.is_finite() || lo > hi {
                    return None;
                }
                *axis = [f64::from(lo), f64::from(hi)];
            }
            RingTail::Bounded(RingBounds {
                chart,
                model: bounds,
            })
        }
        0x0d if !inner => {
            let lower = [view.f64_le()?, view.f64_le()?];
            let upper = [view.f64_le()?, view.f64_le()?];
            let chart = [
                IncreasingParameterInterval::new([lower[0], upper[0]])?.endpoints(),
                IncreasingParameterInterval::new([lower[1], upper[1]])?.endpoints(),
            ];
            if view.remaining() != MODEL_BOX_LEN {
                let mut span = || {
                    let mut at = 0;
                    let value = compact_int(view.unread(), &mut at)?;
                    view.skip(at)?;
                    Some(value)
                };
                let first_span = [span()?, span()?];
                let last_span = [span()?, span()?];
                if first_span[0] > last_span[0] || first_span[1] > last_span[1] {
                    return None;
                }
            }
            if view.u8()? != 0x01 {
                return None;
            }
            let mut bounds = [[0.0; 2]; 3];
            for axis in &mut bounds {
                let [lo, hi] = [view.f32_le()?, view.f32_le()?];
                if !lo.is_finite() || !hi.is_finite() || lo > hi {
                    return None;
                }
                *axis = [f64::from(lo), f64::from(hi)];
            }
            RingTail::Bounded(RingBounds {
                chart,
                model: bounds,
            })
        }
        _ => return None,
    };
    view.is_empty().then_some(bounds)
}

pub(super) struct DecodedFace<'a> {
    face_pos: usize,
    pub(super) member: Member,
    carrier: Carrier<'a>,
    outer: Ring,
    inner: Vec<Ring>,
    /// The sites of the own vertices with which the face has failed to fit.
    failed_sites: BTreeMap<usize, [u64; 3]>,
}

fn contains_model_vertices(bounds: Option<RingBounds>, sides: &[Use]) -> bool {
    bounds.is_none_or(|bounds| {
        sides.iter().flat_map(|side| side.vertices).all(|(_, p)| {
            [p.x, p.y, p.z]
                .into_iter()
                .zip(bounds.model)
                .all(|(coordinate, [lo, hi])| {
                    coordinate >= lo - GAP_MM && coordinate <= hi + GAP_MM
                })
        })
    })
}

impl Ring {
    fn contains_vertices(&self, sides: &[Use]) -> bool {
        contains_model_vertices(self.bounds, sides)
    }

    fn patch(
        &self,
        ir: &CadIr,
        carrier: &Carrier<'_>,
        face: usize,
        member: Member,
        vertices: Option<&BTreeMap<usize, Point3>>,
        shared_surface: Option<&SolvedSurfaceGeometry>,
    ) -> Option<Patch> {
        let context = RingFit {
            vertices,
            shared_surface,
            transverse_recovery: TransverseRecovery::None,
            bounds: self.bounds,
            sites: RefCell::default(),
        };
        let fit_checked = |trims: &[Trim]| {
            let patch = fit(ir, carrier, face, member, trims, &context)?;
            self.contains_vertices(&patch.sides).then_some(patch)
        };
        fit_checked(&self.trims)
            .or_else(|| {
                let bounds = self.bounds?;
                let mut trims = self.trims.clone();
                let mut changed = false;
                for trim in &mut trims {
                    if matches!(*trim.pcurve, PcurveGeometry::Line(_)) {
                        let range = clip_line_range(trim, bounds.chart)?;
                        changed |= range != trim.range;
                        trim.range = range;
                    }
                }
                if changed {
                    fit_checked(&trims)
                } else {
                    None
                }
            })
            .or_else(|| {
                let mut trims = self.trims.clone();
                let mut changed = false;
                for trim in &mut trims {
                    let range = clip_to_carrier(trim, carrier)?;
                    changed |= range != trim.range;
                    trim.range = range;
                }
                changed.then(|| fit_checked(&trims)).flatten()
            })
    }
}

fn clip_to_carrier(trim: &Trim, carrier: &Carrier<'_>) -> Option<[f64; 2]> {
    let inside = |t| trim.uv(t).and_then(|uv| clamp_chart(carrier, uv)).is_some();
    let boundary = |mut out: f64, mut inside_parameter: f64| {
        for _ in 0..ROOT_STEPS {
            let midpoint = out.midpoint(inside_parameter);
            if inside(midpoint) {
                inside_parameter = midpoint;
            } else {
                out = midpoint;
            }
        }
        inside_parameter
    };
    let [lo, hi] = trim.range;
    let mut previous = lo;
    let mut active = inside(lo);
    let mut start = active.then_some(lo);
    let mut end = None;
    for step in 1..=TRIM_STEPS {
        let current = trim.sample(step, true);
        let present = inside(current);
        match (active, present) {
            (false, true) if start.is_none() => start = Some(boundary(previous, current)),
            (false, true) => return None,
            (true, false) => end = Some(boundary(current, previous)),
            _ => (),
        }
        previous = current;
        active = present;
    }
    let range = [start?, end.unwrap_or(hi)];
    (range[0] < range[1]
        && trim
            .stations
            .iter()
            .flatten()
            .all(|&t| (range[0]..=range[1]).contains(&t)))
    .then_some(range)
}

fn clip_line_range(trim: &Trim, chart: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let a = trim.uv(trim.range[0])?;
    let b = trim.uv(trim.range[1])?;
    let mut fractions = [0.0_f64, 1.0_f64];
    for (axis, [lo, hi]) in chart.into_iter().enumerate() {
        let bounds = [lo - CHART_SLACK, hi + CHART_SLACK];
        let delta = b[axis] - a[axis];
        if delta == 0.0 {
            if a[axis] < bounds[0] || a[axis] > bounds[1] {
                return None;
            }
        } else {
            let [first, last] = bounds.map(|limit| (limit - a[axis]) / delta);
            fractions[0] = fractions[0].max(first.min(last));
            fractions[1] = fractions[1].min(first.max(last));
        }
    }
    let range = fractions.map(|f| interval_parameter(trim.range, f));
    (range[0] < range[1]
        && trim
            .stations
            .iter()
            .flatten()
            .all(|&t| range[0] <= t && t <= range[1]))
    .then_some(range)
}

impl DecodedFace<'_> {
    pub(super) fn endpoint_sites(
        &self,
    ) -> impl Iterator<Item = (usize, usize, Point3, bool, bool)> + '_ {
        self.trims().flat_map(|trim| {
            (0..2).filter_map(|i| {
                let primary = trim.primary_stations[i];
                let station = primary.or(trim.stations[i])?;
                let uv = clamp_chart(&self.carrier, trim.uv(station)?)?;
                Some((
                    trim.vertices[i],
                    trim.edge,
                    self.carrier.evaluate(uv)?,
                    primary.is_some(),
                    trim.affine_map,
                ))
            })
        })
    }

    pub(super) fn recover_rolling_boundary(
        &self,
        ir: &CadIr,
        vertices: Option<&BTreeMap<usize, Point3>>,
    ) -> Option<Patch> {
        if !matches!(
            self.carrier,
            Carrier::RollingBall(..) | Carrier::OwnedRollingBall { .. }
        ) || !self.inner.is_empty()
        {
            return None;
        }
        let mut patch = [TransverseRecovery::Clamp, TransverseRecovery::Extend]
            .into_iter()
            .find_map(|transverse_recovery| {
                let context = RingFit {
                    vertices,
                    shared_surface: None,
                    transverse_recovery,
                    bounds: self.outer.bounds,
                    sites: RefCell::default(),
                };
                let patch = fit(
                    ir,
                    &self.carrier,
                    self.face_pos,
                    self.member,
                    &self.outer.trims,
                    &context,
                )?;
                self.outer.contains_vertices(&patch.sides).then_some(patch)
            })?;
        patch.priority = super::sheet_group::ROLLING_BOUNDARY_RETRY_PRIORITY;
        Some(patch)
    }

    pub(super) fn recover_from_shell_edges(&self, edges: &BTreeMap<usize, &Use>) -> Option<Patch> {
        shell_edges::recover(self, edges)
    }

    fn trims(&self) -> impl Iterator<Item = &Trim> {
        std::iter::once(&self.outer)
            .chain(&self.inner)
            .flat_map(|ring| &ring.trims)
    }

    /// The fit of a face that has no fit without `vertices`, or none when the
    /// sites of its own vertices are those of the last failed fit.
    pub(super) fn retry(
        &mut self,
        ir: &CadIr,
        vertices: &BTreeMap<usize, Point3>,
    ) -> Option<Patch> {
        let sites = self
            .trims()
            .flat_map(|trim| trim.vertices)
            .filter_map(|id| {
                let point = vertices.get(&id)?;
                Some((id, [point.x, point.y, point.z].map(f64::to_bits)))
            })
            .collect();
        if self.failed_sites == sites {
            return None;
        }
        let patch = self.patch(ir, Some(vertices));
        self.failed_sites = sites;
        patch
    }

    pub(super) fn patch(
        &self,
        ir: &CadIr,
        vertices: Option<&BTreeMap<usize, Point3>>,
    ) -> Option<Patch> {
        let patch = self.fitted(ir, vertices);
        for trim in self.trims() {
            trim.pcurve.release();
        }
        patch
    }

    fn fitted(&self, ir: &CadIr, vertices: Option<&BTreeMap<usize, Point3>>) -> Option<Patch> {
        let expanded;
        let (carrier, mut patch) = if let Some(patch) = self.outer.patch(
            ir,
            &self.carrier,
            self.face_pos,
            self.member,
            vertices,
            None,
        ) {
            (&self.carrier, patch)
        } else {
            let Carrier::OffsetTensor(surface, bounds, distance) = &self.carrier else {
                return None;
            };
            let full = Carrier::Tensor(surface).bounds()?;
            if full == *bounds {
                return None;
            }
            expanded = Carrier::OffsetTensor(surface, full, *distance);
            let patch =
                self.outer
                    .patch(ir, &expanded, self.face_pos, self.member, vertices, None)?;
            (&expanded, patch)
        };
        let outer_end = patch.sides.len();
        let mut outline = None;
        for ring in &self.inner {
            let member = Member {
                body: self.member.body,
                forward: !self.member.forward,
            };
            let hole = ring.patch(
                ir,
                carrier,
                self.face_pos,
                member,
                vertices,
                Some(&patch.surface),
            )?;
            let outline = outline.get_or_insert_with(|| Outline::new(&patch.sides[..outer_end]));
            if !outline.contains(&hole.sides)?
                || hole.sides.iter().any(|side| {
                    patch.sides[outer_end..].iter().any(|other| {
                        side.edge == other.edge
                            || side.vertices.iter().any(|(id, _)| {
                                other.vertices.iter().any(|(other_id, _)| id == other_id)
                            })
                    })
                })
            {
                return None;
            }
            patch.inner_starts.push(patch.sides.len());
            patch.sides.extend(hole.sides);
        }
        Some(patch)
    }
}

fn clamp_chart(carrier: &Carrier<'_>, [u, v]: [f64; 2]) -> Option<[f64; 2]> {
    let [[lo, hi], [v_lo, v_hi]] = carrier.bounds()?;
    let [v_lo, v_hi] = if matches!(carrier, Carrier::Cylinder(_)) {
        [f64::NEG_INFINITY, f64::INFINITY]
    } else {
        [v_lo, v_hi]
    };
    let v_slack = if matches!(
        carrier,
        Carrier::RollingBall(..) | Carrier::OwnedRollingBall { .. }
    ) {
        ROLLING_TRANSVERSE_CHART_SLACK
    } else {
        CHART_SLACK
    };
    if u < lo - CHART_SLACK || u > hi + CHART_SLACK || v < v_lo - v_slack || v > v_hi + v_slack {
        return None;
    }
    Some(carrier.point([u.clamp(lo, hi), v.clamp(v_lo, v_hi)]))
}

fn recover_rolling_chart(carrier: &Carrier<'_>, [u, v]: [f64; 2]) -> Option<[f64; 2]> {
    let [[u_lo, u_hi], [v_lo, v_hi]] = carrier.bounds()?;
    if u < u_lo - CHART_SLACK || u > u_hi + CHART_SLACK {
        return None;
    }
    let u = u.clamp(u_lo, u_hi);
    let boundary = v.clamp(v_lo, v_hi);
    let excursion = (v - boundary).abs() * carrier.scale()[1];
    if excursion > MAX_ROLLING_BOUNDARY_EXCURSION || carrier.rolling_boundary_gap(u, v)? > GAP_MM {
        return None;
    }
    Some(carrier.point([u, boundary]))
}

type LineEndpoints = [[f64; 2]; 2];

fn line_geometry([a, b]: LineEndpoints) -> Option<LinePcurve> {
    LinePcurve::try_new(
        Point2::new(a[0], a[1]),
        Point2::new(b[0] - a[0], b[1] - a[1]),
    )
    .ok()
}

fn compact_line_control(bytes: &[u8], record: &ConsolidatedRecord) -> Option<u8> {
    if (record.family(), record.class()) != (Family::B, 0x18) {
        return None;
    }
    let bytes = payload(bytes, record)?;
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let [control, scalars @ ..] = bytes.get(at..)? else {
        return None;
    };
    matches!((*control, scalars.len()), (0x1d, 0) | (0x12, 16)).then_some(*control)
}

fn restore_cylinder_lower_trim(
    trims: &mut [Trim],
    [lower, upper]: [f64; 2],
    control: impl Fn(&Trim) -> Option<u8>,
) -> Option<()> {
    let [a, b, c, d] = trims else {
        return None;
    };
    let mut ring = [a, b, c, d];
    let lower_index = ring.iter().position(|trim| control(trim) == Some(0x12))?;
    ring.rotate_left(lower_index);
    let [lower_trim, side_a, upper_trim, side_b] = ring;
    if ![&*side_a, &*side_b]
        .iter()
        .any(|trim| control(trim) == Some(0x1d))
    {
        return None;
    }
    let [u0, v0] = lower_trim.uv(0.0)?;
    let [u1, v1] = lower_trim.uv(1.0)?;
    if v0 != v1 || (v0 != 0.0 && v0 != lower) {
        return None;
    }
    for t in [0.0, 1.0] {
        if upper_trim.uv(t)?[1] != upper {
            return None;
        }
    }
    for side in [side_a, side_b] {
        let [u0, v0] = side.uv(0.0)?;
        let [u1, v1] = side.uv(1.0)?;
        if u0 != u1 || !([v0, v1] == [lower, upper] || [v1, v0] == [lower, upper]) {
            return None;
        }
    }
    lower_trim.pcurve = PcurveGeometry::Line(line_geometry([[u0, lower], [u1, lower]])?).into();
    Some(())
}

fn bounded_axis_line(
    bytes: &[u8],
    carrier: &Carrier<'_>,
) -> Option<(LineEndpoints, [f64; 2], Option<LineEndpoints>)> {
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let control = view.u8()?;
    let axis = control & 3;
    if control >= 0x20 || !matches!(axis, 1 | 2) || control & 0x1c == 0 {
        return None;
    }
    let bounds = match carrier {
        Carrier::Cylinder(_) => carrier.bounds()?,
        Carrier::Plane(plane) if matches!(control, 0x0d | 0x0e | 0x1d | 0x1e) => plane.bounds?,
        _ => return None,
    };
    let fixed_axis = usize::from(axis == 2);
    let vary_axis = 1 - fixed_axis;
    let fixed = if control & 0x10 != 0 {
        bounds[fixed_axis][0]
    } else {
        view.f64_le()?
    };
    let first = if control & 0x04 != 0 {
        bounds[vary_axis][0]
    } else {
        view.f64_le()?
    };
    let last = if control & 0x08 != 0 {
        bounds[vary_axis][1]
    } else {
        view.f64_le()?
    };
    if !view.is_empty()
        || !fixed.is_finite()
        || !first.is_finite()
        || !last.is_finite()
        || first == last
    {
        return None;
    }
    let points = if axis == 1 {
        [[fixed, first], [fixed, last]]
    } else {
        [[first, fixed], [last, fixed]]
    };
    let alt = (matches!(carrier, Carrier::Cylinder(_))
        && control == 0x11
        && bounds[0][0] < 0.0
        && bounds[0][1] > 0.0)
        .then_some([[0.0, first], [0.0, last]]);
    Some((points, [first, last], alt))
}

fn uncompressed_edge_node(bytes: &[u8]) -> Option<[AllocationReference; 4]> {
    let mut at = 0;
    let refs = [
        allocation_reference(bytes, &mut at)?,
        allocation_reference(bytes, &mut at)?,
        allocation_reference(bytes, &mut at)?,
        allocation_reference(bytes, &mut at)?,
    ];
    let terminal = *bytes.get(at)?;
    (at + 1 == bytes.len()
        && matches!(
            terminal,
            0x01 | 0x02 | 0x11 | 0x21 | 0x22 | 0x25 | 0x29 | 0x2a
        ))
    .then_some(refs)
}

fn uncompressed_line_pcurve(
    bytes: &[u8],
) -> Option<(LineEndpoints, [f64; 2], Option<LineEndpoints>)> {
    let mut at = 0;
    allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let kind = view.u16_le()?;
    match kind {
        1 | 2 => {
            let fixed = view.f64_le()?;
            let first = view.f64_le()?;
            let last = view.f64_le()?;
            if !view.is_empty()
                || !fixed.is_finite()
                || !first.is_finite()
                || !last.is_finite()
                || first == last
            {
                return None;
            }
            let points = if kind == 1 {
                [[fixed, first], [fixed, last]]
            } else {
                [[first, fixed], [last, fixed]]
            };
            Some((points, [first, last], None))
        }
        0 => {
            let u0 = view.f64_le()?;
            let v0 = view.f64_le()?;
            let du = view.f64_le()?;
            let dv = view.f64_le()?;
            let lo = view.f64_le()?;
            let hi = view.f64_le()?;
            let norm = du.hypot(dv);
            if !view.is_empty()
                || !u0.is_finite()
                || !v0.is_finite()
                || !norm.is_finite()
                || norm == 0.0
                || !lo.is_finite()
                || !hi.is_finite()
                || lo >= hi
            {
                return None;
            }
            let start = [lo.mul_add(du, u0), lo.mul_add(dv, v0)];
            let end = [hi.mul_add(du, u0), hi.mul_add(dv, v0)];
            Some(([start, end], [lo, hi], None))
        }
        _ => None,
    }
}

fn oblique_line(
    bytes: &[u8],
    bounds: [[f64; 2]; 2],
) -> Option<(LineEndpoints, [f64; 2], Option<LineEndpoints>, bool)> {
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let control = view.u8()?;
    let lo = view.f64_le()?;
    let hi = match control {
        0 | 0x40 | 0x80 => view.f64_le()?,
        0x08 | 0x48 | 0x88 if lo < 0.0 => -lo,
        _ => return None,
    };
    let origin = [view.f64_le()?, view.f64_le()?];
    let implicit_sign = |axis: usize| {
        let [min, max] = bounds[axis];
        let origin = origin[axis];
        let overlaps = |a: f64, b: f64| (origin + b).min(max) - (origin + a).max(min);
        if overlaps(lo, hi) <= CHART_SLACK && overlaps(-hi, -lo) > CHART_SLACK {
            -1.0
        } else {
            1.0
        }
    };
    let direction = match control {
        0x40 | 0x48 => [0.0, implicit_sign(1)],
        0x80 | 0x88 => [implicit_sign(0), 0.0],
        _ => [view.f64_le()?, view.f64_le()?],
    };
    let norm = direction[0].hypot(direction[1]);
    if !lo.is_finite()
        || !hi.is_finite()
        || lo >= hi
        || !norm.is_finite()
        || norm == 0.0
        || control != 0x00 && (norm - 1.0).abs() > UNIT_LINE_TOLERANCE
        || view.remaining() != 0
    {
        return None;
    }
    let range = [lo, hi];
    let ends = |sign: f64| {
        range.map(|t| {
            let t = t * sign;
            [
                t.mul_add(direction[0], origin[0]),
                t.mul_add(direction[1], origin[1]),
            ]
        })
    };
    Some((
        ends(1.0),
        range,
        matches!(control, 0x40 | 0x48 | 0x80 | 0x88).then(|| ends(-1.0)),
        matches!(control, 0x48 | 0x88),
    ))
}

fn cycle<T: Copy>(sides: &[[T; 2]], joins: impl Fn(T, T) -> bool) -> Option<Vec<bool>> {
    if let [first, second] = sides {
        return match (
            joins(first[1], second[0]) && joins(second[1], first[0]),
            joins(first[1], second[1]) && joins(second[0], first[0]),
        ) {
            (true, false) => Some(vec![true, true]),
            (false, true) => Some(vec![true, false]),
            _ => None,
        };
    }
    let mut solution = None;
    for first in [true, false] {
        let mut senses = vec![first];
        let mut end = sides.first()?[usize::from(first)];
        for [a, b] in sides.iter().copied().skip(1) {
            let forward = match (joins(end, a), joins(end, b)) {
                (true, false) => true,
                (false, true) => false,
                _ => break,
            };
            senses.push(forward);
            end = if forward { b } else { a };
        }
        if senses.len() == sides.len()
            && joins(end, sides[0][usize::from(!first)])
            && solution.replace(senses).is_some()
        {
            return None;
        }
    }
    solution
}

/// The outer loop of a face, against which its holes are tested.
struct Outline {
    vertices: BTreeSet<usize>,
    /// The sampled loop, absent when a side has no point at a station.
    polygon: Option<Vec<[f64; 2]>>,
}

impl Outline {
    fn new(sides: &[Use]) -> Self {
        Self {
            vertices: sides
                .iter()
                .flat_map(|side| side.vertices.map(|v| v.0))
                .collect(),
            polygon: polygon(sides),
        }
    }

    fn contains(&self, inner: &[Use]) -> Option<bool> {
        if inner
            .iter()
            .flat_map(|side| side.vertices)
            .any(|(vertex, _)| self.vertices.contains(&vertex))
        {
            return Some(false);
        }
        let outer = self.polygon.as_ref()?;
        let inner = polygon(inner)?;
        let (low, high) = inner
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), [_, v]| {
                (low.min(*v), high.max(*v))
            });
        // A segment above or below each hole point crosses no ray.
        let crossed = outer
            .iter()
            .zip(outer.iter().cycle().skip(1))
            .filter(|([_, b], [_, d])| b.max(*d) > low && b.min(*d) <= high)
            .collect::<Vec<_>>();
        Some(inner.into_iter().all(|[u, v]| {
            crossed.iter().fold(false, |inside, (&[a, b], &[c, d])| {
                inside ^ ((b > v) != (d > v) && u < (c - a).mul_add((v - b) / (d - b), a))
            })
        }))
    }
}

fn polygon(sides: &[Use]) -> Option<Vec<[f64; 2]>> {
    let mut points = Vec::new();
    for side in sides {
        let [lo, hi] = side.curve.full_knot_endpoints().endpoints();
        for i in 0..TRIM_STEPS {
            let fraction =
                f64::from(if side.forward { i } else { TRIM_STEPS - i }) / f64::from(TRIM_STEPS);
            let t = (hi - lo).mul_add(fraction, lo);
            let p = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &side.pcurve, t)
                .ok()?
                .get();
            points.push([p.u, p.v]);
        }
    }
    Some(points)
}

pub(super) fn holes_are_contained(patch: &Patch) -> Option<bool> {
    let Some(&outer_end) = patch.inner_starts.first() else {
        return Some(true);
    };
    let outline = Outline::new(&patch.sides[..outer_end]);
    let ends = patch
        .inner_starts
        .iter()
        .copied()
        .skip(1)
        .chain([patch.sides.len()]);
    for (&start, end) in patch.inner_starts.iter().zip(ends) {
        if !outline.contains(&patch.sides[start..end])? {
            return Some(false);
        }
    }
    Some(true)
}

fn two_edge_joints(
    trims: &[Trim],
    topological: &[bool],
    known: [Option<[f64; 2]>; 2],
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> Option<Vec<[f64; 2]>> {
    let [a, b] = trims else { return None };
    let stations = [
        [
            a.stations[usize::from(topological[0])],
            b.stations[usize::from(!topological[1])],
        ],
        [
            b.stations[usize::from(topological[1])],
            a.stations[usize::from(!topological[0])],
        ],
    ];
    if let [Some(a), Some(b)] = known {
        return Some(vec![a, b]);
    }
    if known.iter().all(Option::is_none) && stations.iter().flatten().all(Option::is_none) {
        return None;
    }
    let anchor_a = known[0].or_else(|| joint_recovery::anchored([a, b], stations[0]));
    let anchor_b = known[1].or_else(|| joint_recovery::anchored([b, a], stations[1]));
    let mut solution = None;
    for first in [false, true] {
        for second in [false, true] {
            let ai = usize::from(first);
            let bi = usize::from(second);
            let end_a = anchor_a.unwrap_or([
                stations[0][0].unwrap_or(a.range[ai]),
                stations[0][1].unwrap_or(b.range[1 - bi]),
            ]);
            let end_b = anchor_b.unwrap_or([
                stations[1][0].unwrap_or(b.range[bi]),
                stations[1][1].unwrap_or(a.range[1 - ai]),
            ]);
            let a_delta = end_a[0] - end_b[1];
            let b_delta = end_b[0] - end_a[1];
            if a_delta == 0.0
                || b_delta == 0.0
                || (a_delta > 0.0) != first
                || (b_delta > 0.0) != second
            {
                continue;
            }
            let near = |x, y| {
                world(x)
                    .zip(world(y))
                    .is_some_and(|(x, y)| x.distance(y) <= TWO_EDGE_RING_JOIN_MM)
            };
            if near(a.uv(end_a[0])?, b.uv(end_a[1])?)
                && near(b.uv(end_b[0])?, a.uv(end_b[1])?)
                && solution.replace(vec![end_a, end_b]).is_some()
            {
                return None;
            }
        }
    }
    solution
}

fn line_at(ends: [[f64; 2]; 2], range: [f64; 2], uv: [f64; 2]) -> Option<f64> {
    let [a, b] = ends;
    let d = delta(a, b);
    let length = d[0].hypot(d[1]);
    if length <= 0.0 || !length.is_finite() {
        return None;
    }
    let unit = d.map(|x| x / length);
    let offset = delta(a, uv);
    let t = offset[0].mul_add(unit[0], offset[1] * unit[1]);
    if det(offset, unit).abs() > UV_JOIN || t < -UV_JOIN || t > length + UV_JOIN {
        return None;
    }
    Some(interval_parameter(range, t.clamp(0.0, length) / length))
}

fn delta(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [b[0] - a[0], b[1] - a[1]]
}

fn det(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0].mul_add(b[1], -a[1] * b[0])
}

fn join_at_station(
    sides: [&Trim; 2],
    ends: [[[f64; 2]; 2]; 2],
    stations: [Option<f64>; 2],
) -> Option<[f64; 2]> {
    let locate = |i: usize, uv| {
        if matches!(*sides[i].pcurve, PcurveGeometry::Line(_)) {
            return line_at(ends[i], sides[i].range, uv);
        }
        let [a, b] = ends[i].map(|end| {
            let [u, v] = delta(uv, end);
            u.hypot(v) <= UV_JOIN
        });
        match (a, b) {
            (true, false) => Some(sides[i].range[0]),
            (false, true) => Some(sides[i].range[1]),
            _ => None,
        }
    };
    match stations {
        [Some(a), Some(b)] => {
            let [u, v] = delta(sides[0].uv(a)?, sides[1].uv(b)?);
            (u.hypot(v) <= UV_JOIN).then_some([a, b])
        }
        [Some(a), None] => Some([a, locate(1, sides[0].uv(a)?)?]),
        [None, Some(b)] => Some([locate(0, sides[1].uv(b)?)?, b]),
        _ => None,
    }
}

fn join(first: &Trim, second: &Trim, a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let a_line = matches!(*first.pcurve, PcurveGeometry::Line(_));
    let b_line = matches!(*second.pcurve, PcurveGeometry::Line(_));
    let mut candidates = Vec::new();
    if a_line && b_line {
        let da = delta(a[0], a[1]);
        let db = delta(b[0], b[1]);
        let denominator = det(da, db);
        if denominator.abs() > PARALLEL_SINE * da[0].hypot(da[1]) * db[0].hypot(db[1]) {
            let t = det(delta(a[0], b[0]), db) / denominator;
            let p = [t.mul_add(da[0], a[0][0]), t.mul_add(da[1], a[0][1])];
            return Some([line_at(a, first.range, p)?, line_at(b, second.range, p)?]);
        }
    }
    if a_line && !b_line {
        for (point, t) in b.into_iter().zip(second.range) {
            if let Some(s) = line_at(a, first.range, point) {
                candidates.push([s, t]);
            }
        }
    } else if b_line && !a_line {
        for (point, s) in a.into_iter().zip(first.range) {
            if let Some(t) = line_at(b, second.range, point) {
                candidates.push([s, t]);
            }
        }
    } else {
        for (p, s) in a.into_iter().zip(first.range) {
            for (q, t) in b.into_iter().zip(second.range) {
                if (p[0] - q[0]).hypot(p[1] - q[1]) <= UV_JOIN {
                    candidates.push([s, t]);
                }
            }
        }
    }
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    if !candidates.is_empty() {
        return None;
    }
    match (a_line, b_line) {
        (true, false) => line_spline_join(a, first.range, second),
        (false, true) => line_spline_join(b, second.range, first).map(|[a, b]| [b, a]),
        _ => None,
    }
}

fn line_spline_join(line: [[f64; 2]; 2], range: [f64; 2], spline: &Trim) -> Option<[f64; 2]> {
    let direction = delta(line[0], line[1]);
    let distance = |t| Some(det(delta(line[0], spline.uv(t)?), direction));
    let mut candidate = None;
    let mut left = spline.range[0];
    let mut sign = distance(left)?;
    for step in 1..=TRIM_STEPS {
        let right = spline.sample(step, true);
        let end = distance(right)?;
        if sign.is_sign_negative() != end.is_sign_negative() {
            let [mut lo, mut hi] = [left, right];
            for _ in 0..ROOT_STEPS {
                let mid = lo.midpoint(hi);
                if distance(mid)?.is_sign_negative() == sign.is_sign_negative() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let t = lo.midpoint(hi);
            if let Some(s) = line_at(line, range, spline.uv(t)?) {
                if candidate.replace([s, t]).is_some() {
                    return None;
                }
            }
        }
        left = right;
        sign = end;
    }
    candidate
}

fn pole_join(
    carrier: &Carrier<'_>,
    ends: [[[f64; 2]; 2]; 2],
    sides: [&Trim; 2],
) -> Option<[f64; 2]> {
    let Carrier::Sphere(sphere) = carrier else {
        return None;
    };
    let radius = sphere.construction_radius.get();
    let at = |i: usize, v: f64| {
        let [a, b] = ends[i].map(|p| (p[1] - v).abs() <= UV_JOIN);
        match (a, b) {
            (true, false) => Some(sides[i].range[0]),
            (false, true) => Some(sides[i].range[1]),
            _ => None,
        }
    };
    let pole = radius * std::f64::consts::FRAC_PI_2;
    let at_pole = |v| Some([at(0, v)?, at(1, v)?]);
    match (at_pole(pole), at_pole(-pole)) {
        (Some(join), None) | (None, Some(join)) => Some(join),
        _ => None,
    }
}

fn extend_sphere_circles(trims: &mut [Trim], [lo, hi]: [f64; 2]) -> Option<()> {
    let meridians = trims
        .iter()
        .map(|trim| {
            if !matches!(*trim.pcurve, PcurveGeometry::Line(_)) {
                return None;
            }
            let [a, b] = [trim.uv(trim.range[0])?, trim.uv(trim.range[1])?];
            ((a[0] - b[0]).abs() <= UV_JOIN && a[0] >= lo && a[0] <= hi).then_some(a[0])
        })
        .collect::<Vec<_>>();
    let count = trims.len();
    for (i, trim) in trims.iter_mut().enumerate() {
        let Some(circle) = trim.sphere_circle else {
            continue;
        };
        let mut range = trim.range;
        for u in [
            meridians[(i + count - 1) % count],
            meridians[(i + 1) % count],
        ]
        .into_iter()
        .flatten()
        {
            range = [range[0].min(u), range[1].max(u)];
        }
        if range != trim.range {
            trim.pcurve = circle.fit(range)?.into();
            trim.range = range;
        }
    }
    Some(())
}

fn repeated_implicit_line(trims: &[Trim]) -> bool {
    trims.iter().any(|trim| {
        trim.alternate_line.is_some()
            && trims
                .iter()
                .filter(|other| other.source == trim.source)
                .nth(1)
                .is_some()
    })
}

fn fit(
    ir: &CadIr,
    carrier: &Carrier<'_>,
    face: usize,
    member: Member,
    trims: &[Trim],
    context: &RingFit<'_>,
) -> Option<Patch> {
    let try_fit = |trims: &[Trim], recover| {
        fit_with_alternate_lines(ir, carrier, face, member, trims, context, recover)
    };
    let mut bounded = trims.to_vec();
    if bound_collinear_joints(&mut bounded) {
        if let Some(patch) = try_fit(&bounded, false) {
            return Some(patch);
        }
    }
    let cropped = carrier.has_cropped_rolling_result();
    if !cropped {
        if let Some(patch) = try_fit(trims, false) {
            return Some(patch);
        }
    }
    let mut mapped = trims.to_vec();
    let mut changed = false;
    for trim in &mut mapped {
        if cropped
            || !matches!(*trim.pcurve, PcurveGeometry::Line(_))
            || trims
                .iter()
                .filter(|other| other.source == trim.source)
                .nth(1)
                .is_some()
        {
            changed |= apply_mapped_range(trim);
        }
    }
    if changed {
        if let Some(patch) = try_fit(&mapped, false).or_else(|| try_fit(&mapped, true)) {
            return Some(patch);
        }
    }
    if cropped {
        try_fit(trims, false).or_else(|| try_fit(trims, true))
    } else {
        try_fit(trims, true)
    }
}

fn bound_collinear_joints(trims: &mut [Trim]) -> bool {
    let mut changed = false;
    for i in 0..trims.len() {
        let j = (i + 1) % trims.len();
        let sides = [&trims[i], &trims[j]];
        if !sides
            .iter()
            .all(|side| matches!(*side.pcurve, PcurveGeometry::Line(_)))
        {
            continue;
        }
        let Some(vertex) = sides[0]
            .vertices
            .iter()
            .find(|vertex| sides[1].vertices.contains(vertex))
        else {
            continue;
        };
        if sides.iter().all(|side| {
            side.vertices
                .iter()
                .zip(side.stations)
                .any(|(id, station)| id == vertex && station.is_some())
        }) {
            continue;
        }
        let mapped_ends = sides.map(|side| {
            let range = side.mapped_range?;
            Some([side.uv(range[0])?, side.uv(range[1])?])
        });
        let [Some(a), Some(b)] = mapped_ends else {
            continue;
        };
        let da = delta(a[0], a[1]);
        let db = delta(b[0], b[1]);
        if det(da, db).abs() > PARALLEL_SINE * da[0].hypot(da[1]) * db[0].hypot(db[1]) {
            continue;
        }
        let shared_ends = a
            .into_iter()
            .flat_map(|p| b.map(|q| delta(p, q)))
            .filter(|d| d[0].hypot(d[1]) <= UV_JOIN)
            .count();
        if shared_ends == 1 {
            changed |= apply_mapped_range(&mut trims[i]);
            changed |= apply_mapped_range(&mut trims[j]);
        }
    }
    changed
}

fn apply_mapped_range(trim: &mut Trim) -> bool {
    let Some(range) = trim.mapped_range.filter(|range| *range != trim.range) else {
        return false;
    };
    trim.range = range;
    trim.stations = trim
        .stations
        .map(|t| t.filter(|t| (range[0]..=range[1]).contains(t)));
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransverseRecovery {
    None,
    Clamp,
    Extend,
}

/// What the fits of one ring on one carrier share.
struct RingFit<'a> {
    vertices: Option<&'a BTreeMap<usize, Point3>>,
    shared_surface: Option<&'a SolvedSurfaceGeometry>,
    transverse_recovery: TransverseRecovery,
    bounds: Option<RingBounds>,
    /// The carrier points that the fits read, by their trim parameters.
    sites: RefCell<HashMap<[u64; 2], Option<Point3>>>,
}

// resource-cap: MAX_RING_SITES = N
const MAX_RING_SITES: usize = 32_768;

impl RingFit<'_> {
    fn site(&self, uv: [f64; 2], evaluate: impl Fn() -> Option<Point3>) -> Option<Point3> {
        let key = uv.map(f64::to_bits);
        if let Some(&site) = self.sites.borrow().get(&key) {
            return site;
        }
        let site = evaluate();
        let mut sites = self.sites.borrow_mut();
        if sites.len() < MAX_RING_SITES {
            sites.insert(key, site);
        }
        site
    }
}

fn fit_with_alternate_lines(
    ir: &CadIr,
    carrier: &Carrier<'_>,
    face: usize,
    member: Member,
    trims: &[Trim],
    context: &RingFit<'_>,
    recover: bool,
) -> Option<Patch> {
    // resource-cap: MAX_ALTERNATE_LINES = 4
    const MAX_ALTERNATE_LINES: usize = 4;
    if !carrier.has_cropped_rolling_result() && !repeated_implicit_line(trims) {
        return fit_with_independent_lines(ir, carrier, face, member, trims, context, recover);
    }
    let checked = |trims| {
        fit_ring(ir, carrier, face, member, trims, context, recover)
            .filter(|patch| contains_model_vertices(context.bounds, &patch.sides))
    };

    if let Some(patch) = checked(trims.to_vec()) {
        return Some(patch);
    }
    let choices = trims
        .iter()
        .filter(|trim| trim.alternate_line.is_some())
        .map(|trim| trim.source)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if choices.len() > MAX_ALTERNATE_LINES {
        return None;
    }
    let mut solution = None;
    'candidate: for mask in 1..(1usize << choices.len()) {
        let mut ring = trims.to_vec();
        for (lane, source) in choices.iter().enumerate() {
            if mask & (1 << lane) != 0 {
                for trim in ring.iter_mut().filter(|trim| trim.source == *source) {
                    let Some(line) = trim.alternate_line else {
                        continue 'candidate;
                    };
                    trim.pcurve = PcurveGeometry::Line(line).into();
                }
            }
        }

        if let Some(patch) = checked(ring) {
            if let Some(prior) = &solution {
                if !same_patch_boundary(prior, &patch) {
                    return None;
                }
            } else {
                solution = Some(patch);
            }
        }
    }
    solution
}

fn fit_with_independent_lines(
    ir: &CadIr,
    carrier: &Carrier<'_>,
    face: usize,
    member: Member,
    trims: &[Trim],
    context: &RingFit<'_>,
    recover: bool,
) -> Option<Patch> {
    // resource-cap: MAX_ALTERNATE_LINES = 4
    const MAX_ALTERNATE_LINES: usize = 4;
    let mut trims = Cow::Borrowed(trims);
    if let (Carrier::Plane(_), Some(vertices)) = (carrier, context.vertices) {
        if let Some(SolvedSurfaceGeometry::Plane(plane)) = carrier.solved([[0.0; 2]; 2], false) {
            for trim in trims.to_mut() {
                shell_edges::select_line(trim, plane, vertices);
            }
        }
    }
    if let Some(patch) = fit_ring(ir, carrier, face, member, trims.to_vec(), context, recover) {
        return Some(patch);
    }
    let choices = trims
        .iter()
        .enumerate()
        .filter(|(_, trim)| !trim.symmetric_line)
        .filter_map(|(i, trim)| Some((i, trim.alternate_line?)))
        .collect::<Vec<_>>();
    if choices.len() > MAX_ALTERNATE_LINES {
        return None;
    }
    let mut solution = None;
    for mask in 1..(1usize << choices.len()) {
        let mut ring = trims.to_vec();
        for (lane, (i, line)) in choices.iter().enumerate() {
            if mask & (1 << lane) != 0 {
                ring[*i].pcurve = PcurveGeometry::Line(*line).into();
            }
        }
        if let Some(patch) = fit_ring(ir, carrier, face, member, ring, context, recover) {
            if let Some(prior) = &solution {
                if !same_patch_boundary(prior, &patch) {
                    return None;
                }
            } else {
                solution = Some(patch);
            }
        }
    }
    solution
}

fn same_patch_boundary(first: &Patch, second: &Patch) -> bool {
    first.sides.len() == second.sides.len()
        && first.inner_starts == second.inner_starts
        && first.sides.iter().all(|a| {
            let Some(b) = second.sides.iter().find(|b| b.edge == a.edge) else {
                return false;
            };
            let same = a.vertices[0].0 == b.vertices[0].0 && a.vertices[1].0 == b.vertices[1].0;
            let reversed = a.vertices[0].0 == b.vertices[1].0 && a.vertices[1].0 == b.vertices[0].0;
            if same == reversed || (a.forward == b.forward) != same {
                return false;
            }
            if !a.vertices.iter().all(|(id, point)| {
                b.vertices
                    .iter()
                    .any(|(other, p)| id == other && point.distance(*p) <= GAP_MM)
            }) {
                return false;
            }
            let gauges = [&a.curve, &b.curve].map(CurveGauge::new);
            (0..=TRIM_STEPS).all(|step| {
                let fraction = f64::from(step) / f64::from(TRIM_STEPS);
                let at = interval_parameter(a.curve.full_knot_endpoints().endpoints(), fraction);
                let other = interval_parameter(
                    b.curve.full_knot_endpoints().endpoints(),
                    if same { fraction } else { 1.0 - fraction },
                );
                gauges[0].meets(at, &gauges[1], other, GAP_MM)
            })
        })
}

fn joint_matches_station(
    trim: &Trim,
    endpoint: usize,
    parameter: f64,
    world: impl Fn([f64; 2]) -> Option<Point3>,
) -> bool {
    let Some(anchor) = trim.stations[endpoint]
        .and_then(|t| trim.uv(t))
        .and_then(&world)
    else {
        return true;
    };
    trim.uv(parameter)
        .and_then(world)
        .is_some_and(|point| point.distance(anchor) <= GAP_MM)
}

fn fit_ring(
    _ir: &CadIr,
    carrier: &Carrier<'_>,
    face: usize,
    member: Member,
    mut trims: Vec<Trim>,
    context: &RingFit<'_>,
    recover: bool,
) -> Option<Patch> {
    let [lo, hi] = carrier.bounds()?[0];
    let chart = |[u, v]: [f64; 2]| {
        if context.transverse_recovery == TransverseRecovery::Extend {
            if u < lo - CHART_SLACK || u > hi + CHART_SLACK {
                return None;
            }
            let [u, v] = carrier.point([u.clamp(lo, hi), v]);
            carrier.evaluate_rolling_extension(u, v)?;
            return Some([u, v]);
        }
        let uv = [u, v];
        clamp_chart(carrier, uv).or_else(|| {
            (context.transverse_recovery == TransverseRecovery::Clamp)
                .then(|| recover_rolling_chart(carrier, uv))?
        })
    };
    let native_point = |[u, v]: [f64; 2]| {
        if context.transverse_recovery == TransverseRecovery::Extend {
            carrier.evaluate_rolling_extension(u, v)
        } else {
            carrier.evaluate([u, v])
        }
    };
    let site = |uv: [f64; 2]| context.site(uv, || native_point(chart(uv)?));
    let identities = trims.iter().map(|trim| trim.vertices).collect::<Vec<_>>();
    let topological = cycle(&identities, |a, b| a == b)?;
    let unique_vertices = identities
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    let unique_edges = trims.iter().map(|trim| trim.edge).collect::<BTreeSet<_>>();
    if unique_vertices.len() != trims.len() || unique_edges.len() != trims.len() {
        return None;
    }
    if matches!(carrier, Carrier::Sphere(_)) {
        extend_sphere_circles(&mut trims, [lo, hi])?;
    }
    let ends = trims
        .iter()
        .map(|trim| Some([trim.uv(trim.range[0])?, trim.uv(trim.range[1])?]))
        .collect::<Option<Vec<_>>>()?;
    let witnessed = |i: usize, j: usize| {
        let vertex = trims[i].vertices[usize::from(topological[i])];
        let &point = context.vertices?.get(&vertex)?;
        joint_recovery::known_vertex([&trims[i], &trims[j]], point, site, recover).or_else(|| {
            if !matches!(carrier, Carrier::Plane(_)) {
                return None;
            }
            joint_recovery::planar_station_join(
                [&trims[i], &trims[j]],
                [usize::from(topological[i]), usize::from(!topological[j])],
                point,
                site,
            )
        })
    };
    let mut spline_endpoint_shift_mm = 0.0_f64;
    let mut paired_vertices = BTreeSet::new();
    let mut tensor_station_vertices = BTreeSet::new();
    let mut extended_join_used = false;
    let joints = if trims.len() == 2 {
        two_edge_joints(
            &trims,
            &topological,
            [witnessed(0, 1), witnessed(1, 0)],
            site,
        )?
    } else {
        (0..trims.len())
            .map(|i| {
                let j = (i + 1) % trims.len();
                let stations = [
                    trims[i].stations[usize::from(topological[i])],
                    trims[j].stations[usize::from(!topological[j])],
                ];
                let candidate = witnessed(i, j)
                    .or_else(|| {
                        let pair = joint_recovery::primary_spline_join(
                            [&trims[i], &trims[j]],
                            [usize::from(topological[i]), usize::from(!topological[j])],
                            site,
                        );
                        if let Some(pair) = pair {
                            if [
                                (&trims[i], usize::from(topological[i])),
                                (&trims[j], usize::from(!topological[j])),
                            ]
                            .iter()
                            .any(|(trim, endpoint)| {
                                trim.primary_stations[*endpoint].is_none()
                                    && trim.stations[*endpoint].is_some()
                            }) {
                                let first = site(trims[i].uv(pair[0])?)?;
                                let second = site(trims[j].uv(pair[1])?)?;
                                spline_endpoint_shift_mm =
                                    spline_endpoint_shift_mm.max(first.distance(second));
                            }
                            paired_vertices.insert(trims[i].vertices[usize::from(topological[i])]);
                        }
                        pair
                    })
                    .or_else(|| {
                        join_at_station([&trims[i], &trims[j]], [ends[i], ends[j]], stations)
                    })
                    .or_else(|| {
                        if !matches!(
                            carrier,
                            Carrier::Tensor(..)
                                | Carrier::CachedTensor(..)
                                | Carrier::OffsetTensor(..)
                        ) {
                            return None;
                        }
                        let pair = joint_recovery::tensor_station_join(
                            [&trims[i], &trims[j]],
                            stations,
                            site,
                        );
                        if pair.is_some() {
                            let vertex = trims[i].vertices[usize::from(topological[i])];
                            paired_vertices.insert(vertex);
                            tensor_station_vertices.insert(vertex);
                        }
                        pair
                    })
                    .or_else(|| {
                        if !matches!(carrier, Carrier::OffsetTensor(..)) {
                            return None;
                        }
                        let sides = [&trims[i], &trims[j]];
                        if !sides.iter().zip(stations).all(|(side, station)| {
                            side.mapped_range.is_some_and(|range| {
                                station.is_some_and(|t| (range[0]..=range[1]).contains(&t))
                            })
                        }) {
                            return None;
                        }
                        joint_recovery::world_join(sides, stations, site)
                    })
                    .or_else(|| join(&trims[i], &trims[j], ends[i], ends[j]))
                    .or_else(|| pole_join(carrier, [ends[i], ends[j]], [&trims[i], &trims[j]]))
                    .or_else(|| joint_recovery::anchored([&trims[i], &trims[j]], stations))
                    .or_else(|| joint_recovery::crossing([&trims[i], &trims[j]], stations))
                    .or_else(|| {
                        if carrier.has_cropped_rolling_result() {
                            joint_recovery::bounded_world_join(
                                [&trims[i], &trims[j]],
                                stations,
                                site,
                            )
                        } else {
                            joint_recovery::world_join([&trims[i], &trims[j]], stations, site)
                        }
                    })
                    .or_else(|| {
                        let pair = joint_recovery::extended_join(
                            [&trims[i], &trims[j]],
                            [ends[i], ends[j]],
                            stations,
                            site,
                        )?;
                        extended_join_used = true;
                        Some(pair)
                    })
                    .or_else(|| {
                        if !recover {
                            return None;
                        }
                        joint_recovery::extended_splines([&trims[i], &trims[j]], stations, site)
                    })
                    .or_else(|| {
                        if !matches!(
                            carrier,
                            Carrier::RollingBall(..) | Carrier::OwnedRollingBall { .. }
                        ) {
                            return None;
                        }
                        joint_recovery::mapped_endpoint_join(
                            [&trims[i], &trims[j]],
                            [usize::from(topological[i]), usize::from(!topological[j])],
                            site,
                        )
                    });
                candidate
            })
            .collect::<Option<Vec<_>>>()?
    };
    let mut spherical_station_shift_mm = 0.0_f64;
    if matches!(carrier, Carrier::Sphere(_)) || repeated_implicit_line(&trims) {
        for (index, trim) in trims.iter().enumerate() {
            let reflected = trim
                .sphere_circle
                .is_some_and(|circle| circle.equator_reflected);
            let repeated_line = (trim.symmetric_line || matches!(carrier, Carrier::Cylinder(_)))
                && trim.alternate_line.is_some()
                && trims
                    .iter()
                    .filter(|other| other.source == trim.source)
                    .nth(1)
                    .is_some();
            if !reflected && !repeated_line {
                continue;
            }
            let entry = joints[(index + joints.len() - 1) % joints.len()][1];
            let exit = joints[index][0];
            for (endpoint, parameter) in if topological[index] {
                [(0, entry), (1, exit)]
            } else {
                [(1, entry), (0, exit)]
            } {
                if !joint_matches_station(trim, endpoint, parameter, site) {
                    // A range-derived endpoint need not be the split vertex on
                    // a reflected circle. Require an independently established
                    // native vertex; an explicit primary station still governs.
                    if !reflected || trim.primary_stations[endpoint].is_some() {
                        return None;
                    }
                    let anchor = *context.vertices?.get(&trim.vertices[endpoint])?;
                    let point = site(trim.uv(parameter)?)?;
                    if point.distance(anchor) > GAP_MM {
                        return None;
                    }
                    let station = site(trim.uv(trim.stations[endpoint]?)?)?;
                    spherical_station_shift_mm =
                        spherical_station_shift_mm.max(point.distance(station));
                }
            }
        }
    }
    // An omitted cylinder coordinate can denote either a bound or the native
    // zero origin. Do not admit a candidate merely because unbounded lines
    // intersect: its joins must remain on the retained finite line intervals.
    if matches!(carrier, Carrier::Cylinder(_))
        && trims.iter().any(|trim| trim.bound_origin_alternative)
    {
        let SolvedSurfaceGeometry::Cylinder(cylinder) = carrier.solved([[0.0; 2]; 2], false)?
        else {
            return None;
        };
        for (index, trim) in trims.iter().enumerate() {
            if !matches!(*trim.pcurve, PcurveGeometry::Line(_)) {
                continue;
            }
            let entry = joints[(index + joints.len() - 1) % joints.len()][1];
            let exit = joints[index][0];
            for t in [entry, exit] {
                let bounded = t.clamp(trim.range[0], trim.range[1]);
                let [du, dv] = delta(carrier.point(trim.uv(t)?), carrier.point(trim.uv(bounded)?));
                // Use unwrapped arc length so an extra turn cannot hide a gap.
                if (du * cylinder.radius().get()).hypot(dv) > GAP_MM {
                    return None;
                }
            }
        }
    }
    let mut chart_order = Vec::new();
    for (index, trim) in trims.iter_mut().enumerate() {
        let entry = joints[(index + joints.len() - 1) % joints.len()][1];
        let exit = joints[index][0];
        if entry == exit {
            return None;
        }
        chart_order.push(entry < exit);
        trim.range = [entry.min(exit), entry.max(exit)];
    }
    let mut points = Vec::new();
    let mut u_min = f64::INFINITY;
    let mut u_max = f64::NEG_INFINITY;
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    let mut rolling_extension_mm = 0.0_f64;
    for (trim, &forward) in trims.iter().zip(&chart_order) {
        for step in 0..=TRIM_STEPS {
            let [u, v] = chart(trim.uv(trim.sample(step, forward))?)?;
            if context.transverse_recovery == TransverseRecovery::Extend {
                rolling_extension_mm =
                    rolling_extension_mm.max(carrier.rolling_boundary_gap(u, v)?);
            }
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
            points.push([u, v]);
        }
    }
    let center = points[0];
    let area = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| {
            (a[0] - center[0]) * (b[1] - center[1]) - (a[1] - center[1]) * (b[0] - center[0])
        })
        .sum::<f64>();
    if area.abs() <= UV_AREA || !area.is_finite() || u_min >= u_max {
        return None;
    }
    let [[u_lo, u_hi], [v_lo, v_hi]] = carrier.bounds()?;
    let [chart_start, chart_end] = [carrier.point([u_lo, v_lo]), carrier.point([u_hi, v_hi])];
    let mut limits = std::array::from_fn(|axis| {
        let [lo, hi] = [[u_min, u_max], [v_min, v_max]][axis];
        [
            (lo - CHART_SLACK).max(chart_start[axis].min(chart_end[axis])),
            (hi + CHART_SLACK).min(chart_start[axis].max(chart_end[axis])),
        ]
    });
    if context.transverse_recovery == TransverseRecovery::Extend {
        if v_min >= 0.0 && v_max <= 1.0 {
            return None;
        }
        limits[1] = [v_min - CHART_SLACK, v_max + CHART_SLACK];
    }
    let solved = match context.shared_surface {
        Some(surface) => surface.clone(),
        None if context.transverse_recovery == TransverseRecovery::Extend => {
            carrier.solve_rolling_extension(limits)?
        }
        None => carrier.solved(limits, recover)?,
    };

    let forward = member.forward != carrier.reversed();
    let flip = (area > 0.0) != forward;
    let mut sides = Vec::new();
    for (index, trim) in trims.iter().enumerate() {
        let evaluate = |t| {
            let [u, v] = chart(trim.uv(t)?)?;
            let p =
                eval::decode::surface_point_solved(EvaluationAdmission::Standard, &solved, u, v)
                    .ok()?
                    .get();
            Some([p.x, p.y, p.z])
        };
        let curve_within_gap = |curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve| {
            let gauge = CurveGauge::new(curve);
            (0..=TRIM_STEPS).all(|step| {
                let t = trim.sample(step, true);
                trim.uv(t)
                    .and_then(site)
                    .is_some_and(|point| gauge.within(t, point, GAP_MM))
            })
        };
        let curve = [GAP_MM / 4.0, GAP_MM / 16.0, GAP_MM / 2.0]
            .into_iter()
            .filter_map(|tol| fit_edge_with_error(trim.range, evaluate, tol))
            .chain(std::iter::once_with(|| fit_lifted_edge(trim.range, evaluate)).flatten())
            .find(|curve| curve_within_gap(curve))?;
        let vertices = if topological[index] == chart_order[index] {
            trim.vertices
        } else {
            [trim.vertices[1], trim.vertices[0]]
        };
        let pcurve = match &*trim.pcurve {
            PcurveGeometry::Line(_) => line_pcurve(
                trim.range,
                [
                    chart(trim.uv(trim.range[0])?)?,
                    chart(trim.uv(trim.range[1])?)?,
                ],
            )?,
            PcurveGeometry::Nurbs { nurbs } => {
                let mut nurbs = nurbs.clone();
                nurbs
                    .try_map_control_points_in_place(|point| {
                        let p = point.get();
                        let [u, v] = carrier.point([p.u, p.v]);
                        FinitePoint2::new(Point2::new(u, v)).ok_or(())
                    })
                    .ok()?;
                let endpoints = [*nurbs.knots().first()?, *nurbs.knots().last()?];
                let basis = PcurveGeometry::Nurbs { nurbs };
                if trim.range == endpoints {
                    basis
                } else {
                    PcurveGeometry::Trimmed(
                        TrimmedPcurve::try_new(trim.range, true, Box::new(basis)).ok()?,
                    )
                }
            }
            _ => return None,
        };
        let mut side = Use {
            edge: trim.edge,
            vertices: [
                (vertices[0], curve_point(&curve, trim.range[0])?),
                (vertices[1], curve_point(&curve, trim.range[1])?),
            ],
            curve,
            pcurve,
            forward: chart_order[index] != flip,
            inferred_accuracy: trim.inferred_accuracy.filter(|_| {
                trim.mapped_range.is_some_and(|[lo, hi]| {
                    trim.range[0] >= lo - CHART_SLACK && trim.range[1] <= hi + CHART_SLACK
                })
            }),
            lift_error_mm: 0.0,
        };
        if let SolvedSurfaceGeometry::Nurbs(spline) = &solved {
            let tolerance = side
                .inferred_accuracy
                .map_or(GAP_MM, |accuracy| accuracy.bound_mm + GAP_MM);
            let adjusted = (0..=TRIM_STEPS).any(|step| {
                let t = trim.sample(step, true);
                let Some(uv) = trim.uv(t) else {
                    return false;
                };
                if context.transverse_recovery == TransverseRecovery::Clamp
                    && (uv[1] < v_lo || uv[1] > v_hi)
                {
                    return true;
                }
                // Between the ends of a span, V is not in proportion to the angle.
                if matches!(carrier, Carrier::Revolution { .. })
                    && trim
                        .uv(trim.range[0])
                        .is_some_and(|start| start[1] != uv[1])
                {
                    return true;
                }
                if !matches!(*trim.pcurve, PcurveGeometry::Nurbs { .. })
                    || chart(uv) == Some(carrier.point(uv))
                {
                    return false;
                }
                let [u, v] = carrier.point(uv);
                let point =
                    eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, spline, u, v);
                match (point, curve_point(&side.curve, t)) {
                    (Ok(point), Some(edge)) => point.get().distance(edge) > tolerance,
                    _ => true,
                }
            });
            if adjusted {
                side.pcurve = edge_alignment::project_spline(&side, spline, |fraction| {
                    let t = interval_parameter(trim.range, fraction);
                    let [u, v] = chart(trim.uv(t)?)?;
                    Some(Point2::new(u, v))
                })?;
            }
        }
        sides.push(side);
    }
    for vertex in paired_vertices {
        let points = sides
            .iter()
            .flat_map(|side| &side.vertices)
            .filter(|(id, _)| *id == vertex)
            .map(|(_, point)| *point)
            .collect::<Vec<_>>();
        let [first, second] = points.as_slice() else {
            return None;
        };
        let midpoint = Point3::new(
            first.x.midpoint(second.x),
            first.y.midpoint(second.y),
            first.z.midpoint(second.z),
        );
        if first.distance(midpoint) > GAP_MM || second.distance(midpoint) > GAP_MM {
            return None;
        }
        for side in &mut sides {
            for (id, point) in &mut side.vertices {
                if *id == vertex {
                    *point = midpoint;
                }
            }
        }
    }
    if flip {
        sides.reverse();
    }
    let paired_station_vertex = (tensor_station_vertices.len() == 1)
        .then(|| tensor_station_vertices.first().copied())
        .flatten()
        .and_then(|vertex| {
            sides
                .iter()
                .flat_map(|side| side.vertices)
                .find_map(|(id, point)| (id == vertex).then_some((id, point)))
        });
    let untransferred_plane_bounds =
        carrier
            .untransferred_plane_bounds()
            .filter(|&[[bu0, bu1], [bv0, bv1]]| {
                u_min < bu0 - CHART_SLACK
                    || u_max > bu1 + CHART_SLACK
                    || v_min < bv0 - CHART_SLACK
                    || v_max > bv1 + CHART_SLACK
            });
    Some(Patch {
        face,
        body: member.body,
        forward,
        sense_inferred: carrier.roster_sense_inferred(),
        surface_fit: carrier.surface_fit(),
        surface: solved,
        priority: u8::from(recover) * 8
            + u8::from(extended_join_used) * 6
            + match carrier {
                Carrier::OwnedRollingBall { .. } | Carrier::OffsetTensor(..) => 4,
                Carrier::CachedTensor(..) => 3,
                Carrier::Tensor(..)
                | Carrier::OwnedTensor(..)
                | Carrier::Extrusion(_)
                | Carrier::Revolution { .. } => 2,
                Carrier::Ruled(..) => 2,
                Carrier::Plane(..) => 1,
                _ => 0,
            },
        sides,
        inner_starts: Vec::new(),
        recovery: super::SheetBoundaryRecovery {
            untransferred_plane_bounds,
            rolling_extension_mm,
            spherical_station_shift_mm,
            spline_endpoint_shift_mm,
            paired_station_vertex,
            ..super::SheetBoundaryRecovery::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::{line_at, ring_tail, RingBounds, RingTail};

    mod carriers;
    mod extrusion_results;
    mod padded_splines;
    mod recovery;
    mod rolling_results;
    mod rolling_spans;
    mod roster_priority;

    /// The trim of an endpoint-station fixture's mapped spline edge on its plane.
    fn mapped_spline_trim(bytes: &[u8]) -> super::Trim {
        use super::*;
        use crate::wire::bytes::AllocationReferenceEncoding;
        use crate::wire::records::consolidated_records;

        let records = consolidated_records(bytes);
        let resolve = |index: usize, reference: AllocationReference| {
            let value = usize::try_from(reference.value).ok()?;
            match reference.encoding {
                AllocationReferenceEncoding::OwnedChild => index.checked_add(1)?.checked_add(value),
                AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                _ => None,
            }
        };
        let source = Source {
            bytes,
            records: &records,
            resolve,
            physical: Some,
            tensors: &BTreeMap::new(),
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let mut refusal = LaneRefusals::new();
        let carrier = source
            .carrier(&ir, 10, &carriers, &mut refusal)
            .expect("fixture plane");
        source
            .trim(0, &[0x0b, 0x17], &mut 0, &carrier, &mut refusal, None)
            .expect("mapped spline trim")
    }

    #[test]
    fn trim_retains_existing_affine_station_before_companion_fallback() {
        let trim = mapped_spline_trim(include_bytes!(
            "../../../../tests/fixtures/endpoint_stations/mapped-priority.bin"
        ));
        assert_eq!(trim.stations, [Some(7.0), Some(7.5)]);
        assert_eq!(trim.primary_stations, [None, None]);
        assert_eq!(trim.mapped_range, Some([0.0, 8.0]));
    }

    #[test]
    fn trim_uses_selector_stations_from_a_spline_companion() {
        use super::*;
        use crate::wire::bytes::AllocationReferenceEncoding;
        use crate::wire::records::consolidated_records;

        let bytes = include_bytes!("../../../../tests/fixtures/endpoint_stations/mapped-trim.bin");
        let records = consolidated_records(bytes);
        let resolve = |index: usize, reference: AllocationReference| {
            let value = usize::try_from(reference.value).ok()?;
            match reference.encoding {
                AllocationReferenceEncoding::OwnedChild => index.checked_add(1)?.checked_add(value),
                AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                _ => None,
            }
        };
        let source = Source {
            bytes,
            records: &records,
            resolve,
            physical: Some,
            tensors: &BTreeMap::new(),
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let mut refusal = LaneRefusals::new();
        let carrier = source
            .carrier(&ir, 10, &carriers, &mut refusal)
            .expect("fixture plane");
        let trim = source
            .trim(0, &[0x0b, 0x17], &mut 0, &carrier, &mut refusal, None)
            .expect("mapped spline trim");
        assert_eq!(trim.stations, [Some(5.0), Some(6.0)]);
        assert_eq!(trim.primary_stations, [None, None]);
        assert_eq!(trim.mapped_range, Some([0.0, 8.0]));
    }

    #[test]
    fn clipped_line_projection_returns_the_original_parameter() {
        let endpoints = [[2.0, 3.0], [6.0, 3.0]];
        let range = [0.25, 0.75];
        assert_eq!(line_at(endpoints, range, [3.0, 3.0]), Some(0.375));
        assert_eq!(line_at(endpoints, range, [6.0, 3.0]), Some(0.75));
    }

    #[test]
    fn outer_loop_tail_accepts_ordered_numeric_bounds() {
        let mut tail = vec![0x84, 0xc1, 0x9b, 0x0d, 0x0d];
        for parameter in [-1.0_f64, 0.0, 1.0, 2.0] {
            tail.extend(parameter.to_le_bytes());
        }
        tail.push(0x01);
        for bound in [-4.0_f32, 1.0, -3.0, 1.0, 0.0, 2.0] {
            tail.extend(bound.to_le_bytes());
        }
        assert_eq!(
            ring_tail(&tail, 4, false),
            Some(RingTail::Bounded(RingBounds {
                chart: [[-1.0, 1.0], [0.0, 2.0]],
                model: [[-4.0, 1.0], [-3.0, 1.0], [0.0, 2.0]],
            }))
        );
        assert_eq!(ring_tail(&tail, 4, true), None);
        assert_eq!(ring_tail(&tail[..tail.len() - 1], 4, false), None);
    }

    #[test]
    fn an_outer_loop_tail_states_its_first_and_last_carrier_spans() {
        let corners = [0.0_f64, 1.0, 2.0, 3.0];
        let model = [0.0_f32, 1.0, 0.0, 1.0, 0.0, 1.0];
        let tail = |prefix: &[u8], spans: &[u8]| {
            let mut tail = [&[0x84, 0x41, 0xfa, 0x05], prefix].concat();
            tail.extend(corners.iter().flat_map(|value| value.to_le_bytes()));
            tail.extend(spans);
            tail.push(0x01);
            tail.extend(model.iter().flat_map(|value| value.to_le_bytes()));
            ring_tail(&tail, 4, false)
        };
        let bounded = Some(RingTail::Bounded(RingBounds {
            chart: [[0.0, 2.0], [1.0, 3.0]],
            model: [[0.0, 1.0]; 3],
        }));
        let words = |spans: [u32; 4]| spans.map(u32::to_le_bytes).concat();
        assert_eq!(tail(&[0x03, 0x00], &words([1, 1, 289, 4])), bounded);
        assert_eq!(tail(&[0x03, 0x00], &words([2, 1, 1, 4])), None);
        assert_eq!(tail(&[0x0d], &[]), bounded);
        assert_eq!(tail(&[0x0d], &[0x05, 0x05, 0x04, 0x80, 0x11]), bounded);
        assert_eq!(tail(&[0x0d], &[0x15, 0x05, 0x11, 0x05]), None);
    }

    #[test]
    fn uncompressed_pcurve_line_edge_node_and_ring_tail_decode() {
        use super::{uncompressed_edge_node, uncompressed_line_pcurve};
        // Uncompressed kind=2 (U-line), kind=1 (V-line), and kind=0 (oblique line).
        let mut u_line = vec![0x05, 0x02, 0x00];
        for v in [2.0_f64, 0.0, 4.0] {
            u_line.extend(v.to_le_bytes());
        }
        let (pts, range, alt) = uncompressed_line_pcurve(&u_line).expect("u-line");
        assert_eq!(pts, [[0.0, 2.0], [4.0, 2.0]]);
        assert_eq!(range, [0.0, 4.0]);
        assert!(alt.is_none());

        let mut v_line = vec![0x05, 0x01, 0x00];
        for v in [3.0_f64, -1.0, 5.0] {
            v_line.extend(v.to_le_bytes());
        }
        let (pts, range, _) = uncompressed_line_pcurve(&v_line).expect("v-line");
        assert_eq!(pts, [[3.0, -1.0], [3.0, 5.0]]);
        assert_eq!(range, [-1.0, 5.0]);

        let mut oblique = vec![0x05, 0x00, 0x00];
        for v in [1.0_f64, 2.0, 0.6, 0.8, 0.0, 5.0] {
            oblique.extend(v.to_le_bytes());
        }
        let (pts, range, _) = uncompressed_line_pcurve(&oblique).expect("oblique line");
        assert!((pts[1][0] - 4.0).abs() < 1e-12);
        assert!((pts[1][1] - 6.0).abs() < 1e-12);
        assert_eq!(range, [0.0, 5.0]);

        // Uncompressed 4-ref 0x5e edge node.
        let edge_refs =
            uncompressed_edge_node(&[0x05, 0x09, 0x03, 0x07, 0x01]).expect("uncompressed 0x5e");
        assert_eq!(edge_refs.map(|r| r.value), [1, 2, 0, 1]);

        // Uncompressed 0x62 ring tail (unbounded & bounded).
        assert_eq!(
            ring_tail(&[0x84, 0x41, 0x00, 0x00, 0x00, 0x00], 4, false),
            Some(RingTail::Unbounded)
        );
        let mut bounded = vec![0x84, 0x41, 0x00, 0x00, 0x01, 0x00];
        for v in [-1.0_f64, 0.0, 1.0, 2.0] {
            bounded.extend(v.to_le_bytes());
        }
        bounded.extend([0x00; 16]);
        bounded.push(0x01);
        for v in [-2.0_f32, 2.0, -3.0, 3.0, 0.0, 1.0] {
            bounded.extend(v.to_le_bytes());
        }
        assert_eq!(
            ring_tail(&bounded, 4, false),
            Some(RingTail::Bounded(RingBounds {
                chart: [[-1.0, 1.0], [0.0, 2.0]],
                model: [[-2.0, 2.0], [-3.0, 3.0], [0.0, 1.0]],
            }))
        );
    }

    #[test]
    fn symmetric_implicit_axis_oblique_lines_emit_reversed_alternate() {
        use super::oblique_line;
        for (control, expected, expected_alt) in [
            (0x48u8, [[5.0, 1.0], [5.0, 9.0]], [[5.0, 9.0], [5.0, 1.0]]),
            (0x88u8, [[1.0, 5.0], [9.0, 5.0]], [[9.0, 5.0], [1.0, 5.0]]),
        ] {
            let mut bytes = vec![0x05, control];
            for v in [-4.0_f64, 5.0, 5.0] {
                bytes.extend(v.to_le_bytes());
            }
            let (pts, range, alt, symmetric) =
                oblique_line(&bytes, [[0.0, 10.0], [0.0, 10.0]]).expect("symmetric oblique line");
            assert_eq!(pts, expected);
            assert_eq!(range, [-4.0, 4.0]);
            assert_eq!(alt, Some(expected_alt));
            assert!(symmetric);
        }
    }
}
