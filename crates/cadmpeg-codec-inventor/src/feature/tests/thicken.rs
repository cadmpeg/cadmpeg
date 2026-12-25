// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature as owner;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::Operation;
use crate::feature::result::FeatureResult;

struct Fixture {
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    parameters: Vec<crate::design::PmDcParameter>,
    neutral: Vec<ReadParameter>,
    inventory: owner::FeatureInventory,
}

fn fixture() -> Fixture {
    let mut payload = (*raw_parameter(20)).clone();
    payload.model_value = cadmpeg_ir::scalar::FiniteReal::new(0.2).expect("synthetic length");
    let raw = Located::new(
        payload,
        crate::record_identity::RecordTypeId::try_from(
            "264d8790d011f8d10008cabc0663dc09".to_owned(),
        )
        .expect("parameter type"),
        segment(),
        20,
    );
    let control = raw_parameter(21);
    let value = ParameterValue::Length(Length::new(2.0).expect("synthetic thickness"));
    let mut properties = vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::SelectionList,
                items: reference_list(&[30, 31]),
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 3,
            },
        ),
    ];
    for (ordinal, flag) in [
        (3, true),
        (4, false),
        (5, false),
        (6, false),
        (7, false),
        (8, true),
        (9, false),
    ] {
        properties.push(test_property(
            ordinal,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: flag,
            },
        ));
    }
    properties.push(test_property(
        10,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items: reference_list(&[12, 13]),
        },
    ));
    properties.push(test_property(
        11,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: reference(40),
        },
    ));
    properties.push(test_property(
        12,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: reference(41),
        },
    ));
    properties.push(test_property(
        13,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            items: reference_list(&[]),
        },
    ));
    let neutral = vec![
        neutral_parameter(&raw, value),
        neutral_parameter(
            &control,
            ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::ZERO),
        ),
    ];
    let parameters = vec![raw, control];
    let source = test_feature(
        100,
        18,
        &[
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (6, 20),
            (7, 6),
            (9, 13),
            (10, 7),
            (12, 21),
            (13, 22),
            (14, 23),
            (15, 10),
            (16, 8),
            (17, 9),
        ],
    );
    let inventory = owner::FeatureInventory {
        edge_inputs: crate::feature::edge_selection::EdgeInventory::default(),
        record_types: [(
            segment(),
            [
                (22, Some("4c40b0a3ac4b9504e719b28a70e0e818".to_owned())),
                (23, Some("c11c7b63ea4d840b68b76e8c67bcbc48".to_owned())),
                (29, Some("00000000000000000000000000000001".to_owned())),
                (30, Some("00000000000000000000000000000001".to_owned())),
            ]
            .into_iter()
            .collect(),
        )]
        .into_iter()
        .collect(),
        features: Vec::new(),
        pattern_features: Vec::new(),
        pattern_operands: crate::feature::pattern::Operands::default(),
        terminators: Vec::new(),
        dimensions: Vec::new(),
        properties: Vec::new(),
        labels: Vec::new(),
        entity_style_links: Vec::new(),
        kernel_entity_links: Vec::new(),
        work_planes: Vec::new(),
        issues: Vec::new(),
        ..Default::default()
    };
    Fixture {
        source,
        properties,
        parameters,
        neutral,
        inventory,
    }
}

impl Fixture {
    fn project(
        &self,
        policy: DecodePolicy,
    ) -> Option<Result<(Operation, FeatureResult), CodecError>> {
        let index = test_projection_index(
            &self.properties,
            &self.parameters,
            &self.neutral,
            &[],
            &[],
            &[],
            &[],
            &[],
        );
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        owner::project_thicken(&ctx, &self.source, &index, &self.inventory).map(|result| {
            let result = result?;
            let operation = index
                .operations
                .borrow()
                .get(&self.source.id())
                .cloned()
                .expect("thicken operation");
            Ok((operation, result))
        })
    }
}

#[test]
fn thicken_native_and_partial_definitions_emit_the_pinned_operand_loss() {
    let source = fixture().source;
    let label = test_label(100, 4, owner::THICKEN_CLASS_ID, &[]);
    let native = Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node");
    let mut partial = native.clone();
    partial.record.push_str("-partial");
    let (operation, _) = fixture()
        .project(DecodePolicy::service())
        .expect("candidate")
        .expect("partial projection");
    let operations = BTreeMap::from([(partial.record.clone(), operation)]);
    for nodes in [
        vec![native.clone()],
        vec![partial.clone()],
        vec![native.clone(), partial],
    ] {
        let losses = owner::thicken_operand_losses(Nodes {
            nodes: &nodes,
            operations: &operations,
        });
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::InventorLossCode::FeatureThickenOperandsNative.kind()
        );
        assert_eq!(losses[0].code.namespace(), "inventor");
        assert_eq!(
            losses[0].code.local_code(),
            "feature.thicken-operands-native"
        );
        assert!(losses[0].message.starts_with(&nodes.len().to_string()));
    }
    let mut other = native;
    other.kind = NodeKind::Feature("Other".into());
    assert!(owner::thicken_operand_losses(Nodes {
        nodes: &[other],
        operations: &operations
    })
    .is_empty());
    assert!(owner::thicken_operand_losses(Nodes {
        nodes: &[],
        operations: &operations
    })
    .is_empty());
}
