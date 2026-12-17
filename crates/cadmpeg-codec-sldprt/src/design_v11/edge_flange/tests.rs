use super::*;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

const TOLERANCE: f64 = 1.0e-12;

fn feature() -> FeatureId {
    FeatureId::mint("sldprt:model:feature#900:7").expect("a feature id")
}

#[test]
fn the_pick_names_the_edge_and_witnesses_its_sample() {
    let picked = edge_pick(&feature(), [0.0, 30.0, 1.5], [40.0, 30.0, 1.5]).unwrap();
    assert_eq!(
        picked.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature()))
        }
    );
    assert_eq!(
        picked.native.unwrap().value,
        NativeNameValue::Text(NonBlankString::new("sldprt:model:input-edge#900:7:0").unwrap())
    );
    let witness = picked.witness.unwrap();
    let middle = witness.point.unwrap().get();
    assert_eq!([middle.x, middle.y, middle.z], [20.0, 30.0, 1.5]);
    let [start, end] = witness.endpoints.unwrap().map(FinitePoint3::get);
    assert_eq!([start.x, start.y, start.z], [0.0, 30.0, 1.5]);
    assert_eq!([end.x, end.y, end.z], [40.0, 30.0, 1.5]);
    let tangent = *witness.direction.unwrap().as_raw();
    assert!((tangent.x - 1.0).abs() < TOLERANCE);
    assert!(tangent.y.abs() < TOLERANCE && tangent.z.abs() < TOLERANCE);
}

#[test]
fn a_zero_length_edge_has_no_pick() {
    assert!(edge_pick(&feature(), [1.0, 2.0, 3.0], [1.0, 2.0, 3.0]).is_none());
}

#[test]
fn the_note_names_each_flange_and_its_reason() {
    assert!(note(&[]).is_none());
    let text = note(&[(feature(), "no wall")]).expect("a note").message;
    assert!(text.contains("1 sheet-metal edge flanges"));
    assert!(text.contains("#900:7 (no wall)"));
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

#[test]
fn a_dimension_reads_the_number_of_its_design_parameter_by_quantity() {
    let length = stated(
        "sldprt:model:parameter#900:7:0",
        &cadmpeg_core::json!({"length": 1, "mass": 0, "angle": 0, "time": 0}),
        STATED_LENGTH,
    );
    let angle = stated(
        "sldprt:model:parameter#900:7:1",
        &cadmpeg_core::json!({"length": 0, "mass": 0, "angle": 1, "time": 0}),
        STATED_ANGLE,
    );
    let (length_id, angle_id) = (length.id.clone(), angle.id.clone());
    let parameters = [length, angle];
    assert_eq!(length_of(&parameters, &length_id), Some(STATED_LENGTH));
    assert_eq!(angle_of(&parameters, &angle_id), Some(STATED_ANGLE));
    assert_eq!(length_of(&parameters, &angle_id), None);
    assert_eq!(angle_of(&parameters, &length_id), None);
}

/// The cube of the shared example, 10 on a side, whose first two faces are
/// carried by coaxial cylinders about the x axis.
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

#[test]
fn a_typed_flange_pick_names_the_flange_and_lies_on_the_base_flange_sheet() {
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::units::FinitePoint2;

    use crate::design_read::sketches::{Sketch, SketchEntityUse, SketchPlacement, SketchProfiles};
    use crate::resolved_features::edge_flanges::{Form, Picks as EdgePicks};

    let keywords = br#"<Keywords Name="Bracket">
        <Feature Name="Rule" Type="Sheet-Metal" id="31"/>
        <Feature Name="Base" Type="Base-Flange" id="32"/>
        <Feature Name="Edge" Type="Edge-Flange" id="33"/>
        <Feature Name="Bend" Type="OneBend" id="34">
            <Dimension Name="D7">12.5</Dimension>
            <Dimension Name="D4">1.25</Dimension>
            <Dimension Name="D1">2</Dimension>
        </Feature>
    </Keywords>"#;
    let ir = super::super::tests::part_with_history(keywords, &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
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
    let (base, edge, bend) = (
        by_name(&timeline, "Base"),
        by_name(&timeline, "Edge"),
        by_name(&timeline, "Bend"),
    );
    let record = |at: usize| timeline.features[at].native_ref.clone().unwrap();
    let (edge_record, bend_record) = (record(edge), record(bend));
    let (edge_id, base_id) = (
        timeline.features[edge].id.clone(),
        timeline.features[base].id.clone(),
    );

    // The base flange's sketch: a 10 by 10 square in the plane z = 0.
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let at = |corner: [f64; 2]| {
        FinitePoint2::new(cadmpeg_ir::math::Point2::new(corner[0], corner[1])).unwrap()
    };
    let ids = (0..4)
        .map(|index| SketchEntityId::mint(format!("synthetic:test:id#l{index}")).unwrap())
        .collect::<Vec<_>>();
    let entities = ids
        .iter()
        .enumerate()
        .map(|(index, id)| SketchEntity {
            id: id.clone(),
            sketch: sketch.clone(),
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: at(corners[index]),
                end: at(corners[(index + 1) % 4]),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        })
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

    // The rule of the template, 1.5 mm thick with a 2 mm bend.
    let template = "synthetic:test:record#template".to_owned();
    let rule = SheetMetalRule {
        id: cadmpeg_ir::design::ids::SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "model", "sheet-metal-rule"),
            cadmpeg_ir::ids::IdentityKey::encode_segment("rule"),
        )),
        scope: ir.design.scopes[0].definition.clone(),
        name: None,
        thickness: None,
        bend: BendSpec {
            radius: None,
            radius_side: None,
            relief: None,
        },
        allowance: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: cadmpeg_ir::native::native_record_id(template.clone()),
    };
    timeline.features[base].definition.operation =
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::Wall {
                profile: selection(vec![pick(PickTarget::Sketch(sketch.clone()))]).unwrap(),
                thickness: Some(Dimension::Literal(PositiveLength::new(1.5).unwrap())),
                side: Some(NormalSide::Along),
                rule: Some(rule.id.clone()),
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }));

    let owned = |name: &str| {
        entries
            .owned(&timeline.features[bend].id, name)
            .unwrap()
            .clone()
    };
    let parameters = [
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
            &cadmpeg_core::json!({"length": 1, "mass": 0, "angle": 0, "time": 0}),
            2.0,
        ),
    ];
    let templates = [TemplateDimensions {
        feature: template,
        thickness: Some(0.0015),
        radius: Some(0.002),
    }];
    let flanges = [EdgeFlange {
        feature: edge_record.to_string(),
        source: Some(33),
        bend: Some(bend_record.to_string()),
        form: Some(Form {
            position: Some(Position::MaterialInside),
            datum: Some(Datum::OuterSharp),
        }),
        picks: Some(EdgePicks {
            faces: [[0.005, 0.005, 0.0], [0.005, 0.0, 0.000_75]],
            edge: [0.005, 0.0, 0.0],
        }),
    }];
    let rules = [rule];
    let solid = cube_with_bend(2.0, 3.5);
    let brep = Brep {
        surfaces: &solid.geometry.surfaces,
        faces: &solid.geometry.faces,
        loops: &solid.geometry.loops,
        coedges: &solid.geometry.coedges,
        edges: &solid.geometry.edges,
        vertices: &solid.geometry.vertices,
        points: &solid.geometry.points,
    };
    let inputs = Inputs {
        edge_flanges: &flanges,
        rules: &rules,
        templates: &templates,
        parameters: &parameters,
        histories: &native.feature_histories,
        entries: &entries,
        entities: &entities,
        stated: &read,
    };
    let key = cadmpeg_ir::codec_name!("sldprt:retained_setting");
    let value = NativeOption::Text(Dimension::Literal(NonBlankString::new("stored").unwrap()));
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
    assert!(typed.unprojected.is_empty(), "{:?}", typed.unprojected);

    assert_eq!(typed.notes.len(), 1);
    assert_eq!(
        typed.notes[0].code,
        SldprtLossCode::DesignSheetFlangeReliefUnread.kind()
    );
    assert_eq!(
        timeline.features[edge].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::SheetMetal(sheet) = &timeline.features[edge].definition.operation else {
        panic!("sheet metal")
    };
    assert_eq!(sheet.native_options.get(&key), Some(&value));
    assert_eq!(sheet.source_settings.get(&key), Some(&value));
    let SheetMetalKind::Flange(flange) = &sheet.kind else {
        panic!("flange")
    };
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
            within: Some(NativeOwner::Feature(edge_id.clone()))
        }
    );
    assert_ne!(edge_id, base_id);
    let (ring, _) = polygon(&inputs, &sketch).expect("the base flange's polygon");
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
fn localized_bookkeeping_kinds_leave_the_sheet_unchanged() {
    for (kind, unchanged) in [
        ("sldprt:Blech", true),
        ("sldprt:Abwicklung", true),
        ("sldprt:Skizzen-Transformation", true),
        ("sldprt:Zuschnittslistenelement", true),
        ("sldprt:Kante-Lasche", false),
        ("sldprt:Blechkantenrand", false),
        ("sldprt:Ecke brechen", false),
    ] {
        let feature: Feature = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "sldprt:model:feature#900:7",
            "definition": {"operation": {"kind": "native", "value": {
                "kind": kind, "native_options": {}, "source_settings": {}
            }}}
        }))
        .unwrap();
        assert_eq!(leaves_sheet(&feature), unchanged, "{kind}");
    }
}
