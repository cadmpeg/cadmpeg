// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{Bend, ChamferSize, EdgeRead, FilletSet, InputEdge},
    Operation, Operations,
};
use cadmpeg_ir::scalar::PositiveLength;

mod ambiguity;

#[derive(Clone)]
pub(crate) struct Feature {
    node: Node,
    operation: Operation,
}

fn operations(features: &[Feature]) -> Operations {
    features
        .iter()
        .map(|feature| (feature.node.record.clone(), feature.operation.clone()))
        .collect()
}

/// Join native edge records and return the historical edge groups read.
fn project(
    ctx: &DecodeContext<'_>,
    features: &mut [Feature],
    inventory: &crate::feature::FeatureInventory,
) -> Result<Vec<Vec<InputEdge>>, CodecError> {
    let mut operations = operations(features);
    let nodes = features
        .iter()
        .map(|feature| feature.node.clone())
        .collect::<Vec<_>>();
    super::project(ctx, &nodes, &mut operations, inventory, None)?;
    let mut groups = Vec::new();
    for feature in features {
        feature.operation = operations.remove(&feature.node.record).expect("operation");
        for edge in feature.operation.edges() {
            if let EdgeRead::Historical { edges, .. } = edge {
                groups.push(edges.clone());
            }
        }
    }
    Ok(groups)
}

fn native_losses(features: &[Feature]) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    super::native_losses(&operations(features))
}
fn ambiguous_owner_losses(
    inventory: &crate::feature::FeatureInventory,
    features: &[Feature],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    super::ambiguous_owner_losses(inventory, &operations(features))
}
fn generator_losses(
    inventory: &crate::feature::FeatureInventory,
    features: &[Feature],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    super::generator_losses(inventory, &operations(features))
}
fn selections(feature: &Feature) -> Vec<&EdgeRead> {
    feature.operation.edges()
}

fn parse(payload: View<'_>, version: u8) -> Result<Option<StoredSelector>, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )?;
    super::parse(&ctx, payload, version)
}
use cadmpeg_asm::sab::Token;

fn selector_bytes(generators: &[u32], secondary: &[u32], version: u8) -> Vec<u8> {
    selector_bytes_with_form(generators, secondary, version, 5)
}

fn selector_bytes_with_form(
    generators: &[u32],
    secondary: &[u32],
    version: u8,
    form: u8,
) -> Vec<u8> {
    selector_bytes_with_words(generators, secondary, version, form, 2, 2)
}

fn selector_bytes_with_words(
    generators: &[u32],
    secondary: &[u32],
    version: u8,
    form: u8,
    topology: u32,
    naming: u32,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for word in [0_u32, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    if version >= 28 {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    for word in [0x8000_0003_u32, 9, u32::MAX] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, form]);
    for word in [0x8000_000a_u32, topology] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    if !matches!(version, 16 | 17 | 19..=21) {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    bytes.extend_from_slice(&naming.to_le_bytes());
    for values in [generators, secondary] {
        bytes.extend_from_slice(&8_u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
        bytes.extend_from_slice(
            &u32::try_from(values.len())
                .expect("small list")
                .to_le_bytes(),
        );
        if !values.is_empty() {
            bytes.extend_from_slice(&[8, 0, 0, 0]);
        }
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.push(0);
    for word in [0x8000_0008_u32, 0x8000_0004, 7] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[test]
fn secondary_names_are_distinct_nonzero_feature_sources_that_leave_the_join_unchanged() {
    for version in [17, 19, 23, 29] {
        let bytes = selector_bytes(&[31, 37], &[3, 5], version);
        let selector = parse(View::over_retained(&bytes), version)
            .expect("framed")
            .expect("direct");
        assert_eq!(selector.generators, [31, 37]);
        assert_eq!(selector.secondary, [3, 5]);
        assert_eq!((selector.source, selector.key), (9, 7));
        let known = std::collections::HashSet::from([3, 5, 9]);
        assert!(secondary_names_known(&selector, &known));
        // A name that is no feature source of the segment keeps the selector native.
        let known = std::collections::HashSet::from([3, 9]);
        assert!(!secondary_names_known(&selector, &known));
        let empty = selector_bytes(&[31, 37], &[], version);
        let selector = parse(View::over_retained(&empty), version)
            .expect("framed")
            .expect("direct");
        assert!(selector.secondary.is_empty());
        assert!(secondary_names_known(
            &selector,
            &std::collections::HashSet::new()
        ));
    }
}

#[test]
fn selector_forms_check_array_counts_secondary_names_and_suffix() {
    for version in [19, 23, 29] {
        for generators in [
            &[31][..],
            &[31, 37][..],
            &[31, 37, 41][..],
            &[31, 37, 41, 43][..],
        ] {
            let bytes = selector_bytes(generators, &[], version);
            let selector = parse(View::over_retained(&bytes), version)
                .expect("framed")
                .expect("direct");
            assert_eq!(selector.generators, generators);
            assert_eq!(selector.source, 9);
            assert_eq!(selector.key, 7);
            assert!(parse(View::over_retained(&bytes[..bytes.len() - 1]), version).is_err());
            let mut extra = bytes.clone();
            extra.push(0);
            assert!(parse(View::over_retained(&extra), version).is_err());
            for form in [0, 1, 6] {
                let changed = selector_bytes_with_form(generators, &[], version, form);
                assert!(parse(View::over_retained(&changed), version)
                    .expect("framed")
                    .is_none());
            }
        }
        for (generators, secondary) in [
            (&[][..], &[][..]),
            (&[31, 31], &[]),
            (&[0], &[]),
            (&[31, 37, 41], &[41]),
            (&[31, 37, 41, 31], &[]),
            (&[31, 37, 41, 43, 47], &[]),
            (&[31], &[0]),
            (&[31], &[31]),
            (&[31, 37], &[37]),
            (&[31], &[3, 3]),
        ] {
            assert!(parse(
                View::over_retained(&selector_bytes(generators, secondary, version)),
                version
            )
            .expect("framed refusal")
            .is_none());
        }
    }
}

fn record(index: usize, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn attribute(index: usize, owner: i64, schema: u32, family: &str, suffix: &[i64]) -> Record {
    let mut tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(owner),
    ];
    let name = if schema == 44 {
        let family = if family == "NMx_Matched_Entity" {
            "INV_NMX_MATCHED_ATTRIB"
        } else {
            "INV_NMX_GEN_TAG"
        };
        tokens.extend([Token::Str(family.into()), Token::Long(1), Token::Long(44)]);
        "ATTRIB_CUSTOM-attrib".into()
    } else {
        tokens.push(Token::Long(i64::from(schema)));
        format!("{family}-NamingMatching-attrib")
    };
    tokens.extend(suffix.iter().copied().map(Token::Long));
    record(index, &name, tokens)
}

fn records(schema: u32, generators: &[u32]) -> Vec<Record> {
    let mut generated = vec![i64::try_from(generators.len()).expect("count")];
    for generator in generators {
        generated.extend([i64::from(*generator), -1]);
    }
    generated.extend([3, 0, 18]);
    vec![
        record(
            1,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(1.0),
                Token::Ref(3),
                Token::Double(5.0),
                Token::Ref(-1),
                Token::Ref(6),
                Token::False,
            ],
        ),
        record(
            2,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(0),
                Token::Ref(4),
            ],
        ),
        record(
            3,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(1),
                Token::Ref(5),
            ],
        ),
        record(
            4,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([3.0, 0.0, 0.0]),
            ],
        ),
        record(
            5,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([11.0, 0.0, 0.0]),
            ],
        ),
        record(
            6,
            "straight",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([1.0, 0.0, 0.0]),
                Token::Vector3([2.0, 0.0, 0.0]),
            ],
        ),
        attribute(10, 1, schema, "NMx_Matched_Entity", &[1, 9, -1, 7, 0]),
        attribute(
            11,
            1,
            schema,
            "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
            &generated,
        ),
    ]
}

#[test]
fn each_generator_form_joins_one_stored_edge_with_signed_geometry() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for schema in [38, 40, 42, 43, 44] {
        for generators in [&[31][..], &[31, 37][..], &[31, 37, 41, 43][..]] {
            let bytes = selector_bytes(generators, &[], 29);
            let selector = parse(View::over_retained(&bytes), 29)
                .expect("framed")
                .expect("selector");
            let mut records = records(schema, generators);
            let edges = selected(&crate::native::test_ctx(), &records, &[selector], schema)
                .expect("no resource refusal");
            assert_eq!(edges[&9].owner, 1);
            assert_eq!(
                edges[&9].geometry.interior.as_raw(),
                &cadmpeg_ir::math::Point3::new(70.0, 0.0, 0.0)
            );
            records[0].tokens.with_mut(|edge_tokens| {
                edge_tokens[4] = Token::Double(-1.0);
                edge_tokens[6] = Token::Double(-5.0);
                edge_tokens[9] = Token::True;
            });
            let selector = parse(View::over_retained(&bytes), 29)
                .expect("framed")
                .expect("selector");
            let edges = selected(&crate::native::test_ctx(), &records, &[selector], schema)
                .expect("no resource refusal");
            assert_eq!(
                edges[&9].geometry.tangent.as_raw(),
                &cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0)
            );
            let (mut inventory, mut feature) = fixture(&ctx, false);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            inventory.edge_inputs.historical = edges
                .into_iter()
                .map(|(source, edge)| ((token.clone(), source), edge))
                .collect();
            let states = project(&ctx, std::slice::from_mut(&mut feature), &inventory)
                .expect("project selected revision");
            assert_eq!(states.len(), 1);
            assert_eq!(
                states[0][0].sample.tangent.as_raw(),
                &cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0)
            );
        }
    }
}

#[test]
fn a_matched_circle_arc_revision_supplies_its_historical_geometry() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for schema in [38, 44] {
        let mut records = records(schema, &[31, 37]);
        let half = std::f64::consts::FRAC_PI_2;
        records[0].tokens.with_mut(|edge| {
            edge[4] = Token::Double(0.0);
            edge[6] = Token::Double(half);
        });
        records[4].tokens.with_mut(|tokens| {
            tokens[3] = Token::Position([0.0, 3.0, 0.0]);
        });
        records[5] = record(
            6,
            "ellipse",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([3.0, 0.0, 0.0]),
                Token::Double(1.0),
                Token::False,
                Token::False,
            ],
        );
        let bytes = selector_bytes(&[31, 37], &[5], 29);
        let selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector");
        let edges = selected(&crate::native::test_ctx(), &records, &[selector], schema)
            .expect("no resource refusal");
        let edge = &edges[&9];
        assert_eq!(edge.owner, 1);
        let radius = 30.0 * std::f64::consts::FRAC_1_SQRT_2;
        let interior = edge.geometry.interior.as_raw();
        assert!((interior.x - radius).abs() < 1.0e-9 && (interior.y - radius).abs() < 1.0e-9);
        assert_eq!(
            edge.geometry.end.as_raw(),
            &cadmpeg_ir::math::Point3::new(0.0, 30.0, 0.0)
        );
        // The same edge on a carrier that ends elsewhere stays native.
        records[4].tokens.with_mut(|tokens| {
            tokens[3] = Token::Position([0.0, 2.0, 0.0]);
        });
        let selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector");
        assert!(
            selected(&crate::native::test_ctx(), &records, &[selector], schema)
                .expect("no resource refusal")
                .is_empty()
        );
    }
    drop(ctx);
}

#[test]
fn mismatched_keys_owners_schemas_and_non_line_revisions_stay_native() {
    for change in [0, 1, 4, 5, 7, 8] {
        let mut records = records(38, &[31, 37]);
        match change {
            0 => {
                records[6].tokens.with_mut(|tokens| {
                    tokens[9] = Token::Long(8);
                });
            }
            1 => records[0].name = "face".into(),
            3 => {
                records[7].tokens.with_mut(|tokens| {
                    tokens[7] = Token::Long(41);
                });
            }
            4 => {
                records[6].tokens.with_mut(|tokens| {
                    tokens[5] = Token::Long(40);
                });
            }
            5 => records[5].name = "ellipse".into(),
            8 => records[5].name = "intcurve".into(),
            6 => {
                records.pop();
            }
            _ => {
                let duplicate = records[0].clone();
                records.push(duplicate);
            }
        }
        let bytes = selector_bytes(&[31, 37], &[], 29);
        let selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector");
        assert!(
            selected(&crate::native::test_ctx(), &records, &[selector], 38)
                .expect("no resource refusal")
                .is_empty(),
            "control {change}"
        );
    }
    // A matched attribute on an owner of another kind does not poison the
    // edge join.
    let mut records = records(38, &[31, 37]);
    records.push(attribute(
        12,
        2,
        38,
        "NMx_Matched_Entity",
        &[1, 9, -1, 7, 0],
    ));
    let bytes = selector_bytes(&[31, 37], &[], 29);
    let selector = parse(View::over_retained(&bytes), 29)
        .expect("framed")
        .expect("selector");
    let edges = selected(&crate::native::test_ctx(), &records, &[selector], 38)
        .expect("no resource refusal");
    assert_eq!(edges[&9].owner, 1);
    assert!(!edges[&9].qualifier_assumed);
}

pub(crate) fn fixture(
    _ctx: &DecodeContext<'_>,
    chamfer: bool,
) -> (crate::feature::FeatureInventory, Feature) {
    let (original_source, mut properties) = if chamfer {
        crate::feature::chamfer::tests::fixture(0)
    } else {
        crate::feature::fillet::tests::fixture()
    };
    let control_slots: &[(usize, bool)] = if chamfer {
        &[(6, true), (9, true)]
    } else {
        &[(2, true), (3, true), (4, true), (5, true), (8, false)]
    };
    let mut slots = original_source
        .properties
        .references()
        .iter()
        .enumerate()
        .filter_map(|(slot, reference)| Some((slot, reference.record_ordinal()?)))
        .collect::<Vec<_>>();
    for (position, (slot, value)) in control_slots.iter().enumerate() {
        let ordinal = 80 + u32::try_from(position).expect("control ordinal");
        slots.retain(|(previous, _)| previous != slot);
        slots.push((*slot, ordinal));
        properties.push(crate::feature::tests::test_property(
            ordinal,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: *value,
            },
        ));
    }
    let source = crate::feature::tests::test_feature(
        original_source.identity.record_ordinal,
        original_source.properties.references().len(),
        &slots,
    );
    let label = crate::feature::fillet::tests::label(chamfer);
    let node = Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node");
    let native = properties[if chamfer { 0 } else { 3 }].id();
    let distance = PositiveLength::new(2.0).expect("distance");
    let operation = if chamfer {
        Operation::Chamfer {
            edges: EdgeRead::Native(native),
            size: ChamferSize::Distance(distance),
            flip: true,
        }
    } else {
        Operation::Fillet {
            sets: vec![FilletSet {
                edges: EdgeRead::Native(native),
                radius: distance,
            }],
        }
    };
    let feature = Feature { node, operation };
    let item = properties[if chamfer { 1 } else { 6 }]
        .identity
        .record_ordinal;
    let sample = EdgeGeometry {
        start: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
            .expect("point"),
        end: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0))
            .expect("point"),
        interior: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1.0, 0.0, 0.0,
        ))
        .expect("point"),
        tangent: cadmpeg_ir::units::UnitVector3::X_AXIS,
    };
    let mut inventory = crate::feature::FeatureInventory {
        features: vec![source],
        properties,
        labels: vec![label],
        ..crate::feature::FeatureInventory::default()
    };
    inventory.edge_inputs.historical.insert(
        (
            inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned(),
            9,
        ),
        SelectedEdge {
            owners: 1,
            generators: 1,
            secondary: 0,
            owner: 1,
            item,
            geometry: sample,
            faces: None,
            qualifier_assumed: false,
            fitted: false,
        },
    );
    (inventory, feature)
}

#[test]
fn historical_projection_is_atomic_and_pins_each_unresolved_selection_loss() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for chamfer in [false, true] {
        for change in 0..5 {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            match change {
                1 => inventory.edge_inputs.historical.clear(),
                2 => {
                    inventory
                        .edge_inputs
                        .historical
                        .values_mut()
                        .next()
                        .expect("sample")
                        .item = 100;
                }
                3 => {
                    let item = &mut inventory.properties[if chamfer { 1 } else { 6 }];
                    item.edit(|payload| {
                        if let PmDcFeaturePropertyKind::EdgeItem { value, .. } = &mut payload.kind {
                            *value = 1;
                        }
                    });
                }
                4 => {
                    let ordinal = if chamfer { 80 } else { 81 };
                    inventory
                        .properties
                        .iter_mut()
                        .find(|p| p.identity.record_ordinal == ordinal)
                        .expect("Boolean control")
                        .edit(|payload| {
                            if let PmDcFeaturePropertyKind::Boolean { value, .. } =
                                &mut payload.kind
                            {
                                *value = false;
                            }
                        });
                }
                _ => {}
            }
            let states =
                project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            assert_eq!(states.len(), usize::from(change == 0));
            let losses = native_losses(std::slice::from_ref(&feature));
            assert_eq!(losses.len(), usize::from(change != 0));
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code,
                    crate::loss::InventorLossCode::FeatureEdgeSelectionNative
                        .note("expected")
                        .code
                );
            }
            if change == 0 {
                assert!(
                    matches!(selections(&feature)[0],EdgeRead::Historical {edges,..} if edges.len()==1)
                );
            }
        }
    }
}

#[test]
fn historical_selector_references_require_qualified_typed_targets() {
    let bytes = selector_bytes(&[31, 37], &[], 29);
    for change in 0..8 {
        let mut selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("direct");
        match change {
            1 => selector.body = PmDcReference::from_packed(10),
            2 => selector.item = PmDcReference::from_packed(8),
            3 => selector.context = PmDcReference::from_packed(4),
            _ => {}
        }
        let target = |ordinal| match ordinal {
            9 if change != 4 => Some(crate::pmdc::inventor_id(0x9087_4d47)),
            7 if change != 5 => Some(super::super::super::EDGE_ITEM_TYPE),
            3 if change != 6 => Some([
                0x42, 0x20, 0xe9, 0xcc, 0xd1, 0x11, 0xc5, 0x71, 0, 8, 0xa7, 0xba, 0x32, 0xa3, 0xdc,
                9,
            ]),
            _ => None,
        };
        let body_source = |ordinal| (ordinal == 9).then_some(if change == 7 { 3 } else { 2 });
        assert_eq!(links(&selector, target, body_source), change == 0);
    }
}

#[test]
fn the_body_words_name_the_selected_body_in_any_segment_version() {
    for version in [16, 17, 19, 20, 21, 23, 25, 29] {
        let bytes = selector_bytes_with_words(&[31], &[], version, 5, 53, 53);
        let selector = parse(View::over_retained(&bytes), version)
            .expect("framed")
            .expect("direct");
        assert_eq!(selector.body_source, 53);
        let target = |ordinal| match ordinal {
            9 => Some(crate::pmdc::inventor_id(0x9087_4d47)),
            7 => Some(super::super::super::EDGE_ITEM_TYPE),
            3 => Some([
                0x42, 0x20, 0xe9, 0xcc, 0xd1, 0x11, 0xc5, 0x71, 0, 8, 0xa7, 0xba, 0x32, 0xa3, 0xdc,
                9,
            ]),
            _ => None,
        };
        assert!(links(&selector, target, |_| Some(53)));
        assert!(!links(&selector, target, |_| Some(2)));
        let unequal = selector_bytes_with_words(&[31], &[], version, 5, 53, 54);
        assert!(parse(View::over_retained(&unequal), version)
            .expect("framed refusal")
            .is_none());
    }
}

#[test]
fn historical_matching_uses_exact_revisions_with_opaque_generated_names() {
    let bytes = selector_bytes(&[31, 37], &[], 29);
    let first = parse(View::over_retained(&bytes), 29)
        .expect("framed")
        .expect("direct");
    let mut second = parse(View::over_retained(&bytes), 29)
        .expect("framed")
        .expect("direct");
    second.key = 8;
    assert!(selected(
        &crate::native::test_ctx(),
        &records(38, &[31, 37]),
        &[first, second],
        38
    )
    .expect("no resource refusal")
    .is_empty());
    let first = parse(View::over_retained(&bytes), 29)
        .expect("framed")
        .expect("direct");
    let mut records = records(38, &[31, 37]);
    records.push(attribute(
        12,
        1,
        38,
        "unknown-NMx_Brep_Name_tag",
        &[1, 31, -1, 0],
    ));
    assert_eq!(
        selected(&crate::native::test_ctx(), &records, &[first], 38).expect("no resource refusal")
            [&9]
            .owner,
        1
    );
}

/// A copy of the fixture edge (records 1 to 6) as record numbers 21 to 26,
/// matched under the same source index and key as the original. `shift`
/// moves its start and end points and straight carrier along y; `carrier`
/// replaces the carrier record name.
fn second_owner(records: &mut Vec<Record>, schema: u32, shift: f64, carrier: &str) {
    let copies = records
        .iter()
        .filter(|record| (1..=6).contains(&record.index))
        .cloned()
        .collect::<Vec<_>>();
    for mut copy in copies {
        copy.index += 20;
        let tokens = copy
            .tokens
            .iter()
            .map(|token| match token {
                Token::Ref(value) if *value > 0 => Token::Ref(value + 20),
                Token::Position([x, y, z]) => Token::Position([*x, y + shift, *z]),
                other => other.clone(),
            })
            .collect::<Vec<_>>();
        copy.tokens = tokens.into();
        if copy.index == 26 {
            copy.name = carrier.into();
        }
        records.push(copy);
    }
    records.push(attribute(
        30,
        21,
        schema,
        "NMx_Matched_Entity",
        &[1, 9, -1, 7, 0],
    ));
}

#[test]
fn identical_geometry_owners_resolve_to_the_lowest_record_index() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for schema in [38, 40, 42, 43, 44] {
        let bytes = selector_bytes(&[31, 37], &[], 29);
        let selector = || {
            parse(View::over_retained(&bytes), 29)
                .expect("framed")
                .expect("direct")
        };
        let mut identical = records(schema, &[31, 37]);
        second_owner(&mut identical, schema, 0.0, "straight");
        let edges = selected(&ctx, &identical, &[selector()], schema).expect("no refusal");
        assert_eq!((edges[&9].owner, edges[&9].owners), (1, 2));
        // A second owner inside the point tolerance, matched in either record
        // order, selects the lowest-index owner and its geometry.
        let mut near = records(schema, &[31, 37]);
        second_owner(&mut near, schema, 4.0e-7, "straight");
        let forward = selected(&ctx, &near, &[selector()], schema).expect("no refusal");
        near.reverse();
        let reversed = selected(&ctx, &near, &[selector()], schema).expect("no refusal");
        assert_eq!(forward[&9].owner, 1);
        assert_eq!(forward[&9].geometry, reversed[&9].geometry);
        assert_eq!(forward[&9].geometry, edges[&9].geometry);
        // Owners of different geometry, and an owner with none, stay native.
        for (shift, carrier) in [(1.0, "straight"), (0.0, "unknown-curve")] {
            let mut other = records(schema, &[31, 37]);
            second_owner(&mut other, schema, shift, carrier);
            assert!(selected(&ctx, &other, &[selector()], schema)
                .expect("no refusal")
                .is_empty());
        }
    }
}

#[test]
fn ambiguous_owner_loss_counts_features_that_use_such_an_edge() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for chamfer in [false, true] {
        for owners in [1, 2] {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            inventory
                .edge_inputs
                .historical
                .get_mut(&(token, 9))
                .expect("revision")
                .owners = owners;
            let states =
                project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            assert_eq!(states.len(), 1);
            let losses = ambiguous_owner_losses(&inventory, std::slice::from_ref(&feature));
            assert_eq!(losses.len(), usize::from(owners == 2));
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code,
                    crate::loss::InventorLossCode::FeatureEdgeOwnerIdenticalGeometry
                        .note("expected")
                        .code
                );
                assert!(loss.message.starts_with("1 feature(s)"));
            }
        }
    }
}

#[test]
fn a_selector_with_more_than_two_generators_states_the_assumption() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for chamfer in [false, true] {
        for generators in [1, 2, 3, 4] {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            inventory
                .edge_inputs
                .historical
                .get_mut(&(token, 9))
                .expect("revision")
                .generators = generators;
            assert!(generator_losses(&inventory, std::slice::from_ref(&feature)).is_empty());
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            let losses = generator_losses(&inventory, std::slice::from_ref(&feature));
            assert_eq!(losses.len(), usize::from(generators > 2));
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code.local_code(),
                    "feature.edge-selector-generators-assumed"
                );
            }
        }
    }
}

#[test]
fn selector_list_counts_are_bounded_before_allocation() {
    let mut bytes = selector_bytes(&[31, 37], &[], 29);
    let marker = [8, 0, 0, 0x30];
    let start = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("generator array marker")
        + marker.len();
    bytes[start..start + std::mem::size_of::<u32>()].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        parse(View::over_retained(&bytes), 29),
        Err(CodecError::Malformed(_))
    ));
}

fn attachment_features(_ctx: &DecodeContext<'_>) -> [Feature; 3] {
    let fixture = crate::test_support::sheet_metal::Fixture::new();
    let values = fixture.values();
    let make = |source: &crate::feature::PmDcFeature, operation| Feature {
        node: Node::feature(&source.identity, source.id(), 0, None).expect("node"),
        operation,
    };
    let attachment = || EdgeRead::Historical {
        edges: vec![InputEdge {
            id: edge_id("fixture", 9).expect("edge"),
            selector: 9,
            sample: crate::test_support::records::sample(),
        }],
        native: "inventor:pmdc:feature-property#fixture-10".to_owned(),
    };
    let plate = make(
        &fixture.plate,
        Operation::AttachedPlate {
            profile: crate::feature::maps::ProfileRead::Native("plate".into()),
            thickness: values.thickness,
            side: values.side,
            attachment: attachment(),
        },
    );
    let bend = make(
        &fixture.bend,
        Operation::Bend(Box::new(Bend {
            plate: plate.node.id.clone(),
            attachment: attachment(),
            inside_radius: values.inside_radius,
            relief: values.relief,
            transition: values.transition,
        })),
    );
    let corner = make(
        &crate::test_support::sheet_metal::feature(102, &[]),
        Operation::Corner {
            bend: bend.node.id.clone(),
        },
    );
    [plate, bend, corner]
}

#[test]
fn attachment_losses_count_plate_and_bend_once_with_an_inherited_corner() {
    let ctx = crate::native::test_ctx();
    let features = attachment_features(&ctx);
    for owners in [1, 2] {
        for generators in [
            &[31][..],
            &[31, 37][..],
            &[31, 37, 41][..],
            &[31, 37, 41, 43][..],
        ] {
            let bytes = selector_bytes(generators, &[], 29);
            let selector = parse(View::over_retained(&bytes), 29)
                .expect("framed")
                .expect("selector");
            let mut records = records(44, generators);
            if owners == 2 {
                second_owner(&mut records, 44, 0.0, "straight");
            }
            let edges = selected(&ctx, &records, &[selector], 44).expect("matched edges");
            assert_eq!((edges[&9].owner, edges[&9].owners), (1, owners));
            assert_eq!(edges[&9].generators, generators.len());
            let mut inventory = crate::feature::FeatureInventory::default();
            inventory.edge_inputs.historical = edges
                .into_iter()
                .map(|(source, edge)| (("fixture".to_owned(), source), edge))
                .collect();
            for (selected_features, count) in [
                (&features[..1], 1),
                (&features[1..2], 1),
                (&features[..], 2),
                (&features[2..], 0),
            ] {
                for (losses, expected, code) in [
                    (
                        ambiguous_owner_losses(&inventory, selected_features),
                        owners > 1,
                        "feature.edge-owner-identical-geometry",
                    ),
                    (
                        generator_losses(&inventory, selected_features),
                        generators.len() > 2,
                        "feature.edge-selector-generators-assumed",
                    ),
                ] {
                    assert_eq!(losses.len(), usize::from(expected && count > 0));
                    if let Some(loss) = losses.first() {
                        assert_eq!(loss.code.local_code(), code);
                        assert!(loss.message.starts_with(&format!("{count} feature(s)")));
                    }
                }
            }
        }
    }
}

#[test]
fn every_member_of_a_historical_group_must_join_a_distinct_revision() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for chamfer in [false, true] {
        for change in 0..3 {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            let first = inventory
                .edge_inputs
                .historical
                .get(&(token.clone(), 9))
                .expect("first revision");
            let second = SelectedEdge {
                owners: if change == 2 { 2 } else { 1 },
                generators: 1,
                secondary: 0,
                owner: if change == 2 { 1 } else { 2 },
                item: first.item,
                geometry: first.geometry.clone(),
                faces: None,
                qualifier_assumed: false,
                fitted: false,
            };
            if change != 1 {
                inventory.edge_inputs.historical.insert((token, 10), second);
            }
            let item = &mut inventory.properties[if chamfer { 1 } else { 6 }];
            item.edit(|payload| {
                if let PmDcFeaturePropertyKind::EdgeItem {
                    index_references, ..
                } = &mut payload.kind
                {
                    *index_references = crate::pmdc::PmDcU32List::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([2, 0])),
                        vec![9, 10],
                    )
                    .expect("two references");
                }
            });
            let states =
                project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            assert_eq!(states.len(), usize::from(change == 0));
            if change == 0 {
                assert_eq!(states[0].len(), 2);
                assert!(
                    matches!(selections(&feature)[0],EdgeRead::Historical {edges,..} if edges.len()==2)
                );
            } else {
                assert_eq!(native_losses(std::slice::from_ref(&feature)).len(), 1);
            }
        }
    }
}

#[test]
fn historical_projection_checks_the_fillet_class_control_tuple() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for corner in [false, true] {
        let (mut inventory, mut feature) = fixture(&ctx, false);
        if corner {
            inventory.labels[0] = crate::feature::tests::test_label(
                100,
                1,
                crate::feature::CORNER_ROUND_CLASS_ID,
                &[],
            );
            for ordinal in [80, 83] {
                inventory
                    .properties
                    .iter_mut()
                    .find(|p| p.identity.record_ordinal == ordinal)
                    .expect("corner control")
                    .edit(|payload| {
                        if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                            *value = false;
                        }
                    });
            }
        } else {
            inventory
                .properties
                .iter_mut()
                .find(|p| p.identity.record_ordinal == 83)
                .expect("legacy control")
                .edit(|payload| {
                    if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                        *value = false;
                    }
                });
        }
        let states = project(&ctx, std::slice::from_mut(&mut feature), &inventory)
            .expect("historical projection");
        assert_eq!(states.len(), 1);
    }
}

#[test]
fn matched_input_edges_report_the_unresolved_body_state() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    for chamfer in [false, true] {
        let (inventory, mut feature) = fixture(&ctx, chamfer);
        assert!(
            super::input_state_losses(&inventory, &operations(std::slice::from_ref(&feature)))
                .is_empty()
        );
        let groups =
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
        assert_eq!(groups.len(), 1);
        let mut second = feature.clone();
        second.node.record.push_str("-second");
        let losses = super::input_state_losses(&inventory, &operations(&[feature, second]));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.edge-input-state-assumed"
        );
        assert!(losses[0].message.starts_with("2 feature(s)"));
    }
}

#[test]
fn secondary_names_charge_an_assumption_only_for_selected_operands() {
    let ctx = crate::native::test_ctx();
    for chamfer in [false, true] {
        for secondary in [0, 1, 2] {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            inventory
                .edge_inputs
                .historical
                .get_mut(&(token, 9))
                .expect("revision")
                .secondary = secondary;
            assert!(super::secondary_losses(
                &inventory,
                &operations(std::slice::from_ref(&feature))
            )
            .is_empty());
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            let losses =
                super::secondary_losses(&inventory, &operations(std::slice::from_ref(&feature)));
            assert_eq!(losses.len(), usize::from(secondary > 0));
            if let Some(loss) = losses.first() {
                assert_eq!(
                    loss.code.local_code(),
                    "feature.edge-selector-secondary-assumed"
                );
            }
        }
    }
}

#[test]
fn fitted_samples_charge_an_assumption_only_for_selected_operands() {
    let ctx = crate::native::test_ctx();
    for chamfer in [false, true] {
        for (fitted, joined) in [(false, true), (true, true), (true, false)] {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            let edge = inventory
                .edge_inputs
                .historical
                .get_mut(&(token, 9))
                .expect("revision");
            edge.fitted = fitted;
            if !joined {
                edge.item = 100;
            }
            assert!(
                super::fitted_losses(&inventory, &operations(std::slice::from_ref(&feature)))
                    .is_empty()
            );
            let groups =
                project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            assert_eq!(groups.len(), usize::from(joined));
            let losses =
                super::fitted_losses(&inventory, &operations(std::slice::from_ref(&feature)));
            assert_eq!(losses.len(), usize::from(fitted && joined));
            if let Some(loss) = losses.first() {
                assert_eq!(loss.code.local_code(), "feature.edge-sample-fitted");
            }
            // An operand whose revision does not join keeps the native selection.
            assert_eq!(
                native_losses(std::slice::from_ref(&feature)).len(),
                usize::from(!joined)
            );
        }
    }
}

#[test]
fn secondary_names_survive_the_matching_pair_join() {
    let ctx = crate::native::test_ctx();
    for schema in [38, 40, 42, 43, 44] {
        let bytes = selector_bytes(&[31, 37], &[3, 5], 29);
        let selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector");
        let edges = selected(&ctx, &records(schema, &[31, 37]), &[selector], schema).expect("join");
        assert_eq!(edges[&9].secondary, 2);
        assert_eq!(edges[&9].item, 7);
    }
}
