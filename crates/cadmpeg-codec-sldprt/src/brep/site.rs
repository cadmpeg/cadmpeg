// SPDX-License-Identifier: Apache-2.0
//! One decoded SLDPRT Parasolid site: the shared driver's result, the host
//! facts bound to its faces and bodies, and the site qualification that
//! merges alternate configuration sites into one document.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::unknown::UnknownRecord;

use super::{attrib, entity};

/// The opaque record slot of a surface carrier, solved or cached.
pub(crate) fn surface_opaque_record(
    geometry: &mut SurfaceGeometry,
) -> Option<&mut Option<cadmpeg_ir::ids::UnknownId>> {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record })
        | SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Unknown { record }),
            ..
        } => Some(record),
        _ => None,
    }
}

/// The opaque record slot of a curve carrier, solved or cached.
pub(crate) fn curve_opaque_record(
    geometry: &mut CurveGeometry,
) -> Option<&mut Option<cadmpeg_ir::ids::UnknownId>> {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record })
        | CurveGeometry::Procedural {
            cache: Some(SolvedCurveGeometry::Unknown { record }),
            ..
        } => Some(record),
        _ => None,
    }
}

/// A resolved face color retains the stream that admitted its source row.
///
/// Alternate configuration sites are merged into one B-rep, so the selected
/// site cannot serve as a provenance owner for every color row.
#[derive(Debug, Clone)]
pub(crate) struct OwnedFaceColor {
    pub(crate) value: entity::FaceColor,
    pub(crate) source_stream: cadmpeg_ir::StreamName,
    /// Site qualifier applied when this color came from an unselected site.
    /// A color attribute is only site-local, so an unbound color still needs
    /// this qualifier after alternate sites are merged.
    pub(crate) site_key: Option<String>,
}

/// Transfer limitations found while transferring one site.
#[derive(Default, Clone)]
pub(crate) struct Stats {
    /// Framed top-level model entity records across the selected stream site.
    pub(crate) source_entity_records: usize,
    /// Face-color bindings withheld because current records conflict.
    pub(crate) unresolved_face_colors: usize,
    /// Referenced POINT identities withheld because complete records conflict.
    pub(crate) unresolved_topology_points: usize,
    /// Referenced LOOP identities withheld because complete records conflict.
    pub(crate) unresolved_topology_loops: usize,
    pub(crate) unresolved_topology_fins: usize,
    pub(crate) unresolved_topology_vertices: usize,
    /// Canonical edges withheld when a partner FIN contradicts the ring order
    /// or an unwalked boundary-dummy canonical lacks partner corroboration.
    pub(crate) withheld_fin_partners: usize,
    /// Vertexless ring edges withheld by the strict admission gate.
    pub(crate) withheld_ring_edges: usize,
    /// Rings withheld because a FIN forward link is not reciprocal.
    pub(crate) withheld_fin_links: usize,
    /// Faces withheld with their surface because no loop of the face decodes.
    pub(crate) withheld_faces: usize,
    /// Faces withheld with their surface because a vertex loop of the face
    /// names no resolved vertex.
    pub(crate) withheld_vertex_loop_faces: usize,
    /// Faces withheld with their surface because a loop of the face holds an
    /// ambiguous FIN.
    pub(crate) withheld_ambiguous_fin_faces: usize,
    /// Canonical faces that no explicit body record claims.
    pub(crate) unclaimed_faces: usize,
    /// Faces on a support surface this codec does not type; emitted with an
    /// unknown-geometry carrier.
    pub(crate) unknown_surface_faces: usize,
    /// Hidden procedural support surfaces whose carrier geometry remains opaque.
    pub(crate) unknown_procedural_supports: usize,
    /// Edges whose support curve is an untyped carrier (emitted with no curve).
    pub(crate) unknown_curve_edges: usize,
    /// Tolerant edges emitted with no curve, because their fin geometry is not read.
    pub(crate) tolerant_edges_without_curve: usize,
    /// Pcurves withheld because geometric inverse selection was ambiguous.
    pub(crate) ambiguous_pcurve_parameters: usize,
    /// Edges left without a range because their curve's records disagree on
    /// orientation.
    pub(crate) marker_conflict_edges: usize,
    /// NURBS edge carriers whose vertex range is off their bound surface.
    pub(crate) off_surface_nurbs_pcurves: usize,
    /// Coedges whose derived pcurve stopped at `SURFACE_SOLVER_LOCAL_WORK`.
    pub(crate) surface_solver_capped: crate::loss::NamedCount,
    /// No explicit body record was available, so one body hierarchy was derived.
    pub(crate) synthetic_body_grouping: bool,
    /// Where the derived bodies take their kind.
    pub(crate) derived_kind: DerivedKind,
}

/// Where the bodies of the derived hierarchies take their kind, over one
/// graph or over merged graphs.
#[derive(Default, Clone, Copy)]
pub(crate) struct DerivedKind {
    /// BODY records that do not link up with the faces agree on one kind,
    /// which the derived body takes.
    pub(crate) agreed: bool,
    /// BODY records that do not link up with the faces state more than one
    /// kind, so the derived body is classified from its faces.
    pub(crate) disagree: bool,
    /// No BODY record names a region, so the derived body is classified from
    /// its faces.
    pub(crate) absent: bool,
}

/// Append the site qualifier to one typed identity's key.
///
/// The admitted tail preserves the key grammar.
fn qualified<T>(id: &T, site: &cadmpeg_ir::ids::IdentityKeyTail) -> T
where
    T: AsRef<cadmpeg_ir::ids::Identity> + From<cadmpeg_ir::ids::Identity>,
{
    T::from(id.as_ref().clone().with_key_tail(site))
}

fn qualified_ids<'a, T>(
    ids: impl IntoIterator<Item = &'a T>,
    site: &cadmpeg_ir::ids::IdentityKeyTail,
) -> Vec<T>
where
    T: AsRef<cadmpeg_ir::ids::Identity> + From<cadmpeg_ir::ids::Identity> + 'a,
{
    ids.into_iter().map(|id| qualified(id, site)).collect()
}

fn qualified_pcurve_uses(
    uses: &[cadmpeg_ir::topology::PcurveUse],
    site: &cadmpeg_ir::ids::IdentityKeyTail,
) -> Vec<cadmpeg_ir::topology::PcurveUse> {
    uses.iter()
        .map(|use_| cadmpeg_ir::topology::PcurveUse {
            pcurve: qualified(&use_.pcurve, site),
            isoparametric: use_.isoparametric,
            parameter_range: use_.parameter_range,
        })
        .collect()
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
    target.body_payloads.append(&mut source.body_payloads);
    target.face_keys.append(&mut source.face_keys);
    target.body_modifiers.append(&mut source.body_modifiers);
    target.entity_count += source.entity_count;
    target.unresolved_face_colors += source.unresolved_face_colors;
}

pub(crate) fn admit_brep_entity(ctx: &DecodeContext<'_>) -> Result<(), cadmpeg_core::CodecError> {
    ctx.charge_entities(1, "admit SLDPRT B-rep entity")?;
    Ok(())
}

pub(crate) fn unique_body_modifiers(
    modifiers: Vec<attrib::BodyModifier>,
) -> Vec<attrib::BodyModifier> {
    let mut by_attr = HashMap::<u32, Option<attrib::BodyModifier>>::new();
    for modifier in modifiers {
        match by_attr.entry(modifier.body_attr) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(modifier));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if entry.get().as_ref().is_some_and(|previous| {
                    previous.feature_source_id != modifier.feature_source_id
                }) {
                    *entry.get_mut() = None;
                }
            }
        }
    }
    let mut out = Vec::new();
    for modifier in by_attr.into_values().flatten() {
        out.push(modifier);
    }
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

    let mut unresolved = 0;
    let mut selected = Vec::new();
    for mut candidates in by_face.into_values() {
        let first = &candidates[0];
        if candidates.iter().all(|candidate| {
            candidate.color_attr == first.color_attr && candidate.color == first.color
        }) {
            selected.push(candidates.swap_remove(0));
        } else {
            unresolved += 1;
        }
    }

    let mut by_color = HashMap::<u32, Vec<entity::FaceColor>>::new();
    for color in selected {
        by_color.entry(color.color_attr).or_default().push(color);
    }
    let mut out = Vec::new();
    for candidates in by_color.into_values() {
        let first = &candidates[0];
        if candidates
            .iter()
            .all(|candidate| candidate.color == first.color)
        {
            out.extend(candidates);
        } else {
            unresolved += candidates.len();
        }
    }
    out.sort_by_key(|color| (color.face_attr, color.offset));
    (out, unresolved)
}

/// Bind the host face facts (colours, native identities, keys, atoms) onto the
/// emitted faces.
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
    for (owner, values) in attrib::unique_payloads(std::mem::take(&mut entity_facts.face_payloads))
    {
        if let Some(face) = emitted_faces.get(id_face(owner).as_str()) {
            let identities = if attrib::is_merged_face(&values) {
                &mut extras.native_merged_face_identities
            } else {
                &mut extras.native_face_identities
            };
            identities.push(attrib::NativeIdentity {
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
        if bound_faces.insert(atom.face_attr) {
            extras.face_atoms.push(attrib::FaceAtom {
                face: (*face).clone(),
                identity,
            });
        }
    }
}

/// Bind the host body facts (native identities, modifiers) onto the emitted
/// bodies.
pub(crate) fn bind_body_facts(
    bodies: &[cadmpeg_ir::topology::Body],
    extras: &mut HostExtras,
    entity_facts: &mut entity::Facts,
) {
    let mut body_ids_by_attr = HashMap::<u32, Option<&str>>::new();
    for body in bodies {
        let Some(attr) = body
            .id
            .as_str()
            .strip_prefix("sldprt:brep:body#")
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        match body_ids_by_attr.entry(attr) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(body.id.as_str()));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                *entry.get_mut() = None;
            }
        }
    }
    for (owner, values) in attrib::unique_payloads(std::mem::take(&mut entity_facts.body_payloads))
    {
        if let Some(Some(id)) = body_ids_by_attr.get(&owner) {
            let Some(body) = bodies.iter().find(|body| body.id.as_str() == *id) else {
                continue;
            };
            let target = body.id.clone();
            extras
                .native_body_identities
                .push(attrib::NativeIdentity { target, values });
        }
    }
    for modifier in &mut extras.body_modifiers {
        modifier.target = if let Some(Some(id)) = body_ids_by_attr.get(&modifier.body_attr) {
            let mut target = String::new();
            target.push_str(id);
            Some(target)
        } else {
            None
        };
    }
}

/// The host facts one decoded site reports beside the driver's IR.
#[derive(Default)]
pub(crate) struct HostExtras {
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) face_colors: Vec<OwnedFaceColor>,
    pub(crate) face_atoms: Vec<attrib::FaceAtom>,
    pub(crate) native_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    /// The faces that carry the lists of several merged faces.
    pub(crate) native_merged_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    pub(crate) face_keys: Vec<(FaceId, u32)>,
    pub(crate) native_body_identities: Vec<attrib::NativeIdentity<BodyId>>,
    pub(crate) face_bridge_sequences: Vec<(u32, u32)>,
    pub(crate) edge_use_sequences: Vec<(u32, u32)>,
    pub(crate) vertex_use_sequences: Vec<(u32, u32)>,
    pub(crate) body_modifiers: Vec<attrib::BodyModifier>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) approximations: super::approximation::ApproximationCounts,
    pub(crate) stats: Stats,
}

/// The B-rep of one or more decoded sites: the topology and carriers the
/// shared driver emits, and the `SolidWorks` facts bound to them.
#[derive(Default, Clone)]
pub(crate) struct Brep {
    /// Source locations for decoded entities.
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
    /// Shaded meshes emitted by the Parasolid XT driver (such as decoded MESH
    /// BREP bodies).
    pub(crate) tessellations: Vec<cadmpeg_ir::tessellation::Tessellation>,
    /// Attributes and groups the driver transfers from the streams.
    pub(crate) attributes: Vec<cadmpeg_ir::attributes::SourceAttribute>,
    /// Records whose carrier kind this codec does not type, retained as
    /// opaque payloads.
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) face_colors: Vec<OwnedFaceColor>,
    pub(crate) face_atoms: Vec<attrib::FaceAtom>,
    pub(crate) native_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    /// The faces that carry the lists of several merged faces.
    pub(crate) native_merged_face_identities: Vec<attrib::NativeIdentity<FaceId>>,
    pub(crate) face_keys: Vec<(FaceId, u32)>,
    pub(crate) native_body_identities: Vec<attrib::NativeIdentity<BodyId>>,
    /// The linear precision of each decoded site whose bodies state one: the
    /// largest that its admitted bodies state.
    pub(crate) body_linear_precisions: Vec<cadmpeg_ir::scalar::PositiveLength>,
    /// Source-local sequence-to-attribute links carried by face bridge
    /// records. The decode boundary retains this map only for the active
    /// source because SWIFT identifiers resolve in that source namespace.
    pub(crate) face_bridge_sequences: Vec<(u32, u32)>,
    /// Source-local sequence-to-attribute links carried by edge-use records.
    pub(crate) edge_use_sequences: Vec<(u32, u32)>,
    /// Source-local sequence-to-attribute links carried by vertex-use records.
    pub(crate) vertex_use_sequences: Vec<(u32, u32)>,
    pub(crate) body_modifiers: Vec<attrib::BodyModifier>,
    pub(crate) losses: Vec<LossNote>,
    /// The stream parts the decode gave up.
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) stats: Stats,
}

impl Brep {
    /// The B-rep of one site from the driver's result and the host facts.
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
            native_merged_face_identities: extras.native_merged_face_identities,
            face_keys: extras.face_keys,
            native_body_identities: extras.native_body_identities,
            body_linear_precisions: body_linear_precision.into_iter().collect(),
            face_bridge_sequences: extras.face_bridge_sequences,
            edge_use_sequences: extras.edge_use_sequences,
            vertex_use_sequences: extras.vertex_use_sequences,
            body_modifiers: extras.body_modifiers,
            losses: extras.losses,
            given_up,
            stats: extras.stats,
        }
    }

    /// The losses of the decode.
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

    /// Qualify every document-arena identity and internal reference by one
    /// site key.
    pub(crate) fn qualify_ids(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        site: &str,
    ) -> Result<(), cadmpeg_core::CodecError> {
        enum QualifyTask<'a> {
            Faces(&'a mut [Face]),
            Loops(&'a mut [Loop]),
            Coedges(&'a mut [Coedge]),
            Edges(&'a mut [Edge]),
            Vertices(&'a mut [Vertex]),
            Points(&'a mut [Point]),
            Surfaces(&'a mut [Surface]),
            ProceduralSurfaces(&'a mut [ProceduralSurface]),
            Curves(&'a mut [Curve]),
            ProceduralCurves(&'a mut [ProceduralCurve]),
            Pcurves(&'a mut [Pcurve]),
            Attributes(&'a mut [cadmpeg_ir::attributes::SourceAttribute]),
            Annotations(&'a mut Annotations),
        }

        // The site qualifier is admitted once, here, as a key tail. Appending
        // an admitted tail to an admitted key cannot leave the grammar, so no
        // identity below is rebuilt from text.
        let tail =
            cadmpeg_ir::ids::IdentityKeyTail::try_new(format!("@{site}")).map_err(|error| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT site qualifier is not identity key text: {error}"
                ))
            })?;

        let qualify_face_chunk = |faces: &mut [Face]| {
            for face in faces {
                face.id = qualified(&face.id, &tail);
                face.shell = qualified(&face.shell, &tail);
                face.surface = qualified(&face.surface, &tail);
                face.loops = match &face.loops {
                    cadmpeg_ir::topology::FaceLoops::Unspecified { loops } => {
                        cadmpeg_ir::topology::FaceLoops::unspecified(qualified_ids(loops, &tail))
                    }
                    cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } => {
                        cadmpeg_ir::topology::FaceLoops::classified(
                            qualified(outer, &tail),
                            qualified_ids(inner, &tail),
                        )
                    }
                    cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops } => {
                        cadmpeg_ir::topology::FaceLoops::PartialUnspecified {
                            loops: qualified_ids(loops, &tail),
                        }
                    }
                    cadmpeg_ir::topology::FaceLoops::PartialClassified { outer, inner } => {
                        cadmpeg_ir::topology::FaceLoops::PartialClassified {
                            outer: outer.as_ref().map(|outer| qualified(outer, &tail)),
                            inner: qualified_ids(inner, &tail),
                        }
                    }
                };
            }
        };
        let qualify_loop_chunk = |loops: &mut [Loop]| -> Result<(), cadmpeg_core::CodecError> {
            for loop_ in loops {
                loop_.id = qualified(&loop_.id, &tail);
                loop_.face = qualified(&loop_.face, &tail);
                match &mut loop_.boundary {
                    cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, pcurves } => {
                        *vertex = qualified(vertex, &tail);
                        for pcurve in pcurves {
                            pcurve.pcurve = qualified(&pcurve.pcurve, &tail);
                        }
                    }
                    cadmpeg_ir::topology::LoopBoundary::Ring(ring) => {
                        let coedges = qualified_ids(ring.coedges(), &tail);
                        let mut vertex_uses = Vec::with_capacity(ring.vertex_uses().len());
                        for vertex_use in ring.vertex_uses() {
                            vertex_uses.push(cadmpeg_ir::topology::AnchoredVertexUse {
                                vertex: qualified(&vertex_use.vertex, &tail),
                                after: qualified(&vertex_use.after, &tail),
                                pcurves: qualified_pcurve_uses(&vertex_use.pcurves, &tail),
                            });
                        }
                        *ring = cadmpeg_ir::topology::LoopRing::new(coedges, vertex_uses).map_err(
                            |error| {
                                cadmpeg_core::CodecError::malformed(format_args!(
                                    "qualified loop ring is invalid: {error}"
                                ))
                            },
                        )?;
                    }
                }
            }
            Ok(())
        };
        let qualify_coedge_chunk = |coedges: &mut [Coedge]| {
            for coedge in coedges {
                coedge.id = qualified(&coedge.id, &tail);
                coedge.owner_loop = qualified(&coedge.owner_loop, &tail);
                coedge.edge = qualified(&coedge.edge, &tail);
                coedge.radial_next = qualified(&coedge.radial_next, &tail);
                for use_ in &mut coedge.pcurves {
                    use_.pcurve = qualified(&use_.pcurve, &tail);
                }
            }
        };
        let qualify_edge_chunk = |edges: &mut [Edge]| {
            for edge in edges {
                edge.id = qualified(&edge.id, &tail);
                if let Some(curve) = edge.curve() {
                    let curve = qualified(curve, &tail);
                    edge.map_curve(|_| curve);
                }
                if let Some(ends) = &mut edge.ends {
                    ends.start = qualified(&ends.start, &tail);
                    ends.end = qualified(&ends.end, &tail);
                }
            }
        };
        let qualify_vertex_chunk = |vertices: &mut [Vertex]| {
            for vertex in vertices {
                vertex.id = qualified(&vertex.id, &tail);
                vertex.point = qualified(&vertex.point, &tail);
            }
        };
        let qualify_point_chunk = |points: &mut [Point]| {
            for point in points {
                point.id = qualified(&point.id, &tail);
            }
        };
        let qualify_surface_chunk = |surfaces: &mut [Surface]| {
            for surface in surfaces {
                surface.id = qualified(&surface.id, &tail);
                if let SurfaceGeometry::Procedural { construction, .. } = &mut surface.geometry {
                    *construction = qualified(construction, &tail);
                }
                if let Some(Some(record)) = surface_opaque_record(&mut surface.geometry) {
                    *record = qualified(record, &tail);
                }
            }
        };
        let qualify_proc_surface_chunk =
            |surfaces: &mut [ProceduralSurface]| -> Result<(), cadmpeg_core::CodecError> {
                for procedural in surfaces {
                    procedural.id = qualified(&procedural.id, &tail);
                    procedural.edit_definition(|definition| {
                        match definition {
                            ProceduralSurfaceDefinition::Blend(definition_payload) => {
                                let [first, second] =
                                    definition_payload.supports().each_ref().map(|support| {
                                        support.as_ref().map(|support| {
                                            cadmpeg_ir::geometry::blends::BlendSupport {
                                                surface: qualified(&support.surface, &tail),
                                                reversed: support.reversed,
                                            }
                                        })
                                    });
                                let spine = definition_payload
                                    .spine()
                                    .as_ref()
                                    .map(|spine| qualified(spine, &tail));
                                definition_payload.set_supports([first, second]);
                                definition_payload.set_spine(spine);
                            }
                            ProceduralSurfaceDefinition::Offset(definition_payload) => {
                                definition_payload
                                    .set_support(qualified(definition_payload.support(), &tail));
                            }
                            ProceduralSurfaceDefinition::LinearSweep(definition_payload) => {
                                definition_payload
                                    .set_directrix(qualified(definition_payload.directrix(), &tail));
                            }
                            ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => {
                                *definition_payload = cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::from_parts(
                                    qualified(definition_payload.directrix(), &tail),
                                    definition_payload.axis_origin(),
                                    definition_payload.axis_direction(),
                                );
                            }
                            _ => {}
                        }
                        Ok::<_, cadmpeg_core::CodecError>(())
                    })?;
                }
                Ok(())
            };
        let qualify_curve_chunk = |curves: &mut [Curve]| {
            for curve in curves {
                curve.id = qualified(&curve.id, &tail);
                if let CurveGeometry::Procedural { construction, .. } = &mut curve.geometry {
                    *construction = qualified(construction, &tail);
                }
                if let Some(Some(record)) = curve_opaque_record(&mut curve.geometry) {
                    *record = qualified(record, &tail);
                }
            }
        };
        let qualify_proc_curve_chunk =
            |curves: &mut [ProceduralCurve]| -> Result<(), cadmpeg_core::CodecError> {
                for procedural in curves {
                    procedural.id = qualified(&procedural.id, &tail);
                    procedural.edit_definition(|definition| {
                        if let ProceduralCurveDefinition::TolerantIntersection {
                            construction, ..
                        } = definition
                        {
                            let [first, second] = construction.supports();
                            *construction = cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction::from_parts(
                                [qualified(first, &tail), qualified(second, &tail)],
                                *construction.endpoints(),
                                construction.tolerance(),
                            )
                            .map_err(cadmpeg_core::CodecError::malformed)?;
                        }
                        let context = match definition {
                            ProceduralCurveDefinition::SurfaceCurve {
                                family: SurfaceCurveFamily::Parametric { context, .. },
                                ..
                            }
                            | ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
                            _ => None,
                        };
                        if let Some(context) = context {
                            for side in 0..context.sides().len() {
                                if let Some(surface) = &context.sides()[side].surface {
                                    let surface = qualified(surface, &tail);
                                    context.set_surface(side, Some(surface));
                                }
                            }
                        }
                        Ok::<_, cadmpeg_core::CodecError>(())
                    })?;
                }
                Ok(())
            };
        let qualify_pcurve_chunk = |pcurves: &mut [Pcurve]| {
            for pcurve in pcurves {
                pcurve.id = qualified(&pcurve.id, &tail);
            }
        };
        let qualify_attr_chunk = |attributes: &mut [cadmpeg_ir::attributes::SourceAttribute]| {
            use cadmpeg_ir::attributes::AttributeTarget;
            for attribute in attributes {
                attribute.id = qualified(&attribute.id, &tail);
                attribute.target.entity = match &attribute.target.entity {
                    AttributeTarget::Document => AttributeTarget::Document,
                    AttributeTarget::Body(id) => AttributeTarget::Body(qualified(id, &tail)),
                    AttributeTarget::Face(id) => AttributeTarget::Face(qualified(id, &tail)),
                    AttributeTarget::Shell(id) => AttributeTarget::Shell(qualified(id, &tail)),
                    AttributeTarget::Loop(id) => AttributeTarget::Loop(qualified(id, &tail)),
                    AttributeTarget::Coedge(id) => AttributeTarget::Coedge(qualified(id, &tail)),
                    AttributeTarget::Edge(id) => AttributeTarget::Edge(qualified(id, &tail)),
                    AttributeTarget::Vertex(id) => AttributeTarget::Vertex(qualified(id, &tail)),
                    AttributeTarget::Region(id) => AttributeTarget::Region(qualified(id, &tail)),
                    AttributeTarget::Surface(id) => AttributeTarget::Surface(qualified(id, &tail)),
                    AttributeTarget::Curve(id) => AttributeTarget::Curve(qualified(id, &tail)),
                    AttributeTarget::Point(id) => AttributeTarget::Point(qualified(id, &tail)),
                    other => other.clone(),
                };
            }
        };

        for body in &mut self.bodies {
            body.id = qualified(&body.id, &tail);
        }
        for region in &mut self.regions {
            region.id = qualified(&region.id, &tail);
            region.body = qualified(&region.body, &tail);
            for id in region.stated_shells_mut() {
                *id = qualified(id, &tail);
            }
        }
        for shell in &mut self.shells {
            let id = qualified(&shell.id, &tail);
            let region = qualified(&shell.region, &tail);
            let wire_edges = qualified_ids(shell.wire_edges(), &tail);
            let free_vertices = qualified_ids(shell.free_vertices(), &tail);
            *shell = Shell {
                unstated: shell.unstated,
                ..Shell::with_members(id, region, wire_edges, free_vertices)
            };
        }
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
            .chain(&mut self.native_merged_face_identities)
        {
            identity.target = qualified(&identity.target, &tail);
        }
        for (face, _) in &mut self.face_keys {
            *face = qualified(face, &tail);
        }
        for identity in &mut self.native_body_identities {
            identity.target = qualified(&identity.target, &tail);
        }
        let existing_tessellations = std::mem::take(&mut self.tessellations);
        for mut mesh in existing_tessellations {
            mesh.id = qualified(&mesh.id, &tail);
            match &mut mesh.of {
                cadmpeg_ir::tessellation::Meshed::Body { body, faces } => {
                    *body = qualified(body, &tail);
                    for face in faces {
                        *face = qualified(face, &tail);
                    }
                }
                cadmpeg_ir::tessellation::Meshed::Definition { definition, .. }
                | cadmpeg_ir::tessellation::Meshed::Display { definition } => {
                    *definition = qualified(definition, &tail);
                }
                cadmpeg_ir::tessellation::Meshed::Presentation { presentation } => {
                    *presentation = qualified(presentation, &tail);
                }
                cadmpeg_ir::tessellation::Meshed::Unresolved => {}
            }
            if !mesh.triangle_groups().is_empty() {
                let mut groups = mesh.triangle_groups().to_vec();
                for group in &mut groups {
                    if let Some(face) = &mut group.face {
                        *face = qualified(face, &tail);
                    }
                }
                mesh = mesh
                    .with_triangle_groups(groups)
                    .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))?;
            }
            self.tessellations.push(mesh);
        }
        for modifier in &mut self.body_modifiers {
            if let Some(target) = &mut modifier.target {
                *target = qualified_reference(target, site);
            }
        }
        for record in &mut self.unknowns {
            let id = qualified(record.id(), &tail);
            record.set_id(id);
            for link in record.links_mut() {
                *link = qualified_reference(link, site);
            }
        }

        let workers = cadmpeg_core::parallelism();
        let bulk_items = self.faces.len()
            + self.loops.len()
            + self.coedges.len()
            + self.edges.len()
            + self.vertices.len()
            + self.points.len()
            + self.surfaces.len()
            + self.procedural_surfaces.len()
            + self.curves.len()
            + self.procedural_curves.len()
            + self.pcurves.len()
            + self.attributes.len();

        if workers > 1 && bulk_items >= 2048 {
            const CHUNK: usize = 1024;
            let mut tasks: Vec<QualifyTask<'_>> = Vec::new();
            tasks.push(QualifyTask::Annotations(&mut self.annotations));
            for chunk in self.loops.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Loops(chunk));
            }
            for chunk in self.coedges.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Coedges(chunk));
            }
            for chunk in self.edges.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Edges(chunk));
            }
            for chunk in self.faces.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Faces(chunk));
            }
            for chunk in self.vertices.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Vertices(chunk));
            }
            for chunk in self.points.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Points(chunk));
            }
            for chunk in self.surfaces.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Surfaces(chunk));
            }
            for chunk in self.procedural_surfaces.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::ProceduralSurfaces(chunk));
            }
            for chunk in self.curves.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Curves(chunk));
            }
            for chunk in self.procedural_curves.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::ProceduralCurves(chunk));
            }
            for chunk in self.pcurves.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Pcurves(chunk));
            }
            for chunk in self.attributes.chunks_mut(CHUNK) {
                tasks.push(QualifyTask::Attributes(chunk));
            }
            let queue = std::sync::Mutex::new(tasks);
            let first_error: std::sync::Mutex<Option<cadmpeg_core::CodecError>> =
                std::sync::Mutex::new(None);
            let run_tasks = || loop {
                if first_error
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_some()
                {
                    return;
                }
                let next = queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pop();
                let Some(task) = next else {
                    return;
                };
                let res: Result<(), cadmpeg_core::CodecError> = match task {
                    QualifyTask::Faces(slice) => {
                        qualify_face_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Loops(slice) => qualify_loop_chunk(slice),
                    QualifyTask::Coedges(slice) => {
                        qualify_coedge_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Edges(slice) => {
                        qualify_edge_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Vertices(slice) => {
                        qualify_vertex_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Points(slice) => {
                        qualify_point_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Surfaces(slice) => {
                        qualify_surface_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::ProceduralSurfaces(slice) => qualify_proc_surface_chunk(slice),
                    QualifyTask::Curves(slice) => {
                        qualify_curve_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::ProceduralCurves(slice) => qualify_proc_curve_chunk(slice),
                    QualifyTask::Pcurves(slice) => {
                        qualify_pcurve_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Attributes(slice) => {
                        qualify_attr_chunk(slice);
                        Ok(())
                    }
                    QualifyTask::Annotations(annotations) => annotations
                        .map_ids(|value| Ok(qualified_reference(value, site)))
                        .and_then(|res| res.map_err(cadmpeg_core::CodecError::from)),
                };
                if let Err(err) = res {
                    let mut guard = first_error
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if guard.is_none() {
                        *guard = Some(err);
                    }
                    return;
                }
            };
            cadmpeg_core::parallelism::join_pool(workers - 1, &run_tasks, run_tasks);
            if let Some(err) = first_error
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                return Err(err);
            }
        } else {
            qualify_face_chunk(&mut self.faces);
            qualify_loop_chunk(&mut self.loops)?;
            qualify_coedge_chunk(&mut self.coedges);
            qualify_edge_chunk(&mut self.edges);
            qualify_vertex_chunk(&mut self.vertices);
            qualify_point_chunk(&mut self.points);
            qualify_surface_chunk(&mut self.surfaces);
            qualify_proc_surface_chunk(&mut self.procedural_surfaces)?;
            qualify_curve_chunk(&mut self.curves);
            qualify_proc_curve_chunk(&mut self.procedural_curves)?;
            qualify_pcurve_chunk(&mut self.pcurves);
            qualify_attr_chunk(&mut self.attributes);
            self.annotations
                .map_ids(|value| Ok(qualified_reference(value, site)))?
                .map_err(cadmpeg_core::CodecError::from)?;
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

#[cfg(test)]
mod tests;
