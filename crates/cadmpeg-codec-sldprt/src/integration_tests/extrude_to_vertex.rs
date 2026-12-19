// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::math::Point3;

/// Each part extrudes a block up to a vertex of an earlier step. The STEP
/// twins put the top of the block at z 10 mm and 22 mm, level with the corner
/// (10, 10, z) of the step.
#[test]
fn an_up_to_vertex_extrude_states_the_position_of_its_vertex() {
    for (file, top) in [
        ("extrude_up_to_vertex_low.SLDPRT", 10.0),
        ("extrude_up_to_vertex_high.SLDPRT", 22.0),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/sldprt")
            .join(file);
        let result = super::decode(std::fs::read(path).unwrap());
        let vertices = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => match &extrude.span {
                    Some(Span::Between { end, .. }) => match &**end {
                        Limit::ToPoint(vertex) => Some(vertex),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        let [vertex] = vertices.as_slice() else {
            panic!("{file}: one up-to-vertex extrude: {vertices:?}");
        };
        let point = vertex.resolved.expect("the vertex position").get();
        let expected = Point3::new(10.0, 10.0, top);
        for (got, want) in [
            (point.x, expected.x),
            (point.y, expected.y),
            (point.z, expected.z),
        ] {
            assert!((got - want).abs() < 1e-9, "{file}: {point:?}");
        }
    }
}
