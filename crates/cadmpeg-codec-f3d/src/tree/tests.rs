// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_f3d_native::records::feature::scope_joint::{Operand, OperandContainer, ScopeJoint};
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

fn occurrence_id(id: &str) -> OccurrenceId {
    OccurrenceId::mint(id).unwrap()
}

fn definition_id(id: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(id).unwrap()
}

fn translated(x: f64) -> Transform {
    let mut rows = Transform::identity().affine_rows();
    rows[0][3] = x;
    Transform::affine(rows).unwrap()
}

fn occurrence(id: &str, prototype: &str, x: f64) -> Occurrence {
    Occurrence::new(
        occurrence_id(id),
        definition_id(prototype),
        Some(translated(x)),
    )
}

fn component(id: &str, occurrences: &[&str]) -> ProductDefinition {
    let mut definition = ProductDefinition::new(definition_id(id), Storage::Embedded);
    definition.occurrences = occurrences.iter().map(|id| occurrence_id(id)).collect();
    definition
}

fn root(occurrences: &[&str]) -> ProductDefinition {
    let mut definition =
        ProductDefinition::root(super::file_root_id(), ExternalDocument::default());
    definition.occurrences = occurrences.iter().map(|id| occurrence_id(id)).collect();
    definition
}

fn own_once(
    ir: &mut CadIr,
    scopes: &BTreeMap<OccurrenceId, String>,
) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    own_once_with(ir, &mut Vec::new(), scopes)
}

fn own_once_with(
    ir: &mut CadIr,
    joints: &mut Vec<ScopeJoint>,
    scopes: &BTreeMap<OccurrenceId, String>,
) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    super::own_once(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        joints,
        &mut [],
        scopes,
    )
    .unwrap()
    .losses
    .into_iter()
    .map(|loss| loss.code)
    .collect()
}

fn definition<'a>(ir: &'a CadIr, id: &str) -> &'a ProductDefinition {
    cadmpeg_test_support::ids::find_by_id(&ir.model.product_definitions, id, |d| d.id.as_str())
}

fn placed<'a>(ir: &'a CadIr, id: &str) -> &'a Occurrence {
    cadmpeg_test_support::ids::find_by_id(&ir.model.occurrences, id, |o| o.id.as_str())
}

fn listed(definition: &ProductDefinition) -> Vec<&str> {
    definition
        .occurrences
        .iter()
        .map(OccurrenceId::as_str)
        .collect()
}

fn path(entry: &cadmpeg_ir::design::nested_override::NestedOverride) -> Vec<&str> {
    entry
        .path
        .0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str(),
            StepRef::Native(_) => panic!("native step"),
        })
        .collect()
}

const ROOT_COMPONENT: &str = "f3d:model:component#root-component";
const BRACKET: &str = "f3d:model:component#bracket";
const BOLT: &str = "f3d:model:component#bolt";
const ROOT_OCCURRENCE: &str = "f3d:model:occurrence#root-context";

fn shared_bracket() -> CadIr {
    let mut ir = CadIr::empty();
    let mut root_occurrence = occurrence(ROOT_OCCURRENCE, ROOT_COMPONENT, 0.0);
    root_occurrence.transform = Some(Transform::identity());
    let mut second_bolt = occurrence("f3d:model:occurrence#b:bolt", BOLT, 7.0);
    second_bolt.visible = Some(false);
    ir.model.product_definitions = vec![
        root(&[ROOT_OCCURRENCE, "f3d:model:occurrence#xref-0-0"]),
        component(
            ROOT_COMPONENT,
            &["f3d:model:occurrence#a", "f3d:model:occurrence#b"],
        ),
        component(
            BRACKET,
            &["f3d:model:occurrence#a:bolt", "f3d:model:occurrence#b:bolt"],
        ),
        component(BOLT, &[]),
        ProductDefinition::new(
            definition_id("f3d:xref:document#part.f3d"),
            Storage::External(ExternalDocument::path("part.f3d")),
        ),
    ];
    ir.model.occurrences = vec![
        root_occurrence,
        occurrence(
            "f3d:model:occurrence#xref-0-0",
            "f3d:xref:document#part.f3d",
            3.0,
        ),
        occurrence("f3d:model:occurrence#a", BRACKET, 10.0),
        occurrence("f3d:model:occurrence#b", BRACKET, 20.0),
        occurrence("f3d:model:occurrence#a:bolt", BOLT, 5.0),
        second_bolt,
    ];
    ir
}

#[test]
fn a_definition_placed_twice_owns_its_children_once() {
    let mut ir = shared_bracket();
    let losses = own_once(&mut ir, &BTreeMap::new());
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        listed(definition(&ir, BRACKET)),
        ["f3d:model:occurrence#bolt"],
        "§8.1: a sub-assembly used twice states its children once"
    );
    let bolt = placed(&ir, "f3d:model:occurrence#bolt");
    assert_eq!(bolt.transform, Some(translated(5.0)));
    assert_eq!(bolt.visible, None, "the placements disagree on visibility");
    assert!(placed(&ir, "f3d:model:occurrence#a").overrides.is_empty());
    let second = placed(&ir, "f3d:model:occurrence#b");
    assert_eq!(second.overrides.len(), 1);
    let entry = &second.overrides[0];
    assert_eq!(path(entry), ["f3d:model:occurrence#bolt"]);
    assert_eq!(entry.transform, Some(translated(7.0)));
    assert_eq!(entry.visible, Some(false));
    assert_eq!(ir.model.occurrences.len(), 4);
    let owners = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| {
            ir.model
                .product_definitions
                .iter()
                .filter(|definition| definition.occurrences.contains(&occurrence.id))
                .count()
        })
        .collect::<Vec<_>>();
    assert_eq!(owners, [1; 4], "every occurrence has one owner");
}

#[test]
fn a_scope_placement_follows_its_occurrence_when_the_tree_is_folded() {
    use cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut ir = shared_bracket();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::ComponentInsert,
        10,
    )
    .unwrap();
    scope.placed_occurrences = Some(DesignPlacedOccurrences::joined(occurrence_id(
        "f3d:model:occurrence#b:bolt",
    )));
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        std::slice::from_ref(&scope),
    )
    .unwrap();
    let mut scopes = [scope];
    super::own_once(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut Vec::new(),
        &mut scopes,
        &BTreeMap::new(),
    )
    .unwrap();
    let expected = occurrence_id("f3d:model:occurrence#bolt");
    assert_eq!(
        scopes[0]
            .placed_occurrences
            .as_ref()
            .unwrap()
            .occurrences
            .as_slice(),
        std::slice::from_ref(&expected)
    );
    let stored: Vec<DesignParameterScope> =
        cadmpeg_f3d_native::native::load_design_parameter_scopes(
            &ctx,
            ir.native.namespace_any("f3d").unwrap(),
        )
        .unwrap();
    assert_eq!(
        stored[0].placed_occurrences.as_ref().unwrap().occurrences,
        [expected]
    );
}

#[test]
fn a_scope_does_not_merge_two_placements_that_fold_to_one_occurrence() {
    use cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut ir = shared_bracket();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::ComponentInsert,
        10,
    )
    .unwrap();
    let original = vec![
        occurrence_id("f3d:model:occurrence#a:bolt"),
        occurrence_id("f3d:model:occurrence#b:bolt"),
    ];
    scope.placed_occurrences = Some(DesignPlacedOccurrences {
        occurrences: original.clone(),
        ..DesignPlacedOccurrences::default()
    });
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut scopes = [scope];
    let losses = super::own_once(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut Vec::new(),
        &mut scopes,
        &BTreeMap::new(),
    )
    .unwrap()
    .losses;
    assert_eq!(
        scopes[0].placed_occurrences.as_ref().unwrap().occurrences,
        original
    );
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::F3dLossCode::FeatureOccurrencePathUnresolved.kind()
        && loss.message.contains(&scopes[0].id)));
}

fn bolt_joint(selected: &str, path: &[&str]) -> Vec<ScopeJoint> {
    let mut bolt = Operand::occurrence(occurrence_id(selected), "bolt".to_owned(), Vec::new());
    if let OperandContainer::Occurrence {
        occurrence_path, ..
    } = &mut bolt.container
    {
        *occurrence_path = path.iter().map(|&key| key.to_owned()).collect();
    }
    vec![ScopeJoint::try_fixed(
        "f3d:model:joint#bolt",
        "f3d:scope#bolt",
        [Operand::root("root".to_owned(), Vec::new()), bolt],
    )
    .unwrap()]
}

fn bolt_container(joints: &[ScopeJoint]) -> &OperandContainer {
    let [joint] = joints else { panic!("one joint") };
    &joint.connectors[1].operand.container
}

fn state_native_occurrence_key(ir: &mut CadIr, native_id: &str, key: &str) {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    let carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: native_id.to_owned(),
        class_tag: "290".to_owned().try_into().unwrap(),
        record_index: 1,
        byte_offset: 0,
        component_record_index: 1,
        component_guid: key.to_owned().try_into().unwrap(),
        occurrence_guid: key.to_owned().try_into().unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 1,
    })
    .unwrap();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &[carrier])
        .unwrap();
}

#[test]
fn shared_references_use_unique_native_keys_and_preserve_existing_paths() {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    const KEY: &str = "ABCDEF00-0000-4000-8000-000000000001";
    const CARRIER: &str = "f3d:design:record#1";
    const SCOPE: &str = "f3d:design:parameter-scope#2";
    let mut ir = shared_bracket();
    for row in ir
        .model
        .occurrences
        .iter_mut()
        .filter(|row| row.id.as_str().ends_with(":bolt"))
    {
        row.native_ref = cadmpeg_ir::native::native_record_id(CARRIER.to_owned());
    }
    let carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: CARRIER.to_owned(),
        class_tag: "290".to_owned().try_into().unwrap(),
        record_index: 1,
        byte_offset: 0,
        component_record_index: 1,
        component_guid: KEY.to_owned().try_into().unwrap(),
        occurrence_guid: KEY.to_owned().try_into().unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 1,
    })
    .unwrap();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &[carrier])
        .unwrap();
    let mut scoped = ir.clone();
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        SCOPE,
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::ComponentInsert,
        2,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
        slot,
    ) = scope.payload_mut()
    {
        slot.construction = Some(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction {
                relation_record_index: 3,
                carrier_record_index: 1,
                occurrence_identity: Some(1),
                neutron_role: KEY.to_owned(),
                neutron_role_offset: 0,
                occurrence_key: Some(cadmpeg_f3d_native::records::identity::Located {
                    value: KEY.to_owned().try_into().unwrap(),
                    offset: 0,
                }),
                carrier_moved: false,
                key_yields: false,
                placement: None,
            },
        );
    }
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        scoped
            .native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        std::slice::from_ref(&scope),
    )
    .unwrap();
    for row in scoped
        .model
        .occurrences
        .iter_mut()
        .filter(|row| row.id.as_str().ends_with(":bolt"))
    {
        row.native_ref = cadmpeg_ir::native::native_record_id(SCOPE.to_owned());
    }
    let mut yielding = scoped.clone();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
        slot,
    ) = scope.payload_mut()
    {
        slot.construction.as_mut().unwrap().key_yields = true;
    }
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        yielding
            .native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        &[scope],
    )
    .unwrap();
    let mut canonical_key_only = ir.clone();
    canonical_key_only
        .model
        .occurrences
        .iter_mut()
        .find(|row| row.id.as_str() == "f3d:model:occurrence#b:bolt")
        .unwrap()
        .native_ref = cadmpeg_ir::native::native_record_id("f3d:design:record#missing");
    let mut ambiguous = ir.clone();
    for parent in ["a", "b"] {
        let id = format!("f3d:model:occurrence#{parent}:nut");
        let mut nut = occurrence(&id, BOLT, 1.0);
        nut.native_ref = cadmpeg_ir::native::native_record_id(CARRIER.to_owned());
        ambiguous.model.occurrences.push(nut);
        ambiguous
            .model
            .product_definitions
            .iter_mut()
            .find(|row| row.id.as_str() == BRACKET)
            .unwrap()
            .occurrences
            .push(occurrence_id(&id));
    }
    let mut beside = ambiguous.clone();
    beside.native = yielding.native.clone();
    for row in &mut beside.model.occurrences {
        if row.id.as_str().ends_with(":bolt") {
            row.native_ref = cadmpeg_ir::native::native_record_id(SCOPE.to_owned());
        }
    }
    let mut joints = bolt_joint("f3d:model:occurrence#b:nut", &["inside"]);
    own_once_with(&mut beside, &mut joints, &BTreeMap::new());
    assert_eq!(
        *bolt_container(&joints),
        OperandContainer::Occurrence {
            occurrence: occurrence_id("f3d:model:occurrence#b"),
            occurrence_path: vec!["nut".to_owned(), "inside".to_owned()],
        }
    );
    for (mut ir, unique) in [
        (ir, true),
        (scoped, true),
        (yielding, true),
        (canonical_key_only, true),
        (ambiguous, false),
    ] {
        let mut joints = bolt_joint("f3d:model:occurrence#b:bolt", &["inside"]);
        let losses = own_once_with(&mut ir, &mut joints, &BTreeMap::new());
        let expected_losses = if unique {
            Vec::new()
        } else {
            vec![crate::loss::F3dLossCode::InstanceReferenceShared.kind()]
        };
        assert_eq!(losses, expected_losses);
        assert_eq!(
            *bolt_container(&joints),
            OperandContainer::Occurrence {
                occurrence: occurrence_id(if unique {
                    "f3d:model:occurrence#b"
                } else {
                    "f3d:model:occurrence#bolt"
                }),
                occurrence_path: if unique {
                    vec!["bolt".to_owned(), "inside".to_owned()]
                } else {
                    vec!["inside".to_owned()]
                },
            }
        );
    }
}

fn selected_world_pose(ir: &CadIr, joints: &[ScopeJoint]) -> Transform {
    let OperandContainer::Occurrence {
        occurrence,
        occurrence_path,
    } = bolt_container(joints)
    else {
        panic!("occurrence operand")
    };
    let expanded;
    let (definitions, occurrences) = if occurrence_path.is_empty() {
        (&ir.model.product_definitions, &ir.model.occurrences)
    } else {
        expanded = super::expand(
            &cadmpeg_core::decode::ResourceLimits::default(),
            &ir.model.product_definitions,
            &ir.model.occurrences,
            &BTreeMap::new(),
        )
        .unwrap();
        (&expanded.definitions, &expanded.occurrences)
    };
    let mut selected = occurrence.as_str().to_owned();
    for key in occurrence_path {
        selected.push(':');
        selected.push_str(key);
    }
    let parents = super::parent_ids(definitions, occurrences);
    let mut pose = Transform::identity();
    let mut at = occurrence_id(&selected);
    loop {
        let row = occurrences.iter().find(|row| row.id == at).unwrap();
        pose = row
            .transform
            .unwrap_or_else(Transform::identity)
            .compose(pose)
            .unwrap();
        match parents.get(&at) {
            Some(parent) => at = parent.clone(),
            None => break,
        }
    }
    pose
}

fn selected_joint_origin(ir: &CadIr, joints: &[ScopeJoint]) -> Transform {
    selected_world_pose(ir, joints)
        .compose(joints[0].connectors[1].frame)
        .unwrap()
}

#[test]
fn a_two_level_reference_keeps_the_outer_insertion_and_native_keys() {
    const WASHER: &str = "f3d:model:component#washer";
    let mut ir = shared_bracket();
    ir.model.product_definitions.push(component(WASHER, &[]));
    ir.model
        .product_definitions
        .iter_mut()
        .find(|row| row.id.as_str() == BOLT)
        .unwrap()
        .occurrences = [
        "f3d:model:occurrence#a:bolt:washer",
        "f3d:model:occurrence#b:bolt:washer",
    ]
    .into_iter()
    .map(occurrence_id)
    .collect();
    ir.model.occurrences.extend([
        occurrence("f3d:model:occurrence#a:bolt:washer", WASHER, 1.0),
        occurrence("f3d:model:occurrence#b:bolt:washer", WASHER, 2.0),
    ]);
    let mut joints = bolt_joint("f3d:model:occurrence#b:bolt:washer", &[]);
    joints[0].connectors[1].frame = translated(0.5);
    let original = selected_joint_origin(&ir, &joints);
    assert_eq!(original, translated(29.5));
    let losses = own_once_with(&mut ir, &mut joints, &BTreeMap::new());
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(joints[0].connectors[1].frame, translated(0.5));
    assert_eq!(
        *bolt_container(&joints),
        OperandContainer::Occurrence {
            occurrence: occurrence_id("f3d:model:occurrence#b"),
            occurrence_path: vec!["bolt".to_owned(), "washer".to_owned()],
        }
    );
    assert_eq!(selected_world_pose(&ir, &joints), translated(29.0));
    assert_eq!(selected_joint_origin(&ir, &joints), original);
}

#[test]
fn an_operand_names_an_external_instance_by_its_identity_segment() {
    const KEY: &str = "cb5cf1ed-f1ee-4933-8103-02ea3faf9dd6";
    const NATIVE: &str = "f3d:xref:reference#0-occurrence-0";
    const PART: &str = "f3d:model:component#part";
    const DOCUMENT: &str = "f3d:xref:document#part.f3d";
    let mut ir = CadIr::empty();
    ir.model.product_definitions = vec![
        root(&["f3d:model:occurrence#a"]),
        component(PART, &["f3d:model:occurrence#a:xref-0-0"]),
        ProductDefinition::new(
            definition_id(DOCUMENT),
            Storage::External(ExternalDocument::path("part.f3d")),
        ),
    ];
    let mut instance = occurrence("f3d:model:occurrence#a:xref-0-0", DOCUMENT, 3.0);
    instance.native_ref = Some(cadmpeg_ir::ids::Identity::new(NATIVE).unwrap());
    ir.model.occurrences = vec![occurrence("f3d:model:occurrence#a", PART, 10.0), instance];
    let reference: cadmpeg_f3d_native::records::xref::XrefReference =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": NATIVE, "ordinal": 0, "occurrence_ordinal": 0,
            "from": "root.f3d", "relative_path": "part.f3d", "neutron_role": "role",
            "neutron_data": "",
            "placement_source": {
                "occurrence_guid": KEY, "stream": "f3d:design", "carrier_record_index": 1
            }
        }))
        .unwrap();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "xref_references", &[reference])
        .unwrap();
    let mut joints = bolt_joint("f3d:model:occurrence#a:xref-0-0", &[]);
    joints[0].connectors[1].frame = translated(2.0);
    let losses = own_once_with(&mut ir, &mut joints, &BTreeMap::new());
    assert!(losses.is_empty(), "{losses:?}");
    let connector = &joints[0].connectors[1];
    assert_eq!(
        connector.operand.container,
        OperandContainer::Occurrence {
            occurrence: occurrence_id("f3d:model:occurrence#a"),
            occurrence_path: vec!["xref-0-0".to_owned()],
        }
    );
    assert_eq!(connector.frame, translated(2.0));
    assert_eq!(
        placed(&ir, "f3d:model:occurrence#a")
            .transform
            .unwrap()
            .compose(
                placed(&ir, "f3d:model:occurrence#xref-0-0")
                    .transform
                    .unwrap()
            )
            .unwrap()
            .compose(connector.frame)
            .unwrap(),
        translated(15.0)
    );
}

#[test]
fn an_archive_member_placed_twice_is_its_root_component_once() {
    const MEMBER: &str = "f3d:xref:product-definition#s1";
    const MEMBER_ROOT: &str = "f3d:s1@model:component#root";
    let mut ir = CadIr::empty();
    let mut member = ProductDefinition::new(
        definition_id(MEMBER),
        Storage::File {
            document: ExternalDocument::path("part.f3d"),
            source: Some(cadmpeg_ir::SourceMeta::classified(
                cadmpeg_core::dialect::DialectLayers::of(
                    cadmpeg_core::dialect::DialectMatch::admitted(
                        cadmpeg_core::dialect::DialectId::parse("f3d:manifest-3-2-0-0").unwrap(),
                    ),
                ),
                BTreeMap::new(),
            )),
        },
    );
    member.label = Some("Part".to_owned());
    member.occurrences = [
        "f3d:s1@model:occurrence#root-c",
        "f3d:s2@model:occurrence#root-c",
    ]
    .iter()
    .map(|id| occurrence_id(id))
    .collect();
    ir.model.product_definitions = vec![
        root(&[
            "f3d:model:occurrence#xref-0-0",
            "f3d:model:occurrence#xref-0-1",
        ]),
        member,
        component(
            MEMBER_ROOT,
            &["f3d:s1@model:occurrence#g", "f3d:s2@model:occurrence#g"],
        ),
        component(BOLT, &[]),
    ];
    let identity = |id: &str| {
        let mut occurrence = occurrence(id, MEMBER_ROOT, 0.0);
        occurrence.transform = Some(Transform::identity());
        occurrence
    };
    ir.model.occurrences = vec![
        occurrence("f3d:model:occurrence#xref-0-0", MEMBER, 1.0),
        occurrence("f3d:model:occurrence#xref-0-1", MEMBER, 2.0),
        identity("f3d:s1@model:occurrence#root-c"),
        identity("f3d:s2@model:occurrence#root-c"),
        occurrence("f3d:s1@model:occurrence#g", BOLT, 4.0),
        occurrence("f3d:s2@model:occurrence#g", BOLT, 6.0),
    ];
    let scopes = BTreeMap::from([
        (
            occurrence_id("f3d:model:occurrence#xref-0-0"),
            "f3d:s1".to_owned(),
        ),
        (
            occurrence_id("f3d:model:occurrence#xref-0-1"),
            "f3d:s2".to_owned(),
        ),
    ]);
    let mut referenced = ir.clone();
    let native_id = "f3d:design:record#1";
    let native_key = "01234567-89ab-cdef-0123-456789abcdef";
    for row in referenced
        .model
        .occurrences
        .iter_mut()
        .filter(|row| row.id.as_str().ends_with("#g"))
    {
        row.native_ref = cadmpeg_ir::native::native_record_id(native_id.to_owned());
    }
    state_native_occurrence_key(&mut referenced, native_id, native_key);
    let mut joints = bolt_joint("f3d:s2@model:occurrence#g", &[]);
    assert!(own_once_with(&mut referenced, &mut joints, &scopes).is_empty());
    assert_eq!(
        *bolt_container(&joints),
        OperandContainer::Occurrence {
            occurrence: occurrence_id("f3d:model:occurrence#xref-0-1"),
            occurrence_path: vec!["g".to_owned()],
        }
    );
    own_once(&mut ir, &scopes);
    let member_root = definition(&ir, MEMBER);
    assert!(
        matches!(
            &member_root.storage,
            Storage::File {
                source: Some(_),
                ..
            }
        ),
        "§8.1: an archive member's root component is the member file's definition"
    );
    assert_eq!(member_root.label.as_deref(), Some("Part"));
    assert_eq!(listed(member_root), ["f3d:s1@model:occurrence#g"]);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .all(|definition| definition.id.as_str() != MEMBER_ROOT));
    for id in [
        "f3d:model:occurrence#xref-0-0",
        "f3d:model:occurrence#xref-0-1",
    ] {
        assert_eq!(placed(&ir, id).prototype.as_str(), MEMBER);
    }
    assert!(placed(&ir, "f3d:model:occurrence#xref-0-0")
        .overrides
        .is_empty());
    let second = &placed(&ir, "f3d:model:occurrence#xref-0-1").overrides;
    assert_eq!(second.len(), 1);
    assert_eq!(path(&second[0]), ["f3d:s1@model:occurrence#g"]);
    assert_eq!(second[0].transform, Some(translated(6.0)));
    assert_eq!(ir.model.occurrences.len(), 3);
}

#[test]
fn an_owner_world_ends_at_the_outer_frame_or_at_the_root() {
    let definitions = [
        root(&["f3d:model:occurrence#a"]),
        component("f3d:model:component#a", &["f3d:model:occurrence#b"]),
        component("f3d:model:component#b", &["f3d:model:occurrence#c"]),
        component("f3d:model:component#c", &[]),
    ];
    let occurrences = [
        occurrence("f3d:model:occurrence#a", "f3d:model:component#a", 1.0),
        occurrence("f3d:model:occurrence#b", "f3d:model:component#b", 2.0),
        occurrence("f3d:model:occurrence#c", "f3d:model:component#c", 4.0),
    ];
    let tree = super::InstanceTree::new(&definitions, &occurrences, &BTreeMap::new());
    assert_eq!(tree.owners(2).collect::<Vec<_>>(), [1, 0]);
    let world = |outer| tree.owner_world(&occurrences, 2, outer);
    assert_eq!(world(None), Ok(translated(3.0)));
    assert_eq!(world(Some(0)), Ok(translated(2.0)));
    assert_eq!(world(Some(1)), Ok(Transform::identity()));
    assert_eq!(
        super::pose_below(translated(3.0), translated(7.0)),
        Ok(translated(4.0))
    );
}

#[test]
fn owners_that_hold_each_other_have_no_owner_world() {
    let definitions = [
        component("f3d:model:component#a", &["f3d:model:occurrence#b"]),
        component("f3d:model:component#b", &["f3d:model:occurrence#a"]),
    ];
    let occurrences = [
        occurrence("f3d:model:occurrence#a", "f3d:model:component#a", 1.0),
        occurrence("f3d:model:occurrence#b", "f3d:model:component#b", 2.0),
    ];
    let tree = super::InstanceTree::new(&definitions, &occurrences, &BTreeMap::new());
    assert_eq!(
        tree.owner_world(&occurrences, 0, None),
        Err(super::OwnerPoseError::Cycle)
    );
    let records = tree.owner_records(&occurrences, 0, None, |owner| Some(owner.id.clone()));
    assert_eq!(records.err(), Some(super::OwnerPoseError::Cycle));
}

#[test]
fn owner_records_end_at_the_first_owner_without_a_record() {
    let definitions = [
        root(&["f3d:model:occurrence#a"]),
        component("f3d:model:component#a", &["f3d:model:occurrence#b"]),
        component("f3d:model:component#b", &["f3d:model:occurrence#c"]),
        component("f3d:model:component#c", &[]),
    ];
    let mut occurrences = [
        occurrence("f3d:model:occurrence#a", "f3d:model:component#a", 1.0),
        occurrence("f3d:model:occurrence#b", "f3d:model:component#b", 2.0),
        occurrence("f3d:model:occurrence#c", "f3d:model:component#c", 4.0),
    ];
    let tree = super::InstanceTree::new(&definitions, &occurrences, &BTreeMap::new());
    let owners = |occurrences: &[Occurrence], outer, known: &[&str]| {
        let owners = tree.owner_records(occurrences, 2, outer, |owner| {
            let name = owner.id.as_str().rsplit('#').next()?;
            known.contains(&name).then(|| name.to_owned())
        });
        let owners = owners.expect("the owners end at the root");
        (owners.records.join(" "), owners.complete)
    };

    assert_eq!(
        owners(&occurrences, None, &["a", "b"]),
        ("b a".into(), true)
    );
    assert_eq!(owners(&occurrences, Some(0), &["b"]), ("b".into(), true));
    assert_eq!(owners(&occurrences, Some(1), &[]), (String::new(), true));
    assert_eq!(owners(&occurrences, None, &["b"]), ("b".into(), true));
    assert_eq!(owners(&occurrences, None, &["a"]), (String::new(), false));

    occurrences[0].native_ref =
        cadmpeg_ir::native::native_record_id("f3d:Design/BulkStream.dat:occurrence#1");
    assert_eq!(owners(&occurrences, None, &["b"]), ("b".into(), false));
}

#[test]
fn expand_reports_a_cycle_instead_of_hitting_the_entity_limit() {
    let definitions = [
        root(&["f3d:model:occurrence#a"]),
        component("f3d:model:component#a", &["f3d:model:occurrence#b"]),
        component("f3d:model:component#b", &["f3d:model:occurrence#a"]),
    ];
    let occurrences = [
        occurrence("f3d:model:occurrence#a", "f3d:model:component#a", 1.0),
        occurrence("f3d:model:occurrence#b", "f3d:model:component#b", 2.0),
    ];
    let error = super::expand(
        &cadmpeg_core::decode::ResourceLimits::default(),
        &definitions,
        &occurrences,
        &BTreeMap::new(),
    )
    .err()
    .expect("cycle must fail");
    assert!(
        error.to_string().contains("cycle"),
        "expected cycle error, got: {error}"
    );
}

#[test]
fn assemble_reports_loss_when_nested_parent_is_missing() {
    let mut model = cadmpeg_ir::document::Model::default();
    let local = super::Projected {
        definitions: vec![component("f3d:model:component#child", &[])],
        occurrences: vec![occurrence(
            "f3d:model:occurrence#child",
            "f3d:model:component#child",
            1.0,
        )],
        placements: vec![(
            occurrence_id("f3d:model:occurrence#child"),
            Some(occurrence_id("f3d:model:occurrence#missing")),
        )],
    };
    let losses = super::assemble(&mut model, local, None);
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::LocalOccurrenceOwnerUnbound.kind()),
        "expected LocalOccurrenceOwnerUnbound loss, got: {losses:?}"
    );
    assert_eq!(
        listed(
            model
                .product_definitions
                .iter()
                .find(|d| d.is_root())
                .unwrap()
        ),
        ["f3d:model:occurrence#child"]
    );
}

#[test]
fn own_once_reports_loss_when_occurrences_lack_a_root_definition() {
    let mut ir = CadIr::empty();
    ir.model.product_definitions = vec![component("f3d:model:component#a", &[])];
    ir.model.occurrences = vec![occurrence(
        "f3d:model:occurrence#a",
        "f3d:model:component#a",
        1.0,
    )];
    let losses = own_once(&mut ir, &BTreeMap::new());
    assert!(
        losses.contains(&crate::loss::F3dLossCode::RootInstanceDefinitionUnbound.kind()),
        "expected RootInstanceDefinitionUnbound loss, got: {losses:?}"
    );
}

#[test]
fn state_root_definition_reports_conflicting_root_version_and_fills_absent() {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_f3d_native::records::xref::{RequiredXrefText, XrefDesign};
    use cadmpeg_ir::products::Storage;
    use cadmpeg_ir::ExternalDocument;

    let run = |manifest_version: Option<&str>| {
        let mut ir = CadIr::empty();
        ir.model.product_definitions = vec![ProductDefinition::new(
            definition_id("f3d:model:product-definition#root"),
            Storage::File {
                document: ExternalDocument {
                    document_id: NonBlankString::new("urn:adsk.wipprod:dm.lineage:root"),
                    version: manifest_version.and_then(NonBlankString::new),
                    ..ExternalDocument::default()
                },
                source: None,
            },
        )];
        let design = XrefDesign {
            id: "f3d:xref:design#0".to_owned(),
            ordinal: 0,
            file_version: 1,
            target_file_name: RequiredXrefText::try_from("root.f3d".to_owned()).unwrap(),
            display_name: "Root".to_owned(),
            lineage_urn: "urn:adsk.wipprod:dm.lineage:root".to_owned(),
            version_urn: "urn:adsk.wipprod:fs.file:vf.root?version=2".to_owned(),
        };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
        ir.native
            .own_mut(token)
            .set_arena(&ctx, "xref_designs", &[design])
            .unwrap();
        let losses = super::state_root_definition(&ctx, token, &mut ir).unwrap();
        let version = match &ir.model.product_definitions[0].storage {
            Storage::File { document, .. } => {
                document.version.as_ref().map(|v| v.as_str().to_owned())
            }
            _ => panic!("expected Storage::File"),
        };
        (version, losses)
    };

    let (kept, conflict_losses) = run(Some("urn:adsk.wipprod:fs.file:vf.root?version=1"));
    assert_eq!(
        kept.as_deref(),
        Some("urn:adsk.wipprod:fs.file:vf.root?version=1")
    );
    assert!(
        conflict_losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::XrefLineageDisagrees.kind()
                && loss.message.contains("file root version")
        }),
        "expected XrefLineageDisagrees for root version, got: {conflict_losses:?}"
    );

    let (filled, fill_losses) = run(None);
    assert_eq!(
        filled.as_deref(),
        Some("urn:adsk.wipprod:fs.file:vf.root?version=2")
    );
    assert!(
        fill_losses
            .iter()
            .all(|loss| loss.code != crate::loss::F3dLossCode::XrefLineageDisagrees.kind()),
        "absent version must not report a conflict: {fill_losses:?}"
    );
}

#[test]
fn a_captured_position_follows_its_occurrence_when_the_tree_is_folded() {
    use cadmpeg_f3d_native::records::feature::assembly::{
        DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, TYPED_OCCURRENCE_PATH_TYPE_GUID,
    };
    use cadmpeg_f3d_native::records::feature::position::{
        DesignCapturedPosition, DesignCapturedPositions, DesignCapturedPrefix,
        DesignPositionVersion,
    };
    use cadmpeg_f3d_native::records::identity::Located;
    use cadmpeg_f3d_native::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
    use cadmpeg_f3d_native::records::references::DesignClassTag;
    let mut ir = shared_bracket();
    let (_, mut scope, _) = crate::test_support::position::fixture(&[None]);
    let locator_at = scope.paired_byte_offset() + 20;
    let path_at = locator_at + 100;
    let guid = |text: &str| DesignRelaxedGuidText::try_from(text.to_owned()).unwrap();
    let tag = |text: &str| DesignClassTag::try_from(text.to_owned()).unwrap();
    let path = DesignAssemblyOperandPath::try_new_typed(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: 35,
            locator_record_index: 700,
            locator_class_tag: tag("259"),
            locator_byte_offset: locator_at,
            locator_scope_reference_offset: locator_at + 50,
            wrapper_record_index: 702,
            wrapper_reference_offset: locator_at + 60,
            wrapper_class_tag: tag("261"),
            wrapper_byte_offset: locator_at + 80,
            path_reference_offset: locator_at + 90,
        },
        701,
        tag("260"),
        Some(guid(TYPED_OCCURRENCE_PATH_TYPE_GUID)),
        path_at,
        vec![Located {
            value: DesignOccurrenceKey::try_from("11111111-2222-4333-8444-555555555555".to_owned())
                .unwrap(),
            offset: path_at + 10,
        }],
        (0..4_u64)
            .map(|step| Located {
                value: guid("00000000-0000-0000-0000-000000000000"),
                offset: path_at + 20 + step * 10,
            })
            .collect(),
    )
    .unwrap();
    scope.captured_positions = Some(Box::new(DesignCapturedPositions {
        class_version: DesignPositionVersion::V6,
        operation_base_version: None,
        prefix: Some(DesignCapturedPrefix::default()),
        rows: vec![DesignCapturedPosition {
            flag: false,
            target: Located {
                value: 700,
                offset: 35,
            },
            matrix: None,
            path_index: Some(0),
            occurrence: Some(occurrence_id("f3d:model:occurrence#b:bolt")),
        }],
        paths: vec![path],
    }));
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        std::slice::from_ref(&scope),
    )
    .unwrap();
    let mut scopes = [scope];
    super::own_once(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut Vec::new(),
        &mut scopes,
        &BTreeMap::new(),
    )
    .unwrap();
    let stored: Vec<cadmpeg_f3d_native::records::feature::scope::DesignParameterScope> =
        cadmpeg_f3d_native::native::load_design_parameter_scopes(
            &ctx,
            ir.native.namespace_any("f3d").unwrap(),
        )
        .unwrap();
    let row = &stored[0].captured_positions.as_ref().unwrap().rows[0];
    assert_eq!(
        row.occurrence
            .as_ref()
            .map(cadmpeg_ir::ids::OccurrenceId::as_str),
        Some("f3d:model:occurrence#bolt")
    );
}
