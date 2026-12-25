// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::report::loss::LossNote;

#[test]
fn a_member_design_without_a_scope_is_held_by_the_nearest_member_that_places_it() {
    const OUTER: &str = "outer.f3d@";
    let definitions = [
        definition(
            "f3d:xref:product-definition#outer.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:outer.f3d@xref:product-definition#inner.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:inner.f3d@xref:product-definition#deep.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:deep.f3d@model:component#c",
            Storage::Embedded,
            &["f3d:deep.f3d@brep:entity#1"],
        ),
    ];
    let placers = crate::design_v11::Placers::new(&definitions);
    let scopes = BTreeMap::from([(String::new(), 0_u8), (OUTER.to_owned(), 0)]);
    assert_eq!(crate::design_v11::host(&scopes, &placers, OUTER), OUTER);
    assert_eq!(
        crate::design_v11::host(&scopes, &placers, "inner.f3d@"),
        OUTER
    );
    assert_eq!(
        crate::design_v11::host(&scopes, &placers, "deep.f3d@"),
        OUTER
    );
    assert_eq!(crate::design_v11::host(&scopes, &placers, "stray.f3d@"), "");
    assert_eq!(
        crate::design_v11::host(&BTreeMap::<String, u8>::new(), &placers, "deep.f3d@"),
        ""
    );

    let scopes = BTreeMap::from([
        (String::new(), (crate::tree::file_root_id(), ())),
        (
            OUTER.to_owned(),
            (
                ProductDefinitionId::mint("f3d:xref:product-definition#outer.f3d").unwrap(),
                (),
            ),
        ),
    ]);
    let spans = validator_spans(
        &definitions,
        &scopes,
        &[
            (
                "f3d:xref:product-definition#outer.f3d",
                "f3d:outer.f3d@xref:product-definition#inner.f3d",
            ),
            (
                "f3d:outer.f3d@xref:product-definition#inner.f3d",
                "f3d:inner.f3d@xref:product-definition#deep.f3d",
            ),
            (
                "f3d:inner.f3d@xref:product-definition#deep.f3d",
                "f3d:deep.f3d@model:component#c",
            ),
        ],
    );
    assert!(spans[OUTER]
        .bodies
        .contains(&BodyId::mint("f3d:deep.f3d@brep:entity#1").unwrap()));
}

#[test]
fn a_file_stored_member_without_a_scope_is_spanned_by_no_scope() {
    let file =
        ProductDefinition::root(crate::tree::file_root_id(), ExternalDocument::default()).storage;
    assert!(matches!(file, Storage::File { .. }));
    let definitions = [
        definition("f3d:xref:product-definition#member.f3d", file.clone(), &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
        definition(
            "f3d:xref:product-definition#loose.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:loose.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:loose.f3d@brep:entity#1"],
        ),
    ];
    let scopes = BTreeMap::from([(String::new(), (crate::tree::file_root_id(), ()))]);
    let mut definitions = definitions.to_vec();
    definitions.push(file_definition(crate::tree::file_root_id().as_str()));
    let spans = validator_spans(&definitions, &scopes, &[]);
    let root = &spans[""];
    assert!(!root
        .bodies
        .contains(&BodyId::mint("f3d:member.f3d@brep:entity#1").unwrap()));
    assert!(!root
        .bodies
        .contains(&BodyId::mint("f3d:loose.f3d@brep:entity#1").unwrap()));
    assert_eq!(spans.len(), 1);
}

fn sketch_feature(id: &str) -> cadmpeg_ir::design::feature::Feature {
    cadmpeg_ir::design::feature::Feature {
        id: FeatureId::mint(id).unwrap(),
        name: None,
        suppressed: None,
        definition: cadmpeg_ir::design::feature::FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Sketch),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
        unstated: None,
    }
}

/// The scope `definition` of the stream prefix `prefix`, which holds
/// `features` as sketch features.
fn held_scopes(
    prefix: &str,
    definition: ProductDefinitionId,
    features: Vec<cadmpeg_ir::design::feature::Feature>,
) -> BTreeMap<String, (ProductDefinitionId, super::super::timeline::Projected)> {
    let mut projected = super::super::timeline::Projected::default();
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch::hold(
            ctx,
            prefix,
            features,
            &[],
            (&HashMap::default(), &HashMap::default()),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    BTreeMap::from([(prefix.to_owned(), (definition, projected))])
}

/// A group of timeline items holds the same items after a sketch owner that
/// the timeline does not list takes its place in the order, and after the
/// modeling features leave an assembly.
#[test]
fn a_timeline_folder_holds_its_items_after_members_enter_and_leave() {
    use cadmpeg_ir::design::container::Folder;

    let feature = |name: &str| sketch_feature(&format!("f3d:model:feature#{name}"));
    let mut joint = feature("joint");
    joint.definition.operation =
        FeatureOperation::RigidGroup(Box::new(cadmpeg_ir::design::ops::assembly::RigidGroup {
            members: BTreeSet::new(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
    let features = vec![feature("a"), feature("b"), joint, feature("c")];
    let member = |name: &str| Member::Feature(feature(name).id);
    let mut projected = super::super::timeline::Projected {
        containers: vec![Container::Ordered {
            id: ContainerId::mint("f3d:model:container#timeline").unwrap(),
            name: None,
            kind: OrderedKind::Timeline,
            members: ["a", "b", "joint", "c"].map(member).to_vec(),
            folders: vec![Folder {
                name: Some("group".to_owned()),
                first: 1,
                last: 2,
            }],
            rollback: Some(Rollback::End),
            placement: None,
        }],
        features,
        ..Default::default()
    };
    let held = |projected: &super::super::timeline::Projected| {
        let Container::Ordered {
            members, folders, ..
        } = &projected.containers[0]
        else {
            panic!("the timeline is ordered");
        };
        let run = |folder: &Folder| {
            members[folder.first.try_into().unwrap()..=folder.last.try_into().unwrap()].to_vec()
        };
        folders.iter().map(run).collect::<Vec<_>>()
    };
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch::hold(
            ctx,
            "",
            vec![feature("unlisted")],
            &[],
            (&HashMap::default(), &HashMap::default()),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    assert_eq!(held(&projected), [vec![member("b"), member("joint")]]);
    assert!(projected.retain_assembly());
    assert_eq!(held(&projected), [vec![member("joint")]]);
}

/// The validator spans of `scopes` over the product definitions of `ir`,
/// restricted to the groups that place their bodies, and the losses.
fn restricted_spans(
    ir: &cadmpeg_ir::CadIr,
    scopes: &BTreeMap<String, (ProductDefinitionId, super::super::timeline::Projected)>,
) -> (BTreeMap<String, super::super::Span>, Vec<LossNote>) {
    let mut spans = validator_spans(&ir.model.product_definitions, scopes, &[]);
    let mut losses = Vec::new();
    super::super::restrict_group_spans(
        ir,
        &super::super::Placers::new(&ir.model.product_definitions),
        &HashMap::new(),
        scopes,
        &mut spans,
        &mut losses,
    );
    (spans, losses)
}

#[test]
fn a_group_scope_excludes_unreachable_member_bodies() {
    let member = "f3d:xref:product-definition#member.f3d";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions = vec![
        definition(member, Storage::Embedded, &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
    ];
    let scopes = held_scopes(
        "member.f3d@",
        ProductDefinitionId::mint(member).unwrap(),
        vec![sketch_feature("f3d:member.f3d@model:feature#sketch")],
    );
    let (spans, losses) = restricted_spans(&ir, &scopes);
    assert_eq!(scopes.len(), 1);
    assert!(spans["member.f3d@"].bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::DesignScopeBodyUnspanned.kind()
    );
    assert_eq!(ir.model.product_definitions[1].bodies.len(), 1);
}

#[test]
fn a_group_scope_with_its_own_bodies_is_retained() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions = vec![definition(
        root.as_str(),
        Storage::Embedded,
        &["f3d:brep:entity#1"],
    )];
    let scopes = held_scopes("", root, Vec::new());
    let (spans, losses) = restricted_spans(&ir, &scopes);
    assert_eq!(scopes.len(), 1);
    assert!(losses.is_empty());
    assert!(spans[""]
        .bodies
        .contains(&BodyId::mint("f3d:brep:entity#1").unwrap()));
}

#[test]
fn a_root_group_excludes_unplaced_member_bodies() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions = vec![
        definition(root.as_str(), Storage::Embedded, &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
    ];
    let scopes = held_scopes("", root, vec![sketch_feature("f3d:model:feature#sketch")]);
    let (spans, losses) = restricted_spans(&ir, &scopes);
    assert!(spans[""].bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::DesignScopeBodyUnspanned.kind()
    );
    assert_eq!(ir.model.product_definitions[1].bodies.len(), 1);
}

/// The root component of an archive member folds into the definition that
/// stands for the member, and its scopes keep the id of the component.
#[test]
fn a_feature_of_a_folded_root_component_belongs_to_the_definition_of_its_member() {
    let member = "f3d:xref:product-definition#outer.f3d";
    let part = "f3d:outer.f3d@model:component#part";
    let definitions =
        [member, part].map(|definition_id| definition(definition_id, Storage::Embedded, &[]));
    let owner = |owner| {
        let stream = "f3d:outer.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut scope = scope(stream, DesignFeatureKind::Extrude, 10);
        scope.product_owner = Some(owner);
        crate::design_v11::owning_definition(&definitions, &[], &scope)
    };
    let component = |id: &str| {
        crate::records::feature::owner::DesignScopeOwner::Component(
            ProductDefinitionId::mint(id).unwrap(),
        )
    };
    let id = |id: &str| ProductDefinitionId::mint(id).ok();
    assert_eq!(owner(component(part)), id(part));
    assert_eq!(
        owner(component("f3d:outer.f3d@model:component#root")),
        id(member)
    );
    assert_eq!(
        owner(crate::records::feature::owner::DesignScopeOwner::Document),
        id(member)
    );
}

/// The document owns the features of the root component without a definition in a
/// stream that binds a naming space, and they name the root definition where the
/// scope spans another one. The document of a stream that binds none gives its
/// features no component, and neither does a scope without an owner.
#[test]
fn a_feature_of_the_document_names_the_root_definition() {
    let root = crate::tree::file_root_id();
    let part = "f3d:model:component#part";
    let space = |record: u64| crate::records::recipes::DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: format!("11111111-1111-1111-1111-{record:012}")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: None,
    };
    let document = Some(crate::records::feature::owner::DesignScopeOwner::Document);
    for (spaces, product_owner, expected) in [
        (vec![space(3)], document.clone(), Some(root.clone())),
        (vec![space(3)], None, None),
        (
            vec![space(3), space(7)],
            document.clone(),
            Some(root.clone()),
        ),
        (Vec::new(), document, None),
    ] {
        let mut file = file_definition(root.as_str());
        let occurrence = cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#part").unwrap();
        file.occurrences.push(occurrence.clone());
        let (mut ir, _, mut owners) = component_document(
            root.as_str(),
            vec![file, definition(part, Storage::Embedded, &[])],
            &[("10", root.as_str())],
        );
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occurrence,
                ProductDefinitionId::mint(part).unwrap(),
                None,
            ));
        let mut stated = scope(STREAM, DesignFeatureKind::Extrude, 10);
        stated.product_owner = product_owner;
        let owner =
            crate::design_v11::owning_definition(&ir.model.product_definitions, &spaces, &stated);
        assert_eq!(owner, expected);
        let id = ir.design.features[0].id.clone();
        owners.clear();
        owners.extend(owner.map(|owner| (id, owner)));
        let projected = crate::design_v11::timeline::Projected {
            features: std::mem::take(&mut ir.design.features),
            containers: std::mem::take(&mut ir.design.containers),
            ..Default::default()
        };
        ir.design.scopes.clear();
        let mut scopes = BTreeMap::from([(String::new(), (root.clone(), projected))]);
        let mut losses = Vec::new();
        crate::design_v11::settle_projected_components(
            &mut ir,
            &mut scopes,
            &owners,
            &BTreeSet::new(),
            &mut losses,
        );
        assert_eq!(scopes[""].1.features[0].component, expected);
        assert!(losses.is_empty());
    }
}

#[test]
fn settled_root_spans_cross_a_member_file_only_when_it_holds_several_definitions() {
    let root = crate::tree::file_root_id();
    let member = "f3d:xref:product-definition#member.f3d";
    let part = "f3d:member.f3d@model:component#part";
    let body = BodyId::mint("f3d:member.f3d@brep:entity#1").unwrap();
    for several in [false, true] {
        let features = if several {
            vec![("part", part)]
        } else {
            vec![("root", root.as_str())]
        };
        let (mut ir, _, owners) = component_document(
            root.as_str(),
            vec![
                file_definition(root.as_str()),
                file_definition(member),
                definition(part, Storage::Embedded, &[body.as_str()]),
            ],
            &features,
        );
        for (index, (owner, prototype)) in [(root.as_str(), member), (member, part)]
            .into_iter()
            .enumerate()
        {
            let id = cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{index}"))
                .unwrap();
            ir.model
                .product_definitions
                .iter_mut()
                .find(|definition| definition.id.as_str() == owner)
                .unwrap()
                .occurrences
                .push(id.clone());
            ir.model
                .occurrences
                .push(cadmpeg_ir::products::Occurrence::new(
                    id,
                    ProductDefinitionId::mint(prototype).unwrap(),
                    None,
                ));
        }
        let projected = crate::design_v11::timeline::Projected {
            features: std::mem::take(&mut ir.design.features),
            containers: std::mem::take(&mut ir.design.containers),
            ..Default::default()
        };
        ir.design.scopes.clear();
        let mut scopes = BTreeMap::from([(String::new(), (root.clone(), projected))]);
        let spanned = crate::design_v11::settle_projected_components(
            &mut ir,
            &mut scopes,
            &owners,
            &BTreeSet::new(),
            &mut Vec::new(),
        );
        let spans = crate::design_v11::span(&ir.model.product_definitions, &spanned, &scopes);
        assert_eq!(
            spans[""]
                .definitions
                .contains(&ProductDefinitionId::mint(part).unwrap()),
            several
        );
        assert_eq!(
            spans[""]
                .definitions
                .contains(&ProductDefinitionId::mint(member).unwrap()),
            several
        );
        assert_eq!(spans[""].bodies.contains(&body), several);
        ir.design.features = std::mem::take(&mut scopes.get_mut("").unwrap().1.features);
        ir.design.containers = std::mem::take(&mut scopes.get_mut("").unwrap().1.containers);
        let (document, _, _) = component_document(root.as_str(), Vec::new(), &[]);
        ir.design.scopes = document.design.scopes;
        assert_eq!(spanned, ir.spanned_definitions_of_scopes());
    }
}
