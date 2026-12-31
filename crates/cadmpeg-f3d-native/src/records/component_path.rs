// SPDX-License-Identifier: Apache-2.0
//! Component-path carriers of any length
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

use super::identity::{DesignAffineTransform, EPS_PLACEMENT_RIGID};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_path_transform,
    ComponentPathTransform,
    "transform"
);
cadmpeg_core::named_optional_field!(
    deserialize_closing_chain,
    DesignComponentPathClosingChain,
    "closing_chain"
);

/// A finite affine matrix with an orthonormal linear block. The determinant
/// is `1` or `-1`; `-1` is a mirrored placement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub struct ComponentPathTransform(DesignAffineTransform);

impl ComponentPathTransform {
    pub fn rows(self) -> [[f64; 4]; 4] {
        self.0.rows()
    }
}

impl TryFrom<[[f64; 4]; 4]> for ComponentPathTransform {
    type Error = String;
    fn try_from(rows: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        Ok(Self(
            DesignAffineTransform::try_from_checked(
                rows,
                |transform| {
                    transform.orientation().is_some()
                        && transform.rigid_deviation() <= EPS_PLACEMENT_RIGID
                },
                "transform must be a finite orthonormal affine matrix",
            )?
            .chained()?,
        ))
    }
}

impl From<ComponentPathTransform> for [[f64; 4]; 4] {
    fn from(value: ComponentPathTransform) -> Self {
        value.rows()
    }
}

/// What a path element names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignComponentPathElementKind {
    /// A component-definition record that a local occurrence carrier of the
    /// same Design stream names as its definition.
    Component,
    /// A local occurrence carrier of the same Design stream.
    Occurrence,
    /// A record that no local occurrence carrier names or is.
    Other,
}

impl DesignComponentPathElementKind {
    pub fn admits_inline_type(self, guid: Option<&str>) -> bool {
        guid.is_none_or(|guid| match self {
            Self::Component => guid.eq_ignore_ascii_case(super::body_ownership::COMPONENT_GUID),
            Self::Occurrence => guid.eq_ignore_ascii_case("CE2913AA-CFE0-4F04-9102-24424ED3BCFA"),
            Self::Other => false,
        })
    }
}

/// One element of a component path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignComponentPathElement {
    /// Indexed record that the element references.
    pub record_index: u64,
    pub kind: DesignComponentPathElementKind,
    /// The stored u32 instance discriminator.
    pub discriminator: u32,
}

/// Decoded closing occurrence chain of a component-path carrier record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesignComponentPathClosingChain {
    /// Counted references that all resolve to local component or occurrence records.
    Records { records: Vec<u64> },
    /// Occurrence numbers of the form that counts no reference.
    Numbers { numbers: Vec<u32> },
    /// Non-empty counted references that do not all resolve locally.
    Unresolved,
}

/// A component-path carrier whose elements are all local references.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignComponentPath {
    /// Stable native record identity.
    pub id: String,
    /// The carrier's own indexed record.
    pub carrier_record_index: u64,
    /// Path elements in stored order.
    pub elements: Vec<DesignComponentPathElement>,
    /// World pose in centimetres. `None` is the stored identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_transform"
    )]
    pub transform: Option<ComponentPathTransform>,
    /// Decoded closing occurrence chain of `frame_bytes`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_closing_chain"
    )]
    pub closing_chain: Option<DesignComponentPathClosingChain>,
    /// The complete carrier record, header included.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
}
