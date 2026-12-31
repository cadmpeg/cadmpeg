// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::{with_decode_context, with_decode_policy};
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::report::loss::LossNote;
use std::fmt::Write as _;

fn entry(entry: &str) -> Place<'_> {
    Place {
        archive_member: None,
        entry,
    }
}

#[test]
fn cam_cyclic_object_parent_keeps_operation_with_assumed_setup() {
    let text = br#"<document><object id="cut" parent="folder" strategy="face"/><object id="folder" parent="cut" strategy="folder"/></document>"#;
    with_decode_context(|ctx| {
        let mut target = Manufacturing::default();
        let mut losses = Vec::new();
        parse(
            ctx,
            View::over_retained(text),
            entry("synthetic"),
            &mut target,
            &mut losses,
        )
        .unwrap();
        assert_eq!(target.operations.len(), 1);
        assert_eq!(target.setups.len(), 1);
        assert_eq!(target.operations[0].setup, target.setups[0].id);
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::CamSetupAssumed.kind()));
    });
}

const TOOL: &str = r#"<tool guid="g" id="1" type="flat end mill" unit="millimeters" version="1.5"><Parameters><Parameter name="tool_number" value="1" expression="1"/><Parameter name="tool_diameter" value="6" expression="6."/><Parameter name="tool_vendor" value="Example" expression="'Example'"/></Parameters></tool>"#;

const SETUP: &str = r#"<object id="job" displayName="Setup1" strategy="setup"><Parameters><Parameter name="job_stockMode" value="default" expression="'default'"/><Parameter name="job_stockOffsetMode" value="simple" expression="'simple'"/><Parameter name="job_stockOffsetSides" value="2" expression="2mm"/><Parameter name="job_stockOffsetTop" value="3" expression="3mm"/><Parameter name="job_stockOffsetBottom" value="4" expression="4mm"/><Parameter name="wcs_orientation_mode" value="modelOrientation" expression="'modelOrientation'"/><Parameter name="wcs_origin_mode" value="stockPoint" expression="'stockPoint'"/><Parameter name="wcs_origin_boxPoint" value="top center" expression="'top center'"/></Parameters><CadRef id="model-1"/></object>"#;

#[test]
fn cam_object_tree_yields_setups_operations_and_tools() {
    let text = format!(
        r#"<document><model><docObjects>{TOOL}{SETUP}<object id="grp" parent="job" strategy="folder"/><object id="op1" parent="grp" strategy="face" toolId="1" valid="true"><Parameters><Parameter name="tool_feedCutting" value="1000" expression="1000mmpm"/><Parameter name="stepover" value="4.5" expression="4.5mm"/></Parameters><CadContours2D><CadChain><CadRef id="edge-1"/></CadChain></CadContours2D></object><object id="op2" parent="job" strategy="custom" toolId="1" valid="false"/></docObjects></model></document>"#
    );
    let (target, losses) = parse_text(&text);
    assert_eq!(target.setups.len(), 1);
    assert_eq!(target.tools.len(), 1);
    assert_eq!(target.operations.len(), 2);
    let setup = &target.setups[0];
    assert_eq!(setup.name.as_deref(), Some("Setup1"));
    assert_eq!(setup.stock.kind.as_deref(), Some("default"));
    assert_eq!(setup.wcs.orientation[0].value, "modelOrientation");
    assert_eq!(setup.wcs.origin_mode.as_deref(), Some("stockPoint"));
    assert_eq!(setup.stock.offsets.len(), 4);
    assert_eq!(setup.stock.offsets[1].value, "2");
    assert_eq!(setup.stock.offsets[1].unit.as_deref(), Some("mm"));
    let face = &target.operations[0];
    assert_eq!(face.setup, setup.id);
    assert_eq!(face.family, ManufacturingStrategy::Face);
    assert_eq!(face.order, 0);
    assert_eq!(face.tool.as_ref(), Some(&target.tools[0].id));
    assert_eq!(face.computed_path_valid, Some(true));
    assert_eq!(face.parameters[0].unit.as_deref(), Some("mm/min"));
    assert_eq!(face.parameters[1].unit.as_deref(), Some("mm"));
    assert_eq!(
        face.geometry[0].native_xml,
        "<CadContours2D><CadChain><CadRef id=\"edge-1\"/></CadChain></CadContours2D>"
    );
    let custom = &target.operations[1];
    assert_eq!(custom.family, ManufacturingStrategy::Other);
    assert_eq!(custom.order, 1);
    assert_eq!(custom.computed_path_valid, Some(false));
    assert_eq!(target.tools[0].vendor.as_deref(), Some("Example"));
    assert_eq!(target.tools[0].number.as_deref(), Some("1"));
    assert_eq!(
        &text[usize::try_from(face.source.start).unwrap()
            ..usize::try_from(face.source.end).unwrap()],
        face.source.native_xml
    );
    assert!(has_loss(&losses, F3dLossCode::CamSelectionUnresolved));
}

#[test]
fn cam_xml_budget_and_depth_are_enforced() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 32;
    with_decode_policy(&policy, |ctx| {
        let text = b"<document><model><object strategy='setup'/></model></document>";
        let error = parse(
            ctx,
            View::over_retained(text),
            entry("synthetic"),
            &mut Manufacturing::default(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(matches!(error, CodecError::NotImplemented(_)));
    });
    policy.limits.max_decompressed_bytes_per_expand = 1024 * 1024;
    policy.limits.max_recursion_depth = 2;
    with_decode_policy(&policy, |ctx| {
        let error = parse(
            ctx,
            View::over_retained(b"<document><model><object/></model></document>"),
            entry("synthetic"),
            &mut Manufacturing::default(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(matches!(error, CodecError::ResourceLimit(_)));
    });
}

#[test]
fn cam_tool_number_reference_has_a_named_assumption() {
    let (target, losses) = parse_text(
        r#"<document><tool id="x"><Parameters><Parameter name="tool_number" value="3"/></Parameters></tool><object id="job" strategy="setup"/><object parent="job" strategy="face" toolId=""><Parameters><Parameter name="tool_number" value="3"/></Parameters></object></document>"#,
    );
    assert_eq!(
        target.operations[0].tool.as_ref(),
        Some(&target.tools[0].id)
    );
    assert!(has_loss(
        &losses,
        F3dLossCode::CamToolNumberReferenceAssumed
    ));
}

#[test]
fn cam_a_repeated_tool_id_selects_the_nearest_definition_before_the_operation() {
    let (target, losses) = parse_text(
        r#"<document><object id="a" strategy="setup"/><tool id="1" number="6"/><object parent="a" strategy="face" toolId="1"/><object id="b" strategy="setup"/><tool id="1" number="10"/><object parent="b" strategy="face" toolId="1"/></document>"#,
    );
    let selected = target.operations.iter().map(|operation| {
        let tool = target
            .tools
            .iter()
            .find(|tool| Some(&tool.id) == operation.tool.as_ref());
        tool.unwrap().number.as_deref()
    });
    assert_eq!(selected.collect::<Vec<_>>(), [Some("6"), Some("10")]);
    assert!(has_loss(&losses, F3dLossCode::CamToolReferenceLastAssumed));
}

fn parse_text(text: &str) -> (Manufacturing, Vec<LossNote>) {
    let mut target = Manufacturing::default();
    let mut losses = Vec::new();
    with_decode_context(|ctx| {
        parse(
            ctx,
            View::over_retained(text.as_bytes()),
            entry("synthetic"),
            &mut target,
            &mut losses,
        )
        .unwrap();
    });
    (target, losses)
}

fn has_loss(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn cam_notes_name_the_document_and_the_element() {
    let text = r#"<document><object id="job" strategy="setup"><Parameters><Parameter value="v"/></Parameters></object><tool id="t"/><tool id="t"/><object parent="job" strategy="custom" toolId="absent" valid="bad"/><object parent="none" strategy="face"><Parameters><Parameter name="tool_number" value="9"/></Parameters></object></document>"#;
    let (_, losses) = parse_text(text);
    let at = |element: &str, from: usize| from + text[from..].find(element).unwrap();
    let setup = at("<object", 0);
    let second_tool = at("<tool", at("<tool", 0) + 1);
    let operation = at("<object", second_tool);
    let orphan = at("<object", operation + 1);
    for (code, element, start, part) in [
        (F3dLossCode::CamSetupUnreadable, "object", setup, "unnamed"),
        (
            F3dLossCode::CamToolReferenceLastAssumed,
            "tool",
            second_tool,
            "last tool",
        ),
        (
            F3dLossCode::CamRecordFormUnread,
            "object",
            operation,
            "\"custom\"",
        ),
        (
            F3dLossCode::CamOperationUnreadable,
            "object",
            operation,
            "validity flag",
        ),
        (
            F3dLossCode::CamToolUnreadable,
            "object",
            operation,
            "tool id",
        ),
        (F3dLossCode::CamSetupAssumed, "object", orphan, "setup"),
        (
            F3dLossCode::CamToolUnreadable,
            "object",
            orphan,
            "tool number \"9\"",
        ),
    ] {
        let place = format!("CAM document \"synthetic\", <{element}> at offset {start}: ");
        assert!(
            losses.iter().any(|loss| loss.code == code.kind()
                && loss.message.starts_with(&place)
                && loss.message.contains(part)),
            "{place}{part}: {losses:?}"
        );
    }
}

#[test]
fn cam_each_operation_without_a_setup_names_the_assumed_setup() {
    let text = r#"<document><object id="a" parent="none" strategy="face"/><object id="b" parent="none" strategy="face"/></document>"#;
    let (target, losses) = parse_text(text);
    assert_eq!(target.setups.len(), 1);
    assert_eq!(target.operations.len(), 2);
    let assumed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::CamSetupAssumed.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let second = text.rfind("<object").unwrap();
    let starts = [text.find("<object").unwrap(), second]
        .map(|start| format!("CAM document \"synthetic\", <object> at offset {start}: "));
    assert_eq!(assumed.len(), starts.len(), "{assumed:?}");
    for (message, start) in assumed.iter().zip(&starts) {
        assert!(message.starts_with(start), "{message}");
    }
    assert!(target
        .operations
        .iter()
        .all(|operation| operation.setup == target.setups[0].id));
}

#[test]
fn cam_oversized_document_is_a_loss_and_decoding_continues() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 32;
    with_decode_policy(&policy, |ctx| {
        let mut target = Manufacturing::default();
        let mut losses = Vec::new();
        read_entry(
            ctx,
            View::over_retained(
                b"<document><object id='job' strategy='setup'/><object parent='job' strategy='face'/></document>",
            ),
            entry("Toolpath/Iron.Document/a.irondoc"),
            &mut target,
            &mut losses,
        )
        .unwrap();
        assert!(target.setups.is_empty());
        assert!(has_loss(&losses, F3dLossCode::CamDocumentUnreadable));
    });
}

#[test]
fn cam_xml_element_budget_is_enforced() {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 2;
    with_decode_policy(&policy, |ctx| {
        let error = parse(
            ctx,
            View::over_retained(b"<document><model><object strategy='setup'/></model></document>"),
            entry("synthetic"),
            &mut Manufacturing::default(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(matches!(error, CodecError::ResourceLimit(_)));
    });
}

#[test]
fn cam_long_parent_chain_with_many_operations_completes_under_a_small_budget() {
    let groups = 4000;
    let mut text = String::from(r#"<document><object id="job" strategy="setup"/>"#);
    for group in 0..groups {
        let parent = if group == 0 {
            "job".to_owned()
        } else {
            format!("g{}", group - 1)
        };
        write!(
            text,
            r#"<object id="g{group}" parent="{parent}" strategy="folder"/>"#
        )
        .unwrap();
    }
    let operations = 4000;
    for _ in 0..operations {
        write!(
            text,
            r#"<object parent="g{}" strategy="face"><toolpath valid="true"/></object>"#,
            groups - 1
        )
        .unwrap();
    }
    text.push_str("</document>");
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 4 * u64::try_from(groups + operations).unwrap() + 16;
    let started = std::time::Instant::now();
    with_decode_policy(&policy, |ctx| {
        let mut target = Manufacturing::default();
        parse(
            ctx,
            View::over_retained(text.as_bytes()),
            entry("synthetic"),
            &mut target,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(target.setups.len(), 1);
        assert_eq!(target.operations.len(), operations);
        assert!(target
            .operations
            .iter()
            .all(|operation| operation.setup == target.setups[0].id));
    });
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn conflicting_duplicate_tool_parameter_reports_loss() {
    let (_target, losses) = parse_text(
        r#"<document><tool id="1" type="flat end mill" unit="millimeters"><Parameters><Parameter name="tool_diameter" value="6" expression="6mm"/><Parameter name="tool_diameter" value="8" expression="8mm"/></Parameters></tool></document>"#,
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::CamParameterConflict.kind()),
        "expected CamParameterConflict loss for duplicate tool_diameter, got {losses:?}"
    );
    let (_target, identical_losses) = parse_text(
        r#"<document><tool id="1" type="flat end mill" unit="millimeters"><Parameters><Parameter name="tool_diameter" value="6" expression="6mm"/><Parameter name="tool_diameter" value="6" expression="6mm"/></Parameters></tool></document>"#,
    );
    assert!(
        !identical_losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::CamParameterConflict.kind()),
        "identical duplicate tool_diameter must not emit CamParameterConflict, got {identical_losses:?}"
    );
    let (_target, setup_losses) = parse_text(
        r#"<document><model><docObjects><object id="s1" strategy="setup"><Parameters><Parameter name="job_name" value="a" expression="a"/><Parameter name="job_name" value="b" expression="b"/></Parameters></object><object id="o1" parent="s1" strategy="face"><Parameters><Parameter name="stepover" value="1" expression="1mm"/><Parameter name="stepover" value="2" expression="2mm"/></Parameters></object></docObjects></model></document>"#,
    );
    assert!(
        setup_losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::CamParameterConflict.kind())
            .count()
            >= 2,
        "expected CamParameterConflict for setup and operation conflicts, got {setup_losses:?}"
    );
}

#[test]
fn a_repeated_object_id_is_reported() {
    let repeated = |second: &str| {
        let (_, losses) = parse_text(&format!(
            r#"<document><object id="job" strategy="setup"/><object id="folder" parent="job"/><object id="{second}"/></document>"#
        ));
        has_loss(&losses, F3dLossCode::CamObjectIdRepeated)
    };
    assert!(repeated("folder"));
    assert!(!repeated("other"));
}
