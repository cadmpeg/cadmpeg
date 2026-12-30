// SPDX-License-Identifier: Apache-2.0

use crate::test_support::assembly_fixture::{redirection_row, redirection_table};

#[test]
fn reference_rows_preserve_types_and_source_ordinals() {
    for (kinds, expected_xrefs, expected_derived) in [
        (vec!["XREF"], vec![0], vec![]),
        (vec!["DERIVED"], vec![], vec![0]),
        (
            vec!["DERIVED", "XREF", "DERIVED", "XREF"],
            vec![1, 3],
            vec![0, 2],
        ),
    ] {
        let bytes = redirection_table(
            &kinds
                .iter()
                .map(|kind| redirection_row(kind, "part.f3d"))
                .collect::<Vec<_>>(),
        );
        let parsed = crate::xref::parse(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &bytes,
        )
        .unwrap();
        assert_eq!(
            parsed
                .references
                .iter()
                .map(|r| r.ordinal)
                .collect::<Vec<_>>(),
            expected_xrefs
        );
        assert_eq!(
            parsed
                .derived_references
                .iter()
                .map(|r| r.ordinal)
                .collect::<Vec<_>>(),
            expected_derived
        );
        for r in &parsed.derived_references {
            assert_eq!(r.id, format!("f3d:derived:reference#{}", r.ordinal));
            assert_eq!(r.from.as_str(), "root.f3d");
            assert_eq!(r.relative_path.as_str(), "part.f3d");
            assert_eq!(r.neutron_role.as_str(), "role");
            assert_eq!(r.neutron_data, "data");
        }
        assert_eq!(
            crate::xref_compose::root_occurrences(&parsed)
                .unwrap()
                .len(),
            expected_xrefs.len()
        );
    }
}
