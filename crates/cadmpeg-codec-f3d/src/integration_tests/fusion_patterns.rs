// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of rectangular patterns. Fusion reported each copy's
//! translation.

use std::io::Cursor;

use cadmpeg_core::json;

use crate::test_support::design_facts::{feature, operation, scalar, wire};

const EPS_HOLE_POSITION_MM: f64 = 1.0e-8;

/// The decoded IR of a corpus file as JSON, after checking that the neutral
/// model validates.
fn decoded(bytes: &'static [u8]) -> serde_json::Value {
    let result = super::corpus_decode(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// One direction of a linear layout.
struct Run {
    direction: Option<[f64; 3]>,
    count: u32,
    /// The distance between adjacent instances.
    pitch: f64,
    symmetric: bool,
}

const X: Option<[f64; 3]> = Some([1.0, 0.0, 0.0]);
const Y: Option<[f64; 3]> = Some([0.0, 1.0, 0.0]);

/// The layout and the instances of the pattern named `name`.
fn linear_pattern<'a>(ir: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    let pattern = operation(feature(ir, name), "pattern");
    assert_eq!(pattern["layout"]["kind"], "linear", "{pattern}");
    pattern
}

/// The direction `key` of the linear layout of `pattern`.
fn run(ir: &serde_json::Value, pattern: &serde_json::Value, key: &str) -> Run {
    let stated = &pattern["layout"]["value"][key];
    let resolved = &stated["direction"]["resolved"];
    let direction = (!resolved.is_null())
        .then(|| ["x", "y", "z"].map(|axis| resolved[axis].as_f64().expect("axis")));
    let sides = &stated["run"]["sides"];
    let symmetric = match sides["kind"].as_str() {
        Some("one") => false,
        Some("symmetric") => {
            assert_eq!(sides["value"]["count"], "total", "{stated}");
            true
        }
        other => panic!("sides {other:?}"),
    };
    let spacing = &stated["run"]["spacing"];
    let dimensions = &spacing["value"];
    let count = scalar(ir, &dimensions["count"]);
    assert_eq!(count.fract(), 0.0, "{stated}");
    let count = cadmpeg_core::convert::truncate_f64_to_u32(count).expect("count in range");
    let pitch = match spacing["kind"].as_str() {
        Some("pitch") => scalar(ir, &dimensions["pitch"]),
        Some("span") => {
            let steps = if symmetric {
                assert_eq!(sides["value"]["extent"], "per_side", "{stated}");
                count / 2
            } else {
                count - 1
            };
            scalar(ir, &dimensions["span"]) / f64::from(steps.max(1))
        }
        other => panic!("spacing {other:?}"),
    };
    Run {
        direction,
        count,
        pitch,
        symmetric,
    }
}

/// The grid indexes of the instances of `pattern` that are skipped.
fn skipped(pattern: &serde_json::Value) -> Vec<serde_json::Value> {
    assert_eq!(pattern["instances"]["kind"], "implicit", "{pattern}");
    pattern["instances"]["value"]
        .as_array()
        .expect("instances")
        .iter()
        .map(|instance| {
            assert_eq!(instance["change"], json!({"kind": "skipped"}), "{pattern}");
            instance["index"].clone()
        })
        .collect()
}

/// The symmetric byte of every rectangular-pattern distribution block.
fn distribution_symmetry(ir: &serde_json::Value) -> Vec<bool> {
    ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter_map(|scope| scope["rectangular_pattern_construction"]["distribution"].as_object())
        .map(|distribution| distribution["symmetric"]["value"] == true)
        .collect()
}

#[test]
fn a_symmetric_pattern_with_a_count_one_second_direction_reads_its_spacing() {
    // Fusion places the four copies at x = -5, 0, +5 and +10 mm. Direction two
    // has quantity 1 and keeps its 5 mm distance.
    let files: [&[u8]; 2] = [
        include_bytes!("../../../../corpus/f3d/symmetric_pattern.f3d"),
        include_bytes!("../../../../corpus/f3d/symmetric_pattern_body.f3d"),
    ];
    for bytes in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "R-Pattern1");
        let first = run(&ir, pattern, "first");
        assert_eq!(first.direction, X);
        assert_eq!(first.pitch, 5.0);
        assert_eq!(first.count, 4);
        assert!(first.symmetric);
        let second = run(&ir, pattern, "second");
        assert_eq!((second.count, second.pitch), (1, 5.0));
        assert_eq!(distribution_symmetry(&ir), [true]);
    }
}

/// The Compute option of every rectangular-pattern distribution block.
fn distribution_compute(ir: &serde_json::Value) -> Vec<u64> {
    ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter_map(|scope| scope["rectangular_pattern_construction"]["distribution"].as_object())
        .filter_map(|distribution| distribution["compute_option"]["value"].as_u64())
        .collect()
}

#[test]
fn the_compute_option_leaves_a_five_copy_pattern_unchanged() {
    // Fusion translates the copies by 0, 2, 4, 6 and 8 mm in all three saves.
    let files: [(&[u8], u64); 3] = [
        (
            include_bytes!("../../../../corpus/f3d/compute_adjust.f3d"),
            2,
        ),
        (
            include_bytes!("../../../../corpus/f3d/compute_optimized.f3d"),
            0,
        ),
        (
            include_bytes!("../../../../corpus/f3d/compute_identical.f3d"),
            1,
        ),
    ];
    for (bytes, compute) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "Groove pattern");
        let first = run(&ir, pattern, "first");
        assert_eq!(first.pitch, 2.0);
        assert_eq!(first.count, 5);
        assert_eq!(distribution_compute(&ir), [compute]);
    }
}

#[test]
fn an_optimized_pattern_reads_its_extent_and_symmetric_distribution() {
    // Fusion translates the Extent copies by 0, 10 and 20 mm, and the
    // symmetric copies by -10, 0 and +10 mm.
    let extent = decoded(include_bytes!(
        "../../../../corpus/f3d/optimized_extent_pattern.f3d"
    ));
    let pattern = linear_pattern(&extent, "R-Pattern1");
    let first = run(&extent, pattern, "first");
    assert_eq!(first.direction, X);
    assert_eq!(first.pitch, 10.0);
    assert_eq!(first.count, 3);
    assert!(!first.symmetric);
    assert_eq!(distribution_compute(&extent), [0]);

    let symmetric = decoded(include_bytes!(
        "../../../../corpus/f3d/optimized_symmetric_pattern.f3d"
    ));
    let pattern = linear_pattern(&symmetric, "R-Pattern1");
    let first = run(&symmetric, pattern, "first");
    assert_eq!(first.pitch, 10.0);
    assert_eq!(first.count, 3);
    assert!(first.symmetric);
    assert_eq!(distribution_symmetry(&symmetric), [true]);
    assert_eq!(distribution_compute(&symmetric), [0]);
}

#[test]
fn a_symmetric_extent_direction_spaces_its_copies_by_the_extent_on_each_side() {
    // Fusion translates the symmetric Extent copies by -20, 0 and +20 mm.
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/optimized_symmetric_extent_pattern.f3d"
    ));
    let pattern = linear_pattern(&ir, "R-Pattern1");
    let first = run(&ir, pattern, "first");
    assert_eq!(first.direction, X);
    assert_eq!(first.pitch, 20.0);
    assert_eq!(first.count, 3);
    assert!(first.symmetric);
    assert_eq!(distribution_symmetry(&ir), [true]);
}

#[test]
fn a_pattern_of_a_cut_through_two_bodies_reads_its_distribution() {
    // Fusion translates the copies by 0, 10 and 20 mm along Y.
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/two_target_pattern.f3d"
    ));
    let pattern = linear_pattern(&ir, "R-Pattern1");
    let first = run(&ir, pattern, "first");
    assert_eq!(first.direction, Y);
    assert_eq!(first.pitch, 10.0);
    assert_eq!(first.count, 3);
    assert_eq!(distribution_compute(&ir), [2]);
}

#[test]
fn each_direction_of_a_rectangular_pattern_reads_its_own_symmetric_byte() {
    // Fusion repeats one slot along +x at 5 mm and along +y at 10 mm. A
    // symmetric direction of count 3 places one copy on each side of the seed;
    // count 4 places two copies along +y and one against it.
    let files: [(&[u8], u32, u32, bool, bool); 4] = [
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_dir1only.f3d"),
            3,
            3,
            true,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_dir2only.f3d"),
            3,
            3,
            false,
            true,
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_both.f3d"),
            3,
            3,
            true,
            true,
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q4_dir2only.f3d"),
            2,
            4,
            false,
            true,
        ),
    ];
    for (bytes, count, second_count, symmetric, second_symmetric) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "R-Pattern1");
        let first = run(&ir, pattern, "first");
        assert_eq!(first.direction, X);
        assert_eq!(first.pitch, 5.0);
        assert_eq!(first.count, count);
        assert_eq!(first.symmetric, symmetric, "{pattern}");
        let second = run(&ir, pattern, "second");
        assert_eq!(second.direction, Y);
        assert_eq!(second.pitch, 10.0);
        assert_eq!(second.count, second_count);
        assert_eq!(second.symmetric, second_symmetric, "{pattern}");
    }
}

#[test]
fn a_direction_two_without_a_picked_entity_reads_from_the_payload() {
    use crate::loss::F3dLossCode;
    // Fusion places six holes 10 mm apart over a 50 mm extent, along -y in the
    // first save and along +y in the second. Direction one has quantity 1 in
    // the first save, and quantity 3 at zero distance in the second.
    let files: [(&'static [u8], u32, [f64; 3]); 2] = [
        (
            include_bytes!("../../../../corpus/f3d/pattern_unpicked_direction_two.f3d"),
            1,
            [0.0, -1.0, 0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/pattern_zero_distance_direction_one.f3d"),
            3,
            [0.0, 1.0, 0.0],
        ),
    ];
    for (bytes, first_count, second_direction) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "Pat");
        let first = run(&ir, pattern, "first");
        assert_eq!(first.direction, X);
        assert_eq!((first.count, first.pitch), (first_count, 0.0));
        let second = run(&ir, pattern, "second");
        assert_eq!(second.direction, Some(second_direction));
        assert_eq!((second.count, second.pitch), (6, 10.0));
        assert!(!second.symmetric);
        let spacing = &pattern["layout"]["value"]["second"]["run"]["spacing"];
        assert_eq!(spacing["kind"], "span", "{pattern}");
        assert!(super::corpus_decode(bytes)
            .report()
            .losses
            .iter()
            .all(|loss| loss.code
                != F3dLossCode::FeatureRectangularPatternDistanceFormAssumed.kind()));
    }
}

/// The Design `BulkStream.dat` member of a Fusion archive, which Fusion
/// stores with Zstandard.
fn design_bulk_stream(bytes: &[u8]) -> Vec<u8> {
    const NAME: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("archive");
    let index = archive.index_for_name(NAME).expect("Design BulkStream");
    assert!(crate::zip_write::is_zstd_member(&mut archive, index).expect("method"));
    let mut member = archive.by_index_raw(index).expect("raw member");
    let session = cadmpeg_core::decode::test_support::desktop_decode_context();
    session
        .charge_input(
            cadmpeg_core::decode::u64_from_index(bytes.len()),
            "the archive",
        )
        .expect("the archive fits the session");
    crate::zip_write::expand_member(&session, &mut member, NAME, true).expect("expand BulkStream")
}

#[test]
fn the_payload_stores_the_symmetric_byte_of_direction_two_after_that_of_direction_one() {
    use crate::layout::rectangular_pattern_payload_prefix as prefix;
    let files: [(&[u8], [u8; 2]); 4] = [
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_dir1only.f3d"),
            [1, 0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_dir2only.f3d"),
            [0, 1],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q3_both.f3d"),
            [1, 1],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_q4_dir2only.f3d"),
            [0, 1],
        ),
    ];
    for (bytes, symmetric) in files {
        let ir = decoded(bytes);
        let stream = design_bulk_stream(bytes);
        let [distribution] = ir["native"]["f3d"]["design_parameter_scopes"]
            .as_array()
            .expect("scopes")
            .iter()
            .filter_map(|scope| {
                scope["rectangular_pattern_construction"]["distribution"].as_object()
            })
            .collect::<Vec<_>>()[..]
        else {
            panic!("one distribution block");
        };
        let offset = |field: &str| {
            usize::try_from(distribution[field]["offset"].as_u64().expect("offset")).unwrap()
        };
        let start = offset("symmetric") - prefix::SYMMETRIC;
        assert_eq!(offset("symmetric_two"), start + prefix::SYMMETRIC_TWO);
        assert_eq!(
            stream[start + prefix::SENTINEL..start + prefix::SENTINEL + 4],
            [0xff; 4]
        );
        assert_eq!(
            [
                stream[start + prefix::SYMMETRIC],
                stream[start + prefix::SYMMETRIC_TWO]
            ],
            symmetric
        );
        // Distance type 0: each distance owner is the adjacent spacing.
        assert_eq!(stream[offset("total_extent")], 0);
    }
}

/// The offsets along one direction of a linear layout, from the seed. A
/// symmetric direction has half of its count, rounded down, along the
/// direction, and the rest of its copies against it.
fn offsets(run: &Run) -> Vec<[f64; 3]> {
    let unit = match run.direction {
        Some(unit) => unit,
        None => {
            assert_eq!(run.count, 1, "a direction with copies resolves");
            [0.0; 3]
        }
    };
    let count = i32::try_from(run.count).expect("count");
    let first = if run.symmetric { -((count - 1) / 2) } else { 0 };
    (first..first + count)
        .map(|step| unit.map(|component| component * run.pitch * f64::from(step)))
        .collect()
}

#[test]
fn a_symmetric_extent_direction_places_its_copies_where_fusion_does() {
    // Fusion API readback of each copy's translation, in mm. The plate slot is
    // patterned with distance type Extent 20 mm along +x, +y, or both, or
    // with Extent -20 mm along x.
    const EPS_POSITION_MM: f64 = 1.0e-9;
    let third = 20.0 / 3.0;
    let files: [(&[u8], Vec<f64>, Vec<f64>); 8] = [
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q2.f3d"),
            vec![0.0, 20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q4.f3d"),
            vec![-10.0, 0.0, 10.0, 20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q6.f3d"),
            vec![-2.0 * third, -third, 0.0, third, 2.0 * third, 20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q7.f3d"),
            vec![-20.0, -2.0 * third, -third, 0.0, third, 2.0 * third, 20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q8.f3d"),
            vec![-15.0, -10.0, -5.0, 0.0, 5.0, 10.0, 15.0, 20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q4_negative.f3d"),
            vec![10.0, 0.0, -10.0, -20.0],
            vec![0.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q5_dir2only.f3d"),
            vec![0.0],
            vec![-20.0, -10.0, 0.0, 10.0, 20.0],
        ),
        (
            include_bytes!("../../../../corpus/f3d/sym_extent_q4x5.f3d"),
            vec![-10.0, 0.0, 10.0, 20.0],
            vec![-20.0, -10.0, 0.0, 10.0, 20.0],
        ),
    ];
    for (bytes, xs, ys) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "R-Pattern1");
        let first = run(&ir, pattern, "first");
        let first = offsets(&first);
        let second = offsets(&run(&ir, pattern, "second"));
        let mut positions = first
            .iter()
            .flat_map(|u| second.iter().map(move |v| [u[0] + v[0], u[1] + v[1]]))
            .collect::<Vec<_>>();
        let mut expected = xs
            .iter()
            .flat_map(|x| ys.iter().map(move |y| [*x, *y]))
            .collect::<Vec<_>>();
        for list in [&mut positions, &mut expected] {
            list.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        }
        assert_eq!(positions.len(), expected.len(), "{pattern}");
        for (position, expected) in positions.iter().zip(&expected) {
            assert!(
                (position[0] - expected[0]).abs() < EPS_POSITION_MM
                    && (position[1] - expected[1]).abs() < EPS_POSITION_MM,
                "{position:?} {expected:?} {pattern}"
            );
        }
    }
}

#[test]
fn a_negative_symmetric_extent_reverses_the_direction_and_its_extra_instance() {
    // Fusion places the four copies at x = 10, 0, -10 and -20 mm: the
    // signed-distance side holds the extra instance.
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/sym_extent_q4_negative.f3d"
    ));
    let pattern = linear_pattern(&ir, "R-Pattern1");
    let first = run(&ir, pattern, "first");
    assert_eq!(first.direction, Some([-1.0, 0.0, 0.0]));
    assert_eq!(first.pitch, 10.0);
    assert_eq!(first.count, 4);
    assert!(first.symmetric);
}

#[test]
fn a_rectangular_feature_pattern_keeps_its_direction_in_the_v11_record() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/optimized_extent_pattern.f3d"
    ));
    let features = ir["design"]["features"].as_array().expect("v11 features");
    let feature = features
        .iter()
        .find(|feature| feature["name"] == "R-Pattern1")
        .expect("rectangular pattern");
    let operation = &feature["definition"]["operation"];
    assert_eq!(operation["kind"], "pattern");
    let layout = &operation["value"]["layout"];
    assert_eq!(layout["kind"], "linear");
    let run = &layout["value"]["first"];
    assert_eq!(
        run["direction"]["resolved"],
        json!({"x": 1.0, "y": 0.0, "z": 0.0})
    );
    assert_eq!(run["run"]["spacing"]["kind"], "span");
    let dimensions = &run["run"]["spacing"]["value"];
    let parameters = ir["design"]["parameters"].as_array().expect("parameters");
    for (field, kind, value) in [
        ("count", "integer", json!(3)),
        ("span", "number", json!(20.0)),
    ] {
        let dimension = &dimensions[field];
        assert_eq!(dimension["kind"], "parameter");
        let parameter = parameters
            .iter()
            .find(|parameter| parameter["id"] == dimension["value"])
            .expect("bound parameter");
        assert_eq!(parameter["owner"]["value"], feature["id"]);
        assert_eq!(parameter["value"]["kind"], kind);
        assert_eq!(parameter["value"]["value"], value);
    }
    let mut centers = ir["geometry"]["surfaces"]
        .as_array()
        .expect("final surfaces")
        .iter()
        .filter_map(|surface| {
            let geometry = &surface["geometry"]["value"];
            (geometry["kind"] == "cylinder").then(|| {
                let origin = &geometry["origin"];
                [origin["x"].as_f64().unwrap(), origin["y"].as_f64().unwrap()]
            })
        })
        .collect::<Vec<_>>();
    centers.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(centers.len(), 3);
    for (center, expected_x) in centers.iter().zip([10.0, 20.0, 30.0]) {
        assert!((center[0] - expected_x).abs() < EPS_HOLE_POSITION_MM);
        assert!((center[1] - 20.0).abs() < EPS_HOLE_POSITION_MM);
    }
}

#[test]
fn an_unproved_body_seed_keeps_its_native_record_and_final_geometry() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/symmetric_pattern_body.f3d"
    ));
    assert_eq!(result.ir().geometry.bodies.len(), 5);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("R-Pattern1"))
        .expect("body pattern feature");
    let cadmpeg_ir::design::feature::FeatureOperation::Pattern(pattern) =
        &feature.definition.operation
    else {
        panic!("typed body pattern");
    };
    let cadmpeg_ir::design::ops::body::PatternSeeds::Bodies { bodies, join } = &pattern.seeds
    else {
        panic!("body seeds");
    };
    assert_eq!(*join, None);
    let cadmpeg_ir::design::selection::Picks::Named(picks) = &bodies.picks else {
        panic!("native body seed");
    };
    assert!(picks.as_slice()[0].native.is_some());
    assert!(feature.native_ref.is_some());
    assert!(feature.unstated.is_none());
}

#[test]
fn suppressed_instances_are_omitted_from_the_pattern() {
    // Positions 1 and 3 of five along X, and one position of a 3 by 3 grid,
    // are suppressed.
    let files: [(&[u8], u32, u32, serde_json::Value); 3] = [
        (
            include_bytes!("../../../../corpus/f3d/suppressed_two_instances.f3d"),
            5,
            1,
            json!([[1, 0], [3, 0]]),
        ),
        (
            include_bytes!("../../../../corpus/f3d/suppressed_grid_middle.f3d"),
            3,
            3,
            json!([[1, 1]]),
        ),
        (
            include_bytes!("../../../../corpus/f3d/suppressed_grid_corner.f3d"),
            3,
            3,
            json!([[2, 2]]),
        ),
    ];
    for (bytes, count, second, omitted) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "R-Pattern1");
        let first = run(&ir, pattern, "first");
        assert!((first.pitch - 6.0).abs() < 1e-9, "{pattern}");
        assert_eq!(first.count, count);
        assert_eq!(run(&ir, pattern, "second").count, second);
        assert_eq!(json!(skipped(pattern)), omitted);
    }
}

/// A save, then the direction, count and symmetric byte of each of its two
/// directions, and its skipped grid positions.
type SymmetricSuppression = (
    &'static [u8],
    (Option<[f64; 3]>, u32, bool),
    (Option<[f64; 3]>, u32, bool),
    serde_json::Value,
);

#[test]
fn suppressed_instances_of_symmetric_directions_have_signed_grid_positions() {
    // The positions of a symmetric direction are positive along it and
    // negative against it.
    let files: [SymmetricSuppression; 4] = [
        (
            include_bytes!("../../../../corpus/f3d/suppressed_symmetric_even.f3d"),
            (X, 4, true),
            (None, 1, false),
            json!([[1, 0], [-1, 0]]),
        ),
        (
            include_bytes!("../../../../corpus/f3d/suppressed_symmetric_direction_two.f3d"),
            (X, 3, false),
            (Y, 3, true),
            json!([[0, 1], [1, -1]]),
        ),
        (
            include_bytes!("../../../../corpus/f3d/suppressed_symmetric_both.f3d"),
            (X, 3, true),
            (Y, 3, true),
            json!([[1, 1], [-1, -1]]),
        ),
        (
            include_bytes!("../../../../corpus/f3d/suppressed_direction_two_only.f3d"),
            (None, 1, false),
            (Y, 4, false),
            json!([[0, 1], [0, 3]]),
        ),
    ];
    for (bytes, first, second, omitted) in files {
        let ir = decoded(bytes);
        let pattern = linear_pattern(&ir, "R-Pattern1");
        for (key, expected) in [("first", first), ("second", second)] {
            let run = run(&ir, pattern, key);
            assert_eq!(
                (run.direction, run.count, run.symmetric),
                expected,
                "{pattern}"
            );
        }
        assert_eq!(json!(skipped(pattern)), omitted, "{pattern}");
    }
}

#[test]
fn a_zero_distance_second_direction_states_no_coincident_instances() {
    // Direction two stores count 3 at distance 0: its instances repeat the
    // direction-one copies in place.
    let files: [(&[u8], &str, u32, f64); 4] = [
        (
            include_bytes!("../../../../corpus/f3d/strip_cut.f3d"),
            "R-Pattern1",
            6,
            3.0,
        ),
        (
            include_bytes!("../../../../corpus/f3d/compute_adjust.f3d"),
            "Groove pattern",
            5,
            2.0,
        ),
        (
            include_bytes!("../../../../corpus/f3d/compute_optimized.f3d"),
            "Groove pattern",
            5,
            2.0,
        ),
        (
            include_bytes!("../../../../corpus/f3d/compute_identical.f3d"),
            "Groove pattern",
            5,
            2.0,
        ),
    ];
    for (bytes, name, count, spacing) in files {
        let result = super::corpus_decode(bytes);
        let ir = wire(result.ir());
        let constructions: Vec<_> = ir["native"]["f3d"]["design_parameter_scopes"]
            .as_array()
            .expect("scopes")
            .iter()
            .map(|scope| &scope["rectangular_pattern_construction"])
            .filter(|construction| !construction.is_null())
            .collect();
        let [construction] = constructions.as_slice() else {
            panic!("one rectangular pattern construction: {constructions:?}");
        };
        assert_eq!(construction["u_count"], count);
        assert_eq!(construction["v_count"], 3);
        assert_eq!(construction["v_extent"], 0.0);
        let pattern = linear_pattern(&ir, name);
        let first = run(&ir, pattern, "first");
        assert_eq!(first.count, count);
        assert!((first.pitch - spacing).abs() < 1e-9);
        let second = run(&ir, pattern, "second");
        assert_eq!((second.count, second.pitch), (3, 0.0), "{pattern}");
    }
}

#[test]
fn pattern_intervals_leave_no_unowned_body_history() {
    let files: [&[u8]; 6] = [
        include_bytes!("../../../../corpus/f3d/two_target_pattern.f3d"),
        include_bytes!("../../../../corpus/f3d/sym_q3_both.f3d"),
        include_bytes!("../../../../corpus/f3d/sym_q3_dir2only.f3d"),
        include_bytes!("../../../../corpus/f3d/sym_q4_dir2only.f3d"),
        include_bytes!("../../../../corpus/f3d/sym_q3_dir1only.f3d"),
        include_bytes!("../../../../corpus/f3d/strip_cut.f3d"),
    ];
    for bytes in files {
        let decoded = super::corpus_decode(bytes);
        for loss in &decoded.report().losses {
            assert!(
                !matches!(
                    loss.code.to_string().as_str(),
                    "f3d/feature.body-history-incomplete"
                        | "f3d/feature.body-history-owner-unresolved"
                ),
                "{loss:?}"
            );
        }
    }
}
