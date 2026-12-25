// SPDX-License-Identifier: Apache-2.0
//! `()`-returning wrappers over internal parsers for the `cadmpeg-fuzz` targets,
//! and the host profile the shared XT wrappers take.
//!
//! Each wrapper feeds arbitrary bytes to one internal parser and discards the
//! result. The contract is that no input may panic.

#![doc(hidden)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Desktop salvage ceilings for fuzz wrappers.
///
/// `DecodePolicy::service()` tightens collection and entity limits 8–16× and
/// would silently shrink coverage. Wrappers must not copy that profile.
fn fuzz_policy() -> DecodePolicy {
    DecodePolicy::default()
}

/// The NX fixed-record layout the shared XT fuzz entry points take.
///
/// The fuzz crate reads no NX layout constants of its own.
pub fn xt_layout() -> &'static dyn cadmpeg_parasolid::xt::record::FixedLayout {
    static LAYOUT: cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout =
        cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    &LAYOUT
}

/// The shared stream kind NX classifies these bytes as.
pub fn xt_kind(data: &[u8]) -> cadmpeg_parasolid::xt::XtKind {
    crate::parasolid::classify(data).xt_kind()
}

/// Exercise the NX deltas walker.
pub fn deltas(data: &[u8]) {
    drop(cadmpeg_parasolid::records::DeltasRecords::read(data));
}

/// Exercise NX object-model indexed section framing.
pub fn om(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let _ = (
        crate::om_tokens::ROOT_MARKER,
        crate::om_tokens::HOST_GLOBALS,
        crate::om_tokens::CLASS_NAME_PREFIX,
        crate::om_tokens::NUMBER_PREFIX,
        // `unit_for` reads text. Bytes that state no text are the refusal this
        // wrapper passes through: the lookup does not run for them and nothing
        // stands in for the text they do not state. The walkers below still
        // see the whole input.
        std::str::from_utf8(data)
            .ok()
            .map(crate::om_tokens::unit_for),
    );
    let mut at = 0;
    while let Some(token) = crate::om::compact::NullableCompactIndex::read(data, at) {
        at += token.raw().len();
    }
    let budget =
        cadmpeg_core::decode::WorkBudget::new(crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK);
    for section in crate::om::indexed_sections(data, &budget) {
        drop(section.numeric_expressions());
    }
    for section in crate::om::sections(data)? {
        drop(section.operation_body_references());
    }
    Ok(())
}

/// Exercise NX Parasolid stream extraction.
pub fn parasolid(data: &[u8]) {
    let arena = DecodeArena::new();
    let Ok((ctx, root)) = DecodeContext::from_root_bytes(data, &arena, &fuzz_policy()) else {
        return;
    };
    let Ok(container) = crate::container::scan_bytes(data.to_vec()) else {
        return;
    };
    if let Ok(streams) = crate::parasolid::extract_streams(&ctx, root, &container) {
        for stream in streams {
            let _ = stream.consumed;
        }
    }
}
