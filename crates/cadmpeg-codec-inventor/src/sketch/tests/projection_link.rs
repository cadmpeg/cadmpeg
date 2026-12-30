// SPDX-License-Identifier: Apache-2.0
//! Projection links from sketch curves to the model edges they follow.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::{PmDcSketchEntityKind, SketchInventory};
use super::closed_square_inventory;
use crate::pmdc::class_offsets::EDGE_ITEM_TYPE;
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::project;
use crate::sketch::projection::{parse_edge_item, parse_link, parse_selector_source, TYPE};
use crate::test_support::test_fixtures::{content, parse};

fn add_projection_link(
    inventory: &mut SketchInventory,
    item_sources: &[u32],
    with_selector: bool,
) -> String {
    let side = inventory
        .entities
        .iter()
        .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
        .expect("square side");
    let ordinal = inventory.entities[side].identity.record_ordinal;
    let entity_id = inventory.entities[side].id();
    let mut link_bytes = content(20);
    link_bytes.extend_from_slice(&3u32.to_le_bytes());
    for reference in [ordinal + 1, 1, 41] {
        link_bytes.extend_from_slice(&(0x8000_0000 | reference).to_le_bytes());
    }
    link_bytes.extend_from_slice(&23u16.to_le_bytes());
    let link = parse(&link_bytes, |_, source| {
        parse_link(source, 22).expect("projection link")
    });
    inventory.projection_links.push(Located::new(
        link,
        RecordTypeId::from_bytes(TYPE),
        cadmpeg_ir::identity_key!("segment"),
        20,
    ));
    let mut item_bytes = content(40);
    item_bytes.extend_from_slice(&2u16.to_le_bytes());
    item_bytes.extend_from_slice(&0x3000u16.to_le_bytes());
    item_bytes.extend_from_slice(
        &u32::try_from(item_sources.len())
            .expect("fixture value fits u32")
            .to_le_bytes(),
    );
    if !item_sources.is_empty() {
        item_bytes.extend_from_slice(&3u32.to_le_bytes());
        item_bytes.extend_from_slice(&16u32.to_le_bytes());
        for source in item_sources {
            item_bytes.extend_from_slice(&source.to_le_bytes());
        }
        item_bytes.extend_from_slice(&(-1i32).to_le_bytes());
    }
    item_bytes.extend_from_slice(&0u32.to_le_bytes());
    let item = parse(&item_bytes, |_, source| {
        parse_edge_item(source, 22).expect("edge item")
    });
    inventory.edge_items.push(Located::new(
        item,
        RecordTypeId::from_bytes(EDGE_ITEM_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        40,
    ));
    if with_selector {
        let mut selector_bytes = content(202);
        selector_bytes.extend_from_slice(&(-1i32).to_le_bytes());
        selector_bytes.extend_from_slice(&[1, 5]);
        let selector = parse(&selector_bytes, |_, source| {
            parse_selector_source(source, 22).expect("selector source")
        });
        inventory.selector_sources.push(Located::new(
            selector,
            RecordTypeId::from_bytes(crate::sketch::projection::SELECTOR_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            30,
        ));
    }
    entity_id
}

#[test]
fn a_projection_link_resolves_the_source_edge_of_its_curve() {
    let (mut inventory, _) = closed_square_inventory();
    let entity_id = add_projection_link(&mut inventory, &[202], true);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
    assert_eq!(projected.unresolved_projection_sources, 0);
    assert_eq!(projected.reads.projected_edges, vec![(entity_id, 202)]);
}

#[test]
fn a_projection_link_whose_source_does_not_resolve_counts_the_loss() {
    for (sources, with_selector) in [(&[][..], false), (&[202][..], false)] {
        let (mut inventory, _) = closed_square_inventory();
        add_projection_link(&mut inventory, sources, with_selector);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.unresolved_projection_sources, 1);
        assert!(projected.reads.projected_edges.is_empty());
        assert_eq!(
            crate::loss::InventorLossCode::SketchProjectionSourceUnresolved.code(),
            "sketch.projection-source-unresolved"
        );
    }
}

#[test]
fn null_edge_item_projection_link_records_a_sketch_issue() {
    use cadmpeg_container::compound::{ledger::StreamLedger, CompoundSnapshot};
    let mut link_bytes = content(0);
    link_bytes.extend_from_slice(&3u32.to_le_bytes());
    for reference in [1u32, 1, 0] {
        link_bytes.extend_from_slice(&reference.to_le_bytes());
    }
    link_bytes.extend_from_slice(&23u16.to_le_bytes());
    let file = crate::test_support::test_fixtures::primary_envelope_fixture_with_design_version(
        &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
        &[(TYPE, link_bytes)],
        22,
    );
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound snapshot");
    let rse = crate::rse::RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default())
        .expect("rse inventory");
    let inventory = crate::sketch::inventory(&ctx, &rse).expect("sketch inventory");
    assert_eq!(inventory.issues.len(), 1);
    assert!(inventory.issues[0].detail.contains("null reference"));
}
