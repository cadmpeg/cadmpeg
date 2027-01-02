// SPDX-License-Identifier: Apache-2.0
//! ID-free comparison of measured documents: copies, renamed and moved
//! copies, coincident bodies, signature bodies and occurrence placement.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::product_state::{self, documents, marked_arrangements, occurrence};

use crate::compare::{compare, CompareOptions, Comparison, Operand, Pairing, Rule, Verdict};
use crate::reason::CompareCause;
use crate::select::Selection;
use crate::test_support::builders::{measure, merged, renamed, Builder};
use crate::value::{BoxKind, Quantity};

fn cube() -> CadIr {
    cadmpeg_ir::examples::unit_cube().expect("fixture")
}

fn comparison(a: &CadIr, b: &CadIr) -> Comparison {
    comparison_with(a, b, CompareOptions::default())
}

fn comparison_with(a: &CadIr, b: &CadIr, options: CompareOptions) -> Comparison {
    let report_a = measure(a, &Selection::default());
    let report_b = measure(b, &Selection::default());
    compare(a, &report_a, b, &report_b, &options).expect("within the pair allowance")
}

fn translated(ir: &CadIr, x: f64) -> CadIr {
    let mut moved = ir.clone();
    let shift = FiniteVector3::new(Vector3::new(x, 0.0, 0.0)).expect("finite");
    moved.geometry.bodies[0].transform = Some(Transform::identity().with_translation(shift));
    moved
}

#[test]
fn a_document_agrees_with_itself_and_with_a_renamed_copy() {
    let cube = cube();
    let result = comparison(&cube, &cube);
    assert_eq!(result.verdict(), Verdict::Agree);
    assert_eq!(result.pairs().len(), 1);
    assert!(result.inconclusive_causes().is_empty());
    let copy = renamed(&cube, "synthetic:cube:", "synthetic:copy:");
    assert_ne!(copy.geometry.bodies[0].id, cube.geometry.bodies[0].id);
    let result = comparison(&cube, &copy);
    assert_eq!(result.verdict(), Verdict::Agree);
    let [pair] = result.pairs() else {
        panic!("one pair");
    };
    assert_eq!(pair.a(), cube.geometry.bodies[0].id.as_str());
    assert_eq!(pair.b(), copy.geometry.bodies[0].id.as_str());
    assert!(pair
        .quantities()
        .iter()
        .any(|row| row.quantity() == "volume" && row.agrees() == Some(true)));
}

#[test]
fn incomplete_decode_prevents_agreement_but_preserves_disagreement() {
    let cube = cube();
    let mut equal = comparison(&cube, &cube);
    equal.add_inconclusive_cause(CompareCause::IncompleteDecode);
    equal.add_inconclusive_cause(CompareCause::IncompleteDecode);
    assert_eq!(equal.verdict(), Verdict::Inconclusive);
    assert_eq!(
        equal.inconclusive_causes(),
        &[CompareCause::IncompleteDecode]
    );

    let mut different = comparison(&cube, &translated(&cube, 5.0));
    different.add_inconclusive_cause(CompareCause::IncompleteDecode);
    assert_eq!(different.verdict(), Verdict::Disagree);
}

#[test]
fn a_moved_copy_pairs_by_signature_and_disagrees_by_its_box() {
    let cube = cube();
    let moved = translated(&cube, 5.0);
    let result = comparison(&cube, &moved);
    assert_eq!(result.verdict(), Verdict::Disagree);
    assert!(result.unmatched_a().is_empty());
    assert!(result.unmatched_b().is_empty());
    let [pair] = result.pairs() else {
        panic!("one pair");
    };
    assert_eq!(pair.pairing(), Pairing::Signature);
    let pair_row = |name: &str| {
        pair.quantities()
            .iter()
            .find(|row| row.quantity() == name)
            .unwrap_or_else(|| panic!("pair row {name}"))
    };
    assert_eq!(pair_row("volume").agrees(), Some(true));
    assert_eq!(pair_row("bbox.min.x").agrees(), Some(false));
    let row = |name: &str| {
        result
            .document()
            .iter()
            .find(|row| row.quantity() == name)
            .unwrap_or_else(|| panic!("document row {name}"))
    };
    assert_eq!(row("area").agrees(), Some(true));
    assert_eq!(row("closed_volume").agrees(), Some(true));
    assert_eq!(row("bbox.min.x").agrees(), Some(false));
}

#[test]
fn the_relative_floor_widens_every_tolerance() {
    let cube = cube();
    let moved = translated(&cube, 1.0e-3);
    assert_eq!(comparison(&cube, &moved).verdict(), Verdict::Disagree);
    let wide = CompareOptions::new(1.0e-3).expect("floor");
    assert_eq!(
        comparison_with(&cube, &moved, wide).verdict(),
        Verdict::Agree
    );
    assert!(CompareOptions::new(1.0).is_none());
    assert!(CompareOptions::new(-1.0e-3).is_none());
}

#[test]
fn coincident_bodies_pair_by_multiplicity() {
    let cube = cube();
    let twice = merged(&cube, &renamed(&cube, "synthetic:cube:", "synthetic:twin:"));
    assert_eq!(twice.geometry.bodies.len(), 2);
    let copy = renamed(&twice, "synthetic:", "syntheticb:");
    let result = comparison(&twice, &copy);
    assert_eq!(result.verdict(), Verdict::Agree);
    assert_eq!(result.pairs().len(), 2);
    let result = comparison(&twice, &cube);
    assert_eq!(result.verdict(), Verdict::Disagree);
    assert_eq!(result.unmatched_a().len(), 1);
    assert!(result.unmatched_b().is_empty());
}

#[test]
fn compatible_pairs_come_before_signature_pairs() {
    let cube = cube();
    let twin = renamed(&cube, "synthetic:cube:", "synthetic:twin:");
    let a = merged(&cube, &translated(&twin, 5.0));
    let b = renamed(
        &merged(&cube, &translated(&twin, 7.0)),
        "synthetic:",
        "syntheticb:",
    );
    let result = comparison(&a, &b);
    assert_eq!(result.verdict(), Verdict::Disagree);
    assert!(result.unmatched_a().is_empty());
    assert!(result.unmatched_b().is_empty());
    let pairings: Vec<(&str, &str, Pairing)> = result
        .pairs()
        .iter()
        .map(|pair| (pair.a(), pair.b(), pair.pairing()))
        .collect();
    let cube_id = cube.geometry.bodies[0].id.as_str();
    let twin_id = twin.geometry.bodies[0].id.as_str();
    let b_id = |id: &str| id.replace("synthetic:", "syntheticb:");
    assert_eq!(
        pairings,
        [
            (cube_id, b_id(cube_id).as_str(), Pairing::Compatible),
            (twin_id, b_id(twin_id).as_str(), Pairing::Signature),
        ]
    );
}

#[test]
fn a_body_without_faces_does_not_pair_with_a_brep_body() {
    let cube = cube();
    let mut builder = Builder::new();
    let start = builder.vertex([0.0; 3]);
    let end = builder.vertex([1.0, 0.0, 0.0]);
    builder.bare_edge(&start, &end);
    let wire = builder.finish(BodyKind::General);
    let moved = translated(&cube, 5.0);
    let result = comparison(&merged(&cube, &wire), &moved);
    let [pair] = result.pairs() else {
        panic!("one signature pair");
    };
    assert_eq!(pair.a(), cube.geometry.bodies[0].id.as_str());
    assert_eq!(pair.pairing(), Pairing::Signature);
    assert_eq!(result.unmatched_a(), [wire.geometry.bodies[0].id.as_str()]);
    assert!(result.unmatched_b().is_empty());
}

#[test]
fn unbounded_faces_compare_by_signature() {
    let mut builder = Builder::new();
    let plane = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(&plane, Sense::Forward, &[], false);
    let datum = builder.finish(BodyKind::Sheet);
    let result = comparison(&datum, &datum);
    assert_eq!(result.verdict(), Verdict::Inconclusive);
    assert_eq!(
        result.inconclusive_causes(),
        [CompareCause::SignatureUnplaced]
    );
    let [pair] = result.pairs() else {
        panic!("one pair");
    };
    for row in pair.quantities() {
        if row.quantity() == "signature.vertex_box" {
            assert_eq!(row.rule(), Rule::NotCompared);
            assert_eq!(row.cause(), Some(CompareCause::SignatureUnplaced));
        } else {
            assert_eq!(row.rule(), Rule::Signature, "{}", row.quantity());
            assert_eq!(row.agrees(), Some(true), "{}", row.quantity());
        }
    }
}

fn islands(shift: f64) -> CadIr {
    let mut builder = Builder::new();
    let plane = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let rings: Vec<Vec<_>> = [0.0, 20.0]
        .iter()
        .map(|x0| {
            let vertices: Vec<_> = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]
                .iter()
                .map(|[x, y]| builder.vertex([x0 + x, *y, 0.0]))
                .collect();
            (0..4)
                .map(|index| {
                    (
                        builder.line(&vertices[index], &vertices[(index + 1) % 4]),
                        Sense::Forward,
                    )
                })
                .collect()
        })
        .collect();
    builder.face(&plane, Sense::Forward, &rings, false);
    let ir = builder.finish(BodyKind::Sheet);
    translated(&ir, shift)
}

#[test]
fn a_moved_signature_body_disagrees_by_its_vertex_box() {
    let here = islands(0.0);
    let report = measure(&here, &Selection::default());
    let body = &report.bodies()[0];
    assert!(body.area().as_ref().and_then(Quantity::measured).is_none());
    assert!(body.bbox().measured().is_none());
    let vertex_box = body
        .vertex_box()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("vertex box");
    assert_eq!(vertex_box.value().max.get().x, 30.0);
    let same = comparison(&here, &islands(0.0));
    assert_eq!(same.verdict(), Verdict::Agree);
    let [pair] = same.pairs() else {
        panic!("one pair");
    };
    assert!(pair
        .quantities()
        .iter()
        .any(|row| row.quantity() == "signature.vertex_box.min.x" && row.agrees() == Some(true)));
    let moved = comparison(&here, &islands(100.0));
    assert_eq!(moved.verdict(), Verdict::Disagree);
    let [pair] = moved.pairs() else {
        panic!("one signature pair");
    };
    assert_eq!(pair.pairing(), Pairing::Signature);
    assert!(pair
        .quantities()
        .iter()
        .any(|row| row.quantity() == "signature.vertex_box.min.x" && row.agrees() == Some(false)));
    assert!(moved.unmatched_a().is_empty());
    assert!(moved.unmatched_b().is_empty());
}

fn placed_cubes(placements: &[Transform]) -> CadIr {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::ExternalDocument;
    let mut cube = cube();
    let definition = ProductDefinitionId::mint("synthetic:cube:product#1").expect("id");
    let mut part = ProductDefinition::new(definition.clone(), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.bodies = vec![cube.geometry.bodies[0].id.clone()];
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint("synthetic:cube:product#root").expect("id"),
        ExternalDocument::default(),
    );
    for (at, transform) in placements.iter().enumerate() {
        let occurrence = OccurrenceId::mint(format!("synthetic:cube:occurrence#{at}")).expect("id");
        root.occurrences.push(occurrence.clone());
        cube.model.occurrences.push(Occurrence::new(
            occurrence,
            definition.clone(),
            Some(*transform),
        ));
    }
    cube.model.product_definitions = vec![part, root];
    cube
}

fn shifted(x: f64, y: f64) -> Transform {
    Transform::identity()
        .with_translation(FiniteVector3::new(Vector3::new(x, y, 0.0)).expect("finite"))
}

fn document_row<'a>(result: &'a Comparison, quantity: &str) -> &'a crate::compare::Row {
    result
        .document()
        .iter()
        .find(|row| row.quantity() == quantity)
        .expect("document row")
}

#[test]
fn an_occurrence_that_moves_a_body_disagrees_with_the_body_in_place() {
    let plain = cube();
    let identity = placed_cubes(&[Transform::identity()]);
    assert_eq!(comparison(&plain, &identity).verdict(), Verdict::Agree);
    let moved = placed_cubes(&[shifted(15.0, 10.0)]);
    let result = comparison(&plain, &moved);
    assert_eq!(result.verdict(), Verdict::Disagree);
    let occurrences = document_row(&result, "occurrences");
    assert_eq!(
        occurrences.b(),
        Some(&Operand::Text("occurrences".to_owned()))
    );
    assert_eq!(occurrences.agrees(), None);
    let placement = document_row(&result, "instance_placement");
    assert_eq!(placement.agrees(), Some(false));
    let distance = placement.difference().expect("one instance on each side");
    assert!((distance - 325.0_f64.sqrt()).abs() < 1e-9);
}

#[test]
fn instances_of_a_reused_part_match_in_any_order() {
    let first = placed_cubes(&[shifted(5.0, 0.0), shifted(0.0, 7.0)]);
    let second = placed_cubes(&[shifted(0.0, 7.0), shifted(5.0, 0.0)]);
    let result = comparison(&first, &second);
    assert_eq!(result.verdict(), Verdict::Agree, "{result:#?}");
    assert_eq!(
        document_row(&result, "instances").a(),
        Some(&Operand::Count(2))
    );
    assert_eq!(
        document_row(&result, "instance_placement").agrees(),
        Some(true)
    );
    let moved = placed_cubes(&[shifted(0.0, 7.0), shifted(5.0, 1.0)]);
    let result = comparison(&first, &moved);
    assert_eq!(result.verdict(), Verdict::Disagree);
    let placement = document_row(&result, "instance_placement");
    assert!((placement.difference().expect("matched counts") - 1.0).abs() < 1e-9);
}

#[test]
fn a_nested_override_places_its_instance() {
    use cadmpeg_ir::design::nested_override::NestedOverride;
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    let nested = |override_x: Option<f64>| {
        let mut ir = placed_cubes(&[Transform::identity()]);
        let part = ir.model.occurrences[0].prototype.clone();
        let inner = OccurrenceId::mint("synthetic:cube:occurrence#inner").expect("id");
        let assembly_id = ProductDefinitionId::mint("synthetic:cube:product#asm").expect("id");
        let mut assembly = ProductDefinition::new(assembly_id.clone(), Storage::Embedded);
        assembly.occurrences.push(inner.clone());
        ir.model.occurrences.push(Occurrence::new(
            inner.clone(),
            part,
            Some(shifted(5.0, 0.0)),
        ));
        ir.model.occurrences[0].prototype = assembly_id;
        if let Some(x) = override_x {
            ir.model.occurrences[0].overrides.push(NestedOverride {
                transform: Some(shifted(x, 0.0)),
                ..NestedOverride::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                    inner,
                ))]))
            });
        }
        ir.model.product_definitions.push(assembly);
        ir
    };
    let overridden = nested(Some(9.0));
    assert_eq!(
        comparison(&overridden, &placed_cubes(&[shifted(9.0, 0.0)])).verdict(),
        Verdict::Agree
    );
    assert_eq!(
        comparison(&nested(None), &placed_cubes(&[shifted(5.0, 0.0)])).verdict(),
        Verdict::Agree
    );
}

pub(super) fn nurbs_rectangle(transform: Option<Transform>) -> CadIr {
    let mut builder = Builder::new();
    let surface = builder.nurbs(
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        &[
            vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 1.0, 0.0], 1.0)],
            vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 1.0, 0.0], 1.0)],
        ],
    );
    let corners = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]];
    let vertices: Vec<_> = corners
        .iter()
        .map(|[x, y]| builder.vertex([*x, *y, 0.0]))
        .collect();
    let ring: Vec<_> = (0..4)
        .map(|index| {
            (
                builder.line(&vertices[index], &vertices[(index + 1) % 4]),
                Sense::Forward,
            )
        })
        .collect();
    builder.face(&surface, Sense::Forward, &[ring], false);
    let mut ir = builder.finish(BodyKind::Sheet);
    ir.geometry.bodies[0].transform = transform;
    ir
}

#[test]
fn a_nurbs_body_turned_about_its_centroid_disagrees_by_its_box() {
    let plain = nurbs_rectangle(None);
    let turn = Transform::affine([
        [0.0, -1.0, 0.0, 1.5],
        [1.0, 0.0, 0.0, -0.5],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite rotation");
    let turned = nurbs_rectangle(Some(turn));
    let result = comparison(&plain, &turned);
    assert_eq!(result.verdict(), Verdict::Disagree);
    let report = measure(&plain, &Selection::default());
    let bbox = report.bodies()[0].bbox().measured().expect("body box");
    assert_eq!(bbox.value().kind, BoxKind::Tight);
    assert!(bbox.value().boundary.is_none());
    let [pair] = result.pairs() else {
        panic!("one signature pair");
    };
    assert_eq!(pair.pairing(), Pairing::Signature);
    assert!(result.unmatched_a().is_empty());
    assert!(result.unmatched_b().is_empty());
    let row = result
        .document()
        .iter()
        .find(|row| row.quantity() == "bbox.min.x")
        .expect("document box row");
    assert_eq!(row.rule(), Rule::Equal);
    assert_eq!(row.agrees(), Some(false));
    let violation = row.difference().expect("violation");
    assert!((violation - 0.5).abs() <= 1.0e-9, "{violation}");
    assert_eq!(comparison(&plain, &plain).verdict(), Verdict::Agree);
}

#[test]
fn disjoint_bodies_evaluate_only_overlapping_pairs() {
    let count = 40;
    let row = |prefix: &str| {
        let cube = cube();
        (0..count)
            .map(|index| {
                let copy = renamed(&cube, "synthetic:cube:", &format!("{prefix}{index}:"));
                translated(&copy, 100.0 * f64::from(index))
            })
            .reduce(|all, next| merged(&all, &next))
            .expect("cubes")
    };
    let (a, b) = (row("synthetic:a"), row("synthetic:b"));
    assert_eq!(a.geometry.bodies.len(), 40);
    let result = comparison(&a, &b);
    assert_eq!(result.verdict(), Verdict::Agree);
    assert_eq!(result.pairs().len(), 40);
    assert_eq!(result.work().used(), 40);
}

/// A placement that the document does not state, and one that it leaves open,
/// compare as `measure` places them, and no agreement rests on them
/// (`measurement.md`, Comparison causes).
#[test]
fn a_document_that_does_not_settle_its_instances_agrees_with_no_document() {
    let document = |name: &str| {
        let mut documents = documents().into_iter();
        let stated = documents.find(|stated| stated.name == name);
        stated.expect("the document").ir
    };
    let settled = document("suppressed by the active configuration");
    let result = comparison(&settled, &settled);
    assert_eq!(result.verdict(), Verdict::Agree);

    let mut marked = settled.clone();
    product_state::mark(&mut marked, "open");
    for open in [marked, document("an unstated placement")] {
        let result = comparison(&open, &open);
        assert_eq!(result.verdict(), Verdict::Inconclusive);
        assert_eq!(
            result.inconclusive_causes(),
            &[CompareCause::InstanceUnsettled]
        );
        let mut grown = open.clone();
        let shift = FiniteVector3::new(Vector3::new(5.0, 0.0, 0.0)).expect("finite");
        grown.geometry.bodies[0].transform = Some(Transform::identity().with_translation(shift));
        assert_eq!(comparison(&open, &grown).verdict(), Verdict::Disagree);
    }
}

/// The marked arrangement is in force in an instance of each document
/// (`cadir-v11.md` §5.11).
#[test]
fn no_agreement_rests_on_a_marked_arrangement() {
    for held in marked_arrangements() {
        let result = comparison(&held.ir, &held.ir);
        assert_eq!(result.verdict(), Verdict::Inconclusive, "{}", held.name);
        assert_eq!(
            result.inconclusive_causes(),
            &[CompareCause::InstanceUnsettled],
            "{}",
            held.name
        );
    }
}

/// A difference decides the verdict, and each row keeps its own result
/// (`measurement.md`, Comparison causes). The occurrence that moves is settled
/// in each document.
#[test]
fn a_difference_outside_an_open_instance_is_a_difference() {
    let mut documents = documents().into_iter();
    let unstated = documents.find(|stated| stated.name == "an unstated placement");
    let unstated = (unstated.expect("the document").ir, "short-1");
    let mut marked = marked_arrangements().into_iter();
    let marked = marked.find(|held| held.name == "an occurrence uses it");
    let marked = (marked.expect("the document").ir, "rig-3");
    for (ir, key) in [unstated, marked] {
        let mut moved = ir.clone();
        let mut occurrences = moved.model.occurrences.iter_mut();
        let settled = occurrences.find(|held| held.id == occurrence(key));
        let settled = settled.expect("the occurrence");
        let shift = FiniteVector3::new(Vector3::new(0.0, 5.0, 0.0)).expect("finite");
        let shift = Transform::identity().with_translation(shift);
        let stated = settled.transform.expect("a placement");
        settled.transform = Some(shift.compose(stated).expect("a placement"));
        let result = comparison(&ir, &moved);
        assert_eq!(result.verdict(), Verdict::Disagree, "{key}");
        assert_eq!(
            document_row(&result, "instances").agrees(),
            Some(true),
            "{key}"
        );
        let placement = document_row(&result, "instance_placement");
        assert_eq!(placement.agrees(), Some(false), "{key}");
        assert!((placement.difference().expect("a deviation") - 5.0).abs() < 1e-9);
        assert_eq!(result.pairs().len(), ir.geometry.bodies.len(), "{key}");
        for pair in result.pairs() {
            let rows = pair.quantities().iter();
            let volume = rows.clone().find(|row| row.quantity() == "volume");
            assert_eq!(volume.expect("the row").agrees(), Some(true), "{key}");
            assert!(rows.clone().all(|row| row.agrees() == Some(true)), "{key}");
        }
    }
}
