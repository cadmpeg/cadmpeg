// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;

use crate::test_support::history::sldprt_with_keyword_classes;

const ROOT: &str = "sldprt:model:product-definition#root";

#[test]
fn template_defaults_reference_the_projected_parameters_and_apply_the_rule() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="D2">0.31</Dimension><Dimension Name="Thickness">1.3mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    let ir = decoded.ir();
    let [rule] = ir.design.sheet_metal_rules.as_slice() else {
        panic!("one rule");
    };
    assert_eq!(rule.scope.as_str(), ROOT);
    assert!(rule.allowance.is_none());
    assert!(rule.bend.radius_side.is_none());
    let Some(Dimension::Parameter(thickness)) = &rule.thickness else {
        panic!("parameter reference");
    };
    let Some(Dimension::Parameter(radius)) = &rule.bend.radius else {
        panic!("parameter reference");
    };
    for (id, name, expected) in [(thickness, "Thickness", 1.3), (radius, "D1", 3.7)] {
        let parameter = ir.design.parameters.iter().find(|p| &p.id == id).unwrap();
        assert!(parameter
            .name
            .as_ref()
            .is_some_and(|stored| *stored == name));
        assert_eq!(
            parameter.kind,
            Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                cadmpeg_ir::design::units::Quantity::LENGTH
            ))
        );
        let Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) = parameter.value
        else {
            panic!("numeric length");
        };
        assert!((value.get() - expected).abs() < 1.0e-12);
    }
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.native_ref.as_ref() == rule.native_ref.as_ref())
        .unwrap();
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("typed template");
    };
    assert!(matches!(
        &sheet.kind,
        cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind::ApplyRule { rule: id, bodies: None }
        if id == &rule.id
    ));
    for name in ["D1", "Thickness"] {
        assert!(
            sheet
                .native_options
                .keys()
                .any(|key| key.as_str().ends_with(name)),
            "template value {name} is stated"
        );
    }
    // `D2` has no unit without a readable allowance form.
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::DesignNativeValueOmitted.kind()
            && loss.message.contains("native parameter D2")
    }));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::DesignSheetTemplateFieldsUnread.kind()
    }));
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::FeatureNativeKindRetained.kind()
    }));
    crate::design_v11::tests::assert_no_design_findings(ir);
}

#[test]
fn a_template_without_defaults_states_no_rule() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"/></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    let ir = decoded.ir();
    assert!(ir.design.sheet_metal_rules.is_empty());
    assert!(ir.design.features.iter().all(|feature| {
        !matches!(
            feature.definition.operation,
            FeatureOperation::SheetMetal(_)
        )
    }));
}

#[test]
fn an_edge_flanges_parameters_do_not_define_a_template_rule() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Edge-Flange" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Thickness">1.3mm</Dimension></Feature></Keywords>"#,
        &[("moEdgeFlange_c", "Rule", 31)],
    ));
    let ir = decoded.ir();
    assert!(ir.design.sheet_metal_rules.is_empty());
}

#[test]
fn flat_pattern_is_typed_in_a_separate_root_without_a_current_state() {
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::refs::{Member, Position};

    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"/><Feature Name="Flat" Type="FlatPattern" id="32"/></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31), ("moFlatPattern_c", "Flat", 32)],
    ));
    let ir = decoded.ir();
    let flat = ir
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(&feature.definition.operation, FeatureOperation::SheetMetal(sheet)
            if matches!(sheet.kind, SheetMetalKind::FlatPattern { fixed: None }))
        })
        .expect("typed flat pattern");
    let member = Member::Feature(flat.id.clone());
    let container = ir.design.containers.iter().find(|container| {
        matches!(container, Container::Ordered { members, .. } if members.contains(&member))
    }).expect("flat timeline");
    let Container::Ordered {
        id, kind, members, ..
    } = container
    else {
        panic!("timeline");
    };
    assert_eq!(*kind, OrderedKind::Timeline);
    assert_eq!(members.as_slice(), std::slice::from_ref(&member));
    let scope = ir.design.scopes.first().expect("scope");
    assert!(scope.roots.contains(id));
    assert_eq!(scope.roots.len(), 2);
    assert_eq!(scope.current.len(), 1);
    assert_eq!(scope.current[0].bodies.len(), ir.geometry.bodies.len());
    crate::design_v11::tests::assert_no_design_findings(ir);
    for current in &scope.current {
        assert!(!matches!(&current.at, Position::Start(root) if root == id));
        assert!(
            !matches!(&current.at, Position::After(at) if at == &member || at == &Member::Container(id.clone()))
        );
    }
    assert!(ir.design.containers.iter().any(|container| {
        matches!(container, Container::Ordered { id: other, members, .. }
            if other != id && !members.contains(&member))
    }));
}

#[test]
fn flat_pattern_template_stays_native_in_the_folded_timeline() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Template" Type="FlatPattern" id="41"/></Keywords>"#,
        &[("moTemplateFlatPattern_c", "Template", 41)],
    ));
    assert_eq!(decoded.ir().design.scopes[0].roots.len(), 1);
    assert!(decoded.ir().design.features.iter().all(|feature| {
        !matches!(
            &feature.definition.operation,
            FeatureOperation::SheetMetal(_)
        )
    }));
}

#[test]
fn a_folder_across_folded_and_flat_members_is_not_stated() {
    use cadmpeg_ir::design::container::Container;

    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Group" Type="FtrFolder" id="51"><Feature Name="Rule" Type="Sheet-Metal" id="52"/><Feature Name="Flat" Type="FlatPattern" id="53"/></Feature></Keywords>"#,
        &[("moFtrFolder_c", "Group", 51), ("moTemplateSheetMetal_c", "Rule", 52), ("moFlatPattern_c", "Flat", 53)],
    ));
    let ir = decoded.ir();
    assert_eq!(ir.design.scopes[0].roots.len(), 2);
    assert!(ir.design.containers.iter().all(|container| {
        !matches!(container, Container::Ordered { folders, .. } if !folders.is_empty())
    }));
    crate::design_v11::tests::assert_no_design_findings(ir);
}

fn wall_losses(decoded: &cadmpeg_test_support::EditableDecodeResult) -> usize {
    let code = crate::loss::SldprtLossCode::DesignSheetWallUnread.kind();
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count()
}

#[test]
fn a_base_flange_with_no_stated_side_stays_native_with_a_loss() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="Thickness">1.3mm</Dimension></Feature><Feature Name="Flange" Type="Base-Flange" id="32"/></Keywords>"#,
        &[
            ("moTemplateSheetMetal_c", "Rule", 31),
            ("moSMBaseFlange_c", "Flange", 32),
        ],
    ));
    let ir = decoded.ir();
    let flange = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Flange"))
        .expect("the base flange is a design feature");
    assert!(matches!(
        flange.definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert_eq!(wall_losses(&decoded), 1);
}

#[test]
fn a_part_with_no_base_flange_states_no_wall_loss() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="Thickness">1.3mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    assert_eq!(wall_losses(&decoded), 0);
}

#[test]
fn a_flat_pattern_and_template_rule_have_unique_design_identities() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Thickness">1.3mm</Dimension></Feature><Feature Name="Flat" Type="FlatPattern" id="32"/></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31), ("moFlatPattern_c", "Flat", 32)],
    ));
    let ir = decoded.ir();
    assert_eq!(ir.design.sheet_metal_rules.len(), 1);
    assert_eq!(ir.design.scopes[0].roots.len(), 2);
    crate::design_v11::tests::assert_no_design_findings(ir);
}

#[test]
fn flanges_use_the_design_feature_identity() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="Thickness">1.3mm</Dimension></Feature><Feature Name="Base" Type="Base-Flange" id="32"/><Feature Name="Edge" Type="Edge-Flange" id="33"/></Keywords>"#,
        &[
            ("moTemplateSheetMetal_c", "Rule", 31),
            ("moSMBaseFlange_c", "Base", 32),
            ("moEdgeFlange_c", "Edge", 33),
        ],
    ));
    let ir = decoded.ir();
    for name in ["Base", "Edge"] {
        let design = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .expect("a design feature");
        let expected = crate::history::project::neutral_feature_id(
            design.native_ref.as_ref().unwrap().as_str(),
        )
        .unwrap();
        assert_eq!(design.id, expected, "{name}");
    }
}

/// The value of the parameter `id` of `ir`, where its kind is a length.
fn length_value(
    ir: &cadmpeg_ir::document::CadIr,
    id: &cadmpeg_ir::design::ids::ParameterId,
) -> Option<f64> {
    let parameter = ir.design.parameters.iter().find(|p| &p.id == id)?;
    if parameter.kind
        != Some(cadmpeg_ir::design::units::ValueKind::Quantity(
            cadmpeg_ir::design::units::Quantity::LENGTH,
        ))
    {
        return None;
    }
    match parameter.value.as_ref()? {
        cadmpeg_ir::design::parameter::ParameterValue::Number(value) => Some(value.get()),
        _ => None,
    }
}

#[test]
fn a_thickness_named_in_another_language_is_the_rules_thickness() {
    for class in ["moTemplateSheetMetal_c", "moSheetMetal_c"] {
        let decoded = super::decode(sldprt_with_keyword_classes(
            br#"<Keywords><Feature Name="Rule" Type="Label A" id="31"><Dimension Name="Label B">1.3mm</Dimension><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="D2">0.31</Dimension></Feature></Keywords>"#,
            &[(class, "Rule", 31)],
        ));
        let ir = decoded.ir();
        let [rule] = ir.design.sheet_metal_rules.as_slice() else {
            panic!("one rule from {class}");
        };
        let Some(Dimension::Parameter(thickness)) = &rule.thickness else {
            panic!("thickness parameter from {class}");
        };
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|p| &p.id == thickness)
            .unwrap();
        assert!(parameter
            .name
            .as_ref()
            .is_some_and(|name| *name == "Label B"));
        assert!(length_value(ir, thickness).is_some_and(|value| (value - 1.3).abs() < 1.0e-12));
        crate::design_v11::tests::assert_no_design_findings(ir);
    }
}

#[test]
fn a_bodys_sheet_metal_copies_state_no_rule() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Body" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="D7">1.3mm</Dimension></Feature></Keywords>"#,
        &[("moSheetMetal_c", "Body", 31)],
    ));
    assert!(decoded.ir().design.sheet_metal_rules.is_empty());
}

#[test]
fn the_flange_length_of_an_edge_flange_and_its_bend_is_a_length() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Edge" Type="Edge-Flange" id="31"><Dimension Name="D7">30mm</Dimension></Feature><Feature Name="Bend" Type="EdgeBend" id="32"><Dimension Name="D7">30mm</Dimension></Feature></Keywords>"#,
        &[("moEdgeFlange_c", "Edge", 31), ("moOneBend_c", "Bend", 32)],
    ));
    let ir = decoded.ir();
    let lengths = ir
        .design
        .parameters
        .iter()
        .filter(|p| p.name.as_ref().is_some_and(|name| *name == "D7"))
        .map(|p| length_value(ir, &p.id))
        .collect::<Vec<_>>();
    assert_eq!(lengths.len(), 2);
    assert!(lengths
        .iter()
        .all(|value| value.is_some_and(|value| (value - 30.0).abs() < 1.0e-12)));
}
