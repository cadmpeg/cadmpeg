// SPDX-License-Identifier: Apache-2.0
//! Circular, mirror and path patterns in the v11 design layer (§6.5).

use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::{
    AxisValue, ConstructionInput, PlaneValue, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::ComponentInstance;
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, InstanceOrientation, MirrorLayout, PatternLayout, PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, PathRef, SymmetricMeasure};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks, PrincipalEntity, Witness};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::body::{input, Source, MM_PER_CM};
use super::pattern::state_compute_option;
use super::read;
use crate::history_records::same_axis_line_within;
use crate::loss::F3dLossCode;
use crate::records::feature::mirror::DesignMirrorConstruction;
use crate::records::feature::patterns::{
    DesignCircularPatternAxis, DesignCircularPatternConstruction, DesignComponentPatternRun,
    DesignPathPatternSettings, DesignPlane, AXIS_ALONG_LINEAR_EDGE, AXIS_ALONG_SKETCH_LINE,
    AXIS_ENTITY, AXIS_OF_CIRCULAR_EDGE, AXIS_OF_CIRCULAR_SKETCH_CURVE, AXIS_OF_FACE,
};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::identity::Located;
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

const SEEDS: &str = "the seeds";
const MIRROR_PLANE: &str = "the mirror plane";
const NO_MIRROR_PLANE: &str =
    "the mirror states no plane, because its plane selection resolves to none";
const STITCH_TOLERANCE: &str = "the stitch tolerance";
const COMBINE: &str = "whether each mirrored body merges with its seed";
/// Largest deviation in radians of an angle that closes a full turn.
const EPS_FULL_TURN: f64 = 1e-9;

pub(super) fn pattern(
    seeds: PatternSeeds,
    layout: PatternLayout,
    instances: Vec<InstanceOverride>,
    native_options: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(instances),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The seeds of a rectangular pattern, a circular pattern or a mirror: the one group of a body role,
/// else the one face seed group.
pub(super) fn seeds(source: &mut Source<'_>) -> PatternSeeds {
    let groups = source.read.groups(source.scope);
    let sole = |roles: &[DesignOperandRole]| {
        let mut groups = groups
            .iter()
            .copied()
            .filter(|group| roles.contains(&group.role()) && !group.members().is_empty());
        (groups.next(), groups.next().is_some())
    };
    let group = match sole(&[DesignOperandRole::BODIES_A, DesignOperandRole::BODIES_B]) {
        (group, true) => group.filter(|_| false),
        (None, false) => match sole(&[DesignOperandRole::ROLE_0X10]) {
            (Some(group), false)
                if crate::design::is_pattern_face_seed_group(&source.scope.kind(), group) =>
            {
                Some(group)
            }
            _ => None,
        },
        (group, false) => group,
    };
    group_seeds(group, source)
}

/// Role 0x8 selects bodies, and role 0x10 selects faces where every member is
/// the operand of a bounded face. Role 0x4 selects the features whose listed
/// scopes its members name, else faces.
fn group_seeds(
    group: Option<&DesignConstructionOperandGroup>,
    source: &mut Source<'_>,
) -> PatternSeeds {
    let Some(group) = group else {
        source.unstated(SEEDS);
        return PatternSeeds::Features {
            features: source.unread(SEEDS),
            method: None,
        };
    };
    let scope = source.scope;
    let members = group.members().iter().map(|member| member.value);
    if group.role() == DesignOperandRole::BODIES_B {
        let face_seeds = !group.members().is_empty()
            && group.members().iter().all(|member| {
                source
                    .read
                    .face(scope, member.value)
                    .is_some_and(|operand| {
                        matches!(
                            operand.recipe_kind,
                            ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace
                        )
                    })
            });
        if face_seeds {
            return PatternSeeds::Faces(source.members(Some(group), SEEDS));
        }
        return PatternSeeds::Bodies {
            bodies: source.members(Some(group), SEEDS),
            join: None,
        };
    }
    let named = members
        .clone()
        .filter_map(|member| {
            let identity = source.read.entity(scope, member)?.compact_identity()?;
            let seed = source.read.scope(scope, u32::try_from(identity).ok()?)?;
            (seed.record_index != scope.record_index && seed.history_state_id().is_some())
                .then_some(seed)
        })
        .collect::<Vec<_>>();
    let features = named
        .iter()
        .filter_map(|seed| source.read.feature(seed))
        .collect::<Vec<_>>();
    let faces = if group.role() == DesignOperandRole::BODIES_A {
        features.is_empty()
    } else {
        members.clone().all(|member| {
            source
                .read
                .face(scope, member)
                .is_some_and(|operand| operand.recipe_kind == ConstructionRecipeKind::BoundedFace)
        })
    };
    if faces {
        if group.role() == DesignOperandRole::BODIES_A && !named.is_empty() {
            source.assume(
                F3dLossCode::FeaturePatternFeatureSeedSubstituted,
                "the members of the seed group are read as faces, and the scopes that they name are no features of the design",
            );
        }
        return PatternSeeds::Faces(source.members(Some(group), SEEDS));
    }
    let features = if group.role() == DesignOperandRole::BODIES_A && features.len() == members.len()
    {
        source.selection(features, SEEDS)
    } else {
        source.unstated("the kind of the seeds");
        source.members(Some(group), SEEDS)
    };
    PatternSeeds::Features {
        features,
        method: None,
    }
}

/// A rectangular pattern whose construction is not read.
pub(super) fn unread(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let layout = PatternLayout::Native(cadmpeg_core::nonblank_literal!("f3d:rectangular"));
    if source.scope.component_pattern.is_some() {
        source.unstated("the runs");
        let options = NativeOptions::new();
        return Some(super::place::pattern(layout, Vec::new(), options, source));
    }
    let seeds = read_seeds(source)?;
    source.unstated("the runs");
    Some(pattern(seeds, layout, Vec::new(), NativeOptions::new()))
}

/// The seeds of a pattern whose construction is not read, where it stores any.
fn read_seeds(source: &mut Source<'_>) -> Option<PatternSeeds> {
    source
        .read
        .groups(source.scope)
        .iter()
        .any(|group| !group.members().is_empty())
        .then(|| seeds(source))
}

pub(super) fn circular(
    stored: Option<&DesignCircularPatternConstruction>,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    if let Some(run) = source.scope.component_pattern.as_ref() {
        return Some(circular_components(stored, run, source));
    }
    let mut instances = Vec::new();
    let (seeds, layout) = match stored {
        Some(stored) => (seeds(source), circle(stored, &[], &mut instances, source)),
        None => (read_seeds(source)?, unread_circle(source)),
    };
    Some(pattern(
        seeds,
        PatternLayout::Circular(layout),
        instances,
        NativeOptions::new(),
    ))
}

fn unread_circle(source: &mut Source<'_>) -> CircularLayout {
    let axis = source.unread("the axis");
    source.unstated("the angular run");
    CircularLayout {
        axis: Construction::new(vec![input(axis, None)], None),
        angular: PatternRun::new(
            Spacing::Span {
                count: None,
                span: None,
            },
            None,
        ),
        radial: None,
        orientation: None,
    }
}

/// A circular pattern of the component occurrences of `run`.
fn circular_components(
    stored: Option<&DesignCircularPatternConstruction>,
    run: &DesignComponentPatternRun,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut skipped = Vec::new();
    let instances =
        super::place::instances(|position| keyed_step(stored?, run.key(position)?), source);
    let layout = match stored {
        Some(stored) => circle(stored, &instances, &mut skipped, source),
        None => unread_circle(source),
    };
    let held = |key: &u32| run.instances.iter().any(|instance| instance.key == *key);
    let suppressed = stored.and_then(|stored| stored.suppressed.as_ref());
    if suppressed.is_some_and(|keys| keys.value.iter().any(held)) {
        source.unstated("a suppressed instance");
    }
    let symmetric = stored
        .and_then(|stored| stored.symmetric.as_ref())
        .is_some_and(|symmetric| symmetric.value);
    // The layout charges the same assumption for a skipped instance.
    if symmetric && skipped.is_empty() && !instances.is_empty() {
        source.assume(
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "the keys of the instances are assumed to alternate between the two sides of the seed (DR-925)",
        );
    }
    super::place::pattern(
        PatternLayout::Circular(layout),
        instances,
        NativeOptions::new(),
        source,
    )
}

pub(super) fn mirror(
    stored: Option<&DesignMirrorConstruction>,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let scope = source.scope;
    let feature = stored
        .and_then(|stored| stored.seed_feature_scope_record_index.as_ref())
        .and_then(|reference| source.read.scope(scope, reference.value))
        .and_then(|seed| source.read.feature(seed));
    let mut seeds = match (feature, stored) {
        (Some(feature), _) => PatternSeeds::Features {
            features: source.selection(vec![feature], SEEDS),
            method: None,
        },
        (None, Some(stored)) => {
            if stored.seed_feature_scope_record_index.is_some() {
                source.assume(
                    F3dLossCode::FeaturePatternFeatureSeedSubstituted,
                    "the seeds are those of the seed group, because the scope that the mirror names as its seed is no feature of the design",
                );
            }
            seeds(source)
        }
        (None, None) => read_seeds(source)?,
    };
    if let PatternSeeds::Bodies { join, .. } = &mut seeds {
        *join = stored
            .and_then(|stored| stored.combine)
            .map(|combine| combine.value);
        if join.is_none() {
            source.unstated(COMBINE);
        }
    }
    let layout = match stored {
        Some(stored) => reflection(stored, source),
        None => {
            let plane = source.group(DesignOperandRole::ROLE_0X5);
            let plane = source.members(plane, MIRROR_PLANE);
            source.assume(F3dLossCode::FeatureMirrorPlaneUnresolved, NO_MIRROR_PLANE);
            source.unstated(STITCH_TOLERANCE);
            MirrorLayout {
                plane: Construction::new(vec![ConstructionInput::coincident(plane)], None),
                stitch_tolerance: None,
            }
        }
    };
    Some(pattern(
        seeds,
        PatternLayout::Mirror(layout),
        Vec::new(),
        NativeOptions::new(),
    ))
}

/// Whether the axis separator byte decides placements: on a partial turn, or
/// when the payload suppresses an instance (DR-327).
fn separator_decides(stored: &DesignCircularPatternConstruction, full: bool) -> bool {
    stored.axis_separator_flag_offset.is_some()
        && (!full
            || stored
                .suppressed
                .as_ref()
                .is_some_and(|keys| !keys.value.is_empty()))
}

/// The axis about which the sense of travel is open (DR-338). A 220-byte or
/// 221-byte record settles it for every entity that supplies an axis.
fn open_sense(stored: &DesignCircularPatternConstruction) -> Option<&'static str> {
    use crate::layout::circular_pattern_axis_record as extended;
    use crate::layout::rectangular_pattern_spacing_direction_record as spacing;
    let DesignCircularPatternAxis::Inline { record_length, .. } = &stored.axis else {
        return Some("the axis of a historical entity");
    };
    let settled = record_length
        .and_then(|length| usize::try_from(length).ok())
        .is_some_and(|length| matches!(length, extended::LEN | spacing::LEN));
    (!settled).then_some("the axis of this record form")
}

/// Whether the reversed sense of travel places other instances. It places the
/// same ones where no instance is suppressed, the instances close a full turn or
/// lie evenly on both sides of the seed, and it moves none of `occurrences`,
/// which the pattern tells apart.
fn sense_decides(
    stored: &DesignCircularPatternConstruction,
    angle: f64,
    full: bool,
    occurrences: &[ComponentInstance],
) -> bool {
    if occurrences
        .iter()
        .any(|instance| moves_with_sense(stored, angle, full, &instance.index))
    {
        return true;
    }
    if stored
        .suppressed
        .as_ref()
        .is_some_and(|keys| !keys.value.is_empty())
    {
        return true;
    }
    let count = f64::from(stored.count.get());
    // One further step after the last instance leads back to the seed.
    let closed =
        (angle * count - std::f64::consts::TAU * (count - 1.0)).abs() <= EPS_FULL_TURN * count;
    let balanced = stored
        .symmetric
        .as_ref()
        .is_some_and(|symmetric| symmetric.value)
        && !stored.count.get().is_multiple_of(2);
    let seed_alone = stored.count.get() == 1;
    !(full || closed || balanced || seed_alone)
}

/// Whether the reversed sense of travel moves the instance at `index`. The seed
/// and an instance half a turn from it keep their places.
fn moves_with_sense(
    stored: &DesignCircularPatternConstruction,
    angle: f64,
    full: bool,
    index: &InstanceIndex,
) -> bool {
    let count = f64::from(stored.count.get());
    let gaps = if full || stored.count.get() == 1 {
        count
    } else {
        count - 1.0
    };
    let step = angle / gaps;
    index.0.iter().any(|steps| {
        // The angle between the places of the instance in the two senses.
        let between = 2.0 * step * f64::from(*steps);
        let turns = (between / std::f64::consts::TAU).round();
        (between - std::f64::consts::TAU * turns).abs() > EPS_FULL_TURN * count
    })
}

/// Whether a symmetric pattern has a negative total angle.
fn sides_exchanged(stored: &DesignCircularPatternConstruction) -> bool {
    stored.angle.get() < 0.0
        && stored
            .symmetric
            .as_ref()
            .is_some_and(|symmetric| symmetric.value)
}

/// Whether the read payload settles equal spacing: a one-sided run or a
/// symmetric partial turn of a positive angle whose placements do not depend on
/// the axis separator byte. An angle above a full turn is neither.
fn equal_spacing_stated(
    stored: &DesignCircularPatternConstruction,
    angle: f64,
    full: bool,
) -> bool {
    (full || angle < std::f64::consts::TAU)
        && !separator_decides(stored, full)
        && !sides_exchanged(stored)
        && stored.suppressed.is_some()
        && stored
            .symmetric
            .as_ref()
            .is_some_and(|symmetric| !(symmetric.value && full))
}

/// The coordinate of the instance with the stored `key` along the direction of
/// travel. An even key of a symmetric partial turn lies against that direction,
/// and an odd one along it. The keys of a symmetric full turn are not read
/// (DR-925).
fn travelled(stored: &DesignCircularPatternConstruction, full: bool, key: u32) -> Option<i32> {
    let symmetric = stored.symmetric.as_ref()?.value;
    if stored.axis_separator_flag_offset.is_some() || (symmetric && full) {
        return None;
    }
    let steps = i32::try_from(key.checked_sub(1)?).ok()?;
    Some(if !symmetric {
        steps
    } else if steps % 2 == 0 {
        steps / 2
    } else {
        -(steps / 2) - 1
    })
}

/// The input that gives a pattern the axis `line` of its axis record: the
/// entity that the selection operand names, or else the operand itself. An
/// origin axis, a face or an edge whose own axis is another line is not
/// selected. A work axis or a sketch curve is selected by its identity alone.
/// `decides` states whether the sense of the axis decides a placement.
fn axis_input(
    stored: &DesignCircularPatternConstruction,
    line: Option<&AxisValue>,
    relation: Option<Relation>,
    decides: bool,
    source: &mut Source<'_>,
) -> ConstructionInput {
    let record = stored.selection_record_index;
    let named = stored
        .axis_entity
        .as_ref()
        .and_then(|entity| source.read.axis_entity(source.scope, entity));
    let (pick, own, by_identity) = match named {
        Some((target, own)) => {
            let origin_axis = principal_axis(&target);
            let by_identity = origin_axis.is_none();
            (
                read::named(target, record),
                own.or(origin_axis),
                by_identity,
            )
        }
        None => {
            let pick = source.read.pick(source.scope, record);
            let own = source
                .read
                .edge_operand(source.scope, record)
                .and_then(|operand| operand.resolved_axis)
                .map(|axis| AxisValue {
                    origin: axis.origin,
                    direction: axis.direction,
                })
                .or_else(|| face_axis(pick.witness.as_ref()?.surface.as_ref()?));
            (pick, own, false)
        }
    };
    let linear = source.read.tolerances.linear.get();
    let along = |axis: &AxisValue| (axis.origin.get(), axis.direction);
    let lines = own
        .as_ref()
        .zip(line)
        .map(|(own, line)| (along(own), along(line)));
    let agrees = lines.map(|(own, line)| same_axis_line_within(own, line, linear));
    let reversed = lines
        .filter(|_| agrees == Some(true) && relation.is_some())
        .map(|(own, line)| own.1.as_raw().dot(*line.1.as_raw()) < 0.0);
    let picks = if agrees == Some(false) && !by_identity {
        Vec::new()
    } else {
        vec![pick]
    };
    let resolved = picks
        .iter()
        .any(|pick| !matches!(pick.target, PickTarget::Native { .. }));
    if agrees == Some(false) && by_identity {
        source.assume(
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "the axis of the selected entity is another line than the stored one, which is assumed to give the placements (DR-338)",
        );
    } else if decides && resolved && relation.is_some() && reversed.is_none() {
        source.assume(
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "the axis of the selected entity is assumed to point along the stored direction (DR-338)",
        );
    }
    ConstructionInput {
        reversed,
        ..input(
            source.selection(picks, "the selection of the axis"),
            relation.map(|relation| (Subject::Whole, relation)),
        )
    }
}

/// The line of an origin axis.
fn principal_axis(target: &PickTarget) -> Option<AxisValue> {
    let PickTarget::Principal { entity, .. } = target else {
        return None;
    };
    let direction = match entity {
        PrincipalEntity::XAxis => UnitVector3::X_AXIS,
        PrincipalEntity::YAxis => UnitVector3::Y_AXIS,
        PrincipalEntity::ZAxis => UnitVector3::Z_AXIS,
        _ => return None,
    };
    Some(AxisValue {
        origin: FinitePoint3::ZERO,
        direction,
    })
}

/// The axis of a face of revolution.
fn face_axis(surface: &InlineSurface) -> Option<AxisValue> {
    let (origin, direction) = match surface {
        InlineSurface::Cylinder(surface) => (surface.origin(), *surface.frame().axis()),
        InlineSurface::Cone(surface) => (surface.origin(), *surface.frame().axis()),
        InlineSurface::Torus(surface) => (surface.center(), *surface.frame().axis()),
        _ => return None,
    };
    Some(AxisValue { origin, direction })
}

/// Whether the angle closes a full turn.
fn full_turn(stored: &DesignCircularPatternConstruction) -> bool {
    (stored.angle.abs().get() - std::f64::consts::TAU).abs() <= EPS_FULL_TURN
}

/// Whether the axis of the layout points against the direction of travel. A
/// symmetric partial turn of an even count has one more instance against its
/// direction of travel, and a run with `SymmetricMeasure::Total` has it along
/// its axis.
fn against_travel(stored: &DesignCircularPatternConstruction) -> bool {
    stored
        .symmetric
        .as_ref()
        .is_some_and(|symmetric| symmetric.value)
        && !full_turn(stored)
        && stored.count.get().is_multiple_of(2)
}

/// The instance of the layout that the stored `key` names.
fn keyed_step(stored: &DesignCircularPatternConstruction, key: u32) -> Option<InstanceIndex> {
    let step = travelled(stored, full_turn(stored), key)?;
    Some(InstanceIndex(vec![if against_travel(stored) {
        -step
    } else {
        step
    }]))
}

/// The layout of `stored`, which places the component instances `occurrences`.
/// The suppressed instances go to `instances`.
fn circle(
    stored: &DesignCircularPatternConstruction,
    occurrences: &[ComponentInstance],
    instances: &mut Vec<InstanceOverride>,
    source: &mut Source<'_>,
) -> CircularLayout {
    let angle = stored.angle.abs().get();
    let full = full_turn(stored);
    let separator = separator_decides(stored, full);
    if !equal_spacing_stated(stored, angle, full) {
        let travel = if separator {
            " and its separator byte is assumed not to reverse the direction of travel"
        } else {
            ""
        };
        let sides = if sides_exchanged(stored) {
            " and the negative total angle is assumed to exchange the two sides of the seed"
        } else {
            ""
        };
        source.assume(
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            format_args!(
                "the instances are assumed to have equal spacing{travel}{sides} (DR-1030)"
            ),
        );
    }
    let decides = sense_decides(stored, angle, full, occurrences);
    if let Some(axis) = open_sense(stored).filter(|_| decides) {
        source.assume(
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            format_args!(
                "a positive total angle is assumed to turn counterclockwise about the direction of {axis} (DR-338)"
            ),
        );
    }
    let symmetric = stored.symmetric.as_ref().map(|value| value.value);
    let reversed = against_travel(stored) != (stored.angle.get() < 0.0);
    let sides = match symmetric {
        Some(true) => Some(RunSides::Symmetric {
            count: Some(SymmetricMeasure::Total),
            extent: Some(SymmetricMeasure::Total),
        }),
        Some(false) => Some(RunSides::One),
        None => {
            if !full {
                source.unstated("the sides of the angular run");
            }
            None
        }
    };
    if let Some(suppressed) = &stored.suppressed {
        for key in &suppressed.value {
            match keyed_step(stored, *key) {
                Some(index) => instances.push(InstanceOverride {
                    index,
                    change: InstanceChange::Skipped,
                }),
                None => source.unstated("a suppressed instance"),
            }
        }
        if symmetric == Some(true) && !instances.is_empty() {
            source.assume(
                F3dLossCode::FeatureCircularPatternControlsAssumed,
                "the keys of the suppressed instances are assumed to alternate between the two sides of the seed (DR-925)",
            );
        }
    }
    let sense = |direction: UnitVector3| {
        if reversed {
            direction.negated()
        } else {
            direction
        }
    };
    let (selected, resolved) = match &stored.axis {
        DesignCircularPatternAxis::Inline {
            origin,
            direction,
            entity_kind,
            ..
        } => {
            let [x, y, z] = origin.map(|value| value.get() * MM_PER_CM);
            let line = FinitePoint3::new(Point3::new(x, y, z)).map(|origin| AxisValue {
                origin,
                direction: *direction,
            });
            let relation = match *entity_kind {
                Some(AXIS_OF_FACE | AXIS_OF_CIRCULAR_EDGE | AXIS_OF_CIRCULAR_SKETCH_CURVE) => {
                    Some(Relation::AxisOf)
                }
                Some(AXIS_ENTITY | AXIS_ALONG_LINEAR_EDGE | AXIS_ALONG_SKETCH_LINE) => {
                    Some(Relation::Coincident)
                }
                _ => None,
            };
            (
                axis_input(stored, line.as_ref(), relation, decides, source),
                line.map(|line| AxisValue {
                    direction: sense(line.direction),
                    ..line
                }),
            )
        }
        DesignCircularPatternAxis::HistoricalEdge {
            persistent_identity,
            resolved,
            ..
        } => {
            let edge = match i64::try_from(*persistent_identity) {
                Ok(identity) => read::record(identity),
                Err(_) => source.unread("the axis"),
            };
            (
                input(edge, Some((Subject::Whole, Relation::Coincident))),
                resolved.map(|axis| AxisValue {
                    origin: axis.origin,
                    direction: sense(axis.direction),
                }),
            )
        }
    };
    let mut axis = Construction::new(vec![selected], resolved);
    if reversed {
        axis.after = vec![PostStep::Flip(Dimension::Literal(true))];
    }
    let span = Some(source.owned(
        Angle::from(stored.angle.abs()),
        angle,
        Quantity::ANGLE,
        stored.angle_record_index,
    ));
    CircularLayout {
        axis,
        angular: PatternRun::new(
            Spacing::Span {
                count: Some(
                    source
                        .owner(stored.count_record_index, &ValueKind::Integer)
                        .filter(|parameter| {
                            parameter.value
                                == Some(ParameterValue::Integer(i64::from(stored.count.get())))
                        })
                        .map_or(Dimension::Literal(stored.count.get()), |parameter| {
                            Dimension::Parameter(parameter.id.clone())
                        }),
                ),
                span,
            },
            sides,
        ),
        radial: None,
        orientation: None,
    }
}

fn reflection(stored: &DesignMirrorConstruction, source: &mut Source<'_>) -> MirrorLayout {
    let plane = stored
        .plane_scope_record_index
        .as_ref()
        .map(|reference| reference.value)
        .or(stored
            .construction_plane_scope
            .map(|selected| selected.scope_record_index))
        .or_else(|| {
            stored
                .assumed_plane_scope
                .as_ref()
                .filter(|_| stored.plane.is_none())
                .map(|selected| selected.scope_record_index)
        })
        .and_then(|record| source.read.scope(source.scope, record))
        .filter(|plane| plane.kind() == DesignFeatureKind::WorkPlane);
    let elsewhere = plane_group_elsewhere(stored, source);
    let placement = elsewhere.and_then(plane_placement);
    let (pick, resolved) = match plane {
        Some(plane) => {
            let resolved = super::datum::work_plane(plane, &source.read.tolerances)
                .and_then(|plane| placed(plane, placement));
            if resolved.is_some()
                && stored.plane_scope_record_index.is_none()
                && stored.construction_plane_scope.is_none()
                && stored.assumed_plane_scope.is_some()
            {
                source.assume(
                    F3dLossCode::FeatureMirrorPlaneWorkPlaneAssumed,
                    format_args!("the mirror plane is read from work plane scope {}, the record after the identity of its selection", plane.record_index),
                );
            }
            if resolved.is_some() && elsewhere.is_some() && placement.is_none() {
                source.assume(
                    F3dLossCode::FeatureMirrorWorkPlaneFrameAssumed,
                    "the plane group of the mirror names the component that holds the work plane, and its placement is not read; the plane is read in the frame of the mirror's own component",
                );
            }
            let mut pick = source.read.datum(plane);
            if let (Some(pick), Some(_)) = (&mut pick, elsewhere) {
                pick.context = source.read.datum_context(plane, source.component);
            }
            (pick, resolved)
        }
        None => {
            let record = stored
                .plane_selection_record_index
                .unwrap_or(stored.plane_group_record_index);
            let mut pick = source.read.pick(source.scope, record);
            let mut resolved = stored.plane.and_then(solved_plane);
            if resolved.is_some() && source.read.is_foreign_origin_plane(source.scope, record) {
                resolved = resolved.and_then(|plane| placed(plane, placement));
                if placement.is_none() {
                    source.assume(
                        F3dLossCode::FeatureMirrorOriginPlaneFrameAssumed,
                        "the mirror's origin plane is not found as an origin of the mirror's own component; its plane is read in the frame of that component",
                    );
                }
            }
            let named = source
                .read
                .origin_plane_elsewhere(source.scope, record, source.component);
            if let Some(named) = named {
                pick = named;
            } else if let Some(plane) = &resolved {
                pick.witness = Some(Witness {
                    point: Some(plane.origin),
                    direction: Some(plane.normal),
                    ..Witness::default()
                });
            }
            (Some(pick), resolved)
        }
    };
    let resolved =
        resolved.or_else(|| stored_plane_frame(stored, elsewhere.is_some(), placement, source));
    if resolved.is_none() {
        source.assume(F3dLossCode::FeatureMirrorPlaneUnresolved, NO_MIRROR_PLANE);
    }
    let selection = source.selection(pick.into_iter().collect(), MIRROR_PLANE);
    let stitch_tolerance = stored.stitch_tolerance.and_then(|tolerance| {
        let millimetres = tolerance.value.get() * MM_PER_CM;
        Length::new(millimetres).map(|literal| {
            source.owned(
                literal,
                millimetres,
                Quantity::LENGTH,
                tolerance.owner_record_index,
            )
        })
    });
    if stitch_tolerance.is_none() {
        source.unstated(STITCH_TOLERANCE);
    }
    MirrorLayout {
        plane: Construction::new(vec![ConstructionInput::coincident(selection)], resolved),
        stitch_tolerance,
    }
}

/// The frame that the plane selection of the mirror stores, in the component of
/// the mirror. `placement` is that of the component that holds the plane, which
/// the plane group names where `elsewhere`.
fn stored_plane_frame(
    stored: &DesignMirrorConstruction,
    elsewhere: bool,
    placement: Option<Transform>,
    source: &mut Source<'_>,
) -> Option<PlaneValue> {
    let frame = stored.plane_frame?;
    let origin = frame.origin.get();
    let frame = PlaneValue {
        origin: FinitePoint3::new(Point3::new(
            origin.x * MM_PER_CM,
            origin.y * MM_PER_CM,
            origin.z * MM_PER_CM,
        ))?,
        normal: frame.normal()?,
        x_axis: frame.u_axis,
    };
    let plane = placed(frame, placement)?;
    source.assume(
        F3dLossCode::FeatureMirrorPlaneStoredFrameAssumed,
        "the plane selection of the mirror binds no plane that is read; the plane is the frame that the selection stores, which is assumed to be that of the plane at the mirror",
    );
    if elsewhere && placement.is_none() {
        source.assume(
            F3dLossCode::FeatureMirrorWorkPlaneFrameAssumed,
            "the plane group of the mirror names the component that holds the plane, and its placement is not read; the plane is read in the frame of the mirror's own component",
        );
    }
    Some(plane)
}

/// The earlier feature whose scope has the record index `identity`.
fn seed_feature(identity: i64, source: &Source<'_>) -> Option<Picked> {
    let seed = source
        .read
        .scope(source.scope, u32::try_from(identity).ok()?)?;
    let holder = crate::record_ids::neutral_feature_id(source.scope);
    let feature = crate::record_ids::neutral_feature_id(seed);
    (feature != holder
        && source
            .read
            .order
            .as_ref()
            .is_none_or(|order| order.precedes(&feature, &holder)))
    .then(|| source.read.feature(seed))?
}

/// The lines and circular arcs of one planar sketch that a path picks.
struct PickedPath {
    length: f64,
    /// The path is one line.
    line: bool,
    /// An end of a curve meets no other end.
    open: bool,
}

fn picked_path(path: &PathRef, read: &read::Read<'_>) -> Option<PickedPath> {
    let Picks::Named(picks) = &path.picks else {
        return None;
    };
    let ids = picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::SketchEntity(id) => Some(id),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    if !read.in_one_sketch(&ids) {
        return None;
    }
    let curves = read.planar_curves(&ids)?;
    let mut length = 0.0;
    let mut ends = Vec::new();
    for curve in &curves {
        length += match curve {
            PlanarCurve::Line { start, end } => (end.u - start.u).hypot(end.v - start.v),
            PlanarCurve::Arc {
                radius, start, end, ..
            } => radius.get() * (end.get() - start.get()).rem_euclid(std::f64::consts::TAU),
            _ => return None,
        };
        ends.extend(curve.ends()?.map(|end| [end.u, end.v]));
    }
    let tolerance = read.tolerances.linear.get();
    let open = ends.iter().enumerate().any(|(at, end)| {
        !ends.iter().enumerate().any(|(other, point)| {
            other != at && (point[0] - end[0]).hypot(point[1] - end[1]) <= tolerance
        })
    });
    Some(PickedPath {
        length,
        line: matches!(curves.as_slice(), [PlanarCurve::Line { .. }]),
        open,
    })
}

/// The stored run of a path pattern with a start point, in millimetres.
struct StartRun {
    count: f64,
    distance: f64,
    step: f64,
    fraction: f64,
    total: bool,
    flipped: bool,
    symmetric: bool,
}

/// What the picked path settles about the instances from a start point.
#[derive(Clone, Copy, Default)]
struct StartPlacement {
    /// The step and its side place the instances.
    placed: bool,
    /// The step reading is settled for this form.
    settled: bool,
}

impl StartRun {
    /// The picked curves are the whole path where the stored distances and the
    /// start fraction give their length.
    fn placement(&self, path: &PickedPath, tolerance: f64) -> StartPlacement {
        let steps = match (self.total, self.symmetric) {
            (false, _) => 1.0,
            (true, false) => self.count - 1.0,
            (true, true) => return StartPlacement::default(),
        };
        let length = (self.distance - steps * self.step) / self.fraction;
        if (length - path.length).abs() > tolerance {
            return StartPlacement::default();
        }
        if path.line {
            return StartPlacement {
                placed: true,
                settled: !(self.total && self.flipped),
            };
        }
        let last = self.fraction * length + (self.count - 1.0) * self.step;
        StartPlacement {
            placed: false,
            settled: path.open
                && !self.total
                && !self.flipped
                && !self.symmetric
                && last <= length + tolerance,
        }
    }
}

/// The plane group of the mirror, where it names the component of the mirror and
/// the component that holds the plane.
fn plane_group_elsewhere<'a>(
    stored: &DesignMirrorConstruction,
    source: &Source<'a>,
) -> Option<&'a DesignConstructionOperandGroup> {
    source
        .read
        .group_at(source.scope, stored.plane_group_record_index)
        .filter(|group| group.frame.auxiliary_records.len() == 2)
}

/// The placement, in millimetres, of the component that holds the mirror plane
/// in the component of the mirror.
fn plane_placement(group: &DesignConstructionOperandGroup) -> Option<Transform> {
    match (
        group.frame.trailing_transforms(),
        group.frame.trailing_flags(),
    ) {
        ([relative], []) => Transform::from_matrix(relative.transform.rows())?
            .scaled_translation(PositiveReal::new(MM_PER_CM)?),
        ([], [identity]) if identity.value => Some(Transform::identity()),
        _ => None,
    }
}

/// `plane` moved by `placement`.
fn placed(plane: PlaneValue, placement: Option<Transform>) -> Option<PlaneValue> {
    let Some(placement) = placement.filter(|placement| *placement != Transform::identity()) else {
        return Some(plane);
    };
    Some(PlaneValue {
        origin: placement.apply_point(plane.origin.get())?,
        normal: placement.apply_unit_normal(plane.normal)?,
        x_axis: placement.apply_unit_normal(plane.x_axis)?,
    })
}

/// The plane that history solved for a pick. A mirror does not use an x axis,
/// so it is the model axis that follows the largest component of the normal,
/// projected into the plane. An origin plane then gets its stored u axis.
fn solved_plane(plane: DesignPlane) -> Option<PlaneValue> {
    let normal = plane.normal();
    let n = Vector3::from(normal);
    let [x, y, z] = [n.x.abs(), n.y.abs(), n.z.abs()];
    let along = if x >= y && x >= z {
        Vector3::new(0.0, 1.0, 0.0)
    } else if y >= z {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        Vector3::new(1.0, 0.0, 0.0)
    };
    Some(PlaneValue {
        origin: plane.origin(),
        normal,
        x_axis: UnitVector3::normalized(along - n.scale(along.dot(n)))?,
    })
}

/// A path pattern stores its path in its group of role 0x5 and its seeds in
/// its other group. Its count and its distance are the parameters of roles
/// `countU` and `PathPatternDelta`.
pub(super) fn path(
    stored: Option<&DesignPathPatternSettings>,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let groups = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .partition::<Vec<_>, _>(|group| group.role() == DesignOperandRole::ROLE_0X5);
    let ([path], [seeds]) = (groups.0.as_slice(), groups.1.as_slice()) else {
        return None;
    };
    let mut native_options = NativeOptions::new();
    let count = source.role("countU", &ValueKind::Integer);
    let quantity = count.and_then(|parameter| match parameter.value {
        Some(ParameterValue::Integer(count)) => Some(count),
        _ => None,
    });
    let even = quantity.is_some_and(|count| count % 2 == 0);
    let count = count.map(|parameter| parameter.id.clone());
    let distance = source.role("PathPatternDelta", &ValueKind::Quantity(Quantity::LENGTH));
    let spacing = distance.and_then(|parameter| match parameter.value {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    });
    let distance = distance.map(|parameter| parameter.id.clone());
    let read = |value: fn(&DesignPathPatternSettings) -> &Option<Located<bool>>| {
        stored
            .and_then(|stored| value(stored).as_ref())
            .map(|value| value.value)
    };
    let total = read(|stored| &stored.total_extent);
    let flipped = read(|stored| &stored.flipped);
    let oriented = read(|stored| &stored.path_oriented);
    let symmetric = read(|stored| &stored.symmetric);
    let start_fraction = stored
        .and_then(|stored| stored.start_fraction.as_ref())
        .map(|fraction| fraction.value);
    let displaced = start_fraction.map_or(total.is_some(), |fraction| fraction != FiniteReal::ZERO);
    // The signed distance from each instance to the next in the run direction.
    let step = stored
        .filter(|_| start_fraction.is_some() && displaced)
        .and_then(|stored| stored.first_distance.as_ref())
        .and_then(|distance| Length::new(distance.value.get() * MM_PER_CM))
        .filter(|step| *step != Length::ZERO);
    let path = source.members(Some(path), "the path");
    if stored.is_some_and(|stored| stored.reordered_owners) {
        source.assume(
            F3dLossCode::FeaturePathPatternReorderedSettingsAssumed,
            "the settings are read from the payload although the parameter owners of the scope are in another order",
        );
    }
    if stored.is_some_and(|stored| stored.assumed_frame) {
        source.assume(
            F3dLossCode::FeaturePathPatternSettingsFrameAssumed,
            "the settings are read at fixed places although the lists or the owner references of their record do not agree with them",
        );
    }
    if displaced {
        let placement = (|| {
            let run = StartRun {
                count: f64::from(i32::try_from(quantity?).ok()?),
                distance: spacing?,
                step: step?.get(),
                fraction: start_fraction?.get(),
                total: total?,
                flipped: flipped?,
                symmetric: symmetric?,
            };
            let path = picked_path(&path, source.read)?;
            Some(run.placement(&path, source.read.tolerances.linear.get()))
        })()
        .unwrap_or_default();
        if !placement.placed {
            source.unstated(
                "the placement of the instances from a start point that is not the start of the path",
            );
        }
        if step.is_some() && !placement.settled {
            source.assume(
                F3dLossCode::FeaturePathPatternStartPlacementAssumed,
                "the stored distance to the first instance is read as the step between all instances from the start point",
            );
        }
    }
    for (held, operand) in [
        (count.is_some(), "the count"),
        (distance.is_some(), "the distance"),
        (
            flipped.is_some() && symmetric.is_some(),
            "the side of the instances",
        ),
        (oriented.is_some(), "the orientation of the instances"),
    ] {
        if !held {
            source.unstated(operand);
        }
    }
    if let Some(flipped) =
        flipped.filter(|flipped| displaced || (*flipped && symmetric == Some(true)))
    {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:path_flipped"),
            NativeOption::Bool(Dimension::Literal(flipped)),
        );
    }
    let sides = if symmetric == Some(true) {
        if total == Some(true) {
            source.unstated("the extent on each side of the run");
        }
        if even {
            source.unstated("the side of the unpaired instance");
        }
        Some(RunSides::Symmetric {
            count: Some(SymmetricMeasure::Total),
            extent: None,
        })
    } else {
        let against = match step {
            Some(step) => flipped.map(|flipped| flipped != (step.get() < 0.0)),
            None => flipped.filter(|_| !displaced),
        };
        against.map(|against| {
            if against {
                RunSides::Against
            } else {
                RunSides::One
            }
        })
    };
    let orientation = oriented.map(|oriented| {
        if oriented {
            InstanceOrientation::Follow
        } else {
            InstanceOrientation::Fixed
        }
    });
    let spacing = match total {
        Some(total) if !displaced => {
            let count = count.map(Dimension::Parameter);
            let distance = distance.map(Dimension::Parameter);
            if total {
                Spacing::Span {
                    count,
                    span: distance,
                }
            } else {
                Spacing::Pitch {
                    count,
                    pitch: distance,
                }
            }
        }
        _ => {
            native_options.extend(total.map(|total| {
                (
                    cadmpeg_ir::codec_name!("f3d:path_total_extent"),
                    NativeOption::Bool(Dimension::Literal(total)),
                )
            }));
            native_options.extend(start_fraction.map(|fraction| {
                (
                    cadmpeg_ir::codec_name!("f3d:path_start_fraction"),
                    NativeOption::Real(Dimension::Literal(fraction)),
                )
            }));
            native_options.extend(distance.map(|distance| {
                (
                    cadmpeg_ir::codec_name!("f3d:path_distance"),
                    NativeOption::Length(Dimension::Parameter(distance)),
                )
            }));
            if let Some(step) = step {
                Spacing::Pitch {
                    count: count.map(Dimension::Parameter),
                    pitch: Some(Dimension::Literal(step.abs())),
                }
            } else {
                native_options.extend(count.map(|count| {
                    (
                        cadmpeg_ir::codec_name!("f3d:path_count"),
                        NativeOption::Integer(Dimension::Parameter(count)),
                    )
                }));
                Spacing::Native(cadmpeg_core::nonblank_literal!("f3d:path_spacing"))
            }
        }
    };
    if let Some(start) = stored.and_then(|stored| stored.start_parameter.as_ref()) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:path_start"),
            NativeOption::Real(Dimension::Literal(start.value)),
        );
    } else {
        source.unstated("the start of the path");
    }
    let layout = PatternLayout::Path {
        path,
        run: PatternRun::new(spacing, sides),
        orientation,
    };
    // Whether a member of a role 0x4 group selects a feature here is assumed.
    let identities = seeds
        .members()
        .iter()
        .map(|member| {
            let operand = source.read.entity(source.scope, member.value)?;
            i64::try_from(operand.compact_identity()?).ok()
        })
        .collect::<Option<Vec<_>>>()
        .filter(|_| seeds.role() == DesignOperandRole::BODIES_A);
    let mut seeds = match identities {
        Some(identities) => {
            source.assume(
                F3dLossCode::FeaturePathPatternFeatureSeedAssumed,
                "the members of the seed group are read as features",
            );
            let picks = identities
                .into_iter()
                .map(|identity| {
                    seed_feature(identity, source).unwrap_or_else(|| {
                        read::named(PickTarget::Native { within: None }, identity)
                    })
                })
                .collect();
            PatternSeeds::Features {
                features: source.selection(picks, SEEDS),
                method: None,
            }
        }
        None => group_seeds(Some(seeds), source),
    };
    let mut source_settings = NativeOptions::new();
    match stored.and_then(|stored| stored.compute_option.as_ref()) {
        Some(option) => state_compute_option(
            option.value,
            &mut seeds,
            [&mut native_options, &mut source_settings],
            source,
        ),
        None => source.unstated("the Compute option"),
    }
    let mut operation = pattern(seeds, layout, Vec::new(), native_options);
    if let FeatureOperation::Pattern(pattern) = &mut operation {
        pattern.source_settings = source_settings;
    }
    Some(operation)
}
