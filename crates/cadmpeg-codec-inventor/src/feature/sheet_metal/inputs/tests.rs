// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::maps::ProfileRead;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{Bend, EdgeRead, GeneratedEdge},
    Operation,
};
use crate::feature::{PmDcFeaturePropertyKind as Kind, PmDcFeatureReferenceFamily as Family};
use crate::test_support::sheet_metal::{list, property, reference, Fixture};
use cadmpeg_test_support::ids::mint;

#[test]
fn paired_inputs_select_their_own_complete_independent_rows() {
    let mut fixture = Fixture::new();
    fixture.properties.extend([
        property(
            11,
            &Kind::References {
                family: Family::SheetMetalAttachmentSelections,
                items: list(&[51]),
            },
        ),
        property(
            51,
            &Kind::SheetMetal {
                definition: super::super::SheetMetalProperty::EdgeSelection {
                    edges: reference(52),
                },
            },
        ),
        property(
            52,
            &Kind::References {
                family: Family::EdgeCollection,
                items: list(&[53]),
            },
        ),
        property(
            53,
            &Kind::EdgeItem {
                index_references: crate::pmdc::PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    vec![61],
                )
                .expect("indexes"),
                index_reference_value: -1,
                value: 0,
            },
        ),
    ]);
    let values = operands::plate(
        &fixture.plate,
        Some(&fixture.style),
        |r| fixture.property(r),
        Fixture::length,
        Fixture::direction,
        cadmpeg_ir::units::UnitVector3::Z_AXIS,
        cadmpeg_ir::units::UnitVector3::X_AXIS,
    )
    .expect("operands");
    let selection = EdgeRead::Generated {
        edges: vec![GeneratedEdge {
            feature: mint::<cadmpeg_ir::design::ids::FeatureId>("test:design:feature#base"),
            local_id: cadmpeg_core::text::NonBlankString::new("cap").expect("name"),
        }],
        native: fixture.property(reference(11)).expect("selection").id(),
    };
    let plate = Node::feature(&fixture.plate.identity, fixture.plate.id(), 0, None).expect("plate");
    let bend = Node::feature(&fixture.bend.identity, fixture.bend.id(), 0, None).expect("bend");
    let mut operations = crate::feature::operation::Operations::from([
        (
            plate.record.clone(),
            Operation::AttachedPlate {
                profile: ProfileRead::Native("wall".into()),
                thickness: values.thickness,
                side: values.side,
                attachment: selection.clone(),
            },
        ),
        (
            bend.record.clone(),
            Operation::Bend(Box::new(Bend {
                plate: plate.id.clone(),
                attachment: selection,
                inside_radius: values.inside_radius,
                relief: values.relief,
                transition: values.transition,
            })),
        ),
    ]);
    let sample = crate::feature::edge_selection::geometry::EdgeGeometry {
        start: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
            .expect("start"),
        end: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(8.0, 0.0, 0.0))
            .expect("end"),
        interior: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            4.0, 0.0, 0.0,
        ))
        .expect("middle"),
        tangent: cadmpeg_ir::units::UnitVector3::X_AXIS,
    };
    let inventory = FeatureInventory {
        features: vec![fixture.plate, fixture.bend],
        properties: fixture.properties,
        edge_inputs: crate::feature::edge_selection::EdgeInventory {
            generated_sources: None,
            generated_sources_complete: false,
            names: std::collections::HashMap::default(),
            historical: std::collections::HashMap::default(),
            historical_generators: std::collections::HashMap::default(),
            input_state: std::cell::RefCell::default(),
            selectors: Vec::new(),
            state_join: None,
            unavailable: None,
            faces: std::collections::HashMap::default(),
            match_qualifier_assumed: 0,
            sweep_tail_assumed: 0,
            geometry: std::collections::HashMap::from([(
                ("fixture".to_owned(), 61),
                sample.clone(),
            )]),
        },
        ..Default::default()
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("context");
    let nodes = vec![plate, bend];
    project(&ctx, &nodes, &mut operations, &inventory).expect("inputs");
    let attachment = |node: &Node| match operations.get(&node.record).expect("operation") {
        Operation::AttachedPlate { attachment, .. } => attachment,
        Operation::Bend(bend) => &bend.attachment,
        _ => panic!("feature"),
    };
    let EdgeRead::Historical {
        edges: plate_edges, ..
    } = attachment(&nodes[0])
    else {
        panic!("plate attachment")
    };
    let EdgeRead::Historical {
        edges: bend_edges, ..
    } = attachment(&nodes[1])
    else {
        panic!("bend attachment")
    };
    assert_eq!(plate_edges, bend_edges);
    assert_eq!(plate_edges[0].sample, bend_edges[0].sample);
    assert_eq!(plate_edges[0].sample.interior, sample.interior);
}
