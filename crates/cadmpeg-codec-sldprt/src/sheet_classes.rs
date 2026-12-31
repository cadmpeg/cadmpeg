// SPDX-License-Identifier: Apache-2.0
//! The native classes of the sheet-metal objects (`docs/formats/sldprt.md`
//! §2, sheet metal).

pub(crate) const TEMPLATE_CLASS: &str = "moTemplateSheetMetal_c";
pub(crate) const BODY_CLASS: &str = "moSheetMetal_c";
pub(crate) const GAUGE_TABLE_CLASS: &str = "moSMEnvTableFeat_c";
pub(crate) const EDGE_FLANGE_CLASS: &str = "moEdgeFlange_c";
pub(crate) const BEND_CLASS: &str = "moOneBend_c";
/// A hem.
pub(crate) const HEM_CLASS: &str = "moHem_c";
/// An element of the edge chain of a hem.
pub(crate) const HEM_EDGE_CLASS: &str = "moHemEdgeChainElement_c";
/// A corner relief.
pub(crate) const CORNER_RELIEF_CLASS: &str = "moCornerRelief_c";
