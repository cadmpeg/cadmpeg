// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use serde::{Deserialize, Serialize};

pub(crate) const ROTATE_Z: u32 = 2;
pub(crate) const SCOPE_TYPE: &str = "29098FE8-08FC-4FD8-9D31-42CF164F73EB";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignLinkedRotations {
    pub(crate) joints: [u32; 2],
    pub(crate) angles: [PositiveReal; 2],
    /// Whether the joints turn opposite ways.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) reversed: bool,
}

impl DesignLinkedRotations {
    /// The rotation of the second joint per rotation of the first, negative
    /// where they turn opposite ways.
    pub(crate) fn ratio(&self) -> Option<FiniteReal> {
        let [first, second] = self.angles;
        let ratio = PositiveReal::new(second.get() / first.get())?.get();
        FiniteReal::new(if self.reversed { -ratio } else { ratio })
    }

    pub(crate) fn is_valid(&self) -> bool {
        let [first, second] = self.joints;
        first != 0 && second != 0 && first != second && self.ratio().is_some()
    }
}

rewrite_native_record!(DesignLinkedRotations, []; { joints, angles, reversed });
