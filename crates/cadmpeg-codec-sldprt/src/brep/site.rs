// SPDX-License-Identifier: Apache-2.0
//! One decoded SLDPRT Parasolid site: the shared driver's result, the host
//! facts bound to its faces and bodies, and the site qualification that
//! merges alternate configuration sites into one document.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::SldprtLossCode;
use crate::sole::unanimous;
use cadmpeg_core::collections::insert_consistent_option;
use cadmpeg_ir::ids::UnknownId;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::{self, typed::IdentityMap};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::unknown::part::GivenUpPart;

use super::{attrib, entity};

pub(crate) fn visit_opaque_records(
    surfaces: &mut [Surface],
    curves: &mut [Curve],
    procedural_curves: &mut [ProceduralCurve],
    procedural_surfaces: &mut [ProceduralSurface],
    mut f: impl FnMut(&mut Option<UnknownId>),
) {
    for surface in surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record })
        | SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Unknown { record }),
            ..
        } = &mut surface.geometry
        {
            f(record);
        }
    }
    for curve in curves {
        if let CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record })
        | CurveGeometry::Procedural {
            cache: Some(SolvedCurveGeometry::Unknown { record }),
            ..
        } = &mut curve.geometry
        {
            f(record);
        }
    }
    for procedural in procedural_curves {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Unknown {
                record,
                ..
            } = definition
            {
                f(record);
            }
        });
    }
    for procedural in procedural_surfaces {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Unknown {
                record,
                ..
            } = definition
            {
                f(record);
            }
        });
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OwnedFaceColor {
    pub(crate) value: entity::FaceColor,
    pub(crate) source_stream: cadmpeg_ir::StreamName,
    pub(crate) site_key: Option<String>,
}

#[derive(Default, Clone)]
pub(crate) struct Stats {
    pub(crate) source_entity_records: usize,
    pub(crate) unresolved_face_colors: usize,
    pub(crate) unresolved_topology_points: usize,
    pub(crate) unresolved_topology_loops: usize,
    pub(crate) unresolved_topology_fins: usize,
    pub(crate) unresolved_topology_vertices: usize,
    pub(crate) withheld_fin_partners: usize,
    pub(crate) withheld_ring_edges: usize,
    pub(crate) withheld_fin_links: usize,
    pub(crate) withheld_faces: usize,
    pub(crate) withheld_vertex_loop_faces: usize,
    pub(crate) withheld_ambiguous_fin_faces: usize,
    pub(crate) unclaimed_faces: usize,
    pub(crate) unknown_surface_faces: usize,
    pub(crate) unknown_procedural_supports: usize,
    pub(crate) unknown_curve_edges: usize,
    pub(crate) tolerant_edges_without_curve: usize,
    pub(crate) ambiguous_pcurve_parameters: usize,
    pub(crate) marker_conflict_edges: usize,
    pub(crate) off_surface_nurbs_pcurves: usize,
    pub(crate) surface_solver_capped: NamedCount,
    pub(crate) synthetic_body_grouping: bool,
    pub(crate) derived_kind: DerivedKind,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct DerivedKind {
    pub(crate) agreed: bool,
    pub(crate) disagree: bool,
    pub(crate) absent: bool,
}

fn qualified<T>(id: &T, site: &cadmpeg_ir::ids::IdentityKeyTail) -> T
where
    T: AsRef<cadmpeg_ir::ids::Identity> + From<cadmpeg_ir::ids::Identity>,
{
    T::from(id.as_ref().clone().with_key_tail(site))
}

fn qualified_reference(value: &str, site: &str) -> String {
    if value.contains('#') {
        format!("{value}@{site}")
    } else {
        value.to_owned()
    }
}

fn id_face(a: u32) -> FaceId {
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "brep", "face"),
        a,
    )
}

pub(crate) fn append_entity_facts(target: &mut entity::Facts, mut source: entity::Facts) {
    target.face_colors.append(&mut source.face_colors);
    target
        .face_color_versions
        .append(&mut source.face_color_versions);
    target.face_atoms.append(&mut source.face_atoms);
    target.face_payloads.append(&mut source.face_payloads);
    target
        .wrapped_face_payloads
        .append(&mut source.wrapped_face_payloads);
    target.body_payloads.append(&mut source.body_payloads);
    target.face_keys.append(&mut source.face_keys);
    target.body_modifiers.append(&mut source.body_modifiers);
    if let Some(next) = target
        .unresolved_face_colors
        .checked_add(source.unresolved_face_colors)
    {
        target.unresolved_face_colors = next;
    } else {
        debug_assert!(false, "unresolved face colors overflow");
    }
}

pub(crate) fn unique_body_modifiers(
    modifiers: Vec<(u32, Option<super::feature_source::FeatureSourceId>)>,
) -> Vec<attrib::BodyModifier> {
    let mut by_attr = HashMap::new();
    for (body_attr, feature_source_id) in modifiers {
        insert_consistent_option(&mut by_attr, body_attr, feature_source_id);
    }
    let mut out: Vec<_> = by_attr
        .into_iter()
        .filter_map(|(body_attr, feature_source_id)| {
            Some(attrib::BodyModifier {
                body_attr,
                feature_source_id: feature_source_id?,
                target: None,
            })
        })
        .collect();
    out.sort_by_key(|record| record.body_attr);
    out
}

pub(crate) fn unique_face_colors(
    colors: Vec<entity::FaceColor>,
    versions: Vec<entity::FaceColorVersion>,
) -> (Vec<entity::FaceColor>, usize) {
    let mut current_versions = HashMap::<u32, (u32, usize)>::new();
    for version in versions {
        current_versions
            .entry(version.face_attr)
            .and_modify(|current| {
                *current = (*current).max((version.seq, version.stream_order));
            })
            .or_insert((version.seq, version.stream_order));
    }

    let mut by_face = HashMap::<u32, Vec<entity::FaceColor>>::new();
    for color in colors {
        if current_versions.get(&color.face_attr) == Some(&(color.face_seq, color.stream_order)) {
            by_face.entry(color.face_attr).or_default().push(color);
        }
    }

    let mut unresolved = 0_usize;
    let mut selected = Vec::new();
    for mut candidates in by_face.into_values() {
        let first = &candidates[0];
        if candidates.iter().all(|candidate| {
            candidate.color_attr == first.color_attr && candidate.color == first.color
        }) {
            selected.push(candidates.swap_remove(0));
        } else if let Some(next) = unresolved.checked_add(1_usize) {
            unresolved = next;
        } else {
            debug_assert!(false, "unresolved face color counter overflow");
        }
    }

    let mut by_color = HashMap::<u32, Vec<entity::FaceColor>>::new();
    for color in selected {
        by_color.entry(color.color_attr).or_default().push(color);
    }
    let mut out = Vec::new();
    for candidates in by_color.into_values() {
        if unanimous(candidates.iter().map(|candidate| candidate.color)).is_some() {
            out.extend(candidates);
        } else if let Some(next) = unresolved.checked_add(candidates.len()) {
            unresolved = next;
        } else {
            debug_assert!(false, "unresolved face color counter overflow");
        }
    }
    out.sort_by_key(|color| (color.face_attr, color.offset));
    (out, unresolved)
}

pub(crate) fn bind_face_facts(
    faces: &[cadmpeg_ir::topology::Face],
    extras: &mut HostExtras,
    entity_facts: &mut entity::Facts,
    bridge_attr_by_face_attr: &HashMap<u32, u32>,
) {
    let mut emitted_faces = HashMap::new();
    emitted_faces.extend(faces.iter().map(|face| (face.id.as_str(), &face.id)));
    for appearance in &mut extras.face_colors {
        appearance.value.target = bridge_attr_by_face_attr
            .get(&appearance.value.face_attr)
            .map(|bridge_attr| id_face(*bridge_attr))
            .filter(|face| emitted_faces.contains_key(face.as_str()))
            .map(|face| face.as_str().to_owned());
    }
    for (owner, values) in
        attrib::distinct_payloads(std::mem::take(&mut entity_facts.face_payloads))
    {
        if let Some(face) = emitted_faces.get(id_face(owner).as_str()) {
            extras.native_face_identities.push(attrib::NativeIdentity {
                target: (*face).clone(),
                values,
            });
        }
    }
    for (owner, values) in
        attrib::distinct_payloads(std::mem::take(&mut entity_facts.wrapped_face_payloads))
    {
        if let Some(face) = emitted_faces.get(id_face(owner).as_str()) {
            extras.wrapped_face_identities.push(attrib::NativeIdentity {
                target: (*face).clone(),
                values,
            });
        }
    }
    for (owner, values) in attrib::unique_payloads(std::mem::take(&mut entity_facts.face_keys)) {
        if let (Some(face), [key]) = (
            emitted_faces.get(id_face(owner).as_str()),
            values.as_slice(),
        ) {
            extras.face_keys.push(((*face).clone(), *key));
        }
    }
    let mut bound_faces = HashSet::new();
    for atom in std::mem::take(&mut entity_facts.face_atoms) {
        let Some(identity) = atom.identity else {
            continue;
        };
        let Some(face) = emitted_faces.get(id_face(atom.face_attr).as_str()) else {
            continue;
        };
        if bound_faces.insert((atom.face_attr, identity.clone())) {
            extras.face_atoms.push(attrib::FaceAtom {
                face: (*face).clone(),
                identity,
            });
        }
    }
}

pub(crate) fn bind_body_facts(
    bodies: &[cadmpeg_ir::topology::Body],
    extras: &mut HostExtras,
    entity_facts: &mut entity::Facts,
) {
    let body_ids_by_attr = cadmpeg_core::decode::unique_index(bodies.iter().filter_map(|body| {
        let attr = body
            .id
            .as_str()
            .strip_prefix("sldprt:brep:body#")
            .and_then(|value| value.parse::<u32>().ok())?;
        Some((attr, &body.id))
    }));
    for (owner, values) in attrib::unique_payloads(std::mem::take(&mut entity_facts.body_payloads))
    {
        if let Some(Some(id)) = body_ids_by_attr.get(&owner) {
            let target = (*id).clone();
            extras
                .native_body_identities
                .push(attrib::NativeIdentity { target, values });
        }
    }
    for modifier in &mut extras.body_modifiers {
        modifier.target = if let Some(Some(id)) = body_ids_by_attr.get(&modifier.body_attr) {
            let mut target = String::new();
            target.push_str(id.as_str());
            Some(target)
        } else {
            None
        };
    }
}

/// The sequence numbers that the topology records of one stream state, each
/// with the attribute number of its record. Both count within the stream.
#[derive(Debug, Default, Clone)]
pub(crate) struct StreamSequences {
    /// The site qualifiers that the entity ids of the stream end with.
    pub(crate) tail: String,
    pub(crate) faces: Vec<(u32, u32)>,
    pub(crate) edges: Vec<(u32, u32)>,
    pub(crate) vertices: Vec<(u32, u32)>,
}

/// The sequence numbers of the streams whose bodies one [`Brep`] holds.
#[derive(Debug, Default, Clone)]
pub(crate) struct Sequences {
    pub(crate) active: StreamSequences,
    /// Those of the streams that were merged into it.
    pub(crate) merged: Vec<StreamSequences>,
}

impl Sequences {
    pub(crate) fn merge(&mut self, other: Self) {
        self.merged.push(other.active);
        self.merged.extend(other.merged);
    }
}

#[derive(Default)]
pub(crate) struct HostExtras {
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) face_colors: Vec<OwnedFaceColor>,
    pub(crate) face_atoms: Vec<attrib::FaceAtom>,
    pub(crate) native_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    /// The face lists that wrap the list of another face.
    pub(crate) wrapped_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    pub(crate) face_keys: Vec<(FaceId, u32)>,
    pub(crate) native_body_identities: Vec<attrib::NativeIdentity<BodyId>>,
    pub(crate) sequences: StreamSequences,
    pub(crate) body_modifiers: Vec<attrib::BodyModifier>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) approximations: super::approximation::ApproximationCounts,
    pub(crate) stats: Stats,
}

#[derive(Default, Clone)]
pub(crate) struct Brep {
    pub(crate) annotations: Annotations,
    pub(crate) bodies: Vec<Body>,
    pub(crate) regions: Vec<Region>,
    pub(crate) shells: Vec<Shell>,
    pub(crate) faces: Vec<Face>,
    pub(crate) loops: Vec<Loop>,
    pub(crate) coedges: Vec<Coedge>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) points: Vec<Point>,
    pub(crate) surfaces: Vec<Surface>,
    pub(crate) procedural_surfaces: Vec<ProceduralSurface>,
    pub(crate) curves: Vec<Curve>,
    pub(crate) procedural_curves: Vec<ProceduralCurve>,
    pub(crate) pcurves: Vec<Pcurve>,
    pub(crate) tessellations: Vec<cadmpeg_ir::tessellation::Tessellation>,
    pub(crate) attributes: Vec<cadmpeg_ir::attributes::SourceAttribute>,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) face_colors: Vec<OwnedFaceColor>,
    pub(crate) face_atoms: Vec<attrib::FaceAtom>,
    pub(crate) native_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    /// The face lists that wrap the list of another face.
    pub(crate) wrapped_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    pub(crate) face_keys: Vec<(FaceId, u32)>,
    pub(crate) native_body_identities: Vec<attrib::NativeIdentity<BodyId>>,
    pub(crate) body_linear_precisions: Vec<cadmpeg_ir::scalar::PositiveLength>,
    pub(crate) sequences: Sequences,
    pub(crate) body_modifiers: Vec<attrib::BodyModifier>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) stats: Stats,
}

impl Brep {
    pub(crate) fn from_site(
        decode: cadmpeg_parasolid::xt::XtDecode,
        extras: HostExtras,
        body_linear_precision: Option<cadmpeg_ir::scalar::PositiveLength>,
    ) -> Self {
        let cadmpeg_parasolid::xt::XtDecode {
            ir,
            annotations,
            given_up,
            ..
        } = decode;
        let geometry = ir.geometry;
        Self {
            annotations,
            bodies: geometry.bodies,
            regions: geometry.regions,
            shells: geometry.shells,
            faces: geometry.faces,
            loops: geometry.loops,
            coedges: geometry.coedges,
            edges: geometry.edges,
            vertices: geometry.vertices,
            points: geometry.points,
            surfaces: geometry.surfaces,
            procedural_surfaces: geometry.procedural_surfaces,
            curves: geometry.curves,
            procedural_curves: geometry.procedural_curves,
            pcurves: geometry.pcurves,
            tessellations: ir.model.tessellations,
            attributes: ir.model.attributes,
            unknowns: extras.unknowns,
            face_colors: extras.face_colors,
            face_atoms: extras.face_atoms,
            native_face_identities: extras.native_face_identities,
            wrapped_face_identities: extras.wrapped_face_identities,
            face_keys: extras.face_keys,
            native_body_identities: extras.native_body_identities,
            body_linear_precisions: body_linear_precision.into_iter().collect(),
            sequences: Sequences {
                active: extras.sequences,
                merged: Vec::new(),
            },
            body_modifiers: extras.body_modifiers,
            losses: extras.losses,
            given_up,
            stats: extras.stats,
        }
    }

    pub(crate) fn take_losses(&mut self) -> Vec<LossNote> {
        std::mem::take(&mut self.losses)
    }

    pub(crate) fn neutral_entity_count(&self) -> Result<u64, cadmpeg_core::CodecError> {
        let counts = [
            self.bodies.len(),
            self.regions.len(),
            self.shells.len(),
            self.faces.len(),
            self.loops.len(),
            self.coedges.len(),
            self.edges.len(),
            self.vertices.len(),
            self.points.len(),
            self.surfaces.len(),
            self.procedural_surfaces.len(),
            self.curves.len(),
            self.procedural_curves.len(),
            self.pcurves.len(),
        ];
        let total = counts.into_iter().try_fold(0_usize, |total, count| {
            total.checked_add(count).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented(
                    "SLDPRT B-rep entity count exceeds usize".into(),
                )
            })
        })?;
        u64::try_from(total).map_err(|_| {
            cadmpeg_core::CodecError::NotImplemented("SLDPRT B-rep entity count exceeds u64".into())
        })
    }

    pub(crate) fn qualify_ids(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        site: &str,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let tail =
            cadmpeg_ir::ids::IdentityKeyTail::try_new(format!("@{site}")).map_err(|error| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT site qualifier is not identity key text: {error}"
                ))
            })?;

        let map = || IdentityMap::key_tail(&tail);
        let annotations = Mutex::new((Some(&mut self.annotations), Ok(())));
        let qualify_annotations = || {
            let mut slot = annotations.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(annotations) = slot.0.take() {
                slot.1 = annotations
                    .map_ids(|value| Ok(qualified_reference(value, site)))
                    .and_then(|renamed| renamed.map_err(cadmpeg_core::CodecError::from));
            }
        };
        macro_rules! qualify_arenas {
            ($($arena:ident),* $(,)?) => {$(
                self.$arena = rewrite::arena(ctx, std::mem::take(&mut self.$arena), &map)?;
            )*};
        }
        cadmpeg_core::parallelism::join_pool(1, &qualify_annotations, || {
            qualify_arenas!(
                bodies, regions, shells, faces, loops, coedges, edges, vertices, points
            );
            qualify_arenas!(
                surfaces,
                procedural_surfaces,
                curves,
                procedural_curves,
                pcurves
            );
            qualify_arenas!(tessellations, attributes);
            Ok::<_, cadmpeg_core::CodecError>(())
        })?;
        qualify_annotations();
        annotations
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .1?;

        for color in &mut self.face_colors {
            if let Some(target) = &mut color.value.target {
                *target = qualified_reference(target, site);
            }
            color.site_key = Some(site.to_owned());
        }
        for atom in &mut self.face_atoms {
            atom.face = qualified(&atom.face, &tail);
        }
        for identity in self
            .native_face_identities
            .iter_mut()
            .chain(&mut self.wrapped_face_identities)
        {
            identity.target = qualified(&identity.target, &tail);
        }
        for (face, _) in &mut self.face_keys {
            *face = qualified(face, &tail);
        }
        for identity in &mut self.native_body_identities {
            identity.target = qualified(&identity.target, &tail);
        }
        for modifier in &mut self.body_modifiers {
            if let Some(target) = &mut modifier.target {
                *target = qualified_reference(target, site);
            }
        }
        let Sequences { active, merged } = &mut self.sequences;
        for sequences in std::iter::once(active).chain(merged) {
            sequences.tail.push('@');
            sequences.tail.push_str(site);
        }
        for record in &mut self.unknowns {
            let id = qualified(record.id(), &tail);
            record.set_id(id);
            for link in record.links_mut() {
                *link = qualified_reference(link, site);
            }
        }

        for part in &mut self.given_up {
            part.rename_released(ctx, |id| qualified_reference(id, site))?;
        }
        for loss in &mut self.losses {
            cadmpeg_ir::unknown::part::rescope_give_up(loss, |id| {
                Ok(qualified_reference(id, site))
            })?;
        }
        Ok(())
    }
}

pub(crate) fn bind_opaque_geometry(brep: &mut Brep, source: &UnknownId) {
    visit_opaque_records(
        &mut brep.surfaces,
        &mut brep.curves,
        &mut brep.procedural_curves,
        &mut brep.procedural_surfaces,
        |record| {
            if record.is_none() {
                *record = Some(source.clone());
            }
        },
    );
    brep.given_up = std::mem::take(&mut brep.given_up)
        .into_iter()
        .map(|part| part.contained_in(source.clone().into()))
        .collect();
}

pub(crate) fn append_topology_record_losses(
    stats: &crate::brep::site::Stats,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if stats.unresolved_topology_vertices > 0 {
        losses.push(SldprtLossCode::TopologyVertexRecordUnresolved.note(format!(
            "{} referenced VERTEX record(s) lack a uniquely framed record with a verified owner class and IR-supported tolerance.",
            stats.unresolved_topology_vertices,
        )));
    }
    for (count, code, family) in [
        (
            stats.unresolved_topology_points,
            SldprtLossCode::GeometryPointRecordAmbiguous,
            "POINT",
        ),
        (
            stats.unresolved_topology_loops,
            SldprtLossCode::TopologyLoopRecordAmbiguous,
            "LOOP",
        ),
        (
            stats.unresolved_topology_fins,
            SldprtLossCode::TopologyFinRecordAmbiguous,
            "FIN",
        ),
    ] {
        if count > 0 {
            losses.push(code.note(format!(
                "{count} referenced {family} record(s) were withheld because complete records conflict and no current occurrence is selected."
            )));
        }
    }
    if stats.withheld_fin_partners > 0 {
        losses.push(SldprtLossCode::TopologyFinPartnerUnresolved.note(format!(
            "{} edge(s) with no edge record were withheld because an unwalked boundary-dummy canonical FIN lacks reciprocal partner corroboration of both ring-order endpoints or a mutual twin FIN contradicts the ring-order endpoint; no dummy enters a public face loop.",
            stats.withheld_fin_partners,
        )));
    }
}

#[cfg(test)]
mod tests;
