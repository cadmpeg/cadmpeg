// SPDX-License-Identifier: Apache-2.0
//! Native object identities coupled to their persisted names.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectIdentity {
    id: String,
    name: String,
}

impl ObjectIdentity {
    pub(crate) fn from_name(name: String) -> Self {
        let id = super::native_id("object", &name);
        Self { id, name }
    }

    pub(crate) fn try_new(id: String, name: String) -> Result<Self, String> {
        if !id.strip_prefix("fcstd:native:object#").is_some_and(|key| {
            key == cadmpeg_ir::ids::IdentityKey::encode_segment(&name).into_string()
        }) {
            return Err("object id disagrees with persisted name".to_owned());
        }
        Ok(Self { id, name })
    }

    pub(crate) fn id(&self) -> &String {
        &self.id
    }

    pub(crate) fn name(&self) -> &String {
        &self.name
    }
}
