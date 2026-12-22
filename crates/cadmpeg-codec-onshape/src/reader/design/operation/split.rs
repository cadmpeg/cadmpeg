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
                    "faceTargets",
                    "faceTools",
                    "keepTools",
                    "extendToCompletion",
                    "keepBothSides",
                    "keepFront",
                    "projectionType",
                    "directionQuery",
                    "useSketchPlaneDirection",
                    "useTrimmed",
                    "keepToolSurfaces",
                ],
            )?;
            let face = match source.tag("splitType") {
                Some("PART") => false,
                Some("FACE") => true,
                _ => return Err("split: unknown target class".into()),
            };
            let (targets, tool) = if face {
                ("faceTargets", "faceTools")
            } else {
                ("targets", "tool")
            };
            let plane = if crate::reader::features::parameter(source.record, tool).is_ok() {
                crate::reader::features::datum_plane(source.record, tool)?
            } else {
                None
            };
            if plane.is_none() && crate::reader::features::parameter(source.record, tool).is_ok() {
                let parameter = crate::reader::features::parameter(source.record, tool)?;
                for query in crate::reader::rows(parameter, "queries")? {
                    for leaf in crate::reader::query::resolved_leaves(query)? {
                        let operations = leaf.get("operationId").and_then(Value::as_array);
                        let has_plane = operations.is_some_and(|ids| {
                            ids.iter()
                                .any(|id| id.as_str().is_some_and(|id| id.ends_with(".planeOp")))
                        });
                        if has_plane {
                            return Err("tool: exactly one construction plane is required".into());
                        }
                    }
                }
            }
            if let Some(native) = &plane {
                if !matches!(native.as_str(), "Top" | "Front" | "Right")
                    && !context
                        .seeds
                        .contains(&crate::reader::id("feature", native))
                {
                    return Err(
                        "tool: the datum plane must be earlier, resolved, and unsuppressed".into(),
                    );
                }
                if !matches!(native.as_str(), "Top" | "Front" | "Right")
                    && source
                        .dependencies
                        .get(tool)
                        .is_none_or(|p| p.get(native) != Some(native))
                {
                    return Err("tool: the selected datum plane is unresolved".into());
                }
                if !face {
                    let state = crate::reader::features::load(
                        context.topology,
                        source.ordinal,
                        source.record,
                    )?;
                    let ids = picks::ids(source, targets)?;
                    if ids.is_empty()
                        || ids
                            .iter()
                            .any(|id| !state.input.bodies.iter().any(|body| body == id))
                    {
                        return Err("targets: every body must resolve at the feature input".into());
                    }
                }
            }
            let retained = source.flag("keepTools")?;
            if !face && !retained && plane.is_none() {
                let ids = picks::ids(source, tool)?;
                let queries = crate::reader::rows(
                    crate::reader::features::parameter(source.record, tool)?,
                    "queries",
                )?;
                let non_solid = !ids.is_empty()
                    && (ids.iter().all(|id| context.states_sketch(id))
                        || queries.iter().all(|q| {
                            matches!(q["bodyType"].as_str(), Some("SHEET" | "WIRE"))
                                || matches!(
                                    q["entityType"].as_str(),
                                    Some("FACE" | "EDGE" | "PLANE" | "SKETCH")
                                )
                        }));
                if !non_solid {
                    let state = crate::reader::features::load(
                        context.topology,
                        source.ordinal,
                        source.record,
                    )
                    .map_err(|reason| format!("tool: {reason}"))?;
                    if ids.is_empty() {
                        return Err("tool: the split tool selection is empty".into());
                    }
                    state
                        .selection(
                            source.record,
                            tool,
                            crate::reader::topology::OperandKind::Face,
                        )
                        .map_err(|reason| format!("tool: {reason}"))?;
                    let target_ids = picks::ids(source, targets)?;
                    if target_ids.is_empty()
                        || target_ids
                            .iter()
                            .any(|id| !state.input.bodies.iter().any(|body| body == id))
                    {
                        return Err("targets: every body must resolve at the feature input".into());
                    }
                }
            }
            let kept = if crate::reader::features::parameter(source.record, "keepBothSides").is_ok()
                && !source.flag("keepBothSides")?
            {
                let front = crate::reader::features::parameter(source.record, "keepFront").is_ok()
                    && source.flag("keepFront")?;
                // The Onshape Front plane has the normal -Y, and `XzPlane` has +Y.
                let opposite = plane.as_deref() == Some("Front");
                Kept::Side {
                    side: super::Dimension::Literal(front == opposite),
                }
            } else {
                source.usage.ignore_false(&["keepFront"]);
                Kept::All { form: None }
            };
            let method = if face && plane.is_some() {
                source.usage.account(&[
                    "projectionType",
                    "directionQuery",
                    "useSketchPlaneDirection",
                ]);
                SplitMethod::Intersect
            } else if face {
                use cadmpeg_ir::design::options::ProjectionDirection;
                let projection = match source.tag("projectionType") {
                    Some("NORMAL_TO_TARGET") => ProjectionDirection::SurfaceNormal,
                    Some("DIRECTION") if source.flag("useSketchPlaneDirection")? => {
                        ProjectionDirection::SketchNormal
                    }
                    Some("DIRECTION") => {
                        use cadmpeg_ir::design::construction::{
                            Construction, ConstructionInput, InputReference,
                        };
                        ProjectionDirection::Along(Construction {
                            inputs: vec![ConstructionInput {
                                role: None,
                                reference: Some(InputReference::Picks(picks::selected_in(
                                    source,
                                    "directionQuery",
                                    context.state(source).as_deref(),
                                )?)),
                                value: None,
                                reversed: None,
                            }],
                            after: Vec::new(),
                            solution: None,
                            mode: None,
                            resolved: None,
                            resolved_in: std::collections::BTreeMap::new(),
                        })
                    }
                    None => return Err("split: FACE projectionType is absent".into()),
                    _ => return Err("split: unknown projectionType".into()),
                };
                SplitMethod::Project(Box::new(projection))
            } else {
                if source.tag("projectionType").is_some()
                    || source.flag("useSketchPlaneDirection")?
                    || crate::reader::features::parameter(source.record, "directionQuery")
                        .is_ok_and(|row| row["queries"].as_array().is_some_and(|q| !q.is_empty()))
                {
                    return Err(
                        "split: active PART projection controls have no intersection mapping"
                            .into(),
                    );
                }
                SplitMethod::Intersect
            };
            for key in ["useTrimmed", "keepToolSurfaces"] {
                if source.flag(key)? {
                    return Err(format!("split: active {key} has no exact split operation").into());
                }
            }
            source.usage.ignore_false(&["useSketchPlaneDirection"]);
            source.usage.ignore_empty_queries(&["directionQuery"]);
            Ok(FeatureOperation::Split(Box::new(Split {
                mode: SplitMode::ByTools {
                    targets: Some(picks::selected_in(
                        source,
                        targets,
                        context.state(source).as_deref(),
                    )?),
                    tools: if plane.is_some() {
                        SplitTool::Plane(Box::new(
                            picks::plane_construction(source, tool)?
                                .ok_or("tool: the selected datum plane is unresolved")?,
                        ))
                    } else {
                        SplitTool::Geometry {
                            tools: picks::selected_in(
                                source,
                                tool,
                                context.state(source).as_deref(),
                            )?,
                            extend: Some(if source.flag("extendToCompletion")? {
                                ToolExtension::Extended { method: None }
                            } else {
                                ToolExtension::Off
                            }),
                        }
                    },
                    method: Some(method),
                    kept: Some(kept),
                },
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })))
        }
        _ => Err("feature type is unresolved".into()),
    }
}
