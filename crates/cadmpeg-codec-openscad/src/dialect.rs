// SPDX-License-Identifier: Apache-2.0
//! `OpenSCAD` `.csg` and `.scad` dialect classification and registry identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{OPENSCAD_CSG, OPENSCAD_SCAD};

/// Recognized `OpenSCAD` source forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenScadKind {
    /// Evaluated CSG tree (`.csg`): built-in CSG/primitive/matrix calls without
    /// script declarations, assignments, or procedural control flow.
    Csg,
    /// Parametric `OpenSCAD` script (`.scad`): contains assignments,
    /// `module`/`function` declarations, `include`/`use` directives, control
    /// flow, parametric transform calls, or user-defined module invocations.
    Scad,
}

impl OpenScadKind {
    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::Csg => "csg",
            Self::Scad => "scad",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Csg => "OpenSCAD CSG tree",
            Self::Scad => "OpenSCAD script",
        }
    }
}

pub(crate) fn layers(
    kind: OpenScadKind,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let id = match kind {
        OpenScadKind::Csg => OPENSCAD_CSG,
        OpenScadKind::Scad => OPENSCAD_SCAD,
    };
    let mut matched = DialectMatch::admitted(id);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
