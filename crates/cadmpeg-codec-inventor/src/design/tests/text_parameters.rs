// SPDX-License-Identifier: Apache-2.0
//! Text-parameter tests: record grammar and projection under the table owner.

use super::*;

#[test]
fn parses_generated_text_parameter_record() {
    use crate::test_support::test_fixtures::{push_u16, push_u32, push_utf16};
    let mut payload = Vec::new();
    push_u32(&mut payload, 0);
    push_u16(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_utf16(&mut payload, "job_number");
    push_u32(&mut payload, 1);
    push_utf16(&mut payload, "A-102");
    let arena = DecodeArena::new();
    let (ctx, source) = DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service())
        .expect("text parameter view");
    let parsed = parse_text_parameter(&ctx, source, 22).expect("text parameter parses");
    assert_eq!(parsed.name, "job_number");
    assert_eq!(parsed.flag, 1);
    assert_eq!(parsed.text, "A-102");
}

#[test]
fn a_text_parameter_projects_under_its_table_owner() {
    let mut inventory = single_parameter_inventory();
    inventory.text_parameters.push(Located::new(
        PmDcTextParameterPayload {
            save_version_major: 22,
            header: PmDcContentHeader {
                header_value: 0,
                header_id: 0,
                next: reference(0, false),
                flags: 0,
                flags_extension: None,
                context: reference(DOCUMENT_TABLE_INDEX, true),
                source_index: 1,
                stamps: Vec::new(),
            },
            name: "job_number".into(),
            flag: 0,
            text: "A-102".into(),
        },
        crate::record_identity::RecordTypeId::from_bytes(TEXT_PARAMETER_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        6,
    ));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("empty fixture view");
    let scopes = document_scopes(&[("ratio", 3), ("job_number", 6)]);
    let projection =
        project_text_parameters(&ctx, &inventory, &scopes, &mut 0).expect("projection");
    assert_eq!(projection.unresolved_scopes, 0);
    assert_eq!(projection.reads.len(), 1);
    assert_eq!(projection.reads[0].name, "job_number");
    assert_eq!(projection.reads[0].text, "A-102");
    assert_eq!(
        projection.reads[0].id.as_str(),
        "inventor:design:parameter#segment-6"
    );
    let missing = document_scopes(&[("ratio", 3)]);
    let projection =
        project_text_parameters(&ctx, &inventory, &missing, &mut 0).expect("projection");
    assert_eq!(projection.unresolved_scopes, 1);
    assert!(projection.reads.is_empty());
}
