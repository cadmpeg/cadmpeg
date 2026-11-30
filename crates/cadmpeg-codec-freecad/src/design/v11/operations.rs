// SPDX-License-Identifier: Apache-2.0
//! Typed design operations projected from decoded `FreeCAD` features.

mod combine;
mod curve;
mod datum;
mod dressup;
mod extrude;
mod helical_sweep;
mod hole;
mod loft;
mod pattern;
mod pipe;
mod primitive;
mod revolve;
mod shape_copy;
mod surface;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LimitOffset, LoopNesting, NativeOption, NativeOptions,
    SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    RuleTerm, Selection, SelectionRule,
};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::sketches::{attachment, is_attached, leading_offset, Attached};
use crate::design::datum::ReadElement;
use crate::design::feature::ReadFeature;
use crate::design::operand::{ReadBoolean, ReadLink, ReadProfile, ReadSelection, ReadTarget};
use crate::design::operation::ReadOperation;
use crate::loss::FreecadLossCode;

const PROFILE_NORMAL_PARALLEL_TOLERANCE: f64 = 1e-9;

fn face_maker_loops(class: &str) -> Option<LoopNesting> {
    match class {
        "Part::FaceMakerSimple" => Some(LoopNesting::Independent),
        "Part::FaceMakerCheese" | "Part::FaceMakerExtrusion" => Some(LoopNesting::OneLevel),
        "Part::FaceMakerBullseye" => Some(LoopNesting::Alternate),
        "Part::FaceMakerRing" => Some(LoopNesting::EveryLevel),
        _ => None,
    }
}

/// The targets of a feature: the Body's own for its member, anchored `Input`,
/// and unread outside a Body.
fn targets(anchor: &Anchor) -> Option<Targets> {
    (*anchor != Anchor::Input).then(|| Targets::unread(anchor.clone()))
}

fn stated_boolean(op: ReadBoolean, anchor: &Anchor) -> Boolean {
    let apply = |op| Boolean::Apply {
        op,
        targets: targets(anchor),
    };
    match op {
        ReadBoolean::NewBody => Boolean::NewBody,
        ReadBoolean::Join => apply(BooleanOp::Join),
        ReadBoolean::Cut => apply(BooleanOp::Cut),
        ReadBoolean::Intersect => apply(BooleanOp::Intersect),
    }
}

fn unread<O: MemberOrder>(native: Option<&str>, anchor: &Anchor) -> Selection<O> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Unread,
        native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
    }
}

fn pick(target: PickTarget, native: Option<NativeName>) -> Picked {
    Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
    }
}

/// The sub-element `name` of the shape of `feature`.
fn named_pick(feature: &FeatureId, name: &str) -> Option<Picked> {
    Some(pick(
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature.clone())),
        },
        Some(NativeName {
            codec: cadmpeg_ir::codec_id!("fcstd"),
            value: NativeNameValue::Text(NonBlankString::new(name.to_owned())?),
        }),
    ))
}

fn picked(
    target: PickTarget,
    anchor: &Anchor,
) -> Selection<cadmpeg_ir::design::selection::Ordered> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Named(
            Members::new(vec![Picked {
                target,
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
            }])
            .unwrap_or_default(),
        ),
        native: None,
    }
}

fn dimension<T>(
    feature: &FeatureId,
    parameters: &[DesignParameter],
    name: &str,
    value: T,
    number: f64,
) -> Dimension<T> {
    let parameter = parameters.iter().find(|p| {
        matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == feature)
            && p.name.as_ref().is_some_and(|n| n.as_str() == name)
    });
    match parameter.and_then(|p| match p.value {
        Some(ParameterValue::Number(n)) => Some((p, n.get())),
        Some(ParameterValue::Integer(n)) => i32::try_from(n).ok().map(|n| (p, f64::from(n))),
        _ => None,
    }) {
        Some((p, n)) if n == number => Dimension::Parameter(p.id.clone()),
        Some((p, n)) if n == -number => Dimension::Negated(p.id.clone()),
        _ => Dimension::Literal(value),
    }
}

fn flag(
    feature: &FeatureId,
    parameters: &[DesignParameter],
    name: &str,
    value: bool,
) -> Dimension<bool> {
    parameters
        .iter()
        .find(|p| {
            matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == feature)
                && p.name.as_ref().is_some_and(|n| n.as_str() == name)
                && matches!(p.value, Some(ParameterValue::Boolean(v)) if v == value)
        })
        .map_or(Dimension::Literal(value), |p| {
            Dimension::Parameter(p.id.clone())
        })
}

pub(super) struct Context<'a> {
    pub(super) parameters: &'a [DesignParameter],
    pub(super) sketches: &'a [Sketch],
    pub(super) source: &'a super::Source<'a>,
    /// The objects of the design features, by feature.
    pub(super) features: &'a BTreeMap<&'a FeatureId, &'a ReadFeature>,
    pub(super) stated_features: &'a BTreeSet<FeatureId>,
    pub(super) scope: &'a super::sketches::Scope<'a>,
    pub(super) targets: &'a super::sketches::Targets,
}

impl Context<'_> {
    /// Whether `feature` is a datum that is a frame.
    fn is_frame(&self, feature: &FeatureId) -> bool {
        self.features.get(feature).is_some_and(|read| {
            matches!(
                &read.operation,
                ReadOperation::Datum(datum) if datum.element == ReadElement::Frame
            )
        })
    }
}

/// The design operation of `feature`, and whether a stored operand is not in
/// it. `None` for an operation with no typed statement.
pub(super) fn project(
    feature: &ReadFeature,
    ordered: bool,
    context: &Context<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let stating = &Stating {
        feature: &feature.id,
        object: &feature.object,
        anchor: if ordered {
            Anchor::Input
        } else {
            Anchor::Current
        },
        context,
    };
    Some(match &feature.operation {
        ReadOperation::Native(_)
        | ReadOperation::Sketch(_)
        | ReadOperation::Spreadsheet
        | ReadOperation::Body(_)
        | ReadOperation::Stored
        | ReadOperation::FeatureBase(_)
        | ReadOperation::Import(_)
        | ReadOperation::Refine(_)
        | ReadOperation::Reverse(_)
        | ReadOperation::Binder(_) => return None,
        ReadOperation::Datum(read) => datum::state(read, stating, losses),
        ReadOperation::Extrude(read) => extrude::state(read, stating, losses),
        ReadOperation::Revolve(read) => revolve::state(read, stating, losses),
        ReadOperation::Loft(read) => loft::state(read, stating, losses),
        ReadOperation::Pipe(read) => pipe::state(read, stating, losses),
        ReadOperation::HelicalSweep(read) => helical_sweep::state(read, stating, losses),
        ReadOperation::Primitive(read) => primitive::solid(read, stating, losses),
        ReadOperation::Plane(read) => primitive::plane(read, stating, losses),
        ReadOperation::Hole(read) => hole::state(read, stating, losses),
        ReadOperation::Fillet(read) => dressup::fillet(read, stating, losses),
        ReadOperation::Chamfer(read) => dressup::chamfer(read, stating, losses),
        ReadOperation::Thickness(read) => dressup::thickness(read, stating, losses),
        ReadOperation::Draft(read) => dressup::draft(read, stating, losses),
        ReadOperation::Combine(read) => combine::combine(read, stating, losses),
        ReadOperation::Compound(read) => combine::compound(read, stating, losses),
        ReadOperation::Pattern(read) => pattern::state(read, stating, losses)?,
        ReadOperation::Mirror(read) => shape_copy::mirror(read, stating, losses),
        ReadOperation::Scale(read) => shape_copy::scale(read, stating, losses)?,
        ReadOperation::Offset(read) => shape_copy::offset(read, stating, losses)?,
        ReadOperation::Face(read) => surface::face(read, stating, losses),
        ReadOperation::Ruled(read) => surface::ruled(read, stating, losses),
        ReadOperation::Curve(read) => curve::state(read, stating, losses)?,
        ReadOperation::Helix(read) => curve::helix(read, stating, losses),
        ReadOperation::Section(read) => curve::section(read, stating, losses),
        ReadOperation::Projection(read) => curve::projection(read, stating, losses),
    })
}

/// The feature a statement is for: what its dimensions bind to, and the
/// state its picks are anchored in.
struct Stating<'a> {
    feature: &'a FeatureId,
    object: &'a str,
    anchor: Anchor,
    context: &'a Context<'a>,
}

impl Stating<'_> {
    fn dimension<T>(&self, name: &str, value: T, number: f64) -> Dimension<T> {
        dimension(self.feature, self.context.parameters, name, value, number)
    }

    /// The parameter that the feature owns under `name`.
    fn parameter(&self, name: &str) -> Option<&DesignParameter> {
        self.context.parameters.iter().find(|parameter| {
            matches!(&parameter.owner, Some(ParameterOwner::Feature(owner)) if owner == self.feature)
                && parameter.name.as_ref().is_some_and(|held| held.as_str() == name)
        })
    }

    /// The placement that the object stores. The identity where it stores
    /// none, and `None` where it stores one with no rigid frame.
    fn placement(&self) -> Option<Transform> {
        match self.context.source.property(self.object, "Placement") {
            Some(property) => crate::placement::placement_matrix_unreported(property)
                .map(crate::native::frame::FiniteFrame::transform),
            None => Some(Transform::identity()),
        }
    }

    /// The frame that the object's attachment builds, else that its placement
    /// stores. `None` at the identity (§2.4).
    fn frame(&self, losses: &mut Vec<LossNote>) -> Option<Construction<kinds::Frame>> {
        let Context {
            source,
            scope,
            targets,
            ..
        } = self.context;
        if !is_attached(scope, self.object) {
            return source.placement(self.object).map(|frame| *frame);
        }
        let frame = source
            .property(self.object, "Placement")
            .and_then(crate::placement::placement_matrix_unreported)
            .and_then(super::frame_value);
        let mut frame = attachment(
            scope,
            targets,
            &Attached {
                feature: self.feature,
                object: Some(self.object),
                label: format!("feature {}", self.feature),
                sketch: false,
                frame,
            },
            &mut NativeOptions::new(),
            losses,
        );
        leading_offset(&mut frame, targets);
        Some(frame)
    }

    fn flag(&self, name: &str, value: bool) -> Dimension<bool> {
        flag(self.feature, self.context.parameters, name, value)
    }

    /// The picks of a profile link, and whether the design holds no sketch
    /// the link names.
    fn profile(&self, profile: &ReadProfile) -> (OrderedSelection, bool) {
        match profile {
            ReadProfile::Sketch(id)
                if self.context.sketches.iter().any(|sketch| sketch.id == *id) =>
            {
                (picked(PickTarget::Sketch(id.clone()), &self.anchor), false)
            }
            ReadProfile::Feature(id) => (
                picked(PickTarget::FeatureResult(id.clone()), &self.anchor),
                false,
            ),
            ReadProfile::Native(name) => (unread(Some(name), &self.anchor), false),
            ReadProfile::Unresolved(_) => (unread(None, &self.anchor), false),
            ReadProfile::Sketch(_) => (unread(None, &self.anchor), true),
        }
    }

    /// A pick per sub-element of each link, and one of the whole object where
    /// a link states none. `None` where a link names no object the design
    /// holds, or where there is nothing to pick.
    fn picks<O: MemberOrder>(&self, selection: &ReadSelection) -> Option<Members<Picked, O>> {
        let mut picks = Vec::new();
        for link in &selection.links {
            let link = link.as_ref()?;
            let target = self.target(link)?;
            if link.subelements.is_empty() {
                picks.push(pick(target, None));
            }
            let owner = link.target.as_ref()?.feature();
            for name in &link.subelements {
                picks.push(named_pick(owner, name)?);
            }
        }
        if picks.is_empty() {
            return None;
        }
        Members::new(picks).ok()
    }

    /// The whole object a link names, where the design holds it.
    fn target(&self, link: &ReadLink) -> Option<PickTarget> {
        let target = link.target.as_ref()?;
        if !self.context.stated_features.contains(target.feature()) {
            return None;
        }
        Some(match target {
            ReadTarget::Sketch { sketch, .. } => {
                let held = |held: &Sketch| held.id == *sketch;
                if !self.context.sketches.iter().any(held) {
                    return None;
                }
                PickTarget::Sketch(sketch.clone())
            }
            ReadTarget::Datum(feature) => PickTarget::Datum {
                feature: feature.clone(),
                part: None,
            },
            ReadTarget::Feature(feature) => PickTarget::FeatureResult(feature.clone()),
        })
    }

    /// The selection of `picks`, and unread where there are none.
    fn selection<O: MemberOrder>(
        &self,
        picks: Option<Members<Picked, O>>,
        property: &str,
    ) -> Selection<O> {
        let mut selection = unread(Some(property), &self.anchor);
        if let Some(picks) = picks {
            selection.picks = Picks::Named(picks);
        }
        selection
    }

    /// One loss per operand the design does not state as it is stored.
    fn note(&self, dropped: &[&str], losses: &mut Vec<LossNote>) {
        for operand in dropped {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: {operand} has no complete design projection",
                self.feature
            )));
        }
    }
}

/// A direction across `normal`, the same for each call with one normal.
fn across(normal: UnitVector3) -> Option<UnitVector3> {
    let n = normal.as_raw();
    let basis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    UnitVector3::normalized(n.cross(basis))
}

/// A frame at `origin` whose z axis is `axis`, where the x axis has no meaning.
fn axis_frame(origin: FinitePoint3, axis: UnitVector3) -> Option<FrameValue> {
    let x_axis = across(axis)?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis: UnitVector3::normalized(axis.as_raw().cross(*x_axis.as_raw()))?,
        z_axis: axis,
    })
}
