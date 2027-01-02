// SPDX-License-Identifier: Apache-2.0
//! Sketches that no feature of the timeline restates: each is the operation
//! of a feature of one unordered `Group`, a root of the part's scope, and a
//! part with no feature history states only them, its bodies unproduced
//! (§5.2, §5.5).

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeSet, HashSet};

use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::state_zero::{read_fixture, read_fixture_for};
use super::{assert_no_design_findings, ROOT};
use crate::design_read::configurations::ConfigurationSamples;
use crate::loss::SldprtLossCode;

pub(in crate::design_v11) fn project_from(
    ir: &mut CadIr,
    histories: &[crate::records::FeatureHistory],
    parameter_histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    equations: super::super::EquationManagers,
) -> Vec<LossNote> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let read = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, parameter_histories)
            .unwrap(),
        ..Default::default()
    };
    project_from_read(ir, &read, histories, parameter_histories, lanes, equations)
}

pub(super) fn project_read(
    ir: &mut CadIr,
    read: &crate::design_read::DesignRead,
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
) -> Vec<LossNote> {
    project_from_read(
        ir,
        read,
        histories,
        histories,
        lanes,
        super::super::EquationManagers::default(),
    )
}

pub(in crate::design_v11) fn project_from_read(
    ir: &mut CadIr,
    read: &crate::design_read::DesignRead,
    histories: &[crate::records::FeatureHistory],
    parameter_histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    equations: super::super::EquationManagers,
) -> Vec<LossNote> {
    let end = End {
        rollback: crate::rollback::Reading::End {
            last: "Boss".to_owned(),
            recorded: BTreeSet::new(),
        },
        saved_solids: None,
    };
    project_ending(
        ir,
        read,
        (histories, parameter_histories),
        lanes,
        equations,
        end,
    )
}

/// Where the stored marks end the timeline and the solids saved there.
pub(super) struct End {
    pub(super) rollback: crate::rollback::Reading,
    pub(super) saved_solids: Option<usize>,
}

/// Reproject a part whose timeline has the end `end`.
pub(super) fn project_ending(
    ir: &mut CadIr,
    read: &crate::design_read::DesignRead,
    histories: (
        &[crate::records::FeatureHistory],
        &[crate::records::FeatureHistory],
    ),
    lanes: &[crate::records::FeatureInputLane],
    equations: super::super::EquationManagers,
    end: End,
) -> Vec<LossNote> {
    project_allowing(ir, read, histories, lanes, equations, end, &[])
}

/// Reproject a part whose templates store the allowance forms `allowances`.
pub(super) fn project_allowing(
    ir: &mut CadIr,
    read: &crate::design_read::DesignRead,
    (histories, parameter_histories): (
        &[crate::records::FeatureHistory],
        &[crate::records::FeatureHistory],
    ),
    lanes: &[crate::records::FeatureInputLane],
    equations: super::super::EquationManagers,
    end: End,
    allowances: &[(String, [u8; 5])],
) -> Vec<LossNote> {
    ir.design = cadmpeg_ir::document::Design::default();
    ir.model
        .product_definitions
        .retain(|definition| definition.id.as_str() != ROOT);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let maps = crate::resolved_features::assembly::ConfigurationMaps::new();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let mut losses = Vec::new();
    let projection = super::super::project(
        &ctx,
        ir,
        super::super::Part {
            read,
            histories,
            configuration_samples: &ConfigurationSamples::new(),
            parameter_histories,
            lanes,
            form_padding: None,
            witnessed: super::witnessed(),
            datums: &crate::resolved_features::datums::Datums::default(),
            configuration_datums: &[],
            sheet_allowances: allowances,
            configuration_maps: &maps,
            bodies,
            saved_solids: end.saved_solids,
            persistent: super::super::Persistent {
                faces: &[],
                wrapped: &[],
                bodies: &[],
            },
            held_wrapped: &[],
            body_modifiers: &[],
            local_body_owners: &[],
            length: None,
            equations,
            length_places: None,
            rollback: end.rollback,
            outside_profile: &HashSet::new(),
            given_up_configurations: &BTreeSet::new(),
            scan: None,
            marks: &crate::rollback::StoredMarks::new(),
            solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
        },
        &mut losses,
    )
    .unwrap();
    ir.design = projection.design;
    ir.model.product_definitions.extend(projection.root);
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    losses
}

fn named(losses: &[LossNote], code: SldprtLossCode, text: &str) -> bool {
    losses
        .iter()
        .any(|note| note.code == code.kind() && note.message.contains(text))
}

#[test]
fn an_enclosed_profile_keeps_its_swept_owner_and_its_entities() {
    use crate::design_read::nodes::{Profile, Role};
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::swept::SweepSection;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::Length;

    for (class, kind, xml_tag) in [
        ("moExtrusion_c", "BossExtrude", "Extrusion"),
        ("moRevolution_c", "Revolve", "Revolve"),
        ("moSweep_c", "Sweep", "Feature"),
    ] {
        for ownership in ["enclosed", "timeline", "outside"] {
            let already_owned = ownership == "timeline";
            let (mut ir, mut read) = read_fixture(10.0);
            let mut native = crate::test_support::native::sldprt_native(&ir);
            let mut original_owner = read
                .nodes
                .iter()
                .find(|node| node.name.as_deref() == Some("Sketch1"))
                .unwrap()
                .id
                .clone();
            let sketch = if already_owned {
                read.sketches[0].id.clone()
            } else {
                let mut enclosed = read.sketches[0].clone();
                enclosed.id = mint::<SketchId>("synthetic:test:sketch#enclosed");
                enclosed.name = Some("Enclosed".into());
                let sketch = enclosed.id.clone();
                read.sketches.push(enclosed);
                read.sketch_entities.push(SketchEntity::new(
                    mint::<SketchEntityId>("synthetic:test:entity#enclosed"),
                    sketch.clone(),
                    SketchGeometryDefinition::Circle {
                        center: Point2::new(1.0, 2.0),
                        radius: Length::new(3.0).unwrap(),
                    }
                    .try_into()
                    .unwrap(),
                ));
                sketch
            };
            if ownership == "outside" {
                let mut explicit = read
                    .nodes
                    .iter()
                    .find(|node| node.name.as_deref() == Some("Sketch1"))
                    .unwrap()
                    .clone();
                explicit.id = mint::<cadmpeg_ir::design::ids::FeatureId>(
                    "synthetic:test:feature#explicit-owner",
                );
                explicit.name = Some("Explicit owner".into());
                explicit.native_ref = "synthetic:native:feature#explicit-owner".into();
                explicit.role = Role::Sketch(Some(sketch.clone()));
                original_owner = explicit.id.clone();
                read.nodes.push(explicit);
            }
            let node = read
                .nodes
                .iter_mut()
                .find(|node| node.name.as_deref() == Some("Boss"))
                .unwrap();
            let owner = node.id.clone();
            let profile = Profile::Sketch(sketch.clone());
            node.role = match class {
                "moExtrusion_c" => Role::Extrude(profile),
                "moRevolution_c" => Role::Revolve(profile),
                _ => Role::Sweep {
                    profile,
                    path: false,
                },
            };
            for record in native
                .feature_histories
                .iter_mut()
                .flat_map(|history| &mut history.features)
            {
                if record.name == "Boss" {
                    record.input_class = Some(class.into());
                    record.kind = kind.into();
                    record.xml_tag = xml_tag.into();
                }
            }
            project_read(
                &mut ir,
                &read,
                &native.feature_histories,
                &native.feature_input_lanes,
            );
            let feature = ir
                .design
                .features
                .iter()
                .find(|feature| feature.id == owner)
                .unwrap();
            let selection = match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => &extrude.profile,
                FeatureOperation::Revolve(revolve) => &revolve.profile,
                FeatureOperation::Sweep(sweep) => {
                    let SweepSection::Profile(profile) = &sweep.section else {
                        panic!("the enclosed profile is retained")
                    };
                    profile
                }
                other => panic!("swept operation: {other:?}"),
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("the profile selection is retained")
            };
            assert!(picks
                .as_slice()
                .iter()
                .any(|pick| pick.target == PickTarget::Sketch(sketch.clone())));
            let projected = ir
                .design
                .sketches
                .iter()
                .find(|record| record.id == sketch)
                .unwrap();
            assert_eq!(
                projected.owner,
                if ownership == "enclosed" {
                    owner
                } else {
                    original_owner
                }
            );
            if ownership == "enclosed" {
                assert_eq!(
                    ir.design
                        .sketch_entities
                        .iter()
                        .filter(|entity| entity.sketch == sketch)
                        .count(),
                    1
                );
                assert!(ir.design.features.iter().all(|feature| {
                    !matches!(&feature.definition.operation, FeatureOperation::Sketch(id) if id == &sketch)
                }));
            }
            if ownership != "outside" {
                assert_no_design_findings(&ir);
            }
        }
    }
}

#[test]
fn a_profile_named_by_two_sweeps_keeps_a_separate_owner() {
    use crate::design_read::nodes::{Profile, Role};
    use cadmpeg_ir::design::ids::SketchId;
    let ir = super::part_with_history(
        br#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">10</Dimension>
        </Sketch>
        <Feature Name="Boss" Type="Sweep" id="7"/>
        <Feature Name="Sweep2" Type="Sweep" id="9"/>
        </Keywords>"#,
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moSweep_c", "Boss", 7),
            ("moSweep_c", "Sweep2", 9),
        ],
    );
    let (mut ir, mut read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut profile = read.sketches[0].clone();
    profile.id = mint::<SketchId>("synthetic:test:sketch#shared-profile");
    let sketch = profile.id.clone();
    read.sketches.push(profile);
    let mut consumers = Vec::new();
    for node in &mut read.nodes {
        if matches!(node.name.as_deref(), Some("Boss" | "Sweep2")) {
            consumers.push(node.id.clone());
            node.role = Role::Sweep {
                profile: Profile::Sketch(sketch.clone()),
                path: false,
            };
        }
    }
    assert_eq!(consumers.len(), 2);
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );
    let projected = ir
        .design
        .sketches
        .iter()
        .find(|record| record.id == sketch)
        .unwrap();
    assert!(!consumers.contains(&projected.owner));
    assert!(ir.design.features.iter().any(|feature| {
        feature.id == projected.owner && matches!(&feature.definition.operation, FeatureOperation::Sketch(id) if id == &sketch)
    }));
}

pub(super) fn group(ir: &CadIr) -> (&cadmpeg_ir::design::ids::ContainerId, &BTreeSet<Member>) {
    let groups = ir
        .design
        .containers
        .iter()
        .filter_map(|container| match container {
            Container::Unordered {
                id,
                kind: UnorderedKind::Group,
                members,
                ..
            } => Some((id, members)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [group] = groups.as_slice() else {
        panic!("one group: {:#?}", ir.design.containers);
    };
    *group
}

#[test]
fn a_sketch_no_timeline_feature_lists_is_owned_by_a_member_of_one_group() {
    const EXTRA: &str = "sldprt:model:sketch#extra";
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometryDefinition, SketchPlacement, SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::Length;
    let (mut ir, mut read) = read_fixture(10.0);
    let native = crate::test_support::native::sldprt_native(&ir);
    let id = SketchId::mint(EXTRA).unwrap();
    read.sketches.push(Sketch {
        id: id.clone(),
        name: Some("Loose".into()),
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    read.sketch_entities.push(SketchEntity::new(
        mint::<SketchEntityId>("sldprt:model:sketch-entity#extra:c"),
        id,
        SketchGeometryDefinition::Circle {
            center: Point2::new(1.0, 2.0),
            radius: Length::new(3.0).unwrap(),
        }
        .try_into()
        .unwrap(),
    ));
    let losses = project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );

    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let (group_id, members) = group(&ir);
    let listed = members.iter().collect::<Vec<_>>();
    let [Member::Feature(owner)] = listed.as_slice() else {
        panic!("one member: {members:#?}");
    };
    assert_eq!(scope.roots.len(), 2);
    assert_eq!(scope.roots.last(), Some(group_id));
    assert!(
        owner.as_str().starts_with("sldprt:design:sketch-owner#"),
        "{owner}"
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| &feature.id == owner)
        .unwrap();
    assert_eq!(feature.name.as_deref(), Some("Loose"));
    let extra = ir
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id.as_str() == EXTRA)
        .unwrap();
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(extra.id.clone())
    );
    assert_eq!(&extra.owner, owner);
    assert!(ir
        .design
        .sketches
        .iter()
        .any(|sketch| sketch.id.as_str() == "sldprt:model:sketch#test"));
    assert!(
        losses.iter().all(|note| !note.message.contains(EXTRA)),
        "{losses:#?}"
    );
    assert_no_design_findings(&ir);
}

#[test]
fn an_unnamed_unbound_sketch_is_owned_by_an_unnamed_feature() {
    const EXTRA: &str = "sldprt:model:sketch#markers:lane:9";
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometryDefinition, SketchPlacement, SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    let (mut ir, mut read) = read_fixture(10.0);
    let native = crate::test_support::native::sldprt_native(&ir);
    let id = SketchId::mint(EXTRA).unwrap();
    read.sketches.push(Sketch {
        id: id.clone(),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    read.sketch_entities.push(SketchEntity::new(
        mint::<SketchEntityId>("sldprt:model:sketch-entity#markers:lane:9:0"),
        id,
        SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(4.0, 0.0),
        }
        .try_into()
        .unwrap(),
    ));
    project_read(
        &mut ir,
        &read,
        &native.feature_histories,
        &native.feature_input_lanes,
    );
    let owner = ir
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(&feature.definition.operation, FeatureOperation::Sketch(sketch) if sketch.as_str() == EXTRA)
        })
        .expect("a feature owns the unbound sketch");
    assert_eq!(owner.name, None);
    assert_eq!(owner.native_ref, None);
    let mut names = HashSet::new();
    for name in ir
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
    {
        assert!(names.insert(name), "two features are named {name}");
    }
    assert_no_design_findings(&ir);
}

#[test]
fn a_part_without_history_states_its_sketches_in_one_group_with_its_bodies_unproduced() {
    const SKETCH: &str = "sldprt:model:sketch#test";
    const WIDTH: &str = "sldprt:model:sketch-constraint#test:1";
    let (mut ir, mut read) = read_fixture(10.0);
    let width_id = read.sketch_constraints.iter().find_map(|constraint| match constraint.definition.kind() {
        crate::design_read::relations::SketchConstraintDefinitionInput::HorizontalDistance { parameter, .. } => Some(parameter.clone()),
        _ => None,
    }).unwrap();
    let width = read
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == width_id)
        .unwrap();
    width.value = Some(crate::design_read::parameters::ParameterValue::Length(
        cadmpeg_ir::scalar::Length::new(50.0).unwrap(),
    ));
    let losses = project_read(&mut ir, &read, &[], &[]);

    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope: {:#?}", ir.design.scopes);
    };
    assert_eq!(scope.definition.as_str(), ROOT);
    let (group_id, members) = group(&ir);
    assert_eq!(scope.roots, vec![group_id.clone()]);
    assert!(scope.current.is_empty());
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<BTreeSet<_>>();
    assert!(!bodies.is_empty());
    assert_eq!(scope.unproduced, bodies);
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id.as_str() == ROOT)
        .unwrap();
    assert_eq!(root.bodies.iter().cloned().collect::<BTreeSet<_>>(), bodies);

    let model_owner = read
        .nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .id
        .clone();
    assert_eq!(
        members.iter().collect::<Vec<_>>(),
        vec![&Member::Feature(model_owner.clone())]
    );
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature: {:#?}", ir.design.features);
    };
    assert_eq!(feature.id, model_owner);
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch");
    };
    assert_eq!(sketch.id.as_str(), SKETCH);
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(sketch.id.clone())
    );
    let width = ir
        .design
        .sketch_constraints
        .iter()
        .find(|constraint| constraint.id.as_str() == WIDTH)
        .unwrap();
    let SketchRelation::Distance {
        value: Dimension::Literal(length),
        ..
    } = &width.relation
    else {
        panic!("a distance of the stored value: {:#?}", width.relation);
    };
    assert_eq!(length.get(), 50.0);
    assert!(
        named(&losses, SldprtLossCode::DesignSketchDimensionUnbound, WIDTH),
        "{losses:#?}"
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_sketch_under_the_annotations_node_is_a_group_member_that_owns_its_dimensions() {
    let ir = super::part_with_history(
        br#"<Keywords Name="Block"><Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
            <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
            <Feature Name="Annotations" Type="Annotations" id="101"><Sketch Name="Sketch1" Type="ProfileFeature" id="8">
                <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
            </Sketch></Feature><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion></Keywords>"#,
        &[("moRefPlane_c", "Front", 2), ("moRefPlane_c", "Top", 3), ("moRefPlane_c", "Right", 4),
          ("moOriginProfileFeature_c", "Origin", 106), ("moDetailCabinet_c", "Annotations", 101),
          ("moProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7)],
    );
    let (mut ir, mut read) = read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let sketch = read
        .nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let sketch_id = sketch.id.clone();
    let sketch_role = sketch.role.clone();
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    assert_grouped_sketch_dimensions(&mut ir, &read, histories, lanes, &sketch_id);
    let boss = read
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Boss"))
        .unwrap();
    let boss_id = boss.id.clone();
    boss.role = sketch_role;
    assert_grouped_sketch_dimensions(&mut ir, &read, histories, lanes, &sketch_id);
    assert!(matches!(
        ir.design
            .features
            .iter()
            .find(|feature| feature.id == boss_id)
            .unwrap()
            .definition
            .operation,
        FeatureOperation::Extrude(_)
    ));
}

fn assert_grouped_sketch_dimensions(
    ir: &mut CadIr,
    read: &crate::design_read::DesignRead,
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    sketch: &cadmpeg_ir::design::ids::FeatureId,
) {
    let losses = project_read(ir, read, histories, lanes);
    let (_, members) = group(ir);
    assert!(
        members.contains(&Member::Feature(sketch.clone())),
        "{members:#?}"
    );
    for name in ["D1", "D2"] {
        let legacy = read
            .parameters
            .iter()
            .find(|parameter| parameter.owner.as_ref() == Some(sketch) && parameter.name == name)
            .unwrap();
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == legacy.id)
            .unwrap_or_else(|| panic!("{name} is stated: {losses:#?}"));
        assert_eq!(
            parameter.owner,
            Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                sketch.clone()
            ))
        );
        assert!(
            !named(
                &losses,
                SldprtLossCode::DesignParameterOwnerOutsideTimeline,
                legacy.id.as_str()
            ),
            "{losses:#?}"
        );
    }
    assert!(
        !named(
            &losses,
            SldprtLossCode::DesignFeatureOutsideTimeline,
            sketch.as_str()
        ),
        "{losses:#?}"
    );
}
