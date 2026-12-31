// SPDX-License-Identifier: Apache-2.0
//! The design `Joint` and `RigidGroup` features of Fusion joints (CADIR
//! §6.7, Joints and Rigid groups), restated from the decoder's scope
//! joints and the native motion record of each joint's scope.
//!
//! A joint's kind is its motion record's freedom code (§6.7, the Fusion
//! row), its connectors are the joint's solved frames, and the limits and
//! rest are the motion record's lanes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, PostStep,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Coupling, Joint, JointConnector, JointKind, JointMotion,
    JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, OccurrencePath, OrderedSelection, PathStep, PickContext,
    PickTarget, Picked, Picks, Selection, StepRef,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::products::{JointId, Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

use crate::design::assembly::{
    conflicting_rotation_lane, conflicting_rotation_limits, RigidAsBuilt,
};
use crate::loss::F3dLossCode;
use crate::tree::operand_keys::{KeyedChildren, KeyedOccurrences, Named, OperandKeys};
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyLimitKind, DesignJointFrameSense, DesignQualifiedAssemblyOperand,
};
use cadmpeg_f3d_native::records::feature::joint_motion::{
    DesignJointLimitLanes, DesignJointMotion, FreeAxis,
};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::feature::scope_joint::{
    first_by_scope, Connector, JointForm, Operand, OperandContainer, ScopeJoint, ScopeLimits,
    ScopeMotion,
};
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;

mod geometric_relationship;

pub(in crate::design_v11) use geometric_relationship::GeometricInputs;

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;
const UNRESOLVED_MEMBER_OPTION: &str = "f3d:unresolved_member.";

#[derive(Clone, Copy, Default)]
pub(super) struct Source<'a> {
    pub(super) as_built: bool,
    pub(super) group: bool,
    pub(super) rigid: Option<RigidAsBuilt>,
    pub(super) owner: Option<&'a ProductDefinitionId>,
    pub(super) additional_members: &'a [DesignQualifiedAssemblyOperand],
    pub(super) motion: Option<&'a DesignJointMotion>,
    pub(super) ambiguous: bool,
}

impl Source<'_> {
    fn locked_and_unlit(&self) -> (bool, bool) {
        self.motion
            .and_then(|motion| motion.activation)
            .map_or((false, false), |state| {
                (
                    state.locked.is_some_and(|lock| lock.value),
                    !state.light_bulb.value,
                )
            })
    }
}

fn insert_state(source: &Source<'_>, native_options: &mut NativeOptions) {
    let (locked, unlit) = source.locked_and_unlit();
    if locked {
        insert_bool(native_options, "joint_locked", true);
    }
    if unlit {
        insert_bool(native_options, "joint_light_bulb", false);
    }
}

pub(super) struct Places<'a> {
    pub(super) occurrences: &'a [Occurrence],
    pub(super) parents: BTreeMap<OccurrenceId, OccurrenceId>,
    placements: cadmpeg_ir::products::Placements<'a>,
    by_parent: KeyedOccurrences<'a>,
    by_definition: KeyedChildren<&'a ProductDefinitionId, usize>,
    settled: KeyedChildren<&'a ProductDefinitionId, usize>,
}

pub(super) struct NamedPlace<'a> {
    pub(super) path: OccurrencePath,
    pub(super) definition: &'a ProductDefinitionId,
    pub(super) placement: Option<Transform>,
}

impl<'a> NamedPlace<'a> {
    fn at(owner: &'a ProductDefinitionId) -> Self {
        Self {
            path: OccurrencePath(Vec::new()),
            definition: owner,
            placement: Some(Transform::identity()),
        }
    }

    fn enter(&mut self, child: &'a Occurrence) {
        self.path
            .0
            .push(PathStep::new(StepRef::Occurrence(child.id.clone())));
        self.definition = &child.prototype;
        self.placement = self.placement.and_then(|held| match child.transform {
            Some(transform) => held.compose(transform).ok(),
            None => Some(held),
        });
    }
}

impl<'a> Places<'a> {
    pub(super) fn new(
        definitions: &'a [ProductDefinition],
        occurrences: &'a [Occurrence],
        keys: &OperandKeys<'_>,
    ) -> Self {
        let parents = crate::tree::parent_ids(definitions, occurrences);
        let placements = cadmpeg_ir::products::Placements::new(definitions, occurrences);
        let owned = || {
            occurrences
                .iter()
                .enumerate()
                .filter_map(|(at, child)| Some((&placements.owner(&child.id)?.id, at, child)))
        };
        let (by_definition, settled) = (keys.index(owned()), keys.settled_index(owned()));
        Self {
            occurrences,
            by_parent: keys.children(occurrences, &parents),
            by_definition,
            settled,
            parents,
            placements,
        }
    }

    pub(super) fn owner(&self, occurrence: &OccurrenceId) -> Option<&'a ProductDefinitionId> {
        self.placements.owner(occurrence).map(|def| &def.id)
    }

    pub(super) fn pick_context(
        &self,
        owner: &ProductDefinitionId,
        context_owner: Option<&ProductDefinitionId>,
        path: Option<OccurrencePath>,
    ) -> Option<PickContext> {
        if let Some(component) = context_owner {
            Some(PickContext::InContext {
                assembly: DefinitionRef::new(owner.clone()),
                own: self.placement(component, owner).ok().flatten(),
                target: path,
            })
        } else {
            path.map(PickContext::Occurrence)
        }
    }

    pub(super) fn path(
        &self,
        occurrence: &OccurrenceId,
        owner: &ProductDefinitionId,
    ) -> Option<OccurrencePath> {
        let mut chain = vec![occurrence.clone()];
        let mut at = occurrence;
        while self.owner(at) != Some(owner) {
            if chain.len() > self.occurrences.len() {
                return None;
            }
            at = self.parents.get(at)?;
            chain.push(at.clone());
        }
        Some(chain.into_iter().rev().collect())
    }

    /// Each path from `owner` to `occurrence`, through every placement of the
    /// definitions between them. `None` where there are more than `limit`.
    pub(super) fn every_path(
        &self,
        occurrence: &'a OccurrenceId,
        owner: &ProductDefinitionId,
        limit: usize,
    ) -> Option<Vec<OccurrencePath>> {
        let mut paths = Vec::new();
        let mut open = vec![vec![occurrence]];
        while let Some(chain) = open.pop() {
            let holder = self.owner(chain.last()?)?;
            if holder == owner {
                paths.push(chain.into_iter().rev().cloned().collect::<OccurrencePath>());
            } else {
                for placement in self
                    .occurrences
                    .iter()
                    .filter(|placement| placement.prototype == *holder)
                {
                    if !chain.contains(&&placement.id) {
                        let mut longer = chain.clone();
                        longer.push(&placement.id);
                        open.push(longer);
                    }
                }
            }
            if paths.len().checked_add(open.len())? > limit {
                return None;
            }
        }
        paths.sort();
        Some(paths)
    }

    pub(super) fn named_checked(
        &self,
        keys: &[DesignOccurrenceKey],
        owner: &'a ProductDefinitionId,
    ) -> Result<Option<NamedPlace<'a>>, &'a str> {
        let mut named = NamedPlace::at(owner);
        for key in keys {
            match self.by_definition.step(&named.definition, key.as_str()) {
                Some(Named::Child(child)) => named.enter(&self.occurrences[child]),
                Some(Named::Shared) => return Err("ambiguous occurrence key"),
                None => return Ok(None),
            }
        }
        Ok(Some(named))
    }

    pub(super) fn named(
        &self,
        keys: &[DesignOccurrenceKey],
        owner: &'a ProductDefinitionId,
    ) -> Option<NamedPlace<'a>> {
        self.named_checked(keys, owner).ok().flatten()
    }

    pub(super) fn named_since(
        &self,
        keys: &[DesignOccurrenceKey],
        owner: &'a ProductDefinitionId,
    ) -> Option<NamedPlace<'a>> {
        match self.named_checked(keys, owner) {
            Ok(Some(named)) => return Some(named),
            Err(_) => return None,
            Ok(None) => {}
        }
        let key = keys.last()?.as_str();
        let named = self.settled.anywhere(key);
        let Some(Named::Child(last)) = named.or_else(|| self.by_definition.anywhere(key)) else {
            return None;
        };
        self.reached(&self.occurrences[last].id, owner)
    }

    fn reached<'o>(
        &self,
        occurrence: &OccurrenceId,
        owner: &'o ProductDefinitionId,
    ) -> Option<NamedPlace<'o>>
    where
        'a: 'o,
    {
        let mut named = NamedPlace::at(owner);
        for step in self.path(occurrence, owner)?.0 {
            let StepRef::Occurrence(id) = &step.occurrence else {
                return None;
            };
            named.enter(self.occurrences.iter().find(|held| held.id == *id)?);
        }
        Some(named)
    }

    /// The placement in `owner` of the component that contains `occurrence`.
    pub(super) fn holder_placement(
        &self,
        occurrence: &OccurrenceId,
        owner: &'a ProductDefinitionId,
    ) -> Option<Transform> {
        if self.owner(occurrence) == Some(owner) {
            return Some(Transform::identity());
        }
        self.reached(self.parents.get(occurrence)?, owner)?
            .placement
    }

    pub(super) fn present_placements(
        &self,
        keys: &[DesignOccurrenceKey],
        stated: Option<&ProductDefinitionId>,
        owner: &'a ProductDefinitionId,
    ) -> Option<Vec<Transform>> {
        let named = self.named_since(keys, owner);
        let stated = stated.filter(|stated| {
            named
                .as_ref()
                .is_none_or(|named| named.definition != *stated)
        });
        let mut placements = Vec::new();
        if let Some(named) = &named {
            placements.push(named.placement?);
        }
        if let Some(stated) = stated {
            if stated == owner {
                placements.push(Transform::identity());
            } else {
                for occurrence in self
                    .occurrences
                    .iter()
                    .filter(|occurrence| &occurrence.prototype == stated)
                {
                    placements.push(self.reached(&occurrence.id, owner)?.placement?);
                }
            }
        }
        (!placements.is_empty()).then_some(placements)
    }

    pub(super) fn placement(
        &self,
        home: &ProductDefinitionId,
        owner: &ProductDefinitionId,
    ) -> Result<Option<OccurrencePath>, ()> {
        if home == owner {
            return Ok(None);
        }
        let mut paths = self
            .placements
            .of(home)
            .iter()
            .filter_map(|occurrence| self.path(&occurrence.id, owner));
        match (paths.next(), paths.next()) {
            (Some(path), None) => Ok(Some(path)),
            _ => Err(()),
        }
    }

    /// The one place of `home` below `owner`. An occurrence that is out of the
    /// product counts only where `home` has no other one below `owner`.
    fn present_place(
        &self,
        home: &ProductDefinitionId,
        owner: &ProductDefinitionId,
    ) -> Option<OccurrencePath> {
        let mut paths = self
            .placements
            .of(home)
            .iter()
            .filter(|occurrence| occurrence.suppressed != Some(true))
            .filter_map(|occurrence| self.path(&occurrence.id, owner));
        match (paths.next(), paths.next()) {
            (Some(path), None) => Some(path),
            (None, _) => self.placement(home, owner).ok()?,
            _ => None,
        }
    }

    /// The transform from the frame of `home` to the frame of `own`, where each
    /// of them has one place: `home` below `own`, or both below `assembly`.
    pub(super) fn between(
        &self,
        home: &ProductDefinitionId,
        own: &ProductDefinitionId,
        assembly: &ProductDefinitionId,
    ) -> Option<Transform> {
        let place = |held, owner| {
            if held == owner {
                return Some(Transform::identity());
            }
            let path = self.present_place(held, owner)?;
            let StepRef::Occurrence(last) = &path.0.last()?.occurrence else {
                return None;
            };
            self.reached(last, owner)?.placement
        };
        place(home, own).or_else(|| {
            place(own, assembly)?
                .try_inverse_affine()
                .ok()?
                .compose(place(home, assembly)?)
                .ok()
        })
    }

    fn reach(&self, operand: &Operand) -> Option<(OccurrenceId, Vec<String>)> {
        let OperandContainer::Occurrence {
            occurrence,
            occurrence_path,
        } = &operand.container
        else {
            return None;
        };
        let keys = occurrence_path.iter().chain(&operand.subelements);
        let descent = self.by_parent.descend(occurrence, keys.clone());
        let rest = keys.skip(descent.consumed).cloned().collect();
        Some((descent.occurrence.clone(), rest))
    }

    pub(super) fn below_in<'k>(
        &self,
        index: &KeyedChildren<&'a ProductDefinitionId, usize>,
        start: &'a Occurrence,
        keys: &'k [impl AsRef<str>],
    ) -> (Vec<&'a Occurrence>, Option<&'k str>) {
        let mut at = start;
        let mut below = Vec::new();
        let mut ambiguous = None;
        for key in keys {
            match index.step(&&at.prototype, key.as_ref()) {
                Some(Named::Child(child)) => {
                    at = &self.occurrences[child];
                    below.push(at);
                }
                Some(Named::Shared) => {
                    ambiguous = Some(key.as_ref());
                    break;
                }
                None => break,
            }
        }
        (below, ambiguous)
    }

    fn member_path(
        &self,
        connector: &Connector,
        home: &ProductDefinitionId,
        owner: &ProductDefinitionId,
    ) -> Option<OccurrencePath> {
        if connector.names_origin() {
            let (Ok(path) | Err(path)) = self.origin_path(connector, home, owner);
            return Some(path);
        }
        self.walk(
            &connector.operand.container,
            &connector.operand.subelements,
            owner,
        )
    }

    fn origin_path(
        &self,
        connector: &Connector,
        home: &ProductDefinitionId,
        owner: &ProductDefinitionId,
    ) -> Result<OccurrencePath, OccurrencePath> {
        let empty = || OccurrencePath(Vec::new());
        if home == owner {
            return Ok(empty());
        }
        let document = connector.member_root.as_ref().unwrap_or(owner);
        let mut path = if document == owner {
            empty()
        } else {
            self.walk(&connector.operand.container, &[], owner)
                .ok_or_else(empty)?
        };
        if home == document {
            return Ok(path);
        }
        let placed = connector
            .origin
            .as_ref()
            .and_then(|origin| self.walk(origin, &[], document))
            .or_else(|| self.placement(home, document).ok().flatten());
        match placed {
            Some(below) => {
                path.0.extend(below.0);
                Ok(path)
            }
            None => Err(path),
        }
    }

    fn walk(
        &self,
        container: &OperandContainer,
        subelements: &[String],
        owner: &ProductDefinitionId,
    ) -> Option<OccurrencePath> {
        let OperandContainer::Occurrence {
            occurrence: start,
            occurrence_path,
        } = container
        else {
            return None;
        };
        let keys = occurrence_path
            .iter()
            .chain(subelements)
            .collect::<Vec<_>>();
        let start_at = self
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == *start)?;
        let (named, ambiguous) = self.below_in(&self.by_definition, start_at, &keys);
        if ambiguous.is_some() || named.len() != keys.len() {
            return None;
        }
        let mut chain = vec![start_at];
        chain.extend(named);
        let listed = chain
            .iter()
            .rposition(|occurrence| self.owner(&occurrence.id) == Some(owner));
        let mut path = match listed {
            Some(_) => OccurrencePath(Vec::new()),
            None => self.path(start, owner)?,
        };
        let walked = listed.unwrap_or(1);
        path.0.extend(
            chain[walked..]
                .iter()
                .map(|occurrence| PathStep::new(StepRef::Occurrence(occurrence.id.clone()))),
        );
        Some(path)
    }
}

pub(super) struct Inputs<'a> {
    bound: BTreeMap<&'a str, &'a ScopeJoint>,
    joints: HashMap<&'a JointId, &'a ScopeJoint>,
    scopes: HashMap<&'a str, Scope<'a>>,
    pub(super) places: Places<'a>,
    geometric: GeometricInputs<'a>,
}

struct Scope<'a> {
    source: Source<'a>,
    joints: Vec<&'a ScopeJoint>,
}

impl<'a> Inputs<'a> {
    pub(super) fn new(
        joints: &'a [ScopeJoint],
        mut sources: HashMap<&'a str, Source<'a>>,
        places: Places<'a>,
    ) -> Self {
        let mut bound = first_by_scope(joints);
        bound.retain(|_, joint| !joint.refused);
        let mut scopes = HashMap::<&str, Scope<'_>>::new();
        for joint in joints {
            scopes
                .entry(joint.scope.as_str())
                .or_insert_with(|| Scope {
                    source: sources.remove(joint.scope.as_str()).unwrap_or_default(),
                    joints: Vec::new(),
                })
                .joints
                .push(joint);
        }
        Self {
            bound,
            joints: joints.iter().map(|joint| (&joint.id, joint)).collect(),
            scopes,
            places,
            geometric: GeometricInputs::default(),
        }
    }

    pub(super) fn with_geometric_relationships(mut self, geometric: GeometricInputs<'a>) -> Self {
        self.geometric = geometric;
        self
    }

    fn bound(&self, feature: &Feature) -> Option<&'a ScopeJoint> {
        self.bound
            .get(feature.native_ref.as_ref()?.as_str())
            .copied()
    }

    fn scope(&self, joint: &ScopeJoint) -> Option<&Scope<'a>> {
        self.scopes.get(joint.scope.as_str())
    }

    fn opposed(&self, joint: &Joint) -> Option<bool> {
        joint.opposed(|id| {
            let mut occurrences = self.places.occurrences.iter();
            occurrences.find(|held| held.id == *id)?.transform
        })
    }

    fn source(&self, joint: &ScopeJoint) -> Source<'a> {
        self.scope(joint)
            .map(|scope| scope.source)
            .unwrap_or_default()
    }
}

pub(super) fn project(
    features: &mut [Feature],
    owner: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) {
    let definitions = features
        .iter()
        .map(|feature| {
            (
                feature.id.as_str().to_owned(),
                feature.component.clone().unwrap_or_else(|| owner.clone()),
            )
        })
        .collect::<HashMap<_, _>>();
    let coupled = features
        .iter()
        .filter_map(|feature| Some((&inputs.bound(feature)?.id, feature.id.clone())))
        .collect::<HashMap<_, _>>();
    let mut unprojected = Vec::new();
    let mut assumed = Vec::new();
    let mut unframed = Vec::new();
    let mut rigid_joints = Vec::new();
    let mut rigid_pairs = Vec::new();
    let mut rigid_groups = Vec::new();
    let mut native_ranges = Vec::new();
    let mut unread_ranges = Vec::new();
    let mut dependent_ranges = Vec::new();
    let mut unsigned_ranges = Vec::new();
    let mut opposed_ranges = Vec::new();
    let mut omitted = Vec::new();
    let mut unplaced_owners = Vec::new();
    let mut unplaced_origins = Vec::new();
    let mut unresolved_members = Vec::new();
    let mut assumed_ranges = Vec::new();
    let mut assumed_senses = Vec::new();
    let mut driven = Vec::new();
    let mut native_states = Vec::new();
    let mut assumed_bulbs = Vec::new();
    for feature in features.iter_mut() {
        let link = is_motion_link(&feature.definition.operation);
        if !link
            && !matches!(
                feature.definition.operation,
                FeatureOperation::Unresolved {
                    family: OperationFamily::Joint,
                    ..
                }
            )
        {
            continue;
        }
        let Some(joint) = inputs.bound(feature) else {
            if link {
                continue;
            }
            if let Some(scope) = inputs.geometric.scope(feature) {
                match geometric_relationship::project_feature(
                    feature,
                    scope,
                    owner,
                    &inputs.places,
                    &inputs.geometric,
                    losses,
                ) {
                    Ok(operation) => feature.definition.operation = operation,
                    Err(reason) => unprojected.push(format!("{} ({reason})", feature.id)),
                }
            } else if feature.native_ref.is_some() {
                unprojected.push(format!("{} (no joint record binds its scope)", feature.id));
            }
            continue;
        };
        let component = feature.component.clone();
        let source = inputs.source(joint);
        let stated = source.owner.or(component.as_ref());
        let site = |at, context_owner| Site {
            owner: at,
            context_owner,
            stated,
            home: stated.unwrap_or(owner),
            definitions: &definitions,
            coupled: &coupled,
            inputs,
        };
        let (site, cleared) = match &component {
            Some(component)
                if component != owner
                    && !site(component, None).roots(joint)
                    && (source.group || site(owner, None).roots(joint)) =>
            {
                if source.group {
                    (site(owner, None), true)
                } else {
                    (site(owner, Some(component)), false)
                }
            }
            Some(component) => (site(component, None), false),
            None => (site(owner, None), false),
        };
        let operation = match site.operation(joint) {
            Ok(operation) => operation,
            Err(reason) => {
                unprojected.push(format!("{} ({reason})", feature.id));
                continue;
            }
        };
        if site
            .context_owner
            .is_some_and(|component| inputs.places.placement(component, owner).is_err())
        {
            unplaced_owners.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if source.group && site.assumes_an_origin(joint) {
            unplaced_origins.push(feature.id.to_string());
        }
        if let FeatureOperation::RigidGroup(group) = &operation {
            let members = group
                .native_options
                .keys()
                .filter(|name| name.as_str().starts_with(UNRESOLVED_MEMBER_OPTION))
                .count();
            if members > 0 {
                unresolved_members.push(format!("{} ({members} members)", feature.id));
            }
        }
        if cleared {
            omitted.push(feature.id.to_string());
            feature.component = None;
        }
        if matches!(&operation, FeatureOperation::Joint(design) if !design.connectors.iter().all(framed))
        {
            unframed.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if matches!((&joint.form, &operation),
            (JointForm::Motion(stated), FeatureOperation::Joint(design))
                if offset(stated, true) != offset(stated, false)
                    && inputs.opposed(design).is_none())
        {
            assumed_senses.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if let (JointForm::Motion(stated), FeatureOperation::Joint(design)) =
            (&joint.form, &operation)
        {
            if has_a_dependent_range(stated, design) {
                dependent_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
            }
            if has_a_range_by_sense(stated, design) && inputs.opposed(design).is_none() {
                unsigned_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
            }
            if has_a_range_beside_z_turns(stated, design) && inputs.opposed(design) == Some(true) {
                opposed_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
            }
        }
        let rigid = matches!(
            &operation,
            FeatureOperation::Joint(design) if matches!(
                design.kind,
                JointKind::Motion { motion: JointMotion::Rigid, .. }
            )
        );
        let lanes = source
            .motion
            .map_or(&[][..], |motion| motion.lanes.as_slice());
        let ball = matches!(
            &operation,
            FeatureOperation::Joint(design) if matches!(
                design.kind,
                JointKind::Motion { motion: JointMotion::Ball, .. }
            )
        );
        if ball && lanes.iter().flatten().any(DesignJointLimitLanes::is_set) {
            native_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        let opposed = matches!(
            &operation,
            FeatureOperation::Joint(design) if inputs.opposed(design) == Some(true)
        );
        let (unread, assumed_range) =
            native_limits(source.motion, &joint.form, &operation, opposed);
        if unread
            || source
                .motion
                .is_some_and(|motion| leaves_a_range_unread(motion, &operation))
        {
            unread_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if assumed_range || source.motion.is_some_and(has_two_maxima) {
            assumed_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if source.motion.is_some_and(is_driven) {
            driven.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        let (locked, unlit) = source.locked_and_unlit();
        if locked || unlit {
            native_states.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if unlit && matches!(&operation, FeatureOperation::RigidGroup(_)) {
            assumed_bulbs.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if rigid && source.ambiguous {
            assumed.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        match source.rigid {
            Some(RigidAsBuilt::JointAssumed) => rigid_joints.push(feature.id.to_string()),
            Some(RigidAsBuilt::PairAssumed) => rigid_pairs.push(feature.id.to_string()),
            Some(RigidAsBuilt::GroupAgainstCode) => rigid_groups.push(feature.id.to_string()),
            Some(RigidAsBuilt::Joint | RigidAsBuilt::Group) | None => {}
        }
        feature.definition.operation = operation;
    }
    if !unprojected.is_empty() {
        losses.push(F3dLossCode::AssemblyDesignJointUnprojected.note(format!(
            "{} Fusion joint feature(s) keep an unresolved operation: {}",
            unprojected.len(),
            unprojected.join(", ")
        )));
    }
    if !unplaced_owners.is_empty() {
        losses.push(F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
            "{} Fusion joint feature(s) pick through an assembly that does not place their own component exactly once; the picks do not state that place: {}",
            unplaced_owners.len(),
            unplaced_owners.join(", ")
        )));
    }
    if !unframed.is_empty() {
        losses.push(F3dLossCode::AssemblyDesignJointUnprojected.note(format!(
            "{} Fusion joint feature(s) have a connector without a frame value: {}",
            unframed.len(),
            unframed.join(", ")
        )));
    }
    if !rigid_joints.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidJointAssumed.note(format!(
            "{} Fusion feature(s) of two members are stated as rigid as-built joints: the kind code 0 of their version-3 joint record is read as in a version-4 record: {}",
            rigid_joints.len(),
            rigid_joints.join(", ")
        )));
    }
    if !rigid_pairs.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidGroupAssumed.note(format!(
            "{} Fusion feature(s) of two members are stated as rigid groups: their joint record holds no known kind code that tells a rigid group from a rigid as-built joint: {}",
            rigid_pairs.len(),
            rigid_pairs.join(", ")
        )));
    }
    if !rigid_groups.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidGroupAssumed.note(format!(
            "{} Fusion feature(s) of more than two members are stated as rigid groups: the kind code of their joint record is not the code of a rigid group and stays native: {}",
            rigid_groups.len(),
            rigid_groups.join(", ")
        )));
    }
    if !omitted.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidGroupComponentOmitted.note(format!(
            "{} Fusion rigid group(s) leave out the component that owns them, because it has no path to each of their members: {}",
            omitted.len(),
            omitted.join(", ")
        )));
    }
    if !unplaced_origins.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidGroupOriginUnplaced.note(format!(
            "{} Fusion rigid group(s) connect the origin of a component that no known occurrence places; the origin of the definition that holds the group is assumed: {}",
            unplaced_origins.len(),
            unplaced_origins.join(", ")
        )));
    }
    if !unresolved_members.is_empty() {
        losses.push(F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
            "{} Fusion rigid group(s) have members that resolve to no occurrence, which they keep as native options: {}",
            unresolved_members.len(),
            unresolved_members.join(", ")
        )));
    }
    if !native_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointAngularLimitsNative.note(format!(
            "{} Fusion ball joint feature(s) keep the ranges and the rests of their rotations as native options, because the joint record does not state the pitch and yaw directions: {}",
            native_ranges.len(),
            native_ranges.join(", ")
        )));
    }
    if !unread_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsUnread.note(format!(
            "{} Fusion joint feature(s) have a range that is not stated, because the lane of its freedom in the joint record is absent, holds a refused flag or value, sets one of its two limit flags, or has a minimum above its maximum, or because the range of the scope fits no freedom: {}",
            unread_ranges.len(),
            unread_ranges.join(", ")
        )));
    }
    if !assumed_senses.is_empty() {
        losses.push(F3dLossCode::AssemblyJointOffsetAssumed.note(format!(
            "{} Fusion joint feature(s) state their offset for aligned frames, because neither their scope nor the placed frames state the sense: {}",
            assumed_senses.len(),
            assumed_senses.join(", ")
        )));
    }
    if !assumed_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsAssumed.note(format!(
            "{} Fusion joint feature(s) state one of two stored ranges that differ: the range of the joint record, where a motion record stores another maximum or the scope stores another range, or the range of the scope, where the joint record gives none: {}",
            assumed_ranges.len(),
            assumed_ranges.join(", ")
        )));
    }
    if !dependent_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsAssumed.note(format!(
            "{} Fusion joint feature(s) state a range or a rest as stored, because its coordinate in the frame of the first connector depends on the angle offset or on another freedom: {}",
            dependent_ranges.len(),
            dependent_ranges.join(", ")
        )));
    }
    if !unsigned_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsAssumed.note(format!(
            "{} Fusion joint feature(s) state a range or a rest for aligned frames, because neither their scope nor the placed frames state the sense: {}",
            unsigned_ranges.len(),
            unsigned_ranges.join(", ")
        )));
    }
    if !opposed_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsAssumed.note(format!(
            "{} Fusion joint feature(s) with opposed frames state a range or a rest of a translation, or of a rotation about x or y, in the sense that the mate equation gives for aligned frames (DR-4684): {}",
            opposed_ranges.len(),
            opposed_ranges.join(", ")
        )));
    }
    if !driven.is_empty() {
        losses.push(F3dLossCode::AssemblyJointDriveNative.note(format!(
            "{} Fusion joint feature(s) have a freedom that an expression drives to a value; the value of the joint's own motion record is a native option, and the expression stays in that record: {}",
            driven.len(),
            driven.join(", ")
        )));
    }
    if !native_states.is_empty() {
        losses.push(F3dLossCode::AssemblyJointStateNative.note(format!(
            "{} Fusion joint feature(s) are locked or have their light bulb off; both states are native options: {}",
            native_states.len(),
            native_states.join(", ")
        )));
    }
    if !assumed_bulbs.is_empty() {
        losses.push(F3dLossCode::AssemblyRigidGroupLightBulbAssumed.note(format!(
            "{} Fusion rigid group feature(s) store the light-bulb byte 0 in their motion record; it is assumed to be the light bulb of the group, as in the motion record of a joint: {}",
            assumed_bulbs.len(),
            assumed_bulbs.join(", ")
        )));
    }
    if !assumed.is_empty() {
        losses.push(F3dLossCode::AssemblyJointMotionAssumedRigid.note(format!(
            "{} Fusion joint feature(s) are stated rigid: two or more motion records bind to their scope: {}",
            assumed.len(),
            assumed.join(", ")
        )));
    }
}

pub(super) fn motion_suppression(
    stored: &mut [crate::design::features::Feature<'_>],
    motions: &[cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion],
    losses: &mut Vec<LossNote>,
) {
    for feature in stored {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&feature.scope.id) else {
            continue;
        };
        let Some(activation) = crate::design::assembly::assemble_joint_activation(
            feature.scope,
            crate::design::assembly::scope_joint_motion(feature.scope, stream, motions),
        ) else {
            continue;
        };
        let motion = activation.suppressed.value;
        match feature
            .scope
            .stated_suppression()
            .or(feature.scope.configured_suppression)
        {
            Some(stated) => {
                if motion && !stated {
                    losses.push(F3dLossCode::AssemblyJointSuppressionConflict.note(format!(
                        "scope {} states suppression {stated} and its motion record {motion} at byte {}; the stated suppression is kept.",
                        feature.scope.id, activation.suppressed.offset
                    )));
                }
                feature.suppressed = stated;
            }
            None => feature.suppressed = motion,
        }
    }
}

fn is_motion_link(operation: &FeatureOperation) -> bool {
    matches!(
        operation,
        FeatureOperation::Native { kind, .. }
            if kind.as_str().strip_prefix("f3d:") == Some(DesignFeatureKind::MotionLink.as_str())
    )
}

pub(super) fn unbound<'a>(
    joints: &[ScopeJoint],
    design: impl IntoIterator<Item = &'a Feature>,
) -> Option<LossNote> {
    let joined = design
        .into_iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Joint(_)
                    | FeatureOperation::RigidGroup(_)
                    | FeatureOperation::Unresolved {
                        family: OperationFamily::Joint,
                        ..
                    }
            )
        })
        .filter_map(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .collect::<BTreeSet<_>>();
    let unbound = joints
        .iter()
        .filter(|joint| !joined.contains(joint.scope.as_str()))
        .map(|joint| joint.id.as_str())
        .collect::<Vec<_>>();
    (!unbound.is_empty()).then(|| {
        F3dLossCode::AssemblyDesignJointUnprojected.note(format!(
            "{} Fusion joint(s) have no joint feature: {}",
            unbound.len(),
            unbound.join(", ")
        ))
    })
}

fn framed(connector: &JointConnector) -> bool {
    match connector {
        JointConnector::Frame(construction) => {
            construction.resolved.is_some() || !construction.after.is_empty()
        }
        _ => false,
    }
}

struct Site<'s, 'a> {
    owner: &'s ProductDefinitionId,
    context_owner: Option<&'s ProductDefinitionId>,
    stated: Option<&'s ProductDefinitionId>,
    home: &'s ProductDefinitionId,
    definitions: &'s HashMap<String, ProductDefinitionId>,
    coupled: &'s HashMap<&'a JointId, FeatureId>,
    inputs: &'s Inputs<'a>,
}

impl<'a> Site<'_, 'a> {
    fn placed<'j>(&self, joint: &'j ScopeJoint) -> Vec<(&'j ScopeJoint, &'j Connector)>
    where
        'a: 'j,
    {
        let mut connectors = joint
            .connectors
            .iter()
            .map(|connector| (joint, connector))
            .collect::<Vec<_>>();
        if let Some(scope) = self.inputs.scope(joint).filter(|scope| scope.source.group) {
            for member in scope.joints.iter().filter(|member| member.id != joint.id) {
                connectors.push((member, &member.connectors[1]));
            }
        }
        connectors
    }

    fn context(&self, occurrence: &OccurrenceId, below: &[String]) -> Option<PickContext> {
        let mut path = self.inputs.places.path(occurrence, self.owner)?;
        for key in below {
            path.0
                .push(PathStep::new(StepRef::Native(native_name([key.as_str()])?)));
        }
        self.through(Some(path))
    }

    fn through(&self, path: Option<OccurrencePath>) -> Option<PickContext> {
        self.inputs
            .places
            .pick_context(self.owner, self.context_owner, path)
    }

    fn root<'r>(&'r self, member: Option<&'r ProductDefinitionId>) -> &'r ProductDefinitionId {
        self.stated.or(member).unwrap_or(self.home)
    }

    /// The datum feature that `connector` names, and the component of that
    /// feature. A joint origin without a feature leaves a root path on its
    /// component.
    fn datum(
        &self,
        connector: &Connector,
        root: &ProductDefinitionId,
    ) -> Option<(&str, &ProductDefinitionId)> {
        let origin = self.joint_origin(connector, root);
        if origin.is_some() || !connector.operand.subelements.is_empty() {
            return origin;
        }
        self.definition(&connector.operand.object, root)
    }

    fn on_root(&self, connector: &Connector, member_root: Option<&ProductDefinitionId>) -> bool {
        member_root.is_some()
            || connector.operand.container == OperandContainer::Root
            || self
                .joint_origin(connector, self.root(member_root))
                .is_some()
    }

    fn joint_origin(
        &self,
        connector: &Connector,
        root: &ProductDefinitionId,
    ) -> Option<(&str, &ProductDefinitionId)> {
        self.definition(connector.joint_origin.as_deref()?, root)
    }

    fn definition(
        &self,
        object: &str,
        root: &ProductDefinitionId,
    ) -> Option<(&str, &ProductDefinitionId)> {
        let qualified = cadmpeg_f3d_native::ids::member_definition_key(root.as_str())
            .filter(|_| cadmpeg_f3d_native::ids::member_key(object).is_none())
            .and_then(|key| cadmpeg_f3d_native::ids::qualify(object, key));
        self.definitions
            .get_key_value(qualified.as_deref().unwrap_or(object))
            .map(|(object, definition)| (object.as_str(), definition))
    }

    fn roots(&self, joint: &ScopeJoint) -> bool {
        let group = self.inputs.source(joint).group;
        self.placed(joint).into_iter().all(|(_, connector)| {
            let operand = &connector.operand;
            let member_root = connector
                .member_root
                .as_ref()
                .filter(|_| !group || connector.names_origin());
            match &operand.container {
                _ if self.on_root(connector, member_root) => {
                    let root = self.root(member_root);
                    let home = self
                        .datum(connector, member_root.unwrap_or(root))
                        .map_or(root, |(_, home)| home);
                    group
                        || home == self.home
                        || self.inputs.places.placement(home, self.owner).is_ok()
                }
                OperandContainer::Occurrence { .. } => self
                    .inputs
                    .places
                    .reach(operand)
                    .is_none_or(|(occurrence, _)| {
                        self.inputs.places.path(&occurrence, self.owner).is_some()
                    }),
                OperandContainer::Root | OperandContainer::External { .. } => true,
            }
        })
    }

    fn assumes_an_origin(&self, joint: &ScopeJoint) -> bool {
        self.placed(joint).into_iter().any(|(_, connector)| {
            let home = self.root(connector.member_root.as_ref());
            connector.names_origin()
                && self
                    .inputs
                    .places
                    .origin_path(connector, home, self.owner)
                    .is_err()
        })
    }

    fn operation(&self, joint: &ScopeJoint) -> Result<FeatureOperation, Cow<'static, str>> {
        let source = self.inputs.source(joint);
        if source.group {
            return self
                .rigid_group(joint)
                .map(|group| FeatureOperation::RigidGroup(Box::new(group)))
                .map_err(Cow::Borrowed);
        }
        let (kind, mut native_options, source_settings) = match &joint.form {
            JointForm::Gears { ratio, joints } => (
                JointKind::Coupling {
                    coupling: Coupling::Gear {
                        ratio: Some(Dimension::Literal(*ratio)),
                        radii: [None, None],
                    },
                    joints: Some(self.coupled(joints)?),
                },
                NativeOptions::new(),
                NativeOptions::new(),
            ),
            JointForm::RackPinion { ratio, joints } => (
                JointKind::Coupling {
                    coupling: Coupling::RackPinion {
                        ratio: Some(Dimension::Literal(*ratio)),
                        pitch_radius: None,
                    },
                    joints: Some(self.coupled(joints)?),
                },
                NativeOptions::new(),
                NativeOptions::new(),
            ),
            JointForm::Motion(stated) => {
                let mut native_options = NativeOptions::new();
                let mut source_settings = NativeOptions::new();
                let limits = limits(
                    stated,
                    source.motion,
                    &mut native_options,
                    &mut source_settings,
                );
                if let Some(motion) = source.motion {
                    insert_driven_values(motion, &mut native_options);
                }
                (
                    JointKind::Motion {
                        motion: stated.kind.clone(),
                        axes: None,
                        offset: offset(stated, false),
                        limits,
                        drives: Vec::new(),
                    },
                    native_options,
                    source_settings,
                )
            }
        };
        if source.as_built {
            insert_text(&mut native_options, "joint_mode", "As-built".to_owned());
        }
        insert_state(&source, &mut native_options);
        let connector = |index: usize| {
            self.connector(&joint.connectors[index])
                .ok_or("its connector names no pick")
        };
        let mut design = Joint {
            alignment: joint.sense.map(|sense| match sense {
                DesignJointFrameSense::Aligned => Alignment::Aligned,
                DesignJointFrameSense::Opposed => Alignment::Opposed,
            }),
            native_options,
            source_settings,
            ..Joint::new([connector(0)?, connector(1)?], kind)
        };
        if let JointForm::Motion(stated) = &joint.form {
            let opposed = self.inputs.opposed(&design) == Some(true);
            if let JointKind::Motion {
                offset: placed,
                limits,
                ..
            } = &mut design.kind
            {
                *placed = offset(stated, opposed);
                place_limits(limits, stated, opposed);
            }
        }
        Ok(FeatureOperation::Joint(Box::new(design)))
    }

    /// The `Feature` picks of the joints a coupling acts on (§6.7
    /// Couplings): the design feature of the scope each joint binds. A joint
    /// that binds none is named by its scope record.
    fn coupled(&self, joints: &[JointId]) -> Result<OrderedSelection, Cow<'static, str>> {
        let picks = joints
            .iter()
            .map(|joint| {
                let feature = self.coupled.get(joint).ok_or_else(|| {
                    let named = self
                        .inputs
                        .joints
                        .get(joint)
                        .map_or(joint.as_str(), |joint| joint.scope.as_str());
                    format!("its coupled joint {named} has no design feature")
                })?;
                Ok::<_, String>(Picked::new(PickTarget::Feature(feature.clone())))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Selection::new(
            Anchor::Current,
            Picks::Named(Members::new(picks)?),
        ))
    }

    fn connector(&self, connector: &Connector) -> Option<JointConnector> {
        let Connector { operand, frame, .. } = connector;
        let pick = |target, context, native| Picked {
            context,
            native,
            ..Picked::new(target)
        };
        let member_root = connector.member_root.as_ref();
        let root = self.root(member_root);
        let (pick, after, resolved) = match &operand.container {
            _ if self.on_root(connector, member_root) => {
                let datum = self.datum(connector, member_root.unwrap_or(root));
                let (target, native) = match datum {
                    Some((object, _)) => (
                        PickTarget::Datum {
                            feature: FeatureId::mint(object).ok()?,
                            part: None,
                        },
                        None,
                    ),
                    None => (
                        PickTarget::Native { within: None },
                        Some(native_name(
                            std::iter::once(operand.object.as_str())
                                .chain(operand.subelements.iter().map(String::as_str)),
                        )?),
                    ),
                };
                let home = datum.map_or(root, |(_, home)| home);
                let context = match self.inputs.places.placement(home, self.owner) {
                    Ok(path) => self.through(path),
                    Err(()) => Some(PickContext::Definition(DefinitionRef::new(home.clone()))),
                };
                if datum.is_none() && context.is_none() && connector.names_origin() {
                    return Some(JointConnector::on_component(None, Anchor::Current, *frame));
                }
                (pick(target, context, native), Vec::new(), true)
            }
            OperandContainer::Occurrence { .. } => {
                let (occurrence, below) = self.inputs.places.reach(operand)?;
                (
                    pick(
                        PickTarget::Component,
                        Some(self.context(&occurrence, &below)?),
                        Some(native_name([operand.object.as_str()])?),
                    ),
                    vec![PostStep::Fixed(*frame)],
                    true,
                )
            }
            OperandContainer::Root | OperandContainer::External { .. } => (
                pick(
                    PickTarget::Native { within: None },
                    None,
                    Some(native_name(stored_parts(operand))?),
                ),
                vec![PostStep::Fixed(*frame)],
                false,
            ),
        };
        Some(JointConnector::Frame(Construction {
            inputs: vec![ConstructionInput::coincident(Selection::one(
                Anchor::Current,
                pick,
            ))],
            after,
            solution: None,
            mode: None,
            resolved: if resolved {
                FrameValue::from_transform(frame)
            } else {
                None
            },
            resolved_in: BTreeMap::new(),
        }))
    }

    fn rigid_group(&self, joint: &ScopeJoint) -> Result<RigidGroup, &'static str> {
        let connectors = self.placed(joint);
        let mut members = BTreeSet::new();
        let mut native_options = NativeOptions::new();
        let source = self.inputs.source(joint);
        insert_state(&source, &mut native_options);
        let additional = source.additional_members;
        let member_end = 2_usize
            .checked_add(additional.len())
            .ok_or("too many rigid-group members")?;
        let mut seen = BTreeSet::new();
        for (index, (member_joint, connector)) in connectors.into_iter().enumerate() {
            let ordinal = if index < 2 || additional.is_empty() {
                index
            } else {
                let Some(ordinal) =
                    cadmpeg_f3d_native::ids::assembly_group_member(&joint.id, &member_joint.id)
                        .filter(|ordinal| (2..member_end).contains(ordinal))
                else {
                    continue;
                };
                seen.insert(ordinal);
                ordinal
            };
            let member = self.inputs.places.member_path(
                connector,
                self.root(connector.member_root.as_ref()),
                self.owner,
            );
            let named = match &member {
                Some(path) => steps(path),
                None => {
                    let listing = stored_parts(&connector.operand).join("/");
                    insert_text(
                        &mut native_options,
                        &format!("unresolved_member.{ordinal}"),
                        listing.clone(),
                    );
                    listing
                }
            };
            insert_text(
                &mut native_options,
                &format!("locator.{ordinal}"),
                format!("{named}: {}", rows(&connector.frame)),
            );
            if let Some(member) = member {
                members.insert(member);
            }
        }
        if members.len() == 1 {
            return Err(
                "only one distinct rigid-group member resolves; remaining locators stay native",
            );
        }
        if members.is_empty() {
            return Err("no rigid-group members resolve; locators stay native");
        }
        for (index, locator) in additional.iter().enumerate() {
            let ordinal = index
                .checked_add(2)
                .ok_or("rigid-group member ordinal overflows usize")?;
            if seen.contains(&ordinal) {
                continue;
            }
            let listing = match locator.qualifier.occurrence_path() {
                Some(path) => path
                    .occurrence_guids()
                    .iter()
                    .map(|key| key.value.as_str())
                    .collect::<Vec<_>>()
                    .join("/"),
                None => format!("record {}", locator.frame.reference_record_index),
            };
            if let Some(frame) =
                crate::design::components::neutral_motion(locator.frame.transform.rows())
            {
                insert_text(
                    &mut native_options,
                    &format!("locator.{ordinal}"),
                    format!("{listing}: {}", rows(&frame)),
                );
            }
            insert_text(
                &mut native_options,
                &format!("unresolved_member.{ordinal}"),
                listing,
            );
        }
        if let JointForm::Motion(ScopeMotion { angle, offset, .. }) = &joint.form {
            for (name, value) in ["offset_x", "offset_y", "offset_z"]
                .into_iter()
                .zip(offset)
                .filter(|(_, value)| value.get() != 0.0)
            {
                if let (Some(name), Some(length)) = (codec_name(name), Length::new(value.get())) {
                    native_options.insert(name, NativeOption::Length(Dimension::Literal(length)));
                }
            }
            if angle.get() != 0.0 {
                if let (Some(name), Some(angle)) = (codec_name("angle"), Angle::new(angle.get())) {
                    native_options.insert(name, NativeOption::Angle(Dimension::Literal(angle)));
                }
            }
        }
        Ok(RigidGroup {
            members,
            native_options,
            ..RigidGroup::new()
        })
    }
}

/// The displacement of the second connector in the frame of the first
/// (§6.7, Joint coordinate). The scope states the first frame `C0` from the
/// second: `C0 = C1 * T(X, Y, Z) * Rz(angle) * F`, where `F` is the half turn
/// about x of `opposed` frames.
fn offset(stated: &ScopeMotion, opposed: bool) -> JointOffset {
    let [x, y, z] = stated.offset.map(FiniteReal::get);
    let (sin, cos) = stated.angle.get().portable_sin_cos();
    let length =
        |axis, value| Length::new(in_first_frame(axis, value, opposed)).map(Dimension::Literal);
    JointOffset {
        x: length(FrameAxis::X, x * cos + y * sin),
        y: length(FrameAxis::Y, y * cos - x * sin),
        z: length(FrameAxis::Z, z),
        angle: Angle::new(in_first_frame(FrameAxis::Z, stated.angle.get(), opposed))
            .map(Dimension::Literal),
        ..JointOffset::new()
    }
}

fn native_limits(
    motion: Option<&DesignJointMotion>,
    form: &JointForm,
    operation: &FeatureOperation,
    opposed: bool,
) -> (bool, bool) {
    let FeatureOperation::Joint(design) = operation else {
        return (false, false);
    };
    let JointKind::Motion {
        motion: kind,
        limits,
        ..
    } = &design.kind
    else {
        return (false, false);
    };
    if matches!(kind, JointMotion::Native(_)) {
        return (false, false);
    }
    let named = |ending: &str| {
        design
            .native_options
            .keys()
            .any(|name| name.as_str().ends_with(ending))
    };
    let bounded = limits.iter().any(|entry| match entry {
        AxisLimits::Rotation { limits, .. } => limits.is_some(),
        AxisLimits::Translation { limits, .. } => limits.is_some(),
    });
    let several = motion.is_some_and(|motion| motion.freedoms.len() > 1);
    let lane = !matches!(kind, JointMotion::Ball) && named("limit_first_flag");
    let unmatched = named("scope_limit_minimum")
        && matches!(form, JointForm::Motion(stated)
            if stated.limits.is_some()
                && !limits.iter().any(|entry| states_range(entry, stated, opposed)));
    (
        lane && (several || !bounded) || unmatched && !bounded,
        lane && !several && bounded || unmatched && bounded,
    )
}

/// Whether `entry` states the stored range of the scope, in the coordinate that
/// `place_limits` gives it.
fn states_range(entry: &AxisLimits, stated: &ScopeMotion, opposed: bool) -> bool {
    let Some(scope) = &stated.limits else {
        return false;
    };
    let free = free_axis(entry);
    if !matches!(
        (free, scope.kind),
        (FreeAxis::Rotation(_), DesignAssemblyLimitKind::Angular)
            | (FreeAxis::Translation(_), DesignAssemblyLimitKind::Linear)
    ) {
        return false;
    }
    let range = (scope.minimum.get(), scope.maximum.get());
    let Some(mut placed) = axis_limits(free, Some(range), None) else {
        return false;
    };
    place_limits(std::slice::from_mut(&mut placed), stated, opposed);
    let same = crate::design::constraints::scalar_close;
    matches!(
        (stated_range(entry), stated_range(&placed)),
        (Some((minimum, maximum)), Some((low, high))) if same(minimum, low) && same(maximum, high)
    )
}

fn stated_range(entry: &AxisLimits) -> Option<(f64, f64)> {
    match entry {
        AxisLimits::Rotation { limits, .. } => literal_range(limits.as_ref()?, Angle::get),
        AxisLimits::Translation { limits, .. } => literal_range(limits.as_ref()?, Length::get),
    }
}

fn literal_range<Q: Copy>(limits: &Bounds<Q>, get: impl Fn(Q) -> f64) -> Option<(f64, f64)> {
    match (&limits.min, &limits.max) {
        (Some(Dimension::Literal(minimum)), Some(Dimension::Literal(maximum))) => {
            Some((get(*minimum), get(*maximum)))
        }
        _ => None,
    }
}

/// The coordinate of the second connector along or about `axis` of the first,
/// from that of the first along or about the same axis of the second.
fn in_first_frame(axis: FrameAxis, value: f64, opposed: bool) -> f64 {
    if opposed && axis != FrameAxis::X {
        value
    } else {
        0.0 - value
    }
}

/// States the limits and the rest of each freedom, stored from the offset
/// position in the frame of the second connector, in the coordinate of
/// `offset`. A freedom whose coordinate is not independent stays as stored.
fn place_limits(limits: &mut [AxisLimits], stated: &ScopeMotion, opposed: bool) {
    for entry in limits {
        let free = free_axis(entry);
        if !is_independent(stated, free) {
            continue;
        }
        let (axis, at_offset) = match free {
            FreeAxis::Rotation(FrameAxis::Z) => (FrameAxis::Z, stated.angle.get()),
            FreeAxis::Rotation(axis) => (axis, 0.0),
            FreeAxis::Translation(axis) => {
                let [x, y, z] = stated.offset.map(FiniteReal::get);
                let along = match axis {
                    FrameAxis::X => x,
                    FrameAxis::Y => y,
                    FrameAxis::Z => z,
                };
                (axis, along)
            }
            FreeAxis::Ball => continue,
        };
        let place = |value: f64| in_first_frame(axis, at_offset + value, opposed);
        let reversed = in_first_frame(axis, 1.0, opposed) < 0.0;
        match entry {
            AxisLimits::Rotation { limits, rest, .. } => {
                let place = |value: Angle| Angle::new(place(value.get()));
                *limits = limits
                    .as_ref()
                    .and_then(|bounds| placed_bounds(bounds, reversed, place));
                *rest = placed_literal(rest.as_ref(), place).map(Dimension::Literal);
            }
            AxisLimits::Translation { limits, rest, .. } => {
                let place = |value: Length| Length::new(place(value.get()));
                *limits = limits
                    .as_ref()
                    .and_then(|bounds| placed_bounds(bounds, reversed, place));
                *rest = placed_literal(rest.as_ref(), place).map(Dimension::Literal);
            }
        }
    }
}

fn placed_bounds<Q: Copy + PartialOrd>(
    bounds: &Bounds<Q>,
    reversed: bool,
    place: impl Fn(Q) -> Option<Q> + Copy,
) -> Option<Bounds<Q>> {
    let min = placed_literal(bounds.min.as_ref(), place);
    let max = placed_literal(bounds.max.as_ref(), place);
    let (min, max) = if reversed { (max, min) } else { (min, max) };
    Bounds::literal(min, max).ok().flatten()
}

fn placed_literal<Q: Copy>(
    value: Option<&Dimension<Q>>,
    place: impl Fn(Q) -> Option<Q>,
) -> Option<Q> {
    match value {
        Some(Dimension::Literal(value)) => place(*value),
        _ => None,
    }
}

fn free_axis(entry: &AxisLimits) -> FreeAxis {
    match entry {
        AxisLimits::Rotation { axis, .. } => FreeAxis::Rotation(*axis),
        AxisLimits::Translation { axis, .. } => FreeAxis::Translation(*axis),
    }
}

/// Whether the angle offset and the other freedoms of the joint leave the
/// coordinate of `free` in the first frame unchanged.
fn is_independent(stated: &ScopeMotion, free: FreeAxis) -> bool {
    let (axis, turned) = match free {
        FreeAxis::Rotation(axis) => (axis, false),
        FreeAxis::Translation(axis) => (
            axis,
            matches!(
                &stated.kind,
                JointMotion::Cylindrical { axis: turn }
                | JointMotion::Planar { axis: turn }
                | JointMotion::PinSlot { axis: turn, .. } if *turn != axis
            ),
        ),
        FreeAxis::Ball => return false,
    };
    !turned && (axis == FrameAxis::Z || stated.angle.get() == 0.0)
}

fn stated_limits(design: &Joint) -> &[AxisLimits] {
    match &design.kind {
        JointKind::Motion { limits, .. } => limits,
        _ => &[],
    }
}

fn has_a_dependent_range(stated: &ScopeMotion, design: &Joint) -> bool {
    stated_limits(design)
        .iter()
        .any(|entry| !is_independent(stated, free_axis(entry)))
}

/// Whether the coordinate of a range or a rest differs between aligned and
/// opposed frames.
fn has_a_range_by_sense(stated: &ScopeMotion, design: &Joint) -> bool {
    stated_limits(design).iter().map(free_axis).any(|free| {
        is_independent(stated, free)
            && !matches!(
                free,
                FreeAxis::Rotation(FrameAxis::X) | FreeAxis::Translation(FrameAxis::X)
            )
    })
}

/// Whether the joint limits a freedom other than a rotation about z that no
/// other freedom turns.
fn has_a_range_beside_z_turns(stated: &ScopeMotion, design: &Joint) -> bool {
    stated_limits(design).iter().map(free_axis).any(|free| {
        is_independent(stated, free) && !matches!(free, FreeAxis::Rotation(FrameAxis::Z))
    })
}

fn leaves_a_range_unread(motion: &DesignJointMotion, operation: &FeatureOperation) -> bool {
    let limits = match operation {
        FeatureOperation::Joint(design) => stated_limits(design),
        _ => &[],
    };
    let stated = |code| {
        limits
            .iter()
            .any(|entry| match (FreeAxis::of(code), entry) {
                (
                    Some(FreeAxis::Rotation(free)),
                    AxisLimits::Rotation {
                        axis,
                        limits: Some(_),
                        ..
                    },
                )
                | (
                    Some(FreeAxis::Translation(free)),
                    AxisLimits::Translation {
                        axis,
                        limits: Some(_),
                        ..
                    },
                ) => free == *axis,
                _ => false,
            })
    };
    let sole = motion.freedoms.len() == 1 && motion.limits.is_some();
    motion
        .freedoms
        .iter()
        .enumerate()
        .filter(|(ordinal, _)| match motion.lanes.get(*ordinal) {
            Some(lane) => lane.is_none(),
            None => !sole,
        })
        .any(|(_, code)| !stated(code.value))
}

fn sole_lane(motion: &DesignJointMotion) -> Option<&DesignJointLimitLanes> {
    match motion.lanes.as_slice() {
        [] => motion.limits.as_ref(),
        [lane] => lane.as_ref(),
        _ => None,
    }
}

fn has_two_maxima(motion: &DesignJointMotion) -> bool {
    if conflicting_rotation_limits(motion) {
        return false;
    }
    let lanes = if motion.freedoms.len() == 1 {
        vec![sole_lane(motion)]
    } else {
        motion.lanes.iter().map(Option::as_ref).collect()
    };
    std::iter::once(&motion.entry_words)
        .chain(
            motion
                .instances
                .iter()
                .map(|instance| &instance.entry_words),
        )
        .any(|entry_words| {
            motion
                .freedoms
                .iter()
                .zip(entry_words)
                .zip(&lanes)
                .any(|((code, entry), lanes)| {
                    conflicting_rotation_lane(code.value, Some(entry), *lanes)
                })
        })
}

fn is_driven(motion: &DesignJointMotion) -> bool {
    motion
        .entry_words
        .iter()
        .chain(
            motion
                .instances
                .iter()
                .flat_map(|instance| &instance.entry_words),
        )
        .any(|entry| entry.driven_value().is_some())
}

fn insert_driven_values(motion: &DesignJointMotion, native_options: &mut NativeOptions) {
    for (code, entry) in motion.freedoms.iter().zip(&motion.entry_words) {
        let (Some(value), Some(axis)) = (entry.driven_value(), FreeAxis::of(code.value)) else {
            continue;
        };
        let scale = match axis {
            FreeAxis::Translation(_) => MM_PER_CM,
            FreeAxis::Rotation(_) | FreeAxis::Ball => 1.0,
        };
        let name = format!("freedom_{}_driven_value", code.value);
        insert_quantity(native_options, &name, axis, value * scale);
    }
}

/// The limits and rest of each freedom of a joint, from its motion's lanes
/// and its scope's stored limits. A value no free axis holds goes to
/// `native_options`; a rest stored with its flag cleared goes to
/// `source_settings` (§6.7, Kinds). Every value is as stored, from the offset
/// position (`place_limits`).
fn limits(
    stated: &ScopeMotion,
    motion: Option<&DesignJointMotion>,
    native_options: &mut NativeOptions,
    source_settings: &mut NativeOptions,
) -> Vec<AxisLimits> {
    let sole_axis = match stated.kind {
        JointMotion::Revolute { axis } => Some(FreeAxis::Rotation(axis)),
        JointMotion::Slider { axis } => Some(FreeAxis::Translation(axis)),
        _ => None,
    };
    let mut entries = Vec::new();
    match motion {
        Some(motion)
            if motion.freedoms.len() > 1 && motion.lanes.len() == motion.freedoms.len() =>
        {
            for (code, lanes) in motion.freedoms.iter().zip(&motion.lanes) {
                let Some(lanes) = lanes else {
                    continue;
                };
                let axis = FreeAxis::of(code.value)
                    .filter(|_| !matches!(stated.kind, JointMotion::Native(_)));
                let prefix = format!("freedom_{}_", code.value);
                entries.extend(lane_limits(
                    axis,
                    lanes,
                    false,
                    &prefix,
                    native_options,
                    source_settings,
                ));
            }
        }
        Some(motion) => {
            if let Some(lanes) = sole_lane(motion) {
                entries.extend(lane_limits(
                    sole_axis,
                    lanes,
                    conflicting_rotation_limits(motion),
                    "",
                    native_options,
                    source_settings,
                ));
            }
        }
        None => {}
    }
    if let Some(ScopeLimits {
        kind,
        minimum,
        maximum,
    }) = &stated.limits
    {
        let (quantity, fits) = match kind {
            DesignAssemblyLimitKind::Angular => (
                FreeAxis::Rotation(FrameAxis::Z),
                matches!(sole_axis, Some(FreeAxis::Rotation(_))),
            ),
            DesignAssemblyLimitKind::Linear => (
                FreeAxis::Translation(FrameAxis::Z),
                matches!(sole_axis, Some(FreeAxis::Translation(_))),
            ),
        };
        let range = (minimum.get(), maximum.get());
        let bounded = entries.iter().any(|entry| match entry {
            AxisLimits::Rotation { limits, .. } => limits.is_some(),
            AxisLimits::Translation { limits, .. } => limits.is_some(),
        });
        if fits && !bounded {
            let rest = match entries.pop() {
                Some(AxisLimits::Rotation {
                    rest: Some(Dimension::Literal(rest)),
                    ..
                }) => Some(rest.get()),
                Some(AxisLimits::Translation {
                    rest: Some(Dimension::Literal(rest)),
                    ..
                }) => Some(rest.get()),
                _ => None,
            };
            entries.extend(sole_axis.and_then(|axis| axis_limits(axis, Some(range), rest)));
        } else {
            insert_quantity(native_options, "scope_limit_minimum", quantity, range.0);
            insert_quantity(native_options, "scope_limit_maximum", quantity, range.1);
        }
    }
    entries
}

fn lane_limits(
    axis: Option<FreeAxis>,
    lanes: &DesignJointLimitLanes,
    conflicting: bool,
    prefix: &str,
    native_options: &mut NativeOptions,
    source_settings: &mut NativeOptions,
) -> Option<AxisLimits> {
    let name = |name: &str| format!("{prefix}{name}");
    let scale = match axis {
        Some(FreeAxis::Translation(_)) => MM_PER_CM,
        _ => 1.0,
    };
    let axis = axis.filter(|axis| *axis != FreeAxis::Ball);
    let mut bounds = None;
    let mut rest = None;
    match (lanes.first_flag, lanes.second_flag) {
        (0, 0) => {}
        (1, 1) if axis.is_some() && conflicting => {
            insert_angle(
                native_options,
                &name("zero_lane_limit_minimum"),
                lanes.minimum,
            );
            insert_angle(
                native_options,
                &name("zero_lane_limit_maximum"),
                lanes.maximum,
            );
        }
        (1, 1) if axis.is_some() && lanes.minimum <= lanes.maximum => {
            bounds = Some((lanes.minimum * scale, lanes.maximum * scale));
        }
        (first, second) => {
            insert_integer(native_options, &name("limit_first_flag"), i64::from(first));
            insert_integer(
                native_options,
                &name("limit_second_flag"),
                i64::from(second),
            );
            insert_real(native_options, &name("limit_minimum"), lanes.minimum);
            insert_real(native_options, &name("limit_maximum"), lanes.maximum);
        }
    }
    if let Some(stored) = lanes.rest.filter(|_| !lanes.rest_malformed) {
        match (stored.flag, axis) {
            (1, Some(_)) => rest = Some(stored.value * scale),
            (0, Some(axis)) => insert_quantity(
                source_settings,
                &name("rest_value_disabled"),
                axis,
                stored.value * scale,
            ),
            (0, None) => insert_real(source_settings, &name("rest_value_disabled"), stored.value),
            (1, None) => insert_real(native_options, &name("rest_value"), stored.value),
            (flag, _) => {
                insert_integer(native_options, &name("rest_flag"), i64::from(flag));
                insert_real(native_options, &name("rest_value"), stored.value);
            }
        }
    }
    axis_limits(axis?, bounds, rest)
}

fn axis_limits(
    axis: FreeAxis,
    bounds: Option<(f64, f64)>,
    rest: Option<f64>,
) -> Option<AxisLimits> {
    match axis {
        FreeAxis::Rotation(axis) => {
            let limits = bounds.and_then(|bounds| axis_bounds(bounds, Angle::new));
            let rest = rest.and_then(Angle::new).map(Dimension::Literal);
            (limits.is_some() || rest.is_some()).then_some(AxisLimits::Rotation {
                axis,
                limits,
                rest,
            })
        }
        FreeAxis::Translation(axis) => {
            let limits = bounds.and_then(|bounds| axis_bounds(bounds, Length::new));
            let rest = rest.and_then(Length::new).map(Dimension::Literal);
            (limits.is_some() || rest.is_some()).then_some(AxisLimits::Translation {
                axis,
                limits,
                rest,
            })
        }
        FreeAxis::Ball => None,
    }
}

fn axis_bounds<Q: Copy + PartialOrd>(
    (min, max): (f64, f64),
    value: impl Fn(f64) -> Option<Q>,
) -> Option<Bounds<Q>> {
    Bounds::literal(value(min), value(max)).ok().flatten()
}

fn rows(frame: &Transform) -> String {
    frame
        .affine_rows()
        .iter()
        .flatten()
        .map(f64::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn steps(path: &OccurrencePath) -> String {
    path.0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.to_string(),
            StepRef::Native(name) => format!("{:?}", name.value),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn stored_parts(operand: &Operand) -> Vec<&str> {
    let (container, path) = match &operand.container {
        OperandContainer::Root => (None, &[][..]),
        OperandContainer::Occurrence {
            occurrence,
            occurrence_path,
        } => (Some(occurrence.as_str()), occurrence_path.as_slice()),
        OperandContainer::External { document } => {
            (document.as_ref().map(NonBlankString::as_str), &[][..])
        }
    };
    container
        .into_iter()
        .chain(std::iter::once(operand.object.as_str()))
        .chain(path.iter().chain(&operand.subelements).map(String::as_str))
        .collect()
}

pub(super) fn native_name<'s>(parts: impl IntoIterator<Item = &'s str>) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("f3d"),
        value: NativeNameValue::Text(NonBlankString::new(
            parts.into_iter().collect::<Vec<_>>().join("/"),
        )?),
    })
}

pub(super) fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)
}

fn insert_bool(options: &mut NativeOptions, name: &str, value: bool) {
    if let Some(name) = codec_name(name) {
        options.insert(name, NativeOption::Bool(Dimension::Literal(value)));
    }
}

fn insert_text(options: &mut NativeOptions, name: &str, value: String) {
    if let (Some(name), Some(value)) = (codec_name(name), NonBlankString::new(value)) {
        options.insert(name, NativeOption::Text(Dimension::Literal(value)));
    }
}

fn insert_integer(options: &mut NativeOptions, name: &str, value: i64) {
    if let Some(name) = codec_name(name) {
        options.insert(name, NativeOption::Integer(Dimension::Literal(value)));
    }
}

fn insert_real(options: &mut NativeOptions, name: &str, value: f64) {
    if let (Some(name), Some(value)) = (codec_name(name), FiniteReal::new(value)) {
        options.insert(name, NativeOption::Real(Dimension::Literal(value)));
    }
}

fn insert_angle(options: &mut NativeOptions, name: &str, value: f64) {
    if let (Some(name), Some(value)) = (codec_name(name), Angle::new(value)) {
        options.insert(name, NativeOption::Angle(Dimension::Literal(value)));
    }
}

fn insert_quantity(options: &mut NativeOptions, name: &str, axis: FreeAxis, value: f64) {
    match axis {
        FreeAxis::Translation(_) => {
            if let (Some(name), Some(value)) = (codec_name(name), Length::new(value)) {
                options.insert(name, NativeOption::Length(Dimension::Literal(value)));
            }
        }
        _ => insert_angle(options, name, value),
    }
}

#[cfg(test)]
mod tests;
