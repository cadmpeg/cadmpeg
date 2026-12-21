// SPDX-License-Identifier: Apache-2.0
//! The part's bodies, its sets, its own group, and their member features
//! (§5.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, Sketch, SketchConstraint, SketchEntity,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::dimensions::{self, FeatureFacts};
use super::operations::{self, Stated};
use super::selections::{self, Place};
use super::tree::{BooleanTools, Evidence, Item, Set, SetKind, Tree};
use super::{classes, sketches};
use crate::ids::neutral_history_id;
use crate::loss::{identity_statement, CatiaLossCode};
use crate::operation::{Operation, Record as OperationRecord, ToolBody};
use crate::sketch::record::{ConstraintRecord, SketchRecord};

/// Push the part's containers and their member features, and return the
/// scope's roots: the part's group first, then its sets in list order.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    tree: Option<&Tree<'_>>,
    constraints: &[ConstraintRecord],
    operations: &[OperationRecord],
    facts: &BTreeMap<FeatureId, FeatureFacts>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ContainerId>, CodecError> {
    let operation_records = operations
        .iter()
        .map(|record| (&record.id, record))
        .collect::<BTreeMap<_, _>>();
    let mut stated = Statements {
        ctx,
        operation_records: &operation_records,
        constraint_records: constraints,
        facts,
        current: tree.and_then(|tree| tree.current.value()),
        tools: tree.map(|tree| &tree.tools),
        rollback_stated: false,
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
            group.insert(stated.item(tree.graph_offset, item, Place::Unordered)?);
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
                identity_statement(&records),
            )));
        }
        if !tree.unlisted.is_empty() {
            losses.push(CatiaLossCode::DesignSetsUnlisted.note(format!(
                "{} set(s) that no read list holds are stated as roots of the part's scope after its listed sets: {}",
                tree.unlisted.len(),
                identity_statement(&tree.unlisted),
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
                identity_statement(&records),
            )));
        }
        match tree.current {
            Evidence::Read(current) if !stated.rollback_stated => {
                stated.charges.rollbacks.push(format!(
                    "the in-work object, entity {current}, is no member of a stated body and is no stated body"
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
    for record in operation_records.values().copied() {
        if stated.restated.contains(&record.id) {
            continue;
        }
        ungrouped.push(record.id.as_str().to_owned());
        group.insert(stated.record(record, Place::Unordered)?);
    }
    if !ungrouped.is_empty() {
        losses.push(CatiaLossCode::DesignFeaturesUngrouped.note(format!(
            "{} feature(s) that no stated set lists are members of the part's group: {}",
            ungrouped.len(),
            identity_statement(&ungrouped),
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

/// What the statements leave unread, one loss each.
#[derive(Default)]
struct Charges {
    /// Members kept in place whose record is unread.
    members: Vec<String>,
    boolean_tools: Vec<String>,
    /// Sets stated unordered because their kind is unread.
    sets: Vec<String>,
    /// In-work objects no stated rollback holds, and stated rollbacks
    /// before an unread member.
    rollbacks: Vec<String>,
    /// Sketches stated without their entities.
    sketches: Vec<String>,
    /// Sketches that still hold a `ConstraintDYS` record that did not transfer.
    constraints: Vec<String>,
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
                "sketch(es) are stated while construction, profile membership, or a roster curve stays unread",
            ),
            (
                self.constraints,
                CatiaLossCode::DesignSketchConstraintsUnstated,
                "sketch(es) still hold a ConstraintDYS record that did not transfer as a typed constraint",
            ),
        ] {
            if !records.is_empty() {
                losses.push(code.note(format!(
                    "{} {statement}: {}",
                    records.len(),
                    identity_statement(&records),
                )));
            }
        }
    }
}

struct Statements<'c, 'l> {
    ctx: &'c DecodeContext<'c>,
    /// Operations the decoder admitted, by feature id.
    operation_records: &'l BTreeMap<&'l FeatureId, &'l OperationRecord>,
    /// Constraints the decoder admitted for those sketches.
    constraint_records: &'l [ConstraintRecord],
    /// Suffix scalars and stored names, by feature identity.
    facts: &'l BTreeMap<FeatureId, FeatureFacts>,
    /// The in-work object's entity.
    current: Option<u32>,
    /// The tool set of each Boolean feature, by the Boolean's entity.
    tools: Option<&'l BooleanTools<'l>>,
    /// Whether a stated body's rollback holds the in-work object.
    rollback_stated: bool,
    restated: BTreeSet<FeatureId>,
    features: Vec<Feature>,
    containers: Vec<Container>,
    sketches: Vec<Sketch>,
    sketch_entities: Vec<SketchEntity<Planar>>,
    constraints: Vec<SketchConstraint<Planar>>,
    charges: Charges,
}

impl Statements<'_, '_> {
    fn set(&mut self, graph_offset: u64, set: &Set<'_>) -> Result<ContainerId, CodecError> {
        let id = design_container_id(&set.container.id)?;
        if set.kind == SetKind::KindUnread {
            let mut members = BTreeSet::new();
            for item in &set.members {
                members.insert(self.item(graph_offset, item, Place::Unordered)?);
            }
            self.charges.sets.push(format!(
                "{} ({})",
                set.container.object_record, set.container.class.name
            ));
            self.ctx
                .charge_entities(1, "project a CATIA geometrical set")?;
            self.containers.push(Container::Unordered {
                name: None,
                id: id.clone(),
                kind: UnorderedKind::GeometricalSet,
                members,
            });
            return Ok(id);
        }
        let mut members = Vec::with_capacity(set.members.len());
        let mut in_work = None;
        let mut first = set.opens_empty;
        for item in &set.members {
            if Some(item.entity_id()) == self.current {
                in_work = Some(members.len());
            }
            let place = Place::Body {
                container: &id,
                before: &members,
                first,
            };
            let member = self.item(graph_offset, item, place)?;
            first &= item.leaves_solid();
            members.push(member);
        }
        let rollback = if Some(set.container.entity_id) == self.current {
            Some(Rollback::End)
        } else {
            in_work.map(
                |index| match (set.members.get(index + 1), members.get(index + 1)) {
                    (Some(next), Some(member)) => {
                        if let Item::Unread { member: listed, .. } = next {
                            self.charges.rollbacks.push(format!(
                                "{} is before entity {}, whose record is unread",
                                set.container.object_record, listed.entity_id
                            ));
                        }
                        Rollback::Before(member.clone())
                    }
                    _ => Rollback::End,
                },
            )
        };
        self.rollback_stated |= rollback.is_some();
        self.ctx.charge_entities(1, "project a CATIA body")?;
        self.containers.push(Container::Ordered {
            name: None,
            id: id.clone(),
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback,
            placement: None,
        });
        Ok(id)
    }

    /// The member for one listed item, a feature of which sits at `place`.
    fn item(
        &mut self,
        graph_offset: u64,
        item: &Item<'_>,
        place: Place<'_>,
    ) -> Result<Member, CodecError> {
        let (member, class) = match item {
            Item::Set(set) => return Ok(Member::Container(self.set(graph_offset, set)?)),
            Item::Feature { member, class } => (member, Ok(*class)),
            Item::Unread { member, reason } => (member, Err(*reason)),
        };
        let id = member_feature_id(graph_offset, member.entity_id)?;
        if let Some(record) = self.operation_records.get(&id).copied() {
            return self.record(record, place);
        }
        let native_ref = member
            .target
            .as_ref()
            .map(|target| target.object_record.clone());
        let operation = match class {
            Ok(class) => match classes::operation(class) {
                Operation::Boolean { kind, .. } => Operation::Boolean {
                    kind,
                    tool: self.boolean_tool(member.entity_id, place)?,
                },
                operation => operation,
            },
            Err(reason) => {
                self.charges.members.push(format!(
                    "{} ({reason})",
                    native_ref
                        .clone()
                        .unwrap_or_else(|| format!("entity {}", member.entity_id))
                ));
                Operation::Unread
            }
        };
        let stated = operations::design(&operation, place, NativeOptions::new())?;
        self.push(id, stated, native_ref)
    }

    /// The body the Boolean `entity_id` absorbs, or the charge for it.
    fn boolean_tool(
        &mut self,
        entity_id: u32,
        place: Place<'_>,
    ) -> Result<Option<ToolBody>, CodecError> {
        let reason = match (self.tools.and_then(|tools| tools.get(&entity_id)), place) {
            (Some(Ok(tool)), Place::Body { .. }) => {
                return Ok(Some(ToolBody {
                    object_record: tool.object_record.clone(),
                    container: design_container_id(&tool.id)?,
                }))
            }
            (Some(Err(reason)), _) => reason,
            (Some(Ok(_)), Place::Unordered) => "the feature has no ordered target body",
            (None, _) => "the feature has no readable operand record",
        };
        self.charges
            .boolean_tools
            .push(format!("entity {entity_id} ({reason})"));
        Ok(None)
    }

    /// State the feature of an admitted record, and the sketch and
    /// constraints a sketch feature owns.
    fn record(&mut self, record: &OperationRecord, place: Place<'_>) -> Result<Member, CodecError> {
        let options =
            selections::parents(record, place, |id| self.operation_records.get(id).copied())?;
        let stated = match &record.operation {
            Operation::Sketch(sketch) => {
                self.sketch(sketch, options, &place.anchor())?;
                operations::design(&record.operation, place, NativeOptions::new())?
            }
            operation => operations::design(operation, place, options)?,
        };
        self.push(record.id.clone(), stated, Some(record.native_ref.clone()))
    }

    fn sketch(
        &mut self,
        record: &SketchRecord,
        options: NativeOptions,
        at: &Anchor,
    ) -> Result<(), CodecError> {
        self.ctx.charge_entities(1, "project a CATIA sketch")?;
        self.sketches
            .push(sketches::sketch(record, options, at.clone()));
        self.charges.sketches.push(record.id.as_str().to_owned());
        if record.unstated_constraints {
            self.charges.constraints.push(record.id.as_str().to_owned());
        }
        for curve in &record.curves {
            self.ctx
                .charge_entities(1, "project a CATIA sketch entity")?;
            self.sketch_entities.push(SketchEntity {
                id: curve.id.clone(),
                sketch: record.id.clone(),
                definition: EntityDefinition::Free(curve.curve.clone()),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: native_record_id(curve.native_ref.clone()),
            });
        }
        for constraint in self
            .constraint_records
            .iter()
            .filter(|constraint| constraint.sketch == record.id)
        {
            self.ctx
                .charge_entities(1, "project a CATIA sketch constraint")?;
            self.constraints
                .push(sketches::constraint(constraint, at.clone())?);
        }
        Ok(())
    }

    fn push(
        &mut self,
        id: FeatureId,
        stated: Stated,
        native_ref: Option<String>,
    ) -> Result<Member, CodecError> {
        self.ctx.charge_entities(1, "project a CATIA feature")?;
        self.restated.insert(id.clone());
        self.features
            .push(feature(id.clone(), stated, native_ref, self.facts.get(&id)));
        Ok(Member::Feature(id))
    }
}

fn feature(
    id: FeatureId,
    mut stated: Stated,
    native_ref: Option<String>,
    facts: Option<&FeatureFacts>,
) -> Feature {
    let name = facts.and_then(|facts| facts.name.clone());
    if let Some(facts) = facts {
        dimensions::bind(&mut stated.operation, facts);
    }
    Feature {
        unstated: stated.unstated,
        id,
        name,
        suppressed: None,
        definition: FeatureDefinition {
            operation: stated.operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_ref.and_then(native_record_id),
    }
}

/// The design identity of a native feature container.
///
/// The kind is `container` and the key is the native record's, so
/// `catia:outer:feature-container#{key}` and `catia:outer:container#{key}`
/// name different records. `Container` has no `native_ref`; the shared key
/// is how the native record is named.
fn design_container_id(native_id: &str) -> Result<ContainerId, CodecError> {
    neutral_history_id(native_id, &cadmpeg_ir::identity_component!("container"))
        .map(ContainerId::from)
}

/// The feature identity of a listed record: the identity the decoder gives
/// the design object of the record's entity.
pub(super) fn member_feature_id(
    graph_offset: u64,
    entity_id: u32,
) -> Result<FeatureId, CodecError> {
    neutral_history_id(
        &crate::native::design_object_id(graph_offset, entity_id),
        &cadmpeg_ir::identity_component!("feature"),
    )
    .map(FeatureId::from)
}
