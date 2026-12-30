// SPDX-License-Identifier: Apache-2.0
//! Geometric targets selected by typed tolerance placements.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{EdgeId, FaceId, SurfaceId};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::decode::analytic::equations::CylinderEquation;
use crate::feature::pmi_framing::{
    dimension_attachments, prefixes_for_annotation_slots, AttachmentPrefix,
};
use crate::loss::CreoLossCode;

use super::{elements::Element, Tolerance};

const DISPLAY_VALUE_MATCH_TOLERANCE: f64 = 1.0e-9;
pub(super) const SURFACE_ATTACHMENT: u32 = 0x25;
const VISIBLE_SURFACE_PREFIX: &str = "creo:visibgeom:surface#";
const EDGE_ATTACHMENT: u32 = 1;
const DIMENSION_PLACEMENT: u32 = 1;
const SURFACE_PLACEMENT: u32 = 2;

type Owner = (u32, u32);

#[derive(Debug, Clone)]
pub(super) enum ToleranceTarget {
    /// The unique face of the attached surface of a type-2 placement.
    Surface(PmiTarget),
    /// The targets of the dimension that a type-1 placement selects.
    Dimension(DimensionTarget),
    Stacked {
        faces: Vec<PmiTarget>,
        slot: u32,
    },
}

impl ToleranceTarget {
    pub(super) fn faces(&self) -> Vec<PmiTarget> {
        match self {
            Self::Surface(face) => vec![face.clone()],
            Self::Dimension(target) => target.faces.clone(),
            Self::Stacked { faces, .. } => faces.clone(),
        }
    }
}

pub(super) fn tolerance_targets(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    owners: &BTreeMap<Owner, Option<(Element, &str)>>,
    tolerances: &BTreeMap<Owner, Tolerance<'_>>,
    dimension_targets: &BTreeMap<(&str, u32), DimensionTarget>,
    ir: &CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<Owner, ToleranceTarget>, CodecError> {
    let mut targets = BTreeMap::new();
    let index = std::cell::LazyCell::new(|| TargetIndex::new(&ir.geometry));
    for name in ["BasFullData", "FullMData"] {
        let Some(section) = super::section(scan, name) else {
            continue;
        };
        let matching = || {
            owners.iter().filter_map(|(owner, element)| {
                let (element, section_name) = element.as_ref()?;
                (*section_name == name).then_some((*owner, element.annotation?))
            })
        };
        let count = matching().count();
        let mut slots = ctx.alloc_filled(count, 0_u32, "Creo tolerance annotation slots")?;
        for (slot, (_, annotation)) in slots.iter_mut().zip(matching()) {
            *slot = annotation;
        }
        let Some(prefixes) = prefixes_for_annotation_slots(ctx, section, &slots)? else {
            continue;
        };
        let mut stacked = BTreeMap::new();
        for ((owner, _), prefix) in matching().zip(prefixes) {
            let Some(prefix) = prefix else { continue };
            let Some(tolerance) = tolerances.get(&owner) else {
                continue;
            };
            let (Some(stored), Some(displayed)) = (
                tolerance.magnitude,
                super::text_magnitude(prefix.value_string),
            ) else {
                continue;
            };
            if (stored - displayed).abs() > DISPLAY_VALUE_MATCH_TOLERANCE {
                continue;
            }
            let Some(placement) = prefix.placement else {
                continue;
            };
            let target = match (placement.placement_type, placement.attachment) {
                (DIMENSION_PLACEMENT, _)
                | (
                    5,
                    Some(AttachmentPrefix::Inline {
                        reference_type: 5,
                        id: _,
                    }),
                ) => dimension_targets
                    .get(&(name, placement.id))
                    .cloned()
                    .map(ToleranceTarget::Dimension),
                (
                    SURFACE_PLACEMENT,
                    Some(AttachmentPrefix::Inline {
                        reference_type: SURFACE_ATTACHMENT,
                        id,
                    }),
                ) if placement.id == id => {
                    let (owner, owner_type) = owner;
                    let (face, note) = attached_face(&index, id, || {
                        format!("Geometric tolerance {owner_type}:{owner}")
                    });
                    losses.extend(note);
                    face.map(ToleranceTarget::Surface)
                }
                (4, _) => {
                    stacked.insert(owner, placement.id);
                    None
                }
                _ => None,
            };
            if let Some(target) = target {
                targets.insert(owner, target);
            }
        }
        let mut owner_by_slot = BTreeMap::new();
        for (owner, slot) in matching() {
            owner_by_slot
                .entry(slot)
                .and_modify(|held| *held = None)
                .or_insert(Some(owner));
        }
        resolve_stacked(&owner_by_slot, &stacked, &mut targets);
    }
    Ok(targets)
}

fn resolve_stacked(
    owners: &BTreeMap<u32, Option<Owner>>,
    stacked: &BTreeMap<Owner, u32>,
    targets: &mut BTreeMap<Owner, ToleranceTarget>,
) {
    for _ in 0..stacked.len() {
        let mut added = false;
        for (owner, slot) in stacked {
            if targets.contains_key(owner) {
                continue;
            }
            if let Some(target) = owners
                .get(slot)
                .copied()
                .flatten()
                .and_then(|above| targets.get(&above))
                .cloned()
            {
                targets.insert(
                    *owner,
                    ToleranceTarget::Stacked {
                        faces: target.faces(),
                        slot: *slot,
                    },
                );
                added = true;
            }
        }
        if !added {
            break;
        }
    }
}

pub(super) fn attached_face(
    index: &TargetIndex<'_>,
    id: u32,
    link: impl FnOnce() -> String,
) -> (Option<PmiTarget>, Option<LossNote>) {
    let sole = |faces: Vec<FaceId>| {
        let [face] = <[FaceId; 1]>::try_from(faces).ok()?;
        Some(PmiTarget::Face { face })
    };
    match surface_faces(index, id) {
        SurfaceFaces::Faces(faces) => (sole(faces), None),
        SurfaceFaces::Ambiguous(faces) => {
            let face = sole(faces);
            let outcome = if face.is_some() {
                "its target uses the unique VisibGeom face by assumption"
            } else {
                "its target was withheld"
            };
            let note = ambiguous_link_note(&link(), id, outcome);
            (face, Some(note))
        }
        SurfaceFaces::Unresolved => (None, None),
    }
}

pub(super) fn dimension_targets<'a>(
    scan: &ContainerScan<'_>,
    element_tables: &[(&'a str, Vec<Option<Element>>)],
    ir: &CadIr,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<(&'a str, u32), DimensionTarget> {
    let mut targets = BTreeMap::new();
    let index = std::cell::LazyCell::new(|| TargetIndex::new(&ir.geometry));
    for (name, elements) in element_tables {
        let Some(section) = super::section(scan, name) else {
            continue;
        };
        let Some(spans) = crate::feature::dimensions::element_spans(section.window()) else {
            continue;
        };
        for element in elements.iter().flatten() {
            let (Some(8), Some(slot)) = (element.annotation_type, element.annotation) else {
                continue;
            };
            let Some(span) = usize::try_from(slot)
                .ok()
                .and_then(|i| spans.binary_search_by_key(&i, |span| span.slot).ok())
                .and_then(|i| spans.get(i))
            else {
                continue;
            };
            let Some(attachments) =
                dimension_attachments(section, *span, (element.owner, element.owner_type))
            else {
                continue;
            };
            let (target, notes) = resolve_dimension(
                &attachments,
                &index,
                &format!("Dimension {}:{}", element.owner_type, element.owner),
            );
            losses.extend(notes);
            if let Some(target) = target {
                targets.insert((*name, slot), target);
            }
        }
    }
    targets
}

#[derive(Debug, Clone)]
pub(super) struct DimensionTarget {
    pub(super) faces: Vec<PmiTarget>,
    pub(super) from_edges: bool,
    pub(super) inferred_surface_faces: bool,
}

fn resolve_dimension(
    attachments: &[(u32, u32)],
    index: &TargetIndex<'_>,
    link: &str,
) -> (Option<DimensionTarget>, Vec<LossNote>) {
    match attachments {
        [(SURFACE_ATTACHMENT, single)] => resolve_surface_dimension(&[*single], index, link),
        [(SURFACE_ATTACHMENT, first), (SURFACE_ATTACHMENT, second)] => {
            let ids: &[u32] = if first == second {
                std::slice::from_ref(first)
            } else {
                &[*first, *second]
            };
            resolve_surface_dimension(ids, index, link)
        }
        [(SURFACE_ATTACHMENT, surf), (EDGE_ATTACHMENT, edge)] => {
            resolve_surface_and_edge_dimension(*surf, *edge, true, index, link)
        }
        [(EDGE_ATTACHMENT, edge), (SURFACE_ATTACHMENT, surf)] => {
            resolve_surface_and_edge_dimension(*surf, *edge, false, index, link)
        }
        _ => (resolve_edge_dimension(attachments, index), Vec::new()),
    }
}

fn resolve_surface_dimension(
    ids: &[u32],
    index: &TargetIndex<'_>,
    link: &str,
) -> (Option<DimensionTarget>, Vec<LossNote>) {
    let mut faces = Vec::new();
    let mut seen = BTreeSet::new();
    let mut notes = Vec::new();
    let mut resolved = true;
    for id in ids {
        match surface_faces(index, *id) {
            SurfaceFaces::Faces(found) => {
                for face in found {
                    if seen.insert(face.clone()) {
                        faces.push(face);
                    }
                }
            }
            SurfaceFaces::Ambiguous(_) => {
                notes.push(ambiguous_link_note(link, *id, "its target was withheld"));
                resolved = false;
            }
            SurfaceFaces::Unresolved => resolved = false,
        }
    }
    let target = resolved.then(|| DimensionTarget {
        faces: faces
            .into_iter()
            .map(|face| PmiTarget::Face { face })
            .collect(),
        from_edges: false,
        inferred_surface_faces: true,
    });
    (target, notes)
}

fn resolve_surface_and_edge_dimension(
    surface_id: u32,
    edge_id: u32,
    surface_first: bool,
    index: &TargetIndex<'_>,
    link: &str,
) -> (Option<DimensionTarget>, Vec<LossNote>) {
    let Some(edge) = index.known_edge(edge_id) else {
        return (None, Vec::new());
    };
    let (surface_target, notes) =
        resolve_surface_dimension(std::slice::from_ref(&surface_id), index, link);
    let Some(mut target) = surface_target else {
        return (None, notes);
    };
    if target.faces.is_empty() {
        return (None, notes);
    }
    let edge_target = PmiTarget::Edge { edge };
    if surface_first {
        target.faces.push(edge_target);
    } else {
        target.faces.insert(0, edge_target);
    }
    (Some(target), notes)
}

fn resolve_edge_dimension(
    attachments: &[(u32, u32)],
    index: &TargetIndex<'_>,
) -> Option<DimensionTarget> {
    match attachments {
        [(EDGE_ATTACHMENT, first), (EDGE_ATTACHMENT, second)] => {
            if first == second {
                let edge = index.known_edge(*first)?;
                return Some(DimensionTarget {
                    faces: vec![PmiTarget::Edge { edge }],
                    from_edges: false,
                    inferred_surface_faces: false,
                });
            }
            let first_faces = edge_faces(index, *first);
            let second_faces = edge_faces(index, *second);
            if let (Some(first_set), Some(second_set)) = (first_faces, second_faces) {
                if first_set.intersection(&second_set).next().is_some() {
                    let mut faces = Vec::new();
                    for (own, other) in [(&first_set, &second_set), (&second_set, &first_set)] {
                        let mut unshared = own.difference(other);
                        let (Some(face), None) = (unshared.next(), unshared.next()) else {
                            return None;
                        };
                        faces.push(PmiTarget::Face { face: face.clone() });
                    }
                    return Some(DimensionTarget {
                        faces,
                        from_edges: true,
                        inferred_surface_faces: false,
                    });
                }
            }
            let first_edge = index.known_edge(*first)?;
            let second_edge = index.known_edge(*second)?;
            Some(DimensionTarget {
                faces: vec![
                    PmiTarget::Edge { edge: first_edge },
                    PmiTarget::Edge { edge: second_edge },
                ],
                from_edges: false,
                inferred_surface_faces: false,
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SurfaceFaces {
    Faces(Vec<FaceId>),
    Ambiguous(Vec<FaceId>),
    Unresolved,
}

fn surface_faces(index: &TargetIndex<'_>, id: u32) -> SurfaceFaces {
    let (Ok(visible), Ok(datum)) = (
        crate::identity::compose_checked::<SurfaceId>(&crate::identity::VISIBGEOM_SURFACE, id),
        crate::identity::compose_checked::<SurfaceId>(&crate::identity::ACTDATUM_SURFACE, id),
    ) else {
        return SurfaceFaces::Unresolved;
    };
    if let Some(found) = index.faces.get(&visible) {
        let faces = found.iter().map(|id| (*id).clone()).collect();
        return if index.cylinders.contains_key(&datum) {
            SurfaceFaces::Ambiguous(faces)
        } else {
            SurfaceFaces::Faces(faces)
        };
    }
    let Some(Some(datum_cylinder)) = index.cylinders.get(&datum) else {
        return SurfaceFaces::Unresolved;
    };
    let datum = CylinderEquation::from(*datum_cylinder);
    let faces: Vec<_> = index
        .visible_cylinders
        .iter()
        .filter(|(_, carrier)| datum.is_same(&CylinderEquation::from(*carrier)))
        .map(|(face, _)| (*face).clone())
        .collect();
    if faces.is_empty() {
        SurfaceFaces::Unresolved
    } else {
        SurfaceFaces::Faces(faces)
    }
}

fn ambiguous_link_note(link: &str, id: u32, outcome: &str) -> LossNote {
    CreoLossCode::PmiTargetNamespaceAmbiguous.note(format!(
        "{link} surface link {id} names a VisibGeom surface with faces and an ActDatums surface; {outcome}."
    ))
}

pub(super) struct TargetIndex<'a> {
    geometry: &'a Topology,
    faces: BTreeMap<&'a SurfaceId, Vec<&'a FaceId>>,
    cylinders: BTreeMap<&'a SurfaceId, Option<&'a CylinderSurface>>,
    visible_cylinders: Vec<(&'a FaceId, &'a CylinderSurface)>,
    edges: OnceCell<BTreeMap<&'a EdgeId, BTreeSet<FaceId>>>,
    known_edges: OnceCell<BTreeSet<&'a EdgeId>>,
}
impl<'a> TargetIndex<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut cylinders = BTreeMap::new();
        for surface in &geometry.surfaces {
            cylinders
                .entry(&surface.id)
                .or_insert(match &surface.geometry {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                        Some(cylinder)
                    }
                    _ => None,
                });
        }
        let mut faces = BTreeMap::<_, Vec<_>>::new();
        let mut visible_cylinders = Vec::new();
        for face in &geometry.faces {
            faces.entry(&face.surface).or_default().push(&face.id);
            if face.surface.as_str().starts_with(VISIBLE_SURFACE_PREFIX) {
                if let Some(Some(carrier)) = cylinders.get(&face.surface) {
                    visible_cylinders.push((&face.id, *carrier));
                }
            }
        }
        Self {
            geometry,
            faces,
            cylinders,
            visible_cylinders,
            edges: OnceCell::new(),
            known_edges: OnceCell::new(),
        }
    }

    fn known_edge(&self, id: u32) -> Option<EdgeId> {
        let edge = crate::identity::compose_checked::<EdgeId>(&crate::identity::VISIBGEOM_EDGE, id)
            .ok()?;
        let known = self
            .known_edges
            .get_or_init(|| self.geometry.edges.iter().map(|edge| &edge.id).collect());
        known.contains(&edge).then_some(edge)
    }
}

fn edge_faces(index: &TargetIndex<'_>, id: u32) -> Option<BTreeSet<FaceId>> {
    let edge =
        crate::identity::compose_checked::<EdgeId>(&crate::identity::VISIBGEOM_EDGE, id).ok()?;
    let edges = index.edges.get_or_init(|| {
        let mut loops = BTreeMap::<_, Vec<_>>::new();
        for item in &index.geometry.loops {
            loops.entry(&item.id).or_default().push(&item.face);
        }
        let mut edges = BTreeMap::<_, BTreeSet<_>>::new();
        for coedge in &index.geometry.coedges {
            if let Some(faces) = loops.get(&coedge.owner_loop) {
                edges
                    .entry(&coedge.edge)
                    .or_default()
                    .extend(faces.iter().copied().cloned());
            }
        }
        edges
    });
    edges.get(&edge).cloned()
}

pub(super) fn dimension_targets_by_slot(
    targets: &BTreeMap<(&str, u32), DimensionTarget>,
) -> BTreeMap<u32, Vec<PmiTarget>> {
    let mut by_slot = BTreeMap::<u32, Option<Vec<PmiTarget>>>::new();
    for ((_, slot), target) in targets {
        by_slot
            .entry(*slot)
            .and_modify(|stored| {
                if stored.as_ref() != Some(&target.faces) {
                    *stored = None;
                }
            })
            .or_insert_with(|| Some(target.faces.clone()));
    }
    by_slot
        .into_iter()
        .filter_map(|(slot, faces)| Some((slot, faces?)))
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
