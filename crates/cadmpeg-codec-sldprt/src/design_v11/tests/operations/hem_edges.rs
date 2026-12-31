// SPDX-License-Identifier: Apache-2.0
//! The edges that the walked edge chain of a hem names.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::hems::{Edges, Hem};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
use cadmpeg_ir::design::selection::Picked;

const FLANGE: u32 = 33;
const HEM: u32 = 35;
const BEND: u32 = 36;

fn walked_edge(producer: u32, locals: [u32; 2]) -> WalkedEntity {
    let lists = locals.map(|local| vec![74, producer, 77, 0, local]);
    WalkedEntity::Edge(lists.to_vec())
}

/// The picks of the hem whose chain holds `chain`, and the flange before it.
fn hem_picks(chain: Vec<Option<WalkedEntity>>) -> (Option<Vec<Picked>>, FeatureId) {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Feature Name="Edge" Type="Edge-Flange" id="33"/>
            <Feature Name="Hem" Type="Hem" id="35"/>
            <Feature Name="Bend" Type="HemBend" id="36"/>
        </Keywords>"#,
        &[("moEdgeFlange_c", "Edge", FLANGE), ("moHem_c", "Hem", HEM)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    let datums = crate::resolved_features::datums::Datums::default();
    let hems = [Hem {
        feature: record_id(&native, "Hem"),
        fold: None,
        edges: Edges::Walked(chain),
    }];
    let mut timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries =
        crate::design_v11::parameters::Entries::new(histories, histories, &timeline).unwrap();
    let typed = crate::design_v11::typed::project(
        &ir.model.tessellations,
        &crate::design_read::DesignRead::default(),
        &crate::design_v11::read::Read::new(
            histories,
            lanes,
            &datums,
            &datums,
            crate::design_v11::read::selections::Hops::default(),
            objects(histories, lanes),
            ir.tolerances,
        ),
        &mut timeline,
        &entries,
        &crate::design_v11::typed::Scope {
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
            definition: &ir.design.scopes[0].definition,
            outside_profile: &std::collections::HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs {
                hems: &hems,
                ..Default::default()
            },
        },
        crate::design_v11::tests::no_ids(),
    )
    .unwrap();
    let id = |name: &str| timeline_feature(&timeline, name).id.clone();
    (typed.hem_edges.get(&id("Hem")).cloned(), id("Edge"))
}

/// The edge between the faces `locals` that `flange` makes.
fn edge_name(flange: &FeatureId, locals: [u32; 2]) -> PickTarget {
    let face = |local| TopoName::Generated {
        kind: NameKind::Face,
        feature: flange.clone(),
        role: Some(GenerationRole::Side),
        generator: None,
        index: Some(local),
    };
    PickTarget::Entity(TopoName::Bounded {
        faces: locals.map(face).into(),
        ends: std::collections::BTreeSet::new(),
        index: None,
    })
}

#[test]
fn every_edge_of_a_walked_chain_is_named_by_its_two_faces() {
    for edges in [vec![[3, 0]], vec![[3, 0], [4, 0]]] {
        let chain = edges
            .iter()
            .map(|locals| Some(walked_edge(FLANGE, *locals)));
        let (picks, flange) = hem_picks(chain.collect());
        let targets = picks.unwrap().into_iter().map(|picked| picked.target);
        let expected = edges.iter().map(|locals| edge_name(&flange, *locals));
        assert_eq!(targets.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    }
}

#[test]
fn a_chain_with_an_edge_that_no_earlier_feature_makes_has_no_picks() {
    for unnamed in [
        None,
        Some(walked_edge(999, [4, 0])),
        Some(walked_edge(HEM, [4, 0])),
        Some(walked_edge(BEND, [4, 0])),
    ] {
        let (picks, _) = hem_picks(vec![Some(walked_edge(FLANGE, [3, 0])), unnamed]);
        assert_eq!(picks, None);
    }
}
