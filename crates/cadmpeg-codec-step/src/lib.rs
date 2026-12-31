// SPDX-License-Identifier: Apache-2.0
//! Read and write ISO 10303-21 STEP Part 21 exchange files (AP203, AP214,
//! AP242) through [`cadmpeg_ir::CadIr`].
//!
//! <!-- generated: capability step -->
//! Support: L8 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#step-part-21)).
//! <!-- /generated: capability step -->
//!
//! [`StepCodec`] implements both [`cadmpeg_ir::codec::Codec`] and
//! [`cadmpeg_ir::codec::write::Encoder`]. Decode produces millimetre-normalized
//! geometry, connected topology, product structure, AP242 tessellation,
//! presentation, and PMI. Encode emits the schema selected via
//! [`cadmpeg_ir::codec::write::Encoder::plan`] in a millimetre context (supply
//! coordinates in millimetres before export).
//!
//! Review [`cadmpeg_ir::report::export::ExportReport::losses`] before accepting
//! exported files. Opaque records, source attributes, unsupported procedural
//! definitions, and target-schema omissions are recorded as explicit losses.
//! Body and face colors emit per-face `STYLED_ITEM` records; direct geometry
//! and tessellation bindings keep their presentation targets.

mod additive_manufacturing;
mod archive;
mod codec;
mod configuration_control;
mod coverage;
mod design_recipe;
mod dialect;
mod encodings;
mod export;
mod express_population;
mod geometry;
mod harness;
#[cfg(test)]
mod harness_xml;
mod ids;
mod kinematics;
mod laminate;
mod locally_refined;
mod loss;
mod lost;
mod manufacturing;
mod metadata_field;
mod native;
mod options;
mod parse;
mod part26_hdf5;
mod part28_xml;
mod pmi_words;
mod reader;
mod stpx;
mod target;
mod writer;

#[doc(hidden)]
pub mod fuzz;

pub use archive::{ArchiveRootChoice, ArchiveRootKind, ArchiveRootSource, ArchiveRoots};
pub use codec::StepCodec;
pub use dialect::StepSchema;
pub use options::{
    AdditiveManufacturingExportPolicy, Ap242XmlSchemaVersion, ConfigurationControlExportPolicy,
    DesignRecipeExportPolicy, HarnessExportPolicy, KinematicsExportPolicy, LaminateExportPolicy,
    ManufacturingLinksExportPolicy, RegionShells, ShellRoles, StepWriteOptions,
    StepXmlWriteOptions,
};
pub use part26_hdf5::{
    decode_part26_hdf5, write_part26_hdf5, Part26Hdf5Error, Part26Hdf5Limits, Part26Hdf5Profile,
};
pub use part28_xml::{
    decode_part28_xml, write_part28_xml, Part28XmlError, Part28XmlLimits, Part28XmlProfile,
};

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
