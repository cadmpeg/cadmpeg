// SPDX-License-Identifier: Apache-2.0
//! The identity and the element counts of a robot model in XML.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::xml::root_tag;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Confidence, DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

/// An XML format of robot models, of which a codec reads the identity.
#[derive(Debug, Clone, Copy)]
pub struct ModelFormat {
    /// The id of the format, which starts each attribute key.
    pub id: &'static str,
    /// The name of the format in messages.
    pub title: &'static str,
    /// The root element, in no namespace.
    pub root: &'static str,
    /// The attribute of the root that names the model.
    pub name: &'static str,
    /// The elements that a summary counts.
    pub counted: &'static [&'static str],
}

/// The name of a model and the counts of its elements.
type Attributes = BTreeMap<NonBlankString, String>;

impl ModelFormat {
    /// Whether the first element of `bytes` is the root of a model.
    #[must_use]
    pub fn detect(&self, bytes: &[u8]) -> Confidence {
        match root_tag(bytes) {
            Some((name, _)) if name == self.root.as_bytes() => Confidence::High,
            _ => Confidence::No,
        }
    }

    fn read(&self, ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Attributes, CodecError> {
        let Self { title, id, .. } = self;
        if self.detect(root.window()) == Confidence::No {
            return Err(CodecError::WrongFormat(format!(
                "input is not a model in {title}: its root element is not <{}>",
                self.root
            )));
        }
        let text = std::str::from_utf8(root.window())
            .map_err(|_| CodecError::malformed(format!("the {title} model is not UTF-8")))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let document = ctx.parse_xml(text, title)?;
        let mut attributes = Attributes::new();
        let mut add = |key: String, value| {
            if let Some(key) = NonBlankString::new(key) {
                attributes.insert(key, value);
            }
        };
        if let Some(name) = document.root_element().attribute(self.name) {
            add(format!("{id}.{}", self.name), name.to_owned());
        }
        for counted in self.counted {
            let elements = document.descendants();
            let elements = elements.filter(|node| node.has_tag_name(*counted));
            add(
                format!("{id}.{counted}_elements"),
                elements.count().to_string(),
            );
        }
        Ok(attributes)
    }

    /// The summary of a model with the identity `layers`. `pending` states what
    /// is not read.
    ///
    /// # Errors
    ///
    /// Refuses text that is not such a model.
    pub fn inspect(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        layers: DialectLayers,
        pending: LossNote,
    ) -> Result<ContainerSummary, CodecError> {
        let attributes = self.read(ctx, root)?.into_iter();
        let entry = ContainerEntry {
            name: self.root.to_owned(),
            role: ContainerRole::Document,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes: attributes
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
        };
        Ok(ContainerSummary::new(
            layers,
            ContainerKind::Flat,
            vec![entry],
            vec![pending],
            Vec::new(),
        ))
    }

    /// The document of a model with the identity `layers`, which has no part.
    /// `pending` states what is not read.
    ///
    /// # Errors
    ///
    /// Refuses text that is not such a model.
    pub fn decode(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        layers: DialectLayers,
        pending: LossNote,
    ) -> Result<Decoded, CodecError> {
        let attributes = self.read(ctx, root)?;
        let mut ir = CadIr::empty();
        ir.source = Some(SourceMeta::classified(layers, attributes));
        let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
        if !ctx.container_only() {
            body.losses.push(pending);
        }
        Ok(Decoded {
            ir,
            source_fidelity: SourceFidelity::for_root(root),
            body,
        })
    }
}
