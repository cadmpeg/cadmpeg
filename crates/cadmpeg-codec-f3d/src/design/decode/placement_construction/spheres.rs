use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::primitives::DesignSphereLocalFrameAssumption;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_ir::report::loss::LossNote;

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        if scope.kind() != DesignFeatureKind::SpherePrimitive {
            continue;
        }
        let id = scope.id.clone();
        let frame = match scope.payload() {
            DesignScopePayload::SpherePrimitive(Some(sphere)) => sphere
                .placement_record_index
                .and_then(|record| super::sole_record(scope, record, placements))
                .and_then(super::support_frame),
            _ => None,
        };
        let DesignScopePayloadMut::SpherePrimitive(Some(sphere)) = scope.payload_mut() else {
            continue;
        };
        let Some(reference) = sphere.placement_record_index else {
            continue;
        };
        match frame {
            Some((frame, assumed)) => {
                sphere.support_transform = Some(frame);
                if assumed {
                    losses.push(F3dLossCode::SpherePlacementFlagsAssumed.note(format!(
                        "Sphere {id} uses the stored solved placement despite unresolved placement flags (DR-552)."
                    )));
                }
            }
            None => {
                sphere.support_transform = None;
                losses.push(F3dLossCode::SpherePlacementFrameAssumed.note(format!(
                    "Sphere {id} applies an identity support frame because placement {reference} has no unique usable same-stream solved frame (DR-552)."
                )));
            }
        }
        if sphere.prefix_framing_assumed {
            losses.push(F3dLossCode::SpherePrefixFramingAssumed.note(format!(
                "Sphere {id} reads the one-byte-short typed prefix through its registered reference roles (DR-552)."
            )));
        }
        if let Some(assumption) = sphere.local_frame_assumption {
            let (code, reading) = match assumption {
                DesignSphereLocalFrameAssumption::Framing => (
                    F3dLossCode::SphereLocalMatrixFramingAssumed,
                    "uses the rigid local matrix despite an unresolved matrix marker",
                ),
                DesignSphereLocalFrameAssumption::Identity => (
                    F3dLossCode::SphereLocalFrameAssumed,
                    "uses an identity local frame because its pose is unreadable or ambiguous",
                ),
            };
            losses.push(code.note(format!("Sphere {id} {reading} (DR-552).")));
        }
        if sphere.diameter_owner_assumed {
            losses.push(F3dLossCode::SphereDiameterOwnerAssumed.note(format!(
                "Sphere {id} reads its referenced positive scalar as the diameter despite unresolved owner binding (DR-551)."
            )));
        }
        if sphere.diameter_source_assumed {
            losses.push(F3dLossCode::SphereDiameterSourceAssumed.note(format!(
                "Sphere {id} uses its evaluated diameter because its parameter source has no unique same-stream definition (DR-551)."
            )));
        }
    }
    losses
}

#[cfg(test)]
mod tests;
