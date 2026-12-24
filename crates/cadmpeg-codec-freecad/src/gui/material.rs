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

    /// The diffuse color with the opacity that `transparency` states, and
    /// opaque where the material stores none. The low byte of the packed color
    /// states no opacity. An error is a transparency that does not read or is
    /// outside its domain.
    pub(super) fn base_color(&self) -> Result<Option<Color>, CodecError> {
        let Some(packed) = self.diffuse() else {
            return Ok(None);
        };
        let transparency = match self.attribute("transparency") {
            None => 0.0,
            Some(value) => value.parse::<f32>().map_err(|_| {
                CodecError::Malformed("material transparency must be a number".into())
            })?,
        };
        decode_color(packed, Some(transparency)).map(Some)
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
/// stores no such property, the diffuse color of `material`. A refused
/// transparency of the material is a loss, and the color is then opaque.
pub(super) fn primitive_color(
    values: &HashMap<&str, roxmltree::Node<'_, '_>>,
    provider_name: &str,
    [color, material]: [&str; 2],
    requires_alpha_conversion: bool,
    losses: &mut Vec<LossNote>,
    provenance: SourceProvenance,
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
    let element = MaterialElement::new(*node, requires_alpha_conversion);
    element.base_color().or_else(|_| {
        push_gui_appearance_loss(
            losses,
            FreecadLossCode::AppearanceStateNotTransferred,
            format_args!(
                "FCStd provider {provider_name} {material} stores the transparency {:?}, which is not a number in [0, 1]; its color is taken as opaque",
                element.attribute("transparency").unwrap_or_default()
            ),
            provenance,
        );
        element
            .diffuse()
            .map(|packed| decode_color(packed, Some(0.0)))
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
