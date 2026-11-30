// SPDX-License-Identifier: Apache-2.0
//! Copies of other objects' shapes and imported shapes, stated from the records
//! their properties stored. A copy holds its source's result where the source
//! is placed.

use cadmpeg_ir::design::feature::{Link, StoredOrigin};
use cadmpeg_ir::design::ops::body::Extract;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::SetSelection;

use crate::design::binder::{
    ReadBindMode, ReadBinder, ReadBinderForm, ReadBinderPlacement, ReadBinderTarget,
    ReadCopyOnChange,
};

use super::super::sketches;
use super::{
    name_pick, named_pick, pick, Anchor, FeatureId, FeatureOperation, FreecadLossCode, LossNote,
    Members, NativeOwner, NonBlankString, PickTarget, Picked, Picks, ReadFeature, ReadSelection,
    ReadTarget, Selection, Stating, Transform,
};

/// The design copy of `source`, the feature of another body a
/// `PartDesign::FeatureBase` takes over.
pub(super) fn base(
    source: &FeatureId,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(Some(source), "BaseFeature", None, stating, losses)
}

/// The design copy of `source` whose seams a refinement removes.
pub(super) fn refine(
    source: &ReadSelection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(whole(source), "Source", None, stating, losses)
}

/// The design copy of `source` with its faces turned.
pub(super) fn reverse(
    source: &ReadSelection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(whole(source), "Source", Some(true), stating, losses)
}

/// The feature that `selection` links whole.
fn whole(selection: &ReadSelection) -> Option<&FeatureId> {
    match selection.links.as_slice() {
        [Some(link)] if link.subelements.is_empty() => {
            link.target.as_ref().map(ReadTarget::feature)
        }
        _ => None,
    }
}

fn extract(
    source: Option<&FeatureId>,
    name: &str,
    reversed: Option<bool>,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let held = source.and_then(|source| {
        let target = stating.result(source)?;
        let at = anchor(&[source], stating)?;
        selection(vec![pick(target, None)], at)
    });
    let source = held.unwrap_or_else(|| {
        stating.note(&["copy source"], losses);
        let property = stating.context.source.property(stating.object, name);
        super::unread(
            property.map(|property| property.id.as_str()),
            &stating.anchor,
        )
    });
    let operation = FeatureOperation::Extract(Box::new(Extract {
        source,
        reversed,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }));
    (operation, false)
}

/// The state that holds the results of `sources`. A Body's result is read in
/// the current state.
fn anchor(sources: &[&FeatureId], stating: &Stating<'_>) -> Option<Anchor> {
    let mut links = Vec::new();
    let mut bodies = false;
    for source in sources {
        if stating.context.bodies.contains_key(*source) {
            bodies = true;
        } else if *source == stating.feature {
            return None;
        } else {
            let read = stating.context.features.get(*source)?;
            links.push((read.object.clone(), Vec::new()));
        }
    }
    if bodies && links.is_empty() {
        return Some(Anchor::Current);
    }
    sketches::anchor(stating.context.targets, stating.feature, &links)
        .filter(|at| !bodies || *at == Anchor::Current)
}

fn selection(picks: Vec<Picked>, at: Anchor) -> Option<SetSelection> {
    Some(Selection {
        at,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

/// The design import of the shape of `feature`. The link to the file is not in
/// it.
pub(super) fn import(
    feature: &ReadFeature,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    omit(&["FileName"], stating, losses);
    (stored(feature, StoredOrigin::Imported {}), false)
}

/// The design link that `read` holds, and whether a stored operand that shapes
/// the copy is not in it. A link has no place for what a binder does to the
/// shapes it copies.
pub(super) fn binder(
    read: &ReadBinder,
    feature: &ReadFeature,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mode = match &read.form {
        ReadBinderForm::Shape { .. } => None,
        ReadBinderForm::SubShape(read) => Some(read.mode),
    };
    let (shaping, others) = unlinked(read, stating);
    let linked = binder_sources(read, stating);
    let mut omitted = shaping;
    if !read.sources.is_empty() && !matches!(linked, Some((_, true))) {
        omitted.push("binder support");
    }
    let moved = match &read.form {
        ReadBinderForm::SubShape(form) => form.placement == ReadBinderPlacement::Moves,
        ReadBinderForm::Shape { .. } => false,
    };
    let placement = stating.placement().filter(|_| moved);
    if moved && placement.is_none() {
        omitted.push("Placement");
    }
    let unstated = !omitted.is_empty();
    omitted.extend(others);
    let origin = if read.sources.is_empty() && mode == Some(ReadBindMode::Detached) {
        StoredOrigin::Snapshot {}
    } else {
        let stored = stating.context.source.property(stating.object, "BindMode");
        StoredOrigin::Linked(Box::new(Link {
            source: linked.map(|(source, _)| source),
            document: None,
            transform: placement.filter(|frame| *frame != Transform::identity()),
            scale: None,
            associative: mode
                .filter(|_| stored.is_some())
                .map(|mode| mode == ReadBindMode::Synchronized),
            state: None,
            native_ref: Some(stating.object.to_owned()),
        }))
    };
    if !omitted.is_empty() {
        omit(&omitted, stating, losses);
    }
    (stored(feature, origin), unstated)
}

/// The properties of a binder that a link has no place for and that are not
/// off: those that shape the copy, and the others.
fn unlinked(read: &ReadBinder, stating: &Stating<'_>) -> (Vec<&'static str>, Vec<&'static str>) {
    let set = |values: &[(bool, &'static str)]| {
        let set = values.iter().filter(|(set, _)| *set);
        set.map(|(_, name)| *name).collect::<Vec<_>>()
    };
    let form = match &read.form {
        ReadBinderForm::Shape { trace_support } => {
            return (set(&[(*trace_support, "TraceSupport")]), Vec::new());
        }
        ReadBinderForm::SubShape(form) => form,
    };
    let source = stating.context.source;
    let stored = |name| source.property(stating.object, name).is_some();
    // Only a shape with no face of its own gets one.
    let makes_face = form.result.make_face
        && !read.sources.iter().all(|source| {
            !source.subelements.is_empty()
                && source
                    .subelements
                    .iter()
                    .all(|name| name.as_str().contains("Face"))
        });
    let make_face = form.result.make_face && stored("MakeFace");
    (
        set(&[
            (form.result.fuse, "Fuse"),
            (make_face && makes_face, "MakeFace"),
            (form.offset.is_some(), "Offset"),
            (form.context.is_some(), "binder context"),
        ]),
        set(&[
            (form.mode == ReadBindMode::Detached, "BindMode"),
            (make_face && !makes_face, "MakeFace"),
            (form.relative && stored("Relative"), "Relative"),
            (
                form.copy_on_change != ReadCopyOnChange::Disabled,
                "BindCopyOnChange",
            ),
            (form.claim_children, "ClaimChildren"),
            (form.partial_load, "PartialLoad"),
        ]),
    )
}

/// The linked entities of `read`, and whether the design holds each of them.
fn binder_sources(read: &ReadBinder, stating: &Stating<'_>) -> Option<(SetSelection, bool)> {
    let held = |target: &ReadBinderTarget| match target {
        ReadBinderTarget::Feature(feature) => Some((feature.clone(), stating.result(feature)?)),
        ReadBinderTarget::External { .. } | ReadBinderTarget::Native(_) => None,
    };
    let sources = read
        .sources
        .iter()
        .map(|source| (source, held(&source.target)))
        .collect::<Vec<_>>();
    let features = sources
        .iter()
        .filter_map(|(_, held)| held.as_ref().map(|(feature, _)| feature))
        .collect::<Vec<_>>();
    let at = anchor(&features, stating)?;
    let mut picks = Vec::new();
    let mut complete = true;
    for (source, held) in sources {
        let Some((feature, target)) = held else {
            complete = false;
            picks.extend(unheld(&source.target, &source.subelements, stating)?);
            continue;
        };
        if source.subelements.is_empty() {
            picks.push(pick(target, None));
            continue;
        }
        let owner = match target {
            PickTarget::ContainerResult(body) => NativeOwner::Container(body),
            _ => NativeOwner::Feature(feature),
        };
        for name in &source.subelements {
            picks.push(named_pick(owner.clone(), name.as_str())?);
        }
    }
    Some((selection(picks, at)?, complete))
}

/// The picks of an object the design does not hold, by name.
fn unheld(
    target: &ReadBinderTarget,
    subelements: &[NonBlankString],
    stating: &Stating<'_>,
) -> Option<Vec<Picked>> {
    let name = match target {
        ReadBinderTarget::Feature(feature) => stating.context.features.get(feature)?.object.clone(),
        ReadBinderTarget::External { object, .. } => object.to_string(),
        ReadBinderTarget::Native(reference) => reference.to_string(),
    };
    if subelements.is_empty() {
        return Some(vec![name_pick(&name, None)?]);
    }
    let parts = subelements.iter();
    parts
        .map(|part| name_pick(&name, Some(part.as_str())))
        .collect()
}

fn stored(feature: &ReadFeature, origin: StoredOrigin) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(feature.outputs.clone()),
        tessellations: Vec::new(),
        origin,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

/// The loss of the values `names`, which the operation has no place for.
fn omit(names: &[&str], stating: &Stating<'_>, losses: &mut Vec<LossNote>) {
    losses.push(FreecadLossCode::FeatureNativeValueOmitted.note(format!(
        "feature {}: {} are not stated in the design operation.",
        stating.feature,
        names.join(", ")
    )));
}
