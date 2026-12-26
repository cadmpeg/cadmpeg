// SPDX-License-Identifier: Apache-2.0

use crate::test_support::configuration_table::{property_target, string_cell, table_document};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::configuration::{DesignConfiguration, DesignConfigurationKind};

const FINDING: &str = "Fusion Design configurations have no single authored table order";

fn document(name: &str, rows: bool) -> DesignConfiguration {
    let rows = if rows {
        vec![("r", "Row", vec![("P", string_cell("x"))])]
    } else {
        Vec::new()
    };
    let order = if rows.is_empty() { vec![] } else { vec!["r"] };
    DesignConfiguration::try_new(
        name.into(),
        DesignConfigurationKind::Table,
        table_document("1", &[("P", property_target("Part Number"))], &rows, &order)
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap()
}

fn scoped_document(scope: &str, name: &str, rows: bool) -> DesignConfiguration {
    let mut value = json::to_value(document(name, rows)).unwrap();
    value["id"] = cadmpeg_core::json!(format!(
        "f3d:role-{scope}/reference-0/occurrence-0@configuration:entry#{name}"
    ));
    json::from_value(value).unwrap()
}

fn configuration_messages(documents: Vec<DesignConfiguration>) -> Vec<String> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let native = cadmpeg_f3d_native::native::F3dNative {
        design_configurations: documents,
        ..Default::default()
    };
    crate::test_support::with_decode_context(|decode| {
        let ctx = super::validation_ctx(&ir, &native, decode);
        let mut findings = Vec::new();
        super::super::design_records::validate_configurations(&ctx, &mut findings);
        findings
            .into_iter()
            .map(|finding| finding.message)
            .collect()
    })
}

#[test]
fn configuration_names_and_table_order_keep_their_member_document_scope() {
    let separate = configuration_messages(vec![
        scoped_document("a", "same.dsgcfg", true),
        scoped_document("b", "same.dsgcfg", true),
    ]);
    assert!(separate.is_empty(), "{separate:?}");
    let duplicate = configuration_messages(vec![
        scoped_document("a", "same.dsgcfg", false),
        scoped_document("a", "same.dsgcfg", false),
    ]);
    assert_eq!(
        duplicate,
        ["Fusion Design configuration entry name is duplicated"]
    );
    let two_orders = configuration_messages(vec![
        scoped_document("a", "first.dsgcfg", true),
        scoped_document("a", "second.dsgcfg", true),
    ]);
    assert_eq!(two_orders, [FINDING]);
}
