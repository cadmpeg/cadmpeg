// SPDX-License-Identifier: Apache-2.0
//! The external occurrences that keep the insertion frame of a compact legacy placement.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::loss::F3dLossCode;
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

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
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
