// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_measure::value::{BoxKind, Reading};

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

/// The volume of a body and its numeric error. A face whose orientation is
/// unconfirmed leaves the volume unavailable. Its value is still used when the
/// face-sense and loop-winding readings, which are independent, agree.
fn stated_volume(body: &BodyMeasures) -> (f64, f64) {
    let volume = body.volume().as_ref().expect("volume must be stated");
    let unavailable = match volume {
        Quantity::Measured(measured) => {
            return (measured.value().value.get(), measured.numeric_error().get())
        }
        Quantity::Unavailable(unavailable) => unavailable,
    };
    let reading = |wanted: Reading| {
        unavailable
            .candidates()
            .iter()
            .find(|candidate| candidate.reading() == wanted)
            .map(|candidate| {
                (
                    candidate.value().value.get(),
                    candidate.numeric_error().get(),
                )
            })
            .expect("an unconfirmed volume must state both readings")
    };
    let (sense, sense_error) = reading(Reading::FaceSense);
    let (winding, winding_error) = reading(Reading::LoopWinding);
    assert!(
        (sense - winding).abs() <= sense_error + winding_error,
        "face-sense volume {sense} versus loop-winding volume {winding}"
    );
    (sense, sense_error)
}

/// The corners of the tight box a box value states. An enclosing box rests on
/// the control hull of a spline carrier, which differs between the Alibre
/// carrier and the STEP spline, so the tight boundary box states the extent.
fn tight_box(value: &cadmpeg_measure::value::BoxValue) -> ([f64; 3], [f64; 3]) {
    let (min, max) = match (value.kind, &value.boundary) {
        (BoxKind::Tight, _) => (value.min.get(), value.max.get()),
        (BoxKind::Conservative, Some(boundary)) => (boundary.min.get(), boundary.max.get()),
        (BoxKind::Conservative, None) => panic!("an enclosing box needs its boundary box"),
    };
    ([min.x, min.y, min.z], [max.x, max.y, max.z])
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
            let decoded = decode(&std::fs::read(&path).unwrap());
            let twin = cadmpeg_codec_step::StepCodec::default()
                .decode(
                    &mut Cursor::new(std::fs::read(path.with_extension("stp")).unwrap()),
                    &DecodeOptions::default(),
                )
                .unwrap();
            let part = measured_body(decoded.ir());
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
            assert!(
                !part.surface_kinds().contains_key(&SurfaceKind::Unknown),
                "unread surface"
            );
            assert_eq!(
                solved_surface_kinds(&part),
                solved_surface_kinds(&twin),
                "surface histogram"
            );
            let (actual, actual_error) = stated_volume(&part);
            let (expected, expected_error) = stated_volume(&twin);
            let allowed =
                actual_error + expected_error + VOLUME_RELATIVE_TOLERANCE * expected.abs();
            assert!(
                (actual - expected).abs() <= allowed,
                "volume {actual} versus {expected}; allowance {allowed}"
            );
            let actual = part.bbox().measured().expect("Alibre box must be measured");
            let expected = twin.bbox().measured().expect("STEP box must be measured");
            let allowed = actual.numeric_error().get()
                + expected.numeric_error().get()
                + BOX_ABSOLUTE_TOLERANCE_MM;
            let (actual, expected) = (tight_box(actual.value()), tight_box(expected.value()));
            for (a, b) in [(actual.0, expected.0), (actual.1, expected.1)] {
                for (a, b) in a.into_iter().zip(b) {
                    assert!(
                        (a - b).abs() <= allowed,
                        "box coordinate {a} versus {b}; allowance {allowed}"
                    );
                }
            }
        });
        if comparison.is_err() {
            failures.push(name.to_owned());
        }
    }
    assert!(failures.is_empty(), "STEP twin disagreements: {failures:?}");
}
