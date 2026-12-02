// SPDX-License-Identifier: Apache-2.0
//! Emboss projection.

use crate::design::face_resolve::resolved_face_group;
use crate::design::feature_project::scope_properties::emboss_length;
use crate::design::feature_project::scope_properties::emboss_parameter;
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::DesignParameter;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::CodecError;

pub(super) fn emboss_group<'a>(
    scope: &DesignParameterScope,
    groups: &'a [DesignConstructionOperandGroup],
    record_index: u32,
) -> Option<&'a DesignConstructionOperandGroup> {
    let mut matching = groups.iter().filter(|group| {
        native_stream(&group.id) == native_stream(&scope.id)
            && group.scope_record_index == scope.record_index
            && group.record_index == record_index
    });
    let group = matching.next()?;
    matching.next().is_none().then_some(group)
}

pub(super) fn project_emboss(
    scope: &DesignParameterScope,
    parameters: &[(u32, &DesignParameter)],
    groups: &[DesignConstructionOperandGroup],
    face_operands: &[DesignFaceOperand],
) -> Result<cadmpeg_ir::features::FeatureDefinition, CodecError> {
    use cadmpeg_ir::features::profiles::PlanarProfileRef;
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::surface_inputs::WrapMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let source_scope = scope.id.as_str();
    let construction = scope.emboss_construction();
    let profile_source = construction
        .and_then(|value| emboss_group(scope, groups, value.profile_group.value))
        .map_or_else(|| source_scope.to_owned(), |group| group.id.clone());
    let profile = PlanarProfileRef::Native(profile_source);
    let target = if let Some(group) =
        construction.and_then(|value| emboss_group(scope, groups, value.face_group.value))
    {
        resolved_face_group(group, face_operands)?
            .unwrap_or_else(|| FaceSelection::Native(group.id.clone()))
    } else {
        FaceSelection::Native(source_scope.to_owned())
    };
    let depth = emboss_parameter(scope, parameters, "Depth").and_then(emboss_length);
    let mode = depth
        .and_then(|signed| {
            cadmpeg_ir::scalar::PositiveLength::new(signed.get().abs()).map(|magnitude| {
                if signed.get() > 0.0 {
                    WrapMode::Emboss { depth: magnitude }
                } else {
                    WrapMode::Deboss { depth: magnitude }
                }
            })
        })
        .unwrap_or(WrapMode::Unresolved { depth });
    Ok(FeatureDefinition::Operation(FeatureOperation::Wrap {
        profile,
        face: target,
        mode,
    }))
}
