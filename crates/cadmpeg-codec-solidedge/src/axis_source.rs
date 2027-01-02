// SPDX-License-Identifier: Apache-2.0
//! The source of a reference axis (`docs/formats/solidedge.md` §6.4): the
//! sketch line, the reference plane or the model edge that the axis of a
//! revolve or of a helix follows.
//!
//! A source that does not read, or that is not on the stored axis, leaves the
//! axis with its stored point and direction only and adds
//! `feature.axis-source-unread`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_ir::design::construction::{
    AxisValue, ConstructionInput, FrameValue, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{Operand, PlanarCurve};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, Picks, PrincipalEntity,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;

use crate::feature_list::{Listed, ListedIndex};
use crate::layout::ref_axis_source;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, TypeTable};
use crate::sketches::relations::axis::ProxyReader;
use crate::sketches::LINE_CLASS;
use crate::slots::named;

/// How far an end of the source line can be from the stored axis.
const EPS_ON_AXIS_MM: f64 = 1e-4;
/// The sine of the angle between the source line and the stored axis.
const EPS_ALONG_AXIS: f64 = 1e-6;

/// What the record of a reference axis states about its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AxisSource {
    /// The short form, which has no source block.
    Unnamed,
    /// The identifier of the source object.
    Object(u32),
    /// A source block that does not read, and why.
    Unread(&'static str),
}

impl AxisSource {
    /// The source that the reference axis record `bytes` names.
    pub(crate) fn of_record(bytes: &[u8]) -> Self {
        let class_id = ref_axis_source::CLASS_ID_VALUE;
        if !bytes
            .windows(class_id.len())
            .any(|window| window == class_id)
        {
            return Self::Unnamed;
        }
        let mut sources = bytes
            .windows(ref_axis_source::LEN)
            .filter(|block| block.starts_with(&class_id))
            .filter_map(source_of_block);
        match (sources.next(), sources.next()) {
            (Some(source), None) => Self::Object(source),
            (Some(_), Some(_)) => Self::Unread("the axis object has more than one source block"),
            (None, _) => Self::Unread("the axis object has no complete source block"),
        }
    }
}

fn source_of_block(block: &[u8]) -> Option<u32> {
    let end_id = ref_axis_source::END_ID_VALUE;
    let end_id_end = ref_axis_source::END_ID.checked_add(end_id.len())?;
    let framed = View::u32_le_at(block, ref_axis_source::OPENING)?
        == ref_axis_source::OPENING_VALUE
        && View::u32_le_at(block, ref_axis_source::MARK)? == ref_axis_source::MARK_VALUE
        && block.get(ref_axis_source::END_ID..end_id_end)? == end_id
        && View::u32_le_at(block, ref_axis_source::CLOSING)? == ref_axis_source::CLOSING_VALUE;
    framed
        .then(|| View::u32_le_at(block, ref_axis_source::SOURCE))
        .flatten()
}

/// The step that an axis belongs to.
pub(crate) struct AxisStep<'a> {
    /// The feature object.
    pub(crate) object: u32,
    pub(crate) sketch: &'a SketchId,
    /// The profile of the sketch that the step names.
    pub(crate) profile: Option<u32>,
    /// The part of the construction that is the axis.
    pub(crate) subject: Subject,
}

/// Resolves the sources of reference axes, and keeps the topology proxies that
/// the axes of read steps name.
pub(crate) struct AxisSources<'a, 'c> {
    cluster: &'a Cluster<'c>,
    types: &'a TypeTable,
    reader: ProxyReader<'a, 'c>,
    proxies: BTreeSet<u32>,
}

impl<'a, 'c> AxisSources<'a, 'c> {
    pub(crate) fn new(
        ctx: &'a DecodeContext<'c>,
        cluster: &'a Cluster<'c>,
        types: &'a TypeTable,
        listed: &'a [Listed],
    ) -> Self {
        Self {
            cluster,
            types,
            reader: ProxyReader {
                ctx,
                cluster,
                types,
                listed_index: ListedIndex::from_listed(listed),
            },
            proxies: BTreeSet::new(),
        }
    }

    /// The topology proxies that the axes of read steps name.
    pub(crate) fn proxies(&self) -> &BTreeSet<u32> {
        &self.proxies
    }

    /// The inputs that make the axis of the read step `step` follow `source`.
    /// Without a source that is on `axis` there is none.
    pub(crate) fn inputs(
        &mut self,
        ir: &CadIr,
        step: &AxisStep<'_>,
        source: AxisSource,
        axis: &AxisValue,
        losses: &mut Vec<LossNote>,
    ) -> Vec<ConstructionInput> {
        let read = match source {
            AxisSource::Unnamed => return Vec::new(),
            AxisSource::Object(id) => self.read(ir, step, id, axis, losses),
            AxisSource::Unread(reason) => Err(reason.to_owned()),
        };
        read.unwrap_or_else(|reason| {
            losses.push(SolidEdgeLossCode::FeatureAxisSourceUnread.note(format!(
                "feature object {:#x}: the axis keeps its stored point and direction and does \
                 not follow its source: {reason}",
                step.object
            )));
            Vec::new()
        })
    }

    fn read(
        &mut self,
        ir: &CadIr,
        step: &AxisStep<'_>,
        source: u32,
        axis: &AxisValue,
        losses: &mut Vec<LossNote>,
    ) -> Result<Vec<ConstructionInput>, String> {
        let (_, class) = named(self.cluster, self.types, source, "axis source")?;
        if class == PROXY_CLASS {
            self.proxies.insert(source);
        } else if class != LINE_CLASS {
            return Err(format!("the axis source object is of class {class}"));
        }
        let frame = crate::sketches::placed_frame(ir, step.sketch)
            .ok_or_else(|| "the sketch of the step has no resolved plane".to_owned())?;
        if class == PROXY_CLASS {
            return self.proxy_inputs(step, source, frame, axis, losses);
        }
        let (entity, curve) = crate::sketches::member_curve(ir, step.sketch, step.profile, source)
            .ok_or_else(|| "the source line is not in the sketch of the step".to_owned())?;
        let PlanarCurve::Line { start, end } = curve else {
            return Err("the source curve is not a line".to_owned());
        };
        let along = runs_along(axis, frame, [start.get(), end.get()])?;
        let pick = OrderedSelection::one(
            Anchor::Input,
            Picked::new(PickTarget::SketchEntity(entity.clone())),
        );
        Ok(vec![on(step.subject, pick, along)])
    }

    fn proxy_inputs(
        &self,
        step: &AxisStep<'_>,
        proxy: u32,
        frame: &FrameValue,
        axis: &AxisValue,
        losses: &mut Vec<LossNote>,
    ) -> Result<Vec<ConstructionInput>, String> {
        let line = self
            .reader
            .line(step.object, step.sketch, frame, proxy)
            .ok_or_else(|| "the source proxy does not hold one line".to_owned())?;
        let along = runs_along(axis, frame, line.ends)?;
        let own = |entity| {
            OrderedSelection::one(
                Anchor::Input,
                Picked::new(PickTarget::SketchFrame {
                    sketch: step.sketch.clone(),
                    entity,
                }),
            )
        };
        let inputs = match line.operand {
            Operand::Frame(entity) => {
                let far = match entity {
                    PrincipalEntity::XAxis => Point2::new(1.0, 0.0),
                    PrincipalEntity::YAxis => Point2::new(0.0, 1.0),
                    _ => return Err("the source proxy is of no axis of the sketch".to_owned()),
                };
                let along = runs_along(axis, frame, [Point2::new(0.0, 0.0), far])?;
                vec![on(step.subject, own(entity), along)]
            }
            Operand::Model(pick) if names_plane(&pick) => {
                if line.from_plane.is_none_or(|off| off > EPS_ON_AXIS_MM) {
                    return Err("the source plane is not on the stored axis".to_owned());
                }
                vec![
                    on(step.subject, *pick, true),
                    on(step.subject, own(PrincipalEntity::XyPlane), true),
                ]
            }
            Operand::Model(pick) => vec![on(step.subject, *pick, along)],
            Operand::Entity(_) => {
                return Err("the source proxy is of a curve of the sketch".to_owned())
            }
        };
        if line.older_tag {
            losses.push(SolidEdgeLossCode::SketchProxyTagAssumed.note(format!(
                "feature object {:#x}: the axis follows the line of a topology proxy that has \
                 the tag of an older save",
                step.object
            )));
        }
        Ok(inputs)
    }
}

/// Whether `pick` is of a reference plane that resolves.
fn names_plane(pick: &OrderedSelection) -> bool {
    let Picks::Named(picks) = &pick.picks else {
        return false;
    };
    picks.as_slice().iter().all(|picked| {
        matches!(
            picked.target,
            PickTarget::Datum { .. } | PickTarget::Principal { .. }
        )
    })
}

/// The input that puts `subject` on `reference`, and against its direction
/// where it does not run `along` it.
fn on(subject: Subject, reference: OrderedSelection, along: bool) -> ConstructionInput {
    let mut input = ConstructionInput::coincident(reference);
    input.role = Some(InputRole {
        subject,
        relation: Relation::Coincident,
    });
    input.reversed = (!along).then_some(true);
    input
}

/// Whether the line between `ends` of the sketch in `frame` has the direction
/// of `axis`, and not the opposite one. A line that is not on the axis is an
/// error.
fn runs_along(axis: &AxisValue, frame: &FrameValue, ends: [Point2; 2]) -> Result<bool, String> {
    let [start, end] = ends.map(|end| frame.model_point(end));
    let direction = UnitVector3::normalized(end.vector_from(start))
        .ok_or_else(|| "the source line has no length".to_owned())?;
    let origin = axis.origin.get();
    let off = |vector| axis.direction.perpendicular_part(vector).norm();
    let on_axis = [start, end]
        .iter()
        .all(|end| off(end.vector_from(origin)) <= EPS_ON_AXIS_MM);
    if on_axis && off(Vector3::from(direction)) <= EPS_ALONG_AXIS {
        Ok(Vector3::from(direction).dot(Vector3::from(axis.direction)) > 0.0)
    } else {
        Err("the source line is not on the stored axis".to_owned())
    }
}

#[cfg(test)]
mod tests;
