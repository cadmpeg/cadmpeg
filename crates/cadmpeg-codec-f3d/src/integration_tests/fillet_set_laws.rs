// SPDX-License-Identifier: Apache-2.0
//! The sizes and the settings that a design states for the sets of a Fillet.

use std::io::Cursor;

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, scalar, wire};
use crate::test_support::fillet_set_fixture::{
    f3d_with_clear_run_flag, f3d_with_earlier_fillet, f3d_with_fillet,
    f3d_with_fillet_edge_past_a_position, f3d_with_paired_fillet_weights, Law, PairedWeights, Set,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

fn fillet(sets: &[Set]) -> (Value, Vec<Value>) {
    let (ir, stated, assumed) = decoded(sets);
    assert_eq!(assumed, 0);
    (ir, stated)
}

fn decoded(sets: &[Set]) -> (Value, Vec<Value>, usize) {
    let (ir, stated, losses) = read(&f3d_with_fillet(&synthetic_geometry_smbh(), sets));
    let assumed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureFilletSetFlagAssumed.kind())
        .count();
    (ir, stated, assumed)
}

fn read(bytes: &[u8]) -> (Value, Vec<Value>, Vec<LossNote>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    assert!(
        !rows(&ir["design"]["features"]).is_empty(),
        "the generated design states no feature: {:#?}",
        result.report().losses
    );
    let mut fillets = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "fillet");
    let fillet = fillets
        .next()
        .unwrap_or_else(|| panic!("a fillet: {}", ir["design"]["features"]));
    assert!(fillets.next().is_none(), "one fillet");
    let stated = rows(&fillet["value"]["sets"]).to_vec();
    (ir, stated, result.report().losses.clone())
}

#[test]
fn an_edge_recipe_that_a_position_divides_is_read_with_the_assumption_reported() {
    let sets = [Set::new(Law::Radius(0.2))];
    let read = |bytes: &[u8]| {
        let result = crate::test_support::native_fixture::decode_full(bytes);
        let native = crate::test_support::native_fixture::f3d_native(result.ir());
        let code = F3dLossCode::FeatureEdgeOperandIntervalAssumed.kind();
        let unplaced = F3dLossCode::FeaturePositionOrderAssumed.kind();
        let losses = &result.report().losses;
        assert!(losses.iter().all(|loss| loss.code != unplaced));
        (
            native
                .design_edge_operands
                .iter()
                .map(cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand::record_index)
                .collect::<Vec<_>>(),
            losses.iter().filter(|loss| loss.code == code).count(),
        )
    };
    let smbh = synthetic_geometry_smbh();
    assert_eq!(read(&f3d_with_fillet(&smbh, &sets)), (Vec::new(), 0));
    assert_eq!(
        read(&f3d_with_fillet_edge_past_a_position(&smbh, &sets)),
        (vec![1505], 1)
    );
}

fn assert_set(ir: &Value, set: &Value, kind: &str, sizes: &[f64], profile: Option<&str>) {
    let section = &set["section"];
    let size = &section["size"];
    assert_eq!(size["kind"], kind, "{set}");
    let stated = match kind {
        "offsets" => ["first", "second"]
            .map(|side| scalar(ir, &size["value"][side]))
            .to_vec(),
        "variable" => rows(&size["value"]["points"])
            .iter()
            .map(|point| scalar(ir, &point["value"]))
            .collect(),
        _ => vec![scalar(ir, &size["value"])],
    };
    assert_eq!(stated.len(), sizes.len(), "{set}");
    for (stated, expected) in stated.iter().zip(sizes) {
        assert!((stated - expected).abs() < 1e-9, "{stated}: {set}");
    }
    assert_eq!(section["profile"]["kind"].as_str(), profile, "{set}");
}

fn propagation(set: &Value) -> &Value {
    &set["edges"]["picks"]["value"]["terms"][0]["propagation"]["kind"]
}

fn offsets(reversed: bool) -> Set {
    Set {
        reversed,
        curvature_continuity: true,
        ..Set::new(Law::Offsets([0.2, 0.4]))
    }
}

#[test]
fn the_flags_of_every_law_but_two_offsets_are_stated_without_a_loss() {
    let variable = || Law::Variable {
        ends: [0.1, 0.2],
        middle: Vec::new(),
    };
    for (law, kind, sizes) in [
        (Law::Radius(0.1), "radius", &[1.0][..]),
        (Law::Chord(0.2), "chord", &[2.0]),
        (variable(), "variable", &[1.0, 2.0]),
    ] {
        let (ir, sets) = fillet(&[Set {
            curvature_continuity: true,
            tangent_chain: false,
            ..Set::new(law)
        }]);
        assert_set(&ir, &sets[0], kind, sizes, Some("curvature_continuous"));
        assert_eq!(propagation(&sets[0]), "off", "{kind}");
    }
}

#[test]
fn a_two_offset_set_charges_either_continuity_and_states_its_tangent_chain() {
    for curvature_continuity in [false, true] {
        for (tangent_chain, stated) in [(false, "off"), (true, "connected")] {
            let (ir, sets, assumed) = decoded(&[Set {
                curvature_continuity,
                tangent_chain,
                ..offsets(false)
            }]);
            assert_set(&ir, &sets[0], "offsets", &[2.0, 4.0], None);
            assert_eq!(propagation(&sets[0]), stated);
            assert_eq!(assumed, 1);
        }
    }
}

#[test]
fn one_fillet_states_the_law_of_each_of_its_sets() {
    let (ir, sets, assumed) = decoded(&[
        Set::new(Law::Radius(0.1)),
        Set::new(Law::Chord(0.2)),
        Set::new(Law::Variable {
            ends: [0.1, 0.2],
            middle: Vec::new(),
        }),
        offsets(true),
    ]);
    assert_eq!(assumed, 1);
    let [radius, chord, variable, reversed] = sets.as_slice() else {
        panic!("four sets: {sets:?}")
    };
    assert_set(&ir, radius, "radius", &[1.0], Some("circular"));
    assert_set(&ir, chord, "chord", &[2.0], Some("circular"));
    assert_set(&ir, variable, "variable", &[1.0, 2.0], Some("circular"));
    assert_set(&ir, reversed, "offsets", &[4.0, 2.0], None);
}

#[test]
fn a_clear_run_flag_is_a_loss_and_the_sets_are_still_read() {
    let sets = [Set::new(Law::Radius(0.1)), Set::new(Law::Chord(0.2))];
    let unread = |losses: &[LossNote]| {
        losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureFilletRunFlagUnread.kind())
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    let (ir, stated, losses) = read(&f3d_with_clear_run_flag(&synthetic_geometry_smbh(), &sets));
    let messages = unread(&losses);
    assert_eq!(messages.len(), 1, "{losses:#?}");
    assert!(
        messages[0].contains(":design-parameter-scope#"),
        "{}",
        messages[0]
    );
    let [radius, chord] = stated.as_slice() else {
        panic!("two sets: {stated:?}")
    };
    assert_set(&ir, radius, "radius", &[1.0], Some("circular"));
    assert_set(&ir, chord, "chord", &[2.0], Some("circular"));

    let (_, _, losses) = read(&f3d_with_fillet(&synthetic_geometry_smbh(), &sets));
    assert!(unread(&losses).is_empty(), "{losses:#?}");
    let assumed = F3dLossCode::FeatureFilletSetVersionAssumed.kind();
    assert!(losses.iter().all(|loss| loss.code != assumed));
}

#[test]
fn an_earlier_set_version_is_charged_as_assumed() {
    let smbh = synthetic_geometry_smbh();
    for (version, corner) in [(9, 1), (9, 0), (7, 1), (7, 0)] {
        let (ir, sets, losses) = read(&f3d_with_earlier_fillet(&smbh, version, corner));
        assert_eq!(sets.len(), 1);
        assert_set(&ir, &sets[0], "radius", &[1.0], None);
        let count = |code: F3dLossCode| {
            let code = code.kind();
            losses.iter().filter(|loss| loss.code == code).count()
        };
        assert_eq!(
            count(F3dLossCode::FeatureFilletSetVersionAssumed),
            1,
            "version {version}, corner {corner}"
        );
        assert_eq!(count(F3dLossCode::FeatureFilletSetListNative), 0);
    }
}

#[test]
fn the_reference_table_gives_a_set_the_weight_that_it_does_not_name() {
    for (layouts, weights) in [
        ([4, 4], [None, Some(1.1)]),
        ([4, 4], [Some(0.9), None]),
        ([4, 4], [Some(0.9), Some(1.1)]),
        ([9, 4], [Some(0.9), Some(1.1)]),
    ] {
        for is_chain_off in [false, true] {
            let paired = PairedWeights {
                layouts,
                weights,
                is_radius_first: false,
                is_crossed: false,
                is_last_weight_unlisted: false,
                is_radius_shared: false,
                is_chain_off,
            };
            let bytes = f3d_with_paired_fillet_weights(&synthetic_geometry_smbh(), paired);
            let (ir, sets, losses) = read(&bytes);
            let native = F3dLossCode::FeatureFilletSetListNative.kind();
            assert!(losses.iter().all(|loss| loss.code != native));
            let assumed = F3dLossCode::FeatureFilletSetVersionAssumed.kind();
            assert!(losses.iter().any(|loss| loss.code == assumed));
            assert_eq!(sets.len(), 2);
            for ((set, radius), expected) in sets.iter().zip([1.0, 2.0]).zip(weights) {
                assert_set(&ir, set, "radius", &[radius], None);
                let weight = &set["section"]["weight"];
                let stated = (!weight.is_null()).then(|| scalar(&ir, weight));
                assert_eq!(stated, expected, "{layouts:?} {weights:?} {is_chain_off}");
            }
        }
    }
}

fn paired_weights(paired: PairedWeights) -> (Vec<Option<f64>>, Vec<LossNote>) {
    let bytes = f3d_with_paired_fillet_weights(&synthetic_geometry_smbh(), paired);
    let (ir, sets, losses) = read(&bytes);
    let weights = sets.iter().map(|set| {
        let weight = &set["section"]["weight"];
        (!weight.is_null()).then(|| scalar(&ir, weight))
    });
    (weights.collect(), losses)
}

#[test]
fn the_radius_groups_state_a_list_with_a_set_that_names_no_weight() {
    let assumed = F3dLossCode::FeatureFilletSetVersionAssumed;
    let omitted = F3dLossCode::FeatureDesignOperandOmitted;
    let conflict = F3dLossCode::FeatureFilletSetConflict;
    for (layouts, is_radius_first, is_crossed, is_last_weight_unlisted, expected, code) in [
        ([4, 4], true, false, false, [Some(1.1), Some(0.9)], assumed),
        ([9, 4], true, false, false, [Some(1.1), Some(0.9)], conflict),
        ([9, 4], false, true, false, [Some(0.9), Some(1.1)], conflict),
        ([4, 4], false, false, true, [Some(0.9), None], omitted),
    ] {
        let (weights, losses) = paired_weights(PairedWeights {
            layouts,
            weights: [Some(0.9), Some(1.1)],
            is_radius_first,
            is_crossed,
            is_last_weight_unlisted,
            is_radius_shared: false,
            is_chain_off: false,
        });
        assert_eq!(weights, expected, "{layouts:?}");
        let is_charged = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
        assert!(is_charged(code), "{layouts:?}");
        assert!(is_charged(assumed), "{layouts:?}");
        assert_eq!(is_charged(conflict), layouts == [9, 4]);
    }
}

#[test]
fn a_radius_group_that_differs_from_a_list_with_an_unnamed_weight_is_valid() {
    let paired = PairedWeights {
        layouts: [9, 4],
        weights: [Some(0.9), Some(1.1)],
        is_radius_first: false,
        is_crossed: true,
        is_last_weight_unlisted: false,
        is_radius_shared: false,
        is_chain_off: false,
    };
    let bytes = f3d_with_paired_fillet_weights(&synthetic_geometry_smbh(), paired);
    let result = crate::test_support::native_fixture::decode_full(&bytes);
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    assert_eq!(native.design_fillet_radius_groups.len(), 2);
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).unwrap()
    });
    for group in &native.design_fillet_radius_groups {
        assert!(findings
            .iter()
            .all(|finding| finding.entity.as_deref() != Some(group.id.as_str())));
    }
}

#[test]
fn the_sets_of_an_edge_and_a_face_group_share_one_weight() {
    for is_radius_first in [false, true] {
        let (weights, losses) = paired_weights(PairedWeights {
            layouts: [4, 4],
            weights: [Some(0.9), None],
            is_radius_first,
            is_crossed: false,
            is_last_weight_unlisted: false,
            is_radius_shared: true,
            is_chain_off: false,
        });
        assert_eq!(weights, [Some(0.9), Some(0.9)], "{is_radius_first}");
        let code = F3dLossCode::FeatureFilletSetVersionAssumed.kind();
        assert!(losses.iter().any(|loss| loss.code == code));
    }
}

#[test]
fn the_fillet_types_of_committed_designs_are_the_types_that_select_the_forms() {
    use crate::design::decode::scopes::fillet_set::{SCOPE_TYPE_GUID, SET_TYPE_GUID};

    for bytes in [
        &include_bytes!("../../../../corpus/f3d/fillet_three_edges_at_corner.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/fillet_two_components.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/combine_join_then_fillet.f3d")[..],
    ] {
        let result = crate::test_support::native_fixture::decode_full(bytes);
        let native = crate::test_support::native_fixture::f3d_native(result.ir());
        let stored_type = |record: u32| {
            let mut rows = native.design_types.iter().filter(|row| {
                row.entities
                    .values()
                    .any(|entity| *entity == u64::from(record))
            });
            let row = rows.next().expect("a type row for the record");
            assert!(rows.next().is_none(), "one type row for record {record}");
            (row.type_guid.as_str().to_ascii_uppercase(), row.version)
        };
        let mut sets = 0;
        for scope in &native.design_parameter_scopes {
            let Some(list) = scope.fillet_sets() else {
                continue;
            };
            assert_eq!(
                stored_type(scope.record_index),
                (SCOPE_TYPE_GUID.to_owned(), 3)
            );
            for set in &list.sets {
                assert_eq!(
                    stored_type(set.record_index),
                    (SET_TYPE_GUID.to_owned(), 10)
                );
                sets += 1;
            }
        }
        assert!(sets > 0);
    }
}

#[test]
fn a_radius_group_with_a_station_at_an_end_of_the_chain_is_invalid() {
    let invalid = |position: f64| {
        let sets = [Set::new(Law::Variable {
            ends: [0.1, 0.2],
            middle: vec![[position, 0.3]],
        })];
        let result = crate::test_support::native_fixture::decode_full(&f3d_with_fillet(
            &synthetic_geometry_smbh(),
            &sets,
        ));
        crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, result.ir()).unwrap()
        })
        .iter()
        .filter(|finding| {
            finding.message
                == "Fusion Design Fillet radius group has an invalid parameter assignment"
        })
        .count()
    };
    assert_eq!(invalid(0.5), 0);
    assert_eq!(invalid(0.0), 1);
}
