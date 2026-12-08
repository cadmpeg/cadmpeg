// SPDX-License-Identifier: Apache-2.0

#[test]
fn a_payload_seed_kind_or_body_reference_that_disagrees_with_the_seeds_conflicts() {
    use crate::design::feature_project::pattern_seeds::{
        payload_conflicts, BODY_SEED, FACE_SEED, FEATURE_SEED,
    };
    use crate::records::{
        feature::patterns::DesignRectangularPatternDistribution, identity::Located,
    };

    let distribution =
        |seed_kind: u32, bodies: u32, untyped: u32| DesignRectangularPatternDistribution {
            record_index: 40,
            symmetric: Located {
                value: false,
                offset: 109,
            },
            symmetric_two: Located {
                value: false,
                offset: 110,
            },
            total_extent: Located {
                value: false,
                offset: 158,
            },
            compute_option: Located {
                value: 1,
                offset: 146,
            },
            seed_kind: Located {
                value: seed_kind,
                offset: 150,
            },
            body_references: Located {
                value: bodies,
                offset: 134,
            },
            untyped_body_references: untyped,
            suppressed: Located {
                value: Vec::new(),
                offset: 170,
            },
        };
    let faces = Some(FACE_SEED);
    let bodies = Some(BODY_SEED);
    let features = Some(FEATURE_SEED);
    let conflict = |seeds: Option<u32>, distribution: &DesignRectangularPatternDistribution| {
        payload_conflicts(distribution, seeds).is_some()
    };
    // Agreeing words conflict with nothing; a feature seed can store body references.
    assert!(!conflict(faces, &distribution(0, 0, 0)));
    assert!(!conflict(features, &distribution(1, 2, 0)));
    assert!(!conflict(features, &distribution(1, 0, 0)));
    assert!(!conflict(bodies, &distribution(2, 0, 0)));
    // A seed kind that names another kind of seed.
    assert!(conflict(faces, &distribution(1, 0, 0)));
    assert!(conflict(bodies, &distribution(0, 0, 0)));
    // Body references with a face or body seed.
    assert!(conflict(faces, &distribution(0, 1, 0)));
    assert!(conflict(bodies, &distribution(2, 1, 0)));
    // A body reference that names no body browser node.
    assert!(conflict(features, &distribution(1, 2, 1)));
    // Unresolved seeds settle no seed kind.
    assert!(!conflict(None, &distribution(1, 0, 0)));
    let text = payload_conflicts(&distribution(1, 1, 0), faces).unwrap();
    assert!(text.contains("seed kind 1 at byte 150 where its seeds are faces"));
    assert!(text.contains("1 body references at byte 134 with a face or body seed"));
    // Block-internal words conflict without resolved seeds.
    assert!(conflict(None, &distribution(3, 0, 0)));
    assert!(conflict(None, &distribution(0, 1, 0)));
    assert!(conflict(None, &distribution(2, 1, 0)));
    assert!(conflict(None, &distribution(1, 1, 1)));
    assert!(!conflict(None, &distribution(1, 1, 0)));
    let text = payload_conflicts(&distribution(3, 0, 0), None).unwrap();
    assert!(text.contains("seed kind 3 at byte 150, above the last seed kind 2"));
}
