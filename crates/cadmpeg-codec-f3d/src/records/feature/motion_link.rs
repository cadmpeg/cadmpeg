// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use serde::{Deserialize, Serialize};

/// The freedom code of a rotation about the connector z axis.
pub(crate) const ROTATE_Z: u32 = 2;
/// The freedom code of a translation along the connector z axis.
pub(crate) const SLIDE_Z: u32 = 8;
const MM_PER_CM: f64 = 10.0;
pub(crate) const SCOPE_TYPE: &str = "29098FE8-08FC-4FD8-9D31-42CF164F73EB";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignLinkedMotions {
    pub(crate) joints: [u32; 2],
    /// The freedom that the link drives in each joint.
    pub(crate) freedoms: [u32; 2],
    /// The coupled values as stored: radians for a rotation, centimetres for
    /// a translation.
    pub(crate) values: [PositiveReal; 2],
    /// Whether the motions have opposite senses.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) reversed: bool,
}

/// The ratio of two linked motions, negative where they have opposite senses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LinkedRatio {
    /// The rotation of the second joint per rotation of the first.
    Rotations(FiniteReal),
    /// The rotation of the joint `pinion` in radians per millimetre of travel
    /// of the other joint.
    RackPinion { ratio: FiniteReal, pinion: usize },
}

impl DesignLinkedMotions {
    /// `None` for two translations.
    pub(crate) fn ratio(&self) -> Option<LinkedRatio> {
        let [first, second] = self.values.map(PositiveReal::get);
        let signed = |ratio: f64| {
            let ratio = PositiveReal::new(ratio)?.get();
            FiniteReal::new(if self.reversed { -ratio } else { ratio })
        };
        match self.freedoms {
            [ROTATE_Z, ROTATE_Z] => signed(second / first).map(LinkedRatio::Rotations),
            [ROTATE_Z, SLIDE_Z] => {
                let ratio = signed(first / (second * MM_PER_CM))?;
                Some(LinkedRatio::RackPinion { ratio, pinion: 0 })
            }
            [SLIDE_Z, ROTATE_Z] => {
                let ratio = signed(second / (first * MM_PER_CM))?;
                Some(LinkedRatio::RackPinion { ratio, pinion: 1 })
            }
            _ => None,
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        let [first, second] = self.joints;
        first != 0
            && second != 0
            && first != second
            && (self.freedoms == [SLIDE_Z; 2] || self.ratio().is_some())
    }
}

rewrite_native_record!(DesignLinkedMotions, []; { joints, freedoms, values, reversed });
