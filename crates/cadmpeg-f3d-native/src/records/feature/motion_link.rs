// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use serde::{Deserialize, Serialize};

pub const ROTATE_Z: u32 = 2;
pub const SLIDE_Z: u32 = 8;
use crate::records::DESIGN_LENGTH_TO_MILLIMETRE;
pub const SCOPE_TYPE: &str = "29098FE8-08FC-4FD8-9D31-42CF164F73EB";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignLinkedMotions {
    pub joints: [u32; 2],
    /// The freedom that the link drives in each joint.
    pub freedoms: [u32; 2],
    /// The coupled values as stored: radians for a rotation, centimetres for
    /// a translation.
    pub values: [PositiveReal; 2],
    /// Whether the motions have opposite senses.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinkedRatio {
    Rotations(FiniteReal),
    /// The rotation of the joint `pinion` in radians per millimetre of travel
    /// of the other joint.
    RackPinion {
        ratio: FiniteReal,
        pinion: usize,
    },
}

impl DesignLinkedMotions {
    pub fn ratio(&self) -> Option<LinkedRatio> {
        let [first, second] = self.values.map(PositiveReal::get);
        let signed = |ratio: f64| {
            let ratio = PositiveReal::new(ratio)?.get();
            FiniteReal::new(if self.reversed { -ratio } else { ratio })
        };
        match self.freedoms {
            [ROTATE_Z, ROTATE_Z] => signed(second / first).map(LinkedRatio::Rotations),
            [ROTATE_Z, SLIDE_Z] => {
                let ratio = signed(first / (second * DESIGN_LENGTH_TO_MILLIMETRE))?;
                Some(LinkedRatio::RackPinion { ratio, pinion: 0 })
            }
            [SLIDE_Z, ROTATE_Z] => {
                let ratio = signed(second / (first * DESIGN_LENGTH_TO_MILLIMETRE))?;
                Some(LinkedRatio::RackPinion { ratio, pinion: 1 })
            }
            _ => None,
        }
    }

    pub fn is_valid(&self) -> bool {
        let [first, second] = self.joints;
        first != 0
            && second != 0
            && first != second
            && (self.freedoms == [SLIDE_Z; 2] || self.ratio().is_some())
    }
}
