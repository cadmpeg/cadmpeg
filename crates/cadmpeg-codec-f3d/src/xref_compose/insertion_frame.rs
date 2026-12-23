// SPDX-License-Identifier: Apache-2.0
//! The external occurrences that keep the insertion frame of a compact legacy placement.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use super::operation_pose::{self, POSED_ARENAS};
use crate::loss::F3dLossCode;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::xref::operation_pose::OperationPose;
use crate::xref::XrefTable;

/// The compact legacy placements of a model that place an occurrence at their
/// insertion frame before the pose passes.
#[derive(Debug, Default)]
pub(crate) struct InsertionFrames(Vec<InsertionFrame>);

/// One compact legacy placement.
#[derive(Debug)]
struct InsertionFrame {
    /// The native records of the references that it places.
    references: Vec<String>,
    /// The placement in the words of its loss.
    subject: String,
    /// Whether a direct operation table or a two-element component path names it.
    named: bool,
}

/// The transform of each instance of the placements before the pose passes.
pub(crate) type FrameTransforms = BTreeMap<OccurrenceId, Option<Transform>>;

impl InsertionFrames {
    /// The compact legacy placements of `table`. `at_current_pose` holds the
    /// projected occurrences that already stand at a stored pose.
    pub(crate) fn collect(table: &XrefTable, at_current_pose: &BTreeSet<OccurrenceId>) -> Self {
        let mut frames = BTreeMap::<(&str, u64), InsertionFrame>::new();
        for reference in &table.references {
            let Some(source) = reference
                .placement_source
                .as_ref()
                .filter(|source| crate::xref::stores_insertion_frame(&source.frame_bytes))
            else {
                continue;
            };
            let occurrence = crate::ids::neutral_xref_occurrence_id(
                reference.ordinal,
                reference.occurrence_ordinal,
            );
            if at_current_pose.contains(&occurrence) {
                continue;
            }
            let record = source.carrier_record_index;
            frames
                .entry((source.stream.as_str(), record))
                .or_insert_with(|| InsertionFrame {
                    references: Vec::new(),
                    subject: subject(
                        &table.message_name(reference.relative_path.as_str()),
                        Some(record),
                        &[reference.neutron_role.as_str()],
                    ),
                    named: !table
                        .unnamed_insertion_frames
                        .contains(&(source.stream.clone(), record)),
                })
                .references
                .push(reference.id.clone());
        }
        Self(frames.into_values().collect())
    }

    /// The placements of an archive member. `label` names the member in the
    /// losses, and `rescope` gives each record its identity in the archive.
    pub(crate) fn in_member(
        mut self,
        label: &str,
        rescope: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, CodecError> {
        for frame in &mut self.0 {
            for reference in &mut frame.references {
                *reference = rescope(reference)
                    .ok_or_else(|| CodecError::malformed("invalid F3Z reference identity"))?;
            }
            frame.subject = format!("xref {label}: {}", frame.subject);
        }
        Ok(self)
    }

    pub(crate) fn append(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }

    pub(crate) fn transforms(&self, model: &Model) -> FrameTransforms {
        let by_reference = self.by_reference();
        if by_reference.is_empty() {
            return FrameTransforms::new();
        }
        model
            .occurrences
            .iter()
            .filter(|occurrence| {
                let native_ref = occurrence.native_ref.as_ref().map(Identity::as_str);
                native_ref.is_some_and(|id| by_reference.contains_key(id))
            })
            .map(|occurrence| (occurrence.id.clone(), occurrence.transform))
            .collect()
    }

    /// Charges each placement with an instance that keeps the insertion frame:
    /// no pass added it to `posed`, and it has its transform of `before`. A
    /// placement without an instance is charged when no direct operation table
    /// and no two-element component path names it.
    pub(crate) fn charge(
        &self,
        model: &Model,
        before: &FrameTransforms,
        posed: &BTreeSet<OccurrenceId>,
        losses: &mut Vec<LossNote>,
    ) {
        let by_reference = self.by_reference();
        if by_reference.is_empty() {
            return;
        }
        let mut counts = self
            .0
            .iter()
            .map(|_| (0_usize, 0_usize))
            .collect::<Vec<_>>();
        for occurrence in &model.occurrences {
            let native_ref = occurrence.native_ref.as_ref().map(Identity::as_str);
            let Some((kept, placed)) = native_ref
                .and_then(|id| by_reference.get(id))
                .and_then(|&frame| counts.get_mut(frame))
            else {
                continue;
            };
            *placed += 1;
            let unmoved = before
                .get(&occurrence.id)
                .is_none_or(|transform| *transform == occurrence.transform);
            if unmoved && !posed.contains(&occurrence.id) {
                *kept += 1;
            }
        }
        for (frame, (kept, placed)) in self.0.iter().zip(counts) {
            if kept != 0 {
                losses.push(F3dLossCode::XrefPlacementPoseUnstated.note(format!(
                    "{}; it stores only the insertion frame, and {kept} of its {placed} placed instance(s) keep that frame as their pose because no operation table and no component path places them",
                    frame.subject
                )));
            } else if placed == 0 && !frame.named {
                losses.push(unplaced(&frame.subject));
            }
        }
    }

    /// Charges the placements of the derive source `ir` by the poses that the
    /// source states for its own occurrences. The archive places none of them,
    /// so `ir` keeps its occurrences and native records, and the losses of the
    /// pose passes describe no output.
    pub(crate) fn charge_derive_source(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut CadIr,
        joints: &[ScopeJoint],
        operations: &BTreeMap<String, OperationPose>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let occurrences = ir.model.occurrences.clone();
        let arenas = POSED_ARENAS.map(|name| {
            let native = ir.native.own(token)?;
            native.arenas().get(name).cloned()
        });
        let before = self.transforms(&ir.model);
        let mut joints = joints.to_vec();
        let mut unused = Vec::new();
        crate::decode::joint_descent::bind_standalone_joints(
            ctx,
            token,
            ir,
            &mut joints,
            &mut unused,
        )?;
        let tables = operation_pose::project_protected(
            ctx,
            token,
            ir,
            operations,
            &BTreeSet::new(),
            &mut unused,
        )?;
        let posed =
            super::own_path::place_with_rigid_groups(ctx, token, ir, &joints, tables, &mut unused)?;
        self.charge(&ir.model, &before, &posed, losses);
        ir.model.occurrences = occurrences;
        if let Some(native) = ir.native.own_get_mut(token) {
            for (name, records) in POSED_ARENAS.into_iter().zip(arenas) {
                if let (Some(arena), Some(records)) = (native.arenas_mut().get_mut(name), records) {
                    *arena = records;
                }
            }
        }
        Ok(())
    }

    /// The placement of the native record `reference` alone.
    #[cfg(test)]
    pub(crate) fn of_reference(reference: &str) -> Self {
        Self(
            [InsertionFrame {
                references: [reference.to_owned()].into(),
                subject: subject("part.f3d", Some(10), &["role"]),
                named: true,
            }]
            .into(),
        )
    }

    fn by_reference(&self) -> BTreeMap<&str, usize> {
        self.0
            .iter()
            .enumerate()
            .flat_map(|(position, frame)| {
                let references = frame.references.iter();
                references.map(move |reference| (reference.as_str(), position))
            })
            .collect()
    }
}

/// The loss of a compact legacy placement that places no occurrence.
pub(crate) fn unplaced_loss(target: &str, record: Option<u64>, roles: &[String]) -> LossNote {
    let roles = roles.iter().map(String::as_str).collect::<Vec<_>>();
    unplaced(&subject(target, record, &roles))
}

fn unplaced(subject: &str) -> LossNote {
    F3dLossCode::XrefPlacementPoseUnstated.note(format!(
        "{subject}; it stores only the insertion frame and places no occurrence, and neither a direct operation table nor a two-element component path states its pose"
    ))
}

fn subject(target: &str, record: Option<u64>, roles: &[&str]) -> String {
    format!(
        "external occurrence {target} has compact legacy placement carrier {record:?} for roles {roles:?}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFERENCE: &str = "f3d:xref:reference#0-occurrence-0";

    fn frames(named: bool) -> InsertionFrames {
        let mut frames = InsertionFrames::of_reference(REFERENCE);
        frames.0[0].named = named;
        frames
    }

    fn translated(x: f64) -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    }

    fn occurrence(key: &str, native_ref: &str, x: f64) -> cadmpeg_ir::products::Occurrence {
        let mut occurrence = cadmpeg_ir::products::Occurrence::new(
            OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap(),
            crate::xref::document_definition_id("part.f3d"),
            Some(translated(x)),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(native_ref.to_owned());
        occurrence
    }

    /// A model with the instances `a` and `b` of the reference.
    fn model() -> Model {
        Model {
            occurrences: [
                occurrence("a", REFERENCE, 1.0),
                occurrence("b", REFERENCE, 1.0),
                occurrence("c", "f3d:xref:reference#1-occurrence-0", 1.0),
            ]
            .into(),
            ..Model::default()
        }
    }

    fn charge(
        frames: &InsertionFrames,
        model: &Model,
        before: &FrameTransforms,
        posed: &BTreeSet<OccurrenceId>,
    ) -> Vec<String> {
        let mut losses = Vec::new();
        frames.charge(model, before, posed, &mut losses);
        for loss in &losses {
            assert_eq!(loss.code, F3dLossCode::XrefPlacementPoseUnstated.kind());
        }
        losses.into_iter().map(|loss| loss.message).collect()
    }

    #[test]
    fn an_instance_that_a_pass_places_does_not_keep_the_insertion_frame() {
        let model = model();
        let frames = frames(false);
        let before = frames.transforms(&model);
        assert_eq!(before.len(), 2);
        let id = |at: usize| model.occurrences[at].id.clone();
        for (posed, kept) in [
            (BTreeSet::new(), Some(2)),
            (BTreeSet::from([id(2)]), Some(2)),
            (BTreeSet::from([id(0)]), Some(1)),
            (BTreeSet::from([id(0), id(1)]), None),
        ] {
            let messages = charge(&frames, &model, &before, &posed);
            assert_eq!(messages.len(), usize::from(kept.is_some()));
            for message in messages {
                let count = format!("and {} of its 2 placed", kept.unwrap());
                assert!(message.contains(&count), "{message}");
            }
        }
    }

    #[test]
    fn an_instance_that_a_rigid_group_moves_does_not_keep_the_insertion_frame() {
        let mut model = model();
        // A table that names the placement does not place its instances.
        let frames = frames(true);
        let before = frames.transforms(&model);
        model.occurrences[0].transform = Some(translated(2.0));
        let messages = charge(&frames, &model, &before, &BTreeSet::new());
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("and 1 of its 2 placed"));
        model.occurrences[1].transform = Some(translated(2.0));
        assert!(charge(&frames, &model, &before, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_placement_without_an_instance_is_charged_when_nothing_names_it() {
        let empty = Model::default();
        let before = FrameTransforms::new();
        assert!(charge(&frames(true), &empty, &before, &BTreeSet::new()).is_empty());
        let messages = charge(&frames(false), &empty, &before, &BTreeSet::new());
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("places no occurrence"));
    }

    #[test]
    fn a_member_names_its_placements_by_its_own_records() {
        let member = frames(false)
            .in_member("member", |id| {
                id.strip_prefix("f3d:")
                    .map(|tail| format!("f3d:part@{tail}"))
            })
            .unwrap();
        let before = FrameTransforms::new();
        // The records of the archive root are not those of the member.
        let messages = charge(&member, &model(), &before, &BTreeSet::new());
        assert_eq!(messages.len(), 1);
        assert!(messages[0].starts_with("xref member: external occurrence part.f3d "));
        assert!(messages[0].contains("places no occurrence"));
        let scoped = Model {
            occurrences: [occurrence(
                "d",
                "f3d:part@xref:reference#0-occurrence-0",
                1.0,
            )]
            .into(),
            ..Model::default()
        };
        let messages = charge(&member, &scoped, &before, &BTreeSet::new());
        assert!(messages[0].contains("and 1 of its 1 placed"));
        assert!(frames(false).in_member("member", |_| None).is_err());
    }
}
