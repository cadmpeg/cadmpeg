// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::ids::{AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::appearance::shown_color;

use super::{
    bind, NamedOccurrences, OccurrenceAppearance, OccurrenceAppearances, OwnAppearance, Unstated,
    MAX_BOUND_INSTANCES,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CARRIER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#1";
const MATERIAL: &str = "11111111-2222-3333-4444-555555555555";
const RED: &str = "00000000-2222-3333-4444-555555555555";

fn appearance(visual: &str, red: f64) -> Appearance {
    Appearance {
        id: AppearanceId::mint(format!("test:model:appearance#{visual}"))
            .expect("identity grammar"),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: Some(visual.into()),
        physical_token: None,
        schema: None,
        category: None,
        base_color: Color::new(red, 0.25, 0.25, 1.0),
        properties: BTreeMap::default(),
        textures: Vec::new(),
    }
}

/// The binding that replaces that of the material keeps what identifies the
/// body, and the body takes the colour of the occurrence.
#[test]
fn a_binding_for_every_instance_keeps_the_source_entity_and_channels() {
    bind_in_every_instance(None, 0);
}

/// A body with an appearance of the physical-material library takes the
/// appearance of the occurrence under a charged assumption.
#[test]
fn an_unclear_material_appearance_yields_to_the_occurrence() {
    bind_in_every_instance(Some(OwnAppearance::Unclear), 1);
}

fn bind_in_every_instance(own: Option<OwnAppearance>, unclear: usize) {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let body = ir.geometry.bodies[0].id.clone();
    let (material, red) = (appearance(MATERIAL, 0.5), appearance(RED, 1.0));
    ir.geometry.bodies[0].color = material.base_color;
    let channels = BTreeMap::from([(
        cadmpeg_core::nonblank_literal!("Appearance"),
        "channel".to_owned(),
    )]);
    ir.model.appearance_bindings = vec![AppearanceBinding {
        id: "test:model:appearance-binding#1"
            .to_owned()
            .try_into()
            .expect("identity grammar"),
        target: AppearanceTarget::Body(body.clone()).into(),
        appearance: material.id.clone(),
        precedence: None,
        source_entity_id: Some("0_985".to_owned()),
        visible: None,
        channels: channels.clone(),
        native_ref: None,
    }];
    ir.model.appearances = vec![material, red.clone()];
    let component =
        ProductDefinitionId::mint("test:model:product-definition#component").expect("identity");
    let mut definition = ProductDefinition::new(component.clone(), Storage::Embedded);
    definition.bodies.push(body.clone());
    ir.model.product_definitions = vec![definition];
    let mut occurrence = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#1").expect("identity"),
        component,
        None,
    );
    occurrence.native_ref =
        Some(cadmpeg_ir::ids::Identity::new(CARRIER.to_owned()).expect("identity"));
    ir.model.occurrences = vec![occurrence];

    let mut appearances = OccurrenceAppearances {
        set: vec![OccurrenceAppearance {
            stream: STREAM.to_owned(),
            entity: 600,
            occurrences: NamedOccurrences::Path(vec![1]),
            path_assumed: false,
            version_assumed: false,
            visual: Some(RED.to_owned().try_into().expect("visual token")),
        }],
        ..OccurrenceAppearances::default()
    };
    if let Some(own) = own {
        appearances.insert_own(body.clone(), own);
    }
    let unstated = bind(
        &mut ir,
        &BTreeMap::new(),
        &HashMap::from([(CARRIER, (STREAM, 1))]),
        &appearances,
        MAX_BOUND_INSTANCES,
    );

    let expected = Unstated {
        unclear,
        ..Unstated::default()
    };
    assert_eq!(unstated, expected);
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding")
    };
    assert_eq!(binding.target, AppearanceTarget::Body(body).into());
    assert_eq!(binding.appearance, red.id);
    assert_eq!(binding.source_entity_id.as_deref(), Some("0_985"));
    assert_eq!(binding.channels, channels);
    assert_eq!(shown_color(&ir, &ir.geometry.bodies[0].id), red.base_color);
}

/// A nearer record can name an occurrence without a native record, so the
/// bodies below it keep the appearance of their material and the record above
/// is counted.
#[test]
fn an_instance_below_an_occurrence_without_a_native_record_is_counted() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.appearances = vec![appearance(RED, 1.0)];
    let definition = |key: &str| {
        let id = ProductDefinitionId::mint(format!("test:model:product-definition#{key}"));
        ProductDefinition::new(id.expect("identity"), Storage::Embedded)
    };
    let (mut outer, mut inner) = (definition("outer"), definition("inner"));
    outer.bodies.push(body.clone());
    inner.bodies.push(body.clone());
    let occurrence = |key: &str, of: &ProductDefinition| {
        let id = OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("identity");
        Occurrence::new(id, of.id.clone(), None)
    };
    let (mut above, below) = (occurrence("1", &outer), occurrence("2", &inner));
    above.native_ref = Some(cadmpeg_ir::ids::Identity::new(CARRIER.to_owned()).expect("identity"));
    let parents = BTreeMap::from([(below.id.clone(), above.id.clone())]);
    ir.model.product_definitions = vec![outer, inner];
    ir.model.occurrences = vec![above.clone(), below];

    let appearances = OccurrenceAppearances {
        set: vec![OccurrenceAppearance {
            stream: STREAM.to_owned(),
            entity: 600,
            occurrences: NamedOccurrences::Path(vec![1]),
            path_assumed: false,
            version_assumed: false,
            visual: Some(RED.to_owned().try_into().expect("visual token")),
        }],
        ..OccurrenceAppearances::default()
    };
    let unstated = bind(
        &mut ir,
        &parents,
        &HashMap::from([(CARRIER, (STREAM, 1))]),
        &appearances,
        MAX_BOUND_INSTANCES,
    );

    let expected = Unstated {
        native: 1,
        ..Unstated::default()
    };
    assert_eq!(unstated, expected);
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding")
    };
    assert_eq!(binding.target.entity, AppearanceTarget::Body(body));
    let path = binding.target.path.as_ref().expect("an instance path");
    let [step] = path.0.as_slice() else {
        panic!("one occurrence")
    };
    assert_eq!(step.occurrence, StepRef::Occurrence(above.id));
}

/// A record names occurrences of its own Design stream by their record index.
/// An occurrence of another document can have the same index.
#[test]
fn a_record_names_no_occurrence_of_another_stream() {
    const NESTED: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#2";
    for (stream, bindings) in [(STREAM, 1), ("f3d:Other/BulkStream.dat", 0)] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        let body = ir.geometry.bodies[0].id.clone();
        ir.model.appearances = vec![appearance(RED, 1.0)];
        let definition = |key: &str| {
            let id = ProductDefinitionId::mint(format!("test:model:product-definition#{key}"));
            ProductDefinition::new(id.expect("identity"), Storage::Embedded)
        };
        let (outer, mut inner) = (definition("outer"), definition("inner"));
        inner.bodies.push(body);
        let occurrence = |key: &str, of: &ProductDefinition, native: &str| {
            let id = OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("identity");
            let mut occurrence = Occurrence::new(id, of.id.clone(), None);
            occurrence.native_ref =
                Some(cadmpeg_ir::ids::Identity::new(native.to_owned()).expect("identity"));
            occurrence
        };
        let above = occurrence("1", &outer, CARRIER);
        let below = occurrence("2", &inner, NESTED);
        let parents = BTreeMap::from([(below.id.clone(), above.id.clone())]);
        ir.model.product_definitions = vec![outer, inner];
        ir.model.occurrences = vec![above, below];
        let appearances = OccurrenceAppearances {
            set: vec![OccurrenceAppearance {
                stream: STREAM.to_owned(),
                entity: 600,
                occurrences: NamedOccurrences::Members(vec![2, 1]),
                path_assumed: false,
                version_assumed: false,
                visual: Some(RED.to_owned().try_into().expect("visual token")),
            }],
            ..OccurrenceAppearances::default()
        };
        let unstated = bind(
            &mut ir,
            &parents,
            &HashMap::from([(CARRIER, (STREAM, 1)), (NESTED, (stream, 2))]),
            &appearances,
            MAX_BOUND_INSTANCES,
        );
        assert_eq!(ir.model.appearance_bindings.len(), bindings, "{stream}");
        assert_eq!(unstated.native, 1 - bindings, "{stream}");
    }
}

fn root_appearance() -> OccurrenceAppearances {
    OccurrenceAppearances {
        set: vec![OccurrenceAppearance {
            stream: STREAM.to_owned(),
            entity: 600,
            occurrences: NamedOccurrences::Root,
            path_assumed: false,
            version_assumed: false,
            visual: Some(RED.to_owned().try_into().expect("visual token")),
        }],
        ..OccurrenceAppearances::default()
    }
}

/// A design without occurrences has its bodies in the root component. That
/// its appearance applies to them is assumed.
#[test]
fn an_appearance_of_the_root_component_applies_without_occurrences() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let red = appearance(RED, 1.0);
    ir.geometry.bodies[0].color = None;
    ir.model.appearances = vec![red.clone()];
    ir.model.appearance_bindings = Vec::new();
    ir.model.occurrences = Vec::new();
    let unstated = bind(
        &mut ir,
        &BTreeMap::new(),
        &HashMap::new(),
        &root_appearance(),
        MAX_BOUND_INSTANCES,
    );
    let expected = Unstated {
        root_bodies: 1,
        ..Unstated::default()
    };
    assert_eq!(unstated, expected);
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding")
    };
    let body = ir.geometry.bodies[0].id.clone();
    assert_eq!(binding.target, AppearanceTarget::Body(body).into());
    assert_eq!(binding.precedence, None);
    assert_eq!(shown_color(&ir, &ir.geometry.bodies[0].id), red.base_color);
}

/// The occurrences of a design can be records of another Design stream than the
/// record of the root component. Which bodies it reaches is then unknown.
#[test]
fn a_root_appearance_beside_occurrences_of_another_stream_is_counted() {
    const OTHER: &str = "f3d:Other/BulkStream.dat";
    for (second, native) in [(STREAM, 0), (OTHER, 1)] {
        for bodies_in_root in [true, false] {
            let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
            let body = ir.geometry.bodies[0].id.clone();
            ir.model.appearances = vec![appearance(RED, 1.0)];
            ir.model.appearance_bindings = Vec::new();
            let definition = |key: &str, holds: bool| {
                let id = ProductDefinitionId::mint(format!("test:model:product-definition#{key}"));
                let mut definition =
                    ProductDefinition::new(id.expect("identity"), Storage::Embedded);
                definition.bodies.extend(holds.then(|| body.clone()));
                definition
            };
            let (root, part) = (
                definition("root", bodies_in_root),
                definition("part", !bodies_in_root),
            );
            let occurrence = |key: &str, of: &ProductDefinition| {
                let id =
                    OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("identity");
                Occurrence::new(id, of.id.clone(), None)
            };
            let (whole, mut placed) = (occurrence("root-1", &root), occurrence("1", &part));
            placed.native_ref =
                Some(cadmpeg_ir::ids::Identity::new(CARRIER.to_owned()).expect("identity"));
            let parents = BTreeMap::from([(placed.id.clone(), whole.id.clone())]);
            ir.model.product_definitions = vec![root, part];
            ir.model.occurrences = vec![whole, placed];
            let unstated = bind(
                &mut ir,
                &parents,
                &HashMap::from([(CARRIER, (second, 1))]),
                &root_appearance(),
                MAX_BOUND_INSTANCES,
            );
            let expected = Unstated {
                native,
                root_bodies: usize::from(native == 0 && bodies_in_root),
                ..Unstated::default()
            };
            assert_eq!(unstated, expected, "{second}, {bodies_in_root}");
            assert_eq!(ir.model.appearance_bindings.len(), 1 - native);
        }
    }
}

/// A root appearance that one occurrence takes, and that the bodies directly
/// in the root component do not, because another occurrence is a record of
/// another stream, is counted.
#[test]
fn a_root_appearance_that_only_an_occurrence_takes_is_counted() {
    const OTHER: &str = "f3d:Other/BulkStream.dat:design-component-occurrence#2";
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.appearances = vec![appearance(RED, 1.0)];
    ir.model.appearance_bindings = Vec::new();
    let definition = |key: &str, bodies: &[cadmpeg_ir::ids::BodyId]| {
        let id = ProductDefinitionId::mint(format!("test:model:product-definition#{key}"));
        let mut definition = ProductDefinition::new(id.expect("identity"), Storage::Embedded);
        definition.bodies = bodies.to_vec();
        definition
    };
    let bodies = [body];
    let (root, part, empty) = (
        definition("root", &bodies),
        definition("part", &bodies),
        definition("empty", &[]),
    );
    let occurrence = |key: &str, of: &ProductDefinition, native: Option<&str>| {
        let id = OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("identity");
        let mut occurrence = Occurrence::new(id, of.id.clone(), None);
        occurrence.native_ref = native
            .map(|native| cadmpeg_ir::ids::Identity::new(native.to_owned()).expect("identity"));
        occurrence
    };
    let whole = occurrence("root-1", &root, None);
    let placed = occurrence("1", &part, Some(CARRIER));
    let other = occurrence("2", &empty, Some(OTHER));
    let parents = BTreeMap::from([
        (placed.id.clone(), whole.id.clone()),
        (other.id.clone(), whole.id.clone()),
    ]);
    ir.model.product_definitions = vec![root, part, empty];
    ir.model.occurrences = vec![whole, placed.clone(), other];
    let unstated = bind(
        &mut ir,
        &parents,
        &HashMap::from([
            (CARRIER, (STREAM, 1)),
            (OTHER, ("f3d:Other/BulkStream.dat", 2)),
        ]),
        &root_appearance(),
        MAX_BOUND_INSTANCES,
    );
    let expected = Unstated {
        native: 1,
        ..Unstated::default()
    };
    assert_eq!(unstated, expected);
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding")
    };
    let path = binding.target.path.as_ref().expect("an instance path");
    let [step] = path.0.as_slice() else {
        panic!("one occurrence")
    };
    assert_eq!(step.occurrence, StepRef::Occurrence(placed.id));
}

const LOWER: &str = "abcdef01-2222-3333-4444-555555555555";
const UPPER: &str = "ABCDEF01-2222-3333-4444-555555555555";

/// The outcome for a design without occurrences whose root component has the
/// appearances `tokens`, of which `lower` and `upper` give the red component
/// of two assets, and the red component of the bound appearance.
fn with_two_assets(tokens: &[&str], lower: f64, upper: f64) -> (Unstated, Vec<f64>) {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    ir.model.appearances = vec![appearance(LOWER, lower), appearance(UPPER, upper)];
    ir.model.appearance_bindings = Vec::new();
    ir.model.occurrences = Vec::new();
    let mut appearances = OccurrenceAppearances::default();
    for token in tokens {
        let mut one = root_appearance();
        one.set[0].visual = Some((*token).to_owned().try_into().expect("visual token"));
        appearances.extend(one);
    }
    let unstated = bind(
        &mut ir,
        &BTreeMap::new(),
        &HashMap::new(),
        &appearances,
        MAX_BOUND_INSTANCES,
    );
    let shown = ir.model.appearance_bindings.iter().map(|binding| {
        let mut appearances = ir.model.appearances.iter();
        appearances
            .find(|appearance| appearance.id == binding.appearance)
            .and_then(|appearance| appearance.base_color)
            .expect("a colour")
            .r()
    });
    let shown = shown.collect();
    (unstated, shown)
}

/// Two appearances can have the token of a record in another letter case. The
/// one with the letter case of the record holds, and then the first one when
/// both show the same.
#[test]
fn a_record_whose_token_two_appearances_have_takes_one_or_is_counted() {
    const MIXED: &str = "Abcdef01-2222-3333-4444-555555555555";
    let assumed = || Unstated {
        root_bodies: 1,
        tokens: 1,
        ..Unstated::default()
    };
    let several = Unstated {
        several: 1,
        ..Unstated::default()
    };
    for (token, upper, expected) in [
        (LOWER, 0.5, (assumed(), vec![1.0])),
        (UPPER, 0.5, (assumed(), vec![0.5])),
        (MIXED, 1.0, (assumed(), vec![1.0])),
        (MIXED, 0.5, (several, Vec::new())),
    ] {
        assert_eq!(
            with_two_assets(&[token], 1.0, upper),
            expected,
            "{token}, {upper}"
        );
    }
}

/// Two records of one component name two appearances when their tokens differ
/// in letter case. The second is no repetition of the first.
#[test]
fn a_second_record_with_the_token_in_another_letter_case_is_counted() {
    let (unstated, shown) = with_two_assets(&[LOWER, UPPER], 1.0, 0.5);
    let expected = Unstated {
        native: 1,
        root_bodies: 1,
        tokens: 1,
        ..Unstated::default()
    };
    assert_eq!((unstated, shown), (expected, vec![1.0]));
}

/// The instances past the limit take no appearance, and the record is counted.
#[test]
fn an_instance_past_the_limit_is_counted() {
    for (limit, bindings) in [(0, 0), (1, 1)] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        ir.model.appearances = vec![appearance(RED, 1.0)];
        ir.model.appearance_bindings = Vec::new();
        ir.model.occurrences = Vec::new();
        let unstated = bind(
            &mut ir,
            &BTreeMap::new(),
            &HashMap::new(),
            &root_appearance(),
            limit,
        );
        assert_eq!(ir.model.appearance_bindings.len(), bindings);
        assert_eq!(unstated.native, 1 - bindings);
    }
}

/// The greater origin holds in either order.
#[test]
fn a_stated_origin_replaces_an_assumed_one() {
    let body = cadmpeg_ir::examples::unit_cube()
        .expect("synthetic cube")
        .geometry
        .bodies[0]
        .id
        .clone();
    let (set, assumed) = (OwnAppearance::Set, OwnAppearance::Assumed);
    let (unclear, undecoded) = (OwnAppearance::Unclear, OwnAppearance::Undecoded);
    for (origins, expected) in [
        ([set, assumed], set),
        ([assumed, set], set),
        ([assumed, assumed], assumed),
        ([unclear, assumed], assumed),
        ([assumed, unclear], assumed),
        ([undecoded, unclear], unclear),
        ([undecoded, set], set),
    ] {
        let mut appearances = OccurrenceAppearances::default();
        for origin in origins {
            appearances.insert_own(body.clone(), origin);
        }
        assert_eq!(appearances.own.get(&body), Some(&expected));
    }
}
