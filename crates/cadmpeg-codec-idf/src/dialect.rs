// SPDX-License-Identifier: Apache-2.0
//! IDF file kind, version classification, units, and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch, Grammar};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};

pub(crate) mod registry_ids;

use self::registry_ids::{
    IDF_BOARD_2_0, IDF_BOARD_3_0, IDF_BOARD_4_0, IDF_LIBRARY_2_0, IDF_LIBRARY_3_0, IDF_LIBRARY_4_0,
    IDF_PANEL_3_0, IDF_UNKNOWN,
};

/// Top-level IDF document type declared in `.HEADER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdfFileKind {
    /// Board file (`.emn`, `BOARD_FILE`).
    Board,
    /// Panel file (`.emn`, `PANEL_FILE`).
    Panel,
    /// Library file (`.emp`, `LIBRARY_FILE`).
    Library,
}

impl IdfFileKind {
    pub(crate) fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("BOARD_FILE") {
            Some(Self::Board)
        } else if token.eq_ignore_ascii_case("PANEL_FILE") {
            Some(Self::Panel)
        } else if token.eq_ignore_ascii_case("LIBRARY_FILE") {
            Some(Self::Library)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Board => "BOARD_FILE",
            Self::Panel => "PANEL_FILE",
            Self::Library => "LIBRARY_FILE",
        }
    }
}

/// Recognized IDF specification version declared in `.HEADER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdfVersion {
    V2_0,
    V3_0,
    V4_0,
    /// Valid `.HEADER` with an unrecognized version token.
    Unknown,
}

impl IdfVersion {
    pub(crate) fn from_token(token: &str) -> Self {
        match token.trim() {
            "2.0" => Self::V2_0,
            "3.0" => Self::V3_0,
            "4.0" => Self::V4_0,
            _ => Self::Unknown,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::V2_0 => "2.0",
            Self::V3_0 => "3.0",
            Self::V4_0 => "4.0",
            Self::Unknown => "unknown",
        }
    }
}

/// Linear length units declared in `.HEADER` or `.ELECTRICAL`/`.MECHANICAL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdfUnits {
    /// Millimeters (`1.0 mm`).
    Mm,
    /// Thousandths of an inch / mils (`0.0254 mm`).
    Thou,
    /// Tens of nanometers (`1.0e-5 mm`).
    Tnm,
}

impl IdfUnits {
    pub(crate) fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("MM") {
            Some(Self::Mm)
        } else if token.eq_ignore_ascii_case("THOU") {
            Some(Self::Thou)
        } else if token.eq_ignore_ascii_case("TNM") {
            Some(Self::Tnm)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Mm => "MM",
            Self::Thou => "THOU",
            Self::Tnm => "TNM",
        }
    }

    /// Multiplier converting a length in these units to canonical millimeters.
    pub(crate) const fn to_mm(self) -> f64 {
        match self {
            Self::Mm => 1.0,
            Self::Thou => 0.0254,
            Self::Tnm => 0.000_01,
        }
    }

    /// Authoring CADIR `UnitSystem` when the IDF length unit has an exact
    /// CADIR `UnitSymbol`. `THOU` (mils) and `TNM` (10 nm) have no direct
    /// `UnitSymbol` and are scaled to canonical millimeters while recording
    /// the source unit in metadata.
    pub(crate) fn cadir_unit_system(self) -> Option<UnitSystem> {
        match self {
            Self::Mm => Some(UnitSystem {
                angle: Some(UnitSymbol::Deg),
                ..UnitSystem::new(UnitSymbol::Mm)
            }),
            Self::Thou | Self::Tnm => None,
        }
    }
}

/// Maps `(file_kind, version)` to its registry-owned [`DialectId`].
pub(crate) const fn dialect_id(kind: IdfFileKind, version: IdfVersion) -> DialectId {
    match (kind, version) {
        (IdfFileKind::Board, IdfVersion::V2_0) => IDF_BOARD_2_0,
        (IdfFileKind::Board, IdfVersion::V3_0) => IDF_BOARD_3_0,
        (IdfFileKind::Board, IdfVersion::V4_0) => IDF_BOARD_4_0,
        (IdfFileKind::Panel, IdfVersion::V3_0) => IDF_PANEL_3_0,
        (IdfFileKind::Library, IdfVersion::V2_0) => IDF_LIBRARY_2_0,
        (IdfFileKind::Library, IdfVersion::V3_0) => IDF_LIBRARY_3_0,
        (IdfFileKind::Library, IdfVersion::V4_0) => IDF_LIBRARY_4_0,
        (IdfFileKind::Panel, IdfVersion::V2_0 | IdfVersion::V4_0) | (_, IdfVersion::Unknown) => {
            IDF_UNKNOWN
        }
    }
}

pub(crate) fn layers(
    kind: IdfFileKind,
    version: IdfVersion,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let id = dialect_id(kind, version);
    let mut matched = if id == IDF_UNKNOWN {
        let fallback = match kind {
            IdfFileKind::Library => &IDF_LIBRARY_3_0,
            IdfFileKind::Board | IdfFileKind::Panel => &IDF_BOARD_3_0,
        };
        DialectMatch::unverified(id, Grammar::of(fallback))
    } else {
        DialectMatch::admitted(id)
    };
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
