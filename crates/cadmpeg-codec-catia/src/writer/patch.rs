// SPDX-License-Identifier: Apache-2.0
//! Patch literal lengths only at their original entity and invalidate their consumer.

use crate::native::entity_record::{CatiaEntityRecord, COMPACT_PREFIX_STALE_FLAG};
use crate::native::feature_tree::{feature_container_id, BODY_CLASSES};
use crate::native::CatiaObjectGraph;
use crate::CatiaCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::admitted;
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::CadIr;

pub(super) fn literal(parameter: &DesignParameter) -> Option<f64> {
    let ParameterDefinition::Expression(Expression::Neutral(expr)) = &parameter.definition else {
        return None;
    };
    let (value, unit) = expr.0.as_literal()?;
    (unit.symbol() == Some(UnitSymbol::Mm) && value > 0.0).then_some(value)
}

fn consumer<'a>(
    ir: &CadIr,
    parameter: &DesignParameter,
    records: &'a [CatiaEntityRecord],
    graph: &CatiaObjectGraph,
    bytes: &mut [u8],
) -> Option<&'a CatiaEntityRecord> {
    let ParameterOwner::Feature(owner) = parameter.owner.as_ref()? else {
        return None;
    };
    let feature = ir.design.features.iter().find(|f| &f.id == owner)?;
    let object = feature.native_ref.as_ref()?.as_str();
    let mut members = records.iter().filter(|r| r.object_graph == graph.id);
    match &feature.definition.operation {
        FeatureOperation::Extrude(extrude) => {
            let Span::Between { start, end } = extrude.span.as_ref()? else {
                return None;
            };
            let record = members.find(|r| r.object_record == object)?;
            let bound = [start, end].into_iter().any(|limit| {
                let Limit::Amount(Dimension::Parameter(id)) = limit.as_ref() else {
                    return false;
                };
                id == &parameter.id
            });
            (bound
                && matches!(
                    record.compact_class.as_ref()?.name.as_str(),
                    "Pad" | "Pocket"
                ))
            .then_some(record)
        }
        FeatureOperation::Sketch(sketch) => {
            let record = members.find(|r| {
                r.compact_class
                    .as_ref()
                    .is_some_and(|c| crate::classes::is_sketch(&c.name))
                    && crate::native::design_object_id(graph.byte_offset, r.entity_id) == object
            })?;
            mark_stale(bytes, record)?;
            let mut constraints = ir.design.sketch_constraints.iter().filter(|constraint| {
                let SketchRelation::Radial {
                    measure: RadialMeasure::Radius,
                    value: Dimension::Parameter(id),
                    ..
                } = &constraint.relation
                else {
                    return false;
                };
                &constraint.sketch == sketch && id == &parameter.id
            });
            let id = constraints.next()?.native_ref.as_ref()?.as_str();
            if constraints.next().is_some() {
                return None;
            }
            records.iter().find(|r| {
                r.id == id
                    && r.object_graph == record.object_graph
                    && r.compact_class
                        .as_ref()
                        .is_some_and(|c| c.name == "ConstraintDYS")
            })
        }
        _ => None,
    }
}

fn mark_stale(bytes: &mut [u8], record: &CatiaEntityRecord) -> Option<()> {
    let prefix = record.definition_prefix();
    crate::wire::tokens::compact_prefix(prefix, 0)?;
    let mut frame = crate::wire::source_frame::framed(
        View::over_retained(bytes),
        record.byte_offset,
        record.byte_len()?,
        5,
    )?;
    if frame.u8()? != record.lead || frame.array::<2>()? != [0x7c, 6] {
        return None;
    }
    frame.u32_le()?;
    let at = frame
        .position()
        .checked_add(crate::layout::compact_definition_prefix_header::FLAGS)?;
    let flags = bytes.get_mut(at)?;
    *flags |= COMPACT_PREFIX_STALE_FLAG;
    Some(())
}

fn replace(bytes: &mut [u8], record: &CatiaEntityRecord, old: f64, new: f64) -> Option<()> {
    if record.lead != 2 || record.compact_class.as_ref()?.name != "LENGTH" {
        return None;
    }
    let suffix = record.record_suffix();
    let end = usize::try_from(record.byte_offset.checked_add(record.byte_len()?)?).ok()?;
    let target = bytes.get_mut(end.checked_sub(suffix.len())?..end)?;
    if target != suffix {
        return None;
    }
    let [0x84, 0x96, 0x82, _, 0xe6, value @ .., 0x81, _] = target else {
        return None;
    };
    if value != old.to_le_bytes() {
        return None;
    }
    value.copy_from_slice(&new.to_le_bytes());
    Some(())
}

fn body_record<'a>(
    ir: &CadIr,
    parameter: &DesignParameter,
    records: &'a [CatiaEntityRecord],
    graph: &CatiaObjectGraph,
) -> Option<&'a CatiaEntityRecord> {
    let ParameterOwner::Feature(feature) = parameter.owner.as_ref()? else {
        return None;
    };
    let member = Member::Feature(feature.clone());
    let container = ir.design.containers.iter().find(|container| {
        matches!(container, Container::Ordered {kind: OrderedKind::Body, members, ..} if members.contains(&member))
    })?;
    records.iter().find(|r| {
        if r.object_graph != graph.id
            || !r
                .compact_class
                .as_ref()
                .is_some_and(|class| BODY_CLASSES.contains(&class.name.as_str()))
        {
            return false;
        }
        let id = feature_container_id(graph.byte_offset, r.entity_id);
        crate::ids::neutral_container_id(&id).is_ok_and(|id| &id == container.id())
    })
}

pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    root: View<'_>,
) -> Result<Option<Vec<u8>>, CodecError> {
    let arena = DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        let original = admitted(
            ctx,
            crate::decode::decode(ctx, token, root)?,
            <CatiaCodec as CodecBackend>::FORMAT,
        )?;
        let (mut before, _, _) = original.into_parts();
        let Some(namespace) = before.native.own(token) else {
            return Ok(None);
        };
        let records = namespace.arena_as_for_decode::<CatiaEntityRecord>(ctx, "entity_records")?;
        let graphs = namespace.arena_as_for_decode::<CatiaObjectGraph>(ctx, "object_graphs")?;
        let mut edits = Vec::new();
        let mut bytes = root.window().to_vec();
        for (base, edited) in before.design.parameters.iter().zip(&ir.design.parameters) {
            if base.definition == edited.definition {
                continue;
            }
            let Some((old, new)) = literal(base).zip(literal(edited)) else {
                return Ok(None);
            };
            let Some(param) = records.iter().find(|r| {
                base.native_ref
                    .as_ref()
                    .is_some_and(|id| id.as_str() == r.id)
            }) else {
                return Ok(None);
            };
            let Some(graph) = graphs.iter().find(|g| g.id == param.object_graph) else {
                return Ok(None);
            };
            let Some(owner) = consumer(&before, base, &records, graph, &mut bytes) else {
                return Ok(None);
            };
            if param.object_graph != owner.object_graph
                || !param.id.starts_with("catia:outer:")
                || replace(&mut bytes, param, old, new).is_none()
                || mark_stale(&mut bytes, owner).is_none()
            {
                return Ok(None);
            }
            let Some(body) = body_record(&before, base, &records, graph) else {
                return Ok(None);
            };
            if mark_stale(&mut bytes, body).is_none() {
                return Ok(None);
            }
            let ParameterDefinition::Expression(expr) = &edited.definition else {
                return Ok(None);
            };
            edits.push((base.id.clone(), expr.clone()));
        }
        // Reproduce the entire edited document, including stale evaluations, before
        // accepting the patch. This also catches edits outside the parameter list.
        if edits.is_empty()
            || !cadmpeg_lower::edits::replay_expressions(&mut before, edits)?.is_empty()
            || &before != ir
        {
            return Ok(None);
        }
        Ok(Some(bytes))
    })
}
