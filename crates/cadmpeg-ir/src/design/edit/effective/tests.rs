// SPDX-License-Identifier: Apache-2.0
//! The display resolvers on small assemblies.

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use crate::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use crate::design::configuration::{
    Arrangement, ArrangementKind, ArrangementRef, DesignConfiguration, NestedArrangement,
    OccurrenceOverride, Overrides, ParameterOverride,
};
use crate::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use crate::design::dimension::Dimension;
use crate::design::evaluation::{CurrentState, EvaluationStatus};
use crate::design::feature::{FeatureOperation, OperationFamily};
use crate::design::ids::ConfigurationId;
use crate::design::ops::assembly::{Place, PlaceSet};
use crate::design::ops::body::{Combine, NewComponent};
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::refs::ConfigurationRef;
use crate::design::refs::{Evaluated, Member, Position, StateRef};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::{Anchor, OccurrencePath, PathStep, Picks, Selection, StepRef};
use crate::design::units::{Quantity, ValueKind};
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::presentation::{PresentationItem, PresentationLayer};
use crate::products::{NestedOverride, Occurrence, ProductDefinition, Storage};
use crate::references::InstanceTarget;
use crate::scalar::FiniteReal;
use crate::topology::Color;
use crate::transform::Transform;
use crate::CadIr;
use cadmpeg_core::text::NonBlankString;

fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:effective:{kind}#{key}")).unwrap()
}

fn definition(key: u32) -> ProductDefinitionId {
    id("product-definition", key)
}

fn occurrence(key: u32) -> OccurrenceId {
    id("occurrence", key)
}

fn configuration(key: u32) -> ConfigurationId {
    id("configuration", key)
}

fn shift(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]).unwrap()
}

fn translation(transform: Transform) -> [f64; 3] {
    let rows = transform.affine_rows();
    [rows[0][3], rows[1][3], rows[2][3]]
}

fn path(keys: &[u32]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep {
                occurrence: StepRef::Occurrence(occurrence(*key)),
                configuration: None,
            })
            .collect(),
    )
}

fn scope(key: u32, active: Option<u32>) -> DesignScope {
    DesignScope {
        definition: definition(key),
        roots: Vec::new(),
        active_configuration: active.map(configuration),
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    }
}

fn configuration_of(key: u32, scope: u32) -> DesignConfiguration {
    DesignConfiguration {
        id: configuration(key),
        scope: definition(scope),
        name: cadmpeg_core::text::NonBlankString::new(format!("c{key}")),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

fn placement(owner: usize, key: u32, prototype: u32, at: Transform) -> (usize, Occurrence) {
    (
        owner,
        Occurrence::new(occurrence(key), definition(prototype), Some(at)),
    )
}

/// Definitions 1 (the root), 2, 3, and 4, each placed once below the one
/// before it: occurrence 1 of 2 in 1 at x 10, occurrence 2 of 3 in 2 at
/// y 1, and occurrence 3 of 4 in 3 at z 100. Definitions 1 and 2 have
/// scopes; 1's active configuration is 11, 2's is 21, and 2 also holds 22.
fn assembly() -> CadIr {
    let mut document = CadIr::empty();
    for key in 1..=4 {
        document
            .model
            .product_definitions
            .push(ProductDefinition::new(definition(key), Storage::Embedded));
    }
    for (owner, record) in [
        placement(1, 1, 2, shift(10.0, 0.0, 0.0)),
        placement(2, 2, 3, shift(0.0, 1.0, 0.0)),
        placement(3, 3, 4, shift(0.0, 0.0, 100.0)),
    ] {
        document.model.product_definitions[owner - 1]
            .occurrences
            .push(record.id.clone());
        document.model.occurrences.push(record);
    }
    document.design.scopes = vec![scope(1, Some(11)), scope(2, Some(21))];
    document.design.configurations = vec![
        configuration_of(11, 1),
        configuration_of(21, 2),
        configuration_of(22, 2),
    ];
    document
}

fn configured(document: &mut CadIr, key: u32) -> &mut Overrides {
    &mut document
        .design
        .configurations
        .iter_mut()
        .find(|candidate| candidate.id == configuration(key))
        .unwrap()
        .overrides
}

fn transform_at(document: &CadIr, keys: &[u32]) -> Option<[f64; 3]> {
    document
        .effective_transform(&path(keys))
        .unwrap()
        .map(translation)
}

#[test]
fn a_path_composes_its_placements_in_document_coordinates() {
    let document = assembly();
    assert_eq!(transform_at(&document, &[1]), Some([10.0, 0.0, 0.0]));
    assert_eq!(
        transform_at(&document, &[1, 2, 3]),
        Some([10.0, 1.0, 100.0])
    );
}

#[test]
fn a_link_with_no_placement_or_a_native_step_has_no_transform() {
    let mut document = assembly();
    document.model.occurrences[1].transform = None;
    assert_eq!(transform_at(&document, &[1, 2, 3]), None);
    assert_eq!(transform_at(&document, &[1]), Some([10.0, 0.0, 0.0]));
    let mut native = path(&[1]);
    native.0.push(PathStep {
        occurrence: StepRef::Native(crate::design::names::NativeName {
            codec: crate::codec_id!("test"),
            value: crate::design::names::NativeNameValue::Text(
                cadmpeg_core::text::NonBlankString::new("n2").unwrap(),
            ),
        }),
        configuration: None,
    });
    assert_eq!(document.effective_transform(&native).unwrap(), None);
}

#[test]
fn an_occurrence_resolves_through_the_active_configuration_of_its_scope() {
    let mut document = assembly();
    configured(&mut document, 11).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            transform: Some(shift(20.0, 0.0, 0.0)),
            ..OccurrenceOverride::default()
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([20.0, 1.0, 0.0]));
}

#[test]
fn a_child_resolves_through_the_configuration_its_parent_selects() {
    let mut document = assembly();
    for (key, y) in [(21, 2.0), (22, 3.0)] {
        configured(&mut document, key).occurrences.insert(
            occurrence(2),
            OccurrenceOverride {
                transform: Some(shift(0.0, y, 0.0)),
                ..OccurrenceOverride::default()
            },
        );
    }
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 2.0, 0.0]));
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 3.0, 0.0]));
    let mut stated = path(&[1, 2]);
    stated.0[0].configuration = Some(ConfigurationRef::Local(configuration(21)));
    assert_eq!(
        document
            .effective_transform(&stated)
            .unwrap()
            .map(translation),
        Some([10.0, 2.0, 0.0])
    );
}

/// A requested configuration applies to each occurrence whose scope holds
/// it, in place of the active one and of the one its parent selects; the
/// occurrences of other scopes keep theirs.
#[test]
fn a_requested_configuration_applies_in_the_scope_that_holds_it() {
    let mut document = assembly();
    for (key, y) in [(21, 2.0), (22, 3.0)] {
        configured(&mut document, key).occurrences.insert(
            occurrence(2),
            OccurrenceOverride {
                transform: Some(shift(0.0, y, 0.0)),
                suppressed: Some(key == 22),
                ..OccurrenceOverride::default()
            },
        );
    }
    let resolved = |requested: Option<u32>| {
        let requested = requested.map(configuration);
        document
            .resolved_occurrences(&path(&[1, 2]), requested.as_ref())
            .unwrap()
            .unwrap()
    };
    let active = resolved(None);
    assert_eq!(active.len(), 2);
    assert_eq!(active[0].prototype, definition(2));
    assert_eq!(active[0].suppressed, None);
    assert_eq!(active[1].transform.map(translation), Some([0.0, 2.0, 0.0]));
    assert_eq!(active[1].suppressed, Some(false));
    let requested = resolved(Some(22));
    assert_eq!(
        requested[0].transform.map(translation),
        Some([10.0, 0.0, 0.0])
    );
    assert_eq!(
        requested[1].transform.map(translation),
        Some([0.0, 3.0, 0.0])
    );
    assert_eq!(requested[1].suppressed, Some(true));
    assert_eq!(requested[1].prototype, definition(3));
}

fn nested(keys: &[u32], transform: Option<Transform>, visible: Option<bool>) -> NestedOverride {
    NestedOverride {
        path: path(keys),
        transform,
        suppressed: None,
        visible,
        representation: None,
    }
}

#[test]
fn where_two_occurrences_above_state_one_field_the_outer_value_holds() {
    let mut document = assembly();
    document.model.occurrences[0]
        .overrides
        .push(nested(&[2, 3], Some(shift(0.0, 0.0, 7.0)), None));
    document.model.occurrences[1].overrides.push(nested(
        &[3],
        Some(shift(0.0, 0.0, 5.0)),
        Some(false),
    ));
    assert_eq!(transform_at(&document, &[1, 2, 3]), Some([10.0, 1.0, 7.0]));
    assert_eq!(transform_at(&document, &[2, 3]), Some([0.0, 1.0, 5.0]));
    let target = |keys: &[u32]| InstanceTarget {
        entity: AppearanceTarget::Body(id("body", 1)),
        path: Some(path(keys)),
        state: None,
    };
    assert!(!document.effective_visibility(&target(&[1, 2, 3])).unwrap());
    document.model.occurrences[0]
        .overrides
        .push(nested(&[2, 3], None, Some(true)));
    assert!(document.effective_visibility(&target(&[1, 2, 3])).unwrap());
    assert!(!document.effective_visibility(&target(&[2, 3])).unwrap());
}

#[test]
fn a_configuration_nested_entry_stands_before_the_base_list() {
    let mut document = assembly();
    document.model.occurrences[0]
        .overrides
        .push(nested(&[2], Some(shift(0.0, 4.0, 0.0)), None));
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 4.0, 0.0]));
    configured(&mut document, 11).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            nested: vec![nested(&[2], Some(shift(0.0, 6.0, 0.0)), None)],
            ..OccurrenceOverride::default()
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 6.0, 0.0]));
}

/// `assembly()` with a replacement for definition 2: definition 5, whose
/// occurrence 5 of definition 6 sits at y 7. 5's active configuration 51
/// places occurrence 5 at y 8, and its configuration 52 places it at y 9
/// and hides it. The root also holds configuration 12, which is not active.
fn with_replacement() -> CadIr {
    let mut document = assembly();
    for key in [5, 6] {
        document
            .model
            .product_definitions
            .push(ProductDefinition::new(definition(key), Storage::Embedded));
    }
    let (_, record) = placement(5, 5, 6, shift(0.0, 7.0, 0.0));
    document.model.product_definitions[4]
        .occurrences
        .push(record.id.clone());
    document.model.occurrences.push(record);
    document.design.scopes.push(scope(5, Some(51)));
    for (key, scope) in [(12, 1), (51, 5), (52, 5)] {
        document
            .design
            .configurations
            .push(configuration_of(key, scope));
    }
    for (key, y, visible) in [(51, 8.0, None), (52, 9.0, Some(false))] {
        configured(&mut document, key).occurrences.insert(
            occurrence(5),
            OccurrenceOverride {
                transform: Some(shift(0.0, y, 0.0)),
                visible,
                ..OccurrenceOverride::default()
            },
        );
    }
    document
}

/// Whether the body at `keys` is shown in the current geometry.
fn shown_at(document: &CadIr, keys: &[u32]) -> bool {
    document
        .effective_visibility(&InstanceTarget {
            entity: AppearanceTarget::Body(id("body", 1)),
            path: Some(path(keys)),
            state: None,
        })
        .unwrap()
}

/// The override of configuration `key` that replaces occurrence 1's
/// prototype with definition 5, selecting `selects` of it where stated.
fn replace_in(document: &mut CadIr, key: u32, selects: Option<u32>) {
    configured(document, key).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            prototype: Some(definition(5)),
            configuration: selects.map(|key| ConfigurationRef::Local(configuration(key))),
            ..OccurrenceOverride::default()
        },
    );
}

#[test]
fn an_occurrence_whose_prototype_the_active_configuration_replaces_resolves_in_the_replacement() {
    let mut document = with_replacement();
    replace_in(&mut document, 11, Some(52));
    assert_eq!(transform_at(&document, &[1, 5]), Some([10.0, 9.0, 0.0]));
    assert!(!shown_at(&document, &[1, 5]));

    replace_in(&mut document, 11, None);
    assert_eq!(transform_at(&document, &[1, 5]), Some([10.0, 8.0, 0.0]));
    assert!(shown_at(&document, &[1, 5]));
}

#[test]
fn an_occurrence_whose_prototype_only_another_configuration_replaces_keeps_its_prototype() {
    let mut document = with_replacement();
    replace_in(&mut document, 12, Some(52));
    configured(&mut document, 21).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            transform: Some(shift(0.0, 2.0, 0.0)),
            visible: Some(false),
            ..OccurrenceOverride::default()
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 2.0, 0.0]));
    assert!(!shown_at(&document, &[1, 2]));
}

#[test]
fn a_base_selection_of_the_replaced_prototype_resolves_as_no_selection() {
    let mut document = with_replacement();
    replace_in(&mut document, 11, None);
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    assert_eq!(transform_at(&document, &[1, 5]), Some([10.0, 8.0, 0.0]));
    assert!(shown_at(&document, &[1, 5]));
}

#[test]
fn a_replacement_in_a_parent_configuration_applies_until_the_child_states_its_own() {
    let mut document = with_replacement();
    replace_in(&mut document, 12, Some(52));
    document
        .design
        .configurations
        .iter_mut()
        .find(|candidate| candidate.id == configuration(11))
        .unwrap()
        .parent = Some(configuration(12));
    assert_eq!(transform_at(&document, &[1, 5]), Some([10.0, 9.0, 0.0]));
    assert!(!shown_at(&document, &[1, 5]));

    configured(&mut document, 11).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            prototype: Some(definition(2)),
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            ..OccurrenceOverride::default()
        },
    );
    configured(&mut document, 22).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            transform: Some(shift(0.0, 3.0, 0.0)),
            ..OccurrenceOverride::default()
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 3.0, 0.0]));
}

fn posed(keys: &[u32], at: Transform) -> CurrentState {
    CurrentState {
        at: Position::After(Member::Feature(id("feature", 1))),
        bodies: Vec::new(),
        poses: BTreeMap::from([(path(keys), at)]),
        status: EvaluationStatus::Current,
        native_ref: None,
    }
}

#[test]
fn a_current_pose_places_an_instance_only_in_the_active_configuration() {
    let mut document = assembly();
    document.design.scopes[1]
        .current
        .push(posed(&[2], shift(0.0, 9.0, 0.0)));
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 9.0, 0.0]));
    let mut other = path(&[1, 2]);
    other.0[0].configuration = Some(ConfigurationRef::Local(configuration(22)));
    assert_eq!(
        document
            .effective_transform(&other)
            .unwrap()
            .map(translation),
        Some([10.0, 1.0, 0.0])
    );
}

#[test]
fn a_scope_that_spans_a_definition_poses_its_nested_paths() {
    let mut document = assembly();
    document.design.scopes.truncate(1);
    document.design.scopes[0]
        .current
        .push(posed(&[1, 2], shift(0.0, 8.0, 0.0)));
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 8.0, 0.0]));
    assert_eq!(transform_at(&document, &[2]), Some([0.0, 1.0, 0.0]));
}

fn cube() -> CadIr {
    let mut document = crate::examples::unit_cube().unwrap();
    let assembly = assembly();
    document.model.product_definitions = assembly.model.product_definitions;
    document.model.occurrences = assembly.model.occurrences;
    document.design.scopes = assembly.design.scopes;
    document.design.configurations = assembly.design.configurations;
    document
}

fn color(r: f64) -> Color {
    Color::new(r, 0.0, 0.0, 1.0).unwrap()
}

fn appearance(key: u32, base: Option<Color>) -> Appearance {
    let mut record: Appearance = json::from_value(cadmpeg_core::json!({
        "id": format!("test:effective:appearance#{key}"),
        "properties": {},
        "textures": [],
    }))
    .unwrap();
    record.base_color = base;
    record
}

fn binding(
    key: u32,
    target: InstanceTarget<AppearanceTarget>,
    appearance: u32,
) -> AppearanceBinding {
    AppearanceBinding {
        id: id("appearance-binding", key),
        target,
        appearance: id("appearance", appearance),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    }
}

#[test]
fn a_display_colour_is_explicit_then_bound_then_the_bodys() {
    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let face = document.geometry.faces[0].id.clone();
    let on_face = InstanceTarget::new(AppearanceTarget::Face(face.clone()));
    let on_body = InstanceTarget::new(AppearanceTarget::Body(body.clone()));
    document.geometry.bodies[0].color = None;
    for face in &mut document.geometry.faces {
        face.color = None;
    }
    assert_eq!(document.effective_display_color(&on_face).unwrap(), None);
    document.model.appearances = vec![
        appearance(1, Some(color(0.1))),
        appearance(2, Some(color(0.2))),
        appearance(3, Some(color(0.3))),
    ];
    document.model.appearance_bindings = vec![binding(1, on_body.clone(), 1)];
    assert_eq!(
        document.effective_display_color(&on_face).unwrap(),
        Some(color(0.1))
    );
    document.geometry.bodies[0].color = Some(color(0.4));
    assert_eq!(
        document.effective_display_color(&on_face).unwrap(),
        Some(color(0.4))
    );
    document
        .model
        .appearance_bindings
        .push(binding(2, on_face.clone(), 2));
    assert_eq!(
        document.effective_display_color(&on_face).unwrap(),
        Some(color(0.2))
    );
    let placed = InstanceTarget {
        path: Some(path(&[1])),
        ..on_face.clone()
    };
    document
        .model
        .appearance_bindings
        .push(binding(3, placed.clone(), 3));
    assert_eq!(
        document.effective_display_color(&placed).unwrap(),
        Some(color(0.3))
    );
    assert_eq!(
        document.effective_display_color(&on_face).unwrap(),
        Some(color(0.2))
    );
    document.geometry.faces[0].color = Some(color(0.5));
    assert_eq!(
        document.effective_display_color(&placed).unwrap(),
        Some(color(0.3))
    );
    assert_eq!(
        document.effective_display_color(&on_body).unwrap(),
        Some(color(0.4))
    );
}

#[test]
fn colourless_appearance_is_a_statement_that_blocks_fallback() {
    let mut document = cube();
    let face = document.geometry.faces[0].id.clone();
    document.geometry.faces[0].color = Some(color(0.5));
    document.model.appearances.push(appearance(1, None));
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(face),
        path: Some(path(&[1])),
        state: None,
    };
    document
        .model
        .appearance_bindings
        .push(binding(1, target.clone(), 1));
    assert_eq!(document.effective_display_color(&target).unwrap(), None);
}

#[test]
fn colour_precedence_resolves_occurrences_and_definitions_from_inside_out() {
    use crate::appearance::AppearancePrecedence;

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    document.model.product_definitions[3].bodies.push(body);
    document.geometry.faces[0].color = Some(color(0.1));
    document.model.appearances = vec![
        appearance(1, Some(color(0.2))),
        appearance(2, Some(color(0.3))),
        appearance(3, Some(color(0.4))),
    ];
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1, 2, 3])),
        state: None,
    };
    let mut occurrence_binding = binding(
        1,
        InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(1))),
        1,
    );
    occurrence_binding.precedence = Some(AppearancePrecedence::Nearest);
    document.model.appearance_bindings.push(occurrence_binding);
    document.model.appearance_bindings.push(binding(
        2,
        InstanceTarget::new(AppearanceTarget::Definition(definition(4))),
        2,
    ));
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    document.geometry.faces[0].color = None;
    document.geometry.bodies[0].color = None;
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.3))
    );
    document.model.appearance_bindings[0].precedence = Some(AppearancePrecedence::Outer);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.2))
    );
    document.geometry.faces[0].color = Some(color(0.1));
    let mut nearer = binding(
        3,
        InstanceTarget {
            entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
            path: Some(path(&[1, 2, 3])),
            state: None,
        },
        3,
    );
    nearer.precedence = None;
    document.model.appearance_bindings.push(nearer);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.4))
    );
}

#[test]
fn colour_of_an_instance_body_binding_respects_precedence_and_arena_order() {
    use crate::appearance::AppearancePrecedence;

    let mut document = cube();
    document.geometry.faces[0].color = Some(color(0.1));
    document.model.appearances = vec![
        appearance(1, Some(color(0.2))),
        appearance(2, Some(color(0.3))),
    ];
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1])),
        state: None,
    };
    let body = InstanceTarget {
        entity: AppearanceTarget::Body(document.geometry.bodies[0].id.clone()),
        path: Some(path(&[1])),
        state: None,
    };
    let mut first = binding(1, body.clone(), 1);
    first.precedence = Some(AppearancePrecedence::Nearest);
    let mut second = binding(2, body, 2);
    second.precedence = Some(AppearancePrecedence::Outer);
    document.model.appearance_bindings = vec![first, second];
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    document.model.appearance_bindings[0].precedence = Some(AppearancePrecedence::Outer);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.2))
    );
}

#[test]
fn colour_from_a_display_arrangement_precedes_the_occurrence_binding() {
    use crate::appearance::AppearancePrecedence;
    use crate::design::configuration::{ArrangementAppearance, InstanceAppearance};

    let mut document = cube();
    document.geometry.faces[0].color = Some(color(0.1));
    document.model.appearances = vec![
        appearance(1, Some(color(0.2))),
        appearance(2, Some(color(0.3))),
    ];
    let mut bound = binding(
        1,
        InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(1))),
        1,
    );
    bound.precedence = Some(AppearancePrecedence::Outer);
    document.model.appearance_bindings.push(bound);
    let mut display = arrangement(1, 1, Overrides::default());
    display.kind = Some(ArrangementKind::Display);
    display.appearances.push(ArrangementAppearance {
        path: path(&[1]),
        appearance: Some(InstanceAppearance {
            appearance: id("appearance", 2),
            precedence: AppearancePrecedence::Outer,
        }),
        transparency: None,
    });
    document.design.arrangements.push(display);
    document.design.scopes[0]
        .active_arrangements
        .insert(id("arrangement", 1));
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1])),
        state: None,
    };
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.3))
    );
    document.design.arrangements[0].appearances[0]
        .appearance
        .as_mut()
        .unwrap()
        .precedence = AppearancePrecedence::Nearest;
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    document.design.arrangements[0].appearances[0].appearance = None;
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.2))
    );
}

#[test]
fn colour_arrangement_paths_start_at_the_scope_definition() {
    use crate::appearance::AppearancePrecedence;
    use crate::design::configuration::{ArrangementAppearance, InstanceAppearance};

    let mut document = cube();
    document.design.scopes.truncate(1);
    document.geometry.faces[0].color = Some(color(0.1));
    document
        .model
        .appearances
        .push(appearance(1, Some(color(0.2))));
    let mut display = arrangement(1, 1, Overrides::default());
    display.kind = Some(ArrangementKind::Display);
    display.appearances.push(ArrangementAppearance {
        path: path(&[2]),
        appearance: Some(InstanceAppearance {
            appearance: id("appearance", 1),
            precedence: AppearancePrecedence::Outer,
        }),
        transparency: None,
    });
    document.design.arrangements.push(display);
    document.design.scopes[0]
        .active_arrangements
        .insert(id("arrangement", 1));
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    document.design.arrangements[0].appearances[0].path = path(&[1, 2]);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.2))
    );
}

#[test]
fn colour_of_a_mesh_and_point_cloud_uses_their_own_display_colour() {
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = assembly();
    let mesh = Tessellation::new(
        id("tessellation", 1),
        TessellationMesh::List {
            vertices: Vec::new(),
            triangles: Vec::new(),
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(Meshed::Definition {
        definition: definition(2),
        name: None,
        color: Some(color(0.2)),
        visible: None,
    });
    let target = InstanceTarget::new(AppearanceTarget::Tessellation(mesh.id.clone()));
    document.model.tessellations.push(mesh);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.2))
    );
    let cloud: crate::point_cloud::PointCloud = json::from_value(cadmpeg_core::json!({
        "id": "test:effective:point-cloud#1", "definition": definition(2), "color": color(0.3),
        "positions": [], "normals": [], "colors": [], "channels": []
    }))
    .unwrap();
    let target = InstanceTarget::new(AppearanceTarget::Record {
        arena: NonBlankString::new("point_clouds").unwrap(),
        id: (&cloud.id).into(),
    });
    document.model.point_clouds.push(cloud);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.3))
    );
}

#[test]
fn colour_of_a_body_reaches_edges_only_when_the_body_has_no_faces() {
    use crate::topology::ShellMember;

    let mut document = cube();
    let edge = document.geometry.edges[0].id.clone();
    let target = InstanceTarget::new(AppearanceTarget::Edge(edge.clone()));
    document.geometry.bodies[0].color = Some(color(0.4));
    assert_eq!(document.effective_display_color(&target).unwrap(), None);
    document.geometry.faces.clear();
    document.geometry.shells[0]
        .members
        .push(ShellMember::WireEdge { id: edge });
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.4))
    );
}

#[test]
fn visibility_is_every_stated_gate_combined_with_and() {
    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let face = document.geometry.faces[0].id.clone();
    let placed = InstanceTarget {
        entity: AppearanceTarget::Face(face),
        path: Some(path(&[1, 2])),
        state: None,
    };
    let shown = |document: &CadIr| document.effective_visibility(&placed).unwrap();
    assert!(shown(&document));

    document.geometry.bodies[0].visible = Some(false);
    assert!(!shown(&document));
    document.geometry.bodies[0].visible = Some(true);

    configured(&mut document, 21).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            visible: Some(false),
            ..OccurrenceOverride::default()
        },
    );
    assert!(!shown(&document));
    configured(&mut document, 21).occurrences.clear();

    document.model.appearances = vec![appearance(1, None)];
    let mut hidden = binding(
        1,
        InstanceTarget::new(AppearanceTarget::Body(body.clone())),
        1,
    );
    hidden.visible = Some(false);
    document.model.appearance_bindings = vec![hidden];
    assert!(!shown(&document));
    document.model.appearance_bindings.clear();

    let layer = |items: [InstanceTarget<PresentationItem>; 1]| PresentationLayer {
        id: id("layer", 1),
        name: "l".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: items.into(),
        native_ref: None,
    };
    document.model.presentation_layers =
        vec![layer([InstanceTarget::new(PresentationItem::Body {
            body,
        })])];
    assert!(!shown(&document));
    document.model.presentation_layers =
        vec![layer([InstanceTarget::new(PresentationItem::Occurrence {
            occurrence: occurrence(1),
        })])];
    assert!(!shown(&document));
    document.model.presentation_layers[0].visible = Some(true);
    assert!(shown(&document));
}

/// A hidden layer hides the items of the layers below it through `parent`.
#[test]
fn a_hidden_parent_layer_hides_its_sublayers_items() {
    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let layer = |key: u32,
                 parent: Option<u32>,
                 visible,
                 items: &[InstanceTarget<PresentationItem>]| PresentationLayer {
        id: id("layer", key),
        name: format!("l{key}"),
        parent: parent.map(|key| id("layer", key)),
        description: None,
        visible,
        items: items.iter().cloned().collect(),
        native_ref: None,
    };
    document.model.presentation_layers = vec![
        layer(1, None, Some(false), &[]),
        layer(2, Some(1), None, &[]),
        layer(
            3,
            Some(2),
            Some(true),
            &[InstanceTarget::new(PresentationItem::Body {
                body: body.clone(),
            })],
        ),
    ];
    let target = InstanceTarget::new(AppearanceTarget::Body(body));
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.presentation_layers[0].visible = Some(true);
    assert!(document.effective_visibility(&target).unwrap());
}

#[test]
fn a_layer_occurrence_gate_respects_the_parent_instance_path() {
    let mut document = cube();
    let (owner, record) = placement(1, 4, 2, shift(0.0, 0.0, 0.0));
    document.model.product_definitions[owner - 1]
        .occurrences
        .push(record.id.clone());
    document.model.occurrences.push(record);
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(document.geometry.bodies[0].id.clone()),
        path: Some(path(&[1, 2])),
        state: None,
    };
    document.model.presentation_layers.push(PresentationLayer {
        id: id("layer", 1),
        name: "l".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::from([InstanceTarget {
            entity: PresentationItem::Occurrence {
                occurrence: occurrence(2),
            },
            path: Some(path(&[4])),
            state: None,
        }]),
        native_ref: None,
    });
    assert!(document.effective_visibility(&target).unwrap());
    document.model.presentation_layers[0].each_item_mut(|item| item.path = Some(path(&[1])));
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.presentation_layers[0].each_item_mut(|item| item.path = None);
    assert!(!document.effective_visibility(&target).unwrap());
}

#[test]
fn display_reads_the_configuration_selected_by_the_instance() {
    use crate::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use crate::design::refs::Evaluated;

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let face = document.geometry.faces[0].id.clone();
    document.model.product_definitions[1]
        .bodies
        .push(body.clone());
    document.geometry.faces[0].color = Some(color(0.5));
    document.geometry.bodies[0].visible = Some(true);
    let mut records = document.geometry.clone();
    records.faces[0].color = Some(color(0.3));
    records.bodies[0].visible = Some(false);
    let at = Position::After(Member::Feature(id("feature", 1)));
    document.design.scopes[1].current.push(CurrentState {
        at: at.clone(),
        bodies: vec![body.clone()],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    });
    document.design.evaluations.push(Evaluation {
        id: id("evaluation", 1),
        scope: definition(2),
        configuration: Some(configuration(22)),
        of: Evaluated::State(at),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records,
                owners: BTreeMap::from([(body.clone(), Some(definition(3)))]),
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(face),
        path: Some(path(&[1])),
        state: None,
    };
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.3))
    );
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.product_definitions[2].active = Some(false);
    assert!(document.effective_suppression(&target).unwrap());
    let mut stated = target.clone();
    stated.path.as_mut().unwrap().0[0].configuration =
        Some(ConfigurationRef::Local(configuration(21)));
    assert_eq!(
        document.effective_display_color(&stated).unwrap(),
        Some(color(0.5))
    );
    stated.path.as_mut().unwrap().0[0].configuration =
        Some(ConfigurationRef::Local(configuration(22)));
    assert_eq!(
        document.effective_display_color(&stated).unwrap(),
        Some(color(0.3))
    );
    document.design.evaluations.clear();
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.5))
    );
    assert!(document.effective_visibility(&target).unwrap());
    assert!(!document.effective_suppression(&target).unwrap());
}

#[test]
fn a_definition_mesh_visibility_is_a_display_gate() {
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = assembly();
    let mesh_id = id("tessellation", 1);
    let mesh = Tessellation::new(
        mesh_id,
        TessellationMesh::List {
            vertices: Vec::new(),
            triangles: Vec::new(),
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(Meshed::Definition {
        definition: definition(2),
        name: None,
        color: None,
        visible: Some(false),
    });
    let target = InstanceTarget::new(AppearanceTarget::Tessellation(mesh.id.clone()));
    document.model.tessellations.push(mesh);
    assert!(!document.effective_visibility(&target).unwrap());
    if let Meshed::Definition { visible, .. } = &mut document.model.tessellations[0].of {
        *visible = Some(true);
    }
    assert!(document.effective_visibility(&target).unwrap());
}

#[test]
fn a_point_cloud_visibility_and_its_layer_are_display_gates() {
    let mut document = assembly();
    let cloud: crate::point_cloud::PointCloud = json::from_value(cadmpeg_core::json!({
        "id": "test:effective:point-cloud#1", "definition": definition(2),
        "positions": [], "normals": [], "colors": [], "channels": [], "visible": false
    }))
    .unwrap();
    let target = InstanceTarget::new(AppearanceTarget::Record {
        arena: NonBlankString::new("point_clouds").unwrap(),
        id: (&cloud.id).into(),
    });
    document.model.point_clouds.push(cloud);
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.point_clouds[0].visible = Some(true);
    assert!(document.effective_visibility(&target).unwrap());
    document.model.presentation_layers.push(PresentationLayer {
        id: id("layer", 1),
        name: "cloud".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::from([InstanceTarget::new(
            PresentationItem::PointCloud {
                point_cloud: document.model.point_clouds[0].id.clone(),
            },
        )]),
        native_ref: None,
    });
    assert!(!document.effective_visibility(&target).unwrap());
}

#[test]
fn suppression_resolves_configuration_arrangement_and_nested_overrides() {
    let mut document = assembly();
    let target = InstanceTarget {
        entity: AppearanceTarget::Definition(definition(3)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert!(!document.effective_suppression(&target).unwrap());
    document.model.occurrences[1].suppressed = Some(true);
    assert!(document.effective_suppression(&target).unwrap());
    configured(&mut document, 21).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            suppressed: Some(false),
            ..OccurrenceOverride::default()
        },
    );
    assert!(!document.effective_suppression(&target).unwrap());
    let mut overrides = Overrides::default();
    overrides.occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
    );
    document
        .design
        .arrangements
        .push(arrangement(2, 2, overrides));
    document.design.scopes[1]
        .active_arrangements
        .insert(id("arrangement", 2));
    assert!(document.effective_suppression(&target).unwrap());
    let mut outer = nested(&[2], None, None);
    outer.suppressed = Some(false);
    document.model.occurrences[0].overrides.push(outer);
    assert!(!document.effective_suppression(&target).unwrap());
    document.model.product_definitions[1].active = Some(false);
    assert!(document.effective_suppression(&target).unwrap());
}

fn place(key: u32) -> FeatureOperation {
    FeatureOperation::Place(Box::new(Place {
        occurrence: occurrence(key),
        placement: None,
        scale: None,
        base: None,
        constraints: Vec::new(),
        packaged: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn combine_into(key: u32) -> FeatureOperation {
    FeatureOperation::Combine(Box::new(Combine {
        target: None,
        tools: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        },
        op: None,
        tools_after: None,
        new_component: Some(NewComponent {
            occurrence: occurrence(key),
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn member(key: u32) -> Member {
    Member::Feature(id("feature", key))
}

fn ordered(key: u32, members: Vec<Member>, rollback: Option<Rollback>) -> Container {
    Container::Ordered {
        id: id("container", key),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    }
}

/// [`assembly`] with features 1 and up of `operations`, in `containers`, of
/// which the first is the root of the first scope.
fn with_history(operations: Vec<FeatureOperation>, containers: Vec<Container>) -> CadIr {
    let mut document = assembly();
    document.design.features = (1..)
        .zip(operations)
        .map(|(key, operation)| crate::test_support::bare_feature(id("feature", key), operation))
        .collect();
    document.design.scopes[0].roots = containers[..1]
        .iter()
        .map(|container| container.id().clone())
        .collect();
    document.design.containers = containers;
    document
}

fn absent(document: &CadIr) -> Vec<OccurrenceId> {
    document
        .rolled_back_occurrences()
        .into_iter()
        .cloned()
        .collect()
}

#[test]
fn an_occurrence_exists_from_its_creating_feature_on() {
    let before = |key| Some(Rollback::Before(member(key)));
    for (rollback, expected) in [
        (None, vec![]),
        (Some(Rollback::End), vec![]),
        (before(2), vec![occurrence(2)]),
        (before(1), vec![occurrence(1), occurrence(2)]),
        // A rollback that names no member of its container.
        (before(9), vec![]),
    ] {
        let containers = vec![ordered(1, vec![member(1), member(2)], rollback.clone())];
        let document = with_history(vec![place(1), place(2)], containers);
        assert_eq!(absent(&document), expected, "{rollback:?}");
    }
}

#[test]
fn a_later_placement_creates_nothing() {
    let containers = || {
        vec![ordered(
            1,
            vec![member(1), member(2)],
            Some(Rollback::Before(member(2))),
        )]
    };
    let document = with_history(vec![place(1), place(1)], containers());
    assert!(absent(&document).is_empty());
    let document = with_history(vec![combine_into(1), place(1)], containers());
    assert!(absent(&document).is_empty());
    // A `Combine` creates the occurrence, also where a `Place` is built.
    let document = with_history(vec![place(1), combine_into(1)], containers());
    assert_eq!(absent(&document), [occurrence(1)]);
    let set = FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![occurrence(2), occurrence(3)],
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }));
    let document = with_history(vec![place(1), set], containers());
    assert_eq!(absent(&document), [occurrence(2), occurrence(3)]);
}

#[test]
fn a_cut_and_paste_creates_nothing() {
    let cut = |key| {
        let FeatureOperation::Place(mut cut) = place(key) else {
            panic!("expected a placement")
        };
        cut.source_settings.insert(
            crate::codec_name!("f3d:item_kind"),
            NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste").unwrap())),
        );
        FeatureOperation::Place(cut)
    };
    let absent_before = |operations, key| {
        let containers = vec![ordered(
            1,
            vec![member(1), member(2)],
            Some(Rollback::Before(member(key))),
        )];
        absent(&with_history(operations, containers))
    };
    // The creating feature is not stated.
    let native = || FeatureOperation::unresolved(OperationFamily::Place);
    assert!(absent_before(vec![native(), cut(1)], 2).is_empty());
    assert!(absent_before(vec![native(), cut(1)], 1).is_empty());
    assert!(absent_before(vec![place(1), cut(1)], 2).is_empty());
    assert_eq!(absent_before(vec![place(1), cut(1)], 1), [occurrence(1)]);
}

#[test]
fn the_rollback_of_an_outer_container_excludes_an_ordered_inner_one() {
    let inner = || Member::Container(id("container", 2));
    let outer = || ordered(1, vec![member(2), inner()], Some(Rollback::Before(inner())));
    let nested = ordered(2, vec![member(1)], Some(Rollback::End));
    let document = with_history(vec![place(1), place(2)], vec![outer(), nested]);
    assert_eq!(absent(&document), [occurrence(1)]);
    let unordered = Container::Unordered {
        id: id("container", 2),
        name: None,
        kind: UnorderedKind::Group,
        members: BTreeSet::from([member(1)]),
    };
    let document = with_history(vec![place(1), place(2)], vec![outer(), unordered]);
    assert!(absent(&document).is_empty());
}

#[test]
fn an_instance_after_the_rollback_is_suppressed_in_the_current_state() {
    let containers = |rollback| vec![ordered(1, vec![member(1)], Some(rollback))];
    let mut target = InstanceTarget {
        entity: AppearanceTarget::Definition(definition(3)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    let document = with_history(vec![place(1)], containers(Rollback::End));
    assert!(!document.effective_suppression(&target).unwrap());
    let document = with_history(vec![place(1)], containers(Rollback::Before(member(1))));
    assert!(document.effective_suppression(&target).unwrap());
    target.state = Some(StateRef {
        configuration: None,
        of: Evaluated::State(Position::After(member(1))),
    });
    assert!(!document.effective_suppression(&target).unwrap());
}

#[test]
fn suppression_uses_the_configuration_selected_by_the_parent() {
    let mut document = assembly();
    configured(&mut document, 22).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            suppressed: Some(true),
            ..OccurrenceOverride::default()
        },
    );
    let target = InstanceTarget {
        entity: AppearanceTarget::Definition(definition(3)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert!(!document.effective_suppression(&target).unwrap());
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    assert!(document.effective_suppression(&target).unwrap());
    document
        .design
        .configurations
        .iter_mut()
        .find(|candidate| candidate.id == configuration(22))
        .unwrap()
        .parent = Some(configuration(22));
    assert!(matches!(
        document.effective_suppression(&target),
        Err(crate::design::edit::EditError::ConfigurationCycle(_))
    ));
}

fn arrangement(key: u32, scope: u32, overrides: Overrides) -> Arrangement {
    Arrangement {
        id: id("arrangement", key),
        scope: definition(scope),
        name: NonBlankString::new(format!("a{key}")),
        kind: Some(ArrangementKind::Positional),
        configuration: None,
        overrides,
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

fn moves_occurrence_2(y: f64, visible: Option<bool>) -> Overrides {
    let mut overrides = Overrides::default();
    overrides.occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            transform: Some(shift(0.0, y, 0.0)),
            visible,
            ..OccurrenceOverride::default()
        },
    );
    overrides
}

#[test]
fn an_arrangement_nested_override_resolves_before_configuration_and_base() {
    let mut document = assembly();
    document.model.occurrences[0].overrides.push(nested(
        &[2],
        Some(shift(0.0, 4.0, 0.0)),
        Some(true),
    ));
    configured(&mut document, 11).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            nested: vec![nested(&[2], Some(shift(0.0, 6.0, 0.0)), Some(true))],
            ..OccurrenceOverride::default()
        },
    );
    let mut overrides = Overrides::default();
    overrides.occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            nested: vec![nested(&[2], Some(shift(0.0, 8.0, 0.0)), Some(false))],
            ..OccurrenceOverride::default()
        },
    );
    document
        .design
        .arrangements
        .push(arrangement(1, 1, overrides));
    document.design.scopes[0]
        .active_arrangements
        .insert(id("arrangement", 1));
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 8.0, 0.0]));
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(id("body", 1)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert!(!document.effective_visibility(&target).unwrap());
}

/// An arrangement in force in definition 1 chooses, by a `nested` entry, the
/// arrangement of definition 2 that occurrence 1 shows, in place of the one
/// occurrence 1's own design names; a named entry chooses none.
#[test]
fn a_nested_arrangement_is_in_force_for_the_instance_it_names() {
    let mut document = assembly();
    let mut outer = arrangement(1, 1, Overrides::default());
    outer.nested.push(NestedArrangement {
        path: path(&[1]),
        arrangement: ArrangementRef::Local(id("arrangement", 2)),
    });
    document.design.arrangements = vec![
        outer,
        arrangement(2, 2, moves_occurrence_2(5.0, Some(false))),
        arrangement(3, 2, moves_occurrence_2(3.0, None)),
    ];
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: None,
            arrangements: vec![ArrangementRef::Local(id("arrangement", 3))],
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 3.0, 0.0]));

    document.design.scopes[0]
        .active_arrangements
        .insert(id("arrangement", 1));
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 5.0, 0.0]));
    let placed = InstanceTarget {
        entity: AppearanceTarget::Body(id("body", 1)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert!(!document.effective_visibility(&placed).unwrap());

    document.design.arrangements[0].nested[0].arrangement =
        ArrangementRef::Named(NonBlankString::new("a2".to_owned()).unwrap());
    assert_eq!(transform_at(&document, &[1, 2]), Some([10.0, 3.0, 0.0]));
}

#[test]
fn display_statements_follow_the_instance_selected_state() {
    use crate::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use crate::design::refs::{Evaluated, StateRef};
    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let face = document.geometry.faces[0].id.clone();
    document.model.product_definitions[1]
        .bodies
        .push(body.clone());
    document.geometry.bodies[0].color = None;
    document.geometry.bodies[0].visible = None;
    for face in &mut document.geometry.faces {
        face.color = None;
    }
    let at = Position::After(Member::Feature(id("feature", 1)));
    let state = StateRef {
        configuration: Some(configuration(22)),
        of: Evaluated::State(at.clone()),
    };
    document.design.scopes[1].current.push(CurrentState {
        at,
        bodies: vec![body.clone()],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    });
    document.design.evaluations.push(Evaluation {
        id: id("evaluation", 1),
        scope: definition(2),
        configuration: Some(configuration(22)),
        of: state.of.clone(),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: document.geometry.clone(),
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(face),
        path: Some(path(&[1])),
        state: None,
    };
    document
        .model
        .appearances
        .push(appearance(1, Some(color(0.1))));
    let mut selected = target.clone();
    selected.state = Some(state.clone());
    let mut bound = binding(1, selected, 1);
    bound.visible = Some(false);
    document.model.appearance_bindings.push(bound);
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.appearance_bindings.clear();
    document.model.presentation_layers.push(PresentationLayer {
        id: id("layer", 1),
        name: "l".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::from([InstanceTarget {
            entity: PresentationItem::Body { body: body.clone() },
            path: Some(path(&[1])),
            state: Some(state),
        }]),
        native_ref: None,
    });
    assert!(!document.effective_visibility(&target).unwrap());
    document.model.presentation_layers[0].each_item_mut(|item| {
        item.path = None;
        item.state = None;
    });
    assert!(document.effective_visibility(&target).unwrap());
    document.model.presentation_layers.clear();
    let mut current = binding(2, InstanceTarget::new(target.entity.clone()), 1);
    current.visible = Some(false);
    document.model.appearance_bindings.push(current);
    assert_eq!(document.effective_display_color(&target).unwrap(), None);
    assert!(document.effective_visibility(&target).unwrap());
    let no_path = InstanceTarget::new(target.entity.clone());
    assert_eq!(
        document.effective_display_color(&no_path).unwrap(),
        Some(color(0.1))
    );
    assert!(!document.effective_visibility(&no_path).unwrap());
    document.design.scopes[0].occurrences.clear();
    assert_eq!(
        document.effective_display_color(&target).unwrap(),
        Some(color(0.1))
    );
    assert!(!document.effective_visibility(&target).unwrap());
}

#[test]
fn colours_from_placing_definitions_follow_an_inactive_selected_configuration() {
    use crate::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use crate::design::refs::{Evaluated, StateRef};

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    let face = document.geometry.faces[0].id.clone();
    document.geometry.bodies[0].color = None;
    for face in &mut document.geometry.faces {
        face.color = None;
    }
    document.model.product_definitions[2]
        .bodies
        .push(body.clone());
    document.design.scopes.push(scope(3, Some(31)));
    document
        .design
        .configurations
        .extend([configuration_of(31, 3), configuration_of(32, 3)]);
    let at = Position::After(Member::Feature(id("feature", 1)));
    let state = StateRef {
        configuration: Some(configuration(32)),
        of: Evaluated::State(at.clone()),
    };
    document.design.scopes[2].current.push(CurrentState {
        at,
        bodies: vec![body.clone()],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    });
    document.design.evaluations.push(Evaluation {
        id: id("evaluation", 1),
        scope: definition(3),
        configuration: Some(configuration(32)),
        of: state.of.clone(),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: document.geometry.clone(),
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });
    document.design.scopes[1].occurrences.insert(
        occurrence(2),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(32))),
            arrangements: Vec::new(),
            grounded: None,
            flexible: None,
            parameters: BTreeMap::new(),
        },
    );
    document
        .model
        .appearances
        .push(appearance(1, Some(color(0.7))));
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(face.clone()),
        path: Some(path(&[1, 2])),
        state: None,
    };
    let cases = [
        (AppearanceTarget::Occurrence(occurrence(2)), None),
        (AppearanceTarget::Occurrence(occurrence(1)), None),
        (
            AppearanceTarget::Occurrence(occurrence(2)),
            Some(path(&[1])),
        ),
        (AppearanceTarget::Definition(definition(2)), None),
        (AppearanceTarget::Definition(definition(1)), None),
        (AppearanceTarget::Face(face), Some(path(&[2]))),
        (AppearanceTarget::Body(body), Some(path(&[2]))),
    ];
    for (entity, path) in cases {
        document.model.appearance_bindings = vec![binding(
            1,
            InstanceTarget {
                entity,
                path,
                state: None,
            },
            1,
        )];
        assert_eq!(
            document.effective_display_color(&target).unwrap(),
            Some(color(0.7))
        );
    }
    document.model.appearance_bindings = vec![binding(
        1,
        InstanceTarget::new(AppearanceTarget::Definition(definition(3))),
        1,
    )];
    assert_eq!(document.effective_display_color(&target).unwrap(), None);
    let mut explicit = target.clone();
    explicit.state = Some(state);
    document.model.appearance_bindings = vec![binding(
        1,
        InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(1))),
        1,
    )];
    assert_eq!(document.effective_display_color(&explicit).unwrap(), None);
    let mut one_step = target;
    one_step.path = Some(path(&[2]));
    document.model.appearance_bindings = vec![binding(
        1,
        InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(2))),
        1,
    )];
    assert_eq!(
        document.effective_display_color(&one_step).unwrap(),
        Some(color(0.7))
    );
}

#[test]
fn suppression_of_an_inactive_definitions_body_mesh_and_point_cloud() {
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    document.model.product_definitions[1]
        .bodies
        .push(body.clone());
    document.model.product_definitions[1].active = Some(false);
    let face = document.geometry.faces[0].id.clone();
    for entity in [AppearanceTarget::Body(body), AppearanceTarget::Face(face)] {
        assert!(document
            .effective_suppression(&InstanceTarget::new(entity))
            .unwrap());
    }
    let mesh = Tessellation::new(
        id("tessellation", 1),
        TessellationMesh::List {
            vertices: Vec::new(),
            triangles: Vec::new(),
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(Meshed::definition(definition(2)));
    let mesh_target = InstanceTarget::new(AppearanceTarget::Tessellation(mesh.id.clone()));
    document.model.tessellations.push(mesh);
    assert!(document.effective_suppression(&mesh_target).unwrap());
    let cloud: crate::point_cloud::PointCloud = json::from_value(cadmpeg_core::json!({
        "id": "test:effective:point-cloud#1", "definition": definition(2),
        "positions": [], "normals": [], "colors": [], "channels": []
    }))
    .unwrap();
    let cloud_target = InstanceTarget::new(AppearanceTarget::Record {
        arena: NonBlankString::new("point_clouds").unwrap(),
        id: (&cloud.id).into(),
    });
    document.model.point_clouds.push(cloud);
    assert!(document.effective_suppression(&cloud_target).unwrap());
}

#[test]
fn suppression_reads_the_body_owner_from_the_target_state() {
    use crate::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use crate::design::refs::{Evaluated, StateRef};
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    document.model.product_definitions[2]
        .bodies
        .push(body.clone());
    document.model.product_definitions[1].active = Some(false);
    let of = Evaluated::Tool(id("feature", 1));
    let mut delta = StateDelta {
        records: document.geometry.clone(),
        ..StateDelta::default()
    };
    delta.owners.insert(body.clone(), Some(definition(2)));
    document.design.evaluations.push(Evaluation {
        id: id("evaluation", 1),
        scope: definition(1),
        configuration: None,
        of: of.clone(),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        native_ref: None,
    });
    let state = Some(StateRef {
        configuration: None,
        of,
    });
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(body.clone()),
        path: None,
        state: state.clone(),
    };
    assert!(document.effective_suppression(&target).unwrap());
    assert!(!document
        .effective_suppression(&InstanceTarget::new(AppearanceTarget::Body(body.clone())))
        .unwrap());
    let mesh = Tessellation::new(
        id("tessellation", 1),
        TessellationMesh::List {
            vertices: Vec::new(),
            triangles: Vec::new(),
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(Meshed::Body {
        body,
        faces: Vec::new(),
    });
    let mesh_target = InstanceTarget {
        entity: AppearanceTarget::Tessellation(mesh.id.clone()),
        path: None,
        state,
    };
    document.model.tessellations.push(mesh);
    assert!(document.effective_suppression(&mesh_target).unwrap());
}

#[test]
fn suppression_follows_wire_and_cage_shell_members_to_their_body() {
    use crate::topology::ShellMember;

    let mut document = cube();
    let body = document.geometry.bodies[0].id.clone();
    document.model.product_definitions[1].bodies.push(body);
    document.model.product_definitions[1].active = Some(false);
    let edge = document.geometry.edges[0].id.clone();
    let end = document.geometry.edges[0]
        .vertices()
        .next()
        .unwrap()
        .clone();
    let free = document
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id != end)
        .unwrap()
        .id
        .clone();
    let cage = id::<crate::ids::SubdId>("subd", 1);
    document.geometry.shells[0].members = vec![
        ShellMember::WireEdge { id: edge.clone() },
        ShellMember::FreeVertex { id: free.clone() },
        ShellMember::Subd { id: cage.clone() },
    ];
    for entity in [
        AppearanceTarget::Edge(edge),
        AppearanceTarget::Vertex(end),
        AppearanceTarget::Vertex(free),
        AppearanceTarget::Record {
            arena: NonBlankString::new("subds").unwrap(),
            id: (&cage).into(),
        },
    ] {
        assert!(document
            .effective_suppression(&InstanceTarget::new(entity))
            .unwrap());
    }
}

#[test]
fn suppression_holds_under_an_inactive_definition_that_nothing_places() {
    let mut document = assembly();
    let body: crate::ids::BodyId = id("body", 1);
    let under = InstanceTarget {
        entity: AppearanceTarget::Definition(definition(3)),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert!(!document.effective_suppression(&under).unwrap());
    document.model.product_definitions[0].active = Some(false);
    document.model.product_definitions[0]
        .bodies
        .push(body.clone());
    assert!(document.effective_suppression(&under).unwrap());
    assert!(document
        .effective_suppression(&InstanceTarget::new(AppearanceTarget::Body(body)))
        .unwrap());
}

/// The number that parameter 1 of definition `scope` states in the base and in
/// each of `configured`, read through `keys`.
fn width_through(
    document: &CadIr,
    scope: u32,
    configured_widths: &[(u32, f64)],
    keys: &[u32],
) -> Option<f64> {
    let number = |value: f64| Some(ParameterValue::Number(FiniteReal::new(value).unwrap()));
    let mut document = document.clone();
    document.design.parameters.push(DesignParameter {
        scope: definition(scope),
        value: number(0.0),
        ..crate::validate::design::fixture::parameter(
            "width",
            ValueKind::Quantity(Quantity::LENGTH),
        )
    });
    let width = document.design.parameters[0].id.clone();
    for (key, value) in configured_widths {
        configured(&mut document, *key).parameters.insert(
            width.clone(),
            ParameterOverride {
                expression: None,
                value: number(*value),
            },
        );
    }
    match document.through_cache(&width, &path(keys)).unwrap() {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

/// `assembly()` with a scope of definition 3 whose configurations are 31 and
/// 32. Occurrence 2 selects 31 in the base and 32 in configuration 21.
fn with_third_scope() -> CadIr {
    let mut document = assembly();
    document.design.scopes.push(scope(3, None));
    let selects = |key| Some(ConfigurationRef::Local(configuration(key)));
    for key in [31, 32] {
        document
            .design
            .configurations
            .push(configuration_of(key, 3));
    }
    document.design.scopes[1].occurrences.insert(
        occurrence(2),
        OccurrenceDesign {
            configuration: selects(31),
            ..OccurrenceDesign::default()
        },
    );
    configured(&mut document, 21).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            configuration: selects(32),
            ..OccurrenceOverride::default()
        },
    );
    document
}

#[test]
fn a_parameter_below_a_configuration_by_name_reads_the_active_configuration() {
    let mut document = with_third_scope();
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Named(
                NonBlankString::new("Lost").unwrap(),
            )),
            ..OccurrenceDesign::default()
        },
    );
    let widths = [(31, 1.0), (32, 2.0)];
    assert_eq!(width_through(&document, 3, &widths, &[1, 2]), Some(2.0));
    assert_eq!(width_through(&document, 2, &[(21, 1.0)], &[1]), None);
}

#[test]
fn a_parameter_reads_the_active_configuration_of_the_prototype_in_force() {
    let mut document = with_replacement();
    replace_in(&mut document, 11, None);
    let widths = [(51, 1.0), (52, 2.0)];
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(1.0));
    replace_in(&mut document, 11, Some(52));
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(2.0));
    // The base selection names a configuration of the replaced prototype.
    replace_in(&mut document, 11, None);
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            ..OccurrenceDesign::default()
        },
    );
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(1.0));
}
