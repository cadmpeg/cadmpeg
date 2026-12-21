// SPDX-License-Identifier: Apache-2.0
//! Construction operand groups whose frame does not close.

use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::report::Severity;

#[test]
fn every_scope_reports_each_distinct_unclosed_group_as_an_unread_operand() {
    for kind in [
        DesignFeatureKind::Fillet,
        DesignFeatureKind::Revolve,
        DesignFeatureKind::Sweep,
        DesignFeatureKind::Loft,
        DesignFeatureKind::Extrude,
    ] {
        crate::test_support::with_decode_context(|decode| {
            let id = "f3d:Design/BulkStream.dat:design-parameter-scope#10";
            let mut scope = DesignParameterScope::empty(id, kind.clone(), 10);
            scope
                .try_edit(|draft| draft.unclosed_construction_operand_groups = vec![102, 100, 102])
                .unwrap();
            let mut native = crate::native::F3dNative::default();
            native.design_parameter_scopes = vec![scope];
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::super::Ctx::new(&ir, &native, decode);
            let mut findings = Vec::new();
            super::super::construction_operands::validate_unclosed_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.len(), 2, "{kind:?}");
            assert!(findings.iter().all(|finding| {
                finding.rule.as_str() == "f3d/validate.operand-unread"
                    && finding.severity == Severity::Warning
                    && finding.entity.as_deref() == Some(id)
            }));
        });
    }
}

#[test]
fn a_scope_without_unclosed_groups_reports_no_unread_operand() {
    crate::test_support::with_decode_context(|decode| {
        let mut native = crate::native::F3dNative::default();
        native.design_parameter_scopes = vec![DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
        )];
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(&ir, &native, decode);
        let mut findings = Vec::new();
        super::super::construction_operands::validate_unclosed_operand_groups(&ctx, &mut findings);
        assert!(findings.is_empty());
    });
}
