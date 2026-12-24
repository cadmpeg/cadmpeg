// SPDX-License-Identifier: Apache-2.0
//! Surface operations in the v11 design layer (§6.5, §6.6).

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, Relation, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::body::{
    Extract, Kept, PieceForm, ReverseBodies, Split, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::surface::{
    DirectionRelation, Extend, ExtendLimit, ExtendMethod, FaceReference, ImplicitSection,
    ImplicitSweep, Knit, LineLength, LineMode, SurfaceRelation, UnsewFaces,
};
use cadmpeg_ir::design::ops::swept::{CornerTransition, SpineLimits};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, NativeOptions, SheetOutput, SolidOutput, Solidify,
};
use cadmpeg_ir::design::selection::{
    Fragment, NativeOwner, PickDomain, PickTarget, Picked, Picks, SelectionRule, SetSelection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeLength};
use cadmpeg_ir::units::UnitVector3;

use super::body::{self, input, Source, MM_PER_CM};
use super::{read, selections};
use crate::design::feature_project::reverse_normal::{
    foreign_bodies, foreign_records, unverified_bodies,
};
use crate::design::feature_project::unstitch::known_unstitch_frame;
use crate::loss::F3dLossCode;
use crate::records::feature::body_ops::{
    DesignCopyPasteBodiesOperation, DesignReverseNormalOperation,
};
use crate::records::feature::scope::DesignWorkPlaneInputSelection;
use crate::records::feature::silhouette_split::DesignSilhouetteSplit;
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceCorner, DesignRuledSurfaceMethod, DesignRuledSurfaceOperation,
    DesignSurfaceExtendOperation, DesignSurfaceStitchOperation, DesignSurfaceUntrimLoops,
    DesignSurfaceUntrimOperation, RuledInputDeviation,
};
use crate::records::feature::unstitch::DesignUnstitchOperation;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A knit of the surface of each group. It merges coincident entities and
/// makes a closed result solid.
pub(super) fn stitch(
    stored: &DesignSurfaceStitchOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let elements = source.role_members(
        |role| role == DesignOperandRole::ROLE_0X5,
        "the stitched surfaces",
    );
    let gap = stored.gap_tolerance.get() * MM_PER_CM;
    let tolerance = NonNegativeLength::new(gap)
        .map(|length| source.owned(length, gap, Quantity::LENGTH, stored.tolerance_record_index));
    if tolerance.is_none() {
        source.unstated("the gap tolerance");
    }
    FeatureOperation::Knit(Box::new(Knit {
        elements,
        tolerance,
        simplify: Some(Dimension::Literal(true)),
        healing: None,
        federation: None,
        output: SheetOutput {
            solid: Some(Solidify::IfClosed),
            boolean: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn unstitch(
    stored: Option<&DesignUnstitchOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let group = source.group(DesignOperandRole::ROLE_0X10);
    if !known_unstitch_frame(source.scope) {
        source.assume(
            F3dLossCode::UnstitchFrameAssumed,
            "the frame is assumed not to change the separation of the faces",
        );
    }
    let mut native_options = NativeOptions::new();
    if let Some(stored) = stored {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:chain_selection"),
            NativeOption::Bool(Dimension::Literal(stored.chain_selection.value)),
        );
    }
    match (stored, group) {
        (Some(stored), Some(group)) if separates_group(stored, group, source) => {
            if !stored.consumed_bodies.is_empty() {
                source.assume(
                    F3dLossCode::UnstitchPrologueControlsAssumed,
                    format_args!(
                        "the prologue names one consumed body, chain selection {}; the {} members are assumed to be every face of that body",
                        stored.chain_selection.value,
                        group.members().len(),
                    ),
                );
            }
        }
        (Some(stored), group) => {
            let held = group.map_or_else(
                || "no single face group with members".to_owned(),
                |group| format!("a face group of {} members", group.members().len()),
            );
            source.assume(
                F3dLossCode::UnstitchPrologueControlsAssumed,
                format_args!(
                    "the prologue names {} separated faces, chain selection {}, and {} consumed bodies against {held}; the members are assumed to be the separated faces",
                    stored.separated_bodies.len(),
                    stored.chain_selection.value,
                    stored.consumed_bodies.len(),
                ),
            );
        }
        (None, _) => source.assume(
            F3dLossCode::UnstitchPrologueControlsAssumed,
            "the flags and the identity runs of the prologue are assumed to separate exactly the faces of the group",
        ),
    }
    FeatureOperation::UnsewFaces(Box::new(UnsewFaces {
        faces: source.members(group, "the separated faces"),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The prologue separates the member faces of `group`: the ordered-reference
/// table holds the group and its distinct face members alone, and the prologue
/// names the group, one new body for each member, and at most one consumed
/// body, which chain selection requires. No record plays two of these parts.
fn separates_group(
    stored: &DesignUnstitchOperation,
    group: &DesignConstructionOperandGroup,
    source: &Source<'_>,
) -> bool {
    let members = group.members();
    let tabled = source
        .scope
        .reference_members()
        .values()
        .eq(std::iter::once(&group.record_index).chain(members.iter().map(|member| &member.value)));
    let mut named = BTreeSet::from([group.record_index]);
    let distinct = members
        .iter()
        .map(|member| member.value)
        .chain(stored.consumed_bodies.iter().map(|body| body.value))
        .chain(stored.separated_bodies.iter().map(|body| body.value))
        .all(|record| named.insert(record));
    let faces = members
        .iter()
        .all(|member| source.read.face(source.scope, member.value).is_some());
    stored.face_group.value == group.record_index
        && stored.separated_bodies.len() == members.len()
        && tabled
        && distinct
        && faces
        && stored.consumed_bodies.len() <= 1
        && (!stored.chain_selection.value || !stored.consumed_bodies.is_empty())
}

pub(super) fn extend(
    stored: &DesignSurfaceExtendOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let edges = source.records(
        stored.edge_record_indices.iter().copied(),
        "the extended edges",
    );
    let distance = stored.distance.get() * MM_PER_CM;
    let mut native_options = NativeOptions::new();
    let dimension = Length::new(distance).map(|length| {
        source.owned(
            length,
            distance,
            Quantity::LENGTH,
            stored.distance_record_index,
        )
    });
    let limit = match dimension {
        Some(dimension) if distance > 0.0 => Some(ExtendLimit::Distance(dimension)),
        Some(dimension) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:extend_distance"),
                NativeOption::Length(dimension),
            );
            source.unstated("the distance");
            None
        }
        None => {
            source.unstated("the distance");
            None
        }
    };
    let method = match stored.method_code {
        Some(0) => Some(ExtendMethod::Perpendicular),
        Some(1) => Some(ExtendMethod::Natural),
        Some(2) => Some(ExtendMethod::Tangent),
        _ => None,
    };
    if method.is_none() {
        source.unstated("the method");
    }
    FeatureOperation::Extend(Box::new(Extend {
        edges,
        limit,
        method,
        output: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// An extension of the faces to their natural boundary. The loops that it
/// removes are those of the loop groups, or the loops of one kind.
pub(super) fn untrim(
    stored: Option<&DesignSurfaceUntrimOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let (seeds, rule): (SetSelection, _) = match stored {
        Some(stored) if stored.loops == DesignSurfaceUntrimLoops::Manual => (
            source.listed(
                stored.loop_group_record_indices.iter().copied(),
                "the removed loops",
            ),
            SelectionRule::LoopEdges,
        ),
        Some(stored) => (
            source.listed([stored.face_group_record_index], "the untrimmed faces"),
            SelectionRule::Of {
                kind: NameKind::Edge,
            },
        ),
        None => (
            source.role_members(
                |role| role == DesignOperandRole::ROLE_0X9,
                "the untrimmed faces",
            ),
            SelectionRule::Of {
                kind: NameKind::Edge,
            },
        ),
    };
    let edges = body::ruled(seeds, &rule);
    match stored {
        Some(stored) => {
            if stored.loops != DesignSurfaceUntrimLoops::Manual
                && !stored.loop_group_record_indices.is_empty()
            {
                source.assume(
                    F3dLossCode::SurfaceUntrimStoredLoopGroupsAssumed,
                    "the loop groups are assumed inactive beside the stored choice of loops (DR-600)",
                );
            }
            let loops = match stored.loops {
                DesignSurfaceUntrimLoops::Internal => Some("internal"),
                DesignSurfaceUntrimLoops::External => Some("external"),
                DesignSurfaceUntrimLoops::All | DesignSurfaceUntrimLoops::Manual => None,
            };
            if let Some(loops) = loops.and_then(NonBlankString::new) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:untrim_loops"),
                    NativeOption::Text(Dimension::Literal(loops)),
                );
            }
            if let Some(extension) = stored.extension {
                let value = extension.get() * MM_PER_CM;
                match Length::new(value) {
                    Some(length) => {
                        if value < 0.0 {
                            source.assume(
                                F3dLossCode::SurfaceUntrimNegativeExtensionAssumed,
                                "the negative distance is read as a signed extension of the outer boundary (DR-601)",
                            );
                        }
                        native_options.insert(
                            cadmpeg_ir::codec_name!("f3d:untrim_extension"),
                            NativeOption::Length(source.owned(
                                length,
                                value,
                                Quantity::LENGTH,
                                stored.extension_record_index,
                            )),
                        );
                    }
                    None => source.unstated("the extension"),
                }
            }
        }
        None => {
            source.assume(
                F3dLossCode::SurfaceUntrimFrameAssumed,
                "the groups of role 0x09 are read as the untrimmed faces, because the frame is not read",
            );
            source.unstated("the loops and the extension");
        }
    }
    FeatureOperation::Extend(Box::new(Extend {
        edges,
        limit: Some(ExtendLimit::Natural),
        method: None,
        output: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// A line swept along boundary edges, at an angle from the adjacent faces or
/// from a direction.
pub(super) fn ruled(
    stored: &DesignRuledSurfaceOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    if stored.property_flag != 1 {
        source.assume(
            F3dLossCode::SurfaceRuledHeaderAssumed,
            format_args!(
                "the property-block presence byte is {}; the controls that fit at offset {} are read (DR-4209)",
                stored.property_flag,
                stored.controls_offset()
            ),
        );
    }
    let mut native_options = NativeOptions::new();
    if let Some(guid) = stored
        .entity_guid
        .as_ref()
        .and_then(|guid| NonBlankString::new(guid.as_str()))
    {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:entity_guid"),
            NativeOption::Text(Dimension::Literal(guid)),
        );
    }
    let guide = source.listed(
        stored.edge_group_record_indices.iter().copied(),
        "the ruled edges",
    );
    let (read, scope) = (source.read, source.scope);
    let group = |record: u32| read.group_at(scope, record);
    let edge = |record: u32| read.edge_operand(scope, record);
    let deviation = stored.input_deviation(group, edge);
    if !stored.boundary_groups_hold(group, edge) {
        source.assume(
            F3dLossCode::SurfaceRuledInputAssumed,
            "a boundary group has another role than an edge group, or a member without an edge recipe; its members are assumed to be ruled edges (DR-4209)",
        );
    }
    match deviation {
        Some(RuledInputDeviation::NoRepeatedEdge) => source.assume(
            F3dLossCode::SurfaceRuledInputAssumed,
            "no selection input repeats the first ruled edge; the edge groups alone are assumed to give the ruled edges (DR-4209)",
        ),
        Some(RuledInputDeviation::Unexplained(count)) => source.assume(
            F3dLossCode::SurfaceRuledInputAssumed,
            format_args!(
                "{count} selection input(s) name neither the first ruled edge again nor the direction; they are assumed to add nothing to the ruled surface (DR-4209)",
            ),
        ),
        None => {}
    }
    let angle = source
        .scalar(stored.angle_owner_record_index, Quantity::ANGLE, Angle::new)
        .map(Law::Constant);
    if angle.is_none() {
        source.unstated("the angle");
    }
    let length = source
        .scalar(
            stored.distance_owner_record_index,
            Quantity::LENGTH,
            |value| Length::new(value * MM_PER_CM),
        )
        .map(|distance| LineLength::Law(Law::Constant(distance)));
    if length.is_none() {
        source.unstated("the distance");
    }
    let surface = |guide, from, angle| LineMode::Surface {
        guide,
        reference: FaceReference::Adjacent {
            alternate: Some(Dimension::Literal(stored.alternate_face)),
        },
        from: Some(from),
        angle,
    };
    let mode = match stored.method {
        DesignRuledSurfaceMethod::Tangent => surface(guide, SurfaceRelation::Tangent, angle),
        DesignRuledSurfaceMethod::Normal => surface(guide, SurfaceRelation::Normal, angle),
        DesignRuledSurfaceMethod::Direction => LineMode::Direction {
            guide,
            direction: direction(stored, source),
            from: Some(DirectionRelation::Parallel),
            angle,
        },
    };
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        section: ImplicitSection::Line {
            mode,
            lengths: [length, None],
        },
        spine: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        solution: None,
        corner: Some(match stored.corner {
            DesignRuledSurfaceCorner::Rounded => CornerTransition::Round,
            DesignRuledSurfaceCorner::Mitered => CornerTransition::Mitre,
        }),
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

fn direction(
    stored: &DesignRuledSurfaceOperation,
    source: &mut Source<'_>,
) -> Construction<kinds::Direction> {
    let direction = stored.direction.as_ref();
    let resolved = direction.and_then(|direction| {
        let [x, y, z] = direction.vector.map(FiniteReal::get);
        UnitVector3::normalized(Vector3::new(x, y, z))
    });
    let selector = selected_direction(
        direction.map(|direction| direction.selector_record_index),
        direction.and_then(|direction| direction.selection.as_ref()),
        resolved,
        source,
    );
    if resolved.is_none() {
        source.unstated("the vector of the direction");
    }
    Construction::new(vec![selector], resolved)
}

/// The entity that gives a direction whose solved vector is `vector`: the
/// selector at `record`, with its one persistent identity `selection`.
fn selected_direction(
    record: Option<u32>,
    selection: Option<&DesignWorkPlaneInputSelection>,
    vector: Option<UnitVector3>,
    source: &mut Source<'_>,
) -> ConstructionInput {
    let (picks, reversed) = record
        .map(|record| {
            source
                .read
                .direction_pick(source.scope, record, selection, vector)
        })
        .map_or((Vec::new(), None), |(pick, reversed)| {
            (vec![pick], reversed)
        });
    let selector = source.selection(picks, "the direction");
    ConstructionInput {
        reversed,
        ..input(selector, Some((Subject::Whole, Relation::Parallel)))
    }
}

/// A trim of the bodies of the first group by the members of the second. The
/// cell table numbers the pieces that it removes.
pub(super) fn trim(source: &mut Source<'_>) -> FeatureOperation {
    let groups = source.read.groups(source.scope);
    let (target, tool) = match groups {
        [target, tool] if target.role() == DesignOperandRole::BODIES_A => {
            (Some(*target), Some(*tool))
        }
        [target] if target.role() == DesignOperandRole::BODIES_A => (Some(*target), None),
        _ => (None, None),
    };
    let untyped = target
        .iter()
        .chain(&tool)
        .flat_map(|group| group.members())
        .filter(|member| !source.read.is_typed(source.scope, member.value))
        .count();
    if untyped != 0 {
        source.assume(
            F3dLossCode::FeatureTrimMemberTypeAssumed,
            format_args!(
                "{untyped} group members without a read operand record are read as bodies or tools by the role of their group"
            ),
        );
    }
    let targets = source.members(target, "the trimmed bodies");
    let tools = source.members(tool, "the trimming tools");
    let tools = match &tools.picks {
        Picks::Named(picks) => body::plane_tool(picks.as_slice(), source, "the trimming tools"),
        _ => None,
    }
    .unwrap_or(SplitTool::Geometry {
        tools,
        extend: None,
    });
    let kept = removed(&targets, source);
    if kept.is_none() {
        source.unstated("the removed pieces");
    }
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(targets),
            tools,
            method: None,
            kept,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The cells that the trim removes. A cell of one target is a piece of it.
fn removed(targets: &SetSelection, source: &Source<'_>) -> Option<Kept<Dimension<bool>>> {
    let table = source.read.trim_cells(source.scope)?;
    let count = table.trailing_value;
    let entries = table.cell_entries();
    if u32::try_from(entries.len()).ok()? >= count {
        return None;
    }
    let target = match &targets.picks {
        Picks::Named(members) => match members.as_slice() {
            [target] => target.target.clone(),
            _ => PickTarget::Native { within: None },
        },
        _ => PickTarget::Native { within: None },
    };
    let mut pieces = BTreeSet::new();
    let picks = entries
        .iter()
        .map(|entry| {
            let index = u32::try_from(entry.ordinal)
                .ok()?
                .checked_sub(1)
                .filter(|index| *index < count && pieces.insert(*index))?;
            Some(Picked {
                domain: Some(PickDomain::Fragment(Fragment::of(index, count))),
                ..read::named(target.clone(), entry.record_index)
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Kept::Pieces {
        keep: None,
        remove: Some(Box::new(selections::selection(picks).ok()?)),
    })
}

/// A split of the body of the scope's group along its silhouette. The scope
/// stores the solved direction beside the record that gives it.
pub(super) fn silhouette(
    stored: &DesignSilhouetteSplit,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let group = source
        .group(DesignOperandRole::BODIES_A)
        .filter(|group| group.scope_reference_ordinal == 2);
    let targets = source.members(group, "the split body");
    let selector = source.scope.reference_members().values().nth(1).copied();
    let resolved = stored.carrier.as_ref().and_then(|carrier| {
        let [x, y, z] = carrier.direction.map(FiniteReal::get);
        UnitVector3::normalized(Vector3::new(x, y, z))
    });
    let selection = stored
        .carrier
        .as_ref()
        .and_then(|carrier| carrier.selection.as_ref());
    let selector = selected_direction(selector, selection, resolved, source);
    let kept = match stored.mode_word {
        0 => Some(Kept::All {
            form: Some(PieceForm::Faces),
        }),
        1 => Some(Kept::Native(cadmpeg_core::nonblank_literal!(
            "f3d:silhouette_split_shelled_body"
        ))),
        2 => Some(Kept::Native(cadmpeg_core::nonblank_literal!(
            "f3d:silhouette_split_solid_body"
        ))),
        _ => None,
    };
    if kept.is_none() {
        source.unstated("the result mode");
    }
    if resolved.is_none() {
        source.unstated("the vector of the direction");
    }
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Silhouette(Box::new(Construction::new(vec![selector], resolved))),
            method: None,
            kept,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// Whether the operand record of `pick` names no sketch, datum or origin
/// entity.
fn can_be_body(pick: &Picked) -> bool {
    match &pick.target {
        PickTarget::Native { within } => !matches!(
            within,
            Some(NativeOwner::Sketch(_) | NativeOwner::SpatialSketch(_))
        ),
        _ => false,
    }
}

/// A reversal of the normals of the bodies of the scope's group.
pub(super) fn reverse_normal(
    stored: Option<&DesignReverseNormalOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const BODIES: &str = "the reversed bodies";
    let group = match stored {
        Some(stored) => source
            .read
            .group_at(source.scope, stored.body_group.value)
            .filter(|group| !group.members().is_empty()),
        None => source.group(DesignOperandRole::BODIES_A),
    };
    let types = source.read.index.design_types;
    let mut foreign =
        group.is_some_and(|group| !foreign_bodies(source.scope, group, types).is_empty());
    let bodies: SetSelection = match (stored, group) {
        (Some(_), Some(group)) => source.listed([group.record_index], BODIES),
        (Some(stored), None) => {
            let references = source.scope.reference_members().values().skip(1);
            let references = references.copied().collect::<Vec<_>>();
            if !references.is_empty() {
                source.assume(
                    F3dLossCode::FeatureReverseNormalBodyUnverified,
                    format_args!(
                        "the body group {} gives no member, and the later references {references:?} of the scope are taken as its members",
                        stored.body_group.value
                    ),
                );
            }
            foreign = !foreign_records(source.scope, references.iter().copied(), types).is_empty();
            source.records(references, BODIES)
        }
        (None, group) => source.members(group, BODIES),
    };
    foreign |= match &bodies.picks {
        Picks::Named(picks) => picks.as_slice().iter().any(|pick| !can_be_body(pick)),
        Picks::Unread | Picks::Rule { .. } => false,
    };
    let unverified = group.map_or_else(Vec::new, |group| {
        unverified_bodies(source.scope, group, types)
    });
    if !unverified.is_empty() {
        source.assume(
            F3dLossCode::FeatureReverseNormalBodyUnverified,
            format_args!(
                "the type table registers no whole-body record for the group members {unverified:?}{}",
                if foreign { "" } else { ", which are read as whole bodies" }
            ),
        );
    }
    if stored.is_none() || foreign {
        return FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:reverse_shape"),
            marker: None,
            native_options: NativeOptions::from([(
                cadmpeg_ir::codec_name!("f3d:bodies"),
                NativeOption::Selection(bodies),
            )]),
            source_settings: NativeOptions::new(),
        };
    }
    FeatureOperation::ReverseBodies(Box::new(ReverseBodies {
        bodies,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A copy of the bodies whose entity ids end in the stored source suffixes.
pub(super) fn copied_bodies(
    stored: Option<&DesignCopyPasteBodiesOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let picks = stored
        .map_or(&[][..], DesignCopyPasteBodiesOperation::bodies)
        .iter()
        .map(|body| {
            read::named(
                PickTarget::Native { within: None },
                i64::from(body.source.value),
            )
        })
        .collect();
    extract(picks, source)
}

/// A copy of the bodies `picks`.
pub(super) fn extract(picks: Vec<Picked>, source: &mut Source<'_>) -> FeatureOperation {
    FeatureOperation::Extract(Box::new(Extract {
        source: source.selection(picks, "the copied bodies"),
        reversed: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
