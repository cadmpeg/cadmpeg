// SPDX-License-Identifier: Apache-2.0
//! Browser-ordered feature history of one `PmDc` segment.
//!
//! A model root owns one feature label. That label's participant list is the
//! ordered top level of the browser tree. Wrapper nodes own labels
//! whose participants are nested nodes. A feature label lists the sketches
//! the feature consumes; those sketches precede the feature in the history.
//! A work plane, axis, point, or coordinate system occupies its browser
//! position like a feature. The label of a work item lists the work geometry
//! it is built from; those precede it. The origin folder is a wrapper node:
//! its label lists the work geometry it holds.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{
    FeatureInventory, PmDcFeature, PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeatureTerminator,
    PmDcPatternFeature, PmDcWorkPlane,
};
use crate::design::scope::{root_role, BrepSegmentName, BrepSegmentRole, PmDcModelRoot};
use crate::design::DesignInventory;
use crate::record_identity::RecordIdentity;

/// Content-header flag bit of a suppressed feature or sketch record.
pub(crate) const SUPPRESSED_FLAG: u32 = 0x0000_0004;

/// Content-header flag bit of a shown work-plane, work-axis, or work-point record.
pub(crate) const SHOWN_FLAG: u32 = 0x0000_4000;

/// Kind of a record that occupies a history position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryNodeKind {
    Feature,
    Pattern,
    Sketch,
    WorkPlane,
    WorkAxis,
    WorkPoint,
    /// A user coordinate system.
    WorkFrame,
}

/// The folder that holds a work-geometry record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkGeometryHolder {
    /// A work item of the user, listed at the top or inside a feature.
    User,
    /// The document's own planes, axes, and point, held by the origin folder.
    OriginFolder,
    /// An item of a user coordinate system.
    CoordinateSystem,
}

/// Position and state of one record in the browser history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HistoryPlacement {
    pub(crate) ordinal: u64,
    pub(crate) kind: HistoryNodeKind,
    pub(crate) below_end_of_part: bool,
    pub(crate) model_history: bool,
    pub(crate) model_root: u32,
    /// The folder that holds a work-geometry record.
    pub(crate) holder: WorkGeometryHolder,
}

/// Ordered history placements keyed by record ordinal in one segment.
#[derive(Debug, Default)]
pub(crate) struct History {
    pub(super) placements: HashMap<u32, HistoryPlacement>,
    pub(super) order: Vec<u32>,
    pub(super) next_ordinal: u64,
}

impl History {
    pub(crate) fn placement(&self, ordinal: u32) -> Option<HistoryPlacement> {
        self.placements.get(&ordinal).copied()
    }

    /// The placement of a seed that the pattern or mirror at `consumer` can
    /// repeat: a feature or a pattern that stands earlier in the history.
    pub(crate) fn seed(
        &self,
        ordinal: u32,
        consumer: HistoryPlacement,
    ) -> Option<HistoryPlacement> {
        self.placement(ordinal).filter(|seed| {
            matches!(
                seed.kind,
                HistoryNodeKind::Feature | HistoryNodeKind::Pattern
            ) && seed.ordinal < consumer.ordinal
        })
    }
}

struct Walk<'a, 'b> {
    ctx: &'b DecodeContext<'a>,
    labels: &'b HashMap<u32, &'b PmDcFeatureLabel>,
    kinds: &'b HashMap<u32, Kind>,
    /// The work-geometry records the origin folder holds.
    origin_members: &'b HashSet<u32>,
    /// The work-geometry records a user coordinate system holds.
    coordinate_system_members: &'b HashSet<u32>,
    visited: HashSet<u32>,
    history: History,
    model_root: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Node(HistoryNodeKind),
    EndOfPart,
}

/// Build the browser history of `token` from its model roots.
///
/// The segment must have exactly one document model root; otherwise it has
/// no history. The document model root is walked first, then the
/// flat-pattern model roots in record order. A root whose B-rep segment does
/// not resolve, or that does not own exactly one label, contributes no history.
pub(super) fn build(
    ctx: &DecodeContext<'_>,
    token: &str,
    inventory: &FeatureInventory,
    design: &DesignInventory,
    sketches: &[crate::sketch::PmDcSketch],
    spatial_sketches: &[crate::sketch::spatial::Record],
) -> Result<History, CodecError> {
    build_records(
        ctx,
        token,
        &HistoryRecords {
            features: &inventory.features,
            patterns: &inventory.pattern_features,
            labels: &inventory.labels,
            terminators: &inventory.terminators,
            sketches,
            spatial_sketches,
            work_planes: &inventory.work_planes,
            properties: &inventory.properties,
            origin_folders: &inventory.origin_folders,
            user_coordinate_systems: &inventory.user_coordinate_systems,
            roots: &design.model_roots,
            segments: &design.brep_segments,
        },
    )
}

pub(crate) struct HistoryRecords<'a> {
    pub(crate) features: &'a [PmDcFeature],
    pub(crate) patterns: &'a [PmDcPatternFeature],
    pub(crate) labels: &'a [PmDcFeatureLabel],
    pub(crate) terminators: &'a [PmDcFeatureTerminator],
    pub(crate) sketches: &'a [crate::sketch::PmDcSketch],
    pub(crate) spatial_sketches: &'a [crate::sketch::spatial::Record],
    pub(crate) work_planes: &'a [PmDcWorkPlane],
    /// The feature properties, among them the work axis and work point records.
    pub(crate) properties: &'a [PmDcFeatureProperty],
    /// The origin folders of the segment.
    pub(crate) origin_folders: &'a [RecordIdentity],
    /// The user coordinate systems of the segment.
    pub(crate) user_coordinate_systems: &'a [RecordIdentity],
    pub(crate) roots: &'a [PmDcModelRoot],
    pub(crate) segments: &'a [BrepSegmentName],
}

pub(crate) fn build_records(
    ctx: &DecodeContext<'_>,
    token: &str,
    records: &HistoryRecords<'_>,
) -> Result<History, CodecError> {
    let mut roots = records
        .roots
        .iter()
        .filter(|root| root.identity.segment_token.as_str() == token)
        .filter_map(|root| Some((root_role(root, records.segments)?, root)))
        .collect::<Vec<_>>();
    if roots
        .iter()
        .filter(|(role, _)| *role == BrepSegmentRole::Document)
        .count()
        != 1
    {
        return Ok(History::default());
    }
    roots.sort_unstable_by_key(|(role, root)| {
        (
            *role != BrepSegmentRole::Document,
            root.identity.record_ordinal,
        )
    });
    let mut labels = HashMap::new();
    let mut duplicate_owners = HashSet::new();
    for label in records
        .labels
        .iter()
        .filter(|label| label.identity.segment_token.as_str() == token)
    {
        let Some(owner) = label.header.owner.record_ordinal() else {
            continue;
        };
        if labels.insert(owner, label).is_some() {
            duplicate_owners.insert(owner);
        }
    }
    for owner in &duplicate_owners {
        labels.remove(owner);
    }
    let mut kinds = HashMap::new();
    let mut add_kind = |ordinal: u32, kind: Kind| {
        kinds.insert(ordinal, kind);
    };
    for record in records
        .features
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(
            record.identity.record_ordinal,
            Kind::Node(HistoryNodeKind::Feature),
        );
    }
    for record in records
        .patterns
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(
            record.identity.record_ordinal,
            Kind::Node(HistoryNodeKind::Pattern),
        );
    }
    for record in records
        .sketches
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(
            record.identity.record_ordinal,
            Kind::Node(HistoryNodeKind::Sketch),
        );
    }
    for record in records
        .spatial_sketches
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(
            record.identity.record_ordinal,
            Kind::Node(HistoryNodeKind::Sketch),
        );
    }
    for record in records
        .work_planes
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(
            record.identity.record_ordinal,
            Kind::Node(HistoryNodeKind::WorkPlane),
        );
    }
    for record in records
        .properties
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        let kind = match &record.kind {
            super::PmDcFeaturePropertyKind::WorkAxis { .. } => HistoryNodeKind::WorkAxis,
            super::PmDcFeaturePropertyKind::WorkPoint { .. } => HistoryNodeKind::WorkPoint,
            _ => continue,
        };
        add_kind(record.identity.record_ordinal, Kind::Node(kind));
    }
    for record in records
        .user_coordinate_systems
        .iter()
        .filter(|record| record.segment_token.as_str() == token)
    {
        add_kind(
            record.record_ordinal,
            Kind::Node(HistoryNodeKind::WorkFrame),
        );
    }
    for record in records
        .terminators
        .iter()
        .filter(|record| record.identity.segment_token.as_str() == token)
    {
        add_kind(record.identity.record_ordinal, Kind::EndOfPart);
    }
    // The work-geometry records the origin folder and each user coordinate
    // system hold are theirs wherever else a label lists them.
    let mut origin_members = HashSet::new();
    let mut coordinate_system_members = HashSet::new();
    for (folders, members) in [
        (records.origin_folders, &mut origin_members),
        (
            records.user_coordinate_systems,
            &mut coordinate_system_members,
        ),
    ] {
        for folder in folders
            .iter()
            .filter(|record| record.segment_token.as_str() == token)
        {
            if let Some(label) = labels.get(&folder.record_ordinal) {
                members.extend(
                    label
                        .participants
                        .references()
                        .iter()
                        .filter_map(|reference| reference.record_ordinal()),
                );
            }
        }
    }
    let mut walk = Walk {
        ctx,
        labels: &labels,
        kinds: &kinds,
        origin_members: &origin_members,
        coordinate_system_members: &coordinate_system_members,
        visited: HashSet::new(),
        history: History {
            next_ordinal: 1,
            ..History::default()
        },
        model_root: 0,
    };
    for (role, root) in roots {
        let Some(label) = labels.get(&root.identity.record_ordinal) else {
            continue;
        };
        let model = role == BrepSegmentRole::Document;
        walk.model_root = root.identity.record_ordinal;
        let members = label
            .participants
            .references()
            .iter()
            .filter_map(|reference| reference.record_ordinal())
            .collect::<Vec<_>>();
        walk.members(&members, 0, model, &mut false)?;
    }
    Ok(walk.history)
}

/// Whether a history node of `consumer` kind consumes a label participant of
/// `member` kind. A feature or pattern consumes its sketches. A work plane,
/// axis, point, or coordinate system also consumes the work geometry it is
/// built from; a work item listed only in another work item's label takes its
/// position before that item.
fn consumes(consumer: HistoryNodeKind, member: Option<Kind>) -> bool {
    match member {
        Some(Kind::Node(HistoryNodeKind::Sketch)) => true,
        Some(Kind::Node(
            HistoryNodeKind::WorkPlane | HistoryNodeKind::WorkAxis | HistoryNodeKind::WorkPoint,
        )) => matches!(
            consumer,
            HistoryNodeKind::WorkPlane
                | HistoryNodeKind::WorkAxis
                | HistoryNodeKind::WorkPoint
                | HistoryNodeKind::WorkFrame
        ),
        _ => false,
    }
}

impl Walk<'_, '_> {
    fn members(
        &mut self,
        members: &[u32],
        depth: usize,
        model: bool,
        below: &mut bool,
    ) -> Result<(), CodecError> {
        let _depth = self.ctx.enter_nested("walk Inventor feature history")?;
        for &member in members {
            if !self.visited.insert(member) {
                continue;
            }
            match self.kinds.get(&member).copied() {
                Some(Kind::EndOfPart) => {
                    if depth == 0 {
                        *below = true;
                    }
                }
                Some(Kind::Node(kind)) => {
                    if kind != HistoryNodeKind::Sketch {
                        let consumed = self
                            .labels
                            .get(&member)
                            .map(|label| {
                                label
                                    .participants
                                    .references()
                                    .iter()
                                    .filter_map(|reference| reference.record_ordinal())
                                    .filter(|ordinal| {
                                        consumes(kind, self.kinds.get(ordinal).copied())
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let mut nested_below = *below;
                        self.members(&consumed, depth + 1, model, &mut nested_below)?;
                    }
                    self.place(member, kind, *below, model)?;
                }
                None => {
                    let Some(label) = self.labels.get(&member) else {
                        continue;
                    };
                    let nested = label
                        .participants
                        .references()
                        .iter()
                        .filter_map(|reference| reference.record_ordinal())
                        .collect::<Vec<_>>();
                    let mut nested_below = *below;
                    self.members(&nested, depth + 1, model, &mut nested_below)?;
                }
            }
        }
        Ok(())
    }

    fn place(
        &mut self,
        member: u32,
        kind: HistoryNodeKind,
        below_end_of_part: bool,
        model_history: bool,
    ) -> Result<(), CodecError> {
        let ordinal = self.history.next_ordinal;
        self.history.next_ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor feature history ordinal overflows"))?;
        let holder = if self.origin_members.contains(&member) {
            WorkGeometryHolder::OriginFolder
        } else if self.coordinate_system_members.contains(&member) {
            WorkGeometryHolder::CoordinateSystem
        } else {
            WorkGeometryHolder::User
        };
        self.history.placements.insert(
            member,
            HistoryPlacement {
                ordinal,
                kind,
                below_end_of_part,
                model_history,
                model_root: self.model_root,
                holder,
            },
        );
        self.history.order.push(member);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
