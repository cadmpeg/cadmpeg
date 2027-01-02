// SPDX-License-Identifier: Apache-2.0

mod repeated_owners;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::ids::RegionId;
use cadmpeg_ir::schema::rewrite::typed::TextReplacements;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::topology::Region;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::Native;

use super::member_source;
use crate::f3z::merge::{extend_native, occurrence_key, rescope, MemberRewrite};
use crate::test_support::unplaced_xref_reference;
use crate::tree::operand_keys::KeyedChildren;
use cadmpeg_f3d_native::records::feature::scope_joint::{Operand, OperandContainer, ScopeJoint};
use cadmpeg_f3d_native::records::xref::XrefReference;

fn merged_member(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    member: cadmpeg_ir::CadIr,
) -> cadmpeg_ir::CadIr {
    merged_member_in(ctx, member, "member")
}

fn merged_member_in(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    member: cadmpeg_ir::CadIr,
    occurrence: &str,
) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let map = |id: &str| rescope(id, occurrence);
    let mut scope = MemberRewrite {
        native_text: &TextReplacements::default(),
        ctx,
        map: &map,
    };
    ir.geometry
        .extend_rewritten(member.geometry, &mut scope)
        .unwrap();
    ir.model.extend_rewritten(member.model, &mut scope).unwrap();
    ir
}

#[test]
fn saved_edge_loss_counts_final_archive_ownership_once() {
    use crate::loss::F3dLossCode;
    use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::report::decode::DecodeTransfer;

    let root = f3d_without_brep("assembly-design", "root.f3d", &[]);
    let bytes = f3z_archive("root.f3d", &[("root.f3d", &root)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, bytes) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, bytes).unwrap();
    let session = crate::F3zSession::open_scanned(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        scan.fork(),
    )
    .unwrap();
    let archive = &session.archive;
    for (has_definitions, owned_after_composition) in [(true, true), (true, false), (false, false)]
    {
        let mut member = cadmpeg_ir::CadIr::empty();
        member.source = Some(member_source());
        if has_definitions {
            crate::f3z::merge::define_member(&ctx, &mut member, "existing", "existing.f3d")
                .unwrap();
        }
        member.geometry.bodies = (0..2)
            .map(|index| {
                Body::new(
                    BodyId::mint(format!("f3d:brep:saved-edge-body#{index}")).unwrap(),
                    BodyKind::Wire,
                )
            })
            .collect();
        let member_loss = crate::decode::saved_free_edge_bodies_loss(&member).unwrap();
        let mut report = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, true));
        report.losses = vec![member_loss.clone(), member_loss];
        let other_loss = F3dLossCode::XrefMemberMissing.note("missing member".to_owned());
        report.losses.push(other_loss.clone());
        if owned_after_composition {
            crate::f3z::merge::define_member(&ctx, &mut member, "member", "member.f3d").unwrap();
        }
        let mut ir = merged_member(&ctx, member);
        crate::f3z::merge::MergeSession {
            ctx: &ctx,
            scan: &scan,
            archive,
            session: &session,
            design: true,
            decoded: &mut std::collections::BTreeMap::new(),
            stack: vec!["root.f3d".to_owned()],
            members: std::collections::BTreeMap::new(),
            failed: std::collections::BTreeSet::new(),
            unresolved: std::collections::BTreeSet::new(),
            external: Vec::new(),
            scene_sources: &mut crate::scene::Sources::new(),
            poses: crate::f3z::session::MemberPoses::default(),
            operation_protected: std::collections::BTreeSet::new(),
            component_path_tables: Vec::new(),
            linked_assets: std::collections::BTreeMap::new(),
            instance_scopes: &mut crate::f3z::merge::InstanceScopes::new(),
            joints: Vec::new(),
            histories: std::collections::BTreeMap::new(),
            linear_tolerances: std::collections::HashMap::new(),
            replaced: std::collections::BTreeMap::new(),
        }
        .merge(
            &mut ir,
            &mut report,
            &mut cadmpeg_ir::SourceFidelity::new(Sha256Digest::digest(b"")),
            &crate::xref::XrefTable::default(),
        )
        .unwrap();
        let saved_losses = report
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::SavedFreeEdgeBodyUnowned.kind())
            .collect::<Vec<_>>();
        if owned_after_composition {
            assert!(saved_losses.is_empty());
        } else {
            assert_eq!(saved_losses.len(), 1);
            assert_eq!(saved_losses[0].message, "2 saved free-edge bodies have no product-definition owner; their component placement is not assigned. Records: f3d:member@brep:saved-edge-body#0, f3d:member@brep:saved-edge-body#1.");
        }
        assert!(report.losses.contains(&other_loss));
    }
}

#[test]
fn a_loss_of_a_member_names_its_feature_by_the_id_of_the_merged_document() {
    use crate::loss::F3dLossCode;

    let feature = "f3d:model:feature#1";
    let mut losses = [F3dLossCode::FeatureDirectionFrameAssumed
        .note(format!("feature {feature}: the frame is assumed."))
        .with_entity(feature)
        .about("f3d:design:scope#2")];
    crate::f3z::merge::rescope_losses(
        &mut losses,
        |_| None,
        |_| Ok(None),
        |id| crate::f3z::merge::rescope_text(id, "member"),
    )
    .unwrap();
    let merged = rescope(feature, "member").unwrap();
    assert_eq!(losses[0].entity.as_deref(), Some(merged.as_str()));
    assert!(losses[0].is_about(&merged));
    assert!(losses[0].is_about("f3d:member@design:scope#2"));
}

#[test]
fn repeated_occurrence_merge_remaps_typed_graphs_disjointly() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut merged = Topology::default();
    let component = Topology {
        bodies: vec![Body::new(
            BodyId::mint("f3d:brep:entity#1").expect("identity grammar"),
            BodyKind::Solid,
        )],
        regions: vec![Region::new(
            RegionId::mint("f3d:brep:entity#2").expect("identity grammar"),
            BodyId::mint("f3d:brep:entity#1").expect("identity grammar"),
            Vec::new(),
        )],
        ..Topology::default()
    };
    for ordinal in 0..2 {
        let occurrence = format!("role/occurrence-{ordinal}");
        let map = |id: &str| rescope(id, &occurrence);
        let mut scope = MemberRewrite {
            native_text: &TextReplacements::default(),
            ctx: &ctx,
            map: &map,
        };
        merged
            .extend_rewritten(component.clone(), &mut scope)
            .expect("merge component arenas");
    }

    for ordinal in 0..2 {
        let prefix = format!("f3d:role/occurrence-{ordinal}@brep:entity#");
        assert_eq!(merged.bodies[ordinal].id.as_str(), format!("{prefix}1"));
        assert_eq!(merged.regions[ordinal].id.as_str(), format!("{prefix}2"));
        assert_eq!(merged.regions[ordinal].body.as_str(), format!("{prefix}1"));
    }
}

#[test]
fn occurrence_merge_preserves_a_body_name_that_spells_its_identity() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let source_id = "f3d:model:body#source";
    let body = Body {
        name: Some(source_id.into()),
        ..Body::new(BodyId::mint(source_id).unwrap(), BodyKind::Solid)
    };
    let map = |id: &str| rescope(id, "component-0");
    let scoped = MemberRewrite {
        native_text: &TextReplacements::default(),
        ctx: &ctx,
        map: &map,
    }
    .rewrite(body)
    .unwrap();
    assert_eq!(scoped.id.as_str(), "f3d:component-0@model:body#source");
    assert_eq!(scoped.name.as_deref(), Some(source_id));
}

#[test]
fn occurrence_merge_scopes_admitted_native_references_and_preserves_configuration_text() {
    use cadmpeg_f3d_native::records::{
        bodies::BodyVisibility,
        configuration::{DesignConfiguration, DesignConfigurationKind},
    };

    let configuration_payload = cadmpeg_core::json!({
        "raw_text": "f3d:brep:entity#3",
        "nested": {
            "f3d:brep:entity#4": "f3d:brep:entity#5",
        },
    })
    .as_object()
    .expect("object configuration payload")
    .clone();
    let configuration = DesignConfiguration::try_new(
        "Design/table.dsgcfg".into(),
        DesignConfigurationKind::Table,
        configuration_payload.clone(),
    )
    .expect("admitted configuration payload");
    let visibility =
        BodyVisibility::try_from(cadmpeg_f3d_native::records::bodies::BodyVisibilityWire {
            id: "f3d:Design/BulkStream.dat:body-visibility#3".into(),
            body: BodyId::mint("f3d:brep:entity#1").expect("identity grammar"),
            stream: "Design/BulkStream.dat".into(),
            byte_offset: 10,
            asm_body_key_offset: 20,
            asm_body_key: 3,
            entity_suffix: 1,
            browser_node_entity: 2,
            visible: true,
            display: None,
        })
        .unwrap();
    let mut component = Native::default();
    component
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "design_configurations",
            &[configuration],
        )
        .expect("store configuration");
    component
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "body_visibilities",
            &[visibility],
        )
        .expect("store typed native reference");

    let mut root = Native::default();
    extend_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut root,
        component,
        "role/occurrence-0",
    )
    .unwrap();

    let merged_visibility: Vec<BodyVisibility> =
        cadmpeg_f3d_native::native::load_body_visibilities_raw(
            root.namespace_any("f3d").expect("merged f3d namespace"),
        )
        .expect("read merged visibility arena");
    assert_eq!(
        merged_visibility[0].id(),
        "f3d:role/occurrence-0@Design/BulkStream.dat:body-visibility#3"
    );
    assert_eq!(
        merged_visibility[0].body.as_str(),
        "f3d:role/occurrence-0@brep:entity#1"
    );
    assert_eq!(merged_visibility[0].stream(), "Design/BulkStream.dat");
    assert_eq!(merged_visibility[0].browser_node_entity, 2);

    let merged_configurations: Vec<DesignConfiguration> =
        cadmpeg_f3d_native::native::load_configurations_raw(
            root.namespace_any("f3d").expect("merged f3d namespace"),
        )
        .expect("read merged configuration arena");
    assert_eq!(
        merged_configurations[0].id(),
        "f3d:role/occurrence-0@configuration:entry#Design/table.dsgcfg"
    );
    assert_eq!(
        merged_configurations[0].payload(),
        &configuration_payload,
        "configuration text and extension map keys are source payload, not identities"
    );
}

#[test]
fn occurrence_key_preserves_authored_roles() {
    assert!(cadmpeg_f3d_native::records::xref::RequiredXrefText::try_from(String::new()).is_err());
    let reference = |role: &str, ordinal: u32| XrefReference {
        id: "f3d:xref:reference#1".into(),
        ..unplaced_xref_reference(ordinal, "part.f3d", role)
    };

    assert_eq!(
        occurrence_key(&reference("ordinal-7", 7)),
        "role-ordinal-7/reference-7/occurrence-0"
    );
    assert_eq!(
        occurrence_key(&reference("role /#: value", 7)),
        "role-role%20%2F%23%3A%20value/reference-7/occurrence-0"
    );
    assert_eq!(
        occurrence_key(&reference("pin@2", 7)),
        "role-pin%402/reference-7/occurrence-0"
    );
    let key = occurrence_key(&reference("role /#: value", 7));
    cadmpeg_ir::ids::Identity::new(format!("f3d:{key}@native:record#1"))
        .expect("encoded occurrence key remains an admitted identity scope");
}

#[test]
fn shared_members_check_cycles_for_each_instance_path() {
    use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive};
    use cadmpeg_ir::codec::DecodeOptions;
    use std::io::Cursor;

    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("first.f3d", "first-role"), ("second.f3d", "second-role")],
    );
    let first = f3d_without_brep(
        "assembly-design",
        "first.f3d",
        &[("second.f3d", "child-role")],
    );
    let second = f3d_without_brep(
        "assembly-design",
        "second.f3d",
        &[("first.f3d", "child-role")],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("first.f3d", &first),
            ("second.f3d", &second),
        ],
    );
    let decoded = crate::test_support::archive_session::decode(
        &mut Cursor::new(archive),
        &DecodeOptions::default(),
    )
    .unwrap();
    // §8.1: each member is one definition, and its occurrence of the other
    // member is stated once, so the reference that closes the cycle stays
    // an External definition.
    let model = &decoded.ir().model;
    let members = model
        .product_definitions
        .iter()
        .filter(|definition| {
            matches!(
                definition.storage,
                cadmpeg_ir::products::Storage::File {
                    source: Some(_),
                    ..
                }
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 2);
    for member in &members {
        assert_eq!(member.occurrences.len(), 1, "{}", member.id);
    }
    assert_eq!(model.occurrences.len(), 4);
    let external = model
        .occurrences
        .iter()
        .filter(|occurrence| {
            model
                .product_definitions
                .iter()
                .find(|definition| definition.id == occurrence.prototype)
                .is_some_and(|definition| {
                    matches!(
                        definition.storage,
                        cadmpeg_ir::products::Storage::External(_)
                    )
                })
        })
        .count();
    assert_eq!(external, 1);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == crate::F3dLossCode::XrefCycle.kind())
            .count(),
        2
    );
}

#[test]
fn a_joint_one_placement_of_a_repeated_member_binds_names_the_others() {
    use crate::loss::F3dLossCode;
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

    let definition = cadmpeg_f3d_native::ids::member_definition_id(None, "first").unwrap();
    let part =
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:first@model:component#part").unwrap();
    let occurrence = |id: &str, prototype: &cadmpeg_ir::ids::ProductDefinitionId| {
        Occurrence::new(OccurrenceId::mint(id).unwrap(), prototype.clone(), None)
    };
    let first = occurrence("f3d:model:occurrence#first", &definition);
    let second = occurrence("f3d:model:occurrence#second", &definition);
    let child = occurrence("f3d:first@model:occurrence#child", &part);
    let other = occurrence("f3d:first@model:occurrence#other", &part);
    let joint = |name: &str, operands: [&Occurrence; 2]| {
        ScopeJoint::try_fixed(
            &format!("f3d:first@model:joint#{name}"),
            "f3d:scope#joint",
            operands.map(|operand| {
                Operand::occurrence(operand.id.clone(), "object".to_owned(), Vec::new())
            }),
        )
        .unwrap()
    };
    let mut model = Model {
        product_definitions: vec![
            ProductDefinition::new(
                definition.clone(),
                Storage::File {
                    document: cadmpeg_ir::ExternalDocument::path("first.f3d"),
                    source: Some(member_source()),
                },
            ),
            ProductDefinition::new(part.clone(), Storage::Embedded),
        ],
        occurrences: vec![first.clone(), second.clone(), child.clone(), other.clone()],
        ..Model::default()
    };
    let joints = [
        joint("bound", [&first, &child]),
        joint("inside", [&child, &other]),
    ];

    let losses = crate::f3z::merge::charge_placement_bound_joints(&model, &joints);
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(
        losses[0].code,
        F3dLossCode::AssemblyMemberJointPlacementBound.kind()
    );
    assert_eq!(
        losses[0].message,
        "assembly joint f3d:first@model:joint#bound names an operand of the root of member \
         f3d:xref:product-definition#first through placement f3d:model:occurrence#first; \
         placement(s) f3d:model:occurrence#second of that member have no corresponding joint"
    );

    model.occurrences.retain(|row| row.id != second.id);
    assert!(crate::f3z::merge::charge_placement_bound_joints(&model, &joints).is_empty());
}

#[test]
fn merged_joint_descent_selects_unique_member_children_and_retains_ambiguous_paths() {
    use crate::f3z::merge::{define_member, MemberDefinition, MergeSession};
    use crate::loss::F3dLossCode;
    use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::products::Occurrence;
    use cadmpeg_ir::report::decode::DecodeTransfer;
    use cadmpeg_ir::ExternalDocument;

    const FIRST: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const SECOND: &str = "ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const ROOT_KEY: &str = "11111111-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let root = f3d_without_brep("assembly-design", "root.f3d", &[]);
    let bytes = f3z_archive("root.f3d", &[("root.f3d", &root)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, bytes) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, bytes).unwrap();
    let session = crate::F3zSession::open_scanned(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        scan.fork(),
    )
    .unwrap();
    let archive = &session.archive;
    let reference: XrefReference = json::from_value(cadmpeg_core::json!({
        "id":"f3d:xref:reference#0", "ordinal":0, "from":"root.f3d",
        "relative_path":"member.f3d", "neutron_role":"member", "neutron_data":""
    }))
    .unwrap();
    let table = crate::xref::XrefTable {
        references: vec![reference.clone()],
        ..Default::default()
    };
    for (keys, duplicate, keyed_root, target, remaining) in [
        (
            vec![FIRST.to_ascii_uppercase(), SECOND.into(), "face".into()],
            false,
            false,
            Some("deep"),
            vec!["face"],
        ),
        (
            vec![FIRST.into(), SECOND.into()],
            true,
            false,
            None,
            vec![FIRST, SECOND],
        ),
        (vec!["missing".into()], false, false, None, vec!["missing"]),
        (
            vec![FIRST.into(), "missing".into()],
            false,
            false,
            Some("child"),
            vec!["missing"],
        ),
        (
            vec![ROOT_KEY.into(), FIRST.into(), SECOND.into()],
            false,
            true,
            Some("deep"),
            Vec::new(),
        ),
        (vec![FIRST.into()], false, true, None, vec![FIRST]),
    ] {
        let joint = |name, operand, other| {
            ScopeJoint::try_fixed(
                &format!("f3d:model:joint#{name}"),
                &format!("f3d:scope#{name}"),
                [operand, other],
            )
            .unwrap()
        };
        let mut component = cadmpeg_ir::CadIr::empty();
        component.source = Some(member_source());
        let definition = define_member(&ctx, &mut component, "member", "member.f3d").unwrap();
        let component_of = |name: &str| {
            cadmpeg_ir::ids::ProductDefinitionId::mint(format!("f3d:model:component#{name}"))
                .unwrap()
        };
        let occurrence = |name: &str, native: Option<&str>| {
            let mut occurrence = Occurrence::new(
                OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap(),
                component_of(name),
                Some(Transform::identity()),
            );
            occurrence.native_ref = native.and_then(cadmpeg_ir::native::native_record_id);
            occurrence
        };
        for name in ["root", "child", "deep", "duplicate"] {
            component
                .model
                .product_definitions
                .push(cadmpeg_ir::products::ProductDefinition::new(
                    component_of(name),
                    cadmpeg_ir::products::Storage::Embedded,
                ));
        }
        let mut owners = vec![(definition.clone(), "root")];
        let mut carriers = Vec::new();
        let root_native = "f3d:Design/BulkStream.dat:design-component-occurrence#4";
        component
            .model
            .occurrences
            .push(occurrence("root", keyed_root.then_some(root_native)));
        if keyed_root {
            carriers.push(
                DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                    id: root_native.to_owned(),
                    class_tag: "292".to_owned().try_into().unwrap(),
                    record_index: 4,
                    byte_offset: 0,
                    component_record_index: 1,
                    component_guid: FIRST.to_owned().try_into().unwrap(),
                    occurrence_guid: ROOT_KEY.to_owned().try_into().unwrap(),
                    placement: DesignComponentOccurrencePlacement::Base,
                    owner_entity: 1,
                })
                .unwrap(),
            );
        }
        for (index, name, parent, key) in [
            (1, "child", "root", FIRST),
            (2, "deep", "child", SECOND),
            (3, "duplicate", "child", SECOND),
        ] {
            if name == "duplicate" && !duplicate {
                continue;
            }
            let stream = if name == "duplicate" {
                "OtherDesign"
            } else {
                "Design"
            };
            let id = format!("f3d:{stream}/BulkStream.dat:design-component-occurrence#{index}");
            component
                .model
                .occurrences
                .push(occurrence(name, Some(&id)));
            owners.push((component_of(parent), name));
            carriers.push(
                DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                    id,
                    class_tag: "292".to_owned().try_into().unwrap(),
                    record_index: index,
                    byte_offset: 0,
                    component_record_index: 1,
                    component_guid: FIRST.to_owned().try_into().unwrap(),
                    occurrence_guid: key.to_owned().try_into().unwrap(),
                    placement: DesignComponentOccurrencePlacement::Base,
                    owner_entity: 1,
                })
                .unwrap(),
            );
        }
        let external = Operand::external(
            Some(cadmpeg_core::nonblank_literal!("other.f3d")),
            "object".to_owned(),
            keys.clone(),
        );
        let member_joint = joint(
            "member",
            Operand::root("object".to_owned(), keys.clone()),
            external.clone(),
        );
        for (owner, name) in owners {
            crate::tree::place_in(
                &mut component.model,
                &owner,
                OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap(),
            );
        }
        let member_scope = occurrence_key(&reference);
        let mut ir = merged_member_in(&ctx, component, &member_scope);
        let member = MemberDefinition {
            asset: None,
            definition: ir.model.product_definitions[0].id.clone(),
            scope: member_scope.clone(),
            occurrences: std::mem::take(&mut ir.model.occurrences),
            joints: vec![MemberRewrite {
                native_text: &TextReplacements::default(),
                ctx: &ctx,
                map: &|id: &str| rescope(id, &member_scope),
            }
            .rewrite(member_joint)
            .unwrap()],
            table: crate::xref::XrefTable::default(),
            carriers: std::collections::BTreeMap::default(),
        };
        let mut native = Native::default();
        native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(&ctx, "design_component_occurrences", &carriers)
            .unwrap();
        extend_native(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir.native,
            native,
            &member_scope,
        )
        .unwrap();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(&ctx, "xref_references", &table.references)
            .unwrap();
        let placing = cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(0, 0);
        let document = crate::xref::document_definition_id("member.f3d");
        ir.model
            .product_definitions
            .push(cadmpeg_ir::products::ProductDefinition::new(
                document.clone(),
                cadmpeg_ir::products::Storage::External(ExternalDocument::path("member.f3d")),
            ));
        let mut placing_occurrence =
            Occurrence::new(placing.clone(), document, Some(Transform::identity()));
        placing_occurrence.native_ref = cadmpeg_ir::native::native_record_id(reference.id.clone());
        ir.model.occurrences.push(placing_occurrence);
        crate::tree::place_top_level(&mut ir.model, placing.clone());
        let root_operand = Operand::root("object".to_owned(), keys.clone());
        let root_joint = joint(
            "root",
            Operand::occurrence(placing.clone(), "object".to_owned(), keys.clone()),
            root_operand.clone(),
        );
        let mut report =
            cadmpeg_ir::codec::DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, false));
        let mut instance_scopes = crate::f3z::merge::InstanceScopes::new();
        let mut decoded = std::collections::BTreeMap::new();
        let mut scene_sources = crate::scene::Sources::new();
        let mut merger = MergeSession {
            ctx: &ctx,
            scan: &scan,
            archive,
            session: &session,
            design: true,
            decoded: &mut decoded,
            stack: vec!["root.f3d".into()],
            members: std::collections::BTreeMap::from([("member.f3d".into(), member)]),
            failed: std::collections::BTreeSet::new(),
            unresolved: std::collections::BTreeSet::new(),
            external: Vec::new(),
            scene_sources: &mut scene_sources,
            poses: crate::f3z::session::MemberPoses::default(),
            operation_protected: std::collections::BTreeSet::new(),
            component_path_tables: Vec::new(),
            linked_assets: std::collections::BTreeMap::new(),
            instance_scopes: &mut instance_scopes,
            joints: vec![root_joint],
            histories: std::collections::BTreeMap::new(),
            linear_tolerances: std::collections::HashMap::new(),
            replaced: std::collections::BTreeMap::new(),
        };
        let merged = merger
            .merge(
                &mut ir,
                &mut report,
                &mut cadmpeg_ir::SourceFidelity::new(Sha256Digest::digest(b"")),
                &table,
            )
            .unwrap();
        assert_eq!(merged, 1);
        let joints = merger.joints;
        assert_eq!(joints.len(), 2);
        let scope = occurrence_key(&reference);
        let selected = target.map_or_else(
            || placing.clone(),
            |name| OccurrenceId::mint(format!("f3d:{scope}@model:occurrence#{name}")).unwrap(),
        );
        let checked_joints = if keyed_root { 1 } else { 2 };
        for joint in joints.iter().take(checked_joints) {
            let operand = &joint.connectors[0].operand;
            assert_eq!(
                operand.container,
                OperandContainer::Occurrence {
                    occurrence: selected.clone(),
                    occurrence_path: Vec::new(),
                }
            );
            assert_eq!(operand.object, "object");
            assert_eq!(operand.subelements, remaining);
        }
        assert_eq!(joints[0].connectors[1].operand, root_operand);
        assert_eq!(joints[1].connectors[1].operand, external);
        let ambiguous = report
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::AssemblyOperandDescentAmbiguous.kind())
            .count();
        assert_eq!(ambiguous, if duplicate { 2 } else { 0 });
        ir.finalize();
        let checked = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
        assert!(checked.is_ok(), "{:?}", checked.findings);
    }
}

pub(super) fn standalone_joint_model(
    keys: Vec<String>,
) -> (Model, Vec<ScopeJoint>, cadmpeg_ir::ids::OccurrenceId) {
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    let insertion = OccurrenceId::mint("f3d:model:occurrence#insertion").unwrap();
    let joint = ScopeJoint::try_fixed(
        "f3d:model:joint#standalone",
        "f3d:scope#standalone",
        [
            Operand::occurrence(
                insertion.clone(),
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_owned(),
                keys,
            ),
            Operand::root("root".to_owned(), Vec::new()),
        ],
    )
    .unwrap();
    let mut model = Model::default();
    let unresolved =
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{insertion}/unresolved")).unwrap();
    model.product_definitions = vec![ProductDefinition::new(
        unresolved.clone(),
        Storage::External(cadmpeg_ir::ExternalDocument::default()),
    )];
    model.occurrences = vec![Occurrence::new(
        insertion.clone(),
        unresolved,
        Some(Transform::identity()),
    )];
    crate::tree::place_top_level(&mut model, insertion.clone());
    (model, vec![joint], insertion)
}

#[test]
fn standalone_joint_inside_an_unmerged_document_keeps_a_nested_occurrence_path() {
    const NESTED: &str = "ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let (model, mut joints, insertion) = standalone_joint_model(vec![NESTED.into()]);
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    let children = KeyedChildren::new();
    let mut losses = Vec::new();
    crate::decode::joint_descent::rebind_joints(
        &mut crate::decode::joint_descent::JointRows {
            occurrences: &model.occurrences,
            groups: &std::collections::BTreeSet::new(),
            inserted: &std::collections::BTreeSet::new(),
            yielded: &std::collections::BTreeSet::new(),
            joints: &mut joints,
        },
        &children,
        &children,
        &complete,
        crate::decode::joint_descent::JointRebind::CompleteScopes,
        &mut losses,
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::AssemblyOperandNestedPathRetained.kind()
    );
    let operand = &joints[0].connectors[0].operand;
    assert_eq!(
        operand.container,
        OperandContainer::Occurrence {
            occurrence: insertion,
            occurrence_path: vec![NESTED.to_owned()],
        }
    );
    assert!(operand.subelements.is_empty());
}

#[test]
fn an_archive_joint_whose_path_stops_inside_an_insert_is_kept() {
    const NESTED: &str = "ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    for (merged, keyed_by_insert, kept) in [
        (
            false,
            true,
            Some(crate::loss::F3dLossCode::AssemblyOperandNestedPathRetained),
        ),
        (
            true,
            true,
            Some(crate::loss::F3dLossCode::AssemblyJointSourceBindingAssumed),
        ),
        (true, false, None),
    ] {
        let (model, mut joints, insertion) = standalone_joint_model(vec![NESTED.into()]);
        let decoded = joints.clone();
        let other =
            cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#insertion:other").unwrap();
        let mut children = KeyedChildren::new();
        if merged {
            children.insert(insertion.clone(), "another-key", &other);
        }
        let inserted = keyed_by_insert.then_some(&insertion).into_iter().collect();
        let mut losses = Vec::new();
        crate::decode::joint_descent::rebind_joints(
            &mut crate::decode::joint_descent::JointRows {
                occurrences: &model.occurrences,
                groups: &std::collections::BTreeSet::new(),
                inserted: &inserted,
                yielded: &std::collections::BTreeSet::new(),
                joints: &mut joints,
            },
            &children,
            &children,
            &complete,
            crate::decode::joint_descent::JointRebind::All,
            &mut losses,
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            kept.unwrap_or(crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved)
                .kind()
        );
        assert_eq!(joints.len(), usize::from(kept.is_some()));
        if merged && kept.is_some() {
            assert_eq!(joints, decoded);
        }
    }
}

#[test]
fn an_archive_joint_that_names_an_insert_stays_beside_an_unread_path() {
    use crate::decode::joint_descent::{rebind_joints, JointRebind, JointRows};
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    for (keyed_by_insert, in_group) in [(true, false), (false, false), (true, true)] {
        let groups = in_group.then(|| "f3d:scope#standalone".to_owned());
        let groups = groups.into_iter().collect();
        let (mut model, mut joints, insertion) = standalone_joint_model(Vec::new());
        let id = |name: &str| {
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap()
        };
        let (local, child) = (id("local"), id("local:child"));
        let mut placed = model.occurrences[0].clone();
        placed.id = local.clone();
        model.occurrences.push(placed);
        joints[0].connectors[1].operand = Operand::occurrence(
            local.clone(),
            "local-key".to_owned(),
            vec!["unread-key".to_owned()],
        );
        let decoded = joints.clone();
        let mut children = KeyedChildren::new();
        children.insert(local, "another-key", &child);
        let inserted = keyed_by_insert.then_some(&insertion).into_iter().collect();
        let mut losses = Vec::new();
        rebind_joints(
            &mut JointRows {
                occurrences: &model.occurrences,
                groups: &groups,
                inserted: &inserted,
                yielded: &std::collections::BTreeSet::new(),
                joints: &mut joints,
            },
            &children,
            &children,
            &complete,
            JointRebind::All,
            &mut losses,
        );
        let code = if keyed_by_insert && !in_group {
            assert_eq!(joints, decoded);
            crate::loss::F3dLossCode::AssemblyJointSourceBindingAssumed
        } else {
            assert!(joints.is_empty());
            crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved
        };
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, code.kind());
    }
}

#[test]
fn complete_joint_descent_consumes_occurrence_keys_in_each_insertion() {
    use cadmpeg_ir::ids::OccurrenceId;
    const FIRST: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const SECOND: &str = "ffffffff-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let id = |key: &str| OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap();
    let roots = [id("insertion-a"), id("insertion-b")];
    let middles = [id("child-a"), id("child-b")];
    let leaves = [id("leaf-a"), id("leaf-b")];
    let mut children = KeyedChildren::new();
    for (parents, key, below) in [(&roots, FIRST, &middles), (&middles, SECOND, &leaves)] {
        for (parent, child) in parents.iter().zip(below) {
            children.insert(parent.clone(), key, child);
        }
    }
    let instances = roots
        .iter()
        .chain(&middles)
        .chain(&leaves)
        .collect::<std::collections::BTreeSet<_>>();
    for insertion in 0..2 {
        let make_joint = |keys: Vec<String>| {
            ScopeJoint::try_fixed(
                "f3d:model:joint#descent",
                "f3d:scope#descent",
                [
                    Operand::occurrence(roots[insertion].clone(), FIRST.to_owned(), keys),
                    Operand::root("root".to_owned(), Vec::new()),
                ],
            )
            .unwrap()
        };
        let mut joint = make_joint(vec![FIRST.to_ascii_uppercase(), SECOND.to_owned()]);
        let mut losses = Vec::new();
        assert!(crate::decode::joint_descent::retain_complete_joint(
            &mut joint,
            &children,
            &instances,
            (&std::collections::BTreeSet::new(), false),
            crate::decode::joint_descent::JointRebind::All,
            &mut losses
        ));
        let operand = &joint.connectors[0].operand;
        assert_eq!(
            operand.container,
            OperandContainer::Occurrence {
                occurrence: leaves[insertion].clone(),
                occurrence_path: Vec::new()
            }
        );
        assert!(operand.subelements.is_empty());
        assert!(joint
            .connectors
            .iter()
            .all(|connector| connector.frame == Transform::identity()));
        assert!(losses.is_empty());
        let mut external = make_joint(Vec::new());
        external.connectors[0].operand = Operand::external(None, FIRST.to_owned(), Vec::new());
        let mut losses = Vec::new();
        assert!(!crate::decode::joint_descent::retain_complete_joint(
            &mut external,
            &children,
            &instances,
            (&std::collections::BTreeSet::new(), false),
            crate::decode::joint_descent::JointRebind::All,
            &mut losses
        ));
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved.kind()
        );
        let mut absent = make_joint(Vec::new());
        absent.connectors[0].operand.container = OperandContainer::Occurrence {
            occurrence: id("absent"),
            occurrence_path: Vec::new(),
        };
        absent.connectors[1].operand = Operand::external(
            Some(cadmpeg_core::nonblank_literal!(
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
            )),
            SECOND.to_owned(),
            Vec::new(),
        );
        let mut losses = Vec::new();
        assert!(!crate::decode::joint_descent::retain_complete_joint(
            &mut absent,
            &children,
            &instances,
            (&std::collections::BTreeSet::new(), false),
            crate::decode::joint_descent::JointRebind::All,
            &mut losses
        ));
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved.kind()
        );
        for (keys, ambiguous) in [
            (vec![FIRST.to_owned(), "missing".to_owned()], false),
            (vec![FIRST.to_owned(), SECOND.to_owned()], true),
        ] {
            let mut invalid = make_joint(keys);
            let mut missing = children.clone();
            if ambiguous {
                missing.insert(middles[insertion].clone(), SECOND, &leaves[1 - insertion]);
            }
            let mut losses = Vec::new();
            assert!(!crate::decode::joint_descent::retain_complete_joint(
                &mut invalid,
                &missing,
                &instances,
                (&std::collections::BTreeSet::new(), false),
                crate::decode::joint_descent::JointRebind::All,
                &mut losses
            ));
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved.kind()
            );
        }
    }
}

#[test]
fn qualified_external_joint_binds_without_changing_source_operands() {
    let (model, mut joints, _) = standalone_joint_model(Vec::new());
    for (ordinal, connector) in joints[0].connectors.iter_mut().enumerate() {
        connector.operand = Operand::external(
            Some(cadmpeg_core::nonblank_literal!(
                "11111111-2222-3333-4444-555555555555"
            )),
            format!("source-occurrence-{ordinal}"),
            vec!["nested-source-occurrence".into()],
        );
    }
    let decoded = joints.clone();
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    let children = KeyedChildren::new();
    for mode in [
        crate::decode::joint_descent::JointRebind::CompleteScopes,
        crate::decode::joint_descent::JointRebind::All,
    ] {
        let model = model.clone();
        let mut joints = joints.clone();
        let mut losses = Vec::new();
        crate::decode::joint_descent::rebind_joints(
            &mut crate::decode::joint_descent::JointRows {
                occurrences: &model.occurrences,
                groups: &std::collections::BTreeSet::new(),
                inserted: &std::collections::BTreeSet::new(),
                yielded: &std::collections::BTreeSet::new(),
                joints: &mut joints,
            },
            &children,
            &children,
            &complete,
            mode,
            &mut losses,
        );
        assert_eq!(joints, decoded);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::AssemblyJointSourceBindingAssumed.kind()
        );
    }
}
