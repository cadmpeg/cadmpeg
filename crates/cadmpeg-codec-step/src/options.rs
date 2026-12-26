// SPDX-License-Identifier: Apache-2.0
//! Writer targets and header metadata.
//!
//! These configure *how* a target is written. Which target is written is the
//! export request's answer, resolved against the source: `StepCodec::plan`
//! takes it from `TargetRequest`.

use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_ir::ids::{RegionId, ShellId};

use crate::dialect::registry_ids::{
    STEP_AP203_E1, STEP_AP203_E2, STEP_AP214, STEP_AP242_E1, STEP_AP242_E2, STEP_AP242_E3,
};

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
        }
    }
}

/// STEP application-protocol targets supported by the Part 21 writer.
///
/// The AP242 edition number and the long-form schema revision are distinct:
/// editions 1, 2, and 3 use long-form revisions 1, 3, and 4 respectively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepSchema {
    /// AP203 edition 1 `CONFIG_CONTROL_DESIGN`.
    Ap203Edition1,
    /// AP203 edition 2 modular long form.
    Ap203Edition2,
    /// AP214 `AUTOMOTIVE_DESIGN`.
    Ap214,
    /// AP242 edition 1 modular long form.
    Ap242Edition1,
    /// AP242 edition 2 modular long form.
    Ap242Edition2,
    /// AP242 edition 3 modular long form.
    Ap242Edition3,
}

macro_rules! writer_vocabulary {
    ($(#[$all_meta:meta])* $count:literal; $($variant:ident),+ $(,)?) => {
        $(#[$all_meta])*
        pub(crate) const ALL: [Self; $count] = [$(Self::$variant),+];
        pub(crate) const TARGETS: &'static [TargetDescriptor] = &[
            $(Self::$variant.descriptor()),+
        ];
        pub(crate) const fn from_target_index(index: usize) -> Option<Self> {
            if index < Self::ALL.len() {
                Some(Self::ALL[index])
            } else {
                None
            }
        }
    };
}

impl StepSchema {
    writer_vocabulary!(
        /// Every schema the Part 21 writer can emit, and so every row of the
        /// synthesis catalog. The same invocation projects the generic encoder
        /// catalog, so adding a typed schema cannot omit its target descriptor.
        /// Every row names the exact `FILE_SCHEMA` declaration this enum writes;
        /// AP214 is the cross-format default.
        6;
        Ap203Edition1,
        Ap203Edition2,
        Ap214,
        Ap242Edition1,
        Ap242Edition2,
        Ap242Edition3,
    );

    pub(crate) const DEFAULT_INDEX: usize = 2;
    pub(crate) const DEFAULT: Self = Self::ALL[Self::DEFAULT_INDEX];

    /// Exact schema identifier written in `FILE_SCHEMA`.
    pub const fn file_schema(self) -> &'static str {
        match self {
            Self::Ap203Edition1 => "CONFIG_CONTROL_DESIGN",
            Self::Ap203Edition2 => "AP203_CONFIGURATION_CONTROLLED_3D_DESIGN_OF_MECHANICAL_PARTS_AND_ASSEMBLIES_MIM_LF { 1 0 10303 403 2 1 2 }",
            Self::Ap214 => "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }",
            Self::Ap242Edition1 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }",
            Self::Ap242Edition2 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }",
            Self::Ap242Edition3 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }",
        }
    }

    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::Ap203Edition1 => STEP_AP203_E1,
            Self::Ap203Edition2 => STEP_AP203_E2,
            Self::Ap214 => STEP_AP214,
            Self::Ap242Edition1 => STEP_AP242_E1,
            Self::Ap242Edition2 => STEP_AP242_E2,
            Self::Ap242Edition3 => STEP_AP242_E3,
        }
    }

    /// The typed write-target catalog row for this schema.
    #[must_use]
    pub const fn descriptor(self) -> TargetDescriptor {
        let aliases = match self {
            Self::Ap203Edition1 => &["ap203e1"].as_slice(),
            Self::Ap203Edition2 => &["ap203e2"].as_slice(),
            Self::Ap214 => &["ap214"].as_slice(),
            Self::Ap242Edition1 => &["ap242e1"].as_slice(),
            Self::Ap242Edition2 => &["ap242e2"].as_slice(),
            Self::Ap242Edition3 => &["ap242e3"].as_slice(),
        };
        TargetDescriptor {
            id: self.id(),
            aliases,
        }
    }

    pub(crate) const fn supports_tessellation(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    pub(crate) const fn supports_semantic_pmi(self) -> bool {
        self.supports_tessellation()
    }

    /// Whether the schema holds `cartesian_transformation_operator_3d`.
    pub(crate) const fn supports_operator_3d(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    pub(crate) const fn supports_visibility(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    /// Whether the schema holds `document_file` and the assignments that link
    /// an external file to product data.
    pub(crate) const fn supports_external_files(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    pub(crate) const fn application_protocol(self) -> (&'static str, &'static str, i32) {
        match self {
            Self::Ap203Edition1 => (
                "configuration controlled 3d designs of mechanical parts and assemblies",
                "config_control_design",
                1994,
            ),
            Self::Ap203Edition2 => (
                "configuration controlled 3d designs of mechanical parts and assemblies",
                "ap203_configuration_controlled_3d_design_of_mechanical_parts_and_assemblies",
                2011,
            ),
            Self::Ap214 => ("automotive design", "automotive_design", 2000),
            Self::Ap242Edition1 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2014,
            ),
            Self::Ap242Edition2 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2020,
            ),
            Self::Ap242Edition3 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2022,
            ),
        }
    }
}
