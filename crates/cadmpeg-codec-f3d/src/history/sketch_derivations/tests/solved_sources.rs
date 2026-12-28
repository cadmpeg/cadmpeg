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
        pick_from_results(
            ResultPickKind::Edge,
            &ground_results(&[line]),
            references,
            &topology,
            &mut caches,
        )
    };

    let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

    let mut faces = vec![recipe_ref("5", 600, 10), recipe_ref("1", 500, 20)];
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::One(101));

    faces.push(recipe_ref("6", 700, 30));
    assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
    assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

    topology.faces.retain(|face| *face != 20);
    let mut caches = SketchDerivationCaches::default();
    assert_eq!(
        pick_from_results(
            ResultPickKind::Edge,
            &ground_results(&[ALONG_X]),
            &faces,
            &topology,
            &mut caches,
        ),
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
        pick_from_results(
            ResultPickKind::Face,
            &results,
            &references,
            &topology,
            &mut caches,
        ),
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
    use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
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
    use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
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
        datum_source: None,
        sibling_candidates: Vec::new(),
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
        source_places: None,
    }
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
        naming_spaces: &[],
    });
    records.points.insert(
        (STREAM, 40),
        Some((Some(42), cadmpeg_ir::math::Point2::new(0.0, 0.0))),
    );
    records.points.insert(
        (STREAM, 41),
        Some((Some(43), cadmpeg_ir::math::Point2::new(0.0, 0.0))),
    );
    records
        .of(STREAM, derivation, Transform::identity())
        .unwrap()
}

#[test]
fn a_placement_at_the_foot_of_the_origin_gives_results_from_that_foot() {
    use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
    let matrix = [
        [1.0, 0.0, 0.0, 0.7],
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
        pick_from_results(
            ResultPickKind::Edge,
            &results,
            &faces,
            &topology,
            &mut caches,
        )
    };
    assert_eq!(pick(&foot), ResultPick::One(100));
    assert_eq!(pick(&BTreeSet::new()), ResultPick::NoMatch);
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

const SOURCE: &str = "aaaaaaaa-0000-4000-8000-000000000002";
const SKETCH_COMPONENT: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn limit_place(context: &str, x: f64) -> limit_places::LimitPlace {
    let mut rows =
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY.rows();
    rows[0][3] = x;
    limit_places::LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace {
            keys: vec![context.to_owned().try_into().unwrap()],
            placement: rows.try_into().unwrap(),
        },
    }
}

fn component(context: &str, states: &[(usize, usize)]) -> Option<SourceComponent> {
    let naming_space = DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#20"),
        byte_offset: 0,
        component_record_index: 21,
        context_uuid: SOURCE.to_owned().try_into().unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(
            cadmpeg_f3d_native::records::recipes::DesignComponentBodyContext {
                definition_record_index: 20,
                uuid: SOURCE.to_owned().try_into().unwrap(),
                uuid_offset: 0,
                blob_names: vec!["BREP.b.smbh".to_owned()],
            },
        ),
    };
    let histories = ["a", "b"].map(|blob| {
        super::body_state_with_inserted(
            &format!("f3d:Breps/BREP.{blob}.smbh:asm-history#0"),
            5,
            vec![1],
        )
    });
    let scope_histories = HashMap::new();
    SourceComponent::of(
        LimitPlaces {
            own: limit_place(SKETCH_COMPONENT, 1.0),
            target: limit_place(context, 3.0),
        },
        STREAM,
        &SourceResolutionInputs {
            scopes: &[],
            timelines: &[],
            headers: &[],
            recipes: &[],
            histories: &histories,
            scope_histories: &scope_histories,
            sketch_points: &[],
            sketch_curves: &[],
            sketch_placements: &[],
            foot_origins: &BTreeSet::new(),
            linear_tolerance: 1.0e-6,
            naming_spaces: &[naming_space],
        },
        states,
    )
}

/// f3d.md: the placements `A` of the Sketch and `B` of the source take the
/// solved curves into the component of the source by `inverse(B) * A`.
#[test]
fn the_solved_curves_move_into_the_component_that_the_second_locator_names() {
    let held = component(SOURCE, &[(0, 0), (1, 0)]).expect("the component of the source");
    assert_eq!(held.history_index, 1);
    let origin = held
        .from_sketch
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .unwrap()
        .get();
    assert_eq!((origin.x, origin.y, origin.z), (-20.0, 0.0, 0.0));

    let frame = placement_frame(&sketch_placement(), false).unwrap();
    let moved = moved_frame(&frame, held.from_sketch).unwrap();
    assert!((moved.origin.get().x - frame.origin.get().x + 20.0).abs() < 1.0e-9);
    assert_eq!(moved.normal, frame.normal);
}

#[test]
fn a_component_without_a_state_before_the_sketch_or_without_a_history_is_not_compared() {
    assert!(component(SOURCE, &[(0, 0)]).is_none());
    assert!(component(SKETCH_COMPONENT, &[(0, 0), (1, 0)]).is_none());
}

#[test]
fn the_solved_curves_are_compared_only_in_the_history_of_the_named_component() {
    let job = |component| PreparedDerivationJob {
        derivation_index: 0,
        member_index: 0,
        primary: Some((0, 0)),
        entering: Some(0),
        body_state: None,
        flag: false,
        stored: None,
        siblings: vec![(1, 0)],
        states_known: true,
        compact_occurrence_records: None,
        kind: DerivationJobKind::Body {
            creator_bound: None,
            creator_state: 0,
        },
        results: Some(ground_results(&[ALONG_X])),
        component,
    };
    let compared =
        |job: &PreparedDerivationJob<'_>| [0, 1].map(|index| job.results_in(index).is_some());
    let named = job(component(SOURCE, &[(0, 0), (1, 0)]));
    assert_eq!(compared(&named), [false, true]);
    assert_eq!(compared(&job(None)), [true, true]);

    let at = |history_index| SourceHit {
        history_index,
        ..hit(10)
    };
    assert!(named.places_of(at(1)).is_some());
    assert_eq!(named.places_of(at(0)), None);
}
