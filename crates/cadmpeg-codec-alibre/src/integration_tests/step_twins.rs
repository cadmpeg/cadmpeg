// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::*;

// STEP exports round coordinates and approximate spline carriers independently.
const VOLUME_RELATIVE_TOLERANCE: f64 = 1.0e-3;
const BOX_ABSOLUTE_TOLERANCE_MM: f64 = 1.0e-5;

/// The surface histogram with each procedural carrier counted as the fitted
/// spline that it caches. A loft face keeps its skinning construction in the
/// Alibre decode, and STEP states only the spline.
fn solved_surface_kinds(body: &BodyMeasures) -> BTreeMap<SurfaceKind, usize> {
    let mut kinds = body.surface_kinds().clone();
    if let Some(procedural) = kinds.remove(&SurfaceKind::Procedural) {
        *kinds.entry(SurfaceKind::Nurbs).or_insert(0) += procedural;
    }
    kinds
}

#[test]
fn every_corpus_part_matches_its_step_twin() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let mut pairs: Vec<_> = std::fs::read_dir(&corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("AD_PRT" | "AD_SMP")
            ) && path.with_extension("stp").is_file()
        })
        .collect();
    pairs.sort();
    assert!(!pairs.is_empty(), "corpus contains no part/STEP pairs");
    let mut failures = Vec::new();
    for path in pairs {
        let name = path.file_name().unwrap().to_str().unwrap();
        let comparison = std::panic::catch_unwind(|| {
            let part = decode(&std::fs::read(&path).unwrap());
            let twin = cadmpeg_codec_step::StepCodec::default()
                .decode(
                    &mut Cursor::new(std::fs::read(path.with_extension("stp")).unwrap()),
                    &DecodeOptions::default(),
                )
                .unwrap();
            let part = measured_body(part.ir());
            let twin = measured_body(twin.ir());
            for (format, body) in [("Alibre", &part), ("STEP", &twin)] {
                println!(
                    "{name} {format}: faces={} edges={} surfaces={:?} volume={:?} bbox={:?}",
                    body.faces(),
                    body.edges(),
                    body.surface_kinds(),
                    body.volume(),
                    body.bbox()
                );
            }
            assert_eq!(part.faces(), twin.faces(), "face count");
            assert_eq!(part.edges(), twin.edges(), "edge count");
            assert_eq!(
                solved_surface_kinds(&part),
                solved_surface_kinds(&twin),
                "surface histogram"
            );
            let volume = |body: &BodyMeasures| {
                let value = body
                    .volume()
                    .as_ref()
                    .and_then(Quantity::measured)
                    .expect("volume must be measured");
                (value.value().value.get(), value.numeric_error().get())
            };
            let (actual, actual_error) = volume(&part);
            let (expected, expected_error) = volume(&twin);
            let allowed =
                actual_error + expected_error + VOLUME_RELATIVE_TOLERANCE * expected.abs();
            assert!(
                (actual - expected).abs() <= allowed,
                "volume {actual} versus {expected}; allowance {allowed}"
            );
            let actual = part
                .bbox()
                .measured()
                .expect("Alibre box must be measured");
            let expected = twin.bbox().measured().expect("STEP box must be measured");
            for (a, b) in [
                (&actual.value().min, &expected.value().min),
                (&actual.value().max, &expected.value().max),
            ] {
                for (a, b) in [a.x, a.y, a.z].into_iter().zip([b.x, b.y, b.z]) {
                    assert!(
                        (a - b).abs() <= BOX_ABSOLUTE_TOLERANCE_MM,
                        "box coordinate {a} versus {b}"
                    );
                }
            }
        });
        if comparison.is_err() {
            failures.push(name.to_owned());
        }
    }
    assert!(
        failures.is_empty(),
        "STEP twin disagreements: {failures:?}"
    );
}
