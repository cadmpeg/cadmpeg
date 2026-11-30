// SPDX-License-Identifier: Apache-2.0
//! The sketches that the features of the model bind.

use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    Feature, FeatureDefinition, FeatureOperation as Operation, SketchFeatureBinding,
};

use crate::classification::TreeNodeRole;
use crate::design_read::nodes::{Node, Profile, Role};
use crate::resolved_features::transforms::PRINCIPAL_COMPONENTS;

pub(crate) fn tree_node_role(role: TreeNodeRole) -> FeatureTreeNodeRole {
    match role {
        TreeNodeRole::Annotations => FeatureTreeNodeRole::Annotations,
        TreeNodeRole::AmbientLight => FeatureTreeNodeRole::AmbientLight,
        TreeNodeRole::Comments => FeatureTreeNodeRole::Comments,
        TreeNodeRole::DesignBinder => FeatureTreeNodeRole::DesignBinder,
        TreeNodeRole::Details => FeatureTreeNodeRole::Details,
        TreeNodeRole::DirectionalLight => FeatureTreeNodeRole::DirectionalLight,
        TreeNodeRole::Equations => FeatureTreeNodeRole::Equations,
        TreeNodeRole::ExplodedViews => FeatureTreeNodeRole::ExplodedViews,
        TreeNodeRole::Favorites => FeatureTreeNodeRole::Favorites,
        TreeNodeRole::FeatureFolder => FeatureTreeNodeRole::FeatureFolder,
        TreeNodeRole::History => FeatureTreeNodeRole::History,
        TreeNodeRole::LightsAndCameras => FeatureTreeNodeRole::LightsAndCameras,
        TreeNodeRole::Markups => FeatureTreeNodeRole::Markups,
        TreeNodeRole::Materials => FeatureTreeNodeRole::Materials,
        TreeNodeRole::ModelOrigin => FeatureTreeNodeRole::ModelOrigin,
        TreeNodeRole::Notes => FeatureTreeNodeRole::Notes,
        TreeNodeRole::PointLight => FeatureTreeNodeRole::PointLight,
        TreeNodeRole::SelectionSets => FeatureTreeNodeRole::SelectionSets,
        TreeNodeRole::Sensors => FeatureTreeNodeRole::Sensors,
        TreeNodeRole::SheetMetal => FeatureTreeNodeRole::SheetMetal,
        TreeNodeRole::SolidBodies => FeatureTreeNodeRole::SolidBodies,
        TreeNodeRole::SpotLight => FeatureTreeNodeRole::SpotLight,
        TreeNodeRole::SurfaceBodies => FeatureTreeNodeRole::SurfaceBodies,
        TreeNodeRole::Tables => FeatureTreeNodeRole::Tables,
    }
}

/// Binds the features of `features` to the sketches of their `nodes`.
pub(crate) fn bind(features: &mut [Feature], nodes: &[Node]) {
    let nodes = nodes
        .iter()
        .map(|node| (&node.id, node))
        .collect::<std::collections::HashMap<_, _>>();
    for feature in features {
        let Some(node) = nodes.get(&feature.id) else {
            continue;
        };
        feature.dependencies.extend(node.references.iter().cloned());
        if let Some((_, coordinates)) = PRINCIPAL_COMPONENTS
            .into_iter()
            .find(|(plane, _)| Some(*plane) == node.component)
        {
            feature.source_properties.insert(
                cadmpeg_core::nonblank_literal!("MarkerCoordinateSystem"),
                coordinates.to_owned(),
            );
        }
        let operation = match &node.role {
            Role::Sketch(Some(sketch)) => Operation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.clone())),
            },
            Role::Dissected(_) => Operation::TreeNode {
                role: FeatureTreeNodeRole::DissectedProfile,
                children: TreeChildren::default(),
            },
            Role::SpatialSketch(sketch) => Operation::SpatialSketch {
                sketch: sketch.clone(),
            },
            Role::Block(sketch) => Operation::SketchBlockDefinition {
                sketch: sketch.clone(),
            },
            Role::Extrude(Profile::Sketch(sketch)) => {
                feature.evaluation.edit(|definition, _| {
                    if let FeatureDefinition::Operation(Operation::Extrude { profile, .. }) =
                        definition
                    {
                        *profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.clone()));
                    }
                });
                continue;
            }
            Role::Sweep {
                profile: Profile::Sketch(sketch),
                ..
            } => {
                feature.evaluation.edit(|definition, _| {
                    if let FeatureDefinition::Operation(Operation::Sweep { shape, .. }) = definition
                    {
                        shape.set_referenced_profile(sketch.clone().into());
                    }
                });
                continue;
            }
            Role::Sketch(None) => {
                feature.evaluation.edit(|definition, _| {
                    if let FeatureDefinition::Operation(Operation::Sketch { sketch }) = definition {
                        if sketch.id().is_some() {
                            *sketch = SketchFeatureBinding::Planar(None);
                        }
                    }
                });
                continue;
            }
            Role::Instance { .. }
            | Role::Plane(_)
            | Role::Extrude(_)
            | Role::Revolve(_)
            | Role::Sweep { .. }
            | Role::LinearPattern
            | Role::Other => continue,
        };
        feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(operation));
    }
}
