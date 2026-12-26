// SPDX-License-Identifier: Apache-2.0
//! Schema-4 construction from a fully resolved design history.

pub(super) mod edits;
mod features;
mod parameters;
mod plan;
mod records;
mod sketch;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ArenaCoverage, ArenaDisposition, ExportBody, NativeDispositions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::lowering::lowering_report;

use super::synthesis::{
    dropped, group, label, note_shortened_texts, numbered, omitted_coverage, origin, value,
};
use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};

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
                "Expression",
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
            "ExpressionEngine",
            &[("count", bindings.len().to_string())],
            entries,
        )],
    )?;
    Ok(())
}

fn xy_plane() -> Transform {
    Transform::identity()
}

pub(super) fn plan(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<ExportBody, CodecError> {
    let mut losses = Vec::new();
    let plan = plan::lower(ctx, ir, &mut losses)?;
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut objects = Vec::with_capacity(ir.design.features.len());
    plan.parameters.emit(&mut builder)?;
    if let Some(sheet) = plan.sheet {
        if let Some(text) = &sheet.name {
            label(&mut builder, "Parameters", text)?;
        }
        objects.push((sheet, "Parameters".to_owned()));
    }
    let mut bodies: Vec<Vec<String>> = Vec::new();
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
        builder.add_property(
            &body,
            "Tip",
            "App::PropertyLink",
            vec![FcstdPropertyValue::attribute("Link", "value", tip)],
        )?;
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
        [],
    )?);
    Ok(body)
}
