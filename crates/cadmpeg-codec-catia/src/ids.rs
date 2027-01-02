// SPDX-License-Identifier: Apache-2.0
//! Admission of native identities for neutral history references.

use std::fmt::Display;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{ContainerId, ParameterId};
use cadmpeg_ir::ids::{Identity, IdentityComponent, IdentityError, UnknownId};

pub(crate) fn scoped_id<T>(
    scope: &str,
    kind: &str,
    key: impl Display,
    mint: impl FnOnce(String) -> Result<T, IdentityError>,
) -> Result<T, CodecError> {
    mint(format!("catia:{scope}:{kind}#{key}")).map_err(CodecError::malformed)
}

pub(crate) fn neutral_history_id(
    native_id: &str,
    kind: &IdentityComponent,
) -> Result<Identity, CodecError> {
    let native = Identity::new(native_id.to_owned()).map_err(CodecError::malformed)?;
    let (namespace, key) = native
        .as_str()
        .split_once('#')
        .ok_or_else(|| CodecError::malformed("CATIA history identity has no key"))?;
    let (format, rest) = namespace
        .split_once(':')
        .ok_or_else(|| CodecError::malformed("CATIA history identity has no format"))?;
    let (scope, _) = rest
        .split_once(':')
        .ok_or_else(|| CodecError::malformed("CATIA history identity has no scope"))?;
    let derived = format!("{format}:{scope}:{}#{key}", kind.as_str());
    Identity::new(derived).map_err(CodecError::malformed)
}

pub(crate) fn neutral_parameter_id(native_id: &str) -> Result<ParameterId, CodecError> {
    neutral_history_id(native_id, &cadmpeg_ir::identity_component!("parameter"))
        .map(ParameterId::from)
}

pub(crate) fn neutral_container_id(native_id: &str) -> Result<ContainerId, CodecError> {
    neutral_history_id(native_id, &cadmpeg_ir::identity_component!("container"))
        .map(ContainerId::from)
}

pub(crate) fn source_image_id() -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "native", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}
