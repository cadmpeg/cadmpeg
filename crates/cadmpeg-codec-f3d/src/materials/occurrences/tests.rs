// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::Color;

use super::{
    bind, NamedOccurrences, OccurrenceAppearance, OccurrenceAppearances, OwnAppearance, Unstated,
    MAX_BOUND_INSTANCES,
};

const RECORD: &str = "f3d:Design/BulkStream.dat record 600";
const STREAM: &str = "f3d:Design/BulkStream.dat";
const CARRIER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#1";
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
            &BTreeSet::new(),
            MAX_BOUND_INSTANCES,
        );
        assert_eq!(ir.model.appearance_bindings.len(), bindings, "{stream}");
        assert_eq!(unstated.native.count(), 1 - bindings, "{stream}");
        if bindings == 0 {
            assert_eq!(unstated.native, [RECORD].into_iter().collect());
            let losses = unstated.losses();
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::OccurrenceAppearanceNative.kind()
            );
        }
    }
}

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
                &BTreeSet::new(),
                MAX_BOUND_INSTANCES,
            );
            let expected = Unstated {
                native: std::iter::repeat_n(RECORD, native).collect(),
                root_bodies: (native == 0 && bodies_in_root)
                    .then_some(body.as_str())
                    .into_iter()
                    .collect(),
                ..Unstated::default()
            };
            assert_eq!(unstated, expected, "{second}, {bodies_in_root}");
            assert_eq!(ir.model.appearance_bindings.len(), 1 - native);
        }
    }
}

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
        &BTreeSet::new(),
        MAX_BOUND_INSTANCES,
    );
    let expected = Unstated {
        native: [RECORD].into_iter().collect(),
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

/// The token of the occurrence has no asset. Its identifiers are bound where
/// the body has no decoded appearance, and never replace one.
#[test]
fn an_undecoded_occurrence_appearance_is_native_and_replaces_no_appearance() {
    let own = appearance("11111111-2222-3333-4444-555555555555", 0.5);
    let undecoded = Appearance {
        base_color: None,
        ..appearance(RED, 1.0)
    };
    let own_undecoded = Appearance {
        base_color: None,
        ..appearance("22222222-2222-3333-4444-555555555555", 1.0)
    };
    for (origin, bound_first) in [
        (None, None),
        (Some(OwnAppearance::Unclear), Some(&own)),
        (Some(OwnAppearance::Undecoded), Some(&own)),
        (Some(OwnAppearance::Undecoded), None),
        (Some(OwnAppearance::Unclear), Some(&own_undecoded)),
    ] {
        let shown = bound_first == Some(&own);
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        let body = ir.geometry.bodies[0].id.clone();
        ir.model.appearances = vec![own.clone(), undecoded.clone(), own_undecoded.clone()];
        ir.model.appearance_bindings = Vec::new();
        let mut appearances = root_appearance();
        if let Some(origin) = origin {
            appearances.insert_own(body.clone(), origin);
        }
        if let Some(first) = bound_first {
            ir.model
                .appearance_bindings
                .push(cadmpeg_test_support::appearance::bare_binding(
                    "test:model:appearance-binding#own",
                    cadmpeg_ir::appearance::AppearanceTarget::Body(body.clone()),
                    first.id.clone(),
                ));
        }
        let unstated = bind(
            &mut ir,
            &BTreeMap::new(),
            &HashMap::new(),
            &appearances,
            &BTreeSet::from([undecoded.id.clone(), own_undecoded.id.clone()]),
            MAX_BOUND_INSTANCES,
        );
        let expected = Unstated {
            native: [RECORD].into_iter().collect(),
            root_bodies: (!shown).then_some(body.as_str()).into_iter().collect(),
            ..Unstated::default()
        };
        assert_eq!(unstated, expected, "{origin:?}");
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding")
        };
        let bound = if shown { &own } else { &undecoded };
        assert_eq!(binding.appearance, bound.id, "{origin:?}");
    }
}

/// One of two instances of a body takes the identifiers of a token without an
/// asset. They would hide a colour that the body states itself.
#[test]
fn an_undecoded_appearance_of_one_instance_hides_no_colour_of_the_body() {
    const SECOND: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#2";
    let undecoded = Appearance {
        base_color: None,
        ..appearance(RED, 1.0)
    };
    for (color, of_every_instance, bindings) in [
        (None, false, 1),
        (Color::new(0.0, 0.0, 1.0, 1.0), false, 0),
        (Color::new(0.0, 0.0, 1.0, 1.0), true, 1),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        ir.geometry.bodies[0].color = color;
        ir.model.appearances = vec![undecoded.clone()];
        ir.model.appearance_bindings = Vec::new();
        let part = ProductDefinitionId::mint("test:model:product-definition#part");
        let mut part = ProductDefinition::new(part.expect("identity"), Storage::Embedded);
        part.bodies.push(ir.geometry.bodies[0].id.clone());
        ir.model.occurrences = [("1", CARRIER), ("2", SECOND)]
            .map(|(key, native)| {
                let id = OccurrenceId::mint(format!("test:model:occurrence#{key}"));
                let mut placed = Occurrence::new(id.expect("identity"), part.id.clone(), None);
                let native = cadmpeg_ir::ids::Identity::new(native.to_owned());
                placed.native_ref = Some(native.expect("identity"));
                placed
            })
            .to_vec();
        ir.model.product_definitions = vec![part];
        let mut appearances = root_appearance();
        appearances.set[0].path_assumed = true;
        appearances.set[0].version_assumed = true;
        if !of_every_instance {
            appearances.set[0].occurrences = NamedOccurrences::Path(vec![1]);
        }
        let unstated = bind(
            &mut ir,
            &BTreeMap::new(),
            &HashMap::from([(CARRIER, (STREAM, 1)), (SECOND, (STREAM, 2))]),
            &appearances,
            &BTreeSet::from([undecoded.id.clone()]),
            MAX_BOUND_INSTANCES,
        );
        assert_eq!(unstated.native, [RECORD].into_iter().collect());
        assert_eq!(unstated.paths.count(), bindings, "{color:?}");
        assert_eq!(unstated.versions.count(), bindings, "{color:?}");
        assert_eq!(ir.model.appearance_bindings.len(), bindings, "{color:?}");
        assert_eq!(ir.geometry.bodies[0].color, color);
    }
}

/// Two records give both instances of a body the same appearance. The second
/// record also names an instance of a coloured body, which does not take it.
#[test]
fn each_record_of_one_binding_keeps_its_assumption() {
    let undecoded = Appearance {
        base_color: None,
        ..appearance(RED, 1.0)
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let mut colored = ir.geometry.bodies[0].clone();
    colored.id = BodyId::mint("test:brep:body#colored").expect("identity");
    colored.color = Color::new(0.0, 0.0, 1.0, 1.0);
    ir.geometry.bodies[0].color = None;
    ir.geometry.bodies.push(colored);
    ir.model.appearances = vec![undecoded.clone()];
    ir.model.appearance_bindings = Vec::new();
    let parts = ir.geometry.bodies.iter().zip(["plain", "colored"]);
    let parts = parts.map(|(body, key)| {
        let id = ProductDefinitionId::mint(format!("test:model:product-definition#{key}"));
        let mut part = ProductDefinition::new(id.expect("identity"), Storage::Embedded);
        part.bodies.push(body.id.clone());
        part
    });
    let parts = parts.collect::<Vec<_>>();
    let natives =
        [1, 2, 3, 4].map(|record| format!("{STREAM}:design-component-occurrence#{record}"));
    ir.model.occurrences = natives
        .iter()
        .zip([0, 0, 1, 1])
        .map(|(native, part): (&String, usize)| {
            let key = native.rsplit('#').next().expect("record");
            let id = OccurrenceId::mint(format!("test:model:occurrence#{key}"));
            let mut placed = Occurrence::new(id.expect("identity"), parts[part].id.clone(), None);
            let native = cadmpeg_ir::ids::Identity::new(native.clone());
            placed.native_ref = Some(native.expect("identity"));
            placed
        })
        .collect();
    ir.model.product_definitions = parts;
    let [_, second, inside, _] = ir.model.occurrences.as_slice() else {
        panic!("four occurrences")
    };
    let parents = BTreeMap::from([(inside.id.clone(), second.id.clone())]);
    let carriers = natives.iter().zip(1..);
    let carriers = carriers.map(|(native, record)| (native.as_str(), (STREAM, record)));
    let mut appearances = root_appearance();
    appearances.set[0].occurrences = NamedOccurrences::Path(vec![1]);
    let mut further = appearances.set[0].clone();
    further.entity = 601;
    further.occurrences = NamedOccurrences::Path(vec![2]);
    further.version_assumed = true;
    appearances.set.push(further);
    let unstated = bind(
        &mut ir,
        &parents,
        &carriers.collect(),
        &appearances,
        &BTreeSet::from([undecoded.id.clone()]),
        MAX_BOUND_INSTANCES,
    );
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    let further = "f3d:Design/BulkStream.dat record 601";
    assert_eq!(unstated.versions, [further].into_iter().collect());
}
