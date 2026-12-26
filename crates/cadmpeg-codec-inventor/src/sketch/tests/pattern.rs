// SPDX-License-Identifier: Apache-2.0
//! Rectangular sketch patterns.

use super::super::pattern::{parse as parse_pattern, SketchPatternPayload, TYPE};
use super::*;
use crate::sketch::{POLYGON_RELATION_TYPE, POLYGON_TYPE};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    Operand, SketchPattern, SketchPatternDirection, SketchPatternLayout, SketchRelation,
};
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;

const SKETCH: u32 = 3;
const LINE: u32 = 8;
const ANCHOR: u32 = 18;
const PATTERN: u32 = 31;
const INSTANCES: [u32; 3] = [32, 33, 34];
const PARAMETER: u32 = 41;
/// The point and the circle of each instance, the seed first.
const MEMBERS: [[u32; 2]; 3] = [[12, 13], [14, 15], [16, 17]];

/// The stored values that a test changes.
struct Stored {
    members: Vec<(u32, u32)>,
    second_line: u32,
    senses: [i32; 2],
    state: [u8; 6],
    list: Vec<u32>,
    control: u32,
    spacing_cm: f64,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            members: MEMBERS
                .iter()
                .zip(INSTANCES)
                .flat_map(|(members, instance)| members.map(|member| (member, instance)))
                .collect(),
            second_line: 0,
            senses: [1, 1],
            state: [0; 6],
            list: Vec::new(),
            control: 1,
            spacing_cm: 0.5,
        }
    }
}

fn pattern_bytes(stored: &Stored) -> Vec<u8> {
    let mut bytes = content(PATTERN - 1);
    push_fields(&mut bytes, "i32:-1 u16:6 u16:0x3000");
    word(
        &mut bytes,
        u32::try_from(stored.members.len()).expect("member count"),
    );
    push_fields(&mut bytes, "00*8");
    for (member, instance) in &stored.members {
        word(&mut bytes, *member);
        word(&mut bytes, *instance);
    }
    word(&mut bytes, SKETCH);
    bytes.extend(list(2, &stored.list));
    bytes.extend([0, 0, 1]);
    word(&mut bytes, stored.control);
    word(&mut bytes, 3);
    for instance in INSTANCES {
        word(&mut bytes, instance);
    }
    word(&mut bytes, LINE);
    word(&mut bytes, stored.second_line);
    for sense in stored.senses {
        bytes.extend_from_slice(&sense.to_le_bytes());
    }
    word(&mut bytes, PARAMETER);
    word(&mut bytes, 0);
    word(&mut bytes, ANCHOR);
    bytes.extend(stored.state);
    word(&mut bytes, 42);
    word(&mut bytes, 43);
    bytes.extend_from_slice(&stored.spacing_cm.to_le_bytes());
    bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    bytes
}

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn read(stored: &Stored) -> Result<SketchPatternPayload, CodecError> {
    parse(&pattern_bytes(stored), |_, source| {
        parse_pattern(source, 22)
    })
}

fn relation(ordinal: u32, copy: u32, source: u32, control: u32) -> PmDcSketchConstraint {
    let mut bytes = constraint_header(ordinal, 0);
    for value in [
        copy,
        source,
        LINE,
        ANCHOR,
        ANCHOR,
        control,
        0x8000_0000 | PATTERN,
    ] {
        word(&mut bytes, value);
    }
    let parsed = parse(&bytes, |_, source| {
        parse_constraint(SketchConstraintTag::PolygonRelation, source, 22).expect("relation")
    });
    located(parsed, POLYGON_RELATION_TYPE, ordinal)
}

/// Three circles along the first side of a square, 5 mm apart.
fn pattern_inventory(stored: &Stored) -> SketchInventory {
    let (mut inventory, mut sketch) = closed_square_inventory();
    for (members, u) in MEMBERS.iter().zip([0.25, 0.75, 1.25]) {
        let [center, circle] = *members;
        let point = parse(&point_bytes(center - 1, SKETCH, [u, 0.5]), |_, source| {
            parse_entity(SketchEntityTag::Point, source, 22).expect("point")
        });
        inventory
            .entities
            .push(located(point, POINT_TYPE, center - 1));
        let parsed = parse(
            &circle_bytes(circle - 1, SKETCH, [0, 0], center, 1),
            |_, source| parse_entity(SketchEntityTag::Circle, source, 22).expect("circle"),
        );
        inventory
            .entities
            .push(located(parsed, CIRCLE_TYPE, circle - 1));
    }
    let mut anchor = entity_prefix(ANCHOR - 1, SKETCH, 0);
    word(&mut anchor, LINE);
    word(&mut anchor, 0x8000_0000 | PATTERN);
    let anchor = parse(&anchor, |_, source| {
        parse_entity(SketchEntityTag::Polygon, source, 22).expect("anchor")
    });
    inventory
        .entities
        .push(located(anchor, POLYGON_TYPE, ANCHOR - 1));
    let pairs = MEMBERS
        .windows(2)
        .flat_map(|pair| [(pair[1][0], pair[0][0]), (pair[1][1], pair[0][1])]);
    for ((copy, source), ordinal) in pairs.zip(18..) {
        inventory
            .constraints
            .push(relation(ordinal, copy, source, 1));
    }
    let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
    references.extend((12..=22).map(PmDcReference::from_packed));
    sketch.entities = PmDcReferenceList::new(marker, metadata, references).expect("member list");
    inventory.sketches[0] = located(sketch, SKETCH_TYPE, 2);
    inventory.patterns.push(located(
        read(stored).expect("pattern record"),
        TYPE,
        PATTERN - 1,
    ));
    inventory
}

struct Outcome {
    pattern: Option<SketchPattern<cadmpeg_ir::design::ops::sketch::Planar>>,
    unresolved: [usize; 2],
    native_losses: usize,
}

fn outcome(inventory: &SketchInventory, spacing_mm: Option<f64>) -> Outcome {
    let parameter = crate::design::ReadParameter {
        id: mint::<cadmpeg_ir::design::ids::ParameterId>("inventor:test:parameter#40"),
        owner: None,
        name: "d0".into(),
        formula: crate::test_support::formula("5", &[]),
        dimension: crate::design::PmDcUnitDimension::Length,
        number: spacing_mm.map(real),
        symbol: None,
        native_ref: "inventor:pmdc:parameter#segment-40".into(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project(&ctx, inventory, &[parameter]).expect("sketch projection");
    assert_eq!(projected.unresolved_sketches, 0);
    let mut patterns =
        projected.reads.constraints.iter().filter_map(|constraint| {
            match &constraint.design.relation {
                SketchRelation::Pattern(pattern) => {
                    assert_eq!(
                        constraint
                            .design
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str),
                        Some("inventor:pmdc:sketch-entity#segment-17")
                    );
                    Some(pattern.as_ref().clone())
                }
                _ => None,
            }
        });
    let pattern = patterns.next();
    assert!(patterns.next().is_none());
    Outcome {
        pattern,
        unresolved: [
            projected.unresolved_entities,
            projected.unresolved_constraints,
        ],
        native_losses: super::super::curve::native_losses_of(
            inventory,
            Some(&projected.stated_records),
        )
        .len(),
    }
}

fn entity(index: u32) -> cadmpeg_ir::design::ids::SketchEntityId {
    mint(&format!(
        "inventor:design:sketch-entity#segment-{}",
        index - 1
    ))
}

fn assert_native(inventory: &SketchInventory, spacing_mm: Option<f64>) {
    let outcome = outcome(inventory, spacing_mm);
    assert!(outcome.pattern.is_none());
    assert_eq!(outcome.unresolved[0], 1);
    assert_eq!(outcome.native_losses, 1);
}

#[test]
fn a_pattern_states_its_seed_its_copies_and_its_spacing_parameter() {
    for (senses, state, against) in [([1, 1], [0; 6], false), ([-1, 1], [0, 0, 0, 0, 1, 0], true)] {
        let mut inventory = pattern_inventory(&Stored {
            senses,
            state,
            ..Stored::default()
        });
        if against {
            for [center, _] in MEMBERS {
                edit_point(&mut inventory, center, |[u, v]| [2.0 - u, v]);
            }
        }
        let outcome = outcome(&inventory, Some(5.0));
        let pattern = outcome.pattern.expect("typed pattern");
        assert_eq!(pattern.seeds, MEMBERS[0].map(entity));
        assert_eq!(
            pattern
                .instances
                .iter()
                .map(|instance| (instance.index.0.clone(), instance.entities.clone()))
                .collect::<Vec<_>>(),
            [
                (vec![1], MEMBERS[1].map(entity).to_vec()),
                (vec![2], MEMBERS[2].map(entity).to_vec()),
            ]
        );
        let SketchPatternLayout::Linear { directions } = &pattern.layout else {
            panic!("linear layout");
        };
        let [axis] = directions.as_slice() else {
            panic!("one direction");
        };
        assert_eq!(
            axis.direction,
            Some(SketchPatternDirection::Along {
                line: Operand::Entity(entity(LINE)),
                reversed: Some(against),
            })
        );
        assert_eq!(
            axis.spacing,
            Spacing::Pitch {
                count: Some(Dimension::Literal(3)),
                pitch: Some(Dimension::Parameter(mint("inventor:test:parameter#40"))),
            }
        );
        assert_eq!(outcome.unresolved, [0, 0]);
        assert_eq!(outcome.native_losses, 0);
    }
}

fn edit_point(inventory: &mut SketchInventory, index: u32, edit: impl Fn([f64; 2]) -> [f64; 2]) {
    inventory
        .entities
        .iter_mut()
        .find(|entity| entity.identity.record_ordinal == index - 1)
        .expect("point")
        .edit(|record| {
            let PmDcSketchEntityKind::Point { position, .. } = &mut record.kind else {
                panic!("point record");
            };
            *position = edit(position.map(FiniteReal::get)).map(real);
        });
}

#[test]
fn a_pattern_whose_copy_is_not_at_its_multiple_of_the_spacing_stays_native() {
    for center in [MEMBERS[1][0], MEMBERS[2][0]] {
        let mut inventory = pattern_inventory(&Stored::default());
        edit_point(&mut inventory, center, |[u, v]| [u + 1e-4, v]);
        assert_native(&inventory, Some(5.0));
    }
    let reversed = pattern_inventory(&Stored {
        senses: [-1, 1],
        state: [0, 0, 0, 0, 1, 0],
        ..Stored::default()
    });
    assert_native(&reversed, Some(5.0));
}

#[test]
fn a_pattern_needs_a_spacing_parameter_with_the_stored_value() {
    let inventory = pattern_inventory(&Stored::default());
    assert_native(&inventory, None);
    assert_native(&inventory, Some(5.001));
    let spaced = pattern_inventory(&Stored {
        spacing_cm: 0.6,
        ..Stored::default()
    });
    assert_native(&spaced, Some(5.0));
    assert_native(&spaced, Some(6.0));
}

#[test]
fn a_pattern_needs_one_relation_for_each_copy_and_no_other() {
    let mut missing = pattern_inventory(&Stored::default());
    missing.constraints.pop();
    let mut sketch = PmDcSketchPayload::clone(&missing.sketches[0]);
    let (marker, metadata, mut references) = sketch.entities.into_parts();
    references.pop();
    sketch.entities = PmDcReferenceList::new(marker, metadata, references).expect("member list");
    missing.sketches[0] = located(sketch, SKETCH_TYPE, 2);
    assert_native(&missing, Some(5.0));

    let mut other_control = pattern_inventory(&Stored::default());
    let last = other_control.constraints.len() - 1;
    other_control.constraints[last] = relation(21, MEMBERS[2][1], MEMBERS[1][1], 2);
    assert_native(&other_control, Some(5.0));

    let mut from_the_seed = pattern_inventory(&Stored::default());
    from_the_seed.constraints[last] = relation(21, MEMBERS[2][1], MEMBERS[0][1], 1);
    assert_native(&from_the_seed, Some(5.0));

    let mut unlisted = Stored::default();
    unlisted.members.pop();
    assert_native(&pattern_inventory(&unlisted), Some(5.0));
}

#[test]
fn a_pattern_record_with_an_unread_control_value_is_not_read() {
    assert!(read(&Stored::default()).is_ok());
    let unread = [
        Stored {
            second_line: 9,
            ..Stored::default()
        },
        Stored {
            senses: [1, -1],
            ..Stored::default()
        },
        Stored {
            senses: [-1, 1],
            ..Stored::default()
        },
        Stored {
            state: [0, 0, 0, 0, 1, 0],
            ..Stored::default()
        },
        Stored {
            list: vec![5],
            ..Stored::default()
        },
        Stored {
            control: 2,
            ..Stored::default()
        },
    ];
    for stored in unread {
        assert!(matches!(read(&stored), Err(CodecError::NotImplemented(_))));
    }
    let mut trailing = pattern_bytes(&Stored::default());
    trailing.push(0);
    assert!(matches!(
        parse(&trailing, |_, source| parse_pattern(source, 22)),
        Err(CodecError::Malformed(_))
    ));
}
