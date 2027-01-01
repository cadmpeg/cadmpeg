// SPDX-License-Identifier: Apache-2.0
//! Format catalog, content-based detection, container inspection, encoder
//! construction, compiled dialect registries, and composed document validation.
//!
//! Use [`InputCatalog`] and [`resolve_and_inspect_with`] to identify and
//! inspect CAD files, [`build_encoder`] to construct enabled writers,
//! [`headline_level`] and [`dialect_table`] to query compiled support metadata,
//! [`check_with_context`] for composed validation, and [`repro`] for
//! reproduction bundles.

mod catalog;
mod descriptors;
mod disposition;
mod encoders;
mod facets;
mod format;
mod identify;
mod registry;
mod scan;
#[cfg(feature = "step")]
mod step_shells;
#[doc(hidden)]
pub use scan::{scan_design, scan_design_as};
mod views;

#[cfg(test)]
mod integration_tests;

pub use cadmpeg_mesh::Faceted;
pub use catalog::{
    AmbiguousDetection, DetectionOutcome, InputCatalog, InputDescriptor, ResolveSourceError,
    ResolvedSource, Selection,
};
pub use descriptors::{forced_input, input_names, ForcedInput, NativeDescriptor};
pub use disposition::{
    Disposition, LadderLevel, ReadDisposition, UnknownDisposition, WriteDisposition,
};
pub use encoders::build_encoder;
pub use facets::faceted_for;
pub use format::Format;
pub use identify::{
    read_and_resolve_seekable_source, resolve_and_inspect_with, InspectError, Inspected,
    DETECTION_PREFIX_LEN,
};
pub use registry::{headline_level, support, DialectEntry, RegistryLoadError};
pub use views::{
    dialect_provenance, dialect_table, format_rows, DialectProvenance, DialectTableError,
    FormatDialects, FormatRow, UnknownFormat,
};

/// Library entry points for reproducible fragments.
pub mod repro;
mod validation;
pub use validation::{check_with_context, validate_native, Checked, GeometryFindings};
