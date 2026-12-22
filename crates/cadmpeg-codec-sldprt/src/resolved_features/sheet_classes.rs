// SPDX-License-Identifier: Apache-2.0
//! The native classes of the sheet-metal objects (`docs/formats/sldprt.md`
//! §2, sheet metal).

/// A sheet-metal template, which holds the part's sheet-metal defaults.
pub(crate) const TEMPLATE_CLASS: &str = "moTemplateSheetMetal_c";
/// The sheet-metal feature of a body, or the defaults of a part with no
/// template.
pub(crate) const BODY_CLASS: &str = "moSheetMetal_c";
/// A sheet-metal gauge table.
pub(crate) const GAUGE_TABLE_CLASS: &str = "moSMEnvTableFeat_c";
/// An edge flange.
pub(crate) const EDGE_FLANGE_CLASS: &str = "moEdgeFlange_c";
/// A bend: the child of an edge flange or a hem, or a bend of a conversion.
pub(crate) const BEND_CLASS: &str = "moOneBend_c";
/// A hem.
pub(crate) const HEM_CLASS: &str = "moHem_c";
/// A corner relief.
pub(crate) const CORNER_RELIEF_CLASS: &str = "moCornerRelief_c";
