// SPDX-License-Identifier: Apache-2.0
//! Horizontal and vertical distance dimensions state a non-negative
//! difference (§6.1).

use super::{finite_point, hinted_relation, test_entity, test_line};
use crate::sketch::PmDcSketchConstraint;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_test_support::ids::mint;

fn definition(
    form: &str,
    swapped: bool,
    curves: [PlanarCurve; 2],
) -> (serde_json::Value, [String; 2]) {
    definition_over(
        form,
        swapped,
        curves,
        cadmpeg_ir::design::units::Quantity::LENGTH,
    )
}

/// The relation of a dimension whose parameter holds `held`.
fn definition_over(
    form: &str,
    swapped: bool,
    curves: [PlanarCurve; 2],
    held: cadmpeg_ir::design::units::Quantity,
) -> (serde_json::Value, [String; 2]) {
    let mut wire = json::to_value(hinted_relation(0)).expect("relation wire");
    let (first, second) = (
        wire["kind"]["first"].clone(),
        wire["kind"]["second"].clone(),
    );
    let (first, second) = if swapped {
        (second, first)
    } else {
        (first, second)
    };
    wire["kind"] = cadmpeg_core::json!({
        "form": form,
        "first": first,
        "second": second,
        "parameter": {"index": 5, "qualified": true},
        "values": [0, 0, 0, 0],
    });
    for map in ["scalar_map", "reference_map"] {
        wire["header"][map] = cadmpeg_core::json!({"metadata": null, "entries": []});
    }
    let dimension: PmDcSketchConstraint = json::from_value(wire).expect("dimension wire");
    let [seventh, third] = curves;
    let (seventh, third) = (test_entity(7, seventh), test_entity(3, third));
    let ids = [seventh.id.as_str().to_owned(), third.id.as_str().to_owned()];
    let entities =
        std::collections::HashMap::from([(("segment", 7), &seventh), (("segment", 3), &third)]);
    let parameters = std::collections::HashMap::from([(
        "inventor:pmdc:parameter#segment-4".to_owned(),
        mint::<cadmpeg_ir::design::ids::ParameterId>("inventor:test:parameter#1"),
    )]);
    let id = parameters.values().next().unwrap().clone();
    let kinds = std::collections::BTreeMap::from([(id, held)]);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = crate::sketch::project_constraint(
        &ctx,
        &dimension,
        &entities,
        &parameters,
        &kinds,
        &std::collections::HashSet::new(),
    )
    .expect("dimension operands resolve")
    .expect("dimension projection");
    let relation = crate::sketch::read::design_constraint(
        &projected.relation,
        &[seventh, third],
        &kinds,
        &std::collections::BTreeMap::new(),
    );
    (
        json::to_value(relation.design.relation).expect("definition wire"),
        ids,
    )
}

fn point(u: f64, v: f64) -> PlanarCurve {
    PlanarCurve::Point(finite_point(u, v))
}

#[test]
fn the_point_with_the_smaller_coordinate_is_a() {
    for (form, along, curves) in [
        (
            "horizontal_distance",
            "horizontal",
            [point(10.0, 0.0), point(0.0, 5.0)],
        ),
        (
            "vertical_distance",
            "vertical",
            [point(0.0, 10.0), point(5.0, 0.0)],
        ),
    ] {
        for swapped in [false, true] {
            let (definition, [seventh, third]) = definition(form, swapped, curves.clone());
            assert_eq!(definition["kind"], "distance", "{definition}");
            let value = &definition["value"];
            assert_eq!(value["along"]["kind"], along, "{definition}");
            assert_eq!(value["a"]["value"], third, "{definition}");
            assert_eq!(value["b"]["value"], seventh, "{definition}");
        }
    }
}

#[test]
fn a_dimension_to_an_operand_with_no_position_stays_native() {
    for (form, kind) in [
        (
            "horizontal_distance",
            "inventor:horizontal_distance_dimension",
        ),
        ("vertical_distance", "inventor:vertical_distance_dimension"),
    ] {
        let (definition, _) = definition(form, false, [point(10.0, 0.0), test_line()]);
        assert_eq!(definition["kind"], "native", "{definition}");
        assert_eq!(definition["value"]["kind"], kind, "{definition}");
        assert_eq!(
            definition["value"]["values"][0]["value"]["value"],
            "inventor:test:parameter#1"
        );
    }
}

#[test]
fn a_distance_does_not_bind_a_parameter_of_another_quantity() {
    let (definition, _) = definition_over(
        "horizontal_distance",
        false,
        [point(10.0, 0.0), point(0.0, 5.0)],
        cadmpeg_ir::design::units::Quantity::ANGLE,
    );
    assert_eq!(definition["kind"], "native", "{definition}");
}
