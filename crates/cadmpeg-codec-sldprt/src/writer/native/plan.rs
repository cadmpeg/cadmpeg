// SPDX-License-Identifier: Apache-2.0
//! The user features of a generated part as the native tree writes them, from
//! the neutral design, and the loss of each design record it does not write.
//!
//! The tree holds planar sketches on default planes and the blind extrusion
//! that makes the part's body. A feature with no such form is left out alone;
//! only the features that need it fall with it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::lowering::{lowering_report, FreezeCut};
use cadmpeg_ir::codec::write::taken_names::TakenNames;
use cadmpeg_ir::codec::write::{
    evaluation_missing, parameter_flattened, parameter_renamed, value_unwritable,
};
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension as Value;
use cadmpeg_ir::design::edit::{ConfiguredFeature, EditError};
use cadmpeg_ir::design::expr::{Expression, Node};
use cadmpeg_ir::design::feature::{Feature as DesignFeature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Sketch as DesignSketch};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOption};
use cadmpeg_ir::design::options::{BodyForm, Boolean, LoopNesting};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::LoweringReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::topology::BodyKind;

use super::extrude::{Extrusion, DEPTH_NAME};
use super::Feature;
use crate::design_v11::profile_check;
use crate::loss::SldprtLossCode;
use crate::resolved_features::write_prepare::GENERATED_NAME;

mod sketch;
#[cfg(test)]
mod tests;

/// Millimetres to metres.
const METRES_PER_MILLIMETRE: f64 = 0.001;

/// Why the tree writes nothing that a parameter with no value decides.
const NO_VALUE: &str = "a parameter it needs has no value";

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
    /// Each feature of the root scope, in its order.
    rows: Vec<Row<'a>>,
    losses: Losses<'a>,
}

/// What became of a feature of the design.
struct Row<'a> {
    feature: &'a DesignFeature,
    /// The name of the feature in the tree, where the tree writes it.
    name: Option<String>,
    /// Whether the geometry of the design holds a result of the feature.
    held: bool,
}

impl<'a> Plan<'a> {
    /// The plan of the root scope of `ir`.
    pub(in crate::writer) fn of(ir: &'a CadIr) -> Self {
        let Some(scope) = ir.root_scope() else {
            return Self::empty(ir, None);
        };
        let states = match states_in_force(ir, scope) {
            Ok(states) => states,
            Err(error) => {
                return Self::none(
                    ir,
                    &format!("its state in the active configuration does not resolve: {error}"),
                );
            }
        };
        let mut plan = Self::empty(ir, Some(scope));
        let steps = steps(ir, scope, states);
        let mut sketches = BTreeMap::new();
        for (at, step) in steps.iter().enumerate() {
            let name = match plan.write(ir, &steps, at, &mut sketches) {
                Ok(name) => Some(name),
                Err(reason) => {
                    plan.losses.features.push((&step.feature.id, reason));
                    None
                }
            };
            plan.rows.push(step.row(ir, name));
        }
        plan
    }

    /// The plan that writes no feature, because `reason`.
    pub(in crate::writer) fn none(ir: &'a CadIr, reason: &str) -> Self {
        let scope = ir.root_scope();
        let mut plan = Self::empty(ir, scope);
        for step in scope.map_or_else(Vec::new, |scope| steps(ir, scope, BTreeMap::new())) {
            let feature = step.feature;
            plan.losses.features.push((&feature.id, reason.to_owned()));
            plan.rows.push(step.row(ir, None));
        }
        plan
    }

    fn empty(ir: &'a CadIr, scope: Option<&'a DesignScope>) -> Self {
        let configuration = scope.and_then(|scope| active_configuration(ir, scope));
        let mut losses = Losses::default();
        if let Some(scope) = scope {
            losses.written.insert(scope.definition.as_str());
            losses
                .written
                .extend(scope.roots.iter().map(ContainerId::as_str));
        }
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
            rows: Vec::new(),
            losses,
        }
    }

    /// Write the feature of `steps[at]` and return its name in the tree, or
    /// say why the tree writes none of it. `sketches` holds the written
    /// sketches.
    fn write(
        &mut self,
        ir: &'a CadIr,
        steps: &[Step<'a>],
        at: usize,
        sketches: &mut BTreeMap<&'a SketchId, WrittenSketch<'a>>,
    ) -> Result<String, String> {
        let step = &steps[at];
        let Step {
            feature, barred, ..
        } = step;
        let definition = step.definition();
        if let Some(barred) = barred {
            return Err(barred.reason().to_owned());
        }
        if feature.unstated.is_some() {
            return Err("it has unread operands".into());
        }
        if step.suppressed(ir).ok_or(NO_VALUE)? {
            return Err("it is suppressed".into());
        }
        if feature.placement.is_some()
            || definition.assembly.is_some()
            || definition.fuzzy_tolerance.is_some()
            || definition.refine == Some(true)
        {
            return Err("it states a placement, an assembly context or a result cleanup".into());
        }
        let id = super::ids::FIRST_USER
            .checked_add(
                u32::try_from(self.features.len())
                    .map_err(|_| "the feature count exceeds the identifier space")?,
            )
            .ok_or("the feature count exceeds the identifier space")?;
        let name = match &definition.operation {
            FeatureOperation::Sketch(sketch) => {
                let sketch = ir
                    .design
                    .sketches
                    .iter()
                    .find(|candidate| &candidate.id == sketch && candidate.owner == feature.id)
                    .ok_or_else(|| format!("the design holds no sketch {sketch} of it"))?;
                let written = sketch::sketch(ir, sketch, id)?;
                self.sketch(ir, sketch, &written);
                sketches.insert(
                    &sketch.id,
                    WrittenSketch {
                        definition: sketch,
                        feature_id: id,
                        flipped: written.flipped,
                        closed: written.closed,
                    },
                );
                let name = self.losses.name(&feature.id, feature.name.as_deref(), id);
                self.features.push(Feature::Sketch(super::sketch::Sketch {
                    name: name.clone(),
                    ..written.sketch
                }));
                name
            }
            FeatureOperation::Extrude(extrude) => {
                let (sketch, state) = extrudable(ir, steps, at, extrude, sketches)?;
                let depth = depth(ir, extrude)?;
                let name = self.losses.name(&feature.id, feature.name.as_deref(), id);
                let extrusion = Extrusion {
                    name: name.clone(),
                    feature_id: id,
                    sketch_id: sketch.feature_id,
                    depth: depth.abs() * METRES_PER_MILLIMETRE,
                    reversed: against(ir, extrude)? ^ sketch.flipped ^ (depth < 0.0),
                };
                self.extrusion(ir, feature, extrude, state);
                self.absorb(sketch);
                self.features.push(Feature::Extrusion(extrusion));
                name
            }
            _ => return Err("its operation has no native form here".into()),
        };
        self.losses.written.insert(feature.id.as_str());
        self.losses.bind_flag(ir, feature.suppressed.as_ref());
        if step.unordered {
            self.losses.field(
                &feature.id,
                "its place, which the tree gives and the design does not",
            );
        }
        Ok(name)
    }

    /// Charge what the tree does not hold of a written sketch.
    fn sketch(&mut self, ir: &'a CadIr, sketch: &'a DesignSketch, written: &sketch::Written<'a>) {
        let losses = &mut self.losses;
        losses.written.insert(sketch.id.as_str());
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
        extrude: &Extrude,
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
                .field(&sketch.definition.owner, "its place before other sketches");
        }
    }

    /// What became of each feature of `ir` in a part whose tree holds the
    /// current bodies as the features `stored`, each the result of every
    /// feature that the tree does not write.
    pub(in crate::writer) fn lowering(
        &self,
        ir: &CadIr,
        stored: Vec<NonBlankString>,
    ) -> Result<LoweringReport, CodecError> {
        let frozen = self
            .rows
            .iter()
            .filter(|row| row.held && row.name.is_none())
            .map(|row| row.feature.id.clone())
            .collect::<Vec<_>>();
        let cut = frozen
            .first()
            .cloned()
            .filter(|_| !stored.is_empty())
            .map(|trigger| FreezeCut {
                targets: stored,
                trigger,
                frozen,
                downstream: Vec::new(),
            });
        let rows = self.rows.iter().map(|row| {
            let targets = row.name.as_deref().map(NonBlankString::new);
            (row.feature, targets.map(|name| name.into_iter().collect()))
        });
        lowering_report(ir, rows, cut)
    }

    /// The losses of the records of `ir` the plan does not write.
    pub(in crate::writer) fn losses(&self, ir: &CadIr) -> Vec<LossNote> {
        self.losses.notes(ir)
    }
}

/// A written sketch: its definition and object identifier, whether its normal opposes its
/// plane's, and the arrangement of its curves where they are closed chains.
struct WrittenSketch<'a> {
    definition: &'a DesignSketch,
    feature_id: u32,
    flipped: bool,
    closed: Option<Arrangement>,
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
    ir.root_scope()
        .and_then(|scope| active_configuration(ir, scope))
        .and_then(|configuration| configuration.name.as_ref())
        .map_or_else(
            || DEFAULT_CONFIGURATION.to_owned(),
            |name| name.as_str().to_owned(),
        )
}

/// What holds of each feature of `scope` in its active configuration.
fn states_in_force(
    ir: &CadIr,
    scope: &DesignScope,
) -> Result<BTreeMap<FeatureId, ConfiguredFeature>, EditError> {
    match ir.configured_feature_states(&scope.definition, scope.active_configuration.as_ref()) {
        // A marked scope with nothing in force over its base.
        Err(EditError::Unstated(_))
            if scope.active_configuration.is_none() && scope.active_arrangements.is_empty() =>
        {
            Ok(BTreeMap::new())
        }
        states => states,
    }
}

/// A feature at its place in the scope's order.
struct Step<'a> {
    feature: &'a DesignFeature,
    /// What the active configuration states of the feature.
    state: ConfiguredFeature,
    /// The ordered container that holds the feature, and the containers about
    /// it.
    containers: Vec<&'a ContainerId>,
    /// Whether the design states no place for the feature among the others.
    unordered: bool,
    /// Whether the rollback of a container that holds the feature is stated.
    rollback: bool,
    barred: Option<Bar>,
}

/// Why the tree writes no feature at a place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bar {
    Placed,
    RolledBack,
    Unordered,
}

impl Bar {
    fn reason(self) -> &'static str {
        match self {
            Self::Placed => "its container is placed",
            Self::RolledBack => "it lies after the rollback bar",
            Self::Unordered => "the order of its container is not stated",
        }
    }
}

impl<'a> Step<'a> {
    /// The definition of the feature in the active configuration.
    fn definition(&self) -> &FeatureDefinition {
        self.state
            .definition
            .as_ref()
            .unwrap_or(&self.feature.definition)
    }

    /// Whether the active configuration suppresses the feature: `None` where
    /// a parameter with no value decides it.
    fn suppressed(&self, ir: &CadIr) -> Option<bool> {
        self.state.suppressed.or_else(|| {
            self.feature
                .suppressed
                .as_ref()
                .map_or(Some(false), |own| ir.dimension_value(own).ok().flatten())
        })
    }

    /// What became of the feature, which the tree calls `name`.
    fn row(&self, ir: &CadIr, name: Option<String>) -> Row<'a> {
        Row {
            feature: self.feature,
            name,
            held: self.barred != Some(Bar::RolledBack) && !self.is_stateless(ir),
        }
    }

    /// Whether the feature changes no body there.
    fn is_stateless(&self, ir: &CadIr) -> bool {
        self.suppressed(ir) == Some(true) || self.definition().operation.cannot_change_state()
    }
}

/// The features of `scope`, each with its entry of `states`: those of its
/// unordered roots, then those of each ordered root.
fn steps<'a>(
    ir: &'a CadIr,
    scope: &'a DesignScope,
    states: BTreeMap<FeatureId, ConfiguredFeature>,
) -> Vec<Step<'a>> {
    struct Walk<'a> {
        states: BTreeMap<FeatureId, ConfiguredFeature>,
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
        barred: Option<Bar>,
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
                        place.barred = Some(Bar::Placed);
                    }
                    for member in members {
                        if matches!(rollback, Some(Rollback::Before(before)) if before == member) {
                            place.barred = Some(Bar::RolledBack);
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
                    place.barred = Some(Bar::Unordered);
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
                            state: self.states.remove(id).unwrap_or(ConfiguredFeature {
                                suppressed: None,
                                definition: None,
                            }),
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
        states,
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
    if !matches!(extrude.output.body, Some(BodyForm::Solid))
        || !matches!(extrude.output.boolean, Some(Boolean::NewBody))
    {
        return Err("it does not make a new solid body".into());
    }
    if extrude
        .options()
        .any(|option| option != ExtrudeOption::Outside)
        || !matches!(
            extrude.loops,
            None | Some(LoopNesting::Alternate | LoopNesting::EveryLevel)
        )
        || resolve(ir, extrude.outside.as_ref())?.unwrap_or(false)
    {
        return Err(
            "it states a draft, an offset, a start, a loop rule or a side the tree has no form \
             for here"
                .into(),
        );
    }
    blind(extrude)?;
    let sketch = whole_sketch(ir, extrude, sketches)?;
    let scope = ir
        .root_scope()
        .ok_or("the document holds no design scope")?;
    if let Some(other) = steps
        .iter()
        .find(|other| !std::ptr::eq(*other, step) && !other.is_stateless(ir))
    {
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

/// The written sketch that `extrude` picks: its picks take the faces that a
/// pick of the sketch takes.
fn whole_sketch<'s, 'a>(
    ir: &CadIr,
    extrude: &Extrude,
    sketches: &'s BTreeMap<&SketchId, WrittenSketch<'a>>,
) -> Result<&'s WrittenSketch<'a>, String> {
    if !matches!(extrude.profile.picks, Picks::Named(_)) {
        return Err("it names no profile".into());
    }
    if !matches!(extrude.profile.at, Anchor::Input) {
        return Err("it picks its profile in another context".into());
    }
    let sketch = extrude
        .profile
        .sketch(&ir.design.sketch_entities)
        .ok_or("its profile is no sketch")?;
    let written = sketches
        .get(sketch)
        .ok_or_else(|| format!("the tree does not write sketch {sketch} before it"))?;
    let closed = written.closed.as_ref().ok_or_else(|| {
        format!("the curves of sketch {sketch} are not closed chains that touch nothing")
    })?;
    let mut picked =
        closed.taken_as_alternate(&extrude.profile, written.definition, extrude.loops)?;
    let mut whole =
        profile_check::taken(closed, std::iter::once(PickTarget::Sketch(sketch.clone())))
            .ok_or("its sketch has no regions")?;
    picked.sort_unstable();
    whole.sort_unstable();
    if picked != whole {
        return Err("it extrudes a part of its sketch's regions".into());
    }
    Ok(written)
}

/// The amount of a one-sided blind span, and whether it lies against the
/// direction.
fn blind(extrude: &Extrude) -> Result<(&Value<cadmpeg_ir::scalar::Length>, bool), String> {
    extrude
        .span
        .as_ref()
        .and_then(Span::one_sided)
        .ok_or_else(|| "its span is not blind and one-sided".into())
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
    let reversed = extrude
        .normal_reversal()
        .ok_or("it runs along no profile normal")?;
    Ok(against ^ resolve(ir, Some(&reversed))?.unwrap_or(false))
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
                .ok_or_else(|| NO_VALUE.to_owned())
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
    names: TakenNames,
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
        if self.names.take(&name) {
            return name;
        }
        let numbered = |number: u64| {
            let mut kept = name.as_str();
            loop {
                let candidate = format!("{kept}{number}");
                if !GENERATED_NAME.fit(&candidate).was_cut() {
                    break candidate;
                }
                kept = kept
                    .char_indices()
                    .next_back()
                    .map_or("", |(end, _)| &kept[..end]);
            }
        };
        let unique = self.names.take_numbered(&mut u64::from(object), numbered);
        self.field(
            id,
            &format!("its name, written as {unique}, unique in the tree"),
        );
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

/// The losses of the design records of `ir` outside `named`, one for each arena
/// that the tree has a form for.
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
        ("scope", ids(&design.scopes, named)),
        ("container", ids(&design.containers, named)),
        ("feature", ids(&design.features, named)),
        ("sketch", ids(&design.sketches, named)),
        ("sketch entity", ids(&design.sketch_entities, named)),
        ("sketch constraint", ids(&design.sketch_constraints, named)),
        ("parameter", ids(&design.parameters, named)),
        ("configuration", ids(&design.configurations, named)),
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
