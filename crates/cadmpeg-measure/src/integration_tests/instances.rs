// SPDX-License-Identifier: Apache-2.0
//! Measuring every placed instance of an assembly's bodies (`--instances`).

use super::occurrences::place;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_test_support::product_state::{
    self, arrangement, configuration, documents, marked_arrangements, occurrence, Extent,
};

use crate::reason::{Category, CaveatCode, UnavailableReason};
use crate::report::{MeasureReport, RowPlacement};
use crate::select::Selection;
use crate::session::MeasureError;
use crate::test_support::builders::{assert_measured, cuboid, try_measure, TEST_ABSOLUTE_FLOOR};
use crate::value::Quantity;

fn occ_id(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap()
}

fn def_id(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product-definition#{key}")).unwrap()
}

fn definition(id: ProductDefinitionId, bodies: Vec<cadmpeg_ir::ids::BodyId>) -> ProductDefinition {
    let mut def = ProductDefinition::new(id, Storage::Embedded);
    def.kind = Some(ProductDefinitionKind::Part);
    def.bodies = bodies;
    def
}

/// An instance whose placement the document states.
fn at_chain(chain: &[OccurrenceId]) -> RowPlacement {
    RowPlacement::Instance {
        chain: chain.iter().map(|id| id.as_str().to_owned()).collect(),
        unstated_placement: None,
        unsettled_by: None,
    }
}

fn assert_point(quantity: &Quantity<crate::value::Point>, expected: [f64; 3], scale: f64) {
    let measured = quantity.measured().expect("measured point");
    let point = measured.value().value.get();
    for (value, expected) in [point.x, point.y, point.z].into_iter().zip(expected) {
        assert!(
            (value - expected).abs()
                <= measured.numeric_error().get() + TEST_ABSOLUTE_FLOOR * scale,
            "{value} vs {expected}"
        );
    }
}

fn assert_box(
    quantity: &Quantity<crate::value::BoxValue>,
    min: [f64; 3],
    max: [f64; 3],
    scale: f64,
) {
    let measured = quantity.measured().expect("measured box");
    let bbox = measured.value();
    for (value, expected) in [
        bbox.min.get().x,
        bbox.min.get().y,
        bbox.min.get().z,
        bbox.max.get().x,
        bbox.max.get().y,
        bbox.max.get().z,
    ]
    .into_iter()
    .zip(min.into_iter().chain(max))
    {
        assert!(
            (value - expected).abs()
                <= measured.numeric_error().get() + TEST_ABSOLUTE_FLOOR * scale,
            "{value} vs {expected}"
        );
    }
}

fn two_owner_assembly() -> CadIr {
    let mut ir = cuboid([0.0; 3], [30.0, 10.0, 10.0]);
    ir.geometry.bodies[0].transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ]);
    let body_id = ir.geometry.bodies[0].id.clone();

    ir.model
        .product_definitions
        .push(definition(def_id("part"), vec![body_id]));
    ir.model
        .product_definitions
        .push(definition(def_id("owner_a_def"), Vec::new()));
    ir.model
        .product_definitions
        .push(definition(def_id("owner_b_def"), Vec::new()));
    ir.model.product_definitions.push(ProductDefinition::root(
        def_id("root"),
        ExternalDocument::default(),
    ));

    let id_t = Transform::identity();
    let shift_x10 = Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let rot_z180_move = Transform::affine([
        [-1.0, 0.0, 0.0, 110.0],
        [0.0, -1.0, 0.0, 130.0],
        [0.0, 0.0, 1.0, 170.0],
    ])
    .unwrap();

    place(
        &mut ir,
        &def_id("root"),
        Occurrence::new(occ_id("owner_a"), def_id("owner_a_def"), Some(id_t)),
    );
    place(
        &mut ir,
        &def_id("root"),
        Occurrence::new(
            occ_id("owner_b"),
            def_id("owner_b_def"),
            Some(rot_z180_move),
        ),
    );
    place(
        &mut ir,
        &def_id("owner_a_def"),
        Occurrence::new(occ_id("insert_a"), def_id("part"), Some(shift_x10)),
    );
    place(
        &mut ir,
        &def_id("owner_b_def"),
        Occurrence::new(occ_id("insert_b"), def_id("part"), Some(shift_x10)),
    );
    ir.finalize();
    ir
}

#[test]
fn reports_every_placed_instance_with_chain_and_totals() {
    let ir = two_owner_assembly();
    let report = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert!(report.occurrence().is_none());
    assert_eq!(report.bodies().len(), 2);

    let first = &report.bodies()[0];
    assert_eq!(
        *first.placement(),
        at_chain(&[occ_id("owner_a"), occ_id("insert_a")])
    );
    assert_measured(first.area().as_ref().unwrap(), 1400.0, 1400.0);
    assert_measured(first.volume().as_ref().unwrap(), 3000.0, 3000.0);
    assert_point(first.centroid().as_ref().unwrap(), [25.0, 5.0, 10.0], 50.0);
    assert_box(first.bbox(), [10.0, 0.0, 5.0], [40.0, 10.0, 15.0], 50.0);

    let second = &report.bodies()[1];
    assert_eq!(
        *second.placement(),
        at_chain(&[occ_id("owner_b"), occ_id("insert_b")])
    );
    assert_measured(second.area().as_ref().unwrap(), 1400.0, 1400.0);
    assert_measured(second.volume().as_ref().unwrap(), 3000.0, 3000.0);
    assert_point(
        second.centroid().as_ref().unwrap(),
        [85.0, 125.0, 180.0],
        200.0,
    );
    assert_box(
        second.bbox(),
        [70.0, 120.0, 175.0],
        [100.0, 130.0, 185.0],
        200.0,
    );

    let doc = report.document();
    assert_eq!(*doc.bodies(), 2);
    assert_eq!(*doc.faces(), 12);
    assert_eq!(*doc.edges(), 24);
    assert_measured(doc.area().as_ref().unwrap(), 2800.0, 2800.0);
    assert_measured(doc.closed_volume().as_ref().unwrap(), 6000.0, 6000.0);
    assert_box(
        doc.bbox().as_ref().unwrap(),
        [10.0, 0.0, 5.0],
        [100.0, 130.0, 185.0],
        200.0,
    );
}

#[test]
fn single_part_without_occurrences_matches_model_space() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let model = try_measure(&ir, &Selection::default()).unwrap();
    let instances = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(instances.bodies().len(), 1);
    assert_eq!(*instances.bodies()[0].placement(), at_chain(&[]));
    assert_measured(
        instances.bodies()[0].volume().as_ref().unwrap(),
        model.bodies()[0]
            .volume()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get(),
        1000.0,
    );
    assert_measured(
        instances.document().closed_volume().as_ref().unwrap(),
        1000.0,
        1000.0,
    );
}

#[test]
fn instance_visibility_tracks_each_path_while_hidden_bodies_keep_totals() {
    let mut ir = two_owner_assembly();
    ir.model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ_id("owner_b"))
        .unwrap()
        .visible = Some(false);
    let report = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(report.bodies().len(), 2);
    assert_eq!(*report.bodies()[0].visible(), Some(true));
    assert_eq!(*report.bodies()[1].visible(), Some(false));
    assert_measured(
        report.document().closed_volume().as_ref().unwrap(),
        6000.0,
        6000.0,
    );

    let owner_b = ir
        .model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ_id("owner_b"))
        .unwrap();
    owner_b.visible = None;
    owner_b.overrides.push(NestedOverride {
        visible: Some(false),
        ..NestedOverride::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            occ_id("insert_b"),
        ))]))
    });
    let report = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(*report.bodies()[0].visible(), Some(true));
    assert_eq!(*report.bodies()[1].visible(), Some(false));
}

#[test]
fn failed_enumeration_emits_no_rows_and_records_reason() {
    let mut ir = two_owner_assembly();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == def_id("owner_a_def"))
        .unwrap()
        .occurrences
        .push(occ_id("owner_a"));

    let report = try_measure(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert!(report.bodies().is_empty());
    let doc = report.document();
    assert_eq!(*doc.bodies(), 0);
    for quantity in [doc.area(), doc.closed_volume()] {
        let unavailable = quantity.as_ref().unwrap().unavailable().unwrap();
        assert_eq!(
            unavailable.reason(),
            UnavailableReason::PlacementOccurrenceChainBroken
        );
        assert_eq!(unavailable.category(), Category::Input);
    }
    let unavailable_box = doc.bbox().as_ref().unwrap().unavailable().unwrap();
    assert_eq!(
        unavailable_box.reason(),
        UnavailableReason::PlacementOccurrenceChainBroken
    );
    assert_eq!(
        doc.unavailable()
            .get(&Category::Input)
            .and_then(|codes| codes.get("placement.occurrence-chain-broken")),
        Some(&1)
    );
}

#[test]
fn conflicting_instances_and_occurrence_is_rejected() {
    let ir = two_owner_assembly();
    let err = try_measure(
        &ir,
        &Selection {
            instances: true,
            occurrence: Some(occ_id("owner_a")),
            ..Selection::default()
        },
    );
    assert!(matches!(err, Err(MeasureError::ConflictingSelection)));
}

#[test]
fn instances_support_face_level_and_body_filter() {
    let ir = two_owner_assembly();
    let faces = try_measure(
        &ir,
        &Selection {
            instances: true,
            all_faces: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert!(faces.bodies().is_empty());
    assert_eq!(faces.faces().len(), 12);
    assert_eq!(*faces.document().faces(), 12);
    assert_eq!(
        *faces.faces()[0].placement(),
        at_chain(&[occ_id("owner_a"), occ_id("insert_a")])
    );
    assert_eq!(
        *faces.faces()[6].placement(),
        at_chain(&[occ_id("owner_b"), occ_id("insert_b")])
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let filtered = try_measure(
        &ir,
        &Selection {
            instances: true,
            bodies: vec![body_id],
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(filtered.bodies().len(), 2);
}

/// The box and the visibility of each body row, as the documents state them.
fn extents(report: &MeasureReport) -> Vec<Extent> {
    let rows = report.bodies().iter().map(|body| {
        let bbox = body.bbox().measured().expect("a measured box").value();
        let corners = [bbox.min.get(), bbox.max.get()].map(|corner| [corner.x, corner.y, corner.z]);
        Extent::of(corners, body.visible() == &Some(true))
    });
    let mut extents: Vec<_> = rows.collect();
    extents.sort_unstable();
    extents
}

fn unstated_placements(report: &MeasureReport) -> Vec<Option<&str>> {
    let rows = report.bodies().iter().map(|body| match body.placement() {
        RowPlacement::Instance {
            unstated_placement, ..
        } => unstated_placement.as_deref(),
        other => panic!("{other:?} is no instance"),
    });
    rows.collect()
}

#[test]
fn the_instances_are_the_product_the_document_states() {
    for stated in documents() {
        let selection = Selection {
            instances: true,
            ..Selection::default()
        };
        let report = try_measure(&stated.ir, &selection).expect("measured");
        if stated.name == "an unstated placement" {
            let arm = occurrence("arm-1");
            let arm = Some(arm.as_str());
            assert_eq!(unstated_placements(&report), [arm, arm, None]);
            continue;
        }
        let expected = product_state::extents(&stated.current);
        assert_eq!(extents(&report), expected, "{}", stated.name);
        let unstated = unstated_placements(&report);
        assert!(unstated.iter().all(Option::is_none), "{}", stated.name);
    }
}

/// `--occurrence` measures the instance that it names, whether or not it is in
/// the product.
#[test]
fn an_occurrence_is_measured_where_the_current_state_has_it() {
    for (name, path, placed_x, height) in [
        (
            "moved by the active configuration",
            &["tall-1"][..],
            540.0,
            20.0,
        ),
        (
            "swapped by the active configuration",
            &["tall-1"],
            40.0,
            30.0,
        ),
        (
            "suppressed by the active configuration",
            &["tall-1"],
            40.0,
            20.0,
        ),
        ("a current pose", &["tall-1"], 0.0, 20.0),
        ("a nested override", &["arm-2", "arm.tall"], 240.0, 20.0),
    ] {
        let mut documents = documents().into_iter();
        let stated = documents.find(|stated| stated.name == name);
        let stated = stated.expect("the document");
        let ids: Vec<_> = path.iter().map(|key| occurrence(key)).collect();
        let (last, above) = ids.split_last().expect("a path");
        let selection = Selection {
            occurrence: Some(last.clone()),
            occurrence_above: above.to_vec(),
            ..Selection::default()
        };
        let report = try_measure(&stated.ir, &selection).expect("measured");
        let [body] = report.bodies().as_slice() else {
            panic!("one body: {name}");
        };
        let bbox = body.bbox().measured().expect("a measured box").value();
        let (low, high) = (bbox.min.get(), bbox.max.get());
        assert!((low.x - placed_x).abs() < 1e-6, "{name}: {}", low.x);
        assert!((high.z - low.z - height).abs() < 1e-6, "{name}");
        let block = report.occurrence().as_ref().expect("the occurrence");
        assert!(block.unstated_placements().is_empty(), "{name}");
    }
}

fn open_by(report: &MeasureReport) -> Vec<&str> {
    let caveats = report.caveats().iter();
    let open = caveats.filter(|caveat| caveat.code() == CaveatCode::InstanceUnsettled);
    open.filter_map(|caveat| caveat.entity()).collect()
}

/// The part `tall-1` is suppressed as its record holds it, and the marked
/// configuration can state another value (`cadir-v11.md` §5.11). No row stands
/// for the part, so the report names the configuration.
#[test]
fn a_part_that_an_open_state_leaves_out_is_named_in_the_report() {
    let mut documents = documents().into_iter();
    let mut stated = documents
        .find(|stated| stated.name == "suppressed by the active configuration")
        .expect("the document");
    let tall = occurrence("tall-1");
    let mut occurrences = stated.ir.model.occurrences.iter_mut();
    let held = occurrences.find(|held| held.id == tall);
    held.expect("the occurrence").suppressed = Some(true);
    let all = || Selection {
        instances: true,
        ..Selection::default()
    };
    let named = Selection {
        occurrence: Some(tall),
        ..Selection::default()
    };
    for selection in [all(), named.clone()] {
        let report = try_measure(&stated.ir, &selection).expect("measured");
        assert!(open_by(&report).is_empty());
    }
    product_state::mark(&mut stated.ir, "open");
    let open = configuration("open");
    for selection in [all(), named] {
        let report = try_measure(&stated.ir, &selection).expect("measured");
        assert_eq!(open_by(&report), [open.as_str()]);
    }
    let bodies = try_measure(&stated.ir, &Selection::default()).expect("measured");
    for body in bodies.bodies() {
        assert_eq!(body.visible(), &None, "{}", body.body());
    }
}

/// Each row inside an instance that the marked arrangement is in force in
/// names it, and no other row does (`measurement.md`, Placement space).
#[test]
fn a_row_names_the_marked_arrangement_that_leaves_it_open() {
    let spread = arrangement("spread");
    let all = Selection {
        instances: true,
        ..Selection::default()
    };
    for held in marked_arrangements() {
        let report = try_measure(&held.ir, &all).expect("measured");
        assert_eq!(report.bodies().len(), 9, "{}", held.name);
        for body in report.bodies() {
            let RowPlacement::Instance {
                chain,
                unsettled_by,
                ..
            } = body.placement()
            else {
                panic!("an instance row: {}", held.name);
            };
            let inside = held.open.iter().any(|rig| rig.as_str() == chain[0]);
            let expected = inside.then_some(spread.as_str());
            assert_eq!(
                unsettled_by.as_deref(),
                expected,
                "{}: {chain:?}",
                held.name
            );
        }
        assert_eq!(open_by(&report), [spread.as_str()], "{}", held.name);
    }
}
