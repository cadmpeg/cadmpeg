// SPDX-License-Identifier: Apache-2.0
//! Dimensions whose scalars stand after or outside the object of their feature.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use super::*;
use crate::carchive::reader::{NestedFeature, PlaneObject, SketchPlanePointer};
use crate::design_read::parameters::Parameter;
use crate::design_v11::parameters::repeats::{shown_records, Shown};
use crate::design_v11::parameters::{Decoded, Entries, NamedScalar, Readings};
use crate::native::SldprtNative;
use crate::records::{FeatureInputScalar, FeatureInputScalarRole};
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use crate::resolved_features::profiles::ExactProfiles;

/// A tool whose dimensions are `D1` and `Depth`, and a sketch and a plane.
fn part() -> (cadmpeg_ir::CadIr, SldprtNative) {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Tool1" id="8"><Dimension Name="D1">6</Dimension><Dimension Name="Depth">6</Dimension></Feature><Sketch Name="Sketch1" id="9"/><Feature Name="Plane1" id="10"/></Keywords>"#,
        &[
            ("moFormToolInstance_c", "Tool1", 8),
            ("moProfileFeature_c", "Sketch1", 9),
            ("moRefPlane_c", "Plane1", 10),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    (ir, native)
}

/// Where the name of the feature `name` stands in the lane.
fn start(native: &SldprtNative, name: &str) -> usize {
    let mut names = native.feature_input_lanes[0].names.iter();
    let name = names.find(|candidate| candidate.value == name);
    usize::try_from(name.unwrap().offset).unwrap()
}

/// Adds a scalar with the name `name` and the value `metres` at `at` to the lane.
fn add(native: &mut SldprtNative, at: usize, name: &str, metres: f64) {
    let lane = &mut native.feature_input_lanes[0];
    let (parent, id) = (lane.id.clone(), format!("name#{at}:{name}:{metres}"));
    let offset = u64::try_from(at).unwrap();
    let named = crate::test_support::records::input_name(&id, &parent, offset, name);
    lane.names.push(named);
    lane.scalars.push(FeatureInputScalar {
        id: format!("scalar#{at}:{name}:{metres}"),
        parent,
        feature_ref: None,
        ordinal: 0,
        offset,
        object_id: None,
        name: id,
        value: FiniteReal::new(metres),
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    });
}

/// The readings of a lane whose added scalars are lengths.
fn decoded<'a>(native: &'a SldprtNative, read: &'a [Parameter]) -> Decoded<'a> {
    let lanes = &native.feature_input_lanes;
    let mut decoded = Decoded::new(read, lanes, &std::collections::HashMap::default());
    for scalar in &lanes[0].scalars {
        if let Some(value) = scalar.value.map(FiniteReal::get) {
            let length = Statement::Parameter(StatedParameter::Length(value));
            decoded.stated.insert(scalar.id.as_str(), length);
        }
    }
    decoded
}

/// The values, in metres, that `decoded` holds for the dimension `name` of the tool.
fn held(native: &SldprtNative, decoded: &Decoded<'_>, name: &str) -> Vec<Option<f64>> {
    let mut records = native.feature_histories[0].features.iter();
    let tool = records.find(|record| record.name == "Tool1").unwrap();
    let scalars = decoded.named.get(&(tool.id.as_str(), name));
    let scalars = scalars.into_iter().flatten();
    scalars.map(|scalar| scalar.value).collect()
}

#[test]
fn a_dimension_after_a_feature_in_place_is_of_the_feature_around_it() {
    let (_, mut native) = part();
    let sketch = start(&native, "Sketch1");
    add(&mut native, sketch + 1, "D1", 0.004);
    add(&mut native, sketch + 3, "D1", 0.006);
    let mut exact = ExactProfiles::default();
    let lane = native.feature_input_lanes[0].id.clone();
    let mut read = |parent| {
        let sketch = NestedFeature {
            parent,
            at: sketch - 1,
            end: sketch + 2,
            headed: false,
        };
        walk_of(&mut exact, &lane).nested_features = vec![sketch];
        let mut decoded = decoded(&native, &[]);
        let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
        decoded.hold_dimensions_after_nested(histories, lanes, &exact);
        held(&native, &decoded, "D1")
    };
    assert_eq!(read(8), [Some(0.006)]);
    assert!(read(77).is_empty());
}

/// A revolution shows a length of its sketch about its axis. The wall of a revolution is a length
/// of its own.
#[test]
fn a_length_in_a_revolution_with_the_text_of_its_sketch_is_that_of_the_sketch() {
    let read = |class: &str, shown: &str, child: u32| {
        let (_, mut native) = part();
        let sketch = start(&native, "Sketch1");
        add(&mut native, sketch + 3, "D1", 0.006);
        let [tool, inner, _] = &mut native.feature_histories[0].features[..] else {
            panic!("three records")
        };
        tool.input_class = Some(class.to_owned());
        let name = cadmpeg_core::text::NonBlankString::new("D1".to_owned()).unwrap();
        inner.parameters.insert(name, shown.to_owned());
        let mut exact = ExactProfiles::default();
        let lane = &native.feature_input_lanes[0].id;
        let nested = NestedFeature {
            parent: 8,
            at: sketch - 1,
            end: sketch + 2,
            headed: false,
        };
        walk_of(&mut exact, lane).nested_features = vec![nested];
        walk_of(&mut exact, lane).feature_children = vec![(8, vec![child])];
        let mut decoded = decoded(&native, &[]);
        let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
        decoded.hold_dimensions_after_nested(histories, lanes, &exact);
        held(&native, &decoded, "D1")
    };
    assert!(read("moRevolution_c", "<MOD-DIAM>6", 9).is_empty());
    for (class, shown, child) in [
        ("moRevolution_c", "7", 9),
        ("moRevolution_c", "6", 10),
        ("moRevolutionThin_c", "6", 9),
    ] {
        assert_eq!(read(class, shown, child), [Some(0.006)], "{class}");
    }
}

#[test]
fn a_feature_shows_the_dimensions_of_its_sketch_and_of_the_plane_of_the_sketch() {
    let (_, native) = part();
    let lane = &native.feature_input_lanes[0];
    let mut exact = ExactProfiles::default();
    let site = start(&native, "Sketch1") + 1;
    walk_of(&mut exact, &lane.id).feature_children = vec![(8, vec![9])];
    let plane = Some(PlaneObject {
        start: site,
        end: site,
        feature: Some(10),
    });
    walk_of(&mut exact, &lane.id).sketch_planes = vec![SketchPlanePointer { site, plane }];
    let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
    let shown = shown_records(histories, &[], lanes, &exact);
    let [tool, sketch, plane] = &histories[0].features[..] else {
        panic!("three records")
    };
    assert_eq!(shown.records[tool.id.as_str()], [sketch.id.as_str()]);
    assert_eq!(shown.records[sketch.id.as_str()], [plane.id.as_str()]);
    assert!(!shown.records.contains_key(plane.id.as_str()));
    assert_eq!(shown.assumed.len(), 2);
    let reached = shown.reached(&tool.id);
    assert_eq!(
        reached,
        [(sketch.id.as_str(), true), (plane.id.as_str(), true)]
    );

    // A child that is no sketch, and a plane whose pointer stands in no sketch.
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).feature_children = vec![(8, vec![10])];
    let site = start(&native, "Plane1") + 1;
    let plane = Some(PlaneObject {
        start: site,
        end: site,
        feature: Some(8),
    });
    walk_of(&mut exact, &lane.id).sketch_planes = vec![SketchPlanePointer { site, plane }];
    let shown = shown_records(histories, &[], lanes, &exact);
    assert!(shown.records.is_empty());
}

/// The value, in millimetres, of the dimension `Depth`, which shows `6`, where the lane holds
/// `lengths` under that name, and whether its owner is noted as assumed.
fn depth(lengths: &[f64]) -> (bool, bool) {
    let (ir, mut native) = part();
    let at = start(&native, "Plane1") + 1;
    for length in lengths {
        add(&mut native, at, "Depth", *length);
        add(&mut native, at, "D1", *length);
    }
    let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
    let read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        histories,
    )
    .unwrap();
    let mut decoded = decoded(&native, &read);
    decoded.hold_dimensions_by_name(histories, lanes, &Shown::default());
    assert!(held(&native, &decoded, "D1").is_empty());
    let unit = Some(cadmpeg_ir::design::units::UnitSymbol::Mm);
    let readings = Readings::new(decoded, unit, Some(2), std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    let (parameters, notes, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let mut parameters = parameters.iter();
    let depth = parameters.find(|parameter| {
        parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "Depth")
    });
    let charged = note_of(&notes, SldprtLossCode::DesignParameterOwnerAssumed).is_some();
    (depth.unwrap().value.is_some(), charged)
}

#[test]
fn a_dimension_with_its_own_name_takes_the_one_value_of_that_name_that_shows_its_number() {
    assert_eq!(depth(&[0.006]), (true, true));
    assert_eq!(depth(&[0.006, 0.028, 0.006]), (true, true));
    assert_eq!(depth(&[0.028]), (false, false));
    assert_eq!(depth(&[0.006, 0.006_001]), (false, false));
    assert_eq!(depth(&[]), (false, false));
}

/// A record that the feature repeats and that has the same text gives the value instead.
#[test]
fn a_dimension_of_a_repeated_record_is_not_taken_by_name() {
    let (_, mut native) = part();
    let at = start(&native, "Plane1") + 1;
    add(&mut native, at, "Depth", 0.006);
    let mut repeats = |text: &str| {
        let features = &mut native.feature_histories[0].features;
        let name = cadmpeg_core::text::NonBlankString::new("Depth".to_owned()).unwrap();
        features[1].parameters.insert(name, text.to_owned());
        let (tool, sketch) = (features[0].id.clone(), features[1].id.clone());
        let mut shown = Shown::default();
        shown.records.insert(&tool, vec![&sketch]);
        let mut decoded = decoded(&native, &[]);
        let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
        decoded.hold_dimensions_by_name(histories, lanes, &shown);
        !decoded.by_name.contains_key(&(tool.as_str(), "Depth"))
    };
    assert!(repeats("6"));
    assert!(!repeats("7"));
}

/// How the tool and the sketch show `Depth`, and what the records store of it.
#[derive(Clone)]
struct Repeat {
    shown: &'static str,
    text: &'static str,
    sketch: Option<f64>,
    tool: Option<f64>,
    kind: Option<ValueKind>,
    assumed: bool,
    /// The stored `Value` property of the dimension of the tool.
    property: Option<&'static str>,
}

/// Whether the dimension of the tool takes a length, whether the owner is noted as assumed, and
/// whether the dimension counts as one that repeats another.
fn repeat(case: &Repeat) -> (bool, bool, bool) {
    let (ir, mut native) = part();
    let name = cadmpeg_core::text::NonBlankString::new("Depth".to_owned()).unwrap();
    let features = &mut native.feature_histories[0].features;
    features[1]
        .parameters
        .insert(name.clone(), case.text.to_owned());
    features[0]
        .parameters
        .insert(name.clone(), case.shown.to_owned());
    if let Some(value) = case.property {
        let key = cadmpeg_core::text::NonBlankString::new("Value".to_owned()).unwrap();
        let properties = features[0]
            .dimension_properties
            .entry(name.to_string())
            .or_default();
        properties.insert(key, value.to_owned());
    }
    let histories = &native.feature_histories;
    let [tool, sketch, _] = &histories[0].features[..] else {
        panic!("three records")
    };
    let mut decoded = decoded(&native, &[]);
    for (record, metres) in [(sketch, case.sketch), (tool, case.tool)] {
        let scalar = metres.map(|metres| NamedScalar {
            stated: Some(Statement::Parameter(StatedParameter::Length(metres))),
            role: crate::records::FeatureInputScalarRole::Native,
            stream: None,
            value: Some(metres),
            class: None,
        });
        if let Some(scalar) = scalar {
            decoded.named.insert((&record.id, "Depth"), vec![scalar]);
        }
    }
    let unit = Some(cadmpeg_ir::design::units::UnitSymbol::Mm);
    let own = decoded.own_dimensions(histories, unit, Some(2));
    let kinds = std::collections::HashMap::default();
    let mut readings = Readings::new(decoded, unit, Some(2), kinds);
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let mut entries = Entries::new(histories, histories, &timeline).unwrap();
    let id = entries.owned(&timeline.features_by_record[&tool.id], "Depth");
    let id = id.unwrap().clone();
    let kind = case.kind.clone();
    readings.bound.extend(kind.map(|kind| (id.clone(), kind)));
    entries.own = own;
    entries.shown.records.insert(&tool.id, vec![&sketch.id]);
    if case.assumed {
        entries.shown.assumed.insert((&tool.id, &sketch.id));
    }
    entries.hold(&readings);
    let (parameters, notes, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    let depth = parameters.iter().find(|parameter| parameter.id == id);
    let depth = depth.unwrap();
    let length = depth.kind == Some(ValueKind::Quantity(Quantity::LENGTH)) && depth.value.is_some();
    let charged = note_of(&notes, SldprtLossCode::DesignParameterOwnerAssumed).is_some();
    (length, charged, entries.repeats(&id))
}

#[test]
fn a_dimension_repeats_the_one_that_gives_its_value() {
    let shown = Repeat {
        shown: "6",
        text: "6",
        sketch: Some(0.006),
        tool: None,
        kind: None,
        assumed: true,
        property: None,
    };
    assert_eq!(repeat(&shown), (true, true, true));
    let known = Repeat {
        assumed: false,
        ..shown.clone()
    };
    assert_eq!(repeat(&known), (true, false, true));
    // The sketch shows the dimension as a diameter.
    let diameter = Repeat {
        text: "<MOD-DIAM>6",
        ..shown.clone()
    };
    assert_eq!(repeat(&diameter), (true, true, true));

    // A record gives the kind only, so the number is that of the text.
    let typed = Repeat {
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        ..shown.clone()
    };
    assert_eq!(repeat(&typed), (true, true, true));
    // The text states its unit, so it gives a value that no record of the tool stores.
    let unit = Repeat {
        shown: "6mm",
        text: "6mm",
        ..shown.clone()
    };
    assert_eq!(repeat(&unit), (true, true, true));
    let stored = Repeat {
        tool: Some(0.006),
        ..unit.clone()
    };
    assert_eq!(repeat(&stored), (true, false, false));
    // A hidden dimension of the sketch or of the tool has the name.
    let beside = Repeat {
        sketch: Some(0.002),
        ..unit.clone()
    };
    assert_eq!(repeat(&beside), (true, false, false));
    let hidden = Repeat {
        tool: Some(0.002),
        ..unit.clone()
    };
    assert_eq!(repeat(&hidden), (true, true, true));
    // The number of the bare text agrees with no scalar of the sketch.
    let differs = Repeat {
        sketch: Some(0.002),
        ..typed.clone()
    };
    assert_eq!(repeat(&differs), (true, false, false));
    // An equation gives the value of its dimension.
    let equation = Repeat {
        shown: "\"D1\" * 2",
        text: "\"D1\" * 2",
        ..shown.clone()
    };
    assert_eq!(repeat(&equation), (false, false, false));
    // The value of the dimension comes from its property, not from its text.
    for text in ["1 + 2", "6"] {
        let property = Repeat {
            shown: text,
            text,
            property: Some("8mm"),
            ..shown.clone()
        };
        assert_eq!(repeat(&property), (true, false, false));
    }
    // No record stores the number, so the two texts tell nothing.
    for text_only in [&unit, &typed] {
        let text_only = Repeat {
            sketch: None,
            ..text_only.clone()
        };
        assert_eq!(repeat(&text_only), (true, false, false));
    }

    // A scalar of the tool gives the value, or a hidden dimension of the tool has the name.
    let own = Repeat {
        tool: Some(0.006),
        ..shown.clone()
    };
    assert_eq!(repeat(&own), (true, false, false));
    let hidden = Repeat {
        tool: Some(0.002),
        ..shown.clone()
    };
    assert_eq!(repeat(&hidden), (true, true, true));

    let other = Repeat {
        text: "7",
        sketch: Some(0.007),
        ..shown.clone()
    };
    let unread = Repeat {
        sketch: None,
        ..shown.clone()
    };
    let angle = Repeat {
        kind: Some(ValueKind::Quantity(Quantity::ANGLE)),
        ..shown
    };
    for none in [other, unread, angle] {
        assert_eq!(repeat(&none), (false, false, false));
    }
}

/// A record can hold a scalar of a hidden dimension under the name.
#[test]
fn a_scalar_that_does_not_show_the_number_is_not_that_of_the_dimension() {
    let own = |metres: f64, stated: bool| {
        let (_, native) = part();
        let tool = native.feature_histories[0].features[0].id.as_str();
        let scalar = NamedScalar {
            stated: stated.then_some(Statement::Parameter(StatedParameter::Length(metres))),
            role: crate::records::FeatureInputScalarRole::Native,
            stream: None,
            value: Some(metres),
            class: None,
        };
        let mut decoded = decoded(&native, &[]);
        decoded.named.insert((tool, "D1"), vec![scalar]);
        let unit = Some(cadmpeg_ir::design::units::UnitSymbol::Mm);
        let own = decoded.own_dimensions(&native.feature_histories, unit, Some(2));
        own.contains(&(tool, "D1"))
    };
    assert!(own(0.006, true) && own(0.006, false));
    assert!(!own(0.002, true) && !own(0.002, false));
}

/// The scalars of the name give a value only where the scalars of the feature give none.
#[test]
fn scalars_of_the_name_do_not_hide_the_length_that_the_object_shows() {
    let (_, mut native) = part();
    let at = start(&native, "Plane1") + 1;
    add(&mut native, at, "Depth", 0.028);
    let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
    let mut decoded = decoded(&native, &[]);
    decoded.hold_dimensions_by_name(histories, lanes, &Shown::default());
    assert_eq!(decoded.by_name.len(), 1);
    assert!(held(&native, &decoded, "Depth").is_empty());
}
