// SPDX-License-Identifier: Apache-2.0
//! Copies of other objects' shapes and imported shapes, stated from the records
//! their properties stored. A copy holds its source's result where the source
//! is placed.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Link, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::Extract;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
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

pub(super) fn base(
    source: &FeatureId,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(Some(source), "BaseFeature", None, stating, losses)
}

pub(super) fn refine(
    source: &ReadSelection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(whole(source), "Source", None, stating, losses)
}

pub(super) fn reverse(
    source: &ReadSelection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    extract(whole(source), "Source", Some(true), stating, losses)
}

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
        reversed,
        ..Extract::new(source)
    }));
    (operation, false)
}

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
        native_options.insert(key, NativeOption::text(value));
    }
    let operation = stored(
        feature,
        StoredOrigin::Imported {},
        native_options,
        NativeOptions::new(),
    );
    (operation, false)
}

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
            transform,
            associative: mode
                .filter(|_| stored.is_some())
                .map(|mode| mode == ReadBindMode::Synchronized),
            native_ref: native_record_id(stating.object.to_owned()),
            ..Link::new()
        }))
    };
    if !omitted.is_empty() {
        omit(&omitted, stating, losses);
    }
    let operation = stored(feature, origin, native_options, controls.source_settings);
    (operation, unstated)
}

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
        transform: Some(read.moved).filter(|moved| *moved != Transform::identity()),
        native_ref: native_record_id(stating.object.to_owned()),
        ..Link::new()
    }));
    let operation = stored(feature, origin, NativeOptions::new(), NativeOptions::new());
    (operation, unstated)
}

fn property_name(key: &CodecName) -> &str {
    key.as_str().trim_start_matches("fcstd:")
}

#[derive(Default)]
struct Controls {
    native_options: NativeOptions,
    source_settings: NativeOptions,
    shaping: bool,
    omitted: Vec<&'static str>,
}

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
    let makes_face = form.result.make_face
        && stored("MakeFace")
        && !read.sources.iter().all(|source| {
            !source.subelements.is_empty()
                && source
                    .subelements
                    .iter()
                    .all(|name| is_face_element(name.as_str()))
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

fn binder_context(context: &ReadBinderContext) -> Option<SetSelection> {
    if matches!(context.target, ReadBinderTarget::External { .. }) {
        return None;
    }
    let path = context.path.as_ref().map(NonBlankString::as_str);
    let named = name_pick(context.object.as_str(), path)?;
    Selection::named(Anchor::Current, vec![named]).ok()
}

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

fn is_face_element(path: &str) -> bool {
    let last = path.rsplit('.').next().unwrap_or(path);
    last.strip_prefix("Face").is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn omit(names: &[&str], stating: &Stating<'_>, losses: &mut Vec<LossNote>) {
    losses.push(FreecadLossCode::FeatureNativeValueOmitted.note(format!(
        "feature {}: {} are not stated in the design operation.",
        stating.feature,
        names.join(", ")
    )));
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::{Codec, DecodeOptions};

    use crate::test_support::test_archive::archive;
    use crate::FcstdCodec;

    fn decode_binder(sub: &str) -> Vec<String> {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box"/>
 <Object type="PartDesign::SubShapeBinder" name="Bind"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Bind"><Properties Count="2">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Box" sub="{sub}"/></XLinkSubList></Property>
  <Property name="MakeFace" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("decode")
            .report()
            .losses
            .iter()
            .map(|loss| loss.message.clone())
            .collect()
    }

    #[test]
    fn make_face_checks_last_element_not_substring() {
        let my_face_edge = decode_binder("Body.MyFace.Edge3");
        let sketch_edge = decode_binder("Body.Sketch.Edge3");
        assert_eq!(my_face_edge, sketch_edge);
    }
}
