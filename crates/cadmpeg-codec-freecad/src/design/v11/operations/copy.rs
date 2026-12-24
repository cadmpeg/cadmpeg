// SPDX-License-Identifier: Apache-2.0
//! Copies of other objects' shapes and imported shapes, stated from the records
//! their properties stored. A copy holds its source's result where the source
//! is placed.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Link, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::Extract;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::Length;

use crate::design::binder::{
    ReadBindMode, ReadBinder, ReadBinderContext, ReadBinderForm, ReadBinderPlacement,
    ReadBinderTarget, ReadCopyOnChange,
};
use crate::design::body::{ReadImport, ReadImportFormat};
use crate::design::clone::ReadCopy;

use super::super::sketches;
use super::{
    name_pick, named_pick, pick, Anchor, FeatureId, FeatureOperation, FreecadLossCode, LossNote,
    NativeOwner, NonBlankString, PickTarget, Picked, ReadFeature, ReadSelection, ReadTarget,
    Selection, Stating, Transform,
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
        Selection::named(at, vec![pick(target, None)]).ok()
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

/// The design import of the shape of `feature`.
pub(super) fn import(read: &ReadImport, feature: &ReadFeature) -> (FeatureOperation, bool) {
    let format = match read.format {
        ReadImportFormat::Step => "step",
        ReadImportFormat::Iges => "iges",
        ReadImportFormat::Brep => "brep",
    };
    let mut native_options = NativeOptions::new();
    for (key, value) in [
        (
            cadmpeg_ir::codec_name!("fcstd:FileName"),
            read.path.as_str(),
        ),
        (cadmpeg_ir::codec_name!("fcstd:format"), format),
    ] {
        let value = match NonBlankString::new(value.to_owned()) {
            Some(value) => Some(NativeOption::Text(Dimension::Literal(value))),
            None => BlankText::new(value.to_owned()).map(NativeOption::Blank),
        };
        native_options.extend(value.map(|value| (key, value)));
    }
    let operation = stored(
        feature,
        StoredOrigin::Imported {},
        native_options,
        NativeOptions::new(),
    );
    (operation, false)
}

/// The design link that `read` holds, and whether a stored operand that shapes
/// the copy is not in it. What a binder does to the shapes it copies is an
/// option of the stored form.
pub(super) fn binder(
    read: &ReadBinder,
    feature: &ReadFeature,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let controls = controls(read, stating);
    let mut native_options = controls.native_options;
    let mut omitted = controls.omitted;
    let linked = binder_sources(read, stating);
    if !read.sources.is_empty() && !matches!(linked, Some((_, true))) {
        omitted.push("binder support");
    }
    let (mode, placement) = match &read.form {
        ReadBinderForm::Shape { .. } => (None, ReadBinderPlacement::Follows),
        ReadBinderForm::SubShape(form) => (Some(form.mode), form.placement),
    };
    let follows = placement == ReadBinderPlacement::Follows;
    let frame = stating.placement().filter(|_| !follows);
    if !follows && frame.is_none() {
        omitted.push("Placement");
    }
    let transform = if placement == ReadBinderPlacement::Replaces {
        let frame = stating.context.source.placement(stating.object);
        if let Some(frame) = frame.and_then(|frame| frame.resolved) {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:Placement"),
                NativeOption::Frame(frame),
            );
        }
        None
    } else {
        frame.filter(|frame| *frame != Transform::identity())
    };
    let unstated = controls.shaping || !omitted.is_empty();
    let origin = if read.sources.is_empty() && mode == Some(ReadBindMode::Detached) {
        StoredOrigin::Snapshot {}
    } else {
        let stored = stating.context.source.property(stating.object, "BindMode");
        StoredOrigin::Linked(Box::new(Link {
            source: linked.map(|(source, _)| source),
            document: None,
            transform,
            scale: None,
            associative: mode
                .filter(|_| stored.is_some())
                .map(|mode| mode == ReadBindMode::Synchronized),
            state: None,
            native_ref: native_record_id(stating.object.to_owned()),
        }))
    };
    if !omitted.is_empty() {
        omit(&omitted, stating, losses);
    }
    let operation = stored(feature, origin, native_options, controls.source_settings);
    (operation, unstated)
}

/// The design link that the clone `feature` holds to its source, and whether
/// the source is not in it.
pub(super) fn clone(
    read: &ReadCopy,
    feature: &ReadFeature,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let source = stating.result(&read.source).and_then(|target| {
        let at = anchor(&[&read.source], stating)?;
        Selection::named(at, vec![pick(target, None)]).ok()
    });
    let unstated = source.is_none();
    if unstated {
        stating.note(&["clone source"], losses);
    }
    let origin = StoredOrigin::Linked(Box::new(Link {
        source,
        document: None,
        transform: Some(read.moved).filter(|moved| *moved != Transform::identity()),
        scale: None,
        associative: None,
        state: None,
        native_ref: native_record_id(stating.object.to_owned()),
    }));
    let operation = stored(feature, origin, NativeOptions::new(), NativeOptions::new());
    (operation, unstated)
}

/// The name of the property that `key` keeps.
fn property_name(key: &CodecName) -> &str {
    key.as_str().trim_start_matches("fcstd:")
}

/// What a binder does to the shapes it copies.
#[derive(Default)]
struct Controls {
    native_options: NativeOptions,
    source_settings: NativeOptions,
    /// A control gives the copy another shape than its sources have.
    shaping: bool,
    /// The controls that are no option.
    omitted: Vec<&'static str>,
}

/// The controls of `read`. One that the file does not store is not stated.
fn controls(read: &ReadBinder, stating: &Stating<'_>) -> Controls {
    let source = stating.context.source;
    let stored = |name: &str| source.property(stating.object, name).is_some();
    let flags = |values: &[(CodecName, bool)]| {
        let values = values.iter().filter(|(key, _)| stored(property_name(key)));
        values
            .map(|(key, value)| {
                let value = NativeOption::Bool(stating.flag(property_name(key), *value));
                (key.clone(), value)
            })
            .collect::<NativeOptions>()
    };
    let form = match &read.form {
        ReadBinderForm::Shape { trace_support } => {
            return Controls {
                native_options: flags(&[(
                    cadmpeg_ir::codec_name!("fcstd:TraceSupport"),
                    *trace_support,
                )]),
                shaping: *trace_support,
                ..Controls::default()
            };
        }
        ReadBinderForm::SubShape(form) => form,
    };
    let mut native_options = flags(&[
        (cadmpeg_ir::codec_name!("fcstd:Relative"), form.relative),
        (cadmpeg_ir::codec_name!("fcstd:Fuse"), form.result.fuse),
        (
            cadmpeg_ir::codec_name!("fcstd:MakeFace"),
            form.result.make_face,
        ),
        (
            cadmpeg_ir::codec_name!("fcstd:OffsetFill"),
            form.offset.fill,
        ),
        (
            cadmpeg_ir::codec_name!("fcstd:OffsetOpenResult"),
            form.offset.open_result,
        ),
        (
            cadmpeg_ir::codec_name!("fcstd:OffsetIntersection"),
            form.offset.intersection,
        ),
    ]);
    let copy_on_change = match form.copy_on_change {
        ReadCopyOnChange::Disabled => 0,
        ReadCopyOnChange::Enabled => 1,
        ReadCopyOnChange::Mutated => 2,
    };
    let join = i64::try_from(form.offset.join).ok();
    // A detached binder with no source is a snapshot. The link tells the other
    // modes apart.
    let detached = (form.mode == ReadBindMode::Detached && !read.sources.is_empty()).then_some(2);
    for (key, value) in [
        (
            cadmpeg_ir::codec_name!("fcstd:BindCopyOnChange"),
            Some(copy_on_change),
        ),
        (cadmpeg_ir::codec_name!("fcstd:OffsetJoinType"), join),
        (cadmpeg_ir::codec_name!("fcstd:BindMode"), detached),
    ] {
        if let Some(value) = value.filter(|_| stored(property_name(&key))) {
            native_options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
        }
    }
    let distance = Length::from_assigned_real(form.offset.distance);
    if stored("Offset") {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Offset"),
            NativeOption::Length(stating.dimension("Offset", distance, distance.get())),
        );
    }
    let mut omitted = Vec::new();
    if let Some(context) = &form.context {
        match binder_context(context) {
            Some(context) => {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:Context"),
                    NativeOption::Selection(context),
                );
            }
            None => omitted.push("binder context"),
        }
    }
    // Only a shape with no face of its own gets one.
    let makes_face = form.result.make_face
        && stored("MakeFace")
        && !read.sources.iter().all(|source| {
            !source.subelements.is_empty()
                && source
                    .subelements
                    .iter()
                    .all(|name| name.as_str().contains("Face"))
        });
    Controls {
        native_options,
        source_settings: flags(&[
            (
                cadmpeg_ir::codec_name!("fcstd:ClaimChildren"),
                form.claim_children,
            ),
            (
                cadmpeg_ir::codec_name!("fcstd:PartialLoad"),
                form.partial_load,
            ),
        ]),
        shaping: form.result.fuse
            || makes_face
            || distance != Length::ZERO
            || form.context.is_some()
            || !form.relative,
        omitted,
    }
}

/// The object that a binder is placed in and the path to the binder, by name.
/// It is not an operand: the binder is in it.
fn binder_context(context: &ReadBinderContext) -> Option<SetSelection> {
    if matches!(context.target, ReadBinderTarget::External { .. }) {
        return None;
    }
    let path = context.path.as_ref().map(NonBlankString::as_str);
    let named = name_pick(context.object.as_str(), path)?;
    Selection::named(Anchor::Current, vec![named]).ok()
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
    Some((Selection::named(at, picks).ok()?, complete))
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

fn stored(
    feature: &ReadFeature,
    origin: StoredOrigin,
    native_options: NativeOptions,
    source_settings: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(feature.outputs.clone()),
        tessellations: Vec::new(),
        origin,
        native_options,
        source_settings,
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
