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

/// The spacing of the instances of one run, in millimetres or degrees.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadSpacing {
    /// Mode 0: from the first instance to the last. A whole turn is from the
    /// first instance to itself.
    Extent(FiniteReal),
    /// Mode 1: from each instance to the next.
    Gaps(ReadGaps),
}

/// The gaps between the instances of one run.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadGaps {
    /// `Offset`.
    pub(super) offset: FiniteReal,
    /// `Spacings`, where it holds a value per gap. `None` is the value -1.
    spacings: Vec<Option<FiniteReal>>,
    /// `SpacingPattern`, repeated over the gaps. Empty where it holds less
    /// than two values.
    pattern: Vec<FiniteReal>,
    /// Whether `Spacings` is empty or has one value per gap. `FreeCAD` pads
    /// and cuts another list, and the feature arena refuses it.
    fits: bool,
}

impl ReadGaps {
    /// The gap that its own value or the pattern states. `None` where it is
    /// `Offset`.
    pub(super) fn stored(&self, index: usize) -> Option<FiniteReal> {
        self.spacings.get(index).copied().flatten().or_else(|| {
            let index = index.checked_rem(self.pattern.len())?;
            self.pattern.get(index).copied()
        })
    }

    /// Whether each gap is `Offset`.
    pub(super) fn is_even(&self) -> bool {
        self.pattern.is_empty() && self.spacings.iter().all(Option::is_none)
    }
}

impl ReadSpacing {
    /// The instance locations of the feature-arena copy. `None` where an
    /// interval is not positive.
    fn locations(&self, count: u32) -> Option<Locations> {
        if matches!(self, Self::Gaps(gaps) if !gaps.fits) {
            return None;
        }
        let intervals = usize::try_from(count).ok()?.checked_sub(1)?;
        if intervals == 0 {
            return Some(Locations::seed());
        }
        let after = |location: FiniteReal, index: usize| {
            let interval = match self {
                Self::Extent(extent) => {
                    FiniteReal::new(extent.get() / f64::from(count.checked_sub(1)?))?
                }
                Self::Gaps(gaps) => gaps.stored(index).unwrap_or(gaps.offset),
            };
            let interval = PositiveReal::from_finite(interval)?;
            FiniteReal::new(location.get() + interval.get())
        };
        let step = after(FiniteReal::ZERO, 0)?;
        let mut even = true;
        let mut location = FiniteReal::ZERO;
        for index in 0..intervals {
            let next = after(location, index)?;
            even &=
                (next.get() - location.get() - step.get()).abs() <= f64::EPSILON * step.get().abs();
            location = next;
        }
        if even {
            return Some(Locations::Even(step));
        }
        let mut values = vec![FiniteReal::ZERO];
        let mut location = FiniteReal::ZERO;
        for index in 0..intervals {
            location = after(location, index)?;
            values.push(location);
        }
        Some(Locations::Each(values))
    }
}

/// The instance locations of the feature-arena copy of a run.
enum Locations {
    /// The step of evenly spaced locations.
    Even(FiniteReal),
    /// The seed, which is the first, and each other instance.
    Each(Vec<FiniteReal>),
}

impl Locations {
    /// The locations of a run of one instance.
    fn seed() -> Self {
        Self::Each(vec![FiniteReal::ZERO])
    }

    /// The locations of a run. A run with no spacing has one instance.
    fn of(spacing: Option<&ReadSpacing>, count: u32) -> Option<Self> {
        match spacing {
            Some(spacing) => spacing.locations(count),
            None => Some(Self::seed()),
        }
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
    /// `None` only where `count` is 1.
    pub(super) spacing: Option<ReadSpacing>,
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
    /// `None` only where `count` is 1.
    pub(super) spacing: Option<ReadSpacing>,
}

/// One transformation of a pattern.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadStage {
    Linear(ReadLinear),
    /// A linear pattern with a second direction.
    Grid(Box<[ReadLinear; 2]>),
    Polar(ReadPolar),
    Mirror {
        /// The `MirrorPlane` property.
        reference: String,
        /// The origin and normal of the plane, where the reference is read.
        plane: Option<(FinitePoint3, UnitVector3)>,
    },
    /// About the centroid of the first seed, or, for a whole shape, about its
    /// placement.
    Scale {
        factor: PositiveReal,
        count: u32,
    },
}

/// The layout of a pattern.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadLayout {
    Single(ReadStage),
    /// A multi-transform.
    Stages(Vec<ReadStage>),
}

/// What a pattern repeats, which `TransformMode` selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadSeeds {
    /// At least one.
    Features(Vec<FeatureId>),
    /// The shape of the feature before the pattern.
    WholeShape {
        /// `None` where the feature is not read.
        base: Option<FeatureId>,
        /// The seeds that the feature arena states.
        arena: Vec<FeatureId>,
    },
}

/// One pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPattern {
    pub(super) seeds: ReadSeeds,
    pub(super) layout: ReadLayout,
    /// Whether `TransformMode` is absent or one of its two values.
    pub(super) mode_is_read: bool,
}

impl ReadPattern {
    /// The feature-arena copy. `None` where the arena refuses the layout.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let pattern = match &self.layout {
            ReadLayout::Single(ReadStage::Grid(grid)) => {
                composite(grid.iter().map(ReadLinear::arena))?
            }
            ReadLayout::Single(single) => single.arena()?.widen(),
            ReadLayout::Stages(stages) => composite(stages.iter().map(ReadStage::arena))?,
        };
        let seeds = self.arena_seeds().iter().cloned();
        (!self.arena_seeds().is_empty()).then(|| FeatureOperation::Pattern {
            seeds: seeds.map(PatternSeed::Feature).collect(),
            pattern,
        })
    }

    /// The seeds of the feature-arena copy.
    pub(super) fn arena_seeds(&self) -> &[FeatureId] {
        match &self.seeds {
            ReadSeeds::Features(seeds) | ReadSeeds::WholeShape { arena: seeds, .. } => seeds,
        }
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
            // The arena has no one stage for two directions.
            Self::Grid(_) => None,
            Self::Polar(read) => read.arena(),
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

impl ReadPolar {
    fn arena(&self) -> Option<StagePatternKind> {
        let transform = match Locations::of(self.spacing.as_ref(), self.count)? {
            Locations::Even(step) => PatternTransform::Circular {
                axis_origin: self.origin,
                axis_dir: FeatureDirection3::from(self.direction),
                angle: PositiveAngle::new(
                    (step.get() * f64::from(self.count.checked_sub(1)?)).to_radians(),
                )?,
                count: self.count,
            },
            Locations::Each(angles) => PatternTransform::CircularAngles {
                axis_origin: self.origin,
                axis_dir: self.direction,
                angles: angles
                    .iter()
                    .map(|angle| Angle::new(angle.get().to_radians()))
                    .collect::<Option<Vec<_>>>()?,
            },
        };
        PatternKind::new(transform).ok()
    }
}

impl ReadLinear {
    fn arena(&self) -> Option<StagePatternKind> {
        let direction = self.direction.map(FeatureDirection3::from);
        let transform = match Locations::of(self.spacing.as_ref(), self.count)? {
            Locations::Even(step) => PatternTransform::Linear {
                direction,
                spacing: PositiveLength::from_assigned_real(step)?,
                count: self.count,
                second: None,
                omitted_instances: Vec::new(),
                symmetric: false,
            },
            Locations::Each(offsets) => PatternTransform::LinearOffsets {
                direction,
                offsets: offsets
                    .into_iter()
                    .map(Length::from_assigned_real)
                    .collect(),
            },
        };
        PatternKind::new(transform).ok()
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
    let originals = seeds(owner, properties, sources);
    let mode = super::enumeration_selector(ctx, properties, "TransformMode", 0)?;
    let seeds = match mode {
        Some(1) => ReadSeeds::WholeShape {
            base: base(owner, properties, sources),
            arena: originals.unwrap_or_default(),
        },
        _ => ReadSeeds::Features(required!(originals)),
    };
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
                ReadLayout::Stages(_) => return Ok(None),
            }
        }
        ReadLayout::Stages(stages)
    } else {
        required!(read_layout(ctx, kind, properties, sources)?)
    };
    Ok(Some(ReadPattern {
        seeds,
        layout,
        mode_is_read: matches!(mode, Some(0 | 1)),
    }))
}

/// The feature whose shape a pattern repeats whole: its `BaseFeature`, or the
/// member before it in its Body.
fn base(
    owner: &str,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Option<FeatureId> {
    let Some(property) = super::property(properties, "BaseFeature") else {
        return implicit_predecessor(owner, sources).cloned();
    };
    let object = property
        .links()
        .iter()
        .flatten()
        .find_map(LinkTarget::object)?;
    sources.features.get(object).cloned()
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
        return Ok(Some(ReadLayout::Single(ReadStage::Grid(Box::new([
            first, second,
        ])))));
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
        let spacing = read_spacing(ctx, properties, ("Angle", ""), count, mode, sources.entries)?;
        if spacing.is_none() && count > 1 {
            return Ok(None);
        }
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
            spacing,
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
    let spacing = read_spacing(
        ctx,
        properties,
        ("Length", suffix),
        count,
        mode,
        sources.entries,
    )?;
    if spacing.is_none() && count > 1 {
        return Ok(None);
    }
    Ok(Some(ReadLinear {
        direction: if reversed {
            direction.map(UnitVector3::reversed)
        } else {
            direction
        },
        reference: reference(properties, &name("Direction")),
        reversed,
        count,
        spacing,
    }))
}

/// The spacing of a run whose properties end with `suffix`. `extent` names the
/// one that holds the whole extent.
pub(super) fn read_spacing(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    (extent, suffix): (&str, &str),
    count: u32,
    mode: u64,
    entries: &[EntryRecord],
) -> Result<Option<ReadSpacing>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
    let list = |name: &str| match super::property(properties, name) {
        Some(property) => super::numeric_list(ctx, property, entries),
        None => Ok(Some(Vec::new())),
    };
    let intervals = usize::try_from(count)
        .map_err(|_| CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize")))?
        - 1;
    let spacing = match mode {
        0 => {
            let extent = required!(super::scalar_named(ctx, properties, &name(extent))?);
            if count > 1 && extent.get() <= 0.0 {
                return Ok(None);
            }
            ReadSpacing::Extent(extent)
        }
        1 => {
            let offset = required!(super::scalar_named(ctx, properties, &name("Offset"))?);
            let (mut spacings, mut pattern) = (Vec::new(), Vec::new());
            if count > 1 {
                spacings = required!(list(&name("Spacings"))?);
                pattern = required!(list(&name("SpacingPattern"))?);
            }
            let fits = spacings.is_empty() || spacings.len() == intervals;
            spacings.truncate(intervals);
            if pattern.len() < 2 {
                pattern.clear();
            }
            pattern.truncate(intervals);
            ReadSpacing::Gaps(ReadGaps {
                offset,
                spacings: spacings
                    .into_iter()
                    .map(|value| (value.get() != -1.0).then_some(value))
                    .collect(),
                pattern,
                fits,
            })
        }
        _ => return Ok(None),
    };
    // A spacing that varies is stated per instance.
    if matches!(&spacing, ReadSpacing::Gaps(gaps) if !gaps.is_even())
        || matches!(spacing.locations(count), Some(Locations::Each(_)))
    {
        ctx.charge_entities(u64::from(count), "freecad pattern locations")?;
    }
    Ok(Some(spacing))
}

#[cfg(test)]
mod tests {
    use super::{Locations, ReadGaps, ReadSpacing};
    use cadmpeg_ir::scalar::FiniteReal;

    fn finite(value: f64) -> FiniteReal {
        FiniteReal::new(value).unwrap()
    }

    fn step(spacing: &ReadSpacing, count: u32) -> Option<f64> {
        match spacing.locations(count).unwrap() {
            Locations::Even(step) => Some(step.get()),
            Locations::Each(_) => None,
        }
    }

    #[test]
    fn audit_regression_distinct_tiny_pattern_steps_stay_explicit() {
        let gaps = |values: [f64; 2]| {
            ReadSpacing::Gaps(ReadGaps {
                offset: finite(1.0),
                spacings: values.map(|value| Some(finite(value))).to_vec(),
                pattern: Vec::new(),
                fits: true,
            })
        };
        assert_eq!(step(&gaps([1e-16, 2e-16]), 3), None);
        assert_eq!(step(&gaps([1e-16, 1e-16]), 3), Some(1e-16));
    }

    #[test]
    fn an_even_run_has_one_step_and_no_locations() {
        let extent = ReadSpacing::Extent(finite(999_999.0));
        assert_eq!(step(&extent, 1_000_000), Some(1.0));
    }
}
