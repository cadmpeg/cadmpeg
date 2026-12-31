// SPDX-License-Identifier: Apache-2.0
//! The bend allowance of a sheet-metal template (`sldprt.md` §2).

use std::collections::BTreeSet;

use super::outside_history::{project_allowing, End};
use crate::loss::SldprtLossCode;

#[test]
fn a_held_k_factor_outside_the_sheet_states_no_allowance() {
    let project = |factor: &str| {
        let keywords = format!(
            r#"<Keywords Name="Part"><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">3.7</Dimension><Dimension Name="D2">{factor}</Dimension><Dimension Name="Thickness">1.3</Dimension></Feature><Extrusion Name="Boss" Type="BossExtrude" id="7"/></Keywords>"#
        );
        let mut ir = super::part_with_history(
            keywords.as_bytes(),
            &[
                ("moTemplateSheetMetal_c", "Rule", 31),
                ("moExtrusion_c", "Boss", 7),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let read = crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                &native.feature_histories,
                &crate::resolved_features::datums::Datums::default(),
                &native.feature_input_lanes,
            )
            .expect("the history reads"),
            parameters: crate::history::parameters::project_parameters(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &native.feature_histories,
            )
            .expect("the parameters read"),
            ..crate::design_read::DesignRead::default()
        };
        let end = End {
            rollback: crate::rollback::Reading::End {
                last: "Boss".to_owned(),
                recorded: BTreeSet::new(),
            },
            saved_solids: None,
        };
        let losses = project_allowing(
            &mut ir,
            &read,
            (&native.feature_histories, &native.feature_histories),
            &native.feature_input_lanes,
            super::super::EquationManagers::default(),
            end,
            &[("Rule".to_owned(), [1, 0, 0, 0, 1])],
        );
        let refusals = losses
            .iter()
            .filter(|loss| SldprtLossCode::DesignSheetAllowanceUnread.kind() == loss.code)
            .count();
        let [rule] = ir.design.sheet_metal_rules.as_slice() else {
            panic!("one rule: {:#?}", ir.design.sheet_metal_rules);
        };
        (rule.allowance.is_some(), refusals)
    };
    assert_eq!(project("0.4"), (true, 0));
    assert_eq!(project("1.5"), (false, 1));
}
