// SPDX-License-Identifier: Apache-2.0
//! STEP writer presentation-layer tests.

use cadmpeg_ir::examples::unit_cube;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

#[test]
fn a_sublayer_of_a_hidden_layer_is_written_hidden() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let parent = LayerId::mint("test:model:layer#parent").expect("identity grammar");
    ir.model.presentation_layers.push(PresentationLayer {
        id: parent.clone(),
        name: "parent".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::new(),
        native_ref: None,
    });
    ir.model.presentation_layers.push(PresentationLayer {
        id: LayerId::mint("test:model:layer#child").expect("identity grammar"),
        name: "child".into(),
        parent: Some(parent),
        description: None,
        visible: None,
        items: std::collections::BTreeSet::from([PresentationItem::Body { body }.into()]),
        native_ref: None,
    });

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::LayerHierarchyFlattened.kind()));
    let decoded = decode_source(text);
    let child = decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "child")
        .expect("decoded sublayer");
    assert_eq!(child.visible, Some(false));
    assert_eq!(child.parent, None);
}

/// A layer keeps the items that STEP has a record for. The loss names each of
/// the others by its kind and its identity.
#[test]
fn a_layer_item_without_a_carrier_is_named_by_its_kind() {
    use cadmpeg_ir::ids::{LayerId, PointCloudId};
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let cloud = |key: &str| PresentationItem::PointCloud {
        point_cloud: PointCloudId::mint(format!("test:model:point-cloud#{key}"))
            .expect("identity grammar"),
    };
    let source = PresentationItem::Source {
        source_id: cadmpeg_core::text::NonBlankString::new("block 7").expect("text"),
    };
    ir.model.presentation_layers.push(PresentationLayer {
        id: LayerId::mint("test:model:layer#scan").expect("identity grammar"),
        name: "scan".into(),
        parent: None,
        description: None,
        visible: None,
        items: std::collections::BTreeSet::from([
            PresentationItem::Body { body }.into(),
            cloud("a").into(),
            cloud("b").into(),
            source.into(),
        ]),
        native_ref: None,
    });

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::LayerItemWithoutCarrier.kind())
            .count(),
        1
    );
    let decoded = decode_source(text);
    let layers = &decoded.ir().model.presentation_layers;
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].name, "scan");
    let items = layers[0].items.iter().collect::<Vec<_>>();
    assert!(
        matches!(&items[..], [item] if matches!(item.entity, PresentationItem::Body { .. })),
        "{items:?}"
    );
}

/// A layer names the mesh of a body by the record that the reader takes as the
/// mesh, not by the tessellated solid that links it to the body.
#[test]
fn the_mesh_of_a_body_reads_back_on_its_layer() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let id = TessellationId::mint("synthetic:test:tessellation#mesh").expect("identity grammar");
    let mesh = TessellationMesh::from_list_lanes(
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 1, 2]],
        None,
    )
    .expect("a triangle");
    ir.model.tessellations.push(
        Tessellation::new(id.clone(), mesh, Vec::new())
            .expect("valid tessellation")
            .with_of(Meshed::Body {
                body,
                faces: Vec::new(),
            }),
    );
    ir.model.presentation_layers.push(PresentationLayer {
        id: LayerId::mint("test:model:layer#mesh").expect("identity grammar"),
        name: "mesh".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::from([PresentationItem::Tessellation {
            tessellation: id,
        }
        .into()]),
        native_ref: None,
    });
    let (text, _) = written_step(&ir, StepSchema::Ap242Edition3);
    let decoded = decode_source(text);
    let layer = &decoded.ir().model.presentation_layers[0];
    assert_eq!(layer.visible, Some(false));
    let items = layer.items.iter().collect::<Vec<_>>();
    let [item] = &items[..] else {
        panic!("{items:?}");
    };
    assert_eq!(
        item.entity,
        PresentationItem::Tessellation {
            tessellation: decoded.ir().model.tessellations[0].id.clone()
        }
    );
}

/// STEP assigns the record of an entity, which stands for the entity in each
/// instance. A face on a layer in both instances of its part is assigned once.
#[test]
fn a_layer_item_of_an_instance_is_written_for_its_definition() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{LayerId, OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::products::{
        ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
    };
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::transform::Transform;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let face = ir.geometry.faces[0].id.clone();
    let definition = |key: &str| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{key}")).expect("identity")
    };
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.label = Some("part".into());
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.label = Some("root".into());
    let mut items = std::collections::BTreeSet::new();
    for (name, x) in [("one", 0.0), ("two", 50.0)] {
        let id = OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("identity");
        let mut rows = Transform::identity().affine_rows();
        rows[0][3] = x;
        let placement = Transform::affine(rows).expect("finite");
        root.occurrences.push(id.clone());
        ir.model.occurrences.push(Occurrence::new(
            id.clone(),
            definition("part"),
            Some(placement),
        ));
        let mut item = InstanceTarget::new(PresentationItem::Face { face: face.clone() });
        item.path = Some(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(id),
            configuration: None,
        }]));
        items.insert(item);
    }
    ir.model.product_definitions = vec![part, root];
    ir.model.presentation_layers.push(PresentationLayer {
        id: LayerId::mint("test:model:layer#marks").expect("identity grammar"),
        name: "marks".into(),
        parent: None,
        description: None,
        visible: None,
        items,
        native_ref: None,
    });

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::LayerItemInstanceWidened.kind())
            .count(),
        1
    );
    let assigned = text
        .lines()
        .filter_map(|line| line.split_once("PRESENTATION_LAYER_ASSIGNMENT("))
        .map(|(_, parameters)| parameters.matches('#').count())
        .collect::<Vec<_>>();
    assert_eq!(assigned, [1], "{text}");
}
