// SPDX-License-Identifier: Apache-2.0
//! Geometric tolerance zones in canonical millimetres.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::PmiTarget;
use crate::design::names::NativeName;
use crate::references::InstanceTarget;
use crate::scalar::{Length, PositiveLength};

/// The form of one geometric tolerance zone and its projected extents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ToleranceZone {
    /// The zone's form.
    pub form: ToleranceZoneForm,
    /// Projected extents of this zone, in source order.
    pub projections: Vec<ToleranceProjection>,
}

/// The form of a tolerance zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToleranceZoneForm {
    /// A zone within a cylinder or within a circle.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    CylindricalOrCircular,
    /// A zone within a sphere.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Spherical,
    /// The source's own name of another form.
    Native(NativeName),
}

/// A projected tolerance zone and its terminating feature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ToleranceProjection {
    /// Features that bound the projected zone.
    pub boundaries: Vec<InstanceTarget<PmiTarget>>,
    /// The geometry of the feature at the projection end.
    pub end: Vec<InstanceTarget<PmiTarget>>,
    /// Positive projection length in millimetres.
    pub length: PositiveLength,
    /// Signed projection offset in millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset"
    )]
    pub offset: Option<Length>,
}

rewrite_record!(ToleranceZone, []; {form, projections});
rewrite_enum!(ToleranceZoneForm, []; {
    CylindricalOrCircular,
    Spherical,
    Native(field0),
});
rewrite_record!(ToleranceProjection, []; {boundaries, end, length, offset});

cadmpeg_core::named_optional_field!(deserialize_offset, Length, "offset");

impl ToleranceProjection {
    /// Features that bound or terminate this projection.
    pub fn targets(&self) -> impl Iterator<Item = &InstanceTarget<PmiTarget>> {
        self.boundaries.iter().chain(&self.end)
    }

    /// Mutable features that bound or terminate this projection.
    pub(crate) fn targets_mut(&mut self) -> impl Iterator<Item = &mut InstanceTarget<PmiTarget>> {
        self.boundaries.iter_mut().chain(&mut self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::{ToleranceZone, ToleranceZoneForm};
    use crate::design::names::{NativeName, NativeNameValue};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_zone_form_states_its_kind_alone_or_its_source_name() {
        let zone = cadmpeg_core::json!({"form": {"kind": "spherical"}, "projections": []});
        let read = json::from_value::<ToleranceZone>(zone.clone()).expect("a typed form");
        assert_eq!(read.form, ToleranceZoneForm::Spherical);
        assert_eq!(json::to_value(&read).expect("serialize"), zone);
        for value in [serde_json::Value::Null, cadmpeg_core::json!({})] {
            assert!(json::from_value::<ToleranceZoneForm>(
                cadmpeg_core::json!({"kind": "spherical", "value": value})
            )
            .is_err());
        }
        let native = cadmpeg_core::json!({
            "kind": "native",
            "codec": "step",
            "value": {"kind": "text", "value": "square"}
        });
        assert_eq!(
            json::from_value::<ToleranceZoneForm>(native).expect("another form"),
            ToleranceZoneForm::Native(NativeName {
                codec: crate::codec_id!("step"),
                value: NativeNameValue::Text(cadmpeg_core::nonblank_literal!("square")),
            })
        );
        assert!(json::from_value::<ToleranceZone>(
            cadmpeg_core::json!({"form": "cylindrical or circular", "projections": []})
        )
        .is_err());
    }
}
