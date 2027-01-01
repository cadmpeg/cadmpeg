// SPDX-License-Identifier: Apache-2.0
#![cfg(test)]

//! Integration tests for the cadmpeg CLI.

mod binary_support;
mod codec_conformance;
#[cfg(all(feature = "sldprt", feature = "step"))]
mod component_files;
mod convert;
mod corpus_manifest;
mod diff;
mod discovery;
mod dry_run;
mod edit;
#[cfg(all(feature = "fcstd", any(feature = "f3d", feature = "solidcraft")))]
mod f3d_freecad;
#[cfg(all(feature = "f3d", feature = "solidcraft"))]
mod f3d_solidcraft;
mod inspect;
mod inspect_bytes;
mod inspect_features;
mod low_confidence_inspect;
mod measure;
#[cfg(all(feature = "fcstd", feature = "solidcraft"))]
mod portable_pad;
mod query;
mod query_arena;
mod query_fidelity;
mod query_graph;
mod query_group;
mod query_join;
mod query_lowering;
mod query_native;
mod query_schema_relations;
mod query_semantic;
#[cfg(all(
    feature = "f3d",
    feature = "fcstd",
    feature = "alibre",
    feature = "sldprt"
))]
mod query_semantic_corpus;
mod query_support;
mod refusals;
#[cfg(feature = "rhino")]
mod registry;
#[cfg(feature = "fcstd")]
mod released_wire;
mod reports;
mod repro;
mod resource_refusals;
#[cfg(all(feature = "f3d", feature = "usd"))]
mod simulation;
#[cfg(all(feature = "f3d", feature = "sldprt"))]
mod sldprt_design_synthesis;
#[cfg(feature = "solidcraft")]
mod split_face_pattern;
#[cfg(all(feature = "f3d", feature = "sldprt", feature = "step"))]
mod step_product_ids;
mod streams;
mod support;
