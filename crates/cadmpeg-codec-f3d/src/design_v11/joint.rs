// SPDX-License-Identifier: Apache-2.0
//! The design `Joint` and `RigidGroup` features of Fusion joints (CADIR
//! §6.7, Joints and Rigid groups), restated from the decoder's scope
//! joints and the native motion record of each joint's scope.
//!
//! A joint's kind is its motion record's freedom code (§6.7, the Fusion
//! row), its connectors are the joint's solved frames, and the limits and
//! rest are the motion record's lanes. The scope joint of a revolute
//! about the joint's y axis, or of a slider along its x axis, turns its
//! frames so that that axis becomes z; the design joint states the frames as
//! stored and names the axis.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::nonblank_literal;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, InputRole, PostStep,
    Relation, Subject,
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
use cadmpeg_ir::products::{JointId, Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

use crate::design::assembly::operand_keys::OperandKeys;
use crate::design::assembly::{
    conflicting_rotation_lane, conflicting_rotation_limits, RigidAsBuilt,
};
use crate::loss::F3dLossCode;
use crate::records::feature::assembly::{
    DesignAssemblyLimitKind, DesignJointFrameSense, DesignQualifiedAssemblyOperand,
};
use crate::records::feature::joint_motion::{DesignJointLimitLanes, DesignJointMotion};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::feature::scope_joint::{
    first_by_scope, Connector, JointForm, Operand, OperandContainer, ScopeJoint, ScopeLimits,
};
use crate::records::mesh::DesignOccurrenceKey;

mod geometric_relationship;

pub(in crate::design_v11) use geometric_relationship::GeometricInputs;

/// Millimetres per stored centimetre of a translation lane.
const MM_PER_CM: f64 = 10.0;

/// What a joint's scope record states beside its joint.
#[derive(Clone, Copy, Default)]
pub(super) struct Source<'a> {
    /// Whether the scope is an `As-built` joint.
    pub(super) as_built: bool,
    /// Whether the scope is an as-built rigid group.
    pub(super) group: bool,
    /// What the scope is when it has the rigid-group layout.
    pub(super) rigid: Option<RigidAsBuilt>,
    /// The definition that the scope record states as the owner of its feature.
    pub(super) owner: Option<&'a ProductDefinitionId>,
    pub(super) additional_members: &'a [DesignQualifiedAssemblyOperand],
    /// The motion record that binds to the scope.
    pub(super) motion: Option<&'a DesignJointMotion>,
    /// Whether two or more motion records bind to the scope.
    pub(super) ambiguous: bool,
}

/// The occurrences a connector's context path walks.
pub(super) struct Places<'a> {
    pub(super) occurrences: &'a [Occurrence],
    pub(super) parents: BTreeMap<OccurrenceId, OccurrenceId>,
    /// The definition that lists each occurrence.
    pub(super) owners: HashMap<&'a OccurrenceId, &'a ProductDefinitionId>,
    /// The occurrences each definition lists.
    children: HashMap<&'a ProductDefinitionId, Vec<&'a Occurrence>>,
    pub(super) keys: OperandKeys<'a>,
}

/// The end of a path of occurrence keys.
pub(super) struct NamedPlace<'a> {
    pub(super) path: OccurrencePath,
    /// The definition that the last occurrence places.
    pub(super) definition: &'a ProductDefinitionId,
    /// The placement of that definition in the first owner, where it is finite.
    pub(super) placement: Option<Transform>,
}

impl<'a> NamedPlace<'a> {
    /// The place of `owner` itself.
    fn at(owner: &'a ProductDefinitionId) -> Self {
        Self {
            path: OccurrencePath(Vec::new()),
            definition: owner,
            placement: Some(Transform::identity()),
        }
    }

    /// Go down to `child`, an occurrence of the definition of this place.
    fn enter(&mut self, child: &'a Occurrence) {
        self.path.0.push(PathStep {
            occurrence: StepRef::Occurrence(child.id.clone()),
            configuration: None,
        });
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
        keys: OperandKeys<'a>,
    ) -> Self {
        let by_id = occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect::<HashMap<_, _>>();
        Self {
            occurrences,
            children: definitions
                .iter()
                .map(|definition| {
                    let children = definition
                        .occurrences
                        .iter()
                        .filter_map(|id| by_id.get(id).copied())
                        .collect();
                    (&definition.id, children)
                })
                .collect(),
            parents: crate::tree::parent_ids(definitions, occurrences),
            owners: definitions
                .iter()
                .flat_map(|definition| {
                    definition
                        .occurrences
                        .iter()
                        .map(move |occurrence| (occurrence, &definition.id))
                })
                .collect(),
            keys,
        }
    }

    /// The path from `owner` to `occurrence`: the chain of parents from the
    /// first occurrence `owner` lists. `None` where no occurrence of the
    /// chain is one that `owner` lists.
    pub(super) fn path(
        &self,
        occurrence: &OccurrenceId,
        owner: &ProductDefinitionId,
    ) -> Option<OccurrencePath> {
        let mut chain = vec![occurrence.clone()];
        let mut at = occurrence;
        while self.owners.get(at) != Some(&owner) {
            if chain.len() > self.occurrences.len() {
                return None;
            }
            at = self.parents.get(at)?;
            chain.push(at.clone());
        }
        Some(OccurrencePath(
            chain
                .into_iter()
                .rev()
                .map(|occurrence| PathStep {
                    occurrence: StepRef::Occurrence(occurrence),
                    configuration: None,
                })
                .collect(),
        ))
    }

    /// What the occurrences that `keys` name below `owner`, outermost first,
    /// lead to. `None` where a key names no single child.
    pub(super) fn named(
        &self,
        keys: &[DesignOccurrenceKey],
        owner: &'a ProductDefinitionId,
    ) -> Option<NamedPlace<'a>> {
        let mut named = NamedPlace::at(owner);
        for key in keys {
            let mut children = self
                .children
                .get(named.definition)?
                .iter()
                .copied()
                .filter(|child| self.keys.names(child, key.as_str()));
            let (Some(child), None) = (children.next(), children.next()) else {
                return None;
            };
            named.enter(child);
        }
        Some(named)
    }

    /// What `keys` lead to below `owner` now. An occurrence that another
    /// component holds since `keys` were stored is the one occurrence that the
    /// last key names.
    pub(super) fn named_since(
        &self,
        keys: &[DesignOccurrenceKey],
        owner: &'a ProductDefinitionId,
    ) -> Option<NamedPlace<'a>> {
        if let Some(named) = self.named(keys, owner) {
            return Some(named);
        }
        let key = keys.last()?;
        let mut held = self
            .occurrences
            .iter()
            .filter(|occurrence| self.keys.names(occurrence, key.as_str()));
        let (Some(last), None) = (held.next(), held.next()) else {
            return None;
        };
        self.reached(&last.id, owner)
    }

    /// The place of `occurrence` below `owner`.
    fn reached(
        &self,
        occurrence: &OccurrenceId,
        owner: &'a ProductDefinitionId,
    ) -> Option<NamedPlace<'a>> {
        let mut named = NamedPlace::at(owner);
        for step in self.path(occurrence, owner)?.0 {
            let StepRef::Occurrence(id) = &step.occurrence else {
                return None;
            };
            named.enter(self.occurrences.iter().find(|held| held.id == *id)?);
        }
        Some(named)
    }

    /// The present placements in `owner` of the component that `keys` name and of
    /// `stated`, where that is another one. `None` where neither has one, or one
    /// of them is not known.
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
            }
            for occurrence in self
                .occurrences
                .iter()
                .filter(|occurrence| &occurrence.prototype == stated)
            {
                placements.push(self.reached(&occurrence.id, owner)?.placement?);
            }
        }
        (!placements.is_empty()).then_some(placements)
    }

    /// The path from `owner` to the one occurrence of `home`; `None` where
    /// `home` is `owner`. `Err` where `owner` places `home` other than once.
    pub(super) fn placement(
        &self,
        home: &ProductDefinitionId,
        owner: &ProductDefinitionId,
    ) -> Result<Option<OccurrencePath>, ()> {
        if home == owner {
            return Ok(None);
        }
        let mut paths = self
            .occurrences
            .iter()
            .filter(|occurrence| &occurrence.prototype == home)
            .filter_map(|occurrence| self.path(&occurrence.id, owner));
        match (paths.next(), paths.next()) {
            (Some(path), None) => Ok(Some(path)),
            _ => Err(()),
        }
    }

    /// The occurrence an `Occurrence` operand names: its occurrence, moved
    /// down by the native occurrence keys below it (its `occurrence_path`,
    /// then its `subelements`), with the keys that name no single child.
    /// `None` for another container.
    fn reach(&self, operand: &Operand) -> Option<(OccurrenceId, Vec<String>)> {
        let OperandContainer::Occurrence {
            occurrence,
            occurrence_path,
        } = &operand.container
        else {
            return None;
        };
        let mut occurrence = occurrence.clone();
        let mut keys = occurrence_path
            .iter()
            .chain(&operand.subelements)
            .cloned()
            .collect();
        self.keys
            .descend(self.occurrences, &self.parents, &mut occurrence, &mut keys);
        Some((occurrence, keys))
    }

    /// The occurrences below `start` that the leading keys of `keys` name,
    /// outermost first, while exactly one child matches. The walk goes down
    /// through the definition each occurrence places, so the keys pick an
    /// occurrence of a definition that several occurrences place.
    pub(super) fn below(
        &self,
        start: &'a Occurrence,
        keys: &[impl AsRef<str>],
    ) -> Vec<&'a Occurrence> {
        let mut at = start;
        let mut below = Vec::new();
        for key in keys {
            let mut named = self
                .children
                .get(&at.prototype)
                .into_iter()
                .flatten()
                .filter(|child| self.keys.names(child, key.as_ref()));
            let (Some(child), None) = (named.next(), named.next()) else {
                break;
            };
            at = *child;
            below.push(at);
        }
        below
    }

    /// The path from `owner` to the occurrence that a rigid-group connector
    /// names, or to the definition `home` whose origin it names. `None` where a
    /// key names no single child.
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

    /// The path from `owner` to `home`, whose origin a rigid-group connector
    /// names; empty where `home` is `owner`. In an archive member, the path goes
    /// through the occurrence that places the member. `Err` holds the path to
    /// the definition of the document where no known occurrence places `home`.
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

    /// The path from `owner` to the occurrence that `container` and the
    /// `subelements` below it name. The walk goes down through the definition
    /// each occurrence places, so the stored keys pick the placement of a
    /// definition that several occurrences place. `None` where a key names no
    /// single child.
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
        let keys = occurrence_path.iter().chain(subelements);
        let start_at = self
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == *start)?;
        let keys = keys.collect::<Vec<_>>();
        let named = self.below(start_at, &keys);
        if named.len() != keys.len() {
            return None;
        }
        let mut chain = vec![start_at];
        chain.extend(named);
        let listed = chain
            .iter()
            .rposition(|occurrence| self.owners.get(&occurrence.id) == Some(&owner));
        let mut path = match listed {
            Some(_) => OccurrencePath(Vec::new()),
            None => self.path(start, owner)?,
        };
        let walked = listed.unwrap_or(1);
        path.0
            .extend(chain[walked..].iter().map(|occurrence| PathStep {
                occurrence: StepRef::Occurrence(occurrence.id.clone()),
                configuration: None,
            }));
        Some(path)
    }
}

/// The records a joint feature restates.
pub(super) struct Inputs<'a> {
    /// The joint that the joint feature of each scope binds, by scope id.
    bound: BTreeMap<&'a str, &'a ScopeJoint>,
    joints: HashMap<&'a JointId, &'a ScopeJoint>,
    /// Each scope that a joint names, by scope id.
    scopes: HashMap<&'a str, Scope<'a>>,
    pub(super) places: Places<'a>,
    geometric: GeometricInputs<'a>,
}

/// A joint's scope record.
struct Scope<'a> {
    source: Source<'a>,
    /// The joints of the scope, in order.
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

    /// The joint that `feature` binds.
    fn bound(&self, feature: &Feature) -> Option<&'a ScopeJoint> {
        self.bound
            .get(feature.native_ref.as_ref()?.as_str())
            .copied()
    }

    /// The scope record of `joint`.
    fn scope(&self, joint: &ScopeJoint) -> Option<&Scope<'a>> {
        self.scopes.get(joint.scope.as_str())
    }

    /// What the scope record of `joint` states.
    fn source(&self, joint: &ScopeJoint) -> Source<'a> {
        self.scope(joint)
            .map(|scope| scope.source)
            .unwrap_or_default()
    }
}

/// Restate each joint feature of `features`, a scope's features, from the
/// joint its scope record binds. `owner` is the scope's definition. A
/// feature that does not restate keeps its operation, and a loss names it. A
/// rigid group states every joint of its scope.
///
/// A joint keeps its component. Where the component has no path to each
/// occurrence that a connector names and the scope's definition has one, the
/// picks reach their occurrences through the scope's definition. A rigid group
/// whose component has no such path gives it up, with a loss: its member paths
/// start at the scope's definition.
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
    let mut omitted = Vec::new();
    let mut unplaced_origins = Vec::new();
    let mut assumed_ranges = Vec::new();
    let mut driven = Vec::new();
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
        if source.group && site.assumes_an_origin(joint) {
            unplaced_origins.push(feature.id.to_string());
        }
        if cleared {
            omitted.push(feature.id.to_string());
            feature.component = None;
        }
        if matches!(&operation, FeatureOperation::Joint(design) if !design.connectors.iter().all(framed))
        {
            unframed.push(format!("{} (assembly joint {})", feature.id, joint.id));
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
        if source
            .motion
            .is_some_and(|motion| leaves_a_range_unread(motion, &operation))
        {
            unread_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if source.motion.is_some_and(has_two_maxima) {
            assumed_ranges.push(format!("{} (assembly joint {})", feature.id, joint.id));
        }
        if source.motion.is_some_and(is_driven) {
            driven.push(format!("{} (assembly joint {})", feature.id, joint.id));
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
    if !native_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointAngularLimitsNative.note(format!(
            "{} Fusion ball joint feature(s) keep the ranges and the rests of their rotations as native options, because the joint record does not state the pitch and yaw directions: {}",
            native_ranges.len(),
            native_ranges.join(", ")
        )));
    }
    if !unread_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsUnread.note(format!(
            "{} Fusion joint feature(s) have a freedom whose range is not stated, because its lane in the joint record is absent or holds a refused flag or value: {}",
            unread_ranges.len(),
            unread_ranges.join(", ")
        )));
    }
    if !assumed_ranges.is_empty() {
        losses.push(F3dLossCode::AssemblyJointLimitsAssumed.note(format!(
            "{} Fusion joint feature(s) state the range of a rotation from the joint record, where a motion record stores another maximum: {}",
            assumed_ranges.len(),
            assumed_ranges.join(", ")
        )));
    }
    if !driven.is_empty() {
        losses.push(F3dLossCode::AssemblyJointDriveNative.note(format!(
            "{} Fusion joint feature(s) have a freedom that an expression drives to a value; the value of the joint's own motion record is a native option, and the expression stays in that record: {}",
            driven.len(),
            driven.join(", ")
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

/// Give each `Assemble` feature of `stored` the suppression its joint's
/// motion record stores, where its scope tail or the active configuration
/// states none.
pub(super) fn motion_suppression(
    stored: &mut [crate::design::features::Feature<'_>],
    motions: &[crate::records::feature::joint_motion::DesignJointMotion],
    losses: &mut Vec<LossNote>,
) {
    for feature in stored {
        let Some(stream) = crate::ids::native_stream(&feature.scope.id) else {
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
                // A timeline item and its joint have separate suppressions:
                // the joint of a suppressed item can store a clear byte.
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

/// Whether `operation` is a motion link that no coupling states yet.
fn is_motion_link(operation: &FeatureOperation) -> bool {
    matches!(
        operation,
        FeatureOperation::Native { kind, .. }
            if kind.as_str().strip_prefix("f3d:") == Some(DesignFeatureKind::MotionLink.as_str())
    )
}

/// The loss that names each of `joints` whose scope has no joint feature in
/// `design`, the design's features.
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

/// Whether `connector` states a frame.
fn framed(connector: &JointConnector) -> bool {
    match connector {
        JointConnector::Frame(construction) => {
            construction.resolved.is_some() || !construction.after.is_empty()
        }
        _ => false,
    }
}

/// The context of one joint feature.
struct Site<'s, 'a> {
    /// The definition the feature's connector paths start at.
    owner: &'s ProductDefinitionId,
    /// The feature's definition when its paths start in an assembly.
    context_owner: Option<&'s ProductDefinitionId>,
    /// The definition that owns the feature by its scope record, or else the
    /// feature's component.
    stated: Option<&'s ProductDefinitionId>,
    /// The definition a `Root` operand names: `stated`, or the scope's
    /// definition where nothing states an owner.
    home: &'s ProductDefinitionId,
    /// The definition of each feature of the scope, by feature id.
    definitions: &'s HashMap<String, ProductDefinitionId>,
    /// The feature of the scope that binds each joint.
    coupled: &'s HashMap<&'a JointId, FeatureId>,
    inputs: &'s Inputs<'a>,
}

impl<'a> Site<'_, 'a> {
    /// The connectors `joint` places: its own two, and for a rigid group
    /// the second connector of each other joint of its scope.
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

    /// The context of a pick in `occurrence`, or below it in the occurrences
    /// the native keys `below` name and the document does not hold: the path
    /// from `owner`, through `owner` where the feature's definition is
    /// another.
    fn context(&self, occurrence: &OccurrenceId, below: &[String]) -> Option<PickContext> {
        let mut path = self.inputs.places.path(occurrence, self.owner)?;
        for key in below {
            path.0.push(PathStep {
                occurrence: StepRef::Native(native_name([key.as_str()])?),
                configuration: None,
            });
        }
        self.through(Some(path))
    }

    /// The context of a pick at the end of `path` from `owner`, or in
    /// `owner` itself: through `owner` where the feature's definition is
    /// another.
    fn through(&self, path: Option<OccurrencePath>) -> Option<PickContext> {
        if let Some(owner) = self.context_owner {
            Some(PickContext::InContext {
                assembly: DefinitionRef {
                    definition: self.owner.clone(),
                    configuration: None,
                },
                own: self
                    .inputs
                    .places
                    .placement(owner, self.owner)
                    .ok()
                    .flatten(),
                target: path,
            })
        } else {
            path.map(PickContext::Occurrence)
        }
    }

    /// The definition that a connector without an occurrence names: the owner
    /// of the feature, or `member`, the definition of the archive member that
    /// holds the connector, where nothing states an owner.
    fn root<'r>(&'r self, member: Option<&'r ProductDefinitionId>) -> &'r ProductDefinitionId {
        self.stated.or(member).unwrap_or(self.home)
    }

    /// The definition of the datum feature a `Root` operand names in the
    /// document of `root`.
    fn datum(
        &self,
        operand: &Operand,
        root: &ProductDefinitionId,
    ) -> Option<(&str, &ProductDefinitionId)> {
        let object = operand.object.as_str();
        if !operand.subelements.is_empty() {
            return None;
        }
        let qualified = crate::ids::member_definition_key(root.as_str())
            .filter(|_| crate::ids::member_key(object).is_none())
            .and_then(|key| crate::ids::qualify(object, key));
        self.definitions
            .get_key_value(qualified.as_deref().unwrap_or(object))
            .map(|(object, definition)| (object.as_str(), definition))
    }

    /// Whether the definition at `owner` has a path to each occurrence that
    /// the connectors `joint` places name, and to the definition of each
    /// `Root` operand a joint picks, except the feature's own definition.
    fn roots(&self, joint: &ScopeJoint) -> bool {
        let group = self.inputs.source(joint).group;
        self.placed(joint).into_iter().all(|(_, connector)| {
            let operand = &connector.operand;
            let member_root = connector
                .member_root
                .as_ref()
                .filter(|_| !group || connector.names_origin());
            match (&operand.container, member_root) {
                (OperandContainer::Root, _) | (_, Some(_)) => {
                    let root = self.root(member_root);
                    let home = self
                        .datum(operand, member_root.unwrap_or(root))
                        .map_or(root, |(_, home)| home);
                    group
                        || home == self.home
                        || self.inputs.places.placement(home, self.owner).is_ok()
                }
                (OperandContainer::Occurrence { .. }, None) => self
                    .inputs
                    .places
                    .reach(operand)
                    .is_none_or(|(occurrence, _)| {
                        self.inputs.places.path(&occurrence, self.owner).is_some()
                    }),
                (OperandContainer::External { .. }, None) => true,
            }
        })
    }

    /// Whether the rigid group of `joint` connects the origin of a component
    /// that no known occurrence places.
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

    /// The design operation of `joint`.
    fn operation(&self, joint: &ScopeJoint) -> Result<FeatureOperation, Cow<'static, str>> {
        let source = self.inputs.source(joint);
        if source.group {
            return self
                .rigid_group(joint)
                .map(|group| FeatureOperation::RigidGroup(Box::new(group)))
                .map_err(Cow::Borrowed);
        }
        let form = &joint.form;
        let (kind, unturn, mut native_options, source_settings) = match form {
            JointForm::Gears { ratio, joints } => (
                JointKind::Coupling {
                    coupling: Coupling::Gear {
                        ratio: Some(Dimension::Literal(*ratio)),
                        radii: [None, None],
                    },
                    joints: Some(self.coupled(joints)?),
                },
                Unturn::None,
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
                Unturn::None,
                NativeOptions::new(),
                NativeOptions::new(),
            ),
            JointForm::Fixed { .. }
            | JointForm::Revolute { .. }
            | JointForm::Slider { .. }
            | JointForm::Cylindrical { .. }
            | JointForm::Ball => {
                let freedom = freedom(form, source.motion);
                let unturn = match (form, source.motion.map(freedom_codes).as_deref()) {
                    (JointForm::Revolute { .. }, Some([1])) => Unturn::YToZ,
                    (JointForm::Slider { .. }, Some([6])) => Unturn::XToZ,
                    _ => Unturn::None,
                };
                let mut native_options = NativeOptions::new();
                let mut source_settings = NativeOptions::new();
                let limits = limits(
                    form,
                    source.motion,
                    &freedom,
                    &mut native_options,
                    &mut source_settings,
                );
                if let Some(motion) = source.motion {
                    insert_driven_values(motion, &mut native_options);
                }
                (
                    JointKind::Motion {
                        motion: freedom.motion(),
                        axes: None,
                        offset: offset(form),
                        limits,
                        drives: Vec::new(),
                    },
                    unturn,
                    native_options,
                    source_settings,
                )
            }
        };
        if source.as_built {
            insert_text(&mut native_options, "joint_mode", "As-built".to_owned());
        }
        let connector = |index: usize| {
            let connector = &joint.connectors[index];
            let frame = match unturn {
                Unturn::None => Some(connector.frame),
                Unturn::YToZ => unturned(connector.frame),
                Unturn::XToZ => unturned_x(connector.frame),
            }
            .ok_or("its frame does not turn back")?;
            self.connector(connector, frame)
                .ok_or("its connector names no pick")
        };
        let joint = Joint {
            connectors: [connector(0)?, connector(1)?],
            kind,
            alignment: joint.sense.map(|sense| match sense {
                DesignJointFrameSense::Aligned => Alignment::Aligned,
                DesignJointFrameSense::Opposed => Alignment::Opposed,
            }),
            native_options,
            source_settings,
        };
        Ok(FeatureOperation::Joint(Box::new(joint)))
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
                Ok::<_, String>(Picked {
                    target: PickTarget::Feature(feature.clone()),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Selection {
            at: Anchor::Current,
            picks: Picks::Named(Members::new(picks)?),
            native: None,
        })
    }

    /// A connector on `connector`'s operand at `frame`: a joint origin's
    /// frame datum, a frame on an occurrence moved by `frame`, or the native
    /// operand at `frame`. The frame is in the coordinates of the document at
    /// the end of the operand's path; an occurrence path that goes below the
    /// occurrences the document holds ends in their native keys. A `Root`
    /// operand lies in `home`, or in its datum feature's own definition, and
    /// its pick reaches that definition from `owner`; that of an archive member
    /// lies in the member only where nothing states an owner. An external
    /// document's placement is not one occurrence's, so its frame states no
    /// resolved value.
    fn connector(&self, connector: &Connector, frame: Transform) -> Option<JointConnector> {
        let operand = &connector.operand;
        let pick = |target, context, native| Picked {
            target,
            context,
            native,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        };
        let member_root = connector.member_root.as_ref();
        let (pick, after, resolved) = match (&operand.container, member_root) {
            (OperandContainer::Root, _) | (_, Some(_)) => {
                let root = self.root(member_root);
                let datum = self.datum(operand, member_root.unwrap_or(root));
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
                    Err(()) => Some(PickContext::Definition(DefinitionRef {
                        definition: home.clone(),
                        configuration: None,
                    })),
                };
                (pick(target, context, native), Vec::new(), true)
            }
            (OperandContainer::Occurrence { .. }, None) => {
                let (occurrence, below) = self.inputs.places.reach(operand)?;
                (
                    pick(
                        PickTarget::Component,
                        Some(self.context(&occurrence, &below)?),
                        Some(native_name([operand.object.as_str()])?),
                    ),
                    vec![PostStep::Fixed(frame)],
                    true,
                )
            }
            (OperandContainer::External { .. }, None) => (
                pick(
                    PickTarget::Native { within: None },
                    None,
                    Some(native_name(stored_parts(operand))?),
                ),
                vec![PostStep::Fixed(frame)],
                false,
            ),
        };
        Some(JointConnector::Frame(Construction {
            inputs: vec![input(pick)?],
            after,
            solution: None,
            mode: None,
            resolved: if resolved {
                FrameValue::from_transform(&frame)
            } else {
                None
            },
            resolved_in: BTreeMap::new(),
        }))
    }

    /// The rigid group of the as-built scope `joint` names: the occurrences
    /// its joints connect, with each member's locator frame and each
    /// unresolved member as native options.
    fn rigid_group(&self, joint: &ScopeJoint) -> Result<RigidGroup, &'static str> {
        let connectors = self.placed(joint);
        let mut members = BTreeSet::new();
        let mut native_options = NativeOptions::new();
        let additional = self.inputs.source(joint).additional_members;
        let mut seen = BTreeSet::new();
        for (index, (member_joint, connector)) in connectors.into_iter().enumerate() {
            let ordinal = if index < 2 || additional.is_empty() {
                index
            } else {
                let Some(ordinal) = crate::ids::assembly_group_member(&joint.id, &member_joint.id)
                    .filter(|ordinal| (2..2 + additional.len()).contains(ordinal))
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
            let ordinal = index + 2;
            if seen.contains(&ordinal) {
                continue;
            }
            let Some(path) = locator.qualifier.occurrence_path() else {
                continue;
            };
            let listing = path
                .occurrence_guids()
                .iter()
                .map(|key| key.value.as_str())
                .collect::<Vec<_>>()
                .join("/");
            if let Some(frame) =
                crate::design::components::neutral_affine(locator.frame.transform.rows())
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
        if let JointForm::Fixed { angle, offset, .. } = &joint.form {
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
            source_settings: NativeOptions::new(),
        })
    }
}

/// The freedoms a joint leaves, from its motion record's codes (§6.7, the
/// Fusion row).
#[derive(Clone, PartialEq, Debug)]
enum Freedom {
    Rigid,
    Rotation(FrameAxis),
    Translation(FrameAxis),
    Cylindrical(FrameAxis),
    PinSlot { axis: FrameAxis, slide: FrameAxis },
    Planar(FrameAxis),
    Ball,
    Native(NonBlankString),
}

/// What one freedom code of a motion record leaves free.
#[derive(Clone, Copy, PartialEq, Debug)]
enum FreeAxis {
    Rotation(FrameAxis),
    Translation(FrameAxis),
    /// The pitch, yaw, or roll of a ball joint. The motion record does not
    /// state its direction.
    Ball,
}

impl FreeAxis {
    fn of(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::Rotation(FrameAxis::X),
            1 => Self::Rotation(FrameAxis::Y),
            2 => Self::Rotation(FrameAxis::Z),
            3..=5 => Self::Ball,
            6 => Self::Translation(FrameAxis::X),
            7 => Self::Translation(FrameAxis::Y),
            8 => Self::Translation(FrameAxis::Z),
            _ => return None,
        })
    }
}

impl Freedom {
    /// The freedom of a motion's codes.
    fn of(motion: &DesignJointMotion) -> Self {
        use FreeAxis::{Rotation, Translation};
        let codes = freedom_codes(motion);
        let axes = codes
            .iter()
            .map(|code| FreeAxis::of(*code))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        match (axes.as_slice(), codes.as_slice()) {
            (_, codes) if motion.lanes_malformed => Self::Native(nonblank_literal!(
                "f3d:freedom:malformed:{}",
                codes
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            (_, []) => Self::Rigid,
            ([Rotation(axis)], _) => Self::Rotation(*axis),
            ([Translation(axis)], _) => Self::Translation(*axis),
            ([Rotation(axis), Translation(slide)], _) if axis == slide => Self::Cylindrical(*axis),
            ([Rotation(axis), Translation(slide)], _) => Self::PinSlot {
                axis: *axis,
                slide: *slide,
            },
            ([Rotation(axis), Translation(first), Translation(second)], _)
                if axis != first && axis != second && first != second =>
            {
                Self::Planar(*axis)
            }
            (_, [3, 4, 5]) => Self::Ball,
            (_, codes) => Self::Native(nonblank_literal!(
                "f3d:freedom:{}",
                codes
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )),
        }
    }

    fn motion(&self) -> JointMotion {
        match self {
            Self::Rigid => JointMotion::Rigid,
            Self::Rotation(axis) => JointMotion::Revolute { axis: *axis },
            Self::Translation(axis) => JointMotion::Slider { axis: *axis },
            Self::Cylindrical(axis) => JointMotion::Cylindrical { axis: *axis },
            Self::PinSlot { axis, slide } => JointMotion::PinSlot {
                axis: *axis,
                slide: *slide,
            },
            Self::Planar(axis) => JointMotion::Planar { axis: *axis },
            Self::Ball => JointMotion::Ball,
            Self::Native(name) => JointMotion::Native(name.clone()),
        }
    }
}

/// The freedom of the motion record that binds to a joint's scope, else the
/// freedom its form states: a joint with no motion record is
/// rigid.
fn freedom(form: &JointForm, motion: Option<&DesignJointMotion>) -> Freedom {
    match (motion, form) {
        (Some(motion), _) => Freedom::of(motion),
        (None, JointForm::Revolute { .. }) => Freedom::Rotation(FrameAxis::Z),
        (None, JointForm::Slider { .. }) => Freedom::Translation(FrameAxis::Z),
        (None, _) => Freedom::Rigid,
    }
}

fn freedom_codes(motion: &DesignJointMotion) -> Vec<u32> {
    motion
        .freedoms
        .iter()
        .map(|freedom| freedom.value)
        .collect()
}

/// The stored displacement of the second connector: the offsets and the
/// angle the joint's form states, zero where it states none.
fn offset(form: &JointForm) -> JointOffset {
    let length = |value: FiniteReal| Length::new(value.get()).map(Dimension::Literal);
    let angle = |value: FiniteReal| Angle::new(value.get()).map(Dimension::Literal);
    let zero = FiniteReal::ZERO;
    let ([x, y, z], rotation) = match form {
        JointForm::Fixed { angle, offset, .. } => (*offset, *angle),
        JointForm::Revolute { angle } => ([zero; 3], *angle),
        JointForm::Slider { offset } => (*offset, zero),
        JointForm::Cylindrical { angle, offset } => (*offset, *angle),
        JointForm::Ball => ([zero; 3], zero),
        JointForm::Gears { .. } | JointForm::RackPinion { .. } => {
            return JointOffset {
                x: None,
                y: None,
                z: None,
                angle: None,
            }
        }
    };
    JointOffset {
        x: length(x),
        y: length(y),
        z: length(z),
        angle: angle(rotation),
    }
}

/// Whether a freedom of `motion` has no lane that gives its range, and
/// `operation` states no range on its axis from another source.
fn leaves_a_range_unread(motion: &DesignJointMotion, operation: &FeatureOperation) -> bool {
    let limits = match operation {
        FeatureOperation::Joint(design) => match &design.kind {
            JointKind::Motion { limits, .. } => limits.as_slice(),
            _ => &[],
        },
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
    // The limits after the first self-reference are those of a sole freedom.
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

/// The limit lane of the one freedom of `motion`.
fn sole_lane(motion: &DesignJointMotion) -> Option<&DesignJointLimitLanes> {
    match motion.lanes.as_slice() {
        [] => motion.limits.as_ref(),
        [lane] => lane.as_ref(),
        _ => None,
    }
}

/// Whether a freedom of `motion` is a rotation whose range is stated from the
/// joint record, and the motion record of one of its occurrences stores another
/// maximum. The range of a sole rotation stays native where the first motion
/// record stores it.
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

/// Whether an expression drives a freedom of `motion`, in one of its
/// occurrences.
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

/// State the value of each driven freedom of `motion` as a native option.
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
/// `source_settings` (§6.7, Kinds).
fn limits(
    form: &JointForm,
    motion: Option<&DesignJointMotion>,
    freedom: &Freedom,
    native_options: &mut NativeOptions,
    source_settings: &mut NativeOptions,
) -> Vec<AxisLimits> {
    let codes = motion.map(freedom_codes).unwrap_or_default();
    let mut entries = Vec::new();
    match motion {
        Some(motion) if codes.len() > 1 && motion.lanes.len() == codes.len() => {
            for (code, lanes) in codes.iter().zip(&motion.lanes) {
                let Some(lanes) = lanes else {
                    continue;
                };
                let axis = FreeAxis::of(*code).filter(|_| !matches!(freedom, Freedom::Native(_)));
                let prefix = format!("freedom_{code}_");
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
            let axis = match freedom {
                Freedom::Rotation(axis) => Some(FreeAxis::Rotation(*axis)),
                Freedom::Translation(axis) => Some(FreeAxis::Translation(*axis)),
                _ => None,
            };
            if let Some(lanes) = sole_lane(motion) {
                entries.extend(lane_limits(
                    axis,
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
    if let JointForm::Fixed {
        limits:
            Some(ScopeLimits {
                kind,
                minimum,
                maximum,
            }),
        ..
    } = form
    {
        let (quantity, fits) = match kind {
            DesignAssemblyLimitKind::Angular => (
                FreeAxis::Rotation(FrameAxis::Z),
                matches!(freedom, Freedom::Rotation(_)),
            ),
            DesignAssemblyLimitKind::Linear => (
                FreeAxis::Translation(FrameAxis::Z),
                matches!(freedom, Freedom::Translation(_)),
            ),
        };
        let range = (minimum.get(), maximum.get());
        let bounded = entries.iter().any(|entry| match entry {
            AxisLimits::Rotation { limits, .. } => limits.is_some(),
            AxisLimits::Translation { limits, .. } => limits.is_some(),
        });
        if fits && !bounded {
            let rest = entries.pop();
            entries.extend(match (freedom, rest) {
                (Freedom::Rotation(axis), rest) => axis_limits(
                    FreeAxis::Rotation(*axis),
                    Some(range),
                    match rest {
                        Some(AxisLimits::Rotation {
                            rest: Some(Dimension::Literal(rest)),
                            ..
                        }) => Some(rest.get()),
                        _ => None,
                    },
                ),
                (Freedom::Translation(axis), rest) => axis_limits(
                    FreeAxis::Translation(*axis),
                    Some(range),
                    match rest {
                        Some(AxisLimits::Translation {
                            rest: Some(Dimension::Literal(rest)),
                            ..
                        }) => Some(rest.get()),
                        _ => None,
                    },
                ),
                _ => None,
            });
        } else {
            insert_quantity(native_options, "scope_limit_minimum", quantity, range.0);
            insert_quantity(native_options, "scope_limit_maximum", quantity, range.1);
        }
    }
    entries
}

/// The limits and rest that one lane states on `axis`, in radians or
/// millimetres. The names of its native values start with `prefix`.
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

/// The entry of `axis` with its range and rest in radians or millimetres,
/// when it states either.
fn axis_limits(
    axis: FreeAxis,
    bounds: Option<(f64, f64)>,
    rest: Option<f64>,
) -> Option<AxisLimits> {
    match axis {
        FreeAxis::Rotation(axis) => {
            let limits = bounds.and_then(|(min, max)| axis_bounds(min, max, Angle::new));
            let rest = rest.and_then(Angle::new).map(Dimension::Literal);
            (limits.is_some() || rest.is_some()).then_some(AxisLimits::Rotation {
                axis,
                limits,
                rest,
            })
        }
        FreeAxis::Translation(axis) => {
            let limits = bounds.and_then(|(min, max)| axis_bounds(min, max, Length::new));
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

fn axis_bounds<Q>(min: f64, max: f64, value: impl Fn(f64) -> Option<Q>) -> Option<Bounds<Q>> {
    let min = value(min).map(Dimension::Literal);
    let max = value(max).map(Dimension::Literal);
    (min.is_some() || max.is_some()).then_some(Bounds { min, max })
}

/// How the scope joint turned its connector frames, for the freedom axis to
/// lie on their z axis.
#[derive(Clone, Copy)]
enum Unturn {
    None,
    /// The y axis became the z axis.
    YToZ,
    /// The x axis became the z axis.
    XToZ,
}

/// The frame as stored, from the frame an assembly joint turned so that
/// its x axis became its z axis (axes (y, z, x)).
fn unturned_x(frame: Transform) -> Option<Transform> {
    let mut rows = frame.affine_rows();
    for row in &mut rows {
        let (turned_x, turned_y, turned_z) = (row[0], row[1], row[2]);
        row[0] = turned_z;
        row[1] = turned_x;
        row[2] = turned_y;
    }
    Transform::affine(rows)
}

/// The frame as stored, from the frame an assembly joint turned so that
/// its y axis became its z axis (axes (x, -z, y)).
fn unturned(frame: Transform) -> Option<Transform> {
    let mut rows = frame.affine_rows();
    for row in &mut rows {
        let (turned_y, turned_z) = (row[1], row[2]);
        row[1] = turned_z;
        row[2] = -turned_y;
    }
    Transform::affine(rows)
}

/// The affine rows of a frame, row by row, as text.
fn rows(frame: &Transform) -> String {
    frame
        .affine_rows()
        .iter()
        .flatten()
        .map(f64::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The occurrences of a path, outermost first, as text.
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

/// A construction input that coincides with the whole of `pick`.
fn input(pick: Picked) -> Option<ConstructionInput> {
    Some(ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Current,
            picks: Picks::Named(Members::new(vec![pick]).ok()?),
            native: None,
        })),
        value: None,
        reversed: None,
    })
}

/// Every stored value of an operand, outermost first: its occurrence or its
/// external document's identity, its object, and the native keys below them.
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

/// A native name of `parts` joined by `/`.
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

/// Insert `value` as a quantity of `axis`: an angle for a rotation, a length
/// for a translation.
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
