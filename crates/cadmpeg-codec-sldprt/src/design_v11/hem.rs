// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal Hem (`moHem_c`), typed as a `Hem` (§6.6).
//!
//! A fold through a half turn to an inner radius of half the gap is a
//! `FlatOrOpen` hem: `D7` is its length from the outer apex of the fold and
//! `D8` its gap. The edge of a chain of one element is a native pick within
//! the feature that made the faces beside the edge, and the edges of another
//! chain are the picks that the archive walk names. The side is read from the
//! final B-rep. The place of the fold against the edges is not read, so the
//! feature states that it holds operands the document does not state. A hem of
//! another fold stays native.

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
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::report::loss::LossNote;

use super::edge_flange::length_of;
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
        match form(&id, hem, inputs) {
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
                let several = matches!(&hem.edges, Edges::Walked(chain) if chain.len() > 1);
                let missing = match (&edges, &side) {
                    (Some(_), Some(_)) => "place against the edge",
                    (Some(_), None) => "side and place against the edge",
                    (None, _) if several => "one or more edges and place against them",
                    (None, _) => "edge and place against it",
                };
                unstated.push((id, missing));
                let kind = SheetMetalKind::Hem(HemOperation {
                    edges: edges.unwrap_or(OrderedSelection {
                        at: Anchor::Input,
                        picks: Picks::Unread,
                        native: None,
                    }),
                    form,
                    side,
                    position: None,
                    rule: one_rule(&features[..at]),
                });
                typed(&mut features[at], kind);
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
    inputs: &Inputs<'_>,
) -> Result<(&'h Fold, HemForm), &'static str> {
    let fold = hem.fold.as_ref().ok_or("its bend is not read")?;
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
            if same_length(radius / NATIVE_TO_IR, inner_radius / NATIVE_TO_IR) {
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
                [_, producer, stamp, 0, local, rest @ ..]
                    if *producer == face.producer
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
        .filter_map(|identity| Some((&identity.target, cylinder_radius(brep, &identity.target)?)))
        .collect()
}

/// The radius of the cylinder that carries `face`.
fn cylinder_radius(brep: &TopologyRecords<'_>, face: &FaceId) -> Option<f64> {
    let face = brep.faces(face.as_str())?;
    match &brep.surfaces(face.surface.as_str())?.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
            Some(cylinder.radius().get())
        }
        _ => None,
    }
}

/// Whether `face` shares an edge with one of `others`.
fn adjacent(brep: &TopologyRecords<'_>, face: &FaceId, others: &[&FaceId]) -> bool {
    let edges = |id: &FaceId| {
        brep.faces(id.as_str())
            .and_then(|item| item.loops.boundary())
            .into_iter()
            .flat_map(cadmpeg_ir::topology::FaceBoundary::iter)
            .filter_map(|item| brep.loops(item.as_str()))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|item| brep.coedges(item.as_str()))
            .map(|item| item.edge.as_str())
            .collect::<HashSet<_>>()
    };
    let own = edges(face);
    others.iter().any(|other| !own.is_disjoint(&edges(other)))
}

#[cfg(test)]
mod tests;
