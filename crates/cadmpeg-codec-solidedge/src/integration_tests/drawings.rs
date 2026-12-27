// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn drawing_decode_binds_model_document_and_states_root_and_projection() {
    use crate::layout::{
        drawing_model_occurrence as occurrence, drawing_typed_relation as relation,
        drawing_view_header, file_moniker,
    };
    use cadmpeg_ir::drawings::{DrawingDefinition, ProjectionAngle};
    use cadmpeg_ir::pmi::PmiTarget;
    use cadmpeg_ir::products::Storage;
    use test_support::{Object, RecordValue};

    let mut model = vec![0; occurrence::LEN];
    model[occurrence::SITE..occurrence::SITE + 4].copy_from_slice(&7u32.to_le_bytes());
    let mut binding = vec![0; relation::LEN];
    binding[relation::SOURCE..relation::SOURCE + 4].copy_from_slice(&6u32.to_le_bytes());
    binding[relation::TARGET..relation::TARGET + 4].copy_from_slice(&5u32.to_le_bytes());
    let objects = [
        test_support::drawing_sheet(1, 1, 0, "Sheet"),
        test_support::drawing_group(&[1]),
        Object {
            id: 4,
            form: 0,
            flags: 0,
            body: vec![0; 28],
        },
        Object {
            id: 5,
            form: 3,
            flags: 0,
            body: vec![0; drawing_view_header::LEN],
        },
        Object {
            id: 6,
            form: 4,
            flags: 0,
            body: model,
        },
        Object {
            id: 7,
            form: 5,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 8,
            form: 6,
            flags: 0,
            body: binding,
        },
        Object {
            id: 9,
            form: 7,
            flags: 0,
            body: test_support::property_set(
                0,
                &[("JDV_ThirdAngleProjectionOnOff", RecordValue::Word(6, 1))],
            ),
        },
    ];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let types = test_support::type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JDrawingView3d",
            "CLSID_JModelOccurrence",
            "JSite",
            "CLSID_JDraftTypedRelation",
            "JPrefPersist",
        ],
        &[],
    );
    let mut link = vec![0; 12];
    link.extend(file_moniker::CLSID_VALUE);
    link.extend(0u16.to_le_bytes());
    link.extend(10u32.to_le_bytes());
    link.extend(b"synthetic\0");
    link.extend(u16::MAX.to_le_bytes());
    let bytes = test_support::document(&[
        ("PSMtypetable", types),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMcluster0", cluster),
        ("JSite7/\x01Ole", link),
    ]);
    let result = crate::test_support::decode(bytes);
    assert!(!result.report().geometry_transferred());
    let ir = result.ir();
    assert_eq!(
        ir.model
            .product_definitions
            .iter()
            .filter(|definition| definition.is_root())
            .count(),
        1
    );
    let external = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| matches!(definition.storage, Storage::External(_)))
        .unwrap();
    let Storage::External(document) = &external.storage else {
        panic!("external model");
    };
    assert_eq!(
        document
            .path
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("synthetic")
    );
    let sheet = ir
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::Sheet(sheet) => Some(sheet),
            _ => None,
        })
        .unwrap();
    assert_eq!(sheet.projection, Some(ProjectionAngle::Third));
    let view = ir
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::View(view) => Some(view),
            _ => None,
        })
        .unwrap();
    assert_eq!(view.shows.len(), 1);
    assert_eq!(
        view.shows[0].entity,
        PmiTarget::Product {
            product: external.id.clone()
        }
    );
    let unread = crate::loss::SolidEdgeLossCode::DrawingViewModelUnread
        .note("")
        .code;
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != unread));
}

#[test]
fn drawing_without_cluster_table_reads_sheets_with_assumption_loss() {
    let (cluster, map) = test_support::cluster_and_map(&[
        test_support::drawing_sheet(1, 1, 0, "First"),
        test_support::drawing_group(&[1]),
    ]);
    let file = test_support::document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        (
            "PSMtypetable",
            test_support::type_table(
                &["JSheets Object", "JSheet Object", "CLSID_JSheetGroup"],
                &[],
            ),
        ),
    ]);
    let result = crate::test_support::decode(file);
    assert_eq!(result.ir().model.drawings.len(), 2);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "container.cluster-table-assumed")
            .count(),
        1
    );
}
