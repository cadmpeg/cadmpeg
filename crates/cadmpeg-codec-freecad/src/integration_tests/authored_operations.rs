// SPDX-License-Identifier: Apache-2.0

use crate::FcstdCodec;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const LENGTH_TOLERANCE: f64 = 1.0e-12;
const ANGLE_TOLERANCE: f64 = 1.0e-12;

fn shape_occurrences(
    decoded: &cadmpeg_ir::DecodeResult,
) -> Vec<crate::topology_transfer::TopologyOccurrence> {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let namespace = decoded.ir().native.namespace_any("fcstd").unwrap();
    let properties = namespace
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    // The payloads of the current model: the records of every other payload
    // left the geometry for a state or the native record (§5.4).
    let mut payloads = crate::test_support::shape_payloads(decoded.ir());
    payloads.retain(|payload| {
        let key = crate::native::id_key(&payload.id);
        decoded.ir().geometry.bodies.iter().any(|body| {
            crate::native::payload_of(body.id.as_str(), |candidate| candidate == key).is_some()
        })
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let mut ir = decoded.ir().clone();
    let mut occurrences = Vec::new();
    for payload in &payloads {
        let owner = &properties
            .iter()
            .find(|p| p.id == payload.property)
            .unwrap()
            .owner;
        occurrences.extend(
            crate::topology_transfer::transfer(&ctx, &mut ir, payload, owner, &mut Vec::new())
                .unwrap(),
        );
    }
    occurrences
}

#[test]
fn authored_core_operations_keep_feature_operands_and_parameters() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
    use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_operations.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let operation = |name: &str| json::to_value(&feature(name).definition.operation).unwrap();
    let properties = ir
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let property = |owner: &str, name: &str| {
        properties
            .iter()
            .find(|property| {
                property.owner == crate::native::native_id("object", owner) && property.name == name
            })
            .unwrap_or_else(|| panic!("{owner}.{name}"))
    };
    let assert_link = |owner: &str, name: &str, target: &str, selectors: &[&str]| {
        let [Some(link)] = property(owner, name).links() else {
            panic!("{owner}.{name}")
        };
        assert_eq!(
            link.object(),
            Some(crate::native::native_id("object", target).as_str())
        );
        assert_eq!(link.subelements(), selectors);
        assert!(link.document().is_none());
    };
    let entries = ir
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::EntryRecord>("entries")
        .unwrap();
    let occurrences = shape_occurrences(&decoded);
    let topology = |owner: &str, kind: &str, index| {
        occurrences
            .iter()
            .find(|item| {
                item.property == property(owner, "Shape").id
                    && item.indexed_name == kind
                    && item.source_index == index
            })
            .unwrap()
            .topology_id
            .as_str()
    };
    for (name, kind) in [
        ("Revolution", "revolve"),
        ("SymmetricExtrusion", "extrude"),
        ("Loft", "loft"),
        ("Sweep", "sweep"),
        ("PartFillet", "fillet"),
        ("PartChamfer", "chamfer"),
        ("Thickness", "shell"),
        ("Mirror", "pattern"),
        ("Draft", "draft"),
        ("Hole", "hole"),
        ("LinearPattern", "pattern"),
    ] {
        assert_eq!(operation(name)["kind"], kind, "{name}");
    }
    assert_link("Revolution", "Source", "RevolutionProfile", &[]);
    assert_eq!(
        operation("Revolution")["value"]["profile"]["picks"]["value"][0]["target"]["value"],
        "fcstd:design:sketch#RevolutionProfile"
    );
    assert_link("SymmetricExtrusion", "Base", "ExtrusionProfile", &[]);
    assert_eq!(
        operation("SymmetricExtrusion")["value"]["profile"]["picks"]["value"][0]["target"]["value"],
        feature("ExtrusionProfile").id.as_str()
    );
    let loft = operation("Loft");
    let sections = loft["value"]["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 2);
    let native_sections = property("Loft", "Sections").links();
    for (index, name) in ["LoftSectionA", "LoftSectionB"].into_iter().enumerate() {
        assert_eq!(
            sections[index]["form"]["picks"]["value"][0]["target"]["value"],
            feature(name).id.as_str()
        );
        assert_eq!(
            native_sections[index].as_ref().unwrap().object(),
            Some(crate::native::native_id("object", name).as_str())
        );
    }
    let sweep = operation("Sweep");
    assert_eq!(
        sweep["value"]["section"]["picks"]["value"][0]["target"]["value"],
        feature("SweepSection").id.as_str()
    );
    assert_link("Sweep", "Sections", "SweepSection", &[]);
    assert_link("Sweep", "Spine", "SweepSpine", &["Edge1", "Edge2"]);
    let path = sweep["value"]["path"]["picks"]["value"].as_array().unwrap();
    assert_eq!(path.len(), 2);
    for (index, pick) in path.iter().enumerate() {
        assert_eq!(
            pick["resolved"][0]["value"],
            topology("SweepSpine", "Edge", index + 1)
        );
    }
    assert_link("Mirror", "Source", "MirrorBase", &[]);
    let mirror = operation("Mirror");
    let selected_body = mirror["value"]["seeds"]["bodies"]["picks"]["value"][0]["resolved"][0]
        ["value"]
        .as_str()
        .unwrap();
    let mirror_state = crate::test_support::state_of(ir, "MirrorBase", false).unwrap();
    assert!(mirror_state
        .geometry
        .bodies
        .iter()
        .any(|body| body.id.as_str() == selected_body));
    assert_link("Draft", "Base", "DraftBase", &["Face1", "Face2"]);
    assert_link("Draft", "NeutralPlane", "DatumPlane", &[""]);
    assert_link("Draft", "PullDirection", "DatumAxis", &[""]);
    let draft = operation("Draft");
    let draft_state = crate::test_support::state_of(ir, "DraftBase", false).unwrap();
    let draft_picks = draft["value"]["sets"][0]["faces"]["picks"]["value"]
        .as_array()
        .unwrap();
    assert_eq!(draft_picks.len(), 2);
    let mut resolved_faces = std::collections::BTreeSet::new();
    for pick in draft_picks {
        let resolved = pick["resolved"][0]["value"].as_str().unwrap();
        assert_eq!(pick["resolved"][0]["kind"], "face");
        assert!(draft_state
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == resolved));
        assert!(!ir
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == resolved));
        resolved_faces.insert(resolved);
    }
    assert_eq!(resolved_faces.len(), 2);
    assert_eq!(draft["value"]["neutral"]["resolved"]["normal"]["z"], 1.0);
    assert_eq!(draft["value"]["pull"]["resolved"]["z"], -1.0);
    assert_link("Thickness", "Faces", "ThicknessBase", &["Face6"]);
    assert_eq!(
        operation("Thickness")["value"]["removed"]["picks"]["value"][0]["resolved"][0]["value"],
        topology("ThicknessBase", "Face", 6)
    );
    assert_link("Hole", "Profile", "HoleProfile", &[]);
    assert_eq!(
        operation("Hole")["value"]["positions"]["value"]["points"]["picks"]["value"][0]["target"]
            ["value"],
        "fcstd:design:sketch#HoleProfile"
    );
    assert_link("LinearPattern", "Originals", "PatternBase", &[]);
    assert_link("LinearPattern", "Direction", "DatumAxis", &[""]);
    assert_eq!(
        operation("LinearPattern")["value"]["seeds"]["features"]["picks"]["value"][0]["target"]
            ["value"],
        feature("PatternBase").id.as_str()
    );
    for (name, pointer, expected) in [
        ("Revolution", "/value/span/kind", "symmetric"),
        ("Revolution", "/value/output/body/kind", "sheet"),
        // Only its forward half has a taper.
        ("SymmetricExtrusion", "/value/span/kind", "between"),
        ("SymmetricExtrusion", "/value/draft/end/kind", "negated"),
        ("SymmetricExtrusion", "/value/output/body/kind", "solid"),
        ("Sweep", "/value/controls/orientation/kind", "frenet"),
        ("Sweep", "/value/transition/kind", "carried"),
        ("PartChamfer", "/value/sets/0/size/kind", "distances"),
        ("Thickness", "/value/join/kind", "round"),
        ("Hole", "/value/shape/head/kind", "countersink"),
        ("Hole", "/value/shape/bottom/kind", "drill_point"),
        ("LinearPattern", "/value/layout/kind", "linear"),
    ] {
        assert_eq!(
            operation(name)
                .pointer(pointer)
                .and_then(serde_json::Value::as_str),
            Some(expected),
            "{name}: {pointer}"
        );
    }
    for (name, pointer, expected) in [
        ("Revolution", "/value/axis/resolved/direction/y", 1.0),
        ("SymmetricExtrusion", "/value/span/start/value/value", 6.0),
        ("SymmetricExtrusion", "/value/span/end/value/value", 6.0),
        (
            "SymmetricExtrusion",
            "/value/direction/direction/resolved/z",
            1.0,
        ),
        ("PartFillet", "/value/sets/0/section/size/value/value", 2.0),
        ("PartChamfer", "/value/sets/0/size/value/first/value", 1.5),
        ("PartChamfer", "/value/sets/0/size/value/second/value", 2.5),
        ("Mirror", "/value/layout/value/plane/resolved/normal/x", 1.0),
        (
            "LinearPattern",
            "/value/layout/value/first/direction/resolved/z",
            -1.0,
        ),
        ("DatumPlane", "/value/element/value/resolved/origin/z", 4.0),
        ("DatumAxis", "/value/element/value/resolved/origin/x", 2.0),
        ("DatumAxis", "/value/element/value/resolved/origin/y", 3.0),
        ("DatumPoint", "/value/element/value/0/resolved/x", 4.0),
        ("DatumPoint", "/value/element/value/0/resolved/y", 5.0),
        ("DatumPoint", "/value/element/value/0/resolved/z", 6.0),
        (
            "DatumCoordinateSystem",
            "/value/element/value/resolved/origin/x",
            7.0,
        ),
        (
            "DatumCoordinateSystem",
            "/value/element/value/resolved/origin/y",
            8.0,
        ),
        (
            "DatumCoordinateSystem",
            "/value/element/value/resolved/origin/z",
            9.0,
        ),
    ] {
        let actual = operation(name)
            .pointer(pointer)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_else(|| panic!("{name}: {pointer}"));
        assert!(
            (actual - expected).abs() < LENGTH_TOLERANCE,
            "{name}: {pointer}"
        );
    }
    assert_eq!(
        operation("SymmetricExtrusion").pointer("/value/draft/start"),
        None
    );
    for (owner, name, expected) in [
        ("Revolution", "Angle", 225_f64.to_radians()),
        ("SymmetricExtrusion", "TaperAngle", 3_f64.to_radians()),
        ("Thickness", "Value", 1.25),
        ("Draft", "Angle", 5_f64.to_radians()),
        ("Hole", "Diameter", 6.0),
        ("Hole", "Depth", 7.0),
        ("Hole", "HoleCutDiameter", 10.0),
        ("Hole", "HoleCutCountersinkAngle", 82_f64.to_radians()),
        ("Hole", "DrillPointAngle", 118_f64.to_radians()),
        ("LinearPattern", "Length", 24.0),
        ("PatternBase", "Length", 4.0),
        ("PatternBase", "Width", 4.0),
        ("PatternBase", "Height", 8.0),
    ] {
        assert!(ir.design.parameters.iter().any(|parameter| parameter.owner == Some(ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(ParameterValue::Number(value)) if (value.get() - expected).abs() < ANGLE_TOLERANCE)), "{owner}.{name}");
    }
    assert_eq!(loft["value"]["shape"]["ruled"]["value"], true);
    assert_eq!(loft["value"]["shape"]["closed"]["value"], false);
    assert!(ir.design.parameters.iter().any(|parameter| parameter.owner
        == Some(ParameterOwner::Feature(feature("Loft").id.clone()))
        && parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "MaxDegree")
        && matches!(parameter.value, Some(ParameterValue::Integer(4)))));
    assert!(ir.design.parameters.iter().any(|parameter| parameter.owner
        == Some(ParameterOwner::Feature(feature("LinearPattern").id.clone()))
        && parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "Occurrences")
        && matches!(parameter.value, Some(ParameterValue::Integer(4)))));
    for (name, base, treatment) in [
        ("PartFillet", "DressupBase", [2.0, 2.0]),
        ("PartChamfer", "ChamferBase", [1.5, 2.5]),
    ] {
        assert_link(name, "Base", base, &[]);
        let edge_property = property(name, "Edges");
        let [entry_name] = edge_property.side_entries() else {
            panic!("edges")
        };
        let data = entries
            .iter()
            .find(|entry| entry.name() == entry_name)
            .unwrap()
            .data();
        assert_eq!(u32::from_le_bytes(data[0..4].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(data[4..8].try_into().unwrap()), 1);
        for (bytes, expected) in data[8..24].chunks_exact(8).zip(treatment) {
            assert_eq!(f64::from_le_bytes(bytes.try_into().unwrap()), expected);
        }
        assert_eq!(data.len(), 24);
        let op = operation(name);
        let edge = op["value"]["sets"][0]["edges"]["picks"]["value"][0]["resolved"][0]["value"]
            .as_str()
            .unwrap();
        assert_eq!(edge, topology(base, "Edge", 1));
        let state = crate::test_support::state_of(ir, base, false).unwrap();
        let [body] = state.geometry.bodies.as_slice() else {
            panic!("{base} body")
        };
        let in_body = state
            .geometry
            .stated_body_regions(&body.id)
            .flat_map(cadmpeg_ir::topology::Region::stated_shells)
            .flat_map(|id| state.geometry.stated_shell_faces(id))
            .flat_map(|face| face.loops.stated())
            .filter_map(|id| state.geometry.loops.iter().find(|item| &item.id == id))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|id| state.geometry.coedges.iter().find(|item| &item.id == id))
            .any(|coedge| coedge.edge.as_str() == edge);
        assert!(in_body, "{name}: selected edge belongs to {base}");
    }
    for (name, circle) in [("RevolutionProfile", false), ("HoleProfile", true)] {
        let sketch = ir
            .design
            .sketches
            .iter()
            .find(|sketch| sketch.owner == feature(name).id)
            .unwrap();
        let entities = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .collect::<Vec<_>>();
        let [entity] = entities.as_slice() else {
            panic!("{name}")
        };
        match (&entity.definition, circle) {
            (EntityDefinition::Free(PlanarCurve::Line { start, end }), false) => {
                assert_eq!(
                    [start.get().u, start.get().v, end.get().u, end.get().v],
                    [4.0, 0.0, 8.0, 0.0]
                );
            }
            (EntityDefinition::Free(PlanarCurve::Circle { center, radius }), true) => {
                assert_eq!(
                    [center.get().u, center.get().v, radius.get()],
                    [12.0, 9.0, 3.0]
                );
                let SketchPlane::Placed(plane) = &sketch.plane else {
                    panic!("plane")
                };
                assert!(
                    (plane.resolved.as_ref().unwrap().origin.get().z - 10.0).abs()
                        < LENGTH_TOLERANCE
                );
            }
            _ => panic!("{name} geometry"),
        }
    }
}

#[test]
fn auxiliary_sweep_path_resolves_selected_native_edges() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::SweepOrientation;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::Picks;
    let bytes = crate::test_support::test_archive::rewrite_entry(
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_operations.FCStd"),
        "Document.xml",
        |entry| {
            let document = String::from_utf8(entry.to_vec()).unwrap();
            let start = document.find("<Object name=\"Sweep\">").unwrap();
            let end = start + document[start..].find("</Object>").unwrap();
            let sweep = document[start..end]
                .replace("Properties Count=\"13\"", "Properties Count=\"15\"")
                .replace(
                    "name=\"Frenet\" type=\"App::PropertyBool\"",
                    "name=\"AuxiliaryCurvilinear\" type=\"App::PropertyBool\"",
                );
            let spine = sweep.find("<Property name=\"Spine\"").unwrap();
            let after = spine + sweep[spine..].find("</Property>").unwrap() + "</Property>".len();
            let auxiliary =
                sweep[spine..after].replace("name=\"Spine\"", "name=\"AuxiliarySpine\"");
            let sweep = [
                &sweep[..after],
                &auxiliary,
                "<Property name=\"Mode\" type=\"App::PropertyEnumeration\"><Integer value=\"3\"/></Property>",
                &sweep[after..],
            ]
            .concat();
            [&document[..start], &sweep, &document[end..]]
                .concat()
                .replace(
                    "type=\"Part::Sweep\" name=\"Sweep\"",
                    "type=\"PartDesign::AdditivePipe\" name=\"Sweep\"",
                )
                .into_bytes()
        },
    );
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let properties = decoded
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let sweep_object_id = crate::native::native_id("object", "Sweep");
    let occurrences = shape_occurrences(&decoded);
    let spine_object_id = crate::native::native_id("object", "SweepSpine");
    let shape_id = properties
        .iter()
        .find(|property| property.owner == spine_object_id && property.name == "Shape")
        .expect("authored spine shape property")
        .id
        .clone();
    let expected = [1, 2]
        .into_iter()
        .map(|index| {
            let id = occurrences
                .iter()
                .find(|occurrence| {
                    occurrence.property == shape_id
                        && occurrence.indexed_name == "Edge"
                        && occurrence.source_index == index
                })
                .expect("authored spine edge topology");
            cadmpeg_ir::ids::EdgeId::mint(id.topology_id.clone()).unwrap()
        })
        .collect::<Vec<_>>();
    let sweep = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(sweep_object_id.as_str())
        })
        .unwrap();
    let Operation::Sweep(sweep) = &sweep.definition.operation else {
        panic!("sweep")
    };
    let Some(SweepOrientation::Curve {
        path,
        tangent: Some(Dimension::Literal(false)),
        curvilinear: Some(Dimension::Literal(true)),
    }) = &sweep.controls.orientation
    else {
        panic!("auxiliary path")
    };
    let Picks::Named(picks) = &path.picks else {
        panic!("named path")
    };
    let edges = picks
        .as_slice()
        .iter()
        .map(|pick| match pick.resolved.as_deref() {
            Some([EntityRef::Edge(edge)]) => edge.clone(),
            _ => panic!("unresolved path edge"),
        })
        .collect::<Vec<_>>();
    assert_eq!(edges, expected);
}

#[test]
fn authored_core_operation_bodies_match_source_dimensions() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

    const VOLUME_TOLERANCE: f64 = 1.0e-5;
    const AREA_TOLERANCE: f64 = 1.0e-5;
    const BOX_TOLERANCE: f64 = 1.0e-6;
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_operations.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let pi = std::f64::consts::PI;
    let box_measures = |x: f64, y: f64, z: f64| (x * y * z, 2.0 * (x * y + x * z + y * z));
    let rows = [
        (
            "DressupBase",
            box_measures(20.0, 16.0, 10.0),
            [0.0, 0.0, 0.0, 20.0, 16.0, 10.0],
        ),
        (
            "ChamferBase",
            box_measures(18.0, 12.0, 9.0),
            [0.0, 0.0, 0.0, 18.0, 12.0, 9.0],
        ),
        (
            "ThicknessBase",
            box_measures(16.0, 14.0, 8.0),
            [0.0, 0.0, 0.0, 16.0, 14.0, 8.0],
        ),
        (
            "MirrorBase",
            (pi * 3.0 * 3.0 * 10.0, 2.0 * pi * 3.0 * (3.0 + 10.0)),
            [9.0, -3.0, 0.0, 15.0, 3.0, 10.0],
        ),
        (
            "Mirror",
            (pi * 3.0 * 3.0 * 10.0, 2.0 * pi * 3.0 * (3.0 + 10.0)),
            [-15.0, -3.0, 0.0, -9.0, 3.0, 10.0],
        ),
        (
            "DraftBase",
            box_measures(20.0, 15.0, 10.0),
            [0.0, 0.0, 0.0, 20.0, 15.0, 10.0],
        ),
        (
            "HoleBase",
            box_measures(24.0, 18.0, 10.0),
            [0.0, 0.0, 0.0, 24.0, 18.0, 10.0],
        ),
        (
            "PatternBase",
            box_measures(4.0, 4.0, 8.0),
            [0.0, 0.0, 0.0, 4.0, 4.0, 8.0],
        ),
        (
            "LinearPattern",
            (
                4.0 * 4.0 * 32.0,
                2.0 * (4.0 * 4.0 + 4.0 * 32.0 + 4.0 * 32.0),
            ),
            [0.0, 0.0, -24.0, 4.0, 4.0, 8.0],
        ),
        (
            "Loft",
            (pi * 4.0 * 4.0 * 14.0, 2.0 * pi * 4.0 * (4.0 + 14.0)),
            [-4.0, -4.0, 0.0, 4.0, 4.0, 14.0],
        ),
    ];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    // A free feature's result is a body of the current model; a Body
    // member's is the state after it, which an evaluation or the Body's
    // current state holds (§5.4).
    let result = |name: &str| {
        let ir = crate::test_support::state_of(decoded.ir(), name, false)
            .unwrap_or_else(|| panic!("{name}: no state"));
        let [body] = ir.geometry.bodies.as_slice() else {
            panic!("{name}: expected one body")
        };
        let report = Measurer::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        )
        .measure(
            &ctx,
            &Selection {
                bodies: vec![body.id.clone()],
                ..Selection::default()
            },
        )
        .unwrap();
        report
            .bodies()
            .iter()
            .find(|row| row.body() == body.id.as_str())
            .unwrap()
            .clone()
    };
    for (name, (expected_volume, expected_area), bounds) in rows {
        let body = result(name);
        let volume = body.volume().as_ref().unwrap().measured().unwrap();
        let area = body.area().as_ref().unwrap().measured().unwrap();
        assert!(
            (volume.value().value.get() - expected_volume).abs() < VOLUME_TOLERANCE,
            "{name}: volume"
        );
        assert!(
            (area.value().value.get() - expected_area).abs() < AREA_TOLERANCE,
            "{name}: area"
        );
        let bbox = body.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(bounds)
        {
            assert!(
                (actual.get() - expected).abs() < BOX_TOLERANCE,
                "{name}: bbox"
            );
        }
    }
    let revolution = result("Revolution");
    let cadmpeg_measure::value::Quantity::Unavailable(volume) =
        revolution.volume().as_ref().expect("Revolution volume")
    else {
        panic!("Revolution: an open surface has no volume")
    };
    assert_eq!(
        volume.reason(),
        cadmpeg_measure::reason::UnavailableReason::VolumeShellOpen
    );
    assert_eq!(
        volume.category(),
        cadmpeg_measure::reason::Category::Undefined
    );
    let surface_area = revolution.area().as_ref().unwrap().measured().unwrap();
    assert!(
        (surface_area.value().value.get() - 30.0 * pi).abs() < AREA_TOLERANCE,
        "Revolution: surface area"
    );
    let revolution_bbox = revolution.bbox().measured().unwrap().value();
    let revolution_x_min = 8.0 * (5.0 * pi / 8.0).cos();
    for (actual, expected) in revolution_bbox
        .min
        .coordinates()
        .into_iter()
        .chain(revolution_bbox.max.coordinates())
        .zip([revolution_x_min, 0.0, -8.0, 8.0, 0.0, 8.0])
    {
        assert!(
            (actual.get() - expected).abs() < BOX_TOLERANCE,
            "Revolution: bbox"
        );
    }
    ctx.finish_session().unwrap();
}
