// SPDX-License-Identifier: Apache-2.0
//! Presentation layers and their model-item membership.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ids::{
    BodyId, CurveId, EdgeId, FaceId, Identity, LayerId, OccurrenceId, PmiId, PointCloudId, PointId,
    ProductDefinitionId, SurfaceId, VertexId,
};

/// A model or presentation object assigned to a layer.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum PresentationItem {
    /// Shape body.
    Body {
        /// Assigned body.
        body: BodyId,
    },
    /// Topological face.
    Face {
        /// Assigned face.
        face: FaceId,
    },
    /// Topological edge.
    Edge {
        /// Assigned edge.
        edge: EdgeId,
    },
    /// Topological vertex.
    Vertex {
        /// Assigned vertex.
        vertex: VertexId,
    },
    /// Point carrier.
    Point {
        /// Assigned point.
        point: PointId,
    },
    /// Curve carrier.
    Curve {
        /// Assigned curve.
        curve: CurveId,
    },
    /// Surface carrier.
    Surface {
        /// Assigned surface.
        surface: SurfaceId,
    },
    /// Product prototype.
    Product {
        /// Assigned product.
        product: ProductDefinitionId,
    },
    /// Product occurrence.
    Occurrence {
        /// Assigned occurrence.
        occurrence: OccurrenceId,
    },
    /// PMI annotation.
    Pmi {
        /// Assigned PMI annotation.
        annotation: PmiId,
    },
    /// Tessellation identity.
    Tessellation {
        /// Assigned tessellation identity.
        tessellation: crate::ids::TessellationId,
    },
    /// Point cloud.
    PointCloud {
        /// Assigned point cloud.
        point_cloud: PointCloudId,
    },
    /// Source item whose neutral target type is not modeled.
    Source {
        /// Stable source item identity.
        #[serde(deserialize_with = "deserialize_source_id")]
        source_id: cadmpeg_core::text::NonBlankString,
    },
}

/// One presentation layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct PresentationLayer {
    /// Stable layer identity.
    pub id: LayerId,
    /// Layer name.
    pub name: String,
    /// The layer this layer is a sublayer of. A hidden layer hides the items
    /// of the layers below it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parent"
    )]
    pub parent: Option<LayerId>,
    /// Optional layer description.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub description: Option<String>,
    /// Explicit layer visibility; `false` means the layer is hidden.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// Assigned items, each in the placed instance and the state that hold
    /// it.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeSet<crate::references::InstanceTarget<PresentationItem>>")
    )]
    pub items: BTreeSet<crate::references::InstanceTarget<PresentationItem>>,
    /// Identifier of the full-fidelity source record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(PresentationLayer, PresentationLayer);

impl PresentationLayer {
    pub(crate) fn each_item_mut(
        &mut self,
        mut change: impl FnMut(&mut crate::references::InstanceTarget<PresentationItem>),
    ) {
        self.items = std::mem::take(&mut self.items)
            .into_iter()
            .map(|mut item| {
                change(&mut item);
                item
            })
            .collect();
    }
}

cadmpeg_core::named_optional_field!(deserialize_parent, LayerId, "parent");

/// The layers that are hidden, each by its own `visible` or by that of a
/// layer above it through `parent` (§8). A walk ends at a parent the
/// document does not hold, and a parent cycle is the set of layers on it.
#[must_use]
pub fn hidden_layers(layers: &[PresentationLayer]) -> HashSet<&LayerId> {
    let by_id = crate::identity_hash::first_by(layers, |layer| &layer.id, |_, layer| layer);
    let mut known: HashMap<&LayerId, bool> = HashMap::new();
    for layer in layers {
        let mut chain: Vec<&PresentationLayer> = Vec::new();
        let mut on_chain: HashMap<&LayerId, usize> = HashMap::new();
        let mut above = None;
        let mut next = Some(layer);
        while let Some(current) = next {
            if let Some(&hidden) = known.get(&current.id) {
                above = Some(hidden);
                break;
            }
            if let Some(&start) = on_chain.get(&current.id) {
                let cycle = chain.split_off(start);
                let hidden = cycle.iter().any(|held| held.visible == Some(false));
                for held in cycle {
                    known.insert(&held.id, hidden);
                }
                above = Some(hidden);
                break;
            }
            on_chain.insert(&current.id, chain.len());
            chain.push(current);
            next = current
                .parent
                .as_ref()
                .and_then(|parent| by_id.get(parent).copied());
        }
        let mut hidden = above.unwrap_or(false);
        for held in chain.into_iter().rev() {
            hidden |= held.visible == Some(false);
            known.insert(&held.id, hidden);
        }
    }
    known
        .into_iter()
        .filter_map(|(id, hidden)| hidden.then_some(id))
        .collect()
}

crate::units::named_field!(
    deserialize_source_id,
    cadmpeg_core::text::NonBlankString,
    "source_id"
);

impl crate::nodes::Entity for PresentationItem {
    fn topology(&self) -> Option<(&str, &str)> {
        match self {
            Self::Body { body } => Some(("bodies", body.as_str())),
            Self::Face { face } => Some(("faces", face.as_str())),
            Self::Edge { edge } => Some(("edges", edge.as_str())),
            Self::Vertex { vertex } => Some(("vertices", vertex.as_str())),
            Self::Point { point } => Some(("points", point.as_str())),
            Self::Curve { curve } => Some(("curves", curve.as_str())),
            Self::Surface { surface } => Some(("surfaces", surface.as_str())),
            Self::Product { .. }
            | Self::Occurrence { .. }
            | Self::Pmi { .. }
            | Self::Tessellation { .. }
            | Self::PointCloud { .. }
            | Self::Source { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PresentationItem;
    use crate::ids::LayerId;
    use crate::test_support::presentation::layer;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_hidden_layer_hides_the_layers_below_it() {
        let layers = vec![
            layer("grandchild", Some("child"), None),
            layer("child", Some("root"), Some(true)),
            layer("root", None, Some(false)),
            layer("orphan", Some("absent"), None),
            layer("a", Some("b"), None),
            layer("b", Some("a"), Some(false)),
            layer("c", Some("d"), None),
            layer("d", Some("c"), None),
            layer("below-cycle", Some("a"), Some(true)),
        ];
        let mut hidden: Vec<&str> = super::hidden_layers(&layers)
            .into_iter()
            .map(LayerId::as_str)
            .collect();
        hidden.sort_unstable();
        assert_eq!(
            hidden,
            [
                "test:presentation:layer#a",
                "test:presentation:layer#b",
                "test:presentation:layer#below-cycle",
                "test:presentation:layer#child",
                "test:presentation:layer#grandchild",
                "test:presentation:layer#root",
            ]
        );
    }

    #[test]
    fn source_identity_admission_preserves_nonempty_wire() {
        let wire = cadmpeg_core::json!({"kind": "source", "source_id": "#42"});
        let value: PresentationItem = json::from_value(wire.clone()).expect("nonempty source_id");
        assert_eq!(json::to_value(value).expect("serialize"), wire);
        let error = json::from_value::<PresentationItem>(
            cadmpeg_core::json!({"kind": "source", "source_id": ""}),
        )
        .expect_err("empty source_id");
        assert!(error.to_string().contains("source_id"));
        assert!(cadmpeg_core::text::NonBlankString::new("").is_none());
    }
}

cadmpeg_core::named_optional_field!(deserialize_native_ref, Identity, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_description, String, "description");
