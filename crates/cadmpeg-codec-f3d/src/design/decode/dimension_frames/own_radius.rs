// SPDX-License-Identifier: Apache-2.0
//! Radial dimensions of one size in one sketch whose frames each name a circle
//! of their own (DR-1285).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::exactly_one;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;

use crate::design::dimensions::{
    each_names_its_own, frame_measures_circle, states_size_of_circle, FrameReading,
};

pub(super) struct RadialOwners<'a> {
    pub(super) stream: &'a str,
    pub(super) owners: &'a [DesignParameterOwner],
    /// The parameter of each owner record.
    pub(super) parameters: &'a HashMap<(&'a str, u32), &'a DesignParameter>,
    pub(super) curves: &'a [SketchCurveIdentity],
    pub(super) readings: &'a HashMap<(&'a str, u32), FrameReading>,
}

impl<'a> RadialOwners<'a> {
    /// The owners of the `frames` of this stream whose parameter measures the
    /// one circle that its frames name. At least one other parameter of the
    /// same scope states the size of that circle, and the frames of each such
    /// parameter name one circle that no other of them names.
    pub(super) fn with_own_circle<'f>(
        &self,
        frames: impl IntoIterator<Item = &'f DesignDimensionAnnotationFrame>,
    ) -> HashSet<u32> {
        let mut named = HashMap::<u32, HashSet<Option<u32>>>::new();
        let mut circles = HashMap::new();
        for frame in frames {
            let circle = self.measured_circle(frame);
            named
                .entry(frame.governing_owner_record_index)
                .or_default()
                .insert(circle.map(|circle| circle.record_index));
            if let Some(circle) = circle {
                circles.insert(frame.governing_owner_record_index, circle);
            }
        }
        let own = |owner: u32| exactly_one(named.get(&owner)?.iter().copied()).flatten();
        let mut settled = HashSet::new();
        for (owner, circle) in circles {
            let Some(scope) = exactly_one(
                self.owners_with_parameter()
                    .filter(|(row, _)| row.record_index() == owner),
            )
            .map(|(row, _)| row.scope_record_index()) else {
                continue;
            };
            let peers = self
                .owners_with_parameter()
                .filter(|(row, parameter)| {
                    row.scope_record_index() == scope
                        && states_size_of_circle(self.stream, parameter, circle, self.readings)
                })
                .map(|(row, _)| own(row.record_index()));
            if each_names_its_own(peers) {
                settled.insert(owner);
            }
        }
        settled
    }

    fn owners_with_parameter(
        &self,
    ) -> impl Iterator<Item = (&'a DesignParameterOwner, &'a DesignParameter)> {
        let Self {
            stream, parameters, ..
        } = *self;
        self.owners
            .iter()
            .filter(move |owner| native_stream(owner.id()) == Some(stream))
            .filter_map(move |owner| {
                Some((owner, *parameters.get(&(stream, owner.record_index()))?))
            })
    }

    /// The circle or arc that `frame` names as its only member, where its
    /// stored radius and its parameter are the size of that curve.
    fn measured_circle(
        &self,
        frame: &DesignDimensionAnnotationFrame,
    ) -> Option<&'a SketchCurveIdentity> {
        let parameter = self
            .parameters
            .get(&(self.stream, frame.governing_owner_record_index))?;
        let member = exactly_one(
            frame
                .operands()
                .iter()
                .filter_map(|operand| operand.geometry_record_index),
        )?;
        let circle = exactly_one(self.curves.iter().filter(|curve| {
            curve.record_index == member.get() && native_stream(&curve.id) == Some(self.stream)
        }))?;
        (circle.owner_reference == Some(frame.owner_reference)
            && frame_measures_circle(self.stream, frame, parameter, circle, self.readings))
        .then_some(circle)
    }
}
