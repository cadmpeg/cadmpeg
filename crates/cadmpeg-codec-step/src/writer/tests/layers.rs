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
        visible: Some(false),
        ..PresentationLayer::new(parent.clone(), "parent".into())
    });
    ir.model.presentation_layers.push(PresentationLayer {
        parent: Some(parent),
        items: std::collections::BTreeSet::from([PresentationItem::Body { body }.into()]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#child").expect("identity grammar"),
            "child".into(),
        )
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
        items: std::collections::BTreeSet::from([
            PresentationItem::Body { body }.into(),
            cloud("a").into(),
            cloud("b").into(),
            source.into(),
        ]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#scan").expect("identity grammar"),
            "scan".into(),
        )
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
    use cadmpeg_ir::ids::TessellationId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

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
        visible: Some(false),
        items: std::collections::BTreeSet::from([PresentationItem::Tessellation {
            tessellation: id,
        }
        .into()]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#mesh").expect("identity grammar"),
            "mesh".into(),
        )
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
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::ExternalDocument;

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
        item.path = Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(id))]));
        items.insert(item);
    }
    ir.model.product_definitions = vec![part, root];
    ir.model.presentation_layers.push(PresentationLayer {
        items,
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#marks").expect("identity grammar"),
            "marks".into(),
        )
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

/// A face placed on a hidden layer for only one of two occurrences hides only
/// that copy after export and reimport, keeping layer membership and effective
/// visibility independent of color overrides.
#[test]
fn a_hidden_layer_on_one_occurrence_keeps_the_other_copy_visible() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{
        AppearanceBindingId, AppearanceId, LayerId, OccurrenceId, ProductDefinitionId,
    };
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::provenance::ExternalDocument;
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::topology::Color;
    use cadmpeg_ir::transform::Transform;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let face = ir.geometry.faces[0].id.clone();
    let definition = |key: &str| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{key}")).expect("identity")
    };
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.label = Some("part".into());
    part.bodies = vec![body.clone()];
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.label = Some("root".into());
    let occ_one = OccurrenceId::mint("test:model:occurrence#one").expect("identity");
    let occ_two = OccurrenceId::mint("test:model:occurrence#two").expect("identity");
    for (id, name, x) in [(&occ_one, "one", 0.0), (&occ_two, "two", 50.0)] {
        let mut rows = Transform::identity().affine_rows();
        rows[0][3] = x;
        let placement = Transform::affine(rows).expect("finite");
        root.occurrences.push(id.clone());
        ir.model.occurrences.push(Occurrence {
            name: Some(name.into()),
            ..Occurrence::new(id.clone(), definition("part"), Some(placement))
        });
    }
    ir.model.product_definitions = vec![part, root];

    // Put only `one`'s face on a hidden layer.
    let mut item = InstanceTarget::new(PresentationItem::Face { face });
    item.path = Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
        occ_one,
    ))]));
    ir.model.presentation_layers.push(PresentationLayer {
        visible: Some(false),
        items: std::collections::BTreeSet::from([item]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#marks").expect("identity grammar"),
            "marks".into(),
        )
    });

    // Give the other copy a color override to verify independence.
    let red_id = AppearanceId::mint("test:model:appearance#red").expect("identity");
    ir.model.appearances.push(Appearance {
        name: Some("occ red".into()),
        base_color: Some(Color::new(1.0, 0.0, 0.0, 1.0).expect("color")),
        ..Appearance::new(red_id.clone())
    });
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        AppearanceBindingId::mint("test:model:binding#two-red").expect("identity"),
        InstanceTarget {
            entity: AppearanceTarget::Body(body),
            path: Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                occ_two,
            ))])),
            state: None,
        },
        red_id,
    ));

    for schema in [StepSchema::Ap214, StepSchema::Ap242Edition3] {
        let (text, report) = written_step(&ir, schema);
        assert!(
            report.losses.is_empty(),
            "{schema:?}: unexpected losses: {:#?}",
            report.losses
        );
        let decoded = decode_source(text);
        let dec = decoded.ir();
        let dec_one = dec
            .model
            .occurrences
            .iter()
            .find(|occ| occ.name.as_deref() == Some("one"))
            .expect("decoded one");
        let dec_two = dec
            .model
            .occurrences
            .iter()
            .find(|occ| occ.name.as_deref() == Some("two"))
            .expect("decoded two");
        let path_one = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(dec_one.id.clone()))]);
        let path_two = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(dec_two.id.clone()))]);

        let layer = dec
            .model
            .presentation_layers
            .iter()
            .find(|layer| layer.name == "marks")
            .expect("decoded layer");
        assert_eq!(layer.visible, Some(false));
        assert_eq!(layer.items.len(), 1, "{:#?}", layer.items);
        let only = layer.items.iter().next().expect("layer item");
        assert_eq!(only.path.as_ref(), Some(&path_one));
        let PresentationItem::Face { face: dec_face } = &only.entity else {
            panic!("expected face item, got {only:?}");
        };

        assert!(
            !dec.effective_visibility(&InstanceTarget {
                entity: AppearanceTarget::Face(dec_face.clone()),
                path: Some(path_one),
                state: None,
            })
            .expect("visibility one"),
            "{schema:?}: copy one should be hidden by layer"
        );
        assert!(
            dec.effective_visibility(&InstanceTarget {
                entity: AppearanceTarget::Face(dec_face.clone()),
                path: Some(path_two.clone()),
                state: None,
            })
            .expect("visibility two"),
            "{schema:?}: copy two must stay visible"
        );

        // Color override remains solely on copy two and unaffected by the layer.
        assert_eq!(
            dec.model.appearance_bindings.len(),
            1,
            "{schema:?}: NULL_STYLE layer CDORSI must not mint appearance bindings"
        );
        assert_eq!(
            dec.model.appearance_bindings[0].target.path.as_ref(),
            Some(&path_two)
        );
    }
}

/// On AP203 edition 1, where `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM` is
/// unavailable, a single-occurrence layer item widens and reports its path.
#[test]
fn a_layer_item_of_one_occurrence_on_ap203e1_widens_and_names_the_path() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{LayerId, OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::provenance::ExternalDocument;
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
    let occ_one = OccurrenceId::mint("test:model:occurrence#one").expect("identity");
    let occ_two = OccurrenceId::mint("test:model:occurrence#two").expect("identity");
    for (id, x) in [(&occ_one, 0.0), (&occ_two, 50.0)] {
        let mut rows = Transform::identity().affine_rows();
        rows[0][3] = x;
        let placement = Transform::affine(rows).expect("finite");
        root.occurrences.push(id.clone());
        ir.model.occurrences.push(Occurrence::new(
            id.clone(),
            definition("part"),
            Some(placement),
        ));
    }
    ir.model.product_definitions = vec![part, root];
    let mut item = InstanceTarget::new(PresentationItem::Face { face });
    item.path = Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
        occ_one,
    ))]));
    ir.model.presentation_layers.push(PresentationLayer {
        items: std::collections::BTreeSet::from([item]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#marks").expect("identity grammar"),
            "marks".into(),
        )
    });

    let (_, report) = written_step(&ir, StepSchema::Ap203Edition1);
    let widened = report
        .losses
        .iter()
        .find(|loss| loss.code == StepLossCode::LayerItemInstanceWidened.kind())
        .expect("widened loss on AP203e1");
    assert!(
        widened.message.contains("test:model:occurrence#one"),
        "expected affected path in loss message: {}",
        widened.message
    );
}
