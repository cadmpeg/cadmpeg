// SPDX-License-Identifier: Apache-2.0
//! CATIA V5 dialect identity: which registry row a `.CATPart` is, and how it
//! was admitted.
//!
//! The `*LossCode` template: the enum is internal to the crate, generated
//! [`DialectId`] constants are the boundary, [`classify`] is the one
//! construction path, and the vocabulary is closed. The enum is [`Variant`]
//! itself, so this module does not add a second enum that could drift from it.
//!
//! # Identity is structural here, and there is no declaration to disagree with
//!
//! CATIA's storage families carry no version number: they are recognized from
//! container shape, a reconstructed B-rep stream, spine markers, table
//! delimiters, and a record-family census — all read by
//! [`crate::families::scan::FamilyScan::read`] before any parse strategy is chosen.
//! So unlike IGES, identity is not a declaration that can be wrong; the file
//! either exhibits a family's invariants or it does not.
//!
//! The one declaration the codec reads, the `LastSaveVersion` release tuple, is
//! provenance: it is not an argument to `identify_variant` and appears in no
//! conditional in the crate. It is recorded in
//! [`DialectMatch::declared`] as evidence and branched on nowhere.
//!
//! [`Variant::Unknown`] uses the metadata-IR fallback. Its
//! [`Admission::Residual`] value names no substituted grammar; no recognized
//! family grammar is applied.

use crate::container::ContainerScan;
use crate::loss::CatiaLossCode;
use crate::resource;
use crate::variant::Variant;
use cadmpeg_core::dialect::{Admission, DialectId, DialectMatch};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    CATIA_E5_STREAM, CATIA_FBB_ONLY, CATIA_FLOAT_PACKED_INNER_NO_FBB, CATIA_INNER_NO_DIRECTORY,
    CATIA_NO_GEOMETRY_STORE, CATIA_OUTER_GEOMETRY, CATIA_STANDARD_NESTED, CATIA_UNKNOWN,
    CATIA_ZERO_ENTITY,
};

const DECLARED_VERSION: &str = "last_save_version";
const DECLARED_RELEASE: &str = "last_save_release";
const DECLARED_SERVICE_PACK: &str = "last_save_service_pack";
const DECLARED_HOT_FIX: &str = "last_save_hot_fix";
const DECLARED_BUILD_DATE: &str = "last_save_build_date";

impl Variant {
    #[cfg(test)]
    const ALL: [Self; 9] = [
        Self::StandardNested,
        Self::FbbOnly,
        Self::ZeroEntity,
        Self::FloatPackedInnerNoFbb,
        Self::E5Stream,
        Self::InnerNoDirectory,
        Self::OuterGeometry,
        Self::NoGeometryStore,
        Self::Unknown,
    ];

    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::StandardNested => CATIA_STANDARD_NESTED,
            Self::FbbOnly => CATIA_FBB_ONLY,
            Self::ZeroEntity => CATIA_ZERO_ENTITY,
            Self::FloatPackedInnerNoFbb => CATIA_FLOAT_PACKED_INNER_NO_FBB,
            Self::E5Stream => CATIA_E5_STREAM,
            Self::InnerNoDirectory => CATIA_INNER_NO_DIRECTORY,
            Self::OuterGeometry => CATIA_OUTER_GEOMETRY,
            Self::NoGeometryStore => CATIA_NO_GEOMETRY_STORE,
            Self::Unknown => CATIA_UNKNOWN,
        }
    }
}

fn matched(variant: Variant) -> DialectMatch {
    let id = variant.id();
    match variant {
        Variant::StandardNested
        | Variant::FbbOnly
        | Variant::ZeroEntity
        | Variant::FloatPackedInnerNoFbb
        | Variant::E5Stream
        | Variant::InnerNoDirectory
        | Variant::OuterGeometry
        | Variant::NoGeometryStore => DialectMatch::admitted(id),
        Variant::Unknown => DialectMatch::residual(id),
    }
}

pub(crate) fn dialect_loss(matched: &DialectMatch) -> Option<LossNote> {
    if !matches!(matched.admission(), Admission::Residual) {
        return None;
    }
    let message = format!(
        "This container matched no CATIA V5 storage family's structural invariants, so it \
     is `{}`. No decode route declares a grammar for that row, and no declared \
     dialect grammar was substituted; the file was admitted under the metadata-IR \
     fallback, which enumerates the container and retains the source bytes without applying \
     any family's record grammar.",
        matched.dialect()
    );
    Some(CatiaLossCode::SourceDialectUnverified.note(message))
}

/// The `LastSaveVersion` tuple the summary-information property set declared.
///
/// Recorded verbatim in the sense the source allows: `<Version>`, `<Release>`,
/// `<ServicePack>`, and optional `<HotFix>` are decimal ASCII that
/// `container::property_sets::parse_save_version` resolves to integers, and
/// `<BuildDate>` is carried through when present. Nothing here branches on the
/// tuple; it is provenance recorded as evidence.
fn declared(
    scan: &ContainerScan,
) -> Result<BTreeMap<cadmpeg_core::text::NonBlankString, String>, cadmpeg_core::CodecError> {
    let mut declared = BTreeMap::new();
    if let Some(crate::container::property_sets::SaveVersion::Tagged {
        version,
        release,
        service_pack,
        hot_fix,
        build_date,
    }) = scan
        .summary
        .as_ref()
        .and_then(|summary| summary.last_save_version.as_ref())
    {
        resource::source_attribute(
            &mut declared,
            format_args!("{DECLARED_VERSION}"),
            format_args!("{version}"),
        )?;
        resource::source_attribute(
            &mut declared,
            format_args!("{DECLARED_RELEASE}"),
            format_args!("{release}"),
        )?;
        resource::source_attribute(
            &mut declared,
            format_args!("{DECLARED_SERVICE_PACK}"),
            format_args!("{service_pack}"),
        )?;
        if let Some(hot_fix) = hot_fix {
            resource::source_attribute(
                &mut declared,
                format_args!("{DECLARED_HOT_FIX}"),
                format_args!("{hot_fix}"),
            )?;
        }
        if !build_date.is_empty() {
            resource::source_attribute(
                &mut declared,
                format_args!("{DECLARED_BUILD_DATE}"),
                format_args!("{build_date}"),
            )?;
        }
    }
    Ok(declared)
}

pub(crate) fn classify(
    scan: &ContainerScan,
    variant: Variant,
) -> Result<DialectMatch, cadmpeg_core::CodecError> {
    Ok(matched(variant).with_declared(declared(scan)?))
}

#[cfg(test)]
mod tests;
