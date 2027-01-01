// SPDX-License-Identifier: Apache-2.0
use super::{dimensions, round_radius, ModelDimension, RoundDimensionRadius};
use crate::test_support::{dim_array, DimSlot};
use cadmpeg_ir::scalar::PositiveReal;

/// The labeled first element: radius 3.0 of feature 0x59 with three attributes.
const PROTOTYPE: &[u8] =
    b"\xe3\xe0\x00dtl_named_item\x00\xe2\xe0\x00dtl_item\x00\xe2\xe0\x0aname\x00\xf1\xe1\
\xe0\x01type\x00\xf1\x08\xe0\x01dim_type\x00\x03\xe0\x01feat_id\x00\x59\
\xe0\x01attr_arr\x00\xf8\x03\xf5\xeb\x7f\xff\xfe\xdf\xeb\x40\x00\x00\x20\x02\
\xe0\x00dim_dat_ptr\x00\xe3\xe0\x02value\x00\x2f\x08\x00\xe0\x02bck_value\x00\x2f\x08\x00";

/// A later element: dimension type 62 of feature 0x64 with value 15.0.
const LATER: &[u8] = b"\xe3\xe2\xe2\xe1\x08\x3e\x64\x81\x81\x20\x02\xe3\x2f\x2e\x00\x2f\x2e\x00";

/// A later element: radius 2.0 of feature 0x8c5, with a repeated attribute.
const LATER_RADIUS: &[u8] =
    b"\xe3\xe2\xe2\xe1\x08\x03\x88\xc5\x20\xe4\x02\xe3\x8b\x00\x00\x00\x00\x00\x00";

fn positive(value: f64) -> PositiveReal {
    PositiveReal::new(value).expect("positive fixture radius")
}

#[test]
fn basfulldata_depth_uses_the_owned_type_62_value() {
    let (bytes, _) = dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(LATER)]);
    let mut payload = b"#BasFullData\n".to_vec();
    payload.extend(bytes);
    let read = dimensions(&payload);
    assert_eq!(super::sweep_depth(&read, 0x64), Some(positive(15.0)));
    assert_eq!(super::sweep_depth(&read, 0x59), None);
    let mut duplicate = read.clone();
    duplicate.extend(read);
    assert_eq!(super::sweep_depth(&duplicate, 0x64), None);
}

#[test]
fn prototype_and_positional_rows_share_field_order() {
    let (bytes, starts) = dim_array(
        b"",
        &[
            DimSlot::Null,
            DimSlot::Null,
            DimSlot::Prototype(PROTOTYPE),
            DimSlot::Later(LATER),
            DimSlot::Later(LATER_RADIUS),
            DimSlot::Null,
        ],
    );
    assert_eq!(
        dimensions(&bytes),
        vec![
            ModelDimension {
                offset: starts[2] + 1,
                dim_type: 3,
                feature_id: Some(0x59),
                value: Some(3.0),
            },
            ModelDimension {
                offset: starts[3] + 1,
                dim_type: 62,
                feature_id: Some(0x64),
                value: Some(15.0),
            },
            ModelDimension {
                offset: starts[4] + 1,
                dim_type: 3,
                feature_id: Some(0x8c5),
                value: Some(2.0),
            },
        ]
    );
}

#[test]
fn a_symbol_for_another_slot_withholds_every_row() {
    let (mut bytes, starts) =
        dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(LATER)]);
    let symbol_index = starts[1] + LATER.len() + 2;
    assert_eq!(bytes[symbol_index], 1);
    bytes[symbol_index] = 2;
    assert!(dimensions(&bytes).is_empty());
}

#[test]
fn an_unclosed_element_stops_the_walk_in_one_pass() {
    let (mut bytes, starts) = dim_array(b"", &[DimSlot::Prototype(BARE_PROTOTYPE), DimSlot::Null]);
    bytes.truncate(starts[1]);
    for _ in 0..200_000 {
        bytes.extend_from_slice(b"\xe3\x08\x01\x01\xc0");
    }
    assert!(dimensions(&bytes).is_empty());
}

#[test]
fn round_radius_requires_bit_identical_positive_values() {
    let row = |feature_id, dim_type, value| ModelDimension {
        offset: 0,
        dim_type,
        feature_id: Some(feature_id),
        value,
    };
    let rows = [
        row(7, 3, Some(2.0)),
        row(7, 3, Some(2.0)),
        row(7, 62, Some(9.0)),
        row(8, 3, Some(2.0)),
        row(8, 3, Some(2.5)),
        row(9, 3, None),
        row(10, 3, Some(-1.0)),
    ];
    assert_eq!(
        round_radius(&rows, 7),
        RoundDimensionRadius::Constant(positive(2.0))
    );
    assert_eq!(round_radius(&rows, 8), RoundDimensionRadius::Ambiguous);
    assert_eq!(round_radius(&rows, 9), RoundDimensionRadius::Ambiguous);
    assert_eq!(round_radius(&rows, 10), RoundDimensionRadius::Ambiguous);
    assert_eq!(round_radius(&rows, 11), RoundDimensionRadius::NotPresent);
}

const BARE_PROTOTYPE: &[u8] = b"\xe3\xe0\x01type\x00\x08\xe0\x01dim_type\x00\x15\
\xe0\x01feat_id\x00\x82\x9b\xe0\x01attr_arr\x00\xf8\x02\x81\x81\x20\
\xe0\x00dim_dat_ptr\x00\xe3\xe0\x02value\x00\x2f\x76\x80\xe0\x02bck_value\x00\x2f\x76\x80";

#[test]
fn shell_wall_dimension_requires_unique_positive_kind_209() {
    let later = b"\xe3\xe2\xe2\xe1\x08\x80\xd1\x64\x20\xe4\x02\xe3\x2f\x04\x00\x2f\x04\x00";
    let make = |slots: &[DimSlot<'_>]| dimensions(&dim_array(b"", slots).0);
    let rows = make(&[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(later)]);
    assert_eq!(super::shell_thickness(&rows, 100), Some(positive(2.5)));
    assert_eq!(super::shell_thickness(&rows, 99), None);
    assert_eq!(super::shell_thickness(&rows, 89), None);
    let duplicate = make(&[
        DimSlot::Prototype(PROTOTYPE),
        DimSlot::Later(later),
        DimSlot::Later(later),
    ]);
    assert_eq!(super::shell_thickness(&duplicate, 100), None);
    let zero = b"\xe3\xe2\xe2\xe1\x08\x80\xd1\x64\x20\xe4\x02\xe3\x18\x18";
    let rows = make(&[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(zero)]);
    assert_eq!(super::shell_thickness(&rows, 100), None);
    let negative = b"\xe3\xe2\xe2\xe1\x08\x80\xd1\x64\x20\xe4\x02\xe3\x48\x00\x00\x48\x00\x00";
    let rows = make(&[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(negative)]);
    assert_eq!(super::shell_thickness(&rows, 100), None);
    let unread = b"\xe3\xe2\xe2\xe1\x08\x80\xd1\x64\x20\xe4\x02\xe3\xe1";
    let rows = make(&[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(unread)]);
    assert_eq!(super::shell_thickness(&rows, 100), None);
}

#[test]
fn shell_wall_dimension_ignores_unrelated_dimension_kind() {
    let rows = [
        ModelDimension {
            offset: 0,
            dim_type: 209,
            feature_id: Some(100),
            value: Some(2.5),
        },
        ModelDimension {
            offset: 10,
            dim_type: 21,
            feature_id: Some(100),
            value: Some(45.0),
        },
    ];
    assert_eq!(super::shell_thickness(&rows, 100), Some(positive(2.5)));
}

#[test]
fn bad_dimension_slot_reports_dimension_table_unread() {
    let (mut bytes, starts) =
        dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(LATER)]);
    bytes[starts[1]] = 0xff;
    let mut losses = Vec::new();
    let parsed = super::dimensions_with_losses(&bytes, 0, &mut losses);
    assert!(parsed.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::DimensionTableUnread.kind()));
}

#[test]
fn blend_dimension_constants_and_packed_owners_are_stored_values() {
    for (encoded, expected) in [
        (b"\x0d".as_slice(), 0.25),
        (b"\x0e", 0.5),
        (b"\x00\x0c\x9a", 0.1),
        (b"\x00\x0e\x00", 0.5),
    ] {
        let later = [
            b"\xe3\xe2\xe2\xe1\x08\x03\xc0\x40\x00\x20\xe4\x02\xe3".as_slice(),
            encoded,
        ]
        .concat();
        let rows = dimensions(
            &dim_array(
                b"",
                &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(&later)],
            )
            .0,
        );
        assert_eq!(
            round_radius(&rows, 16_384),
            RoundDimensionRadius::Constant(positive(expected))
        );
    }
    for encoded in [b"\x00\x0e".as_slice(), b"\xe1", b"\x00\xff\x00"] {
        let later = [
            b"\xe3\xe2\xe2\xe1\x08\x03\x64\x20\xe4\x02\xe3".as_slice(),
            encoded,
        ]
        .concat();
        let rows = dimensions(
            &dim_array(
                b"",
                &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(&later)],
            )
            .0,
        );
        assert_eq!(round_radius(&rows, 100), RoundDimensionRadius::Ambiguous);
    }
}

#[test]
fn equal_chamfer_rows_state_one_distance_and_conflicts_withhold_it() {
    let later = |value: &[u8]| {
        [
            b"\xe3\xe2\xe2\xe1\x08\x09\x64\x20\xe4\x02\xe3".as_slice(),
            value,
        ]
        .concat()
    };
    let first = later(b"\x2f\x14\x00");
    for (second, expected) in [
        (
            b"\x2f\x14\x00".as_slice(),
            super::ChamferDimensionSize::Constant(positive(5.0)),
        ),
        (
            b"\x2f\x18\x00",
            super::ChamferDimensionSize::Distances(positive(5.0), positive(6.0)),
        ),
        (b"\xe1", super::ChamferDimensionSize::Ambiguous),
        (b"\x18", super::ChamferDimensionSize::Ambiguous),
    ] {
        let second = later(second);
        let rows = dimensions(
            &dim_array(
                b"",
                &[
                    DimSlot::Prototype(PROTOTYPE),
                    DimSlot::Later(&first),
                    DimSlot::Later(&second),
                ],
            )
            .0,
        );
        assert_eq!(super::chamfer_size(&rows, 100), expected);
    }
}

#[test]
fn two_byte_dimension_owners_keep_the_existing_compact_reading() {
    let later = b"\xe3\xe2\xe2\xe1\x08\x03\x80\x07\x20\xe4\x02\xe3\x2f\x14\x00";
    let rows =
        dimensions(&dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(later)]).0);
    assert_eq!(
        round_radius(&rows, 7),
        RoundDimensionRadius::Constant(positive(5.0))
    );
}

#[test]
fn angular_chamfer_rows_and_short_packed_owners_remain_unread() {
    let angle = b"\xe3\xe2\xe2\xe1\x08\x15\x64\x20\xe4\x02\xe3\x2f\x14\x00";
    let rows =
        dimensions(&dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(angle)]).0);
    assert_eq!(
        super::chamfer_size(&rows, 100),
        super::ChamferDimensionSize::Ambiguous
    );
    let owner = b"\xe3\xe2\xe2\xe1\x08\x03\xc0\x00\x07\x20\xe4\x02\xe3\x2f\x14\x00";
    let rows =
        dimensions(&dim_array(b"", &[DimSlot::Prototype(PROTOTYPE), DimSlot::Later(owner)]).0);
    assert_eq!(round_radius(&rows, 7), RoundDimensionRadius::NotPresent);
}

#[test]
fn chamfer_dimension_forms_preserve_slot_order_and_refuse_invalid_rows() {
    use super::{ChamferDimensionSize as Size, ModelDimension};
    let row = |dim_type, value| ModelDimension {
        offset: 0,
        dim_type,
        feature_id: Some(100),
        value,
    };
    for (rows, expected) in [
        (vec![], Size::NotPresent),
        (vec![row(9, Some(3.0))], Size::Constant(positive(3.0))),
        (
            vec![row(9, Some(3.0)), row(9, Some(5.0))],
            Size::Distances(positive(3.0), positive(5.0)),
        ),
        (
            vec![row(9, Some(5.0)), row(9, Some(3.0))],
            Size::Distances(positive(5.0), positive(3.0)),
        ),
        (
            vec![row(9, Some(3.0)), row(21, Some(60.0))],
            Size::DistanceAngle(positive(3.0), positive(60.0)),
        ),
        (
            vec![row(21, Some(60.0)), row(9, Some(3.0))],
            Size::Ambiguous,
        ),
        (vec![row(9, Some(3.0)); 3], Size::Constant(positive(3.0))),
        (
            vec![row(9, Some(3.0)), row(9, Some(3.0)), row(9, Some(5.0))],
            Size::Ambiguous,
        ),
        (
            vec![row(9, Some(3.0)), row(9, Some(5.0)), row(9, Some(5.0))],
            Size::Ambiguous,
        ),
        (vec![row(9, Some(0.0))], Size::Ambiguous),
        (vec![row(9, Some(-3.0))], Size::Ambiguous),
        (
            vec![row(9, Some(3.0)), row(21, Some(180.0))],
            Size::Ambiguous,
        ),
        (vec![row(9, Some(3.0)), row(21, Some(0.0))], Size::Ambiguous),
        (
            vec![row(9, Some(3.0)), row(21, Some(-1.0))],
            Size::Ambiguous,
        ),
        (vec![row(9, Some(3.0)), row(9, None)], Size::Ambiguous),
    ] {
        assert_eq!(super::chamfer_size(&rows, 100), expected);
    }
}
