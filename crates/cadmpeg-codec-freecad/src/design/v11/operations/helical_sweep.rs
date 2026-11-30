// SPDX-License-Identifier: Apache-2.0
//! An additive or subtractive helix stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::PostStep;
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixTaper, SpiralLaw,
};
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroLength, PositiveLength};

use crate::design::helical_sweep::{ReadHelicalSweep, ReadHelixMode};

use super::{
    axis_frame, kinds, sloped, stated_boolean, unread, BodyForm, Construction, ConstructionInput,
    Dimension, FeatureOperation, InputReference, LossNote, NativeOption, SolidOutput, Stating,
};

/// The design sweep of `read`, and whether a stored operand is not in it. A
/// value `Mode` does not drive follows from the stated ones.
pub(super) fn state(
    read: &ReadHelicalSweep,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let (profile, partial) = stating.profile(&read.profile);
    let mut dropped = Vec::new();
    if partial {
        dropped.push("profile");
    }
    let length = |name: &str, value: f64| {
        PositiveLength::new(value).map(|length| stating.dimension(name, length, value))
    };
    let turns = || Some(stating.dimension("Turns", read.turns, read.turns.get()));
    let (pitch, height) = (
        length("Pitch", read.pitch.get()),
        length("Height", read.height.get()),
    );
    let angle = || {
        let angle = read.angle;
        sloped(stating, "Angle", angle, angle.get(), HelixTaper::Angle)
    };
    let (shape, complete) = match read.mode {
        ReadHelixMode::PitchHeightAngle => {
            let complete = pitch.is_some() && height.is_some();
            let law = HelixLaw::PitchHeight { pitch, height };
            (helix(law, angle()), complete)
        }
        ReadHelixMode::PitchTurnsAngle => {
            let complete = pitch.is_some();
            let law = HelixLaw::PitchTurns {
                pitch,
                turns: turns(),
            };
            (helix(law, angle()), complete)
        }
        ReadHelixMode::HeightTurnsAngle => {
            let complete = height.is_some();
            let law = HelixLaw::HeightTurns {
                height,
                turns: turns(),
            };
            (helix(law, angle()), complete)
        }
        ReadHelixMode::HeightTurnsGrowth if read.height.get() == 0.0 => {
            let pitch = NonZeroLength::new(read.growth.get())
                .map(|growth| stating.dimension("Growth", growth, growth.get()));
            let complete = pitch.is_some();
            let law = Some(SpiralLaw::PitchTurns {
                pitch,
                turns: turns(),
            });
            (HelixShape::Spiral { law }, complete)
        }
        ReadHelixMode::HeightTurnsGrowth => {
            let complete = height.is_some();
            let law = HelixLaw::HeightTurns {
                height,
                turns: turns(),
            };
            let growth = read.growth;
            let taper = sloped(stating, "Growth", growth, growth.get(), HelixTaper::Growth);
            (helix(law, taper), complete)
        }
    };
    if !complete {
        dropped.push("helix law");
    }
    let resolved = axis_frame(
        read.axis_origin,
        if read.reversed {
            read.axis_direction.reversed()
        } else {
            read.axis_direction
        },
    );
    if resolved.is_none() {
        dropped.push("helix axis");
    }
    let placement = Construction::<kinds::Frame> {
        inputs: read
            .reference
            .iter()
            .map(|property| ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(unread(
                    Some(property),
                    &stating.anchor,
                ))),
                value: None,
                reversed: None,
            })
            .collect(),
        after: if read.reversed {
            vec![PostStep::Flip(stating.flag("Reversed", true))]
        } else {
            Vec::new()
        },
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    };
    stating.note(&dropped, losses);
    let mut native_options = BTreeMap::new();
    if let Some(allow) = read.allow_multi.stored() {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(stating.flag("AllowMultiFace", allow)),
        );
    }
    let mut source_settings = BTreeMap::new();
    if let Some(tolerance) = read.tolerance {
        let value = FiniteReal::from(tolerance);
        source_settings.insert(
            cadmpeg_ir::codec_name!("fcstd:Tolerance"),
            NativeOption::Real(stating.dimension("Tolerance", value, value.get())),
        );
    }
    let operation = FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
        section: HelicalSection::Profile(profile),
        helix: Helix {
            placement,
            start: None,
            shape,
            hand: Some(Dimension::Literal(if read.left_handed {
                Hand::Left
            } else {
                Hand::Right
            })),
        },
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
        },
        native_options,
        source_settings,
    }));
    (
        operation,
        dropped.iter().any(|operand| *operand != "profile"),
    )
}

fn helix(law: HelixLaw, taper: Option<HelixTaper>) -> HelixShape {
    HelixShape::Helix {
        law: Some(law),
        taper,
    }
}
