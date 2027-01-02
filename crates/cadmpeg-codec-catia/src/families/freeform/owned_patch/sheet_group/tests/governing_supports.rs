// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use crate::test_support::test_b2::append_b2_frame;
use crate::wire::records::{consolidated_records_in_sources, SourceExtent};

fn backward(distance: usize) -> u8 {
    u8::try_from(4 * distance + 1).expect("compact distance")
}
fn square() -> (Vec<u8>, usize, usize, usize) {
    let mut bytes = Vec::new();
    let mut plane = vec![0x84, 0];
    for value in [
        0.0_f64, 0.0, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0,
    ] {
        plane.extend(value.to_le_bytes());
    }
    append_b2_frame(&mut bytes, 0x27, &plane);
    for _ in 0..4 {
        append_b2_frame(&mut bytes, 0x5d, &[1]);
    }
    let root = bytes.len();
    bytes.extend(super::governing_roots::group(3));
    let shell = bytes.len();
    append_b2_frame(&mut bytes, 0x61, &[0x81, 3, 0, 0x13, 3]);
    let face = bytes.len();
    append_b2_frame(&mut bytes, 0x5f, &[0x82, backward(7), 3, 3]);
    let mut owner = vec![0x89];
    for i in 0..4 {
        owner.extend([4 * (2 * i) + 3, 4 * (2 * i + 1) + 3]);
    }
    owner.extend([backward(8), 0x84, 0x41, 0, 0, 1]);
    append_b2_frame(&mut bytes, 0x62, &owner);
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        let mut line = vec![5, 0];
        for value in [0.0_f64, 1.0, a[0], a[1], b[0] - a[0], b[1] - a[1]] {
            line.extend(value.to_le_bytes());
        }
        append_b2_frame(&mut bytes, 0x18, &line);
        let edge = 10 + 2 * i;
        append_b2_frame(
            &mut bytes,
            0x5e,
            &[
                5,
                backward(edge - (1 + i)),
                backward(edge - (1 + (i + 1) % 4)),
                1,
                1,
                1,
            ],
        );
    }
    (bytes, root, shell, face)
}
fn run(data: &[u8], sources: &[Vec<SourceExtent>], source: usize, selected: bool) -> Sheets {
    run_with_notes(data, sources, source, selected).0
}
fn run_with_notes(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    source: usize,
    selected: bool,
) -> (Sheets, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let records = consolidated_records_in_sources(data, sources).expect("source records");
    let selection = crate::container::body_selection::BodySelection {
        source,
        allocation_ends: vec![6],
    };
    let mut notes = crate::nurbs::LaneRefusals::new();
    let sheets = crate::test_support::with_service_context(|ctx| {
        patches(
            ctx,
            &CadIr::empty(),
            &Stream {
                data,
                sources,
                records: &records,
                selection: selected.then_some(&selection),
            },
            &BTreeMap::new(),
            &mut notes,
        )
    })
    .expect("sheet decode");
    (sheets, notes.take_notes())
}
#[test]
fn a_selected_sheet_uses_the_occurrence_side_of_each_member() {
    let (mut data, _, shell, _) = square();
    let alloc = Allocations::read(&data, shell, Some(data.len()));
    let slot = alloc.records[0].payload().expect("roster").start + 3;
    for (bits, forward) in [(0x13, true), (0x03, false)] {
        data[slot] = bits;
        let sources = vec![vec![
            SourceExtent::within(&data, 0, data.len()).expect("extent")
        ]];
        let sheets = run(&data, &sources, 0, true);
        let [patch] = sheets.patches.as_slice() else {
            panic!("one face")
        };
        assert_eq!(patch.forward, forward);
        assert!(patch.sense_inferred);
        let mut notes = crate::nurbs::LaneRefusals::new();
        let mut ir = CadIr::empty();
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        let outcome = crate::test_support::with_service_context(|ctx| {
            super::super::super::transfer::append(
                &mut ir,
                &mut annotations,
                sheets.patches,
                &mut notes,
                &mut crate::admission::FamilyEntityAdmission::new(ctx),
                &sheets.roots,
                (1, 0),
            )
        })
        .expect("selected plane");
        assert!(!outcome.complete_exact);
        assert!(notes.take_notes().iter().any(|note| {
            note.code.local_code() == "topology.owned-patch-sense-inferred"
                && note.message.contains("visible-body list")
        }));
    }
}

#[test]
fn governing_support_before_group_reaches_a_bounded_face_across_extents() {
    let (logical, root, shell, face) = square();
    for split in [1, root, shell + 2, face + 6, logical.len() - 1] {
        let mut data = logical[..split].to_vec();
        data.extend([0xff; 7]);
        data.extend(&logical[split..]);
        let sources = vec![vec![
            SourceExtent::within(&data, 0, split).expect("first extent"),
            SourceExtent::within(&data, split + 7, data.len()).expect("second extent"),
        ]];
        let sheets = run(&data, &sources, 0, true);
        assert_eq!(
            sheets.patches.len(),
            1,
            "split {split}, selected {}, members {:?}",
            sheets.selection.is_some(),
            sheets.members
        );
        let patch = &sheets.patches[0];
        let physical = |offset| offset + if offset >= split { 7 } else { 0 };
        assert_eq!(patch.face, physical(face));
        assert_eq!(patch.body, (0, physical(shell)));
        assert!(sheets.roots[&patch.body].contains(&physical(root)));
        assert_eq!(patch.sides.len(), 4);
        for side in &patch.sides {
            for (_, p) in side.vertices {
                assert_eq!(p.z, 2.0);
                assert!([0.0, 1.0].contains(&p.x));
                assert!([0.0, 1.0].contains(&p.y));
            }
        }
    }
    let sources = vec![vec![
        SourceExtent::within(&logical, 0, logical.len()).expect("source")
    ]];
    let unselected = run(&logical, &sources, 0, false);
    assert_eq!(unselected.patches.len(), 1);
    assert_eq!(unselected.patches[0].face, face);
}

fn multi_slot_square(wide: usize, tagged: bool, end_references: bool, counted: bool) -> Vec<u8> {
    let (mut bytes, _, _, _) = square();
    if tagged || counted {
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        let face = alloc.records[7].range().expect("face frame");
        let mut replacement = Vec::new();
        let mut payload = if counted {
            vec![0x08, 2, backward(7)]
        } else {
            vec![0x82, backward(7)]
        };
        payload.extend(if tagged { vec![0x06, 0] } else { vec![3] });
        payload.push(3);
        append_b2_frame(&mut replacement, 0x5f, &payload);
        bytes.splice(face, replacement);
    }
    let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
    bytes[alloc.records[wide].range().expect("wide frame").start + 4] = 9;
    let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
    let owner = alloc.records[8].payload().expect("owner payload").start;
    for i in 0..4 {
        for (lane, target) in [9 + 2 * i, 10 + 2 * i].into_iter().enumerate() {
            let slot = if end_references {
                alloc.after(target) - 1
            } else {
                alloc.starts[target]
            };
            let value = slot - alloc.after(8);
            bytes[owner + 1 + 2 * i + lane] = u8::try_from(4 * value + 3).expect("owned reference");
        }
        let edge = 10 + 2 * i;
        let payload = alloc.records[edge].payload().expect("edge payload").start;
        for (lane, vertex) in [1 + i, 1 + (i + 1) % 4].into_iter().enumerate() {
            bytes[payload + 1 + lane] = backward(alloc.after(edge) - alloc.after(vertex));
        }
    }
    bytes[owner + 9] = backward(alloc.after(8) - alloc.after(0));
    bytes
}

#[test]
fn governing_geometry_decodes_both_allocation_readings_and_reports_the_choice() {
    use crate::loss::CatiaLossCode;
    for (wide, tagged, end_references, counted, reading, from, target) in [
        (8, false, false, false, "slot-start fallback", 7, 8),
        (8, true, false, false, "slot-start fallback", 7, 8),
        (8, false, false, true, "slot-start fallback", 7, 8),
        (9, false, true, false, "allocation-end", 8, 9),
    ] {
        let bytes = multi_slot_square(wide, tagged, end_references, counted);
        let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
        let sources = vec![vec![
            SourceExtent::within(&bytes, 0, bytes.len()).expect("source")
        ]];
        for selected in [true, false] {
            let (sheets, notes) = run_with_notes(&bytes, &sources, 0, selected);
            assert_eq!(
                sheets.patches.len(),
                1,
                "wide={wide}, tagged={tagged}, selected={selected}"
            );
            let patch = &sheets.patches[0];
            assert_eq!(patch.face, alloc.records[7].byte_offset());
            assert_eq!(patch.sides.len(), 4);
            for side in &patch.sides {
                for (_, point) in side.vertices {
                    assert_eq!(point.z, 2.0);
                    assert!([0.0, 1.0].contains(&point.x));
                    assert!([0.0, 1.0].contains(&point.y));
                }
            }
            let inferred: Vec<_> = notes
                .iter()
                .filter(|note| {
                    note.code == CatiaLossCode::SourceAllocationReferenceReadingInferred.kind()
                })
                .collect();
            assert_eq!(inferred.len(), usize::from(selected), "{notes:?}");
            if selected {
                let record = alloc.records[from].byte_offset();
                let target = alloc.records[target].byte_offset();
                assert!(inferred[0].message.contains(&format!(
                    "Logical source 0, allocation record at byte {record}:"
                )));
                assert!(inferred[0]
                    .message
                    .contains(&format!("selected {reading} target {target}")));
            }
        }
    }
}
