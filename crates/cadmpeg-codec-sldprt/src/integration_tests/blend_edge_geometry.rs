// SPDX-License-Identifier: Apache-2.0
//! End-to-end verification of source geometry and fallback losses for fillet
//! and chamfer edge selections.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDemand, Product};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::assert_valid;
use crate::loss::SldprtLossCode;
use crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER;
use crate::test_support::container::{make_block, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn ftc_08_blend_edges_carry_source_geometry_without_loss() {
    let result = crate::test_support::nist::ftc_08();
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()));
    for name in ["Fillet3", "Fillet4", "Fillet8", "Fillet9"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
            panic!("{name} is not a fillet");
        };
        for set in &fillet.sets {
            let FilletSet::Edges { edges, .. } = set else {
                continue;
            };
            let Picks::Named(picks) = &edges.picks else {
                panic!("{name} has unnamed picks");
            };
            for pick in picks.as_slice() {
                assert!(matches!(
                    &pick.target,
                    PickTarget::Entity(TopoName::Bounded { .. })
                ));
                assert!(pick.resolved.is_some());
                let witness = pick.witness.as_ref().expect("blend edge witness");
                assert!(!witness.curves.is_empty());
                assert!(witness.point.is_some());
            }
        }
    }
}

#[test]
fn unstated_input_state_emits_blend_edge_geometry_unavailable_only_when_stored_states_wanted() {
    let mut payload = resolved_feature_classes_with_ids(&[
        ("Extrusion_c", "Boss", 75),
        ("Fillet_c", "Round", 92),
    ]);
    let hop_class = b"moFromSktEntSurfIdRep_c";
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(hop_class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(hop_class);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&2u32.to_le_bytes());
    payload.extend_from_slice(&0x0204u32.to_le_bytes());
    payload.extend_from_slice(&7u32.to_le_bytes());
    payload.extend_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    payload.extend_from_slice(&[0, 0]);
    for face_id in [1u32, 2u32] {
        payload.extend_from_slice(&0x8002u16.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&0x8003u16.to_le_bytes());
        payload.extend_from_slice(&7u16.to_le_bytes());
        payload.extend_from_slice(&75u32.to_le_bytes());
        payload.extend_from_slice(&100u32.to_le_bytes());
        payload.extend_from_slice(&face_id.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 4]);

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="75"/><Fillet Name="Round" Type="Fillet" id="92"><Dimension Name="Radius">1mm</Dimension></Fillet></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));

    let full = super::decode(source.clone());
    assert_valid(&full);
    let round = full
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Round"))
        .unwrap();
    let FeatureOperation::Fillet(fillet) = &round.definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("expected edge set");
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("expected named picks");
    };
    let pick = &picks.as_slice()[0];
    assert!(matches!(
        &pick.target,
        PickTarget::Entity(TopoName::Bounded { .. })
    ));
    assert!(pick.witness.is_none());

    let losses: Vec<_> = full
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind())
        .collect();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains(round.id.as_str()));
    assert!(losses[0]
        .message
        .contains("the input state before the feature is not stated"));

    let without_states = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    let design_only = SldprtCodec
        .decode(&mut Cursor::new(source), &without_states)
        .expect("decode without stored states");
    assert!(!design_only
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::DesignBlendEdgeGeometryUnavailable.kind()));
}
