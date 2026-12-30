// SPDX-License-Identifier: Apache-2.0
//! The identities that the decoder mints for records of the `STEP_DATA`
//! feature model.

use cadmpeg_core::CodecError;

pub(crate) fn mint<I: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>>(
    kind: &str,
    record: impl std::fmt::Display,
) -> Result<I, CodecError> {
    I::try_from(format!("alibre:step:{kind}#{record}")).map_err(|_| {
        CodecError::malformed(format_args!(
            "STEP_DATA feature model: a generated identity is invalid"
        ))
    })
}
