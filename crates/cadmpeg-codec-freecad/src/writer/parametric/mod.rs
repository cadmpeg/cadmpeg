// SPDX-License-Identifier: Apache-2.0
//! Schema-4 construction from a fully resolved design history.

mod features;
mod parameters;
mod plan;
mod sketch;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ArenaCoverage, ArenaDisposition, ExportBody, NativeDispositions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{FeatureLowering, LoweringOutcome, LoweringReport};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use super::synthesis::{dropped, group, label, omitted_coverage, placement, value};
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

fn numbered(prefix: &str, index: usize) -> String {
    if index == 0 {
        prefix.to_owned()
    } else {
        format!("{prefix}{index:03}")
    }
}

// FlatFace maps an XY support to its own frame.
fn xy_plane() -> Transform {
    Transform::identity()
}

fn origin(builder: &mut FcstdDocumentBuilder, body: &str, index: usize) -> Result<(), CodecError> {
    let origin = numbered("Origin", index);
    builder
        .add_object(body, "PartDesign::Body")?
        .add_object(&origin, "App::Origin")?
        .add_dependency(body, &origin)?
        .add_property(
            body,
            "Origin",
            "App::PropertyLink",
            vec![FcstdPropertyValue::attribute("Link", "value", &origin)],
        )?;
    let x = [1.0, 0.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0, 0.0];
    let z = [0.0, 0.0, 1.0, 0.0];
    let neg_z = [0.0, 0.0, -1.0, 0.0];
    let mut links = Vec::new();
    for (role, kind, rows) in [
        ("X_Axis", "App::Line", [x, y, z]),
        ("Y_Axis", "App::Line", [z, x, y]),
        ("Z_Axis", "App::Line", [[0.0, -1.0, 0.0, 0.0], neg_z, x]),
        ("XY_Plane", "App::Plane", xy_plane().affine_rows()),
        ("XZ_Plane", "App::Plane", [x, neg_z, y]),
        ("YZ_Plane", "App::Plane", [z, x, y]),
        ("Origin", "App::Point", [x, y, z]),
    ] {
        let name = numbered(
            if role == "Origin" {
                "OriginPoint"
            } else {
                role
            },
            index,
        );
        builder
            .add_object(&name, kind)?
            .add_dependency(&origin, &name)?
            .add_property(
                &name,
                "Role",
                "App::PropertyString",
                vec![FcstdPropertyValue::attribute("String", "value", role)],
            )?;
        let frame = Transform::affine(rows)
            .ok_or_else(|| CodecError::Malformed("invalid origin frame".into()))?;
        placement(builder, &name, "Placement", frame)?;
        links.push(FcstdPropertyValue::attribute("Link", "value", name));
    }
    builder.add_property(
        &origin,
        "OriginFeatures",
        "App::PropertyLinkList",
        vec![value(
            "LinkList",
            &[("count", links.len().to_string())],
            links,
        )],
    )?;
    Ok(())
}

fn editable(source: &Feature, target: &str) -> Result<FeatureLowering, CodecError> {
    let name = NonBlankString::new(target)
        .ok_or_else(|| CodecError::Malformed("empty FCStd object name".into()))?;
    Ok(FeatureLowering::for_feature(
        source,
        LoweringOutcome::Editable,
        vec![name],
    ))
}

pub(super) fn plan(ir: &CadIr) -> Result<ExportBody, CodecError> {
    let mut losses = Vec::new();
    let plan = plan::lower(ir, &mut losses)?;
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut features = Vec::with_capacity(ir.design.features.len());
    plan.parameters.emit(&mut builder)?;
    if let Some(sheet) = plan.sheet {
        if let Some(text) = &sheet.name {
            label(&mut builder, "Parameters", text)?;
        }
        features.push(editable(sheet, "Parameters")?);
    }
    let mut bodies: Vec<Vec<String>> = Vec::new();
    let mut pockets = 0;
    for (index, step) in plan.steps.iter().enumerate() {
        let body = numbered("Body", step.body);
        let plane = numbered("XY_Plane", step.body);
        let profile = numbered("Sketch", index);
        let name = if step.body == bodies.len() {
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
        features.push(editable(step.sketch_feature, &profile)?);
        features.push(editable(step.feature, &name)?);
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
    let mut body = ExportBody::synthesized(
        builder.archive_bytes()?,
        ir,
        ArenaCoverage::Declared(coverage),
        NativeDispositions::dropped("which the FCStd design history does not carry"),
    );
    body.losses = losses;
    body.lowering = Some(LoweringReport {
        features,
        freeze_boundaries: Vec::new(),
    });
    Ok(body)
}
