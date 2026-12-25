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
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    PlaneValue, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameKind, NativeName, NativeNameValue};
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
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::reference::ReferenceRule;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::bindings;
use super::sketches::{
    attachment, is_attached, is_outside_current, leading_offset, own_result, pick, Attached,
};
use crate::design::datum::ReadElement;
use crate::design::feature::ReadFeature;
use crate::design::operand::{
    ReadBoolean, ReadLinePick, ReadLink, ReadPath, ReadProfile, ReadSelection, ReadTarget,
};
use crate::design::operation::ReadOperation;
use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;

const ASSUMED_PULL: &str =
    "a selected line is read as the pull direction in the way a pattern reads it as its axis";
const PROFILE_NORMAL_PARALLEL_TOLERANCE: f64 = 1e-9;

/// States `relation` between a construction and the line that `selection`
/// selects. An axis coincident with that line is the `AxisOf` a circle edge
/// that selects it. `false` where the selection selects no line.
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

/// An object by its name, or the sub-element `part` of it.
fn name_pick(object: &str, part: Option<&str>) -> Option<Picked> {
    let name = part.map_or_else(|| object.to_owned(), |part| format!("{object}.{part}"));
    Some(pick(
        PickTarget::Native { within: None },
        Some(NativeName {
            codec: cadmpeg_ir::codec_id!("fcstd"),
            value: NativeNameValue::Text(NonBlankString::new(name)?),
        }),
    ))
}

/// The sub-element `name` of the shape of `owner`.
fn named_pick(owner: NativeOwner, name: &str) -> Option<Picked> {
    Some(pick(
        PickTarget::Native {
            within: Some(owner),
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
        picks: Picks::Named(Members::new(vec![pick(target, None)]).unwrap_or_default()),
        native: None,
    }
}

pub(super) type Parameters<'a> = BTreeMap<(&'a FeatureId, &'a str), Vec<&'a DesignParameter>>;

/// The parameters of each feature by name. A stage of a multi-transform is no
/// feature: `stored` gives the object and the property that each of its
/// parameters is read from, and the parameter is indexed under those too.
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
    parameters
        .get(&(feature, name))
        .into_iter()
        .flatten()
        .copied()
        .find(|p| matches!(p.value, Some(ParameterValue::Boolean(v)) if v == value))
        .map_or(Dimension::Literal(value), |p| {
            Dimension::Parameter(p.id.clone())
        })
}

pub(super) struct Context<'a> {
    pub(super) parameters: &'a Parameters<'a>,
    pub(super) sketches: BTreeMap<&'a str, &'a Sketch>,
    pub(super) source: &'a super::Source<'a>,
    /// The objects of the design features, by feature.
    pub(super) features: &'a BTreeMap<&'a FeatureId, &'a ReadFeature>,
    pub(super) stated_features: &'a BTreeSet<FeatureId>,
    /// The features whose own result is in the current state.
    pub(super) current_features: &'a BTreeSet<FeatureId>,
    /// Top-level sketch features whose shape stays in the current geometry as
    /// an unproduced scope body.
    pub(super) unproduced_features: &'a BTreeSet<FeatureId>,
    /// The container of each Body.
    pub(super) bodies: &'a BTreeMap<FeatureId, ContainerId>,
    pub(super) scope: &'a super::sketches::Scope<'a>,
    pub(super) targets: &'a super::sketches::Targets,
    pub(super) texts: &'a super::text_outlines::TextOutlines,
    /// The current geometry, which holds the body that a feature stores.
    pub(super) geometry: TopologyRecords<'a>,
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
        anchor: match feature.operation.unfolded() {
            Some(folded) => Anchor::Pinned(Position::After(Member::Feature(folded.clone()))),
            None if ordered => Anchor::Input,
            None => Anchor::Current,
        },
        context,
        named_only: Cell::new(false),
        assumed_pull: Cell::new(false),
        unread_line: Cell::new(false),
    };
    let stated = match &feature.operation {
        ReadOperation::Native(_)
        | ReadOperation::Sketch(_)
        | ReadOperation::Spreadsheet
        | ReadOperation::Body(_)
        | ReadOperation::Stored => return None,
        ReadOperation::FeatureBase(source) => copy::base(source, stating, losses),
        ReadOperation::Import(read) => copy::import(read, feature),
        ReadOperation::Refine(source) => copy::refine(source, stating, losses),
        ReadOperation::Reverse(source) => copy::reverse(source, stating, losses),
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
    if stating.assumed_pull.get() {
        losses.push(
            FreecadLossCode::FeatureAxisLineAssumed
                .note(format!("{}: {ASSUMED_PULL}", stating.feature)),
        );
    }
    Some(stated)
}

/// The unfold that follows `feature`, a wall whose object stores its unfolded
/// shape. No object stores that step.
pub(super) fn unfold(
    feature: &ReadFeature,
    context: &Context<'_>,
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
        assumed_pull: Cell::new(false),
        unread_line: Cell::new(false),
    };
    Some(bend_wall::unfold(
        wall,
        wall.flat.as_ref()?,
        &stating,
        losses,
    ))
}

/// The feature a statement is for: what its dimensions bind to, and the
/// state its picks are anchored in.
struct Stating<'a> {
    feature: &'a FeatureId,
    object: &'a str,
    anchor: Anchor,
    context: &'a Context<'a>,
    /// A pick names an object that the state it is anchored in does not hold.
    named_only: Cell<bool>,
    /// A draft takes its pull direction from a selected line.
    assumed_pull: Cell<bool>,
    /// An axis is on no line that its selection can name.
    unread_line: Cell<bool>,
}

impl Stating<'_> {
    fn dimension<T>(&self, name: &str, value: T, number: f64) -> Dimension<T> {
        dimension(self.feature, self.context.parameters, name, value, number)
    }

    /// The parameter that the feature owns under `name`.
    fn parameter(&self, name: &str) -> Option<&DesignParameter> {
        self.context
            .parameters
            .get(&(self.feature, name))?
            .first()
            .copied()
    }

    /// Whether an expression drives the property `name`.
    fn is_driven(&self, name: &str) -> bool {
        self.parameter(name).is_some_and(|parameter| {
            !matches!(
                parameter.definition,
                ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number { .. })))
            )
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

    /// The Boolean `stated`, which is the property `name` or its complement.
    fn sense(&self, name: &str, stated: bool) -> Dimension<bool> {
        match self.flag(name, stated) {
            Dimension::Literal(_) => match self.flag(name, !stated) {
                Dimension::Parameter(complement) => Dimension::Negated(complement),
                _ => Dimension::Literal(stated),
            },
            bound => bound,
        }
    }

    /// The `Flip` step of [`Stating::sense`]. A literal false has no step.
    fn flips(&self, name: &str, stated: bool) -> Vec<PostStep> {
        match self.sense(name, stated) {
            Dimension::Literal(false) => Vec::new(),
            sense => vec![PostStep::Flip(sense)],
        }
    }

    /// The hand of a helix whose `LeftHanded` property stores `left`.
    fn hand(&self, left: bool) -> Dimension<Hand> {
        if let Dimension::Parameter(flag) = self.flag(bindings::LEFT_HANDED, left) {
            if let Some(hand) = bindings::hand(&flag) {
                return Dimension::Parameter(hand);
            }
        }
        Dimension::Literal(if left { Hand::Left } else { Hand::Right })
    }

    /// The picks of a profile link, and whether the design holds no sketch
    /// the link names.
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

    /// The state that a selection anchored at `anchor` picks `targets` in. The
    /// only target is read after itself where the current state does not hold
    /// it.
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

    /// The state that a selection anchored at `anchor` picks the objects of
    /// `selection` in.
    fn place_of(&self, anchor: &Anchor, selection: &ReadSelection) -> Anchor {
        let links = selection.links.iter().flatten();
        let targets = links.filter_map(|link| link.target.as_ref());
        self.place(anchor, targets.map(ReadTarget::feature))
    }

    /// Whether the state at `anchor` does not hold `target`.
    fn is_unheld(&self, anchor: &Anchor, target: &FeatureId) -> bool {
        let Context {
            targets,
            current_features,
            ..
        } = self.context;
        *anchor == Anchor::Current
            && is_outside_current(targets, current_features, self.feature, target)
    }

    /// The pick by name of the object of `feature`, which no state holds.
    fn name_of(&self, feature: &FeatureId) -> Option<Picked> {
        self.named_only.set(true);
        name_pick(&self.context.features.get(feature)?.object, None)
    }

    /// The picks of [`Stating::named`].
    fn picks<O: MemberOrder>(&self, selection: &ReadSelection) -> Option<Members<Picked, O>> {
        Members::new(self.named(selection)?).ok()
    }

    /// The picks of [`Stating::each`], where a whole object is itself.
    fn named(&self, selection: &ReadSelection) -> Option<Vec<Picked>> {
        self.each(selection, |link| self.target(link))
    }

    /// The picks of [`Stating::each`], where a whole object is its result.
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

    /// A pick per sub-element of each link, and the one that `whole` gives
    /// where a link states none. `None` where a link names no object the
    /// design holds, or where there is nothing to pick.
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

    /// Whether the entities that `selection` resolves to are records of the
    /// state it is anchored in. They are entities of the current model.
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

    /// Gives each of `picks`, those of `selection`, its entity of `resolved`.
    /// Whether the picks hold them.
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

    /// The plane that an end at `selection` states, where it picks one whole
    /// plane: of a datum, of a datum frame, or of an origin. `None` where the
    /// end is at other geometry.
    fn end_plane(&self, selection: &ReadSelection) -> Option<Construction<kinds::Plane>> {
        let picks = self.ordered_selection(selection);
        let Picks::Named(members) = &picks.picks else {
            return None;
        };
        let [picked] = members.as_slice() else {
            return None;
        };
        let frame_plane = matches!(
            picked.target,
            PickTarget::Datum {
                part: Some(DatumPart::Principal(
                    PrincipalEntity::XyPlane | PrincipalEntity::XzPlane | PrincipalEntity::YzPlane
                )),
                ..
            }
        );
        if !frame_plane && !self.context.targets.is_plane(&picked.target) {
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
                value: None,
                reversed: None,
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved,
            resolved_in: BTreeMap::new(),
        })
    }

    /// Where the plane `target`, the one pick of `selection`, lies: by the
    /// stored placement of its datum or of its origin plane. `None` for another
    /// plane of a frame, whose normal the decoder does not take from the frame.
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

    /// The path that `read` names.
    fn path(&self, read: &ReadPath) -> OrderedSelection {
        let picks = self.curves(&read.selection).and_then(|mut picks| {
            let edges = read.resolved.iter().cloned().map(EntityRef::Edge);
            self.resolve(&read.selection, &mut picks, edges.collect());
            Members::new(picks).ok()
        });
        self.selection(picks, &read.selection)
    }

    /// The whole result of `feature`, where the design holds it.
    fn result(&self, feature: &FeatureId) -> Option<PickTarget> {
        if let Some(body) = self.context.bodies.get(feature) {
            return Some(PickTarget::ContainerResult(body.clone()));
        }
        self.context
            .stated_features
            .contains(feature)
            .then(|| PickTarget::FeatureResult(feature.clone()))
    }

    /// What the sub-elements of a link lie in, where the design holds it.
    fn owner(&self, link: &ReadLink) -> Option<NativeOwner> {
        let feature = link.target.as_ref()?.feature();
        Some(match self.result(feature)? {
            PickTarget::ContainerResult(body) => NativeOwner::Container(body),
            _ => NativeOwner::Feature(feature.clone()),
        })
    }

    /// The whole object a link names, where the design holds it.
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

    /// A sub-element pick on `target`, typing sketch frame axes and datum frame
    /// parts where `FreeCAD` names them explicitly.
    fn subelement_pick(&self, link: &ReadLink, target: &ReadTarget, name: &str) -> Option<Picked> {
        let sketch = match target {
            ReadTarget::Sketch { sketch, .. } => Some(sketch),
            ReadTarget::Feature(feature) => self.context.texts.sketch(feature),
            ReadTarget::Datum(_) => None,
        }
        .filter(|sketch| self.context.sketches.contains_key(sketch.as_str()));
        match (sketch, target) {
            (Some(sketch), _) => {
                if let ReadLinePick::Read {
                    entity: Some(entity),
                    ..
                } = &link.line
                {
                    let native = NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(NonBlankString::new(name.to_owned())?),
                    };
                    return Some(pick(PickTarget::SketchEntity(entity.clone()), Some(native)));
                }
                let entity = match name {
                    "H_Axis" => Some(PrincipalEntity::XAxis),
                    "V_Axis" => Some(PrincipalEntity::YAxis),
                    "N_Axis" => Some(PrincipalEntity::ZAxis),
                    _ => None,
                };
                if let Some(entity) = entity {
                    return Some(pick(
                        PickTarget::SketchFrame {
                            sketch: sketch.clone(),
                            entity,
                        },
                        None,
                    ));
                }
            }
            (None, ReadTarget::Datum(feature)) if self.context.is_frame(feature) => {
                let entity = match name {
                    "X_Axis" | "XAxis" | "X" => Some(PrincipalEntity::XAxis),
                    "Y_Axis" | "YAxis" | "Y" => Some(PrincipalEntity::YAxis),
                    "Z_Axis" | "ZAxis" | "Z" => Some(PrincipalEntity::ZAxis),
                    "XY_Plane" | "XYPlane" | "XY" => Some(PrincipalEntity::XyPlane),
                    "XZ_Plane" | "XZPlane" | "XZ" => Some(PrincipalEntity::XzPlane),
                    "YZ_Plane" | "YZPlane" | "YZ" => Some(PrincipalEntity::YzPlane),
                    _ => None,
                };
                if let Some(entity) = entity {
                    return Some(pick(
                        PickTarget::Datum {
                            feature: feature.clone(),
                            part: Some(DatumPart::Principal(entity)),
                        },
                        None,
                    ));
                }
            }
            _ => {}
        }
        named_pick(self.owner(link)?, name)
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

    /// The selection of `read` when every linked target depend-orders before
    /// `self.anchor`, else unread.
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

    /// The selection of `picks`, and unread where there are none.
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

    /// The mirror plane `resolved` that `selection` picks. A sketch, picked
    /// whole or by its normal, and a whole coordinate system mirror across
    /// their own XY plane.
    fn mirror_plane(
        &self,
        mut selection: OrderedSelection,
        resolved: Option<PlaneValue>,
    ) -> Construction<kinds::Plane> {
        if let Picks::Named(picks) = &selection.picks {
            let [only] = picks.as_slice() else {
                let input = ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(selection)),
                    value: None,
                    reversed: None,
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

/// An operation of `family` whose operands are its options.
fn unresolved(family: OperationFamily, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Unresolved {
        family,
        native_options,
        source_settings: NativeOptions::new(),
    }
}

/// The mirror plane or neutral plane through `origin`, whose x axis has no
/// meaning.
pub(super) fn plane(origin: FinitePoint3, normal: UnitVector3) -> PlaneValue {
    PlaneValue {
        origin,
        normal,
        x_axis: ReferenceRule::FREECAD_AXIS.direction(normal),
    }
}

/// A frame at `origin` whose z axis is `axis`, where the x axis has no meaning.
fn axis_frame(origin: FinitePoint3, axis: UnitVector3) -> Option<FrameValue> {
    FrameValue::from_axes(origin, axis, ReferenceRule::FREECAD_AXIS.direction(axis))
}
