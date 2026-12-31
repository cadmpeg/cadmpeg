// SPDX-License-Identifier: Apache-2.0
//! Analytic pcurve carrier transfer and native pcurve helpers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::decode::source_carriers::CarrierRecord;
use crate::vecmath::normalize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU32;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::isoline::Isoline;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::AnnotationBuilder;

use crate::container::ContainerScan;

use super::super::surfaces::intersection_resolve::curve_contains_stored_sample;
use super::super::surfaces::intersections::carrier_intersection_curve;
use super::carriers::{placed_carriers, surface_carrier};
use super::edges::{
    orient_periodic_conic_edge_carrier, orient_periodic_conic_edge_carrier_within,
    periodic_conic_edge_parameter_range, periodic_conic_edge_parameter_range_containing,
    point_pair_alignments,
};
use super::equations::CarrierEquation;
use super::pcurve_geometry::revolved_curve_pcurve;
use super::planes::point_on_carrier;
use super::stored_samples::{chart_point, paired_points, EPS_STORED_SAMPLE};
use super::vertices::{finite_model_point, model_points_agree, model_points_agree_within};
use crate::vecmath::{dot, points_agree_within};

macro_rules! require_some {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

const EPS_AGREE: f64 = 1.0e-9;
const EPS_NEAR_ZERO: f64 = 1.0e-12;
const EPS_SAMPLED_PLANAR_CIRCLE: f64 = EPS_STORED_SAMPLE;
const SAMPLED_PLANAR_CIRCLE_SAGITTA_RATIO: f64 = 10.0;
const EPS_ANGULAR_SAMPLE: f64 = 1.0e-5;
const EPS_CURVE_SAMPLE: f64 = 1.0e-7;
const SAMPLED_PLANAR_CIRCLE_ASPECT_LIMIT: f64 = 1.0e3;
const PCURVE_MISMATCH_SAMPLE_LIMIT: usize = 4;
const PCURVE_CARRIER_PARALLEL_EPS_SQUARED: f64 = 1e-18;
const PCURVE_CARRIER_SAMPLE_PARAMETERS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const MODEL_SURFACE_PREFIXES: [&str; 3] = [
    "creo:visibgeom:surface#",
    "creo:novisgeom:surface#",
    "creo:actdatums:surface#",
];

pub(in crate::decode) struct ModelSurfaceIndex<'a> {
    surfaces: &'a [Surface],
    positions: Cow<'a, ModelSurfacePositions>,
}

impl<'a> ModelSurfaceIndex<'a> {
    pub(in crate::decode) fn new(surfaces: &'a [Surface]) -> Self {
        Self {
            surfaces,
            positions: Cow::Owned(ModelSurfacePositions::new(surfaces)),
        }
    }

    /// `surfaces` with the positions that were read from them already.
    pub(in crate::decode) fn over(
        surfaces: &'a [Surface],
        positions: &'a ModelSurfacePositions,
    ) -> Self {
        Self {
            surfaces,
            positions: Cow::Borrowed(positions),
        }
    }

    pub(in crate::decode) fn unique(&self, face_id: u32) -> Option<&'a Surface> {
        self.positions.unique(self.surfaces, face_id)
    }

    pub(in crate::decode) fn named(
        &self,
        prefix: &str,
        face_id: u32,
    ) -> Option<NamedSurfaces<&'a Surface>> {
        self.positions
            .named(prefix, face_id)
            .map(|named| named.map(|position| &self.surfaces[position]))
    }

    pub(in crate::decode) fn into_positions(self) -> ModelSurfacePositions {
        self.positions.into_owned()
    }
}

#[derive(Clone)]
pub(in crate::decode) struct ModelSurfacePositions {
    positions: HashMap<(u32, usize), Option<usize>>,
}

impl ModelSurfacePositions {
    pub(in crate::decode) fn new(surfaces: &[Surface]) -> Self {
        let mut indexed = Self {
            positions: HashMap::new(),
        };
        for position in 0..surfaces.len() {
            indexed.admit(surfaces, position);
        }
        indexed
    }

    pub(in crate::decode) fn admit(&mut self, surfaces: &[Surface], position: usize) {
        let id = surfaces[position].id.as_str();
        for (namespace, prefix) in MODEL_SURFACE_PREFIXES.into_iter().enumerate() {
            let Some(face_id) = crate::identity::numbered_identity(id, prefix) else {
                continue;
            };
            cadmpeg_core::decode::insert_unique(
                &mut self.positions,
                (face_id, namespace),
                position,
            );
        }
    }

    pub(in crate::decode) fn unique<'a>(
        &self,
        surfaces: &'a [Surface],
        face_id: u32,
    ) -> Option<&'a Surface> {
        (0..MODEL_SURFACE_PREFIXES.len())
            .find_map(|namespace| self.positions.get(&(face_id, namespace)))
            .copied()
            .flatten()
            .map(|position| &surfaces[position])
    }

    pub(in crate::decode) fn named(
        &self,
        prefix: &str,
        face_id: u32,
    ) -> Option<NamedSurfaces<usize>> {
        let namespace = MODEL_SURFACE_PREFIXES
            .iter()
            .position(|candidate| *candidate == prefix)?;
        Some(match self.positions.get(&(face_id, namespace))? {
            Some(position) => NamedSurfaces::Unique(*position),
            None => NamedSurfaces::Duplicate,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::decode) enum NamedSurfaces<T> {
    Unique(T),
    Duplicate,
}

impl NamedSurfaces<usize> {
    /// The position of the surface that `prefix` and `number` name, by one
    /// search. [`ModelSurfacePositions`] answers many such questions.
    pub(in crate::decode) fn find(surfaces: &[Surface], prefix: &str, number: u32) -> Option<Self> {
        let mut matches = surfaces.iter().enumerate().filter(|(_, surface)| {
            crate::identity::matches_numbered_identity(surface.id.as_str(), prefix, number)
        });
        let (position, _) = matches.next()?;
        Some(match matches.next() {
            None => Self::Unique(position),
            Some(_) => Self::Duplicate,
        })
    }
}

impl<T> NamedSurfaces<T> {
    pub(in crate::decode) fn unique(self) -> Option<T> {
        match self {
            Self::Unique(surface) => Some(surface),
            Self::Duplicate => None,
        }
    }

    pub(in crate::decode) fn map<U>(self, f: impl FnOnce(T) -> U) -> NamedSurfaces<U> {
        match self {
            Self::Unique(surface) => NamedSurfaces::Unique(f(surface)),
            Self::Duplicate => NamedSurfaces::Duplicate,
        }
    }
}

/// The plane rows whose model carrier states no stored parameter chart.
pub(in crate::decode) fn unresolved_plane_chart_ids(
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> BTreeSet<u32> {
    let stored: BTreeSet<_> = scan
        .planes
        .local_systems
        .iter()
        .filter(|system| system.has_complete_frame())
        .map(|system| system.surface_id)
        .chain(source_carriers.prototype_plane_ids())
        .collect();
    scan.planes
        .local_systems
        .iter()
        .filter(|system| !system.has_complete_frame())
        .map(|system| system.surface_id)
        .chain(
            scan.planes
                .outlines
                .iter()
                .chain(&scan.planes.positional_frames)
                .filter(|plane| !stored.contains(&plane.surface_id))
                .map(|plane| plane.surface_id),
        )
        .chain(source_carriers.topology_bound_plane_ids())
        .collect()
}

pub(in crate::decode) fn unresolved_pcurve_chart_losses(
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let referenced: BTreeSet<u32> = scan
        .curves
        .pcurves
        .iter()
        .flat_map(|pcurve| pcurve.faces)
        .chain(
            scan.curves
                .bound_prototype_pcurves
                .iter()
                .flat_map(|pcurve| pcurve.faces),
        )
        .flatten()
        .map(NonZeroU32::get)
        .chain(
            scan.curves
                .two_chart_pcurves
                .iter()
                .flat_map(|pcurve| pcurve.faces),
        )
        .collect();
    unresolved_plane_chart_ids(scan, source_carriers)
        .intersection(&referenced)
        .map(|face| {
            crate::loss::CreoLossCode::PcurveChartUnresolved.note(format!(
                "Plane {face} has an unresolved parameter chart; its pcurve coordinates remain native"
            ))
        })
        .collect()
}

fn topology_ignored_surface_ids_from(
    unresolved_plane_charts: &BTreeSet<u32>,
    scan: &ContainerScan,
) -> BTreeSet<u32> {
    let mut ignored = unresolved_plane_charts.clone();
    if matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) {
        ignored.extend(
            scan.surfaces
                .rows
                .iter()
                .filter(|row| row.kind == crate::surface::SurfaceKind::Spline)
                .map(|row| row.id),
        );
    }
    ignored
}

fn topology_ignored_surface_ids(
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> BTreeSet<u32> {
    topology_ignored_surface_ids_from(&unresolved_plane_chart_ids(scan, source_carriers), scan)
}

pub(in crate::decode) fn canonicalized_pcurve_endpoints(
    scan: &ContainerScan,
    faces: [Option<NonZeroU32>; 2],
    face_0_endpoints: [[f64; 2]; 2],
    face_1_endpoints: [[f64; 2]; 2],
) -> [[[f64; 2]; 2]; 2] {
    let endpoint_sets = [face_0_endpoints, face_1_endpoints];
    std::array::from_fn(|side| {
        faces[side].map_or(endpoint_sets[side], |face| {
            scan.surfaces
                .legacy_chart_signs
                .canonicalize(face.get(), endpoint_sets[side])
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) enum TwoChartEndpointSets {
    Both([[[f64; 2]; 2]; 2]),
    First([[f64; 2]; 2]),
    Second([[f64; 2]; 2]),
}

impl TwoChartEndpointSets {
    pub(in crate::decode) fn paths(self) -> [Option<[[f64; 2]; 2]>; 2] {
        match self {
            Self::Both(paths) => paths.map(Some),
            Self::First(path) => [Some(path), None],
            Self::Second(path) => [None, Some(path)],
        }
    }

    fn complete(self) -> bool {
        matches!(self, Self::Both(_))
    }
}

#[derive(Debug)]
enum TwoChartMapping {
    NoSamples,
    Withheld,
    Mapped {
        endpoint_sets: Option<TwoChartEndpointSets>,
        missing_surface_paths: usize,
        unevaluable_paths: usize,
        surface_mismatch: bool,
    },
}

fn add_pcurve_count(counter: &mut usize, delta: usize) -> Result<(), cadmpeg_core::CodecError> {
    *counter = counter.checked_add(delta).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("Creo pcurve diagnostic counter overflow")
    })?;
    Ok(())
}

fn map_two_chart_endpoint_sets(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    model_surfaces: &ModelSurfaceIndex<'_>,
    unresolved: &BTreeSet<u32>,
    pcurve: &crate::curve::TwoChartPcurveSamples,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<TwoChartMapping, cadmpeg_core::CodecError> {
    if scan.surfaces.withholds_curve_charts(pcurve.curve_id) {
        return Ok(TwoChartMapping::Withheld);
    }
    let (Some(first), Some(last)) = (pcurve.samples.first(), pcurve.samples.last()) else {
        return Ok(TwoChartMapping::NoSamples);
    };
    let surfaces = pcurve.faces.map(|face_id| {
        (!unresolved.contains(&face_id))
            .then(|| model_surfaces.unique(face_id))
            .flatten()
    });
    let mut mapped = surfaces.map(|surface| surface.is_some());
    let missing_surface_paths = usize::from(!mapped[0])
        .checked_add(usize::from(!mapped[1]))
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo two-chart missing surface count overflow")
        })?;
    let mut unevaluable_paths = 0;
    let mut mismatch = false;
    for sample in &pcurve.samples {
        let mut points: [Option<Result<FinitePoint3, Point3>>; 2] = [None, None];
        for face_index in 0..2 {
            if !mapped[face_index] {
                continue;
            }
            let Some(surface) = surfaces[face_index] else {
                continue;
            };
            points[face_index] = match cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    source_carriers.surface_geometry(surface),
                    sample[face_index][0],
                    sample[face_index][1],
                ),
            )? {
                Ok(point) => Some(Ok(point)),
                Err(failure) => failure.non_finite()?.map(Err),
            };
            if points[face_index].is_none() {
                mapped[face_index] = false;
                add_pcurve_count(&mut unevaluable_paths, 1_usize)?;
            }
        }
        if let [Some(first), Some(second)] = &points {
            mismatch |= match (first, second) {
                (Ok(first), Ok(second)) => {
                    !model_points_agree_within(*first, *second, EPS_STORED_SAMPLE)
                }
                _ => true,
            };
        }
    }
    let endpoint_sets =
        std::array::from_fn(|index| mapped[index].then_some([first[index], last[index]]));
    let mut endpoint_sets = match endpoint_sets {
        [Some(first), Some(second)] => Some(TwoChartEndpointSets::Both([first, second])),
        [Some(first), None] => Some(TwoChartEndpointSets::First(first)),
        [None, Some(second)] => Some(TwoChartEndpointSets::Second(second)),
        [None, None] => None,
    };
    let single_stored_face = match endpoint_sets {
        Some(TwoChartEndpointSets::First(_)) => pcurve.faces[1] == 0,
        Some(TwoChartEndpointSets::Second(_)) => pcurve.faces[0] == 0,
        _ => false,
    };
    if scan
        .curves
        .angular_two_chart_curve_ids
        .contains(&pcurve.curve_id)
        && !scan
            .curves
            .legacy_compatible_angular_curve_ids
            .contains(&pcurve.curve_id)
        && !single_stored_face
        && !crate::decode::sweep::surfaces::admit_angular_constraints(
            ctx,
            scan,
            pcurve,
            model_surfaces,
            unresolved,
            source_carriers,
            None,
        )?
    {
        endpoint_sets = None;
    }
    let surface_mismatch = mapped[0] && mapped[1] && mismatch;
    Ok(TwoChartMapping::Mapped {
        endpoint_sets,
        missing_surface_paths,
        unevaluable_paths,
        surface_mismatch,
    })
}

pub(in crate::decode) fn mapped_two_chart_endpoint_sets(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    model_surfaces: &ModelSurfaceIndex<'_>,
    unresolved: &BTreeSet<u32>,
    pcurve: &crate::curve::TwoChartPcurveSamples,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Option<TwoChartEndpointSets>, cadmpeg_core::CodecError> {
    Ok(
        match map_two_chart_endpoint_sets(
            ctx,
            scan,
            model_surfaces,
            unresolved,
            pcurve,
            source_carriers,
        )? {
            TwoChartMapping::Mapped {
                endpoint_sets,
                surface_mismatch: false,
                ..
            } => endpoint_sets,
            TwoChartMapping::NoSamples
            | TwoChartMapping::Withheld
            | TwoChartMapping::Mapped {
                surface_mismatch: true,
                ..
            } => None,
        },
    )
}

#[cfg(test)]
pub(in crate::decode) fn mapped_pcurve_endpoints(
    ir: &CadIr,
    faces: [u32; 2],
    endpoint_sets: [[[f64; 2]; 2]; 2],
) -> Result<Option<[[f64; 3]; 2]>, cadmpeg_core::CodecError> {
    let mapped = crate::decode::with_service_context(|ctx| {
        map_pcurve_paths(
            ctx,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            faces.into_iter().map(NonZeroU32::new).zip(endpoint_sets),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })?;
    Ok(
        pcurve_endpoint_evidence_from_mapped_with_tolerance(
            &mapped.mapped,
            false,
            EPS_CURVE_SAMPLE,
        )
        .map(|evidence| evidence.points),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) struct PcurveEndpointEvidence {
    pub(super) points: [[f64; 3]; 2],
    pub(in crate::decode) complete: bool,
    pub(super) authoritative: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) struct PcurveMismatchDetail {
    pub(in crate::decode) curve_id: u32,
    pub(in crate::decode) faces: [u32; 2],
    pub(in crate::decode) same_order_error: f64,
    pub(in crate::decode) reverse_order_error: f64,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(in crate::decode) struct PcurveEndpointDiagnostics {
    pub(in crate::decode) records: usize,
    pub(in crate::decode) inactive_paths: usize,
    pub(in crate::decode) inactive_records: usize,
    pub(in crate::decode) partial_records: usize,
    pub(in crate::decode) topology_mismatch_records: usize,
    pub(in crate::decode) missing_surfaces: usize,
    pub(in crate::decode) unevaluable_paths: usize,
    pub(in crate::decode) mapped_paths: usize,
    pub(in crate::decode) unmapped_records: usize,
    pub(in crate::decode) inconsistent_records: usize,
    pub(in crate::decode) accepted_records: usize,
    pub(in crate::decode) complete_records: usize,
    pub(in crate::decode) conflicting_curves: usize,
    pub(in crate::decode) evidence: usize,
    pub(in crate::decode) complete_evidence: usize,
    pub(in crate::decode) two_chart_records: usize,
    pub(in crate::decode) two_chart_complete_records: usize,
    pub(in crate::decode) two_chart_partial_records: usize,
    pub(in crate::decode) two_chart_missing_surface_paths: usize,
    pub(in crate::decode) two_chart_unevaluable_paths: usize,
    pub(in crate::decode) two_chart_surface_mismatch_records: usize,
    pub(in crate::decode) two_chart_no_sample_records: usize,
    pub(in crate::decode) two_chart_unmapped_records: usize,
    pub(in crate::decode) carrier_validated_paths: usize,
    pub(in crate::decode) carrier_rejected_paths: usize,
    pub(in crate::decode) carrier_unknown_missing_surface_paths: usize,
    pub(in crate::decode) carrier_unknown_missing_carrier_paths: usize,
    pub(in crate::decode) carrier_unknown_unsupported_pair_paths: usize,
    pub(in crate::decode) carrier_unknown_parallel_plane_paths: usize,
    pub(in crate::decode) carrier_unknown_unsupported_path_paths: usize,
    pub(in crate::decode) carrier_rejected_records: usize,
    pub(in crate::decode) mismatch_samples: Vec<PcurveMismatchDetail>,
}

impl PcurveEndpointDiagnostics {
    pub(in crate::decode) fn paths(&self) -> usize {
        [
            self.mapped_paths,
            self.missing_surfaces,
            self.unevaluable_paths,
        ]
        .into_iter()
        .sum()
    }

    pub(in crate::decode) fn two_chart_mapped_records(&self) -> usize {
        [
            self.two_chart_complete_records,
            self.two_chart_partial_records,
        ]
        .into_iter()
        .sum()
    }

    pub(in crate::decode) fn carrier_unknown_paths(&self) -> usize {
        [
            self.carrier_unknown_missing_surface_paths,
            self.carrier_unknown_missing_carrier_paths,
            self.carrier_unknown_unsupported_pair_paths,
            self.carrier_unknown_parallel_plane_paths,
            self.carrier_unknown_unsupported_path_paths,
        ]
        .into_iter()
        .sum()
    }
}

#[derive(Debug, Default)]
struct PcurvePathActivity {
    active_paths: BTreeSet<(Option<std::num::NonZeroU32>, u32)>,
    topology_faces: BTreeMap<u32, [Option<std::num::NonZeroU32>; 2]>,
    prototype_faces: BTreeMap<u32, [Option<std::num::NonZeroU32>; 2]>,
}

impl PcurvePathActivity {
    fn from_scan(scan: &ContainerScan) -> Self {
        let mut active_paths = BTreeSet::new();
        for loop_ in &scan.topology.loops {
            for half_edge in loop_.half_edges() {
                let key = (loop_.face_id(), half_edge.curve_id);
                active_paths.insert(key);
            }
        }
        let mut topology_faces = BTreeMap::new();
        for row in
            crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id)
        {
            topology_faces.insert(row.id, row.faces);
        }
        let prototype_faces =
            crate::identity::uniquely_identified_rows(&scan.curves.prototype_topology, |row| {
                row.curve_id
            })
            .into_iter()
            .map(|row| (row.curve_id, row.faces))
            .collect();
        Self {
            active_paths,
            topology_faces,
            prototype_faces,
        }
    }

    fn selected_paths(
        &self,
        curve_id: u32,
        faces: [Option<NonZeroU32>; 2],
        prototype: bool,
    ) -> Option<[bool; 2]> {
        let topology_faces = if prototype {
            &self.prototype_faces
        } else {
            &self.topology_faces
        };
        (topology_faces.get(&curve_id) == Some(&faces)).then_some([
            self.active_paths.contains(&(faces[0], curve_id)),
            self.active_paths.contains(&(faces[1], curve_id)),
        ])
    }
}

#[derive(Debug, Clone, Copy)]
struct MappedPcurvePath {
    face_id: u32,
    endpoints: [[f64; 3]; 2],
}

type IndexedPcurvePath = (usize, (Option<NonZeroU32>, [[f64; 2]; 2]));
struct MappedPcurvePaths {
    mapped: Vec<MappedPcurvePath>,
    missing_surfaces: usize,
    unevaluable_paths: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PcurveCarrierUnknownReason {
    MissingSurface,
    MissingCarrier,
    UnsupportedPair,
    ParallelPlanePair,
    UnsupportedPath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PcurveCarrierStatus {
    Validated,
    Rejected,
    Unknown(PcurveCarrierUnknownReason),
}

fn pcurve_plane_carrier_status(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    face_carrier: CarrierEquation,
    other_carrier: CarrierEquation,
    endpoints: [[f64; 2]; 2],
) -> Result<PcurveCarrierStatus, cadmpeg_core::CodecError> {
    let (CarrierEquation::Plane(face_plane), CarrierEquation::Plane(other_plane)) =
        (face_carrier, other_carrier)
    else {
        return Ok(PcurveCarrierStatus::Unknown(
            PcurveCarrierUnknownReason::UnsupportedPair,
        ));
    };
    if dot(
        crate::vecmath::cross(face_plane.normal, other_plane.normal),
        crate::vecmath::cross(face_plane.normal, other_plane.normal),
    ) <= PCURVE_CARRIER_PARALLEL_EPS_SQUARED
    {
        return Ok(PcurveCarrierStatus::Unknown(
            PcurveCarrierUnknownReason::ParallelPlanePair,
        ));
    }
    if !matches!(
        surface,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ) || linear_pcurve_carrier(surface, endpoints).is_none()
    {
        return Ok(PcurveCarrierStatus::Unknown(
            PcurveCarrierUnknownReason::UnsupportedPath,
        ));
    }
    for fraction in PCURVE_CARRIER_SAMPLE_PARAMETERS {
        let uv = [
            endpoints[0][0].mul_add(1.0 - fraction, endpoints[1][0] * fraction),
            endpoints[0][1].mul_add(1.0 - fraction, endpoints[1][1] * fraction),
        ];
        let Some(point) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv[0], uv[1]),
            )?)?
        else {
            return Ok(PcurveCarrierStatus::Rejected);
        };
        let point = [point.x, point.y, point.z];
        if !point_on_carrier(point, face_carrier) || !point_on_carrier(point, other_carrier) {
            return Ok(PcurveCarrierStatus::Rejected);
        }
    }
    Ok(PcurveCarrierStatus::Validated)
}

fn pcurve_face_carriers<'a>(
    model_surfaces: &ModelSurfaceIndex<'a>,
    carriers: &BTreeMap<u32, CarrierEquation>,
    faces: [Option<NonZeroU32>; 2],
    face_index: usize,
) -> Result<(&'a Surface, CarrierEquation, CarrierEquation), PcurveCarrierUnknownReason> {
    let face_id = *faces
        .get(face_index)
        .ok_or(PcurveCarrierUnknownReason::UnsupportedPath)?;
    let other_index = 1_usize
        .checked_sub(face_index)
        .ok_or(PcurveCarrierUnknownReason::UnsupportedPath)?;
    let other_id = *faces
        .get(other_index)
        .ok_or(PcurveCarrierUnknownReason::UnsupportedPath)?;
    let surface = face_id
        .and_then(|id| model_surfaces.unique(id.get()))
        .ok_or(PcurveCarrierUnknownReason::MissingSurface)?;
    let carrier = |id: Option<NonZeroU32>| {
        id.and_then(|id| carriers.get(&id.get()))
            .copied()
            .ok_or(PcurveCarrierUnknownReason::MissingCarrier)
    };
    Ok((surface, carrier(face_id)?, carrier(other_id)?))
}

fn pcurve_carrier_status(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model_surfaces: &ModelSurfaceIndex<'_>,
    carriers: &BTreeMap<u32, CarrierEquation>,
    (faces, face_index): ([Option<NonZeroU32>; 2], usize),
    endpoints: [[f64; 2]; 2],
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    endpoint_proof: bool,
) -> Result<PcurveCarrierStatus, cadmpeg_core::CodecError> {
    let (surface, face_carrier, other_carrier) =
        match pcurve_face_carriers(model_surfaces, carriers, faces, face_index) {
            Ok(resolved) => resolved,
            Err(reason) => return Ok(PcurveCarrierStatus::Unknown(reason)),
        };
    let geometry = source_carriers.surface_geometry(surface);
    if !endpoint_proof {
        return pcurve_plane_carrier_status(ctx, geometry, face_carrier, other_carrier, endpoints);
    }
    let mut valid = true;
    for uv in endpoints {
        if !valid {
            break;
        }
        let Some(point) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, geometry, uv[0], uv[1]),
            )?)?
        else {
            valid = false;
            break;
        };
        let point = [point.x, point.y, point.z];
        valid = point_on_carrier(point, face_carrier) && point_on_carrier(point, other_carrier);
    }
    Ok(if valid {
        PcurveCarrierStatus::Validated
    } else {
        PcurveCarrierStatus::Rejected
    })
}

fn map_pcurve_paths(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model_surfaces: &ModelSurfaceIndex<'_>,
    paths: impl IntoIterator<Item = (Option<NonZeroU32>, [[f64; 2]; 2])>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<MappedPcurvePaths, cadmpeg_core::CodecError> {
    let mut result = MappedPcurvePaths {
        mapped: Vec::new(),
        missing_surfaces: 0,
        unevaluable_paths: 0,
    };
    for (face_id, endpoints) in paths {
        let Some(face_id) = face_id else {
            add_pcurve_count(&mut result.missing_surfaces, 1_usize)?;
            continue;
        };
        let face_id = face_id.get();
        let Some(surface) = model_surfaces.unique(face_id) else {
            add_pcurve_count(&mut result.missing_surfaces, 1_usize)?;
            continue;
        };
        let [first, second] = endpoints.map(|uv| -> Result<_, cadmpeg_core::CodecError> {
            let point = match cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    source_carriers.surface_geometry(surface),
                    uv[0],
                    uv[1],
                ),
            )? {
                Ok(point) => point.get(),
                Err(failure) => match failure.non_finite()? {
                    Some(point) => point,
                    None => return Ok(None),
                },
            };
            Ok(Some([point.x, point.y, point.z]))
        });
        let [Some(first), Some(second)] = [first?, second?] else {
            add_pcurve_count(&mut result.unevaluable_paths, 1_usize)?;
            continue;
        };
        result.mapped.push(MappedPcurvePath {
            face_id,
            endpoints: [first, second],
        });
    }
    Ok(result)
}

fn pcurve_endpoint_evidence_from_mapped_with_tolerance(
    mapped: &[MappedPcurvePath],
    authoritative: bool,
    tolerance: f64,
) -> Option<PcurveEndpointEvidence> {
    let first = mapped.first()?.endpoints;
    let admitted = first.map(finite_model_point);
    mapped
        .iter()
        .all(|candidate| {
            admitted
                .into_iter()
                .zip(candidate.endpoints)
                .all(|(first, candidate)| {
                    first
                        .zip(finite_model_point(candidate))
                        .is_some_and(|(first, candidate)| {
                            model_points_agree_within(first, candidate, tolerance)
                        })
                })
        })
        .then_some(PcurveEndpointEvidence {
            points: first,
            complete: mapped.len() == 2,
            authoritative,
        })
}

fn point_coordinate_error(first: [f64; 3], second: [f64; 3]) -> f64 {
    first
        .into_iter()
        .zip(second)
        .map(|(first, second)| {
            let error = (first - second).abs();
            if error.is_finite() {
                error
            } else {
                f64::INFINITY
            }
        })
        .fold(0.0, f64::max)
}

fn endpoint_pair_error(first: [[f64; 3]; 2], second: [[f64; 3]; 2], reverse: bool) -> f64 {
    if reverse {
        point_coordinate_error(first[0], second[1]).max(point_coordinate_error(first[1], second[0]))
    } else {
        point_coordinate_error(first[0], second[0]).max(point_coordinate_error(first[1], second[1]))
    }
}

fn pcurve_mismatch_detail(
    curve_id: u32,
    mapped: &[MappedPcurvePath],
) -> Option<PcurveMismatchDetail> {
    let first = mapped.first()?.endpoints;
    let second = mapped.get(1)?;
    (mapped.len() > 1).then(|| PcurveMismatchDetail {
        curve_id,
        faces: [mapped[0].face_id, second.face_id],
        same_order_error: mapped
            .iter()
            .skip(1)
            .map(|candidate| endpoint_pair_error(first, candidate.endpoints, false))
            .fold(0.0, f64::max),
        reverse_order_error: mapped
            .iter()
            .skip(1)
            .map(|candidate| endpoint_pair_error(first, candidate.endpoints, true))
            .fold(0.0, f64::max),
    })
}

fn pcurve_edge_endpoint_evidence_with_diagnostics(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<
    (
        BTreeMap<u32, PcurveEndpointEvidence>,
        PcurveEndpointDiagnostics,
    ),
    cadmpeg_core::CodecError,
> {
    let carriers = placed_carriers(ctx, scan, ir, source_carriers)?;
    pcurve_edge_endpoint_evidence_with_carriers(ctx, scan, ir, &carriers, source_carriers)
}

pub(super) fn pcurve_edge_endpoint_evidence_with_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    carriers: &BTreeMap<u32, CarrierEquation>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<
    (
        BTreeMap<u32, PcurveEndpointEvidence>,
        PcurveEndpointDiagnostics,
    ),
    cadmpeg_core::CodecError,
> {
    let unresolved_plane_charts = unresolved_plane_chart_ids(scan, source_carriers);
    let ignored_surface_ids = topology_ignored_surface_ids_from(&unresolved_plane_charts, scan);
    let path_activity = PcurvePathActivity::from_scan(scan);
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let mut candidates = BTreeMap::<u32, Vec<PcurveEndpointEvidence>>::new();
    let mut diagnostics = PcurveEndpointDiagnostics::default();
    let mut process_paths = |curve_id: u32,
                             faces: [Option<NonZeroU32>; 2],
                             paths: Vec<IndexedPcurvePath>,
                             authoritative: bool,
                             endpoint_carrier_proof: bool,
                             endpoint_tolerance: f64|
     -> Result<(), cadmpeg_core::CodecError> {
        if scan.surfaces.withholds_curve_charts(curve_id) {
            add_pcurve_count(&mut diagnostics.unmapped_records, 1_usize)?;
            return Ok(());
        }
        let mut mapped_paths = Vec::new();
        let mut carrier_mapped_paths = Vec::new();
        let mut carrier_proof_available = false;
        for (face_index, (face_id, endpoints)) in paths {
            let mapped = map_pcurve_paths(
                ctx,
                &model_surfaces,
                [(face_id, endpoints)],
                source_carriers,
            )?;
            add_pcurve_count(&mut diagnostics.missing_surfaces, mapped.missing_surfaces)?;
            add_pcurve_count(&mut diagnostics.unevaluable_paths, mapped.unevaluable_paths)?;
            add_pcurve_count(&mut diagnostics.mapped_paths, mapped.mapped.len())?;
            mapped_paths.extend(mapped.mapped.iter().copied());
            let carrier_status = pcurve_carrier_status(
                ctx,
                &model_surfaces,
                carriers,
                (faces, face_index),
                endpoints,
                source_carriers,
                endpoint_carrier_proof,
            )?;
            match carrier_status {
                PcurveCarrierStatus::Validated => {
                    carrier_proof_available = true;
                    add_pcurve_count(&mut diagnostics.carrier_validated_paths, 1_usize)?;
                    carrier_mapped_paths.extend(mapped.mapped);
                }
                PcurveCarrierStatus::Rejected => {
                    carrier_proof_available = true;
                    add_pcurve_count(&mut diagnostics.carrier_rejected_paths, 1_usize)?;
                }
                PcurveCarrierStatus::Unknown(reason) => match reason {
                    PcurveCarrierUnknownReason::MissingSurface => {
                        add_pcurve_count(
                            &mut diagnostics.carrier_unknown_missing_surface_paths,
                            1_usize,
                        )?;
                    }
                    PcurveCarrierUnknownReason::MissingCarrier => {
                        add_pcurve_count(
                            &mut diagnostics.carrier_unknown_missing_carrier_paths,
                            1_usize,
                        )?;
                    }
                    PcurveCarrierUnknownReason::UnsupportedPair => {
                        add_pcurve_count(
                            &mut diagnostics.carrier_unknown_unsupported_pair_paths,
                            1_usize,
                        )?;
                    }
                    PcurveCarrierUnknownReason::ParallelPlanePair => {
                        add_pcurve_count(
                            &mut diagnostics.carrier_unknown_parallel_plane_paths,
                            1_usize,
                        )?;
                    }
                    PcurveCarrierUnknownReason::UnsupportedPath => {
                        add_pcurve_count(
                            &mut diagnostics.carrier_unknown_unsupported_path_paths,
                            1_usize,
                        )?;
                    }
                },
            }
        }
        let selected_paths = if carrier_proof_available {
            carrier_mapped_paths
        } else {
            mapped_paths
        };
        if carrier_proof_available && selected_paths.is_empty() {
            add_pcurve_count(&mut diagnostics.carrier_rejected_records, 1_usize)?;
        }
        match pcurve_endpoint_evidence_from_mapped_with_tolerance(
            &selected_paths,
            authoritative,
            endpoint_tolerance,
        ) {
            Some(evidence) => {
                add_pcurve_count(&mut diagnostics.accepted_records, 1_usize)?;
                add_pcurve_count(
                    &mut diagnostics.complete_records,
                    usize::from(evidence.complete),
                )?;
                match candidates.entry(curve_id) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        entry.get_mut().push(evidence);
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let entries = vec![evidence];
                        entry.insert(entries);
                    }
                }
            }
            None if selected_paths.is_empty() && !carrier_proof_available => {
                add_pcurve_count(&mut diagnostics.unmapped_records, 1_usize)?;
            }
            None => {
                add_pcurve_count(&mut diagnostics.inconsistent_records, 1_usize)?;
                if diagnostics.mismatch_samples.len() < PCURVE_MISMATCH_SAMPLE_LIMIT {
                    if let Some(detail) = pcurve_mismatch_detail(curve_id, &selected_paths) {
                        diagnostics.mismatch_samples.push(detail);
                    }
                }
            }
        }
        Ok(())
    };
    for (curve_id, faces, first, second, prototype) in scan
        .curves
        .pcurves
        .iter()
        .map(|pcurve| {
            let [first, second] = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            (pcurve.curve_id, pcurve.faces, first, second, false)
        })
        .chain(scan.curves.bound_prototype_pcurves.iter().map(|pcurve| {
            let [first, second] = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            (pcurve.curve_id, pcurve.faces, first, second, true)
        }))
    {
        add_pcurve_count(&mut diagnostics.records, 1_usize)?;
        if let Some(active) = path_activity.selected_paths(curve_id, faces, prototype) {
            let active_count = active.into_iter().filter(|is_active| *is_active).count();
            let inactive = 2_usize.checked_sub(active_count).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Creo pcurve active path count exceeds 2")
            })?;
            add_pcurve_count(&mut diagnostics.inactive_paths, inactive)?;
            match active_count {
                0 => add_pcurve_count(&mut diagnostics.inactive_records, 1_usize)?,
                1 => add_pcurve_count(&mut diagnostics.partial_records, 1_usize)?,
                _ => {}
            }
        } else {
            add_pcurve_count(&mut diagnostics.topology_mismatch_records, 1_usize)?;
        }
        let mut paths = Vec::new();
        for path in
            faces
                .into_iter()
                .zip([first, second])
                .enumerate()
                .filter(|(_, (face_id, _))| {
                    face_id.is_none_or(|id| !ignored_surface_ids.contains(&id.get()))
                })
        {
            paths.push(path);
        }
        process_paths(curve_id, faces, paths, false, false, EPS_CURVE_SAMPLE)?;
    }
    for pcurve in &scan.curves.two_chart_pcurves {
        let faces = pcurve.faces.map(NonZeroU32::new);
        add_pcurve_count(&mut diagnostics.records, 1_usize)?;
        add_pcurve_count(&mut diagnostics.two_chart_records, 1_usize)?;
        let mapping = map_two_chart_endpoint_sets(
            ctx,
            scan,
            &model_surfaces,
            &unresolved_plane_charts,
            pcurve,
            source_carriers,
        )?;
        let (endpoint_sets, surface_mismatch) = match mapping {
            TwoChartMapping::Withheld => (None, false),
            TwoChartMapping::NoSamples => {
                add_pcurve_count(&mut diagnostics.two_chart_no_sample_records, 1_usize)?;
                (None, false)
            }
            TwoChartMapping::Mapped {
                endpoint_sets,
                missing_surface_paths,
                unevaluable_paths,
                surface_mismatch,
            } => {
                add_pcurve_count(
                    &mut diagnostics.two_chart_missing_surface_paths,
                    missing_surface_paths,
                )?;
                add_pcurve_count(
                    &mut diagnostics.two_chart_unevaluable_paths,
                    unevaluable_paths,
                )?;
                add_pcurve_count(
                    &mut diagnostics.two_chart_surface_mismatch_records,
                    usize::from(surface_mismatch),
                )?;
                (endpoint_sets, surface_mismatch)
            }
        };
        let Some(endpoint_sets) = endpoint_sets else {
            add_pcurve_count(&mut diagnostics.two_chart_unmapped_records, 1_usize)?;
            process_paths(pcurve.curve_id, faces, Vec::new(), true, false, EPS_AGREE)?;
            continue;
        };
        if endpoint_sets.complete() {
            add_pcurve_count(&mut diagnostics.two_chart_complete_records, 1_usize)?;
        } else {
            add_pcurve_count(&mut diagnostics.two_chart_partial_records, 1_usize)?;
        }
        if let Some(active) = path_activity.selected_paths(pcurve.curve_id, faces, false) {
            let active_count = active.into_iter().filter(|is_active| *is_active).count();
            let inactive = 2_usize.checked_sub(active_count).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Creo pcurve active path count exceeds 2")
            })?;
            add_pcurve_count(&mut diagnostics.inactive_paths, inactive)?;
            match active_count {
                0 => add_pcurve_count(&mut diagnostics.inactive_records, 1_usize)?,
                1 => add_pcurve_count(&mut diagnostics.partial_records, 1_usize)?,
                _ => {}
            }
        } else {
            add_pcurve_count(&mut diagnostics.topology_mismatch_records, 1_usize)?;
        }
        let mut paths = Vec::new();
        for path in faces
            .into_iter()
            .zip(endpoint_sets.paths())
            .enumerate()
            .filter_map(|(index, (face_id, endpoints))| {
                face_id
                    .is_none_or(|id| !ignored_surface_ids.contains(&id.get()))
                    .then_some((index, (face_id, endpoints?)))
            })
        {
            paths.push(path);
        }
        let endpoint_tolerance = if matches!(
            scan.framing.layout,
            crate::container::Layout::LegacyAscii(_)
        ) {
            EPS_CURVE_SAMPLE
        } else {
            EPS_STORED_SAMPLE
        };
        process_paths(
            pcurve.curve_id,
            faces,
            paths,
            endpoint_sets.complete(),
            surface_mismatch,
            endpoint_tolerance,
        )?;
    }
    let short_pcurves = crate::curve::fc02_short_pcurve_endpoints(
        &scan.curves.parameters,
        &scan.curves.topology_rows,
    );
    for pcurve in short_pcurves {
        let faces = pcurve.faces.map(NonZeroU32::new);
        add_pcurve_count(&mut diagnostics.records, 1_usize)?;
        if let Some(active) = path_activity.selected_paths(pcurve.curve_id, faces, false) {
            add_pcurve_count(&mut diagnostics.inactive_paths, usize::from(!active[0]))?;
            add_pcurve_count(&mut diagnostics.inactive_records, usize::from(!active[0]))?;
        } else {
            add_pcurve_count(&mut diagnostics.topology_mismatch_records, 1_usize)?;
        }
        let [face_0_endpoints, _] = canonicalized_pcurve_endpoints(
            scan,
            faces,
            pcurve.face_0_endpoints,
            pcurve.face_0_endpoints,
        );
        let mut paths = Vec::new();
        if faces[0].is_none_or(|id| !ignored_surface_ids.contains(&id.get())) {
            paths.push((0, (faces[0], face_0_endpoints)));
        }
        process_paths(pcurve.curve_id, faces, paths, true, false, EPS_AGREE)?;
    }
    let mut evidence = BTreeMap::new();
    for (curve_id, candidates) in candidates {
        let Some(first) = candidates.first().copied() else {
            continue;
        };
        let admitted = first.points.map(finite_model_point);
        if candidates.iter().all(|candidate| {
            admitted
                .into_iter()
                .zip(candidate.points)
                .all(|(first, candidate)| {
                    first
                        .zip(finite_model_point(candidate))
                        .is_some_and(|(first, candidate)| model_points_agree(first, candidate))
                })
        }) {
            evidence.insert(
                curve_id,
                PcurveEndpointEvidence {
                    points: first.points,
                    complete: candidates.iter().any(|candidate| candidate.complete),
                    authoritative: candidates.iter().all(|candidate| candidate.authoritative),
                },
            );
        } else {
            add_pcurve_count(&mut diagnostics.conflicting_curves, 1_usize)?;
        }
    }
    diagnostics.evidence = evidence.len();
    diagnostics.complete_evidence = evidence.values().filter(|value| value.complete).count();
    Ok((evidence, diagnostics))
}

fn pcurve_edge_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<BTreeMap<u32, [[f64; 3]; 2]>, cadmpeg_core::CodecError> {
    let mut endpoints = BTreeMap::new();
    for (curve_id, evidence) in
        pcurve_edge_endpoint_evidence_with_diagnostics(ctx, scan, ir, source_carriers)?.0
    {
        endpoints.insert(curve_id, evidence.points);
    }
    Ok(endpoints)
}

fn sampled_planar_circle_carrier(
    geometry: &SurfaceGeometry,
    samples: &crate::curve::TwoChartPcurveSamples,
    face_index: usize,
) -> Option<CurveGeometry> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = geometry else {
        return None;
    };
    let point2s: Vec<Point2> = samples
        .samples
        .iter()
        .map(|sample| Point2::new(sample[face_index][0], sample[face_index][1]))
        .collect();
    if point2s.len() < 4
        || point2s
            .iter()
            .any(|point| !point.u.is_finite() || !point.v.is_finite())
    {
        return None;
    }
    let (triangle, span, sagitta) = crate::curve::widest_circle_triangle(&point2s)?;
    let max_area = sagitta * span;
    if span <= EPS_NEAR_ZERO
        || !sagitta.is_finite()
        || max_area <= EPS_NEAR_ZERO * span * span
        || sagitta <= SAMPLED_PLANAR_CIRCLE_SAGITTA_RATIO * EPS_SAMPLED_PLANAR_CIRCLE
    {
        return None;
    }
    let (center, radius, best_error) = crate::curve::fit_planar_circle(&point2s, triangle)?;
    if radius <= EPS_NEAR_ZERO
        || radius > span * SAMPLED_PLANAR_CIRCLE_ASPECT_LIMIT
        || best_error > EPS_SAMPLED_PLANAR_CIRCLE
    {
        return None;
    }
    let Point2 {
        u: center_u,
        v: center_v,
    } = center.get();
    let origin = plane.origin().get();
    let axis = *plane.frame().axis().as_raw();
    let reference = *plane.frame().reference().as_raw();
    let transverse = axis.cross(reference);
    let center = finite_model_point([
        origin.x + reference.x * center_u + transverse.x * center_v,
        origin.y + reference.y * center_u + transverse.y * center_v,
        origin.z + reference.z * center_u + transverse.z * center_v,
    ])?;
    let radius = PositiveLength::new(radius)?;
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::new(center, *plane.frame(), radius),
    )))
}

fn sampled_surface_intersection_carrier(
    model_surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    geometry: &SurfaceGeometry,
    samples: &crate::curve::TwoChartPcurveSamples,
    face_index: usize,
) -> Option<CurveGeometry> {
    let other_surface =
        model_surfaces.unique(*samples.faces.get(1_usize.checked_sub(face_index)?)?)?;
    let other_geometry = source_carriers.surface_geometry(other_surface);
    let face_carrier = surface_carrier(geometry)?;
    let other_carrier = surface_carrier(other_geometry)?;
    carrier_intersection_curve(face_carrier, other_carrier).map(|(geometry, _)| geometry)
}

pub(in crate::decode) fn linear_pcurve_carrier(
    surface: &SurfaceGeometry,
    endpoints: [[f64; 2]; 2],
) -> Option<CurveGeometry> {
    let SurfaceGeometry::Solved(surface) = surface else {
        return None;
    };
    let [start, end] = endpoints;
    if start == end {
        return None;
    }
    if let SolvedSurfaceGeometry::Plane(plane) = surface {
        let [first, second] = endpoints.map(|[u, v]| plane.point(Point2::new(u, v)));
        let direction = normalize(second.vector_from(first).into())?;
        let line = LineCurve::try_new(first, Vector3::from(direction)).ok()?;
        return Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line)));
    }
    let constant = |coordinate: usize| {
        let (first, second) = (start[coordinate], end[coordinate]);
        (first - second).abs() <= EPS_CURVE_SAMPLE * first.abs().max(second.abs()).max(1.0)
    };
    let (fixed, coordinate) = if constant(0) {
        (SurfaceParameterAxis::U, 0)
    } else if constant(1) {
        (SurfaceParameterAxis::V, 1)
    } else {
        return None;
    };
    let isoline = Isoline::of(surface, fixed, start[coordinate])?;
    let curve = isoline.curve(*start.get(1_usize.checked_sub(coordinate)?)?)?;
    Some(CurveGeometry::Solved(curve.geometry))
}

fn cap_adjacent_cylinder_ruling(
    scan: &ContainerScan,
    surfaces: &ModelSurfaceIndex<'_>,
    pcurve: &crate::curve::TwoChartPcurveSamples,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Option<(CurveGeometry, usize)> {
    if !scan
        .surfaces
        .withheld_cap_curve_ids
        .contains(&pcurve.curve_id)
        || scan
            .surfaces
            .withheld_cone_origin_curve_ids
            .contains(&pcurve.curve_id)
        || pcurve.samples.len() != 2
    {
        return None;
    }
    let withheld = pcurve
        .faces
        .map(|face| scan.surfaces.withheld_cap_surface_ids.contains(&face));
    let side = match withheld {
        [true, false] => 1,
        [false, true] => 0,
        _ => return None,
    };
    let [start, end] = [pcurve.samples[0][side], pcurve.samples[1][side]];
    if start[0] != end[0] || (start[1] == 0.0) == (end[1] == 0.0) {
        return None;
    }
    let surface = surfaces.unique(pcurve.faces[side])?;
    let geometry = source_carriers.surface_geometry(surface);
    if !matches!(
        geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    ) {
        return None;
    }
    linear_pcurve_carrier(geometry, [[start[0], 0.0], [start[0], 1.0]])
        .map(|line| (line, usize::from(start[1] != 0.0)))
}

pub(super) fn cap_ruling_zero_stations(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> BTreeMap<u32, (usize, [f64; 3])> {
    let mut stations = BTreeMap::new();
    if scan.surfaces.withheld_cap_curve_ids.is_empty() {
        return stations;
    }
    let surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    for pcurve in crate::identity::uniquely_identified_rows(&scan.curves.two_chart_pcurves, |row| {
        row.curve_id
    }) {
        let Some((CurveGeometry::Solved(SolvedCurveGeometry::Line(line)), endpoint)) =
            cap_adjacent_cylinder_ruling(scan, &surfaces, pcurve, source_carriers)
        else {
            continue;
        };
        stations.insert(pcurve.curve_id, (endpoint, line.origin().get().into()));
    }
    stations
}

/// The loss of the chart of `curve_id` on `face_id` that leaves its analytic
/// candidate. It is about the curve, so that a later carrier withdraws it.
pub(in crate::decode) fn sampled_path_loss(
    curve_id: u32,
    face_id: u32,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved
        .note(format!(
            "Curve {curve_id} chart on face {face_id} has samples outside its analytic candidate; its sampled path remains native"
        ))
        .about(curve_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampledCarrierMatch {
    Agrees,
    Disagrees,
    Unevaluable,
}

impl SampledCarrierMatch {
    fn loss_code(self) -> Option<crate::loss::CreoLossCode> {
        match self {
            Self::Agrees => None,
            Self::Disagrees => Some(crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved),
            Self::Unevaluable => Some(crate::loss::CreoLossCode::SampledPcurveEvaluationUnresolved),
        }
    }
}

fn sampled_pcurve_carrier_matches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    carrier: &CurveGeometry,
    samples: &crate::curve::TwoChartPcurveSamples,
    face_index: usize,
    tolerance: f64,
) -> Result<SampledCarrierMatch, cadmpeg_core::CodecError> {
    for sample in &samples.samples {
        let Some(point) = chart_point(ctx, surface, sample[face_index])? else {
            return Ok(SampledCarrierMatch::Unevaluable);
        };
        if !curve_contains_stored_sample(carrier, [point; 2], tolerance) {
            return Ok(SampledCarrierMatch::Disagrees);
        }
    }
    Ok(SampledCarrierMatch::Agrees)
}

pub(in crate::decode) fn settle_admitted_sampled_pcurve_losses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<(), cadmpeg_core::CodecError> {
    if losses.is_empty() || scan.curves.two_chart_pcurves.is_empty() {
        return Ok(());
    }
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let model_curves = crate::uniqueness::NumberedIdentityPositions::new_with_prefixes(
        ir.geometry.curves.iter().map(|curve| curve.id.as_str()),
        &["creo:visibgeom:curve#", "creo:novisgeom:curve#"],
    );
    let chart_paths = crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves);
    let unresolved = crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind();
    let open = cadmpeg_ir::report::loss::subjects(losses, &unresolved);
    let mut settled = BTreeSet::new();
    for curve_id in chart_paths.curve_ids() {
        if !open.contains(&curve_id.to_string()) {
            continue;
        }
        let Some(curve_pos) = model_curves.unique(curve_id) else {
            continue;
        };
        let carrier = source_carriers.curve_geometry(&ir.geometry.curves[curve_pos]);
        if matches!(
            carrier,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            continue;
        }
        let sample_tolerance = if scan.curves.angular_two_chart_curve_ids.contains(&curve_id) {
            EPS_ANGULAR_SAMPLE
        } else {
            EPS_STORED_SAMPLE
        };
        let mut checked = false;
        let mut all_agree = true;
        'records: for record in chart_paths.interior(curve_id) {
            for (face_index, face_id) in record.faces.into_iter().enumerate() {
                if face_id == 0 {
                    continue;
                }
                let Some(surface) = model_surfaces.unique(face_id) else {
                    continue;
                };
                let surface_geometry = source_carriers.surface_geometry(surface);
                if matches!(
                    surface_geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                ) {
                    continue;
                }
                checked = true;
                if sampled_pcurve_carrier_matches(
                    ctx,
                    surface_geometry,
                    carrier,
                    record,
                    face_index,
                    sample_tolerance,
                )? != SampledCarrierMatch::Agrees
                {
                    all_agree = false;
                    break 'records;
                }
            }
        }
        if checked && all_agree {
            settled.insert(curve_id.to_string());
        }
    }
    cadmpeg_ir::report::loss::withdraw_all(losses, &unresolved, &settled);
    Ok(())
}

fn candidate_agrees_with_geometry(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    candidate: &CurveGeometry,
    points: Option<[[f64; 3]; 2]>,
    tolerance: f64,
) -> Result<bool, cadmpeg_core::CodecError> {
    let parameters: [f64; 5] = match (points, candidate.solved()) {
        (Some([start, end]), Some(SolvedCurveGeometry::Line(line))) => {
            let origin = line.origin().get();
            let dir = *line.direction().as_raw();
            let [t0, t1] = [start, end].map(|p| Point3::from(p).vector_from(origin).dot(dir));
            PCURVE_CARRIER_SAMPLE_PARAMETERS.map(|f| t0.mul_add(1.0 - f, t1 * f))
        }
        (
            Some([start, end]),
            Some(conic @ (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))),
        ) => match (
            cadmpeg_ir::eval::edge_range::conic_angle(conic, Point3::from(start)),
            cadmpeg_ir::eval::edge_range::conic_angle(conic, Point3::from(end)),
        ) {
            (Some(t0), Some(t1)) => {
                let mut delta = f64::rem_euclid(t1 - t0, std::f64::consts::TAU);
                if delta > std::f64::consts::PI {
                    delta -= std::f64::consts::TAU;
                }
                if delta.abs() <= EPS_NEAR_ZERO {
                    [0.0, 0.2, 0.4, 0.6, 0.8].map(|f| t0 + f * std::f64::consts::TAU)
                } else {
                    PCURVE_CARRIER_SAMPLE_PARAMETERS.map(|f| t0 + f * delta)
                }
            }
            _ => PCURVE_CARRIER_SAMPLE_PARAMETERS,
        },
        (
            Some([start, end]),
            Some(SolvedCurveGeometry::Parabola(_) | SolvedCurveGeometry::Hyperbola(_)),
        ) => match (
            super::edges::nonperiodic_conic_parameter(candidate, start),
            super::edges::nonperiodic_conic_parameter(candidate, end),
        ) {
            (Some(t0), Some(t1)) => {
                PCURVE_CARRIER_SAMPLE_PARAMETERS.map(|f| t0.mul_add(1.0 - f, t1 * f))
            }
            _ => PCURVE_CARRIER_SAMPLE_PARAMETERS,
        },
        _ => PCURVE_CARRIER_SAMPLE_PARAMETERS,
    };
    for parameter in parameters {
        let point = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, candidate, parameter),
        )?)?;
        if !point.is_some_and(|point| {
            curve_contains_stored_sample(geometry, [[point.x, point.y, point.z]; 2], tolerance)
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The carrier that the chart of one face gives for a curve.
struct PathCarrier {
    geometry: CurveGeometry,
    offset: usize,
    planar_face: bool,
}

pub(in crate::decode) fn transfer_analytic_pcurve_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<BTreeSet<CurveId>, cadmpeg_core::CodecError> {
    let unresolved_plane_charts = unresolved_plane_chart_ids(scan, source_carriers);
    let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    for pcurve in &scan.curves.two_chart_pcurves {
        if scan
            .curves
            .angular_two_chart_curve_ids
            .contains(&pcurve.curve_id)
        {
            crate::decode::sweep::surfaces::admit_angular_constraints(
                ctx,
                scan,
                pcurve,
                &model_surfaces,
                &unresolved_plane_charts,
                source_carriers,
                Some(losses),
            )?;
        }
    }
    let reconciled_endpoints = pcurve_edge_endpoints(ctx, scan, ir, source_carriers)?;
    let ignored_surface_ids = topology_ignored_surface_ids_from(&unresolved_plane_charts, scan);
    let mut candidates = BTreeMap::<u32, Vec<PathCarrier>>::new();
    let mut evaluable_path_counts = BTreeMap::<u32, usize>::new();
    {
        let model_surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
        let mut curved_paths = Vec::new();
        let mut retain_path = |curve_id: u32,
                               face_id: Option<NonZeroU32>,
                               endpoints: [[f64; 2]; 2],
                               offset: usize,
                               sampled: Option<(&crate::curve::TwoChartPcurveSamples, usize)>|
         -> Result<bool, cadmpeg_core::CodecError> {
            if scan.surfaces.withholds_curve_charts(curve_id) {
                return Ok(false);
            }
            let Some(face_id) = face_id.map(NonZeroU32::get) else {
                return Ok(false);
            };
            if ignored_surface_ids.contains(&face_id) {
                return Ok(false);
            }
            let Some(surface) = model_surfaces.unique(face_id) else {
                return Ok(false);
            };
            let geometry = source_carriers.surface_geometry(surface);
            let planar_face = matches!(geometry.solved(), Some(SolvedSurfaceGeometry::Plane(_)));
            let mut evaluable = true;
            for uv in endpoints {
                match cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point(ctx, geometry, uv[0], uv[1]),
                )? {
                    Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => {
                        return Err(limit.into())
                    }
                    Err(
                        cadmpeg_ir::eval::EvaluationFailure::NoValue
                        | cadmpeg_ir::eval::EvaluationFailure::WorkExhausted,
                    ) => {
                        evaluable = false;
                        break;
                    }
                    Ok(_) | Err(cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)) => {}
                }
            }
            if evaluable {
                match evaluable_path_counts.entry(curve_id) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        add_pcurve_count(entry.get_mut(), 1_usize)?;
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(1);
                    }
                }
            }
            let mut path_carriers = Vec::new();
            if let Some((samples, face_index)) = sampled {
                if let Some(carrier) = sampled_surface_intersection_carrier(
                    &model_surfaces,
                    source_carriers,
                    geometry,
                    samples,
                    face_index,
                ) {
                    if let CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola)) =
                        &carrier
                    {
                        path_carriers.push(carrier.clone());
                        path_carriers.push(CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                            hyperbola.opposite_branch(),
                        )));
                    } else {
                        path_carriers.push(carrier);
                    }
                }
                if let Some(carrier) = sampled_planar_circle_carrier(geometry, samples, face_index)
                {
                    path_carriers.push(carrier);
                } else if let Some(carrier) = linear_pcurve_carrier(geometry, endpoints) {
                    path_carriers.push(carrier);
                }
            } else if let Some(carrier) = linear_pcurve_carrier(geometry, endpoints) {
                path_carriers.push(carrier);
            }
            if let Some((samples, face_index)) = sampled {
                let had_carriers = !path_carriers.is_empty();
                let mut selected = None;
                for carrier in path_carriers {
                    let sample_tolerance =
                        if scan.curves.angular_two_chart_curve_ids.contains(&curve_id) {
                            EPS_ANGULAR_SAMPLE
                        } else {
                            EPS_STORED_SAMPLE
                        };
                    let m = sampled_pcurve_carrier_matches(
                        ctx,
                        geometry,
                        &carrier,
                        samples,
                        face_index,
                        sample_tolerance,
                    )?;
                    match m {
                        SampledCarrierMatch::Agrees => {
                            selected = Some(carrier);
                            break;
                        }
                        SampledCarrierMatch::Unevaluable => {
                            if let Some(code) = SampledCarrierMatch::Unevaluable.loss_code() {
                                losses.push(code.note(format!(
                                    "Curve {curve_id} chart on face {face_id} has samples that cannot be evaluated on its surface; its sampled path remains native"
                                )));
                            }
                            return Ok(false);
                        }
                        SampledCarrierMatch::Disagrees => {}
                    }
                }
                let Some(carrier) = selected else {
                    return Ok(had_carriers);
                };
                path_carriers = vec![carrier];
            }
            if let Some(geometry) = path_carriers.into_iter().next() {
                candidates.entry(curve_id).or_default().push(PathCarrier {
                    geometry,
                    offset,
                    planar_face,
                });
            }
            Ok(false)
        };
        let sampled_curve_ids: BTreeSet<u32> = scan
            .curves
            .two_chart_pcurves
            .iter()
            .filter(|path| path.samples.len() > 2)
            .map(|path| path.curve_id)
            .collect();
        for pcurve in scan
            .curves
            .pcurves
            .iter()
            .filter(|pcurve| !sampled_curve_ids.contains(&pcurve.curve_id))
        {
            let endpoint_sets = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            for (face_id, endpoints) in pcurve.faces.into_iter().zip(endpoint_sets) {
                retain_path(pcurve.curve_id, face_id, endpoints, pcurve.offset, None)?;
            }
        }
        for pcurve in &scan.curves.bound_prototype_pcurves {
            let endpoint_sets = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            for (face_id, endpoints) in pcurve.faces.into_iter().zip(endpoint_sets) {
                retain_path(pcurve.curve_id, face_id, endpoints, pcurve.offset, None)?;
            }
        }
        for pcurve in &scan.curves.two_chart_pcurves {
            let faces = pcurve.faces.map(NonZeroU32::new);
            let Some(endpoint_sets) = mapped_two_chart_endpoint_sets(
                ctx,
                scan,
                &model_surfaces,
                &unresolved_plane_charts,
                pcurve,
                source_carriers,
            )?
            else {
                continue;
            };
            for (face_index, (face_id, endpoints)) in
                faces.into_iter().zip(endpoint_sets.paths()).enumerate()
            {
                if let Some(endpoints) = endpoints {
                    let curved = retain_path(
                        pcurve.curve_id,
                        face_id,
                        endpoints,
                        pcurve.offset,
                        Some((pcurve, face_index)),
                    )?;
                    if let (true, Some(face_id)) = (curved, face_id) {
                        curved_paths.push((pcurve.curve_id, face_id.get(), pcurve, face_index));
                    }
                }
            }
        }
        for pcurve in crate::curve::fc02_short_pcurve_endpoints(
            &scan.curves.parameters,
            &scan.curves.topology_rows,
        ) {
            let faces = pcurve.faces.map(NonZeroU32::new);
            let [face_0_endpoints, _] = canonicalized_pcurve_endpoints(
                scan,
                faces,
                pcurve.face_0_endpoints,
                pcurve.face_0_endpoints,
            );
            retain_path(
                pcurve.curve_id,
                faces[0],
                face_0_endpoints,
                pcurve.offset,
                None,
            )?;
        }
        for (curve_id, face_id, samples, face_index) in curved_paths {
            let other_carrier = candidates
                .get(&curve_id)
                .and_then(|values| values.first())
                .map(|carrier| carrier.geometry.clone());
            if let (Some(carrier), Some(surface)) = (other_carrier, model_surfaces.unique(face_id))
            {
                let geometry = source_carriers.surface_geometry(surface);
                let sample_tolerance =
                    if scan.curves.angular_two_chart_curve_ids.contains(&curve_id) {
                        EPS_ANGULAR_SAMPLE
                    } else {
                        EPS_STORED_SAMPLE
                    };
                if sampled_pcurve_carrier_matches(
                    ctx,
                    geometry,
                    &carrier,
                    samples,
                    face_index,
                    sample_tolerance,
                )? == SampledCarrierMatch::Agrees
                {
                    if let Some(values) = candidates.get_mut(&curve_id) {
                        values.push(PathCarrier {
                            geometry: carrier,
                            offset: samples.offset,
                            planar_face: false,
                        });
                    }
                    continue;
                }
            }
            losses.push(sampled_path_loss(curve_id, face_id));
        }
    }
    let mut cap_ruling_ids = BTreeSet::new();
    if !scan.surfaces.withheld_cap_curve_ids.is_empty() {
        let surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
        for pcurve in
            crate::identity::uniquely_identified_rows(&scan.curves.two_chart_pcurves, |row| {
                row.curve_id
            })
        {
            let Some((geometry, _)) =
                cap_adjacent_cylinder_ruling(scan, &surfaces, pcurve, source_carriers)
            else {
                continue;
            };
            if candidates.contains_key(&pcurve.curve_id) {
                continue;
            }
            let carrier = PathCarrier {
                geometry,
                offset: pcurve.offset,
                planar_face: false,
            };
            candidates.insert(pcurve.curve_id, vec![carrier]);
            evaluable_path_counts.insert(pcurve.curve_id, 1);
            cap_ruling_ids.insert(pcurve.curve_id);
        }
    }
    let mut transferred = BTreeSet::new();
    for (curve_id, candidates) in candidates {
        if evaluable_path_counts.get(&curve_id).copied() != Some(candidates.len()) {
            continue;
        }
        let points = reconciled_endpoints.get(&curve_id).copied();
        if points.is_none() && !cap_ruling_ids.contains(&curve_id) {
            continue;
        }
        // A plane chart holds lengths, and the chart of a curved face holds an angle, whose
        // stored error grows with the radius.
        let planar = candidates.iter().find(|carrier| carrier.planar_face);
        let Some(PathCarrier {
            geometry, offset, ..
        }) = planar.or(candidates.first())
        else {
            continue;
        };
        let angular = scan.curves.angular_two_chart_curve_ids.contains(&curve_id);
        let tolerance = if angular {
            EPS_ANGULAR_SAMPLE
        } else {
            EPS_STORED_SAMPLE
        };
        if points.is_some_and(|points| !curve_contains_stored_sample(geometry, points, tolerance)) {
            continue;
        }
        let mut compatible = true;
        for PathCarrier {
            geometry: candidate,
            ..
        } in &candidates
        {
            if points
                .is_some_and(|points| !curve_contains_stored_sample(candidate, points, tolerance))
            {
                compatible = false;
                break;
            }
            if !candidate_agrees_with_geometry(ctx, geometry, candidate, points, tolerance)? {
                compatible = false;
                break;
            }
            if !candidate_agrees_with_geometry(ctx, candidate, geometry, points, tolerance)? {
                compatible = false;
                break;
            }
        }
        if !compatible {
            continue;
        }
        let offset = candidates
            .iter()
            .map(|carrier| carrier.offset)
            .min()
            .unwrap_or(*offset);
        let id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_CURVE,
            curve_id,
        )?;
        if source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            id.clone(),
            geometry.clone(),
            CarrierRecord {
                section: "VisibGeom",
                offset,
                tag: "analytic_pcurve_carrier",
                object: format_args!("VisibGeom:{curve_id}"),
            },
        )? {
            transferred.insert(id);
        }
    }
    transferred.extend(crate::decode::sweep::surfaces::transfer_hole_generators(
        ctx,
        scan,
        ir,
        annotations,
        losses,
        source_carriers,
        &reconciled_endpoints,
    )?);
    for record in scan
        .curves
        .parameters
        .iter()
        .filter(|record| record.count_framed)
    {
        let id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_CURVE,
            record.curve_id,
        )?;
        if transferred.contains(&id) {
            losses.push(
                crate::loss::CreoLossCode::CountFramedCurveCarrierUnverified
                    .note(format!(
                    "Curve {} at byte {} has a row that only a sample count frames; its carrier \
                     takes its placement from its incident surface charts alone",
                    record.curve_id, record.offset
                ))
                    .with_entity(id.as_str()),
            );
        }
    }
    Ok(transferred)
}

type PcurveVertexConstraint = ([u32; 2], [[f64; 3]; 2]);

pub(in crate::decode) fn directed_pcurve_points(
    directions: [u8; 2],
    points: [[f64; 3]; 2],
) -> Option<[[f64; 3]; 2]> {
    match directions {
        [0x01, 0xf6] => Some(points),
        [0xf6, 0x01] => Some([points[1], points[0]]),
        _ => None,
    }
}

/// The effect of a vertex whose own evidence is contradictory on the vertices
/// that share an edge with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContradictedVertex {
    OpensNeighbors,
    StaysApart,
}

#[cfg(test)]
pub(in crate::decode) fn solve_pcurve_vertex_domains(
    constraints: &[PcurveVertexConstraint],
    fixed_points: &BTreeMap<u32, [f64; 3]>,
    analytic_domains: &BTreeMap<u32, Vec<[f64; 3]>>,
    incident_curves: &BTreeMap<u32, Vec<&CurveGeometry>>,
) -> BTreeMap<u32, [f64; 3]> {
    solve_pcurve_vertex_domains_with_authoritative_points(
        constraints,
        fixed_points,
        analytic_domains,
        incident_curves,
        &BTreeMap::new(),
        ContradictedVertex::OpensNeighbors,
    )
}

pub(super) fn solve_pcurve_vertex_domains_with_authoritative_points(
    constraints: &[PcurveVertexConstraint],
    fixed_points: &BTreeMap<u32, [f64; 3]>,
    analytic_domains: &BTreeMap<u32, Vec<[f64; 3]>>,
    incident_curves: &BTreeMap<u32, Vec<&CurveGeometry>>,
    authoritative_points: &BTreeMap<u32, [f64; 3]>,
    contradicted_vertex: ContradictedVertex,
) -> BTreeMap<u32, [f64; 3]> {
    let agree = |first: [f64; 3], second: [f64; 3]| {
        finite_model_point(first)
            .zip(finite_model_point(second))
            .is_some_and(|(first, second)| {
                model_points_agree_within(first, second, EPS_STORED_SAMPLE)
            })
    };
    let mut domains = BTreeMap::<u32, Vec<[f64; 3]>>::new();
    for (vertices, points) in constraints {
        if vertices[0] == vertices[1] {
            match domains.entry(vertices[0]) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let mut domain = Vec::new();
                    if agree(points[0], points[1]) {
                        domain.push(points[0]);
                    }
                    entry.insert(domain);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let domain = entry.get_mut();
                    if agree(points[0], points[1]) {
                        domain.retain(|candidate| agree(*candidate, points[0]));
                    } else {
                        domain.clear();
                    }
                }
            }
            continue;
        }
        for vertex in vertices {
            let domain = match domains.entry(*vertex) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let mut domain = Vec::new();
                    domain.extend_from_slice(points);
                    entry.insert(domain)
                }
            };
            domain.retain(|candidate| points.iter().any(|point| agree(*candidate, *point)));
        }
    }
    for (vertex, candidates) in analytic_domains {
        if authoritative_points.contains_key(vertex) {
            continue;
        }
        match domains.entry(*vertex) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut domain = Vec::new();
                domain.extend_from_slice(candidates);
                entry.insert(domain);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry
                    .get_mut()
                    .retain(|point| candidates.iter().any(|candidate| agree(*point, *candidate)));
            }
        }
    }
    for (vertex, point) in fixed_points {
        match domains.entry(*vertex) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                let domain = vec![*point];
                entry.insert(domain);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry
                    .get_mut()
                    .retain(|candidate| agree(*candidate, *point));
            }
        }
    }
    for (vertex, curves) in incident_curves {
        if authoritative_points.contains_key(vertex) {
            continue;
        }
        if let Some(domain) = domains.get_mut(vertex) {
            domain.retain(|candidate| {
                curves.iter().all(|curve| {
                    curve_contains_stored_sample(curve, [*candidate, *candidate], EPS_STORED_SAMPLE)
                })
            });
        }
    }
    let contradicted: BTreeSet<u32> = domains
        .iter()
        .filter(|(_, domain)| {
            contradicted_vertex == ContradictedVertex::StaysApart && domain.is_empty()
        })
        .map(|(vertex, _)| *vertex)
        .collect();
    let compatible = |first: [f64; 3], second: [f64; 3], points: [[f64; 3]; 2]| {
        (agree(first, points[0]) && agree(second, points[1]))
            || (agree(first, points[1]) && agree(second, points[0]))
    };
    let mut vertex_constraints = BTreeMap::<u32, Vec<usize>>::new();
    let mut pending = std::collections::VecDeque::new();
    for (index, (vertices, _)) in constraints.iter().enumerate() {
        if vertices[0] == vertices[1] {
            continue;
        }
        for vertex in vertices {
            vertex_constraints.entry(*vertex).or_default().push(index);
        }
        pending.push_back(index);
    }
    let mut queued = vec![true; constraints.len()];
    while let Some(index) = pending.pop_front() {
        queued[index] = false;
        let (vertices, points) = &constraints[index];
        if vertices.iter().any(|vertex| contradicted.contains(vertex)) {
            continue;
        }
        let first = domains.get(&vertices[0]).map_or(&[][..], Vec::as_slice);
        let second = domains.get(&vertices[1]).map_or(&[][..], Vec::as_slice);
        let retained_first: Vec<[f64; 3]> = first
            .iter()
            .copied()
            .filter(|candidate| {
                second
                    .iter()
                    .any(|other| compatible(*candidate, *other, *points))
            })
            .collect();
        let retained_second: Vec<[f64; 3]> = second
            .iter()
            .copied()
            .filter(|candidate| {
                first
                    .iter()
                    .any(|other| compatible(*other, *candidate, *points))
            })
            .collect();
        let changed = [
            retained_first.len() != first.len(),
            retained_second.len() != second.len(),
        ];
        domains.insert(vertices[0], retained_first);
        domains.insert(vertices[1], retained_second);
        for (vertex, changed) in vertices.iter().zip(changed) {
            if !changed {
                continue;
            }
            for other in &vertex_constraints[vertex] {
                if !queued[*other] {
                    queued[*other] = true;
                    pending.push_back(*other);
                }
            }
        }
    }
    let mut solved = BTreeMap::new();
    for (vertex, mut domain) in domains {
        domain.dedup_by(|first, second| agree(*first, *second));
        let [point] = domain.as_slice() else {
            continue;
        };
        solved.insert(vertex, *point);
    }
    solved
}

pub(super) fn native_pcurve_midpoint(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    endpoints: [[f64; 2]; 2],
    edge_points: [[f64; 3]; 2],
) -> Result<Option<[f64; 3]>, cadmpeg_core::CodecError> {
    let [first, second] = endpoints.map(|uv| {
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx, surface, uv[0], uv[1],
        ))
    });
    let ([Some(first), Some(second)], [Some(start), Some(end)]) = (
        [
            cadmpeg_ir::eval::finite_or_refusal(first?)?,
            cadmpeg_ir::eval::finite_or_refusal(second?)?,
        ],
        edge_points.map(finite_model_point),
    ) else {
        return Ok(None);
    };
    require_some!(point_pair_alignments([first, second], [start, end])
        .into_iter()
        .any(|matches| matches)
        .then_some(()));
    let point =
        match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx,
            surface,
            f64::midpoint(endpoints[0][0], endpoints[1][0]),
            f64::midpoint(endpoints[0][1], endpoints[1][1]),
        ))? {
            Ok(point) => point.get(),
            Err(failure) => require_some!(failure.non_finite()?),
        };
    Ok(Some(<[f64; 3]>::from(point)))
}

pub(in crate::decode) type NativePcurveCandidates =
    BTreeMap<(u32, u32), Vec<([[f64; 2]; 2], usize)>>;

pub(in crate::decode) fn bounded_cylinder_circle_parameter_range(
    scan: &ContainerScan<'_>,
    geometry: &mut CurveGeometry,
    faces: [u32; 2],
    (surfaces, positions): (&[Surface], &ModelSurfacePositions),
    points: [[f64; 3]; 2],
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Option<[f64; 2]> {
    if !matches!(geometry.solved(), Some(SolvedCurveGeometry::Circle(_))) {
        return None;
    }
    let mut frames = Vec::new();
    for face in faces {
        let Some(record) =
            crate::surface::unique_surface_parameter(&scan.surfaces.parameters, face)
        else {
            continue;
        };
        if record.kind() != crate::surface::SurfaceKind::Cylinder {
            continue;
        }
        let Some(surface) = positions
            .unique(surfaces, face)
            .map(|surface| source_carriers.surface_geometry(surface))
        else {
            continue;
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface else {
            continue;
        };
        if revolved_curve_pcurve(surface, geometry, 0.0).is_none() {
            continue;
        }
        let origin = <[f64; 3]>::from(cylinder.origin().get());
        let axis = <[f64; 3]>::from(*cylinder.frame().axis().as_raw());
        let u = <[f64; 3]>::from(*cylinder.frame().reference().as_raw());
        let radius = cylinder.radius().get();
        let Some(frame) =
            crate::surface::PositionalCylinderFrame::new(origin, axis, u, radius, None)
        else {
            continue;
        };
        let Some(bounds) = crate::surface::bends::parameter_bounds(&record.body, frame) else {
            continue;
        };
        frames.push((frame, bounds));
    }
    super::edges::circle_interval_in_cylinder_frames(
        geometry,
        points,
        frames,
        super::edges::CylinderIntervalTolerances {
            position_scale: EPS_AGREE,
            angle_eps: EPS_AGREE,
        },
    )
}

pub(in crate::decode) fn pcurve_backed_periodic_conic_parameter_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &mut CurveGeometry,
    incidence: (u32, [u32; 2]),
    candidates: &NativePcurveCandidates,
    (surfaces, positions): (&[Surface], &ModelSurfacePositions),
    points: [[f64; 3]; 2],
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let (curve_id, faces) = incidence;

    let mut selected = None;
    for face_id in faces {
        let Some(surface) = positions
            .unique(surfaces, face_id)
            .map(|surface| source_carriers.surface_geometry(surface))
        else {
            continue;
        };
        for (endpoints, _) in candidates.get(&(curve_id, face_id)).into_iter().flatten() {
            let Some(interior) = native_pcurve_midpoint(ctx, surface, *endpoints, points)? else {
                continue;
            };
            let candidate = require_some!(periodic_conic_edge_parameter_range(
                ctx, geometry, points, interior
            )?);
            if selected.is_some_and(|selected: [f64; 2]| {
                candidate
                    .into_iter()
                    .zip(selected)
                    .any(|(candidate, selected)| (candidate - selected).abs() > EPS_AGREE)
            }) {
                return Ok(None);
            }
            selected = Some(candidate);
        }
    }
    let Some(selected) = selected else {
        return Ok(None);
    };
    orient_periodic_conic_edge_carrier(ctx, geometry, selected, points)
}

pub(in crate::decode) fn sampled_pcurve_periodic_conic_parameter_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&crate::curve::TwoChartPcurveSamples],
    geometry: &mut CurveGeometry,
    (surfaces, positions): (&[Surface], &ModelSurfacePositions),
    points: [[f64; 3]; 2],
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let [record] = records else {
        return Ok(None);
    };
    if record.samples.len() < 3 {
        return Ok(None);
    }
    let Some(&sample) = record
        .samples
        .len()
        .checked_div(2_usize)
        .and_then(|mid| record.samples.get(mid))
    else {
        return Ok(None);
    };
    let charts = record.faces.map(|face| {
        positions
            .unique(surfaces, face)
            .map(|surface| source_carriers.surface_geometry(surface))
    });
    let interior = match charts {
        [Some(first), Some(second)] => {
            let Some([interior, twin]) = paired_points(ctx, [first, second], sample)? else {
                return Ok(None);
            };
            if !points_agree_within(interior, twin, EPS_STORED_SAMPLE) {
                return Ok(None);
            }
            interior
        }
        [Some(surface), None] => {
            let Some(point) = chart_point(ctx, surface, sample[0])? else {
                return Ok(None);
            };
            point
        }
        [None, Some(surface)] => {
            let Some(point) = chart_point(ctx, surface, sample[1])? else {
                return Ok(None);
            };
            point
        }
        [None, None] => return Ok(None),
    };
    let Some(candidate) = periodic_conic_edge_parameter_range_containing(
        geometry,
        points,
        interior,
        EPS_STORED_SAMPLE,
    ) else {
        return Ok(None);
    };
    orient_periodic_conic_edge_carrier_within(ctx, geometry, candidate, points, EPS_STORED_SAMPLE)
}

fn oriented_native_pcurve_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    endpoints: [[f64; 2]; 2],
    traversal: [[f64; 3]; 2],
) -> Result<Option<[[f64; 2]; 2]>, cadmpeg_core::CodecError> {
    let [first, second] = endpoints.map(|uv| {
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx, surface, uv[0], uv[1],
        ))
    });
    let mapped = [
        cadmpeg_ir::eval::finite_or_refusal(first?)?,
        cadmpeg_ir::eval::finite_or_refusal(second?)?,
    ];
    let ([Some(first), Some(second)], [Some(start), Some(end)]) =
        (mapped, traversal.map(finite_model_point))
    else {
        return Ok(None);
    };
    Ok(match point_pair_alignments([first, second], [start, end]) {
        [true, false] => Some(endpoints),
        [false, true] => Some([endpoints[1], endpoints[0]]),
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::decode) struct OrientedNativePcurve {
    pub(in crate::decode) endpoints: [[f64; 2]; 2],
    pub(in crate::decode) offset: usize,
}

pub(in crate::decode) fn unique_oriented_native_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    candidates: &[([[f64; 2]; 2], usize)],
    traversal: [[f64; 3]; 2],
) -> Result<Option<OrientedNativePcurve>, cadmpeg_core::CodecError> {
    let mut selected: Option<OrientedNativePcurve> = None;
    for (endpoints, offset) in candidates {
        let Some(oriented) = oriented_native_pcurve_endpoints(ctx, surface, *endpoints, traversal)?
        else {
            continue;
        };
        if let Some(previous) = selected.as_mut() {
            if oriented != previous.endpoints {
                return Ok(None);
            }
            previous.offset = previous.offset.min(*offset);
        } else {
            selected = Some(OrientedNativePcurve {
                endpoints: oriented,
                offset: *offset,
            });
        }
    }
    Ok(selected)
}

pub(in crate::decode) mod conic_samples;
pub(super) mod stated_accuracy;

#[cfg(test)]
mod carrier_fallback_tests;
#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod withheld_chart_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod evaluation_tests;
