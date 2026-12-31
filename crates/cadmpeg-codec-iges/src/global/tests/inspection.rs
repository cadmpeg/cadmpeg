// SPDX-License-Identifier: Apache-2.0

use super::{point_file_with_version_flag, valid_global_fields};
use crate::test_support::test_curves_and_surfaces::point_file_with_global;

#[test]
fn inspect_reports_the_resolution_losses_it_charges_as_typed_losses() {
    let mut fields = valid_global_fields();
    fields[11] = "7Hproduct".into();
    fields[16] = String::new();
    fields[22] = "6".into();
    let mut global = fields.join(",");
    global.push(';');

    let summary = crate::test_support::inspect_default(&point_file_with_global(global.as_bytes()));

    assert!(summary.notes.contains(&"iges_version=4.0".into()));
    assert_eq!(
        crate::test_support::loss_count(
            &summary.losses,
            crate::loss::IgesLossCode::SourceDialectUnverified
        ),
        0
    );
    assert!(
        crate::test_support::loss_count(
            &summary.losses,
            crate::loss::IgesLossCode::LineWeightScaleUnavailable
        ) > 0
    );
}

#[test]
fn inspect_distinguishes_an_unknown_declaration_from_its_effective_version() {
    for (flag, version) in [("12", "5.3"), ("0", "2.0")] {
        let summary = crate::test_support::inspect_default(&point_file_with_version_flag(flag));
        assert!(
            summary.notes.contains(&"iges_version=unverified".into()),
            "{flag}: {:#?}",
            summary.notes
        );
        assert!(
            summary
                .notes
                .contains(&format!("iges_declared_version_flag={flag}")),
            "{flag}: {:#?}",
            summary.notes
        );
        assert!(
            summary
                .notes
                .contains(&format!("iges_effective_version={version}")),
            "{flag}: {:#?}",
            summary.notes
        );
        assert_eq!(
            summary
                .dialects()
                .expect("inspection classifies the document")
                .primary()
                .dialect()
                .as_str(),
            "iges:unknown"
        );
    }

    let summary = crate::test_support::inspect_default(&point_file_with_version_flag("11"));
    assert!(summary.notes.contains(&"iges_version=5.3".into()));
    assert!(
        !summary
            .notes
            .iter()
            .any(|note| note.starts_with("iges_declared_version_flag=")
                || note.starts_with("iges_effective_version=")),
        "{:#?}",
        summary.notes
    );
}
