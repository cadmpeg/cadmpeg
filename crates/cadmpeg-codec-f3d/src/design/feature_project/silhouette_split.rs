// SPDX-License-Identifier: Apache-2.0

use crate::ids::native_stream;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::surfaces::SilhouetteSplitMode;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;

pub(super) fn project(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
) -> Option<FeatureDefinition> {
    let DesignScopePayload::SilhouetteSplit(Some(operation)) = scope.payload() else {
        return None;
    };
    let mode = match operation.mode_word {
        0 => SilhouetteSplitMode::FacesOnly,
        1 => SilhouetteSplitMode::ShelledBody,
        2 => SilhouetteSplitMode::SolidBody,
        _ => SilhouetteSplitMode::Unresolved,
    };
    let direction = operation.carrier.as_ref().and_then(|carrier| {
        let [x, y, z] = carrier.direction.map(FiniteReal::get);
        FeatureDirection3::new(Vector3::new(x, y, z))
    });
    let target = match target_group(scope, groups) {
        Some(group) => BodySelection::Native(group.id.clone()),
        None => BodySelection::Unresolved,
    };
    Some(FeatureDefinition::Operation(
        FeatureOperation::SilhouetteSplit {
            target,
            direction,
            mode,
        },
    ))
}

fn target_group<'a>(
    scope: &DesignParameterScope,
    groups: &'a [DesignConstructionOperandGroup],
) -> Option<&'a DesignConstructionOperandGroup> {
    let stream = native_stream(&scope.id)?;
    let mut members = scope.reference_members().values().copied().skip(2);
    let group_index = members.next()?;
    let body_index = members.next()?;
    if members.next().is_some() {
        return None;
    }
    let mut groups = groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.scope_reference_ordinal == 2
            && group.record_index == group_index
    });
    let group = groups.next()?;
    (groups.next().is_none()
        && group.role() == DesignOperandRole::BODIES_A
        && group
            .members()
            .iter()
            .map(|member| member.value)
            .eq([body_index]))
    .then_some(group)
}
