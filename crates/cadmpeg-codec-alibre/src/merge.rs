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
use cadmpeg_ir::codec::member::rescoped;
use cadmpeg_ir::ids::{is_valid_identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinitionKind, Storage};
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::assembly::Datums;
use crate::dialect::registry_ids::FORMAT;

/// The kind of a component file's `File` definition, after its scope.
const FILE_KIND: &str = ":product-definition#";
/// The scope and kind of a component file's `File` definition.
const FILE_DEFINITION: &str = "xref:product-definition#";

/// How the identities of one component file move into its assembly.
#[derive(Clone, Copy)]
struct Keyed<'k> {
    /// The definition key of the component file.
    key: &'k str,
    /// The id of the component's root definition, which becomes its `File`
    /// definition.
    root: Option<&'k str>,
}

impl Keyed<'_> {
    /// The id or stream name of `text` in the assembly; `None` for text that
    /// is not an Alibre identity.
    fn rescope(self, text: &str) -> Option<String> {
        let rest = text.strip_prefix(FORMAT)?.strip_prefix(':')?;
        let key = self.key;
        if self.root == Some(text) {
            return Some(format!("{FORMAT}:{FILE_DEFINITION}{key}"));
        }
        let scope_end = rest.find(':').unwrap_or(rest.len());
        Some(match rest[..scope_end].split_once('@') {
            // A record of a file that this component places: the key of that
            // file grows by this component's key, and so does the key of the
            // file's own `File` definition.
            Some((qualifier, scope)) => {
                let tail = &rest[scope_end..];
                let tail = match tail.strip_prefix(FILE_KIND) {
                    Some(nested) if scope == "xref" => {
                        format!("{FILE_KIND}{key}/{nested}")
                    }
                    _ => tail.to_owned(),
                };
                format!("{FORMAT}:{key}/{qualifier}@{scope}{tail}")
            }
            None => match rest.strip_prefix(FILE_DEFINITION) {
                // The `File` definition of a file that this component places
                // is a record of this component.
                Some(nested) => format!("{FORMAT}:{key}@{FILE_DEFINITION}{key}/{nested}"),
                None => format!("{FORMAT}:{key}@{rest}"),
            },
        })
    }

    /// A stream name of the component in the assembly.
    fn stream(self, name: &str) -> String {
        match self.rescope(name) {
            Some(scoped) => scoped,
            None => format!("{FORMAT}:{}@{name}", self.key),
        }
    }
}

/// The identity that `text`, an identity of the decode of a component file,
/// takes in the assembly when the file merges under `key`.
pub(crate) fn scoped(key: &str, text: &str) -> Option<String> {
    is_valid_identity(text)
        .then(|| Keyed { key, root: None }.rescope(text))
        .flatten()
}

/// The connectors of a component file with the names of their faces as they
/// read in the assembly when the file merges under `key`. A name holds the
/// feature that made the face, whose identity moves with the file.
pub(crate) fn scoped_datums(
    ctx: &DecodeContext<'_>,
    key: &str,
    datums: Datums,
) -> Result<Datums, CodecError> {
    let keyed = Keyed { key, root: None };
    let mut out = Datums::new();
    for (signature, mut datum) in datums {
        datum.name = match datum.name {
            Some(name) => Some(rescoped(ctx, &name, &|id| keyed.rescope(id))?),
            None => None,
        };
        out.insert(signature, datum);
    }
    Ok(out)
}

/// What a merged component leaves for the assembly to place.
pub(crate) struct Merged {
    /// The product definition the component became.
    pub(crate) definition: ProductDefinitionId,
    /// Whether the component carries decoded geometry.
    pub(crate) geometry_transferred: bool,
    /// The losses of the component decode, stated for the assembly.
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The document tolerances of a component that carries geometry.
    pub(crate) tolerances: Option<cadmpeg_ir::units::Tolerances>,
}

/// Merges a decoded component into `parent` under `scope`.
///
/// The component's root definition becomes the definition that the
/// assembly's occurrences place; `document` names the file it came from.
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
    let body = child
        .rescoped(ctx, &|id| keyed.rescope(id), &|name| {
            Some(keyed.stream(name))
        })?
        .append_to(parent, fidelity, Some(&definition))?;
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
    fn a_record_of_a_component_takes_its_key_at_the_head_of_its_scope() {
        assert_eq!(
            keyed("m0").rescope("alibre:brep:entity#0").as_deref(),
            Some("alibre:m0@brep:entity#0")
        );
        assert_eq!(keyed("m0").stream("alibre:SAB_DATA"), "alibre:m0@SAB_DATA");
        assert_eq!(keyed("m0").stream("SAB_DATA"), "alibre:m0@SAB_DATA");
    }

    #[test]
    fn the_root_definition_becomes_the_file_definition_of_its_key() {
        assert_eq!(
            keyed("m1").rescope(ROOT).as_deref(),
            Some("alibre:xref:product-definition#m1")
        );
    }

    #[test]
    fn a_file_that_a_subassembly_places_is_keyed_below_it() {
        // In the subassembly's own decode, the file it places is `m0`.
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
}
