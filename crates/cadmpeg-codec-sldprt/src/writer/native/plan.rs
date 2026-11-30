// SPDX-License-Identifier: Apache-2.0
//! The user features of a generated part as the native tree writes them, from
//! the neutral design, and the loss of each design record it does not write.
//!
//! The tree holds planar sketches on default planes and the blind extrusion
//! that makes the part's body. A feature with no such form is left out alone;
//! only the features that need it fall with it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::codec::write::{
    evaluation_missing, parameter_flattened, parameter_renamed, value_unwritable,
};
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension as Value;
use cadmpeg_ir::design::expr::{Expression, Node};
use cadmpeg_ir::design::feature::{Feature as DesignFeature, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch as DesignSketch};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{BodyForm, Boolean, LoopNesting};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::sketches::SketchId;
use cadmpeg_ir::topology::BodyKind;

use super::extrude::{Extrusion, DEPTH_NAME};
use super::Feature;
use crate::loss::SldprtLossCode;
use crate::resolved_features::write_prepare::GENERATED_NAME;

mod sketch;
#[cfg(test)]
mod tests;

/// Millimetres to metres.
const METRES_PER_MILLIMETRE: f64 = 0.001;

/// The name of the written configuration of a design that names none.
const DEFAULT_CONFIGURATION: &str = "Default";

/// What the native tree writes of a design.
pub(in crate::writer) struct Plan<'a> {
    /// The user features in tree order.
    pub(in crate::writer) features: Vec<Feature>,
    /// The name of the one configuration the part holds.
    pub(in crate::writer) configuration: String,
    /// Whether the tree writes a feature whose state the design does not
    /// state, so that the configuration takes the stale mark.
    pub(in crate::writer) stale: bool,
    losses: Losses<'a>,
}

impl<'a> Plan<'a> {
    /// The plan of the root scope of `ir`.
    pub(in crate::writer) fn of(ir: &'a CadIr) -> Self {
        let scope = root_scope(ir);
        let mut plan = Self::empty(ir, scope);
        let steps = scope.map_or_else(Vec::new, |scope| steps(ir, scope));
        let mut sketches = BTreeMap::new();
        for (at, step) in steps.iter().enumerate() {
            if let Err(reason) = plan.write(ir, &steps, at, &mut sketches) {
                plan.losses.features.push((&step.feature.id, reason));
            }
        }
        plan
    }

    /// The plan that writes no feature, because `reason`.
    pub(in crate::writer) fn none(ir: &'a CadIr, reason: &str) -> Self {
        let scope = root_scope(ir);
        let mut plan = Self::empty(ir, scope);
        plan.losses.features.extend(
            scope
                .map_or_else(Vec::new, |scope| steps(ir, scope))
                .iter()
                .map(|step| (&step.feature.id, reason.to_owned())),
        );
        plan
    }

    fn empty(ir: &'a CadIr, scope: Option<&DesignScope>) -> Self {
        let configuration = scope.and_then(|scope| active_configuration(ir, scope));
        let mut losses = Losses::default();
        if let Some(configuration) = configuration {
            losses.written.insert(configuration.id.as_str());
            if configuration.comment.is_some() {
                losses.field(&configuration.id, "its comment");
            }
            if !configuration.materials.is_empty() {
                losses.field(&configuration.id, "its materials");
            }
        }
        for container in &ir.design.containers {
            if let Container::Ordered { id, folders, .. } = container {
                if !folders.is_empty() {
                    losses.field(id, "its folders");
                }
            }
        }
        Self {
            features: Vec::new(),
            configuration: configuration_name(ir),
            stale: false,
            losses,
        }
    }

    /// Write the feature of `steps[at]`, or say why the tree writes none of
    /// it. `sketches` holds the written sketches.
    fn write(
        &mut self,
        ir: &'a CadIr,
        steps: &[Step<'a>],
        at: usize,
        sketches: &mut BTreeMap<&'a SketchId, WrittenSketch<'a>>,
    ) -> Result<(), String> {
        let Step {
            feature, barred, ..
        } = &steps[at];
        if let Some(barred) = barred {
            return Err((*barred).to_owned());
        }
        if feature.unstated.is_some() {
            return Err("it has unread operands".into());
        }
        if resolve(ir, feature.suppressed.as_ref())?.unwrap_or(false) {
            return Err("it is suppressed".into());
        }
        if feature.placement.is_some()
            || feature.definition.assembly.is_some()
            || feature.definition.fuzzy_tolerance.is_some()
            || feature.definition.refine == Some(true)
        {
            return Err("it states a placement, an assembly context or a result cleanup".into());
        }
        let id = super::ids::FIRST_USER
            .checked_add(
                u32::try_from(self.features.len())
                    .map_err(|_| "the feature count exceeds the identifier space")?,
            )
            .ok_or("the feature count exceeds the identifier space")?;
        match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => {
                let sketch = ir
                    .design
                    .sketches
                    .iter()
                    .find(|candidate| &candidate.id == sketch && candidate.owner == feature.id)
                    .ok_or_else(|| format!("the design holds no sketch {sketch} of it"))?;
                let name = feature.name.as_deref().or(sketch.name.as_deref());
                let written = sketch::sketch(ir, sketch, id)?;
                self.sketch(ir, feature, sketch, &written);
                sketches.insert(
                    &sketch.id,
                    WrittenSketch {
                        feature: &feature.id,
                        feature_id: id,
                        flipped: written.flipped,
                        closed: !written.sketch.chains.is_empty(),
                    },
                );
                let name = self.losses.name(&feature.id, name, id);
                self.features.push(Feature::Sketch(super::sketch::Sketch {
                    name,
                    ..written.sketch
                }));
            }
            FeatureOperation::Extrude(extrude) => {
                let (sketch, state) = extrudable(ir, steps, at, extrude, sketches)?;
                let depth = depth(ir, extrude)?;
                let extrusion = Extrusion {
                    name: self.losses.name(&feature.id, feature.name.as_deref(), id),
                    feature_id: id,
                    sketch_id: sketch.feature_id,
                    depth: depth.abs() * METRES_PER_MILLIMETRE,
                    reversed: against(ir, extrude)? ^ sketch.flipped ^ (depth < 0.0),
                };
                self.extrusion(ir, feature, extrude, state);
                self.absorb(sketch);
                self.features.push(Feature::Extrusion(extrusion));
            }
            _ => return Err("its operation has no native form here".into()),
        }
        let Step { unordered, .. } = steps[at];
        self.losses.written.insert(feature.id.as_str());
        self.losses.bind_flag(ir, feature.suppressed.as_ref());
        if unordered {
            self.losses.field(
                &feature.id,
                "its place, which the tree gives and the design does not",
            );
        }
        Ok(())
    }

    /// Charge what the tree does not hold of a written sketch.
    fn sketch(
        &mut self,
        ir: &'a CadIr,
        feature: &'a DesignFeature,
        sketch: &'a DesignSketch,
        written: &sketch::Written<'a>,
    ) {
        let losses = &mut self.losses;
        losses.written.insert(sketch.id.as_str());
        if feature.name.is_some() && sketch.name.is_some() && feature.name != sketch.name {
            losses.field(&sketch.id, "its name, which its feature's replaces");
        }
        losses.native_options(&sketch.id, !sketch.native_options.is_empty());
        for entity in ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
        {
            losses.written.insert(entity.id.as_str());
            losses.native_options(&entity.id, !entity.native_options.is_empty());
            if matches!(entity.definition, EntityDefinition::Defined { .. }) {
                losses.field(&entity.id, "its defining form");
            }
        }
        for constraint in &written.constraints {
            losses.written.insert(constraint.id.as_str());
            losses.native_options(&constraint.id, !constraint.native_options.is_empty());
            losses.bind_flag(ir, constraint.active.as_ref());
        }
        for (constraint, reason) in &written.dropped {
            losses
                .constraints
                .push(format!("{} ({reason})", constraint.id));
            losses.written.insert(constraint.id.as_str());
        }
        for (parameter, name) in &written.parameters {
            losses.bind(ir, parameter, Some(name));
        }
    }

    /// Charge what the tree does not hold of a written extrusion.
    fn extrusion(
        &mut self,
        ir: &'a CadIr,
        feature: &'a DesignFeature,
        extrude: &'a Extrude,
        state: State,
    ) {
        let losses = &mut self.losses;
        if let State::Unstated = state {
            losses.missing.push(feature.id.as_str());
            self.stale = true;
        }
        losses.native_options(&feature.id, !extrude.native_options.is_empty());
        if let Ok((Value::Parameter(id) | Value::Negated(id), _)) = blind(extrude) {
            losses.bind(ir, id, Some(DEPTH_NAME));
        }
        losses.bind_flag(ir, extrude.outside.as_ref());
        if let Some(ExtrudeDirection::ProfileNormal { reversed }) = &extrude.direction {
            losses.bind_flag(ir, reversed.as_ref());
        }
    }

    /// Move a written sketch to the end of the tree, where the extrusion that
    /// takes it stands directly after it.
    fn absorb(&mut self, sketch: &WrittenSketch<'_>) {
        let last = self.features.len() - 1;
        if let Some(at) = self.features[..last]
            .iter()
            .position(|feature| feature.id() == sketch.feature_id)
        {
            self.features[at..].rotate_left(1);
            self.losses
                .field(sketch.feature, "its place before other sketches");
        }
    }

    /// The losses of the records of `ir` the plan does not write.
    pub(in crate::writer) fn losses(&self, ir: &CadIr) -> Vec<LossNote> {
        self.losses.notes(ir)
    }
}

/// A written sketch: its feature and object identifier, whether its normal opposes its
/// plane's, and whether its curves are closed chains.
struct WrittenSketch<'a> {
    feature: &'a FeatureId,
    feature_id: u32,
    flipped: bool,
    closed: bool,
}

/// The design scope of the root definition: the document's one scope, or the
/// scope whose definition no occurrence places.
fn root_scope(ir: &CadIr) -> Option<&DesignScope> {
    if let [scope] = ir.design.scopes.as_slice() {
        return Some(scope);
    }
    ir.design.scopes.iter().find(|scope| {
        ir.model
            .occurrences
            .iter()
            .all(|occurrence| occurrence.prototype != scope.definition)
    })
}

fn active_configuration<'a>(ir: &'a CadIr, scope: &DesignScope) -> Option<&'a DesignConfiguration> {
    let id = scope.active_configuration.as_ref()?;
    ir.design
        .configurations
        .iter()
        .find(|configuration| &configuration.id == id)
}

/// The name of the active configuration of the root scope.
pub(in crate::writer) fn configuration_name(ir: &CadIr) -> String {
    root_scope(ir)
        .and_then(|scope| active_configuration(ir, scope))
        .and_then(|configuration| configuration.name.as_ref())
        .map_or_else(
            || DEFAULT_CONFIGURATION.to_owned(),
            |name| name.as_str().to_owned(),
        )
}

/// A feature at its place in the scope's order.
struct Step<'a> {
    feature: &'a DesignFeature,
    /// The ordered container that holds the feature, and the containers about
    /// it.
    containers: Vec<&'a ContainerId>,
    /// Whether the design states no place for the feature among the others.
    unordered: bool,
    /// Whether the rollback of a container that holds the feature is stated.
    rollback: bool,
    /// Why the tree writes no feature at this place.
    barred: Option<&'static str>,
}

/// The features of `scope`: those of its unordered roots, then those of each
/// ordered root.
fn steps<'a>(ir: &'a CadIr, scope: &'a DesignScope) -> Vec<Step<'a>> {
    struct Walk<'a> {
        containers: BTreeMap<&'a ContainerId, &'a Container>,
        features: BTreeMap<&'a FeatureId, &'a DesignFeature>,
        visited: BTreeSet<&'a ContainerId>,
        steps: Vec<Step<'a>>,
    }
    #[derive(Clone)]
    struct Place<'a> {
        containers: Vec<&'a ContainerId>,
        unordered: bool,
        rollback: bool,
        barred: Option<&'static str>,
    }
    impl<'a> Walk<'a> {
        fn container(&mut self, id: &'a ContainerId, about: &Place<'a>) {
            let Some(container) = self.containers.get(id).copied() else {
                return;
            };
            if !self.visited.insert(id) {
                return;
            }
            let mut place = about.clone();
            place.containers.push(id);
            match container {
                Container::Ordered {
                    members,
                    rollback,
                    placement,
                    ..
                } => {
                    place.rollback &= rollback.is_some();
                    if placement.is_some() {
                        place.barred = Some("its container is placed");
                    }
                    for member in members {
                        if matches!(rollback, Some(Rollback::Before(before)) if before == member) {
                            place.barred = Some("it lies after the rollback bar");
                        }
                        self.member(member, &place);
                    }
                }
                Container::Unordered { members, .. } => {
                    place.unordered |= members.len() > 1;
                    for member in members {
                        self.member(member, &place);
                    }
                }
                Container::Unstated { members, .. } => {
                    place.barred = Some("the order of its container is not stated");
                    for member in members {
                        self.member(member, &place);
                    }
                }
            }
        }

        fn member(&mut self, member: &'a Member, place: &Place<'a>) {
            match member {
                Member::Container(id) => self.container(id, place),
                Member::Feature(id) => {
                    if let Some(feature) = self.features.get(id).copied() {
                        let place = place.clone();
                        self.steps.push(Step {
                            feature,
                            containers: place.containers,
                            unordered: place.unordered,
                            rollback: place.rollback,
                            barred: place.barred,
                        });
                    }
                }
            }
        }
    }
    let mut walk = Walk {
        containers: ir
            .design
            .containers
            .iter()
            .map(|container| (container.id(), container))
            .collect(),
        features: ir
            .design
            .features
            .iter()
            .map(|feature| (&feature.id, feature))
            .collect(),
        visited: BTreeSet::new(),
        steps: Vec::new(),
    };
    let (ordered, unordered): (Vec<_>, Vec<_>) = scope
        .roots
        .iter()
        .partition(|root| matches!(walk.containers.get(root), Some(Container::Ordered { .. })));
    for (at, root) in unordered
        .iter()
        .map(|root| (1, *root))
        .chain(ordered.iter().copied().enumerate())
    {
        walk.container(
            root,
            &Place {
                containers: Vec::new(),
                unordered: at > 0,
                rollback: true,
                barred: None,
            },
        );
    }
    walk.steps
}

/// What the design states of the state after an extrusion.
#[derive(Clone, Copy)]
enum State {
    /// The current geometry is that state.
    Current,
    /// No statement ties the current geometry to it.
    Unstated,
}

/// The sketch that the extrusion at `steps[at]` extrudes and the state after
/// it, where the tree holds the extrusion: one blind one-sided extrusion of a
/// whole written sketch that makes the part's one body.
fn extrudable<'s, 'a>(
    ir: &CadIr,
    steps: &[Step<'_>],
    at: usize,
    extrude: &Extrude,
    sketches: &'s BTreeMap<&SketchId, WrittenSketch<'a>>,
) -> Result<(&'s WrittenSketch<'a>, State), String> {
    let step = &steps[at];
    if step.unordered {
        return Err("the design does not state its place".into());
    }
    let sketch = whole_sketch(ir, extrude, sketches)?;
    if !matches!(extrude.output.body, Some(BodyForm::Solid))
        || !matches!(extrude.output.boolean, Some(Boolean::NewBody))
    {
        return Err("it does not make a new solid body".into());
    }
    if extrude.draft.is_some()
        || extrude.fit.is_some()
        || extrude.sheet_cut.is_some()
        || !matches!(extrude.origin, None | Some(ExtrudeOrigin::ProfilePlane))
        || !matches!(extrude.loops, None | Some(LoopNesting::Alternate))
        || resolve(ir, extrude.outside.as_ref())?.unwrap_or(false)
    {
        return Err(
            "it states a draft, an offset, a start, a loop rule or a side the tree has no form \
             for here"
                .into(),
        );
    }
    let scope = root_scope(ir).ok_or("the document holds no design scope")?;
    if let Some(other) = steps.iter().find(|other| {
        !std::ptr::eq(*other, step)
            && !ir
                .is_stateless(&other.feature.id, scope.active_configuration.as_ref())
                .unwrap_or(false)
    }) {
        return Err(format!(
            "feature {} also makes the part's body, and the tree writes one extrusion as the \
             whole of it",
            other.feature.id
        ));
    }
    let [body] = ir.geometry.bodies.as_slice() else {
        return Err(format!(
            "the part holds {} bodies",
            ir.geometry.bodies.len()
        ));
    };
    if body.kind != BodyKind::Solid || scope.unproduced.contains(&body.id) {
        return Err(format!("body {} is no solid that it makes", body.id));
    }
    let state = if !step.rollback || scope.current.is_empty() {
        State::Unstated
    } else if scope
        .current
        .iter()
        .any(|current| current.bodies.contains(&body.id) && after(steps, at, &current.at))
    {
        State::Current
    } else {
        return Err(format!(
            "the design does not state body {} as the state after it",
            body.id
        ));
    };
    Ok((sketch, state))
}

/// Whether `position` lies after the feature at `steps[at]`.
fn after(steps: &[Step<'_>], at: usize, position: &Position) -> bool {
    match position {
        Position::Start(_) => false,
        Position::After(Member::Feature(id)) => {
            steps[at..].iter().any(|step| &step.feature.id == id)
        }
        Position::After(Member::Container(id)) => {
            steps[at..].iter().any(|step| step.containers.contains(&id))
        }
    }
}

/// The written sketch whose every closed region `extrude` picks.
fn whole_sketch<'s, 'a>(
    ir: &CadIr,
    extrude: &Extrude,
    sketches: &'s BTreeMap<&SketchId, WrittenSketch<'a>>,
) -> Result<&'s WrittenSketch<'a>, String> {
    let Picks::Named(picks) = &extrude.profile.picks else {
        return Err("it names no profile".into());
    };
    let picks = picks.as_slice();
    if !matches!(extrude.profile.at, Anchor::Input)
        || picks
            .iter()
            .any(|picked| picked.context.is_some() || picked.domain.is_some())
    {
        return Err("it picks its profile in another context or in part".into());
    }
    let mut picked = None;
    let mut uses = Some(Vec::new());
    for pick in picks {
        let sketch = match &pick.target {
            PickTarget::Sketch(sketch) if picks.len() == 1 => {
                uses = None;
                sketch
            }
            PickTarget::SketchRegion { sketch, region } => {
                let boundary = region.outer.iter().chain(region.holes.iter().flatten());
                for usage in boundary {
                    if usage.fragment.is_some() {
                        return Err("it extrudes a part of its sketch's regions".into());
                    }
                    if let Some(uses) = &mut uses {
                        uses.push(&usage.entity);
                    }
                }
                sketch
            }
            _ => return Err("its profile is no sketch".into()),
        };
        if picked.is_some_and(|other| other != sketch) {
            return Err("its profile is of several sketches".into());
        }
        picked = Some(sketch);
    }
    let sketch = picked.ok_or("it names no profile")?;
    let written = sketches
        .get(sketch)
        .ok_or_else(|| format!("the tree does not write sketch {sketch} before it"))?;
    if !written.closed {
        return Err(format!(
            "the curves of sketch {sketch} are not closed chains that touch nothing"
        ));
    }
    // Regions of disjoint closed chains are all of them, taken alternately,
    // exactly where each chain bounds one picked region.
    if let Some(mut uses) = uses {
        let mut curves = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| {
                &entity.sketch == sketch
                    && !matches!(
                        entity.definition,
                        EntityDefinition::Free(PlanarCurve::Point(_))
                            | EntityDefinition::Defined {
                                solved: Some(PlanarCurve::Point(_)),
                                ..
                            }
                    )
            })
            .map(|entity| &entity.id)
            .collect::<Vec<_>>();
        uses.sort_unstable();
        curves.sort_unstable();
        if uses != curves {
            return Err("it extrudes a part of its sketch's regions".into());
        }
    }
    Ok(written)
}

/// The amount of a one-sided blind span, and whether it lies against the
/// direction.
fn blind(extrude: &Extrude) -> Result<(&Value<cadmpeg_ir::scalar::Length>, bool), String> {
    match &extrude.span {
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::AtOrigin, Limit::Amount(amount)) => Ok((amount, false)),
            (Limit::Amount(amount), Limit::AtOrigin) => Ok((amount, true)),
            _ => Err("its span is not blind and one-sided".into()),
        },
        _ => Err("its span is not blind and one-sided".into()),
    }
}

/// The signed depth of a blind extrusion, in millimetres.
fn depth(ir: &CadIr, extrude: &Extrude) -> Result<f64, String> {
    let (amount, _) = blind(extrude)?;
    let depth = resolve(ir, Some(amount))?
        .ok_or("its depth has no value")?
        .get();
    if depth == 0.0 {
        return Err("its depth is zero".into());
    }
    Ok(depth)
}

/// Whether a blind extrusion of positive depth runs against its sketch's
/// normal.
fn against(ir: &CadIr, extrude: &Extrude) -> Result<bool, String> {
    let (_, against) = blind(extrude)?;
    let reversed = match &extrude.direction {
        None => false,
        Some(ExtrudeDirection::ProfileNormal { reversed }) => {
            resolve(ir, reversed.as_ref())?.unwrap_or(false)
        }
        Some(_) => return Err("it runs along no profile normal".into()),
    };
    Ok(against ^ reversed)
}

/// The value of a dimension: `None` for none, a refusal for one with no value.
fn resolve<T: Clone + serde::de::DeserializeOwned>(
    ir: &CadIr,
    dimension: Option<&Value<T>>,
) -> Result<Option<T>, String> {
    dimension
        .map(|dimension| {
            ir.dimension_value(dimension)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "a parameter it needs has no value".to_owned())
        })
        .transpose()
}

/// What the plan leaves out.
#[derive(Default)]
struct Losses<'a> {
    /// The design records the tree writes, or whose loss names them.
    written: BTreeSet<&'a str>,
    /// The features the tree does not write, each with why.
    features: Vec<(&'a FeatureId, String)>,
    /// The constraints written sketches leave out, each with why.
    constraints: Vec<String>,
    /// The fields of written records the tree does not hold.
    fields: Vec<String>,
    /// The written features whose state the design does not state.
    missing: Vec<&'a str>,
    flattened: BTreeSet<&'a str>,
    renamed: BTreeSet<String>,
    cut: Vec<String>,
    names: BTreeSet<String>,
}

impl<'a> Losses<'a> {
    fn field(&mut self, id: &impl std::fmt::Display, field: &str) {
        self.fields.push(format!("{id}: {field}"));
    }

    fn native_options(&mut self, id: &impl std::fmt::Display, present: bool) {
        if present {
            self.field(id, "its native options");
        }
    }

    /// The tree's name for the feature `id` of object identifier `object`.
    fn name(&mut self, id: &FeatureId, stated: Option<&str>, object: u32) -> String {
        let stated = stated
            .filter(|name| !name.is_empty())
            .unwrap_or(id.as_str());
        let fitted = GENERATED_NAME.fit(stated);
        self.cut.extend(fitted.unwritable_entry(id.as_str()));
        let name = fitted.text.to_owned();
        if self.names.insert(name.clone()) {
            return name;
        }
        let suffix = object.to_string();
        let mut kept = name.as_str();
        let unique = loop {
            let candidate = format!("{kept}{suffix}");
            if !GENERATED_NAME.fit(&candidate).was_cut() {
                break candidate;
            }
            kept = kept
                .char_indices()
                .next_back()
                .map_or("", |(end, _)| &kept[..end]);
        };
        self.field(
            id,
            &format!("its name, written as {unique}, unique in the tree"),
        );
        self.names.insert(unique.clone());
        unique
    }

    /// Charge what the tree does not hold of a parameter whose value it
    /// writes: in a dimension parameter called `name`, or in no parameter.
    fn bind(&mut self, ir: &'a CadIr, id: &ParameterId, name: Option<&str>) {
        let Some(parameter) = ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
        else {
            return;
        };
        if !self.written.insert(parameter.id.as_str()) {
            self.field(id, "its binding of a second dimension");
            return;
        }
        if name.is_none() || !is_literal(parameter) {
            self.flattened.insert(parameter.id.as_str());
        }
        if let (Some(name), Some(stated)) = (name, &parameter.name) {
            if stated.as_str() != name {
                self.renamed.insert(format!("{id} ({stated} as {name})"));
            }
        }
        for (held, field) in [
            (parameter.unit.is_some(), "its unit"),
            (parameter.display.is_some(), "its display"),
            (parameter.tolerance.is_some(), "its tolerance"),
            (parameter.comment.is_some(), "its comment"),
            (!parameter.native_options.is_empty(), "its native options"),
        ] {
            if held {
                self.field(id, field);
            }
        }
    }

    /// Charge the parameter that drives a flag whose value the tree writes.
    fn bind_flag(&mut self, ir: &'a CadIr, flag: Option<&Value<bool>>) {
        if let Some(Value::Parameter(id) | Value::Negated(id)) = flag {
            self.bind(ir, id, None);
        }
    }

    fn notes(&self, ir: &CadIr) -> Vec<LossNote> {
        let mut notes = Vec::new();
        if !self.features.is_empty() {
            let features = self
                .features
                .iter()
                .map(|(id, reason)| format!("{id} ({reason})"))
                .collect::<Vec<_>>();
            notes.push(SldprtLossCode::WriterFeaturesOmitted.note(format!(
                "{} feature(s) have no object in the native tree: {}",
                features.len(),
                features.join(", ")
            )));
        }
        let named = self
            .features
            .iter()
            .map(|(id, _)| id.as_str())
            .chain(self.written.iter().copied())
            .collect();
        notes.extend(unwritten_records(ir, &named));
        if !self.constraints.is_empty() {
            notes.push(SldprtLossCode::WriterSketchConstraintsOmitted.note(format!(
                "{} constraint(s) of written sketches have no native relation or dimension: {}",
                self.constraints.len(),
                self.constraints.join(", ")
            )));
        }
        if !self.fields.is_empty() {
            let mut fields = self.fields.clone();
            fields.sort();
            notes.push(SldprtLossCode::WriterFeatureFieldsOmitted.note(format!(
                "the native tree does not hold {} field(s) of the design records it writes: {}",
                fields.len(),
                fields.join(", ")
            )));
        }
        notes.extend(evaluation_missing(
            "SLDPRT",
            "takes the current geometry, which the design does not state as their result, for \
             the state after these features, and marks the configuration \
             swConfigurationNeedsUpdate",
            self.missing.iter().copied(),
        ));
        notes.extend(parameter_flattened(
            "SLDPRT",
            "writes the values of these parameters without their expressions",
            self.flattened.iter().copied(),
        ));
        notes.extend(parameter_renamed(
            "SLDPRT",
            "gives these parameters the names of the dimensions they drive",
            self.renamed.iter().cloned(),
        ));
        notes.extend(value_unwritable(
            "SLDPRT",
            "cuts these names at a character boundary to their field's width",
            self.cut.iter().cloned(),
        ));
        notes
    }
}

/// Whether `parameter` is defined by the value it states.
fn is_literal(parameter: &DesignParameter) -> bool {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Neutral(neutral)) => match &neutral.0 {
            Node::Number { .. } | Node::Boolean(_) => true,
            Node::Unary { operand, .. } => matches!(**operand, Node::Number { .. }),
            _ => false,
        },
        _ => false,
    }
}

/// The losses of the design records of `ir` outside `named`, one per arena.
fn unwritten_records(ir: &CadIr, named: &BTreeSet<&str>) -> Vec<LossNote> {
    fn ids<'a, T: ArenaRecord>(records: &'a [T], named: &BTreeSet<&str>) -> Vec<&'a str> {
        records
            .iter()
            .map(ArenaRecord::record_identity)
            .filter(|id| !named.contains(id))
            .collect()
    }
    let design = &ir.design;
    let mut arenas = vec![
        ("feature", ids(&design.features, named)),
        ("sketch", ids(&design.sketches, named)),
        ("sketch entity", ids(&design.sketch_entities, named)),
        ("sketch constraint", ids(&design.sketch_constraints, named)),
        ("spatial sketch", ids(&design.spatial_sketches, named)),
        (
            "spatial sketch entity",
            ids(&design.spatial_sketch_entities, named),
        ),
        (
            "spatial sketch constraint",
            ids(&design.spatial_sketch_constraints, named),
        ),
        ("parameter", ids(&design.parameters, named)),
        ("spreadsheet", ids(&design.spreadsheets, named)),
        ("sheet-metal rule", ids(&design.sheet_metal_rules, named)),
        ("configuration", ids(&design.configurations, named)),
        ("arrangement", ids(&design.arrangements, named)),
        ("evaluation", ids(&design.evaluations, named)),
    ];
    arenas.retain(|(_, ids)| !ids.is_empty());
    arenas
        .into_iter()
        .map(|(arena, mut ids)| {
            ids.sort_unstable();
            SldprtLossCode::WriterDesignRecordsOmitted.note(format!(
                "{} {arena} record(s) of the design are not written: {}",
                ids.len(),
                ids.join(", ")
            ))
        })
        .collect()
}
