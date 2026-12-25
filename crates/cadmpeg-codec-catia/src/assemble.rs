// SPDX-License-Identifier: Apache-2.0
//! Shared emit scaffolding used by two or more family decode routes.
//!
//! Byte-provenance annotation, raw-payload preservation, unresolved-carrier
//! loss accounting, neutral-model admissibility, source metadata, generic
//! vector/range helpers, and the metadata/geometry/container report builders.

use cadmpeg_core::decode::unique_index;

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{FaceId, UnknownId};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;
use cadmpeg_ir::SourceObjectAssociation;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::container::ContainerScan;
use crate::loss::{identity_statement, CatiaLossCode};
use crate::resource;

pub(crate) fn cgm_source(
    kind: &str,
    tag: u32,
) -> Result<SourceObjectAssociation, cadmpeg_core::CodecError> {
    cgm_source_key(kind, format_args!("{tag:06x}"))
}

pub(crate) fn cgm_source_key(
    kind: &str,
    key: impl std::fmt::Display,
) -> Result<SourceObjectAssociation, cadmpeg_core::CodecError> {
    let object_id = format!("cgm-{kind}:{key}");
    let object_id = cadmpeg_core::text::NonBlankString::new(object_id).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("CATIA CGM source object id is blank")
    })?;
    Ok(SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        object_id,
        instance_path: Vec::new(),
    })
}

/// Note `key`'s exactness and, unless the decoder derived it, its provenance.
/// The decode keeps only provenance it can place in a stream of the file.
pub(crate) fn annotate(
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    stream_name: &str,
    offset: impl Into<Option<u64>>,
    tag: impl std::fmt::Display,
    exactness: Exactness,
) -> Result<(), cadmpeg_core::CodecError> {
    let key = key.into();
    if exactness == Exactness::Derived {
        annotations.exactness(key, exactness);
        return Ok(());
    }
    let tag = tag.to_string();
    annotations.annotate(
        key,
        format_args!("catia:{stream_name}"),
        offset,
        &tag,
        exactness,
    )
}

/// Removes the topology and the pcurves of a trial that the route does not
/// keep. The carriers that the trial added differ by route.
pub(crate) fn clear_trial_topology(ir: &mut CadIr) {
    ir.geometry.bodies.clear();
    ir.geometry.regions.clear();
    ir.geometry.shells.clear();
    ir.geometry.faces.clear();
    ir.geometry.loops.clear();
    ir.geometry.coedges.clear();
    ir.geometry.edges.clear();
    ir.geometry.pcurves.clear();
}

/// One give-up for each face, undecoded for `cause` under `code`.
pub(crate) fn give_up_faces<F: Into<cadmpeg_ir::ids::Identity>>(
    faces: impl IntoIterator<Item = F>,
    code: CatiaLossCode,
    cause: &'static str,
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> {
    let code = code.kind();
    faces.into_iter().map(move |face| {
        cadmpeg_ir::unknown::part::GivenUpRecord::new(
            face,
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            format_args!("{code}: {cause}"),
        )
        .loss()
    })
}

/// Judge one candidate neutral model after canonicalizing arena order.
///
/// Matches [`DecodeResult::new`](cadmpeg_ir::codec::DecodeResult::new), which
/// sorts arenas by entity id before a document leaves the codec. Admission uses
/// [`cadmpeg_ir::CATIA_ADMISSION`], not full final-document validation.
pub(crate) fn neutral_model_is_admissible(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending_unknowns: &[UnknownRecord],
) -> Result<bool, cadmpeg_core::CodecError> {
    ir.finalize();
    cadmpeg_ir::admits_with_additional_native_identities(
        ctx,
        ir,
        pending_unknowns.iter().map(|record| record.id().as_str()),
        cadmpeg_ir::CATIA_ADMISSION,
    )
}

/// Judge one candidate neutral model as [`neutral_model_is_admissible`] does.
///
/// `None` admits the model. Otherwise return the faces that the findings name
/// through their boundary, geometry, or owners. A finding on another entity
/// names no face.
pub(crate) fn inadmissible_faces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending_unknowns: &[UnknownRecord],
) -> Result<Option<BTreeSet<FaceId>>, cadmpeg_core::CodecError> {
    ir.finalize();
    let report = cadmpeg_ir::validate::admit::admit_with_native_unknowns(
        ctx,
        ir,
        ("catia", pending_unknowns),
        None,
        cadmpeg_ir::CATIA_ADMISSION,
    )??;
    if report.is_ok() {
        return Ok(None);
    }
    let named = report
        .findings
        .iter()
        .filter(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
        .flat_map(|finding| finding.entity.iter().chain(&finding.related))
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let geometry = &ir.geometry;
    let vertices = geometry
        .vertices
        .iter()
        .filter(|vertex| {
            named.contains(vertex.id.as_str()) || named.contains(vertex.point.as_str())
        })
        .map(|vertex| &vertex.id)
        .collect::<HashSet<_>>();
    let edges = geometry
        .edges
        .iter()
        .filter(|edge| {
            named.contains(edge.id.as_str())
                || edge
                    .carrier
                    .curve()
                    .is_some_and(|curve| named.contains(curve.as_str()))
                || edge.ends.as_ref().is_some_and(|ends| {
                    vertices.contains(&ends.start) || vertices.contains(&ends.end)
                })
        })
        .map(|edge| &edge.id)
        .collect::<HashSet<_>>();
    let loops = geometry
        .coedges
        .iter()
        .filter(|coedge| {
            named.contains(coedge.id.as_str())
                || edges.contains(&coedge.edge)
                || coedge
                    .pcurves
                    .iter()
                    .any(|occurrence| named.contains(occurrence.pcurve.as_str()))
        })
        .map(|coedge| &coedge.owner_loop)
        .collect::<HashSet<_>>();
    let faces = geometry
        .loops
        .iter()
        .filter(|ring| named.contains(ring.id.as_str()) || loops.contains(&ring.id))
        .map(|ring| &ring.face)
        .collect::<HashSet<_>>();
    Ok(Some(
        geometry
            .faces
            .iter()
            .filter(|face| {
                faces.contains(&face.id)
                    || [face.id.as_str(), face.surface.as_str(), face.shell.as_str()]
                        .into_iter()
                        .any(|id| named.contains(id))
            })
            .map(|face| face.id.clone())
            .collect(),
    ))
}

/// One curve or surface carrier identity.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Carrier<'a> {
    Curve(&'a str),
    Surface(&'a str),
}

/// Resolved curve and surface carrier identities.
#[derive(Default)]
struct ResolvedCarriers<'a> {
    curves: HashSet<&'a str>,
    surfaces: HashSet<&'a str>,
}

impl<'a> ResolvedCarriers<'a> {
    fn contains(&self, carrier: Carrier<'_>) -> bool {
        match carrier {
            Carrier::Curve(id) => self.curves.contains(id),
            Carrier::Surface(id) => self.surfaces.contains(id),
        }
    }

    fn insert(&mut self, carrier: Carrier<'a>) -> bool {
        match carrier {
            Carrier::Curve(id) => self.curves.insert(id),
            Carrier::Surface(id) => self.surfaces.insert(id),
        }
    }
}

/// Carriers a surface construction reads before it resolves its owner, or
/// `None` when the construction never resolves one.
fn surface_construction_reads(
    definition: &ProceduralSurfaceDefinition,
) -> Option<Vec<Carrier<'_>>> {
    match definition {
        ProceduralSurfaceDefinition::Exact(..)
        | ProceduralSurfaceDefinition::Helix { .. }
        | ProceduralSurfaceDefinition::RollingBallJet(_) => Some(Vec::new()),
        ProceduralSurfaceDefinition::Offset(payload) => {
            Some(vec![Carrier::Surface(payload.support().as_str())])
        }
        ProceduralSurfaceDefinition::Revolution(payload) => {
            Some(vec![Carrier::Curve(payload.directrix().as_str())])
        }
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            Some(vec![Carrier::Curve(payload.directrix().as_str())])
        }
        ProceduralSurfaceDefinition::LinearSweep(payload) => {
            Some(vec![Carrier::Curve(payload.directrix().as_str())])
        }
        ProceduralSurfaceDefinition::AxisRevolution(payload) => {
            Some(vec![Carrier::Curve(payload.directrix().as_str())])
        }
        _ => None,
    }
}

/// Carriers a curve construction reads before it resolves its owner, or
/// `None` when the construction never resolves one.
fn curve_construction_reads(definition: &ProceduralCurveDefinition) -> Option<Vec<Carrier<'_>>> {
    match definition {
        ProceduralCurveDefinition::Exact { .. } | ProceduralCurveDefinition::Helix(_) => {
            Some(Vec::new())
        }
        ProceduralCurveDefinition::Intersection { context, .. } => context
            .sides()
            .iter()
            .map(|side| {
                side.surface
                    .as_ref()
                    .map(|surface| Carrier::Surface(surface.as_str()))
            })
            .collect(),
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
            let reads = family
                .context()
                .sides()
                .iter()
                .filter_map(|side| side.surface.as_ref().zip(side.pcurve.as_ref()))
                .map(|(surface, _)| Carrier::Surface(surface.as_str()))
                .collect::<Vec<_>>();
            (!reads.is_empty()).then_some(reads)
        }
        _ => None,
    }
}

/// The unique carrier of each construction identity, or `None` when several
/// carriers name it.
fn unique_owners<'a, K: Eq + std::hash::Hash>(
    carriers: impl IntoIterator<Item = (Option<K>, Carrier<'a>)>,
) -> HashMap<K, Option<Carrier<'a>>> {
    unique_index(
        carriers
            .into_iter()
            .filter_map(|(construction, carrier)| Some((construction?, carrier))),
    )
}

/// Carriers that are solved, or that a construction resolves from resolved
/// carriers.
///
/// A construction resolves its unique owning carrier once every carrier it
/// reads is resolved. This is the least fixed point of that rule; each
/// construction is checked when it is first seen and again only when a
/// carrier it reads becomes resolved.
fn resolved_carriers(ir: &CadIr) -> ResolvedCarriers<'_> {
    let mut resolved = ResolvedCarriers::default();
    for curve in &ir.geometry.curves {
        if !matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
                | CurveGeometry::Procedural { .. }
        ) {
            resolved.curves.insert(curve.id.as_str());
        }
    }
    for surface in &ir.geometry.surfaces {
        if !matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                | SurfaceGeometry::Procedural { .. }
        ) {
            resolved.surfaces.insert(surface.id.as_str());
        }
    }
    let surface_owners = unique_owners(ir.geometry.surfaces.iter().map(|surface| {
        (
            surface.geometry.procedural_construction(),
            Carrier::Surface(surface.id.as_str()),
        )
    }));
    let curve_owners = unique_owners(ir.geometry.curves.iter().map(|curve| {
        (
            curve.geometry.procedural_construction(),
            Carrier::Curve(curve.id.as_str()),
        )
    }));
    let mut constructions = Vec::new();
    for procedural in &ir.geometry.procedural_surfaces {
        if let (Some(reads), Some(Some(owner))) = (
            surface_construction_reads(procedural.definition()),
            surface_owners.get(&procedural.id),
        ) {
            constructions.push((*owner, reads));
        }
    }
    for procedural in &ir.geometry.procedural_curves {
        if let (Some(reads), Some(Some(owner))) = (
            curve_construction_reads(procedural.definition()),
            curve_owners.get(&procedural.id),
        ) {
            constructions.push((*owner, reads));
        }
    }
    let mut waiting = HashMap::<Carrier<'_>, Vec<usize>>::new();
    let mut ready = Vec::new();
    for (index, (owner, reads)) in constructions.iter().enumerate() {
        let mut pending = false;
        for &read in reads {
            if !resolved.contains(read) {
                waiting.entry(read).or_default().push(index);
                pending = true;
            }
        }
        if !pending {
            ready.push(*owner);
        }
    }
    while let Some(carrier) = ready.pop() {
        if !resolved.insert(carrier) {
            continue;
        }
        for index in waiting.remove(&carrier).into_iter().flatten() {
            let (owner, reads) = &constructions[index];
            if reads.iter().all(|read| resolved.contains(*read)) {
                ready.push(*owner);
            }
        }
    }
    resolved
}

/// Identities of the curve and surface carriers the transfer left unresolved.
///
/// A carrier is one record instance, so a report about them names the
/// identities, not only how many there are.
fn unresolved_carrier_ids(ir: &CadIr) -> (Vec<&str>, Vec<&str>) {
    let ResolvedCarriers {
        curves: resolved_curves,
        surfaces: resolved_surfaces,
    } = resolved_carriers(ir);
    let curves = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
                    | CurveGeometry::Procedural { .. }
            ) && !resolved_curves.contains(curve.id.as_str())
        })
        .map(|curve| curve.id.as_str())
        .chain(
            ir.geometry
                .edges
                .iter()
                .filter(|edge| edge.curve().is_none())
                .map(|edge| edge.id.as_str()),
        )
        .collect::<Vec<_>>();
    let surfaces = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                    | SurfaceGeometry::Procedural { .. }
            ) && !resolved_surfaces.contains(surface.id.as_str())
        })
        .map(|surface| surface.id.as_str())
        .collect::<Vec<_>>();
    (curves, surfaces)
}

/// How many curve and surface carriers the transfer left unresolved.
#[cfg(test)]
fn unresolved_carrier_counts(ir: &CadIr) -> (usize, usize) {
    let (curves, surfaces) = unresolved_carrier_ids(ir);
    (curves.len(), surfaces.len())
}

/// The sentence naming one carrier kind, or nothing when none is unresolved.
fn carrier_clause<'a>(kind: &'a str, ids: &'a [&str]) -> impl std::fmt::Display + 'a {
    struct Clause<'a> {
        kind: &'a str,
        ids: &'a [&'a str],
    }
    impl std::fmt::Display for Clause<'_> {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            if !self.ids.is_empty() {
                write!(
                    formatter,
                    " {} carriers: {}.",
                    self.kind,
                    identity_statement(self.ids)
                )?;
            }
            Ok(())
        }
    }
    Clause { kind, ids }
}

pub(crate) fn insert_unresolved_carrier_loss(ir: &CadIr, losses: &mut Vec<LossNote>) {
    let (unresolved_curves, unresolved_surfaces) = unresolved_carrier_ids(ir);
    if unresolved_curves.is_empty() && unresolved_surfaces.is_empty() {
        return;
    }
    let statement = format!(
        "The transferred model retains {} unresolved curve carriers and {} unresolved surface \
         carriers without exact procedural constructions.{}{}",
        unresolved_curves.len(),
        unresolved_surfaces.len(),
        carrier_clause("Curve", &unresolved_curves),
        carrier_clause("Surface", &unresolved_surfaces)
    );
    let note = CatiaLossCode::GeometryUnresolvedCarriers.note(statement);

    losses.insert(0, note);
}

/// A face's unclassified loops on `surface`: a face with no loop on a plane,
/// cylinder, or cone has no extent to state, so it is stated partial.
pub(crate) fn unspecified_loops_on(
    ir: &CadIr,
    surface: &cadmpeg_ir::ids::SurfaceId,
    loops: Vec<cadmpeg_ir::ids::LoopId>,
) -> cadmpeg_ir::topology::FaceLoops {
    let geometry = if loops.is_empty() {
        ir.geometry
            .surfaces
            .iter()
            .find(|candidate| &candidate.id == surface)
            .map(|candidate| &candidate.geometry)
    } else {
        None
    };
    cadmpeg_ir::topology::FaceLoops::unspecified_on(loops, geometry).0
}

/// Charges `topology.face-boundary-unstated` for each face of the decoded
/// model that states no loop on a plane, cylinder, or cone, and states such a
/// face partial where a family has not already. Runs once, on the model a
/// route returns, so every family's faces are covered and no face a family
/// discards is charged.
pub(crate) fn state_loopless_faces(ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let unbounded: HashMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            cadmpeg_ir::topology::FaceLoops::unspecified_on(Vec::new(), Some(&surface.geometry))
                .1
                .map(|kind| (surface.id.clone(), kind))
        })
        .collect();
    for face in &mut ir.geometry.faces {
        let loopless = matches!(
            &face.loops,
            cadmpeg_ir::topology::FaceLoops::Unspecified { loops }
                | cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops }
                if loops.is_empty()
        );
        let Some(kind) = loopless.then(|| unbounded.get(&face.surface)).flatten() else {
            continue;
        };
        face.loops = cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() };
        losses.push(CatiaLossCode::TopologyFaceBoundaryUnstated.note(format!(
            "face {} states no loop on a {kind}, which no face covers whole, and is stated partial",
            face.id.as_str()
        )));
    }
}

pub(crate) fn ordered_range(range: [f64; 2]) -> [f64; 2] {
    if range[0] <= range[1] {
        range
    } else {
        [range[1], range[0]]
    }
}
#[derive(Clone, Copy)]
pub(crate) struct CircleParameterRangeFromSurfaceBranchInputs<'input0> {
    pub(crate) surface: &'input0 SurfaceGeometry,
    pub(crate) center: Point3,
    pub(crate) radius: f64,
    pub(crate) axis: Vector3,
    pub(crate) ref_direction: Vector3,
    pub(crate) start: Point3,
    pub(crate) end: Point3,
    pub(crate) pcurve_origin: FinitePoint2,
    pub(crate) pcurve_direction: FinitePoint2,
}

pub(crate) fn circle_parameter_range_from_surface_branch(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    inputs: CircleParameterRangeFromSurfaceBranchInputs<'_>,
) -> Result<Option<[f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
    let CircleParameterRangeFromSurfaceBranchInputs {
        surface,
        center,
        radius,
        axis,
        ref_direction,
        start,
        end,
        pcurve_origin,
        pcurve_direction,
    } = inputs;

    if !center.is_finite()
        || !start.is_finite()
        || !end.is_finite()
        || !axis.is_finite()
        || !ref_direction.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
    {
        return Ok(None);
    }
    let tangent = axis.cross(ref_direction);
    if !tangent.is_finite()
        || tangent.x.hypot(tangent.y).hypot(tangent.z) == 0.0
        || ref_direction
            .x
            .hypot(ref_direction.y)
            .hypot(ref_direction.z)
            == 0.0
    {
        return Ok(None);
    }
    let angle = |point: Point3| {
        let offset = point.vector_from(center);
        offset.dot(tangent).atan2(offset.dot(ref_direction))
    };
    let start = angle(start);
    let end = angle(end);
    if !start.is_finite() || !end.is_finite() {
        return Ok(None);
    }
    let short_end = unwrap_angle(end, start);
    if !short_end.is_finite() {
        return Ok(None);
    }
    let delta = short_end - start;
    if !delta.is_finite() || delta == 0.0 {
        return Ok(None);
    }
    let long_end = short_end - delta.signum() * std::f64::consts::TAU;
    if !long_end.is_finite() {
        return Ok(None);
    }
    let (pcurve_origin, pcurve_direction) = (pcurve_origin.as_raw(), pcurve_direction.as_raw());
    let midpoint_uv = Point2::new(
        pcurve_origin.u + 0.5 * pcurve_direction.u,
        pcurve_origin.v + 0.5 * pcurve_direction.v,
    );
    if !midpoint_uv.is_finite() {
        return Ok(None);
    }
    let Some(surface_midpoint) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, midpoint_uv.u, midpoint_uv.v),
        )?)?
    else {
        return Ok(None);
    };
    let surface_midpoint = surface_midpoint.get();
    let mut candidates = [short_end, long_end].into_iter().filter(|end| {
        let parameter = 0.5 * (start + end);
        if !parameter.is_finite() {
            return false;
        }
        let circle_midpoint = Point3::new(
            center.x + radius * (parameter.cos() * ref_direction.x + parameter.sin() * tangent.x),
            center.y + radius * (parameter.cos() * ref_direction.y + parameter.sin() * tangent.y),
            center.z + radius * (parameter.cos() * ref_direction.z + parameter.sin() * tangent.z),
        );
        if !circle_midpoint.is_finite() {
            return false;
        }
        let distance_squared = circle_midpoint.distance_squared(surface_midpoint);
        distance_squared.is_finite() && distance_squared.sqrt() <= 2e-3
    });
    let Some(end) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() {
        return Ok(None);
    }
    Ok((end.is_finite() && end != start).then_some([start, end]))
}

/// Counts of each typed analytic surface kind decoded.
#[derive(Debug, Default)]
pub(crate) struct TypedCounts {
    pub(crate) plane: usize,
    pub(crate) cylinder: usize,
    pub(crate) cone: usize,
    pub(crate) sphere: usize,
    pub(crate) torus: usize,
}

impl TypedCounts {
    pub(crate) fn record(&mut self, g: &SurfaceGeometry) {
        match g {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => self.plane += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => self.cylinder += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => self.cone += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => self.sphere += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => self.torus += 1,
            _ => {}
        }
    }

    pub(crate) fn total(&self) -> usize {
        self.plane + self.cylinder + self.cone + self.sphere + self.torus
    }
}

/// Counts used to account for decoded geometry and topology populations.
pub(crate) struct GeometryReportCounts {
    pub(crate) face_local_freeform: usize,
    pub(crate) unbound_revolution: usize,
    pub(crate) admitted_standard_face_rows: usize,
}

pub(crate) fn source_meta(
    scan: &ContainerScan,
    matched: &DialectMatch,
    losses: &mut Vec<LossNote>,
) -> Result<SourceMeta, cadmpeg_core::CodecError> {
    let mut attributes = BTreeMap::new();
    for (index, preview) in scan.previews.iter().enumerate() {
        resource::source_attribute(
            &mut attributes,
            format_args!("preview_{index}_width"),
            format_args!("{}", preview.width),
        )?;
        resource::source_attribute(
            &mut attributes,
            format_args!("preview_{index}_height"),
            format_args!("{}", preview.height),
        )?;
        resource::source_attribute(
            &mut attributes,
            format_args!("preview_{index}_components"),
            format_args!("{}", preview.components),
        )?;
    }
    if let Some(summary) = &scan.summary {
        if let Some(version) = &summary.last_save_version {
            resource::source_attribute(
                &mut attributes,
                format_args!("last_save_version"),
                format_args!("{}", version.summary()),
            )?;
        }
        if let Some(first) = &summary.first_streamed {
            resource::source_attribute(
                &mut attributes,
                format_args!("first_streamed_version"),
                format_args!("{}", first.summary()),
            )?;
            if let crate::container::property_sets::SaveVersion::Tagged { build_date, .. } = first {
                if !build_date.is_empty() {
                    resource::source_attribute(
                        &mut attributes,
                        format_args!("first_streamed_build_date"),
                        format_args!("{build_date}"),
                    )?;
                }
            }
        }
        if let Some(minimal) = &summary.minimal_version_to_read {
            resource::source_attribute(
                &mut attributes,
                format_args!("minimal_version_to_read"),
                format_args!("{minimal}"),
            )?;
        }
        if let Some(build_level) = &summary.build_level {
            resource::source_attribute(
                &mut attributes,
                format_args!("build_level"),
                format_args!("{build_level}"),
            )?;
        }
        if let Some(seconds) = summary.saved_unix_seconds {
            resource::source_attribute(
                &mut attributes,
                format_args!("last_saved_unix_seconds"),
                format_args!("{seconds}"),
            )?;
        }
        if let Some(author) = &summary.author {
            resource::source_attribute(
                &mut attributes,
                format_args!("author"),
                format_args!("{author}"),
            )?;
        }
        for (key, value) in &summary.user_properties {
            resource::source_attribute(
                &mut attributes,
                format_args!("user_property_{key}"),
                format_args!("{value}"),
            )?;
        }
    }
    if let Some(name) = &scan.document_name {
        resource::source_text(
            &mut attributes,
            losses,
            &cadmpeg_core::nonblank_literal!("document_name"),
            name,
        );
    }
    for (index, reference) in scan.external_references.iter().enumerate() {
        resource::source_text(
            &mut attributes,
            losses,
            &cadmpeg_core::nonblank_literal!("external_reference_{index}"),
            &reference.target,
        );
    }
    for (index, segment) in scan.finjpl_segments.iter().enumerate() {
        if let Some(name) = &segment.name {
            resource::source_text(
                &mut attributes,
                losses,
                &cadmpeg_core::nonblank_literal!("finjpl_segment_{index}_name"),
                name,
            );
        }
        resource::source_attribute(
            &mut attributes,
            format_args!("finjpl_segment_{index}_type"),
            format_args!("0x{:08x}", segment.type_word),
        )?;
    }
    Ok(SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(matched.clone()),
        attributes,
    ))
}

pub(crate) fn build_geometry_report(
    ir: &CadIr,
    scan: &ContainerScan,
    typed: &TypedCounts,
    (plane_faces, analytic_record_count): (usize, usize),
    report_counts: &GeometryReportCounts,
    topology_failure: Option<&str>,
) -> DecodeBody {
    let mut losses = Vec::new();

    losses.push(CatiaLossCode::GeometryCarrierSummary.note(format!(
        "{} vertex point(s) were decoded verbatim from `05 08 01` records (3×f32 \
         LE, millimetres, identity world placement) and {} analytic surface carrier(s) were \
         decoded from `SurfacicReps` `00 33` records: {} plane, {} cylinder, {} cone, {} \
         sphere, {} torus.",
        ir.geometry.vertices.len(),
        typed.total(),
        typed.plane,
        typed.cylinder,
        typed.cone,
        typed.sphere,
        typed.torus
    )));

    if let Some(topology_failure) = topology_failure {
        losses.push(CatiaLossCode::TopologyBoundaryGraphNotEmitted.note(format!(
            "The B-rep boundary graph was not emitted: {} face outer-bound row(s) in {} \
             group(s) were detected, but {topology_failure}.",
            scan.census.fbb_face_rows, scan.census.fbb_runs,
        )));
    }
    let withheld_face_rows = scan.census.fbb_face_rows
        - scan
            .census
            .fbb_face_rows
            .min(report_counts.admitted_standard_face_rows);
    if topology_failure.is_none() && scan.census.fbb_runs > 1 && withheld_face_rows > 0 {
        losses.push(CatiaLossCode::TopologyFbbRowsWithheld.note(format!(
            "{withheld_face_rows} candidate FBB face row(s) in {} marker group(s) were not \
             admitted to the standard topology population; only {} row(s) have a source-closed \
             edge, vertex, trim, and topology binding, and cross-group ownership remains \
             unresolved.",
            scan.census.fbb_runs, report_counts.admitted_standard_face_rows,
        )));
    }

    if plane_faces > 0 {
        losses.push(CatiaLossCode::GeometryPlaneParametersInvalid.note(format!(
            "{plane_faces} plane surface record(s) were located but not decoded because their \
             tag-bridged parameter records were absent or invalid."
        )));
    }

    let invalid_analytic = typed
        .total()
        .checked_add(plane_faces)
        .and_then(|decoded| analytic_record_count.checked_sub(decoded))
        .unwrap_or(0);
    if invalid_analytic > 0 {
        losses.push(CatiaLossCode::GeometryAnalyticPayloadInvalid.note(format!(
            "{invalid_analytic} analytic surface record(s) had a non-finite or out-of-range \
             inline payload and were not decoded."
        )));
    }
    if report_counts.face_local_freeform > 0 {
        losses.push(
            CatiaLossCode::GeometryFaceLocalFreeformNotTransferred.note(format!(
                "{} face-local free-form carrier record(s) retain their tag, bounds, and \
                 orientation, but their aliased surface geometry is not yet transferred.",
                report_counts.face_local_freeform,
            )),
        );
    }
    if report_counts.unbound_revolution > 0 {
        losses.push(
            CatiaLossCode::GeometryRevolutionProfileUnbound.note(format!(
                "{} consolidated surface-of-revolution record(s) retain their profile identity, \
             orthonormal axis frame, angular chart, and profile interval, but the profile \
             identities are not yet bound to directrix curves.",
                report_counts.unbound_revolution,
            )),
        );
    }

    insert_unresolved_carrier_loss(ir, &mut losses);

    {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
        body.losses = losses;
        body
    }
}

/// The returned classes are the ones the retained payload holds undecoded.
pub(crate) fn build_metadata_fallback(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<
    (
        CadIr,
        cadmpeg_ir::Annotations,
        Vec<UnknownRecord>,
        BTreeSet<ArenaClass>,
    ),
    cadmpeg_core::CodecError,
> {
    let ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut unknowns = Vec::new();

    // Preserve the reconstructed BREP stream, or the whole file when the scan
    // recovered no stream, as an unknown passthrough so no source byte is
    // dropped. A container-only decode transfers no model, so this record is
    // the only place the payload survives. The BREP stream holds model
    // content; the whole file holds model and design content.
    let (bytes, stream, key, untyped) = match scan.brep.as_ref() {
        Some(brep) => (
            brep.as_slice(),
            "MainDataStream+SurfacicReps",
            cadmpeg_ir::identity_key!("brep-stream"),
            BTreeSet::from([ArenaClass::Model]),
        ),
        None => (
            scan.data.as_ref(),
            "CATPart",
            cadmpeg_ir::identity_key!("container"),
            BTreeSet::from([ArenaClass::Model, ArenaClass::Design]),
        ),
    };
    let id = UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "payload", "unknown"),
        key,
    );
    ctx.charge_entities(1, "admit CATIA retained source record")?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(bytes.len()),
        "retain CATIA raw payload",
    )?;
    let bytes = bytes.to_vec();
    annotate(
        &mut annotations,
        &id,
        stream,
        0,
        scan.variant.id(),
        Exactness::Unknown,
    )?;
    unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
    Ok((ir, annotations.build(), unknowns, untyped))
}

/// Preserve the native payload for every partial decode.  Typed entities are
/// additive views; unrecovered record families must remain byte-addressable.
/// Returns the index of the preserved payload record in `unknowns`.
pub(crate) fn preserve_raw_payload(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    unknowns: &mut Vec<UnknownRecord>,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    scan: &ContainerScan,
    id: UnknownId,
) -> Result<usize, cadmpeg_core::CodecError> {
    let (bytes, stream) = match scan.brep.as_ref() {
        Some(brep) => (brep.as_slice(), "MainDataStream+SurfacicReps"),
        None => (scan.data.as_ref(), "CATPart"),
    };
    ctx.charge_entities(1, "admit CATIA retained source record")?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(bytes.len()),
        "retain CATIA raw payload",
    )?;
    let bytes = bytes.to_vec();
    annotate(
        annotations,
        &id,
        stream,
        0,
        scan.variant.id(),
        Exactness::Unknown,
    )?;
    unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
    Ok(unknowns.len() - 1)
}

/// Attribute typed carrier views to the preserved payload when CATIA's binding
/// layer was not recovered. The raw payload is their byte-backed owner; this
/// avoids inventing topology or procedural relationships.
pub(crate) fn link_payload_carriers(
    ir: &CadIr,
    payload: &mut UnknownRecord,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut links = Vec::new();
    for id in ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .chain(ir.geometry.curves.iter().map(|curve| curve.id.as_str()))
    {
        let id = id.to_owned();
        links.push(id);
    }
    if links.is_empty() {
        return Ok(());
    }
    *payload.links_mut() = links;
    annotations.derived(payload.id(), "links")?;
    Ok(())
}

/// The note that a part without a boundary representation has. A product has
/// none, because its components store the bodies.
pub(crate) fn absent_boundary_note(
    scan: &ContainerScan,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (scan.document_kind != crate::container::V5DocumentKind::CatProduct).then(|| {
        CatiaLossCode::GeometryBrepAbsent
            .note("This part stores no boundary representation.".to_string())
    })
}

pub(crate) fn build_container_report(scan: &ContainerScan) -> DecodeBody {
    let mut losses = Vec::new();
    if crate::container::stores_no_boundary_representation(scan) {
        losses.extend(absent_boundary_note(scan));
    } else {
        losses.push(CatiaLossCode::GeometryBrepNotTransferred.note(format!(
            "No B-rep geometry was transferred. This file's storage variant is `{}` ({}); the \
             applicable decoded record families transfer geometry in this codec.",
            scan.variant.id(),
            scan.variant.description()
        )));

        losses.push(
            CatiaLossCode::TopologyGraphNotBuilt.note(
                "B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not built \
                      for this file."
                    .to_string(),
            ),
        );
    }

    {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ));
        body.losses = losses;
        body
    }
}

/// `value` moved by whole turns to its place nearest `reference`. A value half
/// a turn away stands below it.
pub(crate) fn unwrap_angle(value: f64, reference: f64) -> f64 {
    let nearest = nearest_turn(value, reference, std::f64::consts::TAU);
    if nearest - reference >= std::f64::consts::PI {
        nearest - std::f64::consts::TAU
    } else {
        nearest
    }
}

pub(crate) fn rational_pcurve_arc(
    center: [f64; 2],
    radius: f64,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
    record: &str,
) -> Option<PcurveGeometry> {
    if !center.into_iter().all(f64::is_finite) || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    crate::nurbs::note_refusal(
        crate::nurbs::bounded_arc(range, range)?.pcurve(
            Point2::new(center[0], center[1]),
            Point2::new(radius, 0.0),
            Point2::new(0.0, radius),
        ),
        refusal,
        record,
    )
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
}

pub(crate) fn quintic_jet_pcurve(
    degree: u32,
    knots: &[f64],
    points: &[[f64; 2]],
    (first, second): (&[[f64; 2]], &[[f64; 2]]),
    refusal: &mut crate::nurbs::LaneRefusals,
    record: impl std::fmt::Display,
) -> Option<PcurveGeometry> {
    let (full_knots, controls) =
        crate::nurbs::quintic_jet_bspline(degree, knots, points, first, second)?;
    let mut control_points = Vec::new();

    control_points.extend(
        controls
            .into_iter()
            .map(|point| Point2::new(point[0], point[1])),
    );
    crate::nurbs::note_refusal(
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            degree,
            full_knots,
            control_points,
            None,
            false,
        ),
        refusal,
        record,
    )
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
}

#[cfg(test)]
mod route_tests {
    use crate::assemble::source_meta;
    use crate::assemble::{
        circle_parameter_range_from_surface_branch, neutral_model_is_admissible,
        rational_pcurve_arc, unresolved_carrier_counts,
    };

    use cadmpeg_ir::document::CadIr;

    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, UnknownId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::FinitePoint2;

    use cadmpeg_ir::unknown::UnknownRecord;

    #[test]
    fn geometry_report_records_summary_loss() {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(
                ctx,
                [crate::container::OUTER_MAGIC.as_slice(), &[0; 8]].concat(),
            )
        })
        .expect("scan the container");
        let ir = CadIr::empty();
        let counts = super::GeometryReportCounts {
            face_local_freeform: 0,
            unbound_revolution: 0,
            admitted_standard_face_rows: 0,
        };
        let report = super::build_geometry_report(
            &ir,
            &scan,
            &super::TypedCounts::default(),
            (0, 0),
            &counts,
            None,
        );
        assert!(!report.losses.is_empty());
    }

    #[test]
    fn rational_pcurve_arc_preserves_tiny_nonzero_sweep() {
        let range = [0.0, 1e-200];
        let pcurve = rational_pcurve_arc(
            [0.0, 0.0],
            2.0,
            range,
            &mut crate::nurbs::LaneRefusals::new(),
            "test record",
        )
        .expect("tiny circular arc");
        let PcurveGeometry::Nurbs { nurbs } = pcurve else {
            panic!("rational arc must produce NURBS");
        };
        assert_eq!(nurbs.knots().first(), Some(&range[0]));
        assert_eq!(nurbs.knots().last(), Some(&range[1]));
        assert_eq!(nurbs.control_points().len(), 3);
        assert_eq!(nurbs.pole_rows().weights(), Some(vec![1.0, 1.0, 1.0]));
    }

    #[test]
    fn rational_pcurve_arc_rejects_nonfinite_construction() {
        assert!(rational_pcurve_arc(
            [f64::NAN, 0.0],
            1.0,
            [0.0, 1.0],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
        assert!(rational_pcurve_arc(
            [0.0, 0.0],
            f64::MAX,
            [-0.5, 0.5],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
        assert!(rational_pcurve_arc(
            [0.0, 0.0],
            1.0,
            [1.0, 0.0],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
    }

    #[test]
    fn surface_circle_branch_preserves_tiny_nonzero_sweep() {
        let sweep = 1e-200_f64;
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ));
        let range = crate::test_support::with_service_context(|ctx| {
            circle_parameter_range_from_surface_branch(
                ctx,
                crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                    surface: &surface,
                    center: Point3::new(0.0, 0.0, 0.0),
                    radius: 1.0,
                    axis: Vector3::new(0.0, 0.0, 1.0),
                    ref_direction: Vector3::new(1.0, 0.0, 0.0),
                    start: Point3::new(1.0, 0.0, 0.0),
                    end: Point3::new(sweep.cos(), sweep.sin(), 0.0),
                    pcurve_origin: FinitePoint2::new(Point2::new(1.0, 0.0))
                        .expect("finite pcurve origin"),
                    pcurve_direction: FinitePoint2::new(Point2::new(0.0, sweep))
                        .expect("finite pcurve direction"),
                },
            )
        })
        .expect("find the circle parameter range from the surface branch")
        .expect("tiny circle branch");
        assert_eq!(range, [0.0, sweep]);
    }

    #[test]
    fn surface_circle_branch_rejects_nonfinite_or_degenerate_inputs() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ));
        let args = || {
            (
                Point3::new(0.0, 0.0, 0.0),
                1.0,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                FinitePoint2::new(Point2::new(1.0, 0.0)).expect("finite pcurve origin"),
                FinitePoint2::new(Point2::new(0.0, 1.0)).expect("finite pcurve direction"),
            )
        };
        let (center, radius, axis, ref_direction, start, end, pcurve_origin, pcurve_direction) =
            args();
        assert!(crate::test_support::with_service_context(|ctx| {
            circle_parameter_range_from_surface_branch(
                ctx,
                crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                    surface: &surface,
                    center: Point3::new(f64::NAN, center.y, center.z),
                    radius,
                    axis,
                    ref_direction,
                    start,
                    end,
                    pcurve_origin,
                    pcurve_direction,
                },
            )
        })
        .expect("find the circle parameter range from the surface branch")
        .is_none());
        assert!(crate::test_support::with_service_context(|ctx| {
            circle_parameter_range_from_surface_branch(
                ctx,
                crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                    surface: &surface,
                    center,
                    radius: 0.0,
                    axis,
                    ref_direction,
                    start,
                    end,
                    pcurve_origin,
                    pcurve_direction,
                },
            )
        })
        .expect("find the circle parameter range from the surface branch")
        .is_none());
        assert!(crate::test_support::with_service_context(|ctx| {
            circle_parameter_range_from_surface_branch(
                ctx,
                crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                    surface: &surface,
                    center,
                    radius,
                    axis,
                    ref_direction: axis,
                    start,
                    end,
                    pcurve_origin,
                    pcurve_direction,
                },
            )
        })
        .expect("find the circle parameter range from the surface branch")
        .is_none());
    }

    #[test]
    fn angle_unwrap_preserves_tiny_principal_differences() {
        let tiny = 1e-200;
        assert_eq!(crate::assemble::unwrap_angle(tiny, 0.0), tiny);
        assert_eq!(crate::assemble::unwrap_angle(-tiny, 0.0), -tiny);
        assert_eq!(
            crate::assemble::unwrap_angle(std::f64::consts::PI, 0.0),
            -std::f64::consts::PI
        );
    }

    #[test]
    fn angle_unwrap_keeps_finite_branches_when_endpoint_difference_overflows() {
        assert_eq!(
            crate::assemble::unwrap_angle(f64::MAX, -f64::MAX),
            -f64::MAX
        );
        assert_eq!(crate::assemble::unwrap_angle(-f64::MAX, f64::MAX), f64::MAX);
    }

    fn is_admissible(ir: &mut CadIr) -> bool {
        neutral_model_is_admissible(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir,
            &[],
        )
        .expect("check that the neutral model is admissible")
    }

    #[test]
    fn neutral_model_admissibility_rejects_invalid_topology() {
        let mut valid = CadIr::empty();
        assert!(is_admissible(&mut valid));

        let mut invalid =
            cadmpeg_test_support::admissibility::rejected_missing_region("catia:test")
                .expect("fixture identities are valid");
        assert!(!is_admissible(&mut invalid));
    }

    /// A finding of a check outside the admission set does not drop a
    /// candidate.
    #[test]
    fn neutral_model_admissibility_ignores_findings_outside_its_checks() {
        let mut ir = cadmpeg_test_support::admissibility::rejected_outside_admission("catia:test")
            .expect("fixture identities are valid");
        assert!(is_admissible(&mut ir));
    }

    /// Phase 5 freeze: shared builders must match the CATIA admission gate.
    #[test]
    fn phase5_freeze_shared_admissibility_fixtures() {
        let mut accepted = cadmpeg_test_support::admissibility::accepted_empty();
        assert!(is_admissible(&mut accepted));
        let mut rejected =
            cadmpeg_test_support::admissibility::rejected_missing_region("catia:test")
                .expect("fixture identities are valid");
        assert!(!is_admissible(&mut rejected));
    }

    /// Decimal object-id keys reach the gate in native traversal order, in which
    /// `#10` follows `#9` but precedes it lexicographically. The gate must judge
    /// that arena in the order the pipeline publishes it.
    #[test]
    fn neutral_model_admissibility_canonicalizes_arena_order() {
        let mut ir = CadIr::empty();
        for key in [9_u32, 10] {
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: CurveId::mint(format!("catia:test:curve#{key}")).expect("identity grammar"),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, f64::from(key)),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("valid LineCurve fixture"),
                )),
                source_object: None,
            });
        }
        let unsorted = cadmpeg_ir::validate::validate_neutral_with_additional_native_identities(
            &ir,
            std::iter::empty(),
        )
        .expect("validate the neutral model");
        assert!(unsorted
            .findings
            .iter()
            .any(|finding| finding.check == cadmpeg_ir::report::check::Check::ArenaOrder));

        is_admissible(&mut ir);

        assert_eq!(
            ir.geometry
                .curves
                .iter()
                .map(|curve| curve.id.as_str().to_owned())
                .collect::<Vec<_>>(),
            ["catia:test:curve#10", "catia:test:curve#9"]
        );
        let sorted = cadmpeg_ir::validate::validate_neutral_with_additional_native_identities(
            &ir,
            std::iter::empty(),
        )
        .expect("validate the neutral model");
        assert!(!sorted
            .findings
            .iter()
            .any(|finding| finding.check == cadmpeg_ir::report::check::Check::ArenaOrder));
    }

    #[test]
    // These checked constructors must accept the explicit test fixtures.
    fn neutral_model_admissibility_includes_pending_unknown_records() {
        let record_id = UnknownId::mint("catia:test:unknown#0").expect("identity grammar");
        let mut ir = CadIr::empty();
        let curve_id = CurveId::mint("catia:test:curve#0").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                record: Some(record_id.clone()),
            }),
            source_object: None,
        });
        ir.geometry
            .add_procedural_curve(
                &curve_id,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("catia:test:procedural-curve#0")
                        .expect("identity grammar"),
                    ProceduralCurveDefinition::Unknown {
                        native_kind: None,
                        record: Some(record_id.clone()),
                        cache: None,
                    },
                ),
            )
            .unwrap();
        let unknowns = [UnknownRecord::retained(
            record_id,
            0,
            Vec::new(),
            Vec::new(),
        )];

        assert!(neutral_model_is_admissible(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut ir,
            &unknowns
        )
        .expect("check that the neutral model is admissible"));
    }

    #[test]
    fn unresolved_carrier_accounting_requires_an_exact_construction() {
        let mut ir = CadIr::empty();
        let curve_id =
            CurveId::mint("catia:test:curve#curve-0".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        let surface_id =
            SurfaceId::mint("catia:test:surface#surface-0".to_string()).expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        let offset_id =
            SurfaceId::mint("catia:test:surface#surface-1".to_string()).expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: offset_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        assert_eq!(unresolved_carrier_counts(&ir), (1, 2));

        ir.geometry
            .add_procedural_curve(
                &curve_id,
                ProceduralCurve::new(
                    ProceduralCurveId::mint(
                        "catia:test:proceduralcurve#procedural-curve-0".to_string(),
                    )
                    .expect("identity grammar"),
                    ProceduralCurveDefinition::Unknown {
                        native_kind: None,
                        record: Some(
                            UnknownId::mint("catia:test:unknown#record-0".to_string())
                                .expect("identity grammar"),
                        ),
                        cache: None,
                    },
                ),
            )
            .expect("attach construction to its fixture carrier");
        ir.geometry
            .add_procedural_surface(
                &surface_id,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint(
                        "catia:test:proceduralsurface#procedural-surface-0".to_string(),
                    )
                    .expect("identity grammar"),
                    ProceduralSurfaceDefinition::Unknown {
                        record: Some(
                            UnknownId::mint("catia:test:unknown#record-1".to_string())
                                .expect("identity grammar"),
                        ),
                        cache: None,
                    },
                    None,
                ),
            )
            .expect("attach construction to its fixture carrier");
        ir.geometry
            .add_procedural_surface(
                &offset_id,
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                    surface_id,
                    2.0,
                    cadmpeg_ir::geometry::OffsetAsm::Legacy {
                        u_sense: 1,
                        v_sense: 1,
                        flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                        cache: None,
                    },
                )
                .map(|admitted_payload| {
                    ProceduralSurface::new(
                        ProceduralSurfaceId::mint(
                            "catia:test:proceduralsurface#procedural-surface-1".to_string(),
                        )
                        .expect("identity grammar"),
                        ProceduralSurfaceDefinition::Offset(admitted_payload),
                        None,
                    )
                })
                .expect("valid ProceduralSurface fixture"),
            )
            .expect("attach construction to its fixture carrier");
        assert_eq!(unresolved_carrier_counts(&ir), (1, 2));

        ir.geometry.procedural_curves[0]
            .replace_definition(ProceduralCurveDefinition::Exact { cache: None });
        ir.geometry.procedural_surfaces[0].edit_definition(|definition| {
            *definition = ProceduralSurfaceDefinition::Exact(
                cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload::try_new(
                    Some([[0.0, 1.0], [0.0, 1.0]]),
                    None,
                )
                .expect("finite ordered exact-spline fixture ranges"),
            );
        });
        assert_eq!(unresolved_carrier_counts(&ir), (0, 0));
    }

    #[test]
    fn offset_chain_listed_against_its_order_resolves_every_link() {
        const CHAIN: usize = 256;
        let surface_id = |index: usize| {
            SurfaceId::mint(format!("catia:test:surface#chain-{index}")).expect("identity grammar")
        };
        let chain = |terminal: SurfaceGeometry| {
            let mut ir = CadIr::empty();
            for index in 0..CHAIN {
                ir.geometry.surfaces.push(Surface {
                    id: surface_id(index),
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }),
                    source_object: None,
                });
            }
            ir.geometry.surfaces.push(Surface {
                id: surface_id(CHAIN),
                geometry: terminal,
                source_object: None,
            });
            for index in 0..CHAIN {
                let construction =
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        surface_id(index + 1),
                        2.0,
                        cadmpeg_ir::geometry::OffsetAsm::Legacy {
                            u_sense: 1,
                            v_sense: 1,
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    )
                    .expect("valid offset fixture");
                ir.geometry
                    .add_procedural_surface(
                        &surface_id(index),
                        ProceduralSurface::new(
                            ProceduralSurfaceId::mint(format!(
                                "catia:test:proceduralsurface#chain-{index}"
                            ))
                            .expect("identity grammar"),
                            ProceduralSurfaceDefinition::Offset(construction),
                            None,
                        ),
                    )
                    .expect("attach construction to its fixture carrier");
            }
            ir
        };
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid plane fixture"),
        ));
        assert_eq!(unresolved_carrier_counts(&chain(plane)), (0, 0));
        let unknown = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        assert_eq!(unresolved_carrier_counts(&chain(unknown)), (0, CHAIN + 1));
    }

    #[test]
    fn annotation_records_stream_offset_and_formatted_tag() {
        let annotations = {
            let mut builder = cadmpeg_ir::AnnotationBuilder::new();
            super::annotate(
                &mut builder,
                cadmpeg_ir::ids::Identity::new("catia:test:curve#0").expect("identity grammar"),
                "CATPart",
                17,
                format_args!("record:{:08x}", 7),
                cadmpeg_ir::Exactness::ByteExact,
            )
            .expect("annotate the entity");
            builder.build()
        };
        let note = &annotations.provenance["catia:test:curve#0"];
        assert_eq!(note.stream(), "catia:CATPart");
        assert_eq!(note.offset, Some(17));
        assert_eq!(note.tag.as_deref(), Some("record:00000007"));
    }

    #[test]
    fn standard_catpart_report_lists_missing_brep_and_topology_losses() {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(
                ctx,
                crate::test_support::test_container::standard_catpart(),
            )
        })
        .expect("scan the container");
        let report = super::build_container_report(&scan);
        assert_eq!(report.losses.len(), 2);
        assert!(report.losses[0]
            .message
            .contains("No B-rep geometry was transferred"));
        assert!(report.losses[1].message.contains("topology graph"));
    }

    #[test]
    fn e5_part_with_template_faces_only_reports_absent_boundary() {
        use crate::test_support::test_container::object_main_catpart;
        use crate::test_support::test_e5::{append_e5_record, e5_two_plane_bodies_stream};
        let codes = |stream: &[u8]| {
            let scan = crate::test_support::with_service_context(|ctx| {
                crate::container::scan_bytes(ctx, object_main_catpart(stream))
            })
            .expect("scan the container");
            assert_eq!(scan.variant, crate::variant::Variant::E5Stream);
            super::build_container_report(&scan)
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>()
        };
        let mut template = Vec::new();
        for id in 0..12 {
            append_e5_record(&mut template, 0xfe, id, &[]);
        }
        let face = template.len();
        append_e5_record(&mut template, 0x00, 20, &[0x82, 0x81, 0x82, 1, 0]);
        template[face + 2] = 0x83;
        assert_eq!(
            codes(&template),
            [crate::loss::CatiaLossCode::GeometryBrepAbsent.kind()]
        );
        template[face + 2] = 0x03;
        assert!(!codes(&template).contains(&crate::loss::CatiaLossCode::GeometryBrepAbsent.kind()));
        assert!(!codes(&e5_two_plane_bodies_stream())
            .contains(&crate::loss::CatiaLossCode::GeometryBrepAbsent.kind()));
    }

    #[test]
    fn unknown_part_without_brep_records_reports_absent_boundary() {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(
                ctx,
                crate::test_support::test_container::outer_directory_catpart(),
            )
        })
        .expect("scan the container");
        let report = super::build_container_report(&scan);
        assert_eq!(report.losses.len(), 1);
        assert_eq!(
            report.losses[0].code,
            crate::loss::CatiaLossCode::GeometryBrepAbsent.kind()
        );
        assert_eq!(
            report.losses[0].message,
            "This part stores no boundary representation."
        );
    }

    #[test]
    fn unknown_part_with_e5_markers_keeps_brep_not_transferred() {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(
                ctx,
                crate::test_support::test_container::outer_body_catpart(&[
                    0xe5, 0x0d, 0x03, 0x00, 0x96,
                ]),
            )
        })
        .expect("scan the container");
        let report = super::build_container_report(&scan);
        assert_eq!(
            report.losses[0].code,
            crate::loss::CatiaLossCode::GeometryBrepNotTransferred.kind()
        );
        assert_eq!(
            report.losses[1].code,
            crate::loss::CatiaLossCode::TopologyGraphNotBuilt.kind()
        );
    }

    #[test]
    fn payload_links_the_unknown_curve_carrier() {
        let mut ir = CadIr::empty();
        let id = CurveId::mint("catia:test:curve#link".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        let run = |_: &cadmpeg_core::decode::DecodeContext<'_>| {
            let mut payload = UnknownRecord::retained(
                UnknownId::mint("catia:test:unknown#payload".to_string())
                    .expect("identity grammar"),
                0,
                Vec::new(),
                Vec::new(),
            );
            let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
            super::link_payload_carriers(&ir, &mut payload, &mut annotations)?;
            Ok::<_, cadmpeg_core::CodecError>(payload.links().to_vec())
        };
        assert_eq!(
            crate::test_support::with_service_context(run).expect("link payload carriers"),
            [id.as_str()]
        );
    }

    #[test]
    fn unknown_curve_carrier_adds_one_unresolved_loss() {
        let mut ir = CadIr::empty();
        let id =
            CurveId::mint("catia:test:curve#unresolved".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        let mut losses = Vec::new();
        super::insert_unresolved_carrier_loss(&ir, &mut losses);
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn source_metadata_holds_no_source_layout() {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(
                ctx,
                crate::test_support::test_container::standard_catpart(),
            )
        })
        .expect("scan the container");
        let matched = crate::dialect::classify(&scan).expect("classify the dialect");
        let source =
            source_meta(&scan, &matched, &mut Vec::new()).expect("build the source metadata");
        for key in [
            "file_size",
            "outer_dir_offset",
            "brep_stream_sha256",
            "preview_count",
        ] {
            assert!(
                !source.attributes.keys().any(|name| name.as_str() == key),
                "{key}"
            );
        }
    }

    #[test]
    fn cgm_source_ids_join_the_kind_and_the_formatted_key() {
        let source = super::cgm_source("surface", 0x1234).expect("build the CGM source object");
        assert_eq!(source.object_id.as_str(), "cgm-surface:001234");
        let key = super::cgm_source_key("frame", format_args!("{:010}", 23))
            .expect("build the CGM source key");
        assert_eq!(key.object_id.as_str(), "cgm-frame:0000000023");
    }
}
