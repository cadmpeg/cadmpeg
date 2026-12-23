// SPDX-License-Identifier: Apache-2.0
//! Patterns, mirrors, and multi-transforms of a Body as their properties
//! store them.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::axis_line::{self, ReadAxis};
use super::operand::{Links, ReadLinePick, ReadSelection};
use super::pattern_copies::{self, Copies};
use super::{DesignReferenceGraph, PropertyRecord, MAX_SKETCH_RECORDS};
use crate::native::{LinkTarget, ObjectRecord};

/// Slack on a stored full turn, for an angle a unit conversion rounds.
pub(super) const FULL_TURN_TOLERANCE_DEGREES: f64 = 1.0e-9;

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
    pub(super) spacings: Vec<Option<FiniteReal>>,
    /// `SpacingPattern`, repeated over the gaps. Empty where it holds less
    /// than two values.
    pub(super) pattern: Vec<FiniteReal>,
    /// Whether `Spacings` is empty or has one value per gap. `FreeCAD` pads
    /// and cuts another list.
    pub(super) fits: bool,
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

/// The reference of a run: a link property, which the design states as a
/// selection, or a stored vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadReference {
    Vector,
    Link(Option<ReadSelection>),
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
        /// The `MirrorPlane` selection.
        reference: ReadSelection,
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
        /// The features the object lists.
        originals: Vec<FeatureId>,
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

pub(super) struct Index<'a> {
    stages: HashMap<&'a str, usize>,
    seeds: Vec<Vec<FeatureId>>,
    previous: HashMap<&'a str, FeatureId>,
}
impl<'a> Index<'a> {
    pub(super) fn new(
        objects: &[ObjectRecord],
        properties: &HashMap<&str, Vec<&'a PropertyRecord>>,
        features: &HashMap<&str, FeatureId>,
    ) -> Self {
        let mut stages = HashMap::new();
        let mut groups = Vec::new();
        let mut previous = HashMap::new();
        for object in objects {
            let Some(owned) = properties.get(object.id().as_str()) else {
                continue;
            };
            if let Some(members) = super::body_membership_property(owned) {
                let mut seen = std::collections::HashSet::new();
                let mut prior: Option<&FeatureId> = None;
                for member in members
                    .links()
                    .iter()
                    .filter_map(|link| link.as_ref()?.object())
                {
                    if seen.insert(member) {
                        if let Some(id) = prior {
                            previous.entry(member).or_insert_with(|| id.clone());
                        }
                    }
                    if let Some(id) = features.get(member) {
                        prior = Some(id);
                    }
                }
            }
            let Some(transformations) = super::property(owned, "Transformations") else {
                continue;
            };
            let Some(originals) = super::property(owned, "Originals")
                .filter(|p| !p.links().is_empty())
                .or_else(|| super::property(owned, "BaseFeature"))
            else {
                continue;
            };
            let Some(seeds) = originals
                .links()
                .iter()
                .filter_map(|link| link.as_ref()?.object())
                .map(|id| features.get(id).cloned())
                .collect::<Option<Vec<_>>>()
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            for stage in transformations
                .links()
                .iter()
                .filter_map(|link| link.as_ref()?.object())
            {
                stages.entry(stage).or_insert(groups.len());
            }
            groups.push(seeds);
        }
        Self {
            stages,
            seeds: groups,
            previous,
        }
    }
}
/// What the read of a pattern takes from the document beside its properties.
#[derive(Clone, Copy)]
pub(super) struct Sources<'a, 'b> {
    pub(super) features: &'a HashMap<&'b str, FeatureId>,
    pub(super) index: &'a Index<'b>,
    pub(super) references: DesignReferenceGraph<'a>,
    pub(super) entries: &'a HashMap<&'a str, &'a [u8]>,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    sources: Sources<'_, '_>,
) -> Result<Option<ReadPattern>, CodecError> {
    let originals = seeds(owner, properties, sources);
    let mode = super::enumeration_selector(ctx, properties, "TransformMode", 0)?;
    let seeds = match mode {
        Some(1) => ReadSeeds::WholeShape {
            base: base(owner, properties, sources),
            originals: originals.unwrap_or_default(),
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
            let object = required!(sources.references.objects.get(target));
            let owned = required!(sources.references.properties_by_owner.get(target));
            match required!(read_layout(
                ctx,
                &object.type_name,
                owned,
                links,
                sources,
                None
            )?) {
                ReadLayout::Single(stage) => stages.push(stage),
                ReadLayout::Stages(_) => return Ok(None),
            }
        }
        ReadLayout::Stages(stages)
    } else {
        let repeats = Repeats {
            owner,
            base: match &seeds {
                ReadSeeds::Features(_) => base(owner, properties, sources),
                ReadSeeds::WholeShape { base, .. } => base.clone(),
            },
            seeds: match &seeds {
                ReadSeeds::Features(seeds) => seeds,
                ReadSeeds::WholeShape { base, .. } => base.as_slice(),
            },
        };
        required!(read_layout(
            ctx,
            kind,
            properties,
            links,
            sources,
            Some(&repeats)
        )?)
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
        features,
        references,
        ..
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
        } else if !references.objects.get(target).is_some_and(|object| {
            matches!(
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
    let group = *sources.index.stages.get(stage)?;
    sources.index.seeds.get(group).cloned()
}

fn implicit_predecessor<'a>(owner: &str, sources: Sources<'a, '_>) -> Option<&'a FeatureId> {
    sources.index.previous.get(owner)
}

fn read_layout(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    sources: Sources<'_, '_>,
    repeats: Option<&Repeats<'_>>,
) -> Result<Option<ReadLayout>, CodecError> {
    let references = sources.references;
    if kind.ends_with("Mirrored") {
        let reference = required!(super::property(properties, "MirrorPlane"));
        let selection = links.selection(reference);
        let (selection, plane) = match super::plane_reference(
            properties,
            "MirrorPlane",
            references.objects,
            references.properties_by_owner,
        ) {
            Some(plane) => (selection, Some(plane)),
            None => match mirror_line(ctx, reference, sources, repeats)? {
                Some((plane, pick)) => (axis_line::picked(selection, pick), Some(plane)),
                None if axis_line::selects_line(reference) => {
                    (axis_line::picked(selection, ReadLinePick::Unread), None)
                }
                None => (selection, None),
            },
        };
        let plane = match plane {
            Some((origin, normal)) => Some((required!(FinitePoint3::new(origin)), normal)),
            None => None,
        };
        return Ok(Some(ReadLayout::Single(ReadStage::Mirror {
            reference: selection,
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
        let count2 = required!(super::integer_constraint_selector(
            ctx,
            properties,
            "Occurrences2",
            1,
            false
        )?);
        let count2 = required!(admitted_count(count2));
        // The copies of a grid run along both directions at once.
        let repeats = repeats.filter(|_| count2 == 1);
        let first = required!(read_linear(
            ctx,
            properties,
            ("", count, mode),
            links,
            sources,
            repeats
        )?);
        if count2 == 1 {
            return Ok(Some(ReadLayout::Single(ReadStage::Linear(first))));
        }
        let mode2 = required!(super::enumeration_selector(ctx, properties, "Mode2", 0)?);
        let second = required!(read_linear(
            ctx,
            properties,
            ("2", count2, mode2),
            links,
            sources,
            None
        )?);
        return Ok(Some(ReadLayout::Single(ReadStage::Grid(Box::new([
            first, second,
        ])))));
    }
    if kind.ends_with("PolarPattern") {
        let reversed = required!(super::bool_selector(ctx, properties, "Reversed", false)?);
        let spacing = read_spacing(ctx, properties, ("Angle", ""), count, mode, sources.entries)?;
        if spacing.is_none() && count > 1 {
            return Ok(None);
        }
        let turn = |origin: Point3, axis: UnitVector3, degrees: f64| {
            let axis = if reversed { axis.reversed() } else { axis };
            pattern_copies::turn(origin, axis, degrees.to_radians())
        };
        let places = places(spacing.as_ref(), count, true);
        let axis = required!(run_axis(
            ctx, properties, "Axis", sources, repeats, &places, &turn
        )?);
        let (origin, direction) = (required!(FinitePoint3::new(axis.origin)), axis.direction);
        return Ok(Some(ReadLayout::Single(ReadStage::Polar(ReadPolar {
            origin,
            direction: if reversed {
                direction.reversed()
            } else {
                direction
            },
            reference: reference(properties, "Axis", links, axis.pick),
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

fn reference(
    properties: &[&PropertyRecord],
    name: &str,
    links: &Links<'_>,
    pick: ReadLinePick,
) -> ReadReference {
    match super::property(properties, name) {
        Some(property) if property.type_name == "App::PropertyVector" => ReadReference::Vector,
        property => ReadReference::Link(
            property.map(|property| axis_line::picked(links.selection(property), pick)),
        ),
    }
}

/// What a pattern with a stored shape of its own repeats.
struct Repeats<'a> {
    owner: &'a str,
    /// The feature whose shape the pattern changes.
    base: Option<FeatureId>,
    seeds: &'a [FeatureId],
}

impl Repeats<'_> {
    /// The surfaces the stored shape of the pattern adds.
    fn copies(&self, sources: Sources<'_, '_>) -> Option<Copies> {
        let object = |id: &FeatureId| {
            sources
                .features
                .iter()
                .find_map(|(object, feature)| (feature == id).then_some(*object))
        };
        let seeds = self.seeds.iter().map(object).collect::<Option<Vec<_>>>()?;
        Copies::read(
            sources.references,
            self.owner,
            object(self.base.as_ref()?)?,
            &seeds,
        )
    }
}

/// The distance of each copy from the first instance, in the unit of
/// `spacing`. A whole turn has one gap per instance.
fn places(spacing: Option<&ReadSpacing>, count: u32, turns: bool) -> Vec<f64> {
    match spacing {
        None => Vec::new(),
        Some(ReadSpacing::Extent(extent)) => {
            let extent = extent.get();
            let whole = turns && (extent - 360.0).abs() <= FULL_TURN_TOLERANCE_DEGREES;
            let gaps = f64::from(if whole { count } else { count - 1 });
            (1..count)
                .map(|copy| extent * f64::from(copy) / gaps)
                .collect()
        }
        Some(ReadSpacing::Gaps(gaps)) => (1..count)
            .scan((0usize, 0.0), |(gap, place), _| {
                *place += gaps.stored(*gap).unwrap_or(gaps.offset).get();
                *gap += 1;
                Some(*place)
            })
            .collect(),
    }
}

/// The axis that property `name` states. Where its link selects a line, the
/// surfaces that the pattern adds must be copies at `places` under `motion`.
fn run_axis(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    sources: Sources<'_, '_>,
    repeats: Option<&Repeats<'_>>,
    places: &[f64],
    motion: &dyn Fn(Point3, UnitVector3, f64) -> Option<Transform>,
) -> Result<Option<ReadAxis>, CodecError> {
    let references = sources.references;
    if let Some((origin, direction)) =
        super::frame_axis_reference(ctx, properties, name, references)?
    {
        return Ok(Some(ReadAxis {
            origin,
            direction,
            pick: ReadLinePick::None,
        }));
    }
    let property = required!(super::property(properties, name));
    let candidates = required!(axis_line::candidates(ctx, property, references)?);
    let copies = repeats
        .and_then(|repeats| repeats.copies(sources))
        .filter(|copies| copies.admits(places.len(), candidates.len()));
    let agrees = copies.as_ref().map(|copies| {
        move |origin: Point3, direction: UnitVector3| {
            places
                .iter()
                .map(|place| motion(origin, direction, *place))
                .collect::<Option<Vec<_>>>()
                .is_some_and(|motions| copies.explained_by(&motions))
        }
    });
    Ok(candidates.settle(
        agrees
            .as_ref()
            .map(|agrees| agrees as &dyn Fn(Point3, UnitVector3) -> bool),
        true,
    ))
}

/// The mirror plane through a selected sketch line and the normal of its
/// sketch.
fn mirror_line(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    sources: Sources<'_, '_>,
    repeats: Option<&Repeats<'_>>,
) -> Result<Option<((Point3, UnitVector3), ReadLinePick)>, CodecError> {
    let candidates = required!(axis_line::candidates(ctx, property, sources.references)?);
    let sketch_normal = required!(candidates.normal);
    let across = |direction: UnitVector3| {
        UnitVector3::normalized(sketch_normal.as_raw().cross(*direction.as_raw()))
    };
    let copies = repeats
        .and_then(|repeats| repeats.copies(sources))
        .filter(|copies| copies.admits(1, candidates.len()));
    let agrees = copies.as_ref().map(|copies| {
        move |origin: Point3, direction: UnitVector3| {
            across(direction)
                .and_then(|normal| pattern_copies::reflection(origin, normal))
                .is_some_and(|motion| copies.explained_by(&[motion]))
        }
    });
    let axis = required!(candidates.settle(
        agrees
            .as_ref()
            .map(|agrees| agrees as &dyn Fn(Point3, UnitVector3) -> bool),
        false,
    ));
    let normal = required!(across(axis.direction));
    Ok(Some(((axis.origin, normal), axis.pick)))
}

fn read_linear(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    (suffix, count, mode): (&str, u32, u64),
    links: &Links<'_>,
    sources: Sources<'_, '_>,
    repeats: Option<&Repeats<'_>>,
) -> Result<Option<ReadLinear>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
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
    let run = |_: Point3, direction: UnitVector3, distance: f64| {
        let direction = if reversed {
            direction.reversed()
        } else {
            direction
        };
        pattern_copies::translation(direction, distance)
    };
    let axis = run_axis(
        ctx,
        properties,
        &name("Direction"),
        sources,
        repeats,
        &places(spacing.as_ref(), count, false),
        &run,
    )?;
    let (direction, pick) = match axis {
        Some(axis) => (Some(axis.direction), axis.pick),
        None => (None, ReadLinePick::None),
    };
    Ok(Some(ReadLinear {
        direction: if reversed {
            direction.map(UnitVector3::reversed)
        } else {
            direction
        },
        reference: reference(properties, &name("Direction"), links, pick),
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
    entries: &std::collections::HashMap<&str, &[u8]>,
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
    if matches!(&spacing, ReadSpacing::Gaps(gaps) if !gaps.is_even()) {
        ctx.charge_entities(u64::from(count), "freecad pattern locations")?;
    }
    Ok(Some(spacing))
}
