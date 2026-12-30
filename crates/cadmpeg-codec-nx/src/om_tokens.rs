// SPDX-License-Identifier: Apache-2.0
//! Literals used by the NX object-model decoder.

pub(crate) const ROOT_MARKER: &[u8] = b"\x04\x01\x0eNX ";
pub(crate) const HOST_GLOBALS: &[u8] = b"hostglobalvariables";
pub(crate) const CLASS_NAME_PREFIX: &[u8] = b"UGS::";
pub(crate) const NUMBER_PREFIX: &[u8] = b"(Number [";
