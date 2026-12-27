// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendPosition, BendQuantity, Flange, FlangeHeight, FlangeWidth, HeightDatum,
    RadiusSide, ReliefShape, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::Picks;

use crate::test_support::{flange_document, variable_table, FlangeSpec};

const EPS_VALUE: f64 = 1e-9;

fn decode(specs: &[FlangeSpec]) -> DecodeResult {
    decode_with(specs, &[])
}

fn decode_with(specs: &[FlangeSpec], streams: &[(&str, Vec<u8>)]) -> DecodeResult {
    crate::test_support::decode(flange_document(specs, streams))
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn sheet_metal(result: &DecodeResult, index: usize) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) =
        &result.ir().design.features[index].definition.operation
    else {
        panic!("expected a sheet-metal operation");
    };
    sheet
}

fn flange(result: &DecodeResult, index: usize) -> &Flange {
    let SheetMetalKind::Flange(flange) = &sheet_metal(result, index).kind else {
        panic!("expected a flange");
    };
    flange
}

fn millimetres(dimension: Option<&Dimension<cadmpeg_ir::scalar::PositiveLength>>) -> f64 {
    let Some(Dimension::Literal(value)) = dimension else {
        panic!("expected a literal length");
    };
    value.get()
}

fn radius_millimetres(dimension: Option<&Dimension<cadmpeg_ir::scalar::NonNegativeLength>>) -> f64 {
    let Some(Dimension::Literal(value)) = dimension else {
        panic!("expected a literal length");
    };
    value.get()
}

#[test]
fn full_edge_flange_states_its_fields() {
    let result = decode(&[FlangeSpec::default()]);
    let flange = flange(&result, 0);
    let Some(FlangeHeight::Distance(Dimension::Literal(height))) = &flange.height else {
        panic!("expected a distance height");
    };
    assert!((height.get() - 10.0).abs() <= EPS_VALUE);
    assert_eq!(flange.height_datum, Some(HeightDatum::OuterSharp));
    let Some(Dimension::Literal(angle)) = &flange.angle else {
        panic!("expected a literal angle");
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() <= EPS_VALUE);
    assert_eq!(flange.width, Some(FlangeWidth::Full));
    assert!((radius_millimetres(flange.bend.radius.as_ref()) - 3.0).abs() <= EPS_VALUE);
    assert_eq!(flange.bend.radius_side, Some(RadiusSide::Inside));
    assert!(flange.bend.relief.is_none());
    assert_eq!(flange.position, Some(BendPosition::MaterialInside));
    let Picks::Named(picks) = &flange.edges.picks else {
        panic!("expected a stated edge");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(sheet_metal(&result, 0)
        .native_options
        .keys()
        .all(|key| !key.as_str().ends_with("_overrides_rule")));
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn entered_angle_is_the_half_turn_less_the_turn() {
    let result = decode(&[FlangeSpec {
        angle: std::f64::consts::FRAC_PI_3,
        ..FlangeSpec::default()
    }]);
    let Some(Dimension::Literal(angle)) = &flange(&result, 0).angle else {
        panic!("expected a literal angle");
    };
    assert!((angle.get() - 2.0 * std::f64::consts::FRAC_PI_3).abs() <= EPS_VALUE);
}

fn setbacks(result: &DecodeResult) -> (f64, f64) {
    let Some(FlangeWidth::FromEnds {
        first: Some(Dimension::Literal(first)),
        second: Some(Dimension::Literal(second)),
    }) = &flange(result, 0).width
    else {
        panic!("expected setbacks from both ends");
    };
    (first.get(), second.get())
}

#[test]
fn offset_from_the_start_leaves_the_rest_of_the_edge_at_the_end() {
    let result = decode(&[FlangeSpec {
        extent: 138.0,
        offset: 0.005,
        partial_width: 0.012,
        ..FlangeSpec::default()
    }]);
    let (first, second) = setbacks(&result);
    assert!((first - 5.0).abs() <= EPS_VALUE);
    assert!((second - 23.0).abs() <= EPS_VALUE);
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn offset_and_width_past_the_edge_end_leave_the_width_unread() {
    for extent in [138.0, 139.0] {
        let result = decode(&[FlangeSpec {
            extent,
            offset: 0.03,
            partial_width: 0.02,
            ..FlangeSpec::default()
        }]);
        assert!(flange(&result, 0).width.is_none());
        assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
    }
}

#[test]
fn from_ends_extent_states_the_setbacks_and_shifts_the_relief_type() {
    let result = decode(&[FlangeSpec {
        extent: 140.0,
        offset: 0.003,
        partial_width: 0.008,
        relief_type: 52.0,
        relief_width: 0.0015,
        relief_length: 0.003,
        ..FlangeSpec::default()
    }]);
    let flange = flange(&result, 0);
    let Some(FlangeWidth::FromEnds {
        first: Some(Dimension::Literal(first)),
        second: Some(Dimension::Literal(second)),
    }) = &flange.width
    else {
        panic!("expected setbacks from both ends");
    };
    assert!((first.get() - 3.0).abs() <= EPS_VALUE);
    assert!((second.get() - 8.0).abs() <= EPS_VALUE);
    let relief = flange.bend.relief.as_ref().unwrap();
    assert_eq!(relief.shape, Some(ReliefShape::Obround));
    assert!((millimetres(relief.width.as_ref()) - 1.5).abs() <= EPS_VALUE);
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn square_relief_is_a_native_shape_and_a_zero_length_stays_native_with_a_loss() {
    let result = decode(&[FlangeSpec {
        relief_type: 51.0,
        ..FlangeSpec::default()
    }]);
    let relief = flange(&result, 0).bend.relief.as_ref().unwrap();
    let Some(ReliefShape::Native(name)) = &relief.shape else {
        panic!("expected a native shape");
    };
    assert_eq!(name.as_str(), "square");
    assert!((millimetres(relief.width.as_ref()) - 1.0).abs() <= EPS_VALUE);
    assert!(relief.depth.is_none());
    let options = &sheet_metal(&result, 0).native_options;
    let Some((_, NativeOption::Length(Dimension::Literal(length)))) = options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:relief_length")
    else {
        panic!("expected the stored relief length");
    };
    assert!(length.get().abs() <= EPS_VALUE);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "sheet-metal.flange-field-unread"
            && loss.message.contains("relief length is zero")
    }));
}

#[test]
fn radius_without_a_relation_overrides_the_rule() {
    let result = decode_with_rule(FlangeSpec {
        radius: 0.002,
        radius_bound: false,
        ..FlangeSpec::default()
    });
    assert!((radius_millimetres(flange(&result, 0).bend.radius.as_ref()) - 2.0).abs() <= EPS_VALUE);
    let options = &sheet_metal(&result, 0).native_options;
    let overrides: Vec<_> = options
        .iter()
        .filter(|(key, _)| key.as_str().ends_with("_overrides_rule"))
        .collect();
    assert_eq!(overrides.len(), 1);
    let (key, value) = overrides[0];
    assert_eq!(key.as_str(), "solidedge:bend_radius_overrides_rule");
    assert_eq!(value, &NativeOption::Bool(Dimension::Literal(true)));
}

#[test]
fn a_flange_keeps_its_readable_edge_beside_an_unread_record() {
    let result = decode(&[FlangeSpec {
        unread_edge_records: 1,
        ..FlangeSpec::default()
    }]);
    let Picks::Named(picks) = &flange(&result, 0).edges.picks else {
        panic!("expected the readable edge");
    };
    let picks = picks.as_slice();
    assert_eq!(picks.len(), 2);
    assert!(picks[0].witness.is_some());
    assert!(picks[1].witness.is_none() && picks[1].native.is_some());
    let reasons = |text: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code.local_code() == "sheet-metal.flange-field-unread"
                    && loss.message.contains(text)
            })
            .count()
    };
    assert_eq!(reasons("a record of the edge object does not read"), 1);
    assert_eq!(reasons("does not store a straight edge"), 0);
}

#[test]
fn values_bound_to_document_variables_follow_the_rule() {
    // §15.3: a value that has a relation follows the document variable. With
    // a rule stated, the feature leaves those fields `None` (the rule's value)
    // and states only the values set on the flange.
    let records: Vec<(u32, f64)> = (2..=13).map(|index| (index, 0.001)).collect();
    let rule = || vec![("CustomPropertyVariableInfo", variable_table(12, &records))];
    let spec = FlangeSpec {
        relief_type: 51.0,
        relief_width: 0.0015,
        relief_length: 0.003,
        ..FlangeSpec::default()
    };
    let bound = decode_with(std::slice::from_ref(&spec), &rule());
    let found = flange(&bound, 0);
    assert!(found.bend.radius.is_none());
    let relief = found.bend.relief.as_ref().unwrap();
    assert!(relief.width.is_none());
    assert!(relief.depth.is_none());

    let own = decode_with(
        &[FlangeSpec {
            radius: 0.002,
            radius_bound: false,
            ..spec
        }],
        &rule(),
    );
    assert!((radius_millimetres(flange(&own, 0).bend.radius.as_ref()) - 2.0).abs() <= EPS_VALUE);
}

fn decode_with_rule(spec: FlangeSpec) -> DecodeResult {
    let records: Vec<(u32, f64)> = (2..=13)
        .map(|index| {
            (
                index,
                match index {
                    8 => 0.33,
                    13 => 0.0,
                    _ => 0.001,
                },
            )
        })
        .collect();
    decode_with(
        &[spec],
        &[("CustomPropertyVariableInfo", variable_table(12, &records))],
    )
}

fn option<'a>(result: &'a DecodeResult, name: &str) -> Option<&'a NativeOption> {
    sheet_metal(result, 0)
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}"))
        .map(|(_, value)| value)
}

fn bend_value_losses(result: &DecodeResult) -> usize {
    codes(result)
        .iter()
        .filter(|code| *code == "sheet-metal.bend-value-unstated")
        .count()
}

#[test]
fn own_bend_deduction_and_allowance_are_stated_for_each_extent_layout() {
    for extent in [134.0, 135.0, 138.0, 139.0, 140.0] {
        for (bend_method, name, millimetres) in
            [(1.0, "bend_deduction", 1.7), (2.0, "bend_allowance", 2.3)]
        {
            let result = decode_with_rule(FlangeSpec {
                extent,
                bend_method,
                bend_deduction: 0.0017,
                bend_allowance: 0.0023,
                bend_method_bound: false,
                bend_values_bound: false,
                ..FlangeSpec::default()
            });
            let Some(NativeOption::Length(Dimension::Literal(value))) = option(&result, name)
            else {
                panic!("expected a literal {name}");
            };
            assert!((value.get() - millimetres).abs() <= EPS_VALUE);
            assert!(option(&result, "neutral_factor").is_none());
            assert_eq!(bend_value_losses(&result), 0);
            let Some(BendAllowance::Equations(equations)) = &sheet_metal(&result, 0).allowance
            else {
                panic!("expected the flat length of the bend zone");
            };
            assert_eq!(equations.yields, BendQuantity::Allowance);
        }
    }
}

/// The value is finite in metres and not in millimetres.
#[test]
fn a_bend_value_without_a_length_is_reported() {
    for bend_method in [1.0, 2.0] {
        let result = decode_with_rule(FlangeSpec {
            bend_method,
            bend_deduction: f64::MAX,
            bend_allowance: f64::MAX,
            bend_method_bound: false,
            bend_values_bound: false,
            ..FlangeSpec::default()
        });
        assert!(sheet_metal(&result, 0).allowance.is_none());
        assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
    }
}

#[test]
fn a_named_field_that_does_not_read_marks_the_flange_as_incomplete() {
    const RELIEF_ROUND: f64 = 52.0;
    const BEND_DEDUCTION: f64 = 1.0;
    const BEND_ALLOWANCE: f64 = 2.0;
    let plain = FlangeSpec::default();
    let relieved = FlangeSpec {
        relief_type: RELIEF_ROUND,
        ..plain.clone()
    };
    let deducted = FlangeSpec {
        bend_method: BEND_DEDUCTION,
        ..plain.clone()
    };
    let allowed = FlangeSpec {
        bend_method: BEND_ALLOWANCE,
        ..plain.clone()
    };
    for (spec, slot) in [
        (&plain, 100),
        (&plain, 128),
        (&plain, 184),
        (&plain, 212),
        (&plain, 240),
        (&plain, 296),
        (&plain, 324),
        (&relieved, 380),
        (&relieved, 408),
        (&plain, 496),
        (&plain, 832),
        (&deducted, 860),
        (&allowed, 888),
    ] {
        let result = decode(&[FlangeSpec {
            unread_slot: Some(slot),
            ..spec.clone()
        }]);
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members),
            "slot {slot}"
        );
        assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
    }
}

#[test]
fn multi_edge_flange_shifts_slots_and_accepts_null_bend_method_when_neutral_factor_is_bound() {
    use crate::test_support::{
        cluster_and_map, cluster_table, document, navigator_body, part_body, slot_object,
        type_table, Object, Slot,
    };

    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "Nav",
        "CLSID_JMPartOwner",
        "CLSID_JMTopologyProxy",
        "CLSID_JDim",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let make_proxy = |start: [f64; 3]| {
        let mut body = vec![0_u8; 559 - 8];
        let base = 559 - 438;
        let tail = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
        body[base - 17 - 8 - 9..base - 17 - 8 - 5].copy_from_slice(&1_u32.to_le_bytes());
        body[base - 11 - 8..base - 1 - 8].copy_from_slice(&tail);
        body[base - 1 - 8] = 3;
        for (idx, val) in start.into_iter().enumerate() {
            body[base - 8 + idx * 8..base - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
        }
        for (idx, val) in [1.0_f64, 0.0, 0.0].into_iter().enumerate() {
            body[base - 8 + 24 + idx * 8..base - 8 + 24 + (idx + 1) * 8]
                .copy_from_slice(&val.to_le_bytes());
        }
        body[base - 8 + 56..base - 8 + 64].copy_from_slice(&0.05_f64.to_le_bytes());
        body
    };
    let mut body = part_body("JMMultiFlangeFunction");
    let end = body.len();
    let shift = 20_usize;
    body.resize(end + 920 + shift, 0);
    // Counted 2-edge list header at end + 60.
    body[end + 60..end + 64].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
    body[end + 64..end + 68].copy_from_slice(&2_u32.to_le_bytes());
    body[end + 68..end + 72].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    body[end + 72..end + 76].copy_from_slice(&100_u32.to_le_bytes());
    body[end + 92..end + 96].copy_from_slice(&101_u32.to_le_bytes());

    let mut objects = vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 7,
            form: 3,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 100,
            form: 4,
            flags: 0,
            body: make_proxy([0.0, 0.0, 0.0]),
        },
        Object {
            id: 101,
            form: 4,
            flags: 0,
            body: make_proxy([0.0, 0.1, 0.0]),
        },
    ];
    let mut next_id = 200_u32;
    let mut put = |after: usize, slot: Slot, objects: &mut Vec<Object>| -> u32 {
        let id = next_id;
        next_id += 1;
        body[end + after + shift..end + after + shift + 4].copy_from_slice(&id.to_le_bytes());
        let mut obj = slot_object(id, slot).unwrap();
        obj.form = match slot {
            Slot::Dim(_) => 5,
            Slot::Double(_) => 6,
            _ => 0,
        };
        objects.push(obj);
        id
    };
    put(100, Slot::Dim(0.015), &mut objects);
    put(128, Slot::Dim(std::f64::consts::FRAC_PI_2), &mut objects);
    put(184, Slot::Double(134.0), &mut objects);
    put(212, Slot::Double(1.0), &mut objects);
    put(240, Slot::Double(2.0), &mut objects);
    put(268, Slot::Double(97.0), &mut objects);
    let rad_id = put(296, Slot::Double(0.001), &mut objects);
    let nf_id = put(324, Slot::Double(0.33), &mut objects);
    put(380, Slot::Double(0.001), &mut objects);
    put(408, Slot::Double(0.001), &mut objects);
    put(440, Slot::Double(44.0), &mut objects);
    put(460, Slot::Double(0.0), &mut objects);
    put(496, Slot::Double(53.0), &mut objects);
    put(524, Slot::Double(56.0), &mut objects);
    // Leave 832, 860, 888 (+ shift) as 0 (null) for the 9-record neutral-factor-only form.
    // Bind radius and neutral factor to document variables via Standard Relations.
    for (rel_id, own, var) in [(500_u32, rad_id, 50_u32), (501_u32, nf_id, 51_u32)] {
        let mut rel = vec![0_u8; 161 - 8];
        rel[99 - 8..103 - 8].copy_from_slice(&own.to_le_bytes());
        rel[127 - 8..131 - 8].copy_from_slice(&var.to_le_bytes());
        objects.push(Object {
            id: rel_id,
            form: 7,
            flags: 0,
            body: rel,
        });
    }
    objects.push(Object {
        id: 10,
        form: 1,
        flags: 0,
        body,
    });
    objects.push(Object {
        id: 4,
        form: 2,
        flags: 0,
        body: navigator_body([1, 2, 3], &[10]),
    });
    let (cluster, map) = cluster_and_map(&objects);
    let table = variable_table(
        9,
        &[
            (2, 7250.0),
            (3, 0.99),
            (4, 0.001),
            (5, 0.001),
            (6, 0.001),
            (7, 0.001),
            (8, 0.33),
            (9, 0.0001),
            (10, 0.0001),
        ],
    );
    let bytes = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
        ("CustomPropertyVariableInfo", table),
    ]);
    let result = crate::test_support::decode(bytes);
    let fl = flange(&result, 0);
    let Picks::Named(picks) = &fl.edges.picks else {
        panic!("expected named edge picks");
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert_eq!(fl.height_datum, Some(HeightDatum::InnerSharp));
    assert_eq!(fl.width, Some(FlangeWidth::Full));
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn flange_without_rule_emits_no_rule_override_options() {
    let result = decode(&[FlangeSpec {
        relief_type: 52.0,
        radius_bound: false,
        ..FlangeSpec::default()
    }]);
    assert!(result.ir().design.sheet_metal_rules.is_empty());
    let opts = &sheet_metal(&result, 0).native_options;
    for key in [
        "bend_radius_overrides_rule",
        "relief_width_overrides_rule",
        "relief_length_overrides_rule",
    ] {
        assert!(
            option(&result, key).is_none(),
            "unexpected override option {key} when document has no rule: {opts:?}"
        );
    }
}

#[test]
fn multi_edge_proxy_rejects_offset_width_with_flange_field_unread() {
    let result = decode(&[FlangeSpec {
        extent: 138.0,
        extra_edge_records: 1,
        ..FlangeSpec::default()
    }]);
    let fl = flange(&result, 0);
    assert!(
        fl.width.is_none(),
        "multi-edge proxy must not compute offset width from first edge alone: {:?}",
        fl.width
    );
    assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
}

#[test]
fn a_flange_with_a_sharp_bend_states_the_radius_zero() {
    let result = decode_with_rule(FlangeSpec {
        radius: 0.0,
        radius_bound: false,
        ..FlangeSpec::default()
    });
    let radius = radius_millimetres(flange(&result, 0).bend.radius.as_ref());
    assert!(radius.abs() <= EPS_VALUE);
    assert_eq!(bend_value_losses(&result), 0);
}

#[test]
fn an_edge_object_with_a_lost_record_gives_no_offset_width() {
    let result = decode(&[FlangeSpec {
        extent: 138.0,
        lost_edge_records: 1,
        ..FlangeSpec::default()
    }]);
    assert!(flange(&result, 0).width.is_none());
    assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
}
