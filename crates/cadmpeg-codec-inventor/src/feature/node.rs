// SPDX-License-Identifier: Apache-2.0
//! The nodes of the model history, in the form their records state them.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::units::FinitePoint3;

use super::history::WorkGeometryHolder;
use super::operation::{Operation, Operations};
use crate::design::scope::{
    model_feature_id, root_role, BrepSegmentName, BrepSegmentRole, PmDcModelRoot,
};
use crate::label::PmDcFeatureLabel;
use crate::record_identity::RecordIdentity;
use crate::sketch::read::SketchReads;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) id: FeatureId,
    pub(crate) record: String,
    pub(crate) ordinal: u64,
    pub(crate) name: Option<String>,
    pub(crate) suppressed: Option<bool>,
    pub(crate) placed: bool,
    pub(crate) below_end: bool,
    pub(crate) flat_pattern: bool,
    pub(crate) holder: WorkGeometryHolder,
    pub(crate) inputs: Vec<FeatureId>,
    pub(crate) shown: Option<bool>,
    pub(crate) kind: NodeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NodeKind {
    Feature(String),
    Sketch,
    WorkPlane(Option<PlaneValue>),
    WorkAxis(Option<AxisValue>),
    WorkPoint(Option<FinitePoint3>),
    WorkFrame(Option<FrameValue>),
    FlatPattern,
}

impl Node {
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
            id: crate::record_identity::history_feature_id(identity)?,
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

    pub(crate) fn active(&self) -> bool {
        self.placed && self.suppressed != Some(true) && !self.below_end
    }

    pub(super) fn is_of(&self, class: crate::label::ClassId) -> bool {
        matches!(&self.kind, NodeKind::Feature(family)
            if *family == super::native_kind(Some(class)))
    }

    pub(crate) fn operation<'a>(&self, operations: &'a Operations) -> Option<&'a Operation> {
        operations.get(&self.record)
    }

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

#[derive(Clone, Copy)]
pub(crate) struct Nodes<'a> {
    pub(crate) nodes: &'a [Node],
    pub(crate) operations: &'a Operations,
}

impl<'a> Nodes<'a> {
    pub(crate) const EMPTY: Self = Self {
        nodes: &[],
        operations: &super::operation::NO_OPERATIONS,
    };

    pub(crate) fn native(self) -> impl Iterator<Item = (&'a Node, &'a str)> {
        self.nodes
            .iter()
            .filter_map(move |node| Some((node, node.native(self.operations)?)))
    }

    pub(crate) fn stated(self) -> impl Iterator<Item = (&'a Node, &'a Operation)> {
        self.nodes
            .iter()
            .filter_map(move |node| Some((node, node.operation(self.operations)?)))
    }
}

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
        let owner = crate::record_identity::history_feature_id(&record.identity).ok()?;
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

pub(crate) fn project_model_nodes(
    ctx: &DecodeContext<'_>,
    roots: &[PmDcModelRoot],
    segments: &[BrepSegmentName],
    first_ordinal: u64,
) -> Result<Vec<Node>, CodecError> {
    let mut document_roots = HashMap::<&str, usize>::new();
    for root in roots {
        if root_role(root, segments) == Some(BrepSegmentRole::Document) {
            *document_roots
                .entry(root.identity.segment_token.as_str())
                .or_default() += 1;
        }
    }
    let mut nodes = Vec::new();
    let mut ordinal = first_ordinal;
    for root in roots {
        if root_role(root, segments) != Some(BrepSegmentRole::FlatPattern)
            || document_roots.get(root.identity.segment_token.as_str()) != Some(&1)
        {
            continue;
        }
        ctx.charge_entities(1, "project Inventor flat-pattern feature")?;
        nodes.push(Node {
            id: model_feature_id(root)?,
            record: root.id(),
            ordinal,
            name: None,
            suppressed: None,
            placed: false,
            below_end: false,
            flat_pattern: true,
            holder: WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::FlatPattern,
        });
        ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor feature ordinal overflows"))?;
    }
    Ok(nodes)
}
