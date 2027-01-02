// SPDX-License-Identifier: Apache-2.0
//! The bend allowance of a sheet-metal template (`sldprt.md` §2).

use std::collections::BTreeSet;

use super::outside_history::{project_allowing, End};
use crate::loss::SldprtLossCode;
use crate::native::SldprtNative;
use crate::records::{ArchiveParameterClass, FeatureInputScalar, FeatureInputScalarRole};
use cadmpeg_ir::scalar::FiniteReal;

/// Adds to the lane the scalar that the feature `feature` holds under `name`.
fn state_scalar(native: &mut SldprtNative, feature: &str, name: &str, value: f64) {
    let mut records = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features);
    let record = records
        .find(|record| record.name == feature)
        .unwrap()
        .id
        .clone();
    let lane = &mut native.feature_input_lanes[0];
    let held = lane
        .names
        .iter()
        .find(|held| held.value == feature)
        .unwrap();
    let offset = held.offset.checked_add(1).unwrap();
    let (parent, id) = (lane.id.clone(), format!("name#{name}"));
    let named = crate::test_support::records::input_name(&id, &parent, offset, name);
    lane.names.push(named);
    lane.scalars.push(FeatureInputScalar {
        id: format!("scalar#{name}"),
        parent,
        feature_ref: Some(record),
        ordinal: 0,
        offset,
        object_id: None,
        name: id,
        value: FiniteReal::new(value),
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: Some(ArchiveParameterClass::Scaler),
        archive_object_id: None,
    });
}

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
        let mut native = crate::test_support::native::sldprt_native(&ir);
        state_scalar(&mut native, "Rule", "D2", factor.parse().unwrap());
        let mut read = crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                &native.feature_histories,
                &crate::resolved_features::datums::Datums::default(),
                &native.feature_input_lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .expect("the history reads"),
            parameters: crate::history::parameters::project_parameters(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &native.feature_histories,
            )
            .expect("the parameters read"),
            ..crate::design_read::DesignRead::default()
        };
        // The scalar of D2 states that the dimension is a real number.
        let mut parameters = read.parameters.iter_mut();
        let d2 = parameters.find(|held| held.name == "D2").unwrap();
        d2.native_ref = Some("scalar#D2".to_owned());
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
