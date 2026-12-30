// SPDX-License-Identifier: Apache-2.0
//! Patterns, mirrors, and multi-transforms of a Body as their properties
//! store them.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveReal};

use super::axis_line::{self, Edges, ReadAxis};
use super::operand::{Links, ReadLinePick, ReadSelection};
use super::{DesignReferenceGraph, PropertyRecord, MAX_SKETCH_RECORDS};
use crate::native::{LinkTarget, ObjectRecord};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadSpacing {
    Extent(FiniteReal),
    Fit,
    Gaps(ReadGaps),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadGaps {
    pub(super) offset: FiniteReal,
    pub(super) spacings: Vec<Option<FiniteReal>>,
    pub(super) pattern: Vec<FiniteReal>,
    pub(super) fits: bool,
}

impl ReadGaps {
    pub(super) fn stored(&self, index: usize) -> Option<FiniteReal> {
        self.spacings.get(index).copied().flatten().or_else(|| {
            let index = index.checked_rem(self.pattern.len())?;
            self.pattern.get(index).copied()
        })
    }

    pub(super) fn is_even(&self) -> bool {
        self.pattern.is_empty() && self.spacings.iter().all(Option::is_none)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadReference {
    Vector,
    Link(Option<ReadSelection>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadLinear {
    pub(super) direction: Option<UnitVector3>,
    pub(super) reference: ReadReference,
    pub(super) reversed: bool,
    pub(super) count: u32,
    pub(super) count_name: Option<&'static str>,
    pub(super) offset_name: Option<&'static str>,
    pub(super) spacing: Option<ReadSpacing>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadPolar {
    pub(super) origin: FinitePoint3,
    pub(super) direction: UnitVector3,
    pub(super) reference: ReadReference,
    pub(super) reversed: bool,
    pub(super) count: u32,
    pub(super) count_name: Option<&'static str>,
    pub(super) spacing: Option<ReadSpacing>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadStage {
    Linear(ReadLinear),
    Grid(Box<[ReadLinear; 2]>),
    Polar(ReadPolar),
    Mirror {
        reference: ReadSelection,
        plane: Option<(FinitePoint3, UnitVector3)>,
    },
    Scale {
        factor: PositiveReal,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadPath {
    pub(super) path: SketchId,
    pub(super) count: u32,
    pub(super) count_name: Option<&'static str>,
    pub(super) span: Length,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadLayout {
    Single(ReadStage),
    Stages(Vec<ReadMember>),
    Path(ReadPath),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadMember {
    pub(super) feature: FeatureId,
    pub(super) name: String,
    pub(super) stage: ReadStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadSeeds {
    Features(Vec<FeatureId>),
    WholeShape {
        base: Option<FeatureId>,
        originals: Vec<FeatureId>,
        join: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPattern {
    pub(super) seeds: ReadSeeds,
    pub(super) layout: ReadLayout,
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
        let kinds = objects
            .iter()
            .map(|object| (object.id().as_str(), object.type_name.as_str()))
            .collect::<HashMap<_, _>>();
        let mut stages = HashMap::new();
        let mut groups = Vec::new();
        let mut previous = HashMap::new();
        for object in objects {
            let Some(owned) = properties.get(object.id().as_str()) else {
                continue;
            };
            if let Some(members) = crate::native::body_membership_property(owned) {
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
                    if let (Some(kind), Some(id)) = (kinds.get(member), features.get(member)) {
                        if !super::is_sketch(kind)
                            && !crate::type_names::is_datum(kind)
                            && !super::is_part_construction_geometry(kind)
                            && !super::is_binder(kind)
                            && !is_app_datum(kind)
                        {
                            prior = Some(id);
                        }
                    }
                }
            }
            let Some(transformations) = crate::native::property(owned, "Transformations") else {
                continue;
            };
            let Some(originals) = crate::native::property(owned, "Originals")
                .filter(|p| !p.links().is_empty())
                .or_else(|| crate::native::property(owned, "BaseFeature"))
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
    let mode = super::enumeration_selector(properties, "TransformMode", 0);
    let seeds = match mode {
        Some(1) => ReadSeeds::WholeShape {
            base: base(owner, properties, sources),
            originals: originals.unwrap_or_default(),
            join: true,
        },
        _ => ReadSeeds::Features(required!(originals)),
    };
    let layout = if kind.ends_with("MultiTransform") {
        let transformations = required!(crate::native::property(properties, "Transformations"));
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
                ReadLayout::Stages(_) | ReadLayout::Path(_) => return Ok(None),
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

fn base(
    owner: &str,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Option<FeatureId> {
    let Some(property) = crate::native::property(properties, "BaseFeature") else {
        return implicit_predecessor(owner, sources).cloned();
    };
    let object = property
        .links()
        .iter()
        .flatten()
        .find_map(LinkTarget::object)?;
    sources.features.get(object).cloned()
}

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
    let originals = crate::native::property(properties, "Originals")
        .filter(|property| !property.links().is_empty())
        .or_else(|| {
            crate::native::property(properties, "BaseFeature").filter(|property| {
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
        } else if !references
            .objects
            .get(target)
            .is_some_and(|object| is_app_datum(&object.type_name))
        {
            return None;
        }
    }
    (!seeds.is_empty()).then_some(seeds)
}

fn is_app_datum(kind: &str) -> bool {
    matches!(
        kind,
        "App::Line" | "App::Plane" | "App::Point" | "App::CoordinateSystem"
    )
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
        let reference = required!(crate::native::property(properties, "MirrorPlane"));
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
    let mode = required!(super::enumeration_selector(properties, "Mode", 0));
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
        let mode2 = required!(super::enumeration_selector(properties, "Mode2", 0));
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
            count_name: None,
            spacing,
        }))));
    }
    Ok(None)
}

pub(super) fn read_legacy_draft_array(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Result<Option<ReadPattern>, CodecError> {
    let base_prop = required!(crate::native::property(properties, "Base"));
    let [Some(link)] = base_prop.links() else {
        return Ok(None);
    };
    if link.document().is_some() || !link.subelements().is_empty() {
        return Ok(None);
    }
    let base_object = required!(link.object());
    let base_feature = required!(sources.features.get(base_object)).clone();
    let fuse = required!(super::bool_selector(ctx, properties, "Fuse", false)?);
    let array_type = required!(super::enumeration_selector(properties, "ArrayType", 0));
    let read_count = |name: &str| {
        let raw = super::unsigned_selector(
            ctx,
            properties,
            name,
            &["App::PropertyInteger", "App::PropertyIntegerConstraint"],
            1,
        )?;
        raw.and_then(admitted_count).ok_or(None)
    };
    let read_vector = |name: &str, types: &[&str]| {
        let vector = crate::native::property(properties, name)
            .filter(|p| types.contains(&p.type_name.as_str()))
            .and_then(|p| p.sole_value("PropertyVector"))
            .and_then(crate::facts::vector_value)?;
        let [x, y, z] = vector.get();
        Some(cadmpeg_ir::math::Vector3 { x, y, z })
    };
    let layout = match array_type {
        0 => {
            let runs = match crate::product::array_layout::read_ortho(
                properties,
                false,
                read_count,
                |name| {
                    read_vector(
                        name,
                        &["App::PropertyVector", "App::PropertyVectorDistance"],
                    )
                    .ok_or(None)
                },
                |_| None,
            ) {
                Ok(runs) => runs,
                Err(Some(error)) => return Err(error),
                Err(None) => return Ok(None),
            };
            let mut linear = Vec::new();
            for run in runs {
                let length = run.interval.norm();
                if !length.is_finite() || length <= 0.0 {
                    return Ok(None);
                }
                let direction = required!(UnitVector3::normalized(run.interval));
                let offset = required!(FiniteReal::new(length));
                let count_name = match run.name {
                    "X" => "NumberX",
                    "Y" => "NumberY",
                    _ => "NumberZ",
                };
                linear.push(ReadLinear {
                    direction: Some(direction),
                    reference: ReadReference::Vector,
                    reversed: false,
                    count: run.count,
                    count_name: Some(count_name),
                    offset_name: None,
                    spacing: Some(ReadSpacing::Gaps(ReadGaps {
                        offset,
                        spacings: Vec::new(),
                        pattern: Vec::new(),
                        fits: true,
                    })),
                });
            }
            let mut runs = linear.into_iter();
            match (runs.next(), runs.next(), runs.next()) {
                (Some(first), None, None) => ReadLayout::Single(ReadStage::Linear(first)),
                (Some(first), Some(second), None) => {
                    ReadLayout::Single(ReadStage::Grid(Box::new([first, second])))
                }
                _ => return Ok(None),
            }
        }
        1 => {
            if crate::product::array_layout::check_polar_axes(properties).is_err() {
                return Ok(None);
            }
            let count = match read_count("NumberPolar") {
                Ok(count) => count,
                Err(Some(error)) => return Err(error),
                Err(None) => return Ok(None),
            };
            let angle = required!(super::scalar_named(ctx, properties, "Angle")?);
            if count > 1
                && (angle.get() <= 0.0
                    || angle.get() > 360.0 + crate::product::array_layout::EPS_FULL_TURN_DEGREES)
            {
                return Ok(None);
            }
            let direction = required!(
                read_vector("Axis", &["App::PropertyVector"]).and_then(UnitVector3::normalized)
            );
            let center = required!(read_vector(
                "Center",
                &[
                    "App::PropertyVector",
                    "App::PropertyVectorDistance",
                    "App::PropertyPosition",
                ],
            ));
            let origin = required!(FinitePoint3::new(cadmpeg_ir::math::Point3 {
                x: center.x,
                y: center.y,
                z: center.z
            }));
            let spacing = if crate::product::array_layout::is_full_turn(angle.get()) {
                ReadSpacing::Fit
            } else {
                ReadSpacing::Extent(angle)
            };
            ReadLayout::Single(ReadStage::Polar(ReadPolar {
                origin,
                direction,
                reference: ReadReference::Vector,
                reversed: false,
                count,
                count_name: Some("NumberPolar"),
                spacing: Some(spacing),
            }))
        }
        _ => return Ok(None),
    };
    Ok(Some(ReadPattern {
        seeds: ReadSeeds::WholeShape {
            base: Some(base_feature),
            originals: Vec::new(),
            join: fuse,
        },
        layout,
        mode_is_read: true,
    }))
}

pub(super) fn read_consumed_path_array(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    sources: Sources<'_, '_>,
) -> Result<Option<ReadPattern>, CodecError> {
    let base_prop = required!(crate::native::property(properties, "Base"));
    let [Some(link)] = base_prop.links() else {
        return Ok(None);
    };
    if link.document().is_some() || !link.subelements().is_empty() {
        return Ok(None);
    }
    let base_object = required!(link.object());
    let base_feature = required!(sources.features.get(base_object)).clone();
    let fuse = required!(super::bool_selector(ctx, properties, "Fuse", false)?);
    let lookup = |target: &str| {
        Some((
            *sources.references.objects.get(target)?,
            sources
                .references
                .properties_by_owner
                .get(target)?
                .as_slice(),
        ))
    };
    let crate::product::array_layout::CopyLayout::Path {
        path_object,
        count,
        span,
        ..
    } = (match crate::product::array_layout::read_path(ctx, properties, 1, lookup) {
        Ok(layout) => layout,
        Err(crate::product::copies::Refusal::Reason(_)) => return Ok(None),
        Err(crate::product::copies::Refusal::Stop(error)) => return Err(error),
    })
    else {
        return Ok(None);
    };
    let path = required!(SketchId::mint(format!(
        "fcstd:design:sketch#{}",
        crate::native::id_key(&path_object)
    ))
    .ok());
    let span = required!(Length::new(span));
    Ok(Some(ReadPattern {
        seeds: ReadSeeds::WholeShape {
            base: Some(base_feature),
            originals: Vec::new(),
            join: fuse,
        },
        layout: ReadLayout::Path(ReadPath {
            path,
            count,
            count_name: Some("Count"),
            span,
        }),
        mode_is_read: true,
    }))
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
    match crate::native::property(properties, name) {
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
        count_name: None,
        offset_name: Some(if suffix.is_empty() {
            "Offset"
        } else {
            "Offset2"
        }),
        spacing,
    }))
}

pub(super) fn read_spacing(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    (extent, suffix): (&str, &str),
    count: u32,
    mode: u64,
    entries: &std::collections::HashMap<&str, &[u8]>,
) -> Result<Option<ReadSpacing>, CodecError> {
    let name = |base: &str| format!("{base}{suffix}");
    let list = |name: &str| match crate::native::property(properties, name) {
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
    if matches!(&spacing, ReadSpacing::Gaps(gaps) if !gaps.is_even()) {
        ctx.charge_entities(u64::from(count), "freecad pattern locations")?;
    }
    Ok(Some(spacing))
}
