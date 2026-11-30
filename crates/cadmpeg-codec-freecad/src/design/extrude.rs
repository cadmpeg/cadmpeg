// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion as its properties store it.
//!
//! [`ReadExtrude::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::{
    ExtrudeDirection as ArenaDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart,
    ExtrusionDirectionSource, LinearTermination,
};
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::sweeps::{FaceMaker, InnerWireTaper};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroLength, SlopeAngle};
use cadmpeg_ir::sketches::{Sketch, SketchId};
use cadmpeg_ir::units::UnitVector3;

use super::PropertyRecord;

macro_rules! required {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

/// Which extrude the object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtrudeClass {
    Pad,
    Pocket,
    PartExtrusion,
}

/// The profile link, resolved to the sketch or feature it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadProfile {
    Sketch(SketchId),
    Feature(FeatureId),
    /// The link property, where the target is not a sketch or a feature.
    Native(String),
    Unresolved(String),
}

/// Where an explicit direction comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadDirectionSource {
    Custom,
    /// The direction-link property.
    Edge(String),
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
        property: String,
        offset: Option<Length>,
    },
    ToShape {
        property: String,
    },
}

/// One side: its termination and its draft, where the taper property is not
/// the stored zero.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadSide {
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

/// The boolean the extrude applies. A pad that starts its body is `NewBody`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBoolean {
    NewBody,
    Join,
    Cut,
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
    /// A pocket or a cut that is the first solid of an empty body.
    pub(super) removal_without_base: bool,
    pub(super) solid: Option<bool>,
    /// Face-maker class, where the extrusion states one the mode agrees with.
    pub(super) face_maker: Option<String>,
    pub(super) inner_wire_taper: Option<ReadInnerTaper>,
    pub(super) along_profile_normal: Option<bool>,
    pub(super) allow_multi_profile_faces: Option<bool>,
}

/// Sketch ids, feature dependencies, and whether this object starts its body.
pub(super) struct Links<'a> {
    pub(super) sketch_ids: &'a HashMap<&'a str, SketchId>,
    pub(super) dependencies: &'a HashMap<(&'a str, &'a str), FeatureId>,
    pub(super) starts_body: bool,
}

/// Drafts the extent kind carries. `second` is read only for a two-sided extent.
struct Drafts {
    taper: Option<SlopeAngle>,
    second: Option<SlopeAngle>,
    reverse: Option<SlopeAngle>,
}

/// The profile and the document facts both extent readers share.
struct Carried<'a> {
    profile: ReadProfile,
    profile_normal: Option<Vector3>,
    sketches: &'a [Sketch],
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

impl ReadExtrude {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureDefinition {
        let face_maker = self
            .face_maker
            .as_ref()
            .and_then(|class| FaceMaker::new(class.clone()));
        let inner_wire_taper = self.inner_wire_taper.map(|taper| match taper {
            ReadInnerTaper::Inverted => InnerWireTaper::Inverted,
            ReadInnerTaper::SameAsOuter => InnerWireTaper::SameAsOuter,
        });
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: arena_profile(&self.profile),
            direction: arena_direction(&self.direction),
            start: ExtrudeStart::ProfilePlane {},
            extent: arena_extent(&self.extent),
            op: match self.boolean {
                ReadBoolean::NewBody => BooleanOp::NewBody,
                ReadBoolean::Join => BooleanOp::Join,
                ReadBoolean::Cut => BooleanOp::Cut,
            },
            solid: self.solid,
            face_maker,
            inner_wire_taper,
            length_along_profile_normal: self.along_profile_normal,
            allow_multi_profile_faces: self.allow_multi_profile_faces,
        })
    }
}

/// Whether `definition` still carries the extrude. A cycle or a malformed
/// refine replaces it, and the design then has no extrude record.
pub(super) fn holds_extrude(definition: &FeatureDefinition) -> bool {
    matches!(
        definition,
        FeatureDefinition::Operation(FeatureOperation::Extrude { .. })
            | FeatureDefinition::PostProcess {
                operation: FeatureOperation::Extrude { .. },
                ..
            }
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    profile_normal: Option<Vector3>,
    sketches: &[Sketch],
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
        sketches,
        drafts: Drafts {
            second: if side_type(ctx, properties)? == Some(1) {
                taper_angle(ctx, properties, "TaperAngle2")?
            } else {
                None
            },
            taper: taper_angle(ctx, properties, "TaperAngle")?,
            reverse: taper_angle(ctx, properties, "TaperAngleRev")?,
        },
        starts_body: links.starts_body,
    };
    if kind == "Part::Extrusion" {
        return part_extrusion(ctx, properties, carried);
    }
    pad(ctx, kind, class, properties, carried)
}

/// The profile link, read from the property. A link that names nothing is
/// `Unresolved`: the property is present, and its target is not.
pub(super) fn read_link(
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    dependencies: &HashMap<(&str, &str), FeatureId>,
) -> ReadProfile {
    let Some((property, target)) = super::profile_target(properties) else {
        return ReadProfile::Unresolved(owner.to_owned());
    };
    if let Some(sketch) = sketches.get(target) {
        ReadProfile::Sketch(sketch.clone())
    } else if let Some(feature) = dependencies.get(&(owner, target)) {
        ReadProfile::Feature(feature.clone())
    } else {
        ReadProfile::Native(property.id.clone())
    }
}

/// The `Profile` and `Sections` links, in property order then link order.
pub(super) fn read_sections(
    owner: &str,
    properties: &[&PropertyRecord],
    sketches: &HashMap<&str, SketchId>,
    dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Vec<ReadProfile> {
    let mut profiles = Vec::new();
    for property in super::property(properties, "Profile")
        .into_iter()
        .chain(super::property(properties, "Sections"))
    {
        for link in property.links().iter().flatten() {
            if link.document().is_some() {
                profiles.push(ReadProfile::Native(property.id.clone()));
                continue;
            }
            let Some(object) = link.object() else {
                continue;
            };
            profiles.push(
                match (sketches.get(object), dependencies.get(&(owner, object))) {
                    (Some(sketch), _) => ReadProfile::Sketch(sketch.clone()),
                    (None, Some(feature)) => ReadProfile::Feature(feature.clone()),
                    (None, None) => ReadProfile::Native(object.to_owned()),
                },
            );
        }
    }
    profiles
}

pub(super) fn as_profile_ref(profile: &ReadProfile) -> ProfileRef {
    ProfileRef::Planar(as_planar(profile))
}

pub(super) fn as_planar(profile: &ReadProfile) -> PlanarProfileRef {
    match profile {
        ReadProfile::Sketch(id) => PlanarProfileRef::Sketch(id.clone()),
        ReadProfile::Feature(id) => PlanarProfileRef::Feature(id.clone()),
        ReadProfile::Native(name) => PlanarProfileRef::Native(name.clone()),
        ReadProfile::Unresolved(owner) => PlanarProfileRef::Unresolved(owner.clone()),
    }
}

fn read_profile(owner: &str, properties: &[&PropertyRecord], links: &Links<'_>) -> ReadProfile {
    let read = read_link(owner, properties, links.sketch_ids, links.dependencies);
    if let ReadProfile::Unresolved(_) = &read {
        return ["Profile", "Sketch", "Base", "Source"]
            .iter()
            .find_map(|name| super::property(properties, name))
            .map_or(read, |property| ReadProfile::Native(property.id.clone()));
    }
    read
}

fn part_extrusion(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    carried: Carried<'_>,
) -> Result<Option<ReadExtrude>, CodecError> {
    let Carried {
        profile,
        profile_normal,
        sketches,
        drafts,
        ..
    } = &carried;
    let face_maker_class = match super::property(properties, "FaceMakerClass") {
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
                ReadDirectionSource::Edge(reference.id.clone()),
            )
        }
        2 => (
            match profile {
                ReadProfile::Sketch(sketch_id) => sketches
                    .iter()
                    .find(|sketch| sketch.id == *sketch_id)
                    .and_then(Sketch::resolved_placement)
                    .map(|(_, normal, _)| normal.get())
                    .or(*profile_normal),
                _ => *profile_normal,
            }
            .or(raw_direction.map(cadmpeg_ir::features::geometry::FiniteVector3::get))
            .and_then(UnitVector3::normalized),
            ReadDirectionSource::ProfileNormal,
        ),
        _ => return Ok(None),
    };
    let signed_length = |name| -> Result<_, CodecError> {
        Ok(match super::scalar_named(ctx, properties, name)? {
            Some(value) => Some(value),
            None => Some(FiniteReal::ZERO),
        })
    };
    let mut forward = required!(signed_length("LengthFwd")?).get();
    let reverse = required!(signed_length("LengthRev")?).get();
    if forward == 0.0 && reverse == 0.0 {
        forward = required!(direction_magnitude.filter(|value| value.is_finite() && *value > 0.0));
    }
    let symmetric = required!(super::bool_selector(ctx, properties, "Symmetric", false)?);
    let (extent, reverse_direction) = if symmetric {
        (
            ReadExtent::Symmetric {
                side: ReadSide {
                    termination: ReadTermination::Blind(required!(NonZeroLength::new(required!(
                        (forward != 0.0).then_some(forward.abs())
                    )))),
                    draft: drafts.taper,
                },
            },
            false,
        )
    } else {
        let forward_travel = (forward != 0.0).then_some((forward, drafts.taper));
        let reverse_travel = (reverse != 0.0).then_some((-reverse, drafts.reverse));
        let same_side = forward_travel
            .zip(reverse_travel)
            .is_some_and(|((first, _), (second, _))| first.signum() == second.signum());
        if same_side && drafts.taper != drafts.reverse {
            return Ok(None);
        }
        let farthest = |positive: bool| {
            [forward_travel, reverse_travel]
                .into_iter()
                .flatten()
                .filter(|(travel, _)| (*travel > 0.0) == positive)
                .max_by(|left, right| left.0.abs().total_cmp(&right.0.abs()))
        };
        match (farthest(true), farthest(false)) {
            (Some((length, draft)), None) => (
                ReadExtent::OneSided {
                    side: ReadSide {
                        termination: ReadTermination::Blind(required!(NonZeroLength::new(length))),
                        draft,
                    },
                },
                false,
            ),
            (None, Some((length, draft))) => (
                ReadExtent::OneSided {
                    side: ReadSide {
                        termination: ReadTermination::Blind(required!(NonZeroLength::new(-length))),
                        draft,
                    },
                },
                true,
            ),
            (Some((first, first_draft)), Some((second, second_draft))) => (
                ReadExtent::TwoSided {
                    first: ReadSide {
                        termination: ReadTermination::Blind(required!(NonZeroLength::new(first))),
                        draft: first_draft,
                    },
                    second: ReadSide {
                        termination: ReadTermination::Blind(required!(NonZeroLength::new(-second))),
                        draft: second_draft,
                    },
                },
                false,
            ),
            (None, None) => return Ok(None),
        }
    };
    let reversed =
        reverse_direction ^ required!(super::bool_selector(ctx, properties, "Reversed", false)?);
    let direction = match vector {
        Some(vector) => ReadDirection::Explicit {
            vector: if reversed { vector.reversed() } else { vector },
            source,
        },
        None if reversed => ReadDirection::ReversedProfileNormal,
        None => ReadDirection::ProfileNormal,
    };
    let face_maker = if super::property(properties, "FaceMakerClass").is_some() {
        let maker = required!(FaceMaker::new(required!(face_maker_class)));
        if super::property(properties, "FaceMakerMode").is_some()
            && required!(u32::try_from(required!(super::integer_property(
                ctx,
                properties,
                "FaceMakerMode"
            )?))
            .ok())
                != maker.mode()
        {
            return Ok(None);
        }
        Some(maker.as_str().to_owned())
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

fn pad(
    ctx: &DecodeContext<'_>,
    kind: &str,
    class: ExtrudeClass,
    properties: &[&PropertyRecord],
    carried: Carried<'_>,
) -> Result<Option<ReadExtrude>, CodecError> {
    let Carried {
        profile,
        profile_normal,
        sketches,
        drafts,
        ..
    } = &carried;
    let legacy_two_lengths = legacy_two_lengths(ctx, properties)?;
    let side = required!(side_type(ctx, properties)?);
    let extent = match side {
        0 => ReadExtent::OneSided {
            side: ReadSide {
                termination: required!(termination(ctx, kind, properties, 1, legacy_two_lengths)?),
                draft: drafts.taper,
            },
        },
        1 => ReadExtent::TwoSided {
            first: ReadSide {
                termination: required!(termination(ctx, kind, properties, 1, legacy_two_lengths)?),
                draft: drafts.taper,
            },
            second: ReadSide {
                termination: required!(termination(ctx, kind, properties, 2, legacy_two_lengths)?),
                draft: drafts.second,
            },
        },
        2 => ReadExtent::Symmetric {
            side: ReadSide {
                termination: required!(termination(ctx, kind, properties, 1, legacy_two_lengths)?),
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
            source: ReadDirectionSource::Edge(reference_axis.id.clone()),
        }
    } else {
        let normal = match &profile {
            ReadProfile::Sketch(sketch_id) => sketches
                .iter()
                .find(|sketch| sketch.id == *sketch_id)
                .and_then(Sketch::resolved_placement)
                .map(|(_, normal, _)| normal.get())
                .or(*profile_normal),
            ReadProfile::Native(_) => *profile_normal,
            ReadProfile::Feature(_) | ReadProfile::Unresolved(_) => return Ok(None),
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
    carried: Carried<'_>,
    direction: ReadDirection,
    extent: ReadExtent,
    shape: ShapeFlags,
) -> ReadExtrude {
    let boolean = match class {
        ExtrudeClass::PartExtrusion => ReadBoolean::NewBody,
        ExtrudeClass::Pocket => ReadBoolean::Cut,
        ExtrudeClass::Pad if carried.starts_body => ReadBoolean::NewBody,
        ExtrudeClass::Pad => ReadBoolean::Join,
    };
    let removal_without_base = carried.starts_body && matches!(boolean, ReadBoolean::Cut);
    ReadExtrude {
        class,
        profile: carried.profile,
        profile_normal: carried.profile_normal,
        direction,
        extent,
        boolean,
        removal_without_base,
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
            property: required!(super::singular_operand(
                properties,
                &format!("UpToFace{suffix}")
            ))
            .id
            .clone(),
            offset,
        }),
        5 => Some(ReadTermination::ToShape {
            property: required!(super::singular_operand(
                properties,
                &format!("UpToShape{suffix}")
            ))
            .id
            .clone(),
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

fn arena_profile(profile: &ReadProfile) -> ProfileRef {
    ProfileRef::Planar(match profile {
        ReadProfile::Sketch(id) => PlanarProfileRef::Sketch(id.clone()),
        ReadProfile::Feature(id) => PlanarProfileRef::Feature(id.clone()),
        ReadProfile::Native(name) => PlanarProfileRef::Native(name.clone()),
        ReadProfile::Unresolved(owner) => PlanarProfileRef::Unresolved(owner.clone()),
    })
}

fn arena_direction(direction: &ReadDirection) -> ArenaDirection {
    match direction {
        ReadDirection::ProfileNormal => ArenaDirection::ProfileNormal {},
        ReadDirection::ReversedProfileNormal => ArenaDirection::ReversedProfileNormal {},
        ReadDirection::Explicit { vector, source } => ArenaDirection::Explicit {
            vector: FeatureDirection3::from(*vector),
            source: Some(match source {
                ReadDirectionSource::Custom => ExtrusionDirectionSource::Custom {},
                ReadDirectionSource::Edge(property) => ExtrusionDirectionSource::Edge {
                    reference: PathRef::Native(property.clone()),
                },
                ReadDirectionSource::ProfileNormal => ExtrusionDirectionSource::ProfileNormal {},
            }),
        },
    }
}

fn arena_extent(extent: &ReadExtent) -> ExtrudeExtent {
    let side = |side: &ReadSide| ExtrudeSide {
        termination: arena_termination(&side.termination),
        draft: side.draft,
    };
    match extent {
        ReadExtent::OneSided { side: value } => ExtrudeExtent::OneSided { side: side(value) },
        ReadExtent::TwoSided { first, second } => ExtrudeExtent::TwoSided {
            first: side(first),
            second: side(second),
        },
        ReadExtent::Symmetric { side: value } => ExtrudeExtent::Symmetric { side: side(value) },
    }
}

fn arena_termination(termination: &ReadTermination) -> LinearTermination {
    match termination {
        ReadTermination::Blind(length) => LinearTermination::Blind { length: *length },
        ReadTermination::ThroughAll => LinearTermination::ThroughAll {},
        ReadTermination::ToFirst => LinearTermination::ToFirst {},
        ReadTermination::ToLast => LinearTermination::ToLast {},
        ReadTermination::ToFace { property, offset } => LinearTermination::ToFace {
            face: FaceSelection::Native(property.clone()),
            offset: *offset,
        },
        ReadTermination::ToShape { property } => LinearTermination::ToShape {
            target: FaceSelection::Native(property.clone()),
        },
    }
}
