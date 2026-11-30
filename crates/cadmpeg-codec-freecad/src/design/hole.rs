// SPDX-License-Identifier: Apache-2.0
//! A hole as its properties store it.
//!
//! [`ReadHole::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::holes::{
    CounterdrillDiameters, HoleBottom, HoleConstruction, HoleKind, HoleProfileFilter, HoleShape,
    HoleSpecification, HoleThreadDepth, ThreadHand,
};
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::scalar::{FiniteReal, InteriorAngle, Length, PositiveLength, PositiveReal};
use cadmpeg_ir::units::UnitVector3;

use super::operand::{allow_multi, Links, ReadMultiFace, ReadProfile};
use super::{
    axis_reference, bool_selector, enumeration_label, enumeration_selector, integer_selector,
    property, scalar_named, DesignReferenceGraph, PropertyRecord,
};

/// The profile geometry that states hole centers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReadCenters {
    pub(super) points: bool,
    pub(super) circles: bool,
    pub(super) arcs: bool,
}

/// The widened entry of a hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadCut {
    Plain,
    Counterbore {
        diameter: PositiveLength,
        depth: PositiveLength,
    },
    Countersink {
        diameter: PositiveLength,
        angle: InteriorAngle,
    },
    Counterdrill {
        diameter: PositiveLength,
        depth: PositiveLength,
        angle: InteriorAngle,
    },
}

impl ReadCut {
    /// Whether the cut is wider than a bore of `bore`.
    fn exceeds(self, bore: PositiveLength) -> bool {
        match self {
            Self::Plain => true,
            Self::Counterbore { diameter, .. }
            | Self::Countersink { diameter, .. }
            | Self::Counterdrill { diameter, .. } => diameter.get() > bore.get(),
        }
    }
}

/// How the hole ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadBottom {
    Flat,
    Angled { angle: InteriorAngle, to_tip: bool },
}

/// How deep the thread runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadThreadDepth {
    HoleDepth,
    Blind(PositiveLength),
    Standard,
}

/// What the thread profile states of the bore.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadFit {
    Threaded {
        class: Option<String>,
        pitch: Option<PositiveLength>,
        major_diameter: Option<PositiveLength>,
    },
    Clearance {
        fit: Option<String>,
    },
}

/// The thread properties, where `ThreadType` names a standard.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadThread {
    pub(super) standard: NonBlankString,
    pub(super) designation: Option<String>,
    pub(super) fit: ReadFit,
    pub(super) modeled: bool,
    pub(super) cosmetic: bool,
    pub(super) left_handed: bool,
    pub(super) depth: ReadThreadDepth,
    pub(super) clearance: Option<Length>,
}

/// One hole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadHole {
    pub(super) profile: ReadProfile,
    pub(super) centers: ReadCenters,
    pub(super) diameter: PositiveLength,
    pub(super) cut: ReadCut,
    /// `None` runs through all.
    pub(super) depth: Option<PositiveLength>,
    pub(super) bottom: ReadBottom,
    pub(super) taper: Option<InteriorAngle>,
    pub(super) thread: Option<ReadThread>,
    /// The direction the hole drills: against the normal of its profile, and
    /// along it where reversed.
    pub(super) direction: Option<UnitVector3>,
    pub(super) reversed: bool,
    pub(super) allow_multi: ReadMultiFace,
}

impl ReadHole {
    /// The feature-arena copy. `None` where the arena cannot hold the profile.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let kind = match self.cut {
            ReadCut::Plain => HoleKind::Simple,
            ReadCut::Counterbore { diameter, depth } => HoleKind::Counterbore { diameter, depth },
            ReadCut::Countersink { diameter, angle } => HoleKind::Countersink { diameter, angle },
            ReadCut::Counterdrill {
                diameter,
                depth,
                angle,
            } => HoleKind::Counterdrill {
                diameters: CounterdrillDiameters::new(diameter, None).ok()?,
                depth,
                angle,
            },
        };
        // The reader refuses a filter that selects nothing.
        let filter = match (self.centers.points, self.centers.circles, self.centers.arcs) {
            (true, false, false) => HoleProfileFilter::Points,
            (false, true, false) => HoleProfileFilter::Circles,
            (true, true, false) => HoleProfileFilter::PointsAndCircles,
            (false, false, true) => HoleProfileFilter::Arcs,
            (true, false, true) => HoleProfileFilter::PointsAndArcs,
            (false, true, true) => HoleProfileFilter::CirclesAndArcs,
            (true, true, true) | (false, false, false) => HoleProfileFilter::All,
        };
        Some(FeatureOperation::Hole {
            profile: Some(self.profile.planar()),
            profile_filter: Some(filter),
            face: None,
            direction: self.direction.map(FeatureDirection3::from),
            placements: None,
            shape: HoleShape::new(
                HoleConstruction::Form {
                    kind,
                    specification: self.thread.as_ref().map(|thread| Box::new(thread.arena())),
                },
                None,
                Some(self.diameter),
            )
            .ok()?,
            extent: Some(match self.depth {
                Some(depth) => LinearTermination::Blind {
                    length: depth.into(),
                },
                None => LinearTermination::ThroughAll {},
            }),
            bottom: Some(match self.bottom {
                ReadBottom::Flat => HoleBottom::Flat,
                ReadBottom::Angled { angle, to_tip } => HoleBottom::Angled {
                    included_angle: angle,
                    depth_to_tip: to_tip,
                },
            }),
            taper_angle: self.taper,
            allow_multi_profile_faces: self.allow_multi.arena(),
        })
    }
}

impl ReadThread {
    fn arena(&self) -> HoleSpecification {
        let hand = if self.left_handed {
            ThreadHand::Left
        } else {
            ThreadHand::Right
        };
        let depth = match self.depth {
            ReadThreadDepth::HoleDepth => HoleThreadDepth::HoleDepth,
            ReadThreadDepth::Blind(depth) => HoleThreadDepth::Blind { depth },
            ReadThreadDepth::Standard => HoleThreadDepth::TappedStandard,
        };
        match &self.fit {
            ReadFit::Threaded {
                class,
                pitch,
                major_diameter,
            } => HoleSpecification::Threaded {
                standard: self.standard.clone(),
                designation: self.designation.clone(),
                class: class.clone(),
                modeled: self.modeled,
                cosmetic: self.cosmetic,
                pitch: *pitch,
                major_diameter: *major_diameter,
                hand,
                depth,
                clearance: self.clearance,
            },
            ReadFit::Clearance { fit } => HoleSpecification::Clearance {
                standard: self.standard.clone(),
                designation: self.designation.clone(),
                fit: fit.clone(),
                modeled: self.modeled,
                cosmetic: self.cosmetic,
                hand,
                depth,
                clearance: self.clearance,
            },
        }
    }
}

/// The hole the properties of object `owner` state. `None` where a property
/// holds no value a hole can use, or where the cut is not wider than the bore.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    references: DesignReferenceGraph<'_>,
    program_version: Option<&str>,
) -> Result<Option<ReadHole>, CodecError> {
    let profile = links.profile(owner, properties);
    if matches!(profile, ReadProfile::Unresolved(_)) {
        return Ok(None);
    }
    let filter_bits = required!(integer_selector(ctx, properties, "BaseProfileType", 6)?);
    let centers = ReadCenters {
        points: filter_bits & 1 != 0,
        circles: filter_bits & 2 != 0,
        arcs: filter_bits & 4 != 0,
    };
    if !(centers.points || centers.circles || centers.arcs) {
        return Ok(None);
    }
    let diameter = required!(positive(ctx, properties, "Diameter")?);
    let legacy_cut_types = program_version
        .and_then(freecad_program_version)
        .is_some_and(|version| version < (0, 21));
    let cut = match required!(enumeration_selector(ctx, properties, "HoleCutType", 0)?) {
        0 => ReadCut::Plain,
        1 => required!(counterbore(ctx, properties)?),
        2 => required!(countersink(ctx, properties)?),
        3 if !legacy_cut_types => ReadCut::Counterdrill {
            diameter: required!(positive(ctx, properties, "HoleCutDiameter")?),
            depth: required!(positive(ctx, properties, "HoleCutDepth")?),
            angle: required!(angle(ctx, properties, "HoleCutCountersinkAngle")?),
        },
        3 | 5 if legacy_cut_types => required!(counterbore(ctx, properties)?),
        4 if legacy_cut_types => required!(countersink(ctx, properties)?),
        _ => return Ok(None),
    };
    let depth = match required!(enumeration_selector(ctx, properties, "DepthType", 0)?) {
        0 => Some(required!(positive(ctx, properties, "Depth")?)),
        1 => None,
        _ => return Ok(None),
    };
    let bottom = match required!(enumeration_selector(ctx, properties, "DrillPoint", 1)?) {
        0 => ReadBottom::Flat,
        1 => ReadBottom::Angled {
            angle: required!(angle(ctx, properties, "DrillPointAngle")?),
            to_tip: required!(bool_selector(ctx, properties, "DrillForDepth", false)?),
        },
        _ => return Ok(None),
    };
    let taper = if required!(bool_selector(ctx, properties, "Tapered", false)?) {
        Some(required!(angle(ctx, properties, "TaperedAngle")?))
    } else {
        None
    };
    let thread = match required!(enumeration_selector(ctx, properties, "ThreadType", 0)?) {
        0 => None,
        kind => Some(required!(read_thread(ctx, properties, kind)?)),
    };
    let reversed = required!(bool_selector(ctx, properties, "Reversed", false)?);
    let direction = axis_reference(
        ctx,
        properties,
        "Profile",
        references.objects,
        references.properties_by_owner,
    )?
    .map(|(_, normal)| if reversed { normal } else { normal.reversed() });
    let allow_multi = required!(allow_multi(ctx, "PartDesign::Hole", properties)?);
    if !cut.exceeds(diameter) {
        return Ok(None);
    }
    Ok(Some(ReadHole {
        profile,
        centers,
        diameter,
        cut,
        depth,
        bottom,
        taper,
        thread,
        direction,
        reversed,
        allow_multi,
    }))
}

fn read_thread(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    kind: u64,
) -> Result<Option<ReadThread>, CodecError> {
    let designation = enumeration_label(ctx, properties, "ThreadSize")?;
    let threaded = required!(bool_selector(ctx, properties, "Threaded", false)?);
    let fit = if threaded {
        ReadFit::Threaded {
            class: enumeration_label(ctx, properties, "ThreadClass")?,
            pitch: positive(ctx, properties, "ThreadPitch")?,
            major_diameter: positive(ctx, properties, "ThreadDiameter")?,
        }
    } else {
        ReadFit::Clearance {
            fit: enumeration_label(ctx, properties, "ThreadFit")?,
        }
    };
    let modeled = if property(properties, "ModelThread").is_some() {
        "ModelThread"
    } else {
        "ModelActualThread"
    };
    Ok(Some(ReadThread {
        standard: required!(NonBlankString::new(required!(thread_standard(kind)))),
        designation,
        fit,
        modeled: required!(bool_selector(ctx, properties, modeled, false)?),
        cosmetic: required!(bool_selector(ctx, properties, "CosmeticThread", false)?),
        left_handed: match required!(enumeration_selector(ctx, properties, "ThreadDirection", 0)?) {
            0 => false,
            1 => true,
            _ => return Ok(None),
        },
        depth: match required!(enumeration_selector(ctx, properties, "ThreadDepthType", 0)?) {
            0 => ReadThreadDepth::HoleDepth,
            1 => ReadThreadDepth::Blind(required!(positive(ctx, properties, "ThreadDepth")?)),
            2 => ReadThreadDepth::Standard,
            _ => return Ok(None),
        },
        clearance: if required!(bool_selector(
            ctx,
            properties,
            "UseCustomThreadClearance",
            false
        )?) {
            Some(Length::from_assigned_real(required!(scalar_named(
                ctx,
                properties,
                "CustomThreadClearance",
            )?)))
        } else {
            None
        },
    }))
}

fn positive(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<PositiveLength>, CodecError> {
    Ok(scalar_named(ctx, properties, name)?
        .and_then(PositiveReal::from_finite)
        .map(PositiveLength::from_assigned_positive_real))
}

/// The angle property `name`, stored in degrees, where it lies between 0 and
/// 180 degrees.
fn angle(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<InteriorAngle>, CodecError> {
    Ok(scalar_named(ctx, properties, name)?
        .map(FiniteReal::get)
        .filter(|value| *value < 180.0)
        .and_then(|value| InteriorAngle::new(value.to_radians())))
}

fn counterbore(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadCut>, CodecError> {
    Ok(Some(ReadCut::Counterbore {
        diameter: required!(positive(ctx, properties, "HoleCutDiameter")?),
        depth: required!(positive(ctx, properties, "HoleCutDepth")?),
    }))
}

fn countersink(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadCut>, CodecError> {
    Ok(Some(ReadCut::Countersink {
        diameter: required!(positive(ctx, properties, "HoleCutDiameter")?),
        angle: required!(angle(ctx, properties, "HoleCutCountersinkAngle")?),
    }))
}

pub(crate) fn freecad_program_version(value: &str) -> Option<(u64, u64)> {
    value
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .filter(|part| part.contains('.'))
        .find_map(|part| {
            let mut components = part.split('.');
            Some((
                components.next()?.parse().ok()?,
                components.next()?.parse().ok()?,
            ))
        })
}

fn thread_standard(value: u64) -> Option<&'static str> {
    [
        "None",
        "ISO metric",
        "ISO metric fine",
        "UNC",
        "UNF",
        "UNEF",
        "NPT",
        "BSP",
        "BSW",
        "BSF",
        "ISO tyre",
    ]
    .get(usize::try_from(value).ok()?)
    .copied()
}
