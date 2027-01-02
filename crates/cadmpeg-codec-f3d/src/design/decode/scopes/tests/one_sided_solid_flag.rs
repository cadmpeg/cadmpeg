// SPDX-License-Identifier: Apache-2.0
//! The solid flag of the one-sided `Revolve` scopes that store no Project Axis flag.

use super::super::path_feature::{
    exact_path_feature_construction, marker_one_revolve_assumed_length,
    referenced_revolve_reference_loss,
};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignRevolveConstruction, DesignRevolveTravel,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_ir::scalar::PositiveAngle;
use std::f64::consts::TAU;

const SCOPE: u32 = 70;
const ANGLE: u32 = 90;
const STREAM: &str = "f3d:Design/BulkStream.dat";

#[derive(Clone, Copy, Debug)]
struct Form {
    marked: bool,
    operation: u32,
    length: usize,
    table: &'static [u32],
}

const MARKED: Form = Form {
    marked: true,
    operation: 4,
    length: 345,
    table: &[71, 72, 73, 74, 75, ANGLE],
};
const UNMARKED: Form = Form {
    marked: false,
    operation: 2,
    length: 363,
    table: &[71, 72, 73, 74, 75, 76, ANGLE, 91],
};
const DIRECTION_PAIR: Form = Form {
    length: 373,
    ..UNMARKED
};

fn frame(form: Form, flags: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"331", SCOPE);
    if form.marked {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&[0; 4]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    bytes.extend_from_slice(&form.operation.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(flags);
    push_marked_reference(&mut bytes, ANGLE);
    let padding = form.length - bytes.len() - 90 - 11 * form.table.len();
    bytes.extend(std::iter::repeat_n(0, padding));
    bytes.extend_from_slice(&u32::try_from(form.table.len()).unwrap().to_le_bytes());
    for record in form.table {
        push_marked_reference(&mut bytes, *record);
    }
    bytes.extend_from_slice(&17_u32.to_le_bytes());
    lp_utf16(&mut bytes, "Revolve");
    let mut tail = [0; 78];
    tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
    tail[31..35].copy_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(&mut bytes, *b"258", SCOPE);
    bytes
}

fn decode(form: Form, flags: &[u8]) -> Option<DesignRevolveConstruction> {
    read(&frame(form, flags)).1
}

fn read(bytes: &[u8]) -> (DesignParameterScope, Option<DesignRevolveConstruction>) {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let scope = super::parse_revolve_scope(bytes, &records, SCOPE, STREAM);
    let owner = json::from_value::<DesignParameterOwner>(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-parameter-owner#{ANGLE}"),
        "byte_offset": 9000,
        "frame_length": 104,
        "class_tag": "351",
        "record_index": ANGLE,
        "scope_record_index": SCOPE,
        "local_ordinal": 0,
        "evaluated_value": TAU,
        "evaluated_value_offset": 9040,
        "parameter_record_index": ANGLE + 1,
        "owned_ordinal": 3,
        "variant": 0,
        "companion_record_index": ANGLE + 2,
    }))
    .unwrap();
    let construction = match exact_path_feature_construction(bytes, &records, &scope, &[owner]) {
        Some(DesignPathFeatureConstruction::Revolve(construction)) => Some(construction),
        _ => None,
    };
    (scope, construction)
}

#[test]
fn each_one_sided_form_without_a_project_axis_flag_reads_its_solid_flag() {
    for (form, operation, operation_offset) in [
        (MARKED, DesignExtrudeOperation::NewBody, 25),
        (UNMARKED, DesignExtrudeOperation::Cut, 21),
        (DIRECTION_PAIR, DesignExtrudeOperation::Cut, 21),
    ] {
        for solid in [false, true] {
            assert_eq!(
                decode(form, &[u8::from(solid), 0, 0, 0]),
                Some(DesignRevolveConstruction {
                    operation,
                    operation_offset,
                    travel: DesignRevolveTravel::Angle(PositiveAngle::new(TAU).unwrap()),
                    angle_record_index: ANGLE,
                    angle_offset: 9040,
                    opposite_angle: None,
                    second_side: None,
                    solid: Some(solid),
                    reversed: false,
                }),
                "{form:?}"
            );
        }
    }
}

#[test]
fn another_flag_value_or_a_set_second_side_flag_is_refused() {
    for form in [MARKED, UNMARKED, DIRECTION_PAIR] {
        for flags in [[2, 0, 0, 0], [1, 1, 0, 0], [1, 0, 1, 0], [0, 0, 0, 1]] {
            assert_eq!(decode(form, &flags), None, "{form:?} {flags:?}");
        }
    }
}

#[test]
fn a_marked_scope_whose_angle_reference_stands_later_states_no_solid_flag() {
    let later = decode(MARKED, &[1, 0, 0, 0, 0]).expect("the operation and the angle");
    assert_eq!(later.solid, None);
    assert_eq!(decode(MARKED, &[0, 0, 0, 0, 0]), None);
}

#[test]
fn a_marked_scope_of_another_length_is_no_referenced_angle_frame() {
    let new_body = Form {
        length: 350,
        ..MARKED
    };
    let cut = Form {
        marked: true,
        length: 372,
        ..UNMARKED
    };
    for (form, length) in [(new_body, 350), (cut, 372)] {
        let bytes = frame(form, &[1, 0, 0, 0]);
        let (scope, construction) = read(&bytes);
        let construction = construction.expect("the marked prologue");
        assert_eq!(construction.solid, Some(true));
        assert_eq!(
            marker_one_revolve_assumed_length(&bytes, &scope),
            Some(length)
        );
        assert_eq!(
            referenced_revolve_reference_loss(&bytes, &scope, &construction),
            None
        );
    }
}

/// A referenced-angle frame whose result-body node list directly follows its
/// profile-group reference.
fn adjacent_lists_frame(marked: bool, operation: u32, flags: [u8; 2], nodes: &[u32]) -> Vec<u8> {
    let table: &[u32] = if operation == 4 {
        &[71, 72, 73, 74, ANGLE, 91]
    } else {
        &[71, 72, 73, 74, 75, 76, ANGLE, 91]
    };
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"331", SCOPE);
    if marked {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&[0; 4]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    bytes.extend_from_slice(&operation.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&flags);
    bytes.extend_from_slice(&[0; 3]);
    push_marked_reference(&mut bytes, ANGLE);
    push_marked_reference(&mut bytes, 73);
    bytes.push(0);
    push_marked_reference(&mut bytes, 91);
    bytes.push(0);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 71);
    bytes.extend_from_slice(&u32::try_from(nodes.len()).unwrap().to_le_bytes());
    for node in nodes {
        push_marked_reference(&mut bytes, *node);
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    if operation == 4 {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    } else {
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        push_marked_reference(&mut bytes, 75);
    }
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
    for record in table {
        push_marked_reference(&mut bytes, *record);
    }
    bytes.extend_from_slice(&17_u32.to_le_bytes());
    lp_utf16(&mut bytes, "Revolve");
    let mut tail = [0; 77];
    tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
    tail[31..35].copy_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(&mut bytes, *b"258", SCOPE);
    bytes
}

#[test]
fn a_node_list_next_to_the_profile_reference_keeps_the_referenced_angle_fields() {
    for (marked, operation, nodes, read_operation, operation_offset) in [
        (true, 4, &[301][..], DesignExtrudeOperation::NewBody, 25),
        (true, 4, &[301, 302], DesignExtrudeOperation::NewBody, 25),
        (true, 2, &[], DesignExtrudeOperation::Cut, 25),
        (false, 1, &[], DesignExtrudeOperation::Join, 21),
    ] {
        for (flags, solid) in [([1, 1], true), ([0, 1], true), ([1, 0], false)] {
            let bytes = adjacent_lists_frame(marked, operation, flags, nodes);
            let (scope, construction) = read(&bytes);
            let construction = construction.expect("the referenced-angle prologue");
            assert_eq!(construction.operation, read_operation);
            assert_eq!(construction.operation_offset, operation_offset);
            assert_eq!(construction.angle_record_index, ANGLE);
            assert_eq!(construction.solid, Some(solid));
            assert_eq!(marker_one_revolve_assumed_length(&bytes, &scope), None);
            assert_eq!(
                referenced_revolve_reference_loss(&bytes, &scope, &construction),
                None
            );
        }
    }
}

#[test]
fn a_node_list_that_contradicts_the_operation_is_refused() {
    for (operation, nodes) in [(4, &[][..]), (2, &[301])] {
        let bytes = adjacent_lists_frame(false, operation, [0, 1], nodes);
        assert_eq!(read(&bytes).1, None);
    }
}
