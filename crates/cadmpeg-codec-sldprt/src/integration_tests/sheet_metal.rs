// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::parameter::ParameterOwner;

use crate::test_support::history::sldprt_with_keyword_classes;

const ROOT: &str = "sldprt:model:product-definition#root";

/// The source kind of a sheet-metal operation that no stored file settles (`cadir-v11.md` §6.6).
fn source_kind(operation: &FeatureOperation) -> Option<&str> {
    match operation {
        FeatureOperation::SheetMetal(sheet) => match &sheet.kind {
            cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind::Native(kind) => {
                Some(kind.as_str())
            }
            _ => None,
        },
        _ => None,
    }
}

/// The parameter that states the thickness of the one sheet-metal rule of
/// `ir`, which `case` decodes.
#[track_caller]
fn rule_thickness<'a>(
    ir: &'a cadmpeg_ir::document::CadIr,
    case: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    let [rule] = ir.design.sheet_metal_rules.as_slice() else {
        panic!("one rule from {case}");
    };
    let Some(Dimension::Parameter(thickness)) = &rule.thickness else {
        panic!("thickness parameter from {case}");
    };
    ir.design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == thickness)
        .unwrap()
}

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
    assert_eq!(
        rule.bend.radius_side,
        Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
    );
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
    // The rule states both values, so the operation does not repeat them.
    assert!(
        sheet.native_options.is_empty(),
        "{:?}",
        sheet.native_options
    );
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
        source_kind(&feature.definition.operation) == Some("sldprt:sheet_metal")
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

fn assert_flat_pattern_records(body: bool, classless: bool) {
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::refs::{Member, Position};

    let mut xml = String::from(
        "<Keywords><Feature Name=\"Before\" Type=\"Sheet-Metal\" id=\"31\"/><Feature Name=\"Template\" Type=\"FlatPattern\" id=\"32\"/><Feature Name=\"Middle\" Type=\"Sheet-Metal\" id=\"33\"/>",
    );
    let mut classes = vec![
        ("moTemplateSheetMetal_c", "Before", 31),
        ("moTemplateFlatPattern_c", "Template", 32),
        ("moTemplateSheetMetal_c", "Middle", 33),
    ];
    let mut flat_names = vec!["Template"];
    if body {
        xml.push_str("<Feature Name=\"BodyFlat\" Type=\"FlatPattern\" id=\"34\"/>");
        classes.push(("moFlatPattern_c", "BodyFlat", 34));
        flat_names.push("BodyFlat");
    }
    if classless {
        xml.push_str("<Feature Name=\"Classless\" Type=\"FlatPattern\" id=\"35\"/>");
        flat_names.push("Classless");
    }
    xml.push_str("<Feature Name=\"After\" Type=\"Sheet-Metal\" id=\"36\"/></Keywords>");
    classes.push(("moTemplateSheetMetal_c", "After", 36));
    let decoded = super::decode(sldprt_with_keyword_classes(xml.as_bytes(), &classes));
    let ir = decoded.ir();
    let members = |names: &[&str]| {
        names
            .iter()
            .map(|name| {
                let feature = ir
                    .design
                    .features
                    .iter()
                    .find(|f| f.name.as_deref() == Some(*name))
                    .expect("feature");
                Member::Feature(feature.id.clone())
            })
            .collect::<Vec<_>>()
    };
    let folded = members(&["Before", "Middle", "After"]);
    let flat = members(&flat_names);
    for name in &flat_names {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.name.as_deref() == Some(*name))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, FeatureOperation::SheetMetal(sheet)
            if matches!(sheet.kind, SheetMetalKind::FlatPattern { fixed: None }))
        );
    }
    let scope = &ir.design.scopes[0];
    assert_eq!(scope.roots.len(), 2);
    for expected in [&folded, &flat] {
        assert!(ir.design.containers.iter().any(|container| {
            matches!(container, Container::Ordered { id, kind: OrderedKind::Timeline, members, .. }
                if members == expected && scope.roots.contains(id))
        }));
    }
    assert_eq!(scope.current.len(), 1);
    let folded_id = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered {
                id,
                members,
                rollback: None,
                ..
            } if members == &folded => Some(id),
            _ => None,
        })
        .expect("folded timeline with unstated rollback");
    assert_eq!(
        scope.current[0].at,
        Position::After(Member::Container(folded_id.clone()))
    );
    assert_eq!(scope.current[0].bodies.len(), ir.geometry.bodies.len());
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::SldprtLossCode::DesignFlatPatternFixedUnread.kind()
            })
            .count(),
        flat_names.len()
    );
    crate::design_v11::tests::assert_no_design_findings(ir);
}

#[test]
fn flat_pattern_template_is_typed_outside_the_folded_timeline() {
    assert_flat_pattern_records(false, false);
}

#[test]
fn flat_pattern_template_and_body_keep_the_folded_result() {
    assert_flat_pattern_records(true, false);
}

#[test]
fn flat_pattern_classless_record_is_typed_outside_the_folded_timeline() {
    assert_flat_pattern_records(true, true);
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
fn a_base_flange_with_no_stated_side_states_its_source_kind_with_a_loss() {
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
    assert_eq!(
        source_kind(&flange.definition.operation),
        Some("sldprt:base_flange")
    );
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

/// Whether the parameter `id` of `ir` is a length.
fn is_length(ir: &cadmpeg_ir::document::CadIr, id: &cadmpeg_ir::design::ids::ParameterId) -> bool {
    ir.design.parameters.iter().any(|p| {
        &p.id == id
            && p.kind
                == Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                    cadmpeg_ir::design::units::Quantity::LENGTH,
                ))
    })
}

/// The one rule of a part whose template states the Keywords `dimensions`.
fn rule_of(dimensions: &str) -> Vec<cadmpeg_ir::design::ops::sheet_metal::SheetMetalRule> {
    let keywords = format!(
        r#"<Keywords><Feature Name="Rule" Type="Label A" id="31">{dimensions}</Feature></Keywords>"#
    );
    let decoded = super::decode(sldprt_with_keyword_classes(
        keywords.as_bytes(),
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    decoded.ir().design.sheet_metal_rules.clone()
}

#[test]
fn a_thickness_named_in_another_language_is_the_rules_thickness() {
    for class in ["moTemplateSheetMetal_c", "moSheetMetal_c"] {
        let decoded = super::decode(sldprt_with_keyword_classes(
            br#"<Keywords><Feature Name="Rule" Type="Label A" id="31"><Dimension Name="Label B">1.3</Dimension><Dimension Name="D1">R3.7</Dimension><Dimension Name="D2">0.31</Dimension></Feature></Keywords>"#,
            &[(class, "Rule", 31)],
        ));
        let ir = decoded.ir();
        let parameter = rule_thickness(ir, class);
        assert!(parameter
            .name
            .as_ref()
            .is_some_and(|name| *name == "Label B"));
        assert!(is_length(ir, &parameter.id), "{class}");
    }
}

#[test]
fn a_template_without_exactly_one_unnamed_dimension_states_no_thickness() {
    for dimensions in [
        r#"<Dimension Name="D1">R3.7mm</Dimension><Dimension Name="D2">0.31</Dimension>"#,
        r#"<Dimension Name="Label B">1.3mm</Dimension><Dimension Name="Label C">1.3mm</Dimension><Dimension Name="D1">R3.7mm</Dimension>"#,
    ] {
        let rules = rule_of(dimensions);
        let [rule] = rules.as_slice() else {
            panic!("one rule from its radius");
        };
        assert!(rule.thickness.is_none());
        assert!(rule.bend.radius.is_some());
    }
}

#[test]
fn a_bodys_sheet_metal_copies_state_no_rule() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Body" Type="Sheet-Metal" id="31"><Dimension Name="D7">1.3</Dimension><Dimension Name="D1">R3.7</Dimension></Feature></Keywords>"#,
        &[("moSheetMetal_c", "Body", 31)],
    ));
    assert!(decoded.ir().design.sheet_metal_rules.is_empty());
}

#[test]
fn the_flange_length_of_an_edge_flange_and_its_bend_child_is_a_length() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Edge" Type="Edge-Flange" id="31"><Dimension Name="D7">30</Dimension></Feature><Feature Name="Bend" Type="Label A" id="32"><Dimension Name="D7">30</Dimension></Feature><Feature Name="Hem" Type="Label B" id="33"><Dimension Name="D7">10</Dimension></Feature><Feature Name="Fold" Type="Label C" id="34"><Dimension Name="D7">10</Dimension></Feature></Keywords>"#,
        &[
            ("moEdgeFlange_c", "Edge", 31),
            ("moOneBend_c", "Bend", 32),
            ("moHem_c", "Hem", 33),
            ("moOneBend_c", "Fold", 34),
        ],
    ));
    let ir = decoded.ir();
    let length_of = |owner: &str| {
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(owner))
            .expect("a design feature");
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|p| {
                p.name.as_ref().is_some_and(|name| *name == "D7")
                    && p.owner == Some(ParameterOwner::Feature(feature.id.clone()))
            })
            .expect("its D7");
        is_length(ir, &parameter.id)
    };
    assert!(length_of("Edge"));
    assert!(length_of("Bend"));
    assert!(!length_of("Fold"));
}

/// A `ResolvedFeatures` lane with a template whose thickness dimension object
/// states `template` metres, a base flange after it, and a body sheet-metal
/// feature whose `D7` scalar states `body` metres (`sldprt.md` §2, sheet
/// metal).
fn sheet_lane(template: f64, body: f64) -> Vec<u8> {
    use crate::test_support::history::resolved_feature_classes_with_ids;
    let mut payload = resolved_feature_classes_with_ids(&[("moTemplateSheetMetal_c", "Rule", 31)]);
    payload.extend_from_slice(b"\xff\xff\x01\x00\x1a\x00ParallelPlaneDistanceDim_c");
    payload.extend_from_slice(&[0; 40]);
    let first = payload.len();
    payload.resize(first + 194 + 8, 0);
    for gap in [0, 24, 170, 194] {
        payload[first + gap..first + gap + 8].copy_from_slice(&template.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 30]);
    payload.extend(resolved_feature_classes_with_ids(&[
        ("moSMBaseFlange_c", "Flange", 32),
        ("moSheetMetal_c", "Body", 33),
    ]));
    payload.extend_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff, 2]);
    for unit in "D7".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xfe, 0xff, 0x00, 0x00, 0x00,
    ]);
    payload.extend_from_slice(&body.to_le_bytes());
    payload.extend_from_slice(&[0; 40]);
    payload
}

fn sheet_part(template: f64, body: f64) -> Vec<u8> {
    use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
    use crate::test_support::parasolid::triangle_body;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="Label B">1.3</Dimension><Dimension Name="D1">R3.7</Dimension></Feature><Feature Name="Flange" Type="Base-Flange" id="32"/><Feature Name="Body" Type="Sheet-Metal" id="33"><Dimension Name="D7">2</Dimension><Dimension Name="D1">R3.7</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &sheet_lane(template, body),
    ));
    native_envelope_fixture(&source)
}

fn wall_messages(decoded: &cadmpeg_test_support::EditableDecodeResult) -> Vec<String> {
    let code = crate::loss::SldprtLossCode::DesignSheetWallUnread.kind();
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_body_thickness_other_than_the_templates_keeps_the_base_flange_unsettled() {
    let decoded = super::decode(sheet_part(0.0013, 0.002));
    let flange = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Flange"))
        .expect("the base flange is a design feature");
    assert_eq!(
        source_kind(&flange.definition.operation),
        Some("sldprt:base_flange")
    );
    let messages = wall_messages(&decoded);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("DR-1261"), "{}", messages[0]);
}

/// The fixture states no side of the flange's thickness, so the flange keeps
/// its source kind either way: the equal body thickness is not what stops it, and the
/// flange reaches the step after the thickness comparison (`sldprt.md` §2,
/// sheet metal, open item DR-1261).
#[test]
fn a_body_thickness_equal_to_the_templates_does_not_mark_the_flange() {
    let decoded = super::decode(sheet_part(0.0013, 0.0013));
    let flange = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Flange"))
        .expect("the base flange is a design feature");
    assert_eq!(
        source_kind(&flange.definition.operation),
        Some("sldprt:base_flange")
    );
    let messages = wall_messages(&decoded);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(flange.id.as_str()), "{}", messages[0]);
    assert!(
        messages[0].contains("the flange's flag words state no side of its thickness"),
        "{}",
        messages[0]
    );
    assert!(!messages[0].contains("DR-1261"), "{}", messages[0]);
}

#[test]
fn a_localized_template_thickness_keeps_its_parameter_link() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Blech" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Dicke">1.3mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    let parameter = rule_thickness(decoded.ir(), "localized thickness");
    assert_eq!(parameter.name.as_ref().unwrap().as_str(), "Dicke");
    let Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) = parameter.value else {
        panic!("numeric thickness");
    };
    assert!((value.get() - 1.3).abs() < 1.0e-12);
}

#[test]
fn competing_template_thickness_names_bind_thickness_and_charge_the_conflict() {
    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Thickness">1.3mm</Dimension><Dimension Name="Dicke">2mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    let ir = decoded.ir();
    let Some(Dimension::Parameter(id)) = &ir.design.sheet_metal_rules[0].thickness else {
        panic!("linked thickness");
    };
    let parameter = ir.design.parameters.iter().find(|p| &p.id == id).unwrap();
    assert_eq!(parameter.name.as_ref().unwrap().as_str(), "Thickness");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::DesignSheetThicknessNameConflict.kind()
    }));
}

#[test]
fn a_template_value_the_rule_does_not_state_stays_an_option() {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Thickness">1.3mm</Dimension><Dimension Name="D9">2.5mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31)],
    ));
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Rule"))
        .unwrap();
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("typed template");
    };
    assert!(matches!(&sheet.kind, SheetMetalKind::ApplyRule { .. }));
    let options = sheet
        .native_options
        .keys()
        .map(cadmpeg_ir::design::names::CodecName::as_str)
        .collect::<Vec<_>>();
    assert_eq!(options, ["sldprt:D9"]);
    // Every dimension is still a parameter of the design.
    assert_eq!(ir.design.parameters.len(), 3);
}

#[test]
fn a_body_restatement_applies_the_template_rule_and_reports_unread_settings() {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

    let decoded = super::decode(sldprt_with_keyword_classes(
        br#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="D1">R3.7mm</Dimension><Dimension Name="Thickness">1.3mm</Dimension></Feature><Feature Name="Body" Type="Sheet-Metal" id="32"><Dimension Name="D1">R3.7mm</Dimension></Feature></Keywords>"#,
        &[("moTemplateSheetMetal_c", "Rule", 31), ("moSheetMetal_c", "Body", 32)],
    ));
    let ir = decoded.ir();
    let body = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Body"))
        .unwrap();
    let FeatureOperation::SheetMetal(sheet) = &body.definition.operation else {
        panic!("typed body restatement");
    };
    assert!(
        matches!(&sheet.kind, SheetMetalKind::ApplyRule { rule, bodies: None }
        if rule == &ir.design.sheet_metal_rules[0].id)
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::DesignSheetTemplateFieldsUnread.kind()
            && loss.message.contains("body sheet-metal record")
    }));
    crate::design_v11::tests::assert_no_design_findings(ir);
}

#[test]
fn bends_unfolds_and_folds_state_their_source_kind() {
    for (class, kind, source) in [
        ("moOneBend_c", "SketchBend", "sldprt:bend"),
        ("moSM3dBend_c", "SketchBend", "sldprt:sketched_bend_3d"),
        ("moSketchBend_c", "SketchBend", "sldprt:sketched_bend"),
        ("moUnFold_c", "UnFold", "sldprt:unfold"),
        ("moFold_c", "Fold", "sldprt:fold"),
    ] {
        let keywords = format!(
            r#"<Keywords><Feature Name="Rule" Type="Sheet-Metal" id="31"><Dimension Name="Thickness">1.3mm</Dimension></Feature><Feature Name="Step" Type="{kind}" id="32"/></Keywords>"#
        );
        let decoded = super::decode(sldprt_with_keyword_classes(
            keywords.as_bytes(),
            &[("moTemplateSheetMetal_c", "Rule", 31), (class, "Step", 32)],
        ));
        let step = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Step"))
            .unwrap_or_else(|| panic!("{class} is a design feature"));
        assert_eq!(
            source_kind(&step.definition.operation),
            Some(source),
            "{class}"
        );
    }
}

/// A `ResolvedFeatures` lane with two bends and a round corner relief of
/// `radius` metres at the corner where they meet (`sldprt.md` §2, sheet
/// metal).
fn corner_relief_lane(radius: f64) -> Vec<u8> {
    use crate::test_support::history::resolved_feature_classes_with_ids;
    let declare = |payload: &mut Vec<u8>, class: &str| {
        payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        payload.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(class.as_bytes());
    };
    let mut payload = resolved_feature_classes_with_ids(&[
        ("moOneBend_c", "BendA", 34),
        ("moOneBend_c", "BendB", 35),
        ("moCornerRelief_c", "Relief", 36),
    ]);
    payload.extend_from_slice(&[0; 40]);
    payload.extend_from_slice(&1_u16.to_le_bytes());
    declare(&mut payload, "moOneCornerRelief_c");
    payload.extend_from_slice(&[0; 12]);
    payload.extend_from_slice(&2_u16.to_le_bytes());
    declare(&mut payload, "moOneBendEnd_c");
    for bend in [34_u32, 35] {
        payload.extend_from_slice(&[0; 20]);
        payload.extend_from_slice(&0x802b_u16.to_le_bytes());
        payload.extend_from_slice(&2_u16.to_le_bytes());
        payload.extend_from_slice(&[0; 41]);
        payload.extend_from_slice(&[0xff; 16]);
        payload.extend_from_slice(&[0; 20]);
        for word in [20_000, bend, 0x6b2a_0000] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
    }
    payload.extend_from_slice(&[0; 20]);
    declare(&mut payload, "moCircularCornerReliefParameters_c");
    let fields = payload.len();
    payload.resize(fields + 62, 0);
    for (at, word) in [(20, 2_u32), (30, 8), (34, 1), (38, 1), (42, 2)] {
        payload[fields + at..fields + at + 4].copy_from_slice(&word.to_le_bytes());
    }
    payload[fields + 54..fields + 62].copy_from_slice(&radius.to_le_bytes());
    payload.extend_from_slice(&[0; 40]);
    payload
}

#[test]
fn a_corner_relief_is_typed_with_its_cut_and_the_two_bends_it_names() {
    use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerReliefCentre, SheetMetalKind};
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};

    use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
    use crate::test_support::parasolid::triangle_body;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="BendA" Type="EdgeBend" id="34"/><Feature Name="BendB" Type="EdgeBend" id="35"/><Feature Name="Relief" Type="Corner Relief" id="36"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &corner_relief_lane(0.0035),
    ));
    let decoded = super::decode(native_envelope_fixture(&source));
    let features = &decoded.ir().design.features;
    let named = |name: &str| {
        features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .expect("a feature of that name")
    };
    let FeatureOperation::SheetMetal(sheet) = &named("Relief").definition.operation else {
        panic!("sheet metal")
    };
    let SheetMetalKind::CornerRelief {
        corners,
        relief,
        centre,
    } = &sheet.kind
    else {
        panic!("a corner relief: {:?}", sheet.kind)
    };
    assert_eq!(*centre, CornerReliefCentre::WallEndLines);
    let CornerRelief::Round {
        diameter: Some(Dimension::Literal(diameter)),
    } = relief
    else {
        panic!("a round relief: {relief:?}")
    };
    assert!((diameter.get() - 7.0).abs() < 1.0e-12);
    let [corner] = corners.as_slice() else {
        panic!("one corner")
    };
    for (selection, bend) in corner.iter().zip(["BendA", "BendB"]) {
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named bend")
        };
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(named(bend).id.clone()))
            }
        );
    }
    let code = crate::loss::SldprtLossCode::DesignSheetCornerReliefUnread.kind();
    let messages = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let [message] = messages.as_slice() else {
        panic!("one note: {messages:?}")
    };
    assert!(message.contains("(values beside the size of its cut)"));
}
