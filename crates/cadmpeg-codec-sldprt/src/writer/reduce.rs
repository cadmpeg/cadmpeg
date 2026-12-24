// SPDX-License-Identifier: Apache-2.0
//! Content the semantic writer cannot hold (§3.4, "Content the target cannot
//! hold"): each item is dropped or degraded with a loss naming it, and the
//! rest of the document is written.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{edit_dropped, output_empty, record_invalid, rule_invalid};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::ValidationReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::{Annotations, Exactness};
use cadmpeg_parasolid::xt::encode::OpaqueOmission;

use crate::design_read::configurations::Configuration;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

/// The linear resolution within which a vertex fixes an edge end on its
/// carrier when the vertex states no larger tolerance (`sldprt.md`, B-rep
/// edge ranges), in millimetres.
const LINEAR_RESOLUTION_MM: f64 = 1.0e-5;
/// Relative roundoff within which a range end equals a NURBS domain end.
const DOMAIN_END_ROUNDOFF_RELATIVE: f64 = 1.0e-9;

/// A generated partition bounds every edge by its vertices. A range the
/// decode derives from those vertices is stated by them; any other range is
/// not written. A line edge decodes with no range, so its range is not
/// written either. Each range is evaluated in the encode session `ctx`.
pub(super) fn edge_ranges_omitted(
    ir: &CadIr,
    annotations: &Annotations,
    ctx: &DecodeContext<'_>,
) -> Result<Option<LossNote>, CodecError> {
    let points = ir
        .geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), point.position().get()))
        .collect::<HashMap<_, _>>();
    let vertices = ir
        .geometry
        .vertices
        .iter()
        .filter_map(|vertex| {
            let bound = vertex.tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
                tolerance.get().max(LINEAR_RESOLUTION_MM)
            });
            Some((
                vertex.id.as_str(),
                (*points.get(vertex.point.as_str())?, bound),
            ))
        })
        .collect::<HashMap<_, _>>();
    let curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect::<HashMap<_, _>>();
    let mut omitted = Vec::new();
    for edge in &ir.geometry.edges {
        if edge.param_range().is_none() || derived_range(annotations, edge) {
            continue;
        }
        let Some(curve) = edge.curve() else {
            omitted.push(edge.id.as_str());
            continue;
        };
        let stated = match curves.get(curve.as_str()) {
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) | None => false,
            Some(CurveGeometry::Solved(geometry)) => {
                range_stated_by_vertices(ctx, edge, geometry, &vertices)?
            }
            Some(_) => false,
        };
        if !stated {
            omitted.push(edge.id.as_str());
        }
    }
    Ok((!omitted.is_empty()).then(|| {
        SldprtLossCode::WriterEdgeRangesOmitted.note(format!(
            "{} edge(s) carry a parameter range the written edge does not state; each is written \
             bounded by its vertices, without its range: {}",
            omitted.len(),
            omitted.join(", ")
        ))
    }))
}

/// The generated partitions carry no `FACE_ID_2001`,
/// `LAST_BODY_MODIFYING_FEATURE_ID` or `ATOM_ID_2001` attribute, from which a
/// reader takes the feature that produced each face and body and their
/// persistent names (`sldprt.md` §5): the face and body names of the current
/// state and of the stored states that the writer writes as partitions are
/// not written.
pub(super) fn producer_attributes_omitted(
    ir: &CadIr,
    configurations: &[Configuration],
) -> Option<LossNote> {
    let stored = configurations
        .iter()
        .filter_map(|configuration| super::stored_state(ir, configuration))
        .collect::<std::collections::BTreeMap<_, _>>();
    let named = ir.design.names.entries().keys().chain(
        stored
            .values()
            .flat_map(|state| state.names.iter())
            .filter(|(_, entry)| entry.is_some())
            .map(|(entity, _)| entity),
    );
    let (mut faces, mut bodies) = (0_usize, 0_usize);
    for entity in named {
        match entity {
            EntityRef::Face(_) => faces += 1,
            EntityRef::Body(_) => bodies += 1,
            _ => {}
        }
    }
    (faces + bodies > 0).then(|| {
        SldprtLossCode::WriterProducerAttributesOmitted.note(format!(
            "the generated SLDPRT partitions carry no FACE_ID_2001, \
             LAST_BODY_MODIFYING_FEATURE_ID or ATOM_ID_2001 attribute, from which a reader takes \
             the feature that produced each face and body and their persistent names: {faces} \
             face name(s) and {bodies} body name(s) of the current state and of the stored \
             states are not written"
        ))
    })
}

fn derived_range(annotations: &Annotations, edge: &Edge) -> bool {
    annotations
        .exactness()
        .get(edge.id.as_str())
        .is_some_and(|note| {
            note.entity() == Exactness::Derived
                || note.fields().get("carrier.param_range") == Some(&Exactness::Derived)
        })
}

/// The curve at each range end lies within its vertex's bound. A NURBS
/// carrier that closes on itself gives its closure vertex two parameters, so
/// only its whole domain is stated, by a closed edge.
fn range_stated_by_vertices(
    ctx: &DecodeContext<'_>,
    edge: &Edge,
    geometry: &SolvedCurveGeometry,
    vertices: &HashMap<&str, (Point3, f64)>,
) -> Result<bool, CodecError> {
    let (Some(range), Some(ends)) = (edge.param_range(), edge.ends.as_ref()) else {
        return Ok(false);
    };
    let [start_t, end_t] = range.get();
    let (Some(&(start, start_bound)), Some(&(end, end_bound))) = (
        vertices.get(ends.start.as_str()),
        vertices.get(ends.end.as_str()),
    ) else {
        return Ok(false);
    };
    // A point the carrier states no finite value for fixes no range end.
    let at = |parameter| match curve_point_solved(
        EvaluationAdmission::Write(ctx),
        geometry,
        parameter,
    ) {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => failure.non_finite().map(|_| None),
    };
    let (Some(at_start), Some(at_end)) = (at(start_t)?, at(end_t)?) else {
        return Ok(false);
    };
    if Point3::distance(at_start, start) > start_bound || Point3::distance(at_end, end) > end_bound
    {
        return Ok(false);
    }
    let SolvedCurveGeometry::Nurbs(nurbs) = geometry else {
        return Ok(true);
    };
    let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs) else {
        return Ok(false);
    };
    let [low, high] = domain.endpoints();
    let (Some(first), Some(last)) = (at(low)?, at(high)?) else {
        return Ok(false);
    };
    if Point3::distance(first, last) > start_bound.max(end_bound) {
        return Ok(true);
    }
    let roundoff = (high - low) * DOMAIN_END_ROUNDOFF_RELATIVE;
    Ok(ends.start == ends.end
        && (start_t - low).abs() <= roundoff
        && (end_t - high).abs() <= roundoff)
}

/// Remove the content the `SolidWorks` form has no field for from the document
/// the writer writes, and name each record.
pub(super) fn unwritable_content(
    ir: &mut CadIr,
    held: HeldPmi<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    // The SLDPRT form holds no cage, so a cage body is not written either
    // (§5.6); `WriterSubdOmitted` below names the cage and its body.
    let cage_bodies = cadmpeg_ir::codec::write::remove_cage_bodies(ir);
    let mut losses = Vec::new();
    let mut named = Vec::new();
    for face in &mut ir.geometry.faces {
        if face.name.take().is_some() {
            named.push(face.id.as_str().to_owned());
        }
    }
    losses.extend(note(
        SldprtLossCode::WriterFaceNamesOmitted,
        "face(s) have a name the SLDPRT B-rep has no field for; each is written unnamed",
        &named,
    ));
    let mut named = Vec::new();
    for body in &mut ir.geometry.bodies {
        if body.color.is_none() && body.name.take().is_some() {
            named.push(body.id.as_str().to_owned());
        }
    }
    losses.extend(note(
        SldprtLossCode::WriterBodyNamesOmitted,
        "body or bodies have a name and no material, and the SLDPRT writer stores a body name \
         only as its material's; each is written unnamed",
        &named,
    ));
    let mut named = Vec::new();
    for appearance in &mut ir.model.appearances {
        let fields = [
            ("asset_guid", appearance.asset_guid.take().is_some()),
            ("visual_guid", appearance.visual_guid.take().is_some()),
            ("physical_token", appearance.physical_token.take().is_some()),
            ("category", appearance.category.take().is_some()),
            (
                "properties",
                !std::mem::take(&mut appearance.properties).is_empty(),
            ),
        ];
        let dropped = fields
            .iter()
            .filter(|(_, dropped)| *dropped)
            .map(|(field, _)| *field)
            .collect::<Vec<_>>();
        if !dropped.is_empty() {
            named.push(format!(
                "{} ({})",
                appearance.id.as_str(),
                dropped.join(", ")
            ));
        }
    }
    losses.extend(note(
        SldprtLossCode::WriterAppearanceFieldsOmitted,
        "appearance(s) have fields beside a name and base colour that the SLDPRT material \
         record has no field for; each is written with its name and base colour",
        &named,
    ));
    losses.extend(
        note(
            SldprtLossCode::WriterSubdOmitted,
            "subdivision surface(s) have no SLDPRT form and are not written",
            &std::mem::take(&mut ir.geometry.subds)
                .iter()
                .map(|subd| subd.id.as_str().to_owned())
                .collect::<Vec<_>>(),
        )
        .map(|mut loss| {
            loss.message
                .push_str(&cadmpeg_ir::codec::write::cage_bodies_clause(&cage_bodies));
            loss
        }),
    );
    losses.extend(pmi(ir, held)?);
    Ok(losses)
}

/// What of the source the output holds PMI in.
#[derive(Clone, Copy)]
pub(super) struct HeldPmi<'a> {
    /// Whether the write keeps the retained source records.
    pub(super) retained: bool,
    /// The digests the decode recorded.
    pub(super) digests: &'a CodecDigests,
    /// The histories the Keywords members are written from.
    pub(super) histories: &'a [FeatureHistory],
}

/// The writer has no PMI encoder. The retained SWIFT block holds the PMI its
/// baseline digests, and a written history holds its notes. Other PMI is not
/// written; PMI that differs from what they hold is an edit of it.
fn pmi(ir: &mut CadIr, held: HeldPmi<'_>) -> Result<Vec<LossNote>, CodecError> {
    let baseline = crate::codec_digests::baseline(held.digests, super::PMI_LOCAL_DIGEST_ATTRIBUTE)
        .filter(|_| held.retained);
    let notes = if held.retained {
        crate::history::project::project_notes(held.histories)?
    } else {
        Vec::new()
    };
    let mut notes = notes
        .into_iter()
        .map(|note| (note.id.clone(), note))
        .collect::<BTreeMap<_, _>>();
    let mut omitted = Vec::new();
    let mut edited_notes = Vec::new();
    ir.model.pmi.retain(|pmi| {
        if crate::swift::supplies(pmi) && baseline.is_some() {
            return true;
        }
        if let Some(note) = notes.remove(&pmi.id) {
            if note != *pmi {
                edited_notes.push(pmi.id.as_str().to_owned());
            }
            return true;
        }
        omitted.push(pmi.id.as_str().to_owned());
        false
    });
    edited_notes.extend(notes.into_keys().map(|id| id.as_str().to_owned()));
    let mut losses = Vec::new();
    losses.extend(note(
        SldprtLossCode::WriterPmiOmitted,
        "PMI annotation(s) are not written: the SLDPRT writer has no PMI encoder, and neither \
         the retained SWIFT block nor a written Keywords history holds any of them",
        &omitted,
    ));
    losses.extend(edit_dropped(
        EntityKind::PmiAnnotation,
        "SLDPRT",
        "has no encoder for an edit of a history note and writes the note as the Keywords \
         history states it",
        edited_notes,
    ));
    let Some(baseline) = baseline else {
        return Ok(losses);
    };
    if baseline == super::pmi_local_sha256(ir)? {
        return Ok(losses);
    }
    let mut ids = ir
        .model
        .pmi
        .iter()
        .filter(|pmi| crate::swift::supplies(pmi))
        .map(|pmi| pmi.id.as_str().to_owned())
        .collect::<Vec<_>>();
    if ids.is_empty() {
        ids.push("SWIFT PMI".to_owned());
    }
    losses.extend(edit_dropped(
        EntityKind::PmiAnnotation,
        "SLDPRT",
        "has no encoder for an edit of the retained SWIFT PMI and holds the PMI as the source \
         file stores it; the PMI digest does not isolate the edited record among these",
        ids,
    ));
    Ok(losses)
}

/// `SolidWorks` stores one active configuration. Where the document states none
/// or several, the first by ordinal among the candidates is written active.
pub(super) fn active_configuration(configurations: &mut [Configuration]) -> Option<LossNote> {
    let active = configurations
        .iter()
        .filter(|configuration| configuration.active)
        .count();
    if configurations.is_empty() || active == 1 {
        return None;
    }
    let chosen = configurations
        .iter()
        .filter(|configuration| active == 0 || configuration.active)
        .min_by_key(|configuration| configuration.ordinal)?
        .id
        .clone();
    let stated = configurations
        .iter()
        .filter(|configuration| configuration.active)
        .map(|configuration| configuration.id.as_str().to_owned())
        .collect::<Vec<_>>();
    for configuration in configurations.iter_mut() {
        configuration.active = configuration.id == chosen;
    }
    Some(
        SldprtLossCode::WriterActiveConfigurationAssumed.note(format!(
        "the document states {active} active configuration(s) ({}), and the SLDPRT writer stores \
         exactly one; it writes {} active, the first by ordinal",
        stated.join(", "),
        chosen.as_str()
    )),
    )
}

fn note(code: SldprtLossCode, reason: &str, ids: &[String]) -> Option<LossNote> {
    (!ids.is_empty()).then(|| code.note(format!("{} {reason}: {}", ids.len(), ids.join(", "))))
}

/// A generated partition writes each carrier as an exact curve or surface
/// record, which states no fit tolerance. A procedural cache or NURBS carrier of
/// a written face or edge that states one approximates its construction within
/// it; the tolerance is not written.
pub(super) fn cache_tolerances_omitted(ir: &CadIr) -> Option<LossNote> {
    let procedural_surfaces = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|surface| (&surface.id, surface.cache_fit_tolerance()))
        .collect::<HashMap<_, _>>();
    let procedural_curves = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|curve| (&curve.id, curve.cache_fit_tolerance()))
        .collect::<HashMap<_, _>>();
    let used_surfaces = ir
        .geometry
        .faces
        .iter()
        .map(|face| &face.surface)
        .collect::<std::collections::HashSet<_>>();
    let used_curves = ir
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.curve())
        .collect::<std::collections::HashSet<_>>();
    let mut stated = Vec::new();
    for surface in &ir.geometry.surfaces {
        if !used_surfaces.contains(&surface.id) {
            continue;
        }
        let tolerance = match &surface.geometry {
            SurfaceGeometry::Procedural { construction, .. } => {
                procedural_surfaces.get(construction).copied().flatten()
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs.cache_fit_tolerance()
            }
            SurfaceGeometry::Solved(_) => None,
        };
        if let Some(tolerance) = tolerance {
            stated.push((surface.id.as_str(), tolerance.get()));
        }
    }
    for curve in &ir.geometry.curves {
        if !used_curves.contains(&curve.id) {
            continue;
        }
        if let CurveGeometry::Procedural { construction, .. } = &curve.geometry {
            if let Some(tolerance) = procedural_curves.get(construction).copied().flatten() {
                stated.push((curve.id.as_str(), tolerance.get()));
            }
        }
    }
    let largest = stated
        .iter()
        .map(|(_, tolerance)| *tolerance)
        .reduce(f64::max)?;
    let ids = stated
        .iter()
        .map(|(id, tolerance)| format!("{id} ({tolerance} mm)"))
        .collect::<Vec<_>>();
    note(
        SldprtLossCode::WriterCacheTolerancesOmitted,
        &format!(
            "carrier(s) approximate their construction within a stated fit tolerance (largest \
             {largest} mm) and are written as exact SLDPRT records without it"
        ),
        &ids,
    )
}

/// A FIN names the vertex at its end, and the reader takes the other end of
/// its edge from the next FIN of the ring (`parasolid.md` §5.3), so a loop whose
/// coedges do not meet end to end cannot be stated: the edges at the break
/// contradict their twins, and every face that uses one is written as the
/// document states it and may not read back.
pub(super) fn unchained_face_loops(ir: &CadIr) -> Option<LossNote> {
    let edges = ir
        .geometry
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let coedges = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<HashMap<_, _>>();
    let mut broken = std::collections::HashSet::new();
    for lp in &ir.geometry.loops {
        let ends = lp
            .coedges()
            .iter()
            .map(|id| {
                let coedge = coedges.get(id)?;
                let ends = edges.get(&coedge.edge)?.ends.as_ref()?;
                Some((
                    &coedge.edge,
                    match coedge.sense {
                        cadmpeg_ir::topology::Sense::Forward => (&ends.start, &ends.end),
                        cadmpeg_ir::topology::Sense::Reversed => (&ends.end, &ends.start),
                    },
                ))
            })
            .collect::<Option<Vec<_>>>();
        let Some(ends) = ends else {
            continue;
        };
        for ((edge, (_, end)), (next_edge, (next_start, _))) in
            ends.iter().zip(ends.iter().cycle().skip(1))
        {
            if end != next_start {
                broken.insert(*edge);
                broken.insert(*next_edge);
            }
        }
    }
    if broken.is_empty() {
        return None;
    }
    let loop_faces = ir
        .geometry
        .loops
        .iter()
        .map(|lp| (&lp.id, lp.face.as_str()))
        .collect::<HashMap<_, _>>();
    let faces = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| broken.contains(&coedge.edge))
        .filter_map(|coedge| loop_faces.get(&coedge.owner_loop))
        .map(|face| (*face).to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    note(
        SldprtLossCode::WriterFaceLoopsUnchained,
        "face(s) have, or share an edge with, a loop whose coedges do not meet end to end, which \
         the SLDPRT ring order cannot state; they are written as the document states them and \
         may not read back",
        &faces.into_iter().collect::<Vec<_>>(),
    )
}

/// A generated partition of a document with no face holds no body.
pub(super) fn faceless_bodies(ir: &CadIr) -> Option<LossNote> {
    note(
        SldprtLossCode::WriterBodiesOmitted,
        "body or bodies hold no face, and the SLDPRT partition is written with no body",
        &ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str().to_owned())
            .collect::<Vec<_>>(),
    )
}

/// The written document holds no face and no tessellation: the geometry
/// holds none, and no state the design stores for a configuration, which
/// the writer writes as that configuration's partition, holds a face.
pub(super) fn empty_output(ir: &CadIr, configurations: &[Configuration]) -> Option<LossNote> {
    let stored_face = configurations.iter().any(|configuration| {
        super::stored_state(ir, configuration)
            .is_some_and(|(_, state)| !state.records.faces.is_empty())
    });
    (ir.geometry.faces.is_empty() && ir.model.tessellations.is_empty() && !stored_face)
        .then(|| output_empty("the written SLDPRT document holds no face and no tessellation"))
}

/// Each Error the written document's validation finds is written from the
/// canonical side (§3.4, Refusals): one note per kind of the records the
/// findings name, and one that names the rule of each finding that names no
/// record of a model arena.
pub(super) fn invalid_records(ir: &CadIr, validation: &ValidationReport) -> Vec<LossNote> {
    let index = ModelIndex::new_model_only(ir);
    let mut grouped = Vec::<(EntityKind, Vec<String>)>::new();
    let mut rules = Vec::new();
    for finding in &validation.findings {
        if finding.severity < Severity::Error {
            continue;
        }
        let entity = finding.entity.as_deref();
        let Some((id, kind)) = entity.and_then(|id| Some((id, index.neutral_kind(id)?))) else {
            rules.push(match entity {
                Some(id) => format!("{} ({id}: {})", finding.rule, finding.message),
                None => format!("{} ({})", finding.rule, finding.message),
            });
            continue;
        };
        let entry = format!("{id} ({})", finding.message);
        match grouped.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, entries)) => entries.push(entry),
            None => grouped.push((kind, vec![entry])),
        }
    }
    let mut losses = grouped
        .into_iter()
        .map(|(kind, entries)| {
            record_invalid(
                kind,
                format!(
                    "{} record(s) of the written document fail its validation and are written \
                     from the canonical side: {}",
                    entries.len(),
                    entries.join("; ")
                ),
            )
        })
        .collect::<Vec<_>>();
    if !rules.is_empty() {
        losses.push(rule_invalid(format!(
            "{} finding(s) of the written document's validation name no record of a model \
             arena; the document is written from the canonical side: {}",
            rules.len(),
            rules.join("; ")
        )));
    }
    losses
}

/// A body whose topology names a record the document does not hold cannot be
/// encoded, and is not written either. `generated` states that the writer
/// generates the partition, which holds only the compact analytic records:
/// circular cones with an acute positive half-angle, spheres of positive
/// radius and tori with major > minor > 0, and no `Unknown` carrier. A body
/// with a face or edge on another carrier is then not written. A retained or
/// patched partition holds each carrier as the source stores it.
pub(super) fn unwritable_carriers(
    ir: &mut CadIr,
    generated: bool,
) -> Result<Vec<LossNote>, CodecError> {
    let surfaces = ir
        .geometry
        .surfaces
        .iter()
        .filter(|_| generated)
        .filter_map(|surface| Some((surface.id.as_str(), unwritable_surface(&surface.geometry)?)))
        .collect::<HashMap<_, _>>();
    let curves = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            generated
                && matches!(
                    curve.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
                )
        })
        .map(|curve| curve.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let dangling = dangling_references(&ir.geometry);
    if surfaces.is_empty() && curves.is_empty() && dangling.is_empty() {
        return Ok(Vec::new());
    }
    let shell_bodies = ir
        .geometry
        .regions
        .iter()
        .flat_map(|region| {
            region
                .stated_shells()
                .map(move |shell| (shell.as_str(), region.body.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let loop_faces = ir
        .geometry
        .faces
        .iter()
        .flat_map(|face| face.loops.stated().map(move |loop_| (loop_.as_str(), face)))
        .collect::<HashMap<_, _>>();
    let edges = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| {
            edge.curve()
                .is_some_and(|curve| curves.contains(curve.as_str()))
        })
        .map(|edge| edge.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut reasons = std::collections::BTreeMap::<String, Vec<String>>::new();
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| (face.id.as_str(), face))
        .collect::<HashMap<_, _>>();
    for (face, reason) in dangling {
        if let Some(body) = faces
            .get(face)
            .and_then(|face| shell_bodies.get(face.shell.as_str()))
        {
            reasons
                .entry((*body).to_owned())
                .or_default()
                .push(format!("face {face} ({reason})"));
        }
    }
    for face in &ir.geometry.faces {
        if let (Some(reason), Some(body)) = (
            surfaces.get(face.surface.as_str()),
            shell_bodies.get(face.shell.as_str()),
        ) {
            reasons
                .entry((*body).to_owned())
                .or_default()
                .push(format!("face {} ({reason})", face.id.as_str()));
        }
    }
    for coedge in &ir.geometry.coedges {
        if !edges.contains(coedge.edge.as_str()) {
            continue;
        }
        let Some(face) = loop_faces.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        if let Some(body) = shell_bodies.get(face.shell.as_str()) {
            reasons.entry((*body).to_owned()).or_default().push(format!(
                "edge {} (a curve the writer has no record for)",
                coedge.edge.as_str()
            ));
        }
    }
    let kept = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !reasons.contains_key(body.id.as_str()))
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    *ir = super::body_subset(ir, &kept)?;
    let entries = reasons
        .into_iter()
        .map(|(body, mut reasons)| {
            reasons.sort();
            reasons.dedup();
            format!("{body}: {}", reasons.join(", "))
        })
        .collect::<Vec<_>>();
    Ok(note(
        SldprtLossCode::WriterBodiesOmitted,
        "body or bodies have a face or edge on a carrier the SLDPRT writer has no record for, \
         and are not written",
        &entries,
    )
    .into_iter()
    .collect())
}

/// The faces and the edge curves of one partition that no record states. A
/// solid body that loses a face is written as a sheet body.
pub(super) fn opaque_carriers(opaque: &OpaqueOmission) -> impl Iterator<Item = LossNote> {
    let faces = opaque
        .faces
        .iter()
        .map(|face| format!("{} ({})", face.face, face.kind))
        .collect::<Vec<_>>();
    [
        note(
            SldprtLossCode::WriterFacesOmitted,
            "face or faces have a surface the SLDPRT writer has no record for, and are not \
             written; a solid body that loses a face is written as a sheet body",
            &faces,
        ),
        note(
            SldprtLossCode::WriterEdgeCurvesOmitted,
            "edge or edges have a curve the SLDPRT writer has no record for, and are written \
             without it",
            &opaque.edge_curves,
        ),
    ]
    .into_iter()
    .flatten()
}

/// Faces whose topology names a record the document does not hold, and the
/// record. The B-rep encoder resolves every such reference.
fn dangling_references(geometry: &cadmpeg_ir::document::Topology) -> Vec<(&str, String)> {
    use std::collections::HashSet;
    let surfaces = geometry
        .surfaces
        .iter()
        .map(|row| row.id.as_str())
        .collect::<HashSet<_>>();
    let curves = geometry
        .curves
        .iter()
        .map(|row| row.id.as_str())
        .collect::<HashSet<_>>();
    let points = geometry
        .points
        .iter()
        .map(|row| row.id.as_str())
        .collect::<HashSet<_>>();
    let coedges = geometry
        .coedges
        .iter()
        .map(|row| row.id.as_str())
        .collect::<HashSet<_>>();
    let vertices = geometry
        .vertices
        .iter()
        .map(|row| (row.id.as_str(), row.point.as_str()))
        .collect::<HashMap<_, _>>();
    let edges = geometry
        .edges
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect::<HashMap<_, _>>();
    let loops = geometry
        .loops
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect::<HashMap<_, _>>();
    let loop_faces = geometry
        .faces
        .iter()
        .flat_map(|face| {
            face.loops
                .stated()
                .map(move |loop_| (loop_.as_str(), face.id.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let mut dangling = Vec::new();
    for face in &geometry.faces {
        if !surfaces.contains(face.surface.as_str()) {
            dangling.push((
                face.id.as_str(),
                format!("missing surface {}", face.surface.as_str()),
            ));
        }
        for loop_ in face.loops.stated() {
            match loops.get(loop_.as_str()) {
                None => {
                    dangling.push((face.id.as_str(), format!("missing loop {}", loop_.as_str())));
                }
                Some(row) => {
                    for coedge in row.coedges() {
                        if !coedges.contains(coedge.as_str()) {
                            dangling.push((
                                face.id.as_str(),
                                format!("missing coedge {}", coedge.as_str()),
                            ));
                        }
                    }
                }
            }
        }
    }
    for coedge in &geometry.coedges {
        let Some(&face) = loop_faces.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        let Some(edge) = edges.get(coedge.edge.as_str()) else {
            dangling.push((face, format!("missing edge {}", coedge.edge.as_str())));
            continue;
        };
        if let Some(curve) = edge
            .curve()
            .filter(|curve| !curves.contains(curve.as_str()))
        {
            dangling.push((face, format!("missing curve {}", curve.as_str())));
        }
        for vertex in edge.vertices() {
            match vertices.get(vertex.as_str()) {
                None => dangling.push((face, format!("missing vertex {}", vertex.as_str()))),
                Some(point) if !points.contains(point) => {
                    dangling.push((face, format!("missing point {point}")));
                }
                Some(_) => {}
            }
        }
    }
    dangling
}

fn unwritable_surface(geometry: &SurfaceGeometry) -> Option<String> {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
            let ratio = cone.ratio().get();
            let half_angle = cone.half_angle().get();
            if ratio != 1.0 {
                Some(format!("elliptical cone ratio {ratio}"))
            } else if !(half_angle > 0.0 && half_angle < std::f64::consts::FRAC_PI_2) {
                Some(format!("cone half-angle {half_angle}"))
            } else {
                None
            }
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => {
            Some("a surface the writer has no record for".to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds};

    const START: &str = "test:model:entity#start-vertex";
    const END: &str = "test:model:entity#end-vertex";

    /// The quarter of the unit circle from +x to +y, whose vertices lie at
    /// both range ends, judged under `limits`.
    fn quarter_arc_stated(limits: ResourceLimits) -> Result<bool, CodecError> {
        let edge = Edge {
            id: EdgeId::mint("test:model:entity#edge").unwrap(),
            carrier: EdgeCarrier::new(
                Some(CurveId::mint("test:model:entity#curve").unwrap()),
                Some([0.0, std::f64::consts::FRAC_PI_2]),
            )
            .unwrap(),
            ends: Some(EdgeEnds::new(
                VertexId::mint(START).unwrap(),
                VertexId::mint(END).unwrap(),
            )),
            tolerance: None,
        };
        let geometry = SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        );
        let vertices = HashMap::from([
            (
                START,
                (Point3::new(1.0, 0.0, 0.0), super::LINEAR_RESOLUTION_MM),
            ),
            (
                END,
                (Point3::new(0.0, 1.0, 0.0), super::LINEAR_RESOLUTION_MM),
            ),
        ]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy { limits })?;
        super::range_stated_by_vertices(&ctx, &edge, &geometry, &vertices)
    }

    #[test]
    fn a_range_its_vertices_fix_is_stated_under_desktop_limits() {
        assert!(quarter_arc_stated(ResourceLimits::desktop()).unwrap());
    }

    #[test]
    fn range_evaluation_nests_apart_from_the_session_recursion_limit() {
        let mut limits = ResourceLimits::desktop();
        limits.max_recursion_depth = 0;
        assert!(quarter_arc_stated(limits).unwrap());
    }
}
