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
                .namespace("fcstd")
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
                    .find(|feature| feature.name.as_deref() == Some(sheet_name))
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
    for (names, paths, bound, loss) in [
        (
            [" Name=\"width\"", ""],
            vec![".Constraints.width"],
            true,
            None,
        ),
        ([" Name=\"width\"", ""], vec!["Constraints[1]"], true, None),
        (["", " Name=\"\""], vec![".Constraints."], false, None),
        ([" Name=\"\"", ""], vec![".Constraints."], false, None),
        (
            [" Name=\"width\"", " Name=\"width\""],
            vec!["Constraints[1]"],
            true,
            None,
        ),
        (
            [" Name=\"width\"", ""],
            vec!["Constraints.width"],
            false,
            None,
        ),
        (
            [" Name=\"width\"", ""],
            vec!["..Constraints.width"],
            false,
            None,
        ),
        (
            [" Name=\"width\"", ""],
            vec![".Constraints[1]"],
            false,
            None,
        ),
        (
            [" Name=\"width\"", ""],
            vec!["Sketch.Constraints.width"],
            false,
            None,
        ),
        (
            [" Name=\"width\"", " Name=\"width\""],
            vec![".Constraints.width"],
            false,
            None,
        ),
        (
            [" Name=\"width\"", ""],
            vec!["Constraints[1]", ".Constraints.width"],
            false,
            Some(crate::loss::FreecadLossCode::SketchConstraintBindingConflict),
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
        if let Some(loss) = loss {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|note| note.code == loss.note("").code));
        } else {
            assert_eq!(
                result
                    .report()
                    .losses
                    .iter()
                    .map(|note| note.code.local_code())
                    .collect::<Vec<_>>(),
                ["sketch.profile-chains-not-stated"],
                "{paths:?}"
            );
        }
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
                .find(|feature| feature.name.as_deref() == Some("Pad"))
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
                .namespace("fcstd")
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
