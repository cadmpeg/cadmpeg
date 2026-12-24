use super::standalone_joint_model;
use crate::decode::joint_descent::{rebind_joints, JointRebind, JointRows};
use crate::design::assembly::operand_keys::KeyedChildren;
use crate::f3z::merge::OccurrenceScope;
use crate::records::feature::scope_joint::Operand;
use cadmpeg_ir::schema::rewrite::typed::TextReplacements;

#[test]
fn partial_connector_operands_survive_standalone_and_archive_rebinding() {
    for mode in [JointRebind::CompleteScopes, JointRebind::All] {
        let (model, mut joints, _) = standalone_joint_model(Vec::new());
        for (ordinal, connector) in joints[0].connectors.iter_mut().enumerate() {
            connector.operand = Operand::external(
                None,
                "f3d:scope#standalone".to_owned(),
                vec![format!("construction-record#{}", ordinal + 10)],
            );
        }
        let decoded = joints.clone();
        let children = KeyedChildren::new();
        let mut losses = Vec::new();
        rebind_joints(
            &mut JointRows {
                occurrences: &model.occurrences,
                joints: &mut joints,
            },
            &children,
            &children,
            &std::collections::BTreeSet::new(),
            mode,
            &mut losses,
        );
        assert_eq!(joints, decoded);
        assert!(losses.is_empty());
    }
}

#[test]
fn native_connectors_of_a_complete_scope_keep_their_joint() {
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    for mode in [JointRebind::CompleteScopes, JointRebind::All] {
        let (model, mut joints, _) = standalone_joint_model(Vec::new());
        for (connector, record) in joints[0].connectors.iter_mut().zip([10, 20]) {
            connector.operand =
                Operand::native_connector("f3d:scope#standalone".to_owned(), record);
        }
        let decoded = joints.clone();
        let children = KeyedChildren::new();
        let mut losses = Vec::new();
        rebind_joints(
            &mut JointRows {
                occurrences: &model.occurrences,
                joints: &mut joints,
            },
            &children,
            &children,
            &complete,
            mode,
            &mut losses,
        );
        assert_eq!(joints, decoded);
        assert!(losses.is_empty());
    }
}

#[test]
fn partial_connector_objects_follow_their_archive_source_scope() {
    use cadmpeg_ir::document::EntityRewrite;
    let (_, mut joints, _) = standalone_joint_model(Vec::new());
    joints[0].scope = "f3d:Design/BulkStream.dat:design-parameter-scope#30".to_owned();
    for connector in &mut joints[0].connectors {
        connector.operand = Operand::external(
            None,
            "f3d:Design/BulkStream.dat:design-parameter-scope#30".to_owned(),
            vec!["construction-record#10".to_owned()],
        );
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for occurrence in ["first", "second"] {
        let expected = format!("f3d:{occurrence}@Design/BulkStream.dat:design-parameter-scope#30");
        let targets = std::collections::BTreeMap::from([(
            "f3d:Design/BulkStream.dat:design-parameter-scope#30".to_owned(),
            expected.clone(),
        )]);
        let native_text = TextReplacements::build(targets.iter()).unwrap();
        let mut scope = OccurrenceScope {
            native_text: &native_text,
            ctx: &ctx,
            occurrence,
        };
        let joint = scope.rewrite(joints[0].clone()).unwrap();
        assert_eq!(joint.scope, expected);
        for connector in &joint.connectors {
            assert_eq!(connector.operand.object, expected);
            assert_eq!(connector.operand.subelements, ["construction-record#10"]);
        }
    }
}
