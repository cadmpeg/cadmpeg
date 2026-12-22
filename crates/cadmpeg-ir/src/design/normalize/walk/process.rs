// SPDX-License-Identifier: Apache-2.0
//! The walk over the process records (part 7) that hold a selection, a
//! construction, or an expression: their picks name design entities, so
//! the spellings of §5.8 and §5.9 hold for them as for a design record.

use cadmpeg_core::CodecError;

use crate::process::feature::MachiningFeature;
use crate::process::groups::{GroupKind, ProcessDefinition, ProcessGroup, ProcessParameter};
use crate::process::operation::{
    GeometrySource, Operation, ProcessGeometry, ProfileCurve, ToolAxisControl,
};
use crate::process::setup::{Setup, WorkpieceSetup};
use crate::process::stock::{AxisSpec, CylinderOffsets, StockRule, Wcs, WcsOrientation, WcsOrigin};
use crate::process::technology::{TabPlacement, Tabs, Technology};
use crate::process::tool::Preset;
use crate::process::{Choice, ProcessConstruction, WorkpieceSelection};

use super::{Kinded, Visit, Walk};

normalize_fields! {
    struct Choice<T> where T: Walk { value, parameters: _ }
    struct WorkpieceSelection { workpiece: _, selection }
    struct ProcessConstruction<K> where K: Kinded { workpiece: _, construction }
    struct Setup {
        id: _,
        scope: _,
        name: _,
        job: _,
        axes: _,
        steps: _,
        workpieces,
        fixtures,
        stock,
        wcs,
        work_offsets: _,
        machine: _,
        unstated: _,
        native_ref: _,
    }
    struct WorkpieceSetup { workpiece, placement: _ }
}

impl Walk for StockRule {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::RelativeCylinder(offsets) => offsets.walk(into),
            Self::Solid {
                selection,
                placement: _,
            } => selection.walk(into),
            Self::Relative(_) | Self::Fixed { .. } | Self::PreviousSetup(_) | Self::Native(_) => {
                Ok(())
            }
        }
    }
}

normalize_fields! {
    struct CylinderOffsets { axis, radial: _, front: _, back: _ }
    struct Wcs { orientation, origin, placement: _ }
    enum WcsOrientation { Axes { primary, secondary, flips: _ }, Frame(frame), Model, Native(_) }
    struct AxisSpec { axis: _, direction }
    enum WcsOrigin {
        Point(point),
        ModelOrigin,
        FrameOrigin,
        StockPoint(_),
        ModelPoint(_),
        Native(_),
    }
    struct Operation {
        id: _,
        name: _,
        comment: _,
        kind: _,
        native_kind: _,
        tooling: _,
        features: _,
        groups: _,
        geometry,
        heights: _,
        radii: _,
        axial: _,
        technology,
        tool_frame,
        tool_axis,
        leads: _,
        plunge: _,
        linking: _,
        cycle: _,
        suppressed: _,
        configuration_states: _,
        optional: _,
        unstated: _,
        native_ref: _,
    }
    struct ProcessGeometry { role: _, source, slot: _, combine: _ }
}

impl Walk for GeometrySource {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Selection(selections) => selections.walk(into),
            Self::Points(points) => points.walk(into),
            Self::Direction(direction) => direction.walk(into),
            Self::Axis(axis) => axis.walk(into),
            Self::Profile(profile) => {
                profile.plane.walk(into)?;
                profile.curves.walk(into)
            }
        }
    }
}

normalize_fields! {
    struct ProfileCurve { geometry: _, source }
}

impl Walk for ToolAxisControl {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::InPlane { plane } => plane.walk(into),
            Self::ThroughLine { line } => line.walk(into),
            Self::NormalToSurface { surfaces } | Self::AlongRuling { surfaces } => {
                surfaces.walk(into)
            }
            Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Technology {
        feeds: _,
        spindle: _,
        spindle_direction: _,
        coolant: _,
        stepover: _,
        stepdown: _,
        stock_to_leave_radial: _,
        stock_to_leave_axial: _,
        tolerance: _,
        cut_mode: _,
        stepdown_rule: _,
        stepover_rule: _,
        multiple_depths: _,
        finishing_stepdown: _,
        finishing_stepover: _,
        compensation: _,
        repeat_final_pass: _,
        closed_pass_overlap: _,
        corners: _,
        roughing_passes: _,
        finishing_passes: _,
        pass_transition: _,
        reduce_feed: _,
        pass_angle: _,
        roughing_pass_count: _,
        tabs,
        chamfer: _,
        jet_cut: _,
        rest: _,
        helix_rise: _,
        thread_hand: _,
        thread_depth: _,
        thread_infeed_angle: _,
        angular_stepover: _,
        axial_offset: _,
        intermediate_stepdown: _,
        stepdown_count: _,
        bottom_up: _,
        turning_side: _,
    }
    struct Tabs { height: _, width: _, shape: _, placement }
    enum TabPlacement { AtPoints(points), PerContour(_), Spacing(_), Native(_) }
    struct Preset { id: _, tool: _, name: _, nc: _, technology, unstated: _, native_ref: _ }
    struct MachiningFeature { id: _, name: _, class: _, native_kind: _, geometry }
    struct ProcessGroup { id: _, kind, name: _, parent: _ }
    enum GroupKind {
        Geometry { geometry },
        Method,
        Native(_),
    }
    struct ProcessParameter { id: _, owner: _, name: _, kind: _, definition, value: _ }
    enum ProcessDefinition {
        Expression(expression),
        Computed,
    }
}
