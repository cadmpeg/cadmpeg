// SPDX-License-Identifier: Apache-2.0
//! Patterns and mirrors (`docs/formats/solidedge.md` §8), stated on the
//! feature's design operation.
//!
//! A `CLSID_JMGroup` feature whose parameters do not resolve, or hold a value
//! the specification does not state, stays unresolved and adds
//! `feature.pattern-unread`. A pattern states its instances as the pattern's
//! result only. The instances of a circular pattern turn counter-clockwise
//! about the profile normal, which is a positive step about the axis
//! direction. For a partial circular pattern whose arc stores the clockwise
//! direction byte, that turning direction is assumed and adds
//! `feature.pattern-sense-assumed`. Stored lengths are metres and stored
//! angles are radians; the design states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

mod mirrored;
mod occurrences;

use std::collections::{BTreeMap, BTreeSet};

use occurrences::Occurrences;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{InstanceIndex, TopoName};
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun, RunSides,
    Spacing,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FinitePoint3, Length, UnitVector3};

use crate::collection::flagged_objects;
use crate::extents::model_point;
use crate::extents::named_of_class;
use crate::extents::positive_depth;
use crate::extents::slot;
use crate::extents::PART_CLASS;
use crate::face_names::{face_topo_name, is_blend_operation, ProducerLink, ProducerLinks};
use crate::feature_list::{
    apply, feature_id, feature_indices, function_name, function_span, Kind, Listed, ListedIndex,
    CONSTRUCTION_CLASS, GROUP_CLASS, PLANE_CLASS,
};
use crate::layout::{
    dummy_fast_pattern_slots, fast_mirror_seed_list, fast_mirror_slots, fast_pattern_seed_list,
    line_2d, mirror_group, pattern_group, pattern_group_older, pattern_result_group,
    smart_pattern_driver,
};
use crate::loss::SolidEdgeLossCode;
use crate::part_groups::mirror_group as mirror_group_of;
use crate::proxy::{counted_name_end, edge_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::selection::input_selection;
use crate::sketches::arc_record::ArcLayout;
use crate::sketches::{profile_frame, profile_members, PROFILE_AFTER_NAME_SHORT};
use crate::slots::{double_object, named, real_at, MARK_REF};
use crate::units::positive_mm;
use crate::units::MM_PER_M;

/// The function of the part that stores a pattern's profile (§8.1).
const FAST_PATTERN_FUNCTION: &str = "JMFastPatternFunction";
const FAST_MIRROR_FUNCTION: &str = "JMFastMirrorFunction";
/// The function of a body-pattern part (§8.1).
const BODY_PATTERN_FUNCTION: &str = "JMBodyPatternFunction";
/// The function of a multi-hole group child (§8.3).
pub(crate) const HOLE_FUNCTION: &str = "JMHoleFunction";
/// The counted function name of a wrapper group around a fast pattern, fast
/// mirror, or body pattern (§8.1).
const DUMMY_FAST_PATTERN_FUNCTION: &[u8] = b"JMGroupDummyFastPatternFunction\0";
/// The counted function name of a mirror copy group (§8.3).
const MIRROR_FUNCTION: &[u8] = b"JMMirrorCopyFunction\0";
/// The counted function name of a smart pattern group (§8.3).
const SMART_PATTERN_FUNCTION: &[u8] = b"JMSmartPatternFunction\0";
/// The counted function name of a user-defined multi-hole group (§8.3).
const USER_DEFINED_PATTERN_FUNCTION: &[u8] = b"JMUserDefinedPatternFunction\0";
const PATTERN_2D_CLASS: &str = "CLSID_JPattern2d";
const PROFILE_CLASS: &str = "CLSID_JProfile";
const PATTERN_3D_CURVE_CLASS: &str = "CLSID_JMPattern3dCurve";
/// Counted function name and fixed offsets of `CLSID_JMPattern3dCurve` (§8.3).
const PATTERN_3D_CURVE_FUNCTION: &[u8] = b"JMPattern3dCurveAssocFunc\0";
const CURVE_PATTERN_COUNT: usize = 36;
const CURVE_PATTERN_FIRST_STATION: usize = 50;
const CURVE_PATTERN_NEXT_STATION: usize = 98;
const CURVE_PATTERN_STATION_STRIDE: usize = 58;
const CURVE_PATTERN_STATION_TAG: u16 = 0x0022;
const CURVE_PATTERN_NAME_HEADER: usize = PATTERN_3D_CURVE_FUNCTION.len() + WORD;
const CURVE_PATTERN_VECTOR_LEN: usize = 3 * REAL;
const CURVE_PATTERN_FIRST_TANGENT: usize = CURVE_PATTERN_FIRST_STATION + CURVE_PATTERN_VECTOR_LEN;
/// Reference-triple offsets relative to the end of `JMPattern3dCurveAssocFunc\0` (§8.3).
const CURVE_PATTERN_DRIVE_SLOT: usize = 116;
const CURVE_PATTERN_COUNT_SLOT: usize = 228;
const CURVE_PATTERN_PITCH_SLOT: usize = 256;
const CURVE_PATTERN_STATION_TOL_M: f64 = 1e-5;
const CURVE_PATTERN_COUNT_TOL: f64 = 1e-9;
const CURVE_PATTERN_UNIT_TOL: f64 = 1e-6;
const LINE_CLASS: &str = "CLSID_JLine2d";
const ARC_CLASS: &str = "CLSID_JArc2d";
/// Object offset of the word that precedes the mirror plane identifier for a
/// group of no seeds; the identifier stands at this offset plus 4 per seed
/// (§8.2).
const MIRROR_PLANE_BASE: usize = 325;
/// Object offset of the copy-list identifier of a mirror of no seeds; the
/// identifier stands at this offset plus 4 per seed (§8.2).
pub(crate) const MIRROR_COPIES_BASE: usize = 106;
/// Offset of the mirror function length word for a group of no seeds (§8.3).
const FUNCTION_LENGTH_BASE: usize = 232;
/// Mark word stored with an empty carrier seed list (`count == 0`) (§8.1).
const EMPTY_SEED_LIST_MARK: u32 = 0x10;
/// Byte stride between entries of a carrier seed list (§8.1).
const FAST_SEED_STRIDE: usize = 20;

#[derive(Clone, Copy)]
struct CarrierSeedLayout {
    name: &'static str,
    tag: usize,
    count: usize,
    mark: usize,
    first_seed: usize,
    tag_value: u32,
}

const FAST_MIRROR_SEED_LAYOUT: CarrierSeedLayout = CarrierSeedLayout {
    name: "fast-mirror",
    tag: fast_mirror_seed_list::TAG,
    count: fast_mirror_seed_list::COUNT,
    mark: fast_mirror_seed_list::MARK,
    first_seed: fast_mirror_seed_list::FIRST_SEED,
    tag_value: fast_mirror_seed_list::TAG_VALUE,
};

const FAST_PATTERN_SEED_LAYOUT: CarrierSeedLayout = CarrierSeedLayout {
    name: "fast-pattern",
    tag: fast_pattern_seed_list::TAG,
    count: fast_pattern_seed_list::COUNT,
    mark: fast_pattern_seed_list::MARK,
    first_seed: fast_pattern_seed_list::FIRST_SEED,
    tag_value: fast_pattern_seed_list::TAG_VALUE,
};
/// Prefix of each `OccFor<seed_id>\0` entry name in a mirror copy list (§8.3).
const OCC_FOR_PREFIX: &[u8] = b"OccFor";
/// The header words at offsets 44, 48, and 52 of a result or hole group (§8.3).
const RESULT_HEADER_WORDS: [u32; 3] = [1, 1, 1];
/// Separator word between counted names in a result or hole
/// group (§8.3).
const LIST_FLAG_SEPARATOR: u32 = 1;
/// Word between the seed identifiers and the result list in a smart pattern
/// group (§8.3).
const SMART_RESULTS_SEPARATOR: u32 = 1;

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
const FULL_TURN_TOLERANCE: f64 = 1e-4;
/// The pattern kinds (§8.1).
const KIND_RECTANGULAR: u32 = 1;
const KIND_CIRCULAR: u32 = 2;

/// The first two words of a reference triple (§8.1).
const REFERENCE_TAG: u32 = 0x10;
const REFERENCE_MARK: u32 = 0x8000_0000;
const WORD: usize = 4;
const TWO_WORDS: usize = 2 * WORD;
const TRIPLE: usize = 12;
const REAL: usize = 8;

/// Operands of a listed `JMSmartPatternFunction` group (§8.3).
pub(crate) struct SmartPattern {
    pub(crate) seeds: Vec<u32>,
    pub(crate) results: Option<Vec<u32>>,
    occurrences: Occurrences,
    name_end: usize,
}

fn word(object: &Object<'_>, at: usize, what: &str) -> Result<u32, String> {
    View::u32_le_at(object.bytes, at)
        .ok_or_else(|| format!("the group object is too short for the {what}"))
}

/// The identifier of a reference triple `(0x10, 0x80000000, id)` at `at`.
fn reference_triple_id(bytes: &[u8], at: usize) -> Option<u32> {
    let mark = at.checked_add(WORD)?;
    let id = mark.checked_add(WORD)?;
    (View::u32_le_at(bytes, at) == Some(REFERENCE_TAG)
        && View::u32_le_at(bytes, mark) == Some(REFERENCE_MARK))
    .then(|| View::u32_le_at(bytes, id))?
}

fn header_words_match(bytes: &[u8], at: usize, expected: [u32; 3]) -> bool {
    expected.iter().enumerate().all(|(index, &value)| {
        index
            .checked_mul(WORD)
            .and_then(|offset| at.checked_add(offset))
            .and_then(|pos| View::u32_le_at(bytes, pos))
            == Some(value)
    })
}

fn read_separator_names(
    bytes: &[u8],
    start: usize,
    count: usize,
    last_sep: u32,
) -> Option<(Vec<&[u8]>, usize)> {
    if count == 0 {
        return None;
    }
    let mut at = start;
    let mut names = Vec::new();
    for index in 0..count {
        let (name, end) = crate::counted_span(bytes, at, 1)?;
        if name.last() != Some(&0) {
            return None;
        }
        names.push(name);
        at = end;
        if index.checked_add(1)? < count {
            if View::u32_le_at(bytes, at)? != LIST_FLAG_SEPARATOR
                || View::u32_le_at(bytes, at.checked_add(WORD)?)? != LIST_FLAG_SEPARATOR
            {
                return None;
            }
            at = at.checked_add(TWO_WORDS)?;
        } else {
            if View::u32_le_at(bytes, at)? != last_sep {
                return None;
            }
            at = at.checked_add(WORD)?;
        }
    }
    Some((names, at))
}

/// Operands read from a `JMGroupDummyFastPatternFunction` wrapper group (§8.1).
pub(crate) enum DummyFastPattern {
    Absent,
    Invalid,
    Slots { carrier: u32, seed: u32 },
}

/// The carrier part and seed identifiers of a `JMGroupDummyFastPatternFunction`
/// wrapper group (§8.1).
pub(crate) fn dummy_fast_pattern(group: &Object<'_>) -> DummyFastPattern {
    let Some(end) = counted_name_end(group.bytes, DUMMY_FAST_PATTERN_FUNCTION) else {
        return DummyFastPattern::Absent;
    };
    let parsed = (|| {
        let carrier = reference_triple_id(
            group.bytes,
            end.checked_add(dummy_fast_pattern_slots::CARRIER_TAG)?,
        )?;
        let seed = reference_triple_id(
            group.bytes,
            end.checked_add(dummy_fast_pattern_slots::SEED_TAG)?,
        )?;
        Some((carrier, seed))
    })();
    match parsed {
        Some((carrier, seed)) => DummyFastPattern::Slots { carrier, seed },
        None => DummyFastPattern::Invalid,
    }
}

/// The seed identifiers and copy-list identifier of a `JMMirrorCopyFunction`
/// group (§8.2, §8.3). `None` for a group of another form.
pub(crate) fn mirror_copy_operands(group: &Object<'_>) -> Option<(Vec<u32>, u32)> {
    let (seeds, seeds_end) = crate::counted_words::<Vec<_>>(group.bytes, mirror_group::SEED_COUNT)?;
    if seeds.is_empty() {
        return None;
    }
    let seeds_size = seeds_end.checked_sub(mirror_group::FIRST_SEED)?;
    let length_at = FUNCTION_LENGTH_BASE.checked_add(seeds_size)?;
    if crate::counted_span(group.bytes, length_at, 1)?.0 != MIRROR_FUNCTION {
        return None;
    }
    let copy_list = View::u32_le_at(group.bytes, MIRROR_COPIES_BASE.checked_add(seeds_size)?)?;
    Some((seeds, copy_list))
}

/// The seeds, result groups, occurrence count, and function-name end offset
/// of a `JMSmartPatternFunction` group (§8.3).
pub(crate) fn smart_pattern_operands(group: &Object<'_>) -> Option<SmartPattern> {
    let name_end = counted_name_end(group.bytes, SMART_PATTERN_FUNCTION)?;
    let (occurrences, seeds_at) = occurrences::smart_entries(group)?;
    let (seeds, at) = crate::counted_words::<Vec<_>>(group.bytes, seeds_at)?;
    if seeds.is_empty() {
        return None;
    }
    let results = (View::u32_le_at(group.bytes, at)? == SMART_RESULTS_SEPARATOR)
        .then(|| flagged_objects(group.bytes, at.checked_add(WORD)?))
        .flatten()
        .filter(|results| Some(results.len()) == occurrences.active_copies());
    Some(SmartPattern {
        seeds,
        results,
        occurrences,
        name_end,
    })
}

/// Read the entry names and form-3 object list of a group using the
/// `[count, 1, 1, 1]` header and `[1, 1]` name separators (§8.3).
fn read_result_group<'a>(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &'a Object<'_>,
    expected_count: Option<usize>,
    allowed_classes: &[&str],
) -> Option<(Vec<&'a [u8]>, Vec<u32>)> {
    let count = usize::try_from(View::u32_le_at(
        object.bytes,
        pattern_result_group::ENTRY_COUNT,
    )?)
    .ok()?;
    if count == 0
        || expected_count.is_some_and(|expected| count != expected)
        || !header_words_match(
            object.bytes,
            pattern_result_group::HEADER,
            RESULT_HEADER_WORDS,
        )
    {
        return None;
    }
    let (names, parts_at) = read_separator_names(
        object.bytes,
        pattern_result_group::LEN,
        count,
        LIST_FLAG_SEPARATOR,
    )?;
    let parts = flagged_objects(object.bytes, parts_at)?;
    if parts.len() != count {
        return None;
    }
    parts
        .iter()
        .all(|&part_id| {
            cluster
                .object_of_classes(types, part_id, allowed_classes)
                .is_some()
        })
        .then_some((names, parts))
}

/// The `CLSID_JMPart` identifiers that a smart-pattern result group holds for
/// an occurrence of `seed_count` seeds (§8.3).
pub(crate) fn smart_pattern_result_parts(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
    seed_count: usize,
) -> Option<Vec<u32>> {
    let result = cluster.object_of_class(types, id, GROUP_CLASS)?;
    read_result_group(cluster, types, &result, Some(seed_count), &[PART_CLASS])
        .map(|(_, parts)| parts)
}

/// The child `JMHoleFunction` identifiers of a listed
/// `JMUserDefinedPatternFunction` multi-hole group (§8.3).
pub(crate) fn user_defined_hole_group_parts(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<Vec<u32>> {
    counted_name_end(group.bytes, USER_DEFINED_PATTERN_FUNCTION)?;
    let (_, parts) = read_result_group(cluster, types, group, None, &[PART_CLASS])?;
    parts
        .iter()
        .all(|&part_id| {
            cluster
                .object(part_id)
                .and_then(|part| function_span(&part))
                .is_some_and(|(name, _)| name == HOLE_FUNCTION)
        })
        .then_some(parts)
}

fn pattern(seeds: PatternSeeds, layout: PatternLayout) -> FeatureOperation {
    FeatureOperation::Pattern(Box::new(Pattern::new(
        seeds,
        layout,
        PatternInstances::Implicit(Vec::new()),
    )))
}

fn finite_point(at: Vector3) -> Result<FinitePoint3, String> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
        .ok_or_else(|| "a stored point is not finite".to_owned())
}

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
        let id = reference_triple_id(bytes, at);
        found.extend(id.and_then(|id| cluster.object_of_class(types, id, class)));
        let step = if id.is_some() { TRIPLE } else { 1 };
        let Some(next) = at.checked_add(step) else {
            break;
        };
        at = next;
    }
    found
}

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
    Ok(LinearRun {
        direction: run_direction(frame, from, to)?,
        run: run(count, positive_depth(metres, &format!("{what} spacing"))?),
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

fn pattern_2d_of_profile<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    profile: u32,
) -> Result<(FrameValue, Object<'a>), String> {
    let frame = profile_frame(cluster, types, profile)
        .ok_or_else(|| "its profile frame does not read".to_owned())?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut parameters = members
        .into_iter()
        .filter_map(|id| cluster.object_of_class(types, id, PATTERN_2D_CLASS));
    let (Some(object), None) = (parameters.next(), parameters.next()) else {
        return Err("its profile has no single pattern-2d member".to_owned());
    };
    Ok((frame, object))
}

/// The seed identifiers that a carrier part states: its seed list, or without
/// one the seed slot of the wrapper or of the group (§8.1).
fn carrier_seeds(
    group: &Object<'_>,
    carrier: &CarrierPart<'_>,
    layout: Option<CarrierSeedLayout>,
) -> Result<Vec<u32>, String> {
    if let Some(layout) = layout {
        match carrier_seed_list(&carrier.part, carrier.end, layout) {
            CarrierSeedList::Seeds(list) => return Ok(list),
            CarrierSeedList::Empty => {
                return Err(format!("the {} carrier lists no seed feature", layout.name))
            }
            CarrierSeedList::Invalid => {
                return Err(format!(
                    "the {} carrier seed list does not read",
                    layout.name
                ))
            }
            CarrierSeedList::Absent => {}
        }
    }
    let seed = match carrier.seed_override {
        Some(seed) => seed,
        None => word(group, seed_offset(group, carrier.part.id), "seed")?,
    };
    Ok(vec![seed])
}

/// The pattern of a group whose `JMFastPatternFunction` or
/// `JMBodyPatternFunction` part is `part` (§8.1).
fn read_pattern(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    carrier: &CarrierPart<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<ReadPattern, String> {
    let Seeds { cluster, types, .. } = *seeds;
    let layout = (carrier.function == FAST_PATTERN_FUNCTION).then_some(FAST_PATTERN_SEED_LAYOUT);
    let stored = carrier_seeds(group, carrier, layout)?;
    let seeds = seeds.selection(group.id, stored)?;
    let profile = slot(&carrier.part, carrier.end, PROFILE_AFTER_NAME_SHORT)?;
    read_profile_pattern(seeds, cluster, types, profile, None, group.id, losses)
}

struct ReadPattern {
    operation: FeatureOperation,
    arc_direction: Option<u8>,
    normal: UnitVector3,
}

fn read_profile_pattern(
    seeds: PatternSeeds,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    profile: u32,
    stated: Option<&Occurrences>,
    group: u32,
    losses: &mut Vec<LossNote>,
) -> Result<ReadPattern, String> {
    let (frame, object) = pattern_2d_of_profile(cluster, types, profile)?;
    let base = parameter_base(types, &object)?;
    let SketchLayout {
        layout,
        arc_direction,
        arc_field_assumed,
        arc_unread,
    } = sketch_layout_with_arc(cluster, types, &frame, &object, base)?;
    if arc_unread {
        return Err("the pattern arc has an unknown record length".to_owned());
    }
    let counts = occurrences::parameter_counts(&object, base)?;
    if stated.is_some_and(|stated| {
        stated.counts()[0].checked_mul(stated.counts()[1]) != counts[0].checked_mul(counts[1])
    }) {
        return Err("the group counts do not match the pattern-2d counts".to_owned());
    }
    let (table, doubt) = match (occurrences::table(&object, base, counts), stated) {
        (Ok(table), stated) => {
            let differs = stated.is_some_and(|stated| *stated != table);
            (
                Some(table),
                differs.then_some(
                    "the group and occurrence table differ; the table prevails".to_owned(),
                ),
            )
        }
        (Err(_), Some(stated)) if stated.counts() == counts => (Some(stated.clone()), None),
        (Err(reason), _) => (None, Some(reason)),
    };
    let two_runs = matches!(&layout, PatternLayout::Linear(linear) if linear.second.is_some());
    let mut skipped = table
        .map(|table| table.skipped(two_runs))
        .transpose()?
        .unwrap_or_default();
    if arc_direction == Some(0) {
        if let PatternLayout::Circular(circular) = &layout {
            if let Spacing::Pitch {
                pitch: Some(Dimension::Literal(step)),
                ..
            } = circular.angular.spacing
            {
                if f64::from(counts[0]) * step.get() > 0.0
                    && cadmpeg_ir::scalar::is_full_turn(
                        f64::from(counts[0]) * step.get(),
                        FULL_TURN_TOLERANCE,
                    )
                {
                    for index in &mut skipped {
                        let first = index
                            .0
                            .first_mut()
                            .ok_or_else(|| "a skipped index is empty".to_owned())?;
                        let coordinate = u32::try_from(*first)
                            .map_err(|_| "a skipped index does not fit".to_owned())?;
                        let flipped = counts[0].checked_sub(coordinate).ok_or_else(|| {
                            "a skipped index exceeds the pattern count".to_owned()
                        })?;
                        *first = i32::try_from(flipped)
                            .map_err(|_| "a skipped index does not fit".to_owned())?;
                    }
                    skipped.sort_by(|left, right| left.0.cmp(&right.0));
                }
            }
        }
    }
    if let Some(reason) = doubt {
        losses.push(
            SolidEdgeLossCode::FeaturePatternOccurrencesUnread.note(format!(
                "the occurrence table of pattern {group:#x} is uncertain: {reason}"
            )),
        );
    }
    if arc_field_assumed {
        losses.push(SolidEdgeLossCode::SketchArcFieldAssumed.note(format!(
            "the arc of pattern {group:#x} has a value other than zero between the radius and the \
             direction; the value is assumed not to change the pattern"
        )));
    }
    let mut operation = pattern(seeds, layout);
    if let FeatureOperation::Pattern(pat) = &mut operation {
        pat.instances = PatternInstances::Implicit(
            skipped
                .into_iter()
                .map(|index| InstanceOverride {
                    index,
                    change: InstanceChange::Skipped,
                })
                .collect(),
        );
    }
    Ok(ReadPattern {
        operation,
        arc_direction,
        normal: frame.z_axis,
    })
}

struct SmartRead {
    operation: FeatureOperation,
    arc_direction: Option<u8>,
}

fn check_curve_station_vectors(
    bytes: &[u8],
    point_at: usize,
    tangent_at: usize,
) -> Result<(), String> {
    for axis in 0_usize..3 {
        let coord_at = axis
            .checked_mul(REAL)
            .and_then(|offset| point_at.checked_add(offset))
            .ok_or_else(|| "a curve-pattern station point offset overflows".to_owned())?;
        let coord = View::f64_le_at(bytes, coord_at)
            .ok_or_else(|| "a curve-pattern station point is truncated".to_owned())?;
        if !coord.is_finite() {
            return Err("a curve-pattern station point is not finite".to_owned());
        }
    }
    let ty_at = tangent_at
        .checked_add(REAL)
        .ok_or_else(|| "a curve-pattern station tangent offset overflows".to_owned())?;
    let tz_at = ty_at
        .checked_add(REAL)
        .ok_or_else(|| "a curve-pattern station tangent offset overflows".to_owned())?;
    let tx = View::f64_le_at(bytes, tangent_at)
        .ok_or_else(|| "a curve-pattern station tangent is truncated".to_owned())?;
    let ty = View::f64_le_at(bytes, ty_at)
        .ok_or_else(|| "a curve-pattern station tangent is truncated".to_owned())?;
    let tz = View::f64_le_at(bytes, tz_at)
        .ok_or_else(|| "a curve-pattern station tangent is truncated".to_owned())?;
    if !Vector3::new(tx, ty, tz).is_unit_within(CURVE_PATTERN_UNIT_TOL) {
        return Err("a curve-pattern station tangent is not a unit vector".to_owned());
    }
    Ok(())
}

fn curve_pattern_double(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    driver: &Object<'_>,
    name_end: usize,
    offset: usize,
    what: &str,
) -> Result<f64, String> {
    let at = name_end
        .checked_add(offset)
        .ok_or_else(|| format!("curve-pattern {what} slot offset overflows"))?;
    let id = reference_triple_id(driver.bytes, at)
        .ok_or_else(|| format!("curve-pattern {what} reference triple does not read"))?;
    double_object(cluster, types, id).ok_or_else(|| {
        format!("the curve-pattern {what} object does not hold a finite double value")
    })
}

/// The path pattern of a `CLSID_JMPattern3dCurve` driver object (§8.3).
fn read_curve_pattern(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    smart: &SmartPattern,
    driver: &Object<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<SmartRead, String> {
    let Seeds { cluster, types, .. } = *seeds;
    let name_end = counted_name_end(driver.bytes, PATTERN_3D_CURVE_FUNCTION).ok_or_else(|| {
        "the CLSID_JMPattern3dCurve driver lacks JMPattern3dCurveAssocFunc".to_owned()
    })?;
    let name_at = name_end
        .checked_sub(CURVE_PATTERN_NAME_HEADER)
        .ok_or_else(|| "the curve-pattern driver function name offset underflows".to_owned())?;
    let count = View::u32_le_at(driver.bytes, CURVE_PATTERN_COUNT)
        .ok_or_else(|| "the curve-pattern driver is too short for its count".to_owned())?;
    if count < 2 {
        return Err("the curve-pattern driver states fewer than two instances".to_owned());
    }
    if smart.occurrences.counts() != [count, 1] {
        return Err(
            "the smart pattern group counts do not match the curve-pattern count".to_owned(),
        );
    }
    let count_value = curve_pattern_double(
        cluster,
        types,
        driver,
        name_end,
        CURVE_PATTERN_COUNT_SLOT,
        "count",
    )?;
    if !count_value.is_finite() || (count_value - f64::from(count)).abs() > CURVE_PATTERN_COUNT_TOL
    {
        return Err("the curve-pattern scalar count does not match the station count".to_owned());
    }
    let pitch_m = curve_pattern_double(
        cluster,
        types,
        driver,
        name_end,
        CURVE_PATTERN_PITCH_SLOT,
        "pitch",
    )?;
    let pitch = positive_mm(pitch_m, "curve-pattern spacing")?;
    let station_end = CURVE_PATTERN_NEXT_STATION
        .checked_add(
            count
                .checked_sub(1)
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| n.checked_mul(CURVE_PATTERN_STATION_STRIDE))
                .ok_or_else(|| "the curve-pattern station table overflows".to_owned())?,
        )
        .ok_or_else(|| "the curve-pattern station table overflows".to_owned())?;
    if station_end > name_at {
        return Err("the curve-pattern station table runs past its function name".to_owned());
    }
    check_curve_station_vectors(
        driver.bytes,
        CURVE_PATTERN_FIRST_STATION,
        CURVE_PATTERN_FIRST_TANGENT,
    )?;
    for k in 1_u32..count {
        let index = k
            .checked_sub(1)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| "a curve-pattern station index overflows".to_owned())?;
        let base = index
            .checked_mul(CURVE_PATTERN_STATION_STRIDE)
            .and_then(|offset| CURVE_PATTERN_NEXT_STATION.checked_add(offset))
            .ok_or_else(|| "a curve-pattern station offset overflows".to_owned())?;
        if View::u16_le_at(driver.bytes, base) != Some(CURVE_PATTERN_STATION_TAG) {
            return Err("a curve-pattern station has an unexpected tag".to_owned());
        }
        let arc_length_at = base
            .checked_add(2)
            .ok_or_else(|| "a curve-pattern station arc length offset overflows".to_owned())?;
        let arc_length = View::f64_le_at(driver.bytes, arc_length_at)
            .ok_or_else(|| "a curve-pattern station arc length is truncated".to_owned())?;
        if !arc_length.is_finite()
            || (arc_length - f64::from(k) * pitch_m).abs() > CURVE_PATTERN_STATION_TOL_M
        {
            return Err(
                "the curve-pattern stations are not uniformly spaced at the stated pitch"
                    .to_owned(),
            );
        }
        let point_at = base
            .checked_add(10)
            .ok_or_else(|| "a curve-pattern station point offset overflows".to_owned())?;
        let tangent_at = point_at
            .checked_add(CURVE_PATTERN_VECTOR_LEN)
            .ok_or_else(|| "a curve-pattern station tangent offset overflows".to_owned())?;
        check_curve_station_vectors(driver.bytes, point_at, tangent_at)?;
    }
    let drive_at = name_end
        .checked_add(CURVE_PATTERN_DRIVE_SLOT)
        .ok_or_else(|| "curve-pattern drive curve slot offset overflows".to_owned())?;
    let drive_id = reference_triple_id(driver.bytes, drive_at)
        .ok_or_else(|| "curve-pattern drive curve reference triple does not read".to_owned())?;
    let drive_proxy = named_of_class(
        cluster,
        types,
        drive_id,
        "curve-pattern drive curve",
        PROXY_CLASS,
    )?;
    let (path, path_complete) = edge_selection(&drive_proxy);
    if !matches!(path.picks, Picks::Named(_)) {
        return Err("the curve-pattern drive curve proxy stores no readable edge".to_owned());
    }
    let pitch_mm = Length::from(pitch);
    let selection = seeds.selection(group.id, smart.seeds.clone())?;
    let run = PatternRun::new(
        Spacing::Pitch {
            count: Some(Dimension::Literal(count)),
            pitch: Some(Dimension::Literal(pitch_mm)),
        },
        Some(RunSides::One),
    );
    let skipped = smart.occurrences.skipped(false)?;
    let mut operation = pattern(
        selection,
        PatternLayout::Path {
            path,
            run,
            orientation: None,
        },
    );
    if let FeatureOperation::Pattern(pat) = &mut operation {
        pat.instances = PatternInstances::Implicit(
            skipped
                .into_iter()
                .map(|index| InstanceOverride {
                    index,
                    change: InstanceChange::Skipped,
                })
                .collect(),
        );
    }
    if smart.results.is_none() {
        losses.push(SolidEdgeLossCode::FeaturePatternOccurrencesUnread.note(
            "the smart pattern result list does not read; the layout is retained without copy ownership",
        ));
    }
    if !path_complete {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
            "the drive curve of curve smart pattern {:#x}: a record of the edge object does not \
             read",
            group.id
        )));
    }
    losses.push(SolidEdgeLossCode::FeaturePatternCurveAssumed.note(format!(
        "smart pattern {:#x} follows curve driver {:#x}: the path edge, count, and uniform \
         arc-length pitch are read; the orientation mode, anchor point, and secondary curve slots \
         remain unconfirmed and unstated",
        group.id, driver.id
    )));
    Ok(SmartRead {
        operation,
        arc_direction: None,
    })
}

fn same_seed_set(a: &[u32], b: &[u32]) -> bool {
    a.len() == b.len()
        && a.iter().copied().collect::<BTreeSet<_>>() == b.iter().copied().collect::<BTreeSet<_>>()
}

/// The pattern of a listed `JMSmartPatternFunction` group (§8.3).
fn read_smart_pattern(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    smart: &SmartPattern,
    losses: &mut Vec<LossNote>,
) -> Result<SmartRead, String> {
    let Seeds { cluster, types, .. } = *seeds;
    match carrier_seed_list(group, smart.name_end, FAST_PATTERN_SEED_LAYOUT) {
        CarrierSeedList::Absent => {}
        CarrierSeedList::Seeds(ids) if same_seed_set(&ids, &smart.seeds) => {}
        _ => losses.push(SolidEdgeLossCode::FeaturePatternSeedsAssumed.note(format!(
            "smart pattern {:#x}: the seed list after its function name does not read or differs; the seed list of the group entries is assumed",
            group.id
        ))),
    }
    let driver_id = slot(group, smart.name_end, smart_pattern_driver::DRIVER)
        .map_err(|reason| format!("smart pattern driver slot at name end + 68: {reason}"))?;
    let (_, class) = named(cluster, types, driver_id, "smart pattern driver")?;
    if class == PATTERN_3D_CURVE_CLASS {
        let driver = cluster
            .object_of_class(types, driver_id, PATTERN_3D_CURVE_CLASS)
            .ok_or_else(|| "the curve-pattern driver object is absent".to_owned())?;
        return read_curve_pattern(seeds, group, smart, &driver, losses);
    }
    if class != PROFILE_CLASS {
        return Err(format!("the smart pattern driver slot names class {class}"));
    }
    let selection = seeds.selection(group.id, smart.seeds.clone())?;
    let read = read_profile_pattern(
        selection,
        cluster,
        types,
        driver_id,
        Some(&smart.occurrences),
        group.id,
        losses,
    )?;
    if smart.results.is_none() {
        losses.push(SolidEdgeLossCode::FeaturePatternOccurrencesUnread.note(
            "the smart pattern result list does not read; the layout is retained without copy ownership",
        ));
    }
    Ok(SmartRead {
        operation: read.operation,
        arc_direction: read.arc_direction,
    })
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

/// The layout that a pattern-2d object states (§8.1).
struct SketchLayout {
    layout: PatternLayout,
    /// The direction byte of the arc of a circular pattern.
    arc_direction: Option<u8>,
    /// Whether the arc of a circular pattern stores a value in the field of
    /// unknown meaning (§5.2).
    arc_field_assumed: bool,
    /// Whether the arc of a circular pattern has a record length without a
    /// known layout. The circular layout then states no axis.
    arc_unread: bool,
}

/// The layout of the pattern-2d object `object` in the profile frame `frame`,
/// whose parameters stand at the offset `base` (§8.1). A circular layout states
/// no axis when its arc has a record length without a known layout.
pub(crate) fn sketch_layout(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    object: &Object<'_>,
    base: usize,
) -> Result<PatternLayout, String> {
    sketch_layout_with_arc(cluster, types, frame, object, base).map(|read| read.layout)
}

fn sketch_layout_with_arc(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    object: &Object<'_>,
    base: usize,
) -> Result<SketchLayout, String> {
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
            let first = linear_run(
                frame,
                first,
                count(first_count, "first")?,
                first_step,
                "first",
            )?;
            let layout = PatternLayout::Linear(LinearLayout::repeating(first, second));
            Ok(SketchLayout {
                layout,
                arc_direction: None,
                arc_field_assumed: false,
                arc_unread: false,
            })
        }
        KIND_CIRCULAR => {
            let arcs = referenced(cluster, types, object, ARC_CLASS);
            let Some(arc) = arcs.first() else {
                return Err("a circular pattern references no arc".to_owned());
            };
            let fields = ArcLayout::of(arc.bytes);
            let arc_direction = fields
                .and_then(|fields| fields.direction(arc.bytes))
                .filter(|&dir| dir == 0 || dir == 1);
            let axis = fields
                .map(|fields| {
                    let [u, v] = pair(arc, fields.center_x, "pattern arc")?;
                    let centre = model_point(frame, u * MM_PER_M, v * MM_PER_M);
                    Ok::<_, String>(AxisValue {
                        origin: finite_point(centre)?,
                        direction: frame.z_axis,
                    })
                })
                .transpose()?;
            let instances = count(first_count, "first")?;
            if first_step == 0.0 {
                return Err("the angle between instances is zero".to_owned());
            }
            let step = Angle::new(first_step)
                .ok_or_else(|| "the angle between instances is not finite".to_owned())?;
            let layout = PatternLayout::Circular(CircularLayout::new(
                Construction::<kinds::Axis> {
                    resolved: axis,
                    ..Construction::default()
                },
                run(instances, Dimension::Literal(step)),
            ));
            Ok(SketchLayout {
                layout,
                arc_direction,
                arc_field_assumed: fields
                    .is_some_and(|fields| fields.unidentified_value(arc.bytes)),
                arc_unread: fields.is_none(),
            })
        }
        other => Err(format!("the pattern kind {other} is not 1 or 2")),
    }
}

struct CopyIndex {
    owners: Vec<(u32, &'static str, BTreeSet<u32>)>,
    by_part: BTreeMap<u32, Option<usize>>,
}

impl CopyIndex {
    fn new() -> Self {
        Self {
            owners: Vec::new(),
            by_part: BTreeMap::new(),
        }
    }

    fn record(&mut self, owner: u32, kind: &'static str, copies: BTreeSet<u32>) {
        let index = self.owners.len();
        for &part_id in &copies {
            cadmpeg_core::decode::insert_unique(&mut self.by_part, part_id, index);
        }
        self.owners.push((owner, kind, copies));
    }

    fn owner_of(&self, id: u32) -> Option<(u32, &'static str, &BTreeSet<u32>)> {
        let index = (*self.by_part.get(&id)?)?;
        let (owner, kind, copies) = self.owners.get(index)?;
        Some((*owner, *kind, copies))
    }
}

/// What a stored seed identifier of a group is resolved against.
struct Seeds<'a, 'b> {
    cluster: &'a Cluster<'b>,
    types: &'a TypeTable,
    listed: &'a ListedIndex<'a>,
    prior: CopyIndex,
    listed_ids: &'a BTreeSet<u32>,
    fast_patterns: BTreeMap<u32, u32>,
}

impl Seeds<'_, '_> {
    /// The seed features of `group` that the identifiers `stored` name, in
    /// stored order without repeats. A folder stands for its members. Copies
    /// made by an earlier mirror or smart pattern stand for that group when
    /// all of them are present in `stored` (§8.2, §8.3).
    fn resolve(&self, group: u32, stored: Vec<u32>) -> Result<Vec<u32>, String> {
        let mut distinct = BTreeSet::new();
        let mut members = Vec::new();
        for id in stored {
            let named = match self.listed.kind(id) {
                Some(Kind::Folder(Some(members))) => members.as_slice(),
                _ => &[id],
            };
            members.extend(named.iter().copied().filter(|&id| distinct.insert(id)));
        }
        let mut ids = Vec::new();
        let mut stated = BTreeSet::new();
        for id in members {
            let copied = if self.listed.contains(id) {
                None
            } else {
                self.prior.owner_of(id)
            };
            let seed = match copied {
                Some((owner, _, copies)) if copies.is_subset(&distinct) => owner,
                Some((owner, kind, copies)) => {
                    return Err(format!(
                        "the seed {id:#x} is one of {} copies of the {kind} {owner:#x}, and the \
                         others are not all seeds",
                        copies.len()
                    ))
                }
                None => self.listed_before(group, id)?,
            };
            if stated.insert(seed) {
                ids.push(seed);
            }
        }
        Ok(ids)
    }

    /// The feature `id` names, listed before the group object `group`.
    fn listed_before(&self, group: u32, id: u32) -> Result<u32, String> {
        if self.listed.lists_before(id, group)
            && !matches!(
                self.listed.kind(id),
                Some(Kind::Folder(_) | Kind::Unreadable)
            )
        {
            return Ok(id);
        }
        let (_, class) = named(self.cluster, self.types, id, "seed")?;
        Err(format!(
            "the seed {id:#x} of class {class} is not a readable feature listed before the group"
        ))
    }

    /// The seeds of the pattern `group` that the identifiers `stored` name.
    fn selection(&self, group: u32, stored: Vec<u32>) -> Result<PatternSeeds, String> {
        let seeds = self.resolve(group, stored)?;
        if seeds.is_empty() {
            return Err("the seeds of the group name no feature".to_owned());
        }
        let features = input_selection(
            seeds
                .into_iter()
                .map(|id| PickTarget::FeatureResult(feature_id(id))),
            "the seed selection is invalid",
        )?;
        Ok(PatternSeeds::Features {
            features,
            method: None,
        })
    }
}

/// The stored seed identifiers of a mirror group and the offset of the plane
/// identifier that follows them (§8.2).
fn mirror_seeds(group: &Object<'_>) -> Result<(Vec<u32>, usize), String> {
    let (stored, seeds_end) = crate::counted_words::<Vec<_>>(group.bytes, mirror_group::SEED_COUNT)
        .ok_or_else(|| "the seed list of the group object does not read".to_owned())?;
    if stored.is_empty() {
        return Err("the mirror has no seed".to_owned());
    }
    let plane_at = seeds_end
        .checked_sub(mirror_group::FIRST_SEED)
        .and_then(|size| size.checked_add(MIRROR_PLANE_BASE))
        .ok_or_else(|| "the mirror plane offset overflows".to_owned())?;
    Ok((stored, plane_at))
}

fn mirror_layout(
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    plane: &Object<'_>,
) -> Result<PatternLayout, String> {
    let mut stated = crate::reference_planes::plane(plane)?;
    if listed.lists_before(plane.id, group.id) {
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
    Ok(PatternLayout::Mirror(MirrorLayout::new(stated)))
}

/// The mirror of `group` that reads the seed identifiers `stored` and the
/// reference plane object `plane` (§4.2, §8.2).
fn read_mirror(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    stored: &[u32],
    plane: u32,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let (stored, patterns) = mirrored::resolve(seeds, stored);
    let seeds_read = seeds.selection(group.id, stored)?;
    let plane = named_of_class(
        seeds.cluster,
        seeds.types,
        plane,
        "mirror plane",
        PLANE_CLASS,
    )?;
    if !patterns.is_empty() {
        return mirrored::read(seeds, group, seeds_read, &patterns, &plane, losses);
    }
    let layout = mirror_layout(seeds.listed, group, &plane)?;
    Ok(pattern(seeds_read, layout))
}

/// The mirror of a group that stores its seeds and plane at fixed offsets
/// (§8.2).
fn read_copy_mirror(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let (stored, plane_at) = mirror_seeds(group)?;
    let plane = word(group, plane_at, "mirror plane")?;
    read_mirror(seeds, group, &stored, plane, losses)
}

struct CarrierPart<'a> {
    part: Object<'a>,
    function: String,
    end: usize,
    seed_override: Option<u32>,
}

/// The carrier part of a group, its function name end offset, and any seed
/// identifier stored by a `JMGroupDummyFastPatternFunction` wrapper (§8.1).
/// A wrapper whose reference triples fail to read returns `Err` instead of
/// falling back to fixed offsets.
fn group_function_part<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Result<Option<CarrierPart<'a>>, String> {
    let (id, seed_override) = match dummy_fast_pattern(group) {
        DummyFastPattern::Slots { carrier, seed } => (carrier, Some(seed)),
        DummyFastPattern::Invalid => {
            return Err(
                "the JMGroupDummyFastPatternFunction wrapper reference triples do not read"
                    .to_owned(),
            );
        }
        DummyFastPattern::Absent => {
            let Some(id) = crate::feature_list::group_carrier(cluster, types, group)
                .or_else(|| View::u32_le_at(group.bytes, pattern_group::FAST_PATTERN_PART))
            else {
                return Ok(None);
            };
            (id, None)
        }
    };
    let Some(part) = cluster.object(id) else {
        return if seed_override.is_some() {
            Err(format!("the wrapper carrier {id:#x} is absent"))
        } else {
            Ok(None)
        };
    };
    if types.class_name(part.form, part.flags) != Some(PART_CLASS) {
        return if seed_override.is_some() {
            Err(format!("the wrapper carrier {id:#x} is not a {PART_CLASS}"))
        } else {
            Ok(None)
        };
    }
    let Some((function, end)) = function_span(&part) else {
        return if seed_override.is_some() {
            Err(format!(
                "the wrapper carrier {id:#x} function name does not read"
            ))
        } else {
            Ok(None)
        };
    };
    let matched = matches!(
        function.as_str(),
        FAST_PATTERN_FUNCTION | FAST_MIRROR_FUNCTION
    ) || (function == BODY_PATTERN_FUNCTION && seed_override.is_some());
    if matched {
        Ok(Some(CarrierPart {
            part,
            function,
            end,
            seed_override,
        }))
    } else if seed_override.is_some() {
        Err(format!(
            "the wrapper carrier {id:#x} has unread function {function}"
        ))
    } else {
        Ok(None)
    }
}

enum CarrierSeedList {
    Absent,
    Empty,
    Invalid,
    Seeds(Vec<u32>),
}

/// The seed identifiers listed inside a `JMFastMirrorFunction` or
/// `JMFastPatternFunction` carrier part after its function name (§8.1).
fn carrier_seed_list(part: &Object<'_>, end: usize, layout: CarrierSeedLayout) -> CarrierSeedList {
    let Some(tag_at) = end.checked_add(layout.tag) else {
        return CarrierSeedList::Absent;
    };
    if View::u32_le_at(part.bytes, tag_at) != Some(layout.tag_value) {
        return CarrierSeedList::Absent;
    }
    let Some(count_at) = end.checked_add(layout.count) else {
        return CarrierSeedList::Invalid;
    };
    let Some(count_raw) = View::u32_le_at(part.bytes, count_at) else {
        return CarrierSeedList::Invalid;
    };
    let Some(mark) = end
        .checked_add(layout.mark)
        .and_then(|at| View::u32_le_at(part.bytes, at))
    else {
        return CarrierSeedList::Invalid;
    };
    if count_raw == 0 {
        return if mark == EMPTY_SEED_LIST_MARK || mark == MARK_REF {
            CarrierSeedList::Empty
        } else {
            CarrierSeedList::Invalid
        };
    }
    if mark != MARK_REF {
        return CarrierSeedList::Invalid;
    }
    let Some(first) = end.checked_add(layout.first_seed) else {
        return CarrierSeedList::Invalid;
    };
    let seeds =
        crate::counted_rows(part.bytes, count_at, first, FAST_SEED_STRIDE).and_then(|(rows, _)| {
            rows.chunks_exact(FAST_SEED_STRIDE)
                .map(|row| View::u32_le_at(row, 0))
                .collect::<Option<Vec<_>>>()
        });
    let Some(seeds) = seeds else {
        return CarrierSeedList::Invalid;
    };
    CarrierSeedList::Seeds(seeds)
}

/// The mirror of a group whose `JMFastMirrorFunction` part is `carrier`
/// (§8.2).
fn read_fast_mirror(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    carrier: &CarrierPart<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let stored = carrier_seeds(group, carrier, Some(FAST_MIRROR_SEED_LAYOUT))?;
    let plane = slot(&carrier.part, carrier.end, fast_mirror_slots::PLANE)
        .map_err(|reason| format!("plane slot at name end + 68: {reason}"))?;
    read_mirror(seeds, group, &stored, plane, losses)
}

/// The copy-list identifier and `(seed, copy)` pairs of a
/// `JMMirrorCopyFunction` group whose copy list uses the §8.3 result-group
/// grammar and names each entry `OccFor<seed_id>\0`.
pub(crate) fn mirror_copy_entries(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_ids: &BTreeSet<u32>,
    group: &Object<'_>,
) -> Option<(u32, Vec<(u32, u32)>)> {
    let (seeds, copy_list_id) = mirror_copy_operands(group)?;
    if listed_ids.contains(&copy_list_id) {
        return None;
    }
    let copies_obj = cluster.object_of_class(types, copy_list_id, GROUP_CLASS)?;
    let (names, copies) = read_result_group(
        cluster,
        types,
        &copies_obj,
        Some(seeds.len()),
        &[PART_CLASS, CONSTRUCTION_CLASS],
    )?;
    let mut pairs = Vec::new();
    for ((&seed_id, &copy_id), entry_name) in seeds.iter().zip(&copies).zip(&names) {
        if listed_ids.contains(&copy_id) {
            return None;
        }
        let body = entry_name.strip_suffix(&[0])?;
        let digits = body.strip_prefix(OCC_FOR_PREFIX)?;
        let named_seed: u32 = std::str::from_utf8(digits).ok()?.parse().ok()?;
        if named_seed != seed_id {
            return None;
        }
        pairs.push((seed_id, copy_id));
    }
    Some((copy_list_id, pairs))
}

fn is_partial_clockwise(operation: &FeatureOperation, arc_direction: Option<u8>) -> bool {
    let FeatureOperation::Pattern(pat) = operation else {
        return false;
    };
    let PatternLayout::Circular(circular) = &pat.layout else {
        return false;
    };
    let Spacing::Pitch {
        count: Some(Dimension::Literal(count)),
        pitch: Some(Dimension::Literal(step)),
    } = circular.angular.spacing
    else {
        return false;
    };
    let total = f64::from(count) * step.get();
    count > 1
        && arc_direction == Some(0)
        && !(total > 0.0 && cadmpeg_ir::scalar::is_full_turn(total, FULL_TURN_TOLERANCE))
}

/// The copy index of smart-pattern occurrence `result_idx + 1` in the emitted
/// pattern layout's coordinate convention (§8.1, §8.3). Returns `None` when
/// the layout is unresolved, multi-run, or a partial clockwise arc.
fn smart_pattern_instance_index(
    operation: Option<&FeatureOperation>,
    result_idx: usize,
    arc_direction: Option<u8>,
) -> Option<InstanceIndex> {
    let Some(FeatureOperation::Pattern(pat)) = operation else {
        return None;
    };
    let PatternInstances::Implicit(overrides) = &pat.instances else {
        return None;
    };
    let occ = u32::try_from(result_idx.checked_add(1)?).ok()?;
    let instance = match &pat.layout {
        PatternLayout::Linear(linear) if linear.second.is_none() => {
            let Spacing::Pitch {
                count: Some(Dimension::Literal(count)),
                ..
            } = linear.first.run.spacing
            else {
                return None;
            };
            i32::try_from(occ)
                .ok()
                .filter(|_| occ < count)
                .map(|k| InstanceIndex(vec![k]))
        }
        PatternLayout::Circular(circular) => {
            let Spacing::Pitch {
                count: Some(Dimension::Literal(count)),
                pitch: Some(Dimension::Literal(step)),
            } = circular.angular.spacing
            else {
                return None;
            };
            let step = step.get();
            if occ >= count {
                return None;
            }
            let coord = match arc_direction {
                Some(1) => occ,
                Some(0)
                    if f64::from(count) * step > 0.0
                        && cadmpeg_ir::scalar::is_full_turn(
                            f64::from(count) * step,
                            FULL_TURN_TOLERANCE,
                        ) =>
                {
                    count.checked_sub(occ)?
                }
                _ => return None,
            };
            Some(InstanceIndex(vec![i32::try_from(coord).ok()?]))
        }
        PatternLayout::Path { run, .. } => {
            let Spacing::Pitch {
                count: Some(Dimension::Literal(count)),
                ..
            } = run.spacing
            else {
                return None;
            };
            i32::try_from(occ)
                .ok()
                .filter(|_| occ < count)
                .map(|k| InstanceIndex(vec![k]))
        }
        _ => None,
    };
    instance.filter(|index| {
        !overrides.iter().any(|instance| {
            instance.index == *index && matches!(instance.change, InstanceChange::Skipped)
        })
    })
}

fn pattern_seed_name(
    seed_id: u32,
    links: &ProducerLinks,
    listed: &ListedIndex<'_>,
    blend_features: &BTreeSet<cadmpeg_ir::design::ids::FeatureId>,
) -> Option<TopoName> {
    if let Some(link) = links.get(seed_id) {
        return Some(link.to_topo_name(blend_features));
    }
    let kind = listed.kind(seed_id)?;
    match kind {
        Kind::Function(_) | Kind::Construction(_) | Kind::Group => {
            let fid = feature_id(seed_id);
            Some(face_topo_name(fid.clone(), blend_features.contains(&fid)))
        }
        _ => None,
    }
}

enum GroupLinkSource<'a> {
    Carrier {
        carrier: &'a CarrierPart<'a>,
        is_mirror_op: bool,
    },
    Smart {
        smart: &'a SmartPattern,
        parts_by_result: Vec<Option<Vec<u32>>>,
        arc_direction: Option<u8>,
        operation: Option<&'a FeatureOperation>,
    },
    Mirror {
        is_mirror_op: bool,
        entries: Option<Vec<(u32, u32)>>,
    },
}

fn record_group_links(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    blend_features: &BTreeSet<cadmpeg_ir::design::ids::FeatureId>,
    group: &Object<'_>,
    source: GroupLinkSource<'_>,
    producer_links: &mut ProducerLinks,
) {
    let group_fid = feature_id(group.id);
    match source {
        GroupLinkSource::Carrier {
            carrier,
            is_mirror_op,
        } => {
            if listed.contains(carrier.part.id) {
                return;
            }
            let single_seed = (carrier.function == FAST_MIRROR_FUNCTION && is_mirror_op)
                .then(|| {
                    match carrier_seed_list(&carrier.part, carrier.end, FAST_MIRROR_SEED_LAYOUT) {
                        CarrierSeedList::Seeds(seeds) => {
                            let mut unique = BTreeSet::new();
                            unique.extend(seeds);
                            (unique.len() == 1)
                                .then(|| unique.into_iter().next())
                                .flatten()
                        }
                        _ => None,
                    }
                })
                .flatten();
            let link = match single_seed
                .and_then(|id| pattern_seed_name(id, producer_links, listed, blend_features))
            {
                Some(of) => ProducerLink::Instance {
                    group: group_fid,
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(of),
                },
                None => ProducerLink::GroupFeature { group: group_fid },
            };
            producer_links.insert(carrier.part.id, link);
        }
        GroupLinkSource::Smart {
            smart,
            parts_by_result,
            arc_direction,
            operation,
        } => {
            for (position, parts) in smart.occurrences.copy_positions().zip(parts_by_result) {
                let Some(parts) = parts else {
                    continue;
                };
                let instance = position.checked_sub(1).and_then(|result_idx| {
                    smart_pattern_instance_index(operation, result_idx, arc_direction)
                });
                for (&seed_id, &copy_id) in smart.seeds.iter().zip(&parts) {
                    if listed.contains(copy_id) {
                        continue;
                    }
                    let link = match (
                        instance.as_ref(),
                        pattern_seed_name(seed_id, producer_links, listed, blend_features),
                    ) {
                        (Some(instance), Some(of)) => ProducerLink::Instance {
                            group: group_fid.clone(),
                            instance: instance.clone(),
                            of: Box::new(of),
                        },
                        _ => ProducerLink::GroupFeature {
                            group: group_fid.clone(),
                        },
                    };
                    producer_links.insert(copy_id, link);
                }
            }
        }
        GroupLinkSource::Mirror {
            is_mirror_op,
            entries,
        } => {
            let Some(entries) = entries else {
                return;
            };
            let paired_by_function = entries.iter().all(|&(seed_id, copy_id)| {
                let Some(seed_obj) = cluster.object(seed_id) else {
                    return false;
                };
                let seed_class = types.class_name(seed_obj.form, seed_obj.flags);
                let Some(copy_obj) = cluster.object(copy_id) else {
                    return false;
                };
                if seed_class != types.class_name(copy_obj.form, copy_obj.flags) {
                    return false;
                }
                if seed_class != Some(PART_CLASS) {
                    return true;
                }
                let seed_fn = function_name(&seed_obj);
                seed_fn.is_some() && seed_fn == function_name(&copy_obj)
            });
            for (seed_id, copy_id) in entries {
                let link = if is_mirror_op && paired_by_function {
                    match pattern_seed_name(seed_id, producer_links, listed, blend_features) {
                        Some(of) => ProducerLink::Instance {
                            group: group_fid.clone(),
                            instance: InstanceIndex(vec![1]),
                            of: Box::new(of),
                        },
                        None => ProducerLink::GroupFeature {
                            group: group_fid.clone(),
                        },
                    }
                } else {
                    ProducerLink::GroupFeature {
                        group: group_fid.clone(),
                    }
                };
                producer_links.insert(copy_id, link);
            }
        }
    }
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> ProducerLinks {
    let feature_indices = feature_indices(&ir.design.features);
    let blend_features: BTreeSet<cadmpeg_ir::design::ids::FeatureId> = ir
        .design
        .features
        .iter()
        .filter(|feature| is_blend_operation(&feature.definition.operation))
        .map(|feature| feature.id.clone())
        .collect();
    let listed_ids: BTreeSet<u32> = listed.iter().map(|entry| entry.object).collect();
    let listed_index = ListedIndex::from_listed(listed);
    let mut seeds = Seeds {
        cluster,
        types,
        listed: &listed_index,
        prior: CopyIndex::new(),
        listed_ids: &listed_ids,
        fast_patterns: BTreeMap::new(),
    };
    let mut producer_links = ProducerLinks::default();
    for entry in listed.iter().filter(|entry| entry.kind == Kind::Group) {
        let Some(group) = cluster.object(entry.object) else {
            continue;
        };
        let own_mirror = types
            .has_legacy_feature_storage()
            .then(|| mirror_group_of(group.bytes))
            .flatten();
        let mut carrier_for_link: Option<CarrierPart<'_>> = None;
        let mut smart_for_link: Option<(SmartPattern, Option<u8>)> = None;
        let mut mirror_entries: Option<Vec<(u32, u32)>> = None;
        let mut arc_direction: Option<u8> = None;
        let (read, what, wrapped_fast_mirror) = match group_function_part(cluster, types, &group) {
            Err(reason) => (Err(reason), "pattern wrapper", false),
            Ok(Some(carrier)) => {
                let res = if carrier.function == FAST_MIRROR_FUNCTION {
                    (
                        read_fast_mirror(&seeds, &group, &carrier, losses),
                        "fast mirror",
                        carrier.seed_override.is_some(),
                    )
                } else {
                    let what = if carrier.function == BODY_PATTERN_FUNCTION {
                        "body pattern"
                    } else {
                        "pattern"
                    };
                    let read = read_pattern(&seeds, &group, &carrier, losses);
                    arc_direction = read.as_ref().ok().and_then(|read| read.arc_direction);
                    (read.map(|read| read.operation), what, false)
                };
                carrier_for_link = Some(carrier);
                res
            }
            Ok(None) => {
                if let Some(mirror) = &own_mirror {
                    (
                        read_mirror(&seeds, &group, &mirror.seeds, mirror.plane, losses),
                        "mirror",
                        false,
                    )
                } else if let Some(smart) = smart_pattern_operands(&group) {
                    let read = read_smart_pattern(&seeds, &group, &smart, losses);
                    arc_direction = read.as_ref().ok().and_then(|read| read.arc_direction);
                    smart_for_link = Some((smart, arc_direction));
                    (read.map(|read| read.operation), "smart pattern", false)
                } else if let Some(holes) = user_defined_hole_group_parts(cluster, types, &group) {
                    (
                        Err(format!(
                            "the group holds {} child JMHoleFunction feature(s); it is not a \
                             pattern of a seed",
                            holes.len()
                        )),
                        "multi-hole group",
                        false,
                    )
                } else {
                    mirror_entries = mirror_copy_entries(cluster, types, &listed_ids, &group)
                        .map(|(_, pairs)| pairs);
                    (read_copy_mirror(&seeds, &group, losses), "mirror", false)
                }
            }
        };
        let smart_parts = if let Some((smart, _)) = smart_for_link.as_ref() {
            let mut parts_by_result = Vec::new();
            let mut copies = BTreeSet::new();
            let mut all_valid = true;
            for &result_id in smart.results.as_deref().unwrap_or_default() {
                if listed_ids.contains(&result_id) {
                    all_valid = false;
                    parts_by_result.push(None);
                    continue;
                }
                let Some(parts) =
                    smart_pattern_result_parts(cluster, types, result_id, smart.seeds.len())
                else {
                    all_valid = false;
                    parts_by_result.push(None);
                    continue;
                };
                for &part_id in &parts {
                    if listed_ids.contains(&part_id) || !copies.insert(part_id) {
                        all_valid = false;
                    }
                }
                parts_by_result.push(Some(parts));
            }
            if all_valid && !copies.is_empty() {
                seeds.prior.record(entry.object, "smart pattern", copies);
            }
            Some(parts_by_result)
        } else {
            if let Some(entries) = mirror_entries.as_ref() {
                let copies = entries.iter().map(|&(_, copy_id)| copy_id).collect();
                seeds.prior.record(entry.object, "mirror", copies);
            }
            None
        };
        if let Some(carrier) = &carrier_for_link {
            if carrier.function == FAST_PATTERN_FUNCTION && !listed_ids.contains(&carrier.part.id) {
                seeds.fast_patterns.insert(carrier.part.id, group.id);
            }
        }
        let projected = match read {
            Ok(operation) => {
                if what == "fast mirror" && !wrapped_fast_mirror {
                    losses.push(SolidEdgeLossCode::FeatureMirrorLayoutAssumed.note(
                        "the fast-mirror group seed and function plane are read as a mirror pattern",
                    ));
                }
                if what == "body pattern" {
                    losses.push(SolidEdgeLossCode::FeatureBodyPatternAssumed.note(
                        "the body-pattern carrier and profile are read as a pattern of the seed",
                    ));
                }
                if is_partial_clockwise(&operation, arc_direction) {
                    losses.push(SolidEdgeLossCode::FeaturePatternSenseAssumed.note(
                        "the partial circular pattern stores a clockwise arc direction; \
                         the layout assumes counter-clockwise turns about the profile normal",
                    ));
                }
                if what == "mirror" && own_mirror.is_some() {
                    losses.push(SolidEdgeLossCode::FeatureMirrorLayoutAssumed.note(
                        "the seeds and the plane after the function name of an older mirror group \
                         are read as a mirror pattern",
                    ));
                }
                Ok((operation, false))
            }
            Err(reason) => Err((
                SolidEdgeLossCode::FeaturePatternUnread,
                format!(
                    "the {what} feature object {:#x} does not read: {reason}; the feature stays \
                     unresolved",
                    entry.object
                ),
            )),
        };
        let found = feature_indices.get(&feature_id(entry.object)).copied();
        let stored_idx = found.filter(|_| projected.is_ok());
        if let Some(index) = found {
            if let Some(feature) = ir.design.features.get_mut(index) {
                apply(feature, projected, losses);
            }
        }
        let group_op = stored_idx
            .and_then(|idx| ir.design.features.get(idx))
            .map(|feature| &feature.definition.operation);
        let is_mirror_op = matches!(
            group_op,
            Some(FeatureOperation::Pattern(pat))
                if matches!(pat.layout, PatternLayout::Mirror(_))
                    && matches!(pat.instances, PatternInstances::Implicit(_))
        );
        let source = if let Some(carrier) = carrier_for_link.as_ref() {
            Some(GroupLinkSource::Carrier {
                carrier,
                is_mirror_op,
            })
        } else if own_mirror.is_some() {
            None
        } else if let Some((smart, arc_direction)) = smart_for_link.as_ref() {
            Some(GroupLinkSource::Smart {
                smart,
                parts_by_result: smart_parts.unwrap_or_default(),
                arc_direction: *arc_direction,
                operation: group_op,
            })
        } else {
            Some(GroupLinkSource::Mirror {
                is_mirror_op,
                entries: mirror_entries,
            })
        };
        if let Some(source) = source {
            record_group_links(
                cluster,
                types,
                &listed_index,
                &blend_features,
                &group,
                source,
                &mut producer_links,
            );
        }
    }
    producer_links
}

#[cfg(test)]
mod tests;
