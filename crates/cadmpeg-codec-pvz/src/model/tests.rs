// SPDX-License-Identifier: Apache-2.0

use std::rc::Rc;
use std::time::{Duration, Instant};

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{definitions, display_geometry, occurrences, placement, BasisDefect, Placed};
use crate::loss::PvzLossCode;
use crate::ol::{MemberGeometry, Mesh};
use crate::pvs::{ChildOccurrence, Definition, DefinitionRole, Placement, Property, Structure};

fn definition(name: &str, children: &[usize]) -> Definition {
    Definition {
        name: name.into(),
        role: DefinitionRole::Component,
        geometry: None,
        occurrences: children
            .iter()
            .map(|&definition| ChildOccurrence {
                definition,
                placement: Placement::default(),
                feature_id: "".into(),
            })
            .collect(),
        properties: Vec::new(),
    }
}

fn structure(definitions: Vec<Definition>) -> Structure {
    Structure {
        definitions,
        ..Structure::default()
    }
}

const LIMIT: usize = 8;

fn expand_within(structure: &Structure, max_occurrences: usize) -> (CadIr, Vec<LossNote>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    definitions(&ctx, structure, &mut ir).unwrap();
    occurrences(&ctx, structure, max_occurrences, &mut ir, &mut losses).unwrap();
    (ir, losses)
}

fn codes(losses: &[LossNote]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    losses.iter().map(|loss| loss.code.clone()).collect()
}

fn expand(structure: &Structure) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (ir, losses) = expand_within(structure, usize::MAX);
    (ir, codes(&losses))
}

#[test]
fn a_rounded_unit_basis_gives_the_nearest_rigid_transform() {
    let turn = [0.6, 0.8, 0.0, -0.8, 0.6, 0.0, 0.0, 0.0, 1.000_000_1];
    let Placed::Similarity(rigid, scale) = placement(&Placement {
        translation: None,
        basis: Some(turn),
    }) else {
        panic!("a rounded rotation");
    };
    let exact = Transform::affine([
        [0.6, -0.8, 0.0, 0.0],
        [0.8, 0.6, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    assert!(rigid.agrees_with(exact, 0.0, 1.0e-9));
    assert_eq!(scale.get(), 1.0);
}

#[test]
fn mirrored_skewed_or_unequal_bases_stay_affine() {
    for basis in [
        [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 0.5, 1.0, 0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0],
        [0.0; 9],
    ] {
        let placed = placement(&Placement {
            translation: None,
            basis: Some(basis),
        });
        assert!(matches!(placed, Placed::Affine(..)), "{basis:?}");
    }
    assert!(matches!(
        placement(&Placement {
            translation: Some([f64::NAN, 0.0, 0.0]),
            basis: None,
        }),
        Placed::Invalid
    ));
}

#[test]
fn each_defect_of_a_basis_is_named() {
    use BasisDefect::{Flat, Mirrored, OutOfRange, Skewed, Unequal};
    let half_max = f64::MAX / 2.0;
    let cases: [([f64; 9], &[BasisDefect]); 7] = [
        ([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], &[Mirrored]),
        ([1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0], &[Unequal]),
        // Unit axes, of which two meet at 60 degrees.
        (
            [1.0, 0.0, 0.0, 0.5, 0.75_f64.sqrt(), 0.0, 0.0, 0.0, 1.0],
            &[Skewed],
        ),
        (
            [-1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0],
            &[Mirrored, Unequal],
        ),
        (
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            &[Unequal, Flat],
        ),
        ([0.0; 9], &[Flat]),
        // The common axis length exceeds the finite range.
        (
            [
                f64::MAX,
                f64::MAX,
                half_max,
                -half_max,
                f64::MAX,
                -f64::MAX,
                -f64::MAX,
                half_max,
                f64::MAX,
            ],
            &[OutOfRange],
        ),
    ];
    for (basis, expected) in cases {
        let Placed::Affine(transform, defects) = placement(&Placement {
            translation: None,
            basis: Some(basis),
        }) else {
            panic!("affine placement: {basis:?}");
        };
        assert_eq!(defects, expected, "{basis:?}");
        let rows = transform.affine_rows();
        assert_eq!([rows[0][0], rows[1][0], rows[2][0]], basis[..3]);
        assert_eq!([rows[0][1], rows[1][1], rows[2][1]], basis[3..6]);
        assert_eq!([rows[0][2], rows[1][2], rows[2][2]], basis[6..]);
    }
}

#[test]
fn a_general_affine_placement_is_named_with_the_error_of_a_plain_target() {
    let place = |basis: [f64; 9]| ChildOccurrence {
        definition: 1,
        placement: Placement {
            translation: None,
            basis: Some(basis),
        },
        feature_id: "".into(),
    };
    let mut root = definition("ROOT", &[]);
    root.occurrences = vec![
        place([0.0, 2.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 2.0]),
        place([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        place([1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0]),
    ];
    let (ir, losses) = expand_within(&structure(vec![root, definition("LEAF", &[])]), usize::MAX);
    assert_eq!(ir.model.occurrences.len(), 3);
    let [note] = losses.as_slice() else {
        panic!("one note: {losses:?}");
    };
    assert_eq!(
        note.code,
        PvzLossCode::StructurePlacementNotSimilarity.kind()
    );
    assert_eq!(note.count, Some(2));
}

#[test]
fn a_shared_definition_lists_its_occurrences_once() {
    let (ir, losses) = expand(&structure(vec![
        definition("TOP", &[1, 1, 2]),
        definition("SUB", &[2]),
        definition("LEAF", &[]),
    ]));
    let owned: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| {
            (
                definition.id.to_string(),
                definition.is_root(),
                definition
                    .occurrences
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let id = |index: usize| format!("pvz:model:occurrence#{index}");
    let definition = |index: usize| format!("pvz:model:definition#{index}");
    assert_eq!(
        owned,
        [
            (definition(0), true, vec![id(0), id(2), id(3)]),
            (definition(1), false, vec![id(1)]),
            (definition(2), false, vec![]),
        ]
    );
    assert_eq!(ir.model.occurrences.len(), 4);
    assert!(losses.is_empty());
    let mut ir = ir;
    ir.finalize();
    let report = cadmpeg_ir::validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn cycles_and_extra_roots_are_reported() {
    let (ir, losses) = expand(&structure(vec![
        definition("A", &[1]),
        definition("B", &[2]),
        definition("C", &[1]),
        definition("D", &[]),
    ]));
    assert_eq!(ir.model.occurrences.len(), 4);
    assert_eq!(
        losses,
        [
            PvzLossCode::StructureRootAmbiguous.kind(),
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
        ]
    );
}

#[test]
fn a_cycle_beside_a_root_is_reported() {
    let (ir, losses) = expand(&structure(vec![
        definition("ROOT", &[]),
        definition("A", &[2]),
        definition("B", &[1, 3]),
        definition("LEAF", &[]),
    ]));
    assert!(ir.model.occurrences.is_empty());
    assert_eq!(
        losses,
        vec![cadmpeg_ir::unknown::part::record_unreadable_kind(); 3]
    );
}

#[test]
fn definitions_that_all_place_each_other_are_reported() {
    let (ir, losses) = expand(&structure(vec![
        definition("A", &[1]),
        definition("B", &[0]),
    ]));
    assert!(ir.model.occurrences.is_empty());
    assert_eq!(losses, [PvzLossCode::StructureRootAmbiguous.kind()]);
}

fn repeated(name: &str, child: usize, count: usize) -> Definition {
    let mut definition = definition(name, &[]);
    definition.occurrences = vec![
        ChildOccurrence {
            definition: child,
            placement: Placement::default(),
            feature_id: "".into(),
        };
        count
    ];
    definition
}

#[test]
fn exponential_instancing_stops_at_the_occurrence_limit() {
    let (ir, losses) = expand_within(
        &structure(vec![
            repeated("A", 1, LIMIT),
            repeated("B", 2, LIMIT),
            definition("C", &[]),
        ]),
        LIMIT,
    );
    assert_eq!(ir.model.occurrences.len(), LIMIT);
    assert_eq!(
        codes(&losses),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );
    assert_given_up(&losses[0], LIMIT, LIMIT + 1..2 * LIMIT);
}

fn occurrence_ids(indices: impl IntoIterator<Item = usize>) -> Vec<String> {
    let mut ids = indices
        .into_iter()
        .map(|index| crate::ids::occurrence(index).to_string())
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

fn assert_given_up(loss: &LossNote, head: usize, dropped: std::ops::Range<usize>) {
    assert_eq!(
        loss.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(
        loss.message.starts_with(&format!(
            "record {} given up: ",
            crate::ids::occurrence(head)
        )),
        "{}",
        loss.message
    );
    let listed = loss
        .message
        .split_once("; dropped=[")
        .and_then(|(_, tail)| tail.split_once(']'))
        .map(|(list, _)| list.split(", ").map(str::to_owned).collect::<Vec<_>>())
        .unwrap_or_default();
    assert_eq!(listed, occurrence_ids(dropped));
}

#[test]
fn a_cycle_closing_child_at_the_limit_is_not_the_stopped_occurrence() {
    let (ir, losses) = expand_within(
        &structure(vec![
            definition("ROOT", &[1, 2]),
            definition("LOOP", &[1, 2]),
            definition("LEAF", &[]),
        ]),
        1,
    );
    assert_eq!(ir.model.occurrences.len(), 1);
    assert_eq!(
        codes(&losses),
        [
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
        ]
    );
    assert!(
        losses[0]
            .message
            .starts_with("record pvz:model:child-occurrence#1-0 given up: "),
        "{}",
        losses[0].message
    );
    assert_given_up(&losses[1], 1, 2..3);
}

/// Each definition's children are walked once (§8.1), so the walk is linear
/// in the stored children, and cycle-closing children are counted and left
/// out without cutting off the other children.
#[test]
fn cycle_closing_children_are_left_out_without_truncating_the_rest() {
    let (ir, losses) = expand_within(
        &structure(vec![
            repeated("ROOT", 1, LIMIT / 2),
            repeated("LOOP", 1, LIMIT),
        ]),
        LIMIT,
    );
    assert_eq!(ir.model.occurrences.len(), LIMIT / 2);
    assert_eq!(
        codes(&losses),
        vec![cadmpeg_ir::unknown::part::record_unreadable_kind(); LIMIT]
    );
    assert!(losses
        .iter()
        .all(|loss| loss.message.contains("closes a definition cycle")));
}

const EXPANSION_DEADLINE: Duration = Duration::from_secs(20);
const MANY_ROOTS: usize = 100_001;

#[test]
fn roots_count_toward_the_occurrence_limit() {
    let started = Instant::now();
    let roots: Vec<_> = (0..MANY_ROOTS).map(|_| definition("ROOT", &[])).collect();
    let (ir, losses) = expand_within(&structure(roots), LIMIT);
    assert!(started.elapsed() < EXPANSION_DEADLINE);
    assert_eq!(ir.model.occurrences.len(), LIMIT);
    assert_eq!(
        codes(&losses),
        [
            PvzLossCode::StructureRootAmbiguous.kind(),
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
        ]
    );
    assert_given_up(&losses[1], LIMIT, LIMIT + 1..MANY_ROOTS);
}

#[test]
fn the_document_root_over_several_leaf_tops_is_charged_once() {
    let tops = structure(vec![definition("A", &[]), definition("B", &[])]);
    let expand_within = |max_entities| {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("empty root fits the service input limit");
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        definitions(&ctx, &tops, &mut ir)?;
        occurrences(&ctx, &tops, LIMIT, &mut ir, &mut losses)?;
        Ok::<_, CodecError>(ir)
    };
    let error = expand_within(4).expect_err("five entities exceed four");
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::Entities
            && limit.operation == "pvz_document"));
    let ir = expand_within(5).expect("five entities fit five");
    assert_eq!(ir.entity_count(), 5);
    let roots: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .map(|definition| definition.id.to_string())
        .collect();
    assert_eq!(roots, ["pvz:model:document#0"]);
}

fn retained_refusal(result: &Result<(), CodecError>) -> bool {
    matches!(
        result,
        Err(CodecError::ResourceLimit(limit)) if limit.dimension == ResourceDimension::RetainedBytes
    )
}

#[test]
fn a_shared_name_is_charged_each_time_it_enters_the_model() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let length = usize::try_from(ctx.retained_bytes_available() / 2 + 1).unwrap();
    let name: Rc<str> = "N".repeat(length).into();
    let shared: Vec<_> = (0..2)
        .map(|_| Definition {
            name: Rc::clone(&name),
            ..definition("", &[])
        })
        .collect();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    assert!(retained_refusal(&definitions(
        &ctx,
        &structure(shared),
        &mut ir
    )));

    let mut root = repeated("ROOT", 1, 2);
    for child in &mut root.occurrences {
        child.feature_id = Rc::clone(&name);
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = CadIr::empty();
    assert!(retained_refusal(&occurrences(
        &ctx,
        &structure(vec![root, definition("LEAF", &[])]),
        LIMIT,
        &mut ir,
        &mut losses
    )));
}

#[test]
fn every_property_but_the_title_is_an_attribute_keyed_by_stream() {
    let mut root = definition("TOP", &[]);
    for (stream, name, value) in [
        ("", "Title", "Bracket"),
        ("", "PART_NUMBER", "TOP-001"),
        ("sbom", "PART_NUMBER", "X"),
        ("", "PART_NUMBER", "again"),
        ("", "PART_NUMBER", "TOP-001"),
        ("", "Title", "Bracket"),
        ("", "Title", "Plate"),
        ("sbom", "Title", "Row"),
        ("", " ", "blank"),
    ] {
        root.properties.push(Property {
            stream: stream.into(),
            name: name.into(),
            value: value.into(),
        });
    }
    let (ir, losses) = expand(&structure(vec![root]));
    let definition = &ir.model.product_definitions[0];
    assert_eq!(definition.source_name.as_deref(), Some("TOP"));
    assert_eq!(definition.title.as_deref(), Some("Bracket"));
    assert!(definition.bom_properties.is_empty());
    let target = AttributeTarget::ProductDefinition(definition.id.clone());
    let attributes: Vec<_> = ir
        .model
        .attributes
        .iter()
        .filter(|attribute| attribute.target.entity == target)
        .map(|attribute| (attribute.name.as_str(), attribute.values.as_slice()))
        .collect();
    let text = |value: &str| [Some(AttributeValue::String(value.to_owned()))];
    assert_eq!(
        attributes,
        [
            ("PART_NUMBER", text("TOP-001").as_slice()),
            ("sbom/PART_NUMBER", text("X").as_slice()),
            ("PART_NUMBER", text("again").as_slice()),
            ("Title", text("Plate").as_slice()),
            ("sbom/Title", text("Row").as_slice()),
            (" ", text("blank").as_slice()),
        ]
    );
    assert!(losses.is_empty());
}

#[test]
fn a_mesh_with_a_non_finite_vertex_is_rejected() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let geometry = MemberGeometry {
        appearances: crate::ol::AppearanceTable::default(),
        meshes: vec![
            Mesh {
                positions: vec![[0.0, 0.0, 0.0], [0.001, 0.0, 0.0], [0.0, 0.001, 0.0]],
                triangles: vec![[0, 1, 2]],
                patches: vec![(0, vec![0])],
                ..Mesh::default()
            },
            Mesh {
                positions: vec![[f32::NAN, 0.0, 0.0]],
                triangles: vec![[0, 0, 0]],
                ..Mesh::default()
            },
            Mesh {
                positions: vec![[0.0, 0.0, 0.0]],
                ..Mesh::default()
            },
        ],
        has_exact: false,
        residue: crate::ol::MemberResidue::default(),
        given_up: Vec::new(),
    };
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let part: cadmpeg_ir::ids::ProductDefinitionId =
        "pvz:model:product-definition#part".try_into().unwrap();
    display_geometry(
        &ctx,
        "part.ol",
        &geometry,
        None,
        Some(part.clone()),
        &mut ir,
        &mut losses,
    )
    .unwrap();
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.model.tessellations.len(), 1);
    let mesh = &ir.model.tessellations[0];
    assert_eq!(mesh.of, cadmpeg_ir::tessellation::Meshed::definition(part));
    assert_eq!(
        mesh.vertices()[1].get(),
        cadmpeg_ir::math::Point3::new(f64::from(0.001_f32) * 1000.0, 0.0, 0.0)
    );
    assert_eq!(
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
        [
            PvzLossCode::TessellationRecordsUndecoded.kind(),
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
        ]
    );

    let empty = MemberGeometry {
        meshes: Vec::new(),
        ..geometry
    };
    let meshes = ir.model.tessellations.len();
    display_geometry(&ctx, "e.ol", &empty, None, None, &mut ir, &mut Vec::new()).unwrap();
    assert_eq!(ir.model.tessellations.len(), meshes);
}

#[test]
fn placement_defects_and_deep_chains_are_reported() {
    let mirrored = ChildOccurrence {
        definition: 1,
        placement: Placement {
            translation: None,
            basis: Some([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        },
        feature_id: "".into(),
    };
    let unbounded = ChildOccurrence {
        definition: 1,
        placement: Placement {
            translation: Some([f64::INFINITY, 0.0, 0.0]),
            basis: None,
        },
        feature_id: "".into(),
    };
    let mut root = definition("ROOT", &[]);
    root.occurrences = vec![mirrored, unbounded];
    let (ir, losses) = expand(&structure(vec![root, definition("LEAF", &[])]));
    // §8.1: the root definition owns its two children; it has no occurrence.
    assert_eq!(ir.model.occurrences.len(), 2);
    assert_eq!(ir.model.occurrences[1].transform, None);
    assert_eq!(
        losses,
        [
            PvzLossCode::StructurePlacementNotSimilarity.kind(),
            PvzLossCode::StructurePlacementInvalid.kind(),
        ]
    );

    let depth = usize::try_from(
        cadmpeg_core::decode::test_support::service_decode_context()
            .policy()
            .limits
            .max_recursion_depth,
    )
    .unwrap();
    let chain: Vec<_> = (0..depth + 2)
        .map(|index| {
            let children = if index + 1 < depth + 2 {
                vec![index + 1]
            } else {
                Vec::new()
            };
            definition("LINK", &children)
        })
        .collect();
    let (ir, losses) = expand(&structure(chain));
    // Each definition above the depth limit places the next; the root
    // definition, at the top, is placed by no occurrence (§8.1).
    assert_eq!(ir.model.occurrences.len(), depth - 1);
    // The definition at the limit and the one below it each lose their child.
    assert_eq!(
        losses,
        vec![cadmpeg_ir::unknown::part::record_undecoded_kind(); 2]
    );
}

#[test]
fn occurrences_that_no_root_leads_to_are_given_up() {
    // A and B place each other, and B places the leaf C.
    let cycle = |first: usize| {
        [
            definition("A", &[first + 1]),
            definition("B", &[first, first + 2]),
            definition("C", &[]),
        ]
    };
    let mut beside_a_root = vec![definition("ROOT", &[1]), definition("LEAF", &[])];
    beside_a_root.extend(cycle(2));
    for (definitions, first, placed) in [(cycle(0).to_vec(), 0, 0), (beside_a_root, 2, 1)] {
        let count = definitions.len();
        let (ir, mut losses) = expand_within(&structure(definitions), usize::MAX);
        assert_eq!(ir.model.product_definitions.len(), count);
        assert_eq!(ir.model.occurrences.len(), placed);
        losses.retain(|loss| loss.code != PvzLossCode::StructureRootAmbiguous.kind());
        assert_eq!(
            codes(&losses),
            vec![cadmpeg_ir::unknown::part::record_unreadable_kind(); 3]
        );
        let expected: Vec<_> = [(first, 0), (first + 1, 0), (first + 1, 1)]
            .into_iter()
            .map(|(definition, occurrence)| {
                super::child_occurrence(definition, occurrence).to_string()
            })
            .collect();
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.entity.clone().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn an_appearance_colour_outside_the_unit_range_is_rejected() {
    let (ir, losses) = display_appearances(&[(
        "hot",
        [
            2.0, 0.0, 0.0, 0.8, 0.0, 0.0, 0.5, 0.5, 0.5, 32.0, 0.0, 0.0, 0.0, 1.0,
        ],
    )]);
    assert!(ir.model.appearances[0].base_color.is_none());
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        codes(&losses),
        [PvzLossCode::AttributeAppearanceColorRejected.kind()]
    );
}

#[test]
fn a_value_out_of_range_costs_no_other_value_and_no_other_appearance() {
    let good = [
        0.25, 0.5, 0.75, 0.8, 0.0, 0.0, 0.5, 0.5, 0.5, 32.0, 0.0, 0.0, 0.0, 0.5,
    ];
    let (mut hot, mut dense, mut broken) = (good, good, good);
    hot[0] = 1.5;
    dense[13] = 1.5;
    broken[9] = f32::NAN;
    let (ir, losses) = display_appearances(&[
        ("hot", hot),
        ("dense", dense),
        ("broken", broken),
        ("good", good),
    ]);
    let appearance = |name: &str| {
        ir.model
            .appearances
            .iter()
            .find(|appearance| appearance.name.as_deref() == Some(name))
            .unwrap()
    };
    let rgba = |name: &str| {
        appearance(name)
            .base_color
            .map(|color| [color.r(), color.g(), color.b(), color.a()])
    };
    let property = |name: &str, key: &str| {
        appearance(name)
            .properties
            .iter()
            .find(|(stored, _)| stored.as_str() == key)
            .map(|(_, value)| value.get())
    };
    assert_eq!(rgba("good"), Some([0.25, 0.5, 0.75, 0.5]));
    assert_eq!(rgba("broken"), Some([0.25, 0.5, 0.75, 0.5]));
    assert_eq!(rgba("dense"), Some([0.25, 0.5, 0.75, 1.0]));
    assert_eq!(rgba("hot"), None);
    // A finite value outside its range stays a stored property.
    assert_eq!(property("hot", "base.r"), Some(1.5));
    assert_eq!(property("dense", "opacity"), Some(1.5));
    assert_eq!(property("broken", "shininess"), None);
    assert_eq!(property("broken", "specular.g"), Some(0.5));
    let [note] = losses.as_slice() else {
        panic!("one note: {losses:?}");
    };
    assert_eq!(
        note.code,
        PvzLossCode::AttributeAppearanceColorRejected.kind()
    );
    assert_eq!(note.count, Some(3));
}

/// Displays a member that defines `appearances` in order and holds one
/// triangle in each of them.
fn display_appearances(appearances: &[(&str, [f32; 14])]) -> (CadIr, Vec<LossNote>) {
    use crate::layout::token::{STREAM_ATTRIBUTES, STREAM_SURFACE_TESSELLATION};
    use crate::test_support::ol::{
        appearance_reference, appearance_values, member, patch_header, primitive, stream_index,
        vertex_block,
    };
    let mut attributes = stream_index(STREAM_ATTRIBUTES);
    let mut surface = stream_index(STREAM_SURFACE_TESSELLATION);
    for (index, (name, values)) in (0_u32..).zip(appearances) {
        attributes.extend(appearance_values(*values));
        attributes.extend(appearance_reference(name, index + 1));
        surface.extend(patch_header(index, index));
        surface.extend(vertex_block(
            &[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            None,
        ));
        surface.extend(primitive(0x1b, &[0, 1, 2]));
    }
    let bytes = member(
        "DIV-OL09BL",
        false,
        &[
            (STREAM_ATTRIBUTES, attributes),
            (STREAM_SURFACE_TESSELLATION, surface),
        ],
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let geometry = crate::ol::decode(
        &ctx,
        "hot.ol",
        cadmpeg_core::decode::View::over_retained(&bytes),
    )
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    display_geometry(&ctx, "hot.ol", &geometry, None, None, &mut ir, &mut losses).unwrap();
    (ir, losses)
}
