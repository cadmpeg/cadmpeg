use super::*;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetal;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossKind;

const TOLERANCE: f64 = 1.0e-12;

fn rectangle(corners: [[f64; 2]; 4]) -> [[Point2; 2]; 4] {
    std::array::from_fn(|index| {
        [corners[index], corners[(index + 1) % 4]].map(|[u, v]| Point2::new(u, v))
    })
}

#[test]
fn the_outline_of_a_flange_is_a_rectangle_along_the_sketch_axes() {
    let outline = rectangle([[-20.0, 0.0], [-20.0, 18.0], [-70.0, 18.0], [-70.0, 0.0]]);
    let width = rectangle_width(&outline).expect("a rectangle");
    assert!((width - 50.0).abs() < TOLERANCE);
    assert_eq!(rectangle_width(&outline[..3]), None);
    let trapezium = rectangle([[-20.0, 0.0], [-25.0, 18.0], [-70.0, 18.0], [-70.0, 0.0]]);
    assert_eq!(rectangle_width(&trapezium), None);
    let flat = rectangle([[-20.0, 0.0], [-20.0, 0.0], [-70.0, 0.0], [-70.0, 0.0]]);
    assert_eq!(rectangle_width(&flat), None);
}

#[test]
fn a_bend_over_a_part_of_the_edge_states_its_setbacks_where_the_outline_is_as_wide() {
    let span = |low, high| sheet::BendSpan {
        length: 100.0,
        low,
        high,
    };
    let part = span(20.0, 70.0);
    assert_eq!(width(&span(0.0, 100.0), None), Ok(FlangeWidth::Full));
    let setback = |value| NonNegativeLength::new(value).map(Dimension::Literal);
    assert_eq!(
        width(&part, Some(50.0)),
        Ok(FlangeWidth::FromEnds {
            first: setback(20.0),
            second: setback(30.0),
        })
    );
    for outline in [None, Some(100.0)] {
        assert!(width(&part, outline).is_err());
    }
    assert!(width(&span(-5.0, 45.0), Some(50.0)).is_err());
}

const STATED_LENGTH: f64 = 12.5;
const STATED_ANGLE: f64 = 1.25;

fn stated(id: &str, kind: &serde_json::Value, value: f64) -> DesignParameter {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": id,
        "scope": "sldprt:model:product-definition#root",
        "name": "D7",
        "kind": {"kind": "quantity", "value": kind},
        "definition": {"kind": "expression", "value": {"kind": "neutral",
            "value": {"text": "1", "refs": [], "measures": []}}},
        "value": {"kind": "number", "value": value},
        "native_options": {},
        "source_settings": {},
    }))
    .expect("a design parameter")
}

fn cube_with_bend(inner: f64, outer: f64) -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    for (face, radius) in ir.geometry.faces.clone().iter().zip([inner, outer]) {
        let carrier = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            radius,
        )
        .expect("a cylinder");
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == face.surface)
            .expect("the face's surface");
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(carrier));
    }
    ir
}

/// An edge flange that `project` types.
struct Typed {
    feature: Feature,
    base: FeatureId,
    flange: Flange,
    options: NativeOptions,
    settings: NativeOptions,
    notes: Vec<LossNote>,
    /// The corners of the base flange's sheet.
    ring: Vec<Vec3>,
}

/// Type a flange with one retained native option and setting. The bend of the
/// final body runs from 0 to 10 along the x axis. The picked edge of the sheet
/// runs along that axis between `ends`, and the outline sketch of the flange
/// is a rectangle as wide as the bend.
fn typed_flange(ends: [f64; 2], retained: (&CodecName, &NativeOption)) -> Typed {
    typed_flange_past("", ends, retained)
}

/// The edges that the edge records of a flange name, its bend position, the value of the `D1` of
/// its child, and whether that value is an angle.
struct Named {
    edges: Vec<Picked>,
    position: Position,
    radius: f64,
    angled: bool,
}

/// Type a flange as `typed_flange` does, with the Keywords records `between`
/// after the sheet and before the flange.
fn typed_flange_past(
    between: &str,
    ends: [f64; 2],
    retained: (&CodecName, &NativeOption),
) -> Typed {
    typed_flange_named(between, ends, retained, None)
}

/// Type a flange as `typed_flange_past` does. A flange with `named` edges has no pick points, so
/// that the geometry of the sheet proves no edge.
fn typed_flange_named(
    between: &str,
    ends: [f64; 2],
    retained: (&CodecName, &NativeOption),
    named: Option<Named>,
) -> Typed {
    flange_outcome(between, ends, retained, named).expect("a typed flange")
}

/// The flange of `typed_flange_named`, or the reason why it stays native.
fn flange_outcome(
    between: &str,
    ends: [f64; 2],
    retained: (&CodecName, &NativeOption),
    named: Option<Named>,
) -> Result<Typed, String> {
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::scalar::FinitePoint2;
    use cadmpeg_ir::scalar::PositiveLength;

    use crate::design_read::sketches::{Sketch, SketchEntityUse, SketchPlacement, SketchProfiles};
    use crate::resolved_features::edge_flanges::{Form, Picks as EdgePicks};

    let angled = named.as_ref().is_some_and(|named| named.angled);
    let child_radius = named.as_ref().map_or(2.0, |named| named.radius);
    let radius = if angled {
        r#"<Dimension Name="D1">4.5</Dimension>"#
    } else {
        ""
    };
    let keywords = format!(
        r#"<Keywords Name="Bracket">
        <Feature Name="Rule" Type="Sheet-Metal" id="31"/>
        <Feature Name="Base" Type="Base-Flange" id="32"/>
        <Feature Name="Sheet" Type="Localized-Sheet" id="33"/>{between}
        <Feature Name="Edge" Type="Edge-Flange" id="35">{radius}</Feature>
        <Feature Name="Bend" Type="OneBend" id="36">
            <Dimension Name="D7">12.5</Dimension>
            <Dimension Name="D4">1.25</Dimension>
            <Dimension Name="D1">2</Dimension>
        </Feature>
        <Feature Name="Outline" Type="Sketch" id="36"/>
    </Keywords>"#
    );
    let ir = super::super::tests::part_with_history(
        keywords.as_bytes(),
        &[("moSheetMetal_c", "Sheet", 33)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let by_name = |timeline: &super::super::tree::Timeline, name: &str| {
        timeline
            .features
            .iter()
            .position(|feature| feature.name.as_deref() == Some(name))
            .expect("a feature of that name")
    };
    let (base, edge, bend, outline) = (
        by_name(&timeline, "Base"),
        by_name(&timeline, "Edge"),
        by_name(&timeline, "Bend"),
        by_name(&timeline, "Outline"),
    );
    let record = |at: usize| timeline.features[at].native_ref.clone().unwrap();
    let (edge_record, bend_record) = (record(edge), record(bend));
    let outline_record = record(outline);
    let base_id = timeline.features[base].id.clone();

    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let [left, right] = ends;
    let corners = [[left, 0.0], [right, 0.0], [right, 10.0], [left, 10.0]];
    let outline_sketch = SketchId::mint("synthetic:test:sketch#o".to_owned()).unwrap();
    let outline_corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 12.0], [0.0, 12.0]];
    timeline.features[outline].definition.operation =
        FeatureOperation::Sketch(outline_sketch.clone());
    let at = |corner: [f64; 2]| {
        FinitePoint2::new(cadmpeg_ir::math::Point2::new(corner[0], corner[1])).unwrap()
    };
    let lines = |sketch: &SketchId, key: &str, corners: [[f64; 2]; 4]| {
        std::array::from_fn::<_, 4, _>(|index| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#{key}{index}")).unwrap(),
                sketch.clone(),
                EntityDefinition::Free(PlanarCurve::Line {
                    start: at(corners[index]),
                    end: at(corners[(index + 1) % 4]),
                }),
            )
        })
    };
    let sheet_lines = lines(&sketch, "l", corners);
    let ids = sheet_lines
        .each_ref()
        .map(|line: &SketchEntity<Planar>| line.id.clone());
    let entities = sheet_lines
        .into_iter()
        .chain(lines(&outline_sketch, "o", outline_corners))
        .collect::<Vec<_>>();
    let mut read = DesignRead::default();
    read.sketches.push(Sketch {
        id: sketch.clone(),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::try_from(vec![ids
            .iter()
            .map(|id| SketchEntityUse {
                entity: id.clone(),
                reversed: false,
            })
            .collect::<Vec<_>>()])
        .unwrap(),
        native_ref: None,
    });

    let template = "synthetic:test:record#template".to_owned();
    let rule = SheetMetalRule {
        native_ref: cadmpeg_ir::native::native_record_id(template.clone()),
        ..SheetMetalRule::new(
            cadmpeg_ir::design::ids::SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "model", "sheet-metal-rule"),
                cadmpeg_ir::ids::IdentityKey::encode_segment("rule"),
            )),
            ir.design.scopes[0].definition.clone(),
            BendSpec::new(),
        )
    };
    timeline.features[base].definition.operation =
        FeatureOperation::SheetMetal(Box::new(SheetMetal::new(SheetMetalKind::Wall {
            profile: selection(vec![Picked::new(PickTarget::Sketch(sketch.clone()))]).unwrap(),
            thickness: Some(Dimension::Literal(PositiveLength::new(1.5).unwrap())),
            side: Some(NormalSide::Along),
            rule: Some(rule.id.clone()),
        })));

    let owned = |name: &str| {
        entries
            .owned(&timeline.features[bend].id, name)
            .unwrap()
            .clone()
    };
    let mut parameters = vec![
        stated(
            owned("D7").as_str(),
            &cadmpeg_core::json!({"length": 1, "mass": 0, "angle": 0, "time": 0}),
            STATED_LENGTH,
        ),
        stated(
            owned("D4").as_str(),
            &cadmpeg_core::json!({"length": 0, "mass": 0, "angle": 1, "time": 0}),
            STATED_ANGLE,
        ),
        stated(
            owned("D1").as_str(),
            &cadmpeg_core::json!({"length": u8::from(!angled), "mass": 0, "angle": u8::from(angled), "time": 0}),
            child_radius,
        ),
    ];
    if angled {
        let own = entries.owned(&timeline.features[edge].id, "D1").unwrap();
        let length = cadmpeg_core::json!({"length": 1, "mass": 0, "angle": 0, "time": 0});
        parameters.push(stated(own.as_str(), &length, 4.5));
    }
    let templates = [TemplateDimensions {
        feature: template,
        thickness: Some(0.0015),
        radius: Some(0.002),
    }];
    let flanges = [EdgeFlange {
        feature: edge_record.to_string(),
        source: Some(35),
        bend: Some(bend_record.to_string()),
        bends: vec![bend_record.to_string()],
        children_disagree: false,
        outline: Some(outline_record.to_string()),
        form: Some(Form {
            turn: STATED_ANGLE,
            position: Some(
                named
                    .as_ref()
                    .map_or(Position::MaterialInside, |named| named.position),
            ),
            datum: Some(Datum::OuterSharp),
        }),
        picks: named.is_none().then_some(EdgePicks {
            faces: [[0.005, 0.005, 0.0], [0.005, 0.0, 0.000_75]],
            edge: [0.005, 0.0, 0.0],
        }),
    }];
    assert_eq!(
        bend_lengths(&flanges, &timeline, &entries),
        vec![entries
            .owned(&timeline.features[bend].id, "D7")
            .unwrap()
            .clone()]
    );
    let rules = [rule];
    let solid = cube_with_bend(2.0, 3.5);
    let brep = TopologyRecords::new(&solid.geometry);
    let edges = named
        .map(|named| (timeline.features[edge].id.clone(), named.edges))
        .into_iter()
        .collect();
    let inputs = Inputs {
        edge_flanges: &flanges,
        edges: &edges,
        rules: &rules,
        templates: &templates,
        parameters: &parameters,
        histories: &native.feature_histories,
        entries: &entries,
        entities: &entities,
        stated: &read,
    };
    let (key, value) = retained;
    let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = &mut timeline.features[edge].definition.operation
    else {
        panic!("native flange")
    };
    native_options.insert(key.clone(), value.clone());
    source_settings.insert(key.clone(), value.clone());
    let typed = project(&mut timeline.features, &brep, &inputs);
    if !typed.unprojected.is_empty() {
        return Err(format!("{:?}", typed.unprojected));
    }

    let feature = timeline.features[edge].clone();
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("sheet metal")
    };
    let SheetMetalKind::Flange(flange) = &sheet.kind else {
        panic!("flange")
    };
    Ok(Typed {
        base: base_id,
        flange: flange.clone(),
        options: sheet.native_options.clone(),
        settings: sheet.source_settings.clone(),
        notes: typed.notes,
        ring: polygon(&inputs, &sketch)
            .expect("the base flange's polygon")
            .0,
        feature,
    })
}

fn retained() -> (CodecName, NativeOption) {
    (
        cadmpeg_ir::codec_name!("sldprt:retained_setting"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new("stored").unwrap())),
    )
}

fn codes(typed: &Typed) -> Vec<LossKind> {
    typed.notes.iter().map(|note| note.code.clone()).collect()
}

#[test]
fn a_flange_on_a_part_of_its_edge_names_the_assumed_extent_option() {
    let (key, value) = retained();
    let typed = typed_flange([-3.0, 14.0], (&key, &value));
    let setback = |value| NonNegativeLength::new(value).map(Dimension::Literal);
    assert_eq!(
        typed.flange.width,
        Some(FlangeWidth::FromEnds {
            first: setback(3.0),
            second: setback(4.0),
        })
    );
    assert_eq!(
        codes(&typed),
        [
            SldprtLossCode::DesignSheetFlangeReliefUnread.kind(),
            SldprtLossCode::DesignSheetFlangeExtentAssumed.kind(),
        ]
    );
    let message = &typed.notes[1].message;
    assert!(message.contains(typed.feature.id.as_str()));
    assert!(message.contains("extent option"));
}

#[test]
fn a_flange_without_a_proven_edge_picks_the_edges_that_its_records_name() {
    let (key, value) = retained();
    let edge = Picked::new(PickTarget::Native { within: None });
    let typed = |position: Position| {
        let named = Named {
            edges: vec![edge.clone()],
            position,
            radius: 2.0,
            angled: false,
        };
        typed_flange_named("", [0.0, 10.0], (&key, &value), Some(named))
    };
    let at_edge = typed(Position::AtEdge);
    assert_eq!(at_edge.flange.position, Some(BendPosition::AtEdge));
    assert_eq!(at_edge.flange.width, None);
    assert_eq!(
        at_edge.flange.edges.picks,
        selection(vec![edge.clone()]).unwrap().picks
    );
    assert_eq!(
        codes(&at_edge),
        [
            SldprtLossCode::DesignSheetFlangeReliefUnread.kind(),
            SldprtLossCode::DesignSheetFlangeExtentUnread.kind(),
        ]
    );
    let sharp = typed(Position::OuterSharp);
    assert_eq!(sharp.flange.position, None);
    assert_eq!(
        codes(&sharp),
        [
            SldprtLossCode::DesignSheetFlangeReliefUnread.kind(),
            SldprtLossCode::DesignSheetFlangeExtentUnread.kind(),
            SldprtLossCode::DesignSheetFlangePositionUnstated.kind(),
        ]
    );
}

#[test]
fn a_record_without_a_class_between_the_wall_and_the_flange_keeps_the_sheet() {
    let (key, value) = retained();
    for kind in ["Quantity", "Quantité", "Transformation d'esquisse"] {
        let between = format!(r#"<Feature Name="Between" Type="{kind}" id="34"/>"#);
        let typed = typed_flange_past(&between, [0.0, 10.0], (&key, &value));
        assert_eq!(typed.flange.width, Some(FlangeWidth::Full), "{kind}");
        assert_eq!(
            codes(&typed),
            [
                SldprtLossCode::DesignSheetFlangeReliefUnread.kind(),
                SldprtLossCode::DesignSheetFlangeSheetAssumed.kind(),
            ]
        );
    }
}

#[test]
fn a_typed_flange_pick_names_the_flange_and_lies_on_the_base_flange_sheet() {
    let (key, value) = retained();
    let typed = typed_flange([0.0, 10.0], (&key, &value));
    assert_eq!(
        codes(&typed),
        [SldprtLossCode::DesignSheetFlangeReliefUnread.kind()]
    );
    assert_eq!(
        typed.feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(typed.options.get(&key), Some(&value));
    assert_eq!(typed.settings.get(&key), Some(&value));
    let flange = &typed.flange;
    assert_eq!(flange.width, Some(FlangeWidth::Full));
    assert!(flange.bend.relief.is_none());
    assert_eq!(flange.position, Some(BendPosition::MaterialInside));
    assert_eq!(flange.height_datum, Some(HeightDatum::OuterSharp));
    let Picks::Named(picks) = &flange.edges.picks else {
        panic!("named edge")
    };
    let [picked] = picks.as_slice() else {
        panic!("one edge")
    };
    assert_eq!(
        picked.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(typed.feature.id.clone()))
        }
    );
    assert_ne!(typed.feature.id, typed.base);
    let ring = &typed.ring;
    let [start, end] = picked
        .witness
        .as_ref()
        .unwrap()
        .endpoints
        .unwrap()
        .map(FinitePoint3::get);
    let (start, end) = ([start.x, start.y, start.z], [end.x, end.y, end.z]);
    let on_ring =
        (0..ring.len()).any(|index| ring[index] == start && ring[(index + 1) % ring.len()] == end);
    assert!(on_ring, "{start:?} {end:?} is no edge of {ring:?}");
}

#[test]
fn bend_lengths_name_the_children_of_the_window_in_stream_order() {
    use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};

    let keywords = br#"<Keywords Name="Bracket">
        <Feature Name="Edge" Type="Edge-Flange" id="33"/>
        <Feature Name="Bend A" Type="OneBend" id="34">
            <Dimension Name="D7">12.5</Dimension>
        </Feature>
        <Feature Name="Bend B" Type="OneBend" id="35">
            <Dimension Name="D7">8</Dimension>
        </Feature>
        <Feature Name="Stop" Type="Cut" id="36"/>
        <Feature Name="Later" Type="OneBend" id="37">
            <Dimension Name="D7">4</Dimension>
        </Feature>
    </Keywords>"#;
    let ir = super::super::tests::part_with_history(
        keywords,
        &[
            ("moEdgeFlange_c", "Edge", 33),
            ("moOneBend_c", "Bend A", 34),
            ("moOneBend_c", "Bend B", 35),
            ("moCut_c", "Stop", 36),
            ("moOneBend_c", "Later", 37),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let d7 = |name: &str| {
        let feature = timeline
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"));
        entries
            .owned(&feature.id, "D7")
            .unwrap_or_else(|| panic!("{name} has no D7"))
            .clone()
    };
    let name = |source: u32, offset: u64| FeatureInputName {
        id: format!("name:{source}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::from_value(source),
        value: format!("object-{source}"),
    };
    let lane = |names: Vec<FeatureInputName>| FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0_u8; 2_000].into(),
        classes: Vec::new(),
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let stop = 1_000_u64;
    let two = crate::resolved_features::edge_flanges::read(
        &native.feature_histories,
        &[lane(vec![
            name(33, 0),
            name(35, 100),
            name(34, 200),
            name(36, stop),
        ])],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(two[0].bend.is_none());
    assert_eq!(two[0].bends.len(), 2);
    assert_eq!(
        bend_lengths(&two, &timeline, &entries),
        vec![d7("Bend B"), d7("Bend A")]
    );
    let first_only = crate::resolved_features::edge_flanges::read(
        &native.feature_histories,
        &[lane(vec![
            name(33, 0),
            name(34, 100),
            name(36, stop),
            name(37, stop + 50),
        ])],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert_eq!(
        bend_lengths(&first_only, &timeline, &entries),
        vec![d7("Bend A")]
    );

    let flanges = crate::resolved_features::edge_flanges::read(
        &native.feature_histories,
        &[
            lane(vec![
                name(33, 0),
                name(34, 100),
                name(35, 200),
                name(36, stop),
            ]),
            lane(vec![name(33, 0), name(36, stop)]),
        ],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    let edge = timeline
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Edge"))
        .expect("the edge flange");
    let noted = child_list_note(&flanges, &timeline.features).expect("a child-list note");
    assert_eq!(noted.code, SldprtLossCode::DesignOperandUnread.kind());
    assert!(noted.message.contains(edge.id.as_str()));
    assert!(flanges[0].children_disagree);
    assert!(flanges[0].bends.is_empty());

    let one_and_two = crate::resolved_features::edge_flanges::read(
        &native.feature_histories,
        &[
            lane(vec![name(33, 0), name(34, 100), name(36, stop)]),
            lane(vec![
                name(33, 0),
                name(35, 80),
                name(34, 100),
                name(36, stop),
            ]),
        ],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(one_and_two[0].bend.is_none());
    assert!(one_and_two[0].children_disagree);
    assert_eq!(
        bend_lengths(&one_and_two, &timeline, &entries),
        vec![d7("Bend A")]
    );
}

#[test]
fn a_flange_whose_stored_radius_is_not_positive_stays_native() {
    let (key, value) = retained();
    for radius in [0.0, -2.0] {
        let named = Named {
            edges: vec![Picked::new(PickTarget::Native { within: None })],
            position: Position::AtEdge,
            radius,
            angled: false,
        };
        let outcome = flange_outcome("", [0.0, 10.0], (&key, &value), Some(named));
        assert!(outcome.is_err(), "{radius}");
    }
}

#[test]
fn a_child_whose_first_dimension_is_an_angle_leaves_the_radius_to_the_flange() {
    let (key, value) = retained();
    let radius = |angled: bool| {
        let named = Named {
            edges: vec![Picked::new(PickTarget::Native { within: None })],
            position: Position::AtEdge,
            radius: 2.0,
            angled,
        };
        let typed = typed_flange_named("", [0.0, 10.0], (&key, &value), Some(named));
        match typed.flange.bend.radius {
            Some(Dimension::Parameter(id)) => (id, typed.feature.id),
            other => panic!("a radius parameter, not {other:?}"),
        }
    };
    let (own, flange) = radius(true);
    let (of_child, _) = radius(false);
    assert_ne!(own, of_child);
    let (_, key) = flange.as_str().split_once('#').unwrap();
    assert!(own.as_str().contains(&format!("#{key}:")));
}
