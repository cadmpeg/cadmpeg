// SPDX-License-Identifier: Apache-2.0
//! Merges the decode of a component file into the decode of its assembly.
//!
//! A component file has a definition key, `m<n>` for the n-th file an
//! assembly merges and `<placing key>/m<n>` for a file that only a
//! subassembly places, so two files never share a key. Its root definition
//! becomes the `File` definition `alibre:xref:product-definition#<key>`, and
//! every other identity and stream name of the component takes `<key>@` at
//! the head of its scope (CADIR §2.2), which keeps two files that each hold
//! `alibre:brep:entity#0` apart. A component that an assembly places twice
//! is decoded and merged once.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{component, is_valid_identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::assembly::Datums;
use crate::dialect::registry_ids::FORMAT;

/// The id of a component file's `File` definition, up to its key.
const FILE_DEFINITION: &str = "alibre:xref:product-definition#";

#[derive(Clone, Copy)]
struct Keyed<'k> {
    key: &'k str,
    root: Option<&'k str>,
}

impl Keyed<'_> {
    fn rescope(self, text: &str) -> Option<String> {
        text.strip_prefix(FORMAT)?.strip_prefix(':')?;
        let key = self.key;
        if self.root == Some(text) {
            return Some([FILE_DEFINITION, key].concat());
        }
        let (nested, alone) = component::split(text);
        // The key of a file that this component places grows by this
        // component's key, and so does the key of the file's own `File`
        // definition.
        let alone = match alone.strip_prefix(FILE_DEFINITION) {
            Some(placed) => format!("{FILE_DEFINITION}{key}/{placed}").into(),
            None => alone,
        };
        match nested {
            Some(nested) => component::qualify(&alone, &format!("{key}/{nested}")),
            None => component::qualify(&alone, key),
        }
    }

    fn stream(self, name: &str) -> String {
        match self.rescope(name) {
            Some(scoped) => scoped,
            None => format!("{FORMAT}:{}", component::scope(self.key, name)),
        }
    }
}

fn rescope_text(keyed: Keyed<'_>, text: &str) -> String {
    const PREFIX: &str = "alibre:";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(PREFIX) {
        let boundary = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if !boundary {
            out.push_str(PREFIX);
            rest = &rest[PREFIX.len()..];
            continue;
        }
        let end = rest
            .find(|ch: char| {
                ch.is_whitespace() || matches!(ch, ',' | ';' | ')' | ']' | '}' | '>' | '\'' | '"')
            })
            .unwrap_or(rest.len());
        let token = rest[..end].trim_end_matches(['.', ':']);
        if is_valid_identity(token) {
            if let Some(moved) = keyed.rescope(token) {
                out.push_str(&moved);
                out.push_str(&rest[token.len()..end]);
                rest = &rest[end..];
                continue;
            }
        }
        out.push_str(&rest[..end]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn scoped(key: &str, text: &str) -> Option<String> {
    is_valid_identity(text)
        .then(|| Keyed { key, root: None }.rescope(text))
        .flatten()
}

pub(crate) fn scoped_datums(
    ctx: &DecodeContext<'_>,
    key: &str,
    datums: Datums,
) -> Result<Datums, CodecError> {
    let keyed = Keyed { key, root: None };
    let mut out = Datums::new();
    for (signature, mut datum) in datums {
        datum.name = match datum.name {
            Some(name) => {
                let mut map = IdentityMap::new(|id: &str| {
                    Ok(keyed.rescope(id).unwrap_or_else(|| id.to_owned()))
                });
                let rewritten = name.rewrite_identities(ctx, &mut map)?;
                map.finish()?;
                Some(rewritten)
            }
            None => None,
        };
        out.insert(signature, datum);
    }
    Ok(out)
}

pub(crate) struct Merged {
    pub(crate) definition: ProductDefinitionId,
    pub(crate) geometry_transferred: bool,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) tolerances: Option<cadmpeg_ir::units::Tolerances>,
}

pub(crate) fn merge_component(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    parent: &mut CadIr,
    fidelity: &mut SourceFidelity,
    mut child: cadmpeg_ir::codec::Decoded,
    key: &str,
    document: ExternalDocument,
) -> Result<Merged, CodecError> {
    let tolerances = child
        .body
        .transfer
        .geometry_transferred()
        .then_some(child.ir.tolerances);
    let source = child.ir.source.clone();
    let Some(root) = child
        .ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    else {
        return Err(CodecError::malformed(
            "an Alibre component decode states no root definition",
        ));
    };
    root.storage = Storage::File { document, source };
    if root.kind.is_none() {
        root.kind = Some(ProductDefinitionKind::Part);
    }
    let root_id = root.id.as_str().to_owned();
    let keyed = Keyed {
        key,
        root: Some(&root_id),
    };
    let definition = keyed
        .rescope(&root_id)
        .and_then(|id| ProductDefinitionId::mint(id).ok())
        .ok_or_else(|| {
            CodecError::malformed("an Alibre root definition is not an Alibre identity")
        })?;
    if let Some(namespace) = child.ir.native.own(token) {
        let records = namespace.arenas().values().map(Vec::len).sum::<usize>();
        ctx.charge_entities(
            u64_from_index(records),
            "merge Alibre component native record",
        )?;
    }
    let mut body = child
        .rescoped(ctx, &|id| keyed.rescope(id), &|name| {
            Some(keyed.stream(name))
        })?
        .append_to(parent, fidelity, Some(&definition))?;
    for loss in &mut body.losses {
        if !cadmpeg_ir::unknown::part::gives_up(&loss.code)
            && cadmpeg_ir::unknown::part::needs(loss).is_none()
        {
            loss.message = rescope_text(keyed, &loss.message);
        }
    }
    Ok(Merged {
        definition,
        geometry_transferred: body.transfer.geometry_transferred(),
        losses: body.losses,
        tolerances,
    })
}

#[cfg(test)]
mod tests {
    use super::Keyed;

    const ROOT: &str = "alibre:model:product-definition#root";

    fn keyed(key: &str) -> Keyed<'_> {
        Keyed {
            key,
            root: Some(ROOT),
        }
    }

    #[test]
    fn a_file_that_a_subassembly_places_is_keyed_below_it() {
        assert_eq!(
            keyed("m1").rescope("alibre:m0@brep:entity#0").as_deref(),
            Some("alibre:m1/m0@brep:entity#0")
        );
        assert_eq!(
            keyed("m1")
                .rescope("alibre:xref:product-definition#m0")
                .as_deref(),
            Some("alibre:m1@xref:product-definition#m1/m0")
        );
        assert_eq!(
            keyed("m2")
                .rescope("alibre:m1@xref:product-definition#m1/m0")
                .as_deref(),
            Some("alibre:m2/m1@xref:product-definition#m2/m1/m0")
        );
        assert_eq!(
            keyed("m1").stream("alibre:m0@SAB_DATA"),
            "alibre:m1/m0@SAB_DATA"
        );
    }

    #[test]
    fn only_alibre_identities_move() {
        assert_eq!(keyed("m0").rescope("alibrex:brep#0"), None);
        assert_eq!(keyed("m0").rescope("acis:save-format"), None);
    }

    #[test]
    fn merge_component_rescopes_ids_in_loss_messages() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::codec::{DecodeBody, Decoded};
        use cadmpeg_ir::hash::digest::Sha256Digest;
        use cadmpeg_ir::ids::ProductDefinitionId;
        use cadmpeg_ir::products::ProductDefinition;
        use cadmpeg_ir::report::decode::DecodeTransfer;
        use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity};

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::AlibreCodec);
        let mut child_ir = CadIr::empty();
        let root_id = ProductDefinitionId::mint(ROOT).unwrap();
        child_ir
            .model
            .product_definitions
            .push(ProductDefinition::root(
                root_id,
                ExternalDocument::default(),
            ));
        let mut body = DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
        body.losses.push(
            crate::loss::AlibreLossCode::GeometrySupportChartUnresolved.note(
                "Curve alibre:brep:edge#7 support side 0 retains native pcurve; face alibre:brep:face#3, nested alibre:m0@brep:edge#9.",
            ),
        );
        let child = Decoded {
            ir: child_ir,
            body,
            source_fidelity: SourceFidelity::new(Sha256Digest::digest(b"child")),
        };
        let mut parent = CadIr::empty();
        let mut fidelity = SourceFidelity::new(Sha256Digest::digest(b"parent"));
        let merged = super::merge_component(
            &ctx,
            token,
            &mut parent,
            &mut fidelity,
            child,
            "m1",
            ExternalDocument::default(),
        )
        .unwrap();
        let message = &merged.losses[0].message;
        assert!(
            message.contains("alibre:m1@brep:edge#7")
                && message.contains("alibre:m1@brep:face#3")
                && message.contains("alibre:m1/m0@brep:edge#9")
                && !message.contains("alibre:brep:edge#7")
                && !message.contains("alibre:brep:face#3")
                && !message.contains("alibre:m0@brep:edge#9"),
            "loss message kept old ids: {message}"
        );
    }
}
