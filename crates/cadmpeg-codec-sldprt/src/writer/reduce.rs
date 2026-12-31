// SPDX-License-Identifier: Apache-2.0
//! Content the semantic writer cannot hold (§3.4, "Content the target cannot
//! hold"): each item is dropped or degraded with a loss naming it, and the
//! rest of the document is written.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{output_empty, ListedExportLoss};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::topology::loop_order::open_joints;
use cadmpeg_ir::topology::{Edge, LoopBoundary};
use cadmpeg_ir::{Annotations, Exactness};
use cadmpeg_parasolid::xt::encode::{NoConeRecord, WritableModel};

use crate::design_read::configurations::Configuration;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;
use crate::writer::digests::LocalDigest;

/// The linear resolution within which a vertex fixes an edge end on its
/// carrier when the vertex states no larger tolerance (`sldprt.md`, B-rep
/// edge ranges), in millimetres.
const LINEAR_RESOLUTION_MM: f64 = 1.0e-5;
const DOMAIN_END_ROUNDOFF_RELATIVE: f64 = 1.0e-9;

pub(super) fn edge_ranges_omitted(
    ir: &CadIr,
    annotations: &Annotations,
    ctx: &DecodeContext<'_>,
) -> Result<Option<LossNote>, CodecError> {
    let records = TopologyRecords::new(&ir.geometry);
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
                (
                    records
                        .points(vertex.point.as_str())
                        .map(|point| point.position().get())?,
                    bound,
                ),
            ))
        })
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
        let stated = match records.curves(curve.as_str()).map(|curve| &curve.geometry) {
            Some(CurveGeometry::Solved(geometry)) => {
                range_stated_by_vertices(ctx, edge, geometry, &vertices)?
            }
            Some(_) | None => false,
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
            EntityRef::Face(_) => {
                if let Some(next) = faces.checked_add(1) {
                    faces = next;
                }
            }
            EntityRef::Body(_) => {
                if let Some(next) = bodies.checked_add(1) {
                    bodies = next;
                }
            }
            _ => {}
        }
    }
    (faces > 0 || bodies > 0).then(|| {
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
    let at = |parameter| match curve_point(EvaluationAdmission::Write(ctx), geometry, parameter) {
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
    let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs) else {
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

pub(super) fn unwritable_content(
    ir: &mut CadIr,
    held: HeldPmi<'_>,
    ctx: &DecodeContext<'_>,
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
        "body or bodies have a name and state no colour themselves, and the SLDPRT writer \
         stores a body name only as the name of that colour; each is written unnamed",
        &named,
    ));
    let hidden = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.visible == Some(false))
        .map(|body| body.id.as_str().to_owned())
        .collect::<Vec<_>>();
    ir.geometry
        .bodies
        .iter_mut()
        .for_each(|body| body.visible = None);
    losses.extend(
        cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
            "SLDPRT",
            "stores no display state of a body and shows each of these hidden bodies",
            hidden,
        ),
    );
    let mut named = Vec::new();
    for appearance in &mut ir.model.appearances {
        let fields = [
            ("asset_guid", appearance.asset_guid.take().is_some()),
            ("visual_guid", appearance.visual_guid.take().is_some()),
            ("physical_token", appearance.physical_token.take().is_some()),
            ("category", appearance.category.take().is_some()),
            (
                "textures",
                !std::mem::take(&mut appearance.textures).is_empty(),
            ),
            ("library_id", appearance.library_id.take().is_some()),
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
        ListedExportLoss::ValueUnwritable.note(
            "SLDPRT",
            "does not represent appearance binding precedence",
            ir.model
                .appearance_bindings
                .iter()
                .filter(|binding| binding.precedence.is_some())
                .map(|binding| binding.id.as_str()),
        ),
    );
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
    losses.extend(pmi(ir, held, ctx)?);
    Ok(losses)
}

#[derive(Clone, Copy)]
pub(super) struct HeldPmi<'a> {
    pub(super) retained: bool,
    pub(super) digests: &'a CodecDigests,
    pub(super) histories: &'a [FeatureHistory],
}

fn pmi(
    ir: &mut CadIr,
    held: HeldPmi<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    let retained = held.retained && LocalDigest::Pmi.recorded(held.digests).is_some();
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
        if crate::swift::supplies(pmi) && retained {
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
    losses.extend(
        ListedExportLoss::EditDropped(EntityKind::PmiAnnotation).note(
            "SLDPRT",
            "has no encoder for an edit of a history note and writes the note as the Keywords \
         history states it",
            edited_notes,
        ),
    );
    if !retained || LocalDigest::Pmi.matches(ctx, held.digests, ir)? {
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
    losses.extend(
        ListedExportLoss::EditDropped(EntityKind::PmiAnnotation).note(
            "SLDPRT",
            "has no encoder for an edit of the retained SWIFT PMI and holds the PMI as the source \
         file stores it; the PMI digest does not isolate the edited record among these",
            ids,
        ),
    );
    Ok(losses)
}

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

pub(super) fn cache_tolerances_omitted(
    ir: &CadIr,
    placed: &HashMap<String, FitTolerance>,
) -> Option<LossNote> {
    let topology_records = TopologyRecords::new(&ir.geometry);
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
            SurfaceGeometry::Procedural { construction, .. } => topology_records
                .procedural_surfaces(construction.as_str())
                .and_then(cadmpeg_ir::geometry::ProceduralSurface::cache_fit_tolerance),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs.cache_fit_tolerance()
            }
            SurfaceGeometry::Solved(_) => None,
        };
        let tolerance = tolerance.or_else(|| placed.get(surface.id.as_str()).copied());
        if let Some(tolerance) = tolerance {
            stated.push((surface.id.as_str(), tolerance.get()));
        }
    }
    for curve in &ir.geometry.curves {
        if !used_curves.contains(&curve.id) {
            continue;
        }
        let tolerance = match &curve.geometry {
            CurveGeometry::Procedural { construction, .. } => topology_records
                .procedural_curves(construction.as_str())
                .and_then(cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance),
            CurveGeometry::Solved(_) => placed.get(curve.id.as_str()).copied(),
        };
        if let Some(tolerance) = tolerance {
            stated.push((curve.id.as_str(), tolerance.get()));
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
    let records = TopologyRecords::new(&ir.geometry);
    let mut broken = std::collections::HashSet::new();
    for lp in &ir.geometry.loops {
        let ends = lp
            .coedges()
            .iter()
            .map(|id| {
                let coedge = records.coedges(id.as_str())?;
                let ends = records.edges(coedge.edge.as_str())?.ends.as_ref()?;
                Some((&coedge.edge, ends.along(coedge.sense)))
            })
            .collect::<Option<Vec<_>>>();
        let Some(ends) = ends else {
            continue;
        };
        for position in open_joints(ends.iter().map(|(_, ends)| *ends)) {
            broken.insert(ends[position].0);
            let next = position
                .checked_add(1)
                .filter(|&next| next < ends.len())
                .unwrap_or(0);
            broken.insert(ends[next].0);
        }
    }
    if broken.is_empty() {
        return None;
    }
    let faces = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| broken.contains(&coedge.edge))
        .filter_map(|coedge| {
            records
                .loops(coedge.owner_loop.as_str())
                .map(|lp| lp.face.as_str())
        })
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

pub(super) fn empty_output(ir: &CadIr, configurations: &[Configuration]) -> Option<LossNote> {
    let stored_face = configurations.iter().any(|configuration| {
        super::stored_state(ir, configuration)
            .is_some_and(|(_, state)| !state.records.faces.is_empty())
    });
    (ir.geometry.faces.is_empty() && ir.model.tessellations.is_empty() && !stored_face)
        .then(|| output_empty("the written SLDPRT document holds no face and no tessellation"))
}

/// A body whose topology names a record the document does not hold cannot be
/// encoded, and is not written either. `generated` states that the writer
/// generates the partition, which holds only the compact analytic records:
/// circular cones with an acute positive half-angle, spheres of positive
/// radius and tori with major > minor > 0. A body with a face on another cone
/// is then not written. A carrier of unknown geometry costs only its faces and
/// edge curves, which [`opaque_carriers`] names. A retained or patched
/// partition holds each carrier as the source stores it.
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
    let dangling = dangling_references(&ir.geometry);
    if surfaces.is_empty() && dangling.is_empty() {
        return Ok(Vec::new());
    }
    let owners = ir.geometry.body_owners();
    let mut reasons = std::collections::BTreeMap::<String, Vec<String>>::new();
    let records = TopologyRecords::new(&ir.geometry);
    for (face, reason) in dangling {
        if let Some(body) = records.faces(face).and_then(|face| owners.of_face(face)) {
            reasons
                .entry(body.as_str().to_owned())
                .or_default()
                .push(format!("face {face} ({reason})"));
        }
    }
    for face in &ir.geometry.faces {
        if let (Some(reason), Some(body)) =
            (surfaces.get(face.surface.as_str()), owners.of_face(face))
        {
            reasons
                .entry(body.as_str().to_owned())
                .or_default()
                .push(format!("face {} ({reason})", face.id.as_str()));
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
        "body or bodies have a face on a carrier the SLDPRT writer has no record for, and are \
         not written",
        &entries,
    )
    .into_iter()
    .collect())
}

pub(super) fn restated_carriers(writable: &WritableModel<'_>) -> impl Iterator<Item = LossNote> {
    let opaque = &writable.opaque;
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
        note(
            SldprtLossCode::WriterEdgeCurvesFitted,
            "edge curve or curves state only a construction the SLDPRT writer has no record \
             for, and are written as curves fitted to it within the model tolerance",
            &writable.fitted_curves,
        ),
        note(
            SldprtLossCode::WriterEdgeCurvesFitted,
            "vertex or vertices and edge or edges on fitted curves take a range from the \
             vertices with an assumption or a change",
            &writable.fitted_curve_assumptions,
        ),
    ]
    .into_iter()
    .flatten()
}

/// The faces that reach a missing record through their loops, coedges, edges or
/// vertices, each with the record that is missing.
fn dangling_references(geometry: &cadmpeg_ir::brep::Topology) -> Vec<(&str, String)> {
    let records = TopologyRecords::new(geometry);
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
    let mut missing = |face, present: bool, role: &str, target: &str| {
        if !present {
            dangling.push((face, format!("missing {role} {target}")));
        }
        present
    };
    for face in &geometry.faces {
        let id = face.id.as_str();
        let (shell, surface) = (face.shell.as_str(), face.surface.as_str());
        missing(id, records.shells(shell).is_some(), "shell", shell);
        missing(id, records.surfaces(surface).is_some(), "surface", surface);
        for loop_ in face.loops.stated() {
            let row = records.loops(loop_.as_str());
            missing(id, row.is_some(), "loop", loop_.as_str());
            let Some(row) = row else { continue };
            let owner = row.face.as_str();
            missing(id, records.faces(owner).is_some(), "face", owner);
            for coedge in row.coedges() {
                let present = records.coedges(coedge.as_str()).is_some();
                missing(id, present, "coedge", coedge.as_str());
            }
            let (vertex, pcurves) = match &row.boundary {
                LoopBoundary::Vertex { vertex, pcurves } => (Some(vertex), pcurves.as_slice()),
                LoopBoundary::Ring(_) => (None, [].as_slice()),
            };
            let uses = match &row.boundary {
                LoopBoundary::Ring(ring) => ring.vertex_uses(),
                LoopBoundary::Vertex { .. } => &[],
            };
            for use_ in uses {
                let after = use_.after.as_str();
                let present = records.coedges(after).is_some();
                missing(id, present, "coedge", after);
            }
            for vertex in vertex
                .into_iter()
                .chain(uses.iter().map(|use_| &use_.vertex))
            {
                let row = records.vertices(vertex.as_str());
                missing(id, row.is_some(), "vertex", vertex.as_str());
                if let Some(point) = row.map(|row| row.point.as_str()) {
                    missing(id, records.points(point).is_some(), "point", point);
                }
            }
            for use_ in pcurves
                .iter()
                .chain(uses.iter().flat_map(|use_| &use_.pcurves))
            {
                let pcurve = use_.pcurve.as_str();
                missing(id, records.pcurves(pcurve).is_some(), "pcurve", pcurve);
            }
        }
    }
    for coedge in &geometry.coedges {
        let Some(&face) = loop_faces.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        let next = coedge.radial_next.as_str();
        missing(
            face,
            records.coedges(next).is_some(),
            "radial partner",
            next,
        );
        for use_ in &coedge.pcurves {
            let pcurve = use_.pcurve.as_str();
            missing(face, records.pcurves(pcurve).is_some(), "pcurve", pcurve);
        }
        if let Some(use_curve) = &coedge.use_curve {
            let curve = use_curve.curve.as_str();
            missing(face, records.curves(curve).is_some(), "curve", curve);
        }
        let edge = records.edges(coedge.edge.as_str());
        missing(face, edge.is_some(), "edge", coedge.edge.as_str());
        let Some(edge) = edge else { continue };
        if let Some(curve) = edge.curve() {
            let present = records.curves(curve.as_str()).is_some();
            missing(face, present, "curve", curve.as_str());
        }
        for vertex in edge.vertices() {
            let row = records.vertices(vertex.as_str());
            missing(face, row.is_some(), "vertex", vertex.as_str());
            if let Some(point) = row.map(|row| row.point.as_str()) {
                missing(face, records.points(point).is_some(), "point", point);
            }
        }
    }
    dangling
}

fn unwritable_surface(geometry: &SurfaceGeometry) -> Option<String> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = geometry else {
        return None;
    };
    Some(match NoConeRecord::of(cone)? {
        NoConeRecord::Elliptical => format!("elliptical cone ratio {}", cone.ratio().get()),
        NoConeRecord::HalfAngle => format!("cone half-angle {}", cone.half_angle().get()),
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::ids::mint;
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

    fn quarter_arc_stated(limits: ResourceLimits) -> Result<bool, CodecError> {
        let edge = Edge {
            ends: Some(EdgeEnds::new(
                VertexId::mint(START).unwrap(),
                VertexId::mint(END).unwrap(),
            )),
            ..Edge::new(
                mint::<EdgeId>("test:model:entity#edge"),
                EdgeCarrier::new(
                    Some(mint::<CurveId>("test:model:entity#curve")),
                    Some([0.0, std::f64::consts::FRAC_PI_2]),
                )
                .unwrap(),
            )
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
    fn range_evaluation_nests_apart_from_the_session_recursion_limit() {
        let mut limits = ResourceLimits::desktop();
        limits.max_recursion_depth = 0;
        assert!(quarter_arc_stated(limits).unwrap());
    }

    #[test]
    fn textures_library_id_and_binding_precedence_charge_losses() {
        use cadmpeg_ir::appearance::{
            Appearance, AppearanceBinding, AppearanceTarget, TextureAssetId, TextureRef,
        };
        use cadmpeg_ir::design::configuration::AppearancePrecedence;
        use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId};
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body_id: BodyId = ir.geometry.bodies[0].id.clone();
        let app_id: AppearanceId = mint("test:model:entity#appearance");
        let tex = TextureRef::new(
            TextureAssetId::Guid(cadmpeg_core::text::NonBlankString::new("tex-1").unwrap()),
            "generic_diffuse".to_owned(),
            "UnifiedBitmapSchema".to_owned(),
            cadmpeg_ir::appearance::TextureMap2d::new(),
        );
        ir.model.appearances.push(Appearance {
            textures: vec![tex],
            library_id: Some("lib".to_owned()),
            ..Appearance::new(app_id.clone())
        });
        let binding_id: AppearanceBindingId = mint("test:model:entity#binding");
        ir.model.appearance_bindings.push(AppearanceBinding {
            precedence: Some(AppearancePrecedence::Outer),
            ..AppearanceBinding::new(binding_id, AppearanceTarget::Body(body_id), app_id)
        });
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
        let digests = cadmpeg_ir::source_fidelity::CodecDigests::default();
        let held = super::HeldPmi {
            retained: false,
            digests: &digests,
            histories: &[],
        };
        let losses = super::unwritable_content(&mut ir, held, &ctx).unwrap();
        assert!(losses.iter().any(|loss| {
            loss.code == super::SldprtLossCode::WriterAppearanceFieldsOmitted.kind()
                && loss.message.contains("textures")
                && loss.message.contains("library_id")
        }));
        assert!(losses
            .iter()
            .any(|loss| { loss.message.contains("binding precedence") }));
    }
}
