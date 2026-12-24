// SPDX-License-Identifier: Apache-2.0
//! `PropertyMaterial` elements of view providers, and the image fields of materials.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::SourceProvenance;

use super::color::{convert_packed_alpha, decode_color};
use super::push_gui_appearance_loss;
use crate::loss::FreecadLossCode;
use crate::native::ValueRecord;

/// The attributes of one `PropertyMaterial` element of a view provider.
pub(super) struct MaterialElement<'a> {
    attributes: BTreeMap<&'a str, &'a str>,
    requires_alpha_conversion: bool,
}

impl<'a> MaterialElement<'a> {
    pub(super) fn new(node: roxmltree::Node<'a, '_>, requires_alpha_conversion: bool) -> Self {
        Self {
            attributes: node
                .attributes()
                .map(|attribute| (attribute.name(), attribute.value()))
                .collect(),
            requires_alpha_conversion,
        }
    }

    pub(super) fn of_record(value: &'a ValueRecord, requires_alpha_conversion: bool) -> Self {
        Self {
            attributes: value
                .attributes
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect(),
            requires_alpha_conversion,
        }
    }

    fn attribute(&self, name: &str) -> Option<&'a str> {
        self.attributes.get(name).copied()
    }

    fn packed(&self, attribute: &str) -> Option<u32> {
        self.attribute(attribute)?
            .parse::<u32>()
            .ok()
            .map(|value| convert_packed_alpha(value, self.requires_alpha_conversion))
    }

    /// The packed diffuse color.
    fn diffuse(&self) -> Option<u32> {
        self.packed("diffuseColor")
    }

    /// The diffuse color with the opacity that `transparency` states. An error
    /// is a color or a transparency outside its domain.
    pub(super) fn base_color(&self) -> Result<Option<Color>, CodecError> {
        let transparency = self
            .attribute("transparency")
            .and_then(|value| value.parse::<f32>().ok());
        self.diffuse()
            .map(|packed| decode_color(packed, transparency))
            .transpose()
    }

    /// The scalars and the packed colors other than the diffuse color.
    pub(super) fn properties(&self) -> BTreeMap<NonBlankString, FiniteReal> {
        let scalars = [
            ("shininess", cadmpeg_core::nonblank_literal!("shininess")),
            (
                "transparency",
                cadmpeg_core::nonblank_literal!("material_transparency"),
            ),
        ]
        .into_iter()
        .filter_map(|(source, target)| {
            let value = self.attribute(source)?.parse::<f64>().ok()?;
            Some((target, FiniteReal::new(value)?))
        });
        let colors = [
            (
                "ambientColor",
                cadmpeg_core::nonblank_literal!("ambient_packed"),
            ),
            (
                "specularColor",
                cadmpeg_core::nonblank_literal!("specular_packed"),
            ),
            (
                "emissiveColor",
                cadmpeg_core::nonblank_literal!("emissive_packed"),
            ),
        ]
        .into_iter()
        .filter_map(|(source, target)| {
            Some((target, FiniteReal::new(f64::from(self.packed(source)?))?))
        });
        scalars.chain(colors).collect()
    }

    /// The stored material identity; an empty one states none.
    pub(super) fn uuid(&self) -> Option<String> {
        self.attribute("uuid")
            .filter(|uuid| !uuid.is_empty())
            .map(str::to_owned)
    }

    /// Whether the element stores an image or an image path.
    pub(super) fn has_image(&self) -> bool {
        ["image", "imagePath"]
            .iter()
            .any(|name| self.attribute(name).is_some_and(|value| !value.is_empty()))
    }
}

/// The color of a provider's lines or points: `color`, or, where the provider
/// stores no such property, the diffuse color of `material`. The transparency
/// of the material gives the opacity where it is in its domain.
pub(super) fn primitive_color(
    values: &HashMap<&str, roxmltree::Node<'_, '_>>,
    color: &str,
    material: &str,
    requires_alpha_conversion: bool,
) -> Result<Option<Color>, CodecError> {
    if let Some(node) = values.get(color) {
        return node
            .attribute("value")
            .and_then(|value| value.parse::<u32>().ok())
            .map(|value| convert_packed_alpha(value, requires_alpha_conversion))
            .map(|packed| decode_color(packed, None))
            .transpose();
    }
    let Some(node) = values.get(material) else {
        return Ok(None);
    };
    let material = MaterialElement::new(*node, requires_alpha_conversion);
    material.base_color().or_else(|_| {
        material
            .diffuse()
            .map(|packed| decode_color(packed, None))
            .transpose()
    })
}

/// Reports the images of `count` materials of one property, which stay in the
/// native property and its side entry.
pub(super) fn charge_images(
    losses: &mut Vec<LossNote>,
    provider_name: &str,
    property_name: &str,
    count: usize,
    provenance: SourceProvenance,
) {
    if count == 0 {
        return;
    }
    push_gui_appearance_loss(
        losses,
        FreecadLossCode::AppearanceMaterialImageNotTransferred,
        format_args!(
            "FCStd provider {provider_name} {property_name} stores an image or an image path in {count} material(s); the neutral appearances state no texture"
        ),
        provenance,
    );
}
