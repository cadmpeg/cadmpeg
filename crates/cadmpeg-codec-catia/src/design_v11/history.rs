// SPDX-License-Identifier: Apache-2.0
//! The part's bodies, its sets, its own group, and their member features
//! (§5.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::body::{Template, TemplateInstance};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, Derivation, EntityDefinition, EntityForm, EntityRole, Operand, Planar, Sketch,
    SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::binding;
use super::dimensions::FeatureFacts;
use super::operands::is_stateless;
use super::operations::{self, Stated};
use super::selections::{self, Home, Homes, Place, Reach};
use super::tree::{BooleanTools, Evidence, Item, Set, SetKind, Tree};
use super::{is_inactive_bypass, sketches, Records, StaleRecords};
use crate::classes;
use crate::ids::neutral_container_id;
use crate::loss::CatiaLossCode;
use crate::native::member_feature_id;
use crate::native::named_records::NamedRecords;
use crate::operation::{Operation, Pick, Record as OperationRecord, ToolBody};
use crate::sketch_record::{ConstraintRecord, SketchRecord};

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    tree: Option<&Tree<'_>>,
    records: &Records<'_, '_>,
    facts: &BTreeMap<FeatureId, FeatureFacts>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ContainerId>, CodecError> {
    let operation_records = records
        .operations
        .iter()
        .map(|record| (&record.id, record))
        .collect::<BTreeMap<_, _>>();
    let mut hole_sections = BTreeMap::new();
    let mut section_features = BTreeSet::new();
    if let Some(tree) = tree {
        for (&section, &hole) in &tree.hole_sections {
            let section_id = member_feature_id(tree.graph_offset, section)?;
            let hole_id = member_feature_id(tree.graph_offset, hole)?;
            section_features.insert(section_id.clone());
            hole_sections.insert(hole_id, section_id);
        }
    }
    let nested = tree.map_or_else(
        || Ok(Nested::default()),
        |tree| Nested::new(tree, &operation_records, facts, &section_features),
    )?;
    let homes = homes(tree, records, &nested)?;
    let mut stated = Statements {
        ctx,
        named: records.named,
        stale: records.stale,
        nested: &nested,
        homes: &homes,
        hole_sections: &hole_sections,
        operation_records: &operation_records,
        constraint_records: records.constraints,
        facts,
        current: tree.and_then(|tree| tree.current.value()),
        tools: tree.map(|tree| &tree.tools),
        in_work_stated: false,
        restated: BTreeSet::new(),
        features: Vec::new(),
        containers: Vec::new(),
        sketches: Vec::new(),
        sketch_entities: Vec::new(),
        constraints: Vec::new(),
        charges: Charges::default(),
    };
    let mut group = BTreeSet::new();
    let mut sets = Vec::new();
    if let Some(tree) = tree {
        for item in &tree.group {
            group.insert(stated.item(
                tree.graph_offset,
                item,
                Place::Unordered { container: None },
            )?);
        }
        for set in &tree.sets {
            sets.push(stated.set(tree.graph_offset, set)?);
        }
        if !tree.unstated.is_empty() {
            let records = tree
                .unstated
                .iter()
                .map(|record| format!("{} ({})", record.record, record.reason))
                .collect::<Vec<_>>();
            losses.push(CatiaLossCode::DesignTreeRecordsUnstated.note(format!(
                "{} tree placement(s) are omitted: {}",
                records.len(),
                NamedCount::of(&records),
            )));
        }
        if !tree.unlisted.is_empty() {
            losses.push(CatiaLossCode::DesignSetsUnlisted.note(format!(
                "{} set(s) that no read list holds are stated as roots of the part's scope after its listed sets: {}",
                tree.unlisted.len(),
                NamedCount::of(&tree.unlisted),
            )));
        }
        if !tree.unread_lists.is_empty() {
            let records = tree
                .unread_lists
                .iter()
                .map(|record| (*record).to_owned())
                .collect::<Vec<_>>();
            losses.push(CatiaLossCode::DesignMemberListUnread.note(format!(
                "Feature-tree member lists are unread for these records: {}",
                NamedCount::of(&records),
            )));
        }
        match tree.current {
            Evidence::Read(current) if !stated.in_work_stated => {
                stated.charges.rollbacks.push(format!(
                    "the in-work object, entity {current}, is no member of a stated body and is no stated body or set"
                ));
            }
            Evidence::Unread => stated.charges.rollbacks.push(format!(
                "{} has an unread CurrentFeature field",
                tree.root.object_record
            )),
            Evidence::Absent | Evidence::Read(_) => {}
        }
    }
    let mut ungrouped = Vec::new();
    if let Some(tree) = tree {
        for item in &tree.nested {
            let place = Place::Unordered { container: None };
            let member = stated.item(tree.graph_offset, item, place)?;
            if let Member::Feature(feature) = &member {
                ungrouped.push(feature.as_str().to_owned());
            }
            group.insert(member);
        }
    }
    for record in operation_records.values().copied() {
        if stated.restated.contains(&record.id) {
            continue;
        }
        ungrouped.push(record.id.as_str().to_owned());
        group.insert(stated.record(record, Place::Unordered { container: None })?);
    }
    if !ungrouped.is_empty() {
        losses.push(CatiaLossCode::DesignFeaturesUngrouped.note(format!(
            "{} feature(s) that no stated set lists are members of the part's group: {}",
            ungrouped.len(),
            NamedCount::of(&ungrouped),
        )));
    }
    stated.charges.push_to(losses);
    let mut roots = Vec::new();
    if !group.is_empty() {
        ctx.charge_entities(1, "project the CATIA part group")?;
        let key = tree.map_or_else(
            || "root".to_owned(),
            |tree| format!("{:010}-{:010}", tree.graph_offset, tree.root.entity_id),
        );
        let id = ContainerId::mint(format!("catia:outer:feature-group#{key}"))
            .map_err(CodecError::malformed)?;
        roots.push(id.clone());
        stated.containers.push(Container::Unordered {
            name: None,
            id,
            kind: UnorderedKind::Group,
            members: group,
        });
    }
    roots.extend(sets);
    let Statements {
        features,
        containers,
        sketches,
        sketch_entities,
        constraints,
        ..
    } = stated;
    ir.design.features.extend(features);
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.containers.extend(containers);
    ir.design.containers.sort_by(|a, b| a.id().cmp(b.id()));
    ir.design.sketches.extend(sketches);
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.extend(sketch_entities);
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.extend(constraints);
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(roots)
}

#[derive(Default)]
struct Nested {
    before: BTreeMap<FeatureId, Vec<FeatureId>>,
    body: BTreeMap<FeatureId, ContainerId>,
    member_of: BTreeMap<FeatureId, FeatureId>,
    template_members: BTreeMap<FeatureId, Vec<FeatureId>>,
}

impl Nested {
    fn new(
        tree: &Tree<'_>,
        operation_records: &BTreeMap<&FeatureId, &OperationRecord>,
        facts: &BTreeMap<FeatureId, FeatureFacts>,
        section_features: &BTreeSet<FeatureId>,
    ) -> Result<Self, CodecError> {
        let sketches = owners(operation_records.values().copied());
        let mut listed = BTreeMap::new();
        list_homes(
            tree.graph_offset,
            &tree.group,
            &Home::Unordered(None),
            &mut listed,
            None,
        )?;
        for set in &tree.sets {
            set_homes(tree.graph_offset, set, &mut listed, None)?;
        }
        let mut nested = Self::default();
        for (&udf, members) in &tree.template_members {
            let instance = member_feature_id(tree.graph_offset, udf)?;
            let mut ids = Vec::with_capacity(members.len());
            for &member in members {
                let id = member_feature_id(tree.graph_offset, member)?;
                nested.member_of.insert(id.clone(), instance.clone());
                ids.push(id);
            }
            nested.template_members.insert(instance, ids);
        }
        let mut bodies = Vec::new();
        for set in &tree.sets {
            ordered_sets(set, &mut bodies);
        }
        for set in bodies {
            let body = neutral_container_id(&set.container.id)?;
            let mut passed = BTreeSet::new();
            for item in &set.members {
                let user = member_feature_id(tree.graph_offset, item.entity_id())?;
                let anchor = nested.member_of.get(&user).unwrap_or(&user);
                for sketch in facts
                    .get(&user)
                    .into_iter()
                    .flat_map(|facts| facts.operands.sketches())
                {
                    let Some(owner) = sketches.get(sketch) else {
                        continue;
                    };
                    if nested.member_of.contains_key(owner) || section_features.contains(owner) {
                        continue;
                    }
                    let moves = listed.get(owner).is_none_or(|home| {
                        *home == Home::Body(body.clone()) && !passed.contains(owner)
                    });
                    if moves && !nested.body.contains_key(owner) {
                        nested.body.insert(owner.clone(), body.clone());
                        nested
                            .before
                            .entry(anchor.clone())
                            .or_default()
                            .push(owner.clone());
                    }
                }
                passed.insert(user);
            }
        }
        Ok(nested)
    }
}

fn owners<'r>(
    records: impl IntoIterator<Item = &'r OperationRecord>,
) -> BTreeMap<SketchId, FeatureId> {
    records
        .into_iter()
        .filter_map(|record| match &record.operation {
            Operation::Sketch(sketch) => Some((sketch.id.clone(), record.id.clone())),
            _ => None,
        })
        .collect()
}

fn homes(
    tree: Option<&Tree<'_>>,
    records: &Records<'_, '_>,
    nested: &Nested,
) -> Result<Homes, CodecError> {
    let mut features = BTreeMap::new();
    let mut stateless = BTreeSet::new();
    if let Some(tree) = tree {
        list_homes(
            tree.graph_offset,
            &tree.group,
            &Home::Unordered(None),
            &mut features,
            Some(&mut stateless),
        )?;
        for set in &tree.sets {
            set_homes(tree.graph_offset, set, &mut features, Some(&mut stateless))?;
        }
        list_homes(
            tree.graph_offset,
            &tree.nested,
            &Home::Unordered(None),
            &mut features,
            Some(&mut stateless),
        )?;
    }
    for (sketch, body) in &nested.body {
        features.insert(sketch.clone(), Home::Body(body.clone()));
    }
    for record in records.operations {
        features
            .entry(record.id.clone())
            .or_insert(Home::Unordered(None));
        if is_stateless(&record.operation) {
            stateless.insert(record.id.clone());
        }
    }
    Ok(Homes {
        features,
        stateless,
        sketches: owners(records.operations),
    })
}

fn list_homes(
    graph_offset: u64,
    items: &[Item<'_>],
    home: &Home,
    homes: &mut BTreeMap<FeatureId, Home>,
    mut stateless: Option<&mut BTreeSet<FeatureId>>,
) -> Result<(), CodecError> {
    for item in items {
        match item {
            Item::Set(set) => set_homes(graph_offset, set, homes, stateless.as_deref_mut())?,
            Item::Feature { class, .. } => {
                let id = member_feature_id(graph_offset, item.entity_id())?;
                if let Some(stateless) = stateless.as_deref_mut() {
                    if is_stateless(&classes::operation(class)) {
                        stateless.insert(id.clone());
                    }
                }
                homes.insert(id, home.clone());
            }
            Item::Unread { .. } => {
                homes.insert(
                    member_feature_id(graph_offset, item.entity_id())?,
                    home.clone(),
                );
            }
        }
    }
    Ok(())
}

fn set_homes(
    graph_offset: u64,
    set: &Set<'_>,
    homes: &mut BTreeMap<FeatureId, Home>,
    stateless: Option<&mut BTreeSet<FeatureId>>,
) -> Result<(), CodecError> {
    let id = neutral_container_id(&set.container.id)?;
    let home = match set.kind {
        SetKind::Body => Home::Body(id),
        SetKind::Group | SetKind::KindUnread => Home::Unordered(Some(id)),
    };
    list_homes(graph_offset, &set.members, &home, homes, stateless)
}

fn ordered_sets<'s, 'a>(set: &'s Set<'a>, bodies: &mut Vec<&'s Set<'a>>) {
    if set.kind == SetKind::Body {
        bodies.push(set);
    }
    for item in &set.members {
        if let Item::Set(set) = item {
            ordered_sets(set, bodies);
        }
    }
}

#[derive(Default)]
struct Charges {
    members: Vec<String>,
    boolean_tools: Vec<String>,
    sets: Vec<String>,
    rollbacks: Vec<String>,
    sketches: Vec<String>,
    splines: Vec<String>,
    constraints: Vec<String>,
    /// Solid features stated as suppressed via `Activity` false and bypass.
    suppressed: Vec<String>,
    /// Type 32 constraints stated as `Fixed` without a confirming statement.
    fixed_constraints: Vec<String>,
    /// Features that state two values for one native option.
    repeated_options: Vec<String>,
}

impl Charges {
    fn push_to(self, losses: &mut Vec<LossNote>) {
        for (records, code, statement) in [
            (
                self.members,
                CatiaLossCode::DesignMembersUnread,
                "member(s) of the part's feature tree whose record is unread are stated as native placeholder features",
            ),
            (
                self.boolean_tools,
                CatiaLossCode::DesignBooleanToolUnread,
                "Boolean feature(s) are stated without their body tool",
            ),
            (
                self.repeated_options,
                CatiaLossCode::DesignOptionRepeated,
                "feature(s) store two values for one native option and state one of them",
            ),
            (
                self.sets,
                CatiaLossCode::DesignSetKindUnread,
                "set(s) whose kind (body, ordered geometrical set, or geometrical set) is unread are stated as unordered geometrical sets",
            ),
            (
                self.rollbacks,
                CatiaLossCode::DesignRollbackUnread,
                "in-work object position(s) are not stated by a rollback on a read member",
            ),
            (
                self.sketches,
                CatiaLossCode::DesignSketchEntitiesUnread,
                "sketch(es) are stated without an element of their roster, or with a projected element whose source, offset, or curve has no reading",
            ),
            (
                self.splines,
                CatiaLossCode::DesignSketchSplineConditionsUnread,
                "sketch spline(s) are stated through their fit points without the curve that their end conditions select",
            ),
            (
                self.constraints,
                CatiaLossCode::DesignSketchConstraintsUnstated,
                "sketch(es) still hold a ConstraintDYS record that did not transfer as a typed constraint",
            ),
            (
                self.suppressed,
                CatiaLossCode::DesignSuppressionAssumed,
                "solid feature(s) are stated as suppressed from Activity=false and a ResultOUT pass-through (DI-23)",
            ),
            (
                self.fixed_constraints,
                CatiaLossCode::DesignSketchFixedAssumed,
                "sketch constraint(s) of type 32 are stated as Fixed without a second statement in the file confirming the lock",
            ),
        ] {
            if !records.is_empty() {
                losses.push(code.note(format!(
                    "{} {statement}: {}",
                    records.len(),
                    NamedCount::of(&records),
                )));
            }
        }
    }
}

struct Statements<'c, 'l, 'n> {
    ctx: &'c DecodeContext<'c>,
    named: &'l NamedRecords<'n>,
    stale: &'l StaleRecords,
    operation_records: &'l BTreeMap<&'l FeatureId, &'l OperationRecord>,
    constraint_records: &'l [ConstraintRecord],
    facts: &'l BTreeMap<FeatureId, FeatureFacts>,
    nested: &'l Nested,
    homes: &'l Homes,
    hole_sections: &'l BTreeMap<FeatureId, FeatureId>,
    current: Option<u32>,
    tools: Option<&'l BooleanTools<'l>>,
    in_work_stated: bool,
    restated: BTreeSet<FeatureId>,
    features: Vec<Feature>,
    containers: Vec<Container>,
    sketches: Vec<Sketch>,
    sketch_entities: Vec<SketchEntity<Planar>>,
    constraints: Vec<SketchConstraint<Planar>>,
    charges: Charges,
}

impl Statements<'_, '_, '_> {
    fn set(&mut self, graph_offset: u64, set: &Set<'_>) -> Result<ContainerId, CodecError> {
        let id = neutral_container_id(&set.container.id)?;
        let kind = match set.kind {
            SetKind::Group => Some(UnorderedKind::Group),
            SetKind::KindUnread => {
                self.charges.sets.push(format!(
                    "{} ({})",
                    set.container.object_record, set.container.class.name
                ));
                Some(UnorderedKind::GeometricalSet)
            }
            SetKind::Body => None,
        };
        if let Some(kind) = kind {
            // A set in work builds each of its members, so no rollback states it.
            self.in_work_stated |= Some(set.container.entity_id) == self.current;
            let mut members = BTreeSet::new();
            for item in &set.members {
                let place = Place::Unordered {
                    container: Some(&id),
                };
                members.insert(self.item(graph_offset, item, place)?);
            }
            self.ctx
                .charge_entities(1, "project a CATIA geometrical set")?;
            self.containers.push(Container::Unordered {
                name: set.name.map(str::to_owned),
                id: id.clone(),
                kind,
                members,
            });
            return Ok(id);
        }
        let mut members = Vec::with_capacity(set.members.len());
        let nested = self.nested;
        let current = self
            .current
            .map(|entity_id| member_feature_id(graph_offset, entity_id))
            .transpose()?;
        let mut in_work = None;
        let mut first = set.opens_empty;
        for item in &set.members {
            let feature = member_feature_id(graph_offset, item.entity_id())?;
            for sketch in nested.before.get(&feature).into_iter().flatten() {
                if let Some(record) = self.operation_records.get(sketch).copied() {
                    let place = Place::Body {
                        container: &id,
                        before: &members,
                        first,
                    };
                    let member = self.record(record, place)?;
                    members.push(member);
                    if current.as_ref() == Some(sketch) {
                        in_work = Some(members.len());
                    }
                }
            }
            if !nested.body.contains_key(&feature) {
                if let (Item::Unread { member, .. }, Some(_)) =
                    (item, in_work.filter(|position| *position == members.len()))
                {
                    self.charges.rollbacks.push(format!(
                        "{} is before entity {}, whose record is unread",
                        set.container.object_record, member.entity_id
                    ));
                }
                let place = Place::Body {
                    container: &id,
                    before: &members,
                    first,
                };
                let member = self.item(graph_offset, item, place)?;
                first &= item.leaves_solid() || self.is_suppressed(item.object_record());
                members.push(member);
            }
            if current.as_ref() == Some(&feature)
                || (current.is_some() && nested.member_of.get(&feature) == current.as_ref())
            {
                in_work = Some(members.len());
            }
        }
        let rollback = if Some(set.container.entity_id) == self.current {
            Some(Rollback::End)
        } else {
            in_work.map(|position| {
                members
                    .get(position)
                    .cloned()
                    .map_or(Rollback::End, Rollback::Before)
            })
        };
        self.in_work_stated |= rollback.is_some();
        self.push_body(id, set.name, members, rollback)
    }

    /// Whether the feature of an object record passes the solid through (DI-23).
    fn is_suppressed(&self, object_record: Option<&str>) -> bool {
        object_record
            .and_then(|record| self.named.of_object(record))
            .is_some_and(|record| is_inactive_bypass(self.named, record))
    }

    fn push_body(
        &mut self,
        id: ContainerId,
        name: Option<&str>,
        members: Vec<Member>,
        rollback: Option<Rollback>,
    ) -> Result<ContainerId, CodecError> {
        self.ctx.charge_entities(1, "project a CATIA body")?;
        self.containers.push(Container::Ordered {
            name: name.map(str::to_owned),
            id: id.clone(),
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback,
            placement: None,
        });
        Ok(id)
    }

    fn item(
        &mut self,
        graph_offset: u64,
        item: &Item<'_>,
        place: Place<'_>,
    ) -> Result<Member, CodecError> {
        let entity_id = item.entity_id();
        let class = match item {
            Item::Set(set) => return Ok(Member::Container(self.set(graph_offset, set)?)),
            Item::Feature { class, .. } => Ok(*class),
            Item::Unread { reason, .. } => Err(*reason),
        };
        let id = member_feature_id(graph_offset, entity_id)?;
        if let Some(record) = self.operation_records.get(&id).copied() {
            return self.record(record, place);
        }
        let native_ref = item.object_record().map(str::to_owned);
        let operation = match class {
            Ok(class) => match classes::operation(class) {
                Operation::Boolean { kind, .. } => Operation::Boolean {
                    kind,
                    tool: self.boolean_tool(entity_id, &id, place)?,
                },
                operation => operation,
            },
            Err(reason) => {
                self.charges.members.push(format!(
                    "{} ({reason})",
                    native_ref
                        .clone()
                        .unwrap_or_else(|| format!("entity {entity_id}"))
                ));
                Operation::Unread
            }
        };
        let stated = operations::design(&operation, place, NativeOptions::new())?;
        self.push(id, stated, native_ref, place)
    }

    fn boolean_tool(
        &mut self,
        entity_id: u32,
        id: &FeatureId,
        place: Place<'_>,
    ) -> Result<Option<ToolBody>, CodecError> {
        let reason = match (self.tools.and_then(|tools| tools.get(&entity_id)), place) {
            (Some(Ok(tool)), Place::Body { .. }) => {
                return Ok(Some(ToolBody {
                    object_record: tool.object_record.clone(),
                    container: neutral_container_id(&tool.id)?,
                }))
            }
            (Some(Err(_)), _) if self.selects_tool(id) => return Ok(None),
            (Some(Err(reason)), _) => reason,
            (Some(Ok(_)), Place::Unordered { .. }) => "the feature has no ordered target body",
            (None, _) => "the feature has no readable operand record",
        };
        self.charges
            .boolean_tools
            .push(format!("entity {entity_id} ({reason})"));
        Ok(None)
    }

    fn selects_tool(&self, feature: &FeatureId) -> bool {
        self.facts
            .get(feature)
            .is_some_and(|facts| facts.operands.tool.is_some())
    }

    fn record(&mut self, record: &OperationRecord, place: Place<'_>) -> Result<Member, CodecError> {
        let options =
            selections::parents(record, place, |id| self.operation_records.get(id).copied())?;
        let stated = match &record.operation {
            Operation::Sketch(sketch) => {
                self.sketch(sketch, options, place, None)?;
                operations::design(&record.operation, place, NativeOptions::new())?
            }
            operation => operations::design(operation, place, options)?,
        };
        self.push(
            record.id.clone(),
            stated,
            Some(record.native_ref.clone()),
            place,
        )
    }

    fn sketch(
        &mut self,
        record: &SketchRecord,
        options: NativeOptions,
        place: Place<'_>,
        owner: Option<&FeatureId>,
    ) -> Result<(), CodecError> {
        self.ctx.charge_entities(1, "project a CATIA sketch")?;
        let operands = self.facts.get(&record.feature).map(|facts| &facts.operands);
        let support = operands.and_then(|operands| operands.support.as_ref());
        let reach = Reach {
            place,
            homes: self.homes,
        };
        let status = if self.stale.sketches.contains(&record.native_ref) {
            EvaluationStatus::Stale
        } else {
            EvaluationStatus::Current
        };
        self.sketches.push(sketches::sketch(
            record, owner, support, options, status, reach,
        )?);
        if record.unread_entities {
            self.charges.sketches.push(record.id.as_str().to_owned());
        }
        let mut fit_roles = BTreeMap::<_, Vec<_>>::new();
        for spline in &record.splines {
            for (index, fit) in spline.fits.iter().enumerate() {
                let index = u32::try_from(index)
                    .map_err(|_| CodecError::malformed("CATIA sketch spline fit index"))?;
                fit_roles.entry(fit).or_default().push(EntityRole {
                    of: spline.id.clone(),
                    role: DefiningRole::Fit(index),
                });
            }
        }
        let free = record.curves.iter().map(|curve| {
            (
                &curve.id,
                &curve.native_ref,
                EntityDefinition::Free(curve.curve.clone()),
                (curve.construction, curve.centerline),
                curve.roles.as_slice(),
            )
        });
        let splines = record.splines.iter().map(|spline| {
            (
                &spline.id,
                &spline.native_ref,
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(cadmpeg_core::nonblank_literal!(
                        "catia:2DSplineCurve"
                    ))),
                    solved: None,
                },
                (None, None),
                &[][..],
            )
        });
        let mut projections = Vec::with_capacity(record.projections.len());
        let mut unstated = BTreeSet::new();
        for element in &record.projections {
            let source = element
                .source
                .and_then(|source| operands?.sources.get(&source));
            let source = match source {
                Some(source) => reach.picks(&[Pick::Record(source.clone())])?,
                None if element.curve.is_some() => selections::unread(place.anchor()),
                None => {
                    unstated.insert(&element.id);
                    continue;
                }
            };
            let derivation = Derivation {
                piece: element.piece,
                ..Derivation::new(element.mode.clone(), source)
            };
            projections.push((
                &element.id,
                &element.native_ref,
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Derived(Box::new(derivation))),
                    solved: element.curve.clone(),
                },
                (element.construction, element.centerline),
                element.roles.as_slice(),
            ));
        }
        for (id, native_ref, definition, (construction, centerline), stored_roles) in
            free.chain(splines).chain(projections)
        {
            self.ctx
                .charge_entities(1, "project a CATIA sketch entity")?;
            let mut roles = fit_roles.remove(id).unwrap_or_default();
            roles.extend(stored_roles.iter().cloned());
            self.sketch_entities.push(SketchEntity {
                roles,
                construction,
                centerline,
                native_ref: native_record_id(native_ref.clone()),
                ..SketchEntity::new(id.clone(), record.id.clone(), definition)
            });
        }
        for point in &record.minted_points {
            self.ctx
                .charge_entities(1, "project a CATIA sketch entity")?;
            self.sketch_entities.push(point.clone());
        }
        self.charges.splines.extend(
            record
                .splines
                .iter()
                .map(|spline| spline.id.as_str().to_owned()),
        );
        let mut unstated_constraints = record.unstated_constraints;
        for constraint in self
            .constraint_records
            .iter()
            .filter(|constraint| constraint.sketch == record.id)
        {
            if names_one_of(&constraint.relation, &unstated) {
                unstated_constraints = true;
                continue;
            }
            self.ctx
                .charge_entities(1, "project a CATIA sketch constraint")?;
            if matches!(constraint.relation, SketchRelation::Fixed { .. }) {
                self.charges
                    .fixed_constraints
                    .push(constraint.id.as_str().to_owned());
            }
            self.constraints.push(sketches::constraint(constraint));
        }
        if unstated_constraints {
            self.charges.constraints.push(record.id.as_str().to_owned());
        }
        Ok(())
    }

    fn push(
        &mut self,
        id: FeatureId,
        stated: Stated,
        native_ref: Option<String>,
        place: Place<'_>,
    ) -> Result<Member, CodecError> {
        if let Some(section_feature) = BTreeMap::get(self.hole_sections, &id) {
            if let Some(section_record) =
                BTreeMap::get(self.operation_records, section_feature).copied()
            {
                if let Operation::Sketch(sketch) = &section_record.operation {
                    let operations = self.operation_records;
                    let section_options = selections::parents(section_record, place, |id| {
                        operations.get(id).copied()
                    })?;
                    self.sketch(sketch, section_options, place, Some(&id))?;
                    self.restated.insert(section_feature.clone());
                }
            }
        }
        self.ctx.charge_entities(1, "project a CATIA feature")?;
        self.restated.insert(id.clone());
        let suppressed = self.is_suppressed(native_ref.as_deref());
        let mut built = feature(
            id.clone(),
            stated,
            native_ref,
            suppressed,
            self.facts.get(&id),
            Reach {
                place,
                homes: self.homes,
            },
            &mut self.charges.repeated_options,
        )?;
        if suppressed {
            self.charges.suppressed.push(id.as_str().to_owned());
        }
        if let Some(members) = self.nested.template_members.get(&id) {
            match &mut built.definition.operation {
                FeatureOperation::TemplateInstance(instance) => {
                    instance.members.clone_from(members);
                }
                FeatureOperation::Unresolved {
                    family: OperationFamily::TemplateInstance,
                    native_options,
                    source_settings,
                } => {
                    let native_options = std::mem::take(native_options);
                    let source_settings = std::mem::take(source_settings);
                    built.definition.operation =
                        FeatureOperation::TemplateInstance(Box::new(TemplateInstance {
                            members: members.clone(),
                            native_options,
                            source_settings,
                            ..TemplateInstance::new(Template::new())
                        }));
                }
                _ => {}
            }
        }
        self.features.push(built);
        Ok(Member::Feature(id))
    }
}

/// Whether a relation that can relate an element without a curve relates one of
/// `entities`.
fn names_one_of(relation: &SketchRelation<Planar>, entities: &BTreeSet<&SketchEntityId>) -> bool {
    let named = |operand: &Operand<Planar>| match operand {
        Operand::Entity(id) => entities.contains(id),
        Operand::Frame(_) | Operand::Model(_) => false,
    };
    match relation {
        SketchRelation::Coincident { a, b } => named(a) || named(b),
        SketchRelation::Fixed { of } => named(of),
        _ => false,
    }
}

fn feature(
    id: FeatureId,
    mut stated: Stated,
    native_ref: Option<String>,
    suppressed: bool,
    facts: Option<&FeatureFacts>,
    reach: Reach<'_>,
    repeated_options: &mut Vec<String>,
) -> Result<Feature, CodecError> {
    let name = facts.and_then(|facts| facts.name.clone());
    if let Some(facts) = facts {
        if !binding::bind(&mut stated.operation, &facts.operands, reach)? {
            repeated_options.push(id.as_str().to_owned());
        }
        if let Some(definition) = &facts.operands.datum {
            stated.unstated = (!definition.complete).then_some(Unstated::Members);
        }
        if let (FeatureOperation::Combine(_), Some(_)) = (&stated.operation, &facts.operands.tool) {
            stated.unstated = None;
        }
    }
    Ok(Feature {
        unstated: stated.unstated,
        name,
        suppressed: suppressed.then_some(Dimension::Literal(true)),
        native_ref: native_ref.and_then(native_record_id),
        ..Feature::new(id, FeatureDefinition::new(stated.operation))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::options::NativeOptions;

    use super::super::operations::Stated;
    use super::{feature, Charges, FeatureFacts, Homes, Place, Reach};
    use crate::loss::CatiaLossCode;
    use crate::operation::shape::OptionValue;
    use crate::operation::Operands;

    #[test]
    fn two_values_for_one_option_are_charged() {
        let value = |stored| ("AnchorType".to_owned(), OptionValue::Integers(vec![stored]));
        let facts = FeatureFacts {
            name: None,
            parameters: Vec::new(),
            operands: Operands {
                options: vec![value(1), value(2)],
                ..Operands::default()
            },
        };
        let homes = Homes {
            features: BTreeMap::new(),
            stateless: BTreeSet::new(),
            sketches: BTreeMap::new(),
        };
        let mut charges = Charges::default();
        feature(
            FeatureId::mint("catia:design:feature#1").unwrap(),
            Stated {
                operation: FeatureOperation::Unresolved {
                    family: OperationFamily::TemplateInstance,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                },
                unstated: None,
            },
            None,
            false,
            Some(&facts),
            Reach {
                place: Place::Unordered { container: None },
                homes: &homes,
            },
            &mut charges.repeated_options,
        )
        .unwrap();
        let mut losses = Vec::new();
        charges.push_to(&mut losses);
        assert!(losses
            .iter()
            .any(|loss| loss.code == CatiaLossCode::DesignOptionRepeated.note("").code));
    }
}
