// SPDX-License-Identifier: Apache-2.0
//! Patterns, mirrors, and multi-transforms of a Body as their properties
//! store them.
//!
//! [`ReadPattern::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::patterns::{
    CompositePattern, PatternKind, PatternScaleCenter, PatternSeed, PatternStage, PatternTransform,
    StagePatternKind,
};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{FeatureId, FeatureOperation};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveAngle, PositiveLength, PositiveReal};
use cadmpeg_ir::units::UnitVector3;

use super::{PropertyRecord, MAX_SKETCH_RECORDS};
use crate::native::{EntryRecord, LinkTarget, ObjectRecord};

/// The instance locations along one run: millimetres or degrees from the
/// seed, which is the first, in strictly ascending order.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadLocations {
    pub(super) values: Vec<FiniteReal>,
    /// `Mode` is `Offset`: the spacing is stored and not the extent.
    pub(super) by_offset: bool,
    /// `Spacings` or `SpacingPattern` is stored.
    pub(super) varied: bool,
}

impl ReadLocations {
    /// The step, where the locations are evenly spaced.
    pub(super) fn step(&self) -> Option<FiniteReal> {
        let step = *self.values.get(1)?;
        self.values
            .windows(2)
            .all(|pair| {
                (pair[1].get() - pair[0].get() - step.get()).abs()
                    <= f64::EPSILON * step.get().abs()
            })
            .then_some(step)
    }

    /// The whole angle of the run, where the locations are evenly spaced
    /// angles.
    pub(super) fn turn(&self, count: u32) -> Option<PositiveAngle> {
        PositiveAngle::new((self.step()?.get() * f64::from(count - 1)).to_radians())
    }
}

/// The reference of a run: a link property, which the design states as a
/// selection, or a stored vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadReference {
    Vector,
    Link(Option<String>),
}

/// A run along a direction.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadLinear {
    /// After `Reversed`. `None` where the reference is not read.
    pub(super) direction: Option<UnitVector3>,
    pub(super) reference: ReadReference,
    pub(super) reversed: bool,
    pub(super) count: u32,
    pub(super) offsets: ReadLocations,
}

/// A run about an axis.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadPolar {
    pub(super) origin: FinitePoint3,
    /// After `Reversed`.
    pub(super) direction: UnitVector3,
    pub(super) reference: ReadReference,
    pub(super) reversed: bool,
    pub(super) count: u32,
    pub(super) angles: ReadLocations,
}

/// One transformation of a pattern.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadStage {
    Linear(ReadLinear),
    Polar(ReadPolar),
    Mirror {
        /// The `MirrorPlane` property.
        reference: String,
        /// The origin and normal of the plane, where the reference is read.
        plane: Option<(FinitePoint3, UnitVector3)>,
    },
    /// About the centroid of the first seed.
    Scale {
        factor: PositiveReal,
        count: u32,
    },
}

/// The layout of a pattern.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadLayout {
    Single(ReadStage),
    /// A linear pattern with a second direction.
    Grid(Box<[ReadLinear; 2]>),
    /// A multi-transform.
    Stages(Vec<ReadStage>),
}

/// One pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPattern {
    /// At least one.
    pub(super) seeds: Vec<FeatureId>,
    pub(super) layout: ReadLayout,
}

impl ReadPattern {
    /// The feature-arena copy. `None` where the arena refuses the layout.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let pattern = match &self.layout {
            ReadLayout::Single(single) => single.arena()?.widen(),
            ReadLayout::Grid(grid) => composite(grid.iter().map(ReadLinear::arena))?,
            ReadLayout::Stages(stages) => composite(stages.iter().map(ReadStage::arena))?,
        };
        Some(FeatureOperation::Pattern {
            seeds: self
                .seeds
                .iter()
                .cloned()
                .map(PatternSeed::Feature)
                .collect(),
            pattern,
        })
    }
}

fn composite(stages: impl Iterator<Item = Option<StagePatternKind>>) -> Option<PatternKind> {
    let stages = stages
        .map(|pattern| {
            Some(PatternStage {
                pattern: Box::new(pattern?),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    PatternKind::new(PatternTransform::Composite {
        stages: CompositePattern::new(stages).ok()?,
    })
    .ok()
}

impl ReadStage {
    fn arena(&self) -> Option<StagePatternKind> {
        match self {
            Self::Linear(read) => read.arena(),
            Self::Polar(read) => {
                let transform = if read.angles.step().is_some() {
                    PatternTransform::Circular {
                        axis_origin: read.origin,
                        axis_dir: FeatureDirection3::from(read.direction),
                        angle: read.angles.turn(read.count)?,
                        count: read.count,
                    }
                } else {
                    PatternTransform::CircularAngles {
                        axis_origin: read.origin,
                        axis_dir: read.direction,
                        angles: read
                            .angles
                            .values
                            .iter()
                            .map(|angle| Angle::new(angle.get().to_radians()))
                            .collect::<Option<Vec<_>>>()?,
                    }
                };
                PatternKind::new(transform).ok()
            }
            Self::Mirror { reference, plane } => PatternKind::new(match plane {
                Some((origin, normal)) => PatternTransform::Mirror {
                    plane_origin: *origin,
                    plane_normal: FeatureDirection3::from(*normal),
                },
                None => PatternTransform::MirrorReference {
                    plane: FaceSelection::Native(reference.clone()),
                },
            })
            .ok(),
            Self::Scale { factor, count } => PatternKind::new(PatternTransform::Scale {
                center: PatternScaleCenter::FirstSeedCentroid,
                final_factor: *factor,
                count: *count,
            })
            .ok(),
        }
    }
}

impl ReadLinear {
    fn arena(&self) -> Option<StagePatternKind> {
        let direction = self.direction.map(FeatureDirection3::from);
        PatternKind::new(match self.offsets.step() {
            Some(step) => PatternTransform::Linear {
                direction,
                spacing: PositiveLength::from_assigned_real(step)?,
                count: self.count,
                second: None,
                omitted_instances: Vec::new(),
                symmetric: false,
            },
            None => PatternTransform::LinearOffsets {
                direction,
                offsets: self
                    .offsets
                    .values
                    .iter()
                    .map(|offset| Length::from_assigned_real(*offset))
                    .collect(),
            },
        })
        .ok()
    }
}

/// What the read of a pattern takes from the document beside its properties.
#[derive(Clone, Copy)]
pub(super) struct Sources<'a, 'b> {
    pub(super) features: &'a HashMap<&'b str, FeatureId>,
    pub(super) objects: &'a [ObjectRecord],
    pub(super) properties_by_owner: &'a HashMap<&'b str, Vec<&'b PropertyRecord>>,
    pub(super) entries: &'a [EntryRecord],
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Result<Option<ReadPattern>, CodecError> {
    let seeds = required!(seeds(owner, properties, sources));
    let layout = if kind.ends_with("MultiTransform") {
        let transformations = required!(super::property(properties, "Transformations"));
        if transformations.links().is_empty() {
            return Ok(None);
        }
        let mut stages = Vec::new();
        for link in transformations.links() {
            let target = required!(link.as_ref().and_then(LinkTarget::object));
            let object = required!(sources
                .objects
                .iter()
                .find(|object| object.id().as_str() == target));
            let owned = required!(sources.properties_by_owner.get(target));
            match required!(read_layout(ctx, &object.type_name, owned, sources)?) {
                ReadLayout::Single(stage) => stages.push(stage),
                ReadLayout::Grid(_) | ReadLayout::Stages(_) => return Ok(None),
            }
        }
        ReadLayout::Stages(stages)
    } else {
        required!(read_layout(ctx, kind, properties, sources)?)
    };
    let read = ReadPattern { seeds, layout };
    Ok(read.arena().is_some().then_some(read))
}

/// The features a pattern repeats: its `Originals`, its `BaseFeature`, those
/// of the multi-transform that lists it, or the member before it in its Body.
fn seeds(
    owner: &str,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Option<Vec<FeatureId>> {
    let Sources {
        features, objects, ..
    } = sources;
    let originals = super::property(properties, "Originals")
        .filter(|property| !property.links().is_empty())
        .or_else(|| {
            super::property(properties, "BaseFeature").filter(|property| {
                property
                    .links()
                    .iter()
                    .flatten()
                    .any(|link| link.object().is_some_and(|object| !object.is_empty()))
            })
        });
    let Some(originals) = originals else {
        return stage_seeds(owner, sources)
            .or_else(|| Some(vec![implicit_predecessor(owner, sources)?.clone()]));
    };
    let mut seeds = Vec::new();
    for target in originals
        .links()
        .iter()
        .filter_map(|link| link.as_ref()?.object())
    {
        if let Some(feature) = features.get(target) {
            seeds.push(feature.clone());
        } else if !objects.iter().any(|object| {
            object.id().as_str() == target
                && matches!(
                    object.type_name.as_str(),
                    "App::Line" | "App::Plane" | "App::Point" | "App::CoordinateSystem"
                )
        }) {
            return None;
        }
    }
    (!seeds.is_empty()).then_some(seeds)
}

fn stage_seeds(stage: &str, sources: Sources<'_, '_>) -> Option<Vec<FeatureId>> {
    for consumer in sources.objects {
        let Some(owned) = sources.properties_by_owner.get(consumer.id().as_str()) else {
            continue;
        };
        let Some(transformations) = super::property(owned, "Transformations") else {
            continue;
        };
        if !transformations
            .links()
            .iter()
            .any(|link| link.as_ref().and_then(LinkTarget::object) == Some(stage))
        {
            continue;
        }
        let Some(originals) = super::property(owned, "Originals")
            .filter(|property| !property.links().is_empty())
            .or_else(|| super::property(owned, "BaseFeature"))
        else {
            continue;
        };
        let seeds = originals
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
            .map(|object| sources.features.get(object).cloned())
            .collect::<Option<Vec<_>>>();
        if let Some(seeds) = seeds.filter(|seeds| !seeds.is_empty()) {
            return Some(seeds);
        }
    }
    None
}

fn implicit_predecessor<'a>(owner: &str, sources: Sources<'a, '_>) -> Option<&'a FeatureId> {
    sources.objects.iter().find_map(|object| {
        let owned = sources.properties_by_owner.get(object.id().as_str())?;
        let members = super::body_membership_property(owned)?;
        let position = members
            .links()
            .iter()
            .position(|link| link.as_ref().and_then(LinkTarget::object) == Some(owner))?;
        members.links()[..position]
            .iter()
            .rev()
            .filter_map(|link| link.as_ref()?.object())
            .find_map(|member| sources.features.get(member))
    })
}

fn read_layout(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Result<Option<ReadLayout>, CodecError> {
    let Sources {
        objects,
        properties_by_owner,
        ..
    } = sources;
    if kind.ends_with("Mirrored") {
        let plane =
            match super::plane_reference(properties, "MirrorPlane", objects, properties_by_owner) {
                Some((origin, normal)) => Some((required!(FinitePoint3::new(origin)), normal)),
                None => None,
            };
        let reference = required!(super::property(properties, "MirrorPlane"));
        return Ok(Some(ReadLayout::Single(ReadStage::Mirror {
            reference: reference.id.clone(),
            plane,
        })));
    }
    let count = required!(if kind.ends_with("Scaled") {
        super::integer_selector(ctx, properties, "Occurrences", 2)?
    } else {
        let absent_default = if kind.ends_with("PolarPattern") { 3 } else { 2 };
        super::integer_constraint_selector(ctx, properties, "Occurrences", absent_default, true)?
    });
    let count = required!(admitted_count(count));
    let mode = required!(super::enumeration_selector(ctx, properties, "Mode", 0)?);
    if kind.ends_with("Scaled") {
        let factor = required!(PositiveReal::from_finite(required!(super::scalar_named(
            ctx, properties, "Factor"
        )?)));
        return Ok((count >= 2).then_some(ReadLayout::Single(ReadStage::Scale { factor, count })));
    }
    if kind.ends_with("LinearPattern") {
        let first = required!(read_linear(ctx, properties, "", count, mode, sources)?);
        let count2 = required!(super::integer_constraint_selector(
            ctx,
            properties,
            "Occurrences2",
            1,
            false
        )?);
        let count2 = required!(admitted_count(count2));
        if count2 == 1 {
            return Ok(Some(ReadLayout::Single(ReadStage::Linear(first))));
        }
        let mode2 = required!(super::enumeration_selector(ctx, properties, "Mode2", 0)?);
        let second = required!(read_linear(ctx, properties, "2", count2, mode2, sources)?);
        return Ok(Some(ReadLayout::Grid(Box::new([first, second]))));
    }
    if kind.ends_with("PolarPattern") {
        let (origin, direction) = required!(super::axis_reference(
            ctx,
            properties,
            "Axis",
            objects,
            properties_by_owner
        )?);
        let reversed = required!(super::bool_selector(ctx, properties, "Reversed", false)?);
        let origin = required!(FinitePoint3::new(origin));
        let angles = required!(read_locations(
            ctx,
            properties,
            "",
            count,
            mode,
            "Angle",
            sources.entries
        )?);
        return Ok(Some(ReadLayout::Single(ReadStage::Polar(ReadPolar {
            origin,
            direction: if reversed {
                direction.reversed()
            } else {
                direction
            },
            reference: reference(properties, "Axis"),
            reversed,
            count,
            angles,
        }))));
    }
    Ok(None)
}

fn admitted_count(count: u64) -> Option<u32> {
    if count == 0 || count > cadmpeg_core::decode::u64_from_index(MAX_SKETCH_RECORDS) {
        return None;
    }
    u32::try_from(count).ok()
}

fn reference(properties: &[&PropertyRecord], name: &str) -> ReadReference {
    match super::property(properties, name) {
        Some(property) if property.type_name == "App::PropertyVector" => ReadReference::Vector,
        property => ReadReference::Link(property.map(|property| property.id.clone())),
    }
}

fn read_linear(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    suffix: &str,
    count: u32,
    mode: u64,
    sources: Sources<'_, '_>,
) -> Result<Option<ReadLinear>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
    let direction = super::axis_reference(
        ctx,
        properties,
        &name("Direction"),
        sources.objects,
        sources.properties_by_owner,
    )?
    .map(|(_, direction)| direction);
    let reversed = required!(super::bool_selector(
        ctx,
        properties,
        &name("Reversed"),
        false
    )?);
    let offsets = required!(read_locations(
        ctx,
        properties,
        suffix,
        count,
        mode,
        "Length",
        sources.entries
    )?);
    Ok(Some(ReadLinear {
        direction: if reversed {
            direction.map(UnitVector3::reversed)
        } else {
            direction
        },
        reference: reference(properties, &name("Direction")),
        reversed,
        count,
        offsets,
    }))
}

/// The locations of `count` instances. `extent` names the property that holds
/// the whole extent in mode 0. Mode 1 stores the spacing in `Offset`.
pub(super) fn read_locations(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    suffix: &str,
    count: u32,
    mode: u64,
    extent: &str,
    entries: &[EntryRecord],
) -> Result<Option<ReadLocations>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
    let list = |name: &str| match super::property(properties, name) {
        Some(property) => super::numeric_list(ctx, property, entries),
        None => Ok(Some(Vec::new())),
    };
    let intervals = usize::try_from(count)
        .map_err(|_| CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize")))?
        - 1;
    let spacing = if count == 1 {
        Vec::new()
    } else {
        match mode {
            0 => {
                let extent = required!(super::scalar_named(ctx, properties, &name(extent))?);
                let interval = required!(FiniteReal::new(extent.get() / f64::from(count - 1)));
                ctx.alloc_filled(intervals, interval, "freecad pattern intervals")?
            }
            1 => {
                let fallback = required!(super::scalar_named(ctx, properties, &name("Offset"))?);
                let spacings = required!(list(&name("Spacings"))?);
                let pattern = required!(list(&name("SpacingPattern"))?);
                if !spacings.is_empty() && spacings.len() != intervals {
                    return Ok(None);
                }
                let mut values = Vec::new();
                for index in 0..intervals {
                    let explicit = spacings
                        .get(index)
                        .copied()
                        .filter(|value| value.get() != -1.0);
                    values.push(if let Some(explicit) = explicit {
                        explicit
                    } else if pattern.len() > 1 {
                        pattern[index % pattern.len()]
                    } else {
                        fallback
                    });
                }
                values
            }
            _ => return Ok(None),
        }
    };
    let mut values = vec![FiniteReal::ZERO];
    let mut location = FiniteReal::ZERO;
    for interval in spacing {
        let interval = required!(PositiveReal::from_finite(interval));
        location = required!(FiniteReal::new(location.get() + interval.get()));
        values.push(location);
    }
    let stores = |base: &str| super::property(properties, &name(base)).is_some();
    Ok(Some(ReadLocations {
        values,
        by_offset: mode == 1,
        varied: stores("Spacings") || stores("SpacingPattern"),
    }))
}
