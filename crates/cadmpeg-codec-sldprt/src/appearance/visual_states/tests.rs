// SPDX-License-Identifier: Apache-2.0
//! Native ownership and precedence regressions.

use super::{body_identity, merge, Choice, Layer};
use crate::appearance::AppearanceDefinition;
use crate::layout::visual_component_body_prefix as prefix;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

#[test]
fn body_scalar_requires_the_complete_duplicated_component_identity() {
    let mut bytes = vec![0; prefix::LEN];
    bytes[prefix::CLASS_TOKEN..prefix::CLASS_TOKEN + 2].copy_from_slice(&0x8023_u16.to_le_bytes());
    bytes[prefix::IDENTITY..prefix::IDENTITY + 4].copy_from_slice(&907_u32.to_le_bytes());
    bytes[prefix::IDENTITY_COPY..prefix::IDENTITY_COPY + 4].copy_from_slice(&907_u32.to_le_bytes());
    assert_eq!(body_identity(&bytes), Some(907));
    for at in [prefix::ZERO_PADDING, prefix::IDENTITY_COPY] {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert_eq!(body_identity(&changed), None);
    }
    for n in 0..prefix::LEN {
        assert_eq!(body_identity(&bytes[..n]), None);
    }
    bytes[prefix::IDENTITY..prefix::IDENTITY + 4].fill(0);
    bytes[prefix::IDENTITY_COPY..prefix::IDENTITY_COPY + 4].fill(0);
    assert_eq!(body_identity(&bytes), None);
}

fn choice(layer: Layer, rgb: Option<[u8; 3]>) -> Choice {
    Choice {
        layer,
        ordinal: 8,
        definition: rgb.map(|rgb| AppearanceDefinition {
            name: "Scoped test appearance".into(),
            color: Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255),
            packed_hex: format!("{:02x}{:02x}{:02x}00", rgb[0], rgb[1], rgb[2]),
            source_name: cadmpeg_ir::StreamName::try_from("ThirdPtyStore/VisualStates".to_owned())
                .unwrap(),
            record_offset: 12,
        }),
    }
}

#[test]
fn higher_scope_and_conflicting_equal_scope_remain_unresolved_in_both_orders() {
    let face = mint::<FaceId>("sldprt:brep:face#17");
    for inputs in [
        [
            choice(Layer::Part, Some([240, 240, 240])),
            choice(Layer::Feature, None),
        ],
        [
            choice(Layer::Feature, None),
            choice(Layer::Part, Some([240, 240, 240])),
        ],
        [
            choice(Layer::Feature, Some([25, 50, 75])),
            choice(Layer::Feature, Some([75, 50, 25])),
        ],
        [
            choice(Layer::Feature, Some([75, 50, 25])),
            choice(Layer::Feature, Some([25, 50, 75])),
        ],
    ] {
        let mut choices = BTreeMap::new();
        for input in inputs {
            merge(&mut choices, face.clone(), input);
        }
        assert_eq!(choices[&face].layer, Layer::Feature);
        assert!(choices[&face].definition.is_none());
    }
}

#[test]
fn feature_scope_keeps_distinct_four_word_owners_and_requires_unique_history_object() {
    use crate::brep::attrib::NativeIdentity;
    use crate::records::{FeatureHistory, FeatureInputLane, FeatureInputName, ObjectId};
    let feature: crate::records::Feature = json::from_value(cadmpeg_core::json!({
        "id":"history:corner", "parent":"history", "source_id":"47", "ordinal":0,
        "name":"Corner", "kind":"Fillet"
    }))
    .unwrap();
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature.clone()],
    }];
    let mut lanes = vec![FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 4].into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(47),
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
    let faces: Vec<_> = [17, 23]
        .into_iter()
        .map(|owner| NativeIdentity {
            target: FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap(),
            values: vec![36, 47, 0x6523_4178, 0],
        })
        .collect();
    let ir = cadmpeg_ir::CadIr::empty();
    let read = crate::design_read::DesignRead {
        nodes: vec![crate::design_read::nodes::Node {
            id: mint::<cadmpeg_ir::design::ids::FeatureId>("sldprt:model:feature#47"),
            name: Some("Corner".into()),
            suppressed: false,
            native_ref: "history:corner".into(),
            role: crate::design_read::nodes::Role::Other,
            references: Vec::new(),
            repeats: None,
        }],
        ..Default::default()
    };
    let run = |histories: &[FeatureHistory], lanes: &[FeatureInputLane], timestamp| {
        let inputs = super::Inputs {
            geometry: &ir.geometry,
            read: &read,
            histories,
            lanes,
            faces: &faces,
            bodies: &[],
        };
        super::feature_faces(&inputs, &super::lane_objects(&inputs), 47, timestamp)
    };
    let selected = run(&histories, &lanes, 0x6523_4178).unwrap();
    assert_eq!(selected.resolved.len(), 2);
    assert!(selected.uncertain.is_empty());
    assert!(run(&histories, &lanes, 0x6523_4179).is_none());
    histories[0].features.push(feature);
    assert!(run(&histories, &lanes, 0x6523_4178).is_none());
    histories[0].features.pop();
    lanes[0].names.clear();
    assert!(run(&histories, &lanes, 0x6523_4178).is_none());
}

#[test]
fn a_face_of_merged_faces_is_a_face_of_each_feature_whose_list_it_carries() {
    use crate::brep::attrib::NativeIdentity;
    use crate::records::{FeatureHistory, FeatureInputLane, FeatureInputName, ObjectId};
    let feature = |source: u32, name: &str| -> crate::records::Feature {
        json::from_value(cadmpeg_core::json!({
            "id": format!("history:{name}"), "parent": "history",
            "source_id": source.to_string(), "ordinal": source - 47,
            "name": name, "kind": "Fillet"
        }))
        .unwrap()
    };
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature(47, "Corner"), feature(48, "Edge")],
    }];
    let name = |ordinal: u32, offset: u64, object: u32, value: &str| FeatureInputName {
        id: format!("name{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset,
        object_id: ObjectId::from_value(object),
        value: value.into(),
    };
    let lanes = vec![FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 4].into(),
        classes: Vec::new(),
        names: vec![name(0, 0, 47, "Corner"), name(1, 2, 48, "Edge")],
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
    let face = |owner: u32| FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap();
    let faces = [(17, 47), (17, 48), (23, 47)].map(|(owner, source)| NativeIdentity {
        target: face(owner),
        values: vec![36, source, 0x6523_4178 + source, 0],
    });
    let ir = cadmpeg_ir::CadIr::empty();
    let node = |source: u32, history: &str| crate::design_read::nodes::Node {
        id: cadmpeg_ir::design::ids::FeatureId::mint(format!("sldprt:model:feature#{source}"))
            .unwrap(),
        name: None,
        suppressed: false,
        native_ref: history.into(),
        role: crate::design_read::nodes::Role::Other,
        references: Vec::new(),
        repeats: None,
    };
    let read = crate::design_read::DesignRead {
        nodes: vec![node(47, "history:Corner"), node(48, "history:Edge")],
        ..Default::default()
    };
    let inputs = super::Inputs {
        geometry: &ir.geometry,
        read: &read,
        histories: &histories,
        lanes: &lanes,
        faces: &faces,
        bodies: &[],
    };
    let resolved = |source: u32| {
        let lanes = super::lane_objects(&inputs);
        super::feature_faces(&inputs, &lanes, source, 0x6523_4178 + source)
            .unwrap()
            .resolved
    };
    assert_eq!(resolved(47), [face(17), face(23)].into());
    assert_eq!(resolved(48), [face(17)].into());
    let colour = |choices: &BTreeMap<FaceId, Choice>, owner| {
        choices[&face(owner)]
            .definition
            .as_ref()
            .map(|definition| definition.color)
    };
    for colours in [
        [Some([10, 20, 30]), None],
        [Some([10, 20, 30]), Some([30, 20, 10])],
    ] {
        let mut choices = BTreeMap::new();
        for (source, rgb) in [47, 48].into_iter().zip(colours) {
            let Some(rgb) = rgb else { continue };
            for target in resolved(source) {
                merge(&mut choices, target, choice(Layer::Feature, Some(rgb)));
            }
        }
        let first = Some(Color::from_rgba8(10, 20, 30, 255));
        assert_eq!(colour(&choices, 23), first);
        let merged = if colours[1].is_some() { None } else { first };
        assert_eq!(colour(&choices, 17), merged);
    }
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

fn state_bodies(
    configurations: &[crate::design_read::configurations::Configuration],
    keys: &[&str],
) -> Option<std::collections::BTreeSet<cadmpeg_ir::ids::BodyId>> {
    let class = b"visStateKeyData_c";
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
    bytes.extend(class);
    for key in keys {
        let units: Vec<_> = key.encode_utf16().collect();
        bytes.extend([0xff, 0xfe, 0xff, u8::try_from(units.len()).unwrap()]);
        bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    }
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    super::selected_bodies(&ctx, &bytes, configurations).unwrap()
}

#[test]
fn display_key_names_one_active_configuration_whatever_display_state_it_states() {
    let mut configurations = vec![
        configuration(3, "Variant_A", true),
        configuration(5, "Variant_B", false),
    ];
    assert_eq!(
        state_bodies(&configurations, &["<Variant_A>_Bright"])
            .unwrap()
            .len(),
        1
    );
    for key in [
        "<Variant_B>_Bright",
        "<Absent>_Bright",
        "<Variant_A>_",
        "missing-separator",
    ] {
        assert!(state_bodies(&configurations, &[key]).is_none());
    }
    assert_eq!(
        state_bodies(&configurations, &["<Variant_A>_Bright", "<Variant_A>_Dim"])
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        state_bodies(&configurations, &["<Variant_A>_Bright", "Dim"])
            .unwrap()
            .len(),
        1
    );
    assert!(state_bodies(
        &configurations,
        &["<Variant_A>_Bright", "<Variant_B>_Bright"]
    )
    .is_none());
    configurations.truncate(1);
    assert!(state_bodies(&configurations, &["<Localized>_Bright"]).is_none());
    assert!(state_bodies(&configurations, &["missing-separator"]).is_none());
}

fn face_record_with_tail(
    producer: u32,
    timestamp: u32,
    own: &[u32],
    tail: &[u32],
    packed: u32,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u16:0 u16:0x8041 u16:0x0044");
    bytes.extend(producer.to_le_bytes());
    bytes.extend(timestamp.to_le_bytes());
    for word in own.iter().chain(tail) {
        bytes.extend(word.to_le_bytes());
    }
    for word in [0_u32, 0, 0, 1, 1, 2] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0x07, 0x80, 0x01, 0x00, 0x00, 0x00]);
    bytes.extend([0x09, 0x80]);
    bytes.extend(packed.to_le_bytes());
    bytes
}

fn face_record(producer: u32, timestamp: u32, own: &[u32], packed: u32) -> Vec<u8> {
    face_record_with_tail(producer, timestamp, own, &[], packed)
}

fn record_start(bytes: &[u8]) -> usize {
    bytes.len() - 36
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

fn face_scope(
    bytes: &[u8],
    declared: &BTreeMap<usize, &str>,
    faces: &[crate::brep::attrib::NativeIdentity<FaceId>],
    ir: &cadmpeg_ir::CadIr,
    packed: u32,
) -> String {
    let read = crate::design_read::DesignRead::default();
    match super::appearance_face(
        bytes,
        record_start(bytes),
        declared,
        &super::Inputs {
            geometry: &ir.geometry,
            read: &read,
            histories: &[],
            lanes: &[],
            faces,
            bodies: &[],
        },
        crate::appearance::packed_rgb(packed),
    ) {
        super::FaceScope::Face {
            face, confirmed, ..
        } => {
            if confirmed {
                face.as_str().to_owned()
            } else {
                format!("{} unconfirmed", face.as_str())
            }
        }
        super::FaceScope::Unresolved(identity, reason) => format!("{identity} {reason}"),
    }
}

#[test]
fn face_scope_record_names_the_face_its_identity_object_carries() {
    use crate::brep::attrib::NativeIdentity;
    let face = |owner: u32| FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap();
    let bytes = face_record(37, 0x5856_43d3, &[2], 0x00ff_ffff);
    let faces = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2],
    }];
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0xff, 0xff])));
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    let later = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2, 0, 1],
    }];
    let declared = BTreeMap::from([(0, "moFromSktEntSurfIdRep_c")]);
    assert_eq!(
        face_scope(&bytes, &declared, &later, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &later, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    let shorter = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2],
    }];
    let three = face_record(37, 0x5856_43d3, &[2, 7, 9], 0x00ff_ffff);
    assert_eq!(
        face_scope(&three, &BTreeMap::new(), &shorter, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    let disjoint = [
        NativeIdentity {
            target: face(17),
            values: vec![74, 37, 0x5856_43d3, 0, 9],
        },
        NativeIdentity {
            target: face(23),
            values: vec![74, 37, 0x5856_43d3, 0, 8],
        },
    ];
    assert!(
        face_scope(&three, &BTreeMap::new(), &disjoint, &ir, 0x00ff_ffff)
            .contains("no single current face")
    );
    let wide = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2, 7, 9],
    }];
    assert_eq!(
        face_scope(&three, &BTreeMap::new(), &wide, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    let missing = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d4, 0, 2],
    }];
    assert!(
        face_scope(&bytes, &BTreeMap::new(), &missing, &ir, 0x00ff_ffff)
            .contains("no single current face")
    );
}

#[test]
fn resolved_face_scope_keeps_sibling_face_appearance() {
    use crate::brep::attrib::NativeIdentity;
    use crate::test_support::container::{make_block, outer_header, scan};
    let face_a = FaceId::mint("sldprt:brep:face#17").unwrap();
    let face_b = FaceId::mint("sldprt:brep:face#23").unwrap();
    let body_id = cadmpeg_ir::ids::BodyId::mint("sldprt:brep:body#1").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let body =
        cadmpeg_ir::topology::Body::new(body_id.clone(), cadmpeg_ir::topology::BodyKind::Solid);
    let shell_id = cadmpeg_ir::ids::ShellId::mint("sldprt:brep:shell#1").unwrap();
    let region_id = cadmpeg_ir::ids::RegionId::mint("sldprt:brep:region#1").unwrap();
    let shell = cadmpeg_ir::topology::Shell::new(shell_id.clone(), region_id.clone());
    let region = cadmpeg_ir::topology::Region::new(region_id, body_id, vec![shell_id]);
    ir.geometry.bodies.push(body);
    ir.geometry.regions.push(region);
    ir.geometry.shells.push(shell);
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0x00, 0x00])));
    ir.geometry
        .faces
        .push(topology_face(23, Some([0x00, 0xff, 0x00])));
    let mut vs = Vec::new();
    let push_class = |out: &mut Vec<u8>, name: &str| {
        out.extend([0xff, 0xff, 1, 0]);
        out.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        out.extend(name.as_bytes());
    };
    push_class(&mut vs, "visStateKeyData_c");
    let key = "<Default>_Display";
    let units: Vec<_> = key.encode_utf16().collect();
    vs.extend([0xff, 0xfe, 0xff, u8::try_from(units.len()).unwrap()]);
    vs.extend(units.into_iter().flat_map(u16::to_le_bytes));
    push_class(&mut vs, "moFromSktEntSurfIdRep_c");
    vs.extend(face_record(37, 0x5856_43d3, &[2], 0x0000_00ff));
    vs.extend(face_record(37, 0x5856_43d3, &[3], 0x0000_ff00));
    let mut source = outer_header();
    source.extend(make_block(0x41, "ThirdPtyStore/VisualStates", &vs));
    let scan = scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let read = crate::design_read::DesignRead {
        configurations: vec![configuration(1, "Default", true)],
        ..crate::design_read::DesignRead::default()
    };
    let faces = [
        NativeIdentity {
            target: face_a.clone(),
            values: vec![74, 37, 0x5856_43d3, 0, 2],
        },
        NativeIdentity {
            target: face_b.clone(),
            values: vec![74, 37, 0x5856_43d3, 0, 3],
        },
    ];
    let plan = super::resolve(
        &ctx,
        &scan,
        super::Inputs {
            geometry: &ir.geometry,
            read: &read,
            histories: &[],
            lanes: &[],
            faces: &faces,
            bodies: &[],
        },
    )
    .unwrap();
    assert_eq!(plan.unresolved, 0);
    assert!(plan.faces[&face_a].definition.is_some());
    assert!(plan.faces[&face_b].definition.is_some());
}

#[test]
fn face_scope_record_needs_one_face_and_the_class_its_declaration_gives() {
    use crate::brep::attrib::NativeIdentity;
    let face = |owner: u32| FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap();
    let bytes = face_record(37, 0x5856_43d3, &[2], 0x00ff_ffff);
    let faces = [
        NativeIdentity {
            target: face(17),
            values: vec![74, 37, 0x5856_43d3, 0, 2],
        },
        NativeIdentity {
            target: face(23),
            values: vec![72, 37, 0x5856_43d3, 0, 2],
        },
    ];
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0xff, 0xff])));
    ir.geometry
        .faces
        .push(topology_face(23, Some([0xff, 0xff, 0xff])));
    assert!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff)
            .contains("no single current face")
    );
    let declared = BTreeMap::from([(0, "moFromSktEntSurfIdRep_c")]);
    assert_eq!(
        face_scope(&bytes, &declared, &faces, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
    let declared = BTreeMap::from([(0, "moFilletSurfIdRep_c")]);
    assert_eq!(
        face_scope(&bytes, &declared, &faces, &ir, 0x00ff_ffff),
        face(23).as_str()
    );
}

#[test]
fn face_scope_record_states_the_colour_the_face_stores() {
    use crate::brep::attrib::NativeIdentity;
    let owning = mint::<FaceId>("sldprt:brep:face#17");
    let bytes = face_record(37, 0x5856_43d3, &[2], 0x00ed_e9e4);
    let faces = [NativeIdentity {
        target: owning.clone(),
        values: vec![74, 37, 0x5856_43d3, 0, 2],
    }];
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xe4, 0xe9, 0xed])));
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ed_e9e4),
        owning.as_str()
    );
    ir.geometry.faces[0].color = Some(Color::from_rgba8(0xc0, 0xc0, 0xc0, 255));
    assert!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ed_e9e4)
            .contains("differs from the colour stored")
    );
    ir.geometry.faces[0].color = None;
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ed_e9e4),
        format!("{} unconfirmed", owning.as_str())
    );
}

#[test]
fn face_scope_record_names_the_face_its_words_name_before_a_trailing_word() {
    use crate::brep::attrib::NativeIdentity;
    let face = |owner: u32| FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap();
    let faces = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2],
    }];
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0xff, 0xff])));
    for tail in [&[0_u32][..], &[0, 0]] {
        let bytes = face_record_with_tail(37, 0x5856_43d3, &[2], tail, 0x00ff_ffff);
        assert_eq!(
            face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff),
            face(17).as_str()
        );
        let declared = BTreeMap::from([(0, "moFromSktEntSurfIdRep_c")]);
        assert_eq!(
            face_scope(&bytes, &declared, &faces, &ir, 0x00ff_ffff),
            face(17).as_str()
        );
    }
    let bytes = face_record_with_tail(37, 0x5856_43d3, &[2, 7], &[0], 0x00ff_ffff);
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
}

#[test]
fn face_scope_record_whose_run_carries_no_word_names_no_face() {
    use crate::brep::attrib::NativeIdentity;
    let face = |owner: u32| FaceId::mint(format!("sldprt:brep:face#{owner}")).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0xff, 0xff])));
    let bytes = face_record(37, 0x5856_43d3, &[], 0x00ff_ffff);
    let faces = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 9],
    }];
    assert!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff)
            .contains("no single current face")
    );
    let bytes = face_record(37, 0x5856_43d3, &[2], 0x00ff_ffff);
    let faces = [NativeIdentity {
        target: face(17),
        values: vec![74, 37, 0x5856_43d3, 0, 2],
    }];
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff),
        face(17).as_str()
    );
}

#[test]
fn face_scope_record_without_an_abutting_identity_names_no_face() {
    let ir = cadmpeg_ir::CadIr::empty();
    let bytes = face_record(37, 0x5856_43d3, &[2], 0x00ff_ffff);
    let record = &bytes[record_start(&bytes)..];
    for filler in [0x00_u8, 0xff, 0x5a] {
        let mut stream = vec![filler; 32];
        stream.extend(record);
        assert!(face_scope(&stream, &BTreeMap::new(), &[], &ir, 0x00ff_ffff)
            .contains("no identity object"));
    }
}

/// The timestamp has bit 15 set, so the bytes eight after the true head pass the head test too.
#[test]
fn face_scope_record_tries_the_head_of_the_longest_own_word_run() {
    use crate::brep::attrib::NativeIdentity;
    let face = FaceId::mint("sldprt:brep:face#17".to_owned()).unwrap();
    let bytes = face_record(77, 0x5F3A_9C21, &[5, 7], 0x00ff_ffff);
    let faces = [NativeIdentity {
        target: face.clone(),
        values: vec![40, 77, 0x5F3A_9C21, 0, 5, 7],
    }];
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .faces
        .push(topology_face(17, Some([0xff, 0xff, 0xff])));
    assert_eq!(
        face_scope(&bytes, &BTreeMap::new(), &faces, &ir, 0x00ff_ffff),
        face.as_str()
    );
}
