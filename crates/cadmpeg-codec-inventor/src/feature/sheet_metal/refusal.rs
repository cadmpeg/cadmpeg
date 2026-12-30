// SPDX-License-Identifier: Apache-2.0
//! The first check that keeps a sheet-metal plate in its native form.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum PlateRefusal {
    Members,
    Style,
    PropertyCount,
    StyleVersion,
    ReservedSlot,
    /// Slot 12 of a contour flange selects this many input edges.
    EdgeAttached(usize),
    /// Slot 12 of a contour flange selects attachment edges that were not decoded.
    AttachmentEdgesUnread,
    /// Slot 16 is not the part operation of the form.
    PartOperation,
    /// Slot 6 is not a surface-body property.
    ResultBody,
    /// Slot 0 is not the plate profile selection with value 0.
    ProfileSelection,
    /// Slot 7 is not an empty edge collection.
    EdgeCollection,
    /// Slot 9 is not a well-formed corner control.
    CornerControl,
    /// Slot 8 is not a feature-dimension list.
    FeatureDimensions,
    /// Slot 13 is not the plate scalar 0.
    PlateControl,
    /// Slot 4 is not an attachment control.
    AttachmentControl,
    /// Slot 1 or an attachment direction is not a stored direction.
    Direction,
    /// Slot 1 of a face plate is not along the profile-plane normal.
    DirectionNormal,
    /// Slot 1 of a contour flange is not along the profile-plane normal.
    TravelDirection,
    /// The first attachment direction of a contour flange is not slot 1, or the
    /// second is not a stored direction.
    AttachmentDirection,
    /// Slot 1 is not antiparallel to the first attachment direction.
    PlateDirection,
    FirstDirection,
    SecondDirection,
    /// The attachment thickness is not the slot-3 reference.
    ThicknessReference,
    AttachmentBoolean,
    AttachmentMode,
    AttachmentStates,
    AttachmentExtension,
    /// Slot 10 is not a relief record that repeats the attachment operands.
    Relief,
    /// Slot 11 is not a transition record with the style form.
    Transition,
    Length,
    /// Slot 3 of a contour flange is not a positive travel length.
    Distance,
    Thickness,
    Radius,
    /// Slot 2 is not a thickness side of the form.
    Side,
    Bend,
    Corner,
    /// Slot 12 does not hold a list of selection wrappers over edge collections of edge items.
    SelectionList,
    /// The plate stores no attachment selection: a plate with null slots 5 and 12.
    AttachmentNotStored,
    EdgeName,
    InputGeometry,
    ProfileSketch,
    Profile,
    Result,
    InputProducer,
    BendPair,
}

impl PlateRefusal {
    pub(crate) const fn detail(self) -> &'static str {
        match self {
            Self::Style => "style",
            Self::PropertyCount => "property-count",
            Self::StyleVersion => "style-version",
            Self::ReservedSlot => "reserved-slot",
            Self::AttachmentEdgesUnread => "attachment-edges-unread",
            Self::PartOperation => "part-operation",
            Self::ResultBody => "result-body",
            Self::ProfileSelection => "profile-selection",
            Self::EdgeCollection => "edge-collection",
            Self::CornerControl => "corner-control",
            Self::FeatureDimensions => "feature-dimensions",
            Self::PlateControl => "plate-control",
            Self::AttachmentControl => "attachment-control",
            Self::Direction => "direction",
            Self::PlateDirection => "plate-direction",
            Self::FirstDirection => "first-direction",
            Self::SecondDirection => "second-direction",
            Self::ThicknessReference => "thickness-reference",
            Self::AttachmentBoolean => "attachment-boolean",
            Self::AttachmentMode => "attachment-mode",
            Self::AttachmentStates => "attachment-states",
            Self::AttachmentExtension => "attachment-extension",
            Self::Relief => "relief",
            Self::Transition => "transition",
            Self::Length => "length",
            Self::Side => "side",
            Self::SelectionList => "selection-list",
            Self::AttachmentNotStored => "attachment-not-stored",
            Self::EdgeName => "edge-name",
            Self::InputGeometry => "input-geometry",
            Self::ProfileSketch => "profile-sketch",
            Self::Profile => "profile",
            Self::Result => "result",
            Self::InputProducer => "input-producer",
            Self::BendPair => "bend-pair",
            Self::Members => "members",
            Self::EdgeAttached(_) => "edge-attached",
            Self::DirectionNormal => "direction-normal",
            Self::TravelDirection => "travel-direction",
            Self::AttachmentDirection => "attachment-direction",
            Self::Distance => "distance",
            Self::Thickness => "thickness",
            Self::Radius => "radius",
            Self::Bend => "bend",
            Self::Corner => "corner",
        }
    }
}

pub(crate) trait Refuse<T> {
    fn refuse<R>(self, refusal: R) -> Result<T, R>;
}

impl<T> Refuse<T> for Option<T> {
    fn refuse<R>(self, refusal: R) -> Result<T, R> {
        self.ok_or(refusal)
    }
}

pub(crate) fn require<R>(condition: bool, refusal: R) -> Result<(), R> {
    if condition {
        Ok(())
    } else {
        Err(refusal)
    }
}

#[derive(Debug)]
pub(crate) enum PlateError {
    Refused(PlateRefusal),
    Codec(cadmpeg_core::CodecError),
}

impl From<PlateRefusal> for PlateError {
    fn from(refusal: PlateRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<cadmpeg_core::CodecError> for PlateError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Codec(error)
    }
}

#[derive(Debug)]
pub(in crate::feature) struct Refusals<R>(std::collections::BTreeMap<String, R>);

impl<R> Default for Refusals<R> {
    fn default() -> Self {
        Self(std::collections::BTreeMap::new())
    }
}

impl<R> Refusals<R> {
    pub(in crate::feature) fn contains(&self, source: &str) -> bool {
        self.0.contains_key(source)
    }

    pub(in crate::feature) fn insert(&mut self, source: String, refusal: R) {
        self.0.entry(source).or_insert(refusal);
    }

    pub(super) fn get(&self, source: &str) -> Option<&R> {
        self.0.get(source)
    }

    pub(super) fn native_losses(
        &self,
        nodes: crate::feature::node::Nodes<'_>,
        mut note: impl FnMut(&crate::feature::node::Node, &R) -> cadmpeg_ir::report::loss::LossNote,
    ) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        nodes
            .native()
            .filter_map(|(node, _)| Some(note(node, self.get(node.record.as_str())?)))
            .collect()
    }
}
