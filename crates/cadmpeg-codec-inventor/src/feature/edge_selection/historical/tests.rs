// SPDX-License-Identifier: Apache-2.0
use super::super::tests::line_edge_records;
use super::*;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{Bend, ChamferSize, EdgeRead, FilletSet, InputEdge},
    Operation, Operations,
};
use crate::test_support::selector::DirectSelector;
use cadmpeg_asm::test_support::sab::record;
use cadmpeg_ir::scalar::PositiveLength;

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

/// The key of the selector that `selector_bytes` states.
const SELECTED: EdgeKey = EdgeKey { item: 7, source: 9 };

fn selected(
    ctx: &DecodeContext<'_>,
    records: &[Record],
    selectors: &[StoredSelector],
    schema: u32,
) -> Result<HashMap<EdgeKey, SelectedEdge>, CodecError> {
    let subtypes = SubtypeTable::from_records(records);
    super::selected(ctx, records, &subtypes, selectors, schema)
}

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
        .into_iter()
        .collect()
}
fn joined_loss(
    inventory: &crate::feature::FeatureInventory,
    features: &[Feature],
    code: crate::loss::InventorLossCode,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let kind = code.kind();
    super::joined_losses(inventory, &operations(features))
        .into_iter()
        .find(|loss| loss.code == kind)
}
fn ambiguous_owner_losses(
    inventory: &crate::feature::FeatureInventory,
    features: &[Feature],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    joined_loss(
        inventory,
        features,
        crate::loss::InventorLossCode::FeatureEdgeOwnerIdenticalGeometry,
    )
    .into_iter()
    .collect()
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
    DirectSelector {
        form,
        topology,
        naming,
        generators: generators.to_vec(),
        secondary: secondary.to_vec(),
        ..DirectSelector::new()
    }
    .bytes(version)
}

#[test]
fn a_direct_selector_that_differs_in_a_control_stays_unparsed() {
    type Edit = fn(&mut DirectSelector);
    let edits: [(&str, Edit); 4] = [
        ("state is zero", |fields| fields.state = 0),
        ("topology and naming words differ", |fields| {
            fields.naming = 3;
        }),
        ("qualifier", |fields| fields.qualifier = 1),
        ("suffix", |fields| fields.suffix = 1),
    ];
    for version in [16, 19, 23, 29] {
        for (label, edit) in edits {
            if label == "qualifier" && matches!(version, 16 | 19) {
                continue;
            }
            let mut fields = DirectSelector::new();
            edit(&mut fields);
            assert!(
                parse(View::over_retained(&fields.bytes(version)), version)
                    .expect("framed refusal")
                    .is_none(),
                "{label} in version {version}"
            );
        }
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
    let mut records = line_edge_records();
    records.extend([
        attribute(10, 1, schema, "NMx_Matched_Entity", &[1, 9, -1, 7, 0]),
        attribute(
            11,
            1,
            schema,
            "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag",
            &generated,
        ),
    ]);
    records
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
            assert_eq!(edges[&SELECTED].owner, 1);
            assert_eq!(
                edges[&SELECTED].geometry.interior.as_raw(),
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
                edges[&SELECTED].geometry.tangent.as_raw(),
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
                stations: Vec::new(),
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
        start: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
            .expect("point"),
        end: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0))
            .expect("point"),
        interior: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            1.0, 0.0, 0.0,
        ))
        .expect("point"),
        tangent: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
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
            EdgeKey { item, source: 9 },
        ),
        SelectedEdge {
            owners: 1,
            owner: 1,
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
                2 => select_another_item(&mut inventory),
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

fn select_another_item(inventory: &mut crate::feature::FeatureInventory) {
    let edges = std::mem::take(&mut inventory.edge_inputs.historical);
    inventory.edge_inputs.historical = edges
        .into_iter()
        .map(|((token, key), edge)| ((token, EdgeKey { item: 100, ..key }), edge))
        .collect();
}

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
        assert_eq!((edges[&SELECTED].owner, edges[&SELECTED].owners), (1, 2));
        let mut near = records(schema, &[31, 37]);
        second_owner(&mut near, schema, 4.0e-7, "straight");
        let forward = selected(&ctx, &near, &[selector()], schema).expect("no refusal");
        near.reverse();
        let reversed = selected(&ctx, &near, &[selector()], schema).expect("no refusal");
        assert_eq!(forward[&SELECTED].owner, 1);
        assert_eq!(forward[&SELECTED].geometry, reversed[&SELECTED].geometry);
        assert_eq!(forward[&SELECTED].geometry, edges[&SELECTED].geometry);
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
            inventory
                .edge_inputs
                .historical
                .values_mut()
                .next()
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
            selector: SELECTED,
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
            &[31, 37, 41, 43, 47][..],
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
            assert_eq!(
                (edges[&SELECTED].owner, edges[&SELECTED].owners),
                (1, owners)
            );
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
                let losses = ambiguous_owner_losses(&inventory, selected_features);
                assert_eq!(losses.len(), usize::from(owners > 1 && count > 0));
                if let Some(loss) = losses.first() {
                    assert_eq!(
                        loss.code.local_code(),
                        "feature.edge-owner-identical-geometry"
                    );
                    assert!(loss.message.starts_with(&format!("{count} feature(s)")));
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
            let ((_, key), first) = inventory
                .edge_inputs
                .historical
                .iter()
                .next()
                .expect("first revision");
            let key = EdgeKey { source: 10, ..*key };
            let second = SelectedEdge {
                owners: if change == 2 { 2 } else { 1 },
                owner: if change == 2 { 1 } else { 2 },
                geometry: first.geometry.clone(),
                faces: None,
                qualifier_assumed: false,
                fitted: false,
            };
            if change != 1 {
                inventory
                    .edge_inputs
                    .historical
                    .insert((token, key), second);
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
fn fitted_samples_charge_an_assumption_only_for_selected_operands() {
    let ctx = crate::native::test_ctx();
    for chamfer in [false, true] {
        for (fitted, joined) in [(false, true), (true, true), (true, false)] {
            let (mut inventory, mut feature) = fixture(&ctx, chamfer);
            let edge = inventory
                .edge_inputs
                .historical
                .values_mut()
                .next()
                .expect("revision");
            edge.fitted = fitted;
            if !joined {
                select_another_item(&mut inventory);
            }
            assert!(joined_loss(
                &inventory,
                std::slice::from_ref(&feature),
                crate::loss::InventorLossCode::FeatureEdgeSampleFitted,
            )
            .is_none());
            let groups =
                project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("projection");
            assert_eq!(groups.len(), usize::from(joined));
            let losses = joined_loss(
                &inventory,
                std::slice::from_ref(&feature),
                crate::loss::InventorLossCode::FeatureEdgeSampleFitted,
            );
            assert_eq!(losses.is_some(), fitted && joined);
            if let Some(loss) = losses {
                assert_eq!(loss.code.local_code(), "feature.edge-sample-fitted");
            }
            assert_eq!(
                native_losses(std::slice::from_ref(&feature)).len(),
                usize::from(!joined)
            );
        }
    }
}

#[test]
fn two_selectors_of_one_source_index_keep_the_edge_of_their_own_item() {
    let bytes = selector_bytes(&[31, 37], &[], 29);
    let selectors = [4, 5].map(|item| {
        let mut selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector");
        selector.item = PmDcReference::from_packed(0x8000_0000 | item);
        selector
    });
    let edges = selected(
        &crate::native::test_ctx(),
        &records(44, &[31, 37]),
        &selectors,
        44,
    )
    .expect("no resource refusal");
    for item in [3, 4] {
        assert_eq!(edges[&EdgeKey { item, source: 9 }].owner, 1);
    }
    assert_eq!(edges.len(), 2);
}

#[test]
fn direct_selector_accepts_up_to_cap_generators_and_refuses_beyond_or_invalid() {
    for count in [6_u32, 24, 32] {
        let generators: Vec<u32> = (1..=count).map(|i| 100 + i).collect();
        let bytes = selector_bytes(&generators, &[], 29);
        let selector = parse(View::over_retained(&bytes), 29)
            .expect("framed")
            .expect("selector with up to 32 generators");
        assert_eq!(selector.generators, generators);
        let edges = selected(
            &crate::native::test_ctx(),
            &records(44, &generators),
            &[selector],
            44,
        )
        .expect("no resource refusal");
        assert_eq!(edges[&SELECTED].owner, 1);
    }
    let over: Vec<u32> = (1..=33).map(|i| 100 + i).collect();
    assert!(
        parse(View::over_retained(&selector_bytes(&over, &[], 29)), 29)
            .expect("framed refusal")
            .is_none()
    );
    let mut dup: Vec<u32> = (1..=6).map(|i| 100 + i).collect();
    dup[5] = dup[0];
    assert!(
        parse(View::over_retained(&selector_bytes(&dup, &[], 29)), 29)
            .expect("framed refusal")
            .is_none()
    );
    let mut zero: Vec<u32> = (1..=6).map(|i| 100 + i).collect();
    zero[3] = 0;
    assert!(
        parse(View::over_retained(&selector_bytes(&zero, &[], 29)), 29)
            .expect("framed refusal")
            .is_none()
    );
}

#[test]
fn fitted_geometry_emits_sample_fitted_loss() {
    let ctx = crate::native::test_ctx();
    let (mut inventory, mut feature) = fixture(&ctx, false);
    let ((token, key), edge) = inventory
        .edge_inputs
        .historical
        .drain()
        .next()
        .expect("edge");
    feature.operation = Operation::Fillet {
        sets: vec![FilletSet {
            stations: Vec::new(),
            edges: EdgeRead::Historical {
                edges: vec![InputEdge {
                    selector: key,
                    sample: edge.geometry,
                }],
                native: "native".to_owned(),
            },
            radius: PositiveLength::new(2.0).expect("radius"),
        }],
    };
    assert!(joined_loss(
        &inventory,
        std::slice::from_ref(&feature),
        crate::loss::InventorLossCode::FeatureEdgeSampleFitted,
    )
    .is_none());
    inventory.edge_inputs.fitted_geometry.insert((token, key));
    let loss = joined_loss(
        &inventory,
        std::slice::from_ref(&feature),
        crate::loss::InventorLossCode::FeatureEdgeSampleFitted,
    )
    .expect("fitted geometry loss");
    assert_eq!(loss.code.local_code(), "feature.edge-sample-fitted");
}
