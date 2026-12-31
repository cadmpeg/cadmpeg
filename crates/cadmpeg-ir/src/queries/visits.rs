// SPDX-License-Identifier: Apache-2.0
//! Walks over a record: the ids it mentions, the states it reads, and
//! rewrites of its positions, measures, and constructions. Each walk takes a
//! record by its type from the walk of [`Nodes`].

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::declared_measures::DeclaredTarget;
use crate::design::expr::{Measure, MeasureTarget};
use crate::design::ids::ConfigurationId;
use crate::design::ops::body::Transformation;
use crate::design::refs::{Position, StateRef};
use crate::design::selection::{Anchor, PickResolution, PickTarget, Picked};
use crate::nodes::{Nodes, Visit};
use crate::queries::{malformed, EditError};
use crate::tessellation::Tessellation;

/// The record as `T`, where it is one.
pub(crate) fn as_a<T: 'static>(record: &mut dyn Any) -> Option<&mut T> {
    record.downcast_mut()
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StateRead {
    At(Position),
    Input,
    Current,
}

#[derive(Debug, Default)]
pub(crate) struct Reads {
    pub(super) mentions: BTreeSet<String>,
    pub(super) state_mentions: BTreeSet<String>,
    pub(crate) states: Vec<StateRead>,
}

impl Reads {
    pub(crate) fn all_mentions(&self) -> impl Iterator<Item = &String> {
        self.mentions.union(&self.state_mentions)
    }
}

#[derive(Default)]
struct Reader {
    found: Reads,
    in_position: bool,
}

impl Visit for Reader {
    const KEYS: bool = true;

    fn id(&mut self, id: &str) {
        let found = if self.in_position {
            &mut self.found.state_mentions
        } else {
            &mut self.found.mentions
        };
        found.insert(id.to_owned());
    }

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(at) = as_a::<Position>(record) {
            self.found.states.push(StateRead::At(at.clone()));
            self.in_position = true;
            at.fields(self);
            self.in_position = false;
            return false;
        }
        if let Some(anchor) = as_a::<Anchor>(record) {
            match anchor {
                Anchor::Input => self.found.states.push(StateRead::Input),
                Anchor::Current => self.found.states.push(StateRead::Current),
                Anchor::Pinned(_) | Anchor::Native(_) => {}
            }
        } else if let Some(measure) = as_a::<Measure>(record) {
            if matches!(measure.of, MeasureTarget::Model) {
                self.found.states.push(StateRead::Current);
            }
        }
        true
    }
}

pub(crate) fn record_reads<T: Nodes + Clone + Serialize>(record: &T) -> Reads {
    let mut reader = Reader::default();
    record.clone().nodes(&mut reader);
    compare_reads(record, &reader.found);
    reader.found
}

fn js<T: Any>(record: &T) -> Option<serde_json::Value> {
    let any: &dyn Any = record;
    macro_rules! each { ($($t:ty),*) => { $(if let Some(v) = any.downcast_ref::<$t>() { return crate::hash::finite_json::to_json_value(v).ok(); })* } }
    use crate::design::*;
    each!(
        feature::Feature,
        parameter::DesignParameter,
        parameter::ParameterDefinition,
        program::ProgramBody,
        configuration::FeatureStateOverride,
        configuration::ParameterOverride,
        feature::FeatureDefinition,
        ops::sketch::Sketch,
        ops::sketch::SpatialSketch,
        spreadsheet::Spreadsheet,
        ops::sketch::SketchEntity<ops::sketch::Planar>,
        ops::sketch::SketchEntity<ops::sketch::Spatial>,
        ops::sketch::SketchConstraint<ops::sketch::Planar>,
        ops::sketch::SketchConstraint<ops::sketch::Spatial>,
        crate::process::setup::Setup,
        crate::process::operation::Operation,
        crate::process::feature::MachiningFeature,
        crate::process::groups::ProcessGroup,
        crate::process::tool::Tool,
        crate::process::tool::Preset,
        crate::process::tool::Machine,
        crate::process::setup::Program,
        crate::process::groups::ProcessParameter,
        Measure,
        expr::Expression,
        Vec<selection::Selection<selection::Ordered>>
    );
    None
}

fn compare_reads<T: Serialize>(record: &T, new: &Reads) {
    let Some(json) = crate::hash::finite_json::to_json_value(record).ok() else {
        eprintln!("UNCOMPARED reads {}", std::any::type_name::<T>());
        return;
    };
    let old = crate::queries::oldwire::reads(&json, &|_| true);
    let ids = |set: &BTreeSet<String>| {
        set.iter()
            .filter(|s| s.contains('#'))
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    let all: BTreeSet<String> = new.all_mentions().cloned().collect();
    let old_all: BTreeSet<String> = old.mentions.union(&old.state_mentions).cloned().collect();
    assert_eq!(ids(&all), ids(&old_all), "DIFF mentions {json}");
    assert!(all.is_subset(&old_all), "DIFF extra {all:?} {json}");
    assert_eq!(
        ids(&new.state_mentions),
        ids(&old.state_mentions),
        "DIFF state mentions {json}"
    );
    let mut a: Vec<String> = new.states.iter().map(|s| format!("{s:?}")).collect();
    let mut b: Vec<String> = old
        .states
        .iter()
        .map(|s| format!("{s:?}").replace("oldwire::", ""))
        .collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "DIFF states {json}");
}

/// A walk that changes a record.
trait Edit: Visit {
    fn changed(&self) -> bool;
}

/// Changes `record`, and admits a changed record again as its reader does.
fn edit<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    mut visit: impl Edit,
    old: impl FnOnce(&mut serde_json::Value) -> bool,
) -> Result<bool, EditError> {
    let mut expected = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
    let old_changed = old(&mut expected);
    record.nodes(&mut visit);
    assert_eq!(visit.changed(), old_changed, "DIFF changed {expected}");
    {
        let now = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
        assert_eq!(now, expected, "DIFF edit");
    }
    if !visit.changed() {
        return Ok(false);
    }
    let json = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
    *record = cadmpeg_core::serde_erase::from_json_value(&json).map_err(malformed)?;
    Ok(true)
}

struct Repin<'a> {
    from: HashSet<&'a Position>,
    /// The position that replaces one of `from`; `None` re-anchors the
    /// selections pinned to one.
    to: Option<&'a Position>,
    changed: bool,
}

impl Edit for Repin<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Repin<'_> {
    const KEYS: bool = true;

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(to) = self.to {
            if let Some(at) = as_a::<Position>(record) {
                if self.from.contains(at) {
                    at.clone_from(to);
                    self.changed = true;
                    return false;
                }
            }
        } else if let Some(anchor) = as_a::<Anchor>(record) {
            if matches!(anchor, Anchor::Pinned(at) if self.from.contains(at)) {
                *anchor = Anchor::Current;
                self.changed = true;
                return false;
            }
        }
        true
    }
}

pub(crate) fn retarget<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    from: &[Position],
    to: &Position,
) -> Result<bool, EditError> {
    let old_from = from.to_vec();
    let old_to = crate::hash::finite_json::to_json_value(to).map_err(malformed)?;
    edit(
        record,
        Repin {
            from: from.iter().collect(),
            to: Some(to),
            changed: false,
        },
        |json| crate::queries::oldwire::retarget(json, &old_from, &old_to),
    )
}

/// Re-anchors every selection pinned to a position of `from` to `Current`
/// (§5.8), and reports whether it re-anchored one.
pub(crate) fn re_anchor<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    from: &[Position],
) -> Result<bool, EditError> {
    let old_from = from.to_vec();
    edit(
        record,
        Repin {
            from: from.iter().collect(),
            to: None,
            changed: false,
        },
        |json| crate::queries::oldwire::re_anchor(json, &old_from),
    )
}

struct Holds<'a> {
    ids: &'a BTreeSet<String>,
    found: bool,
}

impl Visit for Holds<'_> {
    const KEYS: bool = true;

    fn id(&mut self, id: &str) {
        self.found |= self.ids.contains(id);
    }
}

/// Whether `value` names an id of `ids`.
fn holds<T: Nodes>(value: &mut T, ids: &BTreeSet<String>) -> bool {
    let mut visit = Holds { ids, found: false };
    value.nodes(&mut visit);
    visit.found
}

struct Unresolve<'a> {
    gone: &'a BTreeSet<String>,
    changed: bool,
}

impl Edit for Unresolve<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Unresolve<'_> {
    const KEYS: bool = true;

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        let Some(pick) = as_a::<Picked>(record) else {
            return true;
        };
        if pick
            .resolved
            .as_mut()
            .is_some_and(|list| holds(list, self.gone))
        {
            pick.resolved = None;
            if pick.resolution == Some(PickResolution::Alias) {
                pick.resolution = None;
            }
            self.changed = true;
        }
        if let Some(PickResolution::Unresolved(unresolved)) = &mut pick.resolution {
            if unresolved
                .candidates
                .as_mut()
                .is_some_and(|list| holds(list, self.gone))
            {
                unresolved.candidates = None;
                self.changed = true;
            }
        }
        true
    }
}

/// Clears a pick's resolved entities and alias proof, or its candidate
/// list, if the list names a deleted record (§5.8). Keep the stated reason
/// for an unresolved pick: fewer surviving candidates prove no resolution.
pub(crate) fn clear_resolved<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    gone: &BTreeSet<String>,
) -> Result<bool, EditError> {
    edit(
        record,
        Unresolve {
            gone,
            changed: false,
        },
        |json| crate::queries::oldwire::clear_resolved(json, gone),
    )
}

struct Unmove<'a> {
    bound: &'a BTreeSet<String>,
    changed: bool,
}

impl Edit for Unmove<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Unmove<'_> {
    const KEYS: bool = true;

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(Transformation { steps, resolved }) = as_a::<Transformation>(record) {
            if resolved.is_some() && holds(steps, self.bound) {
                *resolved = None;
                self.changed = true;
            }
        }
        true
    }
}

/// Removes the `resolved` of every `Transformation` one of whose steps names
/// a parameter of `bound` (§6.5), and reports whether it removed one.
pub(crate) fn clear_transformations<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    bound: &BTreeSet<String>,
) -> Result<bool, EditError> {
    edit(
        record,
        Unmove {
            bound,
            changed: false,
        },
        |json| crate::queries::oldwire::clear_transformations(json, bound),
    )
}

struct Exchange<'a> {
    outgoing: &'a ConfigurationId,
    incoming: &'a ConfigurationId,
    changed: bool,
}

impl Edit for Exchange<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Exchange<'_> {
    const KEYS: bool = true;

    fn construction<K: Nodes + Ord + Clone, T: Nodes>(
        &mut self,
        cached: bool,
        resolved: &mut Option<T>,
        resolved_in: &mut BTreeMap<K, T>,
    ) {
        let key = |id: &ConfigurationId| {
            let id: &dyn Any = id;
            id.downcast_ref::<K>().cloned()
        };
        let (Some(outgoing), Some(incoming)) = (key(self.outgoing), key(self.incoming)) else {
            return;
        };
        if !cached {
            return;
        }
        let previous = resolved.take();
        *resolved = resolved_in.remove(&incoming);
        match previous {
            Some(value) => {
                resolved_in.insert(outgoing, value);
            }
            None => {
                resolved_in.remove(&outgoing);
            }
        }
        self.changed = true;
    }
}

/// For every construction whose `resolved` is a cache (one with inputs or
/// steps), moves `resolved` into `resolved_in` under `outgoing`, and takes
/// `incoming`'s entry as `resolved`, or no `resolved` where it has none
/// (§5.9). Reports whether it changed one.
pub(crate) fn exchange_constructions<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    outgoing: &ConfigurationId,
    incoming: &ConfigurationId,
) -> Result<bool, EditError> {
    edit(
        record,
        Exchange {
            outgoing,
            incoming,
            changed: false,
        },
        |json| {
            crate::queries::oldwire::exchange_constructions(
                json,
                outgoing.as_str(),
                incoming.as_str(),
            )
        },
    )
}

struct Uncache<'a> {
    stale: &'a mut dyn FnMut(&Reads) -> bool,
    changed: bool,
}

impl Edit for Uncache<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Uncache<'_> {
    const KEYS: bool = true;

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(measure) = as_a::<Measure>(record) {
            if measure.cached.is_some() && (self.stale)(&record_reads(measure)) {
                measure.cached = None;
                self.changed = true;
            }
            return false;
        }
        true
    }
}

/// Removes the `cached` of every measure whose reads `stale` accepts.
pub(crate) fn clear_measures<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    stale: &mut dyn FnMut(&Reads) -> bool,
) -> Result<bool, EditError> {
    let mut expected = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
    let old_changed = crate::queries::oldwire::clear_measures(&mut expected, &mut |measure| {
        let measure: Measure = cadmpeg_core::serde_erase::from_json_value(measure).unwrap();
        stale(&record_reads(&measure))
    });
    let mut visit = Uncache {
        stale,
        changed: false,
    };
    record.nodes(&mut visit);
    assert_eq!(visit.changed, old_changed, "DIFF measures changed");
    let now = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
    assert_eq!(now, expected, "DIFF measures");
    if visit.changed {
        *record = cadmpeg_core::serde_erase::from_json_value(&now).map_err(malformed)?;
    }
    Ok(visit.changed)
}

struct Unchoose<'a> {
    dirty: &'a BTreeSet<String>,
    changed: bool,
}

impl Edit for Unchoose<'_> {
    fn changed(&self) -> bool {
        self.changed
    }
}

impl Visit for Unchoose<'_> {
    const KEYS: bool = true;

    fn choice<T: Nodes, P: Nodes + Ord>(
        &mut self,
        value: &mut Option<T>,
        parameters: &mut BTreeSet<P>,
    ) {
        if value.is_some() && holds(parameters, self.dirty) {
            *value = None;
            self.changed = true;
        }
    }
}

/// Removes the value of every choice that is read from a parameter of
/// `dirty`.
pub(crate) fn clear_choices<T: Nodes + Serialize + DeserializeOwned>(
    record: &mut T,
    dirty: &BTreeSet<String>,
) -> Result<bool, EditError> {
    edit(
        record,
        Unchoose {
            dirty,
            changed: false,
        },
        |json| crate::queries::oldwire::clear_choice_values(json, dirty),
    )
}

/// One target of a model-class record (§8): the ids of the entities it
/// names, and the state it names them in, `None` for the current geometry.
#[derive(Debug)]
pub(crate) struct Target {
    pub(crate) ids: Vec<String>,
    pub(crate) state: Option<StateRef>,
}

impl Target {
    pub(crate) fn deleted(&self, lost: &BTreeSet<String>, states: &HashSet<StateRef>) -> bool {
        match &self.state {
            Some(state) => states.contains(state),
            None => !self.ids.is_empty() && self.ids.iter().all(|id| lost.contains(id)),
        }
    }
}

struct Ids<'a>(&'a mut Vec<String>);

impl Visit for Ids<'_> {
    const KEYS: bool = true;

    fn id(&mut self, id: &str) {
        self.0.push(id.to_owned());
    }
}

pub(crate) fn ids_of<T: Nodes>(value: &mut T) -> Vec<String> {
    let mut found = Vec::new();
    value.nodes(&mut Ids(&mut found));
    // The id grammar `<format>:<scope>:<kind>#<key>` (§2.2): a state-local
    // member id names no entity of the document.
    found.retain(|id| {
        id.split_once('#')
            .is_some_and(|(space, key)| !key.is_empty() && space.matches(':').count() == 2)
    });
    found
}

#[derive(Default)]
struct Targets(Vec<Target>);

impl Visit for Targets {
    const KEYS: bool = true;

    fn target<E: Nodes, S: Nodes>(&mut self, entity: &mut E, state: &mut Option<S>) -> bool {
        let state = as_a::<Option<StateRef>>(state).and_then(|state| state.clone());
        self.0.push(Target {
            ids: ids_of(entity),
            state,
        });
        false
    }

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(declared) = as_a::<DeclaredTarget>(record) {
            match declared {
                DeclaredTarget::Bodies { bodies } => self.0.push(Target {
                    ids: ids_of(bodies),
                    state: None,
                }),
                DeclaredTarget::State(state) => self.0.push(Target {
                    ids: Vec::new(),
                    state: Some(state.clone()),
                }),
                DeclaredTarget::Definition { .. }
                | DeclaredTarget::Occurrence { .. }
                | DeclaredTarget::Unresolved => return true,
            }
            return false;
        }
        if let Some(mesh) = as_a::<Tessellation>(record) {
            let mut ids: Vec<String> = mesh
                .of
                .body()
                .map(|body| body.as_str().to_owned())
                .into_iter()
                .collect();
            ids.extend(mesh.of.faces().iter().map(|face| face.as_str().to_owned()));
            self.0.push(Target {
                ids,
                state: mesh.state.clone(),
            });
            return false;
        }
        true
    }
}

fn any_json<T: Any>(record: &T) -> Option<serde_json::Value> {
    let any: &dyn Any = record;
    macro_rules! each { ($($t:ty),*) => { $(if let Some(v) = any.downcast_ref::<$t>() { return crate::hash::finite_json::to_json_value(v).ok(); })* } }
    use crate::references::InstanceTarget as I;
    each!(
        crate::appearance::AppearanceBinding,
        crate::attributes::SourceAttribute,
        crate::pmi::PmiAnnotation,
        crate::physics::MassProperties,
        crate::physics::RigidBody,
        crate::physics::Collider,
        crate::physics::Articulation,
        crate::physics::solver::SolverSettings,
        crate::drawings::Drawing,
        crate::declared_measures::DeclaredMeasure,
        I<crate::presentation::PresentationItem>,
        crate::topology::Body,
        crate::topology::Face,
        crate::topology::Edge,
        crate::products::ProductDefinition,
        crate::products::Occurrence,
        crate::appearance::Appearance,
        crate::assets::Asset,
        crate::geometry::Surface,
        crate::geometry::Curve,
        crate::physics::PhysicalMaterial,
        crate::physics::PhysicsScene
    );
    None
}

/// The targets that `record` holds.
pub(crate) fn targets<T: Nodes + Clone + Serialize>(record: &T) -> Vec<Target> {
    let mut found = Targets::default();
    record.clone().nodes(&mut found);
    let any: &dyn Any = record;
    if any.downcast_ref::<Tessellation>().is_none() {
        let json = crate::hash::finite_json::to_json_value(record).ok();
        if let Some(json) = json {
            let text = |ids: &[String], state: Option<serde_json::Value>| {
                let mut ids = ids.to_vec();
                ids.sort();
                format!("{ids:?} {state:?}")
            };
            let mut a: Vec<_> = found
                .0
                .iter()
                .map(|t| {
                    text(
                        &t.ids,
                        t.state
                            .as_ref()
                            .map(|s| crate::hash::finite_json::to_json_value(s).unwrap()),
                    )
                })
                .collect();
            let mut b: Vec<_> = crate::queries::oldwire::targets(&json)
                .iter()
                .map(|t| text(&t.ids, t.state.clone()))
                .collect();
            a.sort();
            b.sort();
            assert_eq!(a, b, "DIFF targets {json}");
        } else {
            eprintln!("UNCOMPARED targets {}", std::any::type_name::<T>());
        }
    }
    found.0
}

struct Names<'a> {
    gone: &'a BTreeSet<String>,
    lost: &'a BTreeSet<String>,
    /// Inside a value that a state holds, where a lost id names no current
    /// entity.
    elsewhere: bool,
    found: bool,
}

impl Visit for Names<'_> {
    const KEYS: bool = true;

    fn id(&mut self, id: &str) {
        self.found |= self.gone.contains(id) || (!self.elsewhere && self.lost.contains(id));
    }

    fn target<E: Nodes, S: Nodes>(&mut self, entity: &mut E, state: &mut Option<S>) -> bool {
        let outer = self.elsewhere;
        self.elsewhere |= state.is_some();
        entity.nodes(self);
        state.nodes(self);
        self.elsewhere = outer;
        false
    }

    fn node<T: Nodes>(&mut self, record: &mut T) -> bool {
        if let Some(mesh) = as_a::<Tessellation>(record) {
            let outer = self.elsewhere;
            self.elsewhere |= mesh.state.is_some();
            mesh.fields(self);
            self.elsewhere = outer;
            return false;
        }
        // A pick's target entity and witness are stated geometry, not uses.
        if let Some(pick) = as_a::<Picked>(record) {
            let Picked {
                target,
                context,
                native,
                domain,
                witness: _,
                resolved,
                resolution,
            } = pick;
            if !matches!(target, PickTarget::Entity(_)) {
                target.nodes(self);
            }
            context.nodes(self);
            native.nodes(self);
            domain.nodes(self);
            resolved.nodes(self);
            resolution.nodes(self);
            return false;
        }
        true
    }
}

/// Whether `record` names a record of `gone`, or, outside a value that a state
/// holds, an entity of `lost`.
pub(crate) fn names_deleted<T: Nodes + Clone + Serialize>(
    record: &T,
    gone: &BTreeSet<String>,
    lost: &BTreeSet<String>,
) -> bool {
    let mut visit = Names {
        gone,
        lost,
        elsewhere: false,
        found: false,
    };
    record.clone().nodes(&mut visit);
    if let Ok(json) = crate::hash::finite_json::to_json_value(record) {
        if !json.is_null() {
            assert_eq!(
                visit.found,
                crate::queries::oldwire::names_deleted(&json, gone, lost),
                "DIFF names {json} gone {gone:?} lost {lost:?}"
            );
        }
    }
    visit.found
}

fn erase<T: Any>(record: &T) -> Option<serde_json::Value> {
    js(record).or_else(|| any_json(record)).or_else(|| {
        let any: &dyn Any = record;
        if let Some(v) = any.downcast_ref::<Tessellation>() {
            return crate::hash::finite_json::to_json_value(v).ok();
        }
        if let Some(v) = any.downcast_ref::<crate::design::names::TopoName>() {
            return crate::hash::finite_json::to_json_value(v).ok();
        }
        eprintln!("UNCOMPARED names {}", std::any::type_name::<T>());
        None
    })
}

#[cfg(test)]
mod tests;
