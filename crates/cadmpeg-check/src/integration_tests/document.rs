// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::document::ArenaName;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{diff, CadIr};

#[test]
fn arena_registry_drives_counts_and_diff_dispatch() {
    let ir = unit_cube().expect("valid unit cube fixture");
    let report = validate_neutral(&ir).expect("validate the neutral model");
    let diff_kinds = diff(&ir, &ir)
        .per_arena
        .into_iter()
        .map(|arena| arena.kind.to_string())
        .collect::<Vec<_>>();

    let arena_names = ArenaName::ALL
        .iter()
        .map(|arena| arena.as_str())
        .collect::<Vec<_>>();
    assert_eq!(&diff_kinds[..ArenaName::ALL.len()], arena_names);
    for name in &arena_names {
        assert!(
            report.entity_counts.contains_key(*name),
            "entity counts omitted registered arena {name}"
        );
    }
}

#[test]
fn an_arena_out_of_order_is_written_sorted_and_the_strict_reader_refuses_it() {
    let ir = unit_cube().expect("valid unit cube fixture");
    let sorted = json::to_value(&ir).expect("a sorted document writes");
    assert!(ir.geometry.points.len() >= 2);

    let mut unsorted = ir.clone();
    unsorted.geometry.points.swap(0, 1);
    let report = validate_neutral(&unsorted).expect("validate in memory");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.check == cadmpeg_ir::report::check::Check::ArenaOrder));
    assert_eq!(
        json::to_value(&unsorted).expect("an unsorted document writes"),
        sorted
    );
    let mut repeated = ir.clone();
    let mut later = repeated.geometry.points[0].clone();
    later.set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite"),
    );
    repeated.geometry.points.insert(0, later);
    let wire = json::to_value(&repeated).expect("a repeated id writes");
    let points = wire["geometry"]["points"].as_array().unwrap();
    assert_eq!(points.len(), ir.geometry.points.len() + 1);
    assert_eq!(points[0]["position"]["x"].as_f64(), Some(1.0));
    assert_eq!(points[0]["position"]["y"].as_f64(), Some(2.0));
    assert_eq!(points[0]["position"]["z"].as_f64(), Some(3.0));

    let mut swapped = sorted;
    swapped["geometry"]["points"]
        .as_array_mut()
        .unwrap()
        .swap(0, 1);
    assert!(CadIr::from_json(&swapped.to_string()).is_err());
    assert!(CadIr::from_json(&wire.to_string()).is_err());
}

mod append;
