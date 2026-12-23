// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::{GenerationRole, NameKind, NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::dressup::{
    Along, ChamferSize, ConicShape, FilletProfile, FilletSet, FilletSize, RoundSide, StationAt,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::Fraction;

use super::{
    noted, objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_of,
    typed_timeline_with_read,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputLane, FeatureInputSurfaceSelection,
    FeatureInputSurfaceSelectionKind,
};
use crate::test_support::hops::Class::Declared;
use crate::test_support::hops::{EdgeLane, Hop};

const SIDE: &str = "moFromSktEntSurfIdRep_c";
const END: &str = "moEndFaceSurfIdRep_c";

/// The hops of the edge between the side `local` and the start cap of the
/// feature `producer`, whose ends lie on the sides `ends`.
fn rim(producer: u32, local: u32, ends: [u32; 2]) -> Vec<Vec<u32>> {
    let list = |code, fields: &[u32]| [&[code, producer, 100, 0], fields].concat();
    vec![
        list(74, &[local]),
        list(40, &[0, 0]),
        list(74, &[ends[0]]),
        list(74, &[ends[1]]),
    ]
}

/// The lane `slot` with one vector of the record `record` for each edge of
/// `edges`: its hops, and the record whose result holds it.
fn lane(slot: &str, record: &str, edges: &[(Vec<Vec<u32>>, Option<&str>)]) -> FeatureInputLane {
    lane_from(EdgeLane::new(), slot, record, edges)
}

/// The lane `slot` that `lane` opens, with the vectors of [`lane`].
fn lane_from(
    mut lane: EdgeLane,
    slot: &str,
    record: &str,
    edges: &[(Vec<Vec<u32>>, Option<&str>)],
) -> FeatureInputLane {
    for (local, (lists, owner)) in (1..).zip(edges) {
        let hops = lists
            .iter()
            .map(|list| -> Option<Hop<'_>> {
                let class = if list[0] == 74 { SIDE } else { END };
                Some((Declared(class), [list[1], list[2]], &list[4..]))
            })
            .collect::<Vec<_>>();
        lane.vector(record, *owner, &[local], &hops);
    }
    let mut lane = lane.lane();
    lane.configuration = Some(slot.into());
    for vector in &mut lane.edge_selections {
        vector.id = format!("{slot}:{}", vector.id);
    }
    lane
}

/// The picks of the one edge set of a fillet.
fn fillet_picks(feature: &Feature) -> &[Picked] {
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected fillet")
    };
    let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
        panic!("expected edge set")
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("expected named edges")
    };
    picks.as_slice()
}

/// The edges of `Fillet1` of a part whose lanes are `lanes` of the records
/// that the source ids name, and the part's timeline.
fn fillet_edges(
    lanes: impl Fn(&dyn Fn(u32) -> String) -> Vec<FeatureInputLane>,
    active: Option<usize>,
) -> (Vec<Picked>, super::super::tree::Timeline) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss1" id="5"/><Fillet Name="Fillet1" id="9"><Dimension Name="D1">2mm</Dimension></Fillet><Extrusion Name="Boss2" id="12"/></Keywords>"#,
        &[
            ("moExtrusion_c", "Boss1", 5),
            ("moFillet_c", "Fillet1", 9),
            ("moExtrusion_c", "Boss2", 12),
        ],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let histories = native.feature_histories.clone();
    native.feature_input_lanes = lanes(&|source| {
        histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.source_value() == Some(source))
            .unwrap()
            .id
            .clone()
    });
    let (timeline, _, _) = typed_timeline_of(&ir, &native, active);
    let picks = fillet_picks(timeline_feature(&timeline, "Fillet1")).to_vec();
    (picks, timeline)
}

#[test]
fn a_fillet_uses_its_edges_once_even_when_the_lane_repeats_them() {
    let (picks, _) = fillet_edges(
        |id| {
            let edge = rim(5, 12, [13, 14]);
            let producer = id(5);
            let mut lane = lane(
                "0",
                &id(9),
                &[
                    (edge.clone(), Some(&producer)),
                    (edge.clone(), Some(&producer)),
                    (edge, Some(&producer)),
                ],
            );
            lane.edge_selections[2].mark_reference = true;
            vec![lane]
        },
        Some(0),
    );
    assert_eq!(picks.len(), 1);
    assert!(matches!(
        &picks[0].target,
        PickTarget::Entity(TopoName::Bounded { .. })
    ));
}

/// The partition stores each hop's face under the same list, so the feature
/// input and the partition agree on it.
#[test]
fn the_hops_of_a_nist_fillet_are_ids_of_faces_of_the_part() {
    let design = &crate::test_support::nist::ftc_08().ir().design;
    let faces = design
        .names
        .entries()
        .iter()
        .filter(|(entity, _)| matches!(entity, EntityRef::Face(_)))
        .filter_map(|(_, entry)| integers(entry.native.as_ref()?))
        .collect::<Vec<_>>();
    for name in ["Fillet3", "Fillet4", "Fillet8", "Fillet9"] {
        let feature = design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        for pick in fillet_picks(feature) {
            assert!(
                matches!(&pick.target, PickTarget::Entity(TopoName::Bounded { .. })),
                "{name}"
            );
            let mut rest = integers(pick.native.as_ref().unwrap()).unwrap();
            for _ in 0..4 {
                rest = faces
                    .iter()
                    .find_map(|face| rest.strip_prefix(*face))
                    .unwrap_or_else(|| panic!("{name}: no face has the id at {rest:?}"));
            }
            assert!(rest.is_empty(), "{name}");
        }
    }
}

fn integers(native: &NativeName) -> Option<&[i64]> {
    match &native.value {
        NativeNameValue::Integers(values) => Some(values),
        _ => None,
    }
}

#[test]
fn a_stored_edge_is_named_by_the_faces_its_hops_name() {
    let hops = rim(5, 1, [2, 3]);
    let (picks, timeline) = fillet_edges(
        |id| vec![lane("0", &id(9), &[(hops.clone(), Some(&id(5)))])],
        None,
    );
    let face = |role, index| TopoName::Generated {
        kind: NameKind::Face,
        feature: timeline_feature(&timeline, "Boss1").id.clone(),
        role: Some(role),
        generator: None,
        index,
    };
    let [picked] = picks.as_slice() else {
        panic!("expected one edge")
    };
    assert_eq!(
        picked.target,
        PickTarget::Entity(TopoName::Bounded {
            faces: [
                face(GenerationRole::Side, Some(1)),
                face(GenerationRole::Start, Some(0)),
            ]
            .into(),
            ends: [
                face(GenerationRole::Side, Some(2)),
                face(GenerationRole::Side, Some(3)),
            ]
            .into(),
            index: None,
        })
    );
    assert_eq!(
        picked.native.as_ref().unwrap().value,
        NativeNameValue::Integers(hops.concat().into_iter().map(i64::from).collect())
    );
}

#[test]
fn an_edge_with_a_hop_that_joins_no_earlier_feature_keeps_its_native_name() {
    // The document has no feature 7, and the fillet precedes the feature 12.
    for (producer, owner) in [(7, 5), (12, 5), (12, 12)] {
        let (picks, timeline) = fillet_edges(
            |id| {
                vec![lane(
                    "0",
                    &id(9),
                    &[(rim(producer, 1, [2, 3]), Some(&id(owner)))],
                )]
            },
            None,
        );
        let [picked] = picks.as_slice() else {
            panic!("expected one edge")
        };
        let within = (owner == 5)
            .then(|| NativeOwner::Feature(timeline_feature(&timeline, "Boss1").id.clone()));
        assert_eq!(picked.target, PickTarget::Native { within });
        assert!(matches!(
            picked.native.as_ref().unwrap().value,
            NativeNameValue::Text(_)
        ));
    }
}

#[test]
fn vectors_with_distinct_local_indices_state_distinct_picks() {
    let [first, second] = [rim(5, 1, [2, 3]), rim(5, 2, [1, 3])];
    let (picks, _) = fillet_edges(
        |id| {
            let edges = [&first, &second, &first].map(|hops| (hops.clone(), None));
            vec![lane("0", &id(9), &edges)]
        },
        None,
    );
    assert_eq!(picks.len(), 2);
    assert_ne!(picks[0].target, picks[1].target);
}

#[test]
fn the_lane_of_the_active_configuration_states_the_edges() {
    let [first, second] = [rim(5, 1, [2, 3]), rim(5, 2, [1, 3])];
    let native = |active| {
        let (picks, _) = fillet_edges(
            |id| {
                let other = lane("2", &id(12), &[(second.clone(), None)]);
                vec![
                    lane("0", &id(9), &[(first.clone(), None)]),
                    lane("1", &id(9), &[(second.clone(), None)]),
                    other,
                ]
            },
            active,
        );
        let [picked] = picks.as_slice() else {
            panic!("expected one edge")
        };
        picked.native.clone().unwrap()
    };
    assert_ne!(native(Some(0)), native(Some(1)));
    // The lane of the third stores no edge of the fillet.
    assert_eq!(native(Some(2)), native(Some(0)));
    assert_eq!(native(None), native(Some(0)));
}

/// The operation of the one feature `kind` of a part, of the class `class`
/// with the dimensions `dimensions`, once `lane` has been added to it.
pub(super) fn dressed(
    (tag, class): (&str, &str),
    dimensions: &[(&str, &str)],
    lane: impl FnOnce(&str) -> Vec<FeatureInputLane>,
    check: impl FnOnce(&Feature, &dyn Fn(&str) -> ParameterId, &super::super::typed::Typed<'_>),
) {
    let dimensions = dimensions
        .iter()
        .map(|(name, text)| [r#"<Dimension Name=""#, name, r#"">"#, text, "</Dimension>"].concat())
        .collect::<String>();
    let history = format!(
        r#"<Keywords Name="Part"><{tag} Name="Edge1" id="9">{dimensions}</{tag}></Keywords>"#
    );
    let ir = part_with_history(history.as_bytes(), &[(class, "Edge1", 9)]);
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = native.feature_histories[0].features[0].id.clone();
    native.feature_input_lanes = lane(&record);
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Edge1");
    let parameter = |name: &str| entries.owned(&feature.id, name).unwrap().clone();
    check(feature, &parameter, &typed);
}

/// The operands that the notes of `typed` say a feature leaves unstated.
pub(super) fn unread(feature: &Feature, typed: &super::super::typed::Typed<'_>) -> String {
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let note = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
    let note = note.expect("the operand is named");
    assert!(note.message.contains(feature.id.as_str()));
    note.message.clone()
}

/// How often the notes of `typed` say that the decoder does not resolve a pick
/// of `feature`.
pub(super) fn named_natively(feature: &Feature, typed: &super::super::typed::Typed<'_>) -> usize {
    let note = noted(&typed.operations, SldprtLossCode::DesignOperandNative);
    note.map_or(0, |note| note.message.matches(feature.id.as_str()).count())
}

const FILLET: (&str, &str) = ("Fillet", "Fillet_c");
const CHAMFER: (&str, &str) = ("Chamfer", "Chamfer_c");

fn fillet_section(feature: &Feature) -> &cadmpeg_ir::design::ops::dressup::FilletSection {
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected fillet")
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("expected one edge set")
    };
    section
}

fn fillet_size(feature: &Feature) -> Option<&FilletSize> {
    fillet_section(feature).size.as_ref()
}

fn fillet_profile(feature: &Feature) -> Option<&FilletProfile> {
    fillet_section(feature).profile.as_ref()
}

fn chamfer_size(feature: &Feature) -> Option<&ChamferSize> {
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("expected one set")
    };
    assert_eq!((&set.reference, &set.flip), (&None, &None));
    set.size.as_ref()
}

/// A lane with one edge of `record`, so that the edges are read.
fn one_edge(record: &str) -> Vec<FeatureInputLane> {
    vec![lane("0", record, &[(rim(5, 1, [2, 3]), None)])]
}

#[test]
fn a_fillet_states_its_one_dimension_as_its_radius() {
    for name in ["D1", "Bend"] {
        dressed(FILLET, &[(name, "2mm")], one_edge, |feature, id, typed| {
            let radius = FilletSize::Radius(Dimension::Parameter(id(name)));
            assert_eq!(fillet_size(feature), Some(&radius));
            assert_eq!(
                typed.bound.get(&id(name)),
                Some(&ValueKind::Quantity(Quantity::LENGTH))
            );
            assert_eq!(feature.unstated, None);
            assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
            assert_eq!(named_natively(feature, typed), 1);
        });
    }
}

#[test]
fn a_fillet_whose_edges_are_not_stored_states_an_unread_selection() {
    dressed(
        FILLET,
        &[("D1", "2mm")],
        |_| Vec::new(),
        |feature, id, typed| {
            let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
                panic!("expected fillet")
            };
            let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
                panic!("expected one edge set")
            };
            assert_eq!(edges.picks, Picks::Unread);
            let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
            assert_eq!(fillet_size(feature), Some(&radius));
            assert!(unread(feature, typed).contains("the edges"));
        },
    );
}

/// A dimension beside the radius, with no conic-ratio marker, stays unread.
#[test]
fn a_fillet_with_a_radius_and_other_dimensions_states_the_radius_alone() {
    let dimensions = [("D1", "2mm"), ("D3", "0.5")];
    dressed(FILLET, &dimensions, one_edge, |feature, id, typed| {
        let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
        assert_eq!(fillet_size(feature), Some(&radius));
        assert_eq!(fillet_profile(feature), None);
        assert!(unread(feature, typed).contains("a dimension that no operand holds"));
    });
}

/// A fillet dimension whose text is the conic-ratio marker is the section rho.
#[test]
fn a_fillet_states_a_conic_ratio_beside_its_radius() {
    let dimensions = [("D1", "2mm"), ("D3", "&lt;MOD-RHO&gt;0.5")];
    dressed(FILLET, &dimensions, one_edge, |feature, id, typed| {
        let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
        assert_eq!(fillet_size(feature), Some(&radius));
        let rho = FilletProfile::Conic(ConicShape::Rho {
            rho: Some(Dimension::Parameter(id("D3"))),
        });
        assert_eq!(fillet_profile(feature), Some(&rho));
        assert_eq!(
            typed.bound.get(&id("D1")),
            Some(&ValueKind::Quantity(Quantity::LENGTH))
        );
        assert_eq!(
            typed.bound.get(&id("D3")),
            Some(&ValueKind::Quantity(Quantity::REAL))
        );
        assert_eq!(feature.unstated, None);
        assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
    });
}

/// The radius display on a fillet's only dimension is the radius.
#[test]
fn a_fillet_whose_only_dimension_is_a_radius_display_states_that_radius() {
    dressed(
        FILLET,
        &[("D1", "&lt;MOD-RHO&gt;0.5")],
        one_edge,
        |feature, id, typed| {
            let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
            assert_eq!(fillet_size(feature), Some(&radius));
            assert_eq!(fillet_profile(feature), None);
            assert_eq!(
                typed.bound.get(&id("D1")),
                Some(&ValueKind::Quantity(Quantity::LENGTH))
            );
            assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
        },
    );
}

/// A radius display on `D1` stays the radius beside another length.
#[test]
fn a_fillet_radius_display_on_d1_stays_the_radius() {
    let dimensions = [("D1", "&lt;MOD-RHO&gt;0.5"), ("D3", "2mm")];
    dressed(FILLET, &dimensions, one_edge, |feature, id, typed| {
        let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
        assert_eq!(fillet_size(feature), Some(&radius));
        assert_eq!(fillet_profile(feature), None);
        assert_eq!(
            typed.bound.get(&id("D1")),
            Some(&ValueKind::Quantity(Quantity::LENGTH))
        );
        assert!(!typed.bound.contains_key(&id("D3")));
        assert!(unread(feature, typed).contains("a dimension that no operand holds"));
    });
}

/// A fillet that names no `D1` states its radius in the remaining dimension.
#[test]
fn a_fillet_that_names_no_d1_states_its_radius_in_the_remaining_dimension() {
    let dimensions = [("Bend", "R2mm"), ("D3", "&lt;MOD-RHO&gt;0.5")];
    dressed(FILLET, &dimensions, one_edge, |feature, id, typed| {
        let radius = FilletSize::Radius(Dimension::Parameter(id("Bend")));
        assert_eq!(fillet_size(feature), Some(&radius));
        let rho = FilletProfile::Conic(ConicShape::Rho {
            rho: Some(Dimension::Parameter(id("D3"))),
        });
        assert_eq!(fillet_profile(feature), Some(&rho));
        assert_eq!(
            typed.bound.get(&id("Bend")),
            Some(&ValueKind::Quantity(Quantity::LENGTH))
        );
        assert_eq!(
            typed.bound.get(&id("D3")),
            Some(&ValueKind::Quantity(Quantity::REAL))
        );
        assert!(noted(
            &typed.operations,
            SldprtLossCode::DesignFilletRadiusFromRemaining
        )
        .is_some());
    });
}

/// A rho marker whose number is outside (0, 1) is not the conic ratio.
#[test]
fn a_fillet_rho_marker_outside_the_open_unit_interval_stays_unread() {
    let dimensions = [("D1", "2mm"), ("D3", "&lt;MOD-RHO&gt;1.5")];
    dressed(FILLET, &dimensions, one_edge, |feature, id, typed| {
        let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
        assert_eq!(fillet_size(feature), Some(&radius));
        assert_eq!(fillet_profile(feature), None);
        assert!(unread(feature, typed).contains("a dimension that no operand holds"));
    });
}

#[test]
fn a_fillet_of_several_radii_whose_edges_are_not_established_states_none() {
    let radii = [("D01", "5mm"), ("D02", "6mm"), ("D4", "5mm")];
    dressed(FILLET, &radii, one_edge, |feature, _, typed| {
        assert_eq!(fillet_size(feature), None);
        assert!(unread(feature, typed).contains("the radius of a fillet"));
    });
}

#[test]
fn a_variable_fillet_of_several_radii_leaves_the_law_of_its_controls_unread() {
    let controls = |record: &str| {
        let mut lanes = one_edge(record);
        let edge = &mut lanes[0].edge_selections[0];
        edge.local_edge_ids = vec![28, 36, 4];
        edge.references = edge
            .local_edge_ids
            .iter()
            .map(|&local| {
                vec![FeatureInputComponentPathEntry {
                    instance: Some(0x81a5),
                    type_signature: [0x38, 0x80, 0x3b, 0, 20, 0, 0, 0, 100, 0, 0, 0].into(),
                    local_id: Some(local),
                }]
            })
            .collect();
        lanes
    };
    dressed(
        ("VarFillet", "VarFillet_c"),
        &[("D0", "R50"), ("D01", "R5"), ("D02", "R4")],
        controls,
        |feature, _, typed| {
            assert_eq!(fillet_size(feature), None);
            let unread = unread(feature, typed);
            assert!(unread.contains("the radius at each control of a variable-radius fillet"));
            assert!(!unread.contains("the radius of a fillet"));
        },
    );
}

#[test]
fn a_variable_fillet_states_the_radius_of_each_control() {
    let controls = |record: &str| {
        let mut lanes = one_edge(record);
        let edge = &mut lanes[0].edge_selections[0];
        edge.local_edge_ids = vec![28, 36, 4];
        edge.references = edge
            .local_edge_ids
            .iter()
            .map(|&local| {
                vec![FeatureInputComponentPathEntry {
                    instance: Some(0x81a5),
                    type_signature: [0x38, 0x80, 0x3b, 0, 20, 0, 0, 0, 100, 0, 0, 0].into(),
                    local_id: Some(local),
                }]
            })
            .collect();
        lanes
    };
    dressed(
        ("VarFillet", "VarFillet_c"),
        &[("D0", "R50"), ("D1", "R4")],
        controls,
        |feature, id, typed| {
            let Some(FilletSize::Variable(stations)) = fillet_size(feature) else {
                panic!("expected stations")
            };
            assert_eq!(stations.points.len(), 2);
            for (station, (name, at)) in stations.points.iter().zip([("D0", 0.0), ("D1", 1.0)]) {
                let at = Dimension::Literal(Fraction::new(at).unwrap());
                assert_eq!(
                    station.at,
                    StationAt::Parameter {
                        along: Along::Chain {},
                        fraction: Some(at),
                    }
                );
                assert_eq!(station.value, Some(Dimension::Parameter(id(name))));
                assert_eq!(
                    typed.bound.get(&id(name)),
                    Some(&ValueKind::Quantity(Quantity::LENGTH))
                );
            }
            assert_eq!(feature.unstated, None);
        },
    );
}

#[test]
fn a_fillet_with_no_dimension_and_three_faces_is_a_full_round() {
    let faces = |record: &str| {
        let mut lanes = one_edge(record);
        lanes[0].edge_selections.clear();
        lanes[0].surface_selections = [7, 5, 6]
            .into_iter()
            .map(|local| FeatureInputSurfaceSelection {
                id: format!("face:{local}"),
                parent: "lane".into(),
                ordinal: local,
                offset: u64::from(local),
                selector: 0,
                kind: FeatureInputSurfaceSelectionKind::Component,
                object_name_ref: "name".into(),
                feature_ref: record.into(),
                producer_feature_refs: Vec::new(),
                terminal_feature_ref: None,
                components: vec![FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(local),
                }],
            })
            .collect();
        lanes
    };
    dressed(FILLET, &[], faces, |feature, _, typed| {
        let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
            panic!("expected fillet")
        };
        let [FilletSet::FullRound {
            first: RoundSide::Faces(first),
            center,
            second: RoundSide::Faces(second),
        }] = fillet.sets.as_slice()
        else {
            panic!("expected a full round")
        };
        for (faces, local) in [(center, "5"), (first, "6"), (second, "7")] {
            let Picks::Named(picks) = &faces.picks else {
                panic!("expected a named face")
            };
            let [face] = picks.as_slice() else {
                panic!("expected one face")
            };
            assert_eq!(face.target, PickTarget::Native { within: None });
            assert!(matches!(
                &face.native.as_ref().unwrap().value,
                NativeNameValue::Text(path) if path.as_str().contains(local)
            ));
        }
        assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
        assert_eq!(named_natively(feature, typed), 1);
    });
}

#[test]
fn full_round_faces_name_their_producer() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Producer" id="5"/><Fillet Name="Fillet1" id="9"/></Keywords>"#,
        &[("moExtrusion_c", "Producer", 5), ("moFillet_c", "Fillet1", 9)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let producer = record("Producer");
    let fillet = record("Fillet1");
    let mut lane = EdgeLane::new().lane();
    lane.surface_selections = [2_u32, 4, 6]
        .into_iter()
        .zip(0_u32..)
        .map(|(local, ordinal)| FeatureInputSurfaceSelection {
            id: format!("face:{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: fillet.clone(),
            producer_feature_refs: vec![producer.clone()],
            terminal_feature_ref: Some(producer.clone()),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }],
        })
        .collect();
    native.feature_input_lanes = vec![lane];
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let producer = &timeline_feature(&timeline, "Producer").id;
    let feature = timeline_feature(&timeline, "Fillet1");
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("fillet")
    };
    let [FilletSet::FullRound {
        center,
        first: RoundSide::Faces(first),
        second: RoundSide::Faces(second),
    }] = fillet.sets.as_slice()
    else {
        panic!("full round")
    };
    for (selection, local) in [(center, "2"), (first, "4"), (second, "6")] {
        let Picks::Named(picks) = &selection.picks else {
            panic!("face")
        };
        let [pick] = picks.as_slice() else {
            panic!("one face")
        };
        assert_eq!(
            pick.target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(producer.clone()))
            }
        );
        assert!(
            matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(path) if path.as_str().ends_with(&format!(":{local}")))
        );
    }
    assert!(typed
        .named
        .contains(&(producer.clone(), feature.id.clone())));
}

#[test]
fn a_fillet_with_other_face_counts_does_not_state_a_full_round() {
    for count in [2_u32, 4] {
        let faces = |record: &str| {
            let mut lanes = one_edge(record);
            lanes[0].edge_selections.clear();
            lanes[0].surface_selections = (0..count)
                .map(|local| FeatureInputSurfaceSelection {
                    id: format!("face:{local}"),
                    parent: "lane".into(),
                    ordinal: local,
                    offset: u64::from(local),
                    selector: 0,
                    kind: FeatureInputSurfaceSelectionKind::Component,
                    object_name_ref: "name".into(),
                    feature_ref: record.into(),
                    producer_feature_refs: Vec::new(),
                    terminal_feature_ref: None,
                    components: vec![FeatureInputComponentPathEntry {
                        instance: Some(1),
                        type_signature: [0; 12].into(),
                        local_id: Some(local),
                    }],
                })
                .collect();
            lanes
        };
        dressed(FILLET, &[], faces, |feature, _, _| {
            let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
                panic!("expected fillet");
            };
            assert!(fillet
                .sets
                .iter()
                .all(|set| !matches!(set, FilletSet::FullRound { .. })));
        });
    }
}

#[test]
fn a_chamfer_of_one_length_states_its_distance() {
    dressed(CHAMFER, &[("D1", "2mm")], one_edge, |feature, id, typed| {
        let distance = ChamferSize::Distance(Dimension::Parameter(id("D1")));
        assert_eq!(chamfer_size(feature), Some(&distance));
        assert_eq!(
            typed.bound.get(&id("D1")),
            Some(&ValueKind::Quantity(Quantity::LENGTH))
        );
        assert_eq!(feature.unstated, None);
    });
}

#[test]
fn a_chamfer_of_two_lengths_states_them_in_the_order_of_their_numbers() {
    let orders = [
        [("D1", "2mm"), ("D3", "3mm")],
        [("D3", "3mm"), ("D1", "2mm")],
    ];
    for lengths in orders {
        dressed(CHAMFER, &lengths, one_edge, |feature, id, typed| {
            let distances = ChamferSize::Distances {
                first: Some(Dimension::Parameter(id("D1"))),
                second: Some(Dimension::Parameter(id("D3"))),
            };
            assert_eq!(chamfer_size(feature), Some(&distances));
            assert!(unread(feature, typed).contains("reference face and the flip"));
            let order = noted(
                &typed.operations,
                SldprtLossCode::FeatureChamferDistanceOrderAssumed,
            );
            assert!(order.is_none());
        });
    }
}

#[test]
fn a_chamfer_of_two_lengths_without_numbered_names_keeps_their_record_order() {
    for lengths in [
        [("Second", "3mm"), ("First", "2mm")],
        [("D3", "3mm"), ("Width", "2mm")],
    ] {
        let names = lengths.map(|(name, _)| name);
        dressed(CHAMFER, &lengths, one_edge, |feature, id, typed| {
            let distances = ChamferSize::Distances {
                first: Some(Dimension::Parameter(id(names[0]))),
                second: Some(Dimension::Parameter(id(names[1]))),
            };
            assert_eq!(chamfer_size(feature), Some(&distances));
            let order = noted(
                &typed.operations,
                SldprtLossCode::FeatureChamferDistanceOrderAssumed,
            )
            .expect("the record order is charged");
            assert!(order.message.contains(feature.id.as_str()));
        });
    }
}

#[test]
fn a_chamfer_of_a_length_and_an_angle_tells_them_apart_by_their_text() {
    let orders = [
        [("D1", "2mm"), ("D2", "45\u{b0}")],
        [("D2", "45\u{b0}"), ("D1", "2mm")],
        [("Angle", "45\u{b0}"), ("Length", "2mm")],
    ];
    for dimensions in orders {
        let mut names = dimensions.map(|(name, _)| name);
        if names[0] == "Angle" || names[0] == "D2" {
            names.reverse();
        }
        dressed(CHAMFER, &dimensions, one_edge, |feature, id, typed| {
            let size = ChamferSize::DistanceAngle {
                distance: Some(Dimension::Parameter(id(names[0]))),
                angle: Some(Dimension::Parameter(id(names[1]))),
            };
            assert_eq!(chamfer_size(feature), Some(&size));
            assert_eq!(
                typed.bound.get(&id(names[0])),
                Some(&ValueKind::Quantity(Quantity::LENGTH))
            );
            assert_eq!(
                typed.bound.get(&id(names[1])),
                Some(&ValueKind::Quantity(Quantity::ANGLE))
            );
            assert!(unread(feature, typed).contains("reference face and the flip"));
        });
    }
}

/// The lane of a chamfer `record` whose mark records hold four edges
/// `copies` times, whose edge list holds no vectors and whose end block holds
/// the first edge again. A compound-file stream opens with a u16 and a class
/// declaration; a block-container stream opens with a u32 count.
fn record_edge_lane(record: &str, compound: bool, copies: usize) -> Vec<FeatureInputLane> {
    let mut opening = EdgeLane::new();
    if compound {
        opening.compound_opening("suObList");
    }
    let sides = (1..=4)
        .map(|side| (rim(5, side, [side + 10, side + 20]), None))
        .collect::<Vec<(_, Option<&str>)>>();
    let mut edges = (0..copies)
        .flat_map(|_| sides.iter().cloned())
        .collect::<Vec<_>>();
    edges.push(sides[0].clone());
    let mut lane = lane_from(opening, "0", record, &edges);
    let (records, repeated) = lane.edge_selections.split_at_mut(sides.len());
    for (index, vector) in (sides.len()..).zip(repeated) {
        vector.local_edge_ids = records[index % sides.len()].local_edge_ids.clone();
    }
    let end = edges.len() - 1;
    for vector in &mut lane.edge_selections[..end] {
        vector.mark_reference = true;
    }
    vec![lane]
}

/// The picks of the one edge set of a chamfer.
fn chamfer_picks(feature: &Feature) -> &[Picked] {
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("expected one set")
    };
    let Picks::Named(picks) = &set.edges.picks else {
        panic!("expected named edges")
    };
    picks.as_slice()
}

#[test]
fn a_chamfer_whose_end_edge_repeats_a_record_edge_takes_the_record_edges() {
    for compound in [true, false] {
        let lanes = |record: &str| record_edge_lane(record, compound, 1);
        dressed(CHAMFER, &[("D1", "2mm")], lanes, |feature, _, typed| {
            assert_eq!(chamfer_picks(feature).len(), 4);
            let note = noted(
                &typed.operations,
                SldprtLossCode::FeatureChamferRecordEdgesAssumed,
            )
            .expect("the record edges are charged");
            assert!(note.message.contains(feature.id.as_str()));
            assert!(note
                .message
                .contains("can name further edges that it does not blend"));
        });
    }
}

#[test]
fn a_chamfer_whose_mark_records_repeat_their_edges_takes_each_edge_once() {
    let lanes = |record: &str| record_edge_lane(record, false, 2);
    dressed(CHAMFER, &[("D1", "2mm")], lanes, |feature, _, _| {
        assert_eq!(chamfer_picks(feature).len(), 4);
    });
}

#[test]
fn a_chamfer_whose_mark_records_name_one_edge_keeps_its_end_edge() {
    let lanes = |record: &str| {
        let side = (rim(5, 1, [11, 21]), None);
        let edges = [side.clone(), side.clone(), side];
        let mut lane = lane_from(EdgeLane::new(), "0", record, &edges);
        let ids = lane.edge_selections[0].local_edge_ids.clone();
        for vector in &mut lane.edge_selections {
            vector.local_edge_ids = ids.clone();
        }
        for vector in &mut lane.edge_selections[..2] {
            vector.mark_reference = true;
        }
        vec![lane]
    };
    dressed(CHAMFER, &[("D1", "2mm")], lanes, |feature, _, typed| {
        assert_eq!(chamfer_picks(feature).len(), 1);
        let note = noted(
            &typed.operations,
            SldprtLossCode::FeatureChamferRecordEdgesAssumed,
        );
        assert!(note.is_none());
    });
}

#[test]
fn a_chamfer_whose_mark_records_share_a_path_takes_the_edges_their_hops_name() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss1" id="5"/><Chamfer Name="Chamfer1" id="9"><Dimension Name="D1">2mm</Dimension></Chamfer></Keywords>"#,
        &[("moExtrusion_c", "Boss1", 5), (CHAMFER.1, "Chamfer1", 9)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let id = |source| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.source_value() == Some(source))
            .unwrap()
            .id
            .clone()
    };
    let producer = id(5);
    let first = (rim(5, 1, [11, 21]), Some(producer.as_str()));
    let second = (rim(5, 2, [12, 22]), Some(producer.as_str()));
    let mut lane = lane("0", &id(9), &[first.clone(), second, first]);
    let ids = lane.edge_selections[0].local_edge_ids.clone();
    for vector in &mut lane.edge_selections {
        vector.local_edge_ids = ids.clone();
    }
    for vector in &mut lane.edge_selections[..2] {
        vector.mark_reference = true;
    }
    native.feature_input_lanes = vec![lane];
    let (timeline, _, typed) = typed_timeline_of(&ir, &native, None);
    let feature = timeline_feature(&timeline, "Chamfer1");
    let picks = chamfer_picks(feature);
    assert_eq!(picks.len(), 2);
    assert!(picks
        .iter()
        .all(|pick| matches!(&pick.target, PickTarget::Entity(TopoName::Bounded { .. }))));
    let note = noted(
        &typed.operations,
        SldprtLossCode::FeatureChamferRecordEdgesAssumed,
    )
    .expect("the record edges are charged");
    assert!(note.message.contains(feature.id.as_str()));
}

#[test]
fn a_chamfer_of_other_dimensions_states_no_size() {
    for dimensions in [&[][..], &[("D1", "1mm"), ("D2", "2mm"), ("D3", "3mm")]] {
        dressed(CHAMFER, dimensions, one_edge, |feature, _, typed| {
            assert_eq!(chamfer_size(feature), None);
            assert!(unread(feature, typed).contains("the size of a chamfer"));
        });
    }
}

#[test]
fn a_distance_angle_chamfer_keeps_the_stored_distance_its_display_text_rounds() {
    use crate::design_read::parameters::ParameterValue;
    use cadmpeg_ir::scalar::Length;

    // The distance displays 0.03, two places of the document's unit, while its
    // record stores 0.03125 in; the angle states its own unit.
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Chamfer Name="Edge1" id="9"><Dimension Name="D1">0.03</Dimension><Dimension Name="D2">45deg</Dimension></Chamfer></Keywords>"#,
        &[(CHAMFER.1, "Edge1", 9)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = native.feature_histories[0].features[0].id.clone();
    native.feature_input_lanes = one_edge(&record);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    let stored = Length::new(0.79375).unwrap();
    read.parameters
        .iter_mut()
        .find(|parameter| parameter.name == "D1")
        .unwrap()
        .value = Some(ParameterValue::Length(stored));
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, entries, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Edge1");
    let id = |name: &str| entries.owned(&feature.id, name).unwrap().clone();
    let size = ChamferSize::DistanceAngle {
        distance: Some(Dimension::Parameter(id("D1"))),
        angle: Some(Dimension::Parameter(id("D2"))),
    };
    assert_eq!(chamfer_size(feature), Some(&size));
    assert_eq!(
        entries.held(&id("D1")),
        Some(&(ValueKind::Quantity(Quantity::LENGTH), Some(stored.get())))
    );
    assert_eq!(
        entries.held(&id("D2")),
        Some(&(
            ValueKind::Quantity(Quantity::ANGLE),
            Some(
                crate::history::literals::parse_angle_rad("45deg")
                    .unwrap()
                    .get()
            )
        ))
    );
    assert_eq!(
        typed.bound.get(&id("D1")),
        Some(&ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(
        typed.bound.get(&id("D2")),
        Some(&ValueKind::Quantity(Quantity::ANGLE))
    );
    assert!(unread(feature, &typed).contains("reference face and the flip"));
}
