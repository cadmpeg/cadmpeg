// SPDX-License-Identifier: Apache-2.0
//! Sketches (`docs/formats/solidedge.md` §5): the profile a feature consumes,
//! stated as one planar design sketch on the stored frame with its lines,
//! circles, arcs, elliptical arcs and hole positions, plus keypoints,
//! geometric constraints and dimensions (§5.5).
//!
//! A profile that does not read is a loss and the rest of the document still
//! projects. Stored lengths are metres; the design states millimetres.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    EllipseAxes, EntityDefinition, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane,
    SketchSolve,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, FiniteVector3, UnitVector2};

use crate::construction_features::EXTRUDE_FUNCTION;
use crate::extents::MM_PER_M;
use crate::features::{construction_function, feature_id, function_span, Kind, Listed};
use crate::layout::{
    arc_2d, bsp_curve_2d, circle_2d, construction_extrude_slots, elliptical_arc_2d, extent_slots,
    helix_options, hole_2d, hole_slots, line_2d, loft_slots, point_2d, profile, profile_2d,
    profile_extended, sweep_list_entry, sweep_list_header, sweep_profile_lists,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};

pub(crate) mod current_members;
pub(crate) mod loft_guides;
pub(crate) mod member_chain;
mod pattern_profile;
mod profile_sets;
mod relations;
pub(crate) use relations::constraint_id;

/// The class of a feature stored as a part function.
const PART_CLASS: &str = "CLSID_JMPart";
/// The class of a sketch profile.
const PROFILE_CLASS: &str = "CLSID_JProfile";
/// The class of the profile of a pattern (§5.3).
const PATTERN_PROFILE_CLASS: &str = "CLSID_JPatternProfile";
/// The class of the member list of a profile.
const PROFILE_2D_CLASS: &str = "CLSID_JProfile2d";
/// The member classes that are curves, and the class that joins curves.
const LINE_CLASS: &str = "CLSID_JLine2d";
const CIRCLE_CLASS: &str = "CLSID_JCircle2d";
const ARC_CLASS: &str = "CLSID_JArc2d";
const ELLIPTICAL_ARC_CLASS: &str = "Elliptical Arc Object";
const ELLIP_ARC_CLASS: &str = "CLSID_JEllipArc2d";
const POINT_2D_CLASS: &str = "CLSID_JPoint2d";
/// Curve role words stored at the trailing `u32` of lines, circles and arcs (§5.2).
const CURVE_FLAG_CONSTRUCTION: u32 = 0x8000_0016;
const CURVE_FLAG_CENTERLINE: u32 = 0x8000_0018;
/// Direction of an arc that runs clockwise from its start angle.
const CLOCKWISE: u8 = 0;
/// Direction of an arc that runs counterclockwise from its start angle.
const COUNTERCLOCKWISE: u8 = 1;
const SPLINE_CLASS: &str = "CLSID_JBspCurve2d";
const KEYPOINT_CLASS: &str = "CLSID_JKeyPoint2d";
/// The class of a hole position of a profile (§7.2), stated as a sketch point.
pub(crate) const HOLE_2D_CLASS: &str = "CLSID_JHole2d";

/// Bytes from the end of a function name to the profile identifier of the
/// functions that consume a profile of a sketch (§5.3).
pub(crate) const PROFILE_AFTER_NAME: usize = extent_slots::PROFILE;
/// The same offset for a hole, a flange and a fast pattern.
pub(crate) const PROFILE_AFTER_NAME_SHORT: usize = hole_slots::PROFILE;

/// The profile identifiers of a swept protrusion: the trace curves, which are
/// the path and then its guide curves, and the section profiles.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SweepProfiles {
    pub(crate) traces: Vec<u32>,
    pub(crate) sections: Vec<u32>,
    pub(crate) end: usize,
}

/// The entries of the list whose header starts at `at`, and the offset after
/// the list. `None` where the stored block is too short to hold the list.
fn sweep_list(bytes: &[u8], at: usize) -> Option<(Vec<u32>, usize)> {
    let count = usize::try_from(View::u32_le_at(
        bytes,
        at.checked_add(sweep_list_header::COUNT)?,
    )?)
    .ok()?;
    let first = at.checked_add(sweep_list_header::LEN)?;
    let next = first.checked_add(count.checked_mul(sweep_list_entry::LEN)?)?;
    if next > bytes.len() {
        return None;
    }
    let mut ids = Vec::new();
    for index in 0..count {
        ids.push(View::u32_le_at(
            bytes,
            first
                .checked_add(index.checked_mul(sweep_list_entry::LEN)?)?
                .checked_add(sweep_list_entry::PROFILE)?,
        )?);
    }
    Some((ids, next))
}

/// The profile lists of a swept protrusion whose function name ends at `end`
/// (§5.3). `None` where the stored block is too short to hold them.
pub(crate) fn sweep_profiles(object: &Object<'_>, end: usize) -> Option<SweepProfiles> {
    let header = end.checked_add(sweep_profile_lists::FIRST_HEADER)?;
    let (traces, next) = sweep_list(object.bytes, header)?;
    let (sections, end) = sweep_list(object.bytes, next)?;
    Some(SweepProfiles {
        traces,
        sections,
        end,
    })
}

/// The function of a swept protrusion, whose profiles are two lists (§5.3).
pub(crate) const SWEEP_FUNCTION: &str = "JMMultiSweepProtrusionFunction";
/// The function of a swept cutout, whose profiles follow the same layout (§5.3).
pub(crate) const SWEEP_CUTOUT_FUNCTION: &str = "JMMultiSweepCutoutFunction";

/// The function of a lofted protrusion.
pub(crate) const LOFT_FUNCTION: &str = "JMLoftedProtrusionFunction";
/// The function of a lofted cutout.
pub(crate) const LOFT_CUTOUT_FUNCTION: &str = "JMLoftedCutoutFunction";
/// The function of a helical protrusion.
pub(crate) const HELIX_FUNCTION: &str = "JMHelixProtrusionFunction";
/// The function of a helical cutout.
pub(crate) const HELIX_CUTOUT_FUNCTION: &str = "JMHelixCutoutFunction";
/// The functions of sheet-metal base tabs, tabs, and insert bends (§15.2).
pub(crate) const BASE_TAB_FUNCTION: &str = "JMBaseTabFunction";
pub(crate) const TAB_FUNCTION: &str = "JMTabFunction";
pub(crate) const INSERT_BEND_FUNCTION: &str = "JMInsertBendFunction";
/// Bytes between the section profile identifiers of a lofted protrusion
/// (§5.3). The first section is at [`PROFILE_AFTER_NAME`].
pub(crate) const LOFT_SECTION_STRIDE: usize = sweep_list_entry::LEN;
/// Bytes from the end of a function name to the guide count of a lofted
/// protrusion with no section: the count is stored
/// `LOFT_GUIDE_COUNT_BASE + LOFT_SECTION_STRIDE * n` bytes after the name for
/// `n` sections (§5.3).
pub(crate) const LOFT_GUIDE_COUNT_BASE: usize = loft_slots::GUIDE_COUNT;
/// Bytes from the guide count to the first guide profile identifier.
const LOFT_GUIDE_FIRST: usize = sweep_list_header::LEN - sweep_list_header::COUNT;

/// A stored frame axis has unit length within this distance.
const EPS_AXIS_UNIT: f64 = 1e-6;
/// The stored axes of a frame have a dot product within this bound.
const EPS_AXIS_ORTHO: f64 = 1e-6;
/// Bytes of one `f64`.
const REAL: usize = 8;
/// A member identifier that names no object (§5.1).
const NO_MEMBER: u32 = 0xFFFF_FFFF;
/// A member identifier that marks construction geometry in the first member
/// table (§5.1).
const CONSTRUCTION_SENTINEL: u32 = 0xFFFF_FFFD;
/// Bytes of one member identifier.
const WORD: usize = 4;
/// Bytes from the last pole of a spline to its knot count (§5.2).
const SPLINE_KNOT_COUNT: usize = 1;

/// The offsets after a function name at which the profile identifiers of
/// `function` are stored, empty for a function that stores no profile.
fn profile_offsets(function: &str) -> &'static [usize] {
    match function {
        "JMRevolvedProtrusionFunction" | "JMRevolvedCutoutFunction" => &[PROFILE_AFTER_NAME],
        HELIX_FUNCTION | HELIX_CUTOUT_FUNCTION => &[helix_options::PROFILE],
        INSERT_BEND_FUNCTION => &[PROFILE_AFTER_NAME_SHORT],
        "JMHoleFunction"
        | "JMFlangeFunction"
        | "JMBaseContourFlangeFunction"
        | "JMFastPatternFunction" => &[PROFILE_AFTER_NAME_SHORT],
        _ => &[],
    }
}

/// The profile identifiers of a sheet-metal base tab or tab, and the offset
/// after the function name of the first scalar slot following the profile(s)
/// (§15.2).
pub(crate) struct TabProfiles {
    pub(crate) profiles: Vec<u32>,
    pub(crate) first_slot: usize,
}

/// Read the profile list or single profile slot of a `JMBaseTabFunction` or
/// `JMTabFunction` whose function name ends at `end`.
pub(crate) fn tab_profiles(
    object: &Object<'_>,
    end: usize,
    legacy: bool,
) -> Result<TabProfiles, String> {
    let header = end
        .checked_add(sweep_profile_lists::FIRST_HEADER)
        .ok_or_else(|| "the tab profile offset overflows".to_owned())?;
    let w0 = View::u32_le_at(object.bytes, header);
    let w1 = header
        .checked_add(4)
        .and_then(|at| View::u32_le_at(object.bytes, at));
    let w2 = header
        .checked_add(8)
        .and_then(|at| View::u32_le_at(object.bytes, at));
    if w0 == Some(sweep_list_header::OPENING_VALUE) && w2 == Some(sweep_list_header::CLOSING_VALUE)
    {
        if w1 == Some(0) {
            return Err("the tab profile list is empty".to_owned());
        }
        if w1.is_some_and(|count| count > 0) {
            let (profiles, next) = sweep_list(object.bytes, header).ok_or_else(|| {
                "the tab profile list does not fit in the feature block".to_owned()
            })?;
            let first_slot = next
                .checked_add(8)
                .and_then(|at| at.checked_sub(end))
                .ok_or_else(|| "the tab slot offset overflows".to_owned())?;
            return Ok(TabProfiles {
                profiles,
                first_slot,
            });
        }
    }
    if w0 == Some(crate::extents::TAG_ONE) && w1 == Some(crate::extents::MARK_REF) {
        let profile = w2.ok_or_else(|| "the tab profile slot does not read".to_owned())?;
        return Ok(TabProfiles {
            profiles: vec![profile],
            first_slot: 96,
        });
    }
    let after = if legacy {
        PROFILE_AFTER_NAME_SHORT
    } else {
        PROFILE_AFTER_NAME
    };
    let profile = end
        .checked_add(after)
        .and_then(|at| View::u32_le_at(object.bytes, at))
        .ok_or_else(|| "the profile slot does not read".to_owned())?;
    let first_slot = if legacy { 96 } else { 100 };
    Ok(TabProfiles {
        profiles: vec![profile],
        first_slot,
    })
}

/// The profile identifiers of a protrusion or cutout, in stored order, up to
/// the first entry that does not name a profile object.
fn profile_run(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Vec<u32> {
    let mut profiles = Vec::new();
    let mut at = end.checked_add(PROFILE_AFTER_NAME);
    while let Some(id) = at.and_then(|at| View::u32_le_at(object.bytes, at)) {
        if !pattern_profile::names_profile(cluster, types, id) {
            break;
        }
        profiles.push(id);
        at = at.and_then(|at| at.checked_add(LOFT_SECTION_STRIDE));
    }
    profiles
}

pub(crate) fn extrusion_profiles(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Vec<u32>, String> {
    let profiles = profile_run(cluster, types, object, end);
    if profiles.is_empty() {
        return Err("the extrusion has no profile object".to_owned());
    }
    if profiles.iter().collect::<BTreeSet<_>>().len() != profiles.len() {
        return Err("the extrusion lists a profile twice".to_owned());
    }
    Ok(profiles)
}

pub(crate) fn sketch_id(profile: u32) -> SketchId {
    SketchId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch"),
        profile,
    )
}

pub(crate) fn sketch_profile_id(id: &SketchId) -> Option<u32> {
    let profile = id.as_str().rsplit_once('#')?.1.parse::<u32>().ok()?;
    (sketch_id(profile) == *id).then_some(profile)
}

/// Native options recording the owning `CLSID_JProfileSet` and its merged
/// member profiles when a sketch groups more than one profile (§5.1).
const PROFILE_SET_OBJECT_KEY: &str = "profile-set-object";
const PROFILE_SET_PROFILES_KEY: &str = "profile-set-profiles";

/// The member profile identifiers recorded on `sketch` when it groups a
/// `CLSID_JProfileSet`, in stored order.
fn profile_set_profiles(sketch: &Sketch) -> Option<Vec<u32>> {
    let key = CodecName::new(
        &cadmpeg_ir::codec_id!("solidedge"),
        PROFILE_SET_PROFILES_KEY,
    )?;
    let NativeOption::List(items) = sketch.native_options.get(&key)? else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            NativeOption::Integer(Dimension::Literal(value)) => u32::try_from(*value).ok(),
            _ => None,
        })
        .collect()
}

/// All profile object identifiers represented by `sketch`.
pub(crate) fn sketch_profile_ids(sketch: &Sketch) -> Vec<u32> {
    profile_set_profiles(sketch)
        .unwrap_or_else(|| sketch_profile_id(&sketch.id).into_iter().collect())
}

/// The stated sketch that holds `profile`, either as its primary profile or
/// inside `solidedge:profile-set-profiles`.
pub(crate) fn sketch_of_profile(ir: &CadIr, profile: u32) -> Option<&Sketch> {
    let direct = sketch_id(profile);
    ir.design.sketches.iter().find(|sketch| {
        sketch.id == direct
            || profile_set_profiles(sketch).is_some_and(|profiles| profiles.contains(&profile))
    })
}

/// The sketch of profile object `profile`, which the feature `owner`, a
/// standalone sketch feature, or a shared profile set holds. The error names
/// `what` as the profile that is not a stated sketch.
pub(crate) fn stated_sketch(
    ir: &CadIr,
    owner: &FeatureId,
    profile: u32,
    what: &str,
) -> Result<SketchId, String> {
    let Some(sketch) = sketch_of_profile(ir, profile) else {
        return Err(format!("the {what} profile is not a stated sketch"));
    };
    let standalone = ir.design.features.iter().any(|feature| {
        feature.id == sketch.owner
            && feature.definition.operation == FeatureOperation::Sketch(sketch.id.clone())
    });
    let in_profile_set =
        profile_set_profiles(sketch).is_some_and(|profiles| profiles.contains(&profile));
    if &sketch.owner == owner || standalone || in_profile_set {
        Ok(sketch.id.clone())
    } else {
        Err(format!("the {what} profile is not a stated sketch"))
    }
}

/// The entity identifiers in `sketch` originating from `profile` and
/// `members`, matching `points_only` for hole selections or non-construction
/// curves otherwise.
fn profile_entity_ids(
    ir: &CadIr,
    sketch: &SketchId,
    profile: u32,
    members: impl Iterator<Item = u32>,
    points_only: bool,
) -> Vec<SketchEntityId> {
    let keys = members
        .flat_map(|member| [false, true].map(|per_profile| entity_id(profile, member, per_profile)))
        .collect::<BTreeSet<_>>();
    let found = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch && keys.contains(&entity.id))
        .filter(|entity| {
            if points_only {
                matches!(
                    entity.definition.solved_curve(),
                    Some(PlanarCurve::Point(_))
                )
            } else {
                entity.construction != Some(true)
            }
        })
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    found
}

/// Selection of `profiles` inside their stated sketches. Emits a whole-sketch
/// pick when `profiles` covers every profile contributing matching entities to
/// that sketch; otherwise emits entity picks for only the requested profiles so
/// a shared profile-set sketch never pulls in unrequested sibling profiles.
pub(crate) fn profiles_selection(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    owner: &FeatureId,
    profiles: &[u32],
    points_only: bool,
    what: &str,
) -> Result<cadmpeg_ir::design::selection::OrderedSelection, String> {
    use cadmpeg_ir::design::selection::PickTarget;

    let mut order = Vec::<SketchId>::new();
    let mut grouped = BTreeMap::<SketchId, Vec<u32>>::new();
    for &profile in profiles {
        let sketch = stated_sketch(ir, owner, profile, what)?;
        let entry = grouped.entry(sketch.clone()).or_insert_with(|| {
            order.push(sketch);
            Vec::new()
        });
        if !entry.contains(&profile) {
            entry.push(profile);
        }
    }
    let mut targets = Vec::new();
    let mut seen_targets = BTreeSet::new();
    for sketch in order {
        let chosen = &grouped[&sketch];
        let Some(record) = ir.design.sketches.iter().find(|row| row.id == sketch) else {
            return Err(format!("the {what} profile is not a stated sketch"));
        };
        let all_profiles = profile_set_profiles(record);
        let covers_all = match all_profiles {
            None => true,
            Some(members) => members.iter().all(|&other| {
                if chosen.contains(&other) {
                    return true;
                }
                let Some(ids) = profile_members(cluster, types, other) else {
                    return true;
                };
                profile_entity_ids(ir, &sketch, other, ids.into_iter(), points_only).is_empty()
            }),
        };
        if covers_all {
            let target = PickTarget::Sketch(sketch);
            if seen_targets.insert(target.clone()) {
                targets.push(target);
            }
        } else {
            for &profile in chosen {
                let ids = profile_members(cluster, types, profile)
                    .ok_or_else(|| format!("the {what} profile member list does not read"))?;
                for entity in profile_entity_ids(ir, &sketch, profile, ids.into_iter(), points_only)
                {
                    let target = PickTarget::SketchEntity(entity);
                    if seen_targets.insert(target.clone()) {
                        targets.push(target);
                    }
                }
            }
        }
    }
    crate::extents::input_selection(
        targets.into_iter(),
        &format!("the {what} selection is invalid"),
    )
}

/// A curve that a stated sketch lists.
struct ListedCurve {
    /// The stated sketch that holds the curve.
    sketch: SketchId,
    /// The profile object that listed the curve.
    profile: u32,
    /// The member identifier of the curve.
    member: u32,
    /// Whether the profile is a pattern profile (§5.4).
    pattern: bool,
    curve: PlanarCurve,
    construction: Option<bool>,
    centerline: Option<bool>,
}

/// The identity of the curve `member` in the sketch of `profile`. A curve of a
/// pattern profile, and a curve that several stated sketches list, is one
/// entity in each sketch, so its key names the profile too (§5.1, §5.4).
fn entity_id(profile: u32, member: u32, per_profile: bool) -> SketchEntityId {
    let namespace = cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity");
    if per_profile {
        SketchEntityId::compose(&namespace, IdentityKey::from(profile).dash(member))
    } else {
        SketchEntityId::compose(&namespace, member)
    }
}

/// The entities of `curves`, and the curve object identifiers that several
/// sketches list, pattern profiles aside.
fn sketch_entities(curves: Vec<ListedCurve>) -> (Vec<SketchEntity<Planar>>, BTreeSet<u32>) {
    let mut seen = BTreeSet::new();
    let shared: BTreeSet<u32> = curves
        .iter()
        .filter(|listed| !listed.pattern && !seen.insert(listed.member))
        .map(|listed| listed.member)
        .collect();
    let entities = curves
        .into_iter()
        .map(|listed| SketchEntity::<Planar> {
            id: entity_id(
                listed.profile,
                listed.member,
                listed.pattern || shared.contains(&listed.member),
            ),
            sketch: listed.sketch,
            definition: EntityDefinition::Free(listed.curve),
            roles: Vec::new(),
            construction: listed.construction,
            centerline: listed.centerline,
            native: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        })
        .collect();
    (entities, shared)
}

/// The curves of `members` that the sketch of `profile` states, in the order
/// of their identities, which is the order of the document.
pub(crate) fn written_members(
    ir: &CadIr,
    profile: u32,
    members: impl Iterator<Item = u32>,
) -> Vec<u32> {
    let Some(sketch) = sketch_of_profile(ir, profile) else {
        return Vec::new();
    };
    let pairs = members.map(|member| (profile, member)).collect::<Vec<_>>();
    written_in_sketch(ir, &sketch.id, &pairs)
}

/// The curve identifiers of `(profile, member)` pairs stated by `sketch`, in
/// the document order of their entity identifiers.
pub(crate) fn written_in_sketch(ir: &CadIr, sketch: &SketchId, pairs: &[(u32, u32)]) -> Vec<u32> {
    let keys = pairs
        .iter()
        .flat_map(|&(profile, member)| {
            [false, true].map(|per_profile| (entity_id(profile, member, per_profile), member))
        })
        .collect::<BTreeMap<_, _>>();
    let written = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter_map(|entity| keys.get_key_value(&entity.id))
        .collect::<BTreeMap<_, _>>();
    written.into_values().copied().collect()
}

/// Three consecutive `f64` at `at`.
fn vector(bytes: &[u8], at: usize) -> Option<Vector3> {
    let [x, y, z] = View::f64s_le_at(bytes, at)?;
    Some(Vector3::new(x, y, z))
}

/// The frame a profile object states.
fn frame(bytes: &[u8]) -> Option<FrameValue> {
    frame_at(bytes, profile::ORIGIN)
}

/// The frame whose origin, normal and x axis start at `at`, in millimetres.
/// `None` where a value is not finite, an axis is not a unit vector, or the
/// axes are not orthogonal.
fn frame_at(bytes: &[u8], at: usize) -> Option<FrameValue> {
    let origin = vector(bytes, at)?;
    let normal = vector(bytes, at.checked_add(profile::NORMAL - profile::ORIGIN)?)?;
    let x_axis = vector(bytes, at.checked_add(profile::X_AXIS - profile::ORIGIN)?)?;
    let unit = |axis: Vector3| (axis.norm() - 1.0).abs() <= EPS_AXIS_UNIT;
    if !unit(normal) || !unit(x_axis) || normal.dot(x_axis).abs() > EPS_AXIS_ORTHO {
        return None;
    }
    FrameValue::from_normal_and_u_axis(
        FinitePoint3::new(Point3::new(
            origin.x * MM_PER_M,
            origin.y * MM_PER_M,
            origin.z * MM_PER_M,
        ))?,
        FiniteVector3::new(normal)?,
        FiniteVector3::new(x_axis)?,
    )
}

/// A profile point in millimetres.
fn point(bytes: &[u8], at: usize) -> Option<FinitePoint2> {
    FinitePoint2::new(Point2 {
        u: View::f64_le_at(bytes, at)? * MM_PER_M,
        v: View::f64_le_at(bytes, at.checked_add(REAL)?)? * MM_PER_M,
    })
}

fn line(bytes: &[u8]) -> Option<PlanarCurve> {
    Some(PlanarCurve::Line {
        start: point(bytes, line_2d::X0)?,
        end: point(bytes, line_2d::X1)?,
    })
}

fn circle(bytes: &[u8]) -> Option<PlanarCurve> {
    Some(PlanarCurve::Circle {
        center: point(bytes, circle_2d::CENTER_X)?,
        radius: PositiveLength::new(View::f64_le_at(bytes, circle_2d::RADIUS)? * MM_PER_M)?,
    })
}

fn hole_position(bytes: &[u8]) -> Option<PlanarCurve> {
    Some(PlanarCurve::Point(point(bytes, hole_2d::X)?))
}

fn point_2d(bytes: &[u8]) -> Option<PlanarCurve> {
    if bytes.len() != point_2d::LEN {
        return None;
    }
    Some(PlanarCurve::Point(point(bytes, point_2d::X)?))
}

/// The two angles of a counterclockwise range, with the start below the end. A
/// range through angle zero keeps its sweep also for a reader that subtracts the
/// start from the end.
fn increasing([start, end]: [Angle; 2]) -> Option<[Angle; 2]> {
    if end.get() >= start.get() {
        return Some([start, end]);
    }
    let turns = ((start.get() - end.get()) / TAU).floor() + 1.0;
    Some([Angle::new(start.get() - turns * TAU)?, end])
}

/// An arc (§5.2). The model arc runs counterclockwise, so a clockwise arc
/// states its two ends in exchanged order.
fn arc(bytes: &[u8]) -> Option<PlanarCurve> {
    let first = Angle::new(View::f64_le_at(bytes, arc_2d::START_ANGLE)?)?;
    let last = Angle::new(View::f64_le_at(bytes, arc_2d::END_ANGLE)?)?;
    let [start, end] = increasing(match arc_direction(bytes)? {
        CLOCKWISE => [last, first],
        _ => [first, last],
    })?;
    Some(PlanarCurve::Arc {
        center: point(bytes, arc_2d::CENTER_X)?,
        radius: PositiveLength::new(View::f64_le_at(bytes, arc_2d::RADIUS)? * MM_PER_M)?,
        start,
        end,
    })
}

/// The direction byte of an arc (§5.2).
fn arc_direction(bytes: &[u8]) -> Option<u8> {
    bytes.get(arc_2d::DIRECTION).copied()
}

/// An elliptical arc (§5.2). The ratio is the second radius over the first.
fn elliptical_arc(bytes: &[u8]) -> Option<PlanarCurve> {
    let axis = point(bytes, elliptical_arc_2d::AXIS_X)?.get();
    let ratio = View::f64_le_at(bytes, elliptical_arc_2d::RATIO)?;
    let along = axis.u.hypot(axis.v);
    let stored = EllipseAxes {
        angle: 0.0,
        radii: [along, along * ratio],
        range: Some([
            View::f64_le_at(bytes, elliptical_arc_2d::START_ANGLE)?,
            View::f64_le_at(bytes, elliptical_arc_2d::END_ANGLE)?,
        ]),
    };
    let axes = stored.major_first();
    let [start, end] = axes.range?;
    let mut range = [Angle::new(start)?, Angle::new(end)?];
    if *bytes.get(elliptical_arc_2d::DIRECTION)? == CLOCKWISE {
        range.reverse();
    }
    Some(PlanarCurve::Ellipse {
        center: point(bytes, elliptical_arc_2d::CENTER_X)?,
        major: stored.major_direction(UnitVector2::new([axis.u / along, axis.v / along])?),
        radii: [
            PositiveLength::new(axes.radii[0])?,
            PositiveLength::new(axes.radii[1])?,
        ],
        range: Some(increasing(range)?),
    })
}

/// The direction byte of the arc or elliptical arc `id`.
fn curve_direction(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<u8> {
    let object = cluster.object(id)?;
    match types.class_name(object.form, object.flags)? {
        ARC_CLASS => arc_direction(object.bytes),
        ELLIPTICAL_ARC_CLASS | ELLIP_ARC_CLASS => {
            object.bytes.get(elliptical_arc_2d::DIRECTION).copied()
        }
        _ => None,
    }
}

/// The trailing role word of a line, circle or arc when stored (§5.2).
fn curve_flags(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<u32> {
    let object = cluster.object(id)?;
    let (expected_len, offset) = match types.class_name(object.form, object.flags)? {
        LINE_CLASS => (line_2d::LEN, line_2d::FLAGS),
        CIRCLE_CLASS => (circle_2d::LEN, circle_2d::FLAGS),
        ARC_CLASS => (arc_2d::LEN, arc_2d::FLAGS),
        _ => return None,
    };
    (object.bytes.len() == expected_len)
        .then(|| View::u32_le_at(object.bytes, offset))
        .flatten()
}

/// Whether an arc stores a direction that is neither clockwise nor
/// counterclockwise.
fn direction_assumed(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> bool {
    curve_direction(cluster, types, id)
        .is_some_and(|direction| !matches!(direction, CLOCKWISE | COUNTERCLOCKWISE))
}

/// A spline: its poles, then its distinct knots with their multiplicities
/// (§5.2).
fn spline(bytes: &[u8]) -> Option<PlanarCurve> {
    let count_at = |at: usize, size: usize, from: usize| {
        let remaining = bytes.len().checked_sub(from)?;
        bounded_len(u64::from(View::u32_le_at(bytes, at)?), size, remaining)
    };
    let pole_count = count_at(
        bsp_curve_2d::POLE_COUNT,
        2 * REAL,
        bsp_curve_2d::FIRST_POLE_X,
    )?;
    let mut poles = Vec::new();
    for index in 0..pole_count {
        poles.push(point(bytes, bsp_curve_2d::FIRST_POLE_X + 2 * REAL * index)?);
    }
    let knot_count_at = bsp_curve_2d::FIRST_POLE_X + 2 * REAL * pole_count + SPLINE_KNOT_COUNT;
    let multiplicities_at = knot_count_at + WORD;
    let knot_count = count_at(knot_count_at, WORD + REAL, multiplicities_at)?;
    let values_at = multiplicities_at + WORD * knot_count;
    let mut knots = Vec::new();
    let mut order = 0;
    let mut max_knots = 0;
    let mut total_knots = 0_usize;
    let mut previous = None;
    for index in 0..knot_count {
        let multiplicity =
            usize::try_from(View::u32_le_at(bytes, multiplicities_at + WORD * index)?).ok()?;
        if multiplicity == 0 || multiplicity > pole_count {
            return None;
        }
        if index == 0 {
            order = multiplicity;
            max_knots = pole_count.checked_add(order)?;
        }
        total_knots = total_knots.checked_add(multiplicity)?;
        if total_knots > max_knots {
            return None;
        }
        let value = View::f64_le_at(bytes, values_at + REAL * index)?;
        if previous.is_some_and(|previous| value <= previous) {
            return None;
        }
        previous = Some(value);
        knots.extend(std::iter::repeat_n(value, multiplicity));
    }
    if total_knots != max_knots {
        return None;
    }
    let degree = u32::try_from(order.checked_sub(1)?).ok()?;
    PcurveNurbs::from_lanes(degree, knots, poles, None, false)
        .ok()
        .map(PlanarCurve::Nurbs)
}

/// What a member of a profile states.
enum Member {
    /// A curve.
    Curve(PlanarCurve),
    /// A keypoint, which states no coordinate.
    Keypoint,
    /// A constraint, a dimension or another item that is not read.
    Other,
    /// A curve member whose values do not read, or a member the cluster does
    /// not hold.
    Unread,
}

fn member(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Member {
    let Some(object) = cluster.object(id) else {
        return Member::Unread;
    };
    let Some(class) = types.class_name(object.form, object.flags) else {
        return Member::Unread;
    };
    let read = match class {
        LINE_CLASS => line(object.bytes),
        CIRCLE_CLASS => circle(object.bytes),
        ARC_CLASS => arc(object.bytes),
        ELLIPTICAL_ARC_CLASS | ELLIP_ARC_CLASS => elliptical_arc(object.bytes),
        POINT_2D_CLASS => point_2d(object.bytes),
        HOLE_2D_CLASS => hole_position(object.bytes),
        SPLINE_CLASS => spline(object.bytes),
        KEYPOINT_CLASS => return Member::Keypoint,
        _ => return Member::Other,
    };
    read.map_or(Member::Unread, Member::Curve)
}

/// A profile read from the cluster.
struct Profile {
    frame: FrameValue,
    /// The curves with the identifier of their member.
    curves: Vec<(u32, PlanarCurve)>,
    /// Members that are keypoints, constraints, dimensions or other items.
    relations: Vec<u32>,
    /// Unmatched entries from the trailing third member list kept as unread.
    extra_unread: Vec<u32>,
    /// Members that name a curve whose values do not read.
    unread: usize,
    /// Entries that name a deleted object.
    deleted: usize,
    /// First-table source curve identifiers paired with different current
    /// curve members.
    source_curves: BTreeSet<u32>,
    /// Members that are curves marked as construction geometry (§5.1, §5.2).
    construction: BTreeSet<u32>,
    /// Members that are curves marked as centerlines (§5.1, §5.2).
    centerline: BTreeSet<u32>,
    /// Lines paired with a sentinel first-table entry without a role word.
    current: BTreeSet<u32>,
    /// Whether the second member table failed to read and table 1 was used.
    first_table_assumed: bool,
    polynomial_assumed: usize,
    elliptical_assumed: usize,
    /// Arcs whose direction byte holds neither known value.
    direction_assumed: usize,
    extended_members: bool,
    plane_reference: Option<u32>,
    /// For a pattern profile, the profiles that list a member of it.
    pattern_sources: Option<Vec<u32>>,
    /// Whether the profile header states a non-empty standalone sketch (§5.1).
    standalone_stated: bool,
}

fn profile_list<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    object: &Object<'a>,
) -> Result<(Object<'a>, bool, Option<u32>), String> {
    let find = |id| {
        cluster
            .object(id)
            .filter(|list| types.class_name(list.form, list.flags) == Some(PROFILE_2D_CLASS))
    };
    let current = View::u32_le_at(object.bytes, profile::PROFILE_2D)
        .ok_or_else(|| "the profile object is too short".to_owned())?;
    if let Some(list) = find(current) {
        return Ok((list, false, None));
    }
    if types.class_name(object.form, object.flags) == Some(PROFILE_CLASS) {
        const LEGACY_PROFILE_2D: [u8; 18] = [
            b'P', 0, b'r', 0, b'o', 0, b'f', 0, b'i', 0, b'l', 0, b'e', 0, b'2', 0, b'd', 0,
        ];
        let has_plane_markers = View::u32_le_at(object.bytes, profile_extended::PLANE_MARKER_A)
            == Some(profile_extended::PLANE_MARKER_A_VALUE)
            && View::u32_le_at(object.bytes, profile_extended::PLANE_MARKER_B)
                == Some(profile_extended::PLANE_MARKER_B_VALUE);
        let is_legacy_named = View::u32_le_at(object.bytes, profile_extended::LEGACY_NAME_BYTES)
            == Some(profile_extended::LEGACY_NAME_BYTES_VALUE)
            && object.bytes.get(
                profile_extended::LEGACY_NAME
                    ..profile_extended::LEGACY_NAME + LEGACY_PROFILE_2D.len(),
            ) == Some(&LEGACY_PROFILE_2D[..]);
        if has_plane_markers || is_legacy_named {
            if let Some(list) =
                View::u32_le_at(object.bytes, profile_extended::PROFILE_2D).and_then(find)
            {
                let plane_reference = has_plane_markers
                    .then(|| View::u32_le_at(object.bytes, profile_extended::PLANE))
                    .flatten();
                return Ok((list, true, plane_reference));
            }
        }
    }
    Err("its member list is not a profile-2d object".to_owned())
}

/// Read profile `id`. The error is the reason it does not read.
fn read_profile(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
    pattern_source_index: &mut Option<BTreeMap<u32, Vec<u32>>>,
) -> Result<Profile, String> {
    let object = cluster
        .object(id)
        .ok_or_else(|| "the cluster holds no such object".to_owned())?;
    let inline = pattern_profile::members(types, &object);
    let (frame, tables, extended_members, plane_reference, pattern_sources) = if let Some(ids) =
        inline
    {
        let frame = pattern_profile::frame(&object, ids.len())?;
        let index = pattern_source_index
            .get_or_insert_with(|| pattern_profile::build_source_index(cluster, types));
        let sources = pattern_profile::source_profiles(index, &ids);
        let tables = current_members::MemberTables {
            members: ids,
            first: Vec::new(),
            extra_relations: Vec::new(),
            fallback: false,
        };
        (frame, tables, false, None, Some(sources))
    } else {
        match types.class_name(object.form, object.flags) {
            Some(PROFILE_CLASS) => {}
            Some(class) => return Err(format!("the object is of class {class}, not a profile")),
            None => return Err("the object has no class".to_owned()),
        }
        let frame = frame(object.bytes).ok_or_else(|| "its frame does not read".to_owned())?;
        let (list, extended, plane_reference) = profile_list(cluster, types, &object)?;
        let first = member_ids(&list).ok_or_else(|| "its member list does not read".to_owned())?;
        let tables = current_members::read_tables(&list, first);
        (frame, tables, extended, plane_reference, None)
    };
    let standalone_stated = pattern_sources.is_none()
        && object.bytes.get(profile::KIND).copied() == Some(profile::KIND_VALUE)
        && object.bytes.get(profile::KIND_MARKER).copied() == Some(profile::KIND_MARKER_VALUE)
        && View::u16_le_at(object.bytes, profile::CURVE_COUNT).is_some_and(|count| count > 0);
    let mut profile = Profile {
        frame,
        curves: Vec::new(),
        relations: Vec::new(),
        extra_unread: Vec::new(),
        unread: 0,
        deleted: 0,
        source_curves: BTreeSet::new(),
        construction: BTreeSet::new(),
        centerline: BTreeSet::new(),
        current: BTreeSet::new(),
        first_table_assumed: tables.fallback,
        polynomial_assumed: 0,
        elliptical_assumed: 0,
        direction_assumed: 0,
        extended_members,
        plane_reference,
        pattern_sources,
        standalone_stated,
    };
    let mut seen = BTreeSet::new();
    let mut sentinel_lines = Vec::new();
    for (index, member_id) in tables.members.into_iter().enumerate() {
        let first_entry = tables.first.get(index).copied();
        if member_id == NO_MEMBER || (tables.fallback && current_members::is_sentinel(member_id)) {
            continue;
        }
        if !seen.insert(member_id) {
            profile.unread += 1;
            continue;
        }
        if cluster.is_freed(member_id) {
            profile.deleted += 1;
            continue;
        }
        match member(cluster, types, member_id) {
            Member::Curve(curve) => {
                if matches!(&curve, PlanarCurve::Nurbs(_)) {
                    profile.polynomial_assumed += 1;
                }
                if matches!(&curve, PlanarCurve::Ellipse { .. }) {
                    profile.elliptical_assumed += 1;
                }
                if direction_assumed(cluster, types, member_id) {
                    profile.direction_assumed += 1;
                }
                if let Some(source) = first_entry.filter(|&source| {
                    source != member_id
                        && !matches!(
                            source,
                            NO_MEMBER
                                | CONSTRUCTION_SENTINEL
                                | current_members::REFERENCE_LINE_MEMBER
                        )
                }) {
                    profile.source_curves.insert(source);
                }
                match curve_flags(cluster, types, member_id) {
                    Some(CURVE_FLAG_CONSTRUCTION) => {
                        profile.construction.insert(member_id);
                        if matches!(curve, PlanarCurve::Line { .. })
                            && first_entry == Some(NO_MEMBER)
                        {
                            profile.centerline.insert(member_id);
                        }
                    }
                    Some(CURVE_FLAG_CENTERLINE) => {
                        profile.construction.insert(member_id);
                        profile.centerline.insert(member_id);
                    }
                    _ if first_entry == Some(CONSTRUCTION_SENTINEL) => {
                        profile.construction.insert(member_id);
                    }
                    _ if matches!(curve, PlanarCurve::Line { .. })
                        && matches!(
                            first_entry,
                            Some(current_members::REFERENCE_LINE_MEMBER | NO_MEMBER)
                        ) =>
                    {
                        if first_entry == Some(NO_MEMBER) {
                            profile.centerline.insert(member_id);
                        }
                        sentinel_lines.push((member_id, curve.clone()));
                    }
                    _ => {}
                }
                profile.curves.push((member_id, curve));
            }
            Member::Keypoint | Member::Other => profile.relations.push(member_id),
            Member::Unread => profile.unread += 1,
        }
    }
    if !sentinel_lines.is_empty() {
        let pending: BTreeSet<u32> = sentinel_lines.iter().map(|(id, _)| *id).collect();
        let boundary: Vec<(u32, PlanarCurve)> = profile
            .curves
            .iter()
            .filter(|(id, _)| !profile.construction.contains(id) && !pending.contains(id))
            .cloned()
            .collect();
        for (member_id, curve) in sentinel_lines {
            profile.current.insert(member_id);
            if !current_members::joins_free_ends(&boundary, &curve) {
                profile.construction.insert(member_id);
            }
        }
    }
    for member_id in tables.extra_relations {
        if member_id == NO_MEMBER || member_id == CONSTRUCTION_SENTINEL || !seen.insert(member_id) {
            continue;
        }
        if cluster.is_freed(member_id) {
            profile.deleted += 1;
            continue;
        }
        match member(cluster, types, member_id) {
            Member::Keypoint | Member::Other => profile.relations.push(member_id),
            Member::Curve(_) | Member::Unread => profile.extra_unread.push(member_id),
        }
    }
    Ok(profile)
}

fn clockwise_member(cluster: &Cluster<'_>, types: &TypeTable, key: u32) -> bool {
    curve_direction(cluster, types, key) == Some(CLOCKWISE)
}

pub(crate) struct ProfileSideCurves {
    pub(crate) curves: Vec<(u32, PlanarCurve)>,
    pub(crate) unread: bool,
    pub(crate) clockwise: BTreeSet<u32>,
}

pub(crate) fn profile_side_curves(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
) -> Result<ProfileSideCurves, String> {
    let mut pattern_source_index = None;
    let mut profile = read_profile(cluster, types, id, &mut pattern_source_index)?;
    profile
        .curves
        .retain(|(key, _)| !profile.construction.contains(key));
    let mut clockwise = BTreeSet::new();
    for (key, curve) in &mut profile.curves {
        if !matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
            || !clockwise_member(cluster, types, *key)
        {
            continue;
        }
        clockwise.insert(*key);
        match curve {
            PlanarCurve::Arc { start, end, .. } => std::mem::swap(start, end),
            PlanarCurve::Ellipse {
                range: Some(range), ..
            } => range.reverse(),
            _ => {}
        }
    }
    Ok(ProfileSideCurves {
        curves: profile.curves,
        unread: profile.unread > 0,
        clockwise,
    })
}

/// Whether profile `id` reads with no unread members, holds at least one
/// non-point boundary curve, and has known endpoints on every boundary curve.
pub(crate) fn profile_is_closed_complete(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
) -> bool {
    let mut pattern_source_index = None;
    let Ok(profile) = read_profile(cluster, types, id, &mut pattern_source_index) else {
        return false;
    };
    if profile.unread > 0 {
        return false;
    }
    let mut has_curve = false;
    for (key, curve) in &profile.curves {
        if profile.construction.contains(key) {
            continue;
        }
        if !matches!(curve, PlanarCurve::Point(_)) {
            has_curve = true;
        }
        if current_members::curve_ends(curve).is_err() {
            return false;
        }
    }
    has_curve
}

/// Read one counted list of `u32` identifiers whose count starts at `count_at`,
/// returning the identifiers and the offset immediately after the list.
pub(super) fn read_u32_list(bytes: &[u8], count_at: usize) -> Option<(Vec<u32>, usize)> {
    let raw_count = View::u32_le_at(bytes, count_at)?;
    let first = count_at.checked_add(WORD)?;
    let remaining = bytes.len().checked_sub(first)?;
    let count = bounded_len(u64::from(raw_count), WORD, remaining)?;
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        let at = first.checked_add(index.checked_mul(WORD)?)?;
        ids.push(View::u32_le_at(bytes, at)?);
    }
    let end = first.checked_add(count.checked_mul(WORD)?)?;
    Some((ids, end))
}

/// The member identifiers of a profile-2d object.
fn member_ids(list: &Object<'_>) -> Option<Vec<u32>> {
    read_u32_list(list.bytes, profile_2d::MEMBER_COUNT).map(|(ids, _)| ids)
}

/// The object of profile `id`, which is a profile or a pattern profile.
fn profile_object<'a>(cluster: &Cluster<'a>, types: &TypeTable, id: u32) -> Option<Object<'a>> {
    let object = cluster.object(id)?;
    matches!(
        types.class_name(object.form, object.flags),
        Some(PROFILE_CLASS | PATTERN_PROFILE_CLASS)
    )
    .then_some(object)
}

/// The member identifiers of profile `id`, in stored order. `None` where the
/// profile or its member list does not read.
pub(crate) fn profile_members(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
) -> Option<Vec<u32>> {
    let object = profile_object(cluster, types, id)?;
    if let Some(ids) = pattern_profile::members(types, &object) {
        return Some(ids);
    }
    let (list, _, _) = profile_list(cluster, types, &object).ok()?;
    let first = member_ids(&list)?;
    let mut tables = current_members::read_tables(&list, first);
    if tables.fallback {
        tables
            .members
            .retain(|&member| !current_members::is_sentinel(member));
    }
    tables.members.extend(tables.extra_relations);
    Some(tables.members)
}

/// The frame of profile `id`, which is a profile or a pattern profile.
pub(crate) fn profile_frame(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
) -> Option<FrameValue> {
    let object = profile_object(cluster, types, id)?;
    if let Some(ids) = pattern_profile::members(types, &object) {
        return pattern_profile::frame(&object, ids.len()).ok();
    }
    frame(object.bytes)
}

/// The section profile identifiers of a lofted feature whose function name
/// ends at `end`, in loft order (§5.3). The list holds the first slot, then
/// each following slot while it names a profile object. An error stands for
/// a stored block that is too short to hold the first slot.
pub(crate) fn loft_section_words(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Vec<Result<u32, ()>> {
    let word_at = |index: usize| {
        index
            .checked_mul(LOFT_SECTION_STRIDE)
            .and_then(|step| step.checked_add(PROFILE_AFTER_NAME))
            .and_then(|after| end.checked_add(after))
            .and_then(|at| View::u32_le_at(object.bytes, at))
    };
    let is_section = |id: u32| {
        pattern_profile::names_profile(cluster, types, id)
            || cluster
                .object(id)
                .is_some_and(|obj| types.class_name(obj.form, obj.flags) == Some(PROXY_CLASS))
    };
    let Some(first) = word_at(0) else {
        return vec![Err(())];
    };
    let mut words = vec![Ok(first)];
    if is_section(first) {
        let mut index = 1;
        while let Some(id) = word_at(index).filter(|id| is_section(*id)) {
            words.push(Ok(id));
            index += 1;
        }
    }
    words
}

/// The profile identifiers a feature object stores, in offset order. An
/// error stands for a stored block that is too short to hold one. Empty where
/// the object's function stores no profile.
fn profile_words(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
) -> Vec<Result<u32, ()>> {
    let Some((function, end)) = function_span(object) else {
        return Vec::new();
    };
    if matches!(
        function.as_str(),
        "JMProtrusionFunction" | "JMCutoutFunction" | crate::features::SHEET_CUTOUT_FUNCTION
    ) {
        let run = profile_run(cluster, types, object, end);
        if !run.is_empty() {
            return run.into_iter().map(Ok).collect();
        }
        let header = end.checked_add(sweep_profile_lists::FIRST_HEADER);
        if header.and_then(|at| View::u32_le_at(object.bytes, at))
            == Some(sweep_list_header::OPENING_VALUE)
            && header
                .and_then(|at| at.checked_add(4))
                .and_then(|at| View::u32_le_at(object.bytes, at))
                == Some(0)
        {
            return vec![Err(())];
        }
        return vec![end
            .checked_add(PROFILE_AFTER_NAME)
            .and_then(|at| View::u32_le_at(object.bytes, at))
            .ok_or(())];
    }
    if matches!(function.as_str(), SWEEP_FUNCTION | SWEEP_CUTOUT_FUNCTION) {
        return match sweep_profiles(object, end) {
            // A trace can be a curve of the model in place of a profile.
            Some(lists) => lists
                .traces
                .into_iter()
                .filter(|&id| {
                    cluster.object(id).is_none_or(|trace| {
                        types.class_name(trace.form, trace.flags) != Some(PROXY_CLASS)
                    })
                })
                .chain(lists.sections)
                .map(Ok)
                .collect(),
            None => vec![Err(())],
        };
    }
    if matches!(function.as_str(), LOFT_FUNCTION | LOFT_CUTOUT_FUNCTION) {
        let raw_sections = loft_section_words(cluster, types, object, end);
        let section_count = raw_sections.iter().filter(|word| word.is_ok()).count();
        let mut words: Vec<Result<u32, ()>> = raw_sections
            .into_iter()
            .filter(|word| match word {
                Ok(id) => cluster
                    .object(*id)
                    .is_none_or(|obj| types.class_name(obj.form, obj.flags) != Some(PROXY_CLASS)),
                Err(()) => true,
            })
            .collect();
        if section_count >= 2 {
            words
                .extend(loft_guides::loft_guides(cluster, types, object, end, section_count).words);
        }
        return words;
    }
    if matches!(function.as_str(), BASE_TAB_FUNCTION | TAB_FUNCTION) {
        return match tab_profiles(object, end, types.has_legacy_feature_storage()) {
            Ok(tab) => tab.profiles.into_iter().map(Ok).collect(),
            Err(_) => vec![Err(())],
        };
    }
    profile_offsets(&function)
        .iter()
        .map(|after| {
            end.checked_add(*after)
                .and_then(|at| View::u32_le_at(object.bytes, at))
                .ok_or(())
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Claim {
    feature_object: u32,
    direct: bool,
    order: usize,
}

struct ProfileGroup {
    set_id: Option<u32>,
    members: Vec<u32>,
    claims: BTreeMap<u32, Claim>,
}

struct PendingSketch {
    sketch: SketchId,
    primary_profile: u32,
    pattern: bool,
    curve_members: Vec<(u32, u32)>,
    cw_arcs: BTreeSet<u32>,
    members: Vec<(u32, u32)>,
    extra_unread: Vec<u32>,
}

struct SharedSketchOwner {
    before_owner: FeatureId,
    set_fid: FeatureId,
    sketch: SketchId,
    unstated: bool,
}

struct EmitState<'a> {
    feature_indices: &'a BTreeMap<FeatureId, usize>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    sketches: Vec<Sketch>,
    curves: Vec<ListedCurve>,
    source_curves: BTreeSet<u32>,
    contexts: Vec<PendingSketch>,
    shared_owners: Vec<SharedSketchOwner>,
}

/// Emit one stated sketch for the profiles in `group_profiles` (either one
/// merged `CLSID_JProfileSet` sketch or one standalone profile).
fn emit_sketch_group(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    state: &mut EmitState<'_>,
    set_id: Option<u32>,
    group_profiles: Vec<(u32, Profile)>,
    claims: &BTreeMap<u32, Claim>,
) -> Result<(), CodecError> {
    let primary_idx = group_profiles
        .iter()
        .position(|(pid, _)| claims.get(pid).is_some_and(|claim| claim.direct))
        .or_else(|| {
            group_profiles
                .iter()
                .enumerate()
                .filter_map(|(idx, (pid, _))| claims.get(pid).map(|claim| (claim.order, idx)))
                .min_by_key(|&(order, _)| order)
                .map(|(_, idx)| idx)
        })
        .unwrap_or(0);
    let (primary_profile, primary_data) = &group_profiles[primary_idx];
    let primary_profile = *primary_profile;
    let claim_owner_object = claims
        .get(&primary_profile)
        .map(|claim| claim.feature_object)
        .or_else(|| {
            claims
                .values()
                .min_by_key(|claim| claim.order)
                .map(|claim| claim.feature_object)
        })
        .unwrap_or(primary_profile);
    let has_direct = group_profiles
        .iter()
        .any(|(pid, _)| claims.get(pid).is_some_and(|claim| claim.direct));
    let distinct_claimers: BTreeSet<u32> = group_profiles
        .iter()
        .filter_map(|(pid, _)| claims.get(pid).map(|claim| claim.feature_object))
        .collect();
    let has_unclaimed_nonempty = group_profiles.iter().any(|(pid, prof)| {
        !claims.contains_key(pid)
            && prof
                .curves
                .iter()
                .any(|(curve_id, _)| !prof.construction.contains(curve_id))
    });
    let needs_shared_owner = group_profiles.len() >= 2
        && !has_direct
        && (distinct_claimers.len() > 1 || has_unclaimed_nonempty);
    let shared_set_id = set_id.filter(|&id| {
        if !needs_shared_owner {
            return false;
        }
        if state.feature_indices.contains_key(&feature_id(id)) {
            state
                .losses
                .push(SolidEdgeLossCode::SketchUnread.note(format!(
                    "profile set object {id:#x} shares an identifier with an existing feature; \
                     sketch ownership falls back to feature object {claim_owner_object:#x}"
                )));
            return false;
        }
        true
    });
    let owner_object = shared_set_id.unwrap_or(claim_owner_object);
    let gid = sketch_id(primary_profile);
    let shared_unstated =
        shared_set_id.is_some() && group_profiles.iter().any(|(_, prof)| prof.unread > 0);
    if let Some(id) = shared_set_id {
        ctx.charge_entities(1, "project Solid Edge shared profile-set sketch feature")?;
        state.shared_owners.push(SharedSketchOwner {
            before_owner: feature_id(claim_owner_object),
            set_fid: feature_id(id),
            sketch: gid.clone(),
            unstated: shared_unstated,
        });
    }
    let frame = primary_data.frame.clone();
    let is_pattern = primary_data.pattern_sources.is_some();

    let mut native_options = BTreeMap::new();
    let codec = cadmpeg_ir::codec_id!("solidedge");
    if group_profiles.len() >= 2 {
        if let Some(set_id) = set_id {
            if let Some(key) = CodecName::new(&codec, PROFILE_SET_OBJECT_KEY) {
                native_options.insert(
                    key,
                    NativeOption::Integer(Dimension::Literal(i64::from(set_id))),
                );
            }
        }
        if let Some(key) = CodecName::new(&codec, PROFILE_SET_PROFILES_KEY) {
            native_options.insert(
                key,
                NativeOption::List(
                    group_profiles
                        .iter()
                        .map(|(pid, _)| NativeOption::Integer(Dimension::Literal(i64::from(*pid))))
                        .collect(),
                ),
            );
        }
    }

    let mut cw_arcs = BTreeSet::new();
    let mut curve_members = Vec::new();
    let mut relations = Vec::new();
    let mut extra_unread = Vec::new();
    let mut seen_curves = BTreeSet::new();
    let mut seen_relations = BTreeSet::new();
    let mut seen_extra = BTreeSet::new();

    for (index, (profile_id, profile)) in group_profiles.into_iter().enumerate() {
        let claim = claims.get(&profile_id);
        let feature_obj = claim.map_or(owner_object, |c| c.feature_object);
        let direct = claim.is_some_and(|c| c.direct);
        if profile.extended_members {
            let parent = profile
                .plane_reference
                .map_or_else(|| "absent".to_owned(), |id| format!("{id:#x}"));
            state.losses.push(SolidEdgeLossCode::FeatureLegacyOperandsAssumed.note(format!(
                "feature object {feature_obj:#x}: profile object {profile_id:#x} uses extended profile fields; source plane reference {parent} is retained as native metadata; placement uses the stored frame without a plane dependency"
            )));
        }
        if let Some(sources) = &profile.pattern_sources {
            state.losses.push(SolidEdgeLossCode::SketchPatternProfileAssumed.note(format!(
                "feature object {feature_obj:#x}: pattern profile object {profile_id:#x} is read as its \
                 inline curves on its own stored frame"
            )));
            let shared = sources
                .iter()
                .map(|id| format!("{id:#x}"))
                .collect::<Vec<_>>()
                .join(", ");
            if !shared.is_empty() {
                state
                    .losses
                    .push(
                        SolidEdgeLossCode::SketchPatternLinkNotTransferred.note(format!(
                        "feature object {feature_obj:#x}: the curves of pattern profile object \
                         {profile_id:#x} are the curves of profile object {shared}; the sketch \
                         states a copy, and an edit of that profile does not change it"
                    )),
                    );
            }
        }
        if direct {
            if !profile.standalone_stated {
                state
                    .losses
                    .push(SolidEdgeLossCode::SketchStandaloneAssumed.note(
                        "a navigator profile whose header does not state a non-empty standalone \
                     sketch (kind 0, marker 1, non-zero curve count) is read as a standalone \
                     sketch on its stored frame",
                    ));
            }
            if let Some(feature) = state
                .feature_indices
                .get(&feature_id(feature_obj))
                .and_then(|&i| state.ir.design.features.get_mut(i))
            {
                feature.definition.operation = FeatureOperation::Sketch(gid.clone());
            }
        }
        if profile.unread > 0 {
            if let Some(feature) = state
                .feature_indices
                .get(&feature_id(feature_obj))
                .and_then(|&i| state.ir.design.features.get_mut(i))
            {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
            state
                .losses
                .push(SolidEdgeLossCode::SketchUnread.note(format!(
                    "profile object {profile_id:#x} has {} curve member(s) that do not read; they \
                 are not stated",
                    profile.unread
                )));
        }
        if profile.polynomial_assumed > 0 {
            state
                .losses
                .push(SolidEdgeLossCode::SketchPolynomialAssumed.note(format!(
                    "profile object {profile_id:#x} has {} spline member(s) read as polynomial; \
                 no weight field is known",
                    profile.polynomial_assumed
                )));
        }
        if profile.elliptical_assumed > 0 {
            state.losses.push(SolidEdgeLossCode::SketchEllipticalArcAssumed.note(format!(
                "profile object {profile_id:#x} has {} elliptical arc member(s); their start angles \
                 are read with the rule of their end angles",
                profile.elliptical_assumed
            )));
        }
        if profile.deleted > 0 {
            state
                .losses
                .push(SolidEdgeLossCode::SketchDeletedMemberAssumed.note(format!(
                "profile object {profile_id:#x} has {} member entries whose objects are in the \
                 free list of the space map; they are read as deleted members",
                profile.deleted
            )));
        }
        if profile.first_table_assumed {
            state
                .losses
                .push(SolidEdgeLossCode::SketchCurrentMemberAssumed.note(format!(
                    "profile object {profile_id:#x} has no readable second member table; its \
                     first member table is assumed to be the current member list"
                )));
        }
        if !profile.current.is_empty() {
            state
                .losses
                .push(SolidEdgeLossCode::SketchCurrentMemberAssumed.note(format!(
                    "profile object {profile_id:#x} has {} line member(s) paired with a sentinel \
                 first-table entry and no construction flag; construction or boundary role \
                 is inferred from endpoint connectivity",
                    profile.current.len()
                )));
        }
        if profile.direction_assumed > 0 {
            state
                .losses
                .push(SolidEdgeLossCode::SketchArcDirectionAssumed.note(format!(
                    "profile object {profile_id:#x} has {} arcs with an unknown direction value; \
                 they are read counterclockwise",
                    profile.direction_assumed
                )));
        }
        let suffix = if index == 0 {
            String::new()
        } else {
            format!("-{}", index + 1)
        };
        if let Some(plane) = profile.plane_reference {
            if let Some(key) = CodecName::new(&codec, &format!("profile-plane-object{suffix}")) {
                native_options.insert(
                    key,
                    NativeOption::Integer(Dimension::Literal(i64::from(plane))),
                );
            }
        }
        if let Some([source]) = profile.pattern_sources.as_deref() {
            if let Some(key) =
                CodecName::new(&codec, &format!("pattern-source-profile-object{suffix}"))
            {
                native_options.insert(
                    key,
                    NativeOption::Integer(Dimension::Literal(i64::from(*source))),
                );
            }
        }
        for (member_id, curve) in profile.curves {
            if !seen_curves.insert(member_id) {
                continue;
            }
            ctx.charge_entities(1, "project Solid Edge sketch entity")?;
            if matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
                && clockwise_member(cluster, types, member_id)
            {
                cw_arcs.insert(member_id);
            }
            curve_members.push((profile_id, member_id));
            state.curves.push(ListedCurve {
                sketch: gid.clone(),
                profile: profile_id,
                member: member_id,
                pattern: profile.pattern_sources.is_some(),
                curve,
                construction: profile.construction.contains(&member_id).then_some(true),
                centerline: profile.centerline.contains(&member_id).then_some(true),
            });
        }
        if profile.pattern_sources.is_none() {
            state.source_curves.extend(profile.source_curves);
        }
        for member_id in profile.relations {
            if seen_relations.insert(member_id) {
                relations.push((profile_id, member_id));
            }
        }
        for member_id in profile.extra_unread {
            if seen_extra.insert(member_id) {
                extra_unread.push(member_id);
            }
        }
    }

    ctx.charge_entities(1, "project Solid Edge sketch")?;
    state.sketches.push(Sketch {
        loops: Vec::new(),
        id: gid.clone(),
        owner: feature_id(owner_object),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction::<kinds::Frame> {
            resolved: Some(frame),
            ..Construction::default()
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options,
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    state.contexts.push(PendingSketch {
        sketch: gid,
        primary_profile,
        pattern: is_pattern,
        curve_members,
        cw_arcs,
        members: relations,
        extra_unread,
    });
    Ok(())
}

/// Insert a `Sketch` owner feature for each merged profile set that no single
/// feature claims in full, immediately before the first feature that uses it.
fn insert_shared_sketch_features(ir: &mut CadIr, shared_owners: Vec<SharedSketchOwner>) {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    use cadmpeg_ir::design::refs::Member;

    for owner in shared_owners {
        let SharedSketchOwner {
            before_owner,
            set_fid,
            sketch: gid,
            unstated,
        } = owner;
        if ir
            .design
            .features
            .iter()
            .any(|feature| feature.id == set_fid)
        {
            continue;
        }
        let feature = Feature {
            id: set_fid.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::Sketch(gid),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: unstated.then_some(cadmpeg_ir::topology::Unstated::Members),
            native_ref: None,
        };
        if let Some(at) = ir
            .design
            .features
            .iter()
            .position(|existing| existing.id == before_owner)
        {
            ir.design.features.insert(at, feature);
        } else {
            ir.design.features.push(feature);
        }
        for container in &mut ir.design.containers {
            if let Container::Ordered {
                members,
                folders,
                rollback,
                ..
            } = container
            {
                if let Some(at) = members
                    .iter()
                    .position(|member| matches!(member, Member::Feature(id) if id == &before_owner))
                {
                    if matches!(
                        rollback,
                        Some(cadmpeg_ir::design::container::Rollback::Before(
                            Member::Feature(id)
                        )) if id == &before_owner
                    ) {
                        *rollback = Some(cadmpeg_ir::design::container::Rollback::Before(
                            Member::Feature(set_fid.clone()),
                        ));
                    }
                    for folder in folders {
                        folder.insert_member(at);
                    }
                    members.insert(at, Member::Feature(set_fid));
                    break;
                }
            }
        }
    }
}

/// State the profile of each listed feature as a design sketch, grouping
/// `CLSID_JProfile` members of the same `CLSID_JProfileSet` into one sketch
/// when their stored frames agree (§5.1). A profile that does not read adds
/// `sketch.unread`; unread constraints and dimensions add
/// `sketch.relations-unread` notes keyed by class and reason.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let feature_indices = crate::features::feature_indices(&ir.design.features);
    let profile_sets = profile_sets::index(cluster, types);
    let mut claimed = BTreeSet::new();
    let mut groups = Vec::<ProfileGroup>::new();
    let mut group_of_set = BTreeMap::<u32, usize>::new();
    let mut claim_order = 0_usize;
    let mut state = EmitState {
        feature_indices: &feature_indices,
        ir,
        losses,
        sketches: Vec::new(),
        curves: Vec::new(),
        source_curves: BTreeSet::new(),
        contexts: Vec::new(),
        shared_owners: Vec::new(),
    };
    for &(set_id, reason) in &profile_sets.skipped {
        state.losses.push(
            SolidEdgeLossCode::SketchUnread
                .note(format!("profile set object {set_id:#x}: {reason}")),
        );
    }
    let standalone =
        |entry: &&Listed| matches!(&entry.kind, Kind::Other(class) if class == PROFILE_CLASS);
    let loose: BTreeSet<u32> = listed
        .iter()
        .filter(standalone)
        .map(|entry| entry.object)
        .collect();
    for entry in listed
        .iter()
        .filter(standalone)
        .chain(listed.iter().filter(|entry| !standalone(entry)))
    {
        let direct = matches!(&entry.kind, Kind::Other(class) if class == PROFILE_CLASS);
        let surface = matches!(
            &entry.kind,
            Kind::Construction(Some(name)) if name == EXTRUDE_FUNCTION
        );
        if !direct && !surface && !matches!(&entry.kind, Kind::Function(Some(_))) {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if !direct && !surface && types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let words = if direct {
            vec![Ok(entry.object)]
        } else if surface {
            vec![construction_function(object.bytes)
                .and_then(|(_, end)| end.checked_add(construction_extrude_slots::PROFILE))
                .and_then(|at| View::u32_le_at(object.bytes, at))
                .ok_or(())]
        } else {
            profile_words(cluster, types, &object)
        };
        for stored in words {
            let Ok(profile_id) = stored else {
                state
                    .losses
                    .push(SolidEdgeLossCode::SketchUnread.note(format!(
                        "feature object {:#x} stores no profile identifier; no sketch is stated",
                        entry.object
                    )));
                continue;
            };
            if !direct && loose.contains(&profile_id) {
                continue;
            }
            if !claimed.insert(profile_id) {
                state.losses.push(SolidEdgeLossCode::SketchUnread.note(format!(
                    "profile object {profile_id:#x} is named by more than one feature; the sketch is \
                     stated once"
                )));
                continue;
            }
            let claim = Claim {
                feature_object: entry.object,
                direct,
                order: claim_order,
            };
            claim_order += 1;
            if let Some(set) = profile_sets.get(profile_id) {
                if let Some(&index) = group_of_set.get(&set.id) {
                    groups[index].claims.insert(profile_id, claim);
                } else {
                    let index = groups.len();
                    group_of_set.insert(set.id, index);
                    groups.push(ProfileGroup {
                        set_id: Some(set.id),
                        members: set.profiles.clone(),
                        claims: BTreeMap::from([(profile_id, claim)]),
                    });
                }
            } else {
                groups.push(ProfileGroup {
                    set_id: None,
                    members: vec![profile_id],
                    claims: BTreeMap::from([(profile_id, claim)]),
                });
            }
        }
    }
    let mut pattern_source_index = None;
    for group in groups {
        let mut readable = Vec::new();
        for &profile_id in &group.members {
            let claim = group.claims.get(&profile_id);
            match read_profile(cluster, types, profile_id, &mut pattern_source_index) {
                Ok(profile) => readable.push((profile_id, profile)),
                Err(reason) => {
                    if claim.is_some_and(|c| c.direct) {
                        if let Some(feature) = state
                            .feature_indices
                            .get(&feature_id(claim.map_or(profile_id, |c| c.feature_object)))
                            .and_then(|&i| state.ir.design.features.get_mut(i))
                        {
                            feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                        }
                    }
                    let owner = claim
                        .map(|c| c.feature_object)
                        .or(group.set_id)
                        .unwrap_or(profile_id);
                    state.losses.push(SolidEdgeLossCode::SketchUnread.note(format!(
                        "profile object {profile_id:#x} of feature object {owner:#x} does not read: \
                         {reason}; no sketch is stated"
                    )));
                }
            }
        }
        if readable.is_empty() {
            continue;
        }
        let frames: Vec<_> = readable.iter().map(|(_, profile)| &profile.frame).collect();
        let merge = readable.len() >= 2 && profile_sets::all_frames_equal(&frames);
        if merge {
            emit_sketch_group(
                ctx,
                cluster,
                types,
                &mut state,
                group.set_id,
                readable,
                &group.claims,
            )?;
        } else {
            if readable.len() >= 2 {
                let set_label = group
                    .set_id
                    .map_or_else(|| "unknown".to_owned(), |id| format!("{id:#x}"));
                state
                    .losses
                    .push(SolidEdgeLossCode::SketchUnread.note(format!(
                        "profile set object {set_label} has {} readable profiles with differing \
                         frames; each profile stays a separate sketch",
                        readable.len()
                    )));
            }
            for item in readable {
                let mut single_claims = BTreeMap::new();
                if let Some(&claim) = group.claims.get(&item.0) {
                    single_claims.insert(item.0, claim);
                } else if let Some(first) = group.claims.values().min_by_key(|c| c.order) {
                    single_claims.insert(
                        item.0,
                        Claim {
                            feature_object: first.feature_object,
                            direct: false,
                            order: first.order,
                        },
                    );
                }
                emit_sketch_group(
                    ctx,
                    cluster,
                    types,
                    &mut state,
                    None,
                    vec![item],
                    &single_claims,
                )?;
            }
        }
    }
    let EmitState {
        mut sketches,
        curves,
        source_curves,
        contexts,
        shared_owners,
        ..
    } = state;
    insert_shared_sketch_features(ir, shared_owners);
    sketches.sort_by(|a, b| a.id.cmp(&b.id));
    let stated_members: BTreeSet<u32> = contexts
        .iter()
        .filter(|pending| !pending.pattern)
        .flat_map(|pending| pending.curve_members.iter().map(|&(_, member)| member))
        .collect();
    let (mut entities, shared_members) = sketch_entities(curves);
    let mut linked_sources = shared_members.clone();
    linked_sources.extend(
        source_curves
            .into_iter()
            .filter(|id| stated_members.contains(id)),
    );
    if !linked_sources.is_empty() {
        losses.push(
            SolidEdgeLossCode::SketchSharedCurveLinkNotTransferred.note(format!(
                "{} source curve object(s) are referenced by another profile member list \
                 (shared directly or paired in the first member table with a copied, split or \
                 patterned curve in the second table); each sketch states its own curve, and the \
                 link is not transferred",
                linked_sources.len()
            )),
        );
    }
    let entity_lookup: BTreeMap<SketchEntityId, PlanarCurve> = entities
        .iter()
        .filter_map(|entity| Some((entity.id.clone(), entity.definition.solved_curve()?.clone())))
        .collect();
    let relation_contexts: Vec<relations::SketchContext> = contexts
        .into_iter()
        .map(|pending| {
            let curves = pending
                .curve_members
                .into_iter()
                .filter_map(|(source_profile, member_id)| {
                    let id = entity_id(
                        source_profile,
                        member_id,
                        pending.pattern || shared_members.contains(&member_id),
                    );
                    let curve = entity_lookup.get(&id)?.clone();
                    Some((member_id, (id, curve)))
                })
                .collect();
            relations::SketchContext {
                profile: pending.primary_profile,
                sketch: pending.sketch,
                curves,
                cw_arcs: pending.cw_arcs,
                members: pending.members,
                extra_unread: pending.extra_unread,
            }
        })
        .collect();
    let projected = relations::project(ctx, cluster, types, &relation_contexts)?;
    for ((class, reason), count) in projected.unread {
        losses.push(SolidEdgeLossCode::SketchRelationsUnread.note(format!(
            "{count} profile member(s) of class {class} are not read: {reason}"
        )));
    }
    for ((class, reason), count) in projected.disagrees {
        losses.push(SolidEdgeLossCode::SketchRelationDisagrees.note(format!(
            "{count} profile member(s) of class {class} disagree with the saved sketch geometry: \
             {reason}"
        )));
    }
    entities.extend(projected.entities);
    entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketches.extend(sketches);
    ir.design.sketch_entities.extend(entities);
    ir.design.sketch_constraints.extend(projected.constraints);
    Ok(())
}

/// Name the sketches of each feature that no reader typed. A design sketch
/// is owned by a feature that holds or names it, so a feature that stays
/// `Unresolved` or `Native` states its sketches as whole-sketch selections in
/// the native options `profile`, `profile_2`, and so on. An `Unresolved`
/// feature keeps its family; a `Native` feature states its function as the
/// native kind. A standalone sketch that the feature's profile slot names
/// counts as its sketch. A feature that already names its sketch is left.
pub(crate) fn name_untyped_profiles(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
) {
    let feature_indices = crate::features::feature_indices(&ir.design.features);
    let mut sketches_by_owner = BTreeMap::<FeatureId, Vec<SketchId>>::new();
    for sketch in &ir.design.sketches {
        let entry = sketches_by_owner.entry(sketch.owner.clone()).or_default();
        if !entry.contains(&sketch.id) {
            entry.push(sketch.id.clone());
        }
    }
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        let id = feature_id(entry.object);
        let mut word_profiles = Vec::new();
        for profile in cluster
            .object(entry.object)
            .filter(|object| types.class_name(object.form, object.flags) == Some(PART_CLASS))
            .map(|object| profile_words(cluster, types, &object))
            .unwrap_or_default()
            .into_iter()
            .flatten()
        {
            if stated_sketch(ir, &id, profile, "feature").is_ok() {
                word_profiles.push(profile);
            }
        }
        let mut selection = if word_profiles.is_empty() {
            None
        } else {
            profiles_selection(ir, cluster, types, &id, &word_profiles, false, "feature").ok()
        };
        if selection.is_none() {
            if let Some(sketches) = sketches_by_owner.get(&id) {
                selection = crate::extents::input_selection(
                    sketches
                        .iter()
                        .cloned()
                        .map(cadmpeg_ir::design::selection::PickTarget::Sketch),
                    "the feature profile selection is invalid",
                )
                .ok();
            }
        }
        let Some(selection) = selection else {
            continue;
        };
        let Some(feature) = feature_indices
            .get(&id)
            .and_then(|&i| ir.design.features.get_mut(i))
        else {
            continue;
        };
        let mut profiles = NativeOptions::new();
        if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "profile") {
            profiles.insert(key, NativeOption::OrderedSelection(selection));
        }
        match &mut feature.definition.operation {
            FeatureOperation::Unresolved { native_options, .. } if !has_profile(native_options) => {
                native_options.extend(profiles);
            }
            FeatureOperation::Native {
                kind,
                native_options,
                ..
            } if !has_profile(native_options) => {
                let Some(function) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), function)
                else {
                    continue;
                };
                *kind = function;
                native_options.extend(profiles);
            }
            _ => {}
        }
    }
}

fn has_profile(options: &NativeOptions) -> bool {
    options.keys().any(|key| key.as_str().ends_with(":profile"))
}

#[cfg(test)]
mod tests;
