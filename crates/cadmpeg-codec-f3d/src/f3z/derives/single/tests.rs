// SPDX-License-Identifier: Apache-2.0

use super::{follow, ROOT};
use crate::design::decode::external_derive::DesignExternalDerive;
use crate::xref::XrefTable;
use cadmpeg_f3d_native::records::xref::DerivedReference;

const ASSET: &str = "1111abcd-2222-4333-8444-555555555555";
const OTHER_ASSET: &str = "2222abcd-2222-4333-8444-555555555555";

fn table(rows: &[(&str, &str)]) -> XrefTable {
    let mut table = XrefTable::default();
    for (ordinal, (path, asset)) in (0_u32..).zip(rows) {
        table.derived_references.push(DerivedReference {
            id: format!("f3d:derived:reference#{ordinal}"),
            ordinal,
            from: "root.f3d".to_owned().try_into().unwrap(),
            relative_path: (*path).to_owned().try_into().unwrap(),
            neutron_role: format!("role-{ordinal}").try_into().unwrap(),
            neutron_data: String::new(),
        });
        table.derived_assets.insert(ordinal, (*asset).to_owned());
    }
    table
}

fn derive() -> DesignExternalDerive {
    DesignExternalDerive {
        record_index: 5,
        source_asset_guid: ASSET.to_ascii_uppercase(),
        source_name: "source".into(),
        derived_name: "Derived from source".into(),
        scope_records: vec![10],
        result_count: 1,
        source_targets: vec![275],
        body_targets: vec![275],
        sketch_targets: Vec::new(),
    }
}

#[test]
fn a_derive_follows_the_one_document_with_its_asset_guid() {
    for (rows, path) in [
        (
            vec![("a.f3d", OTHER_ASSET), ("b.f3d", ASSET)],
            Some("b.f3d"),
        ),
        (vec![("b.f3d", ASSET), ("b.f3d", ASSET)], Some("b.f3d")),
        (vec![("a.f3d", ASSET), ("b.f3d", ASSET)], None),
        (vec![("a.f3d", OTHER_ASSET)], None),
    ] {
        let followed = follow(vec![derive()], &table(&rows));
        let found = followed.documents.get(ROOT).map(|derives| {
            derives
                .iter()
                .map(|(_, path)| path.as_str())
                .collect::<Vec<_>>()
        });
        assert_eq!(found, path.map(|path| vec![path]), "{rows:?}");
        assert_eq!(followed.identities.len(), usize::from(path.is_some()));
    }
}
