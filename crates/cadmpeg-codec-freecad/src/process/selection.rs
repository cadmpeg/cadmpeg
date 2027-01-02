// SPDX-License-Identifier: Apache-2.0
//! The geometry an operation picks.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::selection::{
    Anchor, NativeOwner, OrderedSelection, PickTarget, Picked, Selection, SetSelection,
};
use cadmpeg_ir::process::operation::GeometrySource;
use cadmpeg_ir::process::{ProcessConstruction, WorkpieceSelection};
use cadmpeg_ir::scalar::FinitePoint3;

use super::source::Graph;
use super::stock::Workpieces;
use crate::facts::native_pick;
use crate::native::ObjectRecord;

pub(super) fn object_pick(graph: &Graph<'_>, object: &ObjectRecord) -> Option<Picked> {
    Some(match graph.design(object) {
        Some(NativeOwner::Feature(id)) => Picked::new(PickTarget::FeatureResult(id.clone())),
        Some(NativeOwner::Container(id)) => Picked::new(PickTarget::ContainerResult(id.clone())),
        _ => native_pick(None, object.name().as_str())?,
    })
}

pub(super) fn entry(
    graph: &Graph<'_>,
    workpieces: &Workpieces<'_>,
    object: &ObjectRecord,
    sub: &str,
) -> Option<(Option<u32>, Picked)> {
    let place = workpieces.place(object);
    let picked = match (NonBlankString::new(sub), place) {
        (None, Some(place)) => place.pick.clone(),
        (None, None) => object_pick(graph, object)?,
        (Some(sub), place) => {
            let within = match place {
                Some(place) => place.source.clone(),
                None => graph.design(object).cloned(),
            };
            match graph.frame_part(within.as_ref(), sub.as_str()) {
                Some(part) => Picked::new(part),
                None => native_pick(within, sub.as_str())?,
            }
        }
    };
    Some((place.map(|place| place.index), picked))
}

pub(super) fn source(entries: Vec<(Option<u32>, Picked)>) -> Option<GeometrySource> {
    let mut grouped: Vec<(Option<u32>, Vec<Picked>)> = Vec::new();
    for (workpiece, pick) in entries {
        match grouped.iter_mut().find(|(known, _)| *known == workpiece) {
            Some((_, picks)) => picks.push(pick),
            None => grouped.push((workpiece, vec![pick])),
        }
    }
    let selections = grouped
        .into_iter()
        .map(|(workpiece, picks)| {
            Some(WorkpieceSelection {
                workpiece,
                ..WorkpieceSelection::new(ordered_selection(picks)?)
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (!selections.is_empty()).then_some(GeometrySource::Selection(selections))
}

pub(super) fn points(points: Vec<FinitePoint3>) -> GeometrySource {
    GeometrySource::Points(
        points
            .into_iter()
            .map(|point| {
                ProcessConstruction::new(Construction::<kinds::Point> {
                    inputs: Vec::new(),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(point),
                    resolved_in: BTreeMap::new(),
                })
            })
            .collect(),
    )
}

fn ordered_selection(picks: Vec<Picked>) -> Option<OrderedSelection> {
    Selection::named(Anchor::Current, picks).ok()
}

pub(super) fn set_selection(picks: Vec<Picked>) -> Option<SetSelection> {
    Selection::named(Anchor::Current, picks).ok()
}
