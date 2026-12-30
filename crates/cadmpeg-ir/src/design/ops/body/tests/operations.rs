// SPDX-License-Identifier: Apache-2.0
//! Body operation wire-form tests.

use cadmpeg_core::json;

use super::faces;
use crate::design::names::NameKind;
use crate::design::ops::body::{SplitTool, ToolExtension};
use crate::design::ops::shared::tests::generated::{direction_construction, plane_construction};
use crate::design::ops::surface::ExtendMethod;
use crate::test_support::round_trip::{refuses, to_value};

fn split_tools() -> Vec<SplitTool> {
    vec![
        SplitTool::Plane(Box::new(plane_construction(NameKind::Face))),
        SplitTool::Geometry {
            tools: faces(41),
            extend: None,
        },
        SplitTool::Geometry {
            tools: faces(41),
            extend: tool_extensions().pop(),
        },
        SplitTool::Silhouette(Box::new(direction_construction(NameKind::Face))),
    ]
}

fn tool_extensions() -> Vec<ToolExtension> {
    vec![
        ToolExtension::Off,
        ToolExtension::Extended { method: None },
        ToolExtension::Extended {
            method: Some(ExtendMethod::Tangent),
        },
    ]
}

/// §6.5: a `Geometry` split tool holds its selection under `tools` and its
/// extension under `extend`, and a `Silhouette` tool is its direction.
#[test]
fn a_split_tool_states_its_extension_and_its_silhouette() {
    let geometry = to_value(&split_tools().remove(2));
    assert_eq!(geometry["kind"], json!("geometry"));
    assert_eq!(geometry["tools"], to_value(&faces(41)));
    assert_eq!(
        geometry["extend"],
        json!({"kind": "extended", "method": {"kind": "tangent"}})
    );
    assert_eq!(
        to_value(&ToolExtension::Extended { method: None }),
        json!({"kind": "extended"})
    );
    assert_eq!(to_value(&ToolExtension::Off), json!({"kind": "off"}));
    refuses::<ToolExtension>(r#"{"kind": "off", "method": {"kind": "tangent"}}"#);
    let bare = to_value(&faces(41));
    let mut old = bare.as_object().unwrap().clone();
    old.insert("kind".to_owned(), json!("geometry"));
    refuses::<SplitTool>(&serde_json::Value::Object(old).to_string());
    let silhouette = to_value(&split_tools().remove(3));
    let mut direction = to_value(&direction_construction(NameKind::Face));
    direction
        .as_object_mut()
        .unwrap()
        .insert("kind".to_owned(), json!("silhouette"));
    assert_eq!(silhouette, direction);
}
