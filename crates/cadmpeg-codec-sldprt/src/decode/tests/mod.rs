// SPDX-License-Identifier: Apache-2.0
//! Design-loss and geometry-report tests for SLDPRT decode.

fn empty_report(geometry_transferred: bool) -> cadmpeg_ir::codec::DecodeBody {
    cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        geometry_transferred,
    ))
}

mod admission;
mod body_membership;

mod configuration;
mod configuration_completeness;
mod configuration_sites;
mod curve_orientation;
mod curves_and_loops;
mod design_completeness;
mod face_sense;
mod feature_degradation;
mod geometry_report;
mod lane_indexes;
mod lost_faces;
mod merges;
mod metadata_fallback;
mod nurbs_surfaces;
mod offset_support;
mod partition_merge;
mod pcurves;
mod ring_admission;
mod round_trip;
mod surface_curves;
mod unstated_partitions;
mod vertex_loop;
mod wide_pointers;
mod zero_offset;
