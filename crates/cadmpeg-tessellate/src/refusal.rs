// SPDX-License-Identifier: Apache-2.0
//! Why a face has no tessellation.

/// Why a face has no tessellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    reason: String,
    pub(crate) misoriented: bool,
    resource_limit: bool,
}

impl Refusal {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: false,
            resource_limit: false,
        }
    }

    pub(crate) fn misoriented(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: true,
            resource_limit: false,
        }
    }

    pub(crate) fn resource(limit: impl std::fmt::Debug) -> Self {
        Self {
            reason: format!("an evaluation exceeded a resource limit: {limit:?}"),
            misoriented: false,
            resource_limit: true,
        }
    }

    /// Whether evaluation exceeded a resource limit.
    #[must_use]
    pub const fn is_resource_limit(&self) -> bool {
        self.resource_limit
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
