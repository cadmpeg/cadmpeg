// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion as its properties store it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroLength, SlopeAngle};
use cadmpeg_ir::units::UnitVector3;

use super::operand::{
    face_maker_class, face_maker_mode, Links, ReadBoolean, ReadProfile, ReadSelection,
};
use super::PropertyRecord;

/// Which extrude the object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtrudeClass {
    Pad,
    Pocket,
    PartExtrusion,
}

/// Where an explicit direction comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadDirectionSource {
    Custom,
    /// The direction-link selection.
    Edge(ReadSelection),
    ProfileNormal,
}

/// The direction the extrude sweeps, after the reversal the properties state.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadDirection {
    ProfileNormal,
    ReversedProfileNormal,
    Explicit {
        vector: UnitVector3,
        source: ReadDirectionSource,
    },
}

impl ReadDirection {
    fn reversed(self) -> Self {
        match self {
            Self::ProfileNormal => Self::ReversedProfileNormal,
            Self::ReversedProfileNormal => Self::ProfileNormal,
            Self::Explicit { vector, source } => Self::Explicit {
                vector: vector.reversed(),
                source,
            },
        }
    }
}

/// How far one side of the extrude travels.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadTermination {
    Blind(NonZeroLength),
    ThroughAll,
    ToFirst,
    ToLast,
    ToFace {
        selection: ReadSelection,
        offset: Option<Length>,
    },
    ToShape {
        selection: ReadSelection,
    },
}

/// The properties that state one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SideNames {
    pub(super) length: &'static str,
    pub(super) offset: &'static str,
    pub(super) taper: &'static str,
}

const PAD_FIRST: SideNames = SideNames {
    length: "Length",
    offset: "Offset",
    taper: "TaperAngle",
};
const PAD_SECOND: SideNames = SideNames {
    length: "Length2",
    offset: "Offset2",
    taper: "TaperAngle2",
};
/// A part extrusion has no offset, so its `offset` names no property.
const PART_FORWARD: SideNames = SideNames {
    length: "LengthFwd",
    offset: "",
    taper: "TaperAngle",
};
const PART_REVERSE: SideNames = SideNames {
    length: "LengthRev",
    offset: "",
    taper: "TaperAngleRev",
};

/// One side: its termination and its draft, where the taper property is not
/// the stored zero.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadSide {
    pub(super) names: SideNames,
    pub(super) termination: ReadTermination,
    pub(super) draft: Option<SlopeAngle>,
}

/// The extent the side properties state.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadExtent {
    OneSided { side: ReadSide },
    TwoSided { first: ReadSide, second: ReadSide },
    Symmetric { side: ReadSide },
}

/// How an inner wire tapers relative to the outer wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadInnerTaper {
    Inverted,
    SameAsOuter,
}

/// One pad, pocket, or part extrusion.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadExtrude {
    pub(super) class: ExtrudeClass,
    pub(super) profile: ReadProfile,
    /// Normal of the profile object's placement, where that object is in the
    /// document.
    pub(super) profile_normal: Option<Vector3>,
    pub(super) direction: ReadDirection,
    pub(super) extent: ReadExtent,
    pub(super) boolean: ReadBoolean,
    pub(super) solid: Option<bool>,
    /// Face-maker class, where the extrusion states one the mode agrees with.
    pub(super) face_maker: Option<String>,
    pub(super) inner_wire_taper: Option<ReadInnerTaper>,
    pub(super) along_profile_normal: Option<bool>,
    pub(super) allow_multi_profile_faces: Option<bool>,
}

/// Drafts the extent kind carries. `second` is read only for a two-sided pad.
struct Drafts {
    taper: Option<SlopeAngle>,
    second: Option<SlopeAngle>,
    reverse: Option<SlopeAngle>,
}

/// The profile and the document facts both extent readers share.
struct Carried {
    profile: ReadProfile,
    profile_normal: Option<Vector3>,
    drafts: Drafts,
    starts_body: bool,
}

/// Shape flags that are not part of the extent.
struct ShapeFlags {
    solid: Option<bool>,
    face_maker: Option<String>,
    inner_wire_taper: Option<ReadInnerTaper>,
    along_profile_normal: Option<bool>,
    allow_multi_profile_faces: Option<bool>,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    profile_normal: Option<Vector3>,
) -> Result<Option<ReadExtrude>, CodecError> {
    let class = match kind {
        "PartDesign::Pad" => ExtrudeClass::Pad,
        "PartDesign::Pocket" => ExtrudeClass::Pocket,
        "Part::Extrusion" => ExtrudeClass::PartExtrusion,
        _ => return Ok(None),
    };
    let carried = Carried {
        profile: read_profile(owner, properties, links),
        profile_normal,
        drafts: Drafts {
            second: if side_type(ctx, properties)? == Some(1) {
                taper_angle(ctx, properties, "TaperAngle2")?
            } else {
                None
            },
            taper: taper_angle(ctx, properties, "TaperAngle")?,
            reverse: taper_angle(ctx, properties, "TaperAngleRev")?,
        },
        starts_body: links.starts(),
    };
    if kind == "Part::Extrusion" {
        return part_extrusion(ctx, properties, links, carried);
    }
    pad(ctx, kind, class, properties, links, carried)
}

fn read_profile(owner: &str, properties: &[&PropertyRecord], links: &Links<'_>) -> ReadProfile {
    let read = links.profile(owner, properties);
    if let ReadProfile::Unresolved(_) = &read {
        return super::operand::PROFILE_CARRIERS
            .iter()
            .find_map(|name| super::property(properties, name))
            .map_or(read, |property| ReadProfile::Native(property.id.clone()));
    }
    read
}

fn part_extrusion(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    carried: Carried,
) -> Result<Option<ReadExtrude>, CodecError> {
    let Carried {
        profile_normal,
        drafts,
        ..
    } = &carried;
    let stored_class = match super::property(properties, "FaceMakerClass") {
        Some(property) => super::string_property_value(ctx, property)?,
        None => None,
    };
    let raw_direction = super::vector_property(ctx, properties, "Dir")?;
    let direction_magnitude = raw_direction.map(|direction| direction.get().norm());
    let direction_mode = required!(super::enumeration_selector(ctx, properties, "DirMode", 0)?);
    let (vector, source) = match direction_mode {
        0 => (
            Some(required!(UnitVector3::normalized(
                required!(raw_direction).get()
            ))),
            ReadDirectionSource::Custom,
        ),
        1 => {
            let reference = required!(super::property(properties, "DirLink"));
            if reference.links().len() != 1 {
                return Ok(None);
            }
            (
                Some(required!(UnitVector3::normalized(
                    required!(raw_direction).get()
                ))),
                ReadDirectionSource::Edge(links.selection(reference)),
            )
        }
        2 => (
            profile_normal
                .or(raw_direction.map(cadmpeg_ir::units::FiniteVector3::get))
                .and_then(UnitVector3::normalized),
            ReadDirectionSource::ProfileNormal,
        ),
        _ => return Ok(None),
    };
    let length = |name| -> Result<_, CodecError> {
        Ok(match super::scalar_named(ctx, properties, name)? {
            Some(value) => Some(value),
            None => Some(FiniteReal::ZERO),
        })
    };
    let forward = required!(length("LengthFwd")?).get();
    let reverse = required!(length("LengthRev")?).get();
    let symmetric = required!(super::bool_selector(ctx, properties, "Symmetric", false)?);
    let (extent, turned) = required!(part_extent(
        [forward, reverse],
        direction_magnitude,
        symmetric,
        [drafts.taper, drafts.reverse],
    ));
    let reversed = turned ^ required!(super::bool_selector(ctx, properties, "Reversed", false)?);
    let direction = match vector {
        Some(vector) => ReadDirection::Explicit {
            vector: if reversed { vector.reversed() } else { vector },
            source,
        },
        None if reversed => ReadDirection::ReversedProfileNormal,
        None => ReadDirection::ProfileNormal,
    };
    let face_maker = if super::property(properties, "FaceMakerClass").is_some() {
        let class = required!(face_maker_class(stored_class));
        if super::property(properties, "FaceMakerMode").is_some()
            && required!(u32::try_from(required!(super::integer_property(
                ctx,
                properties,
                "FaceMakerMode"
            )?))
            .ok())
                != face_maker_mode(&class)
        {
            return Ok(None);
        }
        Some(class)
    } else {
        None
    };
    let inner_wire_taper = if super::property(properties, "InnerWireTaper").is_some() {
        Some(
            match required!(super::integer_property(ctx, properties, "InnerWireTaper")?) {
                0 => ReadInnerTaper::Inverted,
                1 => ReadInnerTaper::SameAsOuter,
                _ => return Ok(None),
            },
        )
    } else {
        None
    };
    Ok(Some(finish(
        ExtrudeClass::PartExtrusion,
        carried,
        direction,
        extent,
        ShapeFlags {
            solid: Some(required!(super::bool_selector(
                ctx, properties, "Solid", false
            )?)),
            face_maker,
            inner_wire_taper,
            along_profile_normal: None,
            allow_multi_profile_faces: None,
        },
    )))
}

/// Length in millimetres below which `FreeCAD` takes a part extrusion length
/// for zero.
const PART_LENGTH_CONFUSION: f64 = 1e-7;

/// The extent that `LengthFwd` and `LengthRev` state, and whether it runs
/// against the stored direction. `drafts` are the tapers in the same order.
///
/// The body is the prism from `-LengthRev` to `LengthFwd` along the direction.
/// Where the sum of the lengths is negative, the prism runs against the
/// direction: the same body has the opposite direction, lengths and tapers.
/// Where the lengths have opposite signs, both ends are on one side of the
/// profile, and `FreeCAD` drafts a loft that does not go through the profile;
/// that draft has no neutral form.
fn part_extent(
    [forward, reverse]: [f64; 2],
    direction_magnitude: Option<f64>,
    symmetric: bool,
    [draft, reverse_draft]: [Option<SlopeAngle>; 2],
) -> Option<(ReadExtent, bool)> {
    let zero = |length: f64| length.abs() < PART_LENGTH_CONFUSION;
    let forward = if zero(forward) && zero(reverse) {
        direction_magnitude?
    } else {
        forward
    };
    let [first, second] = if symmetric {
        [forward / 2.0; 2]
    } else {
        [forward, reverse]
    };
    let total = first + second;
    if zero(total) {
        return None;
    }
    let turned = total < 0.0;
    let side = |names, length: f64, draft: Option<SlopeAngle>| {
        let length = if turned { -length } else { length };
        Some(ReadSide {
            names,
            termination: ReadTermination::Blind(NonZeroLength::new(length)?),
            draft: match draft {
                Some(draft) if turned => Some(SlopeAngle::new(-draft.get())?),
                draft => draft,
            },
        })
    };
    let extent = if symmetric && draft == reverse_draft {
        ReadExtent::Symmetric {
            side: side(PART_FORWARD, total, draft)?,
        }
    } else if symmetric {
        let mirrored = SideNames {
            length: PART_FORWARD.length,
            ..PART_REVERSE
        };
        ReadExtent::TwoSided {
            first: side(PART_FORWARD, first, draft)?,
            second: side(mirrored, second, reverse_draft)?,
        }
    } else if zero(second) {
        ReadExtent::OneSided {
            side: side(PART_FORWARD, first, draft)?,
        }
    } else if zero(first) {
        return Some((
            ReadExtent::OneSided {
                side: side(PART_REVERSE, second, reverse_draft)?,
            },
            !turned,
        ));
    } else if (first < 0.0) != (second < 0.0) && (draft.is_some() || reverse_draft.is_some()) {
        return None;
    } else {
        ReadExtent::TwoSided {
            first: side(PART_FORWARD, first, draft)?,
            second: side(PART_REVERSE, second, reverse_draft)?,
        }
    };
    Some((extent, turned))
}

fn pad(
    ctx: &DecodeContext<'_>,
    kind: &str,
    class: ExtrudeClass,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    carried: Carried,
) -> Result<Option<ReadExtrude>, CodecError> {
    let Carried {
        profile,
        profile_normal,
        drafts,
        ..
    } = &carried;
    let legacy_two_lengths = legacy_two_lengths(ctx, properties)?;
    let side = required!(side_type(ctx, properties)?);
    let extent = match side {
        0 => ReadExtent::OneSided {
            side: ReadSide {
                names: PAD_FIRST,
                termination: required!(termination(
                    ctx,
                    kind,
                    properties,
                    links,
                    1,
                    legacy_two_lengths
                )?),
                draft: drafts.taper,
            },
        },
        1 => ReadExtent::TwoSided {
            first: ReadSide {
                names: PAD_FIRST,
                termination: required!(termination(
                    ctx,
                    kind,
                    properties,
                    links,
                    1,
                    legacy_two_lengths
                )?),
                draft: drafts.taper,
            },
            second: ReadSide {
                names: PAD_SECOND,
                termination: required!(termination(
                    ctx,
                    kind,
                    properties,
                    links,
                    2,
                    legacy_two_lengths
                )?),
                draft: drafts.second,
            },
        },
        2 => ReadExtent::Symmetric {
            side: ReadSide {
                names: PAD_FIRST,
                termination: required!(termination(
                    ctx,
                    kind,
                    properties,
                    links,
                    1,
                    legacy_two_lengths
                )?),
                draft: drafts.taper,
            },
        },
        _ => return Ok(None),
    };
    let use_custom = required!(super::bool_selector(
        ctx,
        properties,
        "UseCustomVector",
        false
    )?);
    let is_nonempty_link = |link: Option<&crate::native::LinkTarget>| {
        link.is_some_and(|link| link.document().is_some() || link.object().is_some())
    };
    let reference_axis = super::property(properties, "ReferenceAxis").filter(|property| {
        property
            .links()
            .iter()
            .any(|link| is_nonempty_link(link.as_ref()))
    });
    if reference_axis.is_some_and(|property| {
        property
            .links()
            .iter()
            .filter(|link| is_nonempty_link(link.as_ref()))
            .count()
            != 1
    }) {
        return Ok(None);
    }
    let mut direction = if use_custom {
        ReadDirection::Explicit {
            vector: required!(UnitVector3::normalized(
                required!(super::vector_property(ctx, properties, "Direction")?).get(),
            )),
            source: ReadDirectionSource::Custom,
        }
    } else if let Some(reference_axis) = reference_axis {
        ReadDirection::Explicit {
            vector: required!(UnitVector3::normalized(
                required!(super::vector_property(ctx, properties, "Direction")?).get(),
            )),
            source: ReadDirectionSource::Edge(links.selection(reference_axis)),
        }
    } else {
        let normal = match profile.whole() {
            ReadProfile::Sketch(_) | ReadProfile::Native(_) => *profile_normal,
            ReadProfile::Feature(_) | ReadProfile::Unresolved(_) | ReadProfile::Elements { .. } => {
                return Ok(None)
            }
        }
        .and_then(UnitVector3::normalized);
        match normal {
            Some(vector) => ReadDirection::Explicit {
                vector,
                source: ReadDirectionSource::ProfileNormal,
            },
            None => ReadDirection::ProfileNormal,
        }
    };
    let from_profile_normal = !use_custom && reference_axis.is_none();
    let pocket_flip = kind.contains("Pocket") && side != 2 && from_profile_normal;
    if pocket_flip ^ required!(super::bool_selector(ctx, properties, "Reversed", false)?) {
        direction = direction.reversed();
    }
    let along_profile_normal = Some(required!(super::bool_selector(
        ctx,
        properties,
        "AlongSketchNormal",
        true
    )?));
    let allow_multi_profile_faces = Some(required!(super::bool_selector(
        ctx,
        properties,
        "AllowMultiFace",
        false
    )?));
    Ok(Some(finish(
        class,
        carried,
        direction,
        extent,
        ShapeFlags {
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            along_profile_normal,
            allow_multi_profile_faces,
        },
    )))
}

fn finish(
    class: ExtrudeClass,
    carried: Carried,
    direction: ReadDirection,
    extent: ReadExtent,
    shape: ShapeFlags,
) -> ReadExtrude {
    let boolean = match class {
        ExtrudeClass::PartExtrusion => ReadBoolean::NewBody,
        ExtrudeClass::Pocket => ReadBoolean::Cut,
        ExtrudeClass::Pad => ReadBoolean::additive(carried.starts_body),
    };
    ReadExtrude {
        class,
        profile: carried.profile,
        profile_normal: carried.profile_normal,
        direction,
        extent,
        boolean,
        solid: shape.solid,
        face_maker: shape.face_maker,
        inner_wire_taper: shape.inner_wire_taper,
        along_profile_normal: shape.along_profile_normal,
        allow_multi_profile_faces: shape.allow_multi_profile_faces,
    }
}

fn termination(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    side: u8,
    legacy_two_lengths: bool,
) -> Result<Option<ReadTermination>, CodecError> {
    let suffix = if side == 1 { "" } else { "2" };
    let termination_type = if legacy_two_lengths {
        0
    } else {
        required!(super::enumeration_selector(
            ctx,
            properties,
            &format!("Type{suffix}"),
            0
        )?)
    };
    let offset = if super::property(properties, &format!("Offset{suffix}")).is_some() {
        Some(Length::from_assigned_real(required!(super::scalar_named(
            ctx,
            properties,
            &format!("Offset{suffix}"),
        )?)))
    } else {
        None
    };
    Ok(match termination_type {
        0 => Some(ReadTermination::Blind(required!(
            NonZeroLength::from_assigned_real(required!(super::scalar_named(
                ctx,
                properties,
                &format!("Length{suffix}"),
            )?))
        ))),
        1 if kind.contains("Pocket") => Some(ReadTermination::ThroughAll),
        1 => Some(ReadTermination::ToLast),
        2 => Some(ReadTermination::ToFirst),
        3 => Some(ReadTermination::ToFace {
            selection: links.selection(required!(super::singular_operand(
                properties,
                &format!("UpToFace{suffix}")
            ))),
            offset,
        }),
        5 => Some(ReadTermination::ToShape {
            selection: links.selection(required!(super::singular_operand(
                properties,
                &format!("UpToShape{suffix}")
            ))),
        }),
        _ => None,
    })
}

/// The draft angle under `key`, in canonical radians.
///
/// `FreeCAD` writes every taper property and spells "no draft" with the native
/// sentinel `0`, so a stated zero is no draft. A stated non-zero angle is
/// degrees. A value that is not a slope is a malformed property.
fn taper_angle(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    key: &str,
) -> Result<Option<SlopeAngle>, CodecError> {
    let Some(degrees) =
        super::scalar_named(ctx, properties, key)?.filter(|angle| angle.get() != 0.0)
    else {
        return Ok(None);
    };
    SlopeAngle::try_from(degrees.get().to_radians())
        .map(Some)
        .map_err(|error| CodecError::malformed(format_args!("{key}: {error}")))
}

fn legacy_two_lengths(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<bool, CodecError> {
    Ok(super::property(properties, "SideType").is_none()
        && super::enumeration_selector(ctx, properties, "Type", 0)? == Some(4))
}

/// 0 one-sided, 1 two-sided, 2 midplane.
fn side_type(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<u64>, CodecError> {
    Ok(if legacy_two_lengths(ctx, properties)? {
        Some(1)
    } else if required!(super::bool_selector(ctx, properties, "Midplane", false)?) {
        Some(2)
    } else if super::property(properties, "SideType").is_some() {
        super::enumeration_selector(ctx, properties, "SideType", 0)?
    } else {
        Some(0)
    })
}
