// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::attributes::AttributeTarget;

#[test]
fn a_configuration_target_and_a_parameter_value_name_design_records() {
    use cadmpeg_ir::report::check::Check;

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.model
        .attributes
        .push(cadmpeg_ir::attributes::SourceAttribute {
            values: vec![Some(cadmpeg_ir::attributes::AttributeValue::Parameter(
                cadmpeg_ir::design::ids::ParameterId::mint("test:design:parameter#mass").unwrap(),
            ))],
            ..cadmpeg_ir::attributes::SourceAttribute::new(
                cadmpeg_ir::ids::AttributeId::mint("test:model:attribute#part-number").unwrap(),
                AttributeTarget::Configuration(
                    cadmpeg_ir::design::ids::ConfigurationId::mint(
                        "test:design:configuration#large",
                    )
                    .unwrap(),
                )
                .into(),
                "Part Number".into(),
            )
        });
    let report = crate::validate::validate_neutral(&ir).unwrap();
    let missing = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::ReferentialIntegrity)
        .map(|finding| finding.message.as_str())
        .collect::<Vec<_>>();
    assert!(
        missing
            .iter()
            .any(|message| message.contains("configuration")),
        "{missing:?}"
    );
    assert!(
        missing.iter().any(|message| message.contains("parameter")),
        "{missing:?}"
    );
}
