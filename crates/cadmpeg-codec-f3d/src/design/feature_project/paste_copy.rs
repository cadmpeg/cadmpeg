// SPDX-License-Identifier: Apache-2.0
//! Project a paste of copies within one component as a body move, and a
//! paste into another component as inserted bodies.

use crate::design::stored_results::{cross_component_copies, same_component_copies};
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::math::Vector3;

/// A paste of copies within one component: a move with one copy and no
/// transform.
pub(super) fn same_component_paste_copy(
    scope: &DesignParameterScope,
    construction: &crate::records::feature::base_feature::DesignBaseFeatureConstruction,
    body_bindings: &[DesignBodyBinding],
) -> Option<(
    cadmpeg_ir::features::FeatureDefinition,
    Vec<cadmpeg_ir::ids::BodyId>,
)> {
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let (sources, copies) = same_component_copies(scope, construction, body_bindings)?;
    Some((
        FeatureDefinition::Operation(FeatureOperation::MoveBody {
            bodies: BodySelection::Resolved {
                bodies: cadmpeg_ir::features::selections::DistinctMembers::try_from(sources)
                    .ok()?,
                native: scope.id.clone(),
            },
            translation: cadmpeg_ir::features::geometry::FiniteVector3::new(Vector3::new(
                0.0, 0.0, 0.0,
            ))?,
            rotation: None,
            copies: 1,
        }),
        copies,
    ))
}

/// A paste into another component: the copies are the bodies that it inserts.
pub(super) fn cross_component_paste(
    scope: &DesignParameterScope,
    construction: &crate::records::feature::base_feature::DesignBaseFeatureConstruction,
    body_bindings: &[DesignBodyBinding],
) -> Option<(
    cadmpeg_ir::features::FeatureDefinition,
    Vec<cadmpeg_ir::ids::BodyId>,
)> {
    use cadmpeg_ir::features::selections::InsertedBodies;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let copies = cross_component_copies(scope, construction, body_bindings)?;
    Some((
        FeatureDefinition::Operation(FeatureOperation::InsertBodies {
            bodies: InsertedBodies::Resolved {
                native: scope.id.clone(),
            },
        }),
        copies,
    ))
}

/// The name of the timeline item of the paste object that owns `scope`: its
/// stored kind and family-local ordinal.
pub(crate) fn timeline_name(scope: &DesignParameterScope) -> Option<String> {
    let name = scope.base_feature_construction()?.owner_timeline_name()?;
    Some(format!("{}{}", name.kind.value, name.ordinal.value))
}

#[cfg(test)]
pub(crate) mod tests;
