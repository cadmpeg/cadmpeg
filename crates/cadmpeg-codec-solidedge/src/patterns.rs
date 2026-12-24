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

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{InstanceIndex, TopoName};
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

use crate::assembly::collection::flagged_objects;
use crate::extents::input_selection;
use crate::extents::model_point;
use crate::extents::named;
use crate::extents::named_of_class;
use crate::extents::real_at;
use crate::extents::slot;
use crate::extents::MARK_REF;
use crate::extents::MM_PER_M;
use crate::extents::PART_CLASS;
use crate::face_names::{face_topo_name, is_blend_operation, ProducerLink, ProducerLinks};
use crate::features::feature_id;
use crate::features::feature_indices;
use crate::features::function_name;
use crate::features::function_span;
use crate::features::part_groups::{mirror_group as mirror_group_of, MirrorGroup};
use crate::features::Kind;
use crate::features::Listed;
use crate::features::GROUP_CLASS;
use crate::layout::{
    arc_2d, dummy_fast_pattern_slots, fast_mirror_seed_list, fast_mirror_slots,
    fast_pattern_seed_list, line_2d, mirror_group, pattern_group, pattern_group_older,
    pattern_result_group, smart_pattern_driver, smart_pattern_group,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::counted_name_end;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{profile_frame, profile_members, PROFILE_AFTER_NAME_SHORT};

/// The function of the part that stores a pattern's profile (§8.1).
const FAST_PATTERN_FUNCTION: &str = "JMFastPatternFunction";
/// The function of a fast-mirror part.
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
/// The class of the pattern parameters.
const PATTERN_2D_CLASS: &str = "CLSID_JPattern2d";
/// The class of a profile object.
const PROFILE_CLASS: &str = "CLSID_JProfile";
/// The class of a 3D curve pattern driver.
const PATTERN_3D_CURVE_CLASS: &str = "CLSID_JMPattern3dCurve";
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
/// Offset of the mirror function length word for a group of no seeds (§8.3).
const FUNCTION_LENGTH_BASE: usize = 232;
/// Mark word stored with an empty carrier seed list (`count == 0`) (§8.1).
const EMPTY_SEED_LIST_MARK: u32 = 0x10;
/// Byte stride between entries of a carrier seed list (§8.1).
const FAST_SEED_STRIDE: usize = 20;

#[derive(Clone, Copy)]
struct CarrierSeedLayout {
    tag: usize,
    count: usize,
    mark: usize,
    first_seed: usize,
    tag_value: u32,
}

const FAST_MIRROR_SEED_LAYOUT: CarrierSeedLayout = CarrierSeedLayout {
    tag: fast_mirror_seed_list::TAG,
    count: fast_mirror_seed_list::COUNT,
    mark: fast_mirror_seed_list::MARK,
    first_seed: fast_mirror_seed_list::FIRST_SEED,
    tag_value: fast_mirror_seed_list::TAG_VALUE,
};

const FAST_PATTERN_SEED_LAYOUT: CarrierSeedLayout = CarrierSeedLayout {
    tag: fast_pattern_seed_list::TAG,
    count: fast_pattern_seed_list::COUNT,
    mark: fast_pattern_seed_list::MARK,
    first_seed: fast_pattern_seed_list::FIRST_SEED,
    tag_value: fast_pattern_seed_list::TAG_VALUE,
};
/// Prefix of each `OccFor<seed_id>\0` entry name in a mirror copy list (§8.3).
const OCC_FOR_PREFIX: &[u8] = b"OccFor";
/// The header words at offsets 44, 48, and 52 of a smart pattern group (§8.3).
const SMART_HEADER_WORDS: [u32; 3] = [1, 0, 1];
/// The header words at offsets 44, 48, and 52 of a result or hole group (§8.3).
const RESULT_HEADER_WORDS: [u32; 3] = [1, 1, 1];
/// Separator word between counted names in a smart pattern, result, or hole
/// group (§8.3).
const LIST_FLAG_SEPARATOR: u32 = 1;
/// Word terminating the occurrence names before the seed count in a smart
/// pattern group (§8.3).
const LIST_TERMINATOR: u32 = 0;
/// Word between the seed identifiers and the result list in a smart pattern
/// group (§8.3).
const SMART_RESULTS_SEPARATOR: u32 = 1;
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
/// Tolerance in radians when comparing `count * step` against a full turn.
const FULL_TURN_TOLERANCE: f64 = 1e-4;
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

/// Operands of a listed `JMSmartPatternFunction` group (§8.3).
pub(crate) struct SmartPattern {
    pub(crate) seeds: Vec<u32>,
    pub(crate) results: Vec<u32>,
    occurrences: usize,
    name_end: usize,
}

fn word(object: &Object<'_>, at: usize, what: &str) -> Result<u32, String> {
    View::u32_le_at(object.bytes, at)
        .ok_or_else(|| format!("the group object is too short for the {what}"))
}

/// First position and kind of each listed object for indexed seed lookups.
struct ListedIndex<'a> {
    positions: BTreeMap<u32, usize>,
    kinds: BTreeMap<u32, &'a Kind>,
}

impl<'a> ListedIndex<'a> {
    fn from_listed(listed: &'a [Listed]) -> Self {
        let mut positions = BTreeMap::new();
        let mut kinds = BTreeMap::new();
        for (index, entry) in listed.iter().enumerate() {
            positions.entry(entry.object).or_insert(index);
            kinds.insert(entry.object, &entry.kind);
        }
        Self { positions, kinds }
    }

    /// Whether the list names `object` before it names `other`.
    fn lists_before(&self, object: u32, other: u32) -> bool {
        self.positions.get(&object).is_some_and(|at| {
            self.positions
                .get(&other)
                .is_none_or(|other_at| at < other_at)
        })
    }
}

/// The identifier of a reference triple `(0x10, 0x80000000, id)` at `at`.
fn reference_triple_id(bytes: &[u8], at: usize) -> Option<u32> {
    let mark = at.checked_add(WORD)?;
    let id = mark.checked_add(WORD)?;
    (View::u32_le_at(bytes, at) == Some(REFERENCE_TAG)
        && View::u32_le_at(bytes, mark) == Some(REFERENCE_MARK))
    .then(|| View::u32_le_at(bytes, id))?
}

/// The offset after a `u32`-counted NUL-terminated ASCII name at `at`.
fn after_counted_name(bytes: &[u8], at: usize) -> Option<usize> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let start = at.checked_add(WORD)?;
    let end = start.checked_add(length)?;
    (bytes.get(start..end)?.last() == Some(&0)).then_some(end)
}

/// Check the three header words at `at`.
fn header_words_match(bytes: &[u8], at: usize, expected: [u32; 3]) -> bool {
    expected.iter().enumerate().all(|(index, &value)| {
        index
            .checked_mul(WORD)
            .and_then(|offset| at.checked_add(offset))
            .and_then(|pos| View::u32_le_at(bytes, pos))
            == Some(value)
    })
}

/// Advance past `count` counted names starting at `start`, checking the
/// separator words after each entry. Entries before the last carry `[1, 1]`;
/// the last carries `last_sep`.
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
    let mut names = Vec::with_capacity(bounded_len(
        u64::try_from(count).ok()?,
        WORD + 1,
        bytes.len().checked_sub(start)?,
    )?);
    for index in 0..count {
        let name_start = at.checked_add(WORD)?;
        at = after_counted_name(bytes, at)?;
        names.push(bytes.get(name_start..at)?);
        if index + 1 < count {
            if View::u32_le_at(bytes, at)? != LIST_FLAG_SEPARATOR
                || View::u32_le_at(bytes, at.checked_add(WORD)?)? != LIST_FLAG_SEPARATOR
            {
                return None;
            }
            at = at.checked_add(2 * WORD)?;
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

/// Read `count` consecutive little-endian `u32` values starting at `at`.
fn read_u32_list(bytes: &[u8], at: usize, count: usize) -> Option<Vec<u32>> {
    let size = count.checked_mul(WORD)?;
    let end = at.checked_add(size)?;
    bytes
        .get(at..end)?
        .chunks_exact(WORD)
        .map(|chunk| View::u32_le_at(chunk, 0))
        .collect()
}

/// The seed identifiers and copy-list identifier of a `JMMirrorCopyFunction`
/// group (§8.2, §8.3). `None` for a group of another form.
pub(crate) fn mirror_copy_operands(group: &Object<'_>) -> Option<(Vec<u32>, u32)> {
    let count = usize::try_from(View::u32_le_at(group.bytes, mirror_group::SEED_COUNT)?).ok()?;
    if count == 0 {
        return None;
    }
    let seeds_size = count.checked_mul(WORD)?;
    let length_at = FUNCTION_LENGTH_BASE.checked_add(seeds_size)?;
    let name_at = length_at.checked_add(WORD)?;
    let length = usize::try_from(View::u32_le_at(group.bytes, length_at)?).ok()?;
    if group.bytes.get(name_at..name_at.checked_add(length)?)? != MIRROR_FUNCTION {
        return None;
    }
    let seeds = read_u32_list(group.bytes, mirror_group::FIRST_SEED, count)?;
    let copy_list = View::u32_le_at(group.bytes, MIRROR_COPIES_BASE.checked_add(seeds_size)?)?;
    Some((seeds, copy_list))
}

/// The seeds, result groups, occurrence count, and function-name end offset
/// of a `JMSmartPatternFunction` group (§8.3).
pub(crate) fn smart_pattern_operands(group: &Object<'_>) -> Option<SmartPattern> {
    let name_end = counted_name_end(group.bytes, SMART_PATTERN_FUNCTION)?;
    let occurrences = usize::try_from(View::u32_le_at(
        group.bytes,
        smart_pattern_group::OCCURRENCE_COUNT,
    )?)
    .ok()?;
    if occurrences < 2
        || occurrences > group.bytes.len() / (WORD + 1)
        || !header_words_match(group.bytes, smart_pattern_group::HEADER, SMART_HEADER_WORDS)
    {
        return None;
    }
    let (_, mut at) = read_separator_names(
        group.bytes,
        smart_pattern_group::LEN,
        occurrences,
        LIST_TERMINATOR,
    )?;
    let seed_count = usize::try_from(View::u32_le_at(group.bytes, at)?).ok()?;
    at = at.checked_add(WORD)?;
    if seed_count == 0 || seed_count > group.bytes.len().checked_sub(at)? / WORD {
        return None;
    }
    let seeds = read_u32_list(group.bytes, at, seed_count)?;
    at = at.checked_add(seed_count.checked_mul(WORD)?)?;
    if View::u32_le_at(group.bytes, at)? != SMART_RESULTS_SEPARATOR {
        return None;
    }
    let results = flagged_objects(group.bytes, at.checked_add(WORD)?)?;
    if results.len() != occurrences.checked_sub(1)? {
        return None;
    }
    Some(SmartPattern {
        seeds,
        results,
        occurrences,
        name_end,
    })
}

/// Read the entry names and form-3 `CLSID_JMPart` list of a group using the
/// `[count, 1, 1, 1]` header and `[1, 1]` name separators (§8.3).
fn read_result_group<'a>(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &'a Object<'_>,
    expected_count: Option<usize>,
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
                .object(part_id)
                .is_some_and(|part| types.class_name(part.form, part.flags) == Some(PART_CLASS))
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
    let result = cluster
        .object(id)
        .filter(|object| types.class_name(object.form, object.flags) == Some(GROUP_CLASS))?;
    read_result_group(cluster, types, &result, Some(seed_count)).map(|(_, parts)| parts)
}

/// The child `JMHoleFunction` identifiers of a listed
/// `JMUserDefinedPatternFunction` multi-hole group (§8.3).
pub(crate) fn user_defined_hole_group_parts(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<Vec<u32>> {
    counted_name_end(group.bytes, USER_DEFINED_PATTERN_FUNCTION)?;
    let (_, parts) = read_result_group(cluster, types, group, None)?;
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

/// The feature `id` names, listed before the group object `group`.
fn seed_of(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: u32,
    id: u32,
) -> Result<u32, String> {
    let cutoff = listed.positions.get(&group).copied();
    let readable = listed
        .positions
        .get(&id)
        .is_some_and(|&pos| cutoff.is_none_or(|limit| pos < limit))
        && !matches!(
            listed.kinds.get(&id),
            Some(Kind::Folder(_) | Kind::Unreadable)
        );
    if readable {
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
        let id = reference_triple_id(bytes, at);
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

/// The profile frame and sole `CLSID_JPattern2d` member of profile `profile`.
fn pattern_2d_of_profile<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    profile: u32,
) -> Result<(FrameValue, Object<'a>), String> {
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
    Ok((frame, object))
}

/// Resolve `raw_seeds` to readable timeline features strictly before `group`,
/// preserving stored order and removing exact duplicates.
fn resolve_ordered_seeds(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: u32,
    raw_seeds: Vec<u32>,
) -> Result<Vec<u32>, String> {
    let mut seen = BTreeSet::new();
    let mut ids = Vec::with_capacity(raw_seeds.len());
    for raw in raw_seeds {
        let id = seed_of(cluster, types, listed, group, raw)?;
        if seen.insert(id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// The pattern of a group whose `JMFastPatternFunction` or
/// `JMBodyPatternFunction` part is `part` (§8.1).
fn read_pattern(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    part: &Object<'_>,
    end: usize,
    seed_override: Option<u32>,
) -> Result<(FeatureOperation, Option<u8>), String> {
    let seed_layout = (function_name(part).as_deref() == Some(FAST_PATTERN_FUNCTION))
        .then_some(FAST_PATTERN_SEED_LAYOUT);
    let raw_seeds = match seed_layout.map(|layout| carrier_seed_list(part, end, layout)) {
        Some(CarrierSeedList::Empty) => {
            return Err("the fast-pattern carrier lists no seed feature".to_owned());
        }
        Some(CarrierSeedList::Invalid) => {
            return Err("the fast-pattern carrier seed list does not read".to_owned());
        }
        Some(CarrierSeedList::Seeds(list)) => list,
        Some(CarrierSeedList::Absent) | None => {
            let raw_seed = match seed_override {
                Some(seed) => seed,
                None => word(group, seed_offset(group, part.id), "seed")?,
            };
            vec![raw_seed]
        }
    };
    let ids = resolve_ordered_seeds(cluster, types, listed, group.id, raw_seeds)?;
    let profile = slot(part, end, PROFILE_AFTER_NAME_SHORT)?;
    let (frame, object) = pattern_2d_of_profile(cluster, types, profile)?;
    let seeds = seeds(&ids)?;
    let base = parameter_base(types, &object)?;
    let (layout, arc_direction) =
        sketch_layout_with_direction(cluster, types, &frame, &object, base)?;
    Ok((pattern(seeds, layout), arc_direction))
}

/// The total number of instances stated by a linear or circular layout.
fn expected_instances(layout: &PatternLayout) -> Option<usize> {
    match layout {
        PatternLayout::Linear(linear) => {
            let count_of = |pattern_run: &PatternRun<Length>| match pattern_run.spacing {
                Spacing::Pitch {
                    count: Some(Dimension::Literal(value)),
                    ..
                } => usize::try_from(value).ok(),
                _ => None,
            };
            let first = count_of(&linear.first.run)?;
            let second = match &linear.second {
                Some(second) => count_of(&second.run)?,
                None => 1,
            };
            first.checked_mul(second)
        }
        PatternLayout::Circular(circular) => match circular.angular.spacing {
            Spacing::Pitch {
                count: Some(Dimension::Literal(value)),
                ..
            } => usize::try_from(value).ok(),
            _ => None,
        },
        _ => None,
    }
}

/// The pattern of a listed `JMSmartPatternFunction` group whose driver at
/// `name_end + 68` is a `CLSID_JProfile` with one `CLSID_JPattern2d` (§8.3).
fn read_smart_pattern(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    smart: &SmartPattern,
    prior: &CopyIndex,
) -> Result<(FeatureOperation, Option<u8>), String> {
    let driver_id = slot(group, smart.name_end, smart_pattern_driver::DRIVER)
        .map_err(|reason| format!("smart pattern driver slot at name end + 68: {reason}"))?;
    let (_, class) = named(cluster, types, driver_id, "smart pattern driver")?;
    if class == PATTERN_3D_CURVE_CLASS {
        return Err(
            "the smart pattern follows a 3D curve (CLSID_JMPattern3dCurve), which is not read"
                .to_owned(),
        );
    }
    if class != PROFILE_CLASS {
        return Err(format!("the smart pattern driver slot names class {class}"));
    }
    let (frame, object) = pattern_2d_of_profile(cluster, types, driver_id)?;
    let base = parameter_base(types, &object)?;
    let (layout, arc_direction) =
        sketch_layout_with_direction(cluster, types, &frame, &object, base)?;
    if expected_instances(&layout) != Some(smart.occurrences) {
        return Err(format!(
            "the pattern occurrence count {} does not match the pattern-2d counts",
            smart.occurrences
        ));
    }
    let ids = resolve_seeds(cluster, types, listed, group.id, smart.seeds.clone(), prior)?;
    Ok((pattern(seeds(&ids)?, layout), arc_direction))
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
    sketch_layout_with_direction(cluster, types, frame, object, base).map(|(layout, _)| layout)
}

fn sketch_layout_with_direction(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    object: &Object<'_>,
    base: usize,
) -> Result<(PatternLayout, Option<u8>), String> {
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
            Ok((layout, None))
        }
        KIND_CIRCULAR => {
            let arcs = referenced(cluster, types, object, ARC_CLASS);
            let Some(arc) = arcs.first() else {
                return Err("a circular pattern references no arc".to_owned());
            };
            let arc_direction = arc
                .bytes
                .get(arc_2d::DIRECTION)
                .copied()
                .filter(|&dir| dir == 0 || dir == 1);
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
            Ok((layout, arc_direction))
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

/// Index of copy parts created by earlier listed mirror and smart-pattern
/// groups, built incrementally in timeline order for `O(log n)` seed lookup.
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
            self.by_part
                .entry(part_id)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
        self.owners.push((owner, kind, copies));
    }

    fn owner_of(&self, id: u32) -> Option<(u32, &'static str, &BTreeSet<u32>)> {
        let index = (*self.by_part.get(&id)?)?;
        let (owner, kind, copies) = &self.owners[index];
        Some((*owner, *kind, copies))
    }
}

/// Resolve stored seed identifiers into listed feature identifiers before
/// `group`. Copies made by an earlier mirror or smart pattern stand for that
/// group when all of them are present in `stored` (§8.2, §8.3).
fn resolve_seeds(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: u32,
    stored: Vec<u32>,
    prior: &CopyIndex,
) -> Result<Vec<u32>, String> {
    let distinct = stored.iter().copied().collect::<BTreeSet<_>>();
    let mut ids = Vec::new();
    let mut read = BTreeSet::new();
    let mut stated = BTreeSet::new();
    for id in stored.into_iter().filter(|&id| read.insert(id)) {
        let copied = if listed.positions.contains_key(&id) {
            None
        } else {
            prior.owner_of(id)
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
            None => seed_of(cluster, types, listed, group, id)?,
        };
        if stated.insert(seed) {
            ids.push(seed);
        }
    }
    Ok(ids)
}

/// The seed features of a mirror group, in stored order, and the offset of
/// the plane identifier that follows them (§8.2). The copies that an earlier
/// mirror or smart pattern made stand for that group when all of them are seeds.
fn mirror_seeds(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    prior: &CopyIndex,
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
    let ids = resolve_seeds(cluster, types, listed, group.id, stored, prior)?;
    Ok((ids, plane_at))
}

/// The layout of the mirror `group` about the reference plane `plane`. A plane
/// that the navigator lists before the group is the datum that the mirror
/// follows.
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
    Ok(PatternLayout::Mirror(MirrorLayout {
        plane: stated,
        stitch_tolerance: None,
    }))
}

/// The mirror of a group (§8.2).
fn read_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    prior: &CopyIndex,
) -> Result<FeatureOperation, String> {
    let (ids, plane_at) = mirror_seeds(cluster, types, listed, group, prior)?;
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
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    mirror: &MirrorGroup,
) -> Result<FeatureOperation, String> {
    let mut ids = Vec::new();
    for &seed in &mirror.seeds {
        let members = match listed.kinds.get(&seed) {
            Some(Kind::Folder(Some(members))) => Some(members.as_slice()),
            _ => None,
        };
        for &id in members.unwrap_or(&[seed]) {
            ids.push(seed_of(cluster, types, listed, group.id, id)?);
        }
    }
    let plane = named_of_class(cluster, types, mirror.plane, "mirror plane", PLANE_CLASS)?;
    let layout = mirror_layout(listed, group, &plane)?;
    Ok(pattern(seeds(&ids)?, layout))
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
            let Some(id) = crate::features::group_carrier(cluster, types, group)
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
    let Some(count_raw) = end
        .checked_add(layout.count)
        .and_then(|at| View::u32_le_at(part.bytes, at))
    else {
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
    let Some(avail) = part.bytes.len().checked_sub(first) else {
        return CarrierSeedList::Invalid;
    };
    let Some(count) = bounded_len(u64::from(count_raw), FAST_SEED_STRIDE, avail) else {
        return CarrierSeedList::Invalid;
    };
    let mut seeds = Vec::with_capacity(count);
    for idx in 0..count {
        let Some(id) = idx
            .checked_mul(FAST_SEED_STRIDE)
            .and_then(|offset| first.checked_add(offset))
            .and_then(|at| View::u32_le_at(part.bytes, at))
        else {
            return CarrierSeedList::Invalid;
        };
        seeds.push(id);
    }
    CarrierSeedList::Seeds(seeds)
}

fn read_fast_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    group: &Object<'_>,
    part: &Object<'_>,
    end: usize,
    seed_override: Option<u32>,
) -> Result<FeatureOperation, String> {
    let ids = match carrier_seed_list(part, end, FAST_MIRROR_SEED_LAYOUT) {
        CarrierSeedList::Empty => {
            return Err("the fast-mirror carrier lists no seed feature".to_owned());
        }
        CarrierSeedList::Invalid => {
            return Err("the fast-mirror carrier seed list does not read".to_owned());
        }
        CarrierSeedList::Seeds(list) => {
            resolve_ordered_seeds(cluster, types, listed, group.id, list)?
        }
        CarrierSeedList::Absent => {
            let seed = match seed_override {
                Some(seed) => seed_of(cluster, types, listed, group.id, seed)?,
                None => seed_of(
                    cluster,
                    types,
                    listed,
                    group.id,
                    word(group, pattern_group::SEED, "seed slot at 337")?,
                )
                .map_err(|reason| format!("seed slot at 337: {reason}"))?,
            };
            vec![seed]
        }
    };
    let plane_id = slot(part, end, fast_mirror_slots::PLANE)
        .map_err(|reason| format!("plane slot at name end + 68: {reason}"))?;
    let (plane, class) = named(cluster, types, plane_id, "plane slot at name end + 68")?;
    if class != PLANE_CLASS {
        return Err(format!(
            "the plane slot at name end + 68 names class {class}"
        ));
    }
    let layout = mirror_layout(listed, group, &plane)?;
    Ok(pattern(seeds(&ids)?, layout))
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
    let copies_obj = cluster
        .object(copy_list_id)
        .filter(|object| types.class_name(object.form, object.flags) == Some(GROUP_CLASS))?;
    let (names, copies) = read_result_group(cluster, types, &copies_obj, Some(seeds.len()))?;
    let mut pairs = Vec::with_capacity(seeds.len());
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

fn is_full_turn(count: u32, step: f64) -> bool {
    (f64::from(count) * step - std::f64::consts::TAU).abs() <= FULL_TURN_TOLERANCE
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
    count > 1 && arc_direction == Some(0) && !is_full_turn(count, step.get())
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
    if !matches!(pat.instances, PatternInstances::Implicit(_)) {
        return None;
    }
    let occ = u32::try_from(result_idx.checked_add(1)?).ok()?;
    match &pat.layout {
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
                Some(0) if is_full_turn(count, step) => count.checked_sub(occ)?,
                _ => return None,
            };
            Some(InstanceIndex(vec![i32::try_from(coord).ok()?]))
        }
        _ => None,
    }
}

/// The structured face name of a seed referenced by a mirror or smart pattern
/// copy, resolving nested copies recursively through `links`. Returns `None`
/// for profiles, folders, and unlisted objects.
fn pattern_seed_name(
    seed_id: u32,
    links: &ProducerLinks,
    listed_kinds: &BTreeMap<u32, &Kind>,
    blend_features: &BTreeSet<cadmpeg_ir::design::ids::FeatureId>,
) -> Option<TopoName> {
    if let Some(link) = links.get(seed_id) {
        return Some(link.to_topo_name(blend_features));
    }
    let kind = *listed_kinds.get(&seed_id)?;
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

/// Record non-timeline carrier and copy object links for `group` in
/// `producer_links`.
fn record_group_links(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_kinds: &BTreeMap<u32, &Kind>,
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
            if listed_kinds.contains_key(&carrier.part.id) {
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
                .and_then(|id| pattern_seed_name(id, producer_links, listed_kinds, blend_features))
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
            for (result_idx, parts) in parts_by_result.into_iter().enumerate() {
                let Some(parts) = parts else {
                    continue;
                };
                let instance = smart_pattern_instance_index(operation, result_idx, arc_direction);
                for (&seed_id, &copy_id) in smart.seeds.iter().zip(&parts) {
                    if listed_kinds.contains_key(&copy_id) {
                        continue;
                    }
                    let link = match (
                        instance.as_ref(),
                        pattern_seed_name(seed_id, producer_links, listed_kinds, blend_features),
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
                if types.class_name(seed_obj.form, seed_obj.flags) != Some(PART_CLASS) {
                    return true;
                }
                let Some(copy_obj) = cluster.object(copy_id) else {
                    return false;
                };
                let seed_fn = function_name(&seed_obj);
                seed_fn.is_some() && seed_fn == function_name(&copy_obj)
            });
            for (seed_id, copy_id) in entries {
                let link = if is_mirror_op && paired_by_function {
                    match pattern_seed_name(seed_id, producer_links, listed_kinds, blend_features) {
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

/// State the operation of each pattern and mirror group that reads, and return
/// non-timeline carrier and copy object links for face naming. A group that
/// does not read keeps its unresolved operation and adds
/// `feature.pattern-unread`.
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
    let mut prior = CopyIndex::new();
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
                let res = match carrier.function.as_str() {
                    FAST_MIRROR_FUNCTION => (
                        read_fast_mirror(
                            cluster,
                            types,
                            &listed_index,
                            &group,
                            &carrier.part,
                            carrier.end,
                            carrier.seed_override,
                        ),
                        "fast mirror",
                        carrier.seed_override.is_some(),
                    ),
                    BODY_PATTERN_FUNCTION => {
                        let op = match read_pattern(
                            cluster,
                            types,
                            &listed_index,
                            &group,
                            &carrier.part,
                            carrier.end,
                            carrier.seed_override,
                        ) {
                            Ok((op, dir)) => {
                                arc_direction = dir;
                                Ok(op)
                            }
                            Err(reason) => Err(reason),
                        };
                        (op, "body pattern", false)
                    }
                    _ => {
                        let op = match read_pattern(
                            cluster,
                            types,
                            &listed_index,
                            &group,
                            &carrier.part,
                            carrier.end,
                            carrier.seed_override,
                        ) {
                            Ok((op, dir)) => {
                                arc_direction = dir;
                                Ok(op)
                            }
                            Err(reason) => Err(reason),
                        };
                        (op, "pattern", false)
                    }
                };
                carrier_for_link = Some(carrier);
                res
            }
            Ok(None) => {
                if let Some(mirror) = &own_mirror {
                    (
                        read_own_mirror(cluster, types, &listed_index, &group, mirror),
                        "mirror",
                        false,
                    )
                } else if let Some(smart) = smart_pattern_operands(&group) {
                    let res = match read_smart_pattern(
                        cluster,
                        types,
                        &listed_index,
                        &group,
                        &smart,
                        &prior,
                    ) {
                        Ok((op, dir)) => {
                            arc_direction = dir;
                            (Ok(op), dir)
                        }
                        Err(reason) => (Err(reason), None),
                    };
                    smart_for_link = Some((smart, res.1));
                    (res.0, "smart pattern", false)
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
                    (
                        read_mirror(cluster, types, &listed_index, &group, &prior),
                        "mirror",
                        false,
                    )
                }
            }
        };
        let smart_parts = if let Some((smart, _)) = smart_for_link.as_ref() {
            let mut parts_by_result = Vec::with_capacity(smart.results.len());
            let mut copies = BTreeSet::new();
            let mut all_valid = true;
            for &result_id in &smart.results {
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
                prior.record(entry.object, "smart pattern", copies);
            }
            Some(parts_by_result)
        } else {
            if let Some(entries) = mirror_entries.as_ref() {
                let copies = entries.iter().map(|&(_, copy_id)| copy_id).collect();
                prior.record(entry.object, "mirror", copies);
            }
            None
        };
        let mut stored_idx = None;
        match read {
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
                if let Some(&idx) = feature_indices.get(&feature_id(entry.object)) {
                    ir.design.features[idx].definition.operation = operation;
                    stored_idx = Some(idx);
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeaturePatternUnread.note(format!(
                "the {what} feature object {:#x} does not read: {reason}; the feature stays \
                 unresolved",
                entry.object
            ))),
        }
        let group_op = stored_idx.map(|idx| &ir.design.features[idx].definition.operation);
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
                &listed_index.kinds,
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
