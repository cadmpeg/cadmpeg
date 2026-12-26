// SPDX-License-Identifier: Apache-2.0
//! Schema-4 construction from a fully resolved design history.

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
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::freeze::{Boundary, Effect, Step, Timeline};
use cadmpeg_lower::lowering::lowering_report;

use self::features::STORED_BODY;
use self::plan::Refused;
use super::synthesis::{
    dropped, group, label, note_shortened_texts, omitted_coverage, placement, value,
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
    ] {
        let name = numbered(role, index);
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

/// Writes the complete design history.
pub(super) fn plan(ir: &CadIr) -> Result<ExportBody, CodecError> {
    write(ir, None).map_err(|refused| refused.error)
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
    let (scope, order) = plan::timeline(ir)?;
    let steps = order
        .iter()
        .map(|entry| Step {
            feature: &entry.feature.id,
            effect: Effect::of(ir, &entry.feature.id, None),
        })
        .collect();
    let timeline = Timeline::new(ir, &scope.definition, None, steps);
    let limits = ctx.policy().limits;
    for candidate in timeline.boundaries(refused, &limits) {
        let (boundary, stored) = candidate.map_err(CodecError::ResourceLimit)?;
        let Some(shape) = stored_shape(ir, stored.topology()) else {
            continue;
        };
        let base = StoredBase {
            boundary,
            shape,
            reason,
        };
        match write(ir, Some(base)) {
            Ok(body) => return Ok(Some(body)),
            Err(refused) if matches!(refused.error, CodecError::NotImplemented(_)) => {}
            Err(refused) => return Err(refused.error),
        }
    }
    Ok(None)
}

/// The place of the feature for which the complete history has no `FreeCAD`
/// form, with the reason.
pub(super) fn refusal(ir: &CadIr) -> Option<(usize, String)> {
    match plan::lower(ir, 0, &mut Vec::new()) {
        Err(Refused {
            at: Some(at),
            error: CodecError::NotImplemented(reason),
        }) => Some((at, reason)),
        _ => None,
    }
}

/// Stored geometry on which the `PartDesign` Body builds its first feature.
struct StoredBase<'a> {
    boundary: Boundary,
    shape: Vec<u8>,
    reason: &'a str,
}

/// The B-rep text of `topology` where it is one solid body without a placement
/// that the text holds whole.
fn stored_shape(ir: &CadIr, topology: &Topology) -> Option<Vec<u8>> {
    let [body] = topology.bodies.as_slice() else {
        return None;
    };
    if body.kind != BodyKind::Solid || body.transform.is_some() {
        return None;
    }
    let mut stored = CadIr::empty();
    stored.tolerances = ir.tolerances;
    stored.geometry = topology.clone();
    let index = super::topology::index(&stored);
    let written = super::topology::body(&index, &stored, &stored.geometry.bodies[0]).ok()?;
    written.omitted.is_empty().then_some(written.bytes)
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
            vec![FcstdPropertyValue::attribute("Part", "file", &file)],
        )?
        .add_side_entry(file, shape)?;
    let link = || vec![FcstdPropertyValue::attribute("Link", "value", STORED_SHAPE)];
    builder
        .add_object(BASE_FEATURE, "PartDesign::FeatureBase")?
        .add_dependency(BASE_FEATURE, STORED_SHAPE)?
        .add_property(BASE_FEATURE, "BaseFeature", "App::PropertyLink", link())?
        .add_dependency(body, STORED_SHAPE)?
        .add_dependency(body, BASE_FEATURE)?
        .add_property(body, "BaseFeature", "App::PropertyLink", link())?;
    Ok(())
}

fn write(ir: &CadIr, base: Option<StoredBase<'_>>) -> Result<ExportBody, Refused> {
    let mut losses = Vec::new();
    let stored = base.as_ref().map_or(0, |base| base.boundary.end());
    let plan = plan::lower(ir, stored, &mut losses)?;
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
    let mut freeze = None;
    if let Some(base) = base {
        let body = numbered("Body", STORED_BODY);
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
        freeze,
    )?);
    Ok(body)
}
