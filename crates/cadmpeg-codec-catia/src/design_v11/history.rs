// SPDX-License-Identifier: Apache-2.0
//! The part's bodies, its sets, its own group, and their member features
//! (§5.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchConstraint};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::SketchId;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::operations::{self, Stated};
use super::tree::{BooleanTools, Evidence, Item, Set, SetKind, Tree};
use super::{classes, sketches};
use crate::ids::neutral_history_id;
use crate::loss::{identity_statement, CatiaLossCode};
use crate::operation::{Operation, Record as OperationRecord, ToolBody};
use crate::sketch::record::{ConstraintRecord, SketchFrame, SketchRecord};

/// Push the part's containers and their member features, and return the
/// scope's roots: the part's group first, then its sets in list order.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    tree: Option<&Tree<'_>>,
    sketches: &[SketchRecord],
    constraints: &[ConstraintRecord],
    operations: &[OperationRecord],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ContainerId>, CodecError> {
    let legacy = ir
        .model
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<BTreeMap<_, _>>();
    let sketch_records = sketches
        .iter()
        .map(|sketch| (&sketch.id, sketch))
        .collect::<BTreeMap<_, _>>();
    let operation_records = operations
        .iter()
        .map(|record| (&record.id, record))
        .collect::<BTreeMap<_, _>>();
    let mut stated = Statements {
        ctx,
        sketch_records: &sketch_records,
        operation_records: &operation_records,
        constraint_records: constraints,
        current: tree.and_then(|tree| tree.current.value()),
        tools: tree.map(|tree| &tree.tools),
        rollback_stated: false,
        restated: BTreeSet::new(),
        features: Vec::new(),
        containers: Vec::new(),
        sketches: Vec::new(),
        constraints: Vec::new(),
        charges: Charges::default(),
    };
    let mut group = BTreeSet::new();
    let mut sets = Vec::new();
    if let Some(tree) = tree {
        for item in &tree.group {
            group.insert(stated.item(tree.graph_offset, item, &Anchor::Current)?);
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
    for feature in legacy.values() {
        if stated.restated.contains(&feature.id) {
            continue;
        }
        ungrouped.push(feature.id.as_str().to_owned());
        let (operation, native_ref) = match stated.operation_records.get(&feature.id) {
            Some(record) => (record.operation.clone(), record.native_ref.clone()),
            None => (Operation::Unread, feature.native_ref.clone()),
        };
        group.insert(stated.state_feature(
            feature.id.clone(),
            &operation,
            native_ref,
            &Anchor::Current,
        )?);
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
        constraints,
        ..
    } = stated;
    ir.design.features.extend(features);
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.containers.extend(containers);
    ir.design.containers.sort_by(|a, b| a.id().cmp(b.id()));
    ir.design.sketches.extend(sketches);
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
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
                "sketch(es) are stated without their entities, which the decoder does not read",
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
    /// Sketches the decoder admitted, by id.
    sketch_records: &'l BTreeMap<&'l SketchId, &'l SketchRecord>,
    /// Operations the decoder admitted, by feature id.
    operation_records: &'l BTreeMap<&'l FeatureId, &'l OperationRecord>,
    /// Constraints the decoder admitted for those sketches.
    constraint_records: &'l [ConstraintRecord],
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
    constraints: Vec<SketchConstraint<Planar>>,
    charges: Charges,
}

impl Statements<'_, '_> {
    fn set(&mut self, graph_offset: u64, set: &Set<'_>) -> Result<ContainerId, CodecError> {
        let id = design_container_id(&set.container.id)?;
        if set.kind == SetKind::KindUnread {
            let mut members = BTreeSet::new();
            for item in &set.members {
                members.insert(self.item(graph_offset, item, &Anchor::Current)?);
            }
            self.charges.sets.push(format!(
                "{} ({})",
                set.container.object_record, set.container.class.name
            ));
            self.ctx
                .charge_entities(1, "project a CATIA geometrical set")?;
            self.containers.push(Container::Unordered {
                id: id.clone(),
                kind: UnorderedKind::GeometricalSet,
                members,
            });
            return Ok(id);
        }
        let mut members = Vec::with_capacity(set.members.len());
        let mut in_work = None;
        for item in &set.members {
            if Some(item.entity_id()) == self.current {
                in_work = Some(members.len());
            }
            members.push(self.item(graph_offset, item, &Anchor::Input)?);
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
            id: id.clone(),
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback,
            placement: None,
        });
        Ok(id)
    }

    /// The member for one listed item; `at` anchors the selections of a
    /// feature in the container that lists it (§5.8).
    fn item(
        &mut self,
        graph_offset: u64,
        item: &Item<'_>,
        at: &Anchor,
    ) -> Result<Member, CodecError> {
        let (member, class) = match item {
            Item::Set(set) => return Ok(Member::Container(self.set(graph_offset, set)?)),
            Item::Feature { member, class } => (member, Some(*class)),
            Item::Unread { member, .. } => (member, None),
        };
        let id = member_feature_id(graph_offset, member.entity_id)?;
        if let Some(record) = self.operation_records.get(&id) {
            return self.state_feature(id, &record.operation, record.native_ref.clone(), at);
        }
        let native_ref = member
            .target
            .as_ref()
            .map(|target| target.object_record.clone());
        let operation = self.tree_operation(item, class, member, native_ref.as_ref(), at)?;
        self.state_feature(id, &operation, native_ref, at)
    }

    /// The operation a tree item states when the decoder admitted no record
    /// for it. The class, and a Boolean's tool, are that record.
    fn tree_operation(
        &mut self,
        item: &Item<'_>,
        class: Option<&str>,
        member: &crate::native::feature_tree::CatiaFeatureMember,
        native_ref: Option<&String>,
        at: &Anchor,
    ) -> Result<Operation, CodecError> {
        Ok(match class.map(|class| (class, classes::family(class))) {
            Some((class, Some(OperationFamily::Combine))) => {
                let tool = self.tools.and_then(|tools| tools.get(&member.entity_id));
                match (classes::boolean_op(class), tool, at) {
                    (Some(op), Some(Ok(tool)), Anchor::Input) => Operation::Combine {
                        op,
                        tool: Some(ToolBody {
                            object_record: tool.object_record.clone(),
                            container: design_container_id(&tool.id)?,
                        }),
                    },
                    (Some(op), tool, _) => {
                        let reason = match tool {
                            Some(Err(reason)) => reason,
                            Some(Ok(_)) => "the feature has no ordered target body",
                            None => "the feature has no readable operand record",
                        };
                        self.charges
                            .boolean_tools
                            .push(format!("entity {} ({reason})", member.entity_id));
                        Operation::Combine { op, tool: None }
                    }
                    (None, _, _) => Operation::Native {
                        class: class.to_owned(),
                    },
                }
            }
            Some((_, Some(family))) => Operation::Family { family },
            Some((class, None)) => Operation::Native {
                class: class.to_owned(),
            },
            None => {
                if let Item::Unread { reason, .. } = item {
                    self.charges.members.push(format!(
                        "{} ({reason})",
                        native_ref
                            .cloned()
                            .unwrap_or_else(|| format!("entity {}", member.entity_id))
                    ));
                }
                Operation::Unread
            }
        })
    }

    /// State `operation` as the feature `id`, and the sketch and constraints
    /// a sketch operation owns.
    fn state_feature(
        &mut self,
        id: FeatureId,
        operation: &Operation,
        native_ref: Option<String>,
        at: &Anchor,
    ) -> Result<Member, CodecError> {
        self.ctx.charge_entities(1, "project a CATIA feature")?;
        self.restated.insert(id.clone());
        let mut stated = operations::design(operation, at.clone())?;
        if let Operation::Sketch { sketch } = operation {
            if let Some(record) = self.sketch_records.get(sketch).copied() {
                let sketch_id = record.id.clone();
                self.ctx.charge_entities(1, "project a CATIA sketch")?;
                self.sketches.push(sketches::sketch(
                    sketch_id.clone(),
                    record.feature.clone(),
                    record.native_ref.clone(),
                    record.frame.and_then(SketchFrame::design),
                    at.clone(),
                ));
                self.charges.sketches.push(sketch_id.as_str().to_owned());
                for record in self
                    .constraint_records
                    .iter()
                    .filter(|item| item.sketch == sketch_id)
                {
                    self.ctx
                        .charge_entities(1, "project a CATIA sketch constraint")?;
                    self.constraints
                        .push(sketches::constraint(record, at.clone())?);
                }
            } else {
                stated = Stated {
                    operation: FeatureOperation::unresolved(OperationFamily::Sketch),
                    unstated: Some(Unstated::Members),
                };
            }
        }
        self.features.push(feature(id.clone(), stated, native_ref));
        Ok(Member::Feature(id))
    }
}

fn feature(id: FeatureId, stated: Stated, native_ref: Option<String>) -> Feature {
    Feature {
        unstated: stated.unstated,
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: stated.operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        native_ref,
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
