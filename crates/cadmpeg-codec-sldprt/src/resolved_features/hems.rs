// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal Hem (`moHem_c`) as its object stream states it: the bend
//! that folds it, the radius and the angle of that fold, and the edges it
//! folds at (`docs/formats/sldprt.md` §2, sheet metal).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::decode::View;

use super::component_paths::is_profile_feature_object;
use super::hops::simple_class_code;
use super::is_class_token;
use super::lane_objects::{from_object, DECLARATION_PREFIX};
use super::profiles::ExactProfiles;
use super::selections::{
    compact_component_reference_list, component_vector_at, component_vector_markers,
};
use super::terminations::compact_surface_selection_value;
use crate::carchive::reader::WalkedEntity;
use crate::carchive::references::Named;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sheet_classes::{BEND_CLASS, HEM_CLASS, HEM_EDGE_CLASS};
use crate::sole::sole;
use crate::word::CLASS_TAG_BIT;

/// The code of `moThinClosingSurfIdRep_c`, the face that closes the end of a
/// sheet of an open profile.
pub(crate) const CLOSING_FACE: u32 = 47;
const CHAIN_CLASS: &str = "moHemEdgeChain_c";
/// The bend's scalar that holds its inner radius.
const RADIUS_NAME: &str = "D1";
/// The bend's scalar that holds its angle.
const ANGLE_NAME: &str = "D4";
/// The bytes of a class token and of the count of a chain.
const TOKEN_BYTES: usize = 2;
const COUNT_BYTES: usize = 2;
/// The faces beside an edge.
pub(crate) const FACES_BESIDE: usize = 2;
/// The bytes of a producer identifier and of a time stamp in a type signature.
const PRODUCER_AT: usize = 4;
const STAMP_AT: usize = 8;

/// A face by the feature that made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MadeFace {
    /// The code of its class in a stored list, where the class is known.
    pub(crate) code: Option<u32>,
    /// The object identifier of the feature that made the face.
    pub(crate) producer: u32,
    /// The time stamp of that feature.
    pub(crate) stamp: u32,
    /// The identifier of the face within the feature.
    pub(crate) local: u32,
}

/// The one edge that a hem folds at, by its compact reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edge {
    /// The two faces beside the edge.
    pub(crate) faces: [MadeFace; FACES_BESIDE],
    /// The text of the whole stored reference.
    pub(crate) path: String,
}

/// The edges that a hem folds at.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum Edges {
    #[default]
    Unread,
    /// The edge of a chain of one element.
    One(Edge),
    /// What each element of the chain names, in stream order.
    Walked(Named),
}

impl Edges {
    /// The edges that the walk read, where it read each of them.
    pub(crate) fn walked(&self) -> Option<Vec<&WalkedEntity>> {
        match self {
            Self::Unread | Self::One(_) => None,
            Self::Walked(edges) => edges.iter().map(Option::as_ref).collect(),
        }
    }
}

/// The bend that folds a hem.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fold {
    /// The history record of the bend.
    pub(crate) bend: String,
    /// The object identifier of the bend.
    pub(crate) source: u32,
    /// The inner radius in metres.
    pub(crate) radius: f64,
    /// The angle in radians.
    pub(crate) angle: f64,
}

/// What the object stream states of one hem.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hem {
    /// The history record of the hem.
    pub(crate) feature: String,
    pub(crate) fold: Option<Fold>,
    pub(crate) edges: Edges,
}

/// The hems of `histories`, with what the lanes of `lanes` that hold the
/// object state alike.
pub(crate) fn read(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
) -> Vec<Hem> {
    let mut hems = Vec::new();
    for history in histories {
        let by_source = history.features_by_source();
        for feature in history
            .features
            .iter()
            .filter(|feature| feature.input_class.as_deref() == Some(HEM_CLASS))
        {
            let mut stated: Option<(Option<Fold>, Edges)> = None;
            for lane in lanes {
                let Some((start, after)) = feature
                    .source_value()
                    .and_then(|source| from_object(lane, source))
                else {
                    continue;
                };
                let children = after
                    .iter()
                    .take_while(|&&(_, id)| {
                        by_source
                            .get(&id)
                            .copied()
                            .flatten()
                            .is_some_and(is_profile_feature_object)
                    })
                    .count();
                let bend = after.get(children).and_then(|&(_, id)| {
                    let bend = by_source.get(&id).copied().flatten()?;
                    Some((id, bend))
                });
                let end = children
                    .checked_add(1)
                    .and_then(|next| after.get(next))
                    .map_or(lane.native_payload.len(), |&(offset, _)| offset);
                let fold = bend.and_then(|(source, bend)| fold(lane, source, bend));
                let edges = edges(lane, start..end, exact);
                match &mut stated {
                    None => stated = Some((fold, edges)),
                    Some(first) => {
                        if first.0 != fold {
                            first.0 = None;
                        }
                        if first.1 != edges {
                            first.1 = Edges::Unread;
                        }
                    }
                }
            }
            let (fold, edges) = stated.unwrap_or_default();
            hems.push(Hem {
                feature: feature.id.clone(),
                fold,
                edges,
            });
        }
    }
    hems
}

/// The fold that `bend`, the object `source`, states. A record of a class
/// other than a bend's states none.
fn fold(lane: &FeatureInputLane, source: u32, bend: &Feature) -> Option<Fold> {
    if bend
        .input_class
        .as_deref()
        .is_some_and(|class| class != BEND_CLASS)
    {
        return None;
    }
    Some(Fold {
        bend: bend.id.clone(),
        source,
        radius: first_scalar(lane, bend, RADIUS_NAME)?,
        angle: first_scalar(lane, bend, ANGLE_NAME)?,
    })
}

/// The value of the first scalar named `name`, in stream order, that `lane`
/// holds for `bend`. The bend stands inside the hem, before the hem's own
/// dimensions, so later scalars of that name are the hem's.
fn first_scalar(lane: &FeatureInputLane, bend: &Feature, name: &str) -> Option<f64> {
    let named = lane
        .names
        .iter()
        .filter(|entry| entry.value == name)
        .map(|entry| entry.id.as_str())
        .collect::<HashSet<_>>();
    let first = lane
        .scalars
        .iter()
        .filter(|scalar| scalar.feature_ref.as_deref() == Some(bend.id.as_str()))
        .filter(|scalar| named.contains(scalar.name.as_str()))
        .min_by_key(|scalar| scalar.offset)?;
    Some(first.value?.get())
}

/// The edges of the one edge chain in `window`.
fn edges(lane: &FeatureInputLane, window: Range<usize>, exact: &ExactProfiles) -> Edges {
    let walked = match exact.hem_chains(&lane.id, &window) {
        [] => None,
        [(_, chain)] if !chain.is_empty() => Some(chain),
        _ => return Edges::Unread,
    };
    let one = walked
        .is_none_or(|chain| chain.len() == 1)
        .then(|| edge(lane, window, exact.known_tags(&lane.id)))
        .flatten();
    match (one, walked) {
        (Some(edge), _) => Edges::One(edge),
        (None, Some(chain)) => Edges::Walked(chain.clone()),
        (None, None) => Edges::Unread,
    }
}

/// Where the body of an object of the class `class` starts, whose class stands at `at`: its
/// declaration, which starts at one of `declared`, or a class token that `tags` resolves to it.
fn class_body(
    lane: &FeatureInputLane,
    at: usize,
    class: &str,
    declared: &[usize],
    tags: Option<&HashMap<u16, String>>,
) -> Option<usize> {
    if declared.contains(&at) {
        return at.checked_add(DECLARATION_PREFIX)?.checked_add(class.len());
    }
    let token = View::u16_le_at(&lane.native_payload, at).filter(|token| is_class_token(*token))?;
    (tags?.get(&(token & !CLASS_TAG_BIT))? == class).then_some(())?;
    at.checked_add(TOKEN_BYTES)
}

/// Where the body of the one element of the one edge chain in `window` starts.
fn element(
    lane: &FeatureInputLane,
    window: Range<usize>,
    tags: Option<&HashMap<u16, String>>,
) -> Option<usize> {
    let declarations = |class: &str| {
        (lane
            .classes
            .iter()
            .filter(|declared| declared.name == class))
        .filter_map(|declared| usize::try_from(declared.offset).ok())
        .collect::<Vec<_>>()
    };
    let (chains, elements) = (declarations(CHAIN_CLASS), declarations(HEM_EDGE_CLASS));
    let (count, element) = sole(window.filter_map(|at| {
        let count_at = class_body(lane, at, CHAIN_CLASS, &chains, tags)?;
        let count = View::u16_le_at(&lane.native_payload, count_at)?;
        let element = count_at.checked_add(COUNT_BYTES)?;
        Some((
            count,
            class_body(lane, element, HEM_EDGE_CLASS, &elements, tags)?,
        ))
    }))?;
    (count == 1).then_some(element)
}

/// The edge that the one element of the edge chain in `window` names.
fn edge(
    lane: &FeatureInputLane,
    window: Range<usize>,
    tags: Option<&HashMap<u16, String>>,
) -> Option<Edge> {
    let payload = &lane.native_payload;
    let element = element(lane, window.clone(), tags)?;
    let marker = component_vector_markers(payload, element..window.end).next()?;
    let references = compact_component_reference_list(payload, marker, false)?;
    let (count, _) = component_vector_at(payload, marker)?;
    if references.len() != count {
        return None;
    }
    let hops = references
        .iter()
        .map(|reference| match reference.as_slice() {
            [hop] => Some(hop.clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let face = |index: usize| {
        let hop = hops.get(index)?;
        let signature = hop.type_signature.as_ref();
        let class = hop
            .instance
            .filter(|token| is_class_token(*token))
            .and_then(|token| tags?.get(&(token & !CLASS_TAG_BIT)));
        Some(MadeFace {
            code: class.and_then(|class| simple_class_code(class)),
            producer: View::u32_le_at(signature, PRODUCER_AT)?,
            stamp: View::u32_le_at(signature, STAMP_AT)?,
            local: hop.local_id?,
        })
    };
    Some(Edge {
        faces: [face(0)?, face(1)?],
        path: compact_surface_selection_value(&hops),
    })
}

#[cfg(test)]
mod tests;
