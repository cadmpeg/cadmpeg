// SPDX-License-Identifier: Apache-2.0
//! Native assembly joint payloads and wire admission.

use cadmpeg_ir::ids::Identity;

use super::frame::FiniteFrame;
use super::LinkTarget;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairedJointFamily(String);

impl PairedJointFamily {
    pub(crate) fn new(value: String) -> Result<Self, String> {
        if value.eq_ignore_ascii_case("grounded") {
            return Err("paired joint cannot use the grounded family".into());
        }
        Ok(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JointParameter {
    Scalar { raw: String, value: FiniteReal },
    Boolean { raw: String, value: bool },
    Native { raw: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParameterKind {
    Angle,
    Length,
    Boolean,
}

impl ParameterKind {
    pub(crate) fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Angle" | "AngleMin" | "AngleMax" => Self::Angle,
            "Distance" | "Distance2" | "LengthMin" | "LengthMax" => Self::Length,
            "EnableAngleMin" | "EnableAngleMax" | "EnableLengthMin" | "EnableLengthMax"
            | "Detach1" | "Detach2" | "Suppressed" | "Activated" => Self::Boolean,
            _ => return None,
        })
    }

    /// The element of the value of a property of type `type_name`, where such
    /// a property carries this kind.
    pub(crate) fn tag(self, type_name: &str) -> Option<&'static str> {
        match (self, type_name) {
            (Self::Angle, "App::PropertyAngle" | "App::PropertyFloat")
            | (Self::Length, "App::PropertyLength" | "App::PropertyFloat") => Some("Float"),
            (Self::Boolean, "App::PropertyBool") => Some("Bool"),
            _ => None,
        }
    }
}

impl JointParameter {
    pub(crate) fn from_raw(name: &str, raw: String) -> Result<Self, String> {
        match ParameterKind::of(name) {
            Some(ParameterKind::Angle | ParameterKind::Length) => {
                let value = raw
                    .parse::<f64>()
                    .map_err(|_| format!("joint parameter {name} has an invalid value {raw:?}"))?;
                let value = FiniteReal::new(value).ok_or_else(|| {
                    format!("joint parameter {name} has an invalid value {raw:?}")
                })?;
                Ok(Self::Scalar { raw, value })
            }
            Some(ParameterKind::Boolean) => Ok(Self::Boolean {
                value: raw == "true",
                raw,
            }),
            None => Ok(Self::Native { raw }),
        }
    }

    fn raw(&self) -> &str {
        match self {
            Self::Scalar { raw, .. } | Self::Boolean { raw, .. } | Self::Native { raw } => raw,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct JointParameters(BTreeMap<String, JointParameter>);

impl JointParameters {
    fn from_raw(parameters: BTreeMap<String, String>, joint_id: &str) -> Result<Self, String> {
        parameters
            .into_iter()
            .map(|(name, raw)| {
                let parameter = JointParameter::from_raw(&name, raw)
                    .map_err(|error| format!("joint {joint_id}: {error}"))?;
                Ok((name, parameter))
            })
            .collect::<Result<BTreeMap<_, _>, String>>()
            .map(Self)
    }

    #[cfg(test)]
    pub(crate) fn raw(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(JointParameter::raw)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &JointParameter)> {
        self.0
            .iter()
            .map(|(name, parameter)| (name.as_str(), parameter))
    }

    pub(crate) fn bool_value(&self, name: &str) -> Option<bool> {
        match self.0.get(name) {
            Some(JointParameter::Boolean { value, .. }) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn suppressed(&self) -> Option<bool> {
        self.bool_value("Activated")
            .map(|activated| !activated)
            .or_else(|| self.bool_value("Suppressed"))
    }

    pub(crate) fn scalar_value(&self, name: &str) -> Option<FiniteReal> {
        match self.0.get(name) {
            Some(JointParameter::Scalar { value, .. }) => Some(*value),
            _ => None,
        }
    }
}

/// One assembly joint or grounded-object constraint.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "JointRecordWire")]
pub(crate) struct JointRecord {
    /// Stable joint identity.
    id: Identity,
    /// Owning application object.
    object: Identity,
    /// Grounded object or paired connectors.
    pub(crate) body: JointBody,
    /// Joint scalar, limit, detach, enable, and suppression properties.
    parameters: JointParameters,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JointBody {
    Grounded {
        reference: Option<LinkTarget>,
        placement: FiniteFrame,
    },
    Pair {
        kind: PairedJointFamily,
        connectors: Box<[JointConnectorRecord; 2]>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JointConnectorRecord {
    pub(crate) reference: Option<LinkTarget>,
    pub(crate) placement: FiniteFrame,
    pub(crate) offset: FiniteFrame,
}

fn admit_joint_identities(id: String, object: String) -> Result<(Identity, Identity), String> {
    let id = Identity::new(id).map_err(|_| "joint id is invalid".to_owned())?;
    let object = Identity::new(object).map_err(|_| "joint object is invalid".to_owned())?;
    if !id.as_str().starts_with("fcstd:native:joint#") {
        return Err("joint id must name an FCStd native joint".to_owned());
    }
    if !object.as_str().starts_with("fcstd:native:object#") {
        return Err("joint object must name an FCStd native object".to_owned());
    }
    Ok((id, object))
}

impl JointRecord {
    pub(crate) fn try_new(
        id: String,
        object: String,
        body: JointBody,
        parameters: BTreeMap<String, JointParameter>,
    ) -> Result<Self, String> {
        let (id, object) = admit_joint_identities(id, object)?;
        Ok(Self {
            id,
            object,
            body,
            parameters: JointParameters(parameters),
        })
    }

    pub(crate) fn id(&self) -> &str {
        self.id.as_str()
    }

    pub(crate) fn object(&self) -> &str {
        self.object.as_str()
    }

    pub(crate) fn parameters(&self) -> &JointParameters {
        &self.parameters
    }

    pub(crate) fn kind(&self) -> &str {
        match &self.body {
            JointBody::Grounded { .. } => "grounded",
            JointBody::Pair { kind, .. } => kind.as_str(),
        }
    }

    pub(crate) fn references(&self) -> impl Iterator<Item = &LinkTarget> {
        let grounded = match &self.body {
            JointBody::Grounded { reference, .. } => reference.as_ref(),
            JointBody::Pair { .. } => None,
        };
        let paired = match &self.body {
            JointBody::Grounded { .. } => None,
            JointBody::Pair { connectors, .. } => Some(connectors),
        };
        grounded
            .into_iter()
            .chain(paired.into_iter().flat_map(|connectors| {
                connectors
                    .iter()
                    .filter_map(|connector| connector.reference.as_ref())
            }))
    }

    #[cfg(test)]
    pub(crate) fn placements(&self) -> Vec<[[f64; 4]; 4]> {
        match &self.body {
            JointBody::Grounded { placement, .. } => vec![placement.rows()],
            JointBody::Pair { connectors, .. } => {
                vec![
                    connectors[0].placement.rows(),
                    connectors[1].placement.rows(),
                ]
            }
        }
    }
}

#[derive(Deserialize)]
struct JointRecordWire {
    id: String,
    object: String,
    kind: String,
    references: Vec<Option<LinkTarget>>,
    placements: Vec<[[f64; 4]; 4]>,
    offsets: Vec<[[f64; 4]; 4]>,
    parameters: BTreeMap<String, String>,
}

struct JointReferencesOut<'a>(&'a JointBody);

impl Serialize for JointReferencesOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            JointBody::Grounded { reference, .. } => {
                serializer.collect_seq(std::iter::once(reference.as_ref()))
            }
            JointBody::Pair { connectors, .. } => serializer.collect_seq(
                connectors
                    .iter()
                    .map(|connector| connector.reference.as_ref()),
            ),
        }
    }
}

struct JointPlacementsOut<'a>(&'a JointBody);

impl Serialize for JointPlacementsOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            JointBody::Grounded { placement, .. } => {
                serializer.collect_seq(std::iter::once(placement.rows()))
            }
            JointBody::Pair { connectors, .. } => serializer.collect_seq(
                connectors
                    .iter()
                    .map(|connector| connector.placement.rows()),
            ),
        }
    }
}

struct JointOffsetsOut<'a>(&'a JointBody);

impl Serialize for JointOffsetsOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            JointBody::Grounded { .. } => {
                serializer.collect_seq(std::iter::empty::<[[f64; 4]; 4]>())
            }
            JointBody::Pair { connectors, .. } => {
                serializer.collect_seq(connectors.iter().map(|connector| connector.offset.rows()))
            }
        }
    }
}

struct JointParametersOut<'a>(&'a JointParameters);

impl Serialize for JointParametersOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0 .0.iter().map(|(name, value)| (name, value.raw())))
    }
}

#[derive(Serialize)]
struct JointRecordOut<'a> {
    id: &'a str,
    object: &'a str,
    kind: &'a str,
    references: JointReferencesOut<'a>,
    placements: JointPlacementsOut<'a>,
    offsets: JointOffsetsOut<'a>,
    parameters: JointParametersOut<'a>,
}

impl Serialize for JointRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        JointRecordOut {
            id: self.id(),
            object: self.object(),
            kind: self.kind(),
            references: JointReferencesOut(&self.body),
            placements: JointPlacementsOut(&self.body),
            offsets: JointOffsetsOut(&self.body),
            parameters: JointParametersOut(&self.parameters),
        }
        .serialize(serializer)
    }
}

impl TryFrom<JointRecordWire> for JointRecord {
    type Error = String;

    fn try_from(wire: JointRecordWire) -> Result<Self, Self::Error> {
        let (id, object) = admit_joint_identities(wire.id, wire.object)?;
        let parameters = JointParameters::from_raw(wire.parameters, id.as_str())?;
        let body = if wire.kind == "grounded" {
            let [placement] = <[_; 1]>::try_from(wire.placements)
                .map_err(|_| "grounded joint must carry exactly one placement".to_owned())?;
            if !wire.offsets.is_empty() {
                return Err("grounded joint cannot carry offsets".to_owned());
            }
            let mut references = wire.references.into_iter();
            let reference = references.next().flatten();
            if references.next().is_some() {
                return Err("grounded joint must carry at most one reference".to_owned());
            }
            JointBody::Grounded {
                reference,
                placement: placement
                    .try_into()
                    .map_err(|error| format!("placements: {error}"))?,
            }
        } else {
            let [first_placement, second_placement] = <[_; 2]>::try_from(wire.placements)
                .map_err(|_| "paired joint must carry two placements".to_owned())?;
            let [first_offset, second_offset] = <[_; 2]>::try_from(wire.offsets)
                .map_err(|_| "paired joint must carry two offsets".to_owned())?;
            let mut references = wire.references.into_iter();
            let first_reference = references.next().flatten();
            let second_reference = references.next().flatten();
            if references.next().is_some() {
                return Err("paired joint carries more than two references".to_owned());
            }
            JointBody::Pair {
                kind: PairedJointFamily::new(wire.kind)?,
                connectors: Box::new([
                    JointConnectorRecord {
                        reference: first_reference,
                        placement: first_placement
                            .try_into()
                            .map_err(|error| format!("placements: {error}"))?,
                        offset: first_offset
                            .try_into()
                            .map_err(|error| format!("offsets: {error}"))?,
                    },
                    JointConnectorRecord {
                        reference: second_reference,
                        placement: second_placement
                            .try_into()
                            .map_err(|error| format!("placements: {error}"))?,
                        offset: second_offset
                            .try_into()
                            .map_err(|error| format!("offsets: {error}"))?,
                    },
                ]),
            }
        };
        Ok(Self {
            id,
            object,
            body,
            parameters,
        })
    }
}
