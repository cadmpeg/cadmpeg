// SPDX-License-Identifier: Apache-2.0
use super::{picks, Context, FeatureOperation, OnshapeLossCode, Reading, Source, Value};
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

struct ToolQuery<'a> {
    query: &'a Value,
    leaves: Vec<Value>,
}

impl ToolQuery<'_> {
    fn non_solid_kind(&self) -> bool {
        matches!(
            self.query["entityType"].as_str(),
            Some("FACE" | "EDGE" | "PLANE" | "SKETCH")
        )
    }
}

const SHEET_OMITTED: &str = "the rollback states omit the sheet tool, also directly after the \
                             surface extrude that creates it; the sheet is read as present at \
                             the split";

enum SheetTool {
    Listed,
    Omitted,
}

fn extruded_sheet_creator(
    leaf: &Value,
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Option<usize> {
    if leaf["entityType"] != "BODY" || leaf["queryType"] != "SWEPT_BODY" {
        return None;
    }
    let [operation] = leaf["operationId"].as_array()?.as_slice() else {
        return None;
    };
    let native = operation.as_str()?.strip_suffix(".opExtrude")?;
    let id = crate::reader::id("feature", native);
    context.sources.features.iter().position(|candidate| {
        candidate.id == id
            && candidate.ordinal < source.ordinal
            && candidate.kind() == Some("extrude")
            && candidate.peek_tag("bodyType") == Some("SURFACE")
            && candidate.peek_tag("surfaceOperationType") == Some("NEW")
    })
}

fn sheet_tool(
    source: &Source<'_>,
    context: &Context<'_, '_>,
    ids: &[&str],
    queries: &[ToolQuery<'_>],
    input: &[String],
) -> Option<SheetTool> {
    if queries.is_empty() {
        return None;
    }
    let mut creators = Vec::new();
    for entry in queries {
        if entry.leaves.is_empty() {
            return None;
        }
        for leaf in &entry.leaves {
            creators.push(extruded_sheet_creator(leaf, source, context)?);
        }
    }
    let lists = |bodies: &[String], id: &str| bodies.iter().any(|body| body == id);
    let absent: Vec<_> = ids.iter().filter(|id| !lists(input, id)).collect();
    if absent.is_empty() {
        return Some(SheetTool::Listed);
    }
    creators
        .into_iter()
        .all(|index| {
            context.sources.features.get(index).is_some_and(|creator| {
                context.seeds.contains(&creator.id)
                    && creator.ordinal.checked_add(1).is_some_and(|after_ordinal| {
                        context
                            .topology
                            .input_state(after_ordinal, source.record)
                            .is_some_and(|after| absent.iter().all(|id| !lists(&after.bodies, id)))
                    })
            })
        })
        .then_some(SheetTool::Omitted)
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
            let operation = FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
                heal: Some(heal),
                ..DeleteFaces::new(picks::selected_in(
                    source,
                    "entities",
                    context.state(source).as_deref(),
                )?)
            }));
            Ok(operation)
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
            let tool_queries = if plane.is_none() {
                if let Ok(parameter) = crate::reader::features::parameter(source.record, tool) {
                    crate::reader::rows(parameter, "queries")?
                        .iter()
                        .map(|query| {
                            let leaves = crate::reader::query::resolved_leaves(query)?;
                            Ok::<_, crate::reader::refusal::Refusal>(ToolQuery { query, leaves })
                        })
                        .collect::<Reading<Vec<_>>>()?
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if plane.is_none() {
                for entry in &tool_queries {
                    for leaf in &entry.leaves {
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
                let non_solid = !ids.is_empty()
                    && (ids.iter().all(|id| context.states_sketch(id))
                        || tool_queries.iter().all(|entry| {
                            matches!(entry.query["bodyType"].as_str(), Some("SHEET" | "WIRE"))
                                || entry.non_solid_kind()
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
                    match sheet_tool(source, context, &ids, &tool_queries, &state.input.bodies) {
                        Some(SheetTool::Listed) => {}
                        Some(SheetTool::Omitted) => {
                            source.assume(OnshapeLossCode::SplitToolStateAssumed, SHEET_OMITTED);
                        }
                        None => {
                            state
                                .selection(
                                    source.record,
                                    tool,
                                    crate::reader::topology::OperandKind::Face,
                                )
                                .map_err(|reason| format!("tool: {reason}"))?;
                        }
                    }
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
                let stated = crate::reader::features::parameter(source.record, "keepFront").is_ok();
                let front = source.flag("keepFront")?;
                source.assume(
                    OnshapeLossCode::SplitSideAssumed,
                    if stated {
                        "the front side is read as the side the tool's oriented normal points to"
                    } else {
                        "an absent keepFront is read as false; the front side is read as the side the tool's oriented normal points to"
                    },
                );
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
                        let picks = picks::selected_in(
                            source,
                            "directionQuery",
                            context.state(source).as_deref(),
                        )?;
                        let input = ConstructionInput {
                            reference: Some(InputReference::Picks(picks)),
                            ..ConstructionInput::new()
                        };
                        ProjectionDirection::Along(Construction::new(vec![input], None))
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
            let operation = FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
                targets: Some(picks::selected_in(
                    source,
                    targets,
                    context.state(source).as_deref(),
                )?),
                tools: {
                    let picked =
                        picks::selected_in(source, tool, context.state(source).as_deref())?;
                    let extend = if plane.is_some() {
                        if SplitTool::sole_plane(&picked).is_none() {
                            return Err("tool: the selected datum plane is unresolved".into());
                        }
                        None
                    } else if source.flag("extendToCompletion")? {
                        Some(ToolExtension::Extended { method: None })
                    } else {
                        Some(ToolExtension::Off)
                    };
                    SplitTool::of(picked, extend)
                },
                method: Some(method),
                kept: Some(kept),
            })));
            let consumed: Vec<String> = if !face && !retained {
                tool_queries
                    .iter()
                    .filter(|entry| {
                        (matches!(entry.query["bodyType"].as_str(), Some("SHEET" | "WIRE"))
                            || (!entry.leaves.is_empty()
                                && entry.leaves.iter().all(|leaf| {
                                    extruded_sheet_creator(leaf, source, context).is_some()
                                })))
                            && !entry.non_solid_kind()
                    })
                    .flat_map(|entry| {
                        entry.query["deterministicIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                    })
                    .filter_map(Value::as_str)
                    .filter(|id| !context.states_sketch(id))
                    .map(str::to_owned)
                    .collect()
            } else {
                Vec::new()
            };
            if !consumed.is_empty() {
                source.assume(
                    OnshapeLossCode::SplitConsumedToolRetained,
                    format!(
                        "split retains sheet or wire body tools consumed by the source: {}",
                        consumed.join(", ")
                    ),
                );
            }
            Ok(operation)
        }
        _ => Err("feature type is unresolved".into()),
    }
}
