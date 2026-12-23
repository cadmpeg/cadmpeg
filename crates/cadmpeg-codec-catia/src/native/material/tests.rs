// SPDX-License-Identifier: Apache-2.0
//! Material names, densities, and renderings of synthetic containers.

use cadmpeg_ir::scalar::PositiveReal;

use super::{described, stored_name, StoredDensity, StoredName, StoredRendering};
use crate::native::named_records::NamedRecords;
use crate::native::{CatiaNative, CatiaOuterContainerBinding};
use crate::test_support::test_feature_tree::{stream_with_value_block, ValuedEntity};

const CATALOG: [&str; 22] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "MaterialFeature",
    "New Material",
    "Label",
    "Steel",
    "ApplicativeSpecList",
    "SAMIsotropicMaterial",
    "SonsList",
    "DENSITY",
    "SAMDensity",
    "SAMYoungModulus",
    "String",
    "Material",
    "RenderingMaterial",
    "DiffuseColor",
    "SpecularColor",
    "Shininess",
    "Texture",
    "None",
];
const FEATURE: u8 = 0x38;
const NEW: u8 = 0x39;
const LABEL: u8 = 0x3a;
const STEEL: u8 = 0x3b;
const SPEC_LIST: u8 = 0x3c;
const ISOTROPIC: u8 = 0x3d;
const SONS: u8 = 0x3e;
const DENSITY: u8 = 0x3f;
const SAM_DENSITY: u8 = 0x40;
const YOUNG: u8 = 0x41;
const STRING: u8 = 0x42;
const MATERIAL: u8 = 0x43;
const RENDERING: u8 = 0x44;
const DIFFUSE: u8 = 0x45;
const SPECULAR: u8 = 0x46;
const SHININESS: u8 = 0x47;
const TEXTURE: u8 = 0x48;
const NONE: u8 = 0x49;

fn record(entity_id: u32, fields: [u8; 2], payload: &[u8], suffix: &[u8]) -> ValuedEntity {
    ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x08, fields[0], fields[1]],
        payload: [payload, &[0xfe]].concat(),
        value: vec![0xfe],
        suffix: suffix.to_vec(),
    }
}

fn scalar(class: u8, value: f64) -> Vec<u8> {
    [&[0x85, 0x96, 0x82, class, 0xe6][..], &value.to_le_bytes()].concat()
}

/// A material container with one material of the label `Steel` for each of
/// `densities`: feature, its isotropic description, and the two values that
/// this lists.
fn container(densities: &[f64]) -> (CatiaNative, Vec<u8>) {
    let mut records = Vec::new();
    for (first, density) in (1..).step_by(4).zip(densities) {
        let token = |entity: u32| 0x81 + u8::try_from(entity).expect("a small entity");
        let list = |field: u8, members: &[u32]| {
            let mut bytes = vec![field, token(u32::try_from(members.len()).unwrap()), 0x81];
            bytes.extend(members.iter().flat_map(|member| [token(*member); 2]));
            bytes
        };
        let mut feature = record(first, [FEATURE, NEW], &list(SPEC_LIST, &[first + 1]), &[]);
        feature.value = vec![LABEL, 0x81, 0xe8, 0xc0, 0x12, 0x37, STEEL, 0xfe, 0xfe];
        records.push(feature);
        let sons = list(SONS, &[first + 2, first + 3]);
        records.push(record(first + 1, [ISOTROPIC, ISOTROPIC], &sons, &[]));
        records.push(record(
            first + 2,
            [DENSITY, YOUNG],
            &[],
            &scalar(DENSITY, 2.0e11),
        ));
        records.push(record(
            first + 3,
            [DENSITY, SAM_DENSITY],
            &[],
            &scalar(DENSITY, *density),
        ));
    }
    let groups = vec![0x81; records.len()];
    material_container(&records, &groups)
}

fn material_container(records: &[ValuedEntity], groups: &[u8]) -> (CatiaNative, Vec<u8>) {
    let bytes = stream_with_value_block(records, groups, &CATALOG);
    let mut native = CatiaNative::decode(&bytes);
    native.object_graphs[0].outer_container = Some(CatiaOuterContainerBinding {
        data_offset: 0,
        ordinal: 1,
        class_name: "CATMaterialCont".to_owned(),
        base_class: "CATFeatCont".to_owned(),
        stream_name: "Cont".to_owned(),
    });
    (native, bytes)
}

/// The property `key` with the counted reals `values`.
fn reals(key: u8, values: &[f64]) -> Vec<u8> {
    let count = 0x81 + u8::try_from(values.len()).expect("a small count");
    let mut bytes = vec![key, 0x81, 0xe8, 0xe4, 0x07, 0x37, count, 0x81];
    for value in values {
        bytes.push(0xe6);
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0xfe);
    bytes
}

/// What the container states for `Steel`, whose one description is a rendering
/// with `properties`.
fn rendering(properties: &[Vec<u8>]) -> StoredRendering {
    let mut feature = record(1, [FEATURE, NEW], &[SPEC_LIST, 0x82, 0x81, 0x83, 0x83], &[]);
    feature.value = vec![LABEL, 0x81, 0xe8, 0xc0, 0x12, 0x37, STEEL, 0xfe, 0xfe];
    let mut look = record(2, [RENDERING, RENDERING], &[], &[]);
    look.value = [properties.concat(), vec![0xfe]].concat();
    let (native, bytes) = material_container(&[feature, look], &[0x81; 2]);
    let mut read = described(&native, &NamedRecords::new(&bytes, &native));
    let steel = read.remove("Steel").expect("the material");
    assert_eq!(steel.density, StoredDensity::Absent);
    steel.rendering
}

#[test]
fn a_material_has_the_look_that_its_rendering_states() {
    let texture = [TEXTURE, 0x81, 0xe8, 0xc0, 0x12, 0x37, STEEL, 0xfe];
    let properties = [
        reals(DIFFUSE, &[0.25, 0.5, 0.75]),
        reals(SPECULAR, &[0.1, 0.2, 0.3]),
        reals(SHININESS, &[0.4]),
        texture.to_vec(),
    ];
    let StoredRendering::Stated(look) = rendering(&properties) else {
        panic!("a rendering");
    };
    assert_eq!(
        look.diffuse,
        cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0)
    );
    let stated = look.properties.iter();
    assert_eq!(
        stated
            .map(|(name, value)| (name.as_str(), value.get()))
            .collect::<Vec<_>>(),
        [
            ("Shininess", 0.4),
            ("SpecularColor.b", 0.3),
            ("SpecularColor.g", 0.2),
            ("SpecularColor.r", 0.1),
        ]
    );
    assert!(look.textured);
    let StoredRendering::Stated(plain) = rendering(&properties[2..3]) else {
        panic!("a rendering without a diffuse color");
    };
    assert_eq!((plain.diffuse, plain.properties.len()), (None, 1));
    assert_eq!(rendering(&[]), StoredRendering::Absent);
    assert_eq!(
        rendering(&[reals(DIFFUSE, &[0.25, 0.5, 7.0])]),
        StoredRendering::Unread
    );
}

/// The value that has no reading does not take the others with it.
#[test]
fn a_rendering_keeps_its_values_beside_one_without_a_reading() {
    let diffuse = || reals(DIFFUSE, &[0.25, 0.5, 0.75]);
    let unset = |key| vec![key, 0x81, 0xe8, 0xc0, 0x07, 0x37, 0xfe, 0xfe];
    let text = vec![SPECULAR, 0x81, 0xe8, 0xc0, 0x12, 0x37, STEEL, 0xfe];
    for (other, unread) in [
        (reals(SHININESS, &[0.4, 0.5]), true),
        (reals(SHININESS, &[f64::INFINITY]), true),
        (reals(SHININESS, &[0.4]), false),
        (unset(SHININESS), false),
        (reals(SPECULAR, &[0.1, 0.2]), true),
        (reals(SPECULAR, &[0.1, 0.2, 7.0]), true),
        (text, true),
        (unset(SPECULAR), false),
    ] {
        let values = [diffuse(), other];
        let StoredRendering::Stated(look) = rendering(&values) else {
            panic!("a rendering");
        };
        assert!(look.diffuse.is_some());
        assert_eq!(look.unread, unread, "{values:02x?}");
        let alone = rendering(&values[1..]);
        assert_eq!(alone == StoredRendering::Unread, unread, "{values:02x?}");
    }
    let StoredRendering::Stated(look) =
        rendering(&[reals(DIFFUSE, &[0.25, 0.5]), reals(SHININESS, &[0.4])])
    else {
        panic!("a rendering without a diffuse color");
    };
    assert_eq!(
        (look.diffuse, look.properties.len(), look.unread),
        (None, 1, true)
    );
    assert_eq!(rendering(&[unset(DIFFUSE)]), StoredRendering::Absent);
}

#[test]
fn a_material_has_the_density_that_its_isotropic_description_lists() {
    let (mut native, bytes) = container(&[7860.0]);
    let read = described(&native, &NamedRecords::new(&bytes, &native));
    assert_eq!(read.keys().copied().collect::<Vec<_>>(), ["Steel"]);
    let StoredDensity::Stated(density) = read["Steel"].density else {
        panic!("a density");
    };
    assert!((density.get() - 7.86e-6).abs() < 1.0e-18, "{density:?}");

    native.object_graphs[0].outer_container = None;
    assert!(described(&native, &NamedRecords::new(&bytes, &native)).is_empty());
}

#[test]
fn materials_of_one_label_state_the_density_that_they_share() {
    let steel = PositiveReal::new(7860.0 * 1.0e-9).expect("a density");
    for (stored, density) in [
        ([7860.0, 7860.0], StoredDensity::Stated(steel)),
        ([7860.0, 7700.0], StoredDensity::Unread),
        ([-1.0, -1.0], StoredDensity::Unread),
    ] {
        let (native, bytes) = container(&stored);
        let read = described(&native, &NamedRecords::new(&bytes, &native));
        assert_eq!(read.keys().copied().collect::<Vec<_>>(), ["Steel"]);
        assert_eq!(read["Steel"].density, density);
        assert_eq!(read["Steel"].rendering, StoredRendering::Absent);
    }
}

#[test]
fn a_string_record_of_the_name_material_holds_a_material_name() {
    let steel = Some(StoredName::Text("Steel"));
    for (fields, suffix, name) in [
        ([STRING, MATERIAL], [0x85, 0x93, 0x82, STRING, STEEL], steel),
        ([STRING, MATERIAL], [0x85, 0x93, 0x82, 0xfe, STEEL], steel),
        (
            [STRING, MATERIAL],
            [0x85, 0x93, 0x82, STRING, 0xe9],
            Some(StoredName::Unread),
        ),
        ([STRING, LABEL], [0x85, 0x93, 0x82, STRING, STEEL], None),
        ([STRING, MATERIAL], [0x85, 0x93, 0x82, STRING, NONE], None),
    ] {
        let bytes = stream_with_value_block(&[record(1, fields, &[], &suffix)], &[0x81], &CATALOG);
        let native = CatiaNative::decode(&bytes);
        assert_eq!(
            stored_name(&native.entity_records[0], &native.catalogs[0]),
            name
        );
    }
}
