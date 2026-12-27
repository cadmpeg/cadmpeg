// SPDX-License-Identifier: Apache-2.0
//! The one door that mints the identities the NX decoder creates.

use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::ids::{
    Identity, IdentityComponent, IdentityKey, IdentityKeyTail, IdentityNamespace,
};
use cadmpeg_ir::{identity_component, identity_key};

const NX: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdScope(IdentityComponent);

impl IdScope {
    pub(crate) fn native(scope: impl Into<IdentityComponent>) -> Self {
        Self(scope.into())
    }

    pub(crate) fn container() -> Self {
        Self::native(identity_component!("container"))
    }

    pub(crate) fn of(prefix: &str) -> Option<Self> {
        let scope = prefix.strip_prefix("nx:")?;
        let Ok(scope) = IdentityComponent::try_new(scope) else {
            return None;
        };
        Some(Self(scope))
    }

    pub(crate) fn id<T: From<Identity>>(
        &self,
        kind: &IdentityComponent,
        key: impl Into<IdentityKey>,
    ) -> T {
        Identity::compose(&IdentityNamespace::from_components(NX, &self.0, kind), key).into()
    }

    pub(crate) fn try_id<T: From<Identity>>(
        &self,
        kind: &IdentityComponent,
        key: impl Into<String>,
    ) -> Option<T> {
        let Ok(key) = IdentityKey::try_new(key) else {
            return None;
        };
        Some(self.id(kind, key))
    }
}

pub(crate) fn extended_id<T: From<Identity>>(base: &str, suffix: &IdentityKey) -> Option<T> {
    let Ok(base) = Identity::new(base) else {
        return None;
    };
    let tail = IdentityKeyTail::empty()
        .then(identity_key!(":"))
        .then(suffix);
    Some(base.with_key_tail(&tail).into())
}

pub(crate) fn native_entity_key(id: &str) -> Option<IdentityKey> {
    let Ok(key) = IdentityKey::try_new(id.replace([':', '#'], "-")) else {
        return None;
    };
    Some(key)
}
