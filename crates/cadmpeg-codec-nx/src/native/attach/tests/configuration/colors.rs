// SPDX-License-Identifier: Apache-2.0

use crate::native::om::display_color::DisplayColorFrame;
use crate::native::om::display_color::RmDisplayColorAssignment;
use crate::native::om::display_color::RmDisplayColorAssignmentEncoding;
use crate::om::compact::CompactIndexAtom;

use crate::native::attach::resolve_rm_source_color_bindings;
use crate::native::attach::RmSourceColorBinding;

#[test]
fn rm_source_color_bindings_require_one_palette_per_source_identity() {
    let assignment = |id: &str, source_id: Option<&str>, color_definition: &str, offset| {
        let color_index = crate::om::color::PaletteIndex::new(201).unwrap();
        RmDisplayColorAssignment {
            id: id.into(),
            ordinal: 0,
            frame: DisplayColorFrame::new(
                RmDisplayColorAssignmentEncoding::Target(
                    crate::om::column_row::TargetRow::<(), u64>::new(
                        CompactIndexAtom::read(&[7]).unwrap().into(),
                        [1, 2, 3].map(|value| CompactIndexAtom::read(&[value]).unwrap().into()),
                        crate::om::discriminators::IndexRowMode::Form04,
                        offset + u64::from(color_index.display_byte_len()),
                    )
                    .unwrap(),
                ),
                color_index,
            )
            .unwrap(),
            target_object_id: source_id.map(str::to_owned),
            color_definition: color_definition.into(),
            source_entry: "/Root/FastLoad/RMFastLoad".into(),
        }
    };
    let assignments = [
        assignment("assignment-b", Some("source-a"), "color-a", 20),
        assignment("assignment-a", Some("source-a"), "color-a", 10),
        assignment("assignment-c", Some("source-b"), "color-a", 30),
        assignment("assignment-d", Some("source-c"), "color-a", 40),
        assignment("assignment-e", Some("source-c"), "color-b", 50),
        assignment("assignment-f", None, "color-a", 60),
    ];
    assert_eq!(
        resolve_rm_source_color_bindings(&assignments),
        vec![
            RmSourceColorBinding {
                source_id: "source-a".into(),
                color_definition: "color-a".into(),
                source_offset: 10,
            },
            RmSourceColorBinding {
                source_id: "source-b".into(),
                color_definition: "color-a".into(),
                source_offset: 30,
            },
        ]
    );
    let (_, conflicts) =
        crate::native::attach::resolve_rm_source_color_bindings_with_conflicts(&assignments);
    assert_eq!(conflicts, 1);
}

#[test]
fn attach_rm_appearances_charges_losses_for_conflicts_and_missing_definitions() {
    use crate::loss::NxLossCode;
    use crate::native::attach::attach_rm_appearances;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::AnnotationBuilder;

    let make_assignment = |id: &str, source_id: &str, color_definition: &str, offset| {
        let color_index = crate::om::color::PaletteIndex::new(201).unwrap();
        RmDisplayColorAssignment {
            id: id.into(),
            ordinal: 0,
            frame: DisplayColorFrame::new(
                RmDisplayColorAssignmentEncoding::Target(
                    crate::om::column_row::TargetRow::<(), u64>::new(
                        CompactIndexAtom::read(&[7]).unwrap().into(),
                        [1, 2, 3].map(|value| CompactIndexAtom::read(&[value]).unwrap().into()),
                        crate::om::discriminators::IndexRowMode::Form04,
                        offset + u64::from(color_index.display_byte_len()),
                    )
                    .unwrap(),
                ),
                color_index,
            )
            .unwrap(),
            target_object_id: Some(source_id.to_owned()),
            color_definition: color_definition.into(),
            source_entry: "/Root/FastLoad/RMFastLoad".into(),
        }
    };

    // (i) Conflicting assignments only -> source_bindings is empty; loss must still fire.
    let conflicts = [
        make_assignment("a1", "source-c", "color-a", 10),
        make_assignment("a2", "source-c", "color-b", 20),
    ];
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut losses = Vec::new();
    attach_rm_appearances(&mut ir, &conflicts, &[], &mut annotations, &mut losses).unwrap();
    assert!(
        losses.iter().any(|loss| {
            loss.code == NxLossCode::DisplayColorUnresolved.kind()
                && loss
                    .message
                    .contains("conflicting display-color assignments")
        }),
        "expected conflict loss before early return, got: {losses:?}"
    );
    assert!(ir.model.appearance_bindings.is_empty());

    // (ii) Binding referencing a missing color_definition -> missing-definition loss fires.
    let missing = [make_assignment("a3", "source-m", "missing-color", 30)];
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut losses = Vec::new();
    attach_rm_appearances(&mut ir, &missing, &[], &mut annotations, &mut losses).unwrap();
    assert!(
        losses.iter().any(|loss| {
            loss.code == NxLossCode::DisplayColorUnresolved.kind()
                && loss.message.contains("reference no color definition")
        }),
        "expected missing-definition loss, got: {losses:?}"
    );
    assert!(ir.model.appearance_bindings.is_empty());
}
