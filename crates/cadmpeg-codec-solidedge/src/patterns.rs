// SPDX-License-Identifier: Apache-2.0
//! Patterns and mirrors (`docs/formats/solidedge.md` §8), stated on the
//! feature's design operation.
//!
//! A `CLSID_JMGroup` feature whose parameters do not resolve, or hold a value
//! the specification does not state, stays unresolved and adds
//! `feature.pattern-unread`. A pattern states its instances as the pattern's
//! result only. The instances of a circular pattern turn counter-clockwise
//! about the profile normal, which is a positive step about the axis
//! direction. Stored lengths are metres and stored angles are radians; the
//! design states millimetres.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun, RunSides,
    Spacing,
};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::extents::input_selection;
use crate::extents::model_point;
use crate::extents::named;
use crate::extents::named_of_class;
use crate::extents::real_at;
use crate::extents::slot;
use crate::extents::MM_PER_M;
use crate::extents::PART_CLASS;
use crate::features::feature_id;
use crate::features::function_span;
use crate::features::part_groups::{mirror_group as mirror_group_of, MirrorGroup};
use crate::features::Kind;
use crate::features::Listed;
use crate::features::GROUP_CLASS;
use crate::layout::{
    arc_2d, fast_mirror_slots, line_2d, mirror_group, pattern_group, pattern_group_older,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{profile_frame, profile_members, PROFILE_AFTER_NAME_SHORT};

/// The function of the part that stores a pattern's profile (§8.1).
const FAST_PATTERN_FUNCTION: &str = "JMFastPatternFunction";
/// The function of a fast-mirror part.
const FAST_MIRROR_FUNCTION: &str = "JMFastMirrorFunction";
/// The class of the pattern parameters.
const PATTERN_2D_CLASS: &str = "CLSID_JPattern2d";
/// The classes of the sketch geometry a pattern references.
const LINE_CLASS: &str = "CLSID_JLine2d";
const ARC_CLASS: &str = "CLSID_JArc2d";
/// Object offset of the word that precedes the mirror plane identifier for a
/// group of no seeds; the identifier stands at this offset plus 4 per seed
/// (§8.2).
const MIRROR_PLANE_BASE: usize = 325;
/// Object offset of the copy-list identifier of a mirror of no seeds; the
/// identifier stands at this offset plus 4 per seed (§8.2).
pub(crate) const MIRROR_COPIES_BASE: usize = 106;
/// The class of a mirror plane and of a limiting plane.
pub(crate) const PLANE_CLASS: &str = "ReferencePlaneObject";

/// The class GUID `{0145EEC0-1602-11CE-B7EE-08003601E53B}` in stored byte
/// order, after whose last occurrence in a pattern object the parameters
/// stand (§8.1).
const PATTERN_GUID: [u8; 16] = [
    0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5, 0x3b,
];
/// Bytes from the end of the GUID to each pattern parameter (§8.1).
const KIND_AFTER_GUID: usize = 14;
const FIRST_COUNT_AFTER_GUID: usize = 26;
const SECOND_COUNT_AFTER_GUID: usize = 30;
const FIRST_STEP_AFTER_GUID: usize = 34;
const SECOND_STEP_AFTER_GUID: usize = 42;
/// Bytes by which the parameters of the older pattern object come earlier (§8.1).
const OLDER_PARAMETER_SHIFT: usize = 8;
/// The pattern kinds (§8.1).
const KIND_RECTANGULAR: u32 = 1;
const KIND_CIRCULAR: u32 = 2;

/// The first two words of a reference triple (§8.1).
const REFERENCE_TAG: u32 = 0x10;
const REFERENCE_MARK: u32 = 0x8000_0000;
/// Bytes of one word, and of one reference triple.
const WORD: usize = 4;
const TRIPLE: usize = 12;
/// Bytes of one `f64`.
const REAL: usize = 8;

fn word(object: &Object<'_>, at: usize, what: &str) -> Result<u32, String> {
    View::u32_le_at(object.bytes, at)
        .ok_or_else(|| format!("the group object is too short for the {what}"))
}

/// The feature `id` names, listed before the group object `group`.
fn seed_of(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: u32,
    id: u32,
) -> Result<u32, String> {
    if listed
        .iter()
        .take_while(|entry| entry.object != group)
        .any(|entry| {
            entry.object == id && !matches!(entry.kind, Kind::Folder(_) | Kind::Unreadable)
        })
    {
        Ok(id)
    } else {
        let (_, class) = named(cluster, types, id, "seed")?;
        Err(format!(
            "the seed {id:#x} of class {class} is not a readable feature listed before the group"
        ))
    }
}

fn seeds(ids: &[u32]) -> Result<PatternSeeds, String> {
    let features = input_selection(
        ids.iter()
            .map(|&id| PickTarget::FeatureResult(feature_id(id))),
        "the seed selection is invalid",
    )?;
    Ok(PatternSeeds::Features {
        features,
        method: None,
    })
}

fn pattern(seeds: PatternSeeds, layout: PatternLayout) -> FeatureOperation {
    FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn finite_point(at: Vector3) -> Result<FinitePoint3, String> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
        .ok_or_else(|| "a stored point is not finite".to_owned())
}

/// The reference triples of a pattern object that name a curve of `class`, as
/// the curve objects in stored order.
fn referenced<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    object: &Object<'_>,
    class: &str,
) -> Vec<Object<'a>> {
    let bytes = object.bytes;
    let mut found = Vec::new();
    let mut at = 0_usize;
    while at < bytes.len() {
        let word_at = |offset: usize| {
            at.checked_add(offset)
                .and_then(|next| View::u32_le_at(bytes, next))
        };
        let triple = (word_at(0), word_at(WORD)) == (Some(REFERENCE_TAG), Some(REFERENCE_MARK));
        let id = word_at(2 * WORD).filter(|_| triple);
        if let Some(curve) = id.and_then(|id| cluster.object(id)) {
            if types.class_name(curve.form, curve.flags) == Some(class) {
                found.push(curve);
            }
        }
        let step = if id.is_some() { TRIPLE } else { 1 };
        let Some(next) = at.checked_add(step) else {
            break;
        };
        at = next;
    }
    found
}

/// The unit model-space direction from the profile point `from` to `to`.
fn run_direction(
    frame: &FrameValue,
    from: [f64; 2],
    to: [f64; 2],
) -> Result<Construction<kinds::Direction>, String> {
    let start = model_point(frame, from[0] * MM_PER_M, from[1] * MM_PER_M);
    let end = model_point(frame, to[0] * MM_PER_M, to[1] * MM_PER_M);
    let resolved = UnitVector3::normalized(Vector3::new(
        end.x - start.x,
        end.y - start.y,
        end.z - start.z,
    ))
    .ok_or_else(|| "a pattern line has no direction".to_owned())?;
    Ok(Construction::<kinds::Direction> {
        resolved: Some(resolved),
        ..Construction::default()
    })
}

/// The profile coordinates stored at `at` and `at` + 8.
fn pair(object: &Object<'_>, at: usize, what: &str) -> Result<[f64; 2], String> {
    let second = at
        .checked_add(REAL)
        .ok_or_else(|| "an offset overflows".to_owned())?;
    Ok([real_at(object, at, what)?, real_at(object, second, what)?])
}

fn count(value: u32, what: &str) -> Result<Dimension<u32>, String> {
    if value == 0 {
        return Err(format!("the {what} count is zero"));
    }
    Ok(Dimension::Literal(value))
}

fn run<Q>(count: Dimension<u32>, pitch: Dimension<Q>) -> PatternRun<Q> {
    PatternRun::new(
        Spacing::Pitch {
            count: Some(count),
            pitch: Some(pitch),
        },
        Some(RunSides::One),
    )
}

fn linear_run(
    frame: &FrameValue,
    line: &Object<'_>,
    count: Dimension<u32>,
    metres: f64,
    what: &str,
) -> Result<LinearRun, String> {
    let from = pair(line, line_2d::X0, "pattern line")?;
    let to = pair(line, line_2d::X1, "pattern line")?;
    let pitch = metres * MM_PER_M;
    if !(pitch.is_finite() && pitch > 0.0) {
        return Err(format!("the {what} spacing {metres} is not positive"));
    }
    Ok(LinearRun {
        direction: run_direction(frame, from, to)?,
        run: run(
            count,
            Dimension::Literal(
                Length::new(pitch).ok_or_else(|| format!("the {what} spacing is not finite"))?,
            ),
        ),
    })
}

/// The offset of the seed identifier of a pattern group whose carrier is
/// `part`. The older group form stores both identifiers later (§8.1).
fn seed_offset(group: &Object<'_>, part: u32) -> usize {
    let names_part = |at| View::u32_le_at(group.bytes, at) == Some(part);
    if !names_part(pattern_group::FAST_PATTERN_PART)
        && names_part(pattern_group_older::FAST_PATTERN_PART)
    {
        pattern_group_older::SEED
    } else {
        pattern_group::SEED
    }
}

/// The pattern of a group whose `JMFastPatternFunction` part is `part` (§8.1).
fn read_pattern(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
    part: &Object<'_>,
    end: usize,
) -> Result<FeatureOperation, String> {
    let seed = seed_of(
        cluster,
        types,
        listed,
        group.id,
        word(group, seed_offset(group, part.id), "seed")?,
    )?;
    let profile = slot(part, end, PROFILE_AFTER_NAME_SHORT)?;
    let frame = profile_frame(cluster, types, profile)
        .ok_or_else(|| "its profile frame does not read".to_owned())?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut parameters = members.into_iter().filter_map(|id| {
        cluster
            .object(id)
            .filter(|member| types.class_name(member.form, member.flags) == Some(PATTERN_2D_CLASS))
    });
    let (Some(object), None) = (parameters.next(), parameters.next()) else {
        return Err("its profile has no single pattern-2d member".to_owned());
    };
    let seeds = seeds(&[seed])?;
    let base = parameter_base(types, &object)?;
    let layout = sketch_layout(cluster, types, &frame, &object, base)?;
    Ok(pattern(seeds, layout))
}

/// The offset `E` of the parameters of a part pattern's pattern-2d object: the
/// offset after the last occurrence of the parameter GUID, or the offset that
/// gives the older circular form the same field positions (§8.1).
fn parameter_base(types: &TypeTable, object: &Object<'_>) -> Result<usize, String> {
    let after = object
        .bytes
        .windows(PATTERN_GUID.len())
        .rposition(|window| window == PATTERN_GUID)
        .and_then(|at| at.checked_add(PATTERN_GUID.len()))
        .ok_or_else(|| "the pattern object holds no parameter GUID".to_owned())?;
    let kind_at = |base: usize| {
        base.checked_add(KIND_AFTER_GUID)
            .and_then(|at| View::u32_le_at(object.bytes, at))
    };
    let older = after.checked_sub(OLDER_PARAMETER_SHIFT).filter(|&base| {
        types.assumed_class(object.form, object.flags).is_some()
            && !matches!(kind_at(after), Some(KIND_RECTANGULAR | KIND_CIRCULAR))
            && kind_at(base) == Some(KIND_CIRCULAR)
    });
    Ok(older.unwrap_or(after))
}

/// The layout of the pattern-2d object `object` in the profile frame `frame`,
/// whose parameters stand at the offset `base` (§8.1).
pub(crate) fn sketch_layout(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    object: &Object<'_>,
    base: usize,
) -> Result<PatternLayout, String> {
    let after = |offset: usize| {
        base.checked_add(offset)
            .ok_or_else(|| "an offset overflows".to_owned())
    };
    let kind = word(object, after(KIND_AFTER_GUID)?, "pattern kind")?;
    let first_count = word(object, after(FIRST_COUNT_AFTER_GUID)?, "first count")?;
    let second_count = word(object, after(SECOND_COUNT_AFTER_GUID)?, "second count")?;
    let first_step = real_at(object, after(FIRST_STEP_AFTER_GUID)?, "first spacing")?;
    let second_step = real_at(object, after(SECOND_STEP_AFTER_GUID)?, "second spacing")?;
    match kind {
        KIND_RECTANGULAR => {
            let lines = referenced(cluster, types, object, LINE_CLASS);
            let [first, second, ..] = lines.as_slice() else {
                return Err("a rectangular pattern references fewer than two lines".to_owned());
            };
            // One row with no spacing has no second run.
            let second = if second_count == 1 && second_step == 0.0 {
                None
            } else {
                Some(linear_run(
                    frame,
                    second,
                    count(second_count, "second")?,
                    second_step,
                    "second",
                )?)
            };
            let layout = PatternLayout::Linear(LinearLayout {
                first: linear_run(
                    frame,
                    first,
                    count(first_count, "first")?,
                    first_step,
                    "first",
                )?,
                seed_only: second.as_ref().map(|_| Dimension::Literal(false)),
                second,
            });
            Ok(layout)
        }
        KIND_CIRCULAR => {
            let arcs = referenced(cluster, types, object, ARC_CLASS);
            let Some(arc) = arcs.first() else {
                return Err("a circular pattern references no arc".to_owned());
            };
            let [u, v] = pair(arc, arc_2d::CENTER_X, "pattern arc")?;
            let centre = model_point(frame, u * MM_PER_M, v * MM_PER_M);
            let axis = AxisValue {
                origin: finite_point(centre)?,
                direction: frame.z_axis,
            };
            let instances = count(first_count, "first")?;
            if first_step == 0.0 {
                return Err("the angle between instances is zero".to_owned());
            }
            let step = Angle::new(first_step)
                .ok_or_else(|| "the angle between instances is not finite".to_owned())?;
            let layout = PatternLayout::Circular(CircularLayout {
                axis: Construction::<kinds::Axis> {
                    resolved: Some(axis),
                    ..Construction::default()
                },
                angular: run(instances, Dimension::Literal(step)),
                radial: None,
                orientation: None,
            });
            Ok(layout)
        }
        other => Err(format!("the pattern kind {other} is not 1 or 2")),
    }
}

/// The seed count of a mirror group and the bytes of its seed list (§8.2).
fn mirror_seed_count(group: &Object<'_>) -> Result<(usize, usize), String> {
    let count = usize::try_from(word(group, mirror_group::SEED_COUNT, "seed count")?)
        .map_err(|_| "the seed count does not fit".to_owned())?;
    if count == 0 {
        return Err("the mirror has no seed".to_owned());
    }
    let bytes = count
        .checked_mul(WORD)
        .ok_or_else(|| "a seed offset overflows".to_owned())?;
    Ok((count, bytes))
}

/// The feature copies that the mirror group `group` made of its seeds: the
/// unlisted parts that its copy list names, one for each seed (§8.2).
fn mirror_copies(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
) -> Option<BTreeSet<u32>> {
    let (count, bytes) = mirror_seed_count(group).ok()?;
    let id = View::u32_le_at(group.bytes, MIRROR_COPIES_BASE.checked_add(bytes)?)?;
    let copies = cluster.object(id)?;
    if types.class_name(copies.form, copies.flags) != Some(GROUP_CLASS)
        || listed.iter().any(|entry| entry.object == id)
    {
        return None;
    }
    let named = copies
        .bytes
        .windows(WORD)
        .filter_map(|window| View::u32_le_at(window, 0))
        .filter(|&id| {
            cluster
                .object(id)
                .is_some_and(|part| types.class_name(part.form, part.flags) == Some(PART_CLASS))
                && !listed.iter().any(|entry| entry.object == id)
        })
        .collect::<BTreeSet<_>>();
    (named.len() == count).then_some(named)
}

/// The listed mirror before the group object `group` that made the feature
/// copy `id`, and every copy that this mirror made (§8.2).
fn copying_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: u32,
    id: u32,
) -> Option<(u32, BTreeSet<u32>)> {
    let mut mirrors = listed
        .iter()
        .take_while(|entry| entry.object != group)
        .filter(|entry| entry.kind == Kind::Group)
        .filter_map(|entry| {
            let mirror = cluster.object(entry.object)?;
            if group_function_part(cluster, types, &mirror).is_some() {
                return None;
            }
            let copies = mirror_copies(cluster, types, listed, &mirror)?;
            copies.contains(&id).then_some((entry.object, copies))
        });
    let first = mirrors.next()?;
    mirrors.next().is_none().then_some(first)
}

/// The seed features of a mirror group, in stored order, and the offset of
/// the plane identifier that follows them (§8.2). The copies that an earlier
/// mirror made stand for that mirror when all of them are seeds.
fn mirror_seeds(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
) -> Result<(Vec<u32>, usize), String> {
    let (count, bytes) = mirror_seed_count(group)?;
    let overflow = || "a seed offset overflows".to_owned();
    let plane_at = MIRROR_PLANE_BASE.checked_add(bytes).ok_or_else(overflow)?;
    let mut stored = Vec::new();
    for index in 0..count {
        let at = index
            .checked_mul(WORD)
            .and_then(|offset| offset.checked_add(mirror_group::FIRST_SEED))
            .ok_or_else(overflow)?;
        stored.push(word(group, at, "seed")?);
    }
    let distinct = stored.iter().copied().collect::<BTreeSet<_>>();
    let features = listed
        .iter()
        .map(|entry| entry.object)
        .collect::<BTreeSet<_>>();
    let mut ids = Vec::new();
    let mut read = BTreeSet::new();
    let mut stated = BTreeSet::new();
    for id in stored.into_iter().filter(|&id| read.insert(id)) {
        let copied = if features.contains(&id) {
            None
        } else {
            copying_mirror(cluster, types, listed, group.id, id)
        };
        let seed = match copied {
            Some((mirror, copies)) if copies.is_subset(&distinct) => mirror,
            Some((mirror, copies)) => {
                return Err(format!(
                    "the seed {id:#x} is one of {} copies of the mirror {mirror:#x}, and the \
                     others are not all seeds",
                    copies.len()
                ))
            }
            None => seed_of(cluster, types, listed, group.id, id)?,
        };
        if stated.insert(seed) {
            ids.push(seed);
        }
    }
    Ok((ids, plane_at))
}

/// The layout of the mirror `group` about the reference plane `plane`. A plane
/// that the navigator lists before the group is the datum that the mirror
/// follows.
fn mirror_layout(
    listed: &[Listed],
    group: &Object<'_>,
    plane: &Object<'_>,
) -> Result<PatternLayout, String> {
    let mut stated = crate::reference_planes::plane(plane)?;
    if listed
        .iter()
        .take_while(|entry| entry.object != group.id)
        .any(|entry| entry.object == plane.id)
    {
        let datum = PickTarget::Datum {
            feature: feature_id(plane.id),
            part: None,
        };
        stated
            .inputs
            .push(ConstructionInput::coincident(input_selection(
                std::iter::once(datum),
                "the mirror plane selection is invalid",
            )?));
    }
    Ok(PatternLayout::Mirror(MirrorLayout {
        plane: stated,
        stitch_tolerance: None,
    }))
}

/// The mirror of a group (§8.2).
fn read_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
) -> Result<FeatureOperation, String> {
    let (ids, plane_at) = mirror_seeds(cluster, types, listed, group)?;
    let plane = named_of_class(
        cluster,
        types,
        word(group, plane_at, "mirror plane")?,
        "mirror plane",
        PLANE_CLASS,
    )?;
    let layout = mirror_layout(listed, group, &plane)?;
    Ok(pattern(seeds(&ids)?, layout))
}

/// The mirror of a group that stores its seeds and plane after its own
/// function name (§4.2). A seed that is a folder stands for its members.
fn read_own_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
    mirror: &MirrorGroup,
) -> Result<FeatureOperation, String> {
    let mut ids = Vec::new();
    for &seed in &mirror.seeds {
        let members = listed.iter().find_map(|entry| match &entry.kind {
            Kind::Folder(Some(members)) if entry.object == seed => Some(members.as_slice()),
            _ => None,
        });
        for &id in members.unwrap_or(&[seed]) {
            ids.push(seed_of(cluster, types, listed, group.id, id)?);
        }
    }
    let plane = named_of_class(cluster, types, mirror.plane, "mirror plane", PLANE_CLASS)?;
    let layout = mirror_layout(listed, group, &plane)?;
    Ok(pattern(seeds(&ids)?, layout))
}

/// The fast-pattern or fast-mirror part of a group and the end of its name.
fn group_function_part<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<(Object<'a>, usize)> {
    let id = crate::features::group_carrier(cluster, types, group)
        .or_else(|| View::u32_le_at(group.bytes, pattern_group::FAST_PATTERN_PART))?;
    let part = cluster.object(id)?;
    if types.class_name(part.form, part.flags) != Some(PART_CLASS) {
        return None;
    }
    let (function, end) = function_span(&part)?;
    matches!(
        function.as_str(),
        FAST_PATTERN_FUNCTION | FAST_MIRROR_FUNCTION
    )
    .then_some((part, end))
}

fn read_fast_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    group: &Object<'_>,
    part: &Object<'_>,
    end: usize,
) -> Result<FeatureOperation, String> {
    let seed = seed_of(
        cluster,
        types,
        listed,
        group.id,
        word(group, pattern_group::SEED, "seed slot at 337")?,
    )
    .map_err(|reason| format!("seed slot at 337: {reason}"))?;
    let plane_id = slot(part, end, fast_mirror_slots::PLANE)
        .map_err(|reason| format!("plane slot at name end + 68: {reason}"))?;
    let (plane, class) = named(cluster, types, plane_id, "plane slot at name end + 68")?;
    if class != PLANE_CLASS {
        return Err(format!(
            "the plane slot at name end + 68 names class {class}"
        ));
    }
    let layout = mirror_layout(listed, group, &plane)?;
    Ok(pattern(seeds(&[seed])?, layout))
}

/// State the operation of each pattern and mirror group that reads. A group
/// that does not read keeps its unresolved operation and adds
/// `feature.pattern-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<std::collections::BTreeMap<_, _>>();
    for entry in listed.iter().filter(|entry| entry.kind == Kind::Group) {
        let Some(group) = cluster.object(entry.object) else {
            continue;
        };
        let own_mirror = types
            .has_legacy_feature_storage()
            .then(|| mirror_group_of(group.bytes))
            .flatten();
        let (read, what) = match group_function_part(cluster, types, &group) {
            Some((part, end))
                if function_span(&part)
                    .is_some_and(|(function, _)| function == FAST_MIRROR_FUNCTION) =>
            {
                (
                    read_fast_mirror(cluster, types, listed, &group, &part, end),
                    "fast mirror",
                )
            }
            Some((part, end)) => (
                read_pattern(cluster, types, listed, &group, &part, end),
                "pattern",
            ),
            None => match &own_mirror {
                Some(mirror) => (
                    read_own_mirror(cluster, types, listed, &group, mirror),
                    "mirror",
                ),
                None => (read_mirror(cluster, types, listed, &group), "mirror"),
            },
        };
        match read {
            Ok(operation) => {
                if what == "fast mirror" {
                    losses.push(SolidEdgeLossCode::FeatureMirrorLayoutAssumed.note(
                        "the fast-mirror group seed and function plane are read as a mirror pattern",
                    ));
                }
                if what == "mirror" && own_mirror.is_some() {
                    losses.push(SolidEdgeLossCode::FeatureMirrorLayoutAssumed.note(
                        "the seeds and the plane after the function name of an older mirror group \
                         are read as a mirror pattern",
                    ));
                }
                let id = feature_id(entry.object);
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    feature.definition.operation = operation;
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeaturePatternUnread.note(format!(
                "the {what} feature object {:#x} does not read: {reason}; the feature stays \
                 unresolved",
                entry.object
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
