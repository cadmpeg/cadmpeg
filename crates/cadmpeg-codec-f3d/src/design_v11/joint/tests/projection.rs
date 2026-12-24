// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_member_root_connector_stays_in_the_member_when_the_legacy_pair_places_it() {
    let parent = definition("root");
    let member = crate::ids::member_definition_id(None, "member").unwrap();
    let part = definition("part-b");
    let mut outer = ProductDefinition::new(
        parent.clone(),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    outer.occurrences = vec![occurrence("m")];
    let mut inner = ProductDefinition::new(member.clone(), Storage::Embedded);
    inner.occurrences = vec![occurrence("b")];
    let definitions = [
        outer,
        inner,
        ProductDefinition::new(part.clone(), Storage::Embedded),
    ];
    let occurrences = [
        Occurrence::new(occurrence("m"), member.clone(), None),
        Occurrence::new(occurrence("b"), part, None),
    ];
    for root_object in ["root-object", "f3d:model:feature#member-origin"] {
        let mut pair = joint(
            "member-pair",
            106,
            fixed(),
            [
                connector(
                    Operand::occurrence(
                        occurrence("m"),
                        root_object.to_owned(),
                        if root_object == "root-object" {
                            vec!["stored-key".into()]
                        } else {
                            Vec::new()
                        },
                    ),
                    STORED,
                ),
                connector(on("b"), STORED),
            ],
        );
        pair.scope = crate::ids::qualify(&scope(106), "member").unwrap();
        pair.connectors[0].member_root = Some(member.clone());
        let mut datum_feature = design(
            "member-origin",
            FeatureOperation::unresolved(OperationFamily::Joint),
        );
        datum_feature.id = crate::ids::qualify(datum_feature.id.as_str(), "member")
            .and_then(|id| FeatureId::mint(id).ok())
            .unwrap();
        let mut features = [datum_feature, unresolved("member-pair", &pair)];
        let joints = [pair];
        let inputs = Inputs::new(
            &joints,
            HashMap::new(),
            Places::new(&definitions, &occurrences, &OperandKeys::new(&[], &[], &[])),
        );
        let mut losses = Vec::new();
        let components = features
            .iter()
            .map(|feature| feature.component.clone())
            .collect::<Vec<_>>();
        project(&mut features, &member, &inputs, &mut losses);
        assert!(losses.is_empty(), "{losses:?}");
        assert!(features
            .iter()
            .zip(&components)
            .all(|(feature, component)| feature.component == *component));
        let [root, peer] = &the_joint(&features[1]).connectors;
        let root = construction(root);
        assert_eq!(
            root.resolved
                .as_ref()
                .unwrap()
                .origin
                .coordinates()
                .map(FiniteReal::get),
            [1.0, 2.0, 3.0]
        );
        let root = only_pick(root);
        assert_eq!(root.context, None);
        if root_object == "root-object" {
            assert_eq!(root.target, PickTarget::Native { within: None });
            assert_eq!(root.native, native_name(["root-object", "stored-key"]));
        } else {
            assert_eq!(
                root.target,
                PickTarget::Datum {
                    feature: features[0].id.clone(),
                    part: None
                }
            );
        }
        assert_eq!(
            only_pick(construction(peer)).context,
            Some(PickContext::Occurrence(path(&["b"])))
        );
    }
}

#[test]
fn a_group_keeps_the_decoded_locator_when_legacy_descent_refuses_its_residual_key() {
    use crate::design::assembly::project_assembly_joints_with_paths;
    use crate::design::components::{paths::LocalOccurrencePaths, ComponentInserts};
    use crate::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
        DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
        TYPED_OCCURRENCE_PATH_TYPE_GUID,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };

    let keys = [
        CARRIED,
        "aaaaaaaa-1111-4111-8111-111111111111",
        "bbbbbbbb-2222-4222-8222-222222222222",
        "cccccccc-3333-4333-8333-333333333333",
    ];
    let qualifier = |locator: u32, keys: &[&str]| {
        let class = |tag: &str| tag.to_owned().try_into().unwrap();
        let link = DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: locator,
            locator_class_tag: class("337"),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: locator + 3,
            wrapper_reference_offset: 0,
            wrapper_class_tag: class("341"),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        };
        let path = DesignAssemblyOperandPath::try_new_typed(
            link,
            locator + 1,
            class("384"),
            Some(
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
            ),
            100,
            keys.iter()
                .zip([200, 276])
                .map(|(key, offset)| Located {
                    value: key.to_string().try_into().unwrap(),
                    offset,
                })
                .collect(),
            (0..4)
                .map(|ordinal| Located {
                    value: "22222222-2222-4222-8222-222222222222"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: 350 + ordinal,
                })
                .collect(),
        )
        .unwrap();
        assert_eq!(path.two_keys_in_one_typed_record(), keys.len() == 2);
        DesignAssemblyOperandQualifier::OccurrencePath { path }
    };
    let frame = |index, x_cm| {
        let mut rows = Transform::identity().rows();
        rows[0][3] = x_cm;
        DesignAssemblyOperandFrame {
            reference_record_index: index,
            reference_offset: 0,
            transform: rows.try_into().unwrap(),
            transform_offset: 0,
        }
    };
    let scope_id = scope(109);
    let mut native = DesignParameterScope::empty(&scope_id, DesignFeatureKind::Assemble, 109);
    native
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 268);
            draft.reference_count_offset = 164;
            draft.feature_ordinal_offset = 192;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            let alignment = DesignAssemblyAlignment::try_new(
                0.0,
                [0.0; 3],
                Vec::new(),
                Some(DesignAssemblyAlignmentForm::qualified(
                    [frame(30, 0.0), frame(40, 0.0)],
                    [qualifier(30, &[keys[0]]), qualifier(40, &[keys[1]])],
                )),
            )
            .unwrap()
            .with_additional_members(vec![
                DesignQualifiedAssemblyOperand {
                    qualifier: qualifier(50, &[keys[0], keys[2]]),
                    frame: frame(50, 1.25),
                },
                DesignQualifiedAssemblyOperand {
                    qualifier: qualifier(60, &[keys[3]]),
                    frame: frame(60, 0.0),
                },
            ])
            .unwrap();
            draft.payload = DesignScopePayload::AsBuilt(Some(alignment));
        })
        .unwrap();
    assert!(crate::design::assembly::rigid_as_built_scope(&native));

    let mut second = carrier();
    second.id = format!("{STREAM}:design-component-occurrence#41");
    second.record_index = 41;
    second.occurrence_guid = keys[1].to_owned().try_into().unwrap();
    let mut third = carrier();
    third.id = format!("{STREAM}:design-component-occurrence#42");
    third.record_index = 42;
    third.occurrence_guid = keys[3].to_owned().try_into().unwrap();
    let carriers = [carrier(), second, third];
    let mut model = Model::new();
    model.occurrences[0].native_ref = cadmpeg_ir::native::native_record_id(carriers[0].id.clone());
    model.occurrences[1].native_ref = cadmpeg_ir::native::native_record_id(carriers[1].id.clone());
    model.occurrences[2].native_ref = cadmpeg_ir::native::native_record_id(carriers[2].id.clone());
    model.definitions[0].occurrences.push(occurrence("c"));
    model.definitions[1].occurrences.clear();
    let scopes = [native];
    let local = LocalOccurrencePaths::new(&carriers, &[], &[], &model.occurrences, &scopes);
    let Some((first, consumed)) = local.resolve(STREAM, &[keys[0].to_owned(), keys[2].to_owned()])
    else {
        panic!("the first member is local")
    };
    assert_eq!(first, occurrence("a"));
    assert_eq!(consumed, 1);
    assert!(local.refuses_residual_keys(STREAM, &first, true));
    let legacy_group = project_assembly_joints_with_paths(
        &scopes,
        &carriers,
        &ComponentInserts::default(),
        &[],
        &local,
        &[],
    );
    let [pair, later] = legacy_group.joints.as_slice() else {
        panic!(
            "the leading pair and the last member survive: {:?}",
            legacy_group.losses
        )
    };
    assert_eq!(
        later.id,
        crate::record_ids::neutral_assembly_group_joint_id(&scopes[0], 3)
    );
    assert!(legacy_group
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::AssemblyJointUnprojected.kind()));
    let mut features = [unresolved("partial-group", pair)];
    let inputs = Inputs::new(
        &legacy_group.joints,
        HashMap::from([(
            scope_id.as_str(),
            Source {
                group: true,
                additional_members: &scopes[0].assembly_alignment().unwrap().additional_members,
                ..Source::default()
            },
        )]),
        Places::new(
            &model.definitions,
            &model.occurrences,
            &OperandKeys::new(&carriers, &[], &scopes),
        ),
    );
    let mut losses = Vec::new();
    project(&mut features, &definition("root"), &inputs, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
    let FeatureOperation::RigidGroup(group) = &features[0].definition.operation else {
        panic!("a rigid group")
    };
    assert_eq!(
        group.members,
        [path(&["a"]), path(&["b"]), path(&["c"])].into()
    );
    let listing = format!("{}/{}", keys[0], keys[2]);
    for (key, expected) in [
        ("unresolved_member.2", listing.clone()),
        (
            "locator.2",
            format!("{listing}: 1 0 0 12.5 0 1 0 0 0 0 1 0"),
        ),
        (
            "locator.3",
            format!("{}: 1 0 0 0 0 1 0 0 0 0 1 0", steps(&path(&["c"]))),
        ),
    ] {
        assert_eq!(
            group.native_options.get(&codec_name(key).unwrap()),
            Some(&NativeOption::Text(Dimension::Literal(
                NonBlankString::new(expected).unwrap()
            )))
        );
    }
}

/// The members and the native options of the rigid group that `connectors`
/// state in `owner`.
fn group_of(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    owner: &ProductDefinitionId,
    connectors: [Connector; 2],
) -> cadmpeg_ir::design::ops::assembly::RigidGroup {
    owned_group(definitions, occurrences, owner, None, connectors)
}

/// [`group_of`], where the scope record states `stated` as the owner of the
/// group.
fn owned_group(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    owner: &ProductDefinitionId,
    stated: Option<&ProductDefinitionId>,
    connectors: [Connector; 2],
) -> cadmpeg_ir::design::ops::assembly::RigidGroup {
    let group = joint("shared-group", 107, fixed(), connectors);
    let mut features = [unresolved("shared-group", &group)];
    let scope = group.scope.clone();
    let joints = [group];
    let inputs = Inputs::new(
        &joints,
        HashMap::from([(
            scope.as_str(),
            Source {
                group: true,
                owner: stated,
                ..Source::default()
            },
        )]),
        Places::new(definitions, occurrences, &OperandKeys::new(&[], &[], &[])),
    );
    let mut losses = Vec::new();
    project(&mut features, owner, &inputs, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
    let [feature] = features;
    let FeatureOperation::RigidGroup(group) = feature.definition.operation else {
        panic!("a rigid group: {:?}", feature.definition.operation)
    };
    *group
}

/// A root that places the linked design `linked` as `m1` and as `m2`. The
/// linked design places `x` and `y`.
fn linked_twice() -> (Vec<ProductDefinition>, Vec<Occurrence>) {
    let mut root = ProductDefinition::new(definition("root"), Storage::Embedded);
    root.occurrences = vec![occurrence("m1"), occurrence("m2")];
    let mut linked = ProductDefinition::new(definition("linked"), Storage::Embedded);
    linked.occurrences = vec![occurrence("x"), occurrence("y")];
    (
        vec![
            root,
            linked,
            ProductDefinition::new(definition("part"), Storage::Embedded),
        ],
        vec![
            Occurrence::new(occurrence("m1"), definition("linked"), None),
            Occurrence::new(occurrence("m2"), definition("linked"), None),
            Occurrence::new(occurrence("x"), definition("part"), None),
            Occurrence::new(occurrence("y"), definition("part"), None),
        ],
    )
}

fn below(host: &str, keys: &[&str]) -> Connector {
    connector(
        Operand::occurrence(
            occurrence(host),
            format!("{host}-origin"),
            keys.iter().map(|key| (*key).to_owned()).collect(),
        ),
        STORED,
    )
}

#[test]
fn a_group_member_in_a_design_placed_twice_keeps_the_placement_its_path_names() {
    let (definitions, occurrences) = linked_twice();
    let group = group_of(
        &definitions,
        &occurrences,
        &definition("root"),
        [below("m1", &["x"]), below("m2", &["x"])],
    );
    assert_eq!(
        group.members,
        [path(&["m1", "x"]), path(&["m2", "x"])].into()
    );
    assert!(!group
        .native_options
        .keys()
        .any(|name| name.to_string().contains("unresolved_member")));
}

#[test]
fn a_group_of_a_linked_design_starts_its_member_paths_in_that_design() {
    let (definitions, occurrences) = linked_twice();
    let mut own_root = connector(
        Operand::occurrence(occurrence("m1"), ZERO_GUID.to_owned(), Vec::new()),
        STORED,
    );
    own_root.member_root = Some(definition("linked"));
    let group = group_of(
        &definitions,
        &occurrences,
        &definition("linked"),
        [own_root, below("m1", &["y"])],
    );
    assert_eq!(group.members, [path(&[]), path(&["y"])].into());
}

/// The linked design of [`linked_twice`], which also places the component
/// `sub` as `s`.
fn linked_with_component() -> (Vec<ProductDefinition>, Vec<Occurrence>) {
    let (mut definitions, mut occurrences) = linked_twice();
    definitions[1].occurrences.push(occurrence("s"));
    definitions.push(ProductDefinition::new(definition("sub"), Storage::Embedded));
    occurrences.push(Occurrence::new(occurrence("s"), definition("sub"), None));
    (definitions, occurrences)
}

/// The connector on the root of the linked design that `m1` places.
fn linked_root() -> Connector {
    let mut root = connector(
        Operand::occurrence(occurrence("m1"), ZERO_GUID.to_owned(), Vec::new()),
        STORED,
    );
    root.member_root = Some(definition("linked"));
    root
}

#[test]
fn a_group_owned_by_a_component_of_a_linked_design_names_that_component() {
    let (definitions, occurrences) = linked_with_component();
    let sub = definition("sub");
    for (owner, stated, first, second) in [
        ("linked", Some(&sub), path(&["s"]), path(&["y"])),
        ("root", Some(&sub), path(&["m1", "s"]), path(&["m1", "y"])),
        ("linked", None, path(&[]), path(&["y"])),
        ("root", None, path(&["m1"]), path(&["m1", "y"])),
    ] {
        let group = owned_group(
            &definitions,
            &occurrences,
            &definition(owner),
            stated,
            [linked_root(), below("m1", &["y"])],
        );
        assert_eq!(group.members, [first, second].into(), "{owner} {stated:?}");
    }
}

#[test]
fn a_joint_owned_by_a_component_of_a_linked_design_picks_in_that_component() {
    let (definitions, occurrences) = linked_with_component();
    let sub = definition("sub");
    for (stated, context) in [
        (Some(&sub), Some(PickContext::Occurrence(path(&["s"])))),
        (None, None),
    ] {
        let stored = joint(
            "linked-joint",
            108,
            fixed(),
            [linked_root(), connector(on("y"), STORED)],
        );
        let mut features = [unresolved("linked-joint", &stored)];
        let scope = stored.scope.clone();
        let joints = [stored];
        let inputs = Inputs::new(
            &joints,
            HashMap::from([(
                scope.as_str(),
                Source {
                    owner: stated,
                    ..Source::default()
                },
            )]),
            Places::new(&definitions, &occurrences, &OperandKeys::new(&[], &[], &[])),
        );
        let mut losses = Vec::new();
        project(&mut features, &definition("linked"), &inputs, &mut losses);
        assert!(losses.is_empty(), "{losses:?}");
        let [root, _] = &the_joint(&features[0]).connectors;
        assert_eq!(only_pick(construction(root)).context, context);
    }
}

/// The operation, the component and the losses of the rigid group that `sub`
/// owns of its origin at [`STORED`] and the occurrences `members`, with the
/// placed parts, as a decode states them: from the expanded instances through
/// the poses of the group and the definitions that own their occurrences once.
/// The root places `sub`, which holds the part `x`, at each of `placements`,
/// and the parts `c` and `d`. Where `hosted`, each of `placements` is that of a
/// component `host` which places `sub` as `s`.
fn decoded_origin_group(
    placements: &[Transform],
    hosted: bool,
    members: &[&str],
    flags: Option<crate::records::feature::scope::DesignScopeTailFlags>,
) -> (cadmpeg_ir::CadIr, Feature, Vec<LossNote>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let sub = definition("sub");
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut root = ProductDefinition::new(
        definition("root"),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    let mut component = ProductDefinition::new(sub.clone(), Storage::Embedded);
    let mut host = ProductDefinition::new(definition("host"), Storage::Embedded);
    let part = |id| Occurrence::new(id, definition("part"), None);
    for (at, placement) in placements.iter().enumerate() {
        let mut placed = occurrence(&format!("s{at}"));
        root.occurrences.push(placed.clone());
        let mut placement = Some(*placement);
        if hosted {
            ir.model.occurrences.push(Occurrence::new(
                placed.clone(),
                host.id.clone(),
                placement.take(),
            ));
            placed = crate::ids::nested_occurrence_id(&placed, &occurrence("s"));
            host.occurrences.push(placed.clone());
        }
        let inside = crate::ids::nested_occurrence_id(&placed, &occurrence("x"));
        component.occurrences.push(inside.clone());
        ir.model.occurrences.extend([
            Occurrence::new(placed, sub.clone(), placement),
            part(inside),
        ]);
    }
    for name in ["c", "d"] {
        root.occurrences.push(occurrence(name));
        ir.model.occurrences.push(part(occurrence(name)));
    }
    ir.model.product_definitions = vec![
        root,
        host,
        component,
        ProductDefinition::new(definition("part"), Storage::Embedded),
    ];
    let mut joints = members
        .iter()
        .enumerate()
        .map(|(at, member)| {
            joint(
                &format!("group-{at}"),
                107,
                fixed(),
                [
                    connector(Operand::root(ZERO_GUID.to_owned(), Vec::new()), STORED),
                    Connector {
                        frame: Transform::identity(),
                        ..connector(on(member), STORED)
                    },
                ],
            )
        })
        .collect::<Vec<_>>();
    let mut record = crate::test_support::rigid_group_fixture::rigid_scope(&scope(107), flags);
    record.product_owner = Some(crate::records::feature::owner::DesignScopeOwner::Component(
        sub.clone(),
    ));
    let mut scopes = vec![record];
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_parameter_scopes", &scopes)
        .unwrap();
    let mut losses = Vec::new();
    crate::design::assembly::rigid_group_poses::state_member_poses(
        &ctx,
        token,
        &mut ir,
        &mut joints,
        (&BTreeSet::new(), &BTreeSet::new()),
        &BTreeMap::new(),
        &mut losses,
    )
    .unwrap();
    crate::tree::own_once(
        &ctx,
        token,
        &mut ir,
        &mut joints,
        &mut scopes,
        &BTreeMap::new(),
    )
    .unwrap();

    let mut features = [unresolved("group", &joints[0])];
    features[0].component = Some(sub.clone());
    let key = scope(107);
    let inputs = Inputs::new(
        &joints,
        HashMap::from([(
            key.as_str(),
            Source {
                group: true,
                owner: Some(&sub),
                ..Source::default()
            },
        )]),
        Places::new(
            &ir.model.product_definitions,
            &ir.model.occurrences,
            &OperandKeys::new(&[], &[], &[]),
        ),
    );
    project(&mut features, &definition("root"), &inputs, &mut losses);
    let [feature] = features;
    (ir, feature, losses)
}

/// The members of the rigid group of `feature`, each of which resolves.
fn resolved_members(feature: &Feature) -> &BTreeSet<OccurrencePath> {
    let FeatureOperation::RigidGroup(group) = &feature.definition.operation else {
        panic!("a rigid group: {:?}", feature.definition.operation)
    };
    assert!(!group
        .native_options
        .keys()
        .any(|name| name.to_string().contains("unresolved_member")));
    &group.members
}

fn along_x(x: f64) -> Transform {
    frame([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
}

fn assumed_origins(losses: &[LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind())
        .count()
}

/// The path of the origin and the pose that it gives the part `c` come from one
/// placement of the component that owns the group.
#[test]
fn an_origin_member_stands_where_the_group_takes_its_pose() {
    let unmoved = Transform::identity();
    let [near, far] = [50.0, 90.0].map(along_x);
    let (c, d, inside) = (path(&["c"]), path(&["d"]), path(&["s1", "x"]));
    for (placements, members, origin, moved, assumed) in [
        (&[near][..], &["c"][..], "s0", Some(51.0), 0),
        (&[unmoved, near][..], &["c"][..], "s0", Some(1.0), 1),
        (&[near, unmoved][..], &["c"][..], "s1", Some(1.0), 1),
        (&[near, unmoved][..], &["c", "d"][..], "s1", Some(1.0), 1),
        (&[near, far][..], &["c"][..], "s0", None, 1),
        (&[near, far][..], &["c", "d"][..], "s0", None, 1),
        (&[unmoved, far][..], &["s1:x", "c"][..], "s1", Some(91.0), 0),
    ] {
        let (ir, feature, losses) = decoded_origin_group(placements, false, members, None);
        let mut expected = BTreeSet::from([path(&[origin])]);
        for member in members {
            expected.insert(match *member {
                "c" => c.clone(),
                "d" => d.clone(),
                _ => inside.clone(),
            });
        }
        assert_eq!(resolved_members(&feature), &expected);
        assert_eq!(assumed_origins(&losses), assumed, "{losses:?}");
        let placed = ir
            .model
            .occurrences
            .iter()
            .find(|row| row.id == occurrence("c"))
            .and_then(|row| row.transform)
            .map(|transform| transform.rows()[0][3].round());
        assert_eq!(placed, moved);
    }
}

/// The path of the origin goes through the occurrence that holds the assumed one,
/// where the definition of that occurrence is placed twice.
#[test]
fn an_origin_member_in_a_nested_component_names_the_occurrence_that_holds_it() {
    let placements = [along_x(50.0), Transform::identity()];
    let (_, feature, losses) = decoded_origin_group(&placements, true, &["c"], None);
    assert_eq!(
        resolved_members(&feature),
        &BTreeSet::from([path(&["s1", "s"]), path(&["c"])])
    );
    assert_eq!(assumed_origins(&losses), 1, "{losses:?}");
}

/// A suppressed group moves no member, and its origin is a charged member.
#[test]
fn an_origin_member_of_a_suppressed_group_is_assumed_with_a_loss() {
    let flags = crate::records::feature::scope::DesignScopeTailFlags {
        suppression: [true, false],
        unevaluated: false,
        no_result: true,
        no_result_offset: 200,
        rolled_back: false,
        wide_state: None,
        state_offset: 196,
        envelope_offset: None,
    };
    let placements = [along_x(50.0), Transform::identity()];
    let (ir, feature, losses) = decoded_origin_group(&placements, false, &["c"], Some(flags));
    assert_eq!(
        resolved_members(&feature),
        &BTreeSet::from([path(&["s1"]), path(&["c"])])
    );
    assert_eq!(assumed_origins(&losses), 1, "{losses:?}");
    assert!(ir
        .model
        .occurrences
        .iter()
        .all(|row| row.id != occurrence("c") || row.transform.is_none()));
}

/// The group of a component without an occurrence keeps its origin as the
/// origin of the root, with a loss.
#[test]
fn an_origin_member_of_an_unplaced_component_is_the_root_with_a_loss() {
    let (_, feature, losses) = decoded_origin_group(&[], false, &["c"], None);
    assert_eq!(
        resolved_members(&feature),
        &BTreeSet::from([path(&[]), path(&["c"])])
    );
    assert_eq!(assumed_origins(&losses), 1, "{losses:?}");
}

/// The origin in a linked design stands in the placement that the poses chose,
/// also where another linked design holds that design.
#[test]
fn an_origin_member_of_a_linked_design_keeps_the_placement_of_its_group() {
    let (mut definitions, mut occurrences) = linked_with_component();
    definitions[1].occurrences.push(occurrence("t"));
    occurrences.push(Occurrence::new(occurrence("t"), definition("sub"), None));
    let chosen = |host: &str, keys: &[&str]| OperandContainer::Occurrence {
        occurrence: occurrence(host),
        occurrence_path: keys.iter().map(|key| (*key).to_owned()).collect(),
    };
    let sub = definition("sub");
    let mut origin = linked_root();
    origin.origin = Some(chosen("m1", &["t"]));
    for (owner, first, second) in [
        ("linked", path(&["t"]), path(&["y"])),
        ("root", path(&["m1", "t"]), path(&["m1", "y"])),
    ] {
        let group = owned_group(
            &definitions,
            &occurrences,
            &definition(owner),
            Some(&sub),
            [origin.clone(), below("m1", &["y"])],
        );
        assert_eq!(group.members, [first, second].into(), "{owner}");
    }

    // The root places `n`, whose design places the linked design as `m1`.
    definitions[0].occurrences = vec![occurrence("n")];
    let mut outer = ProductDefinition::new(definition("outer"), Storage::Embedded);
    outer.occurrences = vec![occurrence("m1")];
    definitions.push(outer);
    occurrences.retain(|row| row.id != occurrence("m2"));
    occurrences.push(Occurrence::new(occurrence("n"), definition("outer"), None));
    origin.operand.container = chosen("n", &["m1"]);
    origin.origin = Some(chosen("n", &["m1", "t"]));
    for (owner, first, second) in [
        ("linked", path(&["t"]), path(&["y"])),
        ("root", path(&["n", "m1", "t"]), path(&["n", "m1", "y"])),
    ] {
        let group = owned_group(
            &definitions,
            &occurrences,
            &definition(owner),
            Some(&sub),
            [origin.clone(), below("n", &["m1", "y"])],
        );
        assert_eq!(group.members, [first, second].into(), "{owner}");
    }
}

/// A group whose component holds every member keeps the component, also in a
/// linked design.
#[test]
fn a_group_inside_a_component_of_a_linked_design_keeps_the_component() {
    let (mut definitions, mut occurrences) = linked_with_component();
    definitions[0].occurrences.pop();
    occurrences.retain(|row| row.id != occurrence("m2"));
    let sub = definitions
        .iter_mut()
        .find(|row| row.id == definition("sub"))
        .unwrap();
    sub.occurrences.push(occurrence("z"));
    occurrences.push(Occurrence::new(occurrence("z"), definition("part"), None));
    let stored = joint(
        "linked-group",
        109,
        fixed(),
        [linked_root(), below("m1", &["s", "z"])],
    );
    let sub = definition("sub");
    let mut features = [unresolved("linked-group", &stored)];
    features[0].component = Some(sub.clone());
    let key = stored.scope.clone();
    let joints = [stored];
    let inputs = Inputs::new(
        &joints,
        HashMap::from([(
            key.as_str(),
            Source {
                group: true,
                owner: Some(&sub),
                ..Source::default()
            },
        )]),
        Places::new(&definitions, &occurrences, &OperandKeys::new(&[], &[], &[])),
    );
    let mut losses = Vec::new();
    project(&mut features, &definition("linked"), &inputs, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(features[0].component, Some(sub));
    assert_eq!(
        resolved_members(&features[0]),
        &BTreeSet::from([path(&[]), path(&["z"])])
    );
}
