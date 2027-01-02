// SPDX-License-Identifier: Apache-2.0
//! Lazy ISO 32000 PDF document loader with object streams, indirect `/Length`,
//! string/stream decryption, name/number tree walkers, and page labels.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;
use memchr::memmem;

use crate::decrypt::{DecryptError, Decryptor};
use crate::filters::{
    apply_filters, extract_filter_pipeline, filter_pipeline_label, FilterError, FilterSpec,
};
use crate::lex::{decode_pdf_text_string_checked, relative_child, Lexer, SCANNED_BYTES_PER_UNIT};
use crate::object::{dict_has_name, PdfDict, PdfObj, PdfObjId, PdfStreamRef};
use crate::xref::{XrefEntry, XrefTable};

/// PDF header scan window per ISO 32000-1 §7.5.2.
// resource-cap: MAX_PDF_HEADER_OFFSET = 1
pub(crate) const MAX_PDF_HEADER_OFFSET: usize = 1_024;

/// Maximum cached parsed indirect objects inside one [`PdfDoc`].
// resource-cap: MAX_CACHED_OBJECTS = 2
const MAX_CACHED_OBJECTS: usize = 65_536;

/// Maximum decoded object streams kept cached inside one [`PdfDoc`].
// resource-cap: MAX_CACHED_OBJSTMS = 2
const MAX_CACHED_OBJSTMS: usize = 4_096;

/// Maximum `/Extends` chain depth for object streams.
// resource-cap: MAX_OBJSTM_EXTENDS = 2
const MAX_OBJSTM_EXTENDS: usize = 64;

/// Maximum recursion depth for `/Pages`, name trees, and number trees.
// resource-cap: MAX_TREE_DEPTH = 2
pub(crate) const MAX_TREE_DEPTH: usize = 64;

/// Maximum nodes visited while traversing `/Pages`, name trees, or number trees.
// resource-cap: MAX_TREE_NODES = 2
pub(crate) const MAX_TREE_NODES: usize = 65_536;

/// Maximum pages collected from a PDF document.
// resource-cap: MAX_PDF_PAGES = 2
pub(crate) const MAX_PDF_PAGES: usize = 16_384;

/// Parsed `%PDF-M.m` header signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfHeader {
    /// Two-part PDF version string such as `"1.7"` or `"2.0"`.
    pub version: String,
    /// Byte offset where `%PDF-` begins (0 unless preceded by BOM/whitespace).
    pub header_offset: usize,
}

/// Metadata for one page in document order.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPageInfo {
    /// Zero-based page index in `/Pages` traversal order.
    pub index: usize,
    /// Indirect object identifier of the `/Type /Page` dictionary.
    pub object_id: PdfObjId,
    /// Resolved page label from `/Catalog /PageLabels` (e.g. `"iv"`, `"A-2"`, `"1"`).
    pub label: String,
    /// Optional page title (`/Title` on the page dictionary when present).
    pub title: Option<String>,
    /// The `/Annots` value as the page states it. Pages may share one array,
    /// so it is resolved where it is read.
    pub(crate) annots: Option<PdfObj>,
}

/// Decoded stream payload paired with storage details.
pub struct DecodedStream<'a> {
    /// Decoded stream bytes backed by the decode arena or root input view.
    pub view: View<'a>,
    /// Ordered filter names applied during decoding.
    pub filters: Vec<String>,
    /// True when at least one compression or encoding filter was applied.
    pub compressed: bool,
    /// True when the raw stream bytes were decrypted before filtering.
    pub decrypted: bool,
    /// Stored byte length in the PDF file.
    pub stored_len: usize,
}

/// Errors returned while opening or decoding a PDF document.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    /// Input does not begin with a `%PDF-` header.
    #[error("input does not open with a %PDF- header")]
    NotPdf,
    /// File is encrypted and the empty user password did not unlock it.
    #[error("PDF document is encrypted and requires a password")]
    PasswordRequired,
    /// File uses an unsupported security handler or encryption revision.
    #[error("unsupported PDF security handler: {0}")]
    UnsupportedEncryption(String),
    /// Stream uses an unsupported `/Filter`.
    #[error("unsupported PDF stream filter `{filter}`")]
    UnsupportedFilter {
        /// Filter name or comma-joined pipeline label.
        filter: String,
    },
    /// Resource or decode error propagated from `cadmpeg-core`.
    #[error(transparent)]
    Codec(#[from] CodecError),
}

impl From<PdfError> for CodecError {
    fn from(error: PdfError) -> Self {
        match error {
            PdfError::Codec(inner) => inner,
            PdfError::NotPdf => Self::WrongFormat(error.to_string()),
            PdfError::PasswordRequired
            | PdfError::UnsupportedEncryption(_)
            | PdfError::UnsupportedFilter { .. } => Self::NotImplemented(error.to_string()),
        }
    }
}

/// A parsed object and the work one more copy of it costs.
struct CachedObj {
    object: PdfObj,
    copy_cost: usize,
}

/// The nodes and string bytes a copy of `object` duplicates.
fn copy_size(object: &PdfObj) -> usize {
    // No sum here passes the memory the object itself takes.
    let size: usize = match object {
        PdfObj::Str(bytes) | PdfObj::Name(bytes) => bytes.len() / 64,
        PdfObj::Array(items) => items.iter().map(copy_size).sum(),
        PdfObj::Dict(dict) => dict_copy_size(dict),
        PdfObj::Stream(stream) => dict_copy_size(&stream.dict),
        _ => 0,
    };
    [size, 1].into_iter().sum()
}

fn dict_copy_size(dict: &PdfDict) -> usize {
    dict.values().map(copy_size).sum()
}

/// Copied nodes one unit of the work budget pays for.
const COPIED_NODES_PER_UNIT: usize = 8;

struct CachedObjStm {
    objects: BTreeMap<u32, PdfObj>,
}

/// Lazily parsed ISO 32000 PDF document backed by a root [`View`].
pub(crate) struct PdfDoc<'a, 'ctx> {
    pub(crate) ctx: &'ctx DecodeContext<'a>,
    pub(crate) root: View<'a>,
    pub(crate) header: PdfHeader,
    pub(crate) xref: XrefTable,
    pub(crate) decryptor: Option<Decryptor>,
    pub(crate) budget: WorkBudget,
    /// Table rebuilt by scanning, built only when an entry of `xref` misses.
    repair: OnceCell<XrefTable>,
    obj_cache: RefCell<BTreeMap<u32, Option<CachedObj>>>,
    objstm_cache: RefCell<BTreeMap<u32, CachedObjStm>>,
    active_objstms: RefCell<BTreeSet<u32>>,
    active_loads: RefCell<BTreeSet<u32>>,
    /// Object streams that could not be decoded, and why.
    unreadable_objstms: RefCell<BTreeMap<u32, PdfError>>,
    /// True when any UTF-16 PDF text string required replacement decoding.
    bad_utf16: std::cell::Cell<bool>,
}

/// Parses a `%PDF-M.m` header within the leading 1,024-byte window.
pub fn parse_pdf_header(bytes: &[u8]) -> Option<PdfHeader> {
    let window = bytes.get(..bytes.len().min(MAX_PDF_HEADER_OFFSET))?;
    let offset = memmem::find(window, b"%PDF-")?;
    let leading = window.get(..offset)?;
    let leading = leading.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(leading);
    if !leading.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let version_bytes = bytes.get(offset.checked_add(5)?..offset.checked_add(8)?)?;
    let &[major, b'.', minor] = version_bytes else {
        return None;
    };
    if !major.is_ascii_digit() || !minor.is_ascii_digit() {
        return None;
    }
    let version = String::from_utf8(version_bytes.to_vec()).ok()?;
    Some(PdfHeader {
        version,
        header_offset: offset,
    })
}

impl<'a, 'ctx> PdfDoc<'a, 'ctx> {
    /// Opens a PDF document, parsing its cross-reference chain and initializing
    /// empty-password decryption if `/Encrypt` is present.
    pub(crate) fn open(
        ctx: &'ctx DecodeContext<'a>,
        root: View<'a>,
        budget: WorkBudget,
    ) -> Result<Self, PdfError> {
        let bytes = root.window();
        let header = parse_pdf_header(bytes).ok_or(PdfError::NotPdf)?;
        let xref = XrefTable::load(ctx, root, header.header_offset, &budget);
        let mut doc = Self {
            ctx,
            root,
            header,
            xref,
            decryptor: None,
            budget,
            repair: OnceCell::new(),
            obj_cache: RefCell::new(BTreeMap::new()),
            objstm_cache: RefCell::new(BTreeMap::new()),
            active_objstms: RefCell::new(BTreeSet::new()),
            active_loads: RefCell::new(BTreeSet::new()),
            unreadable_objstms: RefCell::new(BTreeMap::new()),
            bad_utf16: std::cell::Cell::new(false),
        };
        doc.init_decryptor()?;
        if doc.xref.rebuilt_by_scan {
            doc.index_object_streams();
        }
        Ok(doc)
    }

    fn init_decryptor(&mut self) -> Result<(), PdfError> {
        let Some(encrypt_entry) = self.xref.encrypt_entry().cloned() else {
            return Ok(());
        };
        let (encrypt_obj_id, encrypt_dict) = match encrypt_entry {
            PdfObj::Dict(d) => (None, d),
            PdfObj::Ref(id) => {
                let obj = self.load_object_raw(id.0).ok_or_else(|| {
                    PdfError::Codec(CodecError::Malformed(
                        "trailer /Encrypt reference could not be resolved".into(),
                    ))
                })?;
                let d = obj.as_dict().cloned().ok_or_else(|| {
                    PdfError::Codec(CodecError::Malformed(
                        "trailer /Encrypt target is not a dictionary".into(),
                    ))
                })?;
                (Some(id), d)
            }
            _ => return Ok(()),
        };
        let encrypt_dict = self.resolve_encrypt_dict(encrypt_dict);
        let file_id = self.xref.file_id().unwrap_or(&[]).to_vec();
        match Decryptor::from_encrypt_dict(&encrypt_dict, &file_id, encrypt_obj_id) {
            Ok(dec) => {
                self.decryptor = Some(dec);
                Ok(())
            }
            Err(DecryptError::PasswordRequired) => Err(PdfError::PasswordRequired),
            Err(DecryptError::UnsupportedHandler(name)) => {
                Err(PdfError::UnsupportedEncryption(name))
            }
            Err(DecryptError::Malformed(msg)) => Err(PdfError::Codec(CodecError::Malformed(msg))),
        }
    }

    /// True if the document had an `/Encrypt` dictionary unlocked successfully.
    pub(crate) const fn is_encrypted(&self) -> bool {
        self.decryptor.is_some()
    }

    /// True when the cross-reference table was rebuilt by scanning.
    pub(crate) const fn rebuilt_by_scan(&self) -> bool {
        self.xref.rebuilt_by_scan
    }

    /// Returns the `/Catalog` dictionary if reachable from trailer `/Root`.
    pub(crate) fn catalog(&self) -> Option<(PdfObjId, PdfDict)> {
        let root_ref = self.xref.root_ref()?;
        let obj = self.get_object(root_ref.0)?;
        let dict = obj.as_dict()?.clone();
        Some((root_ref, dict))
    }

    /// Fetches indirect object `obj_num` (lazily parsing and decrypting its strings).
    pub(crate) fn get_object(&self, obj_num: u32) -> Option<PdfObj> {
        if let Some(cached) = self.obj_cache.borrow().get(&obj_num) {
            let cached = cached.as_ref()?;
            // Exhaustion is reported once the document is read.
            return self
                .budget
                .charge_by(cached.copy_cost)
                .then(|| cached.object.clone());
        }
        if !self.active_loads.borrow_mut().insert(obj_num) {
            return None;
        }
        let parsed = self.load_object_decrypted(obj_num);
        self.active_loads.borrow_mut().remove(&obj_num);
        let mut cache = self.obj_cache.borrow_mut();
        // A miss while an object stream is read may only be the refusal to
        // read a second one inside it.
        if cache.len() < MAX_CACHED_OBJECTS
            && (parsed.is_some() || self.active_objstms.borrow().is_empty())
        {
            let cached = parsed.as_ref().map(|object| CachedObj {
                object: object.clone(),
                copy_cost: copy_size(object) / COPIED_NODES_PER_UNIT,
            });
            cache.insert(obj_num, cached);
        }
        parsed
    }

    /// Resolves `obj` if it is a [`PdfObj::Ref`], otherwise returns a clone.
    pub(crate) fn resolve(&self, obj: &PdfObj) -> Option<PdfObj> {
        match obj {
            PdfObj::Ref(id) => self.get_object(id.0),
            other => Some(other.clone()),
        }
    }

    /// Resolves a dictionary value from `dict[key]` through at most one indirect ref.
    pub(crate) fn resolve_dict_entry(&self, dict: &PdfDict, key: &[u8]) -> Option<PdfObj> {
        dict.get(key).and_then(|v| self.resolve(v))
    }

    /// Resolves a dictionary value that should be a dictionary or stream.
    pub(crate) fn resolve_dict(&self, obj: &PdfObj) -> Option<(Option<PdfObjId>, PdfDict)> {
        match obj {
            PdfObj::Ref(id) => {
                let target = self.get_object(id.0)?;
                target.as_dict().cloned().map(|d| (Some(*id), d))
            }
            PdfObj::Dict(d) => Some((None, d.clone())),
            PdfObj::Stream(s) => Some((s.object_id, s.dict.clone())),
            _ => None,
        }
    }

    /// Resolves indirect values of the `/Encrypt` dictionary and of its
    /// crypt filter dictionaries. Its strings are never encrypted.
    fn resolve_encrypt_dict(&self, mut dict: PdfDict) -> PdfDict {
        let load = |value: &mut PdfObj| {
            if let Some(found) = value.as_ref().and_then(|id| self.load_object_raw(id.0)) {
                *value = found;
            }
        };
        dict.values_mut().for_each(load);
        if let Some(PdfObj::Dict(filters)) = dict.get_mut(b"CF".as_slice()) {
            filters.values_mut().for_each(load);
        }
        dict
    }

    /// Adds the members of every object stream to a table rebuilt by scan. A
    /// later definition in the file replaces an earlier one. The same pass
    /// finds a `/Catalog` when no trailer names one.
    fn index_object_streams(&mut self) {
        let mut in_file_order: Vec<(usize, u32)> = self
            .xref
            .entries
            .iter()
            .filter_map(|(&num, entry)| match *entry {
                XrefEntry::InUse { offset, .. } => Some((offset, num)),
                _ => None,
            })
            .collect();
        in_file_order.sort_unstable();
        let mut defined_at: BTreeMap<u32, usize> =
            in_file_order.iter().map(|&(off, num)| (num, off)).collect();
        let mut catalog = None;
        for (offset, num) in in_file_order {
            if !self.budget.charge() {
                break;
            }
            let Some(object) = self.load_object_raw(num) else {
                continue;
            };
            let Some(dict) = object.as_dict() else {
                continue;
            };
            if dict_has_name(dict, b"Type", b"Catalog") {
                catalog = Some(PdfObj::Ref((num, 0)));
            }
            if !dict_has_name(dict, b"Type", b"ObjStm") {
                continue;
            }
            let Some((members, _)) = self.parse_objstm(num) else {
                continue;
            };
            for (member, value) in members.objects {
                if defined_at.get(&member).is_some_and(|&at| at > offset) {
                    continue;
                }
                if value
                    .as_dict()
                    .is_some_and(|d| dict_has_name(d, b"Type", b"Catalog"))
                {
                    catalog = Some(PdfObj::Ref((member, 0)));
                }
                defined_at.insert(member, offset);
                self.xref.entries.insert(
                    member,
                    XrefEntry::Compressed {
                        objstm_num: num,
                        index: 0,
                    },
                );
            }
        }
        if let Some(catalog) = catalog {
            self.xref.trailer.entry(b"Root".to_vec()).or_insert(catalog);
        }
        self.obj_cache.borrow_mut().clear();
    }

    /// Parses the object at `offset` if its header carries number `obj_num`.
    fn parse_at(&self, obj_num: u32, offset: usize) -> Option<(PdfObjId, PdfObj)> {
        let bytes = self.root.window();
        let shift = self.header.header_offset;
        [
            Some(offset),
            offset.checked_add(shift).filter(|_| shift > 0),
        ]
        .into_iter()
        .flatten()
        .find_map(|at| {
            Lexer::new(bytes, at)
                .parse_indirect_object(&self.budget)
                .ok()
                .filter(|(id, _)| id.0 == obj_num)
        })
    }

    /// Parses an object the table places directly in the file. When the
    /// offset does not hold it, the file is scanned once for object headers.
    fn parse_direct(&self, obj_num: u32, offset: usize) -> Option<(PdfObjId, PdfObj)> {
        if let Some(found) = self.parse_at(obj_num, offset) {
            return Some(found);
        }
        let repair = self.repair.get_or_init(|| {
            XrefTable::rebuild(self.root.window(), self.header.header_offset, &self.budget)
        });
        match repair.get(obj_num)? {
            XrefEntry::InUse { offset, .. } => self.parse_at(obj_num, offset),
            _ => None,
        }
    }

    fn load_object_raw(&self, obj_num: u32) -> Option<PdfObj> {
        match self.xref.get(obj_num)? {
            XrefEntry::Free { .. } => None,
            XrefEntry::InUse { offset, .. } => {
                self.parse_direct(obj_num, offset).map(|(_, obj)| obj)
            }
            XrefEntry::Compressed { objstm_num, .. } => self.load_from_objstm(objstm_num, obj_num),
        }
    }

    fn load_object_decrypted(&self, obj_num: u32) -> Option<PdfObj> {
        match self.xref.get(obj_num)? {
            XrefEntry::Free { .. } => None,
            XrefEntry::InUse { offset, .. } => {
                let (obj_id, mut obj) = self.parse_direct(obj_num, offset)?;
                if let Some(ref dec) = self.decryptor {
                    let skip_strings = dec.encrypt_obj_id == Some(obj_id)
                        || obj
                            .as_dict()
                            .is_some_and(|d| dict_has_name(d, b"Type", b"XRef"));
                    if !skip_strings {
                        decrypt_obj_strings(dec, obj_id, &mut obj);
                    }
                }
                Some(obj)
            }
            // Strings inside an object stream are plain once the stream is decrypted.
            XrefEntry::Compressed { objstm_num, .. } => self.load_from_objstm(objstm_num, obj_num),
        }
    }

    /// An object stream, its `/Length`, `/N`, `/First` and filter parameters
    /// stand directly in the file, so none is read from inside another one.
    /// Without that rule a chain of streams would recurse without end.
    fn load_from_objstm(&self, objstm_num: u32, target_obj_num: u32) -> Option<PdfObj> {
        if !self.active_objstms.borrow().is_empty() {
            return None;
        }
        let mut visited = BTreeSet::new();
        let mut current = Some(objstm_num);
        while let Some(stm_id) = current {
            if visited.len() >= MAX_OBJSTM_EXTENDS || !visited.insert(stm_id) {
                break;
            }
            if !self.objstm_cache.borrow().contains_key(&stm_id) {
                let built = self.parse_objstm(stm_id)?;
                let mut cache = self.objstm_cache.borrow_mut();
                if cache.len() < MAX_CACHED_OBJSTMS {
                    cache.insert(stm_id, built.0);
                }
                if let Some(found) = cache
                    .get(&stm_id)
                    .and_then(|s| s.objects.get(&target_obj_num))
                {
                    return Some(found.clone());
                }
                current = built.1;
                continue;
            }
            if let Some(found) = self
                .objstm_cache
                .borrow()
                .get(&stm_id)
                .and_then(|s| s.objects.get(&target_obj_num))
            {
                return Some(found.clone());
            }
            // Check /Extends only if not found in this stream.
            current = self
                .load_object_raw(stm_id)
                .and_then(|o| o.as_stream().cloned())
                .and_then(|s| s.dict.get(b"Extends".as_slice()).and_then(PdfObj::as_ref))
                .map(|r| r.0);
        }
        None
    }

    fn parse_objstm(&self, stm_num: u32) -> Option<(CachedObjStm, Option<u32>)> {
        if self.unreadable_objstms.borrow().contains_key(&stm_num)
            || !self.active_objstms.borrow_mut().insert(stm_num)
        {
            return None;
        }
        let result = self.parse_objstm_inner(stm_num);
        self.active_objstms.borrow_mut().remove(&stm_num);
        result
    }

    fn parse_objstm_inner(&self, stm_num: u32) -> Option<(CachedObjStm, Option<u32>)> {
        let obj = self.load_object_raw(stm_num)?;
        let PdfObj::Stream(stream_ref) = obj else {
            return None;
        };
        if !dict_has_name(&stream_ref.dict, b"Type", b"ObjStm") {
            return None;
        }
        let n = self
            .resolve_dict_entry(&stream_ref.dict, b"N")
            .and_then(|o| o.as_usize())?;
        let first = self
            .resolve_dict_entry(&stream_ref.dict, b"First")
            .and_then(|o| o.as_usize())?;
        let extends = stream_ref
            .dict
            .get(b"Extends".as_slice())
            .and_then(PdfObj::as_ref)
            .map(|r| r.0);
        let decoded = match self.decode_stream(&stream_ref) {
            Ok(decoded) => decoded,
            Err(error) => {
                self.unreadable_objstms.borrow_mut().insert(stm_num, error);
                return None;
            }
        };
        let data = decoded.view.window();
        if first > data.len() {
            return None;
        }
        let mut lex = Lexer::new(data, 0);
        let mut pairs: Vec<(u32, usize)> = Vec::new();
        pairs.try_reserve_exact(n.min(data.len() / 4)).ok()?;
        for _ in 0..n {
            if !self.budget.charge() {
                break;
            }
            let obj_num = lex.read_token().and_then(crate::lex::parse_u32_ascii)?;
            let rel_off = lex
                .read_token()
                .and_then(|t| std::str::from_utf8(t).ok()?.parse::<usize>().ok())?;
            let abs_off = first.checked_add(rel_off)?;
            if abs_off < data.len() {
                pairs.push((obj_num, abs_off));
            }
        }
        // Sort by byte offset to bound each member even when a writer emits out-of-order entries.
        let mut sorted = pairs.clone();
        sorted.sort_by_key(|&(_, off)| off);
        let mut objects = BTreeMap::new();
        for (idx, &(obj_num, start)) in sorted.iter().enumerate() {
            if !self.budget.charge() {
                break;
            }
            let end = sorted
                .get(idx.checked_add(1)?)
                .map_or(data.len(), |&(_, next)| next);
            if end <= start {
                continue;
            }
            let slice = data.get(start..end)?;
            let mut obj_lex = Lexer::new(slice, 0);
            if let Ok(parsed) = obj_lex.parse_object(&self.budget) {
                objects.entry(obj_num).or_insert(parsed);
            }
        }
        Some((CachedObjStm { objects }, extends))
    }

    /// Takes the object streams that could not be decoded.
    pub(crate) fn take_unreadable_objstms(&self) -> BTreeMap<u32, PdfError> {
        self.unreadable_objstms.take()
    }

    pub(crate) fn decode_text_string(&self, raw: &[u8]) -> String {
        let (text, bad) = decode_pdf_text_string_checked(raw);
        if bad {
            self.bad_utf16.set(true);
        }
        text
    }

    pub(crate) fn had_bad_utf16(&self) -> bool {
        self.bad_utf16.get()
    }

    /// Resolves `/Length`, `/Filter`, and `/DecodeParms` for a stream reference.
    pub(crate) fn stream_length(&self, stream: &PdfStreamRef) -> StreamLen {
        if stream.truncated {
            return StreamLen::Truncated(
                stream
                    .truncation_reason
                    .clone()
                    .unwrap_or_else(|| "truncated stream".to_owned()),
            );
        }
        let bytes = self.root.window();
        if let Some(len) = stream.body_len {
            return match stream.body_offset.checked_add(len) {
                Some(end) if end <= bytes.len() => StreamLen::Exact(len),
                _ => {
                    StreamLen::Truncated(format!("declared /Length {len} exceeds remaining input"))
                }
            };
        }
        if let Some(len_obj) = stream.dict.get(b"Length".as_slice()) {
            if let Some(len) = self.resolve(len_obj).and_then(|o| o.as_usize()) {
                return match stream.body_offset.checked_add(len) {
                    Some(end) if end <= bytes.len() => StreamLen::Exact(len),
                    _ => {
                        let avail = bytes.get(stream.body_offset..).map_or(0, <[u8]>::len);
                        StreamLen::Truncated(format!(
                            "indirect /Length {len} exceeds remaining {avail} bytes"
                        ))
                    }
                };
            }
        }
        if let Some(rest) = bytes.get(stream.body_offset..) {
            let found = memmem::find(rest, b"endstream");
            let scanned = found.unwrap_or(rest.len()) / SCANNED_BYTES_PER_UNIT;
            if !self.budget.charge_by(scanned) {
                return StreamLen::Truncated("PDF work budget exceeded".to_owned());
            }
            if let Some(rel) = found {
                let mut end = stream.body_offset.checked_add(rel).unwrap_or(bytes.len());
                if end > stream.body_offset && bytes.get(end.abs_diff(1)) == Some(&b'\n') {
                    end = end.abs_diff(1);
                    if end > stream.body_offset && bytes.get(end.abs_diff(1)) == Some(&b'\r') {
                        end = end.abs_diff(1);
                    }
                } else if end > stream.body_offset && bytes.get(end.abs_diff(1)) == Some(&b'\r') {
                    end = end.abs_diff(1);
                }
                return StreamLen::Exact(end.abs_diff(stream.body_offset));
            }
        }
        StreamLen::Truncated("missing endstream terminator".to_owned())
    }

    /// Resolves the filter pipeline of `stream`, following indirect `/Filter`
    /// and `/DecodeParms` references.
    pub(crate) fn stream_filters(&self, stream: &PdfStreamRef) -> Vec<FilterSpec> {
        extract_filter_pipeline(&self.resolved_filter_dict(stream))
    }

    /// The stream dictionary with indirect `/Filter` and `/DecodeParms` values
    /// (also inside their arrays) replaced by their targets.
    fn resolved_filter_dict(&self, stream: &PdfStreamRef) -> PdfDict {
        let mut dict = stream.dict.clone();
        for key in [b"Filter".as_slice(), b"DecodeParms".as_slice()] {
            let Some(value) = dict.get(key).and_then(|v| self.resolve(v)) else {
                continue;
            };
            let value = match value {
                PdfObj::Array(items) => PdfObj::Array(
                    items
                        .into_iter()
                        .map(|item| self.resolve(&item).unwrap_or(item))
                        .collect(),
                ),
                other => other,
            };
            dict.insert(key.to_vec(), value);
        }
        dict
    }

    /// Decrypts and decodes a PDF stream into a bounded [`View`] backed by the
    /// root input (zero-copy when raw and unencrypted) or the decode arena.
    pub(crate) fn decode_stream(
        &self,
        stream: &PdfStreamRef,
    ) -> Result<DecodedStream<'a>, PdfError> {
        let len = match self.stream_length(stream) {
            StreamLen::Exact(n) => n,
            StreamLen::Truncated(reason) => {
                return Err(PdfError::Codec(CodecError::Malformed(reason)));
            }
        };
        let end = stream
            .body_offset
            .checked_add(len)
            .ok_or_else(|| PdfError::Codec(CodecError::Malformed("stream span overflow".into())))?;
        let raw_view = relative_child(self.root, stream.body_offset, end).ok_or_else(|| {
            PdfError::Codec(CodecError::Malformed(
                "stream span lies outside input".into(),
            ))
        })?;
        let filters = self.stream_filters(stream);
        let filter_names: Vec<String> = filters.iter().map(|f| f.name.clone()).collect();
        let compressed = !filters.is_empty();

        let (source, decrypted) = match self.decryptor {
            Some(ref dec) => {
                let obj_id = stream.object_id.unwrap_or((0, 0));
                let dict = self.resolved_filter_dict(stream);
                let plain = dec
                    .decrypt_stream(obj_id, &dict, raw_view.window())
                    .map_err(|err| match err {
                        DecryptError::PasswordRequired => PdfError::PasswordRequired,
                        DecryptError::UnsupportedHandler(h) => PdfError::UnsupportedEncryption(h),
                        DecryptError::Malformed(m) => PdfError::Codec(CodecError::Malformed(m)),
                    })?;
                let is_clear = dict_has_name(&dict, b"Type", b"XRef")
                    || (!dec.encrypt_metadata() && dict_has_name(&dict, b"Type", b"Metadata"));
                (self.store_owned(&plain)?, !is_clear)
            }
            None => (raw_view, false),
        };

        let view = match apply_filters(self.ctx, source, &filters) {
            Ok(view) => view,
            Err(FilterError::Unsupported(name)) => {
                let label = if name.is_empty() {
                    filter_pipeline_label(&filters)
                } else {
                    name
                };
                return Err(PdfError::UnsupportedFilter { filter: label });
            }
            Err(FilterError::Codec(err)) => return Err(PdfError::Codec(err)),
        };
        Ok(DecodedStream {
            view,
            filters: filter_names,
            compressed,
            decrypted,
            stored_len: len,
        })
    }

    /// Probes the first `max_bytes` of a decoded stream (avoiding full decompression).
    pub(crate) fn probe_stream_prefix(
        &self,
        stream: &PdfStreamRef,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let len = match self.stream_length(stream) {
            StreamLen::Exact(n) => n,
            StreamLen::Truncated(_) => return None,
        };
        let end = stream.body_offset.checked_add(len)?;
        let raw_view = relative_child(self.root, stream.body_offset, end)?;
        let filters = self.stream_filters(stream);
        let obj_id = stream.object_id.unwrap_or((0, 0));

        let head = if let Some(ref dec) = self.decryptor {
            // For compressed streams probe slightly more bytes so zlib header + first block fit.
            let probe_in = if filters.is_empty() {
                max_bytes
            } else {
                max_bytes.checked_mul(4).unwrap_or(max_bytes).max(512)
            };
            dec.decrypt_stream_prefix(obj_id, &stream.dict, raw_view.window(), probe_in)?
        } else {
            let take = raw_view.window().len().min(max_bytes.max(512));
            raw_view.window().get(..take)?.to_vec()
        };

        if filters.is_empty() {
            return Some(head.get(..head.len().min(max_bytes))?.to_vec());
        }
        if filters.len() == 1
            && filters
                .first()
                .is_some_and(|f| matches!(f.name.as_str(), "FlateDecode" | "Fl"))
        {
            if !crate::filters::is_zlib_header(&head) {
                return None;
            }
            if self.decryptor.is_none() {
                return self
                    .ctx
                    .inflate_probe(raw_view, max_bytes, true)
                    .ok()
                    .flatten();
            }
            let view = self.store_owned(&head).ok()?;
            return self.ctx.inflate_probe(view, max_bytes, true).ok().flatten();
        }
        None
    }

    pub(crate) fn store_owned(&self, bytes: &[u8]) -> Result<View<'a>, CodecError> {
        let len = u64::try_from(bytes.len())
            .map_err(|_| CodecError::Malformed("decoded PDF stream length overflows u64".into()))?;
        let mut writer = self.ctx.begin_expand(ExpandSpec::Exact(len))?;
        writer.write(bytes)?;
        writer.finalize()
    }

    /// Walks `/Catalog /Pages` in document order and returns page metadata
    /// enriched with resolved `/PageLabels`.
    pub(crate) fn pages(&self) -> Vec<PdfPageInfo> {
        let Some((_, catalog)) = self.catalog() else {
            return Vec::new();
        };
        let label_ranges = self.parse_page_labels(&catalog);
        let Some(pages_ref) = catalog.get(b"Pages".as_slice()).and_then(PdfObj::as_ref) else {
            return Vec::new();
        };
        let mut pages = Vec::new();
        let mut visited = BTreeSet::new();
        self.walk_pages(pages_ref, &label_ranges, &mut visited, 0, &mut pages);
        pages
    }

    fn walk_pages(
        &self,
        node_ref: PdfObjId,
        label_ranges: &BTreeMap<usize, PageLabelRule>,
        visited: &mut BTreeSet<u32>,
        depth: usize,
        out: &mut Vec<PdfPageInfo>,
    ) {
        if out.len() >= MAX_PDF_PAGES
            || visited.len() >= MAX_TREE_NODES
            || !visited.insert(node_ref.0)
            || !self.budget.charge()
        {
            return;
        }
        if depth >= MAX_TREE_DEPTH {
            return;
        }
        let Some(node_obj) = self.get_object(node_ref.0) else {
            return;
        };
        let Some(dict) = node_obj.as_dict() else {
            return;
        };
        if dict_has_name(dict, b"Type", b"Pages") || dict.contains_key(b"Kids".as_slice()) {
            if let Some(PdfObj::Array(kids)) = self.resolve_dict_entry(dict, b"Kids") {
                let Some(next_depth) = depth.checked_add(1) else {
                    return;
                };
                for kid in kids {
                    if let Some(kid_ref) = kid.as_ref() {
                        self.walk_pages(kid_ref, label_ranges, visited, next_depth, out);
                    }
                }
            }
            return;
        }
        let index = out.len();
        let label = format_page_label(index, label_ranges);
        // Pages may share one title, and every page keeps its own copy.
        let title = self
            .resolve_dict_entry(dict, b"Title")
            .and_then(|o| o.as_str_bytes().map(<[u8]>::to_vec))
            .filter(|bytes| self.budget.charge_by(bytes.len()))
            .map(|bytes| self.decode_text_string(&bytes));
        let annots = dict.get(b"Annots".as_slice()).cloned();
        out.push(PdfPageInfo {
            index,
            object_id: node_ref,
            label,
            title,
            annots,
        });
    }

    /// The entries of a page's `/Annots` array, references or inline
    /// dictionaries, each charged to the work budget.
    pub(crate) fn page_annots(&self, page: &PdfPageInfo) -> Vec<PdfObj> {
        match page.annots.as_ref().and_then(|value| self.resolve(value)) {
            Some(PdfObj::Array(entries)) if self.budget.charge_by(entries.len()) => entries,
            _ => Vec::new(),
        }
    }

    fn parse_page_labels(&self, catalog: &PdfDict) -> BTreeMap<usize, PageLabelRule> {
        let mut out = BTreeMap::new();
        let Some(pl_obj) = self.resolve_dict_entry(catalog, b"PageLabels") else {
            return out;
        };
        let mut entries = Vec::new();
        let mut visited = BTreeSet::new();
        self.walk_number_tree(&pl_obj, &mut visited, 0, &mut entries);
        for (page_idx, val) in entries {
            if let Some(dict) = self.resolve(&val).and_then(|o| o.as_dict().cloned()) {
                let style = dict
                    .get(b"S".as_slice())
                    .and_then(PdfObj::as_name)
                    .map(<[u8]>::to_vec);
                let prefix = dict
                    .get(b"P".as_slice())
                    .and_then(PdfObj::as_str_bytes)
                    .map(|raw| self.decode_text_string(raw))
                    .unwrap_or_default();
                let start = dict
                    .get(b"St".as_slice())
                    .and_then(PdfObj::as_u32)
                    .unwrap_or(1);
                if let Ok(idx) = usize::try_from(page_idx) {
                    out.insert(
                        idx,
                        PageLabelRule {
                            style,
                            prefix,
                            start,
                        },
                    );
                }
            }
        }
        out
    }

    /// Recursively collects `(key_bytes, value_obj)` entries from a PDF name tree.
    pub(crate) fn walk_name_tree(&self, root: &PdfObj) -> Vec<(String, PdfObj)> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        self.walk_name_tree_inner(root, &mut visited, 0, &mut out);
        out
    }

    fn walk_name_tree_inner(
        &self,
        node: &PdfObj,
        visited: &mut BTreeSet<u32>,
        depth: usize,
        out: &mut Vec<(String, PdfObj)>,
    ) {
        if out.len() >= MAX_TREE_NODES || !self.budget.charge() {
            return;
        }
        if depth >= MAX_TREE_DEPTH {
            return;
        }
        if let PdfObj::Ref(id) = node {
            if !visited.insert(id.0) {
                return;
            }
        }
        let Some(resolved) = self.resolve(node) else {
            return;
        };
        let Some(dict) = resolved.as_dict() else {
            return;
        };
        if let Some(PdfObj::Array(names)) = self.resolve_dict_entry(dict, b"Names") {
            for [key_obj, val_obj] in names.as_chunks::<2>().0 {
                if out.len() >= MAX_TREE_NODES {
                    break;
                }
                let key = key_obj
                    .as_str_bytes()
                    .map(|raw| self.decode_text_string(raw))
                    .unwrap_or_default();
                out.push((key, val_obj.clone()));
            }
        }
        if let Some(PdfObj::Array(kids)) = self.resolve_dict_entry(dict, b"Kids") {
            let Some(next_depth) = depth.checked_add(1) else {
                return;
            };
            for kid in kids {
                self.walk_name_tree_inner(&kid, visited, next_depth, out);
            }
        }
    }

    fn walk_number_tree(
        &self,
        node: &PdfObj,
        visited: &mut BTreeSet<u32>,
        depth: usize,
        out: &mut Vec<(i64, PdfObj)>,
    ) {
        if out.len() >= MAX_TREE_NODES || !self.budget.charge() {
            return;
        }
        if depth >= MAX_TREE_DEPTH {
            return;
        }
        if let PdfObj::Ref(id) = node {
            if !visited.insert(id.0) {
                return;
            }
        }
        let Some(resolved) = self.resolve(node) else {
            return;
        };
        let Some(dict) = resolved.as_dict() else {
            return;
        };
        if let Some(PdfObj::Array(nums)) = self.resolve_dict_entry(dict, b"Nums") {
            for [key_obj, val_obj] in nums.as_chunks::<2>().0 {
                if let Some(k) = key_obj.as_int() {
                    out.push((k, val_obj.clone()));
                }
            }
        }
        if let Some(PdfObj::Array(kids)) = self.resolve_dict_entry(dict, b"Kids") {
            let Some(next_depth) = depth.checked_add(1) else {
                return;
            };
            for kid in kids {
                self.walk_number_tree(&kid, visited, next_depth, out);
            }
        }
    }
}

/// Resolved stream length state.
pub(crate) enum StreamLen {
    Exact(usize),
    Truncated(String),
}

struct PageLabelRule {
    style: Option<Vec<u8>>,
    prefix: String,
    start: u32,
}

fn format_page_label(page_idx: usize, rules: &BTreeMap<usize, PageLabelRule>) -> String {
    let Some((&rule_start, rule)) = rules.range(..=page_idx).next_back() else {
        return page_idx
            .checked_add(1)
            .map_or_else(|| "1".to_owned(), |n| n.to_string());
    };
    let delta = u32::try_from(page_idx.abs_diff(rule_start)).unwrap_or(0);
    let num = rule.start.checked_add(delta).unwrap_or(rule.start);
    let suffix = match rule.style.as_deref() {
        Some(b"D") => num.to_string(),
        Some(b"R") => to_roman(num, true),
        Some(b"r") => to_roman(num, false),
        Some(b"A") => to_alpha(num, true),
        Some(b"a") => to_alpha(num, false),
        _ => String::new(),
    };
    format!("{}{suffix}", rule.prefix)
}

fn to_roman(mut num: u32, upper: bool) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if num == 0 || num > 3_999 {
        return num.to_string();
    }
    let mut out = String::new();
    for &(val, sym) in &TABLE {
        while num >= val {
            out.push_str(sym);
            num = num.abs_diff(val);
        }
    }
    if upper {
        out
    } else {
        out.to_ascii_lowercase()
    }
}

fn to_alpha(num: u32, upper: bool) -> String {
    if num == 0 {
        return String::new();
    }
    let idx = num.abs_diff(1);
    let letter = u8::try_from(idx % 26)
        .ok()
        .and_then(|off| off.checked_add(if upper { b'A' } else { b'a' }))
        .map_or('A', char::from);
    let repeat = usize::try_from((idx / 26).checked_add(1).unwrap_or(1))
        .unwrap_or(1)
        .min(64);
    let mut out = String::new();
    for _ in 0..repeat {
        out.push(letter);
    }
    out
}

fn decrypt_obj_strings(dec: &Decryptor, obj_id: PdfObjId, obj: &mut PdfObj) {
    match obj {
        PdfObj::Str(bytes) => {
            if let Ok(plain) = dec.decrypt_string(obj_id, bytes) {
                *bytes = plain;
            }
        }
        PdfObj::Array(items) => {
            for item in items {
                decrypt_obj_strings(dec, obj_id, item);
            }
        }
        PdfObj::Dict(dict) => {
            for val in dict.values_mut() {
                decrypt_obj_strings(dec, obj_id, val);
            }
        }
        PdfObj::Stream(stream_ref) => {
            for val in stream_ref.dict.values_mut() {
                decrypt_obj_strings(dec, obj_id, val);
            }
        }
        PdfObj::Null
        | PdfObj::Bool(_)
        | PdfObj::Int(_)
        | PdfObj::Real(_)
        | PdfObj::Name(_)
        | PdfObj::Ref(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{format_page_label, parse_pdf_header, PageLabelRule};
    use std::collections::BTreeMap;

    #[test]
    fn parses_header_with_optional_bom_and_whitespace() {
        let h = parse_pdf_header(b"\xef\xbb\xbf  %PDF-1.7\n").unwrap();
        assert_eq!(h.version, "1.7");
        assert_eq!(h.header_offset, 5);
        assert!(parse_pdf_header(b"PRC\x00%PDF-1.7").is_none());
    }

    #[test]
    fn formats_page_labels_for_roman_decimal_and_alpha_ranges() {
        let mut rules = BTreeMap::new();
        rules.insert(
            0,
            PageLabelRule {
                style: Some(b"r".to_vec()),
                prefix: String::new(),
                start: 1,
            },
        );
        rules.insert(
            2,
            PageLabelRule {
                style: Some(b"D".to_vec()),
                prefix: "A-".to_owned(),
                start: 10,
            },
        );
        rules.insert(
            4,
            PageLabelRule {
                style: Some(b"A".to_vec()),
                prefix: String::new(),
                start: 2,
            },
        );
        assert_eq!(format_page_label(0, &rules), "i");
        assert_eq!(format_page_label(1, &rules), "ii");
        assert_eq!(format_page_label(2, &rules), "A-10");
        assert_eq!(format_page_label(3, &rules), "A-11");
        assert_eq!(format_page_label(4, &rules), "B");
    }
}
