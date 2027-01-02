// SPDX-License-Identifier: Apache-2.0
//! Schema-4 construction from a fully resolved design history.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub(super) mod edits;
mod features;
mod parameters;
mod plan;
mod records;
mod sketch;

use crate::property_type::{LinkForm, PART_SHAPE_TAG};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{ArenaCoverage, ArenaDisposition, ExportBody, NativeDispositions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::freeze::{Boundary, Effect, Step, Timeline};
use cadmpeg_lower::lowering::lowering_report;

use self::features::STORED_BODY;
pub(in crate::writer) use self::plan::Refused;
use super::synthesis::{
    dropped, group, label, note_shortened_texts, numbered, omitted_coverage, origin, value,
};
use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;

fn local_settings(settings: &NativeOptions) -> impl Iterator<Item = (&CodecName, &NativeOption)> {
    settings
        .iter()
        .filter(|(key, _)| key.as_str().starts_with("fcstd:"))
}

fn omitted_fields(losses: &mut Vec<LossNote>, id: &str, fields: &[(bool, &str)]) {
    let omitted = fields
        .iter()
        .filter_map(|&(present, name)| present.then_some(name))
        .collect::<Vec<_>>();
    if !omitted.is_empty() {
        dropped(losses, id, &omitted.join(", "));
    }
}

fn unsupported(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

pub(super) fn has_history(ir: &CadIr) -> bool {
    let design = &ir.design;
    design.entity_count() > design.scopes.len() + design.containers.len()
        || design.containers.iter().any(|container| match container {
            Container::Ordered {
                members, placement, ..
            } => !members.is_empty() || placement.is_some(),
            Container::Unordered { members, .. } => !members.is_empty(),
            Container::Unstated { .. } => true,
        })
        || design.scopes.iter().any(|scope| {
            scope.unstated.is_some()
                || !scope.current.is_empty()
                || !scope.occurrences.is_empty()
                || scope.active_configuration.is_some()
                || !scope.active_arrangements.is_empty()
        })
}

fn expressions(
    builder: &mut FcstdDocumentBuilder,
    object: &str,
    bindings: &[(String, String)],
) -> Result<(), CodecError> {
    if bindings.is_empty() {
        return Ok(());
    }
    let entries = bindings
        .iter()
        .map(|(path, expression)| {
            value(
                crate::property_type::EXPRESSION_TAG,
                &[("path", path.clone()), ("expression", expression.clone())],
                vec![],
            )
        })
        .collect();
    builder.add_dependency(object, "Parameters")?.add_property(
        object,
        "ExpressionEngine",
        "App::PropertyExpressionEngine",
        vec![value(
            crate::property_type::EXPRESSION_ENGINE_TAG,
            &[("count", bindings.len().to_string())],
            entries,
        )],
    )?;
    Ok(())
}

fn xy_plane() -> Transform {
    Transform::identity()
}

/// Writes the complete design history. A refusal names the place of the
/// feature that has no `FreeCAD` form, where one feature has none.
pub(super) fn plan(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<ExportBody, Refused> {
    let mut losses = Vec::new();
    let plan = plan::lower(ctx, ir, 0, &mut losses)?;
    emit(ir, &plan, losses, None).map_err(|error| Refused { at: None, error })
}

/// Writes the design history behind the smallest stored state that holds the
/// feature `refused`, over the geometry of that state. `None` where the
/// document stores no such state of one solid body, or the rest of the history
/// has no `FreeCAD` form either.
pub(super) fn plan_over_stored(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    refused: usize,
    reason: &str,
) -> Result<Option<ExportBody>, CodecError> {
    let (scope, order) = plan::timeline(ctx, ir)?;
    let steps = order
        .iter()
        .map(|entry| Step {
            feature: &entry.feature.id,
            effect: Effect::of(ir, &entry.feature.id, None),
        })
        .collect();
    let timeline = Timeline::new(ir, &scope.definition, None, steps);
    let limits = ctx.policy().limits;
    for boundary in timeline.positions(refused) {
        // The features behind a boundary need only its place. Its stored state
        // is loaded and its shape written only where they have a form.
        let mut losses = Vec::new();
        let lowered = match plan::lower(ctx, ir, boundary.end(), &mut losses) {
            Err(Refused {
                error: CodecError::NotImplemented(_),
                ..
            }) => continue,
            lowered => lowered,
        };
        let stored = timeline
            .stored(&boundary, &limits)
            .map_err(CodecError::ResourceLimit)?;
        let mut shapes = stored
            .iter()
            .filter_map(|stored| stored_shape(ctx, ir, stored.topology()))
            .peekable();
        if shapes.peek().is_none() {
            continue;
        }
        let plan = lowered.map_err(|refused| refused.error)?;
        for shape in shapes {
            let base = StoredBase {
                boundary: boundary.clone(),
                shape,
                reason,
            };
            match emit(ir, &plan, losses.clone(), Some(base)) {
                Ok(body) => return Ok(Some(body)),
                Err(CodecError::NotImplemented(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(None)
}

/// Stored geometry on which the `PartDesign` Body builds its first feature.
struct StoredBase<'a> {
    boundary: Boundary,
    shape: Vec<u8>,
    reason: &'a str,
}

/// The B-rep text of `topology` where it is one solid body without a placement
/// that the text holds whole. `FreeCAD` builds nothing on a face whose boundary
/// does not close in the parameters of its surface.
fn stored_shape(ctx: &DecodeContext<'_>, ir: &CadIr, topology: &Topology) -> Option<Vec<u8>> {
    let [body] = topology.bodies.as_slice() else {
        return None;
    };
    if body.kind != BodyKind::Solid || body.transform.is_some() {
        return None;
    }
    let mut stored = CadIr::empty();
    stored.tolerances = ir.tolerances;
    stored.geometry = topology.clone();
    let source = super::topology::Source::new(ctx, &stored);
    let written = super::topology::body(&source, &stored.geometry.bodies[0]).ok()?;
    (written.omitted.is_empty() && written.untrimmed.is_empty()).then_some(written.bytes)
}

const STORED_SHAPE: &str = "StoredGeometry";
const BASE_FEATURE: &str = "BaseFeature";

/// A `Part::Feature` with the stored shape, and the `PartDesign::FeatureBase`
/// with which the Body `body` starts from it.
fn stored_base(
    builder: &mut FcstdDocumentBuilder,
    body: &str,
    shape: Vec<u8>,
) -> Result<(), CodecError> {
    let file = format!("{STORED_SHAPE}.brp");
    builder
        .add_object(STORED_SHAPE, "Part::Feature")?
        .add_property(
            STORED_SHAPE,
            "Shape",
            "Part::PropertyPartShape",
            vec![FcstdPropertyValue::attribute(PART_SHAPE_TAG, "file", &file)],
        )?
        .add_side_entry(file, shape)?;
    let link = || {
        vec![FcstdPropertyValue::attribute(
            LinkForm::Link.root(),
            "value",
            STORED_SHAPE,
        )]
    };
    builder
        .add_object(BASE_FEATURE, "PartDesign::FeatureBase")?
        .add_dependency(BASE_FEATURE, STORED_SHAPE)?
        .add_property(BASE_FEATURE, "BaseFeature", "App::PropertyLink", link())?
        .add_dependency(body, STORED_SHAPE)?
        .add_dependency(body, BASE_FEATURE)?
        .add_property(body, "BaseFeature", "App::PropertyLink", link())?;
    Ok(())
}

/// The document that holds `plan` over `base`.
fn emit(
    ir: &CadIr,
    plan: &plan::Plan<'_>,
    mut losses: Vec<LossNote>,
    base: Option<StoredBase<'_>>,
) -> Result<ExportBody, CodecError> {
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut objects = Vec::new();
    plan.parameters.emit(&mut builder)?;
    if let Some(sheet) = plan.sheet {
        if let Some(text) = &sheet.name {
            label(&mut builder, "Parameters", text)?;
        }
        objects.push((sheet, "Parameters".to_owned()));
    }
    let mut bodies: Vec<Vec<String>> = Vec::new();
    let mut freeze = None;
    if let Some(base) = base {
        let body = numbered("Body", STORED_BODY);
        builder.add_object(&body, "PartDesign::Body")?;
        origin(&mut builder, &body, STORED_BODY)?;
        stored_base(&mut builder, &body, base.shape)?;
        bodies.push(vec![BASE_FEATURE.to_owned()]);
        let frozen = base
            .boundary
            .frozen()
            .iter()
            .map(FeatureId::as_str)
            .collect::<Vec<_>>();
        losses.push(FreecadLossCode::WriterHistoryFrozen.note(format!(
            "FCStd export writes the stored geometry after these features in place of them: {}. {}",
            frozen.join(" "),
            base.reason
        )));
        freeze = Some(
            base.boundary
                .written_as(NonBlankString::new(STORED_SHAPE).into_iter().collect()),
        );
    }
    let mut pockets = 0;
    for (index, step) in plan.steps.iter().enumerate() {
        let body = numbered("Body", step.body);
        let plane = numbered("XY_Plane", step.body);
        let profile = numbered("Sketch", index);
        let name = if step.body == bodies.len() {
            builder.add_object(&body, "PartDesign::Body")?;
            origin(&mut builder, &body, step.body)?;
            bodies.push(Vec::new());
            numbered("Pad", step.body)
        } else {
            let name = numbered("Pocket", pockets);
            pockets += 1;
            name
        };
        let members = &mut bodies[step.body];
        step.sketch.emit(&mut builder, &profile, &plane)?;
        step.sweep.emit(
            &mut builder,
            &name,
            &profile,
            members.last().map(String::as_str),
            step.feature.definition.refine,
        )?;
        if let Some(text) = step.sketch_label {
            label(&mut builder, &profile, text)?;
        }
        if let Some(text) = &step.feature.name {
            label(&mut builder, &name, text)?;
        }
        builder
            .add_dependency(&body, &profile)?
            .add_dependency(&body, &name)?;
        objects.push((step.sketch_feature, profile.clone()));
        objects.push((step.feature, name.clone()));
        members.extend([profile, name]);
    }
    for (index, members) in bodies.into_iter().enumerate() {
        let body = numbered("Body", index);
        group(&mut builder, &body, &members)?;
        let tip = members
            .last()
            .ok_or_else(|| unsupported("empty PartDesign body"))?;
        builder.add_scalar_property(&body, "Tip", "App::PropertyLink", "value", tip)?;
        label(&mut builder, &body, &body)?;
    }
    let mut coverage = omitted_coverage();
    let design = &mut coverage.design;
    design.scopes = ArenaDisposition::Reported;
    design.containers = ArenaDisposition::Reported;
    design.spreadsheets = ArenaDisposition::Reported;
    design.parameters = ArenaDisposition::Reported;
    design.features = ArenaDisposition::Reported;
    design.sketches = ArenaDisposition::Reported;
    design.sketch_entities = ArenaDisposition::Reported;
    design.sketch_constraints = ArenaDisposition::Reported;
    note_shortened_texts(&mut losses, &builder);
    let mut body = ExportBody::synthesized(
        builder.archive_bytes()?,
        ir,
        ArenaCoverage::Declared(coverage),
        NativeDispositions::dropped("which the FCStd design history does not carry"),
    );
    body.losses = losses;
    body.lowering = Some(lowering_report(
        ir,
        objects.iter().map(|(feature, name)| {
            (
                *feature,
                Some(NonBlankString::new(name).into_iter().collect()),
            )
        }),
        freeze,
    )?);
    Ok(body)
}
