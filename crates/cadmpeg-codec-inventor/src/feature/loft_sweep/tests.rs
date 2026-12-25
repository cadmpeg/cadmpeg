// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::record_identity::Located;
use crate::test_support::test_fixtures::{parse, stamped_content};

#[test]
fn retained_features_report_unresolved_construction_controls_by_family() {
    use crate::feature::node::{Node, NodeKind, Nodes};
    use crate::loss::InventorLossCode;

    let nodes = |kinds: &[&str], record: &str| Nodes {
        nodes: Box::leak(
            kinds
                .iter()
                .map(|kind| Node {
                    id: cadmpeg_ir::design::ids::FeatureId::mint("test:model:feature#native")
                        .expect("feature"),
                    record: record.to_owned(),
                    ordinal: 0,
                    name: None,
                    suppressed: None,
                    placed: false,
                    below_end: false,
                    flat_pattern: false,
                    holder: crate::feature::history::WorkGeometryHolder::User,
                    inputs: Vec::new(),
                    shown: None,
                    kind: NodeKind::Feature((*kind).to_owned()),
                })
                .collect(),
        ),
        ..Nodes::EMPTY
    };
    let losses = retained_control_losses(
        nodes(&["Sweep", "Loft", "LoftSurface", "Sweep", "Revolve"], "any"),
        &std::collections::HashSet::new(),
    );
    assert_eq!(losses.len(), 3);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureSweepControlsUnresolved.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 2 native Inventor sweep"));
    assert_eq!(
        losses[1].code,
        InventorLossCode::FeatureLoftControlsUnresolved.kind()
    );
    assert!(losses[1]
        .message
        .starts_with("Construction operands remain native for 1 Inventor loft"));
    assert_eq!(
        losses[2].code,
        InventorLossCode::FeatureSurfaceLoftSectionsNative.kind()
    );
    assert_eq!(
        losses[2].code.local_code(),
        "feature.surface-loft-sections-native"
    );
    assert!(losses[2]
        .message
        .starts_with("Retained 1 native Inventor surface loft"));
    // A surface loft the wrapper guard refused is charged elsewhere.
    let refused = std::collections::HashSet::from(["surface".to_owned()]);
    assert!(retained_control_losses(nodes(&["LoftSurface"], "surface"), &refused).is_empty());
    assert_eq!(
        retained_control_losses(nodes(&["LoftSurface"], "other"), &refused).len(),
        1
    );
    assert!(retained_control_losses(Nodes::EMPTY, &std::collections::HashSet::new()).is_empty());
    assert!(retained_control_losses(
        nodes(&["Revolve"], "any"),
        &std::collections::HashSet::new()
    )
    .is_empty());
}

#[test]
fn decoded_sweeps_report_native_paths_separately_from_native_controls() {
    use crate::feature::maps::ProfileRead;
    use crate::feature::operation::BodyBoolean;
    use crate::feature::operation::{Operation, PathRead};
    use cadmpeg_ir::design::ids::SketchEntityId;

    let sweep = |path: PathRead| Operation::Sweep {
        profile: ProfileRead::Native("test:pmdc:profile#section".to_owned()),
        path,
        op: BodyBoolean::NewBody,
    };
    let operations = [
        sweep(PathRead::Native("test:pmdc:path#first".to_owned())),
        sweep(PathRead::Native("test:pmdc:path#second".to_owned())),
        sweep(PathRead::Curves {
            curves: vec![SketchEntityId::mint("test:design:entity#curve").expect("entity")],
        }),
    ];
    let losses = native_path_losses(&operations);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathNative.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 2 native Inventor sweep path"));
    assert!(native_path_losses(&operations[2..]).is_empty());

    let wire = [sweep(PathRead::Wire {
        native: "test:pmdc:path#wire".to_owned(),
        edges: Vec::new(),
    })];
    let losses = native_path_losses(&wire);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathWireAssumed.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Retained 1 Inventor sweep path(s) as stored straight wire edges"));
    assert!(losses[0].message.contains(
        "the chain order and travel direction run from the stored first edge, and the tangents are the chord directions"
    ));
    let mixed = native_path_losses([&operations[0], &wire[0]]);
    assert_eq!(mixed.len(), 2);
    assert_eq!(
        mixed[0].code,
        crate::loss::InventorLossCode::FeatureSweepPathNative.kind()
    );
    assert_eq!(mixed[1].code, losses[0].code);
}

fn list_bytes(version: u8, members: &[u32]) -> Vec<u8> {
    let mut bytes = stamped_content(2, version, 0);
    bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(members.len()).expect("count").to_le_bytes());
    if !members.is_empty() {
        for value in [2u32, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    for member in members {
        bytes.extend_from_slice(&member.to_le_bytes());
    }
    bytes
}

pub(super) fn edited<T: Clone>(record: &Located<T>, edit: impl FnOnce(&mut T)) -> Located<T> {
    let mut payload = (**record).clone();
    edit(&mut payload);
    Located::new(
        payload,
        record.identity.type_id.clone(),
        record.identity.segment_token.clone(),
        record.identity.record_ordinal,
    )
}

#[test]
fn section_list_dispatch_keeps_order_and_bounds_the_count() {
    let parser = crate::feature::feature_property_parser(SECTION_LIST_TYPE).expect("list parser");
    for version in [16, 23, 25, 28, 31] {
        let bytes = list_bytes(version, &[0x8000_0003, 2]);
        let parsed = parse(&bytes, |ctx, source| {
            parser(ctx, source, version).expect("list")
        });
        assert!(matches!(parsed.kind, PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections, items,
        } if items.references().iter().map(|reference| (reference.index(), reference.qualified())).collect::<Vec<_>>()
            == [(3, true), (2, false)]));
        for length in 0..bytes.len() {
            parse(&bytes[..length], |ctx, source| {
                assert!(parser(ctx, source, version).is_err());
            });
        }
        let mut trailing = bytes;
        trailing.push(0);
        parse(&trailing, |ctx, source| {
            assert!(parser(ctx, source, version).is_err());
        });
        parse(&list_bytes(version, &[]), |ctx, source| {
            assert!(
                matches!(parser(ctx, source, version).expect("empty list").kind,
                PmDcFeaturePropertyKind::References { items, .. } if items.references().is_empty())
            );
        });
    }
    let mut excessive = stamped_content(2, 16, 0);
    for value in [0x3000_0002u32, u32::MAX, 0, 0] {
        excessive.extend_from_slice(&value.to_le_bytes());
    }
    parse(&excessive, |ctx, source| {
        assert!(parser(ctx, source, 16).is_err());
    });
    let mut wrong_marker = stamped_content(2, 16, 0);
    for value in [0x3000_0007u32, 0] {
        wrong_marker.extend_from_slice(&value.to_le_bytes());
    }
    parse(&wrong_marker, |ctx, source| {
        assert!(parser(ctx, source, 16).is_err());
    });
}
