// SPDX-License-Identifier: Apache-2.0
//! The component files that an assembly names and its decoder leaves unread.
//!
//! A decoder states such a component as a definition with external storage.
//! [`place`] looks for the file beside the assembly, decodes it, and puts its
//! root definition in the place of the external one. The definition takes the
//! id `<format>:xref:product-definition#<key>` everywhere, and every other
//! identity of the component takes `<key>@` before its scope (CADIR §2.2).
//!
//! The stored path is most often one of the computer that saved the assembly,
//! so only its last parts are used: `C:\work\parts\Pin.SLDPRT` is looked for
//! as `work/parts/Pin.SLDPRT`, `parts/Pin.SLDPRT` and `Pin.SLDPRT` in the
//! folder of the assembly, then by its name alone in the folders below that
//! one, where a shared assembly often has its parts, and last in the folder
//! above. A CATIA product names its components by document identity instead,
//! which is compared with that of the CATIA files at the same places. No
//! other file of the computer is opened.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, DecodeOptions, DecodeResult, Decoded};
use cadmpeg_ir::design::nested_override::RepresentationRef;
use cadmpeg_ir::ids::{component, is_valid_identity, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::source_fidelity::Moved;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};
use cadmpeg_registry::InputCatalog;

use super::DigestReaders;
use crate::application::document::{Content, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal};

/// The id of a `File` definition between its format and its key.
const FILE_DEFINITION: &str = ":xref:product-definition#";
// resource-cap: MAX_NESTING = N
const MAX_NESTING: usize = 32;
// resource-cap: MAX_FILES = N
const MAX_FILES: usize = 4096;
/// The folders of a stored path that are looked for beside the assembly.
// resource-cap: MAX_FOLDERS = N
const MAX_FOLDERS: usize = 8;

/// How deep, and through how many files and folders, a component is searched
/// for below the folder of the assembly.
// resource-cap: MAX_SEARCH_DEPTH = N
const MAX_SEARCH_DEPTH: usize = 3;
// resource-cap: MAX_SEARCH_ENTRIES = N
const MAX_SEARCH_ENTRIES: usize = 5000;

/// Why a component is unread whose file is not there.
const NOT_FOUND: &str = "not found beside the assembly";

// resource-cap: MAX_CATIA_BYTES = N
const MAX_CATIA_BYTES: u64 = 512 << 20;

/// Formats whose decoder opens the component files itself and leaves a
/// component external on purpose.
const RESOLVED_BY_DECODER: [&str; 2] = ["alibre", "f3d"];

/// Component files of an assembly that are not in the converted document.
pub(crate) fn unread_kind() -> LossKind {
    NamespacedLossKind::new(
        cadmpeg_ir::loss_namespace!("decode"),
        "component.unread",
        LossTaxonomy::AssemblyComponentsExternal,
    )
    .into()
}

/// Components whose document identity several files beside the assembly state.
fn shared_identity_kind() -> LossKind {
    NamespacedLossKind::new(
        cadmpeg_ir::loss_namespace!("decode"),
        "component.identity-shared",
        LossTaxonomy::AssemblyComponentsExternal,
    )
    .into()
}

/// Component files that were read from beside the assembly.
fn read_kind() -> LossKind {
    NamespacedLossKind::new(
        cadmpeg_ir::loss_namespace!("decode"),
        "component.saved-configuration",
        LossTaxonomy::AssemblyComponentsExternal,
    )
    .into()
}

/// A definition of the assembly with the component file that it names.
type Component = (ProductDefinitionId, PathBuf, Box<DecodeResult>);

struct Expansion<'a> {
    catalog: &'a InputCatalog,
    options: &'a DecodeOptions,
    /// The files being decoded, the assembly first.
    open: Vec<PathBuf>,
    files: usize,
    bytes: u64,
    /// The CATIA documents near the assembly of a folder.
    documents: BTreeMap<PathBuf, Vec<CatiaDocument>>,
}

/// Decodes the component files beside `path` that `document` names, and
/// places them in it. A document that no decoder read in this conversion, such
/// as a CADIR document, keeps its external components.
///
/// # Errors
///
/// A resource refusal of a component. A component that is not found or does
/// not decode stays external and is reported.
pub(crate) fn place(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    document: &mut LoadedDocument,
) -> Result<(), ApplicationError> {
    let input_bytes = document.input_bytes;
    let Content::Decoded { result, .. } = &mut document.content else {
        return Ok(());
    };
    let mut expansion = Expansion {
        catalog,
        options,
        open: vec![canonical(path)],
        files: 0,
        bytes: input_bytes,
        documents: BTreeMap::new(),
    };
    expansion.place(result)
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

impl Expansion<'_> {
    fn place(&mut self, document: &mut DecodeResult) -> Result<(), ApplicationError> {
        let resolved = document
            .ir()
            .source
            .as_ref()
            .is_none_or(|source| RESOLVED_BY_DECODER.contains(&source.format()));
        if resolved {
            return Ok(());
        }
        let is_creo =
            (document.ir().source.as_ref()).is_some_and(|source| source.format() == "creo");
        let mut unread = Vec::new();
        let mut read = Vec::new();
        let mut shared = Vec::new();
        let mut components = Vec::new();
        for (id, part_number, external) in wanted(document) {
            let Some(folder) = self.open.last().and_then(|file| file.parent()) else {
                continue;
            };
            let (name, file) = match (&external.path, &external.document_id) {
                (Some(path), _) => {
                    let stored = path.to_string();
                    let file = find(folder, &stored).ok_or(NOT_FOUND);
                    (file_name(&stored).to_owned(), file)
                }
                (None, Some(document)) => {
                    let Some(link) = DocumentLink::read(document.as_str()) else {
                        let name = part_number.unwrap_or_else(|| document.to_string());
                        unread.push(format!("{name} (the assembly does not name its file)"));
                        continue;
                    };
                    let folder = folder.to_owned();
                    let files = self
                        .documents
                        .entry(folder)
                        .or_insert_with_key(|folder| documents(folder));
                    let file = link.file(files);
                    let name = match &file {
                        Ok(file) => {
                            let same = files.iter().filter(|file| link.names(file)).count();
                            if same > 1 {
                                shared.push(format!("{} (of {same} files)", file_label(file)));
                            }
                            file_label(file)
                        }
                        Err(_) => part_number.unwrap_or_else(|| document.to_string()),
                    };
                    (name, file)
                }
                (None, None) => {
                    let Some(model) = external.object.as_ref().filter(|_| is_creo) else {
                        let name = part_number.unwrap_or_else(|| id.to_string());
                        unread.push(format!("{name} (the assembly does not name its file)"));
                        continue;
                    };
                    let file = find_creo(folder, model.as_str()).ok_or(NOT_FOUND);
                    let name = match &file {
                        Ok(file) => file_label(file),
                        Err(_) => model.to_string(),
                    };
                    (name, file)
                }
            };
            let component = match file {
                Ok(file) => self.component(&canonical(&file))?,
                Err(why) => Err(why.to_owned()),
            };
            match component {
                Ok((file, component)) => {
                    components.push((id, file, component));
                    read.push(name);
                }
                Err(why) => unread.push(format!("{name} ({why})")),
            }
        }
        insert_all(document, components)?;
        let missing = !unread.is_empty();
        unread.extend(not_shown(document));
        let report = document.report_mut();
        if !read.is_empty() {
            report.losses.push(
                LossNote::new(
                    read_kind(),
                    format!(
                        "{} component file(s) were read from beside the assembly, each in the \
                         configuration it was saved in: {}.",
                        read.len(),
                        read.join(", ")
                    ),
                )
                .with_severity(Severity::Info),
            );
        }
        if !shared.is_empty() {
            report.losses.push(
                LossNote::new(
                    shared_identity_kind(),
                    format!(
                        "{} component(s) name a document that several files beside the assembly \
                         state to be; the one saved last before the link was read: {}.",
                        shared.len(),
                        shared.join(", ")
                    ),
                )
                .with_severity(Severity::Warning),
            );
        }
        if unread.is_empty() && !read.is_empty() {
            report
                .losses
                .retain(|loss| loss.code.local_code() != "assembly.components-external");
        }
        if !unread.is_empty() {
            report.losses.push(
                LossNote::new(
                    unread_kind(),
                    format!(
                        "{} component file(s) of the assembly are missing from the result: {}.",
                        unread.len(),
                        unread.join(", ")
                    ),
                )
                .with_severity(if missing {
                    Severity::Error
                } else {
                    Severity::Info
                }),
            );
        }
        Ok(())
    }

    /// The decoded component file `file`, or why there is none.
    fn component(
        &mut self,
        file: &Path,
    ) -> Result<Result<(PathBuf, Box<DecodeResult>), String>, ApplicationError> {
        let file = file.to_owned();
        if self.open.contains(&file) {
            return Ok(Err("the file contains itself".to_owned()));
        }
        if self.open.len() > MAX_NESTING || self.files >= MAX_FILES {
            return Ok(Err("too many component files".to_owned()));
        }
        self.files += 1;
        let loaded = super::load(
            self.catalog,
            &file,
            self.options,
            None,
            None,
            DigestReaders::None,
        );
        let document = match loaded {
            Ok(document) => document,
            Err(error)
                if matches!(
                    error.refusal(),
                    Some(ConversionRefusal::ResourceLimit { .. })
                ) =>
            {
                return Err(error)
            }
            Err(error) => return Ok(Err(format!("does not decode: {error}"))),
        };
        let input_bytes = document.input_bytes;
        let Content::Decoded { mut result, .. } = document.content else {
            return Ok(Err("is not a CAD file".to_owned()));
        };
        let bytes = self.bytes.checked_add(input_bytes);
        let limit = self.options.policy.limits.max_input_bytes;
        let Some(bytes) = bytes.filter(|bytes| *bytes <= limit) else {
            return Ok(Err("the input size limit is reached".to_owned()));
        };
        self.bytes = bytes;
        self.open.push(file.clone());
        let placed = self.place(&mut result);
        self.open.pop();
        placed?;
        Ok(Ok((file, result)))
    }
}

/// The external definitions that an occurrence shows at a stated place.
fn wanted(document: &DecodeResult) -> Vec<(ProductDefinitionId, Option<String>, ExternalDocument)> {
    let mut placed = BTreeMap::new();
    for occurrence in &document.ir().model.occurrences {
        if occurrence.suppressed != Some(true) {
            *placed.entry(&occurrence.prototype).or_insert(true) &= occurrence.transform.is_some();
        }
    }
    document
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| placed.get(&definition.id) == Some(&true))
        .filter_map(|definition| match &definition.storage {
            Storage::External(external) => Some((
                definition.id.clone(),
                definition.part_number.clone(),
                external.clone(),
            )),
            Storage::Embedded | Storage::File { .. } => None,
        })
        .collect()
}

/// The factories of table-driven members that no occurrence places. They are
/// no components.
fn unplaced_factories(ir: &CadIr) -> BTreeSet<&ProductDefinitionId> {
    let occurrences = ir.model.occurrences.iter();
    let placed: BTreeSet<_> = occurrences
        .map(|occurrence| &occurrence.prototype)
        .collect();
    let definitions = ir.model.product_definitions.iter();
    definitions
        .filter_map(|definition| definition.generated_from.as_ref()?.definition.as_ref())
        .filter(|factory| !placed.contains(factory))
        .collect()
}

/// The external definitions of `document` that [`wanted`] leaves out, and why.
fn not_shown(document: &DecodeResult) -> Vec<String> {
    let wanted: BTreeSet<_> = wanted(document).into_iter().map(|(id, ..)| id).collect();
    let factories = unplaced_factories(document.ir());
    document
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| !wanted.contains(&definition.id))
        .filter(|definition| !factories.contains(&definition.id))
        .filter_map(|definition| {
            let Storage::External(external) = &definition.storage else {
                return None;
            };
            let name = external.path.as_ref().map_or_else(
                || {
                    let number = definition.part_number.clone();
                    number.unwrap_or_else(|| definition.id.to_string())
                },
                |path| file_name(&path.to_string()).to_owned(),
            );
            Some(format!(
                "{name} (suppressed, or an occurrence of it states no place)"
            ))
        })
        .collect()
}

fn parts(stored: &str) -> Vec<&str> {
    stored
        .split(['\\', '/'])
        .filter(|part| !part.is_empty() && !part.ends_with(':') && *part != "." && *part != "..")
        .collect()
}

fn file_name(stored: &str) -> &str {
    parts(stored).last().copied().unwrap_or(stored)
}

/// The file that `stored` names beside or near an assembly in `folder`, the
/// longest match first.
fn find(folder: &Path, stored: &str) -> Option<PathBuf> {
    let parts = parts(stored);
    let parts = parts.rchunks(MAX_FOLDERS + 1).next()?;
    let at = |base: &Path| {
        (0..parts.len())
            .filter_map(|skip| descend(base, parts.get(skip..)?))
            .find(|file| file.is_file())
    };
    at(folder)
        .or_else(|| search(folder, parts.last()?))
        .or_else(|| at(folder.parent()?))
}

fn file_label(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A CATIA document as the link of a product states it: the identity of the
/// document and the time of the version that was placed.
struct DocumentLink {
    document: [u8; 16],
    time: u32,
}

/// A CATIA file with the identities that a link to it can state, and the time
/// at which it was saved.
struct CatiaDocument {
    file: PathBuf,
    identities: Vec<[u8; 16]>,
    saved: Option<u32>,
}

impl DocumentLink {
    /// The link `<identity>-<time>`, both in hexadecimal.
    fn read(text: &str) -> Option<Self> {
        let (document, time) = text.split_once('-')?;
        Some(Self {
            document: u128::from_str_radix(document, 16)
                .ok()
                .filter(|_| document.len() == 32)?
                .to_be_bytes(),
            time: u32::from_str_radix(time, 16).ok()?,
        })
    }

    fn names(&self, file: &CatiaDocument) -> bool {
        file.identities.contains(&self.document)
    }

    /// The file of this document. A file saved under a new name keeps the
    /// identity, so of several files with the identity it is the one that was
    /// saved last up to the time of the link.
    fn file(&self, files: &[CatiaDocument]) -> Result<PathBuf, &'static str> {
        let same: Vec<_> = files.iter().filter(|file| self.names(file)).collect();
        match same.as_slice() {
            [] => Err(NOT_FOUND),
            [only] => Ok(only.file.clone()),
            several => {
                let mut dated: Vec<_> = several
                    .iter()
                    .map(|file| (file.saved.filter(|saved| *saved <= self.time), &file.file))
                    .collect();
                dated.sort();
                match dated.as_slice() {
                    [.., (before, _), (last, file)] if before < last => Ok((*file).clone()),
                    _ => Err("several files beside the assembly have its identity"),
                }
            }
        }
    }
}

impl CatiaDocument {
    fn read(file: PathBuf) -> Option<Self> {
        let size = std::fs::metadata(&file).ok()?.len();
        if size > MAX_CATIA_BYTES {
            return None;
        }
        let (identities, saved) = catia_identity(&std::fs::read(&file).ok()?)?;
        Some(Self {
            file,
            identities,
            saved,
        })
    }
}

/// The document identities and the save time that the CATIA file `bytes` states.
#[cfg(feature = "catia")]
fn catia_identity(bytes: &[u8]) -> Option<(Vec<[u8; 16]>, Option<u32>)> {
    let view = cadmpeg_codec_catia::V5OuterStreamView::parse(bytes)?;
    let identities = view.document_identities();
    (!identities.is_empty()).then(|| (identities.to_vec(), view.saved_unix_seconds()))
}

#[cfg(not(feature = "catia"))]
fn catia_identity(_bytes: &[u8]) -> Option<(Vec<[u8; 16]>, Option<u32>)> {
    None
}

/// The CATIA files in `folder`, below it and in the folder above it.
fn documents(folder: &Path) -> Vec<CatiaDocument> {
    let is_document = |name: &str| name.ends_with(".catpart") || name.ends_with(".catproduct");
    let mut files = files_below(folder, MAX_SEARCH_DEPTH, &is_document);
    if let Some(above) = folder.parent() {
        files.extend(files_below(above, 0, &is_document));
    }
    files.into_iter().filter_map(CatiaDocument::read).collect()
}

/// The file of the Creo model `model` in the folders below `folder` or in the
/// one above: `model.prt` or `model.asm`, in its latest version `model.prt.3`.
fn find_creo(folder: &Path, model: &str) -> Option<PathBuf> {
    let wanted = model.to_lowercase();
    let version = |own: &str| {
        let rest = own.strip_prefix(&wanted)?;
        let rest = rest
            .strip_prefix(".prt")
            .or_else(|| rest.strip_prefix(".asm"))?;
        match rest.strip_prefix('.') {
            Some(number) => number.parse::<u32>().ok(),
            None => rest.is_empty().then_some(0),
        }
    };
    let latest = |folder: &Path, depth: usize| {
        let files = files_below(folder, depth, &|own| version(own).is_some());
        let nearest = files.first()?.parent()?.to_owned();
        files
            .into_iter()
            .filter(|file| file.parent() == Some(nearest.as_path()))
            .max_by_key(|file| version(&file_label(file).to_lowercase()))
    };
    latest(folder, MAX_SEARCH_DEPTH).or_else(|| latest(folder.parent()?, 0))
}

/// The file `name` in the folders below `folder`, the nearest first.
fn search(folder: &Path, name: &str) -> Option<PathBuf> {
    let wanted = name.to_lowercase();
    files_below(folder, MAX_SEARCH_DEPTH, &|own| own == wanted)
        .into_iter()
        .next()
}

/// The files in `folder` and up to `depth` folders below it whose name in
/// small letters `is_wanted` accepts, the nearest first.
fn files_below(folder: &Path, depth: usize, is_wanted: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = vec![folder.to_owned()];
    let mut left = MAX_SEARCH_ENTRIES;
    for _ in 0..=depth {
        let mut next = Vec::new();
        for folder in level {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut entries: Vec<_> = entries.filter_map(Result::ok).take(left).collect();
            left -= entries.len();
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries {
                let own = entry.file_name().to_string_lossy().to_lowercase();
                match entry.file_type() {
                    Ok(kind) if kind.is_file() && is_wanted(&own) => found.push(entry.path()),
                    Ok(kind) if kind.is_dir() && !own.starts_with('.') => next.push(entry.path()),
                    _ => {}
                }
            }
        }
        level = next;
    }
    found
}

/// `parts` below `base`. A name in other letter case is the same name, as
/// where the assembly was saved.
fn descend(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    parts.iter().try_fold(base.to_owned(), |folder, part| {
        let exact = folder.join(part);
        if exact.exists() {
            return Some(exact);
        }
        let wanted = part.to_lowercase();
        let mut same: Vec<_> = std::fs::read_dir(&folder)
            .ok()?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().to_lowercase() == wanted)
            .map(|entry| entry.path())
            .collect();
        same.sort();
        same.into_iter().next()
    })
}

/// The id of the `File` definition with the key `key`.
fn file_definition(format: &str, key: &str) -> String {
    format!("{format}{FILE_DEFINITION}{key}")
}

/// `id` of the component with the key `key`. The key of a file that the
/// component places grows by the key of the component, and so does the key of
/// that file's own definition.
fn qualified(id: &str, key: &str) -> Option<String> {
    let (nested, alone) = component::split(id);
    let placed = alone
        .split_once(':')
        .and_then(|(format, _)| Some((format, alone.strip_prefix(format)?)))
        .and_then(|(format, rest)| Some((format, rest.strip_prefix(FILE_DEFINITION)?)))
        .map(|(format, placed)| file_definition(format, &format!("{key}/{placed}")));
    let alone = placed.as_deref().unwrap_or(&alone);
    match nested {
        Some(nested) => component::qualify(alone, &format!("{key}/{nested}")),
        None => component::qualify(alone, key),
    }
}

/// Applies `identity` to every id that `document` holds, and `stream` to every
/// stream name.
fn rescope(
    document: &mut DecodeResult,
    identity: Moved<'_>,
    stream: Moved<'_>,
) -> Result<(), CodecError> {
    let (ir, report, fidelity) = document.parts_mut();
    let mut body = DecodeBody::new(DecodeTransfer::at(
        report.depth(),
        report.geometry_transferred(),
    ));
    body.losses = std::mem::take(&mut report.losses);
    body.transfer_ledger = std::mem::take(&mut report.transfer_ledger);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let left = SourceFidelity::new(fidelity.decode_digest.clone());
    let moved = Decoded {
        ir: std::mem::replace(ir, CadIr::empty()),
        body,
        source_fidelity: std::mem::replace(fidelity, left),
    }
    .rescoped(&ctx, identity, stream)?;
    report.losses = moved.body.losses;
    report.transfer_ledger = moved.body.transfer_ledger;
    *ir = moved.ir;
    *fidelity = moved.source_fidelity;
    Ok(())
}

fn insert_all(document: &mut DecodeResult, components: Vec<Component>) -> Result<(), CodecError> {
    let Some(format) = document
        .ir()
        .source
        .as_ref()
        .map(|source| source.format().to_owned())
        .filter(|_| !components.is_empty())
    else {
        return Ok(());
    };
    let key = |at: usize| format!("c{at}");
    let ids: BTreeMap<_, _> = components
        .iter()
        .enumerate()
        .map(|(at, (id, ..))| (id.as_str().to_owned(), file_definition(&format, &key(at))))
        .collect();
    rescope(document, &|text| ids.get(text).cloned(), &|_| None)?;
    for (at, (id, file, component)) in components.into_iter().enumerate() {
        let id = ProductDefinitionId::mint(&ids[id.as_str()]).map_err(CodecError::malformed)?;
        insert(document, *component, &id, &file, &key(at))?;
    }
    let ir = document.ir_mut();
    // An assembly can state features of its own, such as in Solid Edge, also
    // where the conversion does not ask for the design.
    if !ir.scope().design {
        ir.design = cadmpeg_ir::document::Design::default();
    }
    ir.finalize();
    Ok(())
}

fn insert(
    document: &mut DecodeResult,
    mut child: DecodeResult,
    id: &ProductDefinitionId,
    file: &Path,
    key: &str,
) -> Result<(), CodecError> {
    let ir = document.ir_mut();
    let source = child.ir().source.clone();
    let definitions = &mut ir.model.product_definitions;
    let Some(at) = definitions
        .iter()
        .position(|definition| definition.id == *id)
    else {
        return Err(CodecError::malformed("a component has no definition"));
    };
    let Some(root) = child
        .ir_mut()
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    else {
        return Err(CodecError::malformed(
            "a component file states no root definition",
        ));
    };
    let external = definitions.remove(at);
    adopt(root, &external, file, source);
    let names: BTreeSet<_> = root
        .representations
        .iter()
        .flatten()
        .map(|representation| representation.name.to_string())
        .collect();
    let root = root.id.as_str().to_owned();
    for occurrence in &mut ir.model.occurrences {
        let missing = matches!(&occurrence.representation,
            Some(RepresentationRef::Named(name)) if !names.contains(&name.to_string()));
        if occurrence.prototype == *id && missing {
            occurrence.representation = None;
        }
    }
    let linear = child.ir().tolerances.linear;
    if linear.get() > ir.tolerances.linear.get() {
        ir.tolerances.linear = linear;
    }
    let held = child.ir().scope();
    let mut scope = ir.scope();
    scope.design |= held.design;
    scope.process |= held.process;
    ir.set_scope(scope);
    let format = id.as_str().split(':').next().unwrap_or_default();
    rescope(
        &mut child,
        &|text| {
            if text == root {
                return Some(id.as_str().to_owned());
            }
            is_valid_identity(text)
                .then(|| qualified(text, key))
                .flatten()
        },
        &|stream| {
            Some(
                qualified(stream, key)
                    .unwrap_or_else(|| format!("{format}:{}", component::scope(key, stream))),
            )
        },
    )?;
    let (child_ir, child_report, child_fidelity) = child.into_parts();
    let (ir, report, fidelity) = document.parts_mut();
    let body = Decoded {
        ir: child_ir,
        body: child_report.into_body(),
        source_fidelity: child_fidelity,
    }
    .append_to(ir, fidelity, Some(id))?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    report.append_component(&name, body)
}

/// Gives the root definition of a component file the storage of a component,
/// and what the assembly states about it and the file does not.
fn adopt(
    root: &mut ProductDefinition,
    external: &ProductDefinition,
    file: &Path,
    source: Option<SourceMeta>,
) {
    root.storage = Storage::File {
        document: ExternalDocument::path(file.file_name().unwrap_or_default().to_string_lossy()),
        source,
    };
    let fill = |own: &mut Option<String>, stated: &Option<String>| {
        if own.is_none() {
            own.clone_from(stated);
        }
    };
    fill(&mut root.source_name, &external.source_name);
    fill(&mut root.label, &external.label);
    fill(&mut root.description, &external.description);
    fill(&mut root.part_number, &external.part_number);
    if root.kind.is_none() {
        root.kind = external.kind;
    }
}

#[cfg(test)]
mod tests;
