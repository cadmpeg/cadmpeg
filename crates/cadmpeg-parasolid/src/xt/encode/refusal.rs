// SPDX-License-Identifier: Apache-2.0
//! The records that a transmit write cannot state.

use cadmpeg_core::CodecError;

/// One record that the XT writers cannot state.
#[derive(Debug)]
pub struct RecordRefusal {
    /// The identity of the record.
    pub record: String,
    /// Whether the refusal depends on the other records written with this one:
    /// the fins of an edge, or the surfaces that share a pcurve. Else the
    /// record refuses in any model that holds it.
    pub combined: bool,
    /// Why the writers cannot state the record.
    pub error: CodecError,
}

/// Why a write returns no stream.
#[derive(Debug)]
pub enum Refused {
    /// Records that the writers cannot state, in the order in which they met
    /// them. The list is not empty.
    Records(Vec<RecordRefusal>),
    /// A refusal that names no record.
    Other(CodecError),
}

impl From<CodecError> for Refused {
    fn from(error: CodecError) -> Self {
        Self::Other(error)
    }
}

impl From<cadmpeg_core::decode::ResourceLimit> for Refused {
    fn from(limit: cadmpeg_core::decode::ResourceLimit) -> Self {
        Self::Other(limit.into())
    }
}

/// The first refusal, which is the one a write that stops at it reports.
impl From<Refused> for CodecError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Records(records) => records.into_iter().next().map_or_else(
                || CodecError::malformed("XT transmit refusal names no record"),
                |refusal| refusal.error,
            ),
            Refused::Other(error) => error,
        }
    }
}
