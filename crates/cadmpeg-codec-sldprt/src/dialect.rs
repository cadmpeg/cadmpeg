// SPDX-License-Identifier: Apache-2.0
//! SLDPRT dialect identity: which registry row a document is, and how it was
//! admitted.
//!
//! The `*LossCode` template: the enum is internal, registry-generated
//! [`DialectId`] constants are the boundary, [`classify_layers`] is the
//! one construction path, and the vocabulary is closed.
//!
//! # The axis is `swVersion`, and it is the only one that selects a layout
//!
//! `[format.sldprt]` declares `complete = false`: the vendor's release space
//! is not enumerable from any published document, so the rows are grammar
//! classes plus the mandatory `unknown` row.
//!
//! Two document-wide discriminants exist and only one is a grammar boundary.
//! The container branch — compound file versus native block envelope
//! ([`crate::container::looks_like_sldprt`]) — is the pre-parse dispatch, but
//! the outer version word it yields selects no grammar: `scan` reads a
//! big-endian `u32` at offset 4 on the native branch and records none on the
//! compound-file branch. The word reaches the `outer_version` attribute, and a
//! word other than the observed value charges `source.dialect-unverified`
//! because the native block grammar is then an assumption. It is not a
//! declared key here.
//!
//! `swVersion` is the axis. It is not in the container header: it is an
//! attribute of a `swSolidWorks` XML payload extracted after the scan. A
//! document's `_MO_VERSION_<n>` section names also supply version tokens. The
//! envelope takes precedence. Without an envelope, tokens that select one
//! usable row supply that row. Disagreements are reported with their sources.
//! The selected row's
//! [`SldprtDialect::form_code_padding`] method owns the byte width of
//! the feature-operation form-code padding — four bytes below 12000, eight at
//! 12000 and above. That padding shifts every feature-operation read, so the
//! boundary is B1.
//!
//! # The declaration is evidence; the id is identity
//!
//! [`DialectMatch::declared`] records the `swVersion` attribute verbatim, as
//! the source wrote it. [`DialectMatch::dialect`] records which registry row
//! the document satisfies. They are different statements and a consumer must
//! not join them: `swVersion="SW2019"` is recorded verbatim and classifies as
//! `sldprt:unknown`, because the row's discriminant is a usable numeric
//! declaration and that string is not one. Parse a version out of an id and
//! the answer is wrong for exactly the files whose declarations are wrong.
//!
//! # The residual row is never `Admitted`
//!
//! Admission verifies a *declared* identity, and `sldprt:unknown` is the
//! absence of one. So the two versioned rows are [`Admission::Admitted`] and
//! `sldprt:unknown` is [`Admission::Residual`]: read with no declared grammar.
//! Its residual fallback does not claim another row's strategy.
//!
//! That fallback is well-defined — the padding filter is not applied and the
//! ambiguity resolver requires the two candidate offsets to agree before it
//! binds an operation code — and it is tempting to call the result verified on
//! that basis. It is not: agreement between candidates is *consistency*, not a
//! declaration. Nothing in the file said which padding it was written with, so
//! nothing was verified against a declaration, and a part that declares
//! nothing must stay distinguishable in the ladder from a part whose
//! declaration was checked. Every golden fixture in this crate is synthetic
//! and version-less, so every one of them sits on this row; making that
//! visible is exactly what the totality row is for.
//!
//! [`Admission::Refused`] is unreachable: this codec refuses only on container
//! framing, I/O, and entity-budget grounds, all of which return
//! [`cadmpeg_core::CodecError`] before any report exists, and none of which is
//! a dialect judgement.
//!
//! Where the padding filter is absent and the candidates disagree, the
//! resolver binds nothing. That is a loss inside a dialect, expressed through
//! the ordinary loss vocabulary, not an admission state.

use crate::container::{ContainerScan, Section};
use crate::loss::SldprtLossCode;
use cadmpeg_core::dialect::{Admission, DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    FORMAT, SLDPRT_SW_VERSION_12000_PLUS, SLDPRT_SW_VERSION_PRE_12000, SLDPRT_UNKNOWN,
};

#[cfg(test)]
const PARASOLID_FORMAT: &str = "parasolid";

/// The one dialect this writer synthesizes.
///
/// `writer::generated_solidworks_xml` emits a `swSolidWorks` block with no
/// `swVersion` attribute, so a synthesized part carries no version declaration
/// and classifies into the registry's totality row. Every versioned row is
/// reachable only by preserving a retained part.
pub(crate) const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: SldprtDialect::Unknown.id(),
    aliases: &[],
}];

/// Key of the `swSolidWorks` `swVersion` attribute in
/// [`DialectMatch::declared`].
///
/// Absent when the document declares no `swVersion`, which is every document
/// carrying no `swSolidWorks` XML payload at all. The value is the attribute
/// text exactly as written, including declarations that do not read as a
/// number.
const DECLARED_SW_VERSION: &str = "sw_version";

/// Key of the version number the `_MO_VERSION_<n>` section names state, in
/// [`DialectMatch::declared`].
///
/// Present when the storage tokens select one usable row. The envelope takes
/// precedence over this value.
const DECLARED_STORAGE_VERSION: &str = "storage_version";

/// One row of `crates/cadmpeg-registry/docs/dialects.toml` under the `sldprt` namespace.
///
/// Three rows, and the classification is total over them: the two grammar
/// classes selected by the padding boundary, plus the mandatory `unknown` row that
/// absorbs every declaration it cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SldprtDialect {
    SwVersionPre12000,
    SwVersion12000Plus,
    Unknown,
}

/// Dialect layers admitted from one container and classification damage that
/// could not be represented in the unique layer identity set.
pub(crate) struct LayerClassification {
    host: SldprtDialect,
    layers: DialectLayers,
    losses: Vec<LossNote>,
    /// The given-up sections that can hold the `swSolidWorks` envelope.
    unread_envelopes: Vec<String>,
}

impl LayerClassification {
    pub(crate) fn host(&self) -> SldprtDialect {
        self.host
    }

    pub(crate) fn layers(&self) -> &DialectLayers {
        &self.layers
    }

    pub(crate) fn append_losses(&self, losses: &mut Vec<LossNote>) {
        losses.extend(
            self.layers
                .iter()
                .filter_map(|matched| dialect_loss(matched, &self.unread_envelopes)),
        );
        for loss in &self.losses {
            losses.push(loss.clone());
        }
    }
}

impl crate::SldprtCodec {
    /// Parasolid dialect grammars this host verifies under their own identities.
    pub const VERIFIED_PARASOLID_GRAMMARS: &'static [DialectId] = &[
        cadmpeg_core::dialect_id!("parasolid:sch-sw-33103"),
        cadmpeg_core::dialect_id!("parasolid:sch-sw-32001"),
        cadmpeg_core::dialect_id!("parasolid:format-13006"),
    ];
}

/// Classify the host document and every framed Parasolid stream it carries.
pub(crate) fn classify_layers(scan: &ContainerScan<'_>) -> Result<LayerClassification, CodecError> {
    let mut kernels = Vec::new();
    for section in scan.sections() {
        let (site_prefix, site_ordinal) = match section {
            Section::Block(block) => ("block", cadmpeg_core::decode::u64_from_index(block.offset)),
            Section::Compound(stream) => ("compound", u64::from(stream.directory_id)),
        };
        for stream in section.ps_streams() {
            // A nameless section states its absence by omission: the site
            // key and the stream offset already separate two of them.
            let carrier = match section.name() {
                Some(name) => format!("{site_prefix}@{site_ordinal}:{name}+{}", stream.offset),
                None => format!("{site_prefix}@{site_ordinal}+{}", stream.offset),
            };
            let schema = cadmpeg_parasolid::OwnedSchemaToken::try_from(
                stream.header.schema.value().to_owned(),
            )
            .map_err(|_| CodecError::Malformed("invalid admitted Parasolid schema".into()))?;
            kernels.push((schema, cadmpeg_parasolid::Carrier::new(carrier)));
        }
    }
    let declaration = crate::container::declared_sw_version(scan);
    let storage = crate::container::storage_sw_version(scan);
    let host = SldprtDialect::from_declaration(declaration.or_else(|| {
        crate::container::solidworks_envelope(scan)
            .is_none()
            .then_some(storage)
            .flatten()
    }));
    let mut layers = DialectLayers::of(host.matched(declaration, storage));
    let report = cadmpeg_parasolid::add_layers(
        &mut layers,
        kernels,
        crate::SldprtCodec::VERIFIED_PARASOLID_GRAMMARS,
    );
    let mut losses = storage_disagreements(scan);
    losses.extend(outer_version_loss(scan));
    for message in report.collisions {
        losses.push(SldprtLossCode::DialectLayerCollision.note(message));
    }
    Ok(LayerClassification {
        host,
        layers,
        losses,
        unread_envelopes: unread_envelopes(scan),
    })
}

impl SldprtDialect {
    /// The registry-generated id for this variant.
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::SwVersionPre12000 => SLDPRT_SW_VERSION_PRE_12000,
            Self::SwVersion12000Plus => SLDPRT_SW_VERSION_12000_PLUS,
            Self::Unknown => SLDPRT_UNKNOWN,
        }
    }

    /// The row a `swVersion` declaration selects.
    ///
    /// The padding this row owns is the discriminant, so a classification bug
    /// and a decode bug cannot be different bugs. The
    /// boundary value 12000 belongs to the `Eight` arm, and every declaration
    /// the padding rule cannot use — absent, non-numeric, negative,
    /// wider than `u32`, or zero — lands on [`Self::Unknown`].
    pub(crate) fn from_declaration(sw_version: Option<&str>) -> Self {
        match sw_version.and_then(|value| value.parse::<u32>().ok()) {
            Some(1..12_000) => Self::SwVersionPre12000,
            Some(12_000..) => Self::SwVersion12000Plus,
            _ => Self::Unknown,
        }
    }

    /// Feature-operation form-code padding width selected by this row.
    pub(crate) const fn form_code_padding(self) -> Option<usize> {
        match self {
            Self::SwVersionPre12000 => Some(4),
            Self::SwVersion12000Plus => Some(8),
            Self::Unknown => None,
        }
    }

    /// Classifies one document from its `swVersion` declaration. The single
    /// construction path for a [`DialectMatch`] in this codec, so a
    /// classification bug and the report can never disagree.
    #[cfg(test)]
    pub(crate) fn classify(sw_version: Option<&str>) -> DialectMatch {
        Self::from_declaration(sw_version).matched(sw_version, None)
    }

    /// Build the wire identity for this typed row, the `swVersion` declaration
    /// and the version number the `_MO_VERSION_<n>` section names state.
    fn matched(self, sw_version: Option<&str>, storage_version: Option<&str>) -> DialectMatch {
        let mut declared = BTreeMap::new();
        if let Some(value) = sw_version {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_SW_VERSION),
                value.to_owned(),
            );
        }
        if let Some(value) = storage_version {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_STORAGE_VERSION),
                value.to_owned(),
            );
        }
        match self {
            Self::SwVersionPre12000 | Self::SwVersion12000Plus => DialectMatch::admitted(self.id()),
            Self::Unknown => DialectMatch::residual(self.id()),
        }
        .with_declared(declared)
    }

    /// Classifies one scanned document, reading the declaration from the scan.
    ///
    /// The read is [`crate::container::declared_sw_version`], so the retained
    /// declaration has one extraction and one report location.
    #[cfg(test)]
    fn classify_scan(scan: &ContainerScan<'_>) -> DialectMatch {
        let declaration = crate::container::declared_sw_version(scan);
        let storage = crate::container::storage_sw_version(scan);
        Self::from_declaration(declaration.or_else(|| {
            crate::container::solidworks_envelope(scan)
                .is_none()
                .then_some(storage)
                .flatten()
        }))
        .matched(declaration, storage)
    }
}

fn storage_disagreements(scan: &ContainerScan<'_>) -> Vec<LossNote> {
    let versions = crate::container::storage_sw_versions(scan);
    let mut losses = Vec::new();
    for (index, (name, version)) in versions.iter().enumerate() {
        for (other_name, other_version) in &versions[..index] {
            if version != other_version {
                losses.push(SldprtLossCode::SourceDialectUnverified.note(format!(
                    "storage name {name:?} declares {version}, which disagrees with {other_name:?} declaring {other_version}")));
            }
        }
        if let Some(declaration) = crate::container::declared_sw_version(scan) {
            if *version != declaration {
                losses.push(SldprtLossCode::SourceDialectUnverified.note(format!(
                    "storage name {name:?} declares {version}, which disagrees with swSolidWorks swVersion {declaration:?}; swVersion takes precedence")));
            }
        }
    }
    losses
}

/// The outer version word of every observed native envelope (`sldprt.md` §1.1).
const OBSERVED_OUTER_VERSION: u32 = 4;

/// Report a native envelope whose outer version word is not the observed
/// value: the block grammar is applied to it as an assumption.
fn outer_version_loss(scan: &ContainerScan<'_>) -> Option<LossNote> {
    let version = scan
        .version
        .filter(|word| *word != OBSERVED_OUTER_VERSION)?;
    Some(SldprtLossCode::SourceDialectUnverified.note(format!(
        "the outer version word is 0x{version:08x}, not the observed 0x{OBSERVED_OUTER_VERSION:08x}; the native block envelope grammar is applied as an assumption"
    )))
}

/// The given-up sections that can hold the `swSolidWorks` envelope: every
/// given-up stream or block, by its stored name where one was read.
fn unread_envelopes(scan: &ContainerScan<'_>) -> Vec<String> {
    let mut unnamed = 0_usize;
    let mut sections = Vec::new();
    for part in scan.given_up.iter().filter(|part| {
        matches!(
            part.kind(),
            crate::container::COMPOUND_STREAM_PART | crate::container::NATIVE_BLOCK_PART
        )
    }) {
        match part.name() {
            Some(name) => sections.push(name.to_owned()),
            None => unnamed += 1,
        }
    }
    if unnamed > 0 {
        sections.push(format!("{unnamed} whose name is not read"));
    }
    sections
}

/// Report an unchecked identity or a storage-based layout assumption.
fn dialect_loss(matched: &DialectMatch, unread_envelopes: &[String]) -> Option<LossNote> {
    if matched.format() == FORMAT && !unread_envelopes.is_empty() {
        if let Some(version) = matched
            .declared()
            .get(DECLARED_STORAGE_VERSION)
            .filter(|_| !matched.declared().contains_key(DECLARED_SW_VERSION))
        {
            return Some(SldprtLossCode::SourceDialectUnverified.note(format!(
                "the _MO_VERSION_<n> storage-name source supplies version {version}; the given-up section(s) {} can hold a different swSolidWorks swVersion declaration. The {} row is retained as an assumption.",
                unread_envelopes.join(", "), matched.dialect())));
        }
    }
    match matched.admission() {
        Admission::Admitted | Admission::Refused => None,
        Admission::Unverified { .. } | Admission::Residual => {
            if let Some(message) = cadmpeg_parasolid::unverified_message(matched) {
                return Some(SldprtLossCode::KernelDialectUnverified.note(message));
            }
            if matched.format() != FORMAT {
                return None;
            }
            let message = match matched.declared().get(DECLARED_SW_VERSION) {
                Some(value) => format!("the swSolidWorks swVersion declaration {value:?} does not read as a version \
                 above zero, so no declared identity was verified. The document is read on \
                 the `{}` residual path without substituting a declared dialect grammar: the \
                 feature-operation form-code padding filter is not applied, and an \
                 operation code binds only where the four- and eight-byte candidates agree. \
                 Agreement is consistency, not a declaration.",
                matched.dialect()),
                None if !unread_envelopes.is_empty() => format!("no swSolidWorks swVersion declaration was read: the given-up section(s) {} can hold one, so no declared identity was verified. The document is read on \
                 the `{}` residual path without substituting a declared dialect grammar: the \
                 feature-operation form-code padding filter is not applied, and an \
                 operation code binds only where the four- and eight-byte candidates agree. \
                 Agreement is consistency, not a declaration.",
                unread_envelopes.join(", "),
                matched.dialect()),
                None => format!("the document carries no swSolidWorks swVersion declaration, so no declared identity was verified. The document is read on \
                 the `{}` residual path without substituting a declared dialect grammar: the \
                 feature-operation form-code padding filter is not applied, and an \
                 operation code binds only where the four- and eight-byte candidates agree. \
                 Agreement is consistency, not a declaration.",
                matched.dialect()),
            };
            Some(SldprtLossCode::SourceDialectUnverified.note(message))
        }
    }
}

#[cfg(test)]
mod tests;
