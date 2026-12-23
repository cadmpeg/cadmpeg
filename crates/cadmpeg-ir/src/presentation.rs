// SPDX-License-Identifier: Apache-2.0
//! Presentation layers and their model-item membership.

use crate::appearance::AppearanceTarget;
use crate::attributes::AttributeTarget;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

// Named presentation layers and their model-item membership.

use crate::ids::{
    BodyId, CurveId, EdgeId, FaceId, Identity, IdentityKey, LayerId, OccurrenceId, PmiId,
    PointCloudId, PointId, ProductDefinitionId, SurfaceId, VertexId,
};

/// One carrier that no topology need use: a curve, a surface or a point.
#[derive(Debug, Clone)]
pub enum CarrierRef {
    /// A model-space curve.
    Curve(CurveId),
    /// A surface.
    Surface(SurfaceId),
    /// A point.
    Point(PointId),
}

impl CarrierRef {
    /// The identity key of the records stated about this carrier.
    #[must_use]
    pub fn key(&self) -> IdentityKey {
        match self {
            Self::Curve(id) => crate::identity_key!("curve.").then(id.key()),
            Self::Surface(id) => crate::identity_key!("surface.").then(id.key()),
            Self::Point(id) => crate::identity_key!("point.").then(id.key()),
        }
    }

    /// This carrier as the target of an appearance binding.
    #[must_use]
    pub fn appearance_target(&self) -> AppearanceTarget {
        match self {
            Self::Curve(id) => AppearanceTarget::Curve(id.clone()),
            Self::Surface(id) => AppearanceTarget::Surface(id.clone()),
            Self::Point(id) => AppearanceTarget::Point(id.clone()),
        }
    }

    /// This carrier as the target of a source attribute.
    #[must_use]
    pub fn attribute_target(&self) -> AttributeTarget {
        match self {
            Self::Curve(id) => AttributeTarget::Curve(id.clone()),
            Self::Surface(id) => AttributeTarget::Surface(id.clone()),
            Self::Point(id) => AttributeTarget::Point(id.clone()),
        }
    }

    /// This carrier as an item of a presentation layer.
    #[must_use]
    pub fn presentation_item(&self) -> PresentationItem {
        match self {
            Self::Curve(id) => PresentationItem::Curve { curve: id.clone() },
            Self::Surface(id) => PresentationItem::Surface {
                surface: id.clone(),
            },
            Self::Point(id) => PresentationItem::Point { point: id.clone() },
        }
    }
}

/// A model or presentation object assigned to a layer.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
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
        tessellation: crate::tessellation::TessellationId,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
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

impl PresentationLayer {
    /// Changes each item by `change`.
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
    let by_id: HashMap<&LayerId, &PresentationLayer> = layers
        .iter()
        .rev()
        .map(|layer| (&layer.id, layer))
        .collect();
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

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    use super::{PresentationItem, PresentationLayer};
    use crate::document::CadIr;
    use crate::ids::{FaceId, LayerId};
    use crate::report::check::Check;
    use crate::validate::validate_neutral;

    #[test]
    fn source_layer_items_validate_without_fabricated_geometry() {
        let mut ir = CadIr::empty();
        ir.model.presentation_layers.push(PresentationLayer {
            id: LayerId::mint("test:presentation:layer#construction").expect("valid identity"),
            name: "construction".into(),
            parent: None,
            description: None,
            visible: None,
            items: std::collections::BTreeSet::from([PresentationItem::Source {
                source_id: cadmpeg_core::nonblank_literal!("#{}", 42),
            }
            .into()]),
            native_ref: None,
        });

        crate::examples::add_document_root(&mut ir);
        assert!(validate_neutral(&ir)
            .expect("validate the neutral model")
            .is_ok());
    }

    #[test]
    fn empty_layer_name_is_valid() {
        let mut ir = CadIr::empty();
        ir.model.presentation_layers.push(PresentationLayer {
            id: LayerId::mint("test:presentation:layer#unnamed").expect("valid identity"),
            name: String::new(),
            parent: None,
            description: None,
            visible: None,
            items: std::collections::BTreeSet::from([PresentationItem::Source {
                source_id: cadmpeg_core::nonblank_literal!("#{}", 42),
            }
            .into()]),
            native_ref: None,
        });

        crate::examples::add_document_root(&mut ir);
        assert!(validate_neutral(&ir)
            .expect("validate the neutral model")
            .is_ok());
    }

    #[test]
    fn missing_typed_layer_item_is_invalid() {
        let mut ir = CadIr::empty();
        ir.model.presentation_layers.push(PresentationLayer {
            id: LayerId::mint("test:presentation:layer#missing").expect("valid identity"),
            name: "missing".into(),
            parent: None,
            description: None,
            visible: None,
            items: std::collections::BTreeSet::from([PresentationItem::Face {
                face: FaceId::mint("test:model:face#missing").expect("valid identity"),
            }
            .into()]),
            native_ref: None,
        });

        assert!(validate_neutral(&ir)
            .expect("validate the neutral model")
            .findings
            .iter()
            .any(|finding| finding.check == Check::Presentation));
    }

    fn layer(key: &str, parent: Option<&str>, visible: Option<bool>) -> PresentationLayer {
        let id = |key: &str| LayerId::mint(format!("test:presentation:layer#{key}")).unwrap();
        PresentationLayer {
            id: id(key),
            name: key.into(),
            parent: parent.map(id),
            description: None,
            visible,
            items: std::collections::BTreeSet::new(),
            native_ref: None,
        }
    }

    /// A layer is hidden by its own `visible` or by a layer above it; a
    /// missing parent ends the walk, and a cycle is hidden where one of its
    /// layers is.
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
    fn a_layer_parent_resolves() {
        let unresolved = |ir: &CadIr| {
            validate_neutral(ir)
                .expect("validate the neutral model")
                .findings
                .iter()
                .any(|finding| finding.message == "unresolved presentation-layer parent")
        };
        let mut ir = CadIr::empty();
        ir.model.presentation_layers = vec![layer("b", Some("a"), None)];
        assert!(unresolved(&ir));
        ir.model
            .presentation_layers
            .insert(0, layer("a", None, None));
        assert!(!unresolved(&ir));
    }

    #[test]
    fn layer_parents_form_no_cycle() {
        let on_cycle = |ir: &CadIr| {
            let mut layers: Vec<String> = validate_neutral(ir)
                .expect("validate the neutral model")
                .findings
                .into_iter()
                .filter(|finding| {
                    finding.severity == crate::report::Severity::Error
                        && finding.message
                            == "presentation layer is its own ancestor through `parent`"
                })
                .filter_map(|finding| finding.entity)
                .collect();
            layers.sort_unstable();
            layers
        };
        let mut ir = CadIr::empty();
        ir.model.presentation_layers = vec![
            layer("a", Some("c"), None),
            layer("b", Some("a"), None),
            layer("c", Some("b"), None),
            layer("d", Some("a"), None),
        ];
        assert_eq!(
            on_cycle(&ir),
            [
                "test:presentation:layer#a",
                "test:presentation:layer#b",
                "test:presentation:layer#c",
            ]
        );
        ir.model.presentation_layers[0].parent = None;
        assert!(on_cycle(&ir).is_empty());
        ir.model.presentation_layers[3].parent =
            Some(LayerId::mint("test:presentation:layer#d".to_owned()).unwrap());
        assert_eq!(on_cycle(&ir), ["test:presentation:layer#d"]);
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

// Each optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_native_ref, Identity, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_description, String, "description");

mod identity_rewrite;
