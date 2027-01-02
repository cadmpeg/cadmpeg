// SPDX-License-Identifier: Apache-2.0
//! Typed design operations projected from decoded `FreeCAD` features.

mod bend_wall;
mod combine;
mod copy;
mod curve;
mod datum;
mod dressup;
mod edge_sizes;
mod extrude;
mod helical_sweep;
mod hole;
mod loft;
mod pattern;
mod pipe;
mod primitive;
mod revolve;
mod shape_copy;
mod sheet_metal;
mod sheet_relief;
mod surface;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    PlaneValue, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HelixTaper, HoleDraft, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, Hand, LimitOffset, LoopNesting, NativeOption, NativeOptions,
    SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, DatumPart, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, PrincipalEntity, RuleTerm, Selection, SelectionRule,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;

use super::bindings;
use super::sketches::{
    attachment, frame_part, is_attached, is_outside_current, leading_offset, named_pick,
    own_result, pick, Attached,
};
use crate::design::datum::ReadElement;
use crate::design::feature::ReadFeature;
use crate::design::operand::{
    ReadBoolean, ReadLinePick, ReadLink, ReadPath, ReadProfile, ReadSelection, ReadTarget,
    ReadTermination,
};
use crate::design::operation::ReadOperation;
use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;

fn along_line(
    input: &mut ConstructionInput,
    selection: &ReadSelection,
    relation: Relation,
) -> bool {
    let [Some(ReadLink { line, .. })] = selection.links.as_slice() else {
        return false;
    };
    let (relation, opposite) = match (line, relation) {
        (ReadLinePick::Circle { opposite }, Relation::Coincident) => (Relation::AxisOf, *opposite),
        (ReadLinePick::Read { opposite, .. } | ReadLinePick::Circle { opposite }, relation) => {
            (relation, *opposite)
        }
        (ReadLinePick::None | ReadLinePick::Unread, _) => return false,
    };
    input.role = Some(InputRole {
        subject: Subject::Whole,
        relation,
    });
    input.reversed = opposite.then_some(true);
    true
}

fn face_maker_loops(class: &str) -> Option<LoopNesting> {
    match class {
        "Part::FaceMakerSimple" => Some(LoopNesting::Independent),
        "Part::FaceMakerCheese" | "Part::FaceMakerExtrusion" => Some(LoopNesting::OneLevel),
        "Part::FaceMakerBullseye" => Some(LoopNesting::Alternate),
        "Part::FaceMakerRing" => Some(LoopNesting::EveryLevel),
        _ => None,
    }
}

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
        native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
        ..Selection::new(anchor.clone(), Picks::Unread)
    }
}

fn name_pick(object: &str, part: Option<&str>) -> Option<Picked> {
    let name = part.map_or_else(|| object.to_owned(), |part| format!("{object}.{part}"));
    crate::facts::native_pick(None, &name)
}

/// The limit where `termination` ends. The amount and the offset from an end
/// plane are dimensions of the operation.
fn termination_limit<A, Q>(
    termination: &ReadTermination<A>,
    offset_name: &str,
    stating: &Stating<'_>,
    amount: impl FnOnce(&A) -> Limit<Q>,
    on_plane: impl FnOnce(Construction<kinds::Plane>, Length, &str) -> Construction<kinds::Plane>,
) -> Limit<Q> {
    let (selection, offset) = match termination {
        ReadTermination::Blind(value) => return amount(value),
        ReadTermination::ThroughAll => return Limit::ThroughAll,
        ReadTermination::ToFirst => return Limit::Next,
        ReadTermination::ToLast => return Limit::Last,
        ReadTermination::ToFace { selection, offset } => (selection, *offset),
        ReadTermination::ToShape { selection } => (selection, None),
    };
    let offset = offset.filter(|value| value.get() != 0.0);
    match stating.end_plane(selection) {
        Some(plane) => Limit::ToPlane(match offset {
            Some(value) => on_plane(plane, value, offset_name),
            None => plane,
        }),
        None => Limit::ToGeometry {
            target: stating.ordered_selection(selection),
            offset: offset.map(|value| {
                LimitOffset::Translated(stating.dimension(offset_name, value, value.get()))
            }),
            extend: None,
            far: None,
        },
    }
}

/// The span of a feature that runs to both sides of its sketch.
fn extent_span<S, Q: Clone>(
    extent: &crate::design::operand::ReadExtent<S>,
    mut limit: impl FnMut(&S, bool, &mut Vec<&'static str>) -> Limit<Q>,
    dropped: &mut Vec<&'static str>,
) -> Option<Span<Q>> {
    use crate::design::operand::ReadExtent;
    match extent {
        ReadExtent::OneSided(side) => Some(Span::one_side(limit(side, false, dropped))),
        ReadExtent::TwoSided { first, second } => Some(Span::between(
            limit(second, true, dropped),
            limit(first, false, dropped),
        )),
        ReadExtent::Symmetric(side) => match limit(side, false, dropped) {
            Limit::Amount(amount) => Some(Span::symmetric(amount, SymmetricMeasure::Total)),
            Limit::ThroughAll => Some(Span::each_side(Limit::ThroughAll)),
            other @ (Limit::Next | Limit::Last | Limit::ToPlane(_) | Limit::ToGeometry { .. }) => {
                Some(Span::symmetric_limit(other))
            }
            _ => {
                dropped.push("mirrored termination");
                None
            }
        },
    }
}

fn picked(
    target: PickTarget,
    anchor: &Anchor,
) -> Selection<cadmpeg_ir::design::selection::Ordered> {
    Selection::new(
        anchor.clone(),
        Picks::Named(Members::new(vec![pick(target, None)]).unwrap_or_default()),
    )
}

pub(super) type Parameters<'a> = BTreeMap<(&'a FeatureId, &'a str), Vec<&'a DesignParameter>>;

pub(super) fn index<'a>(
    parameters: &'a [DesignParameter],
    stored: &'a [StoredParameter],
) -> Parameters<'a> {
    let mut result = Parameters::new();
    let mut owned = BTreeMap::new();
    for p in parameters {
        if let Some(ParameterOwner::Feature(owner)) = &p.owner {
            owned.insert(&p.id, (p, owner));
            if let Some(name) = &p.name {
                result.entry((owner, name.as_str())).or_default().push(p);
            }
        }
    }
    for read in stored {
        let Some(object) = &read.owner else {
            continue;
        };
        if let Some((parameter, owner)) = owned.get(&read.id).copied() {
            if owner != object {
                result
                    .entry((object, read.name.as_str()))
                    .or_default()
                    .push(parameter);
            }
        }
    }
    result
}
pub(super) fn dimension<T>(
    feature: &FeatureId,
    parameters: &Parameters<'_>,
    name: &str,
    value: T,
    number: f64,
) -> Dimension<T> {
    let parameter = parameters
        .get(&(feature, name))
        .and_then(|items| items.first())
        .copied();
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
    parameters: &Parameters<'_>,
    name: &str,
    value: bool,
) -> Dimension<bool> {
    let candidates = parameters
        .get(&(feature, name))
        .into_iter()
        .flatten()
        .copied()
        .filter_map(|p| match p.value {
            Some(ParameterValue::Boolean(v)) => Some((&p.id, v)),
            _ => None,
        });
    super::sketches::bind_flag(candidates, value)
}

pub(super) struct Context<'a> {
    pub(super) parameters: &'a Parameters<'a>,
    pub(super) sketches: BTreeMap<&'a str, &'a Sketch>,
    pub(super) source: &'a super::Source<'a>,
    pub(super) features: &'a BTreeMap<&'a FeatureId, &'a ReadFeature>,
    pub(super) stated_features: &'a BTreeSet<FeatureId>,
    pub(super) current_features: &'a BTreeSet<FeatureId>,
    pub(super) unproduced_features: &'a BTreeSet<FeatureId>,
    pub(super) bodies: &'a BTreeMap<FeatureId, ContainerId>,
    pub(super) scope: &'a super::sketches::Scope<'a>,
    pub(super) targets: &'a super::sketches::Targets,
    pub(super) texts: &'a super::text_outlines::TextOutlines,
    pub(super) geometry: &'a Topology,
    pub(super) occurrences: &'a [cadmpeg_ir::products::Occurrence],
    pub(super) definitions: &'a [cadmpeg_ir::products::ProductDefinition],
}

impl Context<'_> {
    fn is_frame(&self, feature: &FeatureId) -> bool {
        self.features.get(feature).is_some_and(|read| {
            matches!(
                &read.operation,
                ReadOperation::Datum(datum) if datum.element == ReadElement::Frame
            )
        })
    }
}

pub(super) fn project<'a>(
    feature: &'a ReadFeature,
    ordered: bool,
    context: &'a Context<'a>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let stating = &Stating {
        feature: &feature.id,
        object: &feature.object,
        anchor: match feature.operation.unfolded() {
            Some(folded) => Anchor::Pinned(Position::After(Member::Feature(folded.clone()))),
            None if ordered => Anchor::Input,
            None => Anchor::Current,
        },
        context,
        named_only: Cell::new(false),
        unread_line: Cell::new(false),
    };
    let stated = match &feature.operation {
        ReadOperation::Native(_)
        | ReadOperation::Sketch(_)
        | ReadOperation::Spreadsheet
        | ReadOperation::Body(_)
        | ReadOperation::Stored => return None,
        ReadOperation::FeatureBase(source) => {
            copy::extract(Some(source), "BaseFeature", None, stating, losses)
        }
        ReadOperation::Import(read) => copy::import(read, feature),
        ReadOperation::Refine(source) => {
            copy::extract(copy::whole(source), "Source", None, stating, losses)
        }
        ReadOperation::Reverse(source) => {
            copy::extract(copy::whole(source), "Source", Some(true), stating, losses)
        }
        ReadOperation::Binder(read) => copy::binder(read, feature, stating, losses),
        ReadOperation::Clone(read) => {
            copy::clone(read.copy.as_ref().ok()?, feature, stating, losses)
        }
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
        ReadOperation::SizedFillet(read) => edge_sizes::fillet(read, stating, losses),
        ReadOperation::SizedChamfer(read) => edge_sizes::chamfer(read, stating, losses),
        ReadOperation::Thickness(read) => dressup::thickness(read, stating, losses),
        ReadOperation::Draft(read) => dressup::draft(read, stating, losses),
        ReadOperation::Combine(read) => combine::combine(read, stating, losses),
        ReadOperation::Compound(read) => combine::compound(read, stating, losses),
        ReadOperation::Pattern(read) => pattern::state(read, stating, losses)?,
        ReadOperation::Mirror(read) => shape_copy::mirror(read, stating, losses),
        ReadOperation::Scale(read) => shape_copy::scale(read, stating, losses),
        ReadOperation::Offset(read) => shape_copy::offset(read, stating, losses),
        ReadOperation::Face(read) => surface::face(read, stating, losses),
        ReadOperation::Ruled(read) => surface::ruled(read, stating, losses),
        ReadOperation::Curve(read) => curve::state(read, stating, losses),
        ReadOperation::Helix(read) => curve::helix(read, stating, losses),
        ReadOperation::Section(read) => curve::section(read, stating, losses),
        ReadOperation::Projection(read) => curve::projection(read, stating, losses),
        ReadOperation::BendWall(read) => bend_wall::wall(read.wall.as_ref().ok()?, stating, losses),
        ReadOperation::BaseWall(read) => sheet_metal::base_wall(read, stating, losses)?,
        ReadOperation::Fold(read) => sheet_metal::fold(read, stating, losses)?,
        ReadOperation::CornerRelief(read) => {
            sheet_relief::corner_relief(read.cut.as_ref().ok()?, stating, losses)
        }
        ReadOperation::Unfold(read) => {
            sheet_relief::flat_pattern(read.flat.as_ref().ok()?, stating, losses)
        }
    };
    if stating.named_only.get() {
        stating.note(&["operand that no state holds"], losses);
    }
    if stating.unread_line.get() {
        stating.note(&["axis line selection"], losses);
    }
    Some(stated)
}

pub(super) fn unfold<'a>(
    feature: &'a ReadFeature,
    context: &'a Context<'a>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let ReadOperation::BendWall(read) = &feature.operation else {
        return None;
    };
    let wall = read.wall.as_ref().ok()?;
    let stating = Stating {
        feature: &feature.id,
        object: &feature.object,
        anchor: Anchor::Input,
        context,
        named_only: Cell::new(false),
        unread_line: Cell::new(false),
    };
    Some(bend_wall::unfold(
        wall,
        wall.flat.as_ref()?,
        &stating,
        losses,
    ))
}

struct Stating<'a> {
    feature: &'a FeatureId,
    object: &'a str,
    anchor: Anchor,
    context: &'a Context<'a>,
    named_only: Cell<bool>,
    unread_line: Cell<bool>,
}

impl Stating<'_> {
    fn dimension<T>(&self, name: &str, value: T, number: f64) -> Dimension<T> {
        dimension(self.feature, self.context.parameters, name, value, number)
    }

    fn parameter(&self, name: &str) -> Option<&DesignParameter> {
        self.context
            .parameters
            .get(&(self.feature, name))?
            .first()
            .copied()
    }

    fn is_driven(&self, name: &str) -> bool {
        self.parameter(name).is_some_and(|parameter| {
            !matches!(
                parameter.definition,
                ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number { .. })))
            )
        })
    }

    fn placement(&self) -> Option<Transform> {
        match self.context.source.property(self.object, "Placement") {
            Some(property) => match crate::placement::own_placement_matrix(property).ok()? {
                Some(frame) => Some(frame.transform()),
                None if self.context.source.property(self.object, "Shape").is_none() => {
                    Some(Transform::identity())
                }
                None => self
                    .context
                    .occurrences
                    .iter()
                    .find(|occurrence| {
                        occurrence
                            .native_ref
                            .as_ref()
                            .is_some_and(|id| id.as_str() == self.object)
                            && self.context.definitions.iter().any(|definition| {
                                definition.id == occurrence.prototype
                                    && definition.native_ref == occurrence.native_ref
                            })
                    })
                    .and_then(|occurrence| occurrence.transform),
            },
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
                frame_datum: false,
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

    fn sense(&self, name: &str, stated: bool) -> Dimension<bool> {
        match self.flag(name, stated) {
            Dimension::Literal(_) => match self.flag(name, !stated) {
                Dimension::Parameter(complement) => Dimension::Negated(complement),
                _ => Dimension::Literal(stated),
            },
            bound => bound,
        }
    }

    fn flips(&self, name: &str, stated: bool) -> Vec<PostStep> {
        match self.sense(name, stated) {
            Dimension::Literal(false) => Vec::new(),
            sense => vec![PostStep::Flip(sense)],
        }
    }

    fn hand(&self, left: bool) -> Dimension<Hand> {
        if let Dimension::Parameter(flag) = self.flag(bindings::LEFT_HANDED, left) {
            if let Some(hand) = bindings::hand(&flag) {
                return Dimension::Parameter(hand);
            }
        }
        Dimension::Literal(if left { Hand::Left } else { Hand::Right })
    }

    fn profile(&self, profile: &ReadProfile) -> (OrderedSelection, bool) {
        if let Some(regions) = self.context.texts.profile(self.feature) {
            let picks = regions.iter().map(|region| pick(region.clone(), None));
            let mut selection = unread(None, &self.anchor);
            selection.picks = Picks::Named(Members::new(picks.collect()).unwrap_or_default());
            return (selection, false);
        }
        match profile {
            ReadProfile::Sketch(id) if self.context.sketches.contains_key(id.as_str()) => {
                (picked(PickTarget::Sketch(id.clone()), &self.anchor), false)
            }
            ReadProfile::Feature(id) => {
                let at = self.place(&self.anchor, [id]);
                let mut selection = picked(PickTarget::FeatureResult(id.clone()), &at);
                if self.is_unheld(&at, id) {
                    let named = self.name_of(id);
                    selection.picks = named.map_or(Picks::Unread, |pick| {
                        Picks::Named(Members::new(vec![pick]).unwrap_or_default())
                    });
                }
                (selection, false)
            }
            ReadProfile::Elements { selection, .. } => (self.ordered_selection(selection), false),
            ReadProfile::Native(name) => (unread(Some(name), &self.anchor), false),
            ReadProfile::Unresolved(_) => (unread(None, &self.anchor), false),
            ReadProfile::Sketch(_) => (unread(None, &self.anchor), true),
        }
    }

    fn place<'b>(
        &self,
        anchor: &Anchor,
        targets: impl IntoIterator<Item = &'b FeatureId>,
    ) -> Anchor {
        let targets = targets.into_iter().collect::<BTreeSet<_>>();
        let own = match targets.first() {
            Some(only) if targets.len() == 1 && *only != self.feature => self
                .is_unheld(anchor, only)
                .then(|| own_result(self.context.targets, only))
                .flatten(),
            _ => None,
        };
        own.unwrap_or_else(|| anchor.clone())
    }

    fn place_of(&self, anchor: &Anchor, selection: &ReadSelection) -> Anchor {
        let links = selection.links.iter().flatten();
        let targets = links.filter_map(|link| link.target.as_ref());
        self.place(anchor, targets.map(ReadTarget::feature))
    }

    fn is_unheld(&self, anchor: &Anchor, target: &FeatureId) -> bool {
        let Context {
            targets,
            current_features,
            ..
        } = self.context;
        *anchor == Anchor::Current
            && is_outside_current(targets, current_features, self.feature, target)
    }

    fn name_of(&self, feature: &FeatureId) -> Option<Picked> {
        self.named_only.set(true);
        name_pick(&self.context.features.get(feature)?.object, None)
    }

    fn picks<O: MemberOrder>(&self, selection: &ReadSelection) -> Option<Members<Picked, O>> {
        Members::new(self.named(selection)?).ok()
    }

    fn named(&self, selection: &ReadSelection) -> Option<Vec<Picked>> {
        self.each(selection, |link| self.target(link))
    }

    fn results(&self, selection: &ReadSelection) -> Option<Vec<Picked>> {
        self.each(selection, |link| {
            self.result(link.target.as_ref()?.feature())
        })
    }

    /// The picks of [`Stating::each`] that a profile or a path holds (§8). A
    /// datum and a Body are none.
    fn curves(&self, selection: &ReadSelection) -> Option<Vec<Picked>> {
        self.each(selection, |link| {
            self.target(link).filter(|target| {
                matches!(target, PickTarget::Sketch(_) | PickTarget::FeatureResult(_))
            })
        })
    }

    fn each(
        &self,
        selection: &ReadSelection,
        whole: impl Fn(&ReadLink) -> Option<PickTarget>,
    ) -> Option<Vec<Picked>> {
        let at = self.place_of(&self.anchor, selection);
        let mut picks = Vec::new();
        for link in &selection.links {
            let link = link.as_ref()?;
            let Some(target) = link.target.as_ref() else {
                if !link.subelements.is_empty() {
                    return None;
                }
                picks.push(pick(whole(link)?, None));
                continue;
            };
            let feature = target.feature();
            if self.is_unheld(&at, feature) {
                self.named_only.set(true);
                if link.subelements.is_empty() {
                    picks.push(name_pick(&link.object, None)?);
                }
                for name in &link.subelements {
                    picks.push(name_pick(&link.object, Some(name))?);
                }
                continue;
            }
            if link.subelements.is_empty() {
                picks.push(pick(whole(link)?, None));
            }
            for name in &link.subelements {
                picks.push(self.subelement_pick(link, target, name)?);
            }
        }
        (!picks.is_empty()).then_some(picks)
    }

    fn holds(&self, selection: &ReadSelection) -> bool {
        self.anchor == Anchor::Current
            && selection.links.iter().flatten().all(|link| {
                let target = link.target.as_ref().map(ReadTarget::feature);
                target.is_some_and(|target| {
                    self.context.current_features.contains(target)
                        || self.context.unproduced_features.contains(target)
                })
            })
    }

    fn resolve(
        &self,
        selection: &ReadSelection,
        picks: &mut [Picked],
        resolved: Vec<EntityRef>,
    ) -> bool {
        if !self.holds(selection) || picks.len() != resolved.len() {
            return false;
        }
        for (pick, entity) in picks.iter_mut().zip(resolved) {
            pick.resolved = Some(vec![entity]);
        }
        true
    }

    fn end_plane(&self, selection: &ReadSelection) -> Option<Construction<kinds::Plane>> {
        let picks = self.ordered_selection(selection);
        let Picks::Named(members) = &picks.picks else {
            return None;
        };
        let [picked] = members.as_slice() else {
            return None;
        };
        if !self.context.targets.is_plane(&picked.target) {
            return None;
        }
        let resolved = self.end_plane_value(&picked.target, selection);
        Some(Construction {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                }),
                reference: Some(InputReference::Picks(picks)),
                ..ConstructionInput::new()
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved,
            resolved_in: BTreeMap::new(),
        })
    }

    fn end_plane_value(
        &self,
        target: &PickTarget,
        selection: &ReadSelection,
    ) -> Option<PlaneValue> {
        match target {
            PickTarget::Datum {
                feature,
                part: None | Some(DatumPart::Principal(PrincipalEntity::XyPlane)),
            } => {
                let ReadOperation::Datum(datum) = &self.context.features.get(feature)?.operation
                else {
                    return None;
                };
                Some(PlaneValue {
                    origin: FinitePoint3::new(datum.origin)?,
                    normal: UnitVector3::normalized(datum.z_axis)?,
                    x_axis: UnitVector3::normalized(datum.x_axis)?,
                })
            }
            PickTarget::Principal { .. } => {
                let [Some(link)] = selection.links.as_slice() else {
                    return None;
                };
                let frame = self
                    .context
                    .source
                    .property(&link.object, "Placement")
                    .and_then(crate::placement::placement_matrix_unreported)
                    .and_then(super::frame_value)?;
                Some(PlaneValue {
                    origin: frame.origin,
                    normal: frame.z_axis,
                    x_axis: frame.x_axis,
                })
            }
            _ => None,
        }
    }

    fn path(&self, read: &ReadPath) -> OrderedSelection {
        let picks = self.curves(&read.selection).and_then(|mut picks| {
            let edges = read.resolved.iter().cloned().map(EntityRef::Edge);
            self.resolve(&read.selection, &mut picks, edges.collect());
            Members::new(picks).ok()
        });
        self.selection(picks, &read.selection)
    }

    fn result(&self, feature: &FeatureId) -> Option<PickTarget> {
        if let Some(body) = self.context.bodies.get(feature) {
            return Some(PickTarget::ContainerResult(body.clone()));
        }
        self.context
            .stated_features
            .contains(feature)
            .then(|| PickTarget::FeatureResult(feature.clone()))
    }

    fn owner(&self, link: &ReadLink) -> Option<NativeOwner> {
        let feature = link.target.as_ref()?.feature();
        Some(match self.result(feature)? {
            PickTarget::ContainerResult(body) => NativeOwner::Container(body),
            _ => NativeOwner::Feature(feature.clone()),
        })
    }

    fn target(&self, link: &ReadLink) -> Option<PickTarget> {
        let Some(target) = link.target.as_ref() else {
            return link
                .subelements
                .is_empty()
                .then(|| self.context.targets.origin(&link.object).cloned())
                .flatten();
        };
        let result = self.result(target.feature())?;
        Some(match target {
            ReadTarget::Sketch { sketch, .. } => {
                if !self.context.sketches.contains_key(sketch.as_str()) {
                    return None;
                }
                PickTarget::Sketch(sketch.clone())
            }
            ReadTarget::Datum(feature) => PickTarget::Datum {
                feature: feature.clone(),
                part: None,
            },
            ReadTarget::Feature(feature) => self
                .context
                .texts
                .sketch(feature)
                .map_or(result, |sketch| PickTarget::Sketch(sketch.clone())),
        })
    }

    fn subelement_pick(&self, link: &ReadLink, target: &ReadTarget, name: &str) -> Option<Picked> {
        let sketch = match target {
            ReadTarget::Sketch { sketch, .. } => Some(sketch),
            ReadTarget::Feature(feature) => self.context.texts.sketch(feature),
            ReadTarget::Datum(_) => None,
        }
        .filter(|sketch| self.context.sketches.contains_key(sketch.as_str()));
        if let (
            Some(_),
            ReadLinePick::Read {
                entity: Some(entity),
                ..
            },
        ) = (sketch, &link.line)
        {
            return Some(pick(
                PickTarget::SketchEntity(entity.clone()),
                crate::facts::native_name(name),
            ));
        }
        let frame = match target {
            ReadTarget::Datum(feature) if self.context.is_frame(feature) => Some(feature),
            _ => None,
        };
        match frame_part(sketch, frame, name) {
            Some(part) => Some(pick(part, None)),
            None => named_pick(self.owner(link)?, name),
        }
    }

    /// Whether a selection anchored at `self.anchor` may name `target` without
    /// violating dependency order (§5.3).
    fn can_reference(&self, target: &FeatureId) -> bool {
        target != self.feature
            && (self.anchor != Anchor::Input
                || self
                    .context
                    .targets
                    .precedes_in_container(self.feature, target))
    }

    fn ordered_selection<O: MemberOrder>(&self, read: &ReadSelection) -> Selection<O> {
        if read
            .links
            .iter()
            .flatten()
            .any(|link| link.line == ReadLinePick::Unread)
        {
            self.unread_line.set(true);
        }
        let valid = !read.links.is_empty()
            && read.links.iter().all(|link| {
                link.as_ref().is_some_and(|link| match &link.target {
                    Some(target) => self.can_reference(target.feature()),
                    None => {
                        link.subelements.is_empty()
                            && self.context.targets.origin(&link.object).is_some()
                    }
                })
            });
        if !valid {
            return unread(Some(&read.property), &self.anchor);
        }
        self.selection(self.picks(read), read)
    }

    fn selection<O: MemberOrder>(
        &self,
        picks: Option<Members<Picked, O>>,
        read: &ReadSelection,
    ) -> Selection<O> {
        let Some(picks) = picks else {
            return unread(Some(&read.property), &self.anchor);
        };
        let at = self.place_of(&self.anchor, read);
        let mut selection = unread(Some(&read.property), &at);
        selection.picks = Picks::Named(picks);
        selection
    }

    fn mirror_plane(
        &self,
        mut selection: OrderedSelection,
        resolved: Option<PlaneValue>,
    ) -> Construction<kinds::Plane> {
        if let Picks::Named(picks) = &selection.picks {
            let [only] = picks.as_slice() else {
                let input = ConstructionInput {
                    reference: Some(InputReference::Picks(selection)),
                    ..ConstructionInput::new()
                };
                return Construction::new(vec![input], resolved);
            };
            let target = match &only.target {
                PickTarget::Sketch(sketch)
                | PickTarget::SketchFrame {
                    sketch,
                    entity: PrincipalEntity::ZAxis,
                } => Some(PickTarget::SketchFrame {
                    sketch: sketch.clone(),
                    entity: PrincipalEntity::XyPlane,
                }),
                PickTarget::Datum {
                    feature,
                    part: None,
                } if self.context.is_frame(feature) => Some(PickTarget::Datum {
                    feature: feature.clone(),
                    part: Some(DatumPart::Principal(PrincipalEntity::XyPlane)),
                }),
                _ => None,
            };
            if let Some(target) = target {
                let native = only.native.clone();
                selection.picks =
                    Picks::Named(Members::new(vec![pick(target, native)]).unwrap_or_default());
            }
        }
        Construction::new(vec![ConstructionInput::coincident(selection)], resolved)
    }

    fn note(&self, dropped: &[&str], losses: &mut Vec<LossNote>) {
        for operand in dropped {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: {operand} has no complete design projection",
                self.feature
            )));
        }
    }
}

/// The taper of slope `value`, which the property `name` stores. `None` at
/// zero, which is off (§2.4), where no expression drives the property.
fn sloped<Q>(
    stating: &Stating<'_>,
    name: &str,
    value: Q,
    number: f64,
    taper: impl Fn(Dimension<Q>) -> HelixTaper,
) -> Option<HelixTaper> {
    (number != 0.0 || stating.is_driven(name))
        .then(|| taper(stating.dimension(name, value, number)))
}

fn unresolved(family: OperationFamily, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Unresolved {
        family,
        native_options,
        source_settings: NativeOptions::new(),
    }
}

pub(super) fn plane(origin: FinitePoint3, normal: UnitVector3) -> PlaneValue {
    PlaneValue {
        origin,
        normal,
        x_axis: ReferenceRule::FREECAD_AXIS.direction(normal),
    }
}

fn axis_frame(origin: FinitePoint3, axis: UnitVector3) -> Option<FrameValue> {
    FrameValue::from_axes(origin, axis, ReferenceRule::FREECAD_AXIS.direction(axis))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    use cadmpeg_ir::design::parameter::{
        DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
    };
    use cadmpeg_ir::design::selection::Anchor;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, UnitVector3};

    use crate::design::pattern::{
        ReadLayout, ReadLinear, ReadPattern, ReadPolar, ReadReference, ReadSeeds, ReadSpacing,
    };

    use super::super::sketches::{Scope, StoredSketches, Targets};
    use super::super::text_outlines::TextOutlines;
    use super::super::Source;
    use super::{pattern, Context, Parameters, Stating};

    fn parameter(name: &str, number: f64, feature: &FeatureId) -> DesignParameter {
        let scope = ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
        let id = ParameterId::mint(format!(
            "fcstd:design:parameter#{name}{}",
            number.to_string().replace('.', "p")
        ))
        .unwrap();
        DesignParameter {
            name: NonBlankString::new(name.to_owned()),
            owner: Some(ParameterOwner::Feature(feature.clone())),
            value: FiniteReal::new(number).map(ParameterValue::Number),
            ..DesignParameter::new(id, scope, ParameterDefinition::Unset)
        }
    }

    fn project(
        feature: &FeatureId,
        parameters: &Parameters<'_>,
        layout: ReadLayout,
    ) -> Option<FeatureOperation> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let source = Source::of(&[], &[], crate::persistence::Vocabulary::Objects);
        let stored = StoredSketches::default();
        let grouped = BTreeSet::new();
        let scope = Scope {
            ctx: &ctx,
            parameters: HashMap::new(),
            by_object: HashMap::new(),
            stored: &stored,
            source: &source,
            objects: &[],
            bodies: HashMap::new(),
            grouped: &grouped,
            containers: &[],
            attached_geometry: None,
        };
        let targets = Targets::default();
        let texts = TextOutlines::default();
        let geometry = cadmpeg_ir::brep::Topology::default();
        let features = BTreeMap::new();
        let stated = BTreeSet::new();
        let current = BTreeSet::new();
        let unproduced = BTreeSet::new();
        let bodies = BTreeMap::new();
        let context = Context {
            parameters,
            sketches: BTreeMap::new(),
            source: &source,
            features: &features,
            stated_features: &stated,
            current_features: &current,
            unproduced_features: &unproduced,
            bodies: &bodies,
            scope: &scope,
            targets: &targets,
            texts: &texts,
            geometry: &geometry,
            occurrences: &[],
            definitions: &[],
        };
        let stating = Stating {
            feature,
            object: "Pattern",
            anchor: Anchor::Current,
            context: &context,
            named_only: Cell::new(false),
            unread_line: Cell::new(false),
        };
        let read = ReadPattern {
            seeds: ReadSeeds::WholeShape {
                base: None,
                originals: Vec::new(),
                join: false,
            },
            layout,
            mode_is_read: true,
        };
        pattern::state(&read, &stating, &mut Vec::new()).map(|(operation, _)| operation)
    }

    fn literal_span<Q>(spacing: &Spacing<Q>) -> bool {
        matches!(
            spacing,
            Spacing::Span {
                span: Some(Dimension::Literal(_)),
                ..
            }
        )
    }

    #[test]
    fn polar_angle_does_not_bind_a_degree_number() {
        let feature = FeatureId::mint("fcstd:design:feature#Polar").unwrap();
        let angle = parameter("Angle", 90.0, &feature);
        let mut parameters = Parameters::new();
        parameters.insert((&feature, "Angle"), vec![&angle]);
        let operation = project(
            &feature,
            &parameters,
            ReadLayout::Single(crate::design::pattern::ReadStage::Polar(ReadPolar {
                origin: FinitePoint3::ZERO,
                direction: UnitVector3::Z_AXIS,
                reference: ReadReference::Vector,
                reversed: false,
                count: 4,
                count_name: Some("Occurrences"),
                spacing: FiniteReal::new(90.0).map(ReadSpacing::Extent),
            })),
        )
        .expect("polar pattern");
        let FeatureOperation::Pattern(pattern) = &operation else {
            panic!("pattern operation");
        };
        let PatternLayout::Circular(layout) = &pattern.layout else {
            panic!("circular layout");
        };
        assert!(
            literal_span(&layout.angular.spacing),
            "Angle 90 does not equal the radian spacing, so the spacing stays a literal"
        );
    }

    #[test]
    fn linear_length_does_not_bind_an_earlier_mismatched_length() {
        let feature = FeatureId::mint("fcstd:design:feature#Linear").unwrap();
        let short = parameter("Length", 5.0, &feature);
        let long = parameter("Length", 20.0, &feature);
        let mut parameters = Parameters::new();
        parameters.insert((&feature, "Length"), vec![&short, &long]);
        let operation = project(
            &feature,
            &parameters,
            ReadLayout::Single(crate::design::pattern::ReadStage::Linear(ReadLinear {
                direction: Some(UnitVector3::X_AXIS),
                reference: ReadReference::Vector,
                reversed: false,
                count: 3,
                count_name: Some("Occurrences"),
                offset_name: Some("Length"),
                spacing: FiniteReal::new(20.0).map(ReadSpacing::Extent),
            })),
        )
        .expect("linear pattern");
        let FeatureOperation::Pattern(pattern) = &operation else {
            panic!("pattern operation");
        };
        let PatternLayout::Linear(layout) = &pattern.layout else {
            panic!("linear layout");
        };
        assert!(
            literal_span(&layout.first.run.spacing),
            "the first Length is 5 and the spacing is 20, so the spacing stays a literal"
        );
    }
}
