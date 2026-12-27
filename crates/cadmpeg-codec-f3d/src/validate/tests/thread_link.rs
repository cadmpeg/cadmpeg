// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::topology::{
    construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
};

/// Whether a Thread scope with the reference `table` and the construction that
/// `edit` leaves holds beside face group 100, whose sole member is record 101.
fn holds(table: &[u32], edit: impl Fn(&mut serde_json::Value)) -> bool {
    let mut wire = cadmpeg_core::json!({
        "external": false, "class": "6H", "designation_offset": 3038,
        "designation": "M8x1", "nominal_size_text": "8.0", "nominal_size": 8.0,
        "profile": "ISO Metric profile", "major_diameter": 0.8,
        "minor_diameter": 0.6, "pitch_diameter": 0.7, "pitch": 0.1, "modeled": false,
        "angle": 60.0, "full_length": true,
        "trailing_reference_record_index": 101, "trailing_reference_offset": 3160,
        "end": "high", "layout": "stated", "hand": "right", "face_group_source": "record", "face_group_record_indices": [100]
    });
    edit(&mut wire);
    let construction: DesignThreadConstruction = json::from_value(wire).unwrap();
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut native = super::construction_group::native(true, false);
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Thread,
            10,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.byte_offset = 3000;
                draft.reference_count_offset = 3200;
                draft.reference_members = ReferenceRun::unlocated(table.to_vec());
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
                draft.payload = DesignScopePayload::Thread(Some(construction));
            })
            .unwrap();
        native
            .design_record_headers
            .push(cadmpeg_f3d_native::records::decal::DesignRecordHeader {
                id: "f3d:Design/BulkStream.dat:design-record-header#10".into(),
                record_index: 10,
                class_tag: scope.class_tag.clone(),
                byte_offset: 3000,
            });
        native.design_parameter_scopes = vec![scope];
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X10);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::parameter_scopes::validate_parameter_scopes(&ctx, &mut findings).unwrap();
        findings.is_empty()
    })
}

#[test]
fn a_thread_links_its_hole_and_its_face_groups() {
    assert!(holds(&[100, 101], |_| {}));
    for (field, value) in [
        ("designation_offset", 3000),
        ("trailing_reference_offset", 3038),
        ("trailing_reference_offset", 9000),
        ("trailing_reference_record_index", 77),
    ] {
        assert!(
            !holds(&[100, 101], |wire| wire[field] = cadmpeg_core::json!(value)),
            "{field} {value}"
        );
    }
}

#[test]
fn a_thread_group_stands_at_its_ordinal_in_the_reference_table() {
    assert!(!holds(&[101, 100], |_| {}));
    assert!(holds(&[100, 10, 101], |_| {}));
    for groups in [cadmpeg_core::json!([101]), cadmpeg_core::json!([100, 100])] {
        assert!(!holds(&[100, 101], |wire| {
            wire["face_group_record_indices"] = groups.clone();
        }));
    }
}
