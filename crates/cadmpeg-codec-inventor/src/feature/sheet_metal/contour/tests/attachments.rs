// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::PmDcFeatureReferenceFamily as Family;
use crate::test_support::sheet_metal::{list, property};
use crate::test_support::split::index_list;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::Point3;

fn edge_item(sources: &[u32]) -> Kind {
    Kind::EdgeItem {
        index_references: index_list(sources),
        index_reference_value: -1,
        value: 0,
    }
}

fn attached() -> ContourFixture {
    let mut fixture = ContourFixture::new();
    fixture.plate = feature(
        100,
        &[1, 2, 3, 50, 5, 0, 0, 6, 7, 8, 9, 10, 121, 12, 0, 13, 14],
    );
    fixture.properties.extend([
        property(
            121,
            &Kind::References {
                family: Family::SheetMetalAttachmentSelections,
                items: list(&[122, 125]),
            },
        ),
        property(
            122,
            &Kind::SheetMetal {
                definition: SheetMetalProperty::EdgeSelection {
                    edges: reference(123),
                },
            },
        ),
        property(
            123,
            &Kind::References {
                family: Family::EdgeCollection,
                items: list(&[124]),
            },
        ),
        property(124, &edge_item(&[903, 901])),
        property(
            125,
            &Kind::SheetMetal {
                definition: SheetMetalProperty::EdgeSelection {
                    edges: reference(126),
                },
            },
        ),
        property(
            126,
            &Kind::References {
                family: Family::EdgeCollection,
                items: list(&[127, 128]),
            },
        ),
        property(127, &edge_item(&[902])),
        property(128, &edge_item(&[904])),
    ]);
    fixture
}

fn resolved(item: PmDcReference, source: u32) -> Option<i64> {
    match (item.index(), source) {
        (124, 903) => Some(43),
        (124, 901) => Some(41),
        (127, 902) => Some(42),
        (128, 904) => Some(44),
        _ => None,
    }
}

fn read(fixture: &ContourFixture) -> Option<AttachmentEdges> {
    attachment_edges(&fixture.plate, |r| fixture.property(r), resolved)
}

#[test]
fn native_contour_retains_unique_item_matched_brep_revisions() {
    use crate::feature::edge_selection::{
        geometry::EdgeGeometry,
        historical::{EdgeKey, SelectedEdge},
    };
    use cadmpeg_ir::scalar::FinitePoint3;

    context_run(|ctx| {
        for invalid in [None, Some("item"), Some("owners")] {
            let fixture = attached();
            let expected = read(&fixture).expect("attachment");
            let mut inventory = FeatureInventory {
                features: vec![fixture.plate],
                properties: fixture.properties,
                sheet_metal_flanges: vec![flange(
                    crate::feature::sheet_metal::flange::CONTOUR_TYPE,
                )],
                ..Default::default()
            };
            for edge in &expected.edges {
                let point = |x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("point");
                inventory.edge_inputs.historical.insert(
                    (
                        "fixture".to_owned(),
                        EdgeKey {
                            item: if invalid == Some("item") {
                                0
                            } else {
                                edge.item.record_ordinal().expect("item")
                            },
                            source: edge.selector_source,
                        },
                    ),
                    SelectedEdge {
                        owner: edge.entity_index,
                        owners: if invalid == Some("owners") { 2 } else { 1 },
                        geometry: EdgeGeometry {
                            start: point(0.0),
                            end: point(1.0),
                            interior: point(0.5),
                            tangent: UnitVector3::X_AXIS,
                        },
                        faces: None,
                        qualifier_assumed: false,
                        fitted: false,
                    },
                );
            }
            let mut resolved = std::collections::HashMap::new();
            if let Some(decoded) = attachment_edges(
                &inventory.features[0],
                |reference| {
                    inventory.properties.iter().find(|property| {
                        property.identity.record_ordinal
                            == reference.record_ordinal().expect("property")
                    })
                },
                |item, source| {
                    let key = EdgeKey::new(item, source)?;
                    attachment::selected_owner(
                        inventory
                            .edge_inputs
                            .historical
                            .get(&("fixture".to_owned(), key))?,
                    )
                },
            ) {
                resolved.insert(("fixture".to_owned(), 100), decoded);
            }
            retain_attachments(ctx, &mut inventory, &resolved).expect("native edges");
            let retained = inventory.sheet_metal_flanges[0].attachment_edges.as_ref();
            if invalid.is_none() {
                assert_eq!(retained, Some(&expected));
                let wire =
                    json::to_value(&inventory.sheet_metal_flanges[0]).expect("native contour");
                let decoded: Flange = json::from_value(wire).expect("native contour read");
                assert_eq!(decoded.attachment_edges.as_ref(), Some(&expected));
            } else {
                assert_eq!(retained, None);
            }
        }
    });
}
