// SPDX-License-Identifier: Apache-2.0
//! F3D dialect identity: which registry row a Fusion archive is, and how it was
//! admitted.
//!
//! The `*LossCode` template: the enum is internal, registry-generated
//! [`DialectId`] constants are the boundary, `F3dDialect::matched` is the one
//! construction path, and the vocabulary is closed.
//!
//! # Two grammars, one enum, and one recovery row
//!
//! A Fusion ZIP takes one of two document-wide parse strategies, chosen before
//! anything semantic is read (`crate::container::scan`):
//!
//! - A root `Manifest.dat` selects the binary top-level manifest grammar. The
//!   version field selects nothing: every readable version is parsed with the
//!   `3-2-0-0` layout, whose anchors (`FusionDocType`, `.f3d`, and two
//!   hyphenated GUIDs) decide whether that layout fits. A document that
//!   declares `3-2-0-0` and parses is `f3d:manifest-3-2-0-0`. A document that
//!   declares another version and still parses is `f3d:unknown`, read with a
//!   strategy its own declaration does not name.
//! - No root `Manifest.dat`, but `Manifest.json`, `DesignDescription.json`, and
//!   a root-level `*.f3d` member, selects the F3Z multi-document grammar. That
//!   branch reads no version field at all, so `f3d:f3z-multi-document` is an
//!   identity row with an unbounded interior.
//!
//! The two identity rows are [`Admission::Admitted`]: each is parsed with the
//! strategy its own row declares. [`F3dDialect::Unknown`] is the mandatory
//! totality row and it is
//! [`Admission::Unverified`], using `f3d:manifest-3-2-0-0` as the
//! strategy applied to it, with [`dialect_loss`] charging
//! `source.dialect-unverified` on exactly that admission. Refusal stays
//! structural: a manifest whose bytes do not fit the anchors is refused by
//! `crate::manifest::parse_top_level`, and no version is on an allowlist.
//!
use cadmpeg_core::dialect::{Admission, DialectId, DialectLayers, DialectMatch, Grammar};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;
use std::fmt;

use crate::loss::F3dLossCode;
use crate::manifest::TOP_LEVEL_MANIFEST_VERSION;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{F3D_F3Z_MULTI_DOCUMENT, F3D_MANIFEST_3_2_0_0, F3D_UNKNOWN, FORMAT};

pub(crate) const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: F3dDialect::Manifest3200.id(),
    aliases: &["3-2-0-0"],
}];

pub(crate) const REPLAY_ROWS: &[DialectId] = &[F3D_F3Z_MULTI_DOCUMENT];

const DECLARED_TOP_LEVEL_MANIFEST_VERSION: &str = "top_level_manifest_version";

const DECLARED_ROOT_DOCUMENT_MEMBERS: &str = "root_document_members";

pub(crate) const DECLARED_ARCHIVE_MEMBER: &str = "archive_member";

const MEMBER_SEPARATOR: &str = ",";

/// One row of `crates/cadmpeg-registry/docs/dialects.toml` under the `f3d` namespace.
///
/// Three variants is still an enum: the drift test against the registry is what
/// the type is for, and it holds at three rows exactly as it holds at
/// twenty-two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum F3dDialect {
    /// Root `Manifest.dat` whose version, kind, and extension fields equal
    /// `3-2-0-0`, `FusionDocType`, and `.f3d`.
    Manifest3200,
    /// No root `Manifest.dat`; the F3Z manifest set plus a root-level `*.f3d`.
    F3zMultiDocument,
    /// Mandatory totality row: a top-level manifest that declares a version
    /// this codec does not know, and that the `3-2-0-0` layout parsed anyway.
    ///
    /// The document is read, so the row carries a match. The strategy applied
    /// to it is the one [`Self::Manifest3200`] declares, which the document's
    /// own declaration does not name, so the admission is
    /// [`Admission::Unverified`] and [`dialect_loss`] charges the
    /// recovery.
    Unknown,
}

impl F3dDialect {
    #[cfg(test)]
    const ALL: [Self; 3] = [Self::Manifest3200, Self::F3zMultiDocument, Self::Unknown];

    const fn id(self) -> DialectId {
        match self {
            Self::Manifest3200 => F3D_MANIFEST_3_2_0_0,
            Self::F3zMultiDocument => F3D_F3Z_MULTI_DOCUMENT,
            Self::Unknown => F3D_UNKNOWN,
        }
    }

    pub(crate) fn classify_document(version: Option<&str>) -> DialectMatch {
        let mut declared = BTreeMap::new();
        let key = cadmpeg_core::nonblank_const!(DECLARED_TOP_LEVEL_MANIFEST_VERSION);
        if let Some(version) = version {
            declared.insert(key, version.to_owned());
        }
        let dialect = if version == Some(TOP_LEVEL_MANIFEST_VERSION) {
            Self::Manifest3200
        } else {
            Self::Unknown
        };
        dialect.matched(declared)
    }

    pub(crate) fn classify_f3z(root_document_members: &[&str]) -> DialectMatch {
        let mut declared = BTreeMap::new();
        let key = cadmpeg_core::nonblank_const!(DECLARED_ROOT_DOCUMENT_MEMBERS);
        declared.insert(key, root_document_members.join(MEMBER_SEPARATOR));
        Self::F3zMultiDocument.matched(declared)
    }

    fn matched(
        self,
        declared: BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    ) -> DialectMatch {
        match self {
            Self::Manifest3200 | Self::F3zMultiDocument => DialectMatch::admitted(self.id()),
            Self::Unknown => {
                DialectMatch::unverified(self.id(), Grammar::of(&Self::Manifest3200.id()))
            }
        }
        .with_declared(declared)
    }
}

pub(crate) fn dialect_losses(layers: &DialectLayers) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for matched in layers.iter().filter(|matched| matched.format() == FORMAT) {
        if let Some(loss) = dialect_loss(matched) {
            losses.push(loss);
        }
    }
    for matched in layers
        .iter()
        .filter(|matched| matched.format() == cadmpeg_asm::dialect::registry_ids::FORMAT)
    {
        if let Some(loss) = kernel_dialect_loss(matched) {
            losses.push(loss);
        }
    }
    losses
}

fn archive_loss_text(matched: &DialectMatch, body: impl fmt::Display) -> String {
    match matched.declared().get(DECLARED_ARCHIVE_MEMBER) {
        Some(member) => format!("archive member {member}: {body}"),
        None => format!("{body}"),
    }
}

struct ManifestRecovery<'a>(&'a DialectMatch);

impl fmt::Display for ManifestRecovery<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let matched = self.0;
        let version = matched
            .declared()
            .get(DECLARED_TOP_LEVEL_MANIFEST_VERSION)
            .map_or("(none)", String::as_str);
        write!(
            formatter,
            "the top-level manifest declares version {version:?}, which no dialect row of \
             this codec names, so no declared identity was verified. The document is read on "
        )?;
        match matched.admission() {
            Admission::Unverified { using } => {
                write!(formatter, "{}:{}", matched.format(), using.as_str())?;
            }
            Admission::Residual => {
                formatter.write_str("the residual parser path, which names no declared grammar")?;
            }
            Admission::Admitted | Admission::Refused => return Err(fmt::Error),
        }
        formatter.write_str(
            ": every field after the version was parsed with that layout. The layout \
             fitting is consistency, not a declaration.",
        )
    }
}

fn dialect_loss(matched: &DialectMatch) -> Option<LossNote> {
    if matches!(
        matched.admission(),
        Admission::Admitted | Admission::Refused
    ) {
        return None;
    }
    let message = archive_loss_text(matched, ManifestRecovery(matched));
    Some(F3dLossCode::SourceDialectUnverified.note(message))
}

fn kernel_dialect_loss(matched: &DialectMatch) -> Option<LossNote> {
    let carrier = matched
        .declared()
        .get(cadmpeg_asm::dialect::DECLARED_CARRIER)
        .map_or("an unnamed carrier", String::as_str);
    if matches!(matched.admission(), Admission::Refused) {
        let message = archive_loss_text(
            matched,
            format_args!(
                "kernel carrier {carrier} could not be framed for dialect inspection; its retained \
                 source bytes remain available"
            ),
        );
        return Some(F3dLossCode::KernelCarrierUnparseable.note(message));
    }
    let message = cadmpeg_asm::dialect::unverified_message(
        &format!("the kernel carrier {carrier}"),
        matched,
    )?;
    Some(F3dLossCode::KernelDialectUnverified.note(archive_loss_text(matched, message)))
}

#[cfg(test)]
mod tests;
