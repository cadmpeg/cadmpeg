// SPDX-License-Identifier: Apache-2.0
//! Measuring every placed instance of an assembly's bodies (`--instances`).

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, NestedOverride, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::reason::{Category, UnavailableReason};
use crate::report::{MeasureReport, RowPlacement};
use crate::select::Selection;
use crate::session::{MeasureError, MeasureInput, MeasureOptions, Measurer};
use crate::test_support::builders::{
    assert_measured, cuboid, service_context, TEST_ABSOLUTE_FLOOR,
};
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

fn place(ir: &mut CadIr, owner: &ProductDefinitionId, occurrence: Occurrence) {
    ir.model
        .product_definitions
        .iter_mut()
        .find(|def| &def.id == owner)
        .unwrap()
        .occurrences
        .push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
}

fn measure_with(ir: &CadIr, selection: &Selection) -> Result<MeasureReport, MeasureError> {
    let ctx = service_context();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    Measurer::new(input, MeasureOptions::default()).measure(&ctx, selection)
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

/// One cuboid `[0, 30] x [0, 10] x [0, 10]` with `Body.transform` shifting
/// by `(0, 0, 5)`, placed inside two owner components:
/// - `owner_a` at identity, `insert_a` at `(10, 0, 0)`:
///   box `(10, 0, 5)..(40, 10, 15)`, centroid `(25, 5, 10)`.
/// - `owner_b` rotated 180 deg about Z and moved to `(110, 130, 170)`,
///   `insert_b` at `(10, 0, 0)`:
///   local point `(x, y, z)` maps to `(110 - (x + 10), 130 - y, 170 + z + 5)`
///   = `(100 - x, 130 - y, 175 + z)`:
///   box `(70, 120, 175)..(100, 130, 185)`, centroid `(85, 125, 180)`.
///
/// Volume per instance = `30 * 10 * 10 = 3000`, area = `2*(300 + 300 + 100) = 1400`.
/// Totals: 2 bodies, area `2800`, `closed_volume` `6000`,
/// box `(10, 0, 5)..(100, 130, 185)`.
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
    let report = measure_with(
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
        RowPlacement::Instance {
            chain: vec![
                occ_id("owner_a").as_str().to_owned(),
                occ_id("insert_a").as_str().to_owned(),
            ],
        }
    );
    assert_measured(first.area().as_ref().unwrap(), 1400.0, 1400.0);
    assert_measured(first.volume().as_ref().unwrap(), 3000.0, 3000.0);
    assert_point(first.centroid().as_ref().unwrap(), [25.0, 5.0, 10.0], 50.0);
    assert_box(first.bbox(), [10.0, 0.0, 5.0], [40.0, 10.0, 15.0], 50.0);

    let second = &report.bodies()[1];
    assert_eq!(
        *second.placement(),
        RowPlacement::Instance {
            chain: vec![
                occ_id("owner_b").as_str().to_owned(),
                occ_id("insert_b").as_str().to_owned(),
            ],
        }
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
    let model = measure_with(&ir, &Selection::default()).unwrap();
    let instances = measure_with(
        &ir,
        &Selection {
            instances: true,
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(instances.bodies().len(), 1);
    assert_eq!(
        *instances.bodies()[0].placement(),
        RowPlacement::Instance { chain: Vec::new() }
    );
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
    let report = measure_with(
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

    // A nested override hiding the inner occurrence also hides only that instance.
    let owner_b = ir
        .model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ_id("owner_b"))
        .unwrap();
    owner_b.visible = None;
    owner_b.overrides.push(NestedOverride {
        path: OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occ_id("insert_b")),
            configuration: None,
        }]),
        transform: None,
        suppressed: None,
        visible: Some(false),
        representation: None,
    });
    let report = measure_with(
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
    // Create a cycle: owner_a_def places owner_a.
    ir.model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == def_id("owner_a_def"))
        .unwrap()
        .occurrences
        .push(occ_id("owner_a"));

    let report = measure_with(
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
    let err = measure_with(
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
    let faces = measure_with(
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
        RowPlacement::Instance {
            chain: vec![
                occ_id("owner_a").as_str().to_owned(),
                occ_id("insert_a").as_str().to_owned(),
            ],
        }
    );
    assert_eq!(
        *faces.faces()[6].placement(),
        RowPlacement::Instance {
            chain: vec![
                occ_id("owner_b").as_str().to_owned(),
                occ_id("insert_b").as_str().to_owned(),
            ],
        }
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let filtered = measure_with(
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
