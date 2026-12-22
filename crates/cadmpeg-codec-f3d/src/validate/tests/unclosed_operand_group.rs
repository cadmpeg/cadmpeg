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
            let native = crate::native::F3dNative {
                design_parameter_scopes: vec![scope],
                design_record_headers: vec![crate::records::decal::DesignRecordHeader {
                    id: "f3d:Design/BulkStream.dat:design-record#102".to_owned(),
                    record_index: 102,
                    class_tag: "358".to_owned().try_into().unwrap(),
                    byte_offset: 0,
                }],
                ..Default::default()
            };
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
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
            let related = findings
                .iter()
                .map(|finding| finding.related.clone())
                .collect::<Vec<_>>();
            assert_eq!(
                related,
                [
                    Vec::new(),
                    vec!["f3d:Design/BulkStream.dat:design-record#102".to_owned()]
                ]
            );
        });
    }
}

#[test]
fn a_scope_without_unclosed_groups_reports_no_unread_operand() {
    crate::test_support::with_decode_context(|decode| {
        let native = crate::native::F3dNative {
            design_parameter_scopes: vec![DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                DesignFeatureKind::Fillet,
                10,
            )],
            ..Default::default()
        };
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_unclosed_operand_groups(&ctx, &mut findings);
        assert!(findings.is_empty());
    });
}

/// The unclosed groups of a decoded Pipe scope that references a Hole
/// point-data record with its type row at `row`, and the unread-operand
/// warnings that validation reports for them.
fn point_data_reference(row: crate::test_support::pipe::PointDataRow) -> (Vec<u32>, usize) {
    use crate::test_support::pipe::{Config, Fixture, Layout};
    crate::test_support::with_decode_context(|decode| {
        let native = Fixture::new(Config {
            layout: Layout {
                hole_point_data: Some(row),
                ..Layout::default()
            },
            ..Config::default()
        })
        .decode(decode)
        .expect("Pipe fixture decode");
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.kind() == DesignFeatureKind::Pipe)
            .expect("Pipe scope");
        let unclosed = scope.unclosed_construction_operand_groups.clone();
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_unclosed_operand_groups(&ctx, &mut findings);
        (unclosed, findings.len())
    })
}

#[test]
fn a_reference_registered_as_point_data_in_its_stream_is_no_unread_operand() {
    use crate::test_support::pipe::PointDataRow;
    assert_eq!(
        point_data_reference(PointDataRow::InStream),
        (Vec::new(), 0)
    );
    assert_eq!(point_data_reference(PointDataRow::Absent), (vec![700], 1));
    assert_eq!(
        point_data_reference(PointDataRow::OtherStream),
        (vec![700], 1)
    );
}
