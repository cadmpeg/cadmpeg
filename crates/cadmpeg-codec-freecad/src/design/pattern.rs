// SPDX-License-Identifier: Apache-2.0
//! Patterns, mirrors, and multi-transforms of a Body as their properties
//! store them.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::axis_line::{self, Edges, ReadAxis};
use super::operand::{Links, ReadLinePick, ReadSelection};
use super::{DesignReferenceGraph, PropertyRecord, MAX_SKETCH_RECORDS};
use crate::native::{LinkTarget, ObjectRecord};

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
    /// The reference's own. `None` where the reference is not read.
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
    /// The reference's own.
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
    Stages(Vec<ReadMember>),
}

/// One transformation that a multi-transform lists: an object with its own
/// properties.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadMember {
    /// The identity that the object's parameters are read under.
    pub(super) feature: FeatureId,
    /// The object's name.
    pub(super) name: String,
    pub(super) stage: ReadStage,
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
            match required!(read_layout(ctx, &object.type_name, owned, links, sources)?) {
                ReadLayout::Single(stage) => stages.push(ReadMember {
                    feature: super::feature_id(object)?,
                    name: object.name().clone(),
                    stage,
                }),
                ReadLayout::Stages(_) => return Ok(None),
            }
        }
        ReadLayout::Stages(stages)
    } else {
        required!(read_layout(ctx, kind, properties, links, sources)?)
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
            None => match axis_line::selected_mirror(ctx, reference, references)? {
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
        super::unsigned_selector(ctx, properties, "Occurrences", &["App::PropertyInteger"], 2)?
    } else {
        let absent_default = if kind.ends_with("PolarPattern") { 3 } else { 2 };
        super::unsigned_selector(
            ctx,
            properties,
            "Occurrences",
            &["App::PropertyIntegerConstraint", "App::PropertyInteger"],
            absent_default,
        )?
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
        let first = required!(read_linear(
            ctx, properties, "", count, mode, links, sources
        )?);
        let count2 = required!(super::unsigned_selector(
            ctx,
            properties,
            "Occurrences2",
            &["App::PropertyIntegerConstraint"],
            1
        )?);
        let count2 = required!(admitted_count(count2));
        if count2 == 1 {
            return Ok(Some(ReadLayout::Single(ReadStage::Linear(first))));
        }
        let mode2 = required!(super::enumeration_selector(ctx, properties, "Mode2", 0)?);
        let second = required!(read_linear(
            ctx, properties, "2", count2, mode2, links, sources
        )?);
        return Ok(Some(ReadLayout::Single(ReadStage::Grid(Box::new([
            first, second,
        ])))));
    }
    if kind.ends_with("PolarPattern") {
        let ReadAxis {
            origin,
            direction,
            pick,
        } = required!(super::axis_reference(
            ctx,
            properties,
            "Axis",
            references,
            Edges::LinesAndCircles
        )?);
        let reversed = required!(super::bool_selector(ctx, properties, "Reversed", false)?);
        let origin = required!(FinitePoint3::new(origin));
        let spacing = read_spacing(ctx, properties, ("Angle", ""), count, mode, sources.entries)?;
        if spacing.is_none() && count > 1 {
            return Ok(None);
        }
        return Ok(Some(ReadLayout::Single(ReadStage::Polar(ReadPolar {
            origin,
            direction,
            reference: reference(properties, "Axis", links, pick),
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

fn read_linear(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    suffix: &str,
    count: u32,
    mode: u64,
    links: &Links<'_>,
    sources: Sources<'_, '_>,
) -> Result<Option<ReadLinear>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
    let axis = super::axis_reference(
        ctx,
        properties,
        &name("Direction"),
        sources.references,
        Edges::Lines,
    )?;
    let (direction, pick) = match axis {
        Some(axis) => (Some(axis.direction), axis.pick),
        None => (None, ReadLinePick::None),
    };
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
        direction,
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
