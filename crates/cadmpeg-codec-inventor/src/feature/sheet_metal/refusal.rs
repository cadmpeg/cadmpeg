// SPDX-License-Identifier: Apache-2.0
//! The first check that keeps a sheet-metal plate in its native form.

/// The first admission check that an attached plate, a contour flange or a
/// face plate fails. The kebab string of each variant is the pinned `detail` of the loss note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum PlateRefusal {
    /// The label participants and children of a contour flange are not one planar
    /// sketch and the plate, bend, and corner records in that order.
    Members,
    /// The plate has no unique sheet-metal style record in its segment.
    Style,
    /// The plate does not have a property count of its form.
    PropertyCount,
    /// The style and the plate come from different save-version majors.
    StyleVersion,
    /// A property slot the form requires null is not null, or the attachment
    /// list of a contour flange is unread.
    ReservedSlot,
    /// Slot 12 of a contour flange selects this many input edges.
    EdgeAttached(usize),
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
    /// The first attachment direction is not along the sketch u or v axis.
    FirstDirection,
    /// The second attachment direction is not perpendicular to the first with a
    /// positive sketch v component, nor antiparallel to v after a reversed first
    /// direction.
    SecondDirection,
    /// The attachment thickness is not the slot-3 reference.
    ThicknessReference,
    /// An attachment Boolean has a value the form does not admit.
    AttachmentBoolean,
    /// An attachment mode is not the enumeration of the form.
    AttachmentMode,
    /// The attachment state bytes are not `[1, 1, 1]`, or the final byte of a
    /// contour attachment is not 0.
    AttachmentStates,
    /// The optional extension state does not repeat the attachment operands.
    AttachmentExtension,
    /// Slot 10 is not a relief record that repeats the attachment operands.
    Relief,
    /// Slot 11 is not a transition record with the style form.
    Transition,
    /// A dimension reference does not resolve to a positive or non-negative length.
    Length,
    /// Slot 3 of a contour flange is not a positive travel length.
    Distance,
    /// The thickness is not a positive length.
    Thickness,
    /// The attachment radius of a contour flange is not a nonnegative length.
    Radius,
    /// Slot 2 is not a thickness side of the form.
    Side,
    /// The bend of a contour flange does not repeat the plate operands.
    Bend,
    /// The corner of a contour flange does not repeat the plate operands.
    Corner,
    /// Slot 12 does not hold a list of selection wrappers over edge collections of edge items.
    SelectionList,
    /// The plate stores no attachment selection: a plate with null slots 5 and 12.
    AttachmentNotStored,
    /// A selected edge has no unique generated edge name.
    EdgeName,
    /// A selected attachment edge has no stored geometry.
    InputGeometry,
    /// The plate has no unique planar profile sketch.
    ProfileSketch,
    /// The profile sketch has no placement or no curves of the form: a closed
    /// region, or an open chain for a contour flange.
    Profile,
    /// The result collection does not resolve to one body.
    Result,
    /// A selected attachment edge has no earlier neutral producer.
    InputProducer,
    /// The plate has no unique neutral bend after it.
    BendPair,
}

impl PlateRefusal {
    /// The pinned kebab string of this refusal.
    pub(crate) const fn detail(self) -> &'static str {
        match self {
            Self::Style => "style",
            Self::PropertyCount => "property-count",
            Self::StyleVersion => "style-version",
            Self::ReservedSlot => "reserved-slot",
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

/// Turn a failed check into the refusal that names it.
pub(crate) trait Refuse<T> {
    fn refuse<R>(self, refusal: R) -> Result<T, R>;
}

impl<T> Refuse<T> for Option<T> {
    fn refuse<R>(self, refusal: R) -> Result<T, R> {
        self.ok_or(refusal)
    }
}

/// Fail with `refusal` unless `condition` holds.
pub(crate) fn require<R>(condition: bool, refusal: R) -> Result<(), R> {
    if condition {
        Ok(())
    } else {
        Err(refusal)
    }
}

/// Why an attached-plate projection stops.
#[derive(Debug)]
pub(crate) enum PlateError {
    /// A named admission check fails; the plate stays native.
    Refused(PlateRefusal),
    /// The decode itself fails.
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
