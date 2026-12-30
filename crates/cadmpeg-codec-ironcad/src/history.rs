// SPDX-License-Identifier: Apache-2.0
//! The feature history of the parts (`ironcad.md` §6.3).
//!
//! A sweep is typed only where the kernel record of its feature is the solid
//! that the stored profile and extent bound, and where the stored placement
//! puts that solid on faces of the part result. Its kernel record then is the
//! body of the feature. Every other shape keeps its place, its name, and its
//! family, and its kernel record stays retained.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_asm::brep::identity_rewrite::Qualifier;
use cadmpeg_asm::brep::transfer::transfer_typed;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec_id;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, NativeOptions, ProfileRef, SolidOutput,
};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, StateRef};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector2, UnitVector3};
use cadmpeg_ir::transform::Transform;

use crate::container::BREP_DATA;
use crate::feature_objects::{FeatureObject, RecordKey, Shape, SpecialSweep};
use crate::loss::IronCadLossCode;
use crate::sweep::{BodyFaces, Boundary, Curve, End, Extent, Segment, Swept};
use crate::{acis, kernel, parasolid};

const FILLET: i32 = 3;
const CHAMFER: i32 = 4;

/// A kernel record that is no part result.
pub(crate) struct FeatureRecord<'a> {
    pub(crate) ordinal: usize,
    /// Names the record in a loss.
    pub(crate) carrier: String,
    pub(crate) bytes: View<'a>,
    pub(crate) key: Option<RecordKey>,
    pub(crate) kernel: FeatureKernel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureKernel {
    AcisBinary,
    AcisText,
    Parasolid,
}

/// The shapes of one part, in stored order.
pub(crate) struct PartShapes {
    /// The key of the product definition of the part.
    pub(crate) definition: ProductDefinitionId,
    pub(crate) result: usize,
    pub(crate) shapes: Vec<FeatureObject>,
}

/// A shape that its kernel record and the part result confirm.
struct Verified {
    records: Vec<usize>,
    /// The shape of the part that defines the solid: this one, or the one that
    /// it repeats.
    source: usize,
    placement: Transform,
    /// The faces of the solid in the part frame.
    boundary: Boundary,
    tool: Tool,
}

/// What a feature record decodes to.
struct Tool {
    geometry: Topology,
    attributes: Vec<SourceAttribute>,
    /// The decode leaves native records without a neutral form.
    leaves_native: bool,
}

/// What the history holds of a feature record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// All that the record decodes to.
    All,
    /// The solid. The record can hold other content, for example the
    /// attributes of a solid that the part result repeats.
    Solid,
}

struct PartHistory<'a> {
    part: &'a PartShapes,
    bodies: Vec<BodyId>,
    /// The confirmed solid of each shape.
    verified: Vec<Option<Verified>>,
}

/// States the history of each part, and returns what it
/// holds of the records, by their ordinals.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    parts: &[PartShapes],
    records: &[FeatureRecord<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<usize, Held>, CodecError> {
    if ctx.depth() < DecodeDepth::Design || parts.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut by_key: HashMap<RecordKey, Vec<usize>> = HashMap::new();
    for (at, record) in records.iter().enumerate() {
        if let Some(key) = record.key {
            by_key.entry(key).or_default().push(at);
        }
    }
    let settled = project_layer(ctx, &codec_id!("ironcad"), ir, losses, |ir, losses| {
        let mut histories = Vec::new();
        let faces = BodyFaces::new(&ir.geometry);
        for part in parts {
            let ids: BTreeSet<u32> = part.shapes.iter().map(|shape| shape.id).collect();
            let definition = ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == part.definition);
            let Some(definition) = definition.filter(|_| ids.len() == part.shapes.len()) else {
                continue;
            };
            let bodies = definition.bodies.clone();
            let result = PartResult {
                faces: &faces,
                bodies: &bodies,
            };
            let mut verified: Vec<Option<Verified>> = Vec::with_capacity(part.shapes.len());
            for (at, shape) in part.shapes.iter().enumerate() {
                let matched = shape.record.and_then(|key| by_key.remove(&key));
                let entry = match (matched.as_deref(), &shape.shape) {
                    (
                        Some(&[outer_at, inner_at]),
                        Shape::Sweep {
                            special: Some(SpecialSweep::Hollow { removes, .. }),
                            ..
                        },
                    ) => verify_hollow(
                        ctx,
                        at,
                        shape,
                        *removes,
                        [outer_at, inner_at],
                        records,
                        &result,
                    )?,
                    (Some(&[record]), _) => {
                        verify(ctx, part, [at, at], (record, records), &result)?
                    }
                    _ => None,
                };
                verified.push(entry);
            }
            let linkable: HashMap<u32, (usize, usize)> = part
                .shapes
                .iter()
                .zip(&verified)
                .enumerate()
                .filter(|(_, (shape, _))| can_link(shape))
                .filter_map(|(at, (shape, verified))| {
                    Some((shape.id, (at, *verified.as_ref()?.records.first()?)))
                })
                .collect();
            for (at, shape) in part.shapes.iter().enumerate() {
                let source = shape.source.and_then(|source| linkable.get(&source));
                if let Some(&(source, record)) = source {
                    verified[at] = verify(ctx, part, [at, source], (record, records), &result)?;
                }
            }
            confirm_whole_part(ctx, part, &mut verified, &result)?;
            histories.push(PartHistory {
                part,
                bodies,
                verified,
            });
        }
        let mut settled = BTreeMap::new();
        for history in histories {
            state(ctx, ir, history, records, &mut settled, losses)?;
        }
        Ok(settled)
    })?;
    Ok(settled.unwrap_or_default())
}

/// The solid of a part.
struct PartResult<'a> {
    faces: &'a BodyFaces<'a>,
    bodies: &'a [BodyId],
}

/// Drops a first shape that removes material, since there is none, and the
/// one shape of a part where it is not the complete part result.
fn confirm_whole_part(
    ctx: &DecodeContext<'_>,
    part: &PartShapes,
    verified: &mut [Option<Verified>],
    result: &PartResult<'_>,
) -> Result<(), CodecError> {
    let Some(first) = verified.first_mut() else {
        return Ok(());
    };
    let removes = first
        .as_ref()
        .is_some_and(|first| match &part.shapes[first.source].shape {
            Shape::Sweep {
                swept: Some(swept), ..
            } => swept.removes,
            Shape::Sweep {
                special:
                    Some(SpecialSweep::UpToFace { removes } | SpecialSweep::Hollow { removes, .. }),
                ..
            } => *removes,
            Shape::Loft {
                removes: Some(removes),
            } => *removes,
            Shape::Shell { .. } => true,
            _ => false,
        });
    let is_hollow = first.as_ref().is_some_and(|first| {
        matches!(
            part.shapes[first.source].shape,
            Shape::Sweep {
                special: Some(SpecialSweep::Hollow { .. }),
                ..
            }
        )
    });
    let complete = match first.as_ref() {
        Some(first) => first.boundary.covers(ctx, result.faces, result.bodies)?,
        None => false,
    };
    if removes || (part.shapes.len() == 1 && !is_hollow && !complete) {
        *first = None;
    }
    Ok(())
}

fn can_link(shape: &FeatureObject) -> bool {
    swept(shape).is_some() || matches!(shape.shape, Shape::Loft { removes: Some(_) })
}

fn swept(shape: &FeatureObject) -> Option<&Swept> {
    match &shape.shape {
        Shape::Sweep { swept, .. } => swept.as_ref(),
        Shape::EdgeTreatment { .. }
        | Shape::Loft { .. }
        | Shape::Shell { .. }
        | Shape::Part
        | Shape::Other => None,
    }
}

/// Compares the shape `at`, which the shape `source` and `record` define, with
/// the part result.
fn verify(
    ctx: &DecodeContext<'_>,
    part: &PartShapes,
    [at, source]: [usize; 2],
    (record_at, records): (usize, &[FeatureRecord<'_>]),
    result: &PartResult<'_>,
) -> Result<Option<Verified>, CodecError> {
    let record = &records[record_at];
    let (shape, definition) = (&part.shapes[at], &part.shapes[source]);
    let swept = swept(definition);
    let known_solid = match &definition.shape {
        Shape::Part => Some(None),
        Shape::Sweep {
            special: Some(SpecialSweep::UpToFace { removes }),
            ..
        }
        | Shape::Loft {
            removes: Some(removes),
        } => Some(Some(*removes)),
        Shape::Shell { thickness: Some(_) } if at != 0 => Some(Some(true)),
        _ => None,
    };
    let Some(placement) = shape
        .placement
        .filter(|_| swept.is_some() || known_solid.is_some())
    else {
        return Ok(None);
    };
    let namespace = if at == source {
        format!("record-{}", record.ordinal)
    } else {
        format!("record-{}-shape-{}", record.ordinal, shape.id)
    };
    let Some(mut tool) = ctx
        .run_part(|| tool(ctx, record, &namespace))?
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    let boundary = match swept {
        Some(swept) => match swept.boundary(&tool.geometry) {
            Some(boundary) if boundary.bounds(ctx, &tool.geometry)? => Some(boundary),
            _ => None,
        },
        None => Boundary::of_solid(ctx, &tool.geometry)?,
    };
    let Some(boundary) = boundary.and_then(|boundary| boundary.placed(placement)) else {
        return Ok(None);
    };
    let PartResult { faces, bodies } = *result;
    let on_part = match swept {
        Some(swept) => boundary.meets(ctx, faces, bodies, swept.removes)?,
        None => match known_solid.flatten() {
            Some(removes) => boundary.meets(ctx, faces, bodies, removes)?,
            None => {
                boundary.meets(ctx, faces, bodies, false)?
                    || (at != 0 && boundary.meets(ctx, faces, bodies, true)?)
            }
        },
    };
    if !on_part || !boundary.goes_through(faces, bodies) {
        return Ok(None);
    }
    for body in &mut tool.geometry.bodies {
        let own = body.transform.unwrap_or_default();
        body.transform = Some(placement.compose(own).map_err(CodecError::malformed)?);
    }
    Ok(Some(Verified {
        records: vec![record_at],
        source,
        placement,
        boundary,
        tool,
    }))
}

/// Verifies a two-stream hollow sweep record whose first stream is the outer
/// solid and whose second stream is the inner cavity solid.
fn verify_hollow(
    ctx: &DecodeContext<'_>,
    at: usize,
    shape: &FeatureObject,
    removes: bool,
    [outer_at, inner_at]: [usize; 2],
    records: &[FeatureRecord<'_>],
    result: &PartResult<'_>,
) -> Result<Option<Verified>, CodecError> {
    let Some(placement) = shape.placement else {
        return Ok(None);
    };
    let outer_rec = &records[outer_at];
    let inner_rec = &records[inner_at];
    let Some(mut outer) = ctx
        .run_part(|| tool(ctx, outer_rec, &format!("record-{}", outer_rec.ordinal)))?
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    let Some(mut inner) = ctx
        .run_part(|| tool(ctx, inner_rec, &format!("record-{}", inner_rec.ordinal)))?
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    let Some(outer_boundary) =
        Boundary::of_solid(ctx, &outer.geometry)?.and_then(|boundary| boundary.placed(placement))
    else {
        return Ok(None);
    };
    let Some(inner_boundary) =
        Boundary::of_solid(ctx, &inner.geometry)?.and_then(|boundary| boundary.placed(placement))
    else {
        return Ok(None);
    };
    let PartResult { faces, bodies } = *result;
    if !outer_boundary.meets(ctx, faces, bodies, removes)?
        || !inner_boundary.meets(ctx, faces, bodies, !removes)?
    {
        return Ok(None);
    }
    for body in outer
        .geometry
        .bodies
        .iter_mut()
        .chain(&mut inner.geometry.bodies)
    {
        let own = body.transform.unwrap_or_default();
        body.transform = Some(placement.compose(own).map_err(CodecError::malformed)?);
    }
    outer.geometry.append(inner.geometry);
    outer.attributes.extend(inner.attributes);
    outer.leaves_native |= inner.leaves_native;
    Ok(Some(Verified {
        records: vec![outer_at, inner_at],
        source: at,
        placement,
        boundary: outer_boundary,
        tool: outer,
    }))
}

/// The content of a feature record, where its decode states no loss.
fn tool(
    ctx: &DecodeContext<'_>,
    record: &FeatureRecord<'_>,
    namespace: &str,
) -> Result<Option<Tool>, CodecError> {
    let stream = format!("{BREP_DATA}/record-{}", record.ordinal);
    let brep = match record.kernel {
        FeatureKernel::Parasolid => {
            let decoded = parasolid::decode(ctx, record.bytes, &stream)?;
            if !(decoded.losses.is_empty() && decoded.given_up.is_empty()) {
                return Ok(None);
            }
            let decoded = parasolid::qualify(ctx, decoded, Some(namespace))?;
            return Ok(Some(Tool {
                geometry: decoded.geometry,
                attributes: decoded.attributes,
                leaves_native: !decoded.unknowns.is_empty(),
            }));
        }
        FeatureKernel::AcisBinary => {
            let header = kernel::acis_header(record.bytes).map_err(CodecError::malformed)?;
            let decoded = acis::decode(ctx, record.bytes, &header, &stream)
                .map_err(|failure| failure.error)?;
            (decoded.unread.is_none() && decoded.extensions.is_none()).then_some(decoded.brep)
        }
        FeatureKernel::AcisText => {
            let decoded =
                acis::decode_text(ctx, record.bytes, &stream).map_err(|failure| failure.error)?;
            (decoded.unread.is_none() && decoded.extensions.is_none()).then_some(decoded.brep)
        }
    };
    let Some(brep) = brep.filter(|brep| brep.withheld.is_empty()) else {
        return Ok(None);
    };
    let brep = Qualifier::new(acis::ID_FORMAT, namespace).qualify(ctx, brep)?;
    let mut scratch = CadIr::empty();
    let (_, remainder) = transfer_typed(ctx, &mut scratch, brep)?;
    Ok(remainder.losses().is_empty().then_some(Tool {
        geometry: scratch.geometry,
        attributes: scratch.model.attributes,
        leaves_native: !remainder.unknowns.is_empty(),
    }))
}

fn key(part: &PartShapes, shape: &FeatureObject) -> IdentityKey {
    IdentityKey::from(u64_from_index(part.result)).dash(shape.id)
}

fn feature_id(key: IdentityKey) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("ironcad", "design", "feature"),
        key,
    )
}

fn sketch_owner(part: &PartShapes, shape: &FeatureObject) -> FeatureId {
    feature_id(key(part, shape).dash(cadmpeg_ir::identity_key!("sketch")))
}

fn unstated(what: &str) -> CodecError {
    CodecError::malformed(format_args!("a verified sweep has no {what}"))
}

fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    history: PartHistory<'_>,
    records: &[FeatureRecord<'_>],
    settled: &mut BTreeMap<usize, Held>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let PartHistory {
        part,
        bodies,
        verified,
    } = history;
    if part.shapes.is_empty() {
        return Ok(());
    }
    let feature_entities = u64_from_index(part.shapes.len())
        .checked_mul(2)
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| CodecError::Malformed("IronCAD feature entity count overflows".into()))?;
    ctx.charge_entities(feature_entities, "IronCAD part features")?;
    let whole = part.shapes.len() == 1;
    let mut members = Vec::new();
    let mut empty = cadmpeg_core::body_count::EmptyBefore::Empty;
    for (at, (shape, verified)) in part.shapes.iter().zip(verified).enumerate() {
        let before = empty;
        let id = feature_id(key(part, shape));
        let step_effect = if verified.is_some() {
            cadmpeg_core::body_count::BodyEffect::InPlace
        } else {
            cadmpeg_core::body_count::BodyEffect::Unknown
        };
        let operation = match verified {
            Some(verified) => {
                let is_hollow = matches!(
                    part.shapes[at].shape,
                    Shape::Sweep {
                        special: Some(SpecialSweep::Hollow { .. }),
                        ..
                    }
                );
                let operation = match swept(&part.shapes[verified.source]) {
                    Some(swept) => {
                        let sketch = sketch(ctx, ir, part, shape, swept, verified.placement)?;
                        members.push(Member::Feature(sketch_owner(part, shape)));
                        let boolean = match (swept.removes, before) {
                            (true, _) => Boolean::Apply {
                                op: BooleanOp::Cut,
                                targets: None,
                            },
                            (false, cadmpeg_core::body_count::EmptyBefore::Empty) => {
                                Boolean::NewBody
                            }
                            (false, _) => Boolean::Apply {
                                op: BooleanOp::Join,
                                targets: None,
                            },
                        };
                        operation(swept, verified.placement, sketch, boolean)?
                    }
                    None if at == 0 && !is_hollow => FeatureOperation::Stored {
                        bodies: Some(if whole {
                            bodies.clone()
                        } else {
                            let solid = verified.tool.geometry.bodies.iter();
                            solid.map(|body| body.id.clone()).collect()
                        }),
                        tessellations: Vec::new(),
                        origin: StoredOrigin::Base {},
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    },
                    None => native_operation(&part.shapes[verified.source].shape)?,
                };
                let first_record = &records[verified.records[0]];
                let repeats = verified.source != at;
                let mut held = if (whole && !is_hollow) || verified.tool.leaves_native {
                    Held::Solid
                } else {
                    Held::All
                };
                // The current state holds the solid of a non-hollow part of one
                // shape; a hollow sweep stores its separate outer and inner
                // tool solids even when it is the only shape.
                if !whole || is_hollow {
                    let of = if at == 0 && !is_hollow {
                        Evaluated::State(Position::After(Member::Feature(id.clone())))
                    } else {
                        Evaluated::Tool(id.clone())
                    };
                    let (stated, unstated): (Vec<_>, Vec<_>) = verified
                        .tool
                        .attributes
                        .into_iter()
                        .partition(|attribute| in_a_state(&attribute.target.entity));
                    if !(unstated.is_empty() || repeats) {
                        held = Held::Solid;
                        losses.push(IronCadLossCode::ParasolidAttributeUnresolved.note(format!(
                            "{}: {} attributes of the feature solid have an owner that a stored \
                             state does not name; the kernel record is retained",
                            first_record.carrier,
                            unstated.len()
                        )));
                    }
                    for mut attribute in stated {
                        attribute.target.state = Some(StateRef::new(of.clone()));
                        ir.model.attributes.push(attribute);
                    }
                    ir.design.evaluations.push(Evaluation {
                        content: Some(StateContent {
                            base: StateBase::Empty,
                            delta: StateDelta {
                                records: verified.tool.geometry,
                                ..StateDelta::default()
                            },
                        }),
                        ..Evaluation::new(
                            EvaluationId::mint(format!(
                                "ironcad:design:evaluation#{}",
                                key(part, shape).as_str()
                            ))
                            .map_err(CodecError::malformed)?,
                            part.definition.clone(),
                            of,
                            EvaluationStatus::Current,
                        )
                    });
                }
                if !repeats {
                    for record_at in verified.records {
                        settled.insert(records[record_at].ordinal, held);
                    }
                }
                operation
            }
            None => native_operation(&shape.shape)?,
        };
        members.push(Member::Feature(id.clone()));
        ir.design
            .features
            .push(feature(id, Some(&shape.name), operation));
        empty = empty.after(step_effect);
    }
    let container = ContainerId::mint(format!("ironcad:design:container#{}", part.result))
        .map_err(CodecError::malformed)?;
    let mut scope = DesignScope {
        roots: vec![container.clone()],
        current: vec![CurrentState {
            bodies,
            ..CurrentState::new(
                Position::After(Member::Container(container.clone())),
                EvaluationStatus::Current,
            )
        }],
        ..DesignScope::new(part.definition.clone())
    };
    ir.design.containers.push(Container::Ordered {
        id: container,
        name: None,
        kind: OrderedKind::Body,
        members,
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    scope.unproduced = ir.unproduced_bodies(&scope);
    ir.design.scopes.push(scope);
    Ok(())
}

/// Whether a target of a stored state can name `entity`.
const fn in_a_state(entity: &AttributeTarget) -> bool {
    matches!(
        entity,
        AttributeTarget::Body(_)
            | AttributeTarget::Face(_)
            | AttributeTarget::Coedge(_)
            | AttributeTarget::Edge(_)
            | AttributeTarget::Vertex(_)
    )
}

fn feature(id: FeatureId, name: Option<&str>, operation: FeatureOperation) -> Feature {
    Feature {
        name: name.filter(|name| !name.is_empty()).map(str::to_owned),
        ..Feature::new(id, FeatureDefinition::new(operation))
    }
}

fn native_operation(shape: &Shape) -> Result<FeatureOperation, CodecError> {
    let name = |name: &str| {
        CodecName::new(&codec_id!("ironcad"), name)
            .ok_or_else(|| CodecError::malformed("an IronCAD shape kind has no name"))
    };
    Ok(match shape {
        Shape::Sweep {
            revolved, special, ..
        } => {
            let family = if *revolved {
                OperationFamily::Revolve
            } else {
                OperationFamily::Extrude
            };
            let mut native_options = NativeOptions::new();
            match special {
                Some(SpecialSweep::UpToFace { removes }) => {
                    native_options.insert(
                        name("removes")?,
                        NativeOption::Bool(Dimension::Literal(*removes)),
                    );
                    native_options.insert(
                        name("end_up_to_face")?,
                        NativeOption::Bool(Dimension::Literal(true)),
                    );
                }
                Some(SpecialSweep::Hollow { removes, thickness }) => {
                    native_options.insert(
                        name("removes")?,
                        NativeOption::Bool(Dimension::Literal(*removes)),
                    );
                    if let Some(thickness) = Length::new(*thickness) {
                        native_options.insert(
                            name("thickness")?,
                            NativeOption::Length(Dimension::Literal(thickness)),
                        );
                    }
                }
                None => {}
            }
            FeatureOperation::Unresolved {
                family,
                native_options,
                source_settings: NativeOptions::new(),
            }
        }
        Shape::EdgeTreatment { kind, sizes } => {
            let mut native_options = NativeOptions::new();
            for (key, size) in ["size_1", "size_2"].into_iter().zip(sizes) {
                if let Some(size) = size.and_then(Length::new) {
                    native_options
                        .insert(name(key)?, NativeOption::Length(Dimension::Literal(size)));
                }
            }
            let family = match *kind {
                Some(FILLET) => Some(OperationFamily::Fillet),
                Some(CHAMFER) => Some(OperationFamily::Chamfer),
                _ => None,
            };
            match family {
                Some(family) => FeatureOperation::Unresolved {
                    family,
                    native_options,
                    source_settings: NativeOptions::new(),
                },
                None => FeatureOperation::Native {
                    kind: name("edge_treatment")?,
                    marker: None,
                    geometry: None,
                    native_options,
                    source_settings: NativeOptions::new(),
                },
            }
        }
        Shape::Loft { removes } => {
            let mut native_options = NativeOptions::new();
            if let Some(removes) = *removes {
                native_options.insert(
                    name("removes")?,
                    NativeOption::Bool(Dimension::Literal(removes)),
                );
            }
            FeatureOperation::Unresolved {
                family: OperationFamily::Loft,
                native_options,
                source_settings: NativeOptions::new(),
            }
        }
        Shape::Shell { thickness } => {
            let mut native_options = NativeOptions::new();
            if let Some(thickness) = thickness.and_then(Length::new) {
                native_options.insert(
                    name("thickness")?,
                    NativeOption::Length(Dimension::Literal(thickness)),
                );
            }
            FeatureOperation::Unresolved {
                family: OperationFamily::Shell,
                native_options,
                source_settings: NativeOptions::new(),
            }
        }
        Shape::Part => FeatureOperation::native(name("part")?),
        Shape::Other => FeatureOperation::native(name("shape")?),
    })
}

/// States the profile of `shape` and the feature that owns it.
fn sketch(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    part: &PartShapes,
    shape: &FeatureObject,
    swept: &Swept,
    placement: Transform,
) -> Result<SketchId, CodecError> {
    let owner = sketch_owner(part, shape);
    let id = SketchId::compose(
        &cadmpeg_ir::identity_namespace!("ironcad", "design", "sketch"),
        key(part, shape),
    );
    let mut frame = placement
        .compose(swept.profile.frame)
        .map_err(CodecError::malformed)?;
    let mirrored = !frame.is_proper_rigid();
    if mirrored {
        let mut rows = frame.affine_rows();
        for row in &mut rows {
            row[0] = -row[0];
        }
        frame = Transform::affine(rows).ok_or_else(|| unstated("profile frame"))?;
    }
    let frame = FrameValue::from_transform(&frame).ok_or_else(|| unstated("profile frame"))?;
    ir.design.sketches.push(Sketch::new(
        id.clone(),
        owner.clone(),
        SketchPlane::Placed(Box::new(Construction {
            resolved: Some(frame),
            ..Construction::default()
        })),
        SketchSolve::new(EvaluationStatus::Current),
    ));
    ir.design
        .features
        .push(feature(owner, None, FeatureOperation::Sketch(id.clone())));
    let mut entities = Vec::new();
    for curve in &swept.profile.curves {
        match curve {
            Curve::Circle {
                center,
                radius,
                construction,
            } => entities.push((
                PlanarCurve::Circle {
                    center: point(maybe_mirror(*center, mirrored))?,
                    radius: positive(*radius)?,
                },
                *construction,
            )),
            Curve::Construction {
                points: [through, to],
            } => entities.push((
                PlanarCurve::InfiniteLine {
                    through: point(maybe_mirror(*through, mirrored))?,
                    direction: direction(
                        maybe_mirror(*through, mirrored),
                        maybe_mirror(*to, mirrored),
                    )
                    .ok_or_else(|| unstated("construction line direction"))?,
                },
                true,
            )),
            Curve::Chain(chain) => {
                for segment in &chain.segments {
                    entities.push((segment_curve(segment, mirrored)?, !chain.is_closed()));
                }
            }
        }
    }
    ctx.charge_entities(u64_from_index(entities.len()), "IronCAD profile curves")?;
    for (at, (curve, construction)) in entities.into_iter().enumerate() {
        ir.design.sketch_entities.push(SketchEntity::<Planar> {
            construction: Some(construction),
            ..SketchEntity::<Planar>::new(
                SketchEntityId::compose(
                    &cadmpeg_ir::identity_namespace!("ironcad", "design", "sketch-entity"),
                    key(part, shape).dash(u64_from_index(at)),
                ),
                id.clone(),
                EntityDefinition::Free(curve),
            )
        });
    }
    Ok(id)
}

fn point([u, v]: [f64; 2]) -> Result<FinitePoint2, CodecError> {
    FinitePoint2::new(Point2 { u, v }).ok_or_else(|| unstated("finite profile point"))
}

fn direction(from: [f64; 2], to: [f64; 2]) -> Option<UnitVector2> {
    let [x, y] = [to[0] - from[0], to[1] - from[1]];
    let length = x.portable_hypot(y);
    UnitVector2::new([x / length, y / length])
}

fn positive(value: f64) -> Result<PositiveLength, CodecError> {
    PositiveLength::new(value).ok_or_else(|| unstated("positive radius"))
}

fn maybe_mirror([u, v]: [f64; 2], mirrored: bool) -> [f64; 2] {
    if mirrored {
        [-u, v]
    } else {
        [u, v]
    }
}

fn segment_curve(segment: &Segment, mirrored: bool) -> Result<PlanarCurve, CodecError> {
    let Some(arc) = segment.arc() else {
        return Ok(PlanarCurve::Line {
            start: point(maybe_mirror(segment.start, mirrored))?,
            end: point(maybe_mirror(segment.end, mirrored))?,
        });
    };
    let [start, end] = arc.counterclockwise();
    let [start, end] = if mirrored {
        [std::f64::consts::PI - end, std::f64::consts::PI - start]
    } else {
        [start, end]
    };
    let [start, end] = [start, end].map(Angle::new);
    let angle = |angle: Option<Angle>| angle.ok_or_else(|| unstated("finite arc angle"));
    Ok(PlanarCurve::Arc {
        center: point(maybe_mirror(arc.center, mirrored))?,
        radius: positive(arc.radius)?,
        start: angle(start)?,
        end: angle(end)?,
    })
}

fn operation(
    swept: &Swept,
    placement: Transform,
    sketch: SketchId,
    boolean: Boolean,
) -> Result<FeatureOperation, CodecError> {
    let profile: ProfileRef =
        Selection::named(Anchor::Input, vec![Picked::new(PickTarget::Sketch(sketch))])
            .map_err(CodecError::malformed)?;
    let loops = Some(LoopNesting::Alternate);
    let output = SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(boolean),
        ..SolidOutput::new()
    };
    Ok(match swept.extent {
        Extent::Length { behind, ahead } => {
            let limit = |end: End| {
                let amount = match end {
                    End::ThroughAll => return Ok(Limit::ThroughAll),
                    End::At(0.0) => return Ok(Limit::AtOrigin),
                    End::At(amount) => amount,
                };
                let amount = Length::new(amount).ok_or_else(|| unstated("finite length"))?;
                Ok::<_, CodecError>(Limit::Amount(Dimension::Literal(amount)))
            };
            let span = Span::between(limit(behind)?, limit(ahead)?);
            let angle = Angle::new(swept.draft).ok_or_else(|| unstated("finite draft angle"))?;
            let draft = ExtrudeDraft::for_span(
                Some(&span),
                Some(Dimension::Literal(angle)),
                None,
                false,
                Some(DraftNeutral::Origin),
                None,
            );
            FeatureOperation::Extrude(Box::new(Extrude {
                loops,
                direction: Some(ExtrudeDirection::ProfileNormal {
                    reversed: Some(Dimension::Literal(false)),
                }),
                origin: Some(ExtrudeOrigin::ProfilePlane),
                span: Some(span),
                draft,
                ..Extrude::new(profile, output)
            }))
        }
        Extent::Turn(turn) => {
            let frame = placement
                .compose(swept.profile.frame)
                .map_err(CodecError::malformed)?;
            let origin = frame.apply_point(Point3::new(0.0, 0.0, 0.0));
            let direction = frame
                .apply_vector(Vector3::new(0.0, 1.0, 0.0))
                .and_then(|direction| UnitVector3::normalized(direction.get()));
            let (origin, direction): (FinitePoint3, UnitVector3) = origin
                .zip(direction)
                .ok_or_else(|| unstated("axis of revolution"))?;
            let mirrored = !frame.is_proper_rigid();
            let direction = if mirrored {
                direction.negated()
            } else {
                direction
            };
            let turn = Angle::new(turn).ok_or_else(|| unstated("finite angle"))?;
            FeatureOperation::Revolve(Box::new(Revolve {
                loops,
                axis: Some(Construction::<kinds::Axis> {
                    resolved: Some(AxisValue { origin, direction }),
                    ..Construction::default()
                }),
                span: Some(Span::one_side(Limit::Amount(Dimension::Literal(turn)))),
                ..Revolve::new(profile, output)
            }))
        }
    })
}

#[cfg(test)]
mod tests;
