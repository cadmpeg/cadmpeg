// SPDX-License-Identifier: Apache-2.0
//! Rows in the instance space of an occurrence, with expectations from the
//! stated placements: a body is placed by its own transform first, then by
//! the occurrence chain from the root.

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::reason::{Category, UnavailableReason};
use crate::report::{MeasureReport, RowPlacement};
use crate::select::Selection;
use crate::session::MeasureError;
use crate::test_support::builders::{assert_measured, cuboid, try_measure, TEST_ABSOLUTE_FLOOR};
use crate::value::Quantity;

fn occurrence_id(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("identity")
}

fn definition_id() -> ProductDefinitionId {
    ProductDefinitionId::mint("test:model:product-definition#block").expect("identity")
}

fn assembly_id() -> ProductDefinitionId {
    ProductDefinitionId::mint("test:model:product-definition#assembly").expect("identity")
}

fn root_id() -> ProductDefinitionId {
    ProductDefinitionId::mint("test:model:product-definition#root").expect("identity")
}

fn definition(id: ProductDefinitionId, bodies: Vec<cadmpeg_ir::ids::BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(id, Storage::Embedded);
    definition.kind = Some(ProductDefinitionKind::Part);
    definition.bodies = bodies;
    definition
}

fn occurrence(key: &str, transform: [[f64; 4]; 3]) -> Occurrence {
    placing(definition_id(), key, transform)
}

fn placing(prototype: ProductDefinitionId, key: &str, transform: [[f64; 4]; 3]) -> Occurrence {
    Occurrence::new(
        occurrence_id(key),
        prototype,
        Some(Transform::affine(transform).expect("transform")),
    )
}

pub(super) fn place(ir: &mut CadIr, owner: &ProductDefinitionId, occurrence: Occurrence) {
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| &definition.id == owner)
        .expect("owner")
        .occurrences
        .push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
}

fn place_inner_externally(ir: &mut CadIr, document: ExternalDocument) {
    let external =
        ProductDefinitionId::mint("test:model:product-definition#external").expect("identity");
    ir.model.product_definitions.push(ProductDefinition::new(
        external.clone(),
        Storage::External(document),
    ));
    ir.model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == occurrence_id("inner"))
        .expect("inner")
        .prototype = external;
}

const MOVE_X: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 100.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

const TURN_AND_MOVE_Y: [[f64; 4]; 3] = [
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 1.0, 0.0, 50.0],
    [-1.0, 0.0, 0.0, 0.0],
];

fn placed_block() -> CadIr {
    let mut ir = cuboid([0.0; 3], [2.0, 3.0, 4.0]);
    ir.geometry.bodies[0].transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ]);
    ir.model.product_definitions.push(definition(
        definition_id(),
        vec![ir.geometry.bodies[0].id.clone()],
    ));
    ir.model
        .product_definitions
        .push(definition(assembly_id(), Vec::new()));
    ir.model.product_definitions.push(ProductDefinition::root(
        root_id(),
        ExternalDocument::default(),
    ));
    place(&mut ir, &root_id(), placing(assembly_id(), "top", MOVE_X));
    place(&mut ir, &root_id(), occurrence("single", MOVE_X));
    place(
        &mut ir,
        &assembly_id(),
        occurrence("inner", TURN_AND_MOVE_Y),
    );
    ir.finalize();
    ir
}

fn in_occurrence(ir: &CadIr, key: &str) -> MeasureReport {
    try_measure(
        ir,
        &Selection {
            occurrence: Some(occurrence_id(key)),
            ..Selection::default()
        },
    )
    .expect("measured")
}

fn assert_point(quantity: &Quantity<crate::value::Point>, expected: [f64; 3]) {
    let measured = quantity.measured().expect("a measured point");
    let point = measured.value().value.get();
    for (value, expected) in [point.x, point.y, point.z].into_iter().zip(expected) {
        assert!(
            (value - expected).abs()
                <= measured.numeric_error().get() + TEST_ABSOLUTE_FLOOR * 100.0,
            "{value} vs {expected}"
        );
    }
}

#[test]
fn rows_are_placed_by_the_body_transform_then_the_occurrence_chain() {
    let ir = placed_block();
    let model = try_measure(&ir, &Selection::default()).expect("measured");
    assert!(model.occurrence().is_none());
    let [body] = model.bodies().as_slice() else {
        panic!("one body row");
    };
    assert_eq!(*body.placement(), RowPlacement::Model {});
    assert_point(body.centroid().as_ref().expect("centroid"), [1.0, 1.5, 7.0]);

    for (key, prototype, centroid, low, high) in [
        (
            "single",
            definition_id(),
            [101.0, 1.5, 7.0],
            [100.0, 0.0, 5.0],
            [102.0, 3.0, 9.0],
        ),
        (
            "inner",
            definition_id(),
            [107.0, 51.5, -1.0],
            [105.0, 50.0, -2.0],
            [109.0, 53.0, 0.0],
        ),
        (
            "top",
            assembly_id(),
            [107.0, 51.5, -1.0],
            [105.0, 50.0, -2.0],
            [109.0, 53.0, 0.0],
        ),
    ] {
        let report = in_occurrence(&ir, key);
        let [body] = report.bodies().as_slice() else {
            panic!("one body row");
        };
        assert_eq!(
            *body.placement(),
            RowPlacement::Occurrence {
                occurrence: occurrence_id(key).as_str().to_owned()
            }
        );
        assert_measured(body.volume().as_ref().expect("volume"), 24.0, 24.0);
        assert_point(body.centroid().as_ref().expect("centroid"), centroid);
        let bbox = body.bbox().measured().expect("box").value();
        for (value, expected) in [
            bbox.min.get().x,
            bbox.min.get().y,
            bbox.min.get().z,
            bbox.max.get().x,
            bbox.max.get().y,
            bbox.max.get().z,
        ]
        .into_iter()
        .zip(low.into_iter().chain(high))
        {
            assert!(
                (value - expected).abs() <= TEST_ABSOLUTE_FLOOR * 100.0,
                "{key}"
            );
        }
        let block = report.occurrence().as_ref().expect("occurrence block");
        assert!(block.unavailable().is_none());
        assert_eq!(
            block.bodies(),
            &[ir.geometry.bodies[0].id.as_str().to_owned()]
        );
        assert_eq!(block.prototype().as_deref(), Some(prototype.as_str()));
    }
    let top = in_occurrence(&ir, "top");
    let [descendant] = top
        .occurrence()
        .as_ref()
        .expect("block")
        .descendants()
        .as_slice()
    else {
        panic!("one descendant");
    };
    assert_eq!(descendant.occurrence(), occurrence_id("inner").as_str());
    assert_eq!(descendant.parent(), occurrence_id("top").as_str());
    assert_eq!(
        descendant.bodies(),
        &[ir.geometry.bodies[0].id.as_str().to_owned()]
    );
    let expected = [
        [0.0, 0.0, 1.0, 100.0],
        [0.0, 1.0, 0.0, 50.0],
        [-1.0, 0.0, 0.0, 0.0],
    ];
    assert_eq!(descendant.transform(), &Some(expected));
    let report = in_occurrence(&ir, "inner");
    assert_eq!(
        report.occurrence().as_ref().expect("block").chain(),
        &[
            occurrence_id("top").as_str().to_owned(),
            occurrence_id("inner").as_str().to_owned()
        ]
    );
}

fn assert_no_rows(report: &MeasureReport, reason: UnavailableReason, entity: &str) {
    assert!(report.bodies().is_empty());
    assert!(report.faces().is_empty());
    let block = report.occurrence().as_ref().expect("occurrence block");
    assert!(block.transform().is_none());
    let unavailable = block.unavailable().as_ref().expect("unavailable space");
    assert_eq!(unavailable.reason(), reason);
    assert_eq!(unavailable.entity(), Some(entity));
    let document = report.document();
    let reasons = [
        document
            .area()
            .as_ref()
            .and_then(Quantity::unavailable)
            .map(crate::value::Unavailable::reason),
        document
            .bbox()
            .as_ref()
            .and_then(Quantity::unavailable)
            .map(crate::value::Unavailable::reason),
        document
            .closed_volume()
            .as_ref()
            .and_then(Quantity::unavailable)
            .map(crate::value::Unavailable::reason),
    ];
    assert_eq!(reasons, [Some(reason); 3]);
    let counted: usize = document
        .unavailable()
        .get(&unavailable.category())
        .and_then(|codes| codes.get(reason.code()))
        .copied()
        .unwrap_or_default();
    assert_eq!(counted, 1);
}

#[test]
fn a_scaled_occurrence_in_the_chain_gives_no_rows() {
    let mut ir = placed_block();
    let top = ir
        .model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == occurrence_id("top"))
        .expect("top");
    top.transform = Transform::affine([
        [2.0, 0.0, 0.0, 100.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let report = in_occurrence(&ir, "inner");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementOccurrenceScale,
        occurrence_id("top").as_str(),
    );
    let category = report
        .occurrence()
        .as_ref()
        .and_then(|block| block.unavailable().as_ref())
        .map(crate::value::Unavailable::category);
    assert_eq!(category, Some(Category::Placement));
}

#[test]
fn an_external_prototype_gives_no_rows() {
    let mut ir = placed_block();
    place_inner_externally(&mut ir, ExternalDocument::path("block.ipt"));
    let report = in_occurrence(&ir, "inner");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementPrototypeUnresolved,
        occurrence_id("inner").as_str(),
    );
}

#[test]
fn an_external_prototype_in_the_subtree_gives_no_rows() {
    let mut ir = placed_block();
    place_inner_externally(&mut ir, ExternalDocument::default());
    let report = in_occurrence(&ir, "top");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementPrototypeUnresolved,
        occurrence_id("inner").as_str(),
    );
}

#[test]
fn a_body_placed_twice_in_the_subtree_gives_no_rows() {
    let mut ir = placed_block();
    place(&mut ir, &assembly_id(), occurrence("twin", MOVE_X));
    ir.finalize();
    let report = in_occurrence(&ir, "top");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementOccurrenceBodyRepeated,
        ir.geometry.bodies[0].id.as_str(),
    );
}

#[test]
fn a_subtree_of_doubled_definitions_stops_at_the_limit() {
    let mut ir = placed_block();
    let step = |level: usize| {
        ProductDefinitionId::mint(format!("test:model:product-definition#step{level}"))
            .expect("identity")
    };
    for level in 0..=40 {
        ir.model
            .product_definitions
            .push(definition(step(level), Vec::new()));
    }
    for level in 0..40 {
        for side in ["left", "right"] {
            place(
                &mut ir,
                &step(level),
                placing(step(level + 1), &format!("{side}{level}"), MOVE_X),
            );
        }
    }
    place(&mut ir, &assembly_id(), placing(step(0), "ladder", MOVE_X));
    ir.finalize();
    let space = crate::occurrence::space(&ir, &[], &occurrence_id("ladder")).expect("occurrence");
    let unavailable = space.unavailable().expect("too many paths");
    assert_eq!(
        unavailable.reason(),
        UnavailableReason::EvaluationWorkExhausted
    );
    assert!(space.report.descendants.is_empty());
}

#[test]
fn an_occurrence_with_no_body_in_its_subtree_gives_no_rows() {
    let mut ir = placed_block();
    let hollow =
        ProductDefinitionId::mint("test:model:product-definition#hollow").expect("identity");
    ir.model
        .product_definitions
        .push(definition(hollow.clone(), Vec::new()));
    place(&mut ir, &root_id(), placing(hollow, "empty", MOVE_X));
    ir.finalize();
    let report = in_occurrence(&ir, "empty");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementOccurrenceEmpty,
        occurrence_id("empty").as_str(),
    );
    let category = report
        .occurrence()
        .as_ref()
        .and_then(|block| block.unavailable().as_ref())
        .map(crate::value::Unavailable::category);
    assert_eq!(category, Some(Category::Undefined));
}

#[test]
fn a_chain_whose_owner_is_not_placed_gives_no_rows() {
    let mut ir = placed_block();
    ir.model
        .occurrences
        .retain(|occurrence| occurrence.id != occurrence_id("top"));
    for definition in &mut ir.model.product_definitions {
        definition
            .occurrences
            .retain(|occurrence| occurrence != &occurrence_id("top"));
    }
    let report = in_occurrence(&ir, "inner");
    assert_no_rows(
        &report,
        UnavailableReason::PlacementOccurrenceChainBroken,
        occurrence_id("inner").as_str(),
    );
}

#[test]
fn selectors_outside_the_prototype_and_unknown_occurrences_are_refused() {
    let mut ir = cuboid([10.0; 3], [11.0; 3]);
    let other_body = ir.geometry.bodies[0].id.clone();
    let block = placed_block();
    let unknown = try_measure(
        &block,
        &Selection {
            occurrence: Some(occurrence_id("missing")),
            ..Selection::default()
        },
    );
    assert!(matches!(
        unknown,
        Err(MeasureError::UnknownEntity {
            arena: "model.occurrences",
            ..
        })
    ));
    ir.model.product_definitions = block.model.product_definitions.clone();
    ir.model.occurrences = block.model.occurrences.clone();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == definition_id())
        .expect("block")
        .bodies =
        vec![cadmpeg_ir::ids::BodyId::mint("test:model:body#elsewhere").expect("identity")];
    let outside = try_measure(
        &ir,
        &Selection {
            bodies: vec![other_body],
            occurrence: Some(occurrence_id("top")),
            ..Selection::default()
        },
    );
    assert!(matches!(
        outside,
        Err(MeasureError::OutsideOccurrence { .. })
    ));
}

/// An override of `top` that places `inner` by (0, 0, 10) in place of its
/// own transform (§8.1): `top ∘ override ∘ body` moves the centroid
/// (1, 1.5, 7) to (101, 1.5, 17), in the space of `inner` and in the subtree
/// of `top` alike.
#[test]
fn an_override_of_the_top_level_occurrence_places_its_nested_instance() {
    let mut ir = placed_block();
    let moved = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 10.0],
    ])
    .expect("transform");
    ir.model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == occurrence_id("top"))
        .expect("top")
        .overrides
        .push(cadmpeg_ir::design::nested_override::NestedOverride {
            transform: Some(moved),
            ..cadmpeg_ir::design::nested_override::NestedOverride::new(path_of(&["inner"]))
        });
    for key in ["inner", "top"] {
        let report = in_occurrence(&ir, key);
        let [body] = report.bodies().as_slice() else {
            panic!("one body row");
        };
        assert_point(
            body.centroid().as_ref().expect("centroid"),
            [101.0, 1.5, 17.0],
        );
    }
}

fn path_of(keys: &[&str]) -> cadmpeg_ir::design::selection::OccurrencePath {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep::new(StepRef::Occurrence(occurrence_id(key))))
            .collect(),
    )
}

#[test]
fn an_override_of_an_occurrence_below_the_top_places_its_nested_instance() {
    let mut ir = placed_block();
    let outer_id = ProductDefinitionId::mint("test:model:product-definition#outer").expect("id");
    let lifted = |x, z| {
        Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, z]])
            .expect("transform")
    };
    let mut middle = definition(outer_id.clone(), Vec::new());
    middle.occurrences = vec![occurrence_id("top")];
    let model = &mut ir.model;
    model
        .occurrences
        .retain(|occurrence| occurrence.id != occurrence_id("single"));
    let root = model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == root_id())
        .expect("root");
    root.occurrences = vec![occurrence_id("outer")];
    model.product_definitions.push(middle);
    ir.model.occurrences.push(Occurrence::new(
        occurrence_id("outer"),
        outer_id,
        Some(lifted(1000.0, 0.0)),
    ));
    ir.model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == occurrence_id("top"))
        .expect("top")
        .overrides
        .push(cadmpeg_ir::design::nested_override::NestedOverride {
            transform: Some(lifted(0.0, 10.0)),
            ..cadmpeg_ir::design::nested_override::NestedOverride::new(path_of(&["inner"]))
        });
    ir.finalize();
    let instances = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .expect("the instances are measured");
    for report in [in_occurrence(&ir, "inner"), instances] {
        let [body] = report.bodies().as_slice() else {
            panic!("one body row");
        };
        assert_point(
            body.centroid().as_ref().expect("centroid"),
            [1101.0, 1.5, 17.0],
        );
    }
}

#[test]
fn an_instance_shows_the_bodies_that_a_definition_above_lists_for_it() {
    let mut ir = placed_block();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == root_id())
        .expect("root")
        .instance_bodies
        .push(cadmpeg_ir::products::InstanceBodies::new(path_of(&[
            "top", "inner",
        ])));
    for key in ["inner", "top"] {
        assert_no_rows(
            &in_occurrence(&ir, key),
            UnavailableReason::PlacementOccurrenceEmpty,
            occurrence_id(key).as_str(),
        );
    }
}

fn assembly_placed_twice() -> CadIr {
    let mut ir = placed_block();
    place(
        &mut ir,
        &root_id(),
        placing(
            assembly_id(),
            "again",
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        ),
    );
    ir.finalize();
    ir
}

fn in_occurrence_through(ir: &CadIr, above: &[&str], key: &str) -> MeasureReport {
    try_measure(
        ir,
        &Selection {
            occurrence: Some(occurrence_id(key)),
            occurrence_above: above.iter().map(|above| occurrence_id(above)).collect(),
            ..Selection::default()
        },
    )
    .expect("measured")
}

#[test]
fn listed_occurrences_select_one_instance_of_a_reused_subassembly() {
    let ir = assembly_placed_twice();
    for (above, centroid) in [("top", [107.0, 51.5, -1.0]), ("again", [7.0, 51.5, -1.0])] {
        let report = in_occurrence_through(&ir, &[above], "inner");
        let [body] = report.bodies().as_slice() else {
            panic!("{above}: one body row");
        };
        assert_point(body.centroid().as_ref().expect("centroid"), centroid);
        let block = report.occurrence().as_ref().expect("occurrence block");
        assert_eq!(
            block.chain().as_slice(),
            [
                occurrence_id(above).as_str().to_owned(),
                occurrence_id("inner").as_str().to_owned(),
            ]
        );
    }
    for above in [&[][..], &["single"][..], &["top", "inner"][..]] {
        assert_no_rows(
            &in_occurrence_through(&ir, above, "inner"),
            UnavailableReason::PlacementOccurrenceChainBroken,
            occurrence_id("inner").as_str(),
        );
    }
}
