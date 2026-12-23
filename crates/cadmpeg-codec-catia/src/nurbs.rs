//! Shared NURBS, B-spline, and analytic-curve math utilities.
//!
//! Family-agnostic geometry math consumed across decode families and the
//! decode/transfer paths: knot expansion and pole counting, degree-5 jet to
//! B-spline conversion, circular
//! interval canonicalization, and exact circular-helix fitting.

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_usize};

use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::KnotVector;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PolarPcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FinitePoint2, FiniteVector, OrthonormalFrame3, UnitVector3};

const EPS_NURBS_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_NURBS_GEOMETRY: f64 = 1.0e-9;

const EPS_PERIODIC_SWEEP: f64 = EPS_NURBS_GEOMETRY;
const EPS_HELIX_FRAME: f64 = EPS_NURBS_GEOMETRY;
const EPS_HELIX_RADIUS: f64 = EPS_NURBS_GEOMETRY;
const EPS_HELIX_ORTHO: f64 = EPS_NURBS_GEOMETRY;
const EPS_HELIX_PITCH_ALIGNMENT: f64 = EPS_NURBS_GEOMETRY;
const EPS_RELATIVE_TOLERANCE: f64 = EPS_NURBS_COARSE_GEOMETRY;

fn pcurve_weights_are_positive(nurbs: &PcurveNurbs) -> bool {
    match nurbs.pole_rows() {
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { .. } => true,
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points } => {
            points.iter().all(|pole| pole.weight.get() > 0.0)
        }
    }
}

/// Sink for carrier records whose lanes the IR carrier refuses.
///
/// The IR carrier states which lanes disagree; the codec states which source
/// record stated them. The sink is created once by the top-level decode and
/// threaded through every route, so no `return None`, `?` or `.ok()?` between
/// a refusal and the report can drop it, and N refusals in one document stay N
/// notes. Every reader that records a refusal names its record, so each note
/// carries a source location instead of a bare lane count.
#[derive(Debug, Clone, Default)]
pub(crate) struct LaneRefusals {
    notes: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Refused source records not yet given up.
    given_up: Vec<RefusedFrame>,
    /// Refusals recorded since the notes were last taken. A refusal's
    /// give-up is the one entry for the record, so it adds no note.
    refused: usize,
    /// The kind and offset of every frame the sink has given up or holds, so
    /// a record two routes or the native decode read and refuse is given up
    /// once.
    charged: std::collections::BTreeSet<(&'static str, usize)>,
}

/// The frame of a source carrier record a reader framed, which a refusal of
/// the record gives up as a part (`catia.md`, Partial decode).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceFrame<'a> {
    /// The part kind the frame is given up as.
    pub(crate) kind: &'static str,
    /// The frame's offset in the `CATPart` image.
    pub(crate) offset: usize,
    /// The frame's bytes.
    pub(crate) bytes: &'a [u8],
}

#[derive(Debug, Clone)]
struct RefusedFrame {
    kind: &'static str,
    offset: usize,
    bytes: Vec<u8>,
    cause: cadmpeg_ir::unknown::part::Cause,
    why: cadmpeg_ir::report::loss::LossNote,
    /// The records the decode drops because they need this record.
    dropped: Vec<cadmpeg_ir::ids::Identity>,
}

impl LaneRefusals {
    /// An empty sink.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Take every refusal recorded so far, in the order the readers stated
    /// them, and leave the sink empty.
    pub(crate) fn take_notes(&mut self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        self.refused = 0;
        std::mem::take(&mut self.notes)
    }

    /// Append previously collected refusal notes in order.
    pub(crate) fn extend(
        &mut self,
        notes: impl IntoIterator<Item = cadmpeg_ir::report::loss::LossNote>,
    ) {
        self.notes.extend(notes);
    }

    /// Record what an earlier read refused, as a new read of the same records
    /// records it.
    pub(crate) fn repeat(&mut self, read: &Self) {
        self.notes.extend_from_slice(&read.notes);
        self.refused += read.refused;
        for frame in &read.given_up {
            if self.charged.insert((frame.kind, frame.offset)) {
                self.given_up.push(frame.clone());
            }
        }
    }

    /// How many refusals the sink holds, with each refusal of a record
    /// given up.
    ///
    /// The router reads this before and after a route, so it can state how
    /// many records a route refused before it transferred no model.
    pub(crate) fn note_count(&self) -> usize {
        self.notes.len() + self.refused
    }

    /// Give up the frame of every refused source record recorded so far, and
    /// leave the sink without them. `image` is the kept record that holds the
    /// whole file image, when the decode keeps one: each part then keeps only
    /// the digest of its frame and links to that record.
    ///
    /// # Errors
    ///
    /// The refusal of a part a decode cannot give up (`DecodeParts`).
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

    /// Give up the source record framed by `frame`, whose carrier the
    /// document then holds nowhere, for `cause` as `why` states: the IR
    /// carrier refuses lanes that the record states. The give-up is the one
    /// entry for the record, so a further refusal of it adds nothing.
    fn give_up(
        &mut self,
        frame: SourceFrame<'_>,
        cause: cadmpeg_ir::unknown::part::Cause,
        why: cadmpeg_ir::report::loss::LossNote,
    ) {
        self.refused += 1;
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

    /// Whether the sink holds the frame of `kind` at `offset` and has not
    /// given it up yet.
    pub(crate) fn holds(&self, kind: &str, offset: usize) -> bool {
        self.given_up
            .iter()
            .any(|frame| frame.kind == kind && frame.offset == offset)
    }

    /// Names `records` as dropped because they need the frame of `kind` at
    /// `offset` that the sink holds.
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

    pub(crate) fn push_pcurve_circle_plane_mismatch(&mut self, source_offset: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryPcurveCirclePlaneMismatch.note(format!(
                "Withheld a derived spherical pcurve at source offset {source_offset}: its midpoint leaves the edge circle plane"
            )),
        );
    }

    pub(crate) fn push_referenced_rolling_construction(&mut self, source_offset: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryRollingConstructionReadingInferred.note(format!(
                "At source offset {source_offset}, inferred a rolling chart from the eight resolved construction references; construction controls and reference roles remain unassigned."
            )),
        );
    }

    pub(crate) fn push_rolling_offset_reading(&mut self, source_offset: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryRollingOffsetReadingInferred.note(format!(
                "At source offset {source_offset}, inferred offset signs from the native rolling result rails at each support layer."
            )),
        );
    }

    pub(crate) fn push_pcurve_terminal_reading(&mut self, source_offset: usize, control: u32) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryPcurveTerminalReadingInferred.note(format!(
                "At source offset {source_offset}, retained the stored padded single-span pcurve with terminal control {control}; the control's geometric role remains unassigned."
            )),
        );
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
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryRuledSheetExtended.note(format!(
                "For emitted sheet face at source offset {face}, {reading} ruled V window [{}, {}] from stored window [{}, {}]; largest extension {max_extension_mm:.9} mm.",
                recovered[0], recovered[1], original[0], original[1],
            )),
        );
    }

    pub(crate) fn push_rolling_result_window(
        &mut self,
        source_offset: usize,
        stated: [f64; 2],
        chart_end: f64,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryRollingResultWindowInferred.note(format!(
                "Retained the rolling-ball chart [0, {chart_end}] at source offset \
                 {source_offset} instead of the stated result V window [{}, {}]",
                stated[0], stated[1],
            )),
        );
    }

    pub(crate) fn remove_pcurve_circle_plane_mismatch(&mut self, source_offset: usize) {
        let needle = format!("at source offset {source_offset}:");
        let kind = crate::loss::CatiaLossCode::GeometryPcurveCirclePlaneMismatch.kind();
        if let Some(pos) = self
            .notes
            .iter()
            .position(|note| note.code == kind && note.message.contains(&needle))
        {
            self.notes.remove(pos);
        }
    }
    pub(crate) fn push_body_selection_unresolved(&mut self) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyBodySelectionUnresolved.note(
                "The stored visible-body list did not resolve uniquely to body allocations; decoded rosters remain available as neutral subsets.",
            ),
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

    /// Retain the identity that prevented a carrier population from merging.
    pub(crate) fn push_annotation_collision(
        &mut self,
        error: &cadmpeg_ir::annotations::AnnotationIdentityCollision,
    ) {
        self.notes
            .push(crate::loss::CatiaLossCode::SourceAnnotationCollision.note(format!("{error}")));
    }

    /// Record that the zero-entity endpoint-pair and endpoint-locus candidate
    /// search reached its work bound.
    pub(crate) fn push_zero_entity_candidates_bounded(&mut self, limit: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyZeroEntityCandidatesBounded.note(format!(
                "The zero-entity endpoint candidate search reached its bound of {limit} \
                 operations; the endpoint-pair or endpoint-locus candidates it cut short are not \
                 retained."
            )),
        );
    }

    pub(crate) fn push_owned_patch_sense_inferred(&mut self, count: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyOwnedPatchSenseInferred.note(format!(
                "Inferred the face sense of {count} non-rolling-ball sheet faces from their roster member bits and carrier chart parity."
            )),
        );
    }

    pub(crate) fn push_trim_interval_from_carrier_bounds(
        &mut self,
        record: usize,
        bounds: [f64; 2],
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyTrimIntervalFromCarrierBounds.note(format!(
                "For scalar trim record at byte {record}, inferred the varying interval [{}, {}] from the carrier bounds.", bounds[0], bounds[1]
            )),
        );
    }

    pub(crate) fn push_endpoint_station_reading_inferred(
        &mut self,
        record: usize,
        curve: usize,
        parameter: f64,
        first_tag: bool,
    ) {
        let reading = if first_tag {
            "first-scalar tag"
        } else {
            "final-scalar tag"
        };
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyEndpointStationReadingInferred.note(format!(
                "For incidence allocation {record} and curve allocation {curve}, chose the {reading} reading of an ambiguous three-lane endpoint station; native parameter {parameter}."
            )),
        );
    }

    pub(crate) fn push_sampled_endpoint_station_inferred(
        &mut self,
        incidence: usize,
        map: usize,
        parameter: f64,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyEndpointStationReadingInferred.note(format!(
                "For incidence allocation {incidence} and map allocation {map}, interpolated endpoint parameter {parameter} between adjacent native map samples."
            )),
        );
    }

    pub(crate) fn push_shared_boundary_reconciled(
        &mut self,
        [vertex, seed, retry, replaced]: [usize; 4],
        max_gap_mm: f64,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologySharedBoundaryReconciled.note(format!(
                "Chose reconciled native shared-boundary readings for emitted faces with vertex repair on {vertex} faces, seed alignment on {seed} faces, and shared-edge retry on {retry} faces. Replaced shared curves on {replaced} previously admitted faces. Largest discrepancy was {max_gap_mm:.9} mm. Faces can occur in more than one path count."
            )),
        );
    }

    pub(crate) fn push_two_edge_binding_inferred(&mut self, owner_pos: usize, singleton: bool) {
        let sense_evidence = if singleton {
            "the class-61 singleton occurrence bit"
        } else {
            "the recovered loop winding"
        };
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyTwoEdgeBindingInferred.note(format!(
                "For the two-edge face at owner offset {owner_pos}, inferred pcurve binding from endpoint proximity and face sense from {sense_evidence}."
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
        self.notes.push(crate::loss::CatiaLossCode::GeometrySheetSurfaceFitted.note(format!(
            "Transferred fitted B-spline surfaces for {rolling_ball} rolling-ball, {offset} offset, {ruled} ruled, and {extrusion} extrusion sheet faces. The fits use sampled geometric checks."
        )));
    }

    pub(crate) fn push_surface_extrapolation_not_transferred(
        &mut self,
        source: usize,
        descriptors: [(u32, Option<u32>); 2],
        flags: [u8; 3],
        continuation: &[f64],
    ) {
        self.notes.push(crate::loss::CatiaLossCode::GeometrySurfaceExtrapolationNotTransferred.note(format!(
            "For surface record at offset {source}, extrapolation descriptors {descriptors:?}, flags {flags:?}, and continuation values {continuation:?} remain outside the neutral NURBS carrier."
        )));
    }

    pub(crate) fn push_surface_parameters_not_transferred(
        &mut self,
        source: usize,
        parameters: [f64; 8],
    ) {
        self.notes.push(crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.note(format!(
            "Surface record at offset {source}: local U limits {:?}, local V limits {:?}, and affine map coefficients {:?} are omitted from the neutral NURBS carrier, which retains its full knot domains.",
            &parameters[..2], &parameters[2..4], &parameters[4..],
        )));
    }

    pub(crate) fn push_plane_bounds_not_transferred(&mut self, face: usize, bounds: [[f64; 2]; 2]) {
        self.notes.push(crate::loss::CatiaLossCode::GeometryPlaneBoundsNotTransferred.note(format!(
            "The plane carrier for emitted native face {face} retains its origin and axes; native chart bounds {bounds:?} are omitted from the neutral plane support."
        )));
    }

    pub(crate) fn push_surface_weights_inferred(&mut self, source: usize) {
        self.notes.push(crate::loss::CatiaLossCode::GeometrySurfaceWeightsInferred.note(format!(
            "For the rational A5 surface at offset {source}, interpreted extended row controls as reflected-column masks and command-05 leading repeats; these control meanings are inferred."
        )));
    }

    pub(crate) fn push_surface_weight_grid_inferred(&mut self, source: usize) {
        self.notes.push(crate::loss::CatiaLossCode::GeometrySurfaceWeightGridInferred.note(format!(
            "NURBS surface at offset {source} uses an unmarked weight grid or terminal suffix 01 00 01 00 07 01."
        )));
    }

    pub(crate) fn push_nurbs_degree4_interior_inferred(&mut self, source: usize) {
        self.notes.push(crate::loss::CatiaLossCode::GeometryNurbsDegree4InteriorInferred.note(format!(
            "u32le A_34 surface at offset {source} expands a degree-4 multi-span axis with interior multiplicity 2."
        )));
    }

    pub(crate) fn push_plane_pcurve_projected(&mut self, source: usize, gap: f64) {
        self.notes.push(crate::loss::CatiaLossCode::GeometryPlanePcurveProjected.note(format!(
            "Projected the class-18 model curve at offset {source} onto its compatible plane. Positive rational weights bound the lift discrepancy by the largest control-point distance, {gap:.9} mm."
        )));
    }

    pub(crate) fn push_parameter_map_pcurve_accuracy(&mut self, source: usize, tolerance: f64) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred.note(format!(
                "Interpreted class-25 fit tolerance {tolerance} as a model-space bound in mm for the stored plane pcurve at offset {source}; retained its class-20 geometry and the class-18 model curve."
            )),
        );
    }

    pub(crate) fn push_surface_copy_assumed(&mut self, source: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometrySurfaceCopyAssumed.note(format!(
                "Applied an affine class-3d copy transform to the base surface at offset {source}."
            )),
        );
    }

    pub(crate) fn push_directrix_curve_fitted(
        &mut self,
        role: &'static str,
        locator_kind: &'static str,
        locator: u64,
        max_error_mm: f64,
        surface_kind: &'static str,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryDirectrixCurveFitted.note(format!(
                "Fitted the non-exact {role} on a {surface_kind} carrier at {locator_kind} {locator}; measured max distance {max_error_mm:.6} mm."
            )),
        );
    }

    pub(crate) fn push_extrusion_parameter_map(
        &mut self,
        source: usize,
        from: [f64; 2],
        result: [f64; 2],
        ring_bounds: Option<[[f64; 2]; 2]>,
        extended_base: bool,
        identity_continuation: bool,
    ) {
        let reading = if identity_continuation {
            "identity continuation"
        } else {
            "affine source/result correspondence"
        };
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred.note(format!(
                "Inferred the class-14 offset-extrusion {reading} \
                 {from:?} to {result:?} at offset {source}; included face-ring rectangle \
                 {ring_bounds:?} in the retained chart; evaluated beyond the declared \
                 base chart: {extended_base}"
            )),
        );
    }

    pub(crate) fn push_conic_branch_bounds_inferred(&mut self, source: usize, gap: f64) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred.note(format!(
                "For conic support at offset {source}, used agreeing cylinder AABB-center azimuth witnesses and inferred the ellipse branch with smaller extrema discrepancy in each contradicting incident face box; largest stored-box excess {gap:.9} mm."
            )),
        );
    }

    pub(crate) fn push_circle_branch_bounds_inferred(&mut self, source: usize, gap: f64) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred.note(format!(
                "For circular edge support at offset {source}, selected the unambiguous circle branch whose extrema exceed incident face bounds beyond the standard roundoff allowance; raw stored-box excess {gap:.9} mm."
            )),
        );
    }

    pub(crate) fn push_sphere_meridian_inferred(&mut self, source: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryConicBranchBoundsInferred.note(format!(
                "For the great circle at offset {source} between two faces of one sphere, used the plane that the boxes of both faces give."
            )),
        );
    }

    pub(crate) fn push_conic_branch_unresolved(&mut self, edges: u64) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryConicBranchUnresolved
                .note(format!(
                    "{edges} standard circular or elliptic edge(s) keep the full carrier without an interval: no stored witness selects one of the two arcs between the endpoints."
                ))
                .with_count(edges),
        );
    }

    pub(crate) fn push_antipodal_semicircle_inferred(&mut self, source: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryAntipodalSemicircleInferred.note(format!(
                "For antipodal circular edge support at offset {source}, adjacent-face bounds did not distinguish the two semicircles; assigned the positive semicircle from loop ordering."
            )),
        );
    }

    pub(crate) fn push_plane_normal_inferred(&mut self, target: u32, pos: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryPlaneNormalInferred.note(format!(
                "For standard plane surface {target:#x} at offset {pos}, inferred the axis-aligned normal sign from zero-thickness face bounds relative to the part AABB center."
            )),
        );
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
        self.notes.push(
            crate::loss::CatiaLossCode::SourceAllocationReferenceReadingInferred.note(format!(
                "Logical source {source}, allocation record at byte {record}: selected {reading} target {selected} for reference {value}; slot-start target {start}, allocation-end target {end}."
            )),
        );
    }

    pub(crate) fn push_unresolved_5f_carrier(&mut self, tag: u64) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryUnresolvedCarriers.note(format!(
                "Left standard face carrier {tag:#x} unknown because its class-0x5f face node does not name one surface."
            )),
        );
    }

    pub(crate) fn push_e5_nurbs_form_assumed(&mut self, faces: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryE5NurbsFormAssumed
                .note(format!(
                    "{faces} standard freeform face(s) use an E5 NURBS surface in an extended or short form; its stored knots and poles are used."
                ))
                .with_count(cadmpeg_core::decode::u64_from_index(faces)),
        );
    }

    pub(crate) fn push_e5_rolling_ball_form_assumed(&mut self, faces: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryE5FormAssumed
                .note(format!(
                    "{faces} standard freeform face(s) use an E5 rolling-ball record with maximal limits wider than its section or knots wider than its spine range; its stored stations are used."
                ))
                .with_count(cadmpeg_core::decode::u64_from_index(faces)),
        );
    }

    pub(crate) fn push_repeated_owner_slot_inferred(&mut self, rows: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyRepeatedOwnerSlotInferred.note(format!(
                "Selected the second owner face of {rows} standard edge row(s) that repeat one face without one opposite run through the points of the row."
            )),
        );
    }

    pub(crate) fn push_coincident_vertex_fan_inferred(&mut self, vertices: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyCoincidentVertexFanInferred.note(format!(
                "Told {vertices} standard vertex row(s) that share a stored coordinate apart by the faces around each vertex."
            )),
        );
    }

    pub(crate) fn push_table_vertex_tolerance_relaxed(
        &mut self,
        vertices: usize,
        tolerance_mm: f64,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyTableVertexToleranceRelaxed.note(format!(
                "Selected {vertices} standard vertex coordinate(s) from visualization-point entries within the widened {tolerance_mm} mm tolerance."
            )),
        );
    }

    pub(crate) fn push_stored_boundary_open(&mut self, faces: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyStoredBoundaryOpen.note(format!(
                "Transferred {faces} standard face(s) without a loop, because their edge rows and their display boundary do not close."
            )),
        );
    }

    pub(crate) fn push_boundary_run_row_inferred(&mut self, runs: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyBoundaryRunRowInferred.note(format!(
                "Gave {runs} display boundary run(s) the only standard edge row between their ends, although the points between the ends differ."
            )),
        );
    }

    pub(crate) fn push_edge_curve_misses_vertex(
        &mut self,
        widened: usize,
        unranged: usize,
        largest_mm: f64,
    ) {
        let edges = widened + unranged;
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyEdgeCurveMissesVertex.note(format!(
                "The curve of {edges} standard edge(s) misses a stored vertex by at most {largest_mm:.6} mm; {widened} edge(s) state the miss as their tolerance and {unranged} edge(s) keep the curve without a parameter range."
            )),
        );
    }

    pub(crate) fn push_nested_spine_withheld(
        &mut self,
        e5_faces: usize,
        faces: usize,
        cause: &str,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyE5NestedSpineWithheld.note(format!(
                "The E5 result is incomplete and has {e5_faces} face(s). The nested FBB population decodes {faces} face(s) that are withheld, because {cause}."
            )),
        );
    }

    pub(crate) fn push_empty_trim_packet_assumed(&mut self, faces: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyEmptyTrimPacketAssumed.note(format!(
                "Read {faces} trim packet(s) without handles as standard faces without display triangles."
            )),
        );
    }

    pub(crate) fn push_boundary_direction_assumed(&mut self, boundaries: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed.note(format!(
                "{boundaries} standard face boundary(ies) close in both directions and no stored use directs them; each runs with its first edge row."
            )),
        );
    }

    pub(crate) fn push_planar_circle_vertex_refined(
        &mut self,
        vertices: usize,
        max_displacement_mm: f64,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryPlanarCircleVertexRefined.note(format!(
                "Snapped {vertices} planar circle-circle intersection vertex/vertices from stored `05 08 01` positions; maximum displacement {max_displacement_mm:.9} mm."
            )),
        );
    }

    pub(crate) fn push_revolution_winding_pcurves_dropped(&mut self, uses: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryRevolutionWindingPcurvesDropped.note(format!(
                "Discarded {uses} non-planar coedge pcurve use(s) after revolution wire winding flipped their edge arc intervals."
            )),
        );
    }

    pub(crate) fn push_closed_shell_solid_inferred(&mut self, solids: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyClosedShellSolidInferred.note(format!(
                "Promoted {solids} closed manifold owned-patch shell(s) to solid body kind without an explicit native body-kind enum."
            )),
        );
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
        self.notes.push(code.note(format!("{choice} on {faces} emitted sheet faces; largest sampled discrepancy {max_gap_mm:.9} mm.")));
    }

    pub(crate) fn push_rolling_ball_rails_adjusted(&mut self, faces: usize, max_shift_mm: f64) {
        self.notes.push(crate::loss::CatiaLossCode::GeometryRollingBallRailsAdjusted.note(format!(
            "Fitted {faces} rolling-ball sheet faces after moving rail points onto the construction radius. The largest rail-point movement was {max_shift_mm} mm."
        )));
    }

    /// State once that stations of the rolling-ball jet `object_id` take
    /// their angle from their chord.
    pub(crate) fn push_rolling_ball_chord_angles(&mut self, object_id: u32, stations: usize) {
        let note = crate::loss::CatiaLossCode::GeometryRollingBallAngleAssumed.note(format!(
            "{stations} station(s) of the rolling-ball jet of object {object_id:#x} state angle \
             zero while a chord separates their rails; the chord gives the angle."
        ));
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// State once that the rolling-ball jet `object_id` is read from the
    /// `u32le` form of its record.
    pub(crate) fn push_rolling_ball_wide_form(&mut self, object_id: u32) {
        let note = crate::loss::CatiaLossCode::GeometryRollingBallWideFormAssumed.note(format!(
            "The rolling-ball jet of object {object_id:#x} is read from a record that states its \
             integers as u32."
        ));
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// State once that a swept surface takes its profile from the target of
    /// the sampled map at `source`.
    pub(crate) fn push_sampled_map_profile(&mut self, source: usize) {
        let note = crate::loss::CatiaLossCode::GeometrySampledMapProfileAssumed.note(format!(
            "A swept surface names the sampled parameter map at offset {source} as its profile; \
             the first curve of the map is the profile."
        ));
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// State once that a rolling-ball tail inner-limit flag disagrees with its
    /// maximal U limits and knot range while the limits are consistent.
    pub(crate) fn push_rolling_tail_flag_inferred(&mut self, source: usize) {
        let note = crate::loss::CatiaLossCode::GeometryRollingTailFlagInferred.note(format!(
            "A rolling-ball tail at offset {source} states an inner-limit flag that disagrees with \
             its maximal U limits and knot range; the consistent limits are kept."
        ));
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Report exhaustion of a bounded sheet patch search.
    pub(crate) fn push_sheet_patch_search_bounded(
        &mut self,
        search: &str,
        limit: usize,
        unit: &str,
    ) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologySheetPatchSearchBounded.note(format!(
                "The {search} reached its work bound of {limit} {unit}. Later candidates were skipped."
            )),
        );
    }

    /// Record the `7C02` catalog candidates the catalog scan skipped at its
    /// walk allowance.
    pub(crate) fn push_catalog_scan_bounded(&mut self, bounded_candidates: usize) {
        if bounded_candidates == 0 {
            return;
        }
        self.notes.push(
            crate::loss::CatiaLossCode::SourceCatalogScanBounded.note(format!(
                "The 7C02 catalog scan reached its bound of {} walked entry bytes per input \
                 byte; {bounded_candidates} later catalog candidates were not read, and the \
                 object classes they name stay unresolved.",
                crate::catalog::MAX_CATALOG_WALK_BYTES_PER_INPUT_BYTE
            )),
        );
    }

    /// Record the object heads that both head grammars cover in a document
    /// without a head that settles the form.
    pub(crate) fn push_object_head_form_assumed(&mut self, assumed_heads: usize) {
        if assumed_heads == 0 {
            return;
        }
        self.notes.push(
            crate::loss::CatiaLossCode::HistoryObjectHeadFormAssumed.note(format!(
                "{assumed_heads} object head(s) have two readings, and no other head of the \
                 document settles the form; they are read as the form of most other heads, or \
                 else as marked heads.",
            )),
        );
    }

    /// Record the relations that kept no parameter dependencies at the
    /// per-input-byte allowance.
    pub(crate) fn push_relation_dependencies_bounded(&mut self, bounded_relations: usize) {
        if bounded_relations == 0 {
            return;
        }
        self.notes.push(
            crate::loss::CatiaLossCode::HistoryRelationDependenciesBounded.note(format!(
                "The relation parameter dependencies reached their bound of {} kept text bytes \
                 per input byte; {bounded_relations} relations keep no parameter dependencies, \
                 and their expression symbols stay unresolved.",
                crate::native::MAX_RELATION_DEPENDENCY_BYTES_PER_INPUT_BYTE
            )),
        );
    }

    /// Record the B5 faces whose carrier sense or loop orientation withheld the
    /// complete topology plan.
    pub(crate) fn push_b5_faces_withheld(&mut self, face_object_ids: &[u32]) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyB5FacesWithheld.note(format!(
                "The B5 topology plan is withheld: {} b5 03 5f face record(s) have no admitted \
                 carrier sense or a flipped loop, by object id: {}. The graph stays native.",
                face_object_ids.len(),
                crate::loss::identity_statement(face_object_ids)
            )),
        );
    }

    /// Record a planar face whose loops were left unclassified because its
    /// boundaries state more points than the classification bound.
    pub(crate) fn push_planar_boundary_bounded(&mut self, first_loop: &str, points: usize) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyPlanarBoundaryBounded.note(format!(
                "The planar face with loop {first_loop} states {points} boundary points, past \
                 the bound of {} points for classifying loops by containment; its outer and \
                 inner loops stay unclassified.",
                crate::boundary_roles::MAX_PLANAR_BOUNDARY_POINTS
            )),
        );
    }

    /// Record the B5 topology runs of one object stream that were read without
    /// their isolated geometry at the attached-bytes allowance.
    pub(crate) fn push_b5_population_bounded(&mut self, bounded_runs: usize) {
        if bounded_runs == 0 {
            return;
        }
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyB5PopulationBounded.note(format!(
                "The B5 topology populations of one object stream reached their bound of {} \
                 attached geometry bytes per stream byte; {bounded_runs} topology runs were \
                 read without the isolated geometry frames they reference, and those \
                 surfaces stay unresolved for them.",
                crate::families::b5::graph::MAX_ATTACHED_GEOMETRY_PER_STREAM_BYTE
            )),
        );
    }

    /// Record that a standard-family topology evidence search reached its
    /// local work bound. `detail` names the bound and the evidence it skipped.
    pub(crate) fn push_standard_search_bounded(&mut self, detail: impl std::fmt::Display) {
        self.notes.push(
            crate::loss::CatiaLossCode::TopologyStandardSearchBounded.note(detail.to_string()),
        );
    }

    /// Record one refusal against the record that stated it.
    fn push(
        &mut self,
        record: impl std::fmt::Display,
        error: &cadmpeg_ir::geometry::nurbs::NurbsError,
    ) {
        self.notes.push(lane_refusal_note(record, error));
    }

    /// Record one refusal a lane solver stated, against the record that stated
    /// the lanes.
    ///
    /// This is the sink for a solver that answers "no representation" without
    /// an IR carrier error, such as a jet whose stored samples do not lower to
    /// a B-spline.
    pub(crate) fn push_solver(&mut self, record: impl std::fmt::Display, detail: &str) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.note(format!(
                "A CATIA carrier record states lanes the reader cannot lower: {record} {detail}"
            )),
        );
    }

    /// Record a refused source-stated parameter range against the record that
    /// stated it.
    fn push_range(&mut self, record: impl std::fmt::Display, range: [f64; 2]) {
        self.notes.push(
            crate::loss::CatiaLossCode::GeometryParameterRangeInvalid.note(format!(
                "A CATIA record states a parameter range the reader refuses: \
             {record} states [{}, {}]",
                range[0], range[1]
            )),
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

/// Whether a source-stated parameter range is readable, and a named refusal in
/// the sink when it is not.
///
/// The range is a value the record states, so a non-finite bound or a bound pair
/// that does not increase is a refused record. `strict` states whether the two
/// bounds must differ.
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

/// Record a carrier refusal against the record that stated it, and answer
/// `None`.
///
/// A record of the right kind whose lanes the IR carrier refuses is not a
/// record of another kind: the reader answers `None` for the record it is
/// reading, and the refusal travels, named, in the sink the caller owns.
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

/// Record a carrier refusal against the source record that stated it, give
/// up that record's frame, and answer `None`.
///
/// This is [`note_refusal`] for a reader of a source carrier record, whose
/// refused lanes leave the document without that carrier; a carrier the
/// decoder derives from records it keeps, or a record the caller keeps in
/// another form, goes through [`note_refusal`].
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

/// The poles a record states, refused at the first one that is not finite.
pub(crate) fn finite_poles(
    field: &str,
    poles: Vec<Point3>,
) -> Result<Vec<FinitePoint3>, NurbsError> {
    poles
        .into_iter()
        .enumerate()
        .map(|(index, pole)| {
            FinitePoint3::new(pole).ok_or_else(|| NurbsError::NonFinitePole {
                field: field.to_owned(),
                index,
            })
        })
        .collect()
}

/// The weights a record states, refused at the first one no pole can carry.
pub(crate) fn usable_weights(
    field: &str,
    weights: Vec<f64>,
) -> Result<Vec<cadmpeg_ir::scalar::NonZeroReal>, NurbsError> {
    weights
        .into_iter()
        .enumerate()
        .map(|(index, weight)| {
            cadmpeg_ir::scalar::NonZeroReal::new(weight).ok_or_else(|| NurbsError::UnusableWeight {
                field: field.to_owned(),
                index,
                weight,
            })
        })
        .collect()
}

/// Reverse a supported pcurve over an increasing source-stated range.
///
/// Invalid source ranges and reconstructed NURBS lanes record a refusal.
/// Other failures return `None` for unsupported geometry or a non-finite
/// analytic reconstruction.
pub(crate) fn reverse_pcurve_geometry(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<PcurveGeometry> {
    if !readable_range(range, true, refusal, record) {
        return None;
    }
    match geometry {
        PcurveGeometry::Line(line_pcurve) => {
            let origin = line_pcurve.origin().as_raw();
            let direction = line_pcurve.direction().as_raw();
            let origin = FinitePoint2::new(Point2::new(
                range[1].mul_add(direction.u, range[0].mul_add(direction.u, origin.u)),
                range[1].mul_add(direction.v, range[0].mul_add(direction.v, origin.v)),
            ));
            origin.map(|origin| {
                PcurveGeometry::Line(cadmpeg_ir::geometry::pcurve::LinePcurve::new(
                    origin,
                    line_pcurve.direction().reversed(),
                ))
            })
        }
        PcurveGeometry::Nurbs { nurbs } => {
            if !pcurve_weights_are_positive(nurbs) {
                return None;
            }
            let reversed_knots = reverse_knots(nurbs.knots(), range);
            let mut poles = match nurbs.pole_rows() {
                cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { points } => {
                    cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial {
                        points: points.clone(),
                    }
                }
                cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points } => {
                    cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational {
                        points: points.clone(),
                    }
                }
            };
            poles.reverse();
            note_refusal(
                KnotVector::new(reversed_knots).and_then(|knots| {
                    PcurveNurbs::new(nurbs.degree(), knots, poles, nurbs.periodic())
                }),
                refusal,
                record,
            )
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
        }
        PcurveGeometry::PolarNurbs { nurbs } => {
            let mut poles = nurbs.pole_rows().clone();
            poles.reverse();
            note_refusal(
                KnotVector::new(reverse_knots(nurbs.knots(), range)).and_then(|knots| {
                    PolarPcurveNurbs::new(nurbs.degree(), knots, poles, nurbs.periodic())
                }),
                refusal,
                record,
            )
            .map(|nurbs| PcurveGeometry::PolarNurbs { nurbs })
        }
        PcurveGeometry::SphericalGreatCircle(circle) => circle
            .reflected(range[0] + range[1])
            .map(PcurveGeometry::SphericalGreatCircle),
        _ => None,
    }
}

/// Reverse a supported model-space curve over an increasing native range.
///
/// Invalid source ranges and reconstructed NURBS lanes record a refusal,
/// as in [`reverse_pcurve_geometry`]. Unsupported geometry and non-finite
/// analytic reconstructions return `None`.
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
            let reference = reference.scale(end.cos()) + tangent.scale(end.sin());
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
        _ => None,
    }
}

/// Reflect knots without summing the interval endpoints. Subtracting from
/// the nearer endpoint preserves small spans at large parameter offsets.
pub(crate) fn reverse_knots(knots: &[f64], [lower, upper]: [f64; 2]) -> Vec<f64> {
    let mut reversed = knots.to_vec();
    reversed.reverse();
    for knot in &mut reversed {
        let reflected = if (*knot - lower).abs() <= (upper - *knot).abs() {
            upper - (*knot - lower)
        } else {
            lower + (upper - *knot)
        };
        *knot = if reflected == 0.0 { 0.0 } else { reflected };
    }
    reversed
}

/// Reverse a NURBS carrier in the stated parameter chart.
pub(crate) fn reverse_nurbs_curve(
    curve: &NurbsCurve,
    range: [f64; 2],
) -> Result<NurbsCurve, NurbsError> {
    if !range.into_iter().all(f64::is_finite) || range[0] > range[1] {
        let message = "reversal range must be finite and ordered".to_owned();
        return Err(NurbsError::Structure(message));
    }
    let mut poles = match curve.pole_rows() {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                points: points.clone(),
            }
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational {
                points: points.clone(),
            }
        }
    };
    poles.reverse();
    let knots = KnotVector::new(reverse_knots(curve.knots(), range))?;
    NurbsCurve::new(curve.degree(), knots, poles, curve.periodic())
}

/// State one trim endpoint inside the carrier domain, or refuse it.
///
/// The record states the interval and the IR carrier states the domain, so the
/// two agree only inside the parameter rounding the knot lane carries.
/// `tolerance` names that band. An endpoint beyond the band states a different
/// interval rather than a rounded one, so it is refused; only the excess the
/// band admits is mapped onto the domain end. A domain the carrier states in
/// the wrong order admits no endpoint at all.
fn domain_endpoint(parameter: f64, [lower, upper]: [f64; 2], tolerance: f64) -> Option<f64> {
    if !(lower - tolerance..=upper + tolerance).contains(&parameter) {
        return None;
    }
    if parameter < lower {
        return Some(lower);
    }
    if parameter > upper {
        return Some(upper);
    }
    Some(parameter)
}

/// Normalize the parameter interval for a model-space carrier.
///
/// The interval is a value the record states, so a non-finite bound, a bound
/// pair that does not increase, and a circular sweep this reader cannot
/// normalize are each a refused record named in the sink, not a record of
/// another kind. The remaining `None` exits re-read a domain the IR carrier
/// already refined.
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
    (|| match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let [lower, upper] = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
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
                // Correct only endpoints outside the domain; retain interior trims.
                let [start, end] = range;
                Some([
                    domain_endpoint(start, [lower, upper], tolerance)?,
                    domain_endpoint(end, [lower, upper], tolerance)?,
                ])
            }
        }
        _ => Some(range),
    })()
}

/// Reverse a cone-helix construction over its complete angular domain.
///
/// The construction uses the angle itself as the curve parameter. Reversing
/// the interval therefore changes the radial frame, axial rise, and handedness
/// while preserving the same increasing parameter range. Other procedural
/// curve families require family-specific support-side mappings and are not
/// admitted here.
pub(crate) fn reverse_helix_definition(
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<(ProceduralCurveDefinition, [f64; 2])> {
    let ProceduralCurveDefinition::Helix(helix_payload) = definition else {
        return None;
    };
    if !readable_range(range, true, refusal, record) {
        return None;
    }
    if !(range[1] - range[0]).is_finite() {
        refusal.push_range(record, range);
        return None;
    }
    (|| {
        let angle_range = helix_payload.angle_range();
        let center = helix_payload.center().as_raw();
        let major = helix_payload.major();
        let minor = helix_payload.minor();
        let pitch = helix_payload.pitch();
        let apex_factor = helix_payload.apex_factor();
        let axis = helix_payload.axis();

        if range != angle_range.get() {
            return None;
        }
        let angle_sum = range[0] + range[1];
        let sum_revolutions = angle_sum / std::f64::consts::TAU;
        let radial_scale_at_sum = 1.0 + apex_factor.get() * sum_revolutions;
        if !angle_sum.is_finite() || !radial_scale_at_sum.is_finite() || radial_scale_at_sum == 0.0
        {
            return None;
        }
        let major_at_end = major.scale(angle_sum.cos()) + minor.scale(angle_sum.sin());
        let minor_at_end = major.scale(angle_sum.sin()) - minor.scale(angle_sum.cos());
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
            range,
        ))
    })()
}

/// Normalize an increasing circular interval to the canonical one-turn domain.
pub(crate) fn canonical_periodic_range(range: [f64; 2]) -> Option<[f64; 2]> {
    let sweep = range[1] - range[0];
    if !sweep.is_finite() || sweep <= 0.0 || sweep > std::f64::consts::TAU + EPS_PERIODIC_SWEEP {
        return None;
    }
    let mut start = range[0].rem_euclid(std::f64::consts::TAU);
    if std::f64::consts::TAU - start <= EPS_PERIODIC_SWEEP {
        start = 0.0;
    }
    Some([start, start + sweep])
}

/// Angle-parameterized degree-1 cache for an exact circular helix.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CircularHelixCache {
    /// Piecewise-linear curve cache on the construction's angle interval.
    pub(crate) curve: NurbsCurve,
    /// Maximum radial sagitta deviation in model length units.
    pub(crate) fit_tolerance: FitTolerance,
}

/// Fit a circular helix with a bounded angle-parameterized polyline cache.
///
/// `None` states that the construction has no exact circular helix cache;
/// the curve still transfers. Source interval and IR lane refusals reach the
/// sink.
pub(crate) fn circular_helix_cache(
    construction: &ProceduralCurveDefinition,
    requested_tolerance: PositiveReal,
    refusal: &mut LaneRefusals,
    record: &str,
) -> Option<CircularHelixCache> {
    let requested_tolerance = requested_tolerance.get();
    let ProceduralCurveDefinition::Helix(helix_payload) = construction else {
        return None;
    };
    let angle_range = helix_payload.angle_range();
    if !readable_range(angle_range.get(), true, refusal, record) {
        return None;
    }
    let [angle_start, angle_end] = angle_range.get();
    if !(angle_end - angle_start).is_finite() {
        refusal.push_range(record, angle_range.get());
        return None;
    }
    let major = helix_payload.major();
    let minor = helix_payload.minor();
    let pitch = helix_payload.pitch();
    let apex_factor = helix_payload.apex_factor();
    let axis = helix_payload.axis();

    let axis_norm = axis.x.hypot(axis.y).hypot(axis.z);
    let radius = major.x.hypot(major.y).hypot(major.z);
    let minor_radius = minor.x.hypot(minor.y).hypot(minor.z);
    let pitch_norm = pitch.x.hypot(pitch.y).hypot(pitch.z);
    let normalized_dot = |left: &Vector3, right: &Vector3| {
        (left.x / left.x.hypot(left.y).hypot(left.z))
            * (right.x / right.x.hypot(right.y).hypot(right.z))
            + (left.y / left.x.hypot(left.y).hypot(left.z))
                * (right.y / right.x.hypot(right.y).hypot(right.z))
            + (left.z / left.x.hypot(left.y).hypot(left.z))
                * (right.z / right.x.hypot(right.y).hypot(right.z))
    };
    if !radius.is_finite()
        || radius <= 0.0
        || !minor_radius.is_finite()
        || minor_radius <= 0.0
        || !axis_norm.is_finite()
        || (axis_norm - 1.0).abs() > EPS_HELIX_FRAME
        || !pitch_norm.is_finite()
        || (radius - minor_radius).abs() > EPS_HELIX_RADIUS * radius.max(minor_radius)
        || apex_factor.get() != 0.0
    {
        return None;
    }
    let normalized_dot_major_minor = normalized_dot(major, minor);
    let normalized_dot_major_axis = normalized_dot(major, axis);
    let normalized_dot_minor_axis = normalized_dot(minor, axis);
    let normalized_dot_pitch_axis = if pitch_norm == 0.0 {
        1.0
    } else {
        normalized_dot(pitch, axis)
    };
    if !normalized_dot_major_minor.is_finite()
        || normalized_dot_major_minor.abs() > EPS_HELIX_ORTHO
        || !normalized_dot_major_axis.is_finite()
        || normalized_dot_major_axis.abs() > EPS_HELIX_ORTHO
        || !normalized_dot_minor_axis.is_finite()
        || normalized_dot_minor_axis.abs() > EPS_HELIX_ORTHO
        || !normalized_dot_pitch_axis.is_finite()
        || normalized_dot_pitch_axis.abs() < 1.0 - EPS_HELIX_PITCH_ALIGNMENT
    {
        return None;
    }
    let sweep = angle_range[1] - angle_range[0];
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let relative_tolerance = requested_tolerance / radius;
    // The step whose chord sagitta is the requested tolerance is
    // `2 * acos(1 - relative_tolerance)`. The requested tolerance is positive
    // and the refusals above state `radius > 0`, so the relative tolerance is
    // positive and `1 - relative_tolerance` never passes `acos`'s upper bound.
    // It passes the lower bound when the tolerance reaches the diameter, and
    // that is a stated step rather than a value out of domain: a tolerance at
    // or past the diameter bounds every chord of the circle, so the step it
    // states is the whole turn. Each of the three states has its own arm here.
    let max_step = if relative_tolerance < EPS_RELATIVE_TOLERANCE {
        2.0 * (2.0 * relative_tolerance).sqrt()
    } else if relative_tolerance <= 2.0 {
        2.0 * (1.0 - relative_tolerance).acos()
    } else {
        2.0 * std::f64::consts::PI
    };
    if !max_step.is_finite() || max_step <= 0.0 {
        return None;
    }
    // Both refusals above bound the quotient: `sweep` and `max_step` are each
    // finite and positive, so the quotient is positive and ceils to at least
    // one segment. No floor stands here.
    let segment_count = (sweep / max_step).ceil();
    if !segment_count.is_finite() || segment_count > crate::MAX_EXACT_ARC_SPANS {
        return None;
    }
    let segment_count = truncate_f64_to_usize(segment_count)?;
    let step = sweep / f64_from_index(segment_count)?;
    let mut samples = Vec::new();

    for index in 0..=segment_count {
        let parameter = if index == segment_count {
            angle_range[1]
        } else {
            angle_range[0] + f64_from_index(index)? * step
        };
        if !parameter.is_finite() {
            return None;
        }
        let point = circular_helix_point(construction, parameter)?;
        samples.push((parameter, point));
    }
    if !samples
        .windows(2)
        .all(|pair| pair[0].0.is_finite() && pair[0].0 < pair[1].0)
    {
        return None;
    }
    let sine = (step * 0.25).sin();
    let fit_tolerance = (radius * sine) * (2.0 * sine);

    let mut knots = Vec::new();

    knots.push(angle_range[0]);
    knots.extend(samples.iter().map(|(parameter, _)| *parameter));
    knots.push(angle_range[1]);

    let mut controls = Vec::new();

    controls.extend(samples.into_iter().map(|(_, point)| point));
    let curve = note_refusal(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, controls, None, false),
        refusal,
        record,
    )?;
    FitTolerance::try_new(fit_tolerance)
        .ok()
        .map(|fit_tolerance| CircularHelixCache {
            curve,
            fit_tolerance,
        })
}

fn circular_helix_point(construction: &ProceduralCurveDefinition, angle: f64) -> Option<Point3> {
    let ProceduralCurveDefinition::Helix(helix_payload) = construction else {
        return None;
    };
    let angle_range = helix_payload.angle_range();
    let center = helix_payload.center().as_raw();
    let major = helix_payload.major();
    let minor = helix_payload.minor();
    let pitch = helix_payload.pitch();

    if !angle.is_finite() || angle_range[0] >= angle_range[1] {
        return None;
    }
    let revolution_fraction = angle / std::f64::consts::TAU;
    if !revolution_fraction.is_finite() {
        return None;
    }
    let point = Point3::new(
        center.x + major.x * angle.cos() + minor.x * angle.sin() + pitch.x * revolution_fraction,
        center.y + major.y * angle.cos() + minor.y * angle.sin() + pitch.y * revolution_fraction,
        center.z + major.z * angle.cos() + minor.z * angle.sin() + pitch.z * revolution_fraction,
    );
    point.is_finite().then_some(point)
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
    for index in 0..knots.len() - 1 {
        let h = knots[index + 1] - knots[index];
        if !h.is_finite() || h <= 0.0 {
            return None;
        }
        let p0 = points[index];
        let p1 = points[index + 1];
        let d0 = first[index];
        let d1 = first[index + 1];
        let dd0 = second[index];
        let dd1 = second[index + 1];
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
        full_knots.extend([knots[index + 1]; 6]);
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

/// The least and the greatest parameter of `surface` on each axis.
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

/// The abscissae of the pole of `surface` nearest to `point`.
pub(crate) fn nearest_pole_parameters(surface: &NurbsSurface, point: Point3) -> Option<Point2> {
    let mut nearest: Option<(f64, [usize; 2])> = None;
    for u in 0..surface.u_count() {
        for v in 0..surface.v_count() {
            let distance = surface.pole(u, v)?.get().distance(point);
            if nearest.is_none_or(|(least, _)| distance < least) {
                nearest = Some((distance, [u, v]));
            }
        }
    }
    let [u, v] = nearest?.1;
    // The mean of the knots inside the support of a pole is its abscissa.
    let abscissa = |knots: &[f64], degree: u32, index: usize| {
        let inner = knots.get(index + 1..=index + usize::try_from(degree).ok()?)?;
        let mean = inner.iter().sum::<f64>() / f64::from(degree);
        mean.is_finite().then_some(mean)
    };
    Some(Point2::new(
        abscissa(surface.u_knots(), surface.u_degree(), u)?,
        abscissa(surface.v_knots(), surface.v_degree(), v)?,
    ))
}

pub(crate) fn pole_count(multiplicities: &[u32], degree: u32) -> Option<u32> {
    multiplicities
        .iter()
        .try_fold(0u32, |sum, value| sum.checked_add(*value))?
        .checked_sub(degree.checked_add(1)?)
}

#[cfg(test)]
mod tests {
    mod floating_point_extremes;

    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveReal;

    use super::{
        canonical_model_curve_range, circular_helix_cache, circular_helix_point,
        quintic_jet_bspline, reverse_curve_geometry, reverse_helix_definition,
        reverse_pcurve_geometry, LaneRefusals,
    };
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    const DOMAIN_ROUNDING: f64 = 1.0e-12;

    #[test]
    // These checked constructors must accept the explicit test fixtures.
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
        // Domain corrections do not add a refused source range.
        assert!(refusal.take_notes().is_empty());

        // A source-stated interval that does not increase is a refused record.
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
        let geometry = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(2.0, -1.0),
                Point2::new(3.0, 4.0),
            )
            .expect("valid LinePcurve fixture"),
        );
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
        use cadmpeg_ir::geometry::analytic::EllipseCurve;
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

        let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                4.0,
                2.0,
            )
            .expect("ellipse"),
        ));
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
        let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, -1.0, 4.0),
                Vector3::new(3.0, 4.0, -2.0)
                    .unit()
                    .expect("nonzero fixture direction"),
            )
            .expect("valid LineCurve fixture"),
        ));
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(2.0, -1.0, 4.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
            )
            .expect("valid CircleCurve fixture"),
        ));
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
    // These checked constructors must accept the explicit test fixtures.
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
            { reverse_helix_definition(&definition, range, &mut refusal, "test helix") }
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
    // These checked constructors must accept the explicit test fixtures.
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
    // These checked constructors must accept the explicit test fixtures.
    fn surface_isocurve_rejects_nonfinite_output() {
        let surface = |control_points: Vec<Point3>, weights: Option<Vec<f64>>| {
            NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    control_points.chunks(2).map(<[_]>::to_vec).collect(),
                    weights.map(|values| values.chunks(2).map(<[_]>::to_vec).collect()),
                ),
                false,
            )
            .unwrap()
        };
        assert!(cadmpeg_ir::eval::nurbs_surface_isocurve(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface(
                vec![
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point3::new(-f64::MAX, 0.0, 0.0),
                    Point3::new(-f64::MAX, 0.0, 0.0),
                ],
                Some(vec![1.0, 1.0, -0.5, -0.5]),
            ),
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
            0.5
        )
        .expect("build the NURBS surface isocurve")
        .is_none());
    }

    #[test]
    fn circular_helix_cache_preserves_exact_interval_endpoints() {
        let range = [0.125, 1.570_797_917_999_999_6];
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                range,
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(0.0, 0.0, 0.0),
                    major: Vector3::new(1.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 1.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 1.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("valid HelixCurveConstruction fixture"),
        );

        let cache = circular_helix_cache(
            &definition,
            PositiveReal::new(1.0e-4).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record",
        )
        .expect("valid helix");
        assert_eq!(cache.curve.knots()[1], range[0]);
        assert_eq!(cache.curve.knots()[cache.curve.knots().len() - 2], range[1]);
        assert!(cache.fit_tolerance.get() > 0.0);
    }

    /// A tolerance at or past the diameter bounds every chord, so the step it
    /// states is the whole turn.
    ///
    /// The three arms are value-identical to the clamp they replaced on every
    /// input this route admits, so no test separates the shapes. What proves
    /// the clamp is gone is the census: no clamp remains in this file.
    /// This test states the value the whole-turn arm answers.
    #[test]
    fn a_relative_tolerance_at_or_past_the_diameter_states_the_whole_turn() {
        // The sweep is longer than a half turn and shorter than a whole one,
        // so a step of the whole turn states one segment and any shorter step
        // states more than one.
        let range = [0.0, 4.0];
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                range,
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(0.0, 0.0, 0.0),
                    major: Vector3::new(1.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 1.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 1.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("valid HelixCurveConstruction fixture"),
        );
        // The major axis is a unit vector, so the radius is one and the
        // requested tolerance is the relative tolerance.
        let cache = |tolerance| {
            circular_helix_cache(
                &definition,
                PositiveReal::new(tolerance).expect("positive fixture tolerance"),
                &mut crate::nurbs::LaneRefusals::new(),
                "test record",
            )
            .expect("a stated step")
        };
        let fine = cache(1.0e-4);
        let diameter = cache(2.0);
        let past = cache(2.5);
        assert_eq!(past.curve.knots(), diameter.curve.knots());
        assert_eq!(
            past.curve.control_points(),
            diameter.curve.control_points(),
            "the diameter and every tolerance past it state one step"
        );
        assert!(fine.curve.control_points().len() > past.curve.control_points().len());
    }

    #[test]
    fn circular_helix_frame_validation_is_scale_independent() {
        const SMALL_ADMITTED_HELIX_RADIUS: f64 = 1.0e-10;
        let radius = SMALL_ADMITTED_HELIX_RADIUS;
        let definition = |minor| {
            ProceduralCurveDefinition::Helix(
                cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                    [0.0, 1.0],
                    cadmpeg_ir::geometry::helix::HelixFrame {
                        center: Point3::new(0.0, 0.0, 0.0),
                        major: Vector3::new(radius, 0.0, 0.0),
                        minor,
                        pitch: Vector3::new(0.0, 0.0, 1.0),
                        axis: Vector3::new(0.0, 0.0, 1.0),
                    },
                    0.0,
                    None,
                )
                .expect("valid HelixCurveConstruction fixture"),
            )
        };

        assert!(circular_helix_cache(
            &definition(Vector3::new(0.0, radius, 0.0)),
            PositiveReal::new(1.0e-4).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_some());
        assert!(circular_helix_cache(
            &definition(Vector3::new(0.0, 2.0 * radius, 0.0)),
            PositiveReal::new(1.0e-4).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
        assert!(circular_helix_cache(
            &definition(Vector3::new(radius, 0.0, 0.0)),
            PositiveReal::new(1.0e-4).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
    }

    #[test]
    fn circular_helix_cache_rejects_invalid_frame_and_output() {
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                [0.0, 1.0],
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(0.0, 0.0, 0.0),
                    major: Vector3::new(1.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 1.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 1.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("valid HelixCurveConstruction fixture"),
        );
        let mut non_axial_pitch = definition.clone();
        if let ProceduralCurveDefinition::Helix(helix_payload) = &mut non_axial_pitch {
            let angle_range = *helix_payload.angle_range();
            let center = *helix_payload.center().as_raw();
            let major = *helix_payload.major();
            let minor = *helix_payload.minor();
            let apex_factor = helix_payload.apex_factor();
            let axis = *helix_payload.axis();
            *helix_payload = cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                angle_range.get(),
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center,
                    major: major.get(),
                    minor: minor.get(),
                    pitch: Vector3::new(1.0, 0.0, 0.0),
                    axis: axis.get(),
                },
                apex_factor.get(),
                None,
            )
            .expect("valid HelixCurveConstruction fixture");
        }
        assert!(circular_helix_cache(
            &non_axial_pitch,
            PositiveReal::new(1.0e-4).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());

        let overflowing_points = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                [0.0, 1.0],
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(f64::MAX, 0.0, 0.0),
                    major: Vector3::new(f64::MAX, 0.0, 0.0),
                    minor: Vector3::new(0.0, f64::MAX, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 0.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("valid HelixCurveConstruction fixture"),
        );
        assert!(circular_helix_cache(
            &overflowing_points,
            PositiveReal::new(f64::MAX).expect("positive fixture tolerance"),
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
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
    // These checked constructors must accept the explicit test fixtures.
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
        // The give-up is the one entry for the record's lost carrier.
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
        let geometry = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(2.0, -1.0),
                Point2::new(3.0, 4.0),
            )
            .expect("valid LinePcurve fixture"),
        );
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
        assert_eq!(
            reverse_curve_geometry(
                &CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0)
                            .unit()
                            .expect("nonzero fixture direction"),
                    )
                    .expect("valid LineCurve fixture"),
                )),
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

    #[test]
    fn quintic_jet_builds_a_bspline_for_a_straight_two_site_jet() {
        let run = || {
            quintic_jet_bspline(
                5,
                &[0.0, 1.0],
                &[[0.0, 0.0], [1.0, 0.0]],
                &[[1.0, 0.0], [1.0, 0.0]],
                &[[0.0, 0.0], [0.0, 0.0]],
            )
        };
        assert!(run().is_some());
    }

    #[test]
    fn circular_helix_cache_builds_a_unit_pitch_helix() {
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                [0.0, 1.0],
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(0.0, 0.0, 0.0),
                    major: Vector3::new(1.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 1.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 1.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("valid helix fixture"),
        );
        let tolerance = PositiveReal::new(2.0).expect("positive fixture tolerance");
        assert!(circular_helix_cache(
            &definition,
            tolerance,
            &mut LaneRefusals::new(),
            "test record"
        )
        .is_some());
    }

    #[test]
    fn annotation_collision_states_one_note_with_its_message() {
        let collision = cadmpeg_ir::annotations::AnnotationIdentityCollision {
            id: "catia:test:curve#duplicate".to_string(),
        };
        let mut refusal = LaneRefusals::new();
        refusal.push_annotation_collision(&collision);
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].message, collision.to_string());
    }

    #[test]
    fn solver_refusal_note_names_the_record_and_reason() {
        let mut refusal = LaneRefusals::new();
        refusal.push_solver("a5 record", "jet does not close");
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].message.contains("a5 record jet does not close"));
    }

    #[test]
    fn a_circular_helix_counts_its_pitch_from_angle_zero() {
        let helix = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                [std::f64::consts::PI, std::f64::consts::TAU],
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: Point3::new(0.0, 0.0, 0.0),
                    major: Vector3::new(1.0, 0.0, 0.0),
                    minor: Vector3::new(0.0, 1.0, 0.0),
                    pitch: Vector3::new(0.0, 0.0, 1.0),
                    axis: Vector3::new(0.0, 0.0, 1.0),
                },
                0.0,
                None,
            )
            .expect("admitted helix"),
        );
        let point = circular_helix_point(&helix, std::f64::consts::PI).expect("finite helix point");
        assert!((point.x + 1.0).abs() < DOMAIN_ROUNDING);
        assert!((point.z - 0.5).abs() < DOMAIN_ROUNDING);
    }

    #[test]
    fn remove_pcurve_circle_plane_mismatch_clears_matching_offset_only() {
        let mut refusal = LaneRefusals::new();
        refusal.push_pcurve_circle_plane_mismatch(100);
        refusal.push_pcurve_circle_plane_mismatch(200);
        refusal.remove_pcurve_circle_plane_mismatch(100);
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].message.contains("at source offset 200:"));
    }
}
