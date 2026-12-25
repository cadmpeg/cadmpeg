// SPDX-License-Identifier: Apache-2.0
//! The nodes of the model history, in the form their records state them.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::units::FinitePoint3;

use super::history::WorkGeometryHolder;
use super::operation::{Operation, Operations};
use super::PmDcFeatureLabel;
use crate::record_identity::RecordIdentity;
use crate::sketch::read::SketchReads;

/// One node of a model's history.
///
/// `record` is the native record the node states. A feature record whose
/// operands are read also has an [`Operation`] under that id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) id: FeatureId,
    pub(crate) record: String,
    /// Place in the history.
    pub(crate) ordinal: u64,
    pub(crate) name: Option<String>,
    /// The record's own suppression flag. `None` when the record has none.
    pub(crate) suppressed: Option<bool>,
    /// The record has a place in the browser history.
    pub(crate) placed: bool,
    /// The node is below the browser's end-of-part mark.
    pub(crate) below_end: bool,
    /// The node belongs to the flat pattern, not to the folded model.
    pub(crate) flat_pattern: bool,
    /// The folder that holds a work-geometry node.
    pub(crate) holder: WorkGeometryHolder,
    /// The datum features this work item's label lists as the work geometry
    /// it is built from. Empty for every other node.
    pub(crate) inputs: Vec<FeatureId>,
    /// The shown state of a work-plane, work-axis, or work-point record,
    /// from its content-header flag. `None` for every other node.
    pub(crate) shown: Option<bool>,
    pub(crate) kind: NodeKind,
}

/// What a history node is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NodeKind {
    /// A feature or pattern record, with the native family of its label class.
    Feature(String),
    Sketch,
    /// A browser work plane. `None` when the stored axes are not orthonormal.
    WorkPlane(Option<PlaneValue>),
    /// A browser work axis. `None` when the stored span admits no direction.
    WorkAxis(Option<AxisValue>),
    /// A browser work point. `None` when the stored origin is not finite.
    WorkPoint(Option<FinitePoint3>),
    /// A user coordinate system. `None` when its stored axes admit no frame.
    WorkFrame(Option<FrameValue>),
    /// The flat-pattern model of a sheet-metal part.
    FlatPattern,
}

impl Node {
    /// The node of `record` before the history places it.
    pub(super) fn new(
        identity: &RecordIdentity,
        record: String,
        flags: u32,
        label: Option<&PmDcFeatureLabel>,
        kind: NodeKind,
    ) -> Result<Self, CodecError> {
        let shown = matches!(
            &kind,
            NodeKind::WorkPlane(_) | NodeKind::WorkAxis(_) | NodeKind::WorkPoint(_)
        )
        .then(|| flags & super::history::SHOWN_FLAG != 0);
        Ok(Self {
            id: super::history_feature_id(identity)?,
            record,
            ordinal: label.map_or(0, |label| u64::from(label.index)),
            name: label.and_then(|label| label.name()).map(str::to_owned),
            suppressed: Some(flags & super::history::SUPPRESSED_FLAG != 0),
            placed: false,
            below_end: false,
            flat_pattern: false,
            holder: WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown,
            kind,
        })
    }

    /// A feature or pattern node, with the native family of `label`.
    pub(super) fn feature(
        identity: &RecordIdentity,
        record: String,
        flags: u32,
        label: Option<&PmDcFeatureLabel>,
    ) -> Result<Self, CodecError> {
        let family = super::native_kind(label.map(|label| label.class_id()));
        Self::new(
            identity,
            record,
            flags,
            label,
            NodeKind::Feature(family.into_owned()),
        )
    }

    /// Whether the node has a place above the end-of-part mark and is not
    /// suppressed.
    pub(crate) fn active(&self) -> bool {
        self.placed && self.suppressed != Some(true) && !self.below_end
    }

    /// Whether the node is a feature of the label class `class`.
    pub(super) fn is_of(&self, class: super::ClassId) -> bool {
        matches!(&self.kind, NodeKind::Feature(family)
            if *family == super::native_kind(Some(class)))
    }

    /// The operation read from the node's record.
    pub(crate) fn operation<'a>(&self, operations: &'a Operations) -> Option<&'a Operation> {
        operations.get(&self.record)
    }

    /// The native family of a node whose record states no typed operation,
    /// sketch or plane.
    pub(crate) fn native(&self, operations: &Operations) -> Option<&str> {
        if self.operation(operations).is_some() {
            return None;
        }
        match &self.kind {
            NodeKind::Feature(family) if family == super::FLAT_PATTERN_DEFINITION_KIND => None,
            NodeKind::Feature(family) => Some(family),
            NodeKind::WorkPlane(None) => Some(super::work_plane::NATIVE_KIND),
            NodeKind::WorkAxis(None) => Some(super::work_geometry::AXIS_NATIVE_KIND),
            NodeKind::WorkPoint(None) => Some(super::work_geometry::POINT_NATIVE_KIND),
            NodeKind::WorkFrame(None) => Some(super::work_geometry::FRAME_NATIVE_KIND),
            NodeKind::FlatPattern
            | NodeKind::Sketch
            | NodeKind::WorkPlane(Some(_))
            | NodeKind::WorkAxis(Some(_))
            | NodeKind::WorkPoint(Some(_))
            | NodeKind::WorkFrame(Some(_)) => None,
        }
    }
}

/// The history nodes of a part and the operations read from their records.
#[derive(Clone, Copy)]
pub(crate) struct Nodes<'a> {
    pub(crate) nodes: &'a [Node],
    pub(crate) operations: &'a Operations,
}

impl<'a> Nodes<'a> {
    /// A part without a history.
    pub(crate) const EMPTY: Self = Self {
        nodes: &[],
        operations: &super::operation::NO_OPERATIONS,
    };

    /// The nodes that stay native, with their families.
    pub(crate) fn native(self) -> impl Iterator<Item = (&'a Node, &'a str)> {
        self.nodes
            .iter()
            .filter_map(move |node| Some((node, node.native(self.operations)?)))
    }

    /// The nodes whose operands are read, with their operations.
    pub(crate) fn stated(self) -> impl Iterator<Item = (&'a Node, &'a Operation)> {
        self.nodes
            .iter()
            .filter_map(move |node| Some((node, node.operation(self.operations)?)))
    }
}

/// Adds a node to `nodes` for each sketch whose owner has none. The browser
/// history does not name such a sketch, and a sketch without a source record
/// gets no node.
pub(crate) fn state_unlisted_sketches(
    ctx: &DecodeContext<'_>,
    nodes: &mut Vec<Node>,
    planar: &SketchReads,
    spatial: &[crate::sketch::spatial::Record],
) -> Result<(), CodecError> {
    let mut named = nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<BTreeSet<_>>();
    let planar = planar
        .sketches
        .iter()
        .chain(&planar.partial_sketches)
        .filter_map(|sketch| {
            let record = sketch.native_ref.clone()?;
            Some((sketch.owner.clone(), record, sketch.name.clone()))
        });
    let spatial = spatial.iter().filter_map(|record| {
        let owner = super::history_feature_id(&record.identity).ok()?;
        Some((owner, record.id(), None))
    });
    for (id, record, name) in planar.chain(spatial) {
        if !named.insert(id.clone()) {
            continue;
        }
        ctx.charge_entities(1, "project Inventor history feature")?;
        nodes.push(Node {
            id,
            record,
            ordinal: 0,
            name,
            suppressed: None,
            placed: false,
            below_end: false,
            flat_pattern: false,
            holder: WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Sketch,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_node_states_the_suppression_flag_of_its_record() {
        let record = crate::feature::tests::test_feature(7, 0, &[]);
        for (flags, suppressed) in [(0, false), (super::super::history::SUPPRESSED_FLAG, true)] {
            let node = Node::feature(&record.identity, record.id(), flags, None).expect("node");
            assert_eq!(node.suppressed, Some(suppressed));
        }
    }

    #[test]
    fn a_work_item_node_states_the_shown_flag_of_its_record() {
        let record = crate::feature::tests::test_feature(7, 0, &[]);
        for (flags, shown) in [
            (0, Some(false)),
            (super::super::history::SHOWN_FLAG, Some(true)),
        ] {
            let node = Node::new(
                &record.identity,
                record.id(),
                flags,
                None,
                NodeKind::WorkAxis(None),
            )
            .expect("node");
            assert_eq!(node.shown, shown);
            assert!(node.inputs.is_empty());
        }
        let sketch = Node::new(
            &record.identity,
            record.id(),
            super::super::history::SHOWN_FLAG,
            None,
            NodeKind::Sketch,
        )
        .expect("node");
        assert_eq!(sketch.shown, None);
    }
}
