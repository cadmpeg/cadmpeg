// SPDX-License-Identifier: Apache-2.0
//! The Extrude prologue layouts that the frame of a scope selects (§3.1).
//!
//! Each layout states its frames, where the operation fields and the side
//! extents are, and which extent their codes mean. The decoder reads a prologue
//! through a layout. The native check asks the same layouts whether the frame
//! of a scope can store the prologue that the scope keeps.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use super::legacy_tail::distance_tail_admitted;
use super::side_controls::{MARKED_LAST_WORDS, SYMMETRIC};
use super::{reference_aware, Check};
use crate::design::decode::scopes::prologue_fields::{u32_pair_at, Fields};
use crate::design::decode::scopes::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::class_296_261_legacy_extrude_prefix as class_296_legacy;
use crate::layout::class_296_261_legacy_one_sided_distance_tail as class_296_legacy_distance;
use crate::layout::class_296_261_legacy_one_sided_to_face_tail as class_296_legacy_to_face;
use crate::layout::class_296_261_one_sided_to_face_extrude_prefix as class_296_to_face;
use crate::layout::class_296_261_symmetric_distance_extrude_prefix as class_296_symmetric;
use crate::layout::class_296_261_two_sided_to_faces_extrude_prefix as class_296_to_faces;
use crate::layout::class_323_two_sided_through_all_extrude_frame as class_323_through_all;
use crate::layout::class_323_two_sided_through_all_extrude_prefix as class_323_through_all_prefix;
use crate::layout::class_349_two_sided_through_all_extrude_frame as class_349_through_all;
use crate::layout::compact_shifted_extrude_extent_and_table_prefix as compact_extent;
use crate::layout::compact_shifted_extrude_mixed_extent_and_table_prefix as compact_mixed;
use crate::layout::compact_shifted_extrude_prologue as compact;
use crate::layout::current_extrude_operation_fields as operation_fields;
use crate::layout::early_distance_extrude_absent_prefix as early_absent;
use crate::layout::early_distance_extrude_present_prefix as early_present;
use crate::layout::legacy_class_330_blind_cut_extrude_frame as class_330;
use crate::layout::legacy_class_338_two_sided_distance_extrude_frame as class_338;
use crate::layout::legacy_class_397_symmetric_extrude_frame as class_397;
use crate::layout::legacy_class_415_one_sided_distance_extrude_prefix as class_415_distance;
use crate::layout::legacy_class_415_one_sided_to_face_extrude_prefix as class_415_to_face;
use crate::layout::legacy_class_415_symmetric_extrude_prefix as class_415_symmetric;
use crate::layout::offset_23_extrude_prologue as offset_23;
use crate::layout::shifted_extrude_five_slot_extent_lane as five_slot_lane;
use crate::layout::shifted_extrude_offset_283_two_sided_tail as shifted_283;
use crate::layout::shifted_extrude_offset_profile_extent_lane as offset_lane;
use crate::layout::shifted_extrude_prologue as shifted;
use crate::layout::shifted_reference_aware_extrude_class_323_symmetric_prefix as class_323_symmetric;
use crate::layout::shifted_reference_aware_extrude_scope_prefix as shifted_to_faces;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

#[derive(Clone, Copy)]
pub(in crate::design::decode::scopes) struct ScopeFrame<'a> {
    pub(in crate::design::decode::scopes) classes: (&'a str, &'a str),
    pub(in crate::design::decode::scopes) length: usize,
    pub(in crate::design::decode::scopes) reference_count: usize,
    pub(in crate::design::decode::scopes) references: usize,
}

impl<'a> ScopeFrame<'a> {
    pub(in crate::design::decode::scopes) fn of(scope: &'a DesignParameterScope) -> Option<Self> {
        Some(Self {
            classes: (scope.class_tag.as_str(), scope.paired_class_tag.as_str()),
            length: usize::try_from(scope.canonical_name_frame_length()?).ok()?,
            reference_count: usize::try_from(
                scope
                    .reference_count_offset()
                    .checked_sub(scope.byte_offset())?,
            )
            .ok()?,
            references: scope.reference_members().len(),
        })
    }
}

enum Frames {
    AnyLength { references: usize },
    Exact(&'static [(usize, usize)]),
}

pub(crate) struct FixedLayout {
    classes: &'static [(&'static str, &'static str)],
    frames: Frames,
    reference_count: usize,
    operation: usize,
    direction: u32,
    face_extends: &'static [u32],
    pub(super) side_extents: [usize; 2],
    side_extent_codes: [u32; 2],
    extent: DesignExtrudeExtent,
    prologue: fn(Fields, [usize; 2], [u32; 2], DesignExtrudeExtent) -> DesignExtrudePrologue,
}

impl FixedLayout {
    pub(in crate::design::decode::scopes) fn matches(&self, frame: ScopeFrame<'_>) -> bool {
        (self.classes.is_empty() || self.classes.contains(&frame.classes))
            && self.reference_count == frame.reference_count
            && match self.frames {
                Frames::AnyLength { references } => references == frame.references,
                Frames::Exact(frames) => frames.contains(&(frame.length, frame.references)),
            }
    }

    pub(crate) fn matches_scope(&self, scope: &DesignParameterScope) -> bool {
        ScopeFrame::of(scope).is_some_and(|frame| self.matches(frame))
    }

    pub(in crate::design::decode::scopes) fn read(
        &self,
        bytes: &[u8],
        start: usize,
    ) -> Option<DesignExtrudePrologue> {
        let fields = Fields::read(bytes, start.checked_add(self.operation)?)?;
        if u32_pair_at(bytes, stream_offsets(start, self.side_extents)?)? != self.side_extent_codes
        {
            return None;
        }
        self.complete(start, fields)
    }

    /// The check at which a frame of this layout fails, when [`Self::read`] is
    /// not reached or refuses.
    fn failed_check(&self, bytes: &[u8], start: usize) -> Check {
        let fields = start
            .checked_add(self.operation)
            .and_then(|operation| Fields::read(bytes, operation));
        let codes = stream_offsets(start, self.side_extents)
            .and_then(|offsets| u32_pair_at(bytes, offsets));
        match fields.map(|fields| self.complete(start, fields)) {
            None => Check::Fields,
            _ if codes != Some(self.side_extent_codes) => Check::Sides,
            Some(None) => Check::Extent,
            Some(Some(_)) => Check::Frame,
        }
    }

    fn complete(&self, start: usize, fields: Fields) -> Option<DesignExtrudePrologue> {
        let [direction, face_extend] = fields.direction_face_extend_values;
        if direction != self.direction || !self.face_extends.contains(&face_extend) {
            return None;
        }
        Some((self.prologue)(
            fields,
            stream_offsets(start, self.side_extents)?,
            self.side_extent_codes,
            self.extent,
        ))
    }
}

/// The check that fails in a frame which one of the fixed layouts names.
pub(super) fn failed_check(frame: ScopeFrame<'_>, bytes: &[u8], start: usize) -> Option<Check> {
    FIXED
        .iter()
        .chain(&SOLID_CUTS)
        .find(|layout| layout.matches(frame))
        .map(|layout| layout.failed_check(bytes, start))
}

pub(super) fn is_solid_cut(prologue: DesignExtrudePrologue) -> bool {
    prologue.operation() == DesignExtrudeOperation::Cut
        && prologue.solid_operation()
        && prologue.start() == DesignExtrudeStart::ProfilePlane
}

pub(super) fn stream_offsets(start: usize, [first, second]: [usize; 2]) -> Option<[usize; 2]> {
    Some([start.checked_add(first)?, start.checked_add(second)?])
}

const CLASS_296: &[(&str, &str)] = &[("296", "261")];
const CLASS_323: &[(&str, &str)] = &[("323", "263")];
const CLASS_415: &[(&str, &str)] = &[("415", "265")];

pub(super) static COMPACT_DISTANCE_TO_FACE: FixedLayout = FixedLayout {
    classes: &[],
    frames: Frames::AnyLength { references: 11 },
    reference_count: compact_mixed::REFERENCE_COUNT,
    operation: compact::OPERATION,
    direction: 2,
    face_extends: &[0],
    side_extents: [
        compact_mixed::FIRST_SIDE_EXTENT,
        compact_mixed::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [1, 2],
    extent: DesignExtrudeExtent::TwoSidedDistanceToFace,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_296_TO_FACE: FixedLayout = FixedLayout {
    classes: &[],
    frames: Frames::Exact(&[(440, 7), (462, 9), (473, 10)]),
    reference_count: class_296_to_face::REFERENCE_COUNT,
    operation: class_296_to_face::OPERATION,
    direction: 1,
    face_extends: &[1, 2],
    side_extents: [
        class_296_to_face::FIRST_SIDE_EXTENT,
        class_296_to_face::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [2, 0],
    extent: DesignExtrudeExtent::OneSidedToFace,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_296_SYMMETRIC: FixedLayout = FixedLayout {
    classes: CLASS_296,
    frames: Frames::Exact(&[(450, 7)]),
    reference_count: class_296_symmetric::REFERENCE_COUNT,
    operation: class_296_symmetric::OPERATION,
    direction: 3,
    face_extends: &[2],
    side_extents: [
        class_296_symmetric::FIRST_SIDE_EXTENT,
        class_296_symmetric::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [1, 0],
    extent: DesignExtrudeExtent::SymmetricDistance,
    prologue: Fields::legacy_shifted,
};

pub(crate) static CLASS_296_TO_FACES: FixedLayout = FixedLayout {
    classes: CLASS_296,
    frames: Frames::Exact(&[(536, 13)]),
    reference_count: class_296_to_faces::REFERENCE_COUNT,
    operation: class_296_to_faces::OPERATION,
    direction: 2,
    face_extends: &[1, 2],
    side_extents: [
        class_296_to_faces::FIRST_SIDE_EXTENT,
        class_296_to_faces::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [2, 0],
    extent: DesignExtrudeExtent::TwoSidedToFaces,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_296_LEGACY_TO_FACE: FixedLayout = FixedLayout {
    classes: &[],
    frames: Frames::Exact(&[(515, 12)]),
    reference_count: class_296_legacy_to_face::REFERENCE_COUNT,
    operation: class_296_legacy::OPERATION,
    direction: 1,
    face_extends: &[1],
    side_extents: [
        class_296_legacy::FIRST_SIDE_EXTENT,
        class_296_legacy_to_face::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [2, 0],
    extent: DesignExtrudeExtent::OneSidedToFace,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_296_LEGACY_DISTANCE: FixedLayout = FixedLayout {
    classes: &[],
    frames: Frames::Exact(&[(483, 10)]),
    reference_count: class_296_legacy_distance::REFERENCE_COUNT,
    operation: class_296_legacy::OPERATION,
    direction: 1,
    face_extends: &[2],
    side_extents: [
        class_296_legacy::FIRST_SIDE_EXTENT,
        class_296_legacy_distance::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [1, 0],
    extent: DesignExtrudeExtent::OneSidedDistance,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_338_TWO_SIDED: FixedLayout = FixedLayout {
    classes: &[("338", "262")],
    frames: Frames::Exact(&[(class_338::LEN, 10)]),
    reference_count: class_338::REFERENCE_COUNT,
    operation: class_338::OPERATION,
    direction: class_338::DIRECTION_VALUE,
    face_extends: &[class_338::FACE_EXTEND_VALUE],
    side_extents: [class_338::FIRST_SIDE_EXTENT, class_338::SECOND_SIDE_EXTENT],
    side_extent_codes: [
        class_338::FIRST_SIDE_EXTENT_VALUE,
        class_338::SECOND_SIDE_EXTENT_VALUE,
    ],
    extent: DesignExtrudeExtent::TwoSidedDistance,
    prologue: Fields::legacy_shifted,
};

pub(in crate::design::decode::scopes) static CLASS_397_SYMMETRIC: FixedLayout = FixedLayout {
    classes: &[("397", "262")],
    frames: Frames::Exact(&[(class_397::LEN, 8)]),
    reference_count: class_397::REFERENCE_COUNT,
    operation: class_397::OPERATION,
    direction: class_397::DIRECTION_VALUE,
    face_extends: &[class_397::FACE_EXTEND_VALUE],
    side_extents: [class_397::FIRST_SIDE_EXTENT, class_397::SECOND_SIDE_EXTENT],
    side_extent_codes: [1, 1],
    extent: DesignExtrudeExtent::SymmetricDistance,
    prologue: Fields::legacy_shifted,
};

pub(super) static SHIFTED_TO_FACES: FixedLayout = FixedLayout {
    classes: &[
        ("357", "258"),
        ("275", "262"),
        ("361", "262"),
        ("397", "262"),
        ("349", "266"),
    ],
    frames: Frames::Exact(&[(538, 13)]),
    reference_count: shifted_to_faces::REFERENCE_COUNT,
    operation: shifted_to_faces::OPERATION,
    direction: 2,
    face_extends: &[1],
    side_extents: [
        shifted_to_faces::FIRST_SIDE_EXTENT,
        shifted_to_faces::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [2, 0],
    extent: DesignExtrudeExtent::TwoSidedToFaces,
    prologue: Fields::shifted_reference_aware,
};

pub(super) static CLASS_323_TO_FACES: FixedLayout = FixedLayout {
    classes: CLASS_323,
    frames: Frames::Exact(&[(516, 11)]),
    ..SHIFTED_TO_FACES
};

pub(super) static CLASS_323_SYMMETRIC: FixedLayout = FixedLayout {
    classes: CLASS_323,
    frames: Frames::Exact(&[(485, 10)]),
    reference_count: class_323_symmetric::REFERENCE_COUNT,
    operation: shifted_to_faces::OPERATION,
    direction: 3,
    face_extends: &[0],
    side_extents: [
        class_323_symmetric::FIRST_SIDE_EXTENT,
        class_323_symmetric::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [4, 4],
    extent: DesignExtrudeExtent::SymmetricThroughAll,
    prologue: Fields::shifted_reference_aware,
};

pub(in crate::design::decode::scopes) static CLASS_415_TO_FACE: FixedLayout = FixedLayout {
    classes: CLASS_415,
    frames: Frames::Exact(&[(481, 9)]),
    reference_count: class_415_to_face::REFERENCE_COUNT,
    operation: class_415_to_face::OPERATION,
    direction: class_415_to_face::DIRECTION_VALUE,
    face_extends: &[class_415_to_face::FACE_EXTEND_VALUE],
    side_extents: [
        class_415_to_face::FIRST_SIDE_EXTENT,
        class_415_to_face::REFERENCE_COUNT - 4,
    ],
    side_extent_codes: [class_415_to_face::FIRST_SIDE_EXTENT_VALUE, 0],
    extent: DesignExtrudeExtent::OneSidedToFace,
    prologue: Fields::reference_aware,
};

pub(in crate::design::decode::scopes) static CLASS_415_DISTANCE: FixedLayout = FixedLayout {
    classes: CLASS_415,
    frames: Frames::Exact(&[(449, 7)]),
    reference_count: class_415_distance::REFERENCE_COUNT,
    operation: class_415_to_face::OPERATION,
    direction: class_415_to_face::DIRECTION_VALUE,
    face_extends: &[class_415_distance::FACE_EXTEND_VALUE],
    side_extents: [
        class_415_distance::FIRST_SIDE_EXTENT,
        class_415_distance::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [class_415_distance::FIRST_SIDE_EXTENT_VALUE, 0],
    extent: DesignExtrudeExtent::OneSidedDistance,
    prologue: Fields::reference_aware,
};

pub(super) static CLASS_415_SYMMETRIC: FixedLayout = FixedLayout {
    classes: CLASS_415,
    frames: Frames::Exact(&[(447, 5), (469, 7)]),
    reference_count: class_415_symmetric::REFERENCE_COUNT,
    operation: class_415_to_face::OPERATION,
    direction: 3,
    face_extends: &[2],
    side_extents: [
        class_415_symmetric::FIRST_SIDE_EXTENT,
        class_415_symmetric::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [1, 1],
    extent: DesignExtrudeExtent::SymmetricDistance,
    prologue: Fields::reference_aware,
};

pub(super) static CLASS_330_BLIND_CUT: FixedLayout = FixedLayout {
    classes: &[("330", "262")],
    frames: Frames::Exact(&[(class_330::LEN, 7)]),
    reference_count: class_330::REFERENCE_COUNT,
    operation: offset_23::OPERATION,
    direction: 1,
    face_extends: &[2],
    side_extents: [class_330::FIRST_SIDE_EXTENT, class_330::SECOND_SIDE_EXTENT],
    side_extent_codes: [1, 0],
    extent: DesignExtrudeExtent::OneSidedDistance,
    prologue: Fields::reference_aware,
};

pub(super) static CLASS_349_THROUGH_ALL: FixedLayout = FixedLayout {
    classes: &[],
    frames: Frames::Exact(&[(class_349_through_all::LEN, 11)]),
    reference_count: class_349_through_all::REFERENCE_COUNT,
    operation: class_349_through_all::OPERATION,
    direction: class_349_through_all::DIRECTION_VALUE,
    face_extends: &[class_349_through_all::FACE_EXTEND_VALUE],
    side_extents: [
        class_349_through_all::FIRST_SIDE_EXTENT,
        class_349_through_all::SECOND_SIDE_EXTENT,
    ],
    side_extent_codes: [
        class_349_through_all::FIRST_SIDE_EXTENT_VALUE,
        class_349_through_all::SECOND_SIDE_EXTENT_VALUE,
    ],
    extent: DesignExtrudeExtent::TwoSidedThroughAll,
    prologue: Fields::legacy_shifted,
};

pub(super) static CLASS_323_THROUGH_ALL: FixedLayout = FixedLayout {
    classes: CLASS_323,
    frames: Frames::Exact(&[(class_323_through_all::LEN, 9)]),
    reference_count: class_323_through_all::REFERENCE_COUNT,
    side_extents: [
        class_323_through_all_prefix::FIRST_SIDE_EXTENT,
        class_323_through_all_prefix::SECOND_SIDE_EXTENT,
    ],
    ..CLASS_349_THROUGH_ALL
};

/// The layouts whose frames store a solid cut from the profile plane only.
static SOLID_CUTS: [&FixedLayout; 3] = [
    &CLASS_330_BLIND_CUT,
    &CLASS_349_THROUGH_ALL,
    &CLASS_323_THROUGH_ALL,
];

static FIXED: [&FixedLayout; 14] = [
    &COMPACT_DISTANCE_TO_FACE,
    &CLASS_296_TO_FACE,
    &CLASS_296_SYMMETRIC,
    &CLASS_296_TO_FACES,
    &CLASS_296_LEGACY_TO_FACE,
    &CLASS_296_LEGACY_DISTANCE,
    &CLASS_338_TWO_SIDED,
    &CLASS_397_SYMMETRIC,
    &SHIFTED_TO_FACES,
    &CLASS_323_TO_FACES,
    &CLASS_323_SYMMETRIC,
    &CLASS_415_TO_FACE,
    &CLASS_415_DISTANCE,
    &CLASS_415_SYMMETRIC,
];

pub(super) struct EarlyDistance {
    prefix_zero: Option<usize>,
    operation: usize,
    reference_count: usize,
}

pub(super) static EARLY_ABSENT: EarlyDistance = EarlyDistance {
    prefix_zero: None,
    operation: early_absent::OPERATION,
    reference_count: 208,
};

pub(super) static EARLY_PRESENT: EarlyDistance = EarlyDistance {
    prefix_zero: Some(early_present::PREFIX_VALUE),
    operation: early_present::OPERATION,
    reference_count: 212,
};

impl EarlyDistance {
    /// Whether the prologue has one distance and names one body record.
    pub(super) fn is_shortest(&self, reference_count: usize) -> bool {
        reference_count == self.reference_count
    }

    pub(super) fn complete(
        &self,
        start: usize,
        reference_count: usize,
        operation: DesignExtrudeOperation,
        direction_reversed: bool,
        solid_operation: bool,
        against_reference_offset: Option<u64>,
    ) -> Option<DesignExtrudePrologue> {
        let offset = |field: usize| start.checked_add(field).map(u64_from_index);
        let slots = offset(
            self.operation
                .checked_add(super::early_lanes::REFERENCE_SLOTS)?,
        )?;
        let longer = reference_count.checked_sub(self.reference_count)?;
        if !super::early_lanes::lengthen_by(longer, against_reference_offset.is_some())
            || against_reference_offset.is_some_and(|reference| reference != slots)
        {
            return None;
        }
        Some(DesignExtrudePrologue::LegacyDistance {
            prefix_zero_offset: match self.prefix_zero {
                Some(prefix_zero) => Some(offset(prefix_zero)?),
                None => None,
            },
            operation,
            operation_offset: offset(self.operation)?,
            extent_kind_offset: offset(self.operation.checked_add(4)?)?,
            direction_reversed,
            direction_reversed_offset: offset(self.operation.checked_add(8)?)?,
            solid_operation,
            solid_operation_offset: offset(self.operation.checked_add(9)?)?,
            against_reference_offset,
        })
    }
}

/// The places of the side extents of a compact prologue. `second_taper` tells
/// whether the side-two taper slot behind them holds a reference.
pub(super) fn compact_side_extents(
    start: usize,
    reference_count: usize,
    second_taper: bool,
) -> Option<[usize; 2]> {
    let mut first = reference_count
        .checked_sub(compact_extent::REFERENCE_COUNT - compact_extent::FIRST_SIDE_EXTENT)?;
    if second_taper {
        first = first.checked_sub(MARKED_REFERENCE_LEN - 1)?;
    }
    let present = first.checked_sub(compact::OPERATION + operation_fields::LEN + 7)?;
    if present > 70 || !present.is_multiple_of(10) {
        return None;
    }
    let width = compact_extent::SECOND_SIDE_EXTENT - compact_extent::FIRST_SIDE_EXTENT;
    stream_offsets(start, [first, first.checked_add(width)?])
}

pub(super) fn compact_distance(
    fields: Fields,
    side_extents: [usize; 2],
    codes: [u32; 2],
) -> Option<DesignExtrudePrologue> {
    let extent = reference_aware::settled_extent(fields.direction_face_extend_values[0], codes)?;
    (codes == [1, 0]).then(|| fields.legacy_shifted(side_extents, codes, extent))
}

pub(super) struct Shifted {
    marker: Option<usize>,
    pub(super) origin: usize,
    reference_count: usize,
}

impl Shifted {
    const TWO_SIDED_END: usize = 193;
    pub(super) const PROFILE_LANE: [usize; 2] = [106, 110];
    pub(super) const OFFSET_LANE: [usize; 2] = [
        offset_lane::FIRST_SIDE_EXTENT,
        offset_lane::SECOND_SIDE_EXTENT,
    ];
    const FIVE_SLOT_LANE: [usize; 2] = [
        five_slot_lane::FIRST_SIDE_EXTENT,
        five_slot_lane::SECOND_SIDE_EXTENT,
    ];
    pub(super) const SLOT_LANES: [[usize; 2]; 3] =
        [Self::PROFILE_LANE, Self::OFFSET_LANE, Self::FIVE_SLOT_LANE];

    pub(super) fn new(start: usize, reference_count: usize, marked: bool) -> Option<Self> {
        let marker = start.checked_add(shifted::OPERATION)?;
        Some(Self {
            marker: marked.then_some(marker),
            origin: start.checked_add(usize::from(marked))?,
            reference_count: reference_count.checked_sub(usize::from(marked))?,
        })
    }

    pub(super) fn operation_offset(&self) -> Option<usize> {
        self.origin.checked_add(shifted::OPERATION)
    }

    pub(super) fn lane(&self, start: DesignExtrudeStart) -> Option<[usize; 2]> {
        match self.reference_count {
            262 if start == DesignExtrudeStart::OffsetProfilePlane => Some(Self::OFFSET_LANE),
            252 | 262 | 263 | 692 => Some(Self::PROFILE_LANE),
            272 | 276 | 283 => Some(Self::OFFSET_LANE),
            294 => Some([116, 129]),
            _ => None,
        }
    }

    pub(super) fn side_extents(&self, lane: [usize; 2], first_side: u32) -> Option<[usize; 2]> {
        let [first, second] = lane;
        Some([
            first,
            if first_side == 2 {
                self.reference_count.checked_sub(4)?
            } else {
                second
            },
        ])
    }

    pub(super) fn two_sided_tails(&self) -> [Option<[usize; 2]>; 2] {
        [
            (self.reference_count >= Self::TWO_SIDED_END).then_some([155, 178]),
            (self.reference_count == 283).then_some([
                shifted_283::FIRST_SIDE_EXTENT,
                shifted_283::SECOND_SIDE_EXTENT,
            ]),
        ]
    }

    pub(super) fn complete(
        &self,
        fields: Fields,
        side_extents: [usize; 2],
        codes: [u32; 2],
    ) -> Option<DesignExtrudePrologue> {
        let extent =
            reference_aware::settled_extent(fields.direction_face_extend_values[0], codes)?;
        let mut fields = fields;
        fields.prefix_marker_offset = self.marker;
        Some(fields.legacy_shifted(stream_offsets(self.origin, side_extents)?, codes, extent))
    }

    fn stores(&self, prologue: DesignExtrudePrologue) -> Option<bool> {
        let fields = Fields::stated(prologue, self.operation_offset()?)?;
        let codes = prologue.side_extent_discriminators()?;
        let stored = |side_extents| self.complete(fields, side_extents, codes) == Some(prologue);
        if fields.direction_face_extend_values[0] == 2 {
            return Some(self.two_sided_tails().into_iter().flatten().any(stored));
        }
        let count_lane = self.lane(fields.start)?;
        Some(
            std::iter::once(count_lane)
                .chain(Self::SLOT_LANES)
                .filter_map(|lane| self.side_extents(lane, codes[0]))
                .any(stored),
        )
    }
}

pub(crate) fn frame_stores(
    scope: &DesignParameterScope,
    mut prologue: DesignExtrudePrologue,
) -> bool {
    if !distance_tail_admitted(prologue, scope.reference_count_offset()) {
        return false;
    }
    let measurement = prologue.distance_tail().map(|tail| tail.measurement_offset);
    if let DesignExtrudePrologue::LegacyShifted { distance_tail, .. } = &mut prologue {
        *distance_tail = None;
    }
    let Some((frame, start)) = ScopeFrame::of(scope).zip(usize::try_from(scope.byte_offset()).ok())
    else {
        return false;
    };
    let fields = |operation: usize| Fields::stated(prologue, start.checked_add(operation)?);
    let solid_cuts = SOLID_CUTS.iter().filter(|_| is_solid_cut(prologue));
    let fixed = FIXED
        .iter()
        .chain(solid_cuts)
        .filter(|layout| layout.matches(frame))
        .map(|layout| layout.complete(start, fields(layout.operation)?));
    let early = [&EARLY_ABSENT, &EARLY_PRESENT].into_iter().map(|layout| {
        layout.complete(
            start,
            frame.reference_count,
            prologue.operation(),
            prologue.direction_reversed(),
            prologue.solid_operation(),
            prologue.against_reference_offset(),
        )
    });
    let compact = [false, true].into_iter().map(|second_taper| {
        let fields = fields(compact::OPERATION)?;
        let side_extents = compact_side_extents(start, frame.reference_count, second_taper)?;
        if second_taper {
            let word = side_extents[0].checked_add(MARKED_LAST_WORDS[1])?;
            if fields.direction_face_extend_values[0] != SYMMETRIC
                || measurement.is_some_and(|offset| offset != u64_from_index(word))
            {
                return None;
            }
        }
        compact_distance(fields, side_extents, prologue.side_extent_discriminators()?)
    });
    fixed
        .chain(early)
        .chain(compact)
        .any(|stored| stored == Some(prologue))
        || [false, true].into_iter().any(|marked| {
            Shifted::new(start, frame.reference_count, marked)
                .and_then(|shifted| shifted.stores(prologue))
                == Some(true)
        })
        || reference_aware::stores(start, scope, prologue) == Some(true)
}
