// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use super::{with_own_display, DisplayIndex};
use crate::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::ids::{AppearanceBindingId, AppearanceId, LayerId, OccurrenceId, ProductDefinitionId};
use crate::presentation::{PresentationItem, PresentationLayer};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::references::InstanceTarget;
use crate::topology::Color;
use crate::CadIr;

fn color(red: f64, opacity: f64) -> Color {
    Color::new(red, 0.25, 0.5, opacity).unwrap()
}

fn appearance_id(key: u32) -> AppearanceId {
    AppearanceId::mint(format!("test:display:appearance#{key}")).unwrap()
}

fn bind(ir: &mut CadIr, target: impl Into<InstanceTarget<AppearanceTarget>>, base: Option<Color>) {
    let key = u32::try_from(ir.model.appearances.len()).unwrap();
    ir.model.appearances.push(Appearance {
        id: appearance_id(key),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: base,
        properties: BTreeMap::new(),
        textures: Vec::new(),
    });
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: AppearanceBindingId::mint(format!("test:display:binding#{key}")).unwrap(),
        target: target.into(),
        appearance: appearance_id(key),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    });
}

fn occurrence() -> OccurrenceId {
    OccurrenceId::mint("test:display:occurrence#1").unwrap()
}

fn once() -> OccurrencePath {
    OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence()),
        configuration: None,
    }])
}

fn placed_cube() -> CadIr {
    let mut ir = crate::examples::unit_cube().unwrap();
    ir.model.product_definitions.clear();
    let part = ProductDefinitionId::mint("test:display:product-definition#part").unwrap();
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint("test:display:product-definition#root").unwrap(),
        crate::products::ExternalDocument::default(),
    );
    root.occurrences.push(occurrence());
    ir.model.product_definitions = vec![
        ProductDefinition {
            bodies: vec![ir.geometry.bodies[0].id.clone()],
            ..ProductDefinition::new(part.clone(), Storage::Embedded)
        },
        root,
    ];
    ir.model.occurrences = vec![Occurrence::new(occurrence(), part, None)];
    ir.geometry.bodies[0].color = None;
    for face in &mut ir.geometry.faces {
        face.color = None;
    }
    ir
}

#[test]
fn a_face_takes_the_nearest_statement() {
    let mut ir = placed_cube();
    let definition = ir.model.product_definitions[0].id.clone();
    let body = ir.geometry.bodies[0].id.clone();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .collect();
    assert!(DisplayIndex::of(&ir).look(&faces[0]).is_none());

    bind(
        &mut ir,
        AppearanceTarget::Definition(definition.clone()),
        Some(color(0.1, 1.0)),
    );
    let index = DisplayIndex::of(&ir);
    let look = index.look(&faces[0]).unwrap();
    assert_eq!(look.color, Some(color(0.1, 1.0)));
    assert_eq!(look.on, AsRef::<crate::ids::Identity>::as_ref(&definition));
    assert!(index.stated(&faces[0]).is_none());

    ir.geometry.bodies[0].color = Some(color(0.2, 1.0));
    ir.geometry.faces[1].color = Some(color(0.3, 1.0));
    bind(&mut ir, AppearanceTarget::Face(faces[2].clone()), None);
    let index = DisplayIndex::of(&ir);
    assert_eq!(index.color(&faces[0]), Some(color(0.2, 1.0)));
    assert_eq!(index.color(&faces[1]), Some(color(0.3, 1.0)));
    assert_eq!(index.color(&faces[2]), None);
    assert_eq!(
        index.body(&faces[0]),
        Some(AsRef::<crate::ids::Identity>::as_ref(&body))
    );
}

#[test]
fn a_display_colour_keeps_the_appearance_that_states_it() {
    let mut ir = placed_cube();
    let body = ir.geometry.bodies[0].id.clone();
    for red in [0.1, 0.2] {
        bind(
            &mut ir,
            AppearanceTarget::Body(body.clone()),
            Some(color(red, 1.0)),
        );
    }
    let first = DisplayIndex::of(&ir).look(&body).unwrap();
    assert_eq!(first.color, Some(color(0.1, 1.0)));
    assert_eq!(first.appearance.unwrap().id, appearance_id(0));

    ir.geometry.bodies[0].color = Some(color(0.2, 0.5));
    let index = DisplayIndex::of(&ir);
    let own = index.look(&body).unwrap();
    assert_eq!(own.color, Some(color(0.2, 0.5)));
    assert_eq!(own.appearance.unwrap().id, appearance_id(1));

    ir.geometry.bodies[0].color = Some(color(0.3, 1.0));
    let index = DisplayIndex::of(&ir);
    assert!(index.look(&body).unwrap().appearance.is_none());
    assert!(!index.shows(&ir.model.appearance_bindings[0]));
}

#[test]
fn a_binding_on_one_instance_colours_nothing_outside_it() {
    let mut ir = placed_cube();
    let body = ir.geometry.bodies[0].id.clone();
    let placed = InstanceTarget {
        entity: AppearanceTarget::Body(body.clone()),
        path: Some(once()),
        state: None,
    };
    bind(&mut ir, placed.clone(), Some(color(0.1, 1.0)));
    ir.model.appearance_bindings[0].visible = Some(false);
    let index = DisplayIndex::of(&ir);
    assert!(index.look(&body).is_none());
    assert!(index.is_shown(&body));
    assert!(!index.shows(&ir.model.appearance_bindings[0]));
    assert_eq!(
        ir.effective_display_color(&placed).unwrap(),
        Some(color(0.1, 1.0))
    );
    assert!(!ir.effective_visibility(&placed).unwrap());
}

#[test]
fn a_body_is_shown_where_no_gate_hides_it() {
    let shown = |ir: &CadIr| {
        let index = DisplayIndex::of(ir);
        let body = index.is_shown(&ir.geometry.bodies[0].id);
        assert_eq!(index.is_shown(&ir.geometry.faces[0].id), body);
        body
    };
    let mut ir = placed_cube();
    let body = ir.geometry.bodies[0].id.clone();
    ir.geometry.bodies[0].visible = Some(true);
    assert!(shown(&ir));

    let mut flagged = ir.clone();
    flagged.geometry.bodies[0].visible = Some(false);
    assert!(!shown(&flagged));

    let mut bound = ir.clone();
    for red in [0.1, 0.2] {
        bind(
            &mut bound,
            AppearanceTarget::Body(body.clone()),
            Some(color(red, 1.0)),
        );
    }
    assert!(shown(&bound));
    bound.model.appearance_bindings[1].visible = Some(false);
    assert!(!shown(&bound));

    let layer = |key: &str| LayerId::mint(format!("test:display:layer#{key}")).unwrap();
    let state = |key: &str, parent, visible, items| PresentationLayer {
        id: layer(key),
        name: key.into(),
        parent,
        description: None,
        visible,
        items,
        native_ref: None,
    };
    ir.model.presentation_layers = vec![
        state("above", None, Some(false), BTreeSet::new()),
        state(
            "below",
            Some(layer("above")),
            Some(true),
            [PresentationItem::Body { body }.into()].into(),
        ),
    ];
    assert!(!shown(&ir));
    ir.model.presentation_layers[0].visible = Some(true);
    assert!(shown(&ir));
}

#[test]
fn the_index_answers_as_the_resolver_of_an_instance_does() {
    let mut ir = placed_cube();
    let definition = ir.model.product_definitions[0].id.clone();
    let body = ir.geometry.bodies[0].id.clone();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .collect();
    let mut documents = vec![ir.clone()];
    bind(
        &mut ir,
        AppearanceTarget::Definition(definition),
        Some(color(0.1, 1.0)),
    );
    documents.push(ir.clone());
    for red in [0.2, 0.3] {
        bind(
            &mut ir,
            AppearanceTarget::Body(body.clone()),
            Some(color(red, 1.0)),
        );
    }
    bind(&mut ir, AppearanceTarget::Face(faces[0].clone()), None);
    bind(
        &mut ir,
        AppearanceTarget::Face(faces[1].clone()),
        Some(color(0.4, 1.0)),
    );
    ir.geometry.faces[2].color = Some(color(0.5, 1.0));
    documents.push(ir.clone());
    ir.geometry.bodies[0].color = Some(color(0.6, 1.0));
    ir.model.appearance_bindings[1].visible = Some(false);
    documents.push(ir);

    for ir in &documents {
        let index = DisplayIndex::of(ir);
        let targets = faces
            .iter()
            .cloned()
            .map(AppearanceTarget::Face)
            .chain([AppearanceTarget::Body(body.clone())]);
        for entity in targets {
            let record = super::target_record(&entity).unwrap();
            let instance = InstanceTarget {
                entity: entity.clone(),
                path: Some(once()),
                state: None,
            };
            assert_eq!(
                index.color(record),
                ir.effective_display_color(&instance).unwrap()
            );
            assert_eq!(
                index.is_shown(record),
                ir.effective_visibility(&instance).unwrap()
            );
        }
    }
}

#[test]
fn the_fields_of_a_rewritten_document_state_its_display() {
    let mut ir = placed_cube();
    assert!(with_own_display(&ir).is_none());
    let body = ir.geometry.bodies[0].id.clone();
    let face = ir.geometry.faces[0].id.clone();
    let part = ir.model.product_definitions[0].id.clone();
    bind(
        &mut ir,
        AppearanceTarget::Definition(part),
        Some(color(0.1, 1.0)),
    );
    bind(&mut ir, AppearanceTarget::Face(face), Some(color(0.4, 0.5)));
    bind(&mut ir, AppearanceTarget::Body(body), None);
    ir.model.appearance_bindings[2].visible = Some(false);

    let hidden = with_own_display(&ir).unwrap();
    assert_eq!(hidden.geometry.bodies[0].color, None);
    assert_eq!(hidden.geometry.bodies[0].visible, Some(false));

    ir.model.appearance_bindings.pop();
    let shown = with_own_display(&ir).unwrap();
    assert_eq!(shown.geometry.bodies[0].color, Some(color(0.1, 1.0)));
    assert_eq!(shown.geometry.bodies[0].visible, None);
    let faces = &shown.geometry.faces;
    assert_eq!(faces[0].color, Some(color(0.4, 0.5)));
    assert!(faces[1..].iter().all(|face| face.color.is_none()));
    assert!(with_own_display(&shown).is_none());
}

#[test]
fn display_index_uses_last_record_wins_for_duplicate_regions_and_shells() {
    use crate::ids::{BodyId, RegionId};
    use crate::topology::{Body, BodyKind, Region, Shell};

    let mut ir = placed_cube();
    let body_1 = ir.geometry.bodies[0].id.clone();
    let body_2 = BodyId::mint("test:display:body#2").unwrap();
    let region_0 = ir.geometry.regions[0].id.clone();
    let shell_0 = ir.geometry.shells[0].id.clone();
    let face_0 = ir.geometry.faces[0].id.clone();

    ir.geometry.bodies[0].color = Some(color(0.1, 1.0));
    ir.geometry.bodies.push(Body {
        id: body_2.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: Some(color(0.9, 1.0)),
        visible: None,
        unstated: None,
    });

    let mut dup_region = ir.clone();
    dup_region
        .geometry
        .regions
        .push(Region::new(region_0, body_2.clone(), vec![shell_0.clone()]));
    assert_eq!(
        dup_region
            .geometry
            .body_owners()
            .of_face(&dup_region.geometry.faces[0]),
        Some(&body_2)
    );
    let index = DisplayIndex::of(&dup_region);
    assert_eq!(
        index.body(&face_0),
        Some(AsRef::<crate::ids::Identity>::as_ref(&body_2))
    );
    assert_eq!(index.color(&face_0), Some(color(0.9, 1.0)));

    let mut dup_face = ir.clone();
    let mut last = dup_face.geometry.faces[0].clone();
    last.color = Some(color(0.7, 1.0));
    dup_face.geometry.faces.push(last);
    let index = DisplayIndex::of(&dup_face);
    assert_eq!(index.color(&face_0), Some(color(0.7, 1.0)));

    let mut dup_shell = ir;
    let region_2 = RegionId::mint("test:display:region#2").unwrap();
    dup_shell.geometry.regions.push(Region::new(
        region_2.clone(),
        body_2.clone(),
        vec![shell_0.clone()],
    ));
    dup_shell
        .geometry
        .shells
        .push(Shell::new(shell_0, region_2));
    assert_eq!(
        dup_shell
            .geometry
            .body_owners()
            .of_face(&dup_shell.geometry.faces[0]),
        Some(&body_2)
    );
    let index = DisplayIndex::of(&dup_shell);
    assert_eq!(
        index.body(&face_0),
        Some(AsRef::<crate::ids::Identity>::as_ref(&body_2))
    );
    assert_eq!(index.color(&face_0), Some(color(0.9, 1.0)));
    assert_ne!(body_1, body_2);
}
