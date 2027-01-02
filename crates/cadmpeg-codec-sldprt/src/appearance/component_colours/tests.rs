// SPDX-License-Identifier: Apache-2.0
//! The colours of the components of an appearance stream.

use super::{body_identity, visual_states, FaceScope, Layer, Possible};
use crate::carchive::display_states::{DisplayState, DisplayStates};
use crate::carchive::reader::{WalkedEntity, WalkedFaceHop};
use crate::layout::visual_component_named_bodies as prefix;
use crate::test_support::visual_states::{Shown, VisualStates};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

fn body_prefix(kind: u32, identity: u32, earlier: u32) -> Vec<u8> {
    let mut bytes = vec![0; prefix::LEN];
    bytes[prefix::CLASS_TOKEN..prefix::CLASS_TOKEN + 2].copy_from_slice(&0x8023_u16.to_le_bytes());
    for (at, word) in [
        (prefix::KIND, kind),
        (prefix::BODY, identity),
        (prefix::EARLIER_BODY, earlier),
    ] {
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[test]
fn a_body_component_states_its_body_and_an_earlier_one() {
    let solid = |bytes: &[u8]| body_identity("moCompSolidBody_c", bytes);
    let surface = |bytes: &[u8]| body_identity(super::SURFACE_CLASS, bytes);
    let bytes = body_prefix(0, 907, 907);
    assert_eq!(solid(&bytes), Some([907, 907]));
    assert_eq!(surface(&bytes), None);
    assert_eq!(surface(&body_prefix(4, 907, 31)), Some([907, 31]));
    assert_eq!(solid(&body_prefix(4, 907, 31)), None);
    assert_eq!(solid(&body_prefix(0, 0, 907)), None);
    // A stream with many objects has the class tag in its long form.
    let mut long = crate::word::class_tag_bytes(40_000);
    long.extend(&bytes[prefix::ZERO_PADDING..]);
    assert_eq!(solid(&long), Some([907, 907]));
    for at in prefix::ZERO_PADDING..prefix::KIND {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert_eq!(solid(&changed), None);
    }
    for n in 0..prefix::LEN {
        assert_eq!(solid(&bytes[..n]), None);
    }
}

#[test]
fn a_body_component_names_the_faces_of_a_current_body_or_none() {
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::{Region, Shell};
    let body = |owner: u32| mint::<BodyId>(&format!("sldprt:brep:body#{owner}"));
    let mut ir = cadmpeg_ir::CadIr::empty();
    for owner in 1..=3 {
        let region = mint::<RegionId>(&format!("sldprt:brep:region#{owner}"));
        let shell = mint::<ShellId>(&format!("sldprt:brep:shell#{owner}"));
        let shells = vec![shell.clone()];
        ir.geometry
            .regions
            .push(Region::new(region.clone(), body(owner), shells));
        ir.geometry.shells.push(Shell::new(shell.clone(), region));
        for number in [10 * owner, 10 * owner + 1] {
            let mut face = topology_face(number, None);
            face.shell = shell.clone();
            ir.geometry.faces.push(face);
        }
    }
    let read = crate::design_read::DesignRead::default();
    let identity = |owner: u32, values: &[u32]| crate::brep::attrib::NativeIdentity {
        target: body(owner),
        values: values.to_vec(),
    };
    let named = |bytes: &[u8], identities: &[crate::brep::attrib::NativeIdentity<BodyId>]| {
        let inputs = super::Inputs {
            geometry: &ir.geometry,
            read: &read,
            histories: &[],
            lanes: &[],
            faces: &[],
            bodies: identities,
        };
        super::ScopeBodies::new(&inputs, &[body(1), body(2)].into())
            .named("moCompSolidBody_c", bytes)
    };
    let faces = |numbers: [u32; 2]| Some(numbers.map(face).into());
    let bodies = [identity(1, &[907]), identity(2, &[31]), identity(3, &[55])];
    assert_eq!(named(&body_prefix(0, 907, 12), &bodies), faces([10, 11]));
    assert_eq!(named(&body_prefix(0, 31, 907), &bodies), faces([20, 21]));
    assert_eq!(named(&body_prefix(0, 12, 13), &bodies), Some([].into()));
    assert_eq!(named(&body_prefix(0, 55, 55), &bodies), Some([].into()));
    assert_eq!(named(&body_prefix(0, 12, 31), &bodies), None);
    assert_eq!(named(&body_prefix(0, 12, 13), &bodies[..1]), None);
    let twice = [identity(1, &[907]), identity(2, &[907])];
    assert_eq!(named(&body_prefix(0, 907, 907), &twice), None);
}

fn configuration(
    id: u32,
    name: &str,
    active: bool,
) -> crate::design_read::configurations::Configuration {
    crate::design_read::configurations::Configuration {
        id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
            "sldprt:model:configuration#{id}"
        ))
        .unwrap(),
        ordinal: id,
        active,
        source_index: None,
        name: Some(name.into()),
        material: None,
        properties: BTreeMap::new(),
        bodies: Some(
            vec![cadmpeg_ir::ids::BodyId::mint(format!("sldprt:brep:body#{id}")).unwrap()]
                .try_into()
                .unwrap(),
        ),
        native_ref: None,
    }
}

const NO_STATE: Result<u32, &str> = Err("the active configuration shows no single display state");

fn display_states(rows: &[(u32, u32)], names: &[&str]) -> DisplayStates {
    let states = (1..).zip(names).map(|(key, name)| DisplayState {
        key,
        name: (*name).to_owned(),
    });
    DisplayStates {
        shown: rows.to_vec(),
        states: states.collect(),
    }
}

fn shown(
    configurations: &[crate::design_read::configurations::Configuration],
    rows: &[(u32, u32)],
) -> Result<u32, &'static str> {
    let names = ["<Variant_A>_Bright", "<Variant_B>_Bright", "Dim"];
    super::shown_state(&display_states(rows, &names), configurations)
}

#[test]
fn the_only_display_state_is_the_one_shown_and_several_leave_it_open() {
    let part = [with_id(configuration(0, "Default", true), 0)];
    let taken = |rows: &[(u32, u32)], names: &[&str]| {
        let taken = super::taken_state(&display_states(rows, names), &part);
        (taken.key, taken.assumed.is_some())
    };
    assert_eq!(taken(&[(0, 1)], &["A"]), (Some(1), false));
    for rows in [&[][..], &[(0, 9)], &[(7, 1)], &[(0, 1), (0, 9)]] {
        assert_eq!(taken(rows, &["A"]), (Some(1), true), "{rows:?}");
        assert_eq!(taken(rows, &["A", "B"]), (None, true), "{rows:?}");
    }
}

fn with_id(
    mut configuration: crate::design_read::configurations::Configuration,
    id: u32,
) -> crate::design_read::configurations::Configuration {
    configuration.properties.insert(
        cadmpeg_core::text::NonBlankString::new("id").unwrap(),
        id.to_string(),
    );
    configuration
}

#[test]
fn the_row_of_the_active_configuration_states_the_display_state_that_it_shows() {
    let configurations = [
        with_id(configuration(0, "Variant_A", false), 0),
        with_id(configuration(1, "Variant_B", true), 4),
    ];
    assert_eq!(shown(&configurations, &[(0, 1), (4, 3)]), Ok(3));
    assert_eq!(shown(&configurations, &[(4, 1), (0, 3)]), Ok(1));
    assert_eq!(shown(&configurations, &[(0, 1), (1, 3)]), NO_STATE);
    assert_eq!(shown(&configurations, &[(4, 1), (4, 3)]), NO_STATE);
    assert_eq!(shown(&configurations, &[(4, 3), (7, 9), (4, 3)]), Ok(3));
    assert_eq!(shown(&configurations, &[(0, 1), (4, 9)]), NO_STATE);
}

#[test]
fn one_display_state_for_every_configuration_needs_no_active_configuration() {
    let configurations = [
        configuration(0, "Variant_A", true),
        configuration(1, "Variant_B", true),
    ];
    assert_eq!(shown(&configurations, &[(0, 2), (4, 2)]), Ok(2));
    assert_eq!(shown(&[], &[(0, 3)]), Ok(3));
    let known = [with_id(configuration(0, "Variant_A", true), 3)];
    assert_eq!(shown(&known, &[(3, 1), (5, 1)]), Ok(1));
    assert_eq!(shown(&known, &[(5, 1)]), NO_STATE);
    for rows in [&[(0, 1), (4, 2)][..], &[]] {
        let expected = Err("no single configuration is active");
        assert_eq!(shown(&configurations, rows), expected);
    }
    assert_eq!(shown(&configurations, &[(0, 9)]), NO_STATE);
}

#[test]
fn the_name_of_a_display_state_selects_where_the_configuration_states_no_identifier() {
    let configurations = [
        configuration(3, "Variant_A", true),
        configuration(5, "Variant_B", false),
    ];
    let names = ["<Variant_A>_Bright", "<Variant_B>_Bright", "Dim"];
    let taken = |rows: &[(u32, u32)]| {
        let taken = super::taken_state(&display_states(rows, &names), &configurations);
        (taken.key, taken.assumed)
    };
    let assumed = NO_STATE.err();
    assert_eq!(taken(&[(0, 1), (1, 2)]), (Some(1), assumed));
    assert_eq!(taken(&[(0, 2), (1, 3)]), (None, assumed));
    assert_eq!(taken(&[(0, 3), (1, 3)]), (Some(3), None));
}

fn topology_face(owner: u32, colour: Option<[u8; 3]>) -> cadmpeg_ir::topology::Face {
    use cadmpeg_ir::topology::{FaceLoops, Sense};
    cadmpeg_ir::topology::Face {
        color: colour.map(|[r, g, b]| Color::from_rgba8(r, g, b, 255)),
        ..cadmpeg_ir::topology::Face::new(
            FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap(),
            mint::<cadmpeg_ir::ids::ShellId>("sldprt:brep:shell#1"),
            mint::<cadmpeg_ir::ids::SurfaceId>("sldprt:brep:surf#1"),
            Sense::Forward,
            FaceLoops::Unspecified { loops: Vec::new() },
        )
    }
}

const STAMP: u32 = 0x5856_43d3;
const RED: [u8; 3] = [0xff, 0, 0];

/// A face of a scope: its number, its identity list and its stored colour.
type ScopeFace<'a> = (u32, &'a [u32], Option<[u8; 3]>);

/// What a component names in a scope of `faces`, each with its identity list and its stored colour.
fn face_scope(
    entity: Option<&WalkedEntity>,
    faces: &[ScopeFace<'_>],
    colour: [u8; 3],
) -> FaceScope {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.faces = faces
        .iter()
        .map(|(owner, _, stored)| topology_face(*owner, *stored))
        .collect();
    let identities: Vec<_> = faces
        .iter()
        .filter(|(_, list, _)| !list.is_empty())
        .map(|(owner, list, _)| crate::brep::attrib::NativeIdentity {
            target: face(*owner),
            values: list.to_vec(),
        })
        .collect();
    let read = crate::design_read::DesignRead::default();
    let inputs = super::Inputs {
        geometry: &ir.geometry,
        read: &read,
        histories: &[],
        lanes: &[],
        faces: &identities,
        bodies: &[],
    };
    // Face 99 is of another configuration.
    let scope = faces
        .iter()
        .filter(|(owner, ..)| *owner != 99)
        .map(|(owner, ..)| face(*owner))
        .collect();
    super::appearance_face(
        entity,
        &super::ScopeFaces::new(&inputs, &scope),
        Color::from_rgba8(colour[0], colour[1], colour[2], 255),
    )
}

fn face(owner: u32) -> FaceId {
    mint(&format!("sldprt:brep:face#{owner}"))
}

fn confirmed(owners: &[u32]) -> FaceScope {
    FaceScope::Confirmed(owners.iter().map(|owner| face(*owner)).collect())
}

fn unresolved(reason: &'static str, faces: Possible) -> FaceScope {
    FaceScope::Unresolved(format!("37:{STAMP}"), reason, faces)
}

#[test]
fn a_face_component_names_the_faces_whose_list_starts_with_its_identity() {
    let list = [74, 37, STAMP, 0, 2];
    let named =
        |faces: &[ScopeFace<'_>]| face_scope(Some(&WalkedEntity::Face(list.to_vec())), faces, RED);
    let longer = [74, 37, STAMP, 0, 2, 0, 1];
    let class = [72, 37, STAMP, 0, 2];
    assert_eq!(named(&[(17, &list, Some(RED))]), confirmed(&[17]));
    assert_eq!(named(&[(17, &longer, Some(RED))]), confirmed(&[17]));
    assert_eq!(
        named(&[(17, &list, Some(RED)), (23, &class, Some(RED))]),
        confirmed(&[17])
    );
    assert_eq!(
        named(&[(17, &list, Some(RED)), (23, &longer, Some(RED))]),
        confirmed(&[17, 23])
    );
    assert_eq!(
        named(&[(17, &list, Some(RED)), (23, &list, Some([1, 2, 3]))]),
        confirmed(&[17])
    );
    assert_eq!(
        named(&[(17, &list, Some(RED)), (99, &list, Some(RED))]),
        confirmed(&[17])
    );
    assert_eq!(
        named(&[(17, &list, Some(RED)), (23, &longer, None)]),
        unresolved(
            "the identity of the component names several current faces",
            Possible::Named([face(23)].into())
        )
    );
    assert_eq!(
        named(&[(17, &list, None), (23, &list, Some([1, 2, 3]))]),
        unresolved(
            "the identity of the component names several current faces",
            Possible::Named([face(17), face(23)].into())
        )
    );
}

#[test]
fn a_face_component_without_a_named_face_is_open_to_a_face_without_identity_and_colour() {
    let list = [74, 37, STAMP, 0, 2];
    let entity = WalkedEntity::Face(list.to_vec());
    let other = [74, 37, STAMP, 0, 9];
    let named = |faces: &[ScopeFace<'_>]| face_scope(Some(&entity), faces, RED);
    assert_eq!(named(&[(17, &other, None)]), FaceScope::Settled);
    assert_eq!(
        named(&[(17, &other, None), (99, &list, Some(RED))]),
        FaceScope::Settled
    );
    let class = [72, 37, STAMP, 0, 2, 0, 1];
    assert_eq!(named(&[(17, &class, Some(BLUE))]), FaceScope::Settled);
    assert_eq!(
        named(&[(17, &class, None), (18, &other, None)]),
        unresolved(
            "a current face has the identity of the component in another class",
            Possible::Named([face(17)].into())
        )
    );
    assert_eq!(
        named(&[(17, &other, None), (23, &[], Some(RED))]),
        confirmed(&[23])
    );
    let nameless =
        |faces: Possible| unresolved("no current face has the identity of the component", faces);
    assert_eq!(
        named(&[(17, &other, None), (23, &[], Some([1, 2, 3]))]),
        FaceScope::Nameless(format!("37:{STAMP}"))
    );
    assert_eq!(
        named(&[(17, &list[..4], None), (18, &[73, 37, STAMP, 0], None)]),
        nameless(Possible::Open([face(17)].into()))
    );
    assert_eq!(
        named(&[
            (17, &other, None),
            (23, &[], None),
            (24, &[], Some([1, 2, 3])),
            (99, &[], Some(RED))
        ]),
        unresolved(
            "no current face has the identity of the component",
            Possible::Open([].into())
        )
    );
}

#[test]
fn a_face_without_identity_that_stores_the_colour_is_the_face_of_the_component() {
    let entity = WalkedEntity::Face(vec![74, 37, STAMP, 0, 2]);
    assert_eq!(
        face_scope(
            Some(&entity),
            &[(23, &[], None), (24, &[], Some(RED)), (25, &[], Some(RED))],
            RED
        ),
        FaceScope::Unlisted([face(24), face(25)].into(), format!("37:{STAMP}"))
    );
}

#[test]
fn an_identity_of_an_unlisted_class_names_the_face_that_its_words_name() {
    let list = [74, 37, STAMP, 0, 2];
    let named = |own: &[u32], faces: &[ScopeFace<'_>]| {
        let entity = WalkedEntity::Identity(Box::new(WalkedFaceHop {
            class: "moOtherSurfIdRep_c".into(),
            fid: 37,
            ts: STAMP,
            own: own.iter().flat_map(|word| word.to_le_bytes()).collect(),
            wraps: None,
        }));
        face_scope(Some(&entity), faces, RED)
    };
    let none = || {
        unresolved(
            "no current face has the identity of the component",
            Possible::Open([face(17)].into()),
        )
    };
    let faces: &[(u32, &[u32], _)] = &[(17, &list, Some(RED))];
    assert_eq!(named(&[2], faces), confirmed(&[17]));
    assert_eq!(named(&[2, 7, 9], faces), confirmed(&[17]));
    assert_eq!(named(&[3], faces), none());
    assert_eq!(named(&[], faces), none());
}

#[test]
fn a_stored_colour_that_differs_leaves_the_face_component_unresolved() {
    let list = [74, 37, STAMP, 0, 2];
    let entity = WalkedEntity::Face(list.to_vec());
    let named = |stored| face_scope(Some(&entity), &[(17, &list, stored)], [0xe4, 0xe9, 0xed]);
    assert_eq!(
        named(None),
        FaceScope::Assumed(face(17), format!("37:{STAMP}"))
    );
    assert_eq!(
        named(Some([0xc0; 3])),
        FaceScope::Differs(face(17), format!("37:{STAMP}"))
    );
    let shown = [Shown::Rgb(RED)];
    let stream = VisualStates::single().face([37, STAMP], [2, 0, 7], &shown);
    let plan = plan_of(&stream, &[(1, 10, &NAMED, Some(BLUE))]);
    assert_eq!(coloured(&plan), []);
    assert_eq!((plan.unresolved_details.len(), plan.assumed.len()), (1, 0));
}

#[test]
fn a_stored_colour_agrees_to_eight_bits() {
    let list = [74, 37, STAMP, 0, 2];
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut row = topology_face(17, None);
    row.color = Color::new(0.1, 82.0 / 255.0 - 1.0e-9, 0.2, 1.0);
    let colour = row.color.unwrap().to_rgba8();
    ir.geometry.faces = vec![row];
    let identities = [crate::brep::attrib::NativeIdentity {
        target: face(17),
        values: list.to_vec(),
    }];
    let read = crate::design_read::DesignRead::default();
    let inputs = super::Inputs {
        geometry: &ir.geometry,
        read: &read,
        histories: &[],
        lanes: &[],
        faces: &identities,
        bodies: &[],
    };
    let faces = super::ScopeFaces::new(&inputs, &[face(17)].into());
    assert_eq!(colour[1], 82);
    let colour = Color::from_rgba8(colour[0], colour[1], colour[2], 255);
    assert!(faces.stores(&face(17), colour));
}

#[test]
fn a_component_without_a_face_identity_can_mean_every_face_of_the_scope() {
    let list = [74, 37, STAMP, 0, 2];
    assert_eq!(
        face_scope(None, &[(17, &list, None), (23, &[], None)], RED),
        FaceScope::Unresolved(
            String::new(),
            "the component carries no face identity",
            Possible::Every
        )
    );
}

/// A face of the test part: its body, its number, its identity list and its stored colour.
type PartFace<'a> = (u32, u32, &'a [u32], Option<[u8; 3]>);

/// The plan of a part whose active configuration has the bodies 1 and 2, with the identities 501
/// and 502.
fn plan_of(stream: &VisualStates, part: &[PartFace<'_>]) -> super::Plan {
    plan_with(stream, part, &[], &[], Vec::new())
}

/// A history with one feature.
fn history_of(source: &str) -> crate::records::FeatureHistory {
    crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![json::from_value(cadmpeg_core::json!({
            "id":"history:corner", "parent":"history", "source_id":source, "ordinal":0,
            "name":"Corner", "kind":"Fillet"
        }))
        .unwrap()],
    }
}

fn plan_with(
    stream: &VisualStates,
    part: &[PartFace<'_>],
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    nodes: Vec<crate::design_read::nodes::Node>,
) -> super::Plan {
    plans_with(stream, part, histories, lanes, nodes).0
}

/// The plan, and the one that the search alone gives.
fn plans_with(
    stream: &VisualStates,
    part: &[PartFace<'_>],
    histories: &[crate::records::FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    nodes: Vec<crate::design_read::nodes::Node>,
) -> (super::Plan, super::Plan) {
    use crate::brep::attrib::NativeIdentity;
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::{Region, Shell};
    let body = |owner: u32| mint::<BodyId>(&format!("sldprt:brep:body#{owner}"));
    let mut ir = cadmpeg_ir::CadIr::empty();
    for owner in 1..=2 {
        let region = mint::<RegionId>(&format!("sldprt:brep:region#{owner}"));
        let shell = mint::<ShellId>(&format!("sldprt:brep:shell#{owner}"));
        let shells = vec![shell.clone()];
        let row = Region::new(region.clone(), body(owner), shells);
        ir.geometry.regions.push(row);
        ir.geometry.shells.push(Shell::new(shell, region));
    }
    let mut faces = Vec::new();
    for (owner, number, list, colour) in part {
        let mut row = topology_face(*number, *colour);
        row.shell = mint(&format!("sldprt:brep:shell#{owner}"));
        ir.geometry.faces.push(row);
        if !list.is_empty() {
            faces.push(NativeIdentity {
                target: face(*number),
                values: list.to_vec(),
            });
        }
    }
    let bodies = [1, 2].map(|owner| NativeIdentity {
        target: body(owner),
        values: vec![500 + owner],
    });
    let mut active = configuration(0, "Default", true);
    active.bodies = Some(vec![body(1), body(2)].try_into().unwrap());
    let read = crate::design_read::DesignRead {
        configurations: vec![active],
        nodes,
        ..Default::default()
    };
    let mut source = crate::test_support::container::outer_header();
    source.extend(crate::test_support::container::make_block(
        0x42,
        "ThirdPtyStore/VisualStates",
        &stream.clone().bytes(),
    ));
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
    let inputs = super::Inputs {
        geometry: &ir.geometry,
        read: &read,
        histories,
        lanes,
        faces: &faces,
        bodies: &bodies,
    };
    let sections: Vec<_> = visual_states::sections(&scan).collect();
    (
        visual_states::resolve(&ctx, &scan, inputs).unwrap(),
        visual_states::search(&ctx, &sections, inputs).unwrap(),
    )
}

/// The faces that `plan` gives a colour, each with that colour.
fn coloured(plan: &super::Plan) -> Vec<(u32, [u8; 3])> {
    let mut coloured = Vec::new();
    for (id, choice) in &plan.faces {
        let Some(definition) = &choice.definition else {
            continue;
        };
        let number = id.as_str().rsplit('#').next().unwrap().parse().unwrap();
        let [r, g, b, _] = definition.color.to_rgba8();
        coloured.push((number, [r, g, b]));
    }
    coloured
}

const GREY: [u8; 3] = [9, 9, 9];
const BLUE: [u8; 3] = [0, 0, 0xff];
/// The identity list of the face that [`VisualStates::face`] names with these words.
const NAMED: [u32; 7] = [81, 37, STAMP, 0, 2, 0, 7];

#[test]
fn a_face_component_colours_the_one_face_it_names_above_the_body_and_the_part() {
    let other = [81, 37, STAMP, 0, 2, 0, 8];
    let stream = VisualStates::single()
        .part(&[Shown::Rgb(GREY)])
        .solid_body(502, &[Shown::Rgb(BLUE)])
        .face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]);
    let plan = plan_of(
        &stream,
        &[
            (1, 10, &other, None),
            (2, 20, &NAMED, None),
            (2, 21, &other, None),
        ],
    );
    assert_eq!(coloured(&plan), [(10, GREY), (20, RED), (21, BLUE)]);
    assert_eq!(plan.assumed.len(), 1);
    assert_eq!(plan.unresolved_details.len(), 0);
    let plan = plan_of(
        &stream,
        &[(2, 20, &NAMED, Some(RED)), (2, 21, &other, None)],
    );
    assert_eq!(coloured(&plan), [(21, BLUE)]);
    assert_eq!((plan.assumed.len(), plan.unresolved_details.len()), (0, 0));
}

#[test]
fn a_face_component_with_another_colour_withholds_nothing_from_other_faces() {
    let other = [81, 37, STAMP, 0, 2, 0, 8];
    let stream = VisualStates::single().part(&[Shown::Rgb(GREY)]).face(
        [37, STAMP],
        [2, 0, 7],
        &[Shown::Rgb(RED)],
    );
    let plan = plan_of(
        &stream,
        &[(1, 10, &NAMED, Some(BLUE)), (1, 11, &other, None)],
    );
    assert_eq!(coloured(&plan), [(11, GREY)]);
    assert_eq!((plan.assumed.len(), plan.unresolved_details.len()), (0, 1));
}

#[test]
fn a_face_component_that_can_name_an_open_face_withholds_the_colour_of_the_part() {
    let other = [81, 37, STAMP, 0, 2, 0, 8];
    let stream = VisualStates::single().part(&[Shown::Rgb(GREY)]).face(
        [37, STAMP],
        [2, 0, 7],
        &[Shown::Rgb(RED)],
    );
    let plan = plan_of(&stream, &[(1, 10, &[], None), (1, 11, &other, None)]);
    assert_eq!(coloured(&plan), [(11, GREY)]);
    assert_eq!((plan.assumed.len(), plan.unresolved_details.len()), (0, 1));
    let plan = plan_of(
        &stream,
        &[
            (1, 10, &[], None),
            (1, 11, &other, None),
            (1, 12, &[], Some(RED)),
        ],
    );
    assert_eq!(coloured(&plan)[..2], [(10, GREY), (11, GREY)]);
    assert_eq!((plan.assumed.len(), plan.unresolved_details.len()), (1, 0));
}

#[test]
fn a_surface_body_takes_its_colour_and_a_body_of_no_configuration_none() {
    let part: &[PartFace<'_>] = &[(1, 10, &[], None), (2, 20, &[], None)];
    let stream = VisualStates::single()
        .part(&[Shown::Rgb(GREY)])
        .surface_body(501, &[Shown::Rgb(BLUE)])
        .solid_body(777, &[Shown::Rgb(RED)]);
    let plan = plan_of(&stream, part);
    assert_eq!(coloured(&plan), [(10, BLUE), (20, GREY)]);
    assert_eq!(plan.unresolved_details.len(), 0);
}

#[test]
fn a_feature_component_that_is_not_validated_makes_no_display_colour_eligible() {
    let list = [81, 36, 10, 0, 2, 0, 7];
    let stream = |stamp| {
        VisualStates::single()
            .part(&[Shown::Rgb(GREY)])
            .feature(36, stamp, &[Shown::Rgb(RED)])
    };
    let stored: &[PartFace<'_>] = &[(1, 10, &list, Some(BLUE))];
    let open: &[PartFace<'_>] = &[(1, 10, &list, None)];
    for (stamp, part, colours, unresolved) in [
        (9, stored, vec![], 0),
        (9, open, vec![(10, GREY)], 1),
        (10, stored, vec![], 0),
        (10, open, vec![], 1),
    ] {
        let plan = plan_of(&stream(stamp), part);
        assert_eq!(plan.unresolved_details.len(), unresolved, "{stamp}");
        assert!(plan.feature_sources.is_empty());
        assert_eq!(plan.settled_sources.len(), 1 - unresolved);
        assert_eq!(coloured(&plan), colours);
    }
}

#[test]
fn a_feature_gives_its_colour_to_its_faces_without_one_and_withholds_the_uncertain_ones() {
    use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};
    let histories = [history_of("36")];
    // The object of the feature holds a face component without a path that the reader knows.
    let mut payload = vec![0; 4];
    crate::test_support::put_class_declaration(&mut payload, 1, "moCompFace_c");
    payload.extend([0; 16]);
    let lanes = [FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(36),
            value: "Corner".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }];
    let node = crate::design_read::nodes::Node {
        id: mint::<cadmpeg_ir::design::ids::FeatureId>("sldprt:model:feature#36"),
        name: Some("Corner".into()),
        suppressed: false,
        native_ref: "history:corner".into(),
        role: crate::design_read::nodes::Role::Other,
        references: Vec::new(),
        repeats: None,
    };
    let stream =
        VisualStates::single()
            .part(&[Shown::Rgb(GREY)])
            .feature(36, 10, &[Shown::Rgb(RED)]);
    let own = [81, 36, 10, 0, 2, 0, 7];
    let other = [81, 37, 11, 0, 2, 0, 7];
    let plan = |[first, second, third]: [Option<[u8; 3]>; 3]| {
        let part = [
            (1, 10, &own[..], first),
            (1, 11, &other[..], second),
            (1, 12, &own[..], third),
        ];
        let plan = plan_with(&stream, &part, &histories, &lanes, vec![node.clone()]);
        let losses = (plan.unresolved_details.len(), plan.assumed.len());
        assert_eq!(plan.feature_sources.len(), 1);
        (coloured(&plan), losses)
    };
    let red = [(10, RED), (12, RED)];
    // Face 11 is one that the object of the feature can name.
    assert_eq!(plan([None; 3]), (red.to_vec(), (1, 0)));
    assert_eq!(plan([Some(RED), None, Some(RED)]), (vec![], (1, 0)));
    let blue = Some(BLUE);
    assert_eq!(plan([None, blue, None]), (red.to_vec(), (0, 0)));
    assert_eq!(plan([Some(RED), blue, None]), (vec![(12, RED)], (0, 1)));
    assert_eq!(plan([Some(RED), blue, Some(RED)]), (vec![], (0, 0)));
    // The feature made no face of the scope, and its object can name face 11.
    for (stored, lost, settled) in [(None, 1, 0), (Some(BLUE), 0, 1)] {
        let part = [(1, 11, &other[..], stored)];
        let plan = plan_with(&stream, &part, &histories, &lanes, vec![node.clone()]);
        assert_eq!(coloured(&plan), []);
        assert_eq!(plan.unresolved_details.len(), lost);
        assert_eq!(plan.settled_sources.len(), settled);
        assert!(plan.feature_sources.is_empty());
    }
    // A component of a feature that the part does not have colours nothing.
    for list in [&other[..], &[]] {
        let stream =
            VisualStates::single()
                .part(&[Shown::Rgb(GREY)])
                .feature(39, 10, &[Shown::Rgb(RED)]);
        let part = [(1, 11, list, None)];
        let plan = plan_with(&stream, &part, &histories, &lanes, vec![node.clone()]);
        assert_eq!(coloured(&plan), [(11, GREY)]);
        assert_eq!(
            (plan.unresolved_details.len(), plan.settled_sources.len()),
            (0, 1)
        );
    }
    // A face without a list can be one of the feature.
    let part = [(1, 11, &other[..], None), (1, 12, &[], None)];
    let plan = plan_with(&stream, &part, &histories, &[], vec![node.clone()]);
    assert_eq!(coloured(&plan), [(11, GREY)]);
    assert_eq!(plan.unresolved_details.len(), 1);
    // Nor does the part have an object that states the faces of the feature.
    for (stored, colours, lost) in [(None, vec![(11, GREY)], 1), (Some(BLUE), vec![], 0)] {
        let part = [(1, 11, &other[..], stored)];
        let plan = plan_with(&stream, &part, &histories, &[], vec![node.clone()]);
        assert_eq!(coloured(&plan), colours);
        assert_eq!(plan.unresolved_details.len(), lost);
        assert_eq!(plan.settled_sources.len(), 1 - lost);
    }
}

#[test]
fn a_stream_that_does_not_open_is_a_loss_where_the_search_charges_none() {
    let faces: [PartFace<'_>; 1] = [(1, 10, &[], None)];
    let part = VisualStates::single().part(&[Shown::Rgb(GREY)]);
    let plan = plan_of(&part.with_unread_list(), &faces);
    assert_eq!(coloured(&plan), [(10, GREY)]);
    assert_eq!(losses(&plan), [1, 1, 0, 0]);
    for (shown, lost) in [(Shown::Nothing, 0), (Shown::Rgb(BLUE), 1)] {
        let stream = VisualStates::single().solid_body(501, &[shown]);
        let plan = plan_of(&stream.with_unread_list(), &faces);
        assert_eq!(coloured(&plan), []);
        assert_eq!(losses(&plan), [lost, lost, 0, 0]);
    }
}

#[test]
fn a_cosmetic_thread_that_names_no_face_withholds_no_colour() {
    let stream = VisualStates::single().part(&[Shown::Rgb(GREY)]).face(
        [37, STAMP],
        [2, 0, 7],
        &[Shown::Thread(RED)],
    );
    let plan = plan_of(&stream, &[(1, 10, &[], None)]);
    assert_eq!(coloured(&plan), [(10, GREY)]);
    assert_eq!(plan.unresolved_details.len(), 1);
}

#[test]
fn one_loss_stands_for_the_components_that_can_name_a_face_with_another_colour() {
    let stream = VisualStates::single()
        .part(&[Shown::Rgb(GREY)])
        .face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)])
        .face([38, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]);
    let other = [81, 39, STAMP, 0, 2, 0, 8];
    let plan = plan_of(&stream, &[(1, 10, &[], Some(BLUE)), (1, 11, &other, None)]);
    assert_eq!(plan.unresolved_details.len(), 1);
    assert_eq!(coloured(&plan), [(11, GREY)]);
}

/// The losses of `plan`: unresolved components, the count of them and of faces without a colour,
/// assumed display states and missing images.
fn losses(plan: &super::Plan) -> [usize; 4] {
    [
        plan.unresolved_details.len(),
        plan.unresolved,
        plan.assumed_states.len(),
        plan.images.len(),
    ]
}

#[test]
fn a_stream_that_stops_keeps_the_colours_before_and_reports_the_missing_ones() {
    let faces: [PartFace<'_>; 2] = [(1, 10, &[], None), (1, 11, &NAMED, None)];
    let part = VisualStates::single().part(&[Shown::Rgb(GREY)]);
    let face = |stream: VisualStates| stream.face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]);
    let whole = plan_of(&face(part.clone()), &faces);
    assert_eq!(coloured(&whole), [(10, GREY), (11, RED)]);
    assert_eq!(losses(&whole), [0; 4]);
    for (stream, last) in [
        (face(part.clone()).without_the_last(40), GREY),
        (face(part.clone().unknown()), GREY),
        (part.clone().with_excess_count(1), GREY),
        (face(part.clone()).with_excess_count(-1), GREY),
        (face(part.clone()).with_excess_count(1), RED),
    ] {
        let plan = plan_of(&stream, &faces);
        assert_eq!(coloured(&plan), [(10, GREY), (11, last)]);
        assert_eq!(losses(&plan), [1, 1, 0, 0]);
        assert_eq!(plan.unresolved_details[0].reason, super::STOPPED);
    }
}

#[test]
fn a_colour_of_a_display_state_that_is_not_stated_as_shown_is_an_assumption() {
    let faces: [PartFace<'_>; 1] = [(1, 10, &[], None)];
    let plan = |rows: &[(u32, u32)], states: &[(u32, &str)], shown: &[Shown]| {
        let plan = plan_of(&VisualStates::new(rows, states).part(shown), &faces);
        (coloured(&plan), losses(&plan))
    };
    let grey = || vec![(10, GREY)];
    let one = [(1, "A")];
    let two = [(1, "A"), (2, "B")];
    let [grey_shown, red_shown] = [Shown::Rgb(GREY), Shown::Rgb(RED)];
    assert_eq!(plan(&[(0, 1)], &one, &[grey_shown]), (grey(), [0; 4]));
    // A row with a state that the list does not have is one more loss.
    for (rows, stray) in [(&[][..], 0), (&[(0, 9)], 1), (&[(0, 1), (0, 9)], 1)] {
        let assumed = (grey(), [stray, stray, 1, 0]);
        assert_eq!(plan(rows, &one, &[grey_shown]), assumed, "{rows:?}");
        assert_eq!(plan(rows, &two, &[grey_shown; 2]), assumed, "{rows:?}");
        let open = (Vec::new(), [1 + stray, 1 + stray, 0, 0]);
        assert_eq!(plan(rows, &two, &[grey_shown, red_shown]), open, "{rows:?}");
    }
    let absent = [Shown::Absent, grey_shown];
    assert_eq!(plan(&[(0, 1)], &two, &absent), (grey(), [0, 0, 1, 0]));
}

#[test]
fn a_part_whose_faces_all_store_a_colour_lacks_none() {
    let stored: [PartFace<'_>; 2] = [(1, 10, &[], Some(GREY)), (1, 11, &NAMED[..5], Some(RED))];
    for stream in [
        VisualStates::single().body(&[107], &[Shown::Rgb(BLUE)]),
        VisualStates::single().feature(36, 10, &[Shown::Rgb(BLUE)]),
        VisualStates::single().face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]),
        VisualStates::new(&[], &[(1, "A")]).part(&[Shown::Rgb(BLUE)]),
        VisualStates::new(&[(0, 1)], &[(1, "A"), (2, "B")]).part(&[Shown::Absent; 2]),
        VisualStates::single().part(&[Shown::Image(BLUE, "teak.jpg")]),
    ] {
        assert_eq!(losses(&plan_of(&stream, &stored)), [0; 4]);
    }
    let bare: [PartFace<'_>; 2] = [(1, 10, &[], Some(GREY)), (2, 11, &[], None)];
    let body = VisualStates::single().body(&[107], &[Shown::Rgb(BLUE)]);
    let plan = plan_of(&body.part(&[Shown::Rgb(GREY)]), &bare);
    assert_eq!(losses(&plan), [1, 2, 0, 0]);
}

#[test]
fn a_face_takes_the_colour_below_a_texture_image_and_the_image_is_a_loss() {
    let faces: [PartFace<'_>; 2] = [(1, 10, &[], None), (2, 20, &[], None)];
    let wood = Shown::Image(GREY, "C:\\wood\\teak.jpg");
    let part = VisualStates::single().part(&[wood]);
    let plan = plan_of(&part, &faces);
    assert_eq!(coloured(&plan), [(10, GREY), (20, GREY)]);
    assert_eq!(losses(&plan), [0, 0, 0, 1]);
    assert!(
        plan.images[0].contains("image=teak.jpg "),
        "{:?}",
        plan.images
    );
    let bodies = [501, 502];
    let covered = bodies.into_iter().fold(part, |stream, body| {
        stream.solid_body(body, &[Shown::Rgb(RED)])
    });
    let plan = plan_of(&covered, &faces);
    assert_eq!(coloured(&plan), [(10, RED), (20, RED)]);
    assert_eq!(losses(&plan), [0; 4]);
}

#[test]
fn a_texture_image_is_a_loss_also_where_the_faces_store_the_colour_below_it() {
    let wood = [Shown::Image(GREY, "teak.jpg")];
    let list = [81, 36, 10, 0, 2, 0, 7];
    for (stream, identity) in [
        (VisualStates::single().part(&wood), &[][..]),
        (VisualStates::single().solid_body(501, &wood), &[]),
        (VisualStates::single().feature(36, 10, &wood), &list),
        (
            VisualStates::single().face([37, STAMP], [2, 0, 7], &wood),
            &NAMED,
        ),
        (
            VisualStates::single().face([37, STAMP], [2, 0, 7], &wood),
            &NAMED[..5],
        ),
        (
            VisualStates::single().face([37, STAMP], [2, 0, 7], &wood),
            &[],
        ),
    ] {
        for (colour, images) in [(GREY, 1), (BLUE, 0)] {
            let plan = plan_of(&stream, &[(1, 10, identity, Some(colour))]);
            assert_eq!(plan.images.len(), images, "{identity:?} {colour:?}");
        }
    }
    // The face has the same colour from its own component, which has no image.
    let covered =
        VisualStates::single()
            .part(&wood)
            .face([37, STAMP], [2, 0, 7], &[Shown::Rgb(GREY)]);
    let plan = plan_of(&covered, &[(1, 10, &NAMED, Some(GREY))]);
    assert_eq!(losses(&plan), [0; 4]);
    for [first, second] in [[wood[0], Shown::Rgb(GREY)], [Shown::Rgb(GREY), wood[0]]] {
        let stream = VisualStates::single()
            .part(&[Shown::Nothing])
            .solid_body(501, &[first])
            .solid_body(501, &[second]);
        let plan = plan_of(&stream, &[(1, 10, &NAMED, None)]);
        assert_eq!(coloured(&plan), [(10, GREY)]);
        assert_eq!(losses(&plan), [0; 4], "{first:?}");
    }
}

const TWO_STATES: [(u32, &str); 2] = [(1, "A"), (2, "B")];

/// The two ways in which a component does not state the colour of the display state 1: another
/// state gives its colour, or its other states disagree.
fn without_the_shown_state() -> [(VisualStates, [Shown; 3], [usize; 2]); 2] {
    let states = [(1, "A"), (2, "B"), (3, "C")];
    let stream = VisualStates::new(&[(0, 1)], &states).part(&[
        Shown::Rgb(GREY),
        Shown::Nothing,
        Shown::Nothing,
    ]);
    let [red, blue] = [Shown::Rgb(RED), Shown::Rgb(BLUE)];
    [
        (stream.clone(), [Shown::Absent, red, red], [0, 1]),
        (stream, [Shown::Absent, red, blue], [1, 0]),
    ]
}

#[test]
fn a_component_that_names_no_face_without_a_colour_charges_no_loss() {
    let other = [81, 38, STAMP, 0, 2, 0, 7];
    let own = [81, 36, 10, 0, 2, 0, 7];
    let part: &[PartFace<'_>] = &[
        (1, 10, &other, None),
        (1, 11, &own, Some(BLUE)),
        (1, 12, &NAMED, Some(BLUE)),
    ];
    let expected = coloured(&plan_of(&without_the_shown_state()[0].0, part));
    assert_eq!(expected[0], (10, GREY));
    for (stream, shown, _) in without_the_shown_state() {
        for stream in [
            stream.clone().feature(9999, 10, &shown),
            stream.clone().feature(36, 10, &shown),
            stream.clone().solid_body(777, &shown),
            stream.clone().face([99, STAMP], [2, 0, 7], &shown),
        ] {
            let plan = plan_with(&stream, part, &[history_of("36")], &[], Vec::new());
            assert_eq!(coloured(&plan)[0], expected[0], "{shown:?}");
            assert_eq!(losses(&plan), [0; 4], "{shown:?}");
        }
        if let [.., Shown::Rgb(BLUE)] = shown {
            let plan = plan_of(&stream.face([37, STAMP], [2, 0, 7], &shown), part);
            assert_eq!(losses(&plan), [0; 4], "{shown:?}");
        }
    }
}

#[test]
fn a_component_that_names_a_face_without_a_colour_charges_its_missing_display_state() {
    let list = [81, 36, 10, 0, 2, 0, 7];
    let faces: &[PartFace<'_>] = &[(1, 10, &NAMED, None), (2, 20, &list, None)];
    for (stream, shown, [unknown, assumed]) in without_the_shown_state() {
        for (stream, named) in [
            (stream.clone().solid_body(501, &shown), "body"),
            (stream.clone().face([37, STAMP], [2, 0, 7], &shown), "37:"),
        ] {
            let plan = plan_of(&stream, faces);
            assert_eq!(losses(&plan)[..3], [unknown, unknown, assumed], "{shown:?}");
            assert_eq!(coloured(&plan).len(), 2);
            let details = plan.unresolved_details.iter();
            for identity in details.map(|detail| &detail.identity) {
                assert!(identity.starts_with(named), "{identity}");
            }
            for message in &plan.assumed_states {
                assert!(message.contains(&format!("identity={named}")), "{message}");
            }
        }
    }
    // The colour of the feature is not known, and a component gives its face one.
    let [_, (stream, shown, _)] = without_the_shown_state();
    let feature = stream.feature(36, 10, &shown);
    let plan = plan_of(&feature, faces);
    assert_eq!(losses(&plan), [1, 1, 0, 0]);
    assert_eq!(plan.unresolved_details[0].identity, "36:10");
    let blue = [Shown::Rgb(BLUE); 3];
    let plan = plan_of(&feature.face([36, 10], [2, 0, 7], &blue), faces);
    assert_eq!(losses(&plan), [0; 4]);
}

#[test]
fn a_resolved_face_component_keeps_the_colours_of_other_faces() {
    let other = [81, 37, STAMP, 0, 3, 0, 7];
    let stream = VisualStates::single()
        .part(&[Shown::Rgb(GREY)])
        .face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)])
        .face([37, STAMP], [3, 0, 7], &[Shown::Rgb(BLUE)]);
    let taken = [(10, RED), (11, BLUE)];
    for (red, blue, taken) in [
        (Some(RED), Some(BLUE), &[][..]),
        (Some(RED), None, &taken[1..]),
        (None, None, &taken),
    ] {
        let part = [(1, 10, &NAMED[..], red), (1, 11, &other[..], blue)];
        let plan = plan_of(&stream, &part);
        assert_eq!(coloured(&plan), taken);
        assert_eq!(losses(&plan), [0; 4]);
        assert_eq!(plan.assumed.len(), taken.len());
    }
}

#[test]
fn a_face_that_stores_a_colour_takes_no_appearance_from_the_stream() {
    let stream = VisualStates::single()
        .part(&[Shown::Rgb(GREY)])
        .solid_body(501, &[Shown::Rgb(BLUE)])
        .face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]);
    for stored in [GREY, BLUE, RED] {
        let faces: [PartFace<'_>; 2] = [(1, 10, &NAMED, Some(stored)), (1, 11, &[], None)];
        let plan = plan_of(&stream, &faces);
        assert!(!plan.faces.contains_key(&face(10)), "{stored:?}");
        assert_eq!(coloured(&plan), [(11, BLUE)], "{stored:?}");
    }
}

#[test]
fn a_component_without_a_colour_charges_no_loss() {
    let faces: &[PartFace<'_>] = &[(1, 10, &[], None)];
    for states in [
        [Shown::Absent, Shown::Nothing],
        [Shown::Absent, Shown::Absent],
        [Shown::Nothing, Shown::Rgb(RED)],
    ] {
        let stream = VisualStates::new(&[(0, 1)], &TWO_STATES).part(&states);
        assert_eq!(losses(&plan_of(&stream, faces)), [0; 4], "{states:?}");
    }
}

#[test]
fn an_assumed_display_state_is_a_loss_where_a_face_takes_a_colour_of_it() {
    let faces: &[PartFace<'_>] = &[(1, 10, &NAMED, None)];
    let stream = VisualStates::new(&[], &[(1, "A")]);
    let uncoloured = stream.clone().part(&[Shown::Nothing]);
    for (stream, assumed) in [
        (stream.clone().part(&[Shown::Rgb(GREY)]), 1),
        (uncoloured.clone(), 0),
        (stream.clone().feature(9999, 10, &[Shown::Rgb(GREY)]), 0),
        (uncoloured.solid_body(777, &[Shown::Rgb(GREY)]), 0),
    ] {
        let plan = plan_with(&stream, faces, &[history_of("36")], &[], Vec::new());
        let details = &plan.unresolved_details;
        assert_eq!(losses(&plan), [0, 0, assumed, 0], "{details:?}");
    }
}

#[test]
fn a_face_takes_the_colour_of_a_cosmetic_thread_last() {
    let thread = |stream: VisualStates| stream.face([37, STAMP], [2, 0, 7], &[Shown::Thread(RED)]);
    let grey = [Shown::Rgb(GREY)];
    let single = VisualStates::single;
    for (stream, stored, colour, assumed) in [
        (thread(single().part(&grey)), None, Some(GREY), 1),
        (thread(single()).part(&grey), None, Some(GREY), 1),
        (
            thread(single().part(&[Shown::Nothing]).solid_body(501, &grey)),
            None,
            Some(GREY),
            1,
        ),
        (
            thread(single().part(&[Shown::Rgb(RED)])),
            None,
            Some(RED),
            0,
        ),
        (thread(single()), None, Some(RED), 1),
        (thread(single().part(&grey)), Some(RED), None, 0),
        (thread(single().part(&grey)), Some(BLUE), None, 1),
    ] {
        let plan = plan_of(&stream, &[(1, 10, &NAMED, stored)]);
        let taken: Vec<_> = colour.map(|colour| (10, colour)).into_iter().collect();
        assert_eq!(coloured(&plan), taken);
        assert_eq!(losses(&plan), [0, 0, 0, 0], "no other loss");
        assert_eq!(plan.assumed.len(), assumed, "{colour:?} {stored:?}");
    }
}

#[test]
fn a_stream_without_the_class_of_a_colour_loses_none() {
    let faces: &[PartFace<'_>] = &[(1, 10, &[], None)];
    for (shown, lost) in [(Shown::Nothing, 0), (Shown::Rgb(GREY), 1)] {
        let stream = VisualStates::single().part(&[shown]).unknown();
        assert_eq!(losses(&plan_of(&stream, faces)), [lost, lost, 0, 0]);
    }
}

#[test]
fn a_row_with_a_display_state_that_the_list_does_not_have_is_stray() {
    let stray = |rows: &[(u32, u32)]| super::stray_row(&display_states(rows, &["Bright", "Dim"]));
    assert_eq!(stray(&[(4, 1), (9, 2)]), None);
    assert_eq!(stray(&[(4, 1), (5, 7), (6, 8)]), Some((5, 7)));
}

#[test]
fn the_stream_of_an_assembly_is_a_loss_where_it_holds_a_colour() {
    for (shown, lost) in [(Shown::Nothing, 0), (Shown::Rgb(GREY), 1)] {
        let mut source = crate::test_support::container::outer_header();
        source.extend(crate::test_support::container::make_block(
            0x42,
            "ThirdPtyStore/VisualStates",
            &VisualStates::single().part(&[shown]).bytes(),
        ));
        let scan = crate::test_support::container::scan(&source);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
        let unread = |part| losses(&super::unread(&ctx, &scan, &[], part).unwrap());
        assert_eq!(unread(false), [lost, lost, 0, 0]);
        assert_eq!(unread(true), [0; 4]);
    }
}

type Row = (u32, Layer, Option<[u8; 3]>, usize);

/// A plan with the colour of each row, or its lack, at a layer and an offset.
fn found(rows: &[Row]) -> super::Plan {
    let choice = |layer, rgb: Option<[u8; 3]>, record_offset| super::Choice {
        layer,
        ordinal: 1,
        definition: rgb.map(|[r, g, b]| super::AppearanceDefinition {
            name: "found".into(),
            color: Color::from_rgba8(r, g, b, 255),
            packed_hex: format!("00{b:02x}{g:02x}{r:02x}"),
            source_name: cadmpeg_ir::StreamName::try_from("ThirdPtyStore/VisualStates".to_owned())
                .unwrap(),
            record_offset,
        }),
    };
    let rows = rows.iter();
    super::Plan {
        faces: rows
            .map(|&(number, layer, rgb, at)| (face(number), choice(layer, rgb, at)))
            .collect(),
        ..Default::default()
    }
}

/// The plan of the rows that the components give and those that the search finds.
fn filled(read: &[Row], found: super::Found) -> super::Plan {
    let picks = self::found(read).faces.into_iter();
    let picks = picks.map(|(face, choice)| {
        let pick = super::Pick {
            component: 0,
            losses: 0,
            choice,
        };
        (face, pick)
    });
    let draft = super::Draft {
        picks: picks.collect(),
        ..Default::default()
    };
    let geometry = cadmpeg_ir::CadIr::empty().geometry;
    draft.finish(&[], Vec::new(), &geometry, found)
}

#[test]
fn the_search_replaces_only_a_colour_of_the_part_or_a_body() {
    const STOP: usize = 100;
    for (layer, found_layer, at, replaced) in [
        (Layer::Part, Layer::Face, STOP, true),
        (Layer::Part, Layer::Feature, STOP, true),
        (Layer::Part, Layer::Body, STOP, true),
        (Layer::Body, Layer::Face, STOP, true),
        (Layer::Thread, Layer::Part, STOP, true),
        (Layer::Body, Layer::Part, STOP, false),
        (Layer::Part, Layer::Part, STOP, false),
        (Layer::Feature, Layer::Face, STOP, false),
        (Layer::Face, Layer::Face, STOP, false),
        (Layer::Part, Layer::Face, STOP - 1, false),
    ] {
        let search = super::Found {
            unopened: super::Plan::default(),
            stopped: found(&[(10, found_layer, Some(RED), at)]),
            stops: [(1, STOP)].into(),
        };
        let plan = filled(&[(10, layer, Some(GREY), 1)], search);
        let colour = if replaced { RED } else { GREY };
        assert_eq!(
            coloured(&plan),
            [(10, colour)],
            "{layer:?} {found_layer:?} {at}"
        );
    }
}

#[test]
fn the_search_gives_a_colour_of_no_lower_layer_after_the_stop_to_a_face_without_one() {
    const STOP: usize = 4;
    let read = [
        (10, Layer::Part, None, 1),
        (11, Layer::Face, None, 2),
        (12, Layer::Face, None, 3),
    ];
    let search = [
        (10, Layer::Face, Some(RED), STOP),
        (11, Layer::Part, Some(RED), STOP),
        (12, Layer::Face, None, STOP),
        (13, Layer::Part, Some(BLUE), STOP),
        (14, Layer::Face, Some(BLUE), STOP - 1),
    ];
    let plan = filled(
        &read,
        super::Found {
            unopened: super::Plan::default(),
            stopped: found(&search),
            stops: [(1, STOP)].into(),
        },
    );
    assert_eq!(coloured(&plan), [(10, RED), (13, BLUE)]);
    assert_eq!(plan.unresolved, 2);
}

#[test]
fn the_order_of_two_searched_streams_does_not_matter() {
    let first = [
        (10, Layer::Part, Some(RED), 1),
        (11, Layer::Feature, Some(RED), 1),
        (12, Layer::Face, Some(RED), 1),
    ];
    let second = [
        (10, Layer::Feature, Some(BLUE), 2),
        (11, Layer::Feature, Some(BLUE), 2),
        (12, Layer::Face, Some(RED), 2),
    ];
    for [one, other] in [[&first, &second], [&second, &first]] {
        let search = super::Found {
            unopened: found(one),
            stopped: found(other),
            stops: BTreeMap::new(),
        };
        let plan = filled(&[(12, Layer::Feature, Some(GREY), 0)], search);
        assert_eq!(coloured(&plan), [(10, BLUE), (12, GREY)]);
        assert!(plan.faces[&face(11)].definition.is_none());
    }
}

#[test]
fn a_stream_that_stops_gives_each_face_the_colour_that_the_search_alone_gives() {
    let faces: [PartFace<'_>; 2] = [(1, 10, &[], None), (1, 11, &NAMED, None)];
    let grey = [Shown::Rgb(GREY)];
    let blue = [Shown::Rgb(BLUE)];
    let red =
        |stream: VisualStates| stream.searched_face([37, STAMP], [2, 0, 7], &[Shown::Rgb(RED)]);
    let single = VisualStates::single;
    for (before, other) in [
        (single().part(&grey), GREY),
        (single().part(&grey).solid_body(501, &blue), BLUE),
    ] {
        let stream = red(before.unknown());
        let (plan, search) = plans_with(&stream, &faces, &[], &[], Vec::new());
        assert_eq!(coloured(&search).last(), Some(&(11, RED)));
        assert_eq!(coloured(&plan), [(10, other), (11, RED)]);
        assert_eq!(plan.unresolved_details[0].reason, super::STOPPED);
    }
    // The component of the face itself reads, so its colour stays.
    let stream = single().part(&grey).face([37, STAMP], [2, 0, 7], &blue);
    assert_eq!(
        coloured(&plan_of(&red(stream.unknown()), &faces)),
        [(10, GREY), (11, BLUE)]
    );
}
