// SPDX-License-Identifier: Apache-2.0
//! Every stored field of a view provider's material reaches an appearance or a loss.

use super::*;

const IMAGE_LOSS: &str = "appearance.material-image-not-transferred";

fn image_losses(result: &DecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == IMAGE_LOSS)
        .count()
}

fn shape_material_gui(image_path: &str) -> String {
    format!(
        r#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Model"><Properties Count="2"><Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="287454207"/></Property><Property name="ShapeMaterial" type="App::PropertyMaterial"><PropertyMaterial ambientColor="1" diffuseColor="287454207" specularColor="2" emissiveColor="3" shininess="0.5" transparency="0.25" image="" imagePath="{image_path}" uuid="1234"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#
    )
}

#[test]
fn a_shape_material_gives_every_scalar_color_and_identity() {
    let decoded = decode_gui(MODEL_DOCUMENT, shape_material_gui("").as_bytes()).unwrap();
    let [appearance] = decoded.ir().model.appearances.as_slice() else {
        panic!("one object appearance");
    };
    let stored = appearance
        .properties
        .iter()
        .map(|(name, value)| (name.as_str(), value.get()))
        .collect::<Vec<_>>();
    assert_eq!(
        stored,
        [
            ("ambient_packed", 1.0),
            ("emissive_packed", 3.0),
            ("material_transparency", 0.25),
            ("shininess", 0.5),
            ("specular_packed", 2.0),
        ]
    );
    assert_eq!(appearance.asset_guid.as_deref(), Some("1234"));
    assert_eq!(image_losses(&decoded), 0);
}

#[test]
fn a_material_image_stays_native_with_a_loss() {
    let decoded = decode_gui(MODEL_DOCUMENT, shape_material_gui("wood.png").as_bytes()).unwrap();
    assert_eq!(image_losses(&decoded), 1);

    let gui = model_gui(
        r#"<Property name="ShapeAppearance" type="App::PropertyMaterialList"><MaterialList file="List" version="3"/></Property>"#,
    );
    let mut list = 1_u32.to_le_bytes().to_vec();
    list.resize(28, 0);
    for text in ["", "wood.png", "1234"] {
        list.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
        list.extend_from_slice(text.as_bytes());
    }
    let decoded = decode_entries(&[
        ("Document.xml", MODEL_DOCUMENT),
        ("GuiDocument.xml", gui.as_bytes()),
        ("List", &list),
    ])
    .unwrap();
    assert_eq!(image_losses(&decoded), 1);
    let [appearance] = decoded.ir().model.appearances.as_slice() else {
        panic!("one shape material");
    };
    assert_eq!(appearance.asset_guid.as_deref(), Some("1234"));
}

#[test]
fn an_image_of_a_line_or_point_material_is_a_loss() {
    for name in ["LineMaterial", "PointMaterial"] {
        for (image, expected) in [("", 0), ("wood.png", 1)] {
            let gui = model_gui(format!(
                r#"<Property name="{name}" type="App::PropertyMaterial"><PropertyMaterial ambientColor="1" diffuseColor="255" specularColor="2" emissiveColor="3" shininess="0.5" transparency="0" image="" imagePath="{image}" uuid=""/></Property>"#
            ));
            let decoded = decode_gui(MODEL_DOCUMENT, gui.as_bytes()).unwrap();
            assert_eq!(image_losses(&decoded), expected, "{name}");
        }
    }
}

#[test]
fn a_shape_material_without_shape_color_emits_appearance_and_image_loss() {
    let gui = model_gui(
        r#"<Property name="ShapeMaterial" type="App::PropertyMaterial"><PropertyMaterial ambientColor="1" diffuseColor="287454207" specularColor="2" emissiveColor="3" shininess="0.5" transparency="0.25" image="" imagePath="wood.png" uuid="1234"/></Property>"#,
    );
    let decoded = decode_gui(MODEL_DOCUMENT, gui.as_bytes()).unwrap();
    let [appearance] = decoded.ir().model.appearances.as_slice() else {
        panic!(
            "expected one object appearance from ShapeMaterial alone, got {:?}",
            decoded.ir().model.appearances
        );
    };
    assert_eq!(appearance.asset_guid.as_deref(), Some("1234"));
    assert_eq!(
        appearance
            .properties
            .get(&cadmpeg_core::nonblank_literal!("shininess"))
            .map(|value| value.get()),
        Some(0.5)
    );
    assert_eq!(image_losses(&decoded), 1);
}
