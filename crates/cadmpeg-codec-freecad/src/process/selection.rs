// SPDX-License-Identifier: Apache-2.0
//! The geometry an operation picks.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec_id;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, Selection,
    SetSelection,
};
use cadmpeg_ir::process::operation::GeometrySource;
use cadmpeg_ir::process::{ProcessConstruction, WorkpieceSelection};
use cadmpeg_ir::units::FinitePoint3;

use super::source::Graph;
use super::stock::Workpieces;
use crate::native::ObjectRecord;

fn pick(target: PickTarget, native: Option<NonBlankString>) -> Picked {
    Picked {
        target,
        context: None,
        native: native.map(|name| NativeName {
            codec: codec_id!("fcstd"),
            value: NativeNameValue::Text(name),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// A pick of the whole of an object: the result of its design record, or the
/// object by name.
pub(super) fn object_pick(graph: &Graph<'_>, object: &ObjectRecord) -> Option<Picked> {
    Some(match graph.design(object) {
        Some(NativeOwner::Feature(id)) => pick(PickTarget::FeatureResult(id.clone()), None),
        Some(NativeOwner::Container(id)) => pick(PickTarget::ContainerResult(id.clone()), None),
        _ => pick(
            PickTarget::Native { within: None },
            Some(NonBlankString::new(object.name().as_str())?),
        ),
    })
}

/// A pick of a subelement of an object, or of the whole object where `sub` is
/// empty, with the workpiece that places the object.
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
            pick(PickTarget::Native { within }, Some(sub))
        }
    };
    Some((place.map(|place| place.index), picked))
}

/// The entries as one selection for each workpiece, in source order.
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
                selection: ordered_selection(picks)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (!selections.is_empty()).then_some(GeometrySource::Selection(selections))
}

/// Fixed points in setup space.
pub(super) fn points(points: Vec<FinitePoint3>) -> GeometrySource {
    GeometrySource::Points(
        points
            .into_iter()
            .map(|point| ProcessConstruction {
                workpiece: None,
                construction: Construction::<kinds::Point> {
                    inputs: Vec::new(),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(point),
                    resolved_in: BTreeMap::new(),
                },
            })
            .collect(),
    )
}

fn ordered_selection(picks: Vec<Picked>) -> Option<OrderedSelection> {
    Some(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

pub(super) fn set_selection(picks: Vec<Picked>) -> Option<SetSelection> {
    Some(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}
