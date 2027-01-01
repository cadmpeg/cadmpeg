// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal Hem (`moHem_c`), typed as a `Hem` (§6.6).
//!
//! A fold through a half turn to an inner radius of half the gap is a
//! `FlatOrOpen` hem: `D7` is its length from the outer apex of the fold and
//! `D8` its gap. The edge of a chain of one element is a native pick within
//! the feature that made the faces beside the edge, and the edges of another
//! chain are the picks that the archive walk names. The side is read from the
//! final B-rep. A hem whose own dimensions are a radius `D1` and an angle `D4`
//! alone is a `Rolled` hem where the inner cylinder of its bend ends at a plane
//! through its axis; a tear-drop hem goes on from there in a tangent face. The
//! place of the fold against one edge is read on the end of a base flange of an
//! open profile. A feature that lacks its edges, its side or its place states
//! that it holds operands the document does not state. A hem of another fold
//! stays native.

mod place;

use std::collections::{BTreeMap, HashSet};
use std::f64::consts::PI;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{
    Hem as HemOperation, HemForm, HemLengthBasis, HemSide, SheetMetalKind,
};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{
    Anchor, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

pub(super) use self::place::Sketches;
use super::edge_flange::{angle_of, length_of};
use super::names::Names;
use super::parameters::Entries;
use super::sheet_metal::{native_position, note, one_rule, position, typed};
use super::sketch::selection;
use super::tree::Timeline;
use crate::brep::attrib::NativeIdentity;
use crate::carchive::reader::WalkedEntity;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;
use crate::resolved_features::hems::{Edge, Edges, Fold, Hem, MadeFace, FACES_BESIDE};
use crate::resolved_features::template_dimensions::same_length;
use crate::sole::{sole, unanimous};
use crate::stored::NATIVE_TO_IR;

/// The hem's parameter that states its length.
const LENGTH_NAME: &str = "D7";
/// The hem's parameter that states its gap.
const GAP_NAME: &str = "D8";
/// The rolled hem's parameter that states its inner radius.
const RADIUS_NAME: &str = "D1";
/// The rolled hem's parameter that states its angle.
const ANGLE_NAME: &str = "D4";
/// The greatest distance, in millimetres, of a plane through the axis of a bend from that axis.
const EPS_END: f64 = 1.0e-6;
const EPS_PARALLEL: f64 = 1.0e-9;
/// The greatest difference, in radians, of a stored half turn from π.
const HALF_TURN_TOLERANCE: f64 = 1.0e-9;

/// What the projection reads besides the timeline.
pub(super) struct Inputs<'a> {
    pub(super) hems: &'a [Hem],
    /// The picks of the edges of each hem whose walked chain names all of them.
    pub(super) edges: &'a BTreeMap<FeatureId, Vec<Picked>>,
    pub(super) names: &'a Names<'a>,
    pub(super) histories: &'a [FeatureHistory],
    pub(super) parameters: &'a [DesignParameter],
    pub(super) entries: &'a Entries<'a>,
    /// The stored lists of the faces of the final B-rep.
    pub(super) identities: &'a [NativeIdentity<FaceId>],
    pub(super) sketches: Sketches<'a>,
}

/// The length and gap parameters of `hems`. Both are lengths.
pub(super) fn lengths(
    hems: &[Hem],
    timeline: &Timeline,
    entries: &Entries<'_>,
) -> Vec<ParameterId> {
    hems.iter()
        .filter_map(|hem| timeline.features_by_record.get(hem.feature.as_str()))
        .flat_map(|hem| [LENGTH_NAME, GAP_NAME].map(|name| entries.owned(hem, name).cloned()))
        .flatten()
        .collect()
}

/// Type each native hem of `features` whose fold, length and gap state a flat
/// or an open hem.
pub(super) fn project(
    features: &mut [Feature],
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
) -> Vec<LossNote> {
    let mut native = Vec::new();
    let mut unstated = Vec::new();
    for hem in inputs.hems {
        let Some(at) = native_position(features, &hem.feature) else {
            continue;
        };
        let id = features[at].id.clone();
        match form(&id, hem, brep, inputs) {
            Ok((fold, form)) => {
                let edges = match &hem.edges {
                    Edges::Unread => None,
                    Edges::One(edge) => edge_pick(&features[..at], edge, inputs.histories),
                    Edges::Walked(_) => inputs
                        .edges
                        .get(&id)
                        .and_then(|picks| selection(picks.clone()).ok()),
                };
                let side = hem_side(brep, inputs, fold, &hem.edges);
                let place = match &hem.edges {
                    Edges::One(edge) => place::place(features, brep, inputs, fold, edge),
                    Edges::Unread | Edges::Walked(_) => None,
                };
                let several = matches!(&hem.edges, Edges::Walked(chain) if chain.len() > 1);
                let missing = match (&edges, &side, &place) {
                    (Some(_), Some(_), Some(_)) => None,
                    (Some(_), Some(_), None) => Some("place against the edge"),
                    (Some(_), None, Some(_)) => Some("side"),
                    (Some(_), None, None) => Some("side and place against the edge"),
                    (None, _, _) if several => Some("one or more edges and place against them"),
                    (None, _, _) => Some("edge and place against it"),
                };
                unstated.extend(missing.map(|missing| (id, missing)));
                let kind = SheetMetalKind::Hem(HemOperation {
                    edges: edges.unwrap_or(OrderedSelection {
                        at: Anchor::Input,
                        picks: Picks::Unread,
                        native: None,
                    }),
                    form,
                    side,
                    position: place,
                    rule: one_rule(&features[..at]),
                });
                typed(&mut features[at], kind);
                if missing.is_none() {
                    features[at].unstated = None;
                }
            }
            Err(why) => native.push((id, why)),
        }
    }
    let code = SldprtLossCode::DesignSheetHemUnread;
    [
        note(code, "hems stay native", &native),
        note(code, "hems do not state all their operands", &unstated),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The fold and the form of `hem`, the feature `id`.
fn form<'h>(
    id: &FeatureId,
    hem: &'h Hem,
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
) -> Result<(&'h Fold, HemForm), &'static str> {
    let fold = hem.fold.as_ref().ok_or("its bend is not read")?;
    if let Some(form) = rolled(id, fold, brep, inputs) {
        return Ok((fold, form));
    }
    let stated = |name: &str| {
        let parameter = inputs.entries.owned(id, name)?;
        let value = length_of(inputs.parameters, parameter).filter(|value| *value > 0.0)?;
        Some((parameter.clone(), value))
    };
    let (length, _) = stated(LENGTH_NAME).ok_or("its length is not a stored positive length")?;
    let (gap, gap_value) = stated(GAP_NAME).ok_or("its gap is not a stored positive length")?;
    if (fold.angle - PI).abs() > HALF_TURN_TOLERANCE {
        return Err("its bend is no half turn");
    }
    if !same_length(2.0 * fold.radius, gap_value / NATIVE_TO_IR) {
        return Err("the radius of its bend is not half its gap");
    }
    Ok((
        fold,
        HemForm::FlatOrOpen {
            length: Some(Dimension::Parameter(length)),
            length_basis: Some(HemLengthBasis::OuterApex),
            gap: Some(Dimension::Parameter(gap)),
        },
    ))
}

/// The rolled form of the hem `id`, which `fold` folds. `None` where the hem states a length or a
/// gap, its own radius and angle are not those of its bend, or the body does not show a free end.
fn rolled(
    id: &FeatureId,
    fold: &Fold,
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
) -> Option<HemForm> {
    let owned = |name: &str| inputs.entries.owned(id, name);
    if owned(LENGTH_NAME).is_some() || owned(GAP_NAME).is_some() {
        return None;
    }
    let (radius, angle) = (owned(RADIUS_NAME)?, owned(ANGLE_NAME)?);
    let radius_value = length_of(inputs.parameters, radius)?;
    let angle_value = angle_of(inputs.parameters, angle)?;
    if !same_length(fold.radius, radius_value / NATIVE_TO_IR)
        || (fold.angle - angle_value).abs() > HALF_TURN_TOLERANCE
    {
        return None;
    }
    let mut ends = cylinders(brep, inputs.identities, fold.source)
        .into_iter()
        .filter(|(_, radius)| is_inner(*radius, fold))
        .map(|(face, _)| free_end(brep, face))
        .peekable();
    ends.peek()?;
    ends.all(|free| free == Some(true))
        .then(|| HemForm::Rolled {
            radius: Some(Dimension::Parameter(radius.clone())),
            angle: Some(Dimension::Parameter(angle.clone())),
        })
}

/// The pick of `edge` within the last of the features `before` the hem that
/// made one of the two faces beside it.
fn edge_pick(
    before: &[Feature],
    edge: &Edge,
    histories: &[FeatureHistory],
) -> Option<OrderedSelection> {
    let maker = |face: &MadeFace| {
        let record = sole(
            histories
                .iter()
                .flat_map(|history| &history.features)
                .filter(|record| record.source_value() == Some(face.producer)),
        )?;
        position(before, &record.id)
    };
    let [first, second] = &edge.faces;
    let maker = maker(first)?.max(maker(second)?);
    let mut picked = Picked::new(PickTarget::Native {
        within: Some(NativeOwner::Feature(before[maker].id.clone())),
    });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(edge.path.clone())?),
    });
    selection(vec![picked]).ok()
}

/// The side of the hem, which is the same at each of its `edges`.
fn hem_side(
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
    fold: &Fold,
    edges: &Edges,
) -> Option<HemSide> {
    let side = |beside: &[&FaceId]| side(brep, inputs.identities, fold, beside);
    match edges {
        Edges::Unread => None,
        Edges::One(edge) => {
            let faces = edge.faces.iter();
            let beside = faces.filter_map(|face| face_of(inputs.identities, *face));
            side(&beside.collect::<Vec<_>>())
        }
        Edges::Walked(chain) => {
            let sides = chain
                .iter()
                .map(|edge| side(&faces_beside(inputs.names, edge.as_ref()?)));
            unanimous(sides).flatten()
        }
    }
}

/// The faces of the final B-rep beside the walked edge `edge`.
fn faces_beside<'n>(names: &Names<'n>, edge: &WalkedEntity) -> Vec<&'n FaceId> {
    let WalkedEntity::Edge(lists) = edge else {
        return Vec::new();
    };
    let lists = lists.iter().take(FACES_BESIDE);
    lists
        .filter_map(|list| sole(names.faces_of(list).collect::<HashSet<_>>()))
        .collect()
}

/// The side of the hem at an edge with the faces `beside` it: the face that
/// shares an edge with the inner cylinder of the hem's bend is the one the hem
/// folds over, and the face that shares one with the outer cylinder is the
/// other.
fn side(
    brep: &TopologyRecords<'_>,
    identities: &[NativeIdentity<FaceId>],
    fold: &Fold,
    beside: &[&FaceId],
) -> Option<HemSide> {
    let mut inner = false;
    let mut outer = false;
    let inner_radius = fold.radius * NATIVE_TO_IR;
    for (face, radius) in cylinders(brep, identities, fold.source) {
        if adjacent(brep, face, beside) {
            if is_inner(radius, fold) {
                inner = true;
            } else if radius > inner_radius {
                outer = true;
            }
        }
    }
    match (inner, outer) {
        (true, false) => Some(HemSide::SelectedEdgeFace),
        (false, true) => Some(HemSide::OppositeFace),
        _ => None,
    }
}

/// The one face whose stored list is that of `face`.
fn face_of(identities: &[NativeIdentity<FaceId>], face: MadeFace) -> Option<&FaceId> {
    let targets = identities
        .iter()
        .filter(|identity| {
            matches!(identity.values.as_slice(),
                [code, producer, stamp, 0, local, rest @ ..]
                    if face.code.is_none_or(|known| *code == known)
                        && *producer == face.producer
                        && *stamp == face.stamp
                        && *local == face.local
                        && rest.iter().all(|value| *value == 0))
        })
        .map(|identity| &identity.target)
        .collect::<HashSet<_>>();
    sole(targets)
}

/// The cylindrical faces that the feature `source` made, with their radii in
/// millimetres.
fn cylinders<'a>(
    brep: &TopologyRecords<'_>,
    identities: &'a [NativeIdentity<FaceId>],
    source: u32,
) -> Vec<(&'a FaceId, f64)> {
    identities
        .iter()
        .filter(|identity| identity.values.get(1) == Some(&source))
        .filter_map(|identity| {
            let cylinder = cylinder(brep, &identity.target)?;
            Some((&identity.target, cylinder.radius().get()))
        })
        .collect()
}

/// The cylinder that carries `face`.
fn cylinder<'a>(brep: &TopologyRecords<'a>, face: &FaceId) -> Option<&'a CylinderSurface> {
    let face = brep.faces(face.as_str())?;
    match &brep.surfaces(face.surface.as_str())?.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => Some(cylinder),
        _ => None,
    }
}

/// Whether `radius`, in millimetres, is the inner radius of `fold`.
fn is_inner(radius: f64, fold: &Fold) -> bool {
    same_length(radius / NATIVE_TO_IR, fold.radius)
}

/// Whether the cylinder `face` meets one plane that touches it and otherwise ends at planes through
/// its axis. A plane across the axis bounds its width and does not count.
fn free_end(brep: &TopologyRecords<'_>, face: &FaceId) -> Option<bool> {
    let cylinder = cylinder(brep, face)?;
    let axis = *cylinder.frame().axis().as_raw();
    let own = edges(brep, face);
    let offsets = planes_beside(brep, &own).into_iter().filter_map(|plane| {
        let normal = *plane.frame().axis().as_raw();
        let to_axis = Point3::vector_from(cylinder.origin().get(), plane.origin().get());
        (normal.dot(axis).abs() <= EPS_PARALLEL).then(|| normal.dot(to_axis).abs())
    });
    let (through, others) = offsets.partition::<Vec<_>, _>(|off| *off <= EPS_END);
    let touching = matches!(others[..], [off] if (off - cylinder.radius().get()).abs() <= EPS_END);
    Some(touching && !through.is_empty())
}

/// The planes of the faces that hold one of `edges`.
fn planes_beside<'a>(brep: &TopologyRecords<'a>, edges: &HashSet<&str>) -> Vec<&'a PlaneSurface> {
    (brep.geometry().coedges.iter())
        .filter(|item| edges.contains(item.edge.as_str()))
        .filter_map(|item| brep.coedge_surface(item))
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
            _ => None,
        })
        .collect()
}

/// The edges around `id`.
fn edges<'a>(brep: &TopologyRecords<'a>, id: &FaceId) -> HashSet<&'a str> {
    brep.faces(id.as_str())
        .and_then(|item| item.loops.boundary())
        .into_iter()
        .flat_map(cadmpeg_ir::topology::FaceBoundary::iter)
        .filter_map(|item| brep.loops(item.as_str()))
        .flat_map(cadmpeg_ir::topology::Loop::coedges)
        .filter_map(|item| brep.coedges(item.as_str()))
        .map(|item| item.edge.as_str())
        .collect()
}

/// Whether `face` shares an edge with one of `others`.
fn adjacent(brep: &TopologyRecords<'_>, face: &FaceId, others: &[&FaceId]) -> bool {
    let own = edges(brep, face);
    others
        .iter()
        .any(|other| !own.is_disjoint(&edges(brep, other)))
}

#[cfg(test)]
mod tests;
