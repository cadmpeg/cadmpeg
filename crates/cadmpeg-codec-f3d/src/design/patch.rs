// SPDX-License-Identifier: Apache-2.0
//! Surface patches as their scope records state them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;

use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::surface_ops::{
    DesignPatchContinuity, DesignSurfacePatchBoundary, DesignSurfacePatchNormalState,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

pub(crate) struct Patch<'a> {
    pub(crate) bounds: Option<Bounds<'a>>,
    pub(crate) passing: Vec<&'a DesignConstructionOperandGroup>,
    pub(crate) normal: Option<DesignSurfacePatchNormalState>,
}

pub(crate) enum Bounds<'a> {
    Sketch(Vec<&'a DesignConstructionOperandGroup>),
    Segments(Vec<Segment<'a>>),
    Path(&'a DesignConstructionOperandGroup),
}

pub(crate) struct Segment<'a> {
    pub(crate) curve: &'a DesignConstructionOperandGroup,
    pub(crate) condition: Condition,
    pub(crate) side: u32,
    pub(crate) seed: bool,
}

impl<'a> Segment<'a> {
    fn new(
        curve: &'a DesignConstructionOperandGroup,
        settings: &DesignSurfacePatchBoundary,
    ) -> Self {
        Self {
            curve,
            condition: Condition::from(settings),
            side: settings.flip,
            seed: settings.is_seed_selection,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Condition {
    Contact,
    Tangent(Option<PositiveReal>),
    Curvature(Option<PositiveReal>),
    Unknown(u32),
}

impl From<&DesignSurfacePatchBoundary> for Condition {
    fn from(settings: &DesignSurfacePatchBoundary) -> Self {
        const DEFAULT_WEIGHT: f64 = 0.5;
        const DEFAULT_WEIGHT_SENTINEL: f64 = -1.0;

        let stored = settings.scale.get();
        let weight = PositiveReal::new(if stored == DEFAULT_WEIGHT_SENTINEL {
            DEFAULT_WEIGHT
        } else {
            stored
        });
        match settings.continuity {
            DesignPatchContinuity::Connected => Self::Contact,
            DesignPatchContinuity::Tangent => Self::Tangent(weight),
            DesignPatchContinuity::Curvature => Self::Curvature(weight),
            DesignPatchContinuity::Unknown(code) => Self::Unknown(code),
        }
    }
}

pub(crate) fn read<'a>(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    groups: &[&'a DesignConstructionOperandGroup],
    losses: &mut Vec<LossNote>,
) -> Result<Patch<'a>, CodecError> {
    let normal = scope.surface_patch_normal();
    let (bounds, passing) = match single_path(scope, groups) {
        SinglePath::Path(path) => (Some(Bounds::Path(path)), Vec::new()),
        SinglePath::Malformed => (None, Vec::new()),
        SinglePath::Absent => match partition(ctx, scope, groups)? {
            Some(partition) => {
                partition.charge(scope, losses);
                (
                    Some(Bounds::Segments(partition.segments)),
                    partition.interior,
                )
            }
            None => (
                match groups.first().map(|group| group.role()) {
                    Some(DesignOperandRole::PROFILE) if sketch_boundaries(scope, groups) => {
                        Some(Bounds::Sketch(groups.to_vec()))
                    }
                    Some(DesignOperandRole::BODIES_A) => {
                        fixed_segments(ctx, scope, groups)?.map(Bounds::Segments)
                    }
                    _ => None,
                },
                Vec::new(),
            ),
        },
    };
    Ok(Patch {
        bounds,
        passing,
        normal,
    })
}

enum SinglePath<'a> {
    Absent,
    Malformed,
    Path(&'a DesignConstructionOperandGroup),
}

fn single_path<'a>(
    scope: &DesignParameterScope,
    groups: &[&'a DesignConstructionOperandGroup],
) -> SinglePath<'a> {
    let references = scope.reference_members();
    let length = u64::try_from(references.len())
        .ok()
        .and_then(|count| count.checked_mul(11))
        .and_then(|count| count.checked_add(277));
    let Some(first) = groups.first().copied().filter(|group| {
        length == Some(scope.frame_length()) && group.role() == DesignOperandRole::BODIES_A
    }) else {
        return SinglePath::Absent;
    };
    let edges = references
        .len()
        .checked_sub(1)
        .and_then(|end| references.values_in(1..end));
    let complete = groups.len() == 1
        && references.len() >= 3
        && first.scope_reference_ordinal == 0
        && references.values().next() == Some(&first.record_index)
        && !first.members().is_empty()
        && edges.is_some_and(|edges| {
            first
                .members()
                .iter()
                .map(|member| member.value)
                .eq(edges.copied())
        });
    if complete {
        SinglePath::Path(first)
    } else {
        SinglePath::Malformed
    }
}

struct Partition<'a> {
    segments: Vec<Segment<'a>>,
    interior: Vec<&'a DesignConstructionOperandGroup>,
    unnamed: Vec<u32>,
}

impl Partition<'_> {
    fn charge(&self, scope: &DesignParameterScope, losses: &mut Vec<LossNote>) {
        let references = scope.reference_members().values();
        if !references
            .clone()
            .zip(references.skip(1))
            .all(|(left, right)| left < right)
        {
            losses.push(
                F3dLossCode::SurfacePatchUnorderedReferenceRunsAssumed.note(format!(
                    "SurfacePatch {} has an ordered reference table outside record-index order; its group runs are assumed to keep their consecutive members.",
                    scope.id
                )),
            );
        }
        let interior = self
            .interior
            .iter()
            .map(|group| group.record_index)
            .collect::<Vec<_>>();
        losses.push(
            F3dLossCode::SurfacePatchInteriorConstraintAssumed.note(format!(
                "SurfacePatch {} projects its interior groups {interior:?} as interior constraints that the patch passes through.",
                scope.id
            )),
        );
        if !self.unnamed.is_empty() {
            losses.push(F3dLossCode::SurfacePatchUnnamedGroupsAssumedInactive.note(format!(
                "SurfacePatch {} has the interior-role groups {:?} outside its interior list; they are treated as inactive.",
                scope.id, self.unnamed
            )));
        }
    }
}

struct Claims<'a> {
    scope: &'a DesignParameterScope,
    claimed: Vec<bool>,
}

impl<'a> Claims<'a> {
    fn new(ctx: &DecodeContext<'_>, scope: &'a DesignParameterScope) -> Result<Self, CodecError> {
        Ok(Self {
            scope,
            claimed: ctx.alloc_filled(
                scope.reference_members().len(),
                false,
                "f3d surface-patch reference occupancy",
            )?,
        })
    }

    fn claim(&mut self, ordinal: Option<usize>, record: u32) -> bool {
        let Some(ordinal) = ordinal else {
            return false;
        };
        self.scope.reference_members().values().nth(ordinal) == Some(&record)
            && self
                .claimed
                .get_mut(ordinal)
                .is_some_and(|slot| !std::mem::replace(slot, true))
    }

    fn run(&mut self, group: &DesignConstructionOperandGroup) -> Option<usize> {
        let mut ordinal = usize::try_from(group.scope_reference_ordinal).ok()?;
        let members = group.members().iter().map(|member| member.value);
        for record in std::iter::once(group.record_index).chain(members) {
            if !self.claim(Some(ordinal), record) {
                return None;
            }
            ordinal = ordinal.checked_add(1)?;
        }
        Some(ordinal)
    }

    fn segment(
        &mut self,
        group: &DesignConstructionOperandGroup,
        settings: &DesignSurfacePatchBoundary,
    ) -> bool {
        let Some(ordinal) = self.run(group) else {
            return false;
        };
        group.role() == DesignOperandRole::BODIES_A
            && group.members().len() == 1
            && settings.model_reference == group.record_index
            && usize::try_from(settings.scope_reference_ordinal).ok() == Some(ordinal)
            && self.claim(Some(ordinal), settings.record_index)
    }

    fn rest(&self) -> impl Iterator<Item = usize> + '_ {
        (0..)
            .zip(&self.claimed)
            .filter_map(|(ordinal, claimed)| (!claimed).then_some(ordinal))
    }
}

fn partition<'a>(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    groups: &[&'a DesignConstructionOperandGroup],
) -> Result<Option<Partition<'a>>, CodecError> {
    let Some(selection) = scope.surface_patch_selection() else {
        return Ok(None);
    };
    let settings = scope.surface_patch_boundaries();
    if selection.interior_groups.is_empty()
        || settings.is_empty()
        || !settings
            .iter()
            .map(|setting| setting.record_index)
            .eq(selection.settings.iter().copied())
    {
        return Ok(None);
    }
    let named = |record: u32| {
        groups
            .iter()
            .copied()
            .find(|group| group.record_index == record)
    };
    let mut claims = Claims::new(ctx, scope)?;
    let mut segments = Vec::new();
    for settings in settings {
        let Some(group) =
            named(settings.model_reference).filter(|group| claims.segment(group, settings))
        else {
            return Ok(None);
        };
        segments.push(Segment::new(group, settings));
    }
    let mut interior = Vec::new();
    for record in &selection.interior_groups {
        let Some(group) = named(*record).filter(|group| interior_run(&mut claims, group)) else {
            return Ok(None);
        };
        interior.push(group);
    }
    let mut unnamed = Vec::new();
    for group in groups.iter().filter(|group| {
        group.role() == DesignOperandRole::ROLE_0X21
            && !selection.interior_groups.contains(&group.record_index)
    }) {
        if !interior_run(&mut claims, group) {
            return Ok(None);
        }
        unnamed.push(group.record_index);
    }
    let tool = scope
        .reference_members()
        .values()
        .position(|record| *record == selection.tool_body);
    let whole = claims.claim(tool, selection.tool_body) && claims.rest().next().is_none();
    Ok(whole.then_some(Partition {
        segments,
        interior,
        unnamed,
    }))
}

fn interior_run(claims: &mut Claims<'_>, group: &DesignConstructionOperandGroup) -> bool {
    group.role() == DesignOperandRole::ROLE_0X21
        && !group.members().is_empty()
        && claims.run(group).is_some()
}

fn sketch_boundaries(
    scope: &DesignParameterScope,
    groups: &[&DesignConstructionOperandGroup],
) -> bool {
    let references = scope.reference_members();
    let Some(boundary_references) = references.len().checked_sub(1) else {
        return false;
    };
    if boundary_references == 0
        || boundary_references.checked_rem(2_usize) != Some(0_usize)
        || boundary_references.checked_div(2_usize) != Some(groups.len())
        || !scope.surface_patch_boundaries().is_empty()
    {
        return false;
    }
    let (first_group_ordinal, tool_body) =
        match groups.first().map(|group| group.scope_reference_ordinal) {
            Some(0) => (0_usize, references.values().last()),
            Some(1) => (1_usize, references.values().next()),
            _ => return false,
        };
    let Some(tool_body) = tool_body else {
        return false;
    };
    groups.iter().enumerate().all(|(index, group)| {
        let Some(ordinal) = index
            .checked_mul(2_usize)
            .and_then(|offset| first_group_ordinal.checked_add(offset))
        else {
            return false;
        };
        let Some(next_ordinal) = ordinal.checked_add(1_usize) else {
            return false;
        };
        usize::try_from(group.scope_reference_ordinal).ok() == Some(ordinal)
            && group.role() == DesignOperandRole::PROFILE
            && group.record_index != *tool_body
            && group
                .members()
                .iter()
                .all(|member| member.value != *tool_body)
            && references.values().nth(ordinal) == Some(&group.record_index)
            && group
                .members()
                .iter()
                .map(|member| member.value)
                .eq(references.values().nth(next_ordinal).copied())
    })
}

fn fixed_segments<'a>(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    groups: &[&'a DesignConstructionOperandGroup],
) -> Result<Option<Vec<Segment<'a>>>, CodecError> {
    let settings = scope.surface_patch_boundaries();
    let Some(last) = scope.reference_members().len().checked_sub(1) else {
        return Ok(None);
    };
    if last.checked_rem(3_usize) != Some(0_usize)
        || last.checked_div(3_usize) != Some(groups.len())
        || settings.len() != groups.len()
    {
        return Ok(None);
    }
    let mut claims = Claims::new(ctx, scope)?;
    let mut segments = Vec::new();
    for group in groups {
        let Some(settings) = settings
            .iter()
            .find(|settings| settings.model_reference == group.record_index)
            .filter(|settings| claims.segment(group, settings))
        else {
            return Ok(None);
        };
        segments.push(Segment::new(group, settings));
    }
    let rest = claims.rest().collect::<Vec<_>>();
    let endpoint = rest == [0] || rest == [last];
    Ok((endpoint && !segments.is_empty()).then_some(segments))
}
