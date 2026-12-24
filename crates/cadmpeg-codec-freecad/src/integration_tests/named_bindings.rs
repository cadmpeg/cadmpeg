// SPDX-License-Identifier: Apache-2.0
//! Named sketch constraint expression tests.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

#[test]
fn named_constraint_recipe_bindings() {
    for version in ["0.21.2", "1.0.2", "1.1.4"] {
        for (recipe, expression, cell_name) in [
            ("P12a", "Parameters.plate_w", "plate_w"),
            ("N11a", "Dimensions.w", "w"),
            ("N10a", "Sketch.Constraints.width / 2", ""),
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../corpus/freecad_fcstd/fixtures")
                .join(format!("named_constraint_{version}_{recipe}.FCStd"));
            let bytes = std::fs::read(path).expect("public recipe fixture");
            let result = FcstdCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .expect("recipe decode");
            let design = &result.ir().design;
            let width = design
                .parameters
                .iter()
                .find(|parameter| {
                    parameter
                        .name
                        .as_ref()
                        .is_some_and(|name| name.as_str() == "width")
                        && parameter.id.as_str().contains("#Sketch:constraint:")
                })
                .expect("width constraint");
            let parameter = if recipe == "N10a" {
                design
                    .parameters
                    .iter()
                    .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Pad:Length")
                    .unwrap()
            } else {
                width
            };
            let dependency = if recipe == "N10a" {
                width
            } else {
                design
                    .parameters
                    .iter()
                    .find(|parameter| {
                        parameter
                            .name
                            .as_ref()
                            .is_some_and(|name| name.as_str() == cell_name)
                    })
                    .expect("sheet cell")
            };
            let definition =
                cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap();
            assert_eq!(definition["value"]["kind"], "neutral");
            assert_eq!(
                definition["value"]["value"]["text"],
                if recipe == "N10a" { "$0 / 2" } else { "$0" }
            );
            assert_eq!(
                definition["value"]["value"]["refs"][0]["target"]["value"],
                dependency.id.as_str()
            );
            let properties = result
                .ir()
                .native
                .namespace_any("fcstd")
                .unwrap()
                .arena_as::<crate::native::PropertyRecord>("properties")
                .unwrap();
            assert!(properties
                .iter()
                .any(|property| property.name == "ExpressionEngine"
                    && property.xml.text().contains(expression)));
            if recipe == "N10a" {
                assert!(design.spreadsheets.is_empty());
            } else {
                let (sheet_name, label, alias, expected_width) = if recipe == "P12a" {
                    ("Parameters", "plate_w", "plate_w", 20.0)
                } else {
                    ("Dimensions", "width", "w", 30.0)
                };
                let sheet_feature = design
                    .features
                    .iter()
                    .find(|feature| crate::test_support::of_object(feature, sheet_name))
                    .unwrap();
                let cadmpeg_ir::design::feature::FeatureOperation::Spreadsheet(id) =
                    &sheet_feature.definition.operation
                else {
                    panic!("sheet feature")
                };
                let sheet = design
                    .spreadsheets
                    .iter()
                    .find(|sheet| sheet.id == *id)
                    .unwrap();
                assert_eq!(sheet.cells().len(), 2, "{version} {recipe}");
                let [label_cell, value_cell] = sheet.cells() else {
                    panic!("two cells")
                };
                assert_eq!(label_cell.address.a1(), "A1");
                assert_eq!(value_cell.address.a1(), "B1");
                assert_eq!(value_cell.parameter, dependency.id);
                let label_parameter = design
                    .parameters
                    .iter()
                    .find(|parameter| parameter.id == label_cell.parameter)
                    .unwrap();
                assert_eq!(
                    label_parameter.value,
                    Some(cadmpeg_ir::design::parameter::ParameterValue::Text(
                        label.to_owned()
                    ))
                );
                assert_eq!(
                    dependency
                        .name
                        .as_ref()
                        .map(cadmpeg_core::text::NonBlankString::as_str),
                    Some(alias)
                );
                assert!(
                    matches!(&dependency.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == expected_width)
                );
            }
            assert_valid_document(result.ir());
            assert!(crate::test_support::validate_native(result.ir()).is_empty());
        }
    }
}

#[test]
fn named_constraint_path_grammar_and_ambiguity() {
    for (names, paths, bound) in [
        ([" Name=\"width\"", ""], vec![".Constraints.width"], true),
        ([" Name=\"width\"", ""], vec!["Constraints[1]"], true),
        (["", " Name=\"\""], vec![".Constraints."], false),
        ([" Name=\"\"", ""], vec![".Constraints."], false),
        (
            [" Name=\"width\"", " Name=\"width\""],
            vec!["Constraints[1]"],
            true,
        ),
        ([" Name=\"width\"", ""], vec!["Constraints.width"], false),
        ([" Name=\"width\"", ""], vec!["..Constraints.width"], false),
        ([" Name=\"width\"", ""], vec![".Constraints[1]"], false),
        (
            [" Name=\"width\"", ""],
            vec!["Sketch.Constraints.width"],
            false,
        ),
        (
            [" Name=\"width\"", " Name=\"width\""],
            vec![".Constraints.width"],
            false,
        ),
        (
            [" Name=\"width\"", ""],
            vec!["Constraints[1]", ".Constraints.width"],
            true,
        ),
    ] {
        let expressions = paths.iter().fold(String::new(), |mut out, path| {
            use std::fmt::Write as _;
            write!(out, r#"<Expression path="{path}" expression="Sheet.w"/>"#).unwrap();
            out
        });
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="w" content="12"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="2">
<Constrain Type="2" First="0" FirstPos="0"{}/>
<Constrain Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12"{}/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="{}">{expressions}</ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#,
            names[1],
            names[0],
            paths.len()
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("synthetic document");
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Sketch:constraint:2")
            .expect("dimension parameter");
        let definition = cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap();
        assert_eq!(definition["value"]["kind"], "neutral", "{paths:?}");
        assert_eq!(
            definition["value"]["value"]["text"],
            if bound { "$0 * 1[mm]" } else { "12[mm]" },
            "{paths:?}"
        );
        assert_eq!(
            definition["value"]["value"]["refs"]
                .as_array()
                .unwrap()
                .len(),
            usize::from(bound),
            "{paths:?}"
        );
        let unheld = crate::loss::FreecadLossCode::ParameterBindingUnheld
            .note("")
            .code;
        let charged = result
            .report()
            .losses
            .iter()
            .filter(|note| note.code == unheld)
            .collect::<Vec<_>>();
        if bound {
            assert!(charged.is_empty(), "{paths:?}: {charged:?}");
        } else {
            let [note] = charged.as_slice() else {
                panic!("{paths:?}: {charged:?}")
            };
            for path in &paths {
                assert!(note.message.contains(&format!("{path} = Sheet.w")));
            }
        }
        assert_eq!(
            crate::test_support::non_component_losses(result.report()).len(),
            usize::from(!bound),
            "{paths:?}"
        );
        assert_valid_document(result.ir());
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
    }
}
#[test]
fn named_constraint_recipe_profiles_constraints_and_body_measures() {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_measure::test_support::round_trip::measured;
    const LENGTH_TOLERANCE: f64 = 1.0e-12;
    const VOLUME_TOLERANCE: f64 = 1.0e-6;
    const AREA_TOLERANCE: f64 = 1.0e-6;
    const BOX_TOLERANCE: f64 = 1.0e-6;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures");
    for version in ["0.21.2", "1.0.2", "1.1.4"] {
        for (recipe, x, y, width, height, depth) in [
            ("P12a", -10.0, -15.0, 20.0, 30.0, 10.0),
            ("N11a", 0.0, 0.0, 30.0, 20.0, 10.0),
            ("N10a", 0.0, 0.0, 40.0, 20.0, 20.0),
        ] {
            let label = format!("{version} {recipe}");
            let bytes =
                std::fs::read(root.join(format!("named_constraint_{version}_{recipe}.FCStd")))
                    .unwrap();
            let decoded = FcstdCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .unwrap();
            let ir = decoded.ir();
            let design = &ir.design;
            let [sketch] = design.sketches.as_slice() else {
                panic!("{label}: one sketch")
            };
            let line = |index: usize| {
                design
                    .sketch_entities
                    .iter()
                    .find(|entity| {
                        entity.id.as_str() == format!("fcstd:design:sketch-entity#Sketch:{index}")
                    })
                    .unwrap()
            };
            let expected = [
                ([x, y], [x + width, y]),
                ([x + width, y], [x + width, y + height]),
                ([x + width, y + height], [x, y + height]),
                ([x, y + height], [x, y]),
            ];
            for (index, (start, end)) in expected.into_iter().enumerate() {
                let EntityDefinition::Free(PlanarCurve::Line {
                    start: actual_start,
                    end: actual_end,
                }) = &line(index + 1).definition
                else {
                    panic!("{label}: line")
                };
                for (actual, expected) in [
                    actual_start.get().u,
                    actual_start.get().v,
                    actual_end.get().u,
                    actual_end.get().v,
                ]
                .into_iter()
                .zip(start.into_iter().chain(end))
                {
                    assert!(
                        (actual - expected).abs() < LENGTH_TOLERANCE,
                        "{label}: line coordinate"
                    );
                }
            }
            let constraint = |index: usize| {
                let id = format!("fcstd:design:sketch-constraint#Sketch:{index}");
                let item = design
                    .sketch_constraints
                    .iter()
                    .find(|item| item.id.as_str() == id)
                    .unwrap();
                cadmpeg_core::serde_erase::json::to_value(&item.relation).unwrap()
            };
            assert_eq!(design.sketch_constraints.len(), 11, "{label}");
            for (index, kind, entity) in [
                (2, "horizontal", 1),
                (4, "vertical", 2),
                (6, "horizontal", 3),
                (8, "vertical", 4),
            ] {
                let relation = constraint(index);
                assert_eq!(relation["kind"], kind, "{label}");
                assert_eq!(
                    relation["value"]["a"]["value"],
                    line(entity).id.as_str(),
                    "{label}"
                );
            }
            for (index, first, second) in [(1, 1, 2), (3, 2, 3), (5, 3, 4), (7, 4, 1)] {
                let relation = constraint(index);
                assert_eq!(relation["kind"], "coincident");
                assert_eq!(
                    relation["value"]["a"]["value"],
                    format!("{}:end", line(first).id)
                );
                assert_eq!(
                    relation["value"]["b"]["value"],
                    format!("{}:start", line(second).id)
                );
            }
            let origin_relation = constraint(9);
            assert_eq!(
                origin_relation["kind"],
                if recipe == "P12a" {
                    "symmetric"
                } else {
                    "coincident"
                }
            );
            let origin = if recipe == "P12a" {
                &origin_relation["value"]["about"]
            } else {
                &origin_relation["value"]["b"]
            };
            assert_eq!(origin["kind"], "frame");
            assert_eq!(origin["value"], "origin");
            for (index, expected) in [(10, width), (11, height)] {
                let relation = constraint(index);
                assert_eq!(relation["kind"], "distance");
                let id = relation["value"]["value"]["value"].as_str().unwrap();
                let parameter = design
                    .parameters
                    .iter()
                    .find(|parameter| parameter.id.as_str() == id)
                    .unwrap();
                assert!(
                    matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < LENGTH_TOLERANCE),
                    "{label}"
                );
            }
            let pad = design
                .features
                .iter()
                .find(|feature| crate::test_support::of_object(feature, "Pad"))
                .unwrap();
            assert_eq!(
                pad.definition.refine,
                Some(version != "0.21.2"),
                "{label}: Pad.Refine"
            );
            let operation =
                cadmpeg_core::serde_erase::json::to_value(&pad.definition.operation).unwrap();
            assert_eq!(operation["kind"], "extrude");
            let extrude = &operation["value"];
            assert_eq!(
                extrude["profile"]["picks"]["value"][0]["target"]["value"],
                sketch.id.as_str()
            );
            assert_eq!(extrude["direction"]["kind"], "profile_normal");
            assert_eq!(extrude["origin"]["kind"], "profile_plane");
            assert_eq!(extrude["output"]["body"]["kind"], "solid");
            assert_eq!(extrude["output"]["boolean"]["kind"], "new_body");
            assert_eq!(
                extrude["span"]["end"]["value"]["value"],
                "fcstd:design:parameter#Pad:Length"
            );
            let parameter = |name: &str| {
                design
                    .parameters
                    .iter()
                    .find(|parameter| {
                        parameter.id.as_str() == format!("fcstd:design:parameter#Pad:{name}")
                    })
                    .unwrap()
            };
            assert!(
                matches!(&parameter("Length2").value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 10.0)
            );
            assert!(
                matches!(&parameter("Length").value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - depth).abs() < LENGTH_TOLERANCE)
            );
            let length_definition =
                cadmpeg_core::serde_erase::json::to_value(&parameter("Length").definition).unwrap();
            assert_eq!(
                length_definition["value"]["value"]["refs"]
                    .as_array()
                    .unwrap()
                    .len(),
                usize::from(recipe != "N11a")
            );
            let body = design
                .containers
                .iter()
                .find(|container| container.id().as_str() == "fcstd:design:container#Body")
                .unwrap();
            let cadmpeg_ir::design::container::Container::Ordered {
                members, rollback, ..
            } = body
            else {
                panic!("{label}: body")
            };
            assert!(
                matches!(members.as_slice(), [cadmpeg_ir::design::refs::Member::Feature(first), cadmpeg_ir::design::refs::Member::Feature(second)] if first == &sketch.owner && second == &pad.id)
            );
            assert_eq!(
                *rollback,
                Some(cadmpeg_ir::design::container::Rollback::End)
            );
            let properties = ir
                .native
                .namespace_any("fcstd")
                .unwrap()
                .arena_as::<crate::native::PropertyRecord>("properties")
                .unwrap();
            let visibility = properties
                .iter()
                .find(|property| {
                    Some(property.owner.as_str())
                        == pad
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str)
                        && property.name == "Visibility"
                })
                .unwrap();
            assert_eq!(
                visibility.values()[0]
                    .attributes
                    .get("value")
                    .map(String::as_str),
                Some("true")
            );
            let state = crate::test_support::state_of(ir, "Pad", false).expect("pad state");
            let [body_id] = state
                .geometry
                .bodies
                .iter()
                .map(|body| &body.id)
                .collect::<Vec<_>>()[..]
            else {
                panic!("{label}: one pad body")
            };
            let report = measured(&label, &state).unwrap();
            let body = report
                .bodies()
                .iter()
                .find(|body| body.body() == body_id.as_str())
                .unwrap();
            let volume = body
                .volume()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get();
            let area = body
                .area()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get();
            assert!(
                (volume - width * height * depth).abs() < VOLUME_TOLERANCE,
                "{label}: volume {volume}"
            );
            assert!(
                (area - 2.0 * (width * height + width * depth + height * depth)).abs()
                    < AREA_TOLERANCE,
                "{label}: area {area}"
            );
            let bbox = body.bbox().measured().unwrap().value();
            for (actual, expected) in bbox
                .min
                .coordinates()
                .into_iter()
                .chain(bbox.max.coordinates())
                .zip([x, y, 0.0, x + width, y + height, depth])
            {
                assert!(
                    (actual.get() - expected).abs() < BOX_TOLERANCE,
                    "{label}: bbox"
                );
            }
        }
    }
}

#[test]
fn a_binding_that_no_parameter_holds_or_reads_is_named() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Box" type="Part::Box"/><Object name="Group" type="App::Part"/><Object name="Twin" type="App::Part"/></Objects>
<ObjectData Count="4">
<Object name="Sheet"><Properties Count="2"><Property name="Label" type="App::PropertyString"><String value="Sizes"/></Property><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="depth" content="=12 mm"/></Cells></Property></Properties></Object>
<Object name="Box"><Properties Count="4">
<Property name="Length" type="App::PropertyLength"><Float value="12"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="3"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2"><Expression path="Length" expression="&lt;&lt;Sizes&gt;&gt;.depth"/><Expression path="Width" expression="&lt;&lt;Twins&gt;&gt;.depth"/></ExpressionEngine></Property>
</Properties></Object>
<Object name="Group"><Properties Count="2"><Property name="Label" type="App::PropertyString"><String value="Twins"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Placement.Base.x" expression="&lt;&lt;Sizes&gt;&gt;.depth"/></ExpressionEngine></Property></Properties></Object>
<Object name="Twin"><Properties Count="1"><Property name="Label" type="App::PropertyString"><String value="Twins"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("synthetic document");
    assert_valid_document(result.ir());
    let parameter = |id: &str| {
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id)
            .unwrap_or_else(|| panic!("{id}"));
        cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap()
    };
    let length = parameter("fcstd:design:parameter#Box:Length");
    assert_eq!(length["value"]["kind"], "neutral", "{length}");
    assert_eq!(
        length["value"]["value"]["refs"][0]["target"]["value"],
        "fcstd:design:parameter#Sheet:cell:A1"
    );
    let messages = |code: crate::loss::FreecadLossCode| {
        let code = code.note("").code;
        result
            .report()
            .losses
            .iter()
            .filter(|note| note.code == code)
            .map(|note| note.message.clone())
            .collect::<Vec<_>>()
    };
    // Two objects have the label `Twins`, so the label names neither.
    let dropped = messages(crate::loss::FreecadLossCode::ParameterDependencyDropped);
    assert!(
        matches!(dropped.as_slice(), [message] if message.contains("Box:Width")
            && message.contains("<<Twins>>.depth")),
        "{dropped:?}"
    );
    let unheld = messages(crate::loss::FreecadLossCode::ParameterBindingUnheld);
    assert!(
        matches!(unheld.as_slice(), [message] if message.contains("Group")
            && message.contains(".Placement.Base.x = <<Sizes>>.depth")),
        "{unheld:?}"
    );
}

/// A path names the parameter of an object by its name, by its label, and
/// through a link of another object, and a path that goes on to `Value` names
/// the number of a quantity in millimetres.
#[test]
fn a_binding_reads_a_parameter_by_label_through_a_link_and_as_a_number() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5"><Object name="Vars" type="App::VarSet"/><Object name="Box" type="Part::Box"/><Object name="Rod" type="Part::Box"/><Object name="Pattern" type="PartDesign::LinearPattern"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="5">
<Object name="Vars"><Properties Count="1"><Property name="Next" type="App::PropertyLink"><Link value="Box"/></Property></Properties></Object>
<Object name="Box"><Properties Count="5">
<Property name="Label" type="App::PropertyString"><String value="Block"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="8" Q0="0" Q1="0" Q2="0" Q3="1" A="0" Ox="0" Oy="0" Oz="1"/></Property>
<Property name="Length" type="App::PropertyLength"><Float value="12"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="3"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
</Properties></Object>
<Object name="Rod"><Properties Count="4">
<Property name="Length" type="App::PropertyLength"><Float value="24"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="8"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="3"><Expression path="Length" expression="Vars.Next.Length * 2"/><Expression path="Width" expression="&lt;&lt;Block&gt;&gt;.Placement.Base.z"/><Expression path="Height" expression="Block.Height"/></ExpressionEngine></Property>
</Properties></Object>
<Object name="Pattern"><Properties Count="2">
<Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Occurrences" expression="Box.Length / 3 mm"/></ExpressionEngine></Property>
</Properties></Object>
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" content="=Box.Length.Value"/></Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("synthetic document");
    assert_valid_document(result.ir());
    for (id, text, operand) in [
        ("Rod:Length", "$0 * 2", "Box:Length"),
        ("Rod:Width", "$0", "Box:Placement.Base.z"),
        ("Rod:Height", "$0", "Box:Height"),
        ("Pattern:Occurrences", "round($0 / 3[mm])", "Box:Length"),
        ("Sheet:cell:A1", "$0 / 1[mm]", "Box:Length"),
    ] {
        let name = |id: &str| format!("fcstd:design:parameter#{id}");
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == name(id))
            .unwrap_or_else(|| panic!("{id}"));
        let definition = cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap();
        let tree = &definition["value"]["value"];
        assert_eq!(definition["value"]["kind"], "neutral", "{id}: {definition}");
        assert_eq!(tree["text"], text, "{id}");
        assert_eq!(tree["refs"][0]["target"]["value"], name(operand), "{id}");
    }
}

/// Both paths of one constraint bind the same text, or two texts whose order
/// no stored file shows.
#[test]
fn index_and_name_bindings_of_one_constraint_agree_or_conflict() {
    for (indexed, named, text) in [("6 mm * 2", "6 mm * 2", "6"), ("6 mm * 2", "7 mm", "12")] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sketch" type="Sketcher::SketchObject"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="width" Type="6" First="0" FirstPos="0" Value="12"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2"><Expression path="Constraints[0]" expression="{indexed}"/><Expression path=".Constraints.width" expression="{named}"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("synthetic document");
        let conflict = crate::loss::FreecadLossCode::SketchConstraintBindingConflict
            .note("")
            .code;
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|note| note.code == conflict),
            indexed != named
        );
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Sketch:constraint:1")
            .expect("dimension parameter");
        let definition = cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap();
        let stated = definition["value"]["value"]["text"]
            .as_str()
            .expect("a neutral expression");
        assert!(stated.starts_with(text), "{stated}");
    }
}
