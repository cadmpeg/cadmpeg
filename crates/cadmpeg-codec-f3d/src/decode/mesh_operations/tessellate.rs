use super::Notes;
use crate::design::decode::mesh_operations::tessellate::OWNER_ROLES;
use crate::records::feature::mesh_tessellation::DesignMeshTessellation;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::Feature;

pub(in crate::decode) struct TessellateInputs<'a> {
    pub(in crate::decode) scopes: &'a [DesignParameterScope],
    pub(in crate::decode) owners: &'a [DesignParameterOwner],
    pub(in crate::decode) parameters: &'a [DesignParameter],
}

fn parameter_name<'a>(
    inputs: &TessellateInputs<'a>,
    scope: &DesignParameterScope,
    owner: u32,
) -> Option<&'a str> {
    let stream = crate::ids::native_stream(&scope.id);
    let owner = inputs.owners.iter().find(|candidate| {
        crate::ids::native_stream(candidate.id()) == stream
            && candidate.record_index() == owner
            && candidate.scope_record_index() == scope.record_index
    })?;
    inputs
        .parameters
        .iter()
        .find(|candidate| {
            crate::ids::native_stream(&candidate.id) == stream
                && candidate.record_index == owner.parameter_record_index()
        })
        .map(DesignParameter::name)
}

pub(in crate::decode) fn bind_features(
    features: &mut [Feature],
    inputs: &TessellateInputs<'_>,
    captured: &[(String, DesignMeshTessellation)],
) -> Result<(), CodecError> {
    for feature in features {
        if feature.source_tag.as_deref() != Some("MeshTessellate") {
            continue;
        }
        let Some(scope) = feature
            .native_ref
            .as_deref()
            .and_then(|id| inputs.scopes.iter().find(|scope| scope.id == id))
        else {
            continue;
        };
        let Some((_, parsed)) = captured.iter().find(|(id, _)| id == &scope.id) else {
            continue;
        };
        let mut notes = Notes {
            source: &scope.id,
            properties: Vec::new(),
        };
        for (role, owner) in OWNER_ROLES.iter().zip(parsed.owners) {
            let Some(owner) = owner else { continue };
            notes.property(format!("mesh-tessellate-owner:{role}"), owner);
            if let Some(name) = parameter_name(inputs, scope, owner) {
                notes.property(format!("mesh-tessellate-parameter:{role}"), name);
            }
        }
        if let Some(count) = parsed.operand_count {
            notes.property("mesh-tessellate-operand-count", count);
        }
        if let Some(refinement) = parsed.refinement {
            notes.property("mesh-tessellate-refinement", refinement);
        }
        for (ordinal, operand) in parsed.operands.iter().enumerate() {
            let Some(operand) = operand else { continue };
            notes.property(
                format!("mesh-tessellate-operand:{ordinal}"),
                operand.record_index,
            );
            if let Some(group) = operand.group {
                notes.property(format!("mesh-tessellate-group:{ordinal}"), group);
            }
            if let Some(body) = operand.body {
                notes.property(format!("mesh-tessellate-body:{ordinal}"), body);
            }
        }
        for (field, value) in &parsed.deviations {
            notes.property(format!("mesh-field:{field}"), value);
        }
        for (key, value) in notes.properties {
            let key = NonBlankString::new(key)
                .ok_or_else(|| CodecError::malformed("blank mesh tessellation property key"))?;
            feature.source_properties.insert(key, value);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
