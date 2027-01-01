// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{BendAllowance, NormalSide, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;

use crate::test_support::decode;
use crate::test_support::square;
use crate::test_support::{
    extent_document_with_streams, variable_table, ProfileFrame, Slot, Slots,
};

const EPS_VALUE: f64 = 1e-9;

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn records(method: f64) -> Vec<(u32, f64)> {
    vec![
        (2, 7800.0),
        (3, 0.001),
        (4, 0.002),
        (5, 0.003),
        (6, 0.001),
        (7, 0.004),
        (8, 0.4),
        (9, 0.005),
        (10, 0.0001),
        (11, 0.006),
        (12, 0.007),
        (13, method),
    ]
}

fn base_tab(thickness: f64, side: f64, table: Option<Vec<u8>>) -> DecodeResult {
    decode(base_tab_document(thickness, side, table))
}

fn base_tab_document(thickness: f64, side: f64, table: Option<Vec<u8>>) -> Vec<u8> {
    let streams: Vec<(&str, Vec<u8>)> = table
        .map(|table| ("CustomPropertyVariableInfo", table))
        .into_iter()
        .collect();
    extent_document_with_streams(
        "JMBaseTabFunction",
        &XY,
        &square(),
        Slots {
            kind: Slot::Double(thickness),
            side: Slot::Double(side),
            third: Slot::Empty,
            angle: Slot::Empty,
        },
        &streams,
    )
}

fn length_option(options: &cadmpeg_ir::design::options::NativeOptions, name: &str) -> f64 {
    match options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}").as_str())
        .unwrap()
        .1
    {
        NativeOption::Length(Dimension::Literal(length)) => length.get(),
        other => panic!("expected a literal length, found {other:?}"),
    }
}

fn errors(result: &DecodeResult) -> Vec<String> {
    cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn rule_names_a_stated_scope_when_the_navigator_does_not_parse() {
    let mut bytes = base_tab_document(0.002, 2.0, Some(variable_table(12, &records(0.0))));
    let name = b"JMFeatureNavigatorPartModified\0";
    let at = bytes
        .windows(name.len())
        .position(|window| window == name)
        .unwrap()
        + name.len()
        + 68
        + 24;
    assert_eq!(bytes[at..at + 4], 4_u32.to_le_bytes());
    bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let result = decode(bytes);
    assert!(codes(&result)
        .iter()
        .any(|code| code == "feature.storage-unread"));
    let design = &result.ir().design;
    assert!(design.features.is_empty());
    assert_eq!(design.scopes.len(), 1);
    assert_eq!(
        design.scopes[0].definition,
        design.sheet_metal_rules[0].scope
    );
    assert!(design.scopes[0].roots.is_empty());
    assert_eq!(errors(&result), Vec::<String>::new());
}

#[test]
fn a_rule_with_one_positive_relief_value_states_it_and_keeps_the_zero_native() {
    for (zero, name) in [(6, "relief_width"), (7, "relief_length")] {
        let mut records = records(0.0);
        for record in &mut records {
            if record.0 == zero {
                record.1 = 0.0;
            }
        }
        let result = base_tab(0.002, 2.0, Some(variable_table(12, &records)));
        assert_eq!(errors(&result), Vec::<String>::new());
        let rule = &result.ir().design.sheet_metal_rules[0];
        let relief = rule.bend.relief.as_ref().unwrap();
        assert_eq!(relief.width.is_none(), zero == 6);
        assert_eq!(relief.depth.is_none(), zero == 7);
        assert!(length_option(&rule.native_options, name).abs() <= EPS_VALUE);
        assert!(codes(&result).contains(&"sheet-metal.relief-unstated".to_owned()));
    }
}

#[test]
fn a_k_factor_outside_the_sheet_states_no_allowance() {
    let mut records = records(0.0);
    for record in &mut records {
        if record.0 == 8 {
            record.1 = 1.5;
        }
    }
    let result = base_tab(0.002, 2.0, Some(variable_table(12, &records)));
    let rules = &result.ir().design.sheet_metal_rules;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].allowance, None);
    assert!(codes(&result).contains(&"sheet-metal.bend-value-unstated".to_owned()));
}

#[test]
fn twelve_records_state_a_rule() {
    let result = base_tab(0.002, 2.0, Some(variable_table(12, &records(0.0))));
    let rules = &result.ir().design.sheet_metal_rules;
    assert_eq!(rules.len(), 1);
    let rule = &rules[0];
    assert_eq!(errors(&result), Vec::<String>::new());
    let Some(Dimension::Literal(thickness)) = &rule.thickness else {
        panic!("expected a literal thickness");
    };
    assert!((thickness.get() - 2.0).abs() <= EPS_VALUE);
    let Some(Dimension::Literal(radius)) = &rule.bend.radius else {
        panic!("expected a literal radius");
    };
    assert!((radius.get() - 3.0).abs() <= EPS_VALUE);
    assert_eq!(
        rule.bend.radius_side,
        Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
    );
    let relief = rule.bend.relief.as_ref().unwrap();
    let Some(Dimension::Literal(width)) = &relief.width else {
        panic!("expected a literal relief width");
    };
    assert!((width.get() - 1.0).abs() <= EPS_VALUE);
    let Some(Dimension::Literal(depth)) = &relief.depth else {
        panic!("expected a literal relief depth");
    };
    assert!((depth.get() - 4.0).abs() <= EPS_VALUE);
    assert!(!rule
        .native_options
        .iter()
        .any(|(key, _)| key.as_str() == "solidedge:relief_length"));
    assert!(!codes(&result).contains(&"sheet-metal.relief-unstated".to_owned()));
    let Some(BendAllowance::KFactor(Dimension::Literal(factor))) = &rule.allowance else {
        panic!("expected a K-factor allowance");
    };
    assert!((factor.get() - 0.4).abs() <= EPS_VALUE);
    assert!((length_option(&rule.native_options, "minimum_arc_length") - 5.0).abs() <= EPS_VALUE);
    assert!((length_option(&rule.native_options, "bend_deduction") - 6.0).abs() <= EPS_VALUE);
    assert!((length_option(&rule.native_options, "bend_allowance") - 7.0).abs() <= EPS_VALUE);
    assert!(
        (length_option(&rule.native_options, "deviational_tolerance") - 0.1).abs() <= EPS_VALUE
    );
    let method = rule
        .source_settings
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:bend_method")
        .unwrap()
        .1;
    assert_eq!(method, &NativeOption::Integer(Dimension::Literal(0)));
    assert!(!codes(&result).contains(&"sheet-metal.bend-method-unread".to_owned()));
}

/// §15.1: the flat length of the bend zone is `2 * (r + t) - D` for a bend
/// deduction `D`, and the bend allowance itself for method 2.
#[test]
fn a_bend_deduction_and_a_bend_allowance_state_the_length_of_the_bend_zone() {
    use cadmpeg_ir::design::expr::Expression;
    use cadmpeg_ir::design::ops::sheet_metal::{BendQuantity, BendTableAngle};
    for (method, expected) in [
        (1.0, "2 * (bendradius + bendthickness) - 6[mm]"),
        (2.0, "7[mm]"),
    ] {
        let result = base_tab(0.002, 2.0, Some(variable_table(12, &records(method))));
        assert_eq!(errors(&result), Vec::<String>::new());
        let rule = &result.ir().design.sheet_metal_rules[0];
        let Some(BendAllowance::Equations(equations)) = &rule.allowance else {
            panic!("expected equations, found {:?}", rule.allowance);
        };
        assert_eq!(equations.yields, BendQuantity::Allowance);
        assert_eq!(equations.angle, BendTableAngle::Deflection);
        let [range] = equations.ranges.as_slice() else {
            panic!("expected one range");
        };
        let Expression::Neutral(value) = &range.value else {
            panic!("expected a neutral expression");
        };
        let printed = cadmpeg_ir::design::expr::print(&value.0).unwrap();
        assert_eq!(printed.text, expected);
        let codes = codes(&result);
        assert!(!codes.contains(&"sheet-metal.bend-value-unstated".to_owned()));
        assert!(!codes.contains(&"sheet-metal.bend-method-unread".to_owned()));
    }
}

#[test]
fn a_bend_method_whose_value_is_absent_is_unread() {
    for (method, value) in [(1.0, 11), (2.0, 12)] {
        let mut records = records(method);
        records.retain(|(id, _)| *id != value);
        let count = u32::try_from(records.len()).unwrap();
        let result = base_tab(0.002, 2.0, Some(variable_table(count, &records)));
        let rule = &result.ir().design.sheet_metal_rules[0];
        assert!(rule.allowance.is_none());
        assert!(codes(&result).contains(&"sheet-metal.bend-method-unread".to_owned()));
    }
}

#[test]
fn bend_method_outside_the_table_is_unread() {
    let result = base_tab(0.002, 2.0, Some(variable_table(12, &records(3.0))));
    let rule = &result.ir().design.sheet_metal_rules[0];
    assert!(rule.allowance.is_none());
    let codes = codes(&result);
    assert!(codes.contains(&"sheet-metal.bend-method-unread".to_owned()));
    assert!(!codes.contains(&"sheet-metal.bend-value-unstated".to_owned()));
    // An unknown method and a method without its value have different reports.
    let mut records = records(1.0);
    records.retain(|(id, _)| *id != 11);
    let count = u32::try_from(records.len()).unwrap();
    let absent = base_tab(0.002, 2.0, Some(variable_table(count, &records)));
    let unknown = |result: &DecodeResult| {
        cadmpeg_test_support::losses::charged_local(
            &result.report().losses,
            "sheet-metal.bend-method-unread",
        )
        .iter()
        .any(|message| message.contains("is not a method"))
    };
    assert!(unknown(&result));
    assert!(!unknown(&absent));
}

/// The value is finite in metres and not in millimetres.
#[test]
fn a_bend_value_of_a_rule_without_a_length_is_unstated() {
    let mut records = records(1.0);
    for (id, value) in &mut records {
        if *id == 11 {
            *value = f64::MAX;
        }
    }
    let result = base_tab(0.002, 2.0, Some(variable_table(12, &records)));
    assert!(result.ir().design.sheet_metal_rules[0].allowance.is_none());
    let codes = codes(&result);
    assert!(codes.contains(&"sheet-metal.bend-value-unstated".to_owned()));
    assert!(!codes.contains(&"sheet-metal.bend-method-unread".to_owned()));
}

fn keyed_variable_table(entries: &[(u32, u32, u16, f64)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for (slot, &(key, index, unit, value)) in entries.iter().enumerate() {
        let mut record = [0_u8; 24];
        record[0..4].copy_from_slice(&key.to_le_bytes());
        record[4..8].copy_from_slice(&index.to_le_bytes());
        record[8..12].copy_from_slice(&(1000 + u32::try_from(slot).unwrap()).to_le_bytes());
        record[12..14].copy_from_slice(&unit.to_le_bytes());
        record[16..24].copy_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&record);
    }
    bytes
}

#[test]
fn a_table_record_that_does_not_read_costs_only_its_own_variable() {
    use crate::test_support::{document_with_root, SHEET_METAL};
    let base = vec![
        ((1_u32 << 24) | 2, 2, 16, 7850.0),
        (4_u32 << 24, 4, 1, 0.002),
        (5_u32 << 24, 5, 1, 0.001),
        (6_u32 << 24, 6, 1, 0.001),
        (7_u32 << 24, 7, 1, 0.001),
        (8_u32 << 24, 8, 58, 0.33),
        (13_u32 << 24, 13, 58, 0.0),
    ];
    for extra in [
        (1_u32 << 24, 1_u32, 1_u16, 1.0_f64),
        (14_u32 << 24, 14_u32, 1_u16, 0.005_f64),
        (255_u32 << 24, 255_u32, 58_u16, 0.5_f64),
    ] {
        let mut entries = base.clone();
        entries.push(extra);
        let table = keyed_variable_table(&entries);
        assert_eq!(super::density(&table), Ok(Some(7850.0)));
        let result = decode(document_with_root(
            SHEET_METAL,
            &[("PSMroots", Vec::new()), ("JSitesList", Vec::new())],
            &[("CustomPropertyVariableInfo", table)],
        ));
        assert_eq!(result.ir().design.sheet_metal_rules.len(), 1);
        assert!(!codes(&result).contains(&"sheet-metal.rule-unread".to_owned()));
    }
    let mut dup_entries = base.clone();
    dup_entries.push((4_u32 << 24, 20, 1, 0.003));
    let mut other_unit = base.clone();
    other_unit.push((9_u32 << 24, 9, 2, 0.0001));
    for table in [dup_entries, other_unit] {
        let table = keyed_variable_table(&table);
        assert_eq!(super::density(&table), Ok(Some(7850.0)));
        let result = decode(document_with_root(
            SHEET_METAL,
            &[("PSMroots", Vec::new()), ("JSitesList", Vec::new())],
            &[("CustomPropertyVariableInfo", table)],
        ));
        let unread = codes(&result);
        let unread = unread
            .iter()
            .filter(|code| *code == "sheet-metal.rule-unread");
        assert_eq!(unread.count(), 1);
        let rule = &result.ir().design.sheet_metal_rules[0];
        let Some(Dimension::Literal(thickness)) = &rule.thickness else {
            panic!("expected a literal thickness");
        };
        assert!((thickness.get() - 2.0).abs() <= EPS_VALUE);
        assert!(rule.bend.radius.is_some());
        assert!(matches!(rule.allowance, Some(BendAllowance::KFactor(_))));
    }

    let mut bad_reserved = keyed_variable_table(&base);
    bad_reserved[8 + 14..8 + 16].copy_from_slice(&1_u16.to_le_bytes());
    assert!(super::density(&bad_reserved).is_err());

    let mut zero_object = keyed_variable_table(&base);
    zero_object[8 + 8..8 + 12].copy_from_slice(&0_u32.to_le_bytes());
    assert!(super::density(&zero_object).is_err());
}

#[test]
fn sheet_metal_table_with_renumbered_row_indices_reads_its_rule() {
    let table = keyed_variable_table(&[
        (0x0400_0000, 2, 1, 0.0015),
        (0x0500_0000, 3, 1, 0.002),
        (0x0600_0000, 4, 1, 0.003),
        (0x0700_0000, 5, 1, 0.003),
        (0x0800_0000, 6, 58, 0.35),
        (0x0100_0002, 14, 16, 0.0),
        (0x0200_0002, 15, 58, 0.99),
        (0x0900_0000, 7, 1, 0.0001),
        (0x0a00_0000, 8, 1, 0.0001),
    ]);
    let result = base_tab(0.0015, 2.0, Some(table));
    assert!(!codes(&result).contains(&"sheet-metal.rule-unread".to_owned()));
    let rule = &result.ir().design.sheet_metal_rules[0];
    let Some(Dimension::Literal(thickness)) = &rule.thickness else {
        panic!("expected a literal thickness");
    };
    assert!((thickness.get() - 1.5).abs() <= EPS_VALUE);
    let Some(Dimension::Literal(radius)) = &rule.bend.radius else {
        panic!("expected a literal bend radius");
    };
    assert!((radius.get() - 2.0).abs() <= EPS_VALUE);
    let Some(BendAllowance::KFactor(Dimension::Literal(factor))) = &rule.allowance else {
        panic!("expected KFactor allowance in neutral-factor-only table");
    };
    assert!((factor.get() - 0.35).abs() <= EPS_VALUE);
    assert!(!codes(&result).contains(&"sheet-metal.bend-method-unread".to_owned()));

    // A table that lists bend deduction without a bend method still reports bend-method-unread.
    let with_deduction = keyed_variable_table(&[
        (0x0400_0000, 2, 1, 0.0015),
        (0x0500_0000, 3, 1, 0.002),
        (0x0800_0000, 6, 58, 0.35),
        (0x0b00_0000, 9, 1, 0.003),
    ]);
    let ambiguous = base_tab(0.0015, 2.0, Some(with_deduction));
    assert!(ambiguous.ir().design.sheet_metal_rules[0]
        .allowance
        .is_none());
    assert!(codes(&ambiguous).contains(&"sheet-metal.bend-method-unread".to_owned()));
}

fn tab_document(
    function: &str,
    list_header: bool,
    profiles: usize,
    first_val: f64,
    second_val: f64,
) -> DecodeResult {
    use crate::test_support::{
        feature_with_groups, part_body, profile_group, slot_object, EXTENT_CLASSES,
    };
    let mut body = part_body(function);
    let mut extra = Vec::new();
    body.resize(body.len() + 60, 0);
    if list_header {
        body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
        body.extend_from_slice(&u32::try_from(profiles).unwrap().to_le_bytes());
        body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
        for idx in 0..profiles {
            let set = 100 + 10 * u32::try_from(idx).unwrap();
            body.extend_from_slice(&(set + 1).to_le_bytes());
            body.extend_from_slice(&[0_u8; 16]);
            extra.extend(profile_group(set, &XY, 1, set + 5, &square()));
        }
    } else {
        body.extend_from_slice(&0x10_u32.to_le_bytes());
        body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
        body.extend_from_slice(&101_u32.to_le_bytes());
        body.extend_from_slice(&[0_u8; 16]);
        extra.extend(profile_group(100, &XY, 1, 105, &square()));
    }
    for (idx, val) in [first_val, second_val].into_iter().enumerate() {
        let id = 400 + u32::try_from(idx).unwrap();
        body.extend_from_slice(&0x10_u32.to_le_bytes());
        body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
        body.extend_from_slice(&id.to_le_bytes());
        body.extend_from_slice(&[0_u8; 16]);
        extra.push(slot_object(id, Slot::Double(val)).unwrap());
    }
    decode(feature_with_groups(body, extra, &EXTENT_CLASSES))
}

#[test]
fn base_tab_list_and_one_slot_and_tab_swapped_slots_read_as_walls() {
    let multi = tab_document("JMBaseTabFunction", true, 2, 0.002, 2.0);
    let FeatureOperation::SheetMetal(sheet) = &multi.ir().design.features[0].definition.operation
    else {
        panic!("expected wall");
    };
    let SheetMetalKind::Wall {
        profile,
        thickness: Some(Dimension::Literal(t)),
        side: Some(NormalSide::Along),
        ..
    } = &sheet.kind
    else {
        panic!("expected wall fields");
    };
    assert_eq!(
        match &profile.picks {
            cadmpeg_ir::design::selection::Picks::Named(m) => m.as_slice().len(),
            _ => 0,
        },
        2
    );
    assert!((t.get() - 2.0).abs() <= EPS_VALUE);
    assert!(errors(&multi).is_empty());

    let single = tab_document("JMBaseTabFunction", false, 1, 0.001, 1.0);
    assert!(matches!(
        &single.ir().design.features[0].definition.operation,
        FeatureOperation::SheetMetal(s)
            if matches!(&s.kind, SheetMetalKind::Wall { side: Some(NormalSide::Against), .. })
    ));

    let tab = tab_document("JMTabFunction", true, 1, 2.0, 0.0019);
    let FeatureOperation::SheetMetal(tab_sheet) = &tab.ir().design.features[0].definition.operation
    else {
        panic!("expected wall");
    };
    assert!(matches!(
        &tab_sheet.kind,
        SheetMetalKind::Wall {
            side: None,
            thickness: Some(Dimension::Literal(t)),
            ..
        } if (t.get() - 1.9).abs() <= EPS_VALUE
    ));
    let tab_side_opt = tab_sheet
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:tab_side_code")
        .unwrap()
        .1;
    assert_eq!(
        tab_side_opt,
        &NativeOption::Real(Dimension::Literal(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()
        ))
    );
    assert!(codes(&tab).contains(
        &crate::loss::SolidEdgeLossCode::SheetMetalTabAssumed
            .note("")
            .code
            .local_code()
            .to_owned()
    ));
    assert!(errors(&tab).is_empty());

    let empty_tab = tab_document("JMBaseTabFunction", true, 0, 0.002, 2.0);
    assert!(matches!(
        &empty_tab.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&empty_tab).contains(&"sheet-metal.base-tab-unread".to_owned()));
}

fn insert_bend_document(members: &[crate::test_support::Member2d]) -> DecodeResult {
    insert_bend_document_with(members, &[], None)
}

fn insert_bend_document_with(
    members: &[crate::test_support::Member2d],
    construction: &[u32],
    missing_slot: Option<usize>,
) -> DecodeResult {
    decode(insert_bend_file(members, construction, missing_slot))
}

/// `construction` lists the indices of the members that are construction curves.
pub(crate) fn insert_bend_file(
    members: &[crate::test_support::Member2d],
    construction: &[u32],
    missing_slot: Option<usize>,
) -> Vec<u8> {
    use crate::test_support::{
        feature_with_groups, part_body, profile_group, slot_object, EXTENT_CLASSES,
    };
    let mut body = part_body("JMInsertBendFunction");
    let mut extra = Vec::new();
    body.resize(body.len() + 60, 0);
    let push_slot = |body: &mut Vec<u8>, id: u32| {
        body.extend_from_slice(&0x10_u32.to_le_bytes());
        body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
        body.extend_from_slice(&id.to_le_bytes());
        body.extend_from_slice(&[0_u8; 16]);
    };
    push_slot(&mut body, 101);
    extra.extend(profile_group(100, &XY, 1, 105, members));
    for object in &mut extra {
        if construction.iter().any(|index| object.id == 105 + index) {
            object
                .body
                .extend_from_slice(&0x8000_0016_u32.to_le_bytes());
        }
    }
    for (idx, val) in [
        0.0019,
        2.0,
        2.0,
        8.0,
        0.001,
        std::f64::consts::FRAC_PI_2,
        0.33,
    ]
    .into_iter()
    .enumerate()
    {
        let missing = missing_slot == Some(idx);
        let id = if missing {
            499
        } else {
            400 + u32::try_from(idx).unwrap()
        };
        push_slot(&mut body, id);
        if !missing {
            let slot = if idx == 5 {
                Slot::Dim(val)
            } else {
                Slot::Double(val)
            };
            extra.push(slot_object(id, slot).unwrap());
        }
    }
    feature_with_groups(body, extra, &EXTENT_CLASSES)
}

#[test]
fn insert_bend_reads_single_line_and_refuses_zero_or_two_lines() {
    use crate::test_support::Member2d;
    let ok = insert_bend_document(&[Member2d::Line([0.0, 0.0, 0.05, 0.0])]);
    assert!(matches!(
        &ok.ir().design.features[0].definition.operation,
        FeatureOperation::SheetMetal(s)
            if matches!(
                &s.kind,
                SheetMetalKind::Bend {
                    radius_side: Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside),
                    angle: Some(Dimension::Literal(a)),
                    radius: Some(Dimension::Literal(r)),
                    ..
                } if (a.get() - std::f64::consts::FRAC_PI_2).abs() <= EPS_VALUE
                    && (r.get() - 1.0).abs() <= EPS_VALUE
            )
    ));
    assert!(codes(&ok).contains(
        &crate::loss::SolidEdgeLossCode::SheetMetalInsertBendAssumed
            .note("")
            .code
            .local_code()
            .to_owned()
    ));
    assert!(errors(&ok).is_empty(), "{:?}", errors(&ok));
    assert_eq!(
        ok.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );

    for bad in [
        &[][..],
        &[
            Member2d::Line([0.0, 0.0, 0.05, 0.0]),
            Member2d::Line([0.0, 0.01, 0.05, 0.01]),
        ][..],
    ] {
        let refused = insert_bend_document(bad);
        assert!(matches!(
            &refused.ir().design.features[0].definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
        assert!(codes(&refused).contains(&"sheet-metal.bend-operand-unread".to_owned()));
        assert_eq!(
            refused.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
    }
}

#[test]
fn insert_bend_takes_the_line_that_is_not_construction() {
    use crate::test_support::Member2d;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let members = [
        Member2d::Line([0.0, 0.01, 0.05, 0.01]),
        Member2d::Line([0.0, 0.0, 0.05, 0.0]),
    ];
    let result = insert_bend_document_with(&members, &[0], None);
    let FeatureOperation::SheetMetal(bend) = &result.ir().design.features[0].definition.operation
    else {
        panic!("the insert bend is not read: {:?}", codes(&result));
    };
    let SheetMetalKind::Bend { line, .. } = &bend.kind else {
        panic!("not a bend");
    };
    let Picks::Named(picks) = &line.picks else {
        panic!("the bend line is not named");
    };
    let [pick] = picks.as_slice() else {
        panic!("one bend line");
    };
    assert!(
        matches!(&pick.target, PickTarget::SketchEntity(id) if id.as_str().ends_with("#106")),
        "{pick:?}"
    );
}

#[test]
fn sheet_metal_rule_accepts_zero_bend_radius_and_states_inside_radius_side() {
    let mut recs = records(0.0);
    for r in &mut recs {
        if r.0 == 5 {
            r.1 = 0.0;
        }
    }
    let result = base_tab(0.002, 2.0, Some(variable_table(12, &recs)));
    assert_eq!(errors(&result), Vec::<String>::new());
    let rule = &result.ir().design.sheet_metal_rules[0];
    let Some(Dimension::Literal(radius)) = &rule.bend.radius else {
        panic!(
            "expected literal zero bend radius, got {:?}",
            rule.bend.radius
        );
    };
    assert_eq!(radius.get(), 0.0);
    assert_eq!(
        rule.bend.radius_side,
        Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
    );
    assert!(!codes(&result).contains(&"sheet-metal.bend-value-unstated".to_owned()));
}

#[test]
fn a_base_tab_that_does_not_read_marks_the_feature() {
    let result = base_tab(0.002, 3.0, None);
    assert!(codes(&result).contains(&"sheet-metal.base-tab-unread".to_owned()));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn a_rule_stream_with_a_broken_chain_is_given_up() {
    let document = base_tab_document(0.002, 1.0, Some(variable_table(12, &records(1.0))));
    let result = decode(crate::test_support::break_stream(
        document,
        "CustomPropertyVariableInfo",
    ));
    let given_up = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .count();
    assert_eq!(given_up, 1);
}
