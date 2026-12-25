// SPDX-License-Identifier: Apache-2.0
use super::*;

const STREAM: &str = "f3d:Design1/BulkStream.dat";

fn ground_results(lines: &[[[f64; 2]; 2]]) -> SolvedResults {
    use crate::design::sketches::{SketchFrame, SketchGeometry};
    use cadmpeg_ir::math::{Point2, Vector3};
    let frame = SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let curves = lines
        .iter()
        .map(|[start, end]| {
            SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                .unwrap()
        })
        .collect::<Vec<_>>();
    SolvedResults::new(&frame, &curves).unwrap()
}

const ALONG_X: [[f64; 2]; 2] = [[0.0, 0.0], [10.0, 0.0]];
const ALONG_Y: [[f64; 2]; 2] = [[0.0, 0.0], [0.0, 10.0]];

#[test]
fn solved_results_select_an_edge_that_the_references_leave_open() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut topology = placed_box_corner();
    let mut tags = topology.persistent_subentity_tags.to_vec();
    tags.push(tag(AsmHistoricalEntityKind::Edge, 100, "6", 700));
    tags.push(tag(AsmHistoricalEntityKind::Edge, 102, "6", 700));
    tags.extend([10, 20, 30].map(|face| tag(AsmHistoricalEntityKind::Face, face, "5", 600)));
    topology.persistent_subentity_tags = tags.into();
    let mut caches = SketchDerivationCaches::default();
    let mut pick = |references: &mut Vec<DesignRecipeReference>, line| {
        assert_eq!(
            resolve_edge_source(&ctx, references, &[], &topology, &mut caches).unwrap(),
            None
        );
        edge_from_results(&ground_results(&[line]), references, &topology, &mut caches)
    };

    let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    // Edge 101 also bounds face 30, which no reference names.
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

    let mut faces = vec![recipe_ref("5", 600, 10), recipe_ref("1", 500, 20)];
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::One(101));

    // The third reference names edges 100 and 102.
    faces.push(recipe_ref("6", 700, 30));
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

    // A face that is not live is not compared.
    topology.faces.retain(|face| *face != 20);
    let mut caches = SketchDerivationCaches::default();
    assert_eq!(
        edge_from_results(&ground_results(&[ALONG_X]), &faces, &topology, &mut caches),
        ResultPick::NoMatch
    );
}

#[test]
fn solved_results_select_a_face_that_the_references_leave_open() {
    let topology = placed_box_corner();
    let mut caches = SketchDerivationCaches::default();
    let mut references = vec![recipe_ref("9", 600, 10)];
    for reference in &mut references {
        bind_historical_recipe_reference_candidates(
            reference,
            &topology,
            &mut caches.recipe_topologies,
        )
        .unwrap();
    }
    let results = ground_results(&[ALONG_X, ALONG_Y]);
    assert_eq!(
        face_from_results(&results, &references, &topology, &mut caches),
        ResultPick::One(10)
    );
}

fn hit(slot: i64) -> SourceHit {
    SourceHit {
        history_index: 0,
        entity_kind: SketchDerivationEntityKind::Face,
        state_id: 1,
        slot,
        every_name: false,
    }
}

fn sketch_placement() -> DesignSketchPlacement {
    use crate::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:placement#0"),
        scope_record_index: Some(20),
        entity_id: "Sketch_42".to_owned().try_into().unwrap(),
        visibility: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 1,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
    }
}

fn sketch_line(record_index: u32, height: f64) -> SketchCurveIdentity {
    use crate::records::sketch_geometry::SketchCurveGeometry;
    use cadmpeg_ir::math::Vector3;
    SketchCurveIdentity {
        id: format!("{STREAM}:curve#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, 0.0, height),
                Point3::new(10.0, 0.0, height),
                Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(false),
    }
}

fn sketch_derivation(projected: bool, kind: u32, results: &[Option<u32>]) -> SketchDerivation {
    SketchDerivation {
        id: format!("{STREAM}:sketch-derivation#0"),
        record_index: 5,
        byte_offset: 0,
        version: 1,
        projected,
        kind,
        sketch_reference: 20,
        source_reference: 6,
        results: results.to_vec(),
        resolved_source: None,
        resolved_sketch_source: None,
        sibling_candidates: Vec::new(),
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
    }
}

/// Whether a derivation gives solved results to compare. Record 30 is a
/// line on the sketch plane, record 31 a line off it, record 32 a line of
/// another sketch, record 33 two lines, record 40 a point, and record 41 a
/// point of another sketch.
fn gives_results(derivation: &SketchDerivation, placements: &[DesignSketchPlacement]) -> bool {
    solved(derivation, placements, &BTreeSet::new()).is_some()
}

fn solved(
    derivation: &SketchDerivation,
    placements: &[DesignSketchPlacement],
    foot_origin: &BTreeSet<String>,
) -> Option<SolvedResults> {
    let curves = [
        sketch_line(30, 5.0e-7),
        sketch_line(31, 4.0),
        SketchCurveIdentity {
            owner_reference: Some(43),
            ..sketch_line(32, 0.0)
        },
        sketch_line(33, 0.0),
        SketchCurveIdentity {
            id: format!("{STREAM}:curve#second-33"),
            ..sketch_line(33, 0.0)
        },
    ];
    let scope_histories = HashMap::new();
    let mut records = ResultRecords::new(&SourceResolutionInputs {
        scopes: &[],
        timelines: &[],
        headers: &[],
        recipes: &[],
        histories: &[],
        scope_histories: &scope_histories,
        sketch_points: &[],
        sketch_curves: &curves,
        sketch_placements: placements,
        foot_origins: foot_origin,
        linear_tolerance: 1.0e-6,
    });
    records.points.insert((STREAM, 40), Some(42));
    records.points.insert((STREAM, 41), Some(43));
    records.of(STREAM, derivation).unwrap()
}

#[test]
fn only_a_projection_onto_the_sketch_plane_gives_solved_results() {
    let placements = [sketch_placement()];
    for (projected, kind, expected) in [
        (true, 1, true),
        (true, 3, true),
        (true, 2, false),
        (true, 4, false),
        (false, 1, false),
        (false, 3, false),
    ] {
        let derivation = sketch_derivation(projected, kind, &[Some(30)]);
        assert_eq!(
            gives_results(&derivation, &placements),
            expected,
            "projected {projected}, kind {kind}"
        );
    }
}

#[test]
fn a_result_that_is_no_point_or_planar_curve_gives_no_solved_results() {
    let placements = [sketch_placement()];
    let gives =
        |results: &[Option<u32>]| gives_results(&sketch_derivation(true, 1, results), &placements);
    assert!(gives(&[Some(30), None, Some(40)]));
    assert!(!gives(&[Some(30), Some(31)]));
    assert!(!gives(&[Some(30), Some(99)]));
    assert!(!gives(&[Some(40)]));
    assert!(!gives(&[Some(32)]));
    assert!(!gives(&[Some(33)]));
    assert!(!gives(&[Some(30), Some(41)]));
}

#[test]
fn a_sketch_without_one_placement_gives_no_solved_results() {
    let derivation = sketch_derivation(true, 1, &[Some(30)]);
    assert!(!gives_results(&derivation, &[]));
    let second = DesignSketchPlacement {
        id: format!("{STREAM}:placement#1"),
        ..sketch_placement()
    };
    assert!(!gives_results(&derivation, &[sketch_placement(), second]));
}

#[test]
fn a_placement_at_the_foot_of_the_origin_gives_results_from_that_foot() {
    use crate::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
    let matrix = [
        [1.0, 0.0, 0.0, 7.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let form = DesignSketchFrameForm::ScopeLegacy305(matrix.try_into().unwrap());
    let placement = DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, form).unwrap(),
        ..sketch_placement()
    };
    let foot = BTreeSet::from([placement.id.clone()]);
    let placements = [placement];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let topology = placed_box_corner();
    let pick = |foot_origin: &BTreeSet<String>| {
        let derivation = sketch_derivation(true, 1, &[Some(30)]);
        let results = solved(&derivation, &placements, foot_origin).unwrap();
        let mut caches = SketchDerivationCaches::default();
        let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
        resolve_edge_source(&ctx, &mut faces, &[], &topology, &mut caches).unwrap();
        edge_from_results(&results, &faces, &topology, &mut caches)
    };
    assert_eq!(pick(&foot), ResultPick::One(100));
    assert_eq!(pick(&BTreeSet::new()), ResultPick::NoMatch);
}

#[test]
fn a_state_that_is_not_read_leaves_an_assumed_source_open() {
    let read = || vec![Some(Finding::Assumed(hit(10))), None];
    assert_eq!(
        choose_source(state_findings(read(), Some(2)), None),
        SourceChoice::Assumed(hit(10))
    );
    for states in [Some(3), None] {
        assert_eq!(
            choose_source(state_findings(read(), states), None),
            SourceChoice::Native
        );
        assert_eq!(
            choose_source(
                state_findings(vec![Some(Finding::Stated(hit(20)))], states),
                None
            ),
            SourceChoice::Stated(hit(20))
        );
    }
}

#[test]
fn only_a_stated_source_of_the_primary_state_ends_the_search() {
    assert!(reads_siblings(None));
    assert!(reads_siblings(Some(&Ok(None))));
    assert!(reads_siblings(Some(&Ok(Some(Finding::Open)))));
    assert!(reads_siblings(Some(&Ok(Some(Finding::Assumed(hit(10)))))));
    assert!(!reads_siblings(Some(&Ok(Some(Finding::Stated(hit(10)))))));
}

#[test]
fn a_recipe_search_past_its_limit_leaves_the_source_open() {
    let kind = SketchDerivationEntityKind::Face;
    for pick in [ResultPick::One(10), ResultPick::NoMatch, ResultPick::Open] {
        assert_eq!(picked(pick, true, kind), Some(Finding::Open));
    }
    assert_eq!(
        picked(ResultPick::One(10), false, kind),
        Some(Finding::Assumed(SourceEntity::new(kind, 10)))
    );
    assert_eq!(picked(ResultPick::NoMatch, false, kind), None);
}

#[test]
fn a_stated_source_comes_before_a_source_from_the_solved_results() {
    for other in [Finding::Assumed(hit(10)), Finding::Open] {
        assert_eq!(
            choose_source(vec![other, Finding::Stated(hit(20))], None),
            SourceChoice::Stated(hit(20))
        );
    }
}

#[test]
fn several_stated_sources_stay_candidates_beside_an_assumed_source() {
    let entering = SourceHit {
        history_index: 4,
        ..hit(30)
    };
    let findings = || {
        vec![
            Finding::Assumed(hit(10)),
            Finding::Stated(hit(20)),
            Finding::Stated(entering),
        ]
    };
    assert_eq!(
        choose_source(findings(), None),
        SourceChoice::Candidates(vec![hit(20), entering])
    );
    assert_eq!(
        choose_source(findings(), Some(4)),
        SourceChoice::Stated(entering)
    );
}

#[test]
fn solved_results_that_settle_no_history_alone_give_no_source() {
    assert_eq!(
        choose_source(vec![Finding::Assumed(hit(10))], None),
        SourceChoice::Assumed(hit(10))
    );
    for other in [Finding::Assumed(hit(20)), Finding::Open] {
        assert_eq!(
            choose_source(vec![Finding::Assumed(hit(10)), other], None),
            SourceChoice::Native
        );
    }
    assert_eq!(choose_source(Vec::new(), None), SourceChoice::Native);
}

/// The locators of a selection whose one locator record has `len` bytes
/// and names an operation table with the occurrence path `path`.
fn locators(len: usize, path: Option<&[u32]>, auxiliary: &[u32]) -> Option<OccurrenceLocators> {
    let types = vec![
        (LOCATOR_TYPE_GUID.to_owned(), 3),
        (crate::xref::operation_pose::TYPE_GUID.to_owned(), 4),
    ];
    let mut bytes = Vec::new();
    write_header(&mut bytes, "256", 500);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&999_u64.to_le_bytes());
    bytes.resize(len - 28, 0);
    write_local_ref(&mut bytes, 200);
    write_local_ref(&mut bytes, 777);
    bytes.extend_from_slice(&[0; 6]);
    assert_eq!(bytes.len(), len);
    if let Some(path) = path {
        let count = u32::try_from(path.len()).unwrap().to_le_bytes();
        write_header(&mut bytes, "257", 999);
        // The high half of the record index, an empty name, the zero run,
        // and no dependency.
        bytes.extend_from_slice(&[0; 18]);
        bytes.extend_from_slice(&count);
        for occurrence in path {
            write_local_ref(&mut bytes, *occurrence);
        }
        bytes.push(2);
        bytes.extend_from_slice(&count);
        bytes.resize(bytes.len() + 4 * path.len(), 0);
        write_local_ref(&mut bytes, 700);
    }
    let auxiliary = auxiliary
        .iter()
        .map(|record| crate::records::identity::Located {
            value: *record,
            offset: 0,
        })
        .collect::<Vec<_>>();
    let index = Arc::new(IndexedRecordOffsets::build(&bytes));
    crate::test_support::zip_fixture::with_scan(
        include_bytes!("../../../../../../corpus/f3d/1WireRGBWController.f3d"),
        |scan| {
            compact_aux_occurrence_records(
                AuxLocatorContext {
                    scan,
                    entry_name: "",
                    bytes: &bytes,
                    stream: STREAM,
                    expected_scope_record_index: 200,
                },
                &auxiliary,
                &mut HashMap::from([(STREAM, Some(index))]),
                &mut HashMap::from([(STREAM, Some(types))]),
            )
        },
    )
}

#[test]
fn solved_results_need_one_occurrence_from_each_locator() {
    let found = |occurrences: &[u32], complete| {
        Some(OccurrenceLocators {
            occurrences: occurrences.to_vec(),
            complete,
        })
    };
    for (len, path, auxiliary, expected, placed) in [
        (62, None, &[][..], found(&[], true), true),
        (62, Some(&[300][..]), &[500], found(&[300], true), true),
        (62, Some(&[300, 301]), &[500], found(&[], false), false),
        (62, None, &[500], found(&[], false), false),
        // A locator with a transform.
        (190, Some(&[300]), &[500], None, false),
    ] {
        let read = locators(len, path, auxiliary);
        assert_eq!(read, expected, "{len} {path:?}");
        let results = placed_results(Some(ground_results(&[ALONG_X])), read.as_ref());
        assert_eq!(results.is_some(), placed, "{len} {path:?}");
    }
}
