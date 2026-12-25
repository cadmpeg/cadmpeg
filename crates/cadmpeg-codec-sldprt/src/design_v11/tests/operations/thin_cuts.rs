// SPDX-License-Identifier: Apache-2.0
//! The operation of thin cuts.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};

use super::super::{part_with_history, timeline_feature, typed_timeline};
use crate::loss::SldprtLossCode;

/// A thin cut subtracts by its class where nothing else states its operation.
#[test]
fn a_thin_cut_subtracts_by_its_class() {
    for (class, cuts) in [("moCutThin_c", true), ("moBossThin_c", false)] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss1" id="7"/><Extrusion Name="Thin1" id="9"/></Keywords>"#,
            &[("moExtrusion_c", "Boss1", 7), (class, "Thin1", 9)],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let (timeline, _, typed) = typed_timeline(&ir, &native);
        let feature = timeline_feature(&timeline, "Thin1");
        let Operation::Extrude(extrude) = &feature.definition.operation else {
            panic!("expected an extrude")
        };
        let cut = matches!(
            extrude.output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                ..
            })
        );
        assert_eq!(cut, cuts, "{class}");
        let code = SldprtLossCode::DesignThinCutOperationAssumed.kind();
        let noted = typed.operations.iter().any(|note| note.code == code);
        assert_eq!(noted, cuts, "{class}");
    }
}
