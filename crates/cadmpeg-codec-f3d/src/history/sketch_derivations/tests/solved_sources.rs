// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::scope_histories::HistoryDraft;
use cadmpeg_f3d_native::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation};
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;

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
    let state = crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
    let topology = state.topology();
    let mut caches = DerivationScratch::default();
    let mut pick = |references: &mut Vec<DesignRecipeReference>, line| {
        assert_eq!(
            resolve_edge_source(&ctx, references, &[], topology, &state, &mut caches).unwrap(),
            None
        );
        pick_from_results(
            ResultPickKind::Edge,
            &ground_results(&[line]),
            references,
            topology,
            &state,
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

    let mut topology = (**topology).clone();
    topology.faces.retain(|face| *face != 20);
    let state = crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
    let mut caches = DerivationScratch::default();
    assert_eq!(
        pick_from_results(
            ResultPickKind::Edge,
            &ground_results(&[ALONG_X]),
            &faces,
            state.topology(),
            &state,
            &mut caches,
        ),
        ResultPick::NoMatch
    );
}

#[test]
fn solved_results_select_a_face_that_the_references_leave_open() {
    let state =
        crate::history::state_index::StateIndex::new(std::sync::Arc::new(placed_box_corner()));
    let topology = state.topology();
    let mut caches = DerivationScratch::default();
    let mut references = vec![recipe_ref("9", 600, 10)];
    for reference in &mut references {
        bind_historical_recipe_reference_candidates(reference, state.recipe_topology()).unwrap();
    }
    let results = ground_results(&[ALONG_X, ALONG_Y]);
    assert_eq!(
        pick_from_results(
            ResultPickKind::Face,
            &results,
            &references,
            topology,
            &state,
            &mut caches,
        ),
        ResultPick::One(10)
    );
}

/// f3d.md: an operand can store several references, and all of them name its
/// faces.
#[test]
fn two_references_of_the_first_operand_leave_two_agreeing_faces_open() {
    let placed = placed_box_corner();
    let topology = AsmHistoricalTopology {
        persistent_subentity_tags: vec![
            tag(AsmHistoricalEntityKind::Face, 10, "4", 500),
            tag(AsmHistoricalEntityKind::Face, 20, "4", 501),
        ]
        .into(),
        vertex_points: placed.vertex_points,
        point_positions: placed.point_positions,
        edge_samples: placed.edge_samples,
        ..crate::test_support::history::topology_from_loops(
            &[
                (10, 200, &[(300, 100), (301, 101)]),
                (20, 201, &[(302, 100), (303, 101)]),
            ],
            &[(100, 1000, 1001), (101, 1000, 1002)],
            (1000, 50, Point3::new(0.0, 0.0, 0.0)),
        )
    };
    let state = crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
    let topology = state.topology();
    let mut caches = DerivationScratch::default();
    let mut pick = |second_operand| {
        let mut references = [
            recipe_ref("4", 500, 10),
            recipe_ref("4", 501, second_operand),
        ];
        for reference in &mut references {
            bind_historical_recipe_reference_candidates(reference, state.recipe_topology())
                .unwrap();
        }
        pick_from_results(
            ResultPickKind::Face,
            &ground_results(&[ALONG_X, ALONG_Y]),
            &references,
            topology,
            &state,
            &mut caches,
        )
    };
    assert_eq!(pick(10), ResultPick::Open);
    assert_eq!(pick(20), ResultPick::OfFirstOperand(10));
}

fn hit(slot: i64) -> SourceHit {
    SourceHit {
        history_index: 0,
        entity_kind: SketchDerivationEntityKind::Face,
        state_id: 1,
        slot,
        every_name: false,
        of_first_operand: false,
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
        recipe_search_exhausted: false,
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
    let scope_histories = HistoryDraft::default();
    let header_index = crate::design::decode::operands::face_sources::indexed_operand_headers(&[]);
    let mut records = ResultRecords::new(&SourceResolutionInputs {
        scopes: &[],
        order: crate::design::test_support::order_of(&[]),
        headers: &header_index,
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
    let state =
        crate::history::state_index::StateIndex::new(std::sync::Arc::new(placed_box_corner()));
    let topology = state.topology();
    let pick = |foot_origin: &BTreeSet<String>| {
        let derivation = sketch_derivation(true, 1, &[Some(30)]);
        let results = solved(&derivation, &placements, foot_origin).unwrap();
        let mut caches = DerivationScratch::default();
        let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
        resolve_edge_source(&ctx, &mut faces, &[], topology, &state, &mut caches).unwrap();
        pick_from_results(
            ResultPickKind::Edge,
            &results,
            &faces,
            topology,
            &state,
            &mut caches,
        )
    };
    assert_eq!(pick(&foot), ResultPick::One(100));
    assert_eq!(pick(&BTreeSet::new()), ResultPick::NoMatch);
}

#[test]
fn a_comparison_of_solved_results_that_stops_at_its_work_limit_is_marked() {
    // Every face shares one edge and every reference names all of them, so the
    // admission test of that edge passes the comparison limit.
    const FACES: i64 = 4100;
    let mut topology = placed_box_corner();
    let mut faces = Vec::new();
    for ordinal in 0..FACES {
        let face = 10_000 + ordinal;
        faces.push(face);
        topology.faces.push(face);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![face + 10_000],
        });
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: face + 10_000,
            member_refs: vec![face * 10],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: face * 10,
            owner_loop: face + 10_000,
            edge: 100,
            next: face * 10,
            previous: face * 10,
            radial_next: 0,
        });
    }
    let reference = DesignRecipeReference {
        candidate_faces: faces
            .iter()
            .map(|&face| cadmpeg_f3d_native::ids::brep_face_id(face))
            .collect(),
        ..recipe_ref("5", 600, 10)
    };
    let references = vec![reference; faces.len()];
    let state = crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
    let mut caches = DerivationScratch::default();

    let pick = pick_from_results(
        ResultPickKind::Edge,
        &ground_results(&[ALONG_X]),
        &references,
        state.topology(),
        &state,
        &mut caches,
    );

    assert_eq!(pick, ResultPick::Open);
    assert!(caches.search_exhausted);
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

fn naming_space(blob: &str) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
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
                blob_names: vec![blob.to_owned()],
            },
        ),
    }
}

fn component(context: &str, states: &[(usize, usize)]) -> Option<SourceComponent> {
    let naming_space = naming_space("BREP.b.smbh");
    let histories = ["a", "b"].map(|blob| {
        super::body_state_with_inserted(
            &format!("f3d:Breps/BREP.{blob}.smbh:asm-history#0"),
            5,
            vec![1],
        )
    });
    let scope_histories = HistoryDraft::default();
    let header_index = crate::design::decode::operands::face_sources::indexed_operand_headers(&[]);
    SourceComponent::of(
        (
            LimitPlaces {
                own: limit_place(SKETCH_COMPONENT, 1.0),
                target: limit_place(context, 3.0),
                confirmed: None,
            },
            false,
        ),
        STREAM,
        (
            &SourceResolutionInputs {
                scopes: &[],
                order: crate::design::test_support::order_of(&[]),
                headers: &header_index,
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
            &mut ComponentHistories::default(),
        ),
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
    let moved = frame.moved(held.from_sketch).unwrap();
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
    let in_place = component(SOURCE, &[(0, 0), (1, 0)]).map(|component| SourceComponent {
        in_place: true,
        ..component
    });
    assert_eq!(compared(&job(in_place)), [true, true]);

    let at = |history_index| SourceHit {
        history_index,
        ..hit(10)
    };
    assert!(named.places_of(at(1)).is_some());
    assert_eq!(named.places_of(at(0)), None);

    let elsewhere = Some(Finding::Assumed(at(0)));
    for (own, kept) in [
        (Some(Finding::Assumed(at(1))), None),
        (Some(Finding::Open), None),
        (None, elsewhere),
    ] {
        let mut read = [(0, elsewhere), (1, own)];
        named.keep_component(&mut read);
        assert_eq!(read, [(0, kept), (1, own)]);
    }
    let mut stated = [(0, Some(Finding::Stated(at(0)))), (1, Some(Finding::Open))];
    named.keep_component(&mut stated);
    assert_eq!(stated[0].1, Some(Finding::Stated(at(0))));
}

const OWN_LOCATOR: u32 = 1560;
const SOURCE_LOCATOR: u32 = 1570;
const OWN_KEY: &str = "44444444-4444-4444-4444-444444444444";
const SOURCE_KEY: &str = "55555555-5555-5555-5555-555555555555";

/// The locator at `record` of the component `context` whose occurrence has the
/// path `path`, `x` centimetres along the root X axis, with its wrapper and its
/// path record.
fn append_locator(
    records: &mut crate::test_support::record_archive::RecordArchive,
    record: u32,
    (path, context): (&[&str], &str),
    x: f64,
) {
    use crate::test_support::push_reference_u64;
    let mut locator = vec![0; 10];
    push_reference_u64(&mut locator, 415);
    locator.push(0);
    let matrix = [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for value in matrix.into_iter().flatten() {
        locator.extend_from_slice(&f64::to_le_bytes(value));
    }
    locator.push(0);
    push_reference_u64(&mut locator, u64::from(SKETCH));
    push_reference_u64(&mut locator, u64::from(record + 1));
    locator.extend_from_slice(&[0; 6]);
    records.append_unpaired((LOCATOR_TYPE_GUID, 3), record, &locator);
    append_path(records, record, (path, context));
}

/// The locator at `record` of an occurrence in place, whose operation table
/// names the occurrence records `occurrences`.
fn append_compact_locator(
    records: &mut crate::test_support::record_archive::RecordArchive,
    record: u32,
    (path, context): (&[&str], &str),
    occurrences: &[u32],
) {
    use crate::test_support::push_reference_u64;
    let mut locator = vec![0; 10];
    push_reference_u64(&mut locator, u64::from(record + 3));
    locator.extend_from_slice(&[1, 0]);
    push_reference_u64(&mut locator, u64::from(SKETCH));
    push_reference_u64(&mut locator, u64::from(record + 1));
    locator.extend_from_slice(&[0; 6]);
    records.append_unpaired((LOCATOR_TYPE_GUID, 3), record, &locator);
    append_path(records, record, (path, context));

    let mut table = vec![0; 18];
    table.extend_from_slice(&u32::try_from(occurrences.len()).unwrap().to_le_bytes());
    for occurrence in occurrences {
        push_reference_u64(&mut table, u64::from(*occurrence));
    }
    push_reference_u64(&mut table, 3);
    records.append_unpaired(
        (crate::xref::operation_pose::TYPE_GUID, 1),
        record + 3,
        &table,
    );
}

fn append_path(
    records: &mut crate::test_support::record_archive::RecordArchive,
    record: u32,
    (keys, context): (&[&str], &str),
) {
    use crate::test_support::{lp_utf16, push_reference_u64};
    let mut wrapper = vec![0; 11];
    wrapper.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut wrapper, u64::from(record + 2));
    records.append_unpaired(
        ("FF415D89-A1DB-44AC-B824-E9A772B86ED4", 1),
        record + 1,
        &wrapper,
    );

    let mut path = vec![0; 10];
    path.extend_from_slice(&u32::try_from(keys.len()).unwrap().to_le_bytes());
    for text in keys
        .iter()
        .chain(&["11111111-1111-1111-1111-111111111111", context])
    {
        lp_utf16(&mut path, text);
    }
    records.append_unpaired(
        (
            cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
            4,
        ),
        record + 2,
        &path,
    );
}

/// The derivation of a recipe with the prefix operands `names` whose locators
/// name the component of the body `copy`, 20 mm beside that of the Sketch, and
/// whose solved line starts at `start` mm. The member stores `contexts`.
fn derived_elsewhere(names: &[(&str, u32)], contexts: &[&str], start: f64) -> SketchDerivation {
    derived_at((names, contexts), start, 0.0, |records| {
        append_locator(records, OWN_LOCATOR, (&[OWN_KEY], SKETCH_COMPONENT), 1.0);
        append_locator(records, SOURCE_LOCATOR, (&[SOURCE_KEY], SOURCE), 3.0);
    })
}

/// As [`derived_elsewhere`] with the locators that `append` makes, where the
/// body `copy` is `beside` mm along the Y axis from the body `body`.
fn derived_at(
    (names, contexts): (&[(&str, u32)], &[&str]),
    start: f64,
    beside: f64,
    append: impl FnOnce(&mut crate::test_support::record_archive::RecordArchive),
) -> SketchDerivation {
    use cadmpeg_ir::math::Vector3;
    let locators = [Some(OWN_LOCATOR), Some(SOURCE_LOCATOR)];
    let archive = projected_archive(0, names, contexts, locators, append, &[-1, -1]);
    let mut histories = [("body", 5), ("copy", 9)].map(|(blob, state)| {
        let id = format!("f3d:Breps/BREP.{blob}.smbh:asm-history#0");
        super::body_state_with_inserted(&id, state, vec![1])
    });
    for history in &mut histories {
        crate::test_support::history::edit(history, 0, |topology, _| {
            let placed = placed_box_corner();
            topology.points = vec![50, 51, 52, 53].into();
            topology.vertex_points = placed.vertex_points;
            topology.point_positions = placed.point_positions;
            topology.edge_samples = placed.edge_samples;
        });
    }
    crate::test_support::history::edit(&mut histories[1], 0, |topology, _| {
        let mut points = topology.point_positions.to_vec();
        for point in &mut points {
            point.position.y += beside;
        }
        topology.point_positions = points.into();
        let mut samples = topology.edge_samples.to_vec();
        for sample in &mut samples {
            sample.interior.y += beside;
        }
        topology.edge_samples = samples.into();
    });
    crate::test_support::history::edit(&mut histories[0], 0, |topology, _| {
        topology
            .persistent_subentity_tags
            .retain(|tag| tag.entity_kind == AsmHistoricalEntityKind::Face);
    });
    let line = SketchCurveGeometry::line(
        Point3::new(start, 0.0, 0.0),
        Point3::new(start + 10.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .unwrap();
    resolved_derivation(
        &archive,
        &[BODY_SCOPE, COPY_SCOPE, SKETCH],
        &histories,
        Some(&line),
        Some(&naming_space("BREP.copy.smbh")),
    )
}

fn keys(places: &SketchDerivationPlaces) -> [Vec<&str>; 2] {
    [&places.own, &places.source]
        .map(|place| place.keys.iter().map(DesignOccurrenceKey::as_str).collect())
}

/// f3d.md: the solved curves are compared in the component that the second
/// locator names, in the frame of this component.
#[test]
fn a_source_in_the_component_of_the_second_locator_keeps_the_two_places() {
    let open = [("9", 600), ("1", 500)];
    let solved = derived_elsewhere(&open, &[SOURCE], 20.0);
    let assumed = solved
        .assumed_source
        .as_ref()
        .expect("the edge of the copy");
    assert_eq!(
        (assumed.source.slot, assumed.source.brep_source.as_deref()),
        (100, Some("copy.smbh"))
    );
    assert!(assumed.occurrence_records.is_empty());
    let places = solved.source_places.as_ref().expect("the two places");
    assert_eq!(keys(places), [vec![OWN_KEY], vec![SOURCE_KEY]]);
    assert!(!places.assumed);

    let beside = derived_elsewhere(&open, &[SOURCE], 0.0);
    assert_eq!(beside.assumed_source, None);
    assert_eq!(beside.source_places, None);

    let named = derived_elsewhere(&[("7", 700)], &[SOURCE], 0.0);
    let source = named.resolved_source.as_ref().expect("the named edge");
    assert_eq!(
        (source.slot, source.brep_source.as_deref()),
        (100, Some("copy.smbh"))
    );
    let places = named.source_places.as_ref().expect("the two places");
    assert_eq!(keys(places), [vec![OWN_KEY], vec![SOURCE_KEY]]);
    assert!(!places.assumed);
}

/// DR-4369: a locator can name an occurrence inside another occurrence.
#[test]
fn a_locator_with_a_path_of_two_occurrences_keeps_the_whole_path() {
    let open = [("9", 600), ("1", 500)];
    let solved = derived_at((&open, &[SOURCE]), 20.0, 0.0, |records| {
        append_locator(records, OWN_LOCATOR, (&[OWN_KEY], SKETCH_COMPONENT), 1.0);
        let nested = (&[OWN_KEY, SOURCE_KEY][..], SOURCE);
        append_locator(records, SOURCE_LOCATOR, nested, 3.0);
    });
    let assumed = solved.assumed_source.as_ref().expect("the edge");
    assert_eq!(assumed.source.brep_source.as_deref(), Some("copy.smbh"));
    let places = solved.source_places.as_ref().expect("the two places");
    assert_eq!(keys(places), [vec![OWN_KEY], vec![OWN_KEY, SOURCE_KEY]]);
    assert!(places.assumed);

    let in_place = derived_at((&open, &[SOURCE]), 0.0, 0.0, |records| {
        let own = (&[OWN_KEY][..], SKETCH_COMPONENT);
        append_compact_locator(records, OWN_LOCATOR, own, &[1601]);
        let nested = (&[OWN_KEY, SOURCE_KEY][..], SOURCE);
        append_compact_locator(records, SOURCE_LOCATOR, nested, &[1601, 1602]);
    });
    let assumed = in_place.assumed_source.expect("the edge");
    assert_eq!(assumed.source.brep_source.as_deref(), Some("copy.smbh"));
    assert!(assumed.occurrence_records.is_empty());
    assert!(in_place.source_places.expect("the two places").assumed);
}

/// DR-4369: where each occurrence is in place, a history without an entity for
/// the solved curves leaves the source to the other histories.
#[test]
fn locators_in_place_compare_the_other_histories_after_that_of_the_component() {
    let open = [("9", 600), ("1", 500)];
    let source = |beside: f64| {
        let solved = derived_at((&open, &[SOURCE]), 0.0, beside, |records| {
            let own = (&[OWN_KEY][..], SKETCH_COMPONENT);
            append_compact_locator(records, OWN_LOCATOR, own, &[1601]);
            append_compact_locator(records, SOURCE_LOCATOR, (&[SOURCE_KEY], SOURCE), &[1602]);
        });
        let assumed = solved.assumed_source.expect("the edge");
        assert_eq!(assumed.occurrence_records, [1601, 1602]);
        (
            assumed.source.brep_source.expect("the history"),
            solved.source_places.is_some(),
        )
    };
    assert_eq!(source(0.0), ("copy.smbh".to_owned(), true));
    assert_eq!(source(70.0), ("body.smbh".to_owned(), false));
}

#[test]
fn a_member_that_names_another_component_than_the_second_locator_keeps_no_places() {
    let named = derived_elsewhere(&[("7", 700)], &[super::NO_COMPONENT], 0.0);
    let source = named.resolved_source.as_ref().expect("the named edge");
    assert_eq!(source.brep_source.as_deref(), Some("copy.smbh"));
    assert_eq!(named.source_places, None);

    let solved = derived_elsewhere(&[("9", 600), ("1", 500)], &[super::NO_COMPONENT], 20.0);
    assert_eq!(solved.assumed_source, None);
    assert_eq!(solved.source_places, None);
}

#[test]
fn a_member_without_one_context_leaves_the_component_of_the_source_assumed() {
    let named = derived_elsewhere(&[("7", 700)], &[SOURCE, SOURCE], 0.0);
    let places = named.source_places.as_ref().expect("the two places");
    assert_eq!(keys(places), [vec![OWN_KEY], vec![SOURCE_KEY]]);
    assert!(places.assumed);
}

#[test]
fn a_second_face_that_another_operand_names_marks_the_assumed_source() {
    let kind = SketchDerivationEntityKind::Face;
    let found = |pick| match picked(pick, false, kind) {
        Some(Finding::Assumed(entity)) => (entity.slot, entity.of_first_operand),
        other => panic!("an assumed source: {other:?}"),
    };
    assert_eq!(found(ResultPick::One(10)), (10, false));
    assert_eq!(found(ResultPick::OfFirstOperand(10)), (10, true));
}
