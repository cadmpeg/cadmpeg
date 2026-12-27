// SPDX-License-Identifier: Apache-2.0
//! Why a face has no tessellation.

/// Why a face has no tessellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    reason: String,
    pub(crate) misoriented: bool,
}

impl Refusal {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: false,
        }
    }

    pub(crate) fn misoriented(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: true,
        }
    }

    pub(crate) fn resource(limit: impl std::fmt::Debug) -> Self {
        Self::new(format!(
            "an evaluation exceeded a resource limit: {limit:?}"
        ))
    }

    /// The reason.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for Refusal {}
