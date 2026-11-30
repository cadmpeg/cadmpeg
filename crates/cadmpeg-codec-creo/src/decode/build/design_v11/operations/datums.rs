// SPDX-License-Identifier: Apache-2.0
//! Datum planes and coordinate systems by their resolved frames.
//!
//! The decoder reads a datum's placed frame and not the constraints that
//! define it, so each construction carries an unread input beside its
//! resolved value (§5.9).

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::units::UnitVector3;

use crate::decode::operation::{CoordinateFrame, PlaneFrame};

use super::{frame_value, selections, Projected};

fn datum(element: DatumElement, native_options: NativeOptions) -> Projected {
    Projected::whole(FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

pub(super) fn plane(frame: Option<&PlaneFrame>, options: NativeOptions) -> Projected {
    let resolved = frame.and_then(|frame| {
        Some(PlaneValue {
            origin: frame.origin,
            normal: UnitVector3::normalized_nonzero(frame.normal.into())?,
            x_axis: UnitVector3::normalized_nonzero(frame.u_axis.into())?,
        })
    });
    datum(
        DatumElement::Plane(selections::unread_construction(resolved)),
        options,
    )
}

pub(super) fn frame(frame: Option<&CoordinateFrame>, options: NativeOptions) -> Projected {
    datum(
        DatumElement::Frame(selections::unread_construction(frame.map(frame_value))),
        options,
    )
}
