// SPDX-License-Identifier: Apache-2.0
//! Native display-override pose record definitions.

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

/// Instance name of the occurrence-placement record that places the root component.
pub(crate) const ROOT_INSTANCE_NAME: &[u8] = b"rootInstance";

// resource-cap: MAX_PATH_ELEMENTS = 2
pub(crate) const MAX_PATH_ELEMENTS: usize = 1024;
const EPS_SCENE_ORTHONORMAL: f64 = 1e-6;

pub(crate) fn valid_path_length(count: usize) -> bool {
    count < MAX_PATH_ELEMENTS && count.is_multiple_of(2)
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SceneBinding {
    Bound { occurrence: OccurrenceId },
    Ambiguous {},
    Unbound {},
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub(crate) struct SceneTransform(pub(crate) [[f64; 4]; 4]);

impl TryFrom<[[f64; 4]; 4]> for SceneTransform {
    type Error = &'static str;

    fn try_from(matrix: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        let transform = Transform::from_matrix(matrix)
            .ok_or("scene transform requires a finite affine matrix")?;
        if transform.rigid_deviation() > EPS_SCENE_ORTHONORMAL {
            return Err("scene transform rotation must be orthonormal");
        }
        transform
            .nearest_rigid(EPS_SCENE_ORTHONORMAL)
            .ok_or("scene transform rotation must have determinant one")?;
        Ok(Self(matrix))
    }
}

impl From<SceneTransform> for [[f64; 4]; 4] {
    fn from(value: SceneTransform) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<u64>", into = "Vec<u64>")]
pub(crate) struct ScenePath(pub(crate) Vec<u64>);

impl TryFrom<Vec<u64>> for ScenePath {
    type Error = &'static str;
    fn try_from(path: Vec<u64>) -> Result<Self, Self::Error> {
        if valid_path_length(path.len()) {
            Ok(Self(path))
        } else {
            Err("override path requires a bounded even count")
        }
    }
}
impl From<ScenePath> for Vec<u64> {
    fn from(value: ScenePath) -> Self {
        value.0
    }
}

cadmpeg_core::named_optional_field!(deserialize_tagged_from, u64, "tagged_from");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DisplayPose {
    pub(crate) id: String,
    pub(crate) stream: String,
    pub(crate) byte_offset: u64,
    pub(crate) path: ScenePath,
    /// First tagged element; zero means that the complete path is tagged.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tagged_from"
    )]
    pub(crate) tagged_from: Option<u64>,
    pub(crate) transform: SceneTransform,
    pub(crate) binding: SceneBinding,
}
