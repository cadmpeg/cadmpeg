// SPDX-License-Identifier: Apache-2.0

use super::without_faces_and_bodies;
use crate::attributes::{AttributeTarget, SourceAttribute};
use crate::codec::write::NamedOutside;
use crate::ids::AttributeId;
use crate::CadIr;
use cadmpeg_core::decode::test_support::service_decode_context as context;
use std::collections::BTreeSet;

#[test]
fn dropping_every_face_leaves_out_the_shell_region_body_and_carriers() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect::<BTreeSet<_>>();
    let written =
        without_faces_and_bodies(&context(), &ir, &faces, &BTreeSet::new(), &mut None).unwrap();
    let geometry = &written.geometry;
    assert!(geometry.bodies.is_empty());
    assert!(geometry.regions.is_empty());
    assert!(geometry.shells.is_empty());
    assert!(geometry.faces.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.vertices.is_empty());
    assert!(geometry.surfaces.is_empty());
    assert!(geometry.curves.is_empty());
}

#[test]
fn a_dropped_body_takes_its_topology_and_carriers() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::new(),
        &BTreeSet::from([body.as_str()]),
        &mut None,
    )
    .unwrap();
    let geometry = &written.geometry;
    assert!(geometry.bodies.is_empty());
    assert!(geometry.regions.is_empty());
    assert!(geometry.shells.is_empty());
    assert!(geometry.faces.is_empty());
    assert!(geometry.loops.is_empty());
    assert!(geometry.coedges.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.points.is_empty());
}

#[test]
fn a_name_that_spells_an_identity_does_not_keep_a_carrier() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let dropped = ir.geometry.faces[0].id.as_str().to_owned();
    let surface = ir.geometry.faces[0].surface.clone();
    ir.geometry.faces[1].name = Some(surface.as_str().to_owned());
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::from([dropped.as_str()]),
        &BTreeSet::new(),
        &mut None,
    )
    .unwrap();
    assert!(written
        .geometry
        .surfaces
        .iter()
        .all(|row| row.id != surface));
}

#[test]
fn turns_that_share_the_outside_names_drop_the_same_records() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let [first, second] = [0, 1].map(|at| ir.geometry.faces[at].clone());
    ir.model.attributes.push(SourceAttribute::new(
        AttributeId::mint("test:model:attribute#surface").unwrap(),
        AttributeTarget::Surface(second.surface.clone()).into(),
        "surface".into(),
    ));
    let drop = |ir: &crate::CadIr, face: &str, outside: &mut Option<NamedOutside>| {
        without_faces_and_bodies(
            &context(),
            ir,
            &BTreeSet::from([face]),
            &BTreeSet::new(),
            outside,
        )
        .unwrap()
    };
    let mut outside = None;
    let mut shared = ir.clone();
    let mut separate = ir;
    for face in [&first, &second] {
        shared = drop(&shared, face.id.as_str(), &mut outside);
        separate = drop(&separate, face.id.as_str(), &mut None);
        assert_eq!(shared, separate);
    }
    let holds = |id| {
        shared
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == id)
    };
    assert!(!holds(first.surface));
    assert!(holds(second.surface));
}

#[test]
fn design_comment_spelling_a_surface_id_does_not_keep_it() {
    use crate::design::configuration::{DesignConfiguration, Overrides};
    use crate::design::ids::ConfigurationId;

    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let dropped = ir.geometry.faces[0].id.as_str().to_owned();
    let surface = ir.geometry.faces[0].surface.clone();
    let scope = ir.model.product_definitions[0].id.clone();
    ir.design.configurations.push(DesignConfiguration {
        comment: Some(surface.as_str().to_owned()),
        ..DesignConfiguration::new(
            ConfigurationId::mint("test:design:configuration#comment").unwrap(),
            scope,
            Overrides::default(),
        )
    });
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::from([dropped.as_str()]),
        &BTreeSet::new(),
        &mut None,
    )
    .unwrap();
    assert!(
        written
            .geometry
            .surfaces
            .iter()
            .all(|row| row.id != surface),
        "design configuration comment kept unreferenced surface {}",
        surface.as_str()
    );
}

#[test]
fn design_names_entry_keeps_edge_of_dropped_face() {
    use crate::design::names::{NameEntry, NativeName};
    use crate::design::refs::EntityRef;
    use cadmpeg_core::text::{CodecId, NonBlankString};

    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let dropped_face = ir.geometry.faces[0].id.clone();
    let kept_edge = ir.geometry.edges[0].id.clone();
    ir.design.names.entries_mut().insert(
        EntityRef::Edge(kept_edge.clone()),
        NameEntry {
            native: Some(NativeName::text(
                CodecId::new("test").unwrap(),
                NonBlankString::new("named-edge").unwrap(),
            )),
            ..NameEntry::new()
        },
    );
    let all_faces: BTreeSet<&str> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect();
    let written =
        without_faces_and_bodies(&context(), &ir, &all_faces, &BTreeSet::new(), &mut None).unwrap();
    assert!(written.geometry.faces.iter().all(|f| f.id != dropped_face));
    assert!(
        written.geometry.edges.iter().any(|e| e.id == kept_edge),
        "edge referenced by design.names was dropped"
    );
}

#[test]
fn a_process_state_keeps_the_carriers_its_records_use() {
    use crate::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
    use crate::design::refs::EntityRef;
    use crate::process::state::{ProcessBase, ProcessContent, ProcessState, ProcessStateOf};

    let ir = crate::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].clone();
    let dropped = face.id.as_str().to_owned();
    let without = |delta: StateDelta| {
        let mut ir = ir.clone();
        let setup = "test:process:setup#1".try_into().unwrap();
        ir.process.states.push(ProcessState {
            content: Some(ProcessContent {
                base: ProcessBase::Design(StateBase::Empty),
                delta,
            }),
            ..ProcessState::new(
                "test:process:state#1".try_into().unwrap(),
                ProcessStateOf::Stock(setup),
                EvaluationStatus::Current,
            )
        });
        without_faces_and_bodies(
            &context(),
            &ir,
            &BTreeSet::from([dropped.as_str()]),
            &BTreeSet::new(),
            &mut None,
        )
        .unwrap()
    };
    let holds = |ir: &CadIr| {
        ir.geometry
            .surfaces
            .iter()
            .any(|row| row.id == face.surface)
    };
    assert!(!holds(&without(StateDelta::default())));

    let mut used = StateDelta::default();
    used.records.faces.push(face.clone());
    assert!(holds(&without(used)));

    let mut named = StateDelta::default();
    named
        .names
        .insert(EntityRef::Surface(face.surface.clone()), None);
    assert!(holds(&without(named)));
}

#[test]
fn a_surface_named_by_a_feature_override_is_kept() {
    use crate::design::configuration::{
        Arrangement, DesignConfiguration, FeatureStateOverride, Overrides,
    };
    use crate::design::feature::{FeatureDefinition, FeatureOperation};
    use crate::design::ids::{ArrangementId, ConfigurationId, FeatureId};
    use crate::design::options::NativeOption;
    use crate::design::refs::EntityRef;
    use crate::design::selection::{Anchor, PickTarget, Picked, Selection};
    use crate::ids::ProductDefinitionId;

    let base_ir = crate::examples::unit_cube().unwrap();
    let dropped_face = base_ir.geometry.faces[0].id.as_str().to_owned();
    let surface = base_ir.geometry.faces[0].surface.clone();
    let scope = ProductDefinitionId::mint("test:model:definition#1").unwrap();
    let override_with = |surface| {
        let mut operation = FeatureOperation::native(crate::codec_name!("test:override"));
        if let FeatureOperation::Native { native_options, .. } = &mut operation {
            let pick = Picked {
                resolved: Some(vec![EntityRef::Surface(surface)]),
                ..Picked::new(PickTarget::Native { within: None })
            };
            native_options.insert(
                crate::codec_name!("test:target"),
                NativeOption::Selection(Selection::one(Anchor::Input, pick)),
            );
        }
        let mut overrides = Overrides::default();
        overrides.features.insert(
            FeatureId::mint("test:model:feature#1").unwrap(),
            FeatureStateOverride {
                definition: Some(FeatureDefinition::new(operation)),
                ..FeatureStateOverride::new()
            },
        );
        overrides
    };
    for in_arrangement in [false, true] {
        let mut ir = base_ir.clone();
        crate::examples::add_document_root(&mut ir);
        let overrides = override_with(surface.clone());
        if in_arrangement {
            ir.design.arrangements.push(Arrangement::new(
                ArrangementId::mint("test:model:arrangement#1").unwrap(),
                scope.clone(),
                overrides,
            ));
        } else {
            ir.design.configurations.push(DesignConfiguration::new(
                ConfigurationId::mint("test:model:configuration#1").unwrap(),
                scope.clone(),
                overrides,
            ));
        }
        let written = without_faces_and_bodies(
            &context(),
            &ir,
            &BTreeSet::from([dropped_face.as_str()]),
            &BTreeSet::new(),
            &mut None,
        )
        .unwrap();
        assert!(
            written
                .geometry
                .surfaces
                .iter()
                .any(|row| row.id == surface),
            "surface dropped for in_arrangement={in_arrangement}"
        );
    }
}
