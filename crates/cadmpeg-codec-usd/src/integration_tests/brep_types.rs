// SPDX-License-Identifier: Apache-2.0
//! The B-rep prim types of spec §17 and §17.6 hold the same B-rep.

use super::decode;

const ARRAY_BOX: &str = include_str!("../../tests/golden/fixtures/brep_array_box.usda");

/// The one-B-rep form of a layer whose `BrepArray` prims hold one B-rep.
fn single(text: &str, type_name: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let field = line.trim_start();
        if field.starts_with("uniform double3[] brep:extent")
            || field.starts_with("uniform uint[] brep:regionCount")
        {
            continue;
        }
        let line = line
            .replace("def BrepArray", &format!("def {type_name}"))
            .replace(
                "uniform double[] brep:intersectTol3d = [",
                "uniform double brep:intersectTol3d = ",
            );
        let line = if field.starts_with("uniform double[] brep:intersectTol3d") {
            line.trim_end_matches(']').to_owned()
        } else {
            line
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[test]
fn each_brep_prim_type_gives_the_same_geometry() {
    let array = decode(ARRAY_BOX);
    assert_eq!(array.ir().geometry.faces.len(), 6);
    for type_name in ["PrelimBrep", "Brep"] {
        let result = decode(&single(ARRAY_BOX, type_name));
        assert_eq!(
            result.ir().geometry,
            array.ir().geometry,
            "{type_name}: {:#?}",
            result.report().losses
        );
    }
}

/// `text` with the first occurrence of `from` in trim curve array `field`
/// replaced by `to`.
fn trims_with(text: &str, field: &str, from: &str, to: &str) -> String {
    let start = text
        .find(&format!("brep:curveUv:nurb:{field} = ["))
        .expect("the trim curve array");
    let (head, tail) = text.split_at(start);
    assert!(tail.contains(from), "{field}");
    format!("{head}{}", tail.replacen(from, to, 1))
}

#[test]
fn an_edgeuse_without_a_trim_curve_keeps_the_curves_of_the_others() {
    let whole = single(ARRAY_BOX, "PrelimBrep");
    let mut text = whole.clone();
    for (field, from, to) in [
        ("controlVertices", "(0, -0.02), (0.03, -0.02), ", ""),
        ("vertexCount", "2, ", "0, "),
        ("order", "2, ", "0, "),
        ("knots", "0, 0, 1, 1, ", ""),
        ("weights", "1, 1, ", ""),
    ] {
        text = trims_with(&text, field, from, to);
    }
    let (result, whole) = (decode(&text), decode(&whole));
    let (partial, full) = (&result.ir().geometry, &whole.ir().geometry);
    assert_eq!(partial.faces.len(), 6, "{:#?}", result.report().losses);
    assert_eq!(partial.coedges.len(), full.coedges.len());
    assert_eq!(partial.pcurves.len(), full.pcurves.len());
}
