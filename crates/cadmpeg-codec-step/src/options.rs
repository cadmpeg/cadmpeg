// SPDX-License-Identifier: Apache-2.0
//! Writer targets and header metadata.
//!
//! These configure *how* a target is written. Which target is written is the
//! export request's answer, resolved against the source: `StepCodec::plan`
//! takes it from `TargetRequest`.

use cadmpeg_ir::ids::{RegionId, ShellId};

/// Metadata written to the STEP `FILE_NAME` and `FILE_DESCRIPTION` header records.
///
/// Default values produce deterministic output. They identify the file as
/// `cadmpeg_model`, leave the author and organization empty, use `cadmpeg` as
/// the originating system, and substitute `1970-01-01T00:00:00` when the
/// timestamp is absent.
#[derive(Debug, Clone)]
pub struct StepWriteOptions {
    /// The model name: the `FILE_NAME` name field and the root `PRODUCT` name.
    ///
    /// Without product definitions, the single `PRODUCT` id and name use this
    /// value. With product definitions, it names the definition of the sole
    /// root occurrence when that definition has no label, source name, or part
    /// number. It names a part only when that part is the sole root definition.
    pub product_name: String,
    /// The sole entry in the `FILE_NAME` author list.
    pub author: String,
    /// The sole entry in the `FILE_NAME` organization list.
    pub organization: String,
    /// The `FILE_NAME` timestamp.
    ///
    /// Supply an ISO 8601 value. Absence writes `1970-01-01T00:00:00`.
    pub timestamp: Option<String>,
    /// The `FILE_NAME` originating-system field.
    pub originating_system: String,
    /// Entries written to the `FILE_DESCRIPTION` header record.
    ///
    /// When empty, defaults to `["CAD model exported by cadmpeg"]`.
    pub file_description: Vec<String>,
    /// Write source-scoped entity identifiers into `PRODUCT` identifiers when
    /// no part number or source name is stated.
    ///
    /// By default (`false`), the writer emits neutral, stable `PRODUCT`
    /// identifiers (`root` for the root product, and a sanitized product name
    /// or deterministic counter for others). Set `true` to keep source entity
    /// identifiers for provenance.
    pub preserve_source_product_ids: bool,
    /// The roles of the shells of solid regions that hold more than one shell.
    ///
    /// A region without an entry is written as one solid in its stated shell
    /// order: the first shell is the outer shell, and each later one a void.
    pub region_shells: Vec<RegionShells>,
    /// Add a seam edge to full circular cylinders, cones, and non-degenerate
    /// torus bands whose two rims are whole circles and that have no seam yet.
    ///
    /// By default (`false`), faces keep their stated loop topology. When `true`,
    /// the writer emits one exact seam curve (`LINE` for cylinders and cones,
    /// `CIRCLE` for torus bands) joining the two rims into a single loop that
    /// uses the seam once in each direction, splitting any shared rim on both
    /// faces when a rim vertex does not lie at the chosen seam azimuth. Any
    /// additional loops on the face remain inner bounds. Spheres are left as
    /// stated.
    pub add_periodic_seams: bool,
}

/// The roles of the shells of one solid region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionShells {
    /// The region.
    pub region: RegionId,
    /// What its shells bound.
    pub roles: ShellRoles,
}

/// What the shells of a solid region bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellRoles {
    /// The solids of the region. Each lists its outer shell, then its voids.
    /// Together they list every shell of the region once.
    Solids(Vec<Vec<ShellId>>),
    /// The solids of the region, listed as in [`ShellRoles::Solids`], where
    /// more than one of them can hold a void. The writer reports the choice as
    /// `topology.region-void-owner-assumed`.
    AssumedVoids {
        /// The solids.
        solids: Vec<Vec<ShellId>>,
        /// The assumption.
        reason: String,
    },
    /// The roles are not established, for this reason. The region keeps its
    /// stated order, and the writer reports `topology.region-shell-order-assumed`.
    Undecided(String),
}

impl Default for StepWriteOptions {
    fn default() -> Self {
        StepWriteOptions {
            product_name: "cadmpeg_model".to_string(),
            author: String::new(),
            organization: String::new(),
            timestamp: None,
            originating_system: "cadmpeg".to_string(),
            file_description: Vec::new(),
            preserve_source_product_ids: false,
            region_shells: Vec::new(),
            add_periodic_seams: false,
        }
    }
}
