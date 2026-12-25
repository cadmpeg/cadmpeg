// SPDX-License-Identifier: Apache-2.0
//! Drafts in the v11 design layer (§6.4).

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputRole, PlaneValue, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, DraftSet};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::SlopeAngle;
use cadmpeg_ir::Exactness;

use super::body::{expanded, Source};
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::{
    DesignDraftOperation, DesignDraftParting, DesignDraftTwoSided,
};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

const PARTING_CONTROLS: &str = "the anchor controls are read as a pull direction, a parting tool and drafted faces, the draft does not state which side of the line a single angle drafts, and the other controls are native options";
const FLIPPED_PARTING_CONTROLS: &str = "the anchor controls are read as a pull direction, a parting tool and drafted faces, the angles of the two sides are read with the flipped pull as those of a neutral plane, and the other controls are native options";

/// The groups that fix a draft.
enum Anchor<'a> {
    Neutral(Option<&'a DesignConstructionOperandGroup>),
    Parting {
        pull: Option<&'a DesignConstructionOperandGroup>,
        tool: Option<&'a DesignConstructionOperandGroup>,
    },
}

pub(super) fn draft(
    stored: Option<&DesignDraftOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let flags = stored.and_then(|stored| stored.flags);
    let parting = flags.and_then(|flags| flags.parting);
    let mut native_options = NativeOptions::new();
    let mut faces = match parting {
        Some(parting) => source.listed([parting.faces.value], "the drafted faces"),
        None => {
            let group = source.group(DesignOperandRole::ROLE_0X10);
            source.members(group, "the drafted faces")
        }
    };
    if let Some(flags) = flags {
        faces = expanded(faces, flags.tangent_chain, &mut native_options);
    }
    let anchor = anchor(flags.is_some(), parting.as_ref(), source);
    let flipped = flags.is_some_and(|flags| flags.flipped);
    let mut fixed = None;
    let angle = match (stored, &parting) {
        (Some(stored), Some(controls)) => {
            fixed = controls
                .fixed_edges
                .map(|group| source.listed([group.value], "the fixed edges"));
            native_options.extend(controls_of(stored, controls, source));
            match controls.two_sided() {
                Some(two_sided) => angles(stored, Some(two_sided), flipped, source),
                None => angle(stored.angle.get(), stored.angle_record_index, source)
                    .map(DraftAngle::One),
            }
        }
        (Some(stored), None) => angles(
            stored,
            flags.and_then(|flags| flags.two_sided),
            flipped,
            source,
        ),
        (None, _) => source
            .read
            .local_owner(source.scope, 0)
            .and_then(|owner| angle(owner.evaluated_value().get(), owner.record_index(), source))
            .map(DraftAngle::One),
    };
    if angle.is_none() {
        source.unstated("the angle");
    }
    if let Some(controls) = &parting {
        source.assume(
            F3dLossCode::DraftPartingControlsPartial,
            if flipped && controls.two_sided().is_some() {
                FLIPPED_PARTING_CONTROLS
            } else {
                PARTING_CONTROLS
            },
        );
    } else if matches!(anchor, Anchor::Parting { .. }) {
        source.assume(
            F3dLossCode::DraftPartingControlsPartial,
            "of the two anchor groups, the one that selects a plane is read as the pull direction and the other as the parting tool",
        );
    }
    let (pull, neutral, parting) = match anchor {
        Anchor::Neutral(group) => {
            let mut neutral = plane(group, "the neutral plane", source);
            if neutral.resolved.is_none() && flags.is_some() {
                neutral.resolved = group.and_then(|g| source.read.face_plane(source.scope, g));
                if neutral.resolved.is_some() {
                    source.mark("value.neutral.resolved", Exactness::Derived);
                    source.mark("value.pull.resolved", Exactness::Derived);
                }
            }
            if group.is_some() && (neutral.resolved.is_none() || stored.is_none()) {
                source.assume(
                    F3dLossCode::DraftNeutralAnchorAssumed,
                    "the one anchor group is read as the neutral plane, and its plane or the operation frame is not read",
                );
            }
            (direction(&neutral, flipped), Some(neutral), None)
        }
        Anchor::Parting { pull, tool } => {
            let plane = plane(pull, "the pull direction", source);
            let tool: SetSelection = source.members(tool, "the parting tool");
            (direction(&plane, flipped), None, Some(tool))
        }
    };
    FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(faces),
            fixed,
            angle,
        }],
        pull: Some(pull),
        neutral,
        parting,
        steps: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The groups that fix the draft. Two anchor groups, one of them a plane, are
/// the pull plane and the parting tool of the legacy operand layout. A prologue
/// that is not read does not say which of the two one group is, where the other
/// can be a group that does not close.
fn anchor<'a>(
    prologue_read: bool,
    controls: Option<&DesignDraftParting>,
    source: &Source<'a>,
) -> Anchor<'a> {
    let groups = source.read.groups(source.scope);
    let named = |record: u32| {
        groups
            .iter()
            .copied()
            .find(|group| group.record_index == record)
    };
    let anchors = groups
        .iter()
        .copied()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X21 && !group.members().is_empty())
        .collect::<Vec<_>>();
    if let [first, second] = *anchors.as_slice() {
        match [first, second].map(|group| plane_of(group, source).is_some()) {
            [true, false] => {
                return Anchor::Parting {
                    pull: Some(first),
                    tool: Some(second),
                }
            }
            [false, true] => {
                return Anchor::Parting {
                    pull: Some(second),
                    tool: Some(first),
                }
            }
            _ => {}
        }
    }
    match (controls, anchors.as_slice()) {
        (Some(controls), _) => Anchor::Parting {
            pull: named(controls.pull.value),
            tool: named(controls.tool.value),
        },
        (None, [group]) => {
            let ambiguous = !prologue_read
                && !source.scope.unclosed_construction_operand_groups.is_empty()
                && source.group(DesignOperandRole::ROLE_0X10).is_some();
            Anchor::Neutral((!ambiguous).then_some(*group))
        }
        (None, _) => Anchor::Neutral(None),
    }
}

fn plane_of(group: &DesignConstructionOperandGroup, source: &Source<'_>) -> Option<PlaneValue> {
    let [member] = group.members() else {
        return None;
    };
    source.read.plane(source.scope, member.value)
}

/// The plane that the one member of `group` selects.
pub(super) fn plane(
    group: Option<&DesignConstructionOperandGroup>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Construction<kinds::Plane> {
    let resolved = group.and_then(|group| plane_of(group, source));
    let selection = source.members(group, operand);
    Construction::new(vec![ConstructionInput::coincident(selection)], resolved)
}

/// The normal of `plane`.
fn direction(plane: &Construction<kinds::Plane>, flipped: bool) -> Construction<kinds::Direction> {
    let normal = Construction::<kinds::Direction>::new(
        plane
            .inputs
            .iter()
            .cloned()
            .map(|normal| ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Perpendicular,
                }),
                ..normal
            })
            .collect(),
        plane.resolved.as_ref().map(|plane| plane.normal),
    );
    if flipped {
        normal.flipped(Dimension::Literal(true))
    } else {
        normal
    }
}

fn angle(value: f64, record: u32, source: &Source<'_>) -> Option<Dimension<SlopeAngle>> {
    let angle = SlopeAngle::new(value)?;
    Some(source.owned(angle, value, Quantity::ANGLE, record))
}

/// The angles of a draft about a plane or a fixed parting line. The first lane
/// drafts the side that the plane normal points to. A flipped pull points to
/// the other side.
///
/// A lane of two that holds no slope is named, and the other one is stated.
fn angles(
    stored: &DesignDraftOperation,
    two_sided: Option<DesignDraftTwoSided>,
    flipped: bool,
    source: &mut Source<'_>,
) -> Option<DraftAngle> {
    let sign = if flipped { -1.0 } else { 1.0 };
    let first = (stored.angle.get(), stored.angle_record_index);
    let lane = |(value, record): (f64, u32), source: &Source<'_>| {
        angle(0.0 + sign * value, record, source)
    };
    Some(match two_sided {
        None => DraftAngle::One(angle(first.0, first.1, source)?),
        Some(DesignDraftTwoSided::Symmetric) => DraftAngle::Symmetric(lane(first, source)?),
        Some(DesignDraftTwoSided::TwoAngles) => {
            let along = lane(first, source);
            let opposite = stored.opposite_angle.and_then(|opposite| {
                lane((opposite.get(), stored.opposite_angle_record_index), source)
            });
            match (&along, &opposite) {
                (None, None) => return None,
                (None, Some(_)) => source.unstated("the angle of the first side"),
                (Some(_), None) => source.unstated("the angle of the opposite side"),
                (Some(_), Some(_)) => {}
            }
            let [first, second] = if flipped {
                [opposite, along]
            } else {
                [along, opposite]
            };
            DraftAngle::Two { first, second }
        }
    })
}

/// The stored controls of a parting draft whose meaning is not established.
fn controls_of(
    stored: &DesignDraftOperation,
    controls: &DesignDraftParting,
    source: &Source<'_>,
) -> NativeOptions {
    let integer = |value: u32| NativeOption::Integer(Dimension::Literal(i64::from(value)));
    let mut options = NativeOptions::from([
        (
            cadmpeg_ir::codec_name!("f3d:draft_anchor"),
            integer(controls.form),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:draft_boundary"),
            NativeOption::Bool(Dimension::Literal(controls.boundary_flag)),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:draft_scalars"),
            NativeOption::List(
                controls
                    .prefix_scalars
                    .map(|scalar| NativeOption::Real(Dimension::Literal(scalar)))
                    .to_vec(),
            ),
        ),
    ]);
    if let Some(direction) = controls.moving_direction {
        options.insert(
            cadmpeg_ir::codec_name!("f3d:draft_moving_direction"),
            integer(direction),
        );
    }
    let two_sided = controls.two_sided();
    if two_sided.is_none() {
        options.insert(
            cadmpeg_ir::codec_name!("f3d:draft_mode"),
            integer(controls.mode),
        );
    }
    let untyped = stored
        .opposite_angle
        .filter(|_| two_sided != Some(DesignDraftTwoSided::TwoAngles));
    if let Some(opposite) = untyped {
        let value = opposite.get();
        options.insert(
            cadmpeg_ir::codec_name!("f3d:draft_opposite_angle"),
            NativeOption::Angle(source.owned(
                opposite,
                value,
                Quantity::ANGLE,
                stored.opposite_angle_record_index,
            )),
        );
    }
    options
}

#[cfg(test)]
mod tests;
