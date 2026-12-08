// SPDX-License-Identifier: Apache-2.0
use super::{picks, Context, FeatureOperation, NativeOptions, Reading, Source, Value};
use cadmpeg_ir::design::ops::body::{
    DeleteFaces, Heal, Kept, Split, SplitMethod, SplitMode, SplitTool, ToolExtension,
};

fn controls(source: &Source<'_>, allowed: &[&str]) -> Reading<()> {
    for row in crate::reader::rows(source.record, "parameters")? {
        let key = crate::reader::text(row, "parameterId")?;
        if let Some(queries) = row.get("queries").and_then(Value::as_array) {
            if queries
                .iter()
                .any(crate::reader::query::needs_deterministic_ids)
            {
                return Err(
                    format!("{key}: the complete deterministic selection is unresolved").into(),
                );
            }
        }
        if !allowed.contains(&key) {
            if row.get("value") == Some(&Value::Bool(false)) {
                source.usage.remark(key, "stores an inactive control");
                continue;
            }
            return Err(format!(
                "{}: parameter {key} has no exact design mapping",
                source.kind().unwrap_or("feature")
            )
            .into());
        }
    }
    Ok(())
}

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    match source.kind() {
        Some("deleteFace") => {
            controls(source, &["deleteFaceType", "entities", "includeFillet"])?;
            if source.flag("includeFillet")? {
                return Err("deleteFace: adjacent fillet expansion is unresolved".into());
            }
            let heal = match source.tag("deleteFaceType") {
                Some("HEAL") => Heal::Extend,
                Some("LEAVE_OPEN") => Heal::Open,
                Some("CAP") => Heal::Fill { tangent: None },
                _ => return Err("deleteFace: gap closure mode is unresolved".into()),
            };
            Ok(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
                faces: picks::selected_in(source, "entities", context.state(source).as_deref())?,
                heal: Some(heal),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        Some("split" | "splitPart") => {
            controls(
                source,
                &[
                    "splitType",
                    "targets",
                    "tool",
                    "keepTools",
                    "extendToCompletion",
                ],
            )?;
            if source.tag("splitType") != Some("PART") {
                return Err("split: only body intersection by a retained tool is resolved".into());
            }
            if !source.flag("keepTools")? {
                return Err("split: consuming the split tool has no exact split operation".into());
            }
            Ok(FeatureOperation::Split(Box::new(Split {
                mode: SplitMode::ByTools {
                    targets: Some(picks::selected_in(source, "targets", context.state(source).as_deref())?),
                    tools: SplitTool::Geometry {
                        tools: picks::selected_in(source, "tool", context.state(source).as_deref())?,
                        extend: Some(if source.flag("extendToCompletion")? {
                            ToolExtension::Extended { method: None }
                        } else {
                            ToolExtension::Off
                        }),
                    },
                    method: Some(SplitMethod::Intersect),
                    kept: Some(Kept::All { form: None }),
                },
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        _ => Err("feature type is unresolved".into()),
    }
}
