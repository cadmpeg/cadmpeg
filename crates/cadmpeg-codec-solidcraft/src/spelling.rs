// SPDX-License-Identifier: Apache-2.0
//! The names that a design document gives to the values of neutral records.

use cadmpeg_ir::design::configuration_rules::Comparison;
use cadmpeg_ir::design::motion::MotionSegment;
use cadmpeg_ir::design::weld::{GrooveShape, WeldContour, WeldCorner, WeldEnd, WeldKind, WeldRoot};

/// Each value with its name.
pub(crate) type Names<T> = &'static [(&'static str, T)];

pub(crate) fn value<T: Clone>(names: Names<T>, name: &str) -> Option<T> {
    let (_, value) = names.iter().find(|(known, _)| *known == name)?;
    Some(value.clone())
}

pub(crate) fn name<T: PartialEq>(names: Names<T>, value: &T) -> Option<&'static str> {
    let (name, _) = names.iter().find(|(_, known)| known == value)?;
    Some(name)
}

/// The weld types other than `butt`, which is a groove weld.
pub(crate) const WELD_TYPES: Names<WeldKind> = &[
    ("fillet", WeldKind::Fillet),
    ("edge", WeldKind::Edge),
    ("plug", WeldKind::Plug),
    ("spot", WeldKind::Spot),
    ("seam", WeldKind::Seam),
    ("stud", WeldKind::Stud),
    ("surfacing", WeldKind::Surfacing),
    ("tack", WeldKind::Tack),
];

pub(crate) const GROOVES: Names<GrooveShape> = &[
    ("square", GrooveShape::Square),
    ("v", GrooveShape::V),
    ("bevel", GrooveShape::Bevel),
    ("u", GrooveShape::U),
    ("j", GrooveShape::J),
    ("y", GrooveShape::Y),
    ("hy", GrooveShape::HalfY),
    ("x", GrooveShape::DoubleV),
    ("k", GrooveShape::DoubleBevel),
    ("uu", GrooveShape::DoubleU),
    ("jj", GrooveShape::DoubleJ),
    ("flare_bevel", GrooveShape::FlareBevel),
    ("flare_v", GrooveShape::FlareV),
];

pub(crate) const ROOTS: Names<WeldRoot> = &[
    ("as_welded", WeldRoot::AsWelded),
    ("melt_through", WeldRoot::MeltThrough),
    ("backing_run", WeldRoot::BackingRun),
    ("backing_permanent", WeldRoot::PermanentBacking),
    ("backing_removable", WeldRoot::RemovableBacking),
];

pub(crate) const CONTOURS: Names<WeldContour> = &[
    ("flat", WeldContour::Flat),
    ("convex", WeldContour::Convex),
    ("concave", WeldContour::Concave),
];

pub(crate) const CORNERS: Names<WeldCorner> = &[
    ("mitred", WeldCorner::Mitred),
    ("rounded", WeldCorner::Rounded),
    ("wrapped", WeldCorner::Wrapped),
];

pub(crate) const WELD_ENDS: Names<WeldEnd> = &[
    ("square", WeldEnd::Square),
    ("tapered", WeldEnd::Tapered),
    ("rounded", WeldEnd::Rounded),
];

pub(crate) const EASINGS: Names<MotionSegment> = &[
    ("linear", MotionSegment::Linear),
    ("ease_in", MotionSegment::EaseIn),
    ("ease_out", MotionSegment::EaseOut),
    ("ease_in_out", MotionSegment::EaseInOut),
    ("step", MotionSegment::Hold),
];

pub(crate) const COMPARISONS: Names<Comparison> = &[
    ("eq", Comparison::Equal),
    ("ne", Comparison::NotEqual),
    ("lt", Comparison::Less),
    ("le", Comparison::LessEqual),
    ("gt", Comparison::Greater),
    ("ge", Comparison::GreaterEqual),
];
