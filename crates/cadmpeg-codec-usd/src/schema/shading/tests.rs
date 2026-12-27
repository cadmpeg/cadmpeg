// SPDX-License-Identifier: Apache-2.0

use super::{direct_binding, material, Bound};
use crate::schema::tests::with_layer;

const LOOKS: &str = "def Scope \"Looks\"\n{\n    def Material \"M\"\n    {\n        token outputs:surface.connect = </Looks/M/S.outputs:surface>\n        float inputs:rough = 0.75\n        def Shader \"S\"\n        {\n            uniform token info:id = \"UsdPreviewSurface\"\n            color3f inputs:diffuseColor = (1, 0, 0)\n            float inputs:roughness.connect = </Looks/M.inputs:rough>\n            float inputs:metallic.connect = </Looks/M/T.outputs:r>\n            token outputs:surface\n        }\n        def Shader \"T\"\n        {\n            uniform token info:id = \"UsdUVTexture\"\n            float outputs:r\n        }\n    }\n    def Material \"Mdl\"\n    {\n        token outputs:mdl:surface.connect = </Looks/Mdl/S.outputs:out>\n    }\n}\n";

#[test]
fn a_preview_surface_reads_values_through_interface_inputs() {
    let text = format!("#usda 1.0\n{LOOKS}def Xform \"G\"\n{{\n    rel material:binding = </Looks/M>\n    def Mesh \"Part\"\n    {{\n    }}\n}}\n");
    with_layer(&text, |stage, issues| {
        let group = stage.find("/G").unwrap();
        let (path, _) = direct_binding(group).unwrap();
        let Bound::Surface(surface) = material(stage, &path, issues) else {
            panic!("the binding resolves");
        };
        assert_eq!(surface.material, "/Looks/M");
        assert_eq!(surface.input("diffuseColor"), Some(&[1.0, 0.0, 0.0][..]));
        assert_eq!(surface.input("roughness"), Some(&[0.75][..]));
        assert_eq!(surface.connected, ["metallic"]);
    });
}

#[test]
fn a_surface_behind_a_node_graph_is_the_surface_of_the_material() {
    for shader in ["def Shader", "def"] {
        let text = format!("#usda 1.0\ndef Material \"M\"\n{{\n    token outputs:surface.connect = </M/N.outputs:surface>\n    def NodeGraph \"N\"\n    {{\n        token outputs:surface.connect = </M/N/S.outputs:surface>\n        {shader} \"S\"\n        {{\n            uniform token info:id = \"UsdPreviewSurface\"\n            float inputs:roughness = 0.25\n            token outputs:surface\n        }}\n    }}\n}}\n");
        with_layer(&text, |stage, issues| {
            let Bound::Surface(surface) = material(stage, "/M", issues) else {
                panic!("no surface: {shader}");
            };
            assert_eq!(surface.input("roughness"), Some(&[0.25][..]));
        });
    }
}
