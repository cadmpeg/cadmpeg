// SPDX-License-Identifier: Apache-2.0
//! Synthetic legacy products (`docs/formats/catia.md` §3.7 and §7.1).

use crate::test_support::test_legacy_run::Run;
use crate::test_support::test_product::external_identity;

/// The time in the document identity that types the catalog classes.
const CATALOG_TIME: u32 = 1;

/// What a type or a prototype names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// The document that types each catalog class.
    Catalog,
    /// The component document of this time.
    Document(u32),
    Entity(u32),
}

impl Target {
    fn link(self) -> Option<Vec<u8>> {
        match self {
            Self::Catalog => {
                let mut link = external_identity(CATALOG_TIME);
                link[7] = 0xca;
                Some(link)
            }
            Self::Document(time) => Some(external_identity(time)),
            Self::Entity(_) => None,
        }
    }
}

/// What the representation of an instance stores in `_Position`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Position {
    /// No field.
    Absent,
    /// A field without a value.
    Empty,
    Reals(Vec<f64>),
}

/// One entity after identity one.
#[derive(Debug, Clone)]
pub(crate) struct Entity {
    pub(crate) class: &'static str,
    pub(crate) typed: Target,
    pub(crate) texts: Vec<(&'static str, &'static str)>,
    pub(crate) position: Position,
    /// Whether the entity has the `_Reps` role in its schema.
    pub(crate) shapes: bool,
    pub(crate) prototype: Option<Target>,
    pub(crate) owner: Option<u32>,
    pub(crate) lists: Vec<(&'static str, Vec<u32>)>,
}

pub(crate) fn definition(entity_id: u32, name: &'static str, components: &[u32]) -> (u32, Entity) {
    let mut lists = vec![("_RefProduct", vec![entity_id])];
    if !components.is_empty() {
        lists.push(("_Component", components.to_vec()));
    }
    let entity = Entity {
        class: name,
        typed: Target::Catalog,
        texts: vec![("_PartNumber", name)],
        position: Position::Absent,
        shapes: false,
        prototype: None,
        owner: None,
        lists,
    };
    (entity_id, entity)
}

/// An instance of `owner` whose representation is the entity after it.
pub(crate) fn instance(
    entity_id: u32,
    name: &'static str,
    part_number: &'static str,
    prototype: Option<Target>,
    owner: u32,
) -> (u32, Entity) {
    let entity = Entity {
        class: part_number,
        typed: Target::Catalog,
        texts: vec![("_InstanceName", name)],
        position: Position::Absent,
        shapes: false,
        prototype,
        owner: Some(owner),
        lists: vec![("_BagRepsList", vec![entity_id + 1])],
    };
    (entity_id, entity)
}

pub(crate) fn representation(entity_id: u32, position: Position) -> (u32, Entity) {
    let entity = Entity {
        class: "Representation",
        typed: Target::Catalog,
        texts: Vec::new(),
        position,
        shapes: true,
        prototype: None,
        owner: Some(entity_id - 1),
        lists: Vec::new(),
    };
    (entity_id, entity)
}

/// The run of `entities` and its object records.
pub(crate) fn product(version: u8, big_endian: bool, entities: &[(u32, Entity)]) -> Vec<u8> {
    let stores_types = version >= 6;
    let mut types = Vec::new();
    let place = |types: &[Target], target| {
        types
            .iter()
            .position(|known| *known == target)
            .map(|place| u32::try_from(place + 1).expect("fixture type"))
    };
    let mut run = Run::in_form(version, big_endian, &[]);
    run.typed_identity(1, &[]);
    if stores_types {
        run.link_target(Target::Catalog);
        types.push(Target::Catalog);
    }
    for (entity_id, entity) in entities {
        run.head(entity.class, entity_id + 100);
        run.typed_identity(*entity_id, &[]);
        match (place(&types, entity.typed), entity.typed) {
            _ if !stores_types => {}
            (Some(index), _) => {
                run.raw(&[0xfd]).selector(index);
            }
            (None, Target::Entity(_)) => {
                run.raw(&[0x81]);
            }
            (None, target) => {
                run.link_target(target);
                types.push(target);
            }
        }
        for (role, value) in &entity.texts {
            run.text(role, value);
        }
        match &entity.position {
            Position::Absent => {}
            Position::Empty => {
                run.name("_Position").selector(7);
                run.raw(&[0xe9, 0x34, 0x07, 0x04, 0x01, 0xfe]);
            }
            Position::Reals(reals) => {
                run.reals("_Position", reals);
            }
        }
        if entity.shapes {
            run.name("_Reps").selector(7);
            run.raw(&[0xe8, 0xe0, 0x1a, 0x01, 0xfe, 0xfe, 0xfe]);
        }
    }
    run.open_objects();
    let slot_bits = if version >= 15 { 4 } else { 3 };
    for (_, entity) in entities {
        let index = place(&types, entity.typed);
        let mut slots = u8::from(entity.prototype.is_some());
        if entity.owner.is_some() {
            slots |= 0x04;
        }
        let stated = u8::try_from(index.unwrap_or(0)).expect("fixture type");
        run.raw(&[stated << slot_bits | slots]);
        if index.is_none() {
            run.link_target(entity.typed);
            types.push(entity.typed);
        }
        if let Some(prototype) = entity.prototype {
            run.link_target(prototype);
        }
        if let Some(owner) = entity.owner {
            run.selector(owner);
        }
        run.raw(&[0xfe]);
        for (role, members) in &entity.lists {
            run.name(role);
            run.selector(u32::try_from(members.len()).expect("fixture count"));
            run.selector(0);
            for member in members {
                run.selector(*member);
                if version >= 26 {
                    run.selector(1);
                }
            }
        }
        run.raw(&[0xfe]);
    }
    run.bytes
}

impl Run {
    /// The reference token of `target`.
    pub(crate) fn link_target(&mut self, target: Target) -> &mut Self {
        match (target.link(), target) {
            (Some(mut link), _) => {
                if self.is_big_endian() {
                    link[1..5].reverse();
                }
                self.raw(&link)
            }
            (None, Target::Entity(entity_id)) => self.selector(entity_id),
            (None, target) => panic!("{target:?} has a link"),
        }
    }
}

pub(crate) const IDENTITY: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// The structure of [`crate::test_support::test_product::frame`].
pub(crate) fn legacy_frame(version: u8) -> Vec<u8> {
    let mut raised = IDENTITY;
    raised[11] = 5.0;
    let bolt = Some(Target::Document(9));
    product(
        version,
        false,
        &[
            definition(2, "Frame", &[3, 5, 7]),
            instance(3, "Bolt.1", "Bolt", bolt, 2),
            representation(4, Position::Reals(IDENTITY.to_vec())),
            instance(5, "Bolt.2", "Bolt", bolt, 2),
            representation(6, Position::Reals(raised.to_vec())),
            instance(7, "Hinge.1", "Hinge", Some(Target::Entity(9)), 2),
            representation(8, Position::Reals(IDENTITY.to_vec())),
            definition(9, "Hinge", &[10]),
            instance(10, "Pin.1", "Pin", Some(Target::Document(12)), 9),
            representation(11, Position::Absent),
        ],
    )
}
