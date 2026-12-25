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
//! [`crate::container::scan_bytes`] before any parse strategy is chosen.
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
    CATIA_NO_GEOMETRY_STORE, CATIA_STANDARD_NESTED, CATIA_UNKNOWN, CATIA_ZERO_ENTITY,
};

/// Key of the `LastSaveVersion` generation number in [`DialectMatch::declared`].
const DECLARED_VERSION: &str = "last_save_version";
/// Key of the `LastSaveVersion` release number in [`DialectMatch::declared`].
const DECLARED_RELEASE: &str = "last_save_release";
/// Key of the `LastSaveVersion` service-pack number in [`DialectMatch::declared`].
const DECLARED_SERVICE_PACK: &str = "last_save_service_pack";
/// Key of the `LastSaveVersion` hot-fix number in [`DialectMatch::declared`].
const DECLARED_HOT_FIX: &str = "last_save_hot_fix";
/// Key of the `LastSaveVersion` build-date string in [`DialectMatch::declared`].
const DECLARED_BUILD_DATE: &str = "last_save_build_date";

impl Variant {
    /// Every dialect identity this enum can name.
    #[cfg(test)]
    const ALL: [Self; 8] = [
        Self::StandardNested,
        Self::FbbOnly,
        Self::ZeroEntity,
        Self::FloatPackedInnerNoFbb,
        Self::E5Stream,
        Self::InnerNoDirectory,
        Self::NoGeometryStore,
        Self::Unknown,
    ];

    /// The registry-generated id for this variant.
    ///
    /// This is the sole serialized spelling of the storage family. Human
    /// descriptions remain prose; source metadata and annotations do not carry
    /// a second bare variant token.
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::StandardNested => CATIA_STANDARD_NESTED,
            Self::FbbOnly => CATIA_FBB_ONLY,
            Self::ZeroEntity => CATIA_ZERO_ENTITY,
            Self::FloatPackedInnerNoFbb => CATIA_FLOAT_PACKED_INNER_NO_FBB,
            Self::E5Stream => CATIA_E5_STREAM,
            Self::InnerNoDirectory => CATIA_INNER_NO_DIRECTORY,
            Self::NoGeometryStore => CATIA_NO_GEOMETRY_STORE,
            Self::Unknown => CATIA_UNKNOWN,
        }
    }
}

/// How this codec admitted a document identified as `variant`.
///
/// The one admission predicate in this crate. Both [`classify`] and
/// [`dialect_loss`] read it, so a report's `admission` and its recorded loss
/// cannot disagree.
///
/// Each of the six decoding families has at least one applicable route in
/// [`crate::families::ROUTES`], and that route is the strategy the registry
/// declares for its row: [`Admission::Admitted`]. Whether the route then yields
/// a transferable model is content-conditioned. A route returning `None` is a
/// loss within an admitted dialect, and the existing geometry and topology
/// losses already say so.
///
/// [`Variant::NoGeometryStore`] is a complete identification: the containers
/// are declared, none of them stores geometry, and the metadata fallback reads
/// all that the layout defines.
///
/// [`Variant::Unknown`] matches no route at all, so no declared strategy was
/// applied to it: [`Admission::Residual`].
fn matched(variant: Variant) -> DialectMatch {
    let id = variant.id();
    match variant {
        Variant::StandardNested
        | Variant::FbbOnly
        | Variant::ZeroEntity
        | Variant::FloatPackedInnerNoFbb
        | Variant::E5Stream
        | Variant::InnerNoDirectory
        | Variant::NoGeometryStore => DialectMatch::admitted(id),
        Variant::Unknown => DialectMatch::residual(id),
    }
}

/// The dialect-unverified loss, recorded exactly on [`Admission::Residual`].
///
/// `None` exactly when the classified match is [`Admission::Admitted`]. The
/// loss reads the admission already built by [`classify`] and does not
/// recompute it from the variant.
///
/// This is a *dialect* loss and is disjoint from
/// [`CatiaLossCode::GeometryBrepNotTransferred`],
/// [`CatiaLossCode::GeometryBrepAbsent`], and
/// [`CatiaLossCode::TopologyGraphNotBuilt`], which state what the file stores
/// and what was not transferred. This one states that the layout was never
/// identified.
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

/// Classifies one scanned container. The single construction path for a
/// [`DialectMatch`] in this codec, so a classification bug and the report can
/// never disagree.
///
/// Identity and admission both come from [`ContainerScan::variant`], the
/// structural family the scan resolved, through [`matched`].
pub(crate) fn classify(scan: &ContainerScan) -> Result<DialectMatch, cadmpeg_core::CodecError> {
    Ok(matched(scan.variant).with_declared(declared(scan)?))
}

#[cfg(test)]
mod tests;
