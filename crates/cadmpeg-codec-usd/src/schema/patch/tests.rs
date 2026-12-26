// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::unknown::part::Cause;

use super::read;
use crate::schema::tests::with_layer;

fn patch(body: &str) -> Result<super::PatchData, Cause> {
    let text = format!("#usda 1.0\ndef NurbsPatch \"P\"\n{{\n{body}\n}}\n");
    with_layer(&text, |stage, issues| read(&stage.prims[0], issues))
}

const GRID: &str = "int uVertexCount = 2\nint vVertexCount = 3\nint uOrder = 2\nint vOrder = 2\ndouble[] uKnots = [0, 0, 1, 1]\ndouble[] vKnots = [0, 0, 1, 2, 2]\npoint3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0), (0, 2, 0), (1, 2, 0)]";

#[test]
fn a_patch_that_states_no_points_is_undecoded() {
    let body = GRID
        .lines()
        .filter(|line| !line.starts_with("point3f[] points"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(matches!(patch(&body), Err(Cause::Undecoded)));
}
