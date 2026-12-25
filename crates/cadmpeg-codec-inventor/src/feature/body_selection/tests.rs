// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::maps::{BodyDecision, BodyOperand};
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::{CombineOp, Operation, SplitTool, TrimSide};
use crate::feature::result::FeatureResult;
use crate::test_support::design_node;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::CadIr;

pub(crate) fn body(value: &str) -> BodyId {
    BodyId::mint(format!("test:model:body#{value}")).expect("synthetic body id")
}

fn joins() -> HashMap<String, BodyId> {
    [
        ("target".into(), body("body:target")),
        ("tool".into(), body("body:tool")),
        ("other".into(), body("body:other")),
    ]
    .into()
}

fn read_combine(tools: BodyOperand) -> Operation {
    Operation::Combine {
        target: BodyOperand::one("target".into()),
        tools,
        op: CombineOp::Cut,
        keep_tools: false,
    }
}

#[test]
fn partial_tools_and_aliased_tools_keep_the_whole_tool_selection_native() {
    for missing in [Some("other"), Some("tool"), None] {
        let mut bodies = joins();
        if let Some(name) = missing {
            bodies.remove(name);
        } else {
            bodies.insert("other".into(), body("body:tool"));
        }
        let mut actual = read_combine(BodyOperand::set(vec!["tool".into(), "other".into()]));
        actual.resolve(&bodies, &HashSet::new(), Some("tools"), false);
        let Operation::Combine { tools, .. } = actual else {
            panic!("combine")
        };
        assert!(
            matches!(tools.decision, BodyDecision::Set { names } if names == ["tool", "other"])
        );
    }
}

fn result_read(feature: FeatureId, wrappers: &[&str], native: &str) -> FeatureResult {
    FeatureResult {
        output_of: feature,
        bodies: wrappers
            .iter()
            .map(|value| NonBlankString::new(*value).expect("wrapper"))
            .collect(),
        edges: Vec::new(),
        native_ref: native.to_owned(),
    }
}

#[test]
fn unresolved_result_wrappers_emit_the_pinned_loss() {
    let feature = FeatureId::mint("test:model:feature#feature").expect("feature");
    let result = result_read(feature, &["target"], "selection");
    let operations = std::collections::BTreeMap::new();
    let losses = native_losses(std::slice::from_ref(&result), &operations, &HashMap::new());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureBodySelectionNative.kind()
    );
    assert!(native_losses(std::slice::from_ref(&result), &operations, &joins()).is_empty());
    assert_eq!(
        native_losses(&[result.clone(), result], &operations, &joins()).len(),
        1
    );
}

pub(crate) fn metadata() -> crate::native::SegmentMetaRecord {
    crate::native::SegmentMetaRecord {
        id: "metadata".into(),
        token: "seg".into(),
        version: 8,
        kind: "pm_brep".into(),
        display_name: "model".into(),
        segment_id: "segment".into(),
        header_values: [0; 8],
        state_words: [0; 3],
        created: String::new(),
        modified: String::new(),
        body_form: 1,
        expanded_body_len: 0,
        expanded_body_sha256: String::new(),
        table_prefix: [0; 7],
        block_count: 0,
        type_count: 0,
        terminal_id: String::new(),
    }
}

pub(crate) fn root() -> crate::design::scope::PmDcModelRoot {
    use crate::design::scope::PmDcModelRootPayload;
    crate::record_identity::Located::new(
        PmDcModelRootPayload {
            save_version_major: 19,
            header_value: 0,
            header_id: 1,
            next: crate::pmdc::PmDcReference::from_packed(0),
            flags: 0,
            flags_extension: None,
            identifier: String::new(),
            name: String::new(),
            members: crate::pmdc::PmDcReferenceList::new(2, None, vec![]).expect("empty list"),
            values: vec![0; 15],
            identifiers: Vec::new(),
            parameter_table: crate::pmdc::PmDcReference::from_packed(0),
            brep_segment: "model".into(),
            scale: cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite"),
            terminal_value: 0,
            trailing_value: None,
        },
        crate::record_identity::RecordTypeId::from_bytes([0; 16]),
        cadmpeg_ir::identity_key!("dc"),
        0,
    )
}

fn wrapper() -> PmDcFeatureProperty {
    let mut property = crate::feature::tests::test_property(
        1,
        super::super::PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::pmdc::PmDcReference::from_packed(1),
        },
    );
    property.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(super::super::SURFACE_BODY_TYPE);
    property
}

#[test]
fn body_scope_requires_one_document_root_and_one_named_carrier_segment() {
    let mut wrapper = wrapper();
    wrapper.identity.segment_token = cadmpeg_ir::identity_key!("dc");
    let meta = metadata();
    let root = root();
    assert!(Scope {
        metadata: std::slice::from_ref(&meta),
        roots: std::slice::from_ref(&root)
    }
    .admits(&wrapper, "seg"));
    for (metadata, roots) in [
        (vec![], vec![root.clone()]),
        (vec![meta.clone()], vec![]),
        (vec![meta.clone(), meta.clone()], vec![root.clone()]),
        (vec![meta.clone()], vec![root.clone(), root.clone()]),
    ] {
        assert!(!Scope {
            metadata: &metadata,
            roots: &roots
        }
        .admits(&wrapper, "seg"));
    }
    assert!(!Scope {
        metadata: std::slice::from_ref(&meta),
        roots: std::slice::from_ref(&root)
    }
    .admits(&wrapper, "other"));

    // A root that names a repeated segment name selects no segment, so it is
    // no second document root.
    let repeated = |token: &str, segment_id: &str| {
        let mut other = meta.clone();
        other.token = token.into();
        other.segment_id = segment_id.into();
        other.display_name = "repeated".into();
        other
    };
    let mut unresolved = root.clone();
    unresolved.edit(|record| record.brep_segment = "repeated".into());
    assert!(Scope {
        metadata: &[meta.clone(), repeated("a", "a"), repeated("b", "b")],
        roots: &[root, unresolved]
    }
    .admits(&wrapper, "seg"));
}

pub(crate) fn carrier() -> ActiveCarrierRecord {
    ActiveCarrierRecord::Selected {
        id: "carrier".into(),
        segment_token: "seg".into(),
        record_ordinal: 0,
        segment_version_major: 19,
        family: cadmpeg_asm::kernel_header::KernelFamily::Asm,
        header_state: 0,
        header_kind: 0,
        header_value: 0,
        schema: 0,
        carrier_len: std::num::NonZeroU64::new(1).expect("nonzero"),
        carrier_offset: 0,
        carrier_sha256: String::new(),
        selected_key: 0x8000_0001,
        enabled: Some(true),
        delta_state: 0,
        history_reference: 0,
    }
}

#[test]
fn shared_body_join_requires_one_wrapper_link_key_and_document_body() {
    use crate::feature::{PmDcKernelEntityLinkPayload, KERNEL_ENTITY_LINK_TYPE};
    use crate::record_identity::{Located, RecordTypeId};
    let mut wrapper = wrapper();
    wrapper.identity.segment_token = cadmpeg_ir::identity_key!("dc");
    let link = Located::new(
        PmDcKernelEntityLinkPayload {
            save_version_major: 19,
            header_value: 0,
            header_id: 77,
            selection_source: wrapper.header.source_index,
            state: 0,
            body: crate::pmdc::PmDcReference::from_packed(0x8000_0001),
            entity_id: 7,
            entity_type: 42,
        },
        RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
        cadmpeg_ir::identity_key!("seg"),
        1,
    );
    let key = BodyNativeKey {
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            cadmpeg_asm::asm_format!("inventor"),
        ),
        record_index: 1,
        body: body("body:target"),
        body_ordinal: 0,
        source_brep: Some("Bseg:record:0".into()),
        asm_body_key: Some(7),
    };
    let join = WrapperLink {
        id: "test:model:body-wrapper-link#one".into(),
        wrapper: wrapper.id(),
        link: link.id(),
        reference: crate::pmdc::PmDcReference::from_packed(1),
    };
    let mut geometry = Topology::default();
    geometry.bodies.push(cadmpeg_ir::topology::Body {
        id: key.body.clone(),
        kind: cadmpeg_ir::topology::BodyKind::default(),
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let metadata = [metadata()];
    let roots = [root()];
    let scope = Scope {
        metadata: &metadata,
        roots: &roots,
    };
    let map = |wrappers: &[PmDcFeatureProperty],
               links: &[PmDcKernelEntityLink],
               joins: &[WrapperLink],
               keys: &[BodyNativeKey],
               geometry: &Topology| {
        body_map(wrappers, links, joins, &carrier(), keys, geometry, &scope)
    };
    assert_eq!(
        map(
            std::slice::from_ref(&wrapper),
            std::slice::from_ref(&link),
            std::slice::from_ref(&join),
            std::slice::from_ref(&key),
            &geometry
        )
        .get(&wrapper.id()),
        Some(&key.body)
    );
    let mut wrong_reference = join.clone();
    wrong_reference.reference = crate::pmdc::PmDcReference::from_packed(2);
    assert!(map(
        std::slice::from_ref(&wrapper),
        std::slice::from_ref(&link),
        &[wrong_reference],
        std::slice::from_ref(&key),
        &geometry
    )
    .is_empty());
    let mut wrong_type = wrapper.clone();
    wrong_type.identity.type_id = RecordTypeId::from_bytes([0; 16]);
    assert!(map(
        &[wrong_type],
        std::slice::from_ref(&link),
        std::slice::from_ref(&join),
        std::slice::from_ref(&key),
        &geometry
    )
    .is_empty());
    let mut wrong_payloads = vec![(*link).clone(); 5];
    wrong_payloads[0].header_value = 1;
    wrong_payloads[1].state = 1;
    wrong_payloads[2].selection_source = wrapper.header.source_index + 1;
    wrong_payloads[3].body = crate::pmdc::PmDcReference::from_packed(1);
    wrong_payloads[4].body = crate::pmdc::PmDcReference::from_packed(0x8000_0002);
    let mut wrong_links: Vec<_> = wrong_payloads
        .into_iter()
        .map(|payload| {
            Located::new(
                payload,
                RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
                link.identity.segment_token.clone(),
                link.identity.record_ordinal,
            )
        })
        .collect();
    let mut wrong_type = link.clone();
    wrong_type.identity.type_id = RecordTypeId::from_bytes([0; 16]);
    wrong_links.push(wrong_type);
    let mut wrong_segment = link.clone();
    wrong_segment.identity.segment_token = cadmpeg_ir::identity_key!("other");
    wrong_links.push(wrong_segment);
    for wrong in wrong_links {
        let mut relation = join.clone();
        relation.link = wrong.id();
        assert!(map(
            std::slice::from_ref(&wrapper),
            &[wrong],
            &[relation],
            std::slice::from_ref(&key),
            &geometry
        )
        .is_empty());
    }
    for reference in [0, 0x8000_0001] {
        let mut payload = (*wrapper).clone();
        payload.kind = super::super::PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::pmdc::PmDcReference::from_packed(reference),
        };
        let wrong = Located::new(
            payload,
            RecordTypeId::from_bytes(super::super::SURFACE_BODY_TYPE),
            wrapper.identity.segment_token.clone(),
            wrapper.identity.record_ordinal,
        );
        let mut relation = join.clone();
        relation.reference = crate::pmdc::PmDcReference::from_packed(reference);
        assert!(map(
            &[wrong],
            std::slice::from_ref(&link),
            &[relation],
            std::slice::from_ref(&key),
            &geometry
        )
        .is_empty());
    }
    for (wrappers, links, joins, keys, geometry) in [
        (
            vec![],
            vec![link.clone()],
            vec![join.clone()],
            vec![key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone(), wrapper.clone()],
            vec![link.clone()],
            vec![join.clone()],
            vec![key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![],
            vec![join.clone()],
            vec![key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![link.clone(), link.clone()],
            vec![join.clone()],
            vec![key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![link.clone()],
            vec![join.clone(), join.clone()],
            vec![key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![link.clone()],
            vec![join.clone()],
            vec![],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![link.clone()],
            vec![join.clone()],
            vec![key.clone(), key.clone()],
            geometry.clone(),
        ),
        (
            vec![wrapper.clone()],
            vec![link.clone()],
            vec![join.clone()],
            vec![key.clone()],
            Topology::default(),
        ),
    ] {
        assert!(map(&wrappers, &links, &joins, &keys, &geometry).is_empty());
    }
}

#[test]
fn trim_body_selections_resolve_distinct_bodies_and_report_native_operands() {
    for missing in [false, true] {
        let mut bodies = joins();
        if missing {
            bodies.remove("tool");
        }
        let mut operation = Operation::Trim {
            targets: BodyOperand::one("target".into()),
            tools: BodyOperand::one("tool".into()),
            keep: TrimSide::Unread,
        };
        operation.resolve(&bodies, &HashSet::new(), None, false);
        let Operation::Trim {
            targets,
            tools,
            keep,
        } = &operation
        else {
            panic!("trim")
        };
        assert!(matches!(keep, TrimSide::Unread));
        assert!(matches!(targets.decision, BodyDecision::Named { .. }));
        assert_eq!(
            matches!(tools.decision, BodyDecision::Unread { .. }),
            missing
        );
        let losses = native_losses(
            &[],
            &std::collections::BTreeMap::from([("trim".into(), operation)]),
            &bodies,
        );
        assert_eq!(losses.len(), usize::from(missing));
    }
    let mut aliases = joins();
    aliases.insert("tool".into(), body("body:target"));
    let mut operation = Operation::Trim {
        targets: BodyOperand::one("target".into()),
        tools: BodyOperand::one("tool".into()),
        keep: TrimSide::Unread,
    };
    operation.resolve(&aliases, &HashSet::new(), None, false);
    let Operation::Trim { targets, tools, .. } = operation else {
        panic!("trim")
    };
    assert!(targets.shares_body(&tools));
}

fn wrapper_at(ordinal: u32) -> PmDcFeatureProperty {
    let mut property = crate::feature::tests::test_property(
        ordinal,
        super::super::PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::pmdc::PmDcReference::from_packed(1),
        },
    );
    property.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(super::super::SURFACE_BODY_TYPE);
    property
}

fn model_with_bodies(names: &[(&str, Option<&str>)]) -> CadIr {
    let mut ir = CadIr::empty();
    for (id, name) in names {
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: body(id),
            kind: cadmpeg_ir::topology::BodyKind::default(),
            transform: None,
            name: name.map(str::to_owned),
            color: None,
            visible: None,
            unstated: None,
        });
    }
    ir
}

fn names(ir: &CadIr) -> Vec<Option<&str>> {
    ir.geometry
        .bodies
        .iter()
        .map(|body| body.name.as_deref())
        .collect()
}

/// A label owned by the wrapper record `owner`; its stored name is
/// `Feature {index}`.
fn name_label(owner: u32, index: u32) -> crate::feature::PmDcFeatureLabel {
    crate::feature::tests::test_label(owner, index, crate::feature::FILLET_CLASS_ID, &[])
}

fn named(
    ir: &mut CadIr,
    wrappers: Vec<PmDcFeatureProperty>,
    labels: Vec<crate::feature::PmDcFeatureLabel>,
    joined: &[(&PmDcFeatureProperty, &str)],
) {
    let joins = joined
        .iter()
        .map(|(wrapper, id)| (wrapper.id(), body(id)))
        .collect::<HashMap<_, _>>();
    let inventory = FeatureInventory {
        properties: wrappers,
        labels,
        ..FeatureInventory::default()
    };
    project(
        &mut ir.geometry,
        &[],
        &[],
        &joins,
        &inventory,
        &mut std::collections::BTreeMap::new(),
    );
}

/// The bodies of a decoded history state take their names by the rule of
/// the current bodies: a state body under the identity of a joined current
/// body takes its name, and a body that no wrapper joins keeps none.
#[test]
fn every_decoded_history_state_names_its_joined_bodies() {
    let wrapper = wrapper_at(7);
    let state = |bodies: &[(&str, Option<&str>)]| crate::feature::history_bodies::StateRecords {
        geometry: model_with_bodies(bodies).geometry,
        ..Default::default()
    };
    let mut states = std::collections::BTreeMap::from([
        (2, state(&[("body:a", None)])),
        (5, state(&[("body:b", None), ("body:a", None)])),
    ]);
    let joins = HashMap::from([(wrapper.id(), body("body:a"))]);
    let inventory = FeatureInventory {
        properties: vec![wrapper],
        labels: vec![name_label(7, 3)],
        ..FeatureInventory::default()
    };
    super::name_states(&mut states, &joins, &inventory);
    let names = states
        .values()
        .map(|state| {
            state
                .geometry
                .bodies
                .iter()
                .map(|body| body.name.as_deref())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [vec![Some("Feature 3")], vec![None, Some("Feature 3")]]
    );
}

#[test]
fn ambiguous_label_or_wrapper_joins_leave_the_body_unnamed() {
    let (first, second) = (wrapper_at(7), wrapper_at(9));
    // Two labels own one wrapper.
    let mut ir = model_with_bodies(&[("body:a", None)]);
    named(
        &mut ir,
        vec![first.clone()],
        vec![name_label(7, 3), name_label(7, 4)],
        &[(&first, "body:a")],
    );
    assert_eq!(names(&ir), [None]);
    // Two wrappers join one body.
    let mut ir = model_with_bodies(&[("body:a", None)]);
    named(
        &mut ir,
        vec![first.clone(), second.clone()],
        vec![name_label(7, 3), name_label(9, 4)],
        &[(&first, "body:a"), (&second, "body:a")],
    );
    assert_eq!(names(&ir), [None]);
}

#[test]
fn a_composite_member_link_join_does_not_count_as_a_second_wrapper() {
    let wrapper = wrapper_at(7);
    let mut ir = model_with_bodies(&[("body:a", None)]);
    let joins = HashMap::from([
        (wrapper.id(), body("body:a")),
        (
            "inventor:design:composite-member-link#1".to_owned(),
            body("body:a"),
        ),
    ]);
    let inventory = FeatureInventory {
        properties: vec![wrapper],
        labels: vec![name_label(7, 3)],
        ..FeatureInventory::default()
    };
    project(
        &mut ir.geometry,
        &[],
        &[],
        &joins,
        &inventory,
        &mut std::collections::BTreeMap::new(),
    );
    assert_eq!(names(&ir), [Some("Feature 3")]);
}

fn plain_feature(name: &str, ordinal: u64, suppressed: Option<bool>) -> Node {
    Node {
        id: FeatureId::mint(format!("test:model:feature#{name}")).expect("feature"),
        record: format!("test:model:feature#{name}"),
        name: None,
        suppressed,
        placed: suppressed.is_some(),
        ..design_node(name, ordinal)
    }
}

fn result_of(feature: &Node, wrappers: &[&str]) -> FeatureResult {
    result_read(feature.id.clone(), wrappers, "result")
}

#[test]
fn produced_wrappers_come_from_earlier_unsuppressed_features_only() {
    let earlier = plain_feature("earlier", 3, Some(false));
    let suppressed = plain_feature("suppressed", 4, Some(true));
    let later = plain_feature("later", 9, Some(false));
    let consumer = plain_feature("consumer", 6, Some(false));
    let features = [earlier, suppressed, later, consumer];
    let made = [
        result_of(&features[0], &["made"]),
        result_of(&features[1], &["skipped"]),
        result_of(&features[2], &["future"]),
    ];
    let produced = before(&features, &made, 3, &empty_producer_records());
    assert_eq!(produced, HashSet::from(["made".to_owned()]));
}

fn split_record(wrapper: &str) -> crate::feature::operation::Operation {
    crate::feature::operation::Operation::SplitBody {
        targets: crate::feature::maps::BodyOperand::one(wrapper.to_owned()),
        tool: crate::feature::operation::SplitTool::Plane {
            plane: FeatureId::mint("test:model:feature#plane").expect("plane"),
        },
        extend: None,
    }
}

fn target_decision(operation: &Operation) -> &BodyDecision {
    match operation {
        Operation::SplitBody { targets, .. }
        | Operation::Trim { targets, .. }
        | Operation::TrimAtPlane { targets, .. } => &targets.decision,
        _ => panic!("body split or trim"),
    }
}

fn before(
    features: &[Node],
    made: &[FeatureResult],
    consumer: usize,
    records: &ProducerRecords<'_>,
) -> HashSet<String> {
    let nodes = Nodes {
        nodes: features,
        operations: &crate::feature::operation::NO_OPERATIONS,
    };
    produced_before(nodes, made, &nodes.nodes[consumer], records)
}

fn empty_producer_records() -> ProducerRecords<'static> {
    ProducerRecords::new(&[], &[], &[])
}

fn native_derived_producer() -> (Node, FeatureInventory, String) {
    use crate::feature::tests::{test_feature, test_label, test_property};
    use crate::feature::PmDcFeaturePropertyKind;
    let mut source = test_feature(10, 3, &[(0, 20), (1, 21), (2, 22)]);
    let mut input = test_property(
        20,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::pmdc::PmDcReference::from_packed(0x8000_001f),
        },
    );
    let mut output = test_property(
        21,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::pmdc::PmDcReference::from_packed(1),
        },
    );
    for wrapper in [&mut input, &mut output] {
        wrapper.identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(crate::feature::SURFACE_BODY_TYPE);
    }
    source.edit(|payload| payload.save_version_major = 19);
    input.edit(|payload| payload.save_version_major = 19);
    output.edit(|payload| payload.save_version_major = 19);
    let wrapper = output.id();
    let mut producer = plain_feature("derived", 1, Some(false));
    producer.record = source.id();
    producer.kind = NodeKind::Feature("derived".into());
    let inventory = FeatureInventory {
        features: vec![source],
        labels: vec![test_label(10, 1, crate::feature::derived::CLASS_ID, &[])],
        properties: vec![input, output],
        ..FeatureInventory::default()
    };
    (producer, inventory, wrapper)
}

fn split_body_forms() -> Vec<Operation> {
    vec![
        split_record("target"),
        Operation::SplitBody {
            targets: BodyOperand::one("target".into()),
            tool: SplitTool::Surface {
                native: "tool".into(),
            },
            extend: None,
        },
        Operation::Trim {
            targets: BodyOperand::one("target".into()),
            tools: BodyOperand::one("tool".into()),
            keep: TrimSide::Unread,
        },
    ]
}

#[test]
fn local_split_body_target_preserves_unjoined_loss_count() {
    let earlier = HashSet::from(["target".to_owned()]);
    for mut operation in split_body_forms() {
        let before = native_losses(
            &[],
            &std::collections::BTreeMap::from([("split".into(), operation.clone())]),
            &HashMap::new(),
        );
        operation.resolve(&HashMap::new(), &earlier, None, true);
        let after = native_losses(
            &[],
            &std::collections::BTreeMap::from([("split".into(), operation)]),
            &HashMap::new(),
        );
        assert_eq!(before.len(), 1);
        assert_eq!(after.len(), 1);
        assert_eq!(before[0].code, after[0].code);
        assert_eq!(before[0].message, after[0].message);
    }
}

#[test]
fn split_body_projection_applies_the_producer_and_qualification_rules() {
    use crate::test_support::split::{plane_trim_fixture, set_slot};
    for qualified in [true, false] {
        let (mut source, properties) = plane_trim_fixture(false);
        if !qualified {
            let index = source.properties.references()[7].index();
            set_slot(
                &mut source,
                7,
                crate::pmdc::PmDcReference::new(index, false).expect("reference"),
            );
        }
        let wrapper = properties[7].id();
        let producer = plain_feature("producer", 1, Some(false));
        let result = result_of(&producer, &[&wrapper]);
        let mut consumer = plain_feature("consumer", 2, Some(false));
        consumer.record = source.id();
        let nodes = [producer, consumer];
        let inventory = FeatureInventory {
            features: vec![source],
            properties,
            ..FeatureInventory::default()
        };
        let mut operations =
            std::collections::BTreeMap::from([(nodes[1].record.clone(), split_record(&wrapper))]);
        project(
            &mut Topology::default(),
            &nodes,
            &[result],
            &HashMap::new(),
            &inventory,
            &mut operations,
        );
        let selected = target_decision(&operations[&nodes[1].record]);
        if qualified {
            assert!(
                matches!(selected, BodyDecision::Local { native, names } if native == &wrapper && names == std::slice::from_ref(&wrapper))
            );
        } else {
            assert!(matches!(selected, BodyDecision::Unread { native } if native == &wrapper));
        }
    }
}

fn check_native_base_split(
    ordinal: u64,
    suppressed: Option<bool>,
    joined: bool,
    select_source: bool,
) {
    use crate::feature::{
        tests::{reference_list, test_label},
        PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
    };
    use crate::test_support::split::{plane_trim_fixture, set_kind, set_slot};
    let (mut producer, mut inventory, result) = native_derived_producer();
    producer.ordinal = ordinal;
    producer.suppressed = suppressed;
    producer.placed = suppressed.is_some();
    producer.kind = NodeKind::Feature("Base".into());
    set_slot(
        &mut inventory.features[0],
        2,
        crate::pmdc::PmDcReference::from_packed(0),
    );
    inventory.labels = vec![test_label(10, 1, crate::feature::BASE_CLASS_ID, &[])];
    let selected = usize::from(!select_source);
    let wrapper = inventory.properties[selected].id();
    let (source, mut properties) = plane_trim_fixture(false);
    set_kind(
        &mut properties,
        5,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::BodySelection,
            items: reference_list(&[inventory.properties[selected].identity.record_ordinal + 1]),
        },
    );
    let mut consumer = plain_feature("consumer", 6, Some(false));
    consumer.record = source.id();
    inventory.features.push(source);
    inventory.properties.extend(properties);
    let nodes = [producer, consumer];
    let bodies = if joined {
        HashMap::from([(result.clone(), body("base"))])
    } else {
        HashMap::new()
    };
    let earlier = before(
        &nodes,
        &[],
        1,
        &ProducerRecords::new(
            &inventory.features,
            &inventory.labels,
            &inventory.properties,
        ),
    );
    let eligible = ordinal < 6 && suppressed == Some(false);
    assert_eq!(
        earlier,
        if eligible {
            HashSet::from([result])
        } else {
            HashSet::new()
        }
    );
    let mut operations =
        std::collections::BTreeMap::from([(nodes[1].record.clone(), split_record(&wrapper))]);
    project(
        &mut Topology::default(),
        &nodes,
        &[],
        &bodies,
        &inventory,
        &mut operations,
    );
    let actual = target_decision(&operations[&nodes[1].record]);
    if joined {
        assert!(
            matches!(actual, BodyDecision::Named { native, bodies } if native == &wrapper && *bodies == [body("base")])
        );
    } else if eligible && !select_source {
        assert!(
            matches!(actual, BodyDecision::Local { native, names } if native == &wrapper && names == std::slice::from_ref(&wrapper))
        );
    } else {
        assert!(matches!(actual, BodyDecision::Unread { native } if native == &wrapper));
    }
}

#[test]
fn native_base_result_makes_split_body_target_local() {
    check_native_base_split(1, Some(false), false, false);
}

/// The stored bodies of a carrier and the kinds their descriptors state.
fn stored_bodies() -> (Topology, Vec<BodyNativeKey>) {
    use cadmpeg_ir::topology::BodyKind;
    let mut geometry = Topology::default();
    for (name, kind) in [
        ("body:part", BodyKind::Solid),
        ("body:mould", BodyKind::Solid),
        ("body:sheet", BodyKind::Sheet),
    ] {
        geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: body(name),
            kind,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
    }
    let keys = [("body:part", 7_u64), ("body:mould", 8), ("body:sheet", 9)]
        .into_iter()
        .map(|(name, asm_body_key)| BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("inventor"),
            ),
            record_index: 1,
            body: body(name),
            body_ordinal: 0,
            source_brep: Some("Bseg:record:0".into()),
            asm_body_key: Some(asm_body_key),
        })
        .collect();
    (geometry, keys)
}

fn stored_body_link(entity_id: u32, state: u8) -> PmDcKernelEntityLink {
    use crate::feature::{PmDcKernelEntityLinkPayload, KERNEL_ENTITY_LINK_TYPE};
    use crate::record_identity::{Located, RecordTypeId};
    Located::new(
        PmDcKernelEntityLinkPayload {
            save_version_major: 19,
            header_value: 0,
            header_id: 200 + u16::try_from(entity_id).expect("small body key"),
            selection_source: 0,
            state,
            body: crate::pmdc::PmDcReference::from_packed(0x8000_0001),
            entity_id,
            entity_type: 44,
        },
        RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
        cadmpeg_ir::identity_key!("seg"),
        1,
    )
}

#[test]
fn a_body_outside_the_final_solid_is_charged_only_where_geometry_states_a_solid() {
    use crate::loss::InventorLossCode;
    let (geometry, keys) = stored_bodies();
    let charge = |links: &[PmDcKernelEntityLink], geometry: &Topology| {
        bodies_outside_final_solid(geometry, links, &keys, &carrier())
    };
    assert!(charge(&[stored_body_link(7, 0)], &geometry).is_none());
    assert!(
        charge(&[stored_body_link(7, 0), stored_body_link(9, 3)], &geometry).is_none(),
        "a body whose faces state it as open needs no note"
    );
    let note = charge(&[stored_body_link(7, 0), stored_body_link(8, 3)], &geometry)
        .expect("a closed stored body outside the final solid is charged");
    assert_eq!(
        note.code,
        InventorLossCode::TopologyBodyOutsideFinalSolid.kind()
    );
    assert_eq!(
        note.message,
        "1 stored body(ies) state that they are not part of the part's final solid, \
         and the neutral model keeps them as solid bodies of the model."
    );
}
