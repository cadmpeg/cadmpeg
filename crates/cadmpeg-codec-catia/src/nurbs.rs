//! Shared NURBS, B-spline, and analytic-curve math utilities.
//!
//! Family-agnostic geometry math consumed across decode families and the
//! decode/transfer paths: knot expansion and pole counting, degree-5 jet to
//! B-spline conversion, and circular interval canonicalization.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::eval;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::edge_range::{self, within_domain};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
use cadmpeg_ir::geometry::nurbs::arc::{ArcPole, RationalArc};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError, NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};

const EPS_NURBS_GEOMETRY: f64 = 1.0e-9;

/// The allowance above one turn that IR validation admits in the range of an
/// edge. A stored angular bound has the wider
/// `ANGULAR_BOUND_TOLERANCE_RAD`.
const EPS_ADMITTED_EDGE_SWEEP: f64 = EPS_NURBS_GEOMETRY;

pub(crate) fn bounded_arc(angles: [f64; 2], domain: [f64; 2]) -> Option<RationalArc> {
    RationalArc::circular(angles, domain)
        .filter(|arc| f64::from(arc.spans()) <= crate::MAX_EXACT_ARC_SPANS)
}

/// The arc of `radius` over an interval of arc lengths.
pub(crate) fn length_arc(lengths: [f64; 2], radius: f64) -> Option<RationalArc> {
    bounded_arc(lengths.map(|length| length / radius), lengths)
}

pub(crate) fn arc_through_breaks(
    breaks: &[f64],
    angle_at: impl Fn(f64) -> f64,
) -> Option<(Vec<ArcPole>, Vec<f64>)> {
    let mut poles: Vec<ArcPole> = Vec::new();
    let mut knots: Vec<f64> = Vec::new();
    let mut spans = 0.0;
    for section in breaks.windows(2) {
        let &[start, end] = section else {
            return None;
        };
        let arc = RationalArc::circular([angle_at(start), angle_at(end)], [start, end])?;
        spans += f64::from(arc.spans());
        if spans > crate::MAX_EXACT_ARC_SPANS {
            return None;
        }
        let shared = !poles.is_empty();
        knots.pop();
        poles.extend(arc.poles().skip(usize::from(shared)));
        knots.extend(arc.knots().into_iter().skip(if shared { 3 } else { 0 }));
    }
    Some((poles, knots))
}

fn pcurve_weights_are_positive(nurbs: &PcurveNurbs) -> bool {
    match nurbs.pole_rows() {
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { .. } => true,
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points } => {
            points.iter().all(|pole| pole.weight.get() > 0.0)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum BoundedScanKind {
    Catalog,
    ObjectGraph,
    RelationDependencies,
    B5Population,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LaneRefusals {
    notes: Vec<cadmpeg_ir::report::loss::LossNote>,
    unbound_offset_supports: Vec<usize>,
    ambiguous_offset_supports: Vec<usize>,
    given_up: Vec<RefusedFrame>,
    refused: usize,
    charged: std::collections::BTreeSet<(&'static str, usize)>,
}

/// The frame of a source carrier record a reader framed, which a refusal of
/// the record gives up as a part (`catia.md`, Partial decode).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceFrame<'a> {
    pub(crate) kind: &'static str,
    pub(crate) offset: usize,
    pub(crate) bytes: &'a [u8],
}

#[derive(Debug, Clone)]
struct RefusedFrame {
    kind: &'static str,
    offset: usize,
    bytes: Vec<u8>,
    cause: cadmpeg_ir::unknown::part::Cause,
    why: cadmpeg_ir::report::loss::LossNote,
    dropped: Vec<cadmpeg_ir::ids::Identity>,
}

impl LaneRefusals {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn has_given_up_at(&self, kind: &'static str, offset: usize) -> bool {
        self.charged.contains(&(kind, offset))
    }

    pub(crate) fn take_notes(&mut self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        self.refused = 0;
        let mut notes = std::mem::take(&mut self.notes);
        let unbound = std::mem::take(&mut self.unbound_offset_supports);
        if let Some(&first) = unbound.first() {
            notes.push(
                crate::loss::CatiaLossCode::GeometryOffsetSupportUnbound.note(format!(
                    "{} offset surface record(s), the first at byte {first}, are not transferred: \
                     the support is not a carrier that the offset applies to.",
                    unbound.len()
                )),
            );
        }
        let ambiguous = std::mem::take(&mut self.ambiguous_offset_supports);
        if let Some(&first) = ambiguous.first() {
            notes.push(
                crate::loss::CatiaLossCode::GeometryOffsetSupportUnbound.note(format!(
                    "{} offset surface record(s), the first at byte {first}, are not transferred: \
                     more than one spline carrier matches the parameter box.",
                    ambiguous.len()
                )),
            );
        }
        notes
    }

    pub(crate) fn extend(
        &mut self,
        notes: impl IntoIterator<Item = cadmpeg_ir::report::loss::LossNote>,
    ) {
        self.notes.extend(notes);
    }

    pub(crate) fn repeat(&mut self, read: &Self) {
        self.notes.extend_from_slice(&read.notes);
        self.unbound_offset_supports
            .extend_from_slice(&read.unbound_offset_supports);
        self.ambiguous_offset_supports
            .extend_from_slice(&read.ambiguous_offset_supports);
        if let Some(next) = self.refused.checked_add(read.refused) {
            self.refused = next;
        }
        for frame in &read.given_up {
            if self.charged.insert((frame.kind, frame.offset)) {
                self.given_up.push(frame.clone());
            }
        }
    }

    pub(crate) fn note_count(&self) -> usize {
        [
            self.notes.len(),
            self.refused,
            usize::from(!self.unbound_offset_supports.is_empty()),
            usize::from(!self.ambiguous_offset_supports.is_empty()),
        ]
        .into_iter()
        .sum()
    }

    pub(crate) fn take_given_up(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        image: Option<&cadmpeg_ir::ids::Identity>,
    ) -> Result<Vec<cadmpeg_ir::unknown::part::GivenUpPart>, cadmpeg_core::CodecError> {
        use cadmpeg_ir::unknown::part::{DecodeParts, Part};
        std::mem::take(&mut self.given_up)
            .into_iter()
            .map(|frame| {
                let part = Part::at(
                    "catia",
                    frame.kind,
                    cadmpeg_core::decode::u64_from_index(frame.offset),
                    &frame.bytes,
                    [cadmpeg_core::decode::ArenaClass::Model],
                )
                .dropping(frame.dropped);
                ctx.give_up_part(
                    match image {
                        Some(image) => part.contained_in(image.clone()).digest_only(),
                        None => part,
                    },
                    frame.cause,
                    cadmpeg_core::CodecError::malformed(format_args!(
                        "{}: {}",
                        frame.why.code, frame.why.message
                    )),
                )
            })
            .collect()
    }

    pub(crate) fn give_up(
        &mut self,
        frame: SourceFrame<'_>,
        cause: cadmpeg_ir::unknown::part::Cause,
        why: cadmpeg_ir::report::loss::LossNote,
    ) {
        if let Some(next) = self.refused.checked_add(1) {
            self.refused = next;
        }
        if self.charged.insert((frame.kind, frame.offset)) {
            self.given_up.push(RefusedFrame {
                kind: frame.kind,
                offset: frame.offset,
                bytes: frame.bytes.to_vec(),
                cause,
                why,
                dropped: Vec::new(),
            });
        }
    }

    pub(crate) fn holds(&self, kind: &str, offset: usize) -> bool {
        self.given_up
            .iter()
            .any(|frame| frame.kind == kind && frame.offset == offset)
    }

    pub(crate) fn drop_with(
        &mut self,
        kind: &str,
        offset: usize,
        records: impl IntoIterator<Item = cadmpeg_ir::ids::Identity>,
    ) {
        if let Some(frame) = self
            .given_up
            .iter_mut()
            .find(|frame| frame.kind == kind && frame.offset == offset)
        {
            frame.dropped.extend(records);
        }
    }

    pub(crate) fn push_note(
        &mut self,
        code: crate::loss::CatiaLossCode,
        message: impl Into<String>,
    ) {
        self.notes.push(code.note(message));
    }

    pub(crate) fn push_counted(
        &mut self,
        code: crate::loss::CatiaLossCode,
        count: u64,
        message: impl Into<String>,
    ) {
        self.notes.push(code.note(message).with_count(count));
    }

    pub(crate) fn push_bounded(&mut self, kind: BoundedScanKind, count: usize, limit: usize) {
        if count == 0 {
            return;
        }
        let (code, subject, unit, skipped) = match kind {
            BoundedScanKind::Catalog => (
                crate::loss::CatiaLossCode::SourceCatalogScanBounded,
                "The 7C02 catalog scan",
                "walked entry bytes per input byte",
                "later catalog candidates were not read, and the object classes they name stay unresolved",
            ),
            BoundedScanKind::ObjectGraph => (
                crate::loss::CatiaLossCode::SourceObjectGraphScanBounded,
                "The 7C08 object-graph scan",
                "walked record bytes per input byte",
                "later object-graph candidates were not read, and the features they state are absent",
            ),
            BoundedScanKind::RelationDependencies => (
                crate::loss::CatiaLossCode::HistoryRelationDependenciesBounded,
                "The relation parameter dependencies",
                "kept text bytes per input byte",
                "relations keep no parameter dependencies, and their expression symbols stay unresolved",
            ),
            BoundedScanKind::B5Population => (
                crate::loss::CatiaLossCode::TopologyB5PopulationBounded,
                "The B5 topology populations of one object stream",
                "attached geometry bytes per stream byte",
                "topology runs were read without the isolated geometry frames they reference, and those surfaces stay unresolved for them",
            ),
        };
        self.push_note(
            code,
            format!("{subject} reached its bound of {limit} {unit}; {count} {skipped}."),
        );
    }

    pub(crate) fn push_pcurve_circle_plane_mismatch(&mut self, source_offset: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryPcurveCirclePlaneMismatch.note(format!(
                "Withheld a derived spherical pcurve at source offset {source_offset}: its midpoint leaves the edge circle plane"
            ))
            .about(source_offset),
        );
    }

    /// Limit ordinals that do not fit the profile curve of the swept surface
    /// at `source_offset`. `kept` says that a wrapper range gives the limits.
    pub(crate) fn push_profile_limit_ordinals_unread(&mut self, source_offset: usize, kept: bool) {
        let outcome = if kept {
            "its limits are the range of the profile wrapper"
        } else {
            "no other stated range gives its limits, so the surface is not transferred"
        };
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryProfileLimitOrdinalsUnread
                .note(format!(
                    "The swept surface at source offset {source_offset} states profile limit ordinals that do not fit its profile curve; {outcome}."
                ))
                .about(source_offset),
        );
    }

    pub(crate) fn push_referenced_rolling_construction(&mut self, source_offset: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryRollingConstructionReadingInferred, format!(
                "At source offset {source_offset}, inferred a rolling chart from the eight resolved construction references; construction controls and reference roles remain unassigned."
            ));
    }

    pub(crate) fn push_rolling_offset_reading(&mut self, source_offset: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryRollingOffsetReadingInferred, format!(
                "At source offset {source_offset}, inferred offset signs from the native rolling result rails at each support layer."
            ));
    }

    pub(crate) fn push_pcurve_terminal_reading(&mut self, source_offset: usize, control: u32) {
        self.push_note(crate::loss::CatiaLossCode::GeometryPcurveTerminalReadingInferred, format!(
                "At source offset {source_offset}, retained the stored padded pcurve with terminal control {control}; the control's geometric role remains unassigned."
            ));
    }

    pub(crate) fn push_ruled_sheet_extension(
        &mut self,
        face: usize,
        original: [f64; 2],
        recovered: [f64; 2],
        max_extension_mm: f64,
        from_face_bounds: bool,
    ) {
        let reading = if from_face_bounds {
            "selected the outer-loop"
        } else {
            "inferred"
        };
        self.push_note(crate::loss::CatiaLossCode::GeometryRuledSheetExtended, format!(
                "For emitted sheet face at source offset {face}, {reading} ruled V window [{}, {}] from stored window [{}, {}]; largest extension {max_extension_mm:.9} mm.",
                recovered[0], recovered[1], original[0], original[1],
            ));
    }

    /// Takes back the notes of [`Self::push_pcurve_circle_plane_mismatch`] for
    /// the support at `source_offset`.
    pub(crate) fn remove_pcurve_circle_plane_mismatch(&mut self, source_offset: usize) {
        cadmpeg_ir::report::loss::withdraw(
            &mut self.notes,
            &crate::loss::CatiaLossCode::GeometryPcurveCirclePlaneMismatch.kind(),
            source_offset,
        );
    }

    pub(crate) fn push_body_selection_unresolved(&mut self) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyBodySelectionUnresolved,
            "The stored visible-body list did not resolve uniquely to body allocations; decoded rosters remain available as neutral subsets.",
        );
    }

    pub(crate) fn push_unselected_bodies_retained(&mut self, excluded: usize, stream_kind: &str) {
        if excluded == 0 {
            return;
        }
        let mut note = crate::loss::CatiaLossCode::TopologyUnselectedBodiesRetained.note(format!(
            "{excluded} {stream_kind} body group(s) are not named by the visible-body list and were omitted (assumed to be an earlier state or a hidden body); the native records stay retained."
        ));
        if let Ok(count) = u64::try_from(excluded) {
            note = note.with_count(count);
        }
        self.notes.push(note);
    }

    pub(crate) fn push_annotation_collision(
        &mut self,
        error: &cadmpeg_ir::annotations::AnnotationIdentityCollision,
    ) {
        self.push_note(
            crate::loss::CatiaLossCode::SourceAnnotationCollision,
            format!("{error}"),
        );
    }

    pub(crate) fn push_zero_entity_candidates_bounded(&mut self, limit: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyZeroEntityCandidatesBounded,
            format!(
                "The zero-entity endpoint candidate search reached its bound of {limit} \
                 operations; the endpoint-pair or endpoint-locus candidates it cut short are not \
                 retained."
            ),
        );
    }

    pub(crate) fn push_zero_entity_closed_edges_assumed(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.push_counted(
            crate::loss::CatiaLossCode::TopologyZeroEntityClosedEdgeAssumed,
            cadmpeg_core::decode::u64_from_index(count),
            format!(
                "{count} zero-entity edge(s) have one vertex owner for both uses and are read as \
                 closed edges, on the reader's assumption."
            ),
        );
    }

    pub(crate) fn push_owned_patch_sense_inferred(&mut self, count: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyOwnedPatchSenseInferred, format!(
                "Inferred the face sense of {count} non-rolling-ball sheet faces from their roster member bits and carrier chart parity."
            ));
    }

    pub(crate) fn push_sampled_endpoint_station_inferred(
        &mut self,
        incidence: impl std::fmt::Display,
        map: impl std::fmt::Display,
        parameter: f64,
    ) {
        self.push_once(
            crate::loss::CatiaLossCode::TopologyEndpointStationReadingInferred.note(format!(
                "For incidence {incidence} and map {map}, interpolated endpoint parameter {parameter} between adjacent native map samples."
            )),
        );
    }

    pub(crate) fn push_sheet_surface_fitted(
        &mut self,
        rolling_ball: usize,
        offset: usize,
        ruled: usize,
        extrusion: usize,
    ) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometrySheetSurfaceFitted,
            format!(
                "Transferred fitted B-spline surfaces for {rolling_ball} rolling-ball, {offset} offset, {ruled} ruled, and {extrusion} extrusion sheet faces. The fits use sampled geometric checks."
            ),
        );
    }

    pub(crate) fn push_surface_extrapolation_not_transferred(
        &mut self,
        source: usize,
        descriptors: [(u32, Option<u32>); 2],
        flags: [u8; 3],
        continuation: &[f64],
    ) {
        self.push_note(crate::loss::CatiaLossCode::GeometrySurfaceExtrapolationNotTransferred, format!(
            "For surface record at offset {source}, extrapolation descriptors {descriptors:?}, flags {flags:?}, and continuation values {continuation:?} remain outside the neutral NURBS carrier."
        ));
    }

    pub(crate) fn push_surface_parameters_not_transferred(
        &mut self,
        source: usize,
        parameters: [f64; 8],
    ) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred,
            format!(
                "Surface record at offset {source}: local U limits {:?}, local V limits {:?}, and affine map coefficients {:?} are omitted from the neutral NURBS carrier, which retains its full knot domains.",
                &parameters[..2], &parameters[2..4], &parameters[4..],
            ),
        );
    }

    pub(crate) fn push_plane_bounds_not_transferred(&mut self, face: usize, bounds: [[f64; 2]; 2]) {
        self.push_note(crate::loss::CatiaLossCode::GeometryPlaneBoundsNotTransferred, format!(
            "The plane carrier for emitted native face {face} retains its origin and axes; native chart bounds {bounds:?} are omitted from the neutral plane support."
        ));
    }

    pub(crate) fn push_surface_weights_inferred(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometrySurfaceWeightsInferred, format!(
            "For the rational A5 surface at offset {source}, interpreted extended row controls as reflected-column masks and command-05 leading repeats; these control meanings are inferred."
        ));
    }

    pub(crate) fn push_surface_weight_grid_inferred(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometrySurfaceWeightGridInferred, format!(
            "NURBS surface at offset {source} uses an unmarked weight grid or terminal suffix 01 00 01 00 07 01."
        ));
    }

    pub(crate) fn push_nurbs_interiors_inferred(
        &mut self,
        source: usize,
        [u, v]: [Option<u32>; 2],
    ) {
        use crate::loss::CatiaLossCode;
        for degree in [u, v.filter(|_| v != u)].into_iter().flatten() {
            let code = if degree == 4 {
                CatiaLossCode::GeometryNurbsDegree4InteriorInferred
            } else {
                CatiaLossCode::GeometryNurbsInteriorMultiplicityInferred
            };
            let interior = degree
                .checked_sub(2)
                .map_or_else(|| "unknown".to_owned(), |value| value.to_string());
            self.push_note(code, format!(
                "NURBS surface at offset {source} expands a degree-{degree} multi-span axis with interior multiplicity {interior}."
            ));
        }
    }

    pub(crate) fn push_plane_pcurve_projected(&mut self, source: usize, gap: f64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryPlanePcurveProjected, format!(
            "Projected the class-18 model curve at offset {source} onto its compatible plane. Positive rational weights bound the lift discrepancy by the largest control-point distance, {gap:.9} mm."
        ));
    }

    pub(crate) fn push_parameter_map_pcurve_accuracy(&mut self, source: usize, tolerance: f64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred, format!(
                "Interpreted class-25 fit tolerance {tolerance} as a model-space bound in mm for the stored plane pcurve at offset {source}; retained its class-20 geometry and the class-18 model curve."
            ));
    }

    pub(crate) fn push_surface_copy_assumed(&mut self, source: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometrySurfaceCopyAssumed,
            format!(
                "Applied an affine class-3d copy transform to the base surface at offset {source}."
            ),
        );
    }

    pub(crate) fn push_surface_copy_unresolved(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometrySurfaceCopyUnresolved, format!(
                "The class-3d surface copy at offset {source} is not transferred: its base is not a spline surface."
            ));
    }

    pub(crate) fn push_face_roster_unresolved(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyFaceRosterUnresolved, format!(
                "The face roster of the body record at offset {source} does not resolve. Its face senses and body membership are not transferred."
            ));
    }

    pub(crate) fn push_directrix_curve_fitted(
        &mut self,
        role: &'static str,
        locator_kind: &'static str,
        locator: u64,
        max_error_mm: f64,
        surface_kind: &'static str,
    ) {
        self.push_note(crate::loss::CatiaLossCode::GeometryDirectrixCurveFitted, format!(
                "Fitted the non-exact {role} on a {surface_kind} carrier at {locator_kind} {locator}; measured max distance {max_error_mm:.6} mm."
            ));
    }

    pub(crate) fn push_conic_branch_bounds_inferred(&mut self, source: usize, gap: f64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred, format!(
                "For conic support at offset {source}, used agreeing cylinder AABB-center azimuth witnesses and inferred the ellipse branch with smaller extrema discrepancy in each contradicting incident face box; largest stored-box excess {gap:.9} mm."
            ));
    }

    pub(crate) fn push_circle_branch_bounds_inferred(&mut self, source: usize, gap: f64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred, format!(
                "For conic edge support at offset {source}, selected the unambiguous branch whose extrema exceed incident face bounds beyond the standard roundoff allowance; raw stored-box excess {gap:.9} mm."
            ));
    }

    pub(crate) fn push_sphere_meridian_inferred(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred, format!(
                "For the great circle at offset {source} between two faces of one sphere, used the plane that the boxes of both faces give."
            ));
    }

    pub(crate) fn push_conic_branch_unresolved(&mut self, edges: u64) {
        self.push_counted(
            crate::loss::CatiaLossCode::GeometryConicBranchUnresolved,
            edges,
            format!(
                "{edges} standard circular or elliptic edge(s) keep the full carrier without an interval: no stored witness selects one of the two arcs between the endpoints."
            ),
        );
    }

    pub(crate) fn push_antipodal_semicircle_inferred(&mut self, source: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryAntipodalSemicircleInferred, format!(
                "For antipodal circular edge support at offset {source}, adjacent-face bounds did not distinguish the two semicircles; assigned the positive semicircle from loop ordering."
            ));
    }

    pub(crate) fn push_plane_normal_inferred(&mut self, target: u32, pos: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryPlaneNormalInferred, format!(
                "For standard plane surface {target:#x} at offset {pos}, inferred the axis-aligned normal sign from zero-thickness face bounds relative to the part AABB center."
            ));
    }

    pub(crate) fn push_allocation_reference_reading(
        &mut self,
        source: usize,
        record: usize,
        value: u32,
        start: Option<usize>,
        end: Option<usize>,
    ) {
        let target = |position: Option<usize>| {
            position.map_or_else(|| "none".to_owned(), |position| position.to_string())
        };
        let reading = if end.is_some() {
            "allocation-end"
        } else {
            "slot-start fallback"
        };
        let selected = target(end.or(start));
        let start = target(start);
        let end = target(end);
        self.push_note(crate::loss::CatiaLossCode::SourceAllocationReferenceReadingInferred, format!(
                "Logical source {source}, allocation record at byte {record}: selected {reading} target {selected} for reference {value}; slot-start target {start}, allocation-end target {end}."
            ));
    }

    pub(crate) fn push_unresolved_5f_carrier(&mut self, tag: u64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryUnresolvedCarriers, format!(
                "Left standard face carrier {tag:#x} unknown because its class-0x5f face node does not name one surface."
            ));
    }

    pub(crate) fn push_repeated_owner_slot_inferred(&mut self, rows: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyRepeatedOwnerSlotInferred, format!(
                "Selected the second owner face of {rows} standard edge row(s) that repeat one face without one opposite run through the points of the row."
            ));
    }

    pub(crate) fn push_coincident_vertex_fan_inferred(&mut self, vertices: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyCoincidentVertexFanInferred, format!(
                "Told {vertices} standard vertex row(s) that share a stored coordinate apart by the faces around each vertex."
            ));
    }

    pub(crate) fn push_table_vertex_tolerance_relaxed(
        &mut self,
        vertices: usize,
        tolerance_mm: f64,
    ) {
        self.push_note(crate::loss::CatiaLossCode::TopologyTableVertexToleranceRelaxed, format!(
                "Selected {vertices} standard vertex coordinate(s) from visualization-point entries within the widened {tolerance_mm} mm tolerance."
            ));
    }

    pub(crate) fn push_stored_boundary_open(&mut self, faces: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyStoredBoundaryOpen, format!(
                "Transferred {faces} standard face(s) without a loop, because their edge rows and their display boundary do not close."
            ));
    }

    pub(crate) fn push_boundary_run_row_inferred(&mut self, runs: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyBoundaryRunRowInferred, format!(
                "Gave {runs} display boundary run(s) the only standard edge row between their ends, although the points between the ends differ."
            ));
    }

    pub(crate) fn push_nested_spine_withheld(
        &mut self,
        e5_faces: usize,
        faces: usize,
        cause: &str,
    ) {
        self.push_note(crate::loss::CatiaLossCode::TopologyE5NestedSpineWithheld, format!(
                "The E5 result is incomplete and has {e5_faces} face(s). The nested FBB population decodes {faces} face(s) that are withheld, because {cause}."
            ));
    }

    pub(crate) fn push_empty_trim_packet_assumed(&mut self, faces: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyEmptyTrimPacketAssumed, format!(
                "Read {faces} trim packet(s) without handles as standard faces without display triangles."
            ));
    }

    pub(crate) fn push_boundary_direction_assumed(&mut self, boundaries: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed, format!(
                "{boundaries} standard face boundary(ies) close in both directions and no stored use directs them; each runs with its first edge row."
            ));
    }

    pub(crate) fn push_axial_line_sign_assumed(&mut self, source_offset: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed, format!(
                "The axial parameter line at byte {source_offset} omits its direction sign and carrier bounds admit both readings; the positive direction was assumed."
            ));
    }

    pub(crate) fn push_surface_wrapper_assumed(&mut self, source_offset: usize, class: u8) {
        self.push_note(crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed, format!(
                "The class-{class:02x} surface wrapper at byte {source_offset} does not match a documented grammar; its first reference was followed."
            ));
    }

    pub(crate) fn push_planar_circle_vertex_refined(
        &mut self,
        vertices: usize,
        max_displacement_mm: f64,
    ) {
        self.push_note(crate::loss::CatiaLossCode::GeometryPlanarCircleVertexRefined, format!(
                "Snapped {vertices} planar circle-circle intersection vertex/vertices from stored `05 08 01` positions; maximum displacement {max_displacement_mm:.9} mm."
            ));
    }

    pub(crate) fn push_revolution_winding_pcurves_dropped(&mut self, uses: usize) {
        self.push_note(crate::loss::CatiaLossCode::GeometryRevolutionWindingPcurvesDropped, format!(
                "Discarded {uses} non-planar coedge pcurve use(s) after revolution wire winding flipped their edge arc intervals."
            ));
    }

    pub(crate) fn push_closed_shell_solid_inferred(&mut self, solids: usize) {
        self.push_note(crate::loss::CatiaLossCode::TopologyClosedShellSolidInferred, format!(
                "Promoted {solids} closed manifold owned-patch shell(s) to solid body kind without an explicit native body-kind enum."
            ));
    }

    pub(crate) fn push_sheet_boundary_recovery(
        &mut self,
        code: crate::loss::CatiaLossCode,
        faces: usize,
        max_gap_mm: f64,
    ) {
        let choice = match code {
            crate::loss::CatiaLossCode::GeometryRollingSheetExtended => "Extended the stored transverse rolling section within 0.01 in parameter space and 0.005 mm in model space",
            crate::loss::CatiaLossCode::GeometrySplineEndpointReadingInferred => "Paired a primary spline station with its neighboring mapped full-domain endpoint and bounded the common vertex against both lifted ends at the model fit tolerance",
            crate::loss::CatiaLossCode::TopologyAffineVertexReconciled => "Chose corroborated affine stations and reconciled incident fitted vertex positions",
            crate::loss::CatiaLossCode::GeometrySphericalStationReadingInferred => "Chose independently witnessed split vertices over indirect reflected-circle endpoints while retaining explicit primary stations",
            crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred => "Interpreted the parameter-map fit tolerance as a model-space bound in mm for corroborated planar shared-edge lifts, added the model gap, and retained the inferred bound as edge accuracy",
            _ => return,
        };
        self.push_note(code, format!("{choice} on {faces} emitted sheet faces; largest sampled discrepancy {max_gap_mm:.9} mm."));
    }

    pub(crate) fn push_rolling_ball_rails_adjusted(&mut self, faces: usize, max_shift_mm: f64) {
        self.push_note(crate::loss::CatiaLossCode::GeometryRollingBallRailsAdjusted, format!(
            "Fitted {faces} rolling-ball sheet faces after moving rail points onto the construction radius. The largest rail-point movement was {max_shift_mm} mm."
        ));
    }

    /// Push `note` unless the notes hold an equal one.
    fn push_once(&mut self, note: cadmpeg_ir::report::loss::LossNote) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    pub(crate) fn push_rolling_ball_chord_angles(&mut self, object_id: u32, stations: usize) {
        let note = crate::loss::CatiaLossCode::GeometryRollingBallAngleAssumed.note(format!(
            "{stations} station(s) of the rolling-ball jet of object {object_id:#x} state angle \
             zero while a chord separates their rails; the chord gives the angle."
        ));
        self.push_once(note);
    }

    /// State once that the rolling-ball jet `object_id` is read from the
    /// `u32le` form of its record.
    pub(crate) fn push_rolling_ball_wide_form(&mut self, object_id: u32) {
        let note = crate::loss::CatiaLossCode::GeometryRollingBallWideFormAssumed.note(format!(
            "The rolling-ball jet of object {object_id:#x} is read from a record that states its \
             integers as u32."
        ));
        self.push_once(note);
    }

    pub(crate) fn push_sampled_map_profile(&mut self, source: usize) {
        let note = crate::loss::CatiaLossCode::GeometrySampledMapProfileAssumed.note(format!(
            "A swept surface names the sampled parameter map at offset {source} as its profile; \
             the first curve of the map is the profile."
        ));
        self.push_once(note);
    }

    pub(crate) fn push_rolling_tail_flag_inferred(&mut self, source: usize) {
        let note = crate::loss::CatiaLossCode::GeometryRollingTailFlagInferred.note(format!(
            "A rolling-ball tail at offset {source} states an inner-limit flag that disagrees with \
             its maximal U limits and knot range; the consistent limits are kept."
        ));
        self.push_once(note);
    }

    pub(crate) fn push_sheet_patch_search_bounded(
        &mut self,
        search: &str,
        limit: usize,
        unit: &str,
    ) {
        self.push_note(crate::loss::CatiaLossCode::TopologySheetPatchSearchBounded, format!(
                "The {search} reached its work bound of {limit} {unit}. Later candidates were skipped."
            ));
    }

    pub(crate) fn push_object_head_form_assumed(&mut self, assumed_heads: usize) {
        if assumed_heads == 0 {
            return;
        }
        self.push_note(
            crate::loss::CatiaLossCode::HistoryObjectHeadFormAssumed,
            format!(
                "{assumed_heads} object head(s) have two readings, and no other head of the \
                 document settles the form; they are read as the form of most other heads, or \
                 else as marked heads.",
            ),
        );
    }

    pub(crate) fn push_entity_tables_unread(&mut self, unread: usize) {
        if unread == 0 {
            return;
        }
        self.push_note(
            crate::loss::CatiaLossCode::HistoryEntityTablesUnread,
            format!(
                "{unread} entity table(s) before an object graph have no single reading of their \
                 entity identities; the graph keeps its object records without the entities, \
                 and the features that the entities define are absent.",
            ),
        );
    }

    pub(crate) fn push_a5_charts_unread(&mut self, unread: usize) {
        if unread == 0 {
            return;
        }
        self.push_counted(
            crate::loss::CatiaLossCode::GeometryA5ChartUnread,
            cadmpeg_core::decode::u64_from_index(unread),
            format!(
                "{unread} A5 surface chart(s) have a side that does not read; the faces on \
                 those surfaces cannot take the carrier from the chart bounds.",
            ),
        );
    }

    pub(crate) fn push_value_block_catalogs_unread(&mut self, unread: usize) {
        if unread == 0 {
            return;
        }
        self.push_note(
            crate::loss::CatiaLossCode::SourceValueBlockCatalogUnread,
            format!(
                "{unread} value block(s) have no readable schema catalog directly after them; \
                 their values are absent.",
            ),
        );
    }

    pub(crate) fn push_edge_curves_unreversed(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.push_counted(
            crate::loss::CatiaLossCode::GeometryEdgeCurveNotTransferred,
            cadmpeg_core::decode::u64_from_index(count),
            format!(
                "{count} stored edge curve(s) have no orientation on their coedges; each is \
                 transferred as an unknown curve without its procedural construction."
            ),
        );
    }

    pub(crate) fn push_edge_runs_unread(&mut self, unread: usize) {
        if unread == 0 {
            return;
        }
        self.push_note(
            crate::loss::CatiaLossCode::TopologyConsolidatedEdgeRunUnread,
            format!(
                "{unread} consolidated edge run(s) lack typed side uses, or readable and agreeing \
                 pcurves and parameters, and are absent from the edge-run table.",
            ),
        );
    }

    /// One report for each class-`30` record.
    pub(crate) fn push_b5_cone_offset(&mut self, surface_object_id: u32) {
        let object = cadmpeg_core::decode::index_from_u32(surface_object_id);
        if self.charged.insert(("b5-cone-offset", object)) {
            self.push_note(
                crate::loss::CatiaLossCode::GeometryB5ConeOffsetNotTransferred,
                format!(
                    "B5 surface #{surface_object_id} is a cone that a class-30 record offsets from \
                     another surface. The cone is transferred without its offset construction."
                ),
            );
        }
    }

    pub(crate) fn push_planar_boundary_bounded(&mut self, first_loop: &str, points: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyPlanarBoundaryBounded,
            format!(
                "The face with loop {first_loop} states {points} boundary points, past \
                 the bound of {} points for classifying loops by containment; its outer and \
                 inner loops stay unclassified.",
                crate::boundary_roles::MAX_PLANAR_BOUNDARY_POINTS
            ),
        );
    }

    pub(crate) fn push_b5_graph_ambiguous(&mut self, graphs: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyB5GraphAmbiguous,
            format!(
                "One object stream holds {graphs} B5 topology graphs and does not state which one \
                 is the part. None of them is selected."
            ),
        );
    }

    pub(crate) fn push_b5_implicit_pcurves_ambiguous(&mut self, count: usize) {
        self.push_counted(
            crate::loss::CatiaLossCode::TopologyB5GraphAmbiguous,
            cadmpeg_core::decode::u64_from_index(count),
            format!(
                "{count} implicit B5 pcurve(s) bind to more than one surface and were dropped."
            ),
        );
    }

    pub(crate) fn push_surface_resolution_bounded(&mut self, passes: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyObjectStreamWorkSliceExhausted,
            format!(
                "The surfaces of one object stream name each other in a chain that the bound \
                 of {passes} passes over its records does not resolve; the surfaces after the \
                 bound stay unresolved."
            ),
        );
    }

    pub(crate) fn push_standard_search_bounded(&mut self, detail: impl std::fmt::Display) {
        self.push_note(
            crate::loss::CatiaLossCode::TopologyStandardSearchBounded,
            detail.to_string(),
        );
    }

    pub(crate) fn push_e5_vertex_tie(&mut self, vertex: u32) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyE5VertexTie.note(format!(
                "Equal numbers of faces place E5 vertex {vertex} at different points. The vertex \
                 takes the point of the lowest face record, and a face that misses that point \
                 keeps its boundary without a surface."
            )),
        );
    }

    fn push(
        &mut self,
        record: impl std::fmt::Display,
        error: &cadmpeg_ir::geometry::nurbs::NurbsError,
    ) {
        self.notes.push(lane_refusal_note(record, error));
    }

    pub(crate) fn push_solver(&mut self, record: impl std::fmt::Display, detail: &str) {
        let note = crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.note(format!(
            "A CATIA carrier record states lanes the reader cannot lower: {record} {detail}"
        ));
        self.push_once(note);
    }

    pub(crate) fn push_offset_supports_unbound(&mut self, source_offsets: &[usize]) {
        self.unbound_offset_supports
            .extend_from_slice(source_offsets);
    }

    pub(crate) fn push_offset_supports_ambiguous(&mut self, source_offsets: &[usize]) {
        self.ambiguous_offset_supports
            .extend_from_slice(source_offsets);
    }

    /// Withdraws previously recorded unbound or ambiguous offset records that
    /// were later bound through another route (for example, the allocation
    /// journal).
    pub(crate) fn remove_offset_supports_unbound(
        &mut self,
        bound_offsets: &std::collections::HashSet<usize>,
    ) {
        self.unbound_offset_supports
            .retain(|offset| !bound_offsets.contains(offset));
        self.ambiguous_offset_supports
            .retain(|offset| !bound_offsets.contains(offset));
    }

    pub(crate) fn push_offset_result_class_disagrees(&mut self, source_offset: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometryOffsetResultClassDisagrees,
            format!(
                "The offset surface record at byte {source_offset} names a result record of \
                 another class than it states. The surface is the offset of its support."
            ),
        );
    }

    pub(crate) fn push_free_curve_limits(&mut self, source_offset: usize) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometryParameterRangeInvalid,
            format!(
                "The limits of the spline record at source offset {source_offset} do not \
                 select an increasing range of its knots. Its curve has no wire edge."
            ),
        );
    }

    fn push_range(&mut self, record: impl std::fmt::Display, range: [f64; 2]) {
        self.push_note(
            crate::loss::CatiaLossCode::GeometryParameterRangeInvalid,
            format!(
                "A CATIA record states a parameter range the reader refuses: \
             {record} states [{}, {}]",
                range[0], range[1]
            ),
        );
    }
}

fn lane_refusal_note(
    record: impl std::fmt::Display,
    error: &cadmpeg_ir::geometry::nurbs::NurbsError,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.note(format!(
        "A CATIA carrier record states lanes the IR carrier refuses: {record} states {error}"
    ))
}

fn readable_range(range: [f64; 2], strict: bool, refusal: &mut LaneRefusals, record: &str) -> bool {
    let ordered = if strict {
        range[0] < range[1]
    } else {
        range[0] <= range[1]
    };
    if range.into_iter().all(f64::is_finite) && ordered {
        return true;
    }
    refusal.push_range(record, range);
    false
}

pub(crate) fn note_refusal<T>(
    result: Result<T, cadmpeg_ir::geometry::nurbs::NurbsError>,
    refusal: &mut LaneRefusals,
    record: impl std::fmt::Display,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            refusal.push(record, &error);
            None
        }
    }
}

pub(crate) fn give_up_refused<T>(
    result: Result<T, cadmpeg_ir::geometry::nurbs::NurbsError>,
    refusal: &mut LaneRefusals,
    record: impl std::fmt::Display,
    frame: SourceFrame<'_>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            let cause = match error {
                NurbsError::NonFinitePole { .. } | NurbsError::UnusableWeight { .. } => {
                    cadmpeg_ir::unknown::part::Cause::Unreadable
                }
                _ => cadmpeg_ir::unknown::part::Cause::Undecoded,
            };
            refusal.give_up(frame, cause, lane_refusal_note(record, &error));
            None
        }
    }
}

pub(crate) enum SurfaceWeights {
    Raw(Vec<f64>),
    Checked(Vec<cadmpeg_ir::scalar::NonZeroReal>),
}

pub(crate) fn read_surface_poles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: &mut cadmpeg_core::decode::View<'_>,
    count: usize,
    tag: &'static str,
) -> Result<Option<Vec<Point3>>, cadmpeg_core::CodecError> {
    let mut poles = ctx.alloc_filled(count, Point3::new(0.0, 0.0, 0.0), tag)?;
    for slot in &mut poles {
        let (Some(x), Some(y), Some(z)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        *slot = Point3::new(x, y, z);
    }
    Ok(Some(poles))
}

pub(crate) fn read_surface_weights(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: &mut cadmpeg_core::decode::View<'_>,
    count: usize,
    tag: &'static str,
) -> Result<Option<Vec<f64>>, cadmpeg_core::CodecError> {
    let mut weights = ctx.alloc_filled(count, 0.0_f64, tag)?;
    for slot in &mut weights {
        let Some(weight) = view.f64_le() else {
            return Ok(None);
        };
        *slot = weight;
    }
    Ok(Some(weights))
}

fn grid_rows<T>(values: Vec<T>, row_len: usize) -> Result<Vec<Vec<T>>, cadmpeg_core::CodecError> {
    if row_len == 0 || !values.len().is_multiple_of(row_len) {
        return Err(cadmpeg_core::CodecError::malformed(
            "CATIA NURBS pole grid is ragged",
        ));
    }
    let capacity = values
        .len()
        .checked_div(row_len)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("CATIA NURBS pole grid is ragged"))?;
    let mut rows = Vec::with_capacity(capacity);
    let mut iter = values.into_iter();
    while iter.len() > 0 {
        rows.push(iter.by_ref().take(row_len).collect());
    }
    Ok(rows)
}

pub(crate) fn assemble_nurbs_surface(
    [u, v]: [cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis; 2],
    v_count: usize,
    (poles, weights): (Vec<Point3>, Option<SurfaceWeights>),
    field_prefix: &str,
    refusal: &mut LaneRefusals,
    record: &dyn std::fmt::Display,
    give_up: Option<SourceFrame<'_>>,
) -> Result<Option<NurbsSurface>, cadmpeg_core::CodecError> {
    let checked = finite_poles(&format!("{field_prefix} poles"), poles).and_then(|poles| {
        let weights = match weights {
            Some(SurfaceWeights::Raw(raw)) => {
                Some(usable_weights(&format!("{field_prefix} weights"), raw)?)
            }
            Some(SurfaceWeights::Checked(checked)) => Some(checked),
            None => None,
        };
        Ok((poles, weights))
    });
    let result = match checked {
        Ok((poles, weights)) => {
            let pole_rows = grid_rows(poles, v_count)?;
            let weight_rows = weights
                .map(|weights| grid_rows(weights, v_count))
                .transpose()?;
            NurbsSurface::from_checked_lanes(
                u,
                v,
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(pole_rows, weight_rows),
                false,
            )
        }
        Err(error) => Err(error),
    };
    Ok(match give_up {
        Some(frame) => give_up_refused(result, refusal, record, frame),
        None => note_refusal(result, refusal, record),
    })
}

pub(crate) fn clamped_uniform_knots(
    breaks: &[f64],
    end_multiplicity: usize,
    inner_multiplicity: usize,
) -> Vec<f64> {
    let mut knots = Vec::new();
    for (index, &at) in breaks.iter().enumerate() {
        let end = index == 0 || index.checked_add(1) == Some(breaks.len());
        knots.extend(std::iter::repeat_n(
            at,
            if end {
                end_multiplicity
            } else {
                inner_multiplicity
            },
        ));
    }
    knots
}

fn validate_lane<In: Copy, Out>(
    values: Vec<In>,
    check: fn(In) -> Option<Out>,
    err: impl Fn(usize, In) -> NurbsError,
) -> Result<Vec<Out>, NurbsError> {
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| check(value).ok_or_else(|| err(index, value)))
        .collect()
}

pub(crate) fn finite_poles(
    field: &str,
    poles: Vec<Point3>,
) -> Result<Vec<FinitePoint3>, NurbsError> {
    validate_lane(poles, FinitePoint3::new, |index, _| {
        NurbsError::NonFinitePole {
            field: field.to_owned(),
            index,
        }
    })
}

pub(crate) fn usable_weights(
    field: &str,
    weights: Vec<f64>,
) -> Result<Vec<cadmpeg_ir::scalar::NonZeroReal>, NurbsError> {
    validate_lane(
        weights,
        cadmpeg_ir::scalar::NonZeroReal::new,
        |index, weight| NurbsError::UnusableWeight {
            field: field.to_owned(),
            index,
            weight,
        },
    )
}

pub(crate) fn reverse_pcurve_geometry(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<PcurveGeometry> {
    if !readable_range(range, true, refusal, record) {
        return None;
    }
    if matches!(geometry, PcurveGeometry::Nurbs { nurbs } if !pcurve_weights_are_positive(nurbs)) {
        return None;
    }
    let reversed =
        geometry.reversed_in_range([FiniteReal::new(range[0])?, FiniteReal::new(range[1])?]);
    if reversed.is_none()
        && matches!(
            geometry,
            PcurveGeometry::Nurbs { .. } | PcurveGeometry::PolarNurbs { .. }
        )
    {
        refusal.push(record, &non_finite_knots());
    }
    reversed
}

/// `curve` from the first parameter of `range` to the second, over an
/// increasing range: a decreasing range reverses the curve.
pub(crate) fn curve_from_to(
    curve: CurveGeometry,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<(CurveGeometry, [f64; 2])> {
    let decreasing = range[0] > range[1];
    let ordered = if decreasing {
        [range[1], range[0]]
    } else {
        range
    };
    let ordered = canonical_model_curve_range(&curve, ordered, refusal, record)?;
    if decreasing {
        reverse_curve_geometry(&curve, ordered, refusal, record)
    } else {
        Some((curve, ordered))
    }
}

/// [`curve_from_to`] for a NURBS curve.
pub(crate) fn nurbs_from_to(
    curve: NurbsCurve,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<(NurbsCurve, [f64; 2])> {
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    match curve_from_to(curve, range, refusal, record)? {
        (CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)), range) => Some((curve, range)),
        _ => None,
    }
}

/// The 3D curve of a parameter curve on a plane: its poles placed in the
/// plane.
pub(crate) fn lift_plane_nurbs(
    plane: &PlaneSurface,
    pcurve: &PcurveNurbs,
    refusal: &mut LaneRefusals,
    record: impl std::fmt::Display,
) -> Option<NurbsCurve> {
    note_refusal(pcurve.lift(|uv| plane.point(uv)), refusal, record)
}

pub(crate) fn reverse_curve_geometry(
    geometry: &CurveGeometry,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<(CurveGeometry, [f64; 2])> {
    if !readable_range(range, false, refusal, record) {
        return None;
    }
    if matches!(
        geometry,
        CurveGeometry::Solved(
            SolvedCurveGeometry::Line(_)
                | SolvedCurveGeometry::Circle(_)
                | SolvedCurveGeometry::Ellipse(_)
        )
    ) && !(range[1] - range[0]).is_finite()
    {
        refusal.push_range(record, range);
        return None;
    }
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let direction = line_curve.direction();
            let length = range[1] - range[0];
            let origin = FinitePoint3::new(origin.translated(*direction.as_raw(), range[1]));
            origin.map(|origin| {
                (
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::new(
                            origin,
                            direction.reversed(),
                        ),
                    )),
                    [0.0, length],
                )
            })
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let axis = *circle_curve.frame().axis().as_raw();
            let reference = *circle_curve.frame().reference().as_raw();
            let sweep = range[1] - range[0];
            let tangent = axis.cross(reference);
            let end = range[1];
            let rotated_x = reference.scale(end.cos());
            let rotated_y = tangent.scale(end.sin());
            let reference = cadmpeg_ir::math::Vector3::new(
                rotated_x.x + rotated_y.x,
                rotated_x.y + rotated_y.y,
                rotated_x.z + rotated_y.z,
            );
            let frame = UnitVector3::new(reference).and_then(|reference| {
                OrthonormalFrame3::from_units(circle_curve.frame().axis().reversed(), reference)
            });
            frame.map(|frame| {
                (
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                        cadmpeg_ir::geometry::analytic::CircleCurve::new(
                            circle_curve.center(),
                            frame,
                            circle_curve.radius(),
                        ),
                    )),
                    [0.0, sweep],
                )
            })
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => {
            let mut reversed = *ellipse;
            reversed.reverse_parameterization();
            canonical_periodic_range([-range[1], -range[0]]).map(|range| {
                (
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(reversed)),
                    range,
                )
            })
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            note_refusal(reverse_nurbs_curve(nurbs, range), refusal, record).map(|curve| {
                (
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    range,
                )
            })
        }
        CurveGeometry::Solved(other) => {
            let mut reversed = other.clone();
            reversed.reverse_parameterization()?;
            Some((CurveGeometry::Solved(reversed), [-range[1], -range[0]]))
        }
        CurveGeometry::Procedural { .. } => None,
    }
}

pub(crate) fn reverse_nurbs_curve(
    curve: &NurbsCurve,
    range: [f64; 2],
) -> Result<NurbsCurve, NurbsError> {
    if !range.into_iter().all(f64::is_finite) || range[0] > range[1] {
        let message = "reversal range must be finite and ordered".to_owned();
        return Err(NurbsError::Structure(message));
    }
    let mut reversed = curve.clone();
    FiniteReal::new(range[0])
        .zip(FiniteReal::new(range[1]))
        .and_then(|(start, end)| reversed.reverse_parameterization_in_range(start, end))
        .ok_or_else(non_finite_knots)?;
    Ok(reversed)
}

fn non_finite_knots() -> NurbsError {
    NurbsError::Structure("knots contains a non-finite value".to_owned())
}

pub(crate) fn canonical_model_curve_range(
    geometry: &CurveGeometry,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<[f64; 2]> {
    if !readable_range(range, false, refusal, record) {
        return None;
    }
    if matches!(
        geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))
    ) {
        let normalized = canonical_periodic_range(range);
        if normalized.is_none() {
            refusal.push_range(record, range);
        }
        return normalized;
    }
    let resolved = (|| match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let domain = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?;
            let [lower, upper] = domain.endpoints();
            let domain_span = upper - lower;
            let tolerance = EPS_NURBS_GEOMETRY.max(if domain_span.is_finite() {
                domain_span.abs() * EPS_NURBS_GEOMETRY
            } else {
                (upper * EPS_NURBS_GEOMETRY - lower * EPS_NURBS_GEOMETRY).abs()
            });
            if nurbs.periodic() {
                let range_span = range[1] - range[0];
                if range_span.is_finite() && domain_span.is_finite() {
                    (range_span <= domain_span + tolerance).then_some(range)
                } else {
                    let range_half = range[1] * 0.5 - range[0] * 0.5;
                    let domain_half = upper * 0.5 - lower * 0.5;
                    (range_half <= domain_half + tolerance * 0.5).then_some(range)
                }
            } else {
                let [start, end] = range;
                Some([
                    within_domain(start, domain, tolerance)?,
                    within_domain(end, domain, tolerance)?,
                ])
            }
        }
        _ => Some(range),
    })();
    if resolved.is_none() {
        refusal.push_range(record, range);
    }
    resolved
}

/// The surfaces beside a curve that its definition states.
pub(crate) const fn support_context(
    definition: &ProceduralCurveDefinition,
) -> Option<&IntcurveSupportContext> {
    match definition {
        ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => Some(family.context()),
        _ => None,
    }
}

/// Gives the definition of a curve the range of its solved form. A stored
/// pcurve keeps the range that it had.
pub(crate) fn set_support_range(procedure: &mut ProceduralCurve, range: ParameterInterval) {
    let context = support_context(procedure.definition())
        .filter(|context| context.parameter_range() != range)
        .and_then(|context| {
            let stored = DirectedParameterRange::new(context.parameter_range().endpoints());
            let mut sides = context.sides().clone();
            for pcurve in sides.iter_mut().filter_map(|side| side.pcurve.as_mut()) {
                pcurve.parameter_range = pcurve.parameter_range.or(stored.ok());
            }
            IntcurveSupportContext::without_discontinuities(sides, range.endpoints()).ok()
        });
    if let Some(context) = context {
        procedure.edit_definition(|definition| match definition {
            ProceduralCurveDefinition::Intersection { context: held, .. }
            | ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric { context: held, .. },
                ..
            } => *held = context,
            _ => {}
        });
    }
}

pub(crate) fn reverse_procedural_definition(
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<(ProceduralCurveDefinition, [f64; 2])> {
    if !readable_range(range, true, refusal, record) {
        return None;
    }
    if !(range[1] - range[0]).is_finite() {
        refusal.push_range(record, range);
        return None;
    }
    let helix_payload = match definition {
        ProceduralCurveDefinition::Helix(helix) => helix,
        ProceduralCurveDefinition::SurfaceCurve { .. } => {
            let mut reversed = definition.clone();
            reversed.reverse_support_contexts()?;
            return Some((reversed, [-range[1], -range[0]]));
        }
        _ => return None,
    };
    (|| {
        let angle_range = helix_payload.angle_range();
        let center = helix_payload.center().as_raw();
        let major = helix_payload.major();
        let minor = helix_payload.minor();
        let pitch = helix_payload.pitch();
        let apex_factor = helix_payload.apex_factor();
        let axis = helix_payload.axis();

        let [first, last] = angle_range.get();
        let angle_sum = first + last;
        let mirrored = |angle: f64| {
            if angle == first {
                last
            } else if angle == last {
                first
            } else {
                angle_sum - angle
            }
        };
        let sum_revolutions = angle_sum / std::f64::consts::TAU;
        let radial_scale_at_sum = 1.0 + apex_factor.get() * sum_revolutions;
        if !angle_sum.is_finite() || !radial_scale_at_sum.is_finite() || radial_scale_at_sum == 0.0
        {
            return None;
        }
        let major_cos = major.scale(angle_sum.cos());
        let minor_sin = minor.scale(angle_sum.sin());
        let major_sin = major.scale(angle_sum.sin());
        let minor_cos = minor.scale(angle_sum.cos());
        let major_at_end = cadmpeg_ir::math::Vector3::new(
            major_cos.x + minor_sin.x,
            major_cos.y + minor_sin.y,
            major_cos.z + minor_sin.z,
        );
        let minor_at_end = cadmpeg_ir::math::Vector3::new(
            major_sin.x - minor_cos.x,
            major_sin.y - minor_cos.y,
            major_sin.z - minor_cos.z,
        );
        let major = major_at_end.scale(radial_scale_at_sum);
        let minor = minor_at_end.scale(radial_scale_at_sum);
        let center = center.translated(pitch.get(), sum_revolutions);
        let pitch = pitch.scale(-1.0);
        let apex_factor = -apex_factor.get() / radial_scale_at_sum;
        let axis = axis.scale(-1.0);
        if ![center.x, center.y, center.z, apex_factor]
            .into_iter()
            .chain(
                [major, minor, pitch, axis]
                    .into_iter()
                    .flat_map(|vector| [vector.x, vector.y, vector.z]),
            )
            .all(f64::is_finite)
        {
            return None;
        }
        Some((
            ProceduralCurveDefinition::Helix(
                cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                    angle_range.get(),
                    cadmpeg_ir::geometry::helix::HelixFrame {
                        center,
                        major,
                        minor,
                        pitch,
                        axis,
                    },
                    apex_factor,
                    None,
                )
                .ok()?,
            ),
            [mirrored(range[1]), mirrored(range[0])],
        ))
    })()
}

pub(crate) fn canonical_periodic_range(range: [f64; 2]) -> Option<[f64; 2]> {
    let sweep = range[1] - range[0];
    if !sweep.is_finite() || sweep <= 0.0 || sweep > std::f64::consts::TAU + EPS_ADMITTED_EDGE_SWEEP
    {
        return None;
    }
    edge_range::canonical_periodic_range(
        range,
        IncreasingParameterInterval::TURN,
        EPS_ADMITTED_EDGE_SWEEP,
    )
}

/// Checks whether `knots` rise strictly and are finite, and `multiplicities`
/// have length matching `knots`, multiplicity 6 at both ends, and every
/// interior multiplicity in `interior`. A single-site jet is admitted only when
/// `allow_single` is true.
pub(crate) fn is_quintic_jet(
    knots: impl IntoIterator<Item = f64>,
    multiplicities: &[u32],
    allow_single: bool,
    interior: &[u32],
) -> bool {
    let min_sites = if allow_single { 1 } else { 2 };
    let count = multiplicities.len();
    if count < min_sites {
        return false;
    }
    let mut previous: Option<f64> = None;
    let mut seen = 0_usize;
    for (index, knot) in knots.into_iter().enumerate() {
        if !knot.is_finite() || previous.is_some_and(|prev| knot <= prev) {
            return false;
        }
        let Some(&multiplicity) = multiplicities.get(index) else {
            return false;
        };
        let is_end = index == 0 || index.checked_add(1) == Some(count);
        let ok = if is_end {
            multiplicity == 6
        } else {
            interior.contains(&multiplicity)
        };
        if !ok {
            return false;
        }
        previous = Some(knot);
        let Some(next) = seen.checked_add(1) else {
            return false;
        };
        seen = next;
    }
    seen == count
}

/// Convert degree-5 position/first/second-derivative knot jets into an exact
/// piecewise Bézier B-spline control net, in any point dimension.
pub(crate) fn quintic_jet_bspline<const N: usize>(
    degree: u32,
    knots: &[f64],
    points: &[[f64; N]],
    first: &[[f64; N]],
    second: &[[f64; N]],
) -> Option<(Vec<f64>, Vec<FiniteVector<N>>)> {
    if degree != 5
        || knots.len() < 2
        || points.len() != knots.len()
        || first.len() != knots.len()
        || second.len() != knots.len()
        || !knots.iter().copied().all(f64::is_finite)
        || !points.iter().flatten().copied().all(f64::is_finite)
        || !first.iter().flatten().copied().all(f64::is_finite)
        || !second.iter().flatten().copied().all(f64::is_finite)
    {
        return None;
    }
    let mut controls = Vec::new();
    let mut full_knots = Vec::new();

    full_knots.extend([knots[0]; 6]);
    let last_span = knots.len().checked_sub(1)?;
    for index in 0..last_span {
        let next = index.checked_add(1)?;
        let h = knots[next] - knots[index];
        if !h.is_finite() || h <= 0.0 {
            return None;
        }
        let p0 = points[index];
        let p1 = points[next];
        let d0 = first[index];
        let d1 = first[next];
        let dd0 = second[index];
        let dd1 = second[next];
        // Scale derivatives before squaring the span. In particular, h*h
        // can overflow while h*h*dd is finite, including when dd is zero.
        let tangent = |derivative: f64| {
            let product = h * derivative;
            if product.is_finite() {
                product / 5.0
            } else {
                (h / 5.0) * derivative
            }
        };
        let curvature = |derivative: f64| {
            let product = h * derivative;
            if product.is_finite() {
                (h / 20.0) * product
            } else {
                ((h / 20.0) * derivative) * h
            }
        };
        controls.extend([
            p0,
            std::array::from_fn(|axis| p0[axis] + tangent(d0[axis])),
            std::array::from_fn(|axis| {
                tangent(d0[axis]).mul_add(2.0, p0[axis]) + curvature(dd0[axis])
            }),
            std::array::from_fn(|axis| {
                tangent(d1[axis]).mul_add(-2.0, p1[axis]) + curvature(dd1[axis])
            }),
            std::array::from_fn(|axis| p1[axis] - tangent(d1[axis])),
            p1,
        ]);
        full_knots.extend([knots[next]; 6]);
    }
    if !full_knots.iter().copied().all(f64::is_finite) {
        return None;
    }
    let mut finite_controls = Vec::new();

    for control in controls {
        let control = FiniteVector::new(control)?;
        finite_controls.push(control);
    }
    Some((full_knots, finite_controls))
}

pub(crate) fn nurbs_surface_parameter_domain(surface: &NurbsSurface) -> Option<[[f64; 2]; 2]> {
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let domains = [
        [
            *surface.u_knots().get(u_degree)?,
            *surface.u_knots().get(u_count)?,
        ],
        [
            *surface.v_knots().get(v_degree)?,
            *surface.v_knots().get(v_count)?,
        ],
    ];
    domains
        .into_iter()
        .all(|[lower, upper]| lower < upper)
        .then_some(domains)
}

pub(crate) fn pole_count(multiplicities: &[u32], degree: u32) -> Option<u32> {
    multiplicities
        .iter()
        .try_fold(0u32, |sum, value| sum.checked_add(*value))?
        .checked_sub(degree.checked_add(1)?)
}

/// The part of the largest knot by which a range may leave a knot domain.
pub(crate) const DOMAIN_TOLERANCE: f64 = 1.0e-9;

/// The chart points at the ends of `range` on a pcurve that is one straight
/// segment with a constant speed.
pub(crate) fn straight_pcurve_ends(
    pcurve: &PcurveGeometry,
    range: [f64; 2],
) -> Option<[[f64; 2]; 2]> {
    let (origin, step, [start, end]) = match pcurve {
        PcurveGeometry::Line(line) => (
            *line.origin().as_raw(),
            *line.direction().as_raw(),
            [0.0, 1.0],
        ),
        PcurveGeometry::Nurbs { nurbs } if nurbs.degree() == 1 && nurbs.weights().is_none() => {
            let [_, start, end, _] = *nurbs.knots().as_ref() else {
                return None;
            };
            let [first, last] = nurbs.pole_rows().raw_points()[..] else {
                return None;
            };
            let step = Point2::new(last.u - first.u, last.v - first.v);
            (first, step, [start, end])
        }
        _ => return None,
    };
    Some(range.map(|t| {
        let turn = (t - start) / (end - start);
        [origin.u + turn * step.u, origin.v + turn * step.v]
    }))
}

/// The curve on `surface` over the straight chart segment `ends`, which runs
/// along one surface parameter, with that segment spread evenly over `range`.
pub(crate) fn exact_isocurve(
    surface: &NurbsSurface,
    [uv0, uv1]: [[f64; 2]; 2],
    range: [f64; 2],
) -> Option<NurbsCurve> {
    let (axis, fixed, other) = match (
        uv0[0] == uv1[0] && uv0[1] != uv1[1],
        uv0[1] == uv1[1] && uv0[0] != uv1[0],
    ) {
        (true, _) => (SurfaceParameterAxis::U, 0_usize, 1_usize),
        (_, true) => (SurfaceParameterAxis::V, 1_usize, 0_usize),
        _ => return None,
    };
    let (at, start, end) = (uv0[fixed], uv0[other], uv1[other]);
    let (degree, knots, count) = match axis {
        SurfaceParameterAxis::U => (surface.u_degree(), surface.u_knots(), surface.u_count()),
        SurfaceParameterAxis::V => (surface.v_degree(), surface.v_knots(), surface.v_count()),
    };
    let [lower, upper] = [knots[usize::try_from(degree).ok()?], knots[count]];
    let inside = at.max(lower).min(upper);
    if (at - inside).abs() > DOMAIN_TOLERANCE * lower.abs().max(upper.abs()).max(1.0) {
        return None;
    }
    let mut curve =
        eval::nurbs_surface_isocurve(EvaluationAdmission::Standard, surface, axis, inside)
            .ok()??
            .restricted([start.min(end), start.max(end)], DOMAIN_TOLERANCE)
            .ok()?;
    if start > end {
        curve.reverse_parameterization();
    }
    if [start, end] != range {
        let speed = (range[1] - range[0]) / (end - start).abs();
        let [first, last] = curve.full_knot_endpoints();
        curve
            .edit_knots(|knots| {
                for knot in knots {
                    *knot = if *knot == last {
                        range[1]
                    } else {
                        (*knot - first).mul_add(speed, range[0])
                    };
                }
            })
            .ok()?;
    }
    Some(curve)
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_geometry::{
        circle_curve, ellipse_curve, line_curve, line_pcurve,
    };
    mod floating_point_extremes;

    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};

    use super::{
        canonical_model_curve_range, quintic_jet_bspline, reverse_curve_geometry,
        reverse_pcurve_geometry, reverse_procedural_definition, LaneRefusals,
    };
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    const DOMAIN_ROUNDING: f64 = 1.0e-12;

    #[test]
    fn canonical_nurbs_range_clamps_rounding_at_the_domain_boundary() {
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        ));

        let mut refusal = LaneRefusals::new();
        assert_eq!(
            canonical_model_curve_range(
                &geometry,
                [-DOMAIN_ROUNDING, 1.0 + DOMAIN_ROUNDING],
                &mut refusal,
                "test curve"
            ),
            Some([0.0, 1.0])
        );
        for (range, expected) in [
            ([-DOMAIN_ROUNDING, 0.5], [0.0, 0.5]),
            ([0.5, 1.0 + DOMAIN_ROUNDING], [0.5, 1.0]),
            ([0.25, 0.75], [0.25, 0.75]),
            (
                [-DOMAIN_ROUNDING, 1.0 - DOMAIN_ROUNDING],
                [0.0, 1.0 - DOMAIN_ROUNDING],
            ),
            (
                [DOMAIN_ROUNDING, 1.0 + DOMAIN_ROUNDING],
                [DOMAIN_ROUNDING, 1.0],
            ),
        ] {
            assert_eq!(
                canonical_model_curve_range(&geometry, range, &mut refusal, "test curve"),
                Some(expected)
            );
        }
        for range in [[-1.0e-4, 0.5], [0.5, 1.0 + 1.0e-4]] {
            assert_eq!(
                canonical_model_curve_range(&geometry, range, &mut refusal, "test curve"),
                None
            );
        }
        assert_eq!(
            canonical_model_curve_range(&geometry, [-1.0e-4, 1.0], &mut refusal, "test curve"),
            None
        );
        let out_of_domain = refusal.take_notes();
        assert!(
            !out_of_domain.is_empty()
                && out_of_domain
                    .iter()
                    .all(|note| note.message.contains("test curve states")),
            "{out_of_domain:?}"
        );

        assert_eq!(
            canonical_model_curve_range(&geometry, [1.0, 0.0], &mut refusal, "test curve"),
            None
        );
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].message.contains("test curve states [1, 0]"),
            "{:?}",
            notes[0]
        );
    }

    #[test]
    fn reversed_surface_pcurve_preserves_domain_and_swaps_endpoints() {
        let geometry = line_pcurve(Point2::new(2.0, -1.0), Point2::new(3.0, 4.0));
        let range = [5.0, 9.0];
        let reversed = reverse_pcurve_geometry(
            &geometry,
            range,
            &mut crate::nurbs::LaneRefusals::new(),
            "test record",
        )
        .expect("reversible line");
        for (parameter, source_parameter) in [(5.0, 9.0), (9.0, 5.0)] {
            let actual = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &reversed,
                parameter,
            )
            .expect("reversed evaluation");
            let expected = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                source_parameter,
            )
            .expect("source evaluation");
            assert!((actual.u - expected.u).abs() < 1.0e-12);
            assert!((actual.v - expected.v).abs() < 1.0e-12);
        }
    }

    #[test]
    fn reversed_section_carriers_preserve_every_parameter() {
        use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
        use cadmpeg_ir::geometry::pcurve::{
            PolarNurbsPole, PolarPcurveNurbs, SphericalGreatCirclePcurve,
        };

        let range = [0.5, 2.5];
        let half = 1.0_f64;
        let pole = |angle: f64, axial: f64| PolarNurbsPole {
            radial: Point2::new(angle.cos(), angle.sin()),
            axial,
        };
        let mut middle = pole(1.5, 4.0);
        middle.radial = Point2::new(middle.radial.u / half.cos(), middle.radial.v / half.cos());
        let polar = PolarPcurveNurbs::from_lanes(
            2,
            vec![0.5, 0.5, 0.5, 2.5, 2.5, 2.5],
            vec![pole(0.5, 1.0), middle, pole(2.5, 3.0)],
            Some(vec![1.0, half.cos(), 1.0]),
            false,
        )
        .expect("polar arc");
        let great = SphericalGreatCirclePcurve::try_new(0.25, 1.0, 0.75, 0.5).expect("section");
        for geometry in [
            PcurveGeometry::PolarNurbs { nurbs: polar },
            PcurveGeometry::SphericalGreatCircle(great),
        ] {
            let mut refusal = LaneRefusals::new();
            let reversed = reverse_pcurve_geometry(&geometry, range, &mut refusal, "test record")
                .expect("reversible section");
            for parameter in [0.5, 1.0, 2.5] {
                let uv = |geometry: &PcurveGeometry, parameter: f64| {
                    cadmpeg_ir::eval::decode::pcurve_uv(Standard, geometry, parameter)
                        .expect("evaluation")
                };
                let actual = uv(&reversed, parameter);
                let expected = uv(&geometry, 3.0 - parameter);
                assert!((actual.u - expected.u).abs() < 1.0e-12);
                assert!((actual.v - expected.v).abs() < 1.0e-12);
            }
        }

        let ellipse = ellipse_curve(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            2.0,
        );
        let (reversed, reversed_range) =
            reverse_curve_geometry(&ellipse, range, &mut LaneRefusals::new(), "test record")
                .expect("reversible ellipse");
        assert!((reversed_range[1] - reversed_range[0] - 2.0).abs() < 1.0e-12);
        for step in [0.0, 0.7, 2.0] {
            let point = |geometry: &CurveGeometry, parameter: f64| {
                cadmpeg_ir::eval::decode::curve_point(Standard, geometry, parameter)
                    .expect("evaluation")
            };
            let actual = point(&reversed, reversed_range[0] + step);
            let expected = point(&ellipse, range[1] - step);
            assert!((actual.x - expected.x).abs() < 1.0e-12);
            assert!((actual.y - expected.y).abs() < 1.0e-12);
        }
    }

    #[test]
    fn reversed_model_carriers_preserve_endpoint_geometry() {
        let line = line_curve(
            Point3::new(2.0, -1.0, 4.0),
            Vector3::new(3.0, 4.0, -2.0)
                .unit()
                .expect("nonzero fixture direction"),
        );
        let circle = circle_curve(
            Point3::new(2.0, -1.0, 4.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        );
        for (geometry, range) in [(line, [5.0, 9.0]), (circle, [0.25, 2.0])] {
            let (reversed, reversed_range) = reverse_curve_geometry(
                &geometry,
                range,
                &mut crate::nurbs::LaneRefusals::new(),
                "test record",
            )
            .expect("reversible model curve");
            for (parameter, source_parameter) in
                [(reversed_range[0], range[1]), (reversed_range[1], range[0])]
            {
                let actual = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &reversed,
                    parameter,
                )
                .expect("reversed endpoint");
                let expected = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &geometry,
                    source_parameter,
                )
                .expect("source endpoint");
                assert!(actual.distance(expected.get()) < 1.0e-12);
            }
        }
    }

    #[test]
    fn reversed_nurbs_preserves_active_subrange() {
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        ));
        let range = [0.2, 0.8];
        let (reversed, reversed_range) = reverse_curve_geometry(
            &geometry,
            range,
            &mut crate::nurbs::LaneRefusals::new(),
            "test record",
        )
        .expect("reversible NURBS");
        for parameter in [range[0], 0.5, range[1]] {
            let actual = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &reversed,
                parameter,
            )
            .expect("reversed NURBS point");
            let expected = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                range[0] + range[1] - parameter,
            )
            .expect("source NURBS point");
            assert!(actual.distance(expected.get()) < 1.0e-12);
        }
        assert_eq!(reversed_range, range);
    }

    #[test]
    fn reversed_helix_preserves_conical_path() {
        let range = [0.25, 2.0];
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                range,
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(1.0, -2.0, 3.0),
                    major: Vector3::new(2.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 2.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 3.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.4,
                None,
            )
            .expect("valid HelixCurveConstruction fixture"),
        );
        let mut refusal = LaneRefusals::new();
        let (reversed, reversed_range) =
            { reverse_procedural_definition(&definition, range, &mut refusal, "test helix") }
                .expect("reversible helix");
        assert!(refusal.take_notes().is_empty());
        let evaluate = |definition: &ProceduralCurveDefinition, angle: f64| {
            let ProceduralCurveDefinition::Helix(helix_payload) = definition else {
                panic!("helix definition")
            };
            let center = helix_payload.center().as_raw();
            let major = helix_payload.major();
            let minor = helix_payload.minor();
            let pitch = helix_payload.pitch();
            let apex_factor = helix_payload.apex_factor();

            let fraction = angle / std::f64::consts::TAU;
            let scale = 1.0 + apex_factor.get() * fraction;
            center
                .translated(major.get(), scale * angle.cos())
                .translated(minor.get(), scale * angle.sin())
                .translated(pitch.get(), fraction)
        };
        for angle in [range[0], 0.75, range[1]] {
            let actual = evaluate(&reversed, angle);
            let expected = evaluate(&definition, range[0] + range[1] - angle);
            assert!(actual.distance(expected) < 1.0e-12);
        }
        assert_eq!(reversed_range, range);
    }

    #[test]
    fn surface_isocurve_preserves_tiny_weights_and_knot_domain() {
        let tiny = 1e-200;
        let surface = NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                1,
                vec![0.0, 0.0, tiny, tiny],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
                ],
                Some(vec![tiny; 4])
                    .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
            ),
            false,
        )
        .unwrap();
        let curve = cadmpeg_ir::eval::nurbs_surface_isocurve(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
            tiny * 0.5,
        )
        .expect("build the NURBS surface isocurve")
        .expect("tiny rational surface isocurve");
        assert_eq!(
            curve.control_points(),
            [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)]
        );
        assert_eq!(curve.pole_rows().weights(), Some(vec![tiny, tiny]));
    }

    #[test]
    fn quintic_jet_rejects_nonfinite_control_net() {
        assert!(quintic_jet_bspline(
            5,
            &[0.0, 10.0],
            &[[0.0, 0.0], [1.0, 0.0]],
            &[[f64::MAX, 0.0], [f64::MAX, 0.0]],
            &[[0.0, 0.0], [0.0, 0.0]]
        )
        .is_none());
        assert!(quintic_jet_bspline(
            5,
            &[0.0, 1.0],
            &[[f64::NAN, 0.0], [1.0, 0.0]],
            &[[1.0, 0.0], [1.0, 0.0]],
            &[[0.0, 0.0], [0.0, 0.0]]
        )
        .is_none());
    }

    #[test]
    fn reversing_geometry_rejects_nonfinite_reconstruction() {
        let pcurve_line = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        );
        assert!(reverse_pcurve_geometry(
            &pcurve_line,
            [f64::MAX / 2.0, f64::MAX],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());

        let model_line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(f64::MAX, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        assert!(reverse_curve_geometry(
            &model_line,
            [0.0, f64::MAX],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());

        let pcurve_nurbs = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![-f64::MAX, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        };
        assert!(reverse_pcurve_geometry(
            &pcurve_nurbs,
            [0.0, f64::MAX],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
    }

    #[test]
    fn two_refused_records_state_two_notes_each_naming_its_record() {
        let mut refusal = LaneRefusals::new();
        let short_weight_lane = || {
            PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                Some(vec![1.0]),
                false,
            )
        };
        let first = super::note_refusal(
            short_weight_lane(),
            &mut refusal,
            "consolidated_a5_03_32 at byte 64",
        );
        let second = super::note_refusal(
            short_weight_lane(),
            &mut refusal,
            "consolidated_a5_03_32 at byte 128",
        );
        assert!(first.is_none(), "the refused record states no pcurve");
        assert!(second.is_none(), "the refused record states no pcurve");
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 2, "one note per refused record: {notes:?}");
        for (note, record) in notes.iter().zip([
            "consolidated_a5_03_32 at byte 64",
            "consolidated_a5_03_32 at byte 128",
        ]) {
            assert!(
                note.message.contains("pole(s) against"),
                "the note states both lane counts: {}",
                note.message
            );
            assert!(
                note.message.contains(record),
                "the note names the record that stated the lanes: {}",
                note.message
            );
        }
        assert!(
            refusal.take_notes().is_empty(),
            "the sink is empty once its notes are taken"
        );
    }

    #[test]
    fn a_refused_source_record_gives_up_its_frame_once() {
        let mut refusal = LaneRefusals::new();
        let short_weight_lane = || {
            PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                Some(vec![1.0]),
                false,
            )
        };
        let frame_bytes = [0xa5, 0x03, 0x34, 0x07, 0x11];
        let frame = super::SourceFrame {
            kind: "a5-nurbs-surface",
            offset: 64,
            bytes: &frame_bytes,
        };
        for _ in 0..2 {
            assert!(super::give_up_refused(
                short_weight_lane(),
                &mut refusal,
                "a5 NURBS surface record at byte 64",
                frame,
            )
            .is_none());
        }
        assert_eq!(refusal.note_count(), 2, "two refusals of one record");
        assert!(refusal.take_notes().is_empty());
        assert_eq!(refusal.note_count(), 0);

        let parts =
            crate::test_support::with_service_context(|ctx| refusal.take_given_up(ctx, None))
                .expect("give up the refused frame");
        let [part] = parts.as_slice() else {
            panic!("one given-up frame: {parts:?}");
        };
        let expected = cadmpeg_ir::unknown::part::Part::at(
            "catia",
            "a5-nurbs-surface",
            64,
            &frame_bytes,
            [cadmpeg_core::decode::ArenaClass::Model],
        )
        .id()
        .expect("part id");
        assert_eq!(part.id(), &expected);
        let loss = part.loss();
        assert_eq!(
            loss.code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
        assert!(
            loss.message.contains("lanes the IR carrier refuses"),
            "{}",
            loss.message
        );
        assert!(
            loss.message.contains(&format!(" record={expected}: ")),
            "{}",
            loss.message
        );
        assert!(loss.message.ends_with("dropped=[]"), "{}", loss.message);
        assert!(
            crate::test_support::with_service_context(|ctx| refusal.take_given_up(ctx, None))
                .expect("an empty sink")
                .is_empty()
        );
    }

    #[test]
    fn a_repeated_read_records_what_a_new_read_records() {
        let read = |refusal: &mut LaneRefusals| {
            refusal.push_body_selection_unresolved();
            for offset in [64, 80] {
                refusal.give_up(
                    super::SourceFrame {
                        kind: "a5-nurbs-surface",
                        offset,
                        bytes: &[0xa5, 0x03, 0x34],
                    },
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    crate::loss::CatiaLossCode::TopologyBodySelectionUnresolved
                        .note("refused lanes"),
                );
            }
        };
        let mut stored = LaneRefusals::new();
        read(&mut stored);
        let mut repeated = LaneRefusals::new();
        let mut anew = LaneRefusals::new();
        for _ in 0..2 {
            repeated.repeat(&stored);
            read(&mut anew);
        }
        assert_eq!(repeated.note_count(), anew.note_count());
        assert_eq!(repeated.take_notes(), anew.take_notes());
        let offsets = |sink: &LaneRefusals| {
            let frames = sink.given_up.iter();
            frames.map(|frame| frame.offset).collect::<Vec<_>>()
        };
        assert_eq!(offsets(&repeated), offsets(&anew));
    }

    #[test]
    fn a_reversed_parameter_range_states_a_named_refusal() {
        let geometry = line_pcurve(Point2::new(2.0, -1.0), Point2::new(3.0, 4.0));
        let mut refusal = LaneRefusals::new();
        assert_eq!(
            reverse_pcurve_geometry(&geometry, [9.0, 5.0], &mut refusal, "e5 pcurve at byte 64"),
            None,
            "a range that does not increase is refused"
        );
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1, "one note per refused record: {notes:?}");
        assert!(
            notes[0].message.contains("e5 pcurve at byte 64"),
            "the note names the record that stated the range: {}",
            notes[0].message
        );
        assert!(
            notes[0].message.contains("[9, 5]"),
            "the note states the refused range: {}",
            notes[0].message
        );

        let mut refusal = LaneRefusals::new();
        refusal.push_offset_supports_unbound(&[100, 200, 300]);
        assert_eq!(refusal.note_count(), 1);
        let bound = std::collections::HashSet::from([100, 300]);
        refusal.remove_offset_supports_unbound(&bound);
        assert_eq!(refusal.unbound_offset_supports, vec![200]);
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::CatiaLossCode::GeometryOffsetSupportUnbound.kind()
        );

        let mut refusal = LaneRefusals::new();
        refusal.push_offset_supports_unbound(&[100, 200]);
        refusal.remove_offset_supports_unbound(&std::collections::HashSet::from([100, 200]));
        assert_eq!(refusal.note_count(), 0);
        assert!(refusal.take_notes().is_empty());

        let mut refusal = LaneRefusals::new();
        refusal.push_offset_supports_ambiguous(&[300, 400]);
        assert_eq!(refusal.note_count(), 1);
        refusal.remove_offset_supports_unbound(&std::collections::HashSet::from([300]));
        assert_eq!(refusal.ambiguous_offset_supports, vec![400]);
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::CatiaLossCode::GeometryOffsetSupportUnbound.kind()
        );

        let mut refusal = LaneRefusals::new();
        refusal.push_offset_supports_ambiguous(&[300, 400]);
        refusal.remove_offset_supports_unbound(&std::collections::HashSet::from([300, 400]));
        assert_eq!(refusal.note_count(), 0);
        assert!(refusal.take_notes().is_empty());

        let mut refusal = LaneRefusals::new();
        assert_eq!(
            reverse_curve_geometry(
                &line_curve(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0)
                        .unit()
                        .expect("nonzero fixture direction"),
                ),
                [f64::NAN, 1.0],
                &mut refusal,
                "e5 curve at byte 128"
            ),
            None,
            "a non-finite range bound is refused"
        );
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1, "one note per refused record: {notes:?}");
        assert!(
            notes[0].message.contains("e5 curve at byte 128"),
            "the note names the record that stated the range: {}",
            notes[0].message
        );
    }
}
