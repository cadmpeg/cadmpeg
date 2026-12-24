// SPDX-License-Identifier: Apache-2.0
//! The edges of a Part fillet and a Part chamfer as sets by their sizes.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

/// The `Edges` payload of `core_operations.FCStd` with `rows`.
fn fillet_edges(rows: &[(i32, f64, f64)]) -> Vec<u8> {
    let mut bytes = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
    for (index, first, second) in rows {
        bytes.extend_from_slice(&index.to_le_bytes());
        bytes.extend_from_slice(&first.to_le_bytes());
        bytes.extend_from_slice(&second.to_le_bytes());
    }
    bytes
}

fn dressup_with(
    entry: &str,
    object: &str,
    rows: &[(i32, f64, f64)],
) -> (
    cadmpeg_ir::design::feature::FeatureOperation,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::test_support::test_archive::{
        assert_valid_document, rewrite_entry, CORE_OPERATIONS,
    };
    let archive = rewrite_entry(CORE_OPERATIONS, entry, |_| fillet_edges(rows));
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    assert_valid_document(decoded.ir());
    let operation = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, object))
        .unwrap()
        .definition
        .operation
        .clone();
    (operation, decoded.report().losses.clone())
}

#[test]
fn part_fillet_edges_of_one_radius_are_one_set() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
    use cadmpeg_ir::design::selection::Picks;

    let rows = [(1, 2.0, 2.0), (2, 1.0, 1.0), (4, 2.0, 2.0)];
    let (operation, _) = dressup_with("Edges", "PartFillet", &rows);
    let Operation::Fillet(fillet) = operation else {
        panic!("{operation:?}");
    };
    let sets = fillet
        .sets
        .iter()
        .map(|set| {
            let FilletSet::Edges { edges, section, .. } = set else {
                panic!("{set:?}");
            };
            let Picks::Named(picks) = &edges.picks else {
                panic!("{edges:?}");
            };
            let Some(FilletSize::Radius(Dimension::Literal(radius))) = &section.size else {
                panic!("{:?}", section.size);
            };
            (picks.as_slice().len(), radius.get())
        })
        .collect::<Vec<_>>();
    assert_eq!(sets, [(2, 2.0), (1, 1.0)]);
    assert!(fillet.native_options.is_empty());
}

#[test]
fn part_chamfer_edges_of_different_sizes_are_sets_of_one_feature() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::ChamferSize;

    let rows = [(1, 1.5, 2.5), (2, 1.0, 1.0)];
    let (operation, _) = dressup_with("Edges1", "PartChamfer", &rows);
    let Operation::Chamfer(chamfer) = operation else {
        panic!("{operation:?}");
    };
    let [one, other] = chamfer.sets.as_slice() else {
        panic!("{:?}", chamfer.sets);
    };
    assert!(matches!(
        &one.size,
        Some(ChamferSize::Distances {
            first: Some(Dimension::Literal(first)),
            second: Some(Dimension::Literal(second)),
        }) if first.get() == 1.5 && second.get() == 2.5
    ));
    assert!(matches!(
        &other.size,
        Some(ChamferSize::Distance(Dimension::Literal(distance))) if distance.get() == 1.0
    ));
}

#[test]
fn a_part_dressup_whose_rows_are_not_read_keeps_its_shape_and_charges_them() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;

    for (entry, object, rows) in [
        ("Edges", "PartFillet", [(1, 2.0, 2.0), (1, 1.0, 1.0)]),
        ("Edges", "PartFillet", [(1, 2.0, 2.0), (2, 0.0, 1.0)]),
        ("Edges1", "PartChamfer", [(1, 2.0, 2.0), (0, 1.0, 1.0)]),
    ] {
        let (operation, losses) = dressup_with(entry, object, &rows);
        assert!(
            matches!(operation, Operation::Stored { .. }),
            "{operation:?}"
        );
        let charged = losses
            .iter()
            .filter(|loss| {
                loss.code.local_code() == "feature.operand-not-transferred"
                    && loss.message.contains(object)
                    && loss.message.contains("numbers and sizes of its edges")
            })
            .count();
        assert_eq!(charged, 1, "{losses:?}");
    }
}
