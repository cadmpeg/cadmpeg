// SPDX-License-Identifier: Apache-2.0
//! Component instances of an assembly document without a component instance
//! tree, read from its configuration stream (`docs/formats/sldprt.md` §11.9).
//!
//! The `moAssembly_c` stream lists the paths of the documents that the
//! assembly uses and writes one `moReference_c` object per component, with the
//! instance name, the placement and the configuration name. The configuration
//! manager `Contents/CMgr` names each instance again and holds its state.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use crate::framed_string::{text_at, text_range, MARKER};
use crate::loss::{named, SldprtLossCode};

use super::native::{
    document_stem, NativeAssembly, NativeDefinition, NativePlacement, NativePrototype,
};
use super::{EPS_PLACEMENT_SIMILARITY, METRES_TO_MILLIMETRES};

pub(super) const MANAGER_SECTION: &str = "Contents/CMgr";
const ASSEMBLY_CLASS: &[u8] = b"moAssembly_c";
const REFERENCE_CLASS: &[u8] = b"moReference_c";
/// The class declaration that opens the stream: tag, schema and name length.
const ASSEMBLY_CLASS_AT: usize = 6;
const ROOT_MODEL: &str = "root";
/// The longest name or path that is read, in UTF-16 code units.
const LONGEST_TEXT: usize = 1024;
/// How often a definition of an external document holds the document path: in
/// the document, in the source name, and in the identity, which writes a byte
/// as up to three.
const PATH_COPIES: usize = 5;

const NODE_HEAD: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 0x40];
const NODE_ID: usize = 8;
/// From the end of the instance name to the comment, by layout.
const NODE_COMMENTS: [usize; 2] = [71, 67];
/// What precedes the rotation flag, and its distance from the comment.
const PLACEMENT_HEADS: [(usize, &[u8]); 3] = [
    (54, &[2, 0, 1]),
    (54, &[0, 0, 1]),
    (42, &[0xff, 0xff, 0xff, 0xff, 1]),
];
/// Whether ten f64 follow the placement.
const BOX_FLAGS: [([u8; 2], usize); 2] = [([0, 0], 0), ([0, 1], 80)];
const LONG_REFERENCE: [u8; 2] = [0xff, 0x7f];

const EMPTY_STRING: [u8; 4] = [0xff, 0xfe, 0xff, 0];
const MANAGED_COMMENTS: [usize; 2] = [10, 8];
const MANAGED_TAIL: [u8; 4] = [0xff; 4];
const STATE_WORDS: usize = 10;
const STATE_END: [u32; 4] = [0, 6, 1, 0];
/// What precedes the state words: the high byte of a class reference, or the
/// end of a class declaration.
const STATE_HEADS: [&[u8]; 2] = [&[0x80], b"moConfig_c"];

/// Whether a configuration stream is the stream of an assembly document.
pub(super) fn is_assembly_stream(payload: &[u8]) -> bool {
    payload
        .get(ASSEMBLY_CLASS_AT..)
        .is_some_and(|rest| rest.starts_with(ASSEMBLY_CLASS))
}

struct Component {
    id: u32,
    name: String,
    configuration: String,
    placement: Option<Transform>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    visible: bool,
    suppressed: bool,
}

/// Reads the components of `payload`, the only configuration stream of the
/// document. `None` when the stream does not have the layout.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    manager: Option<&[u8]>,
) -> Result<Option<NativeAssembly>, CodecError> {
    let Some(manager) = manager else {
        return Ok(None);
    };
    let states = states(ctx, manager)?;
    let own = documents(ctx, manager)?.into_iter().next();
    let Some(root) =
        NativeDefinition::tree_model(ROOT_MODEL, own.as_deref().and_then(document_stem))
    else {
        return Ok(None);
    };
    let owner = root.id().clone();
    let mut native = NativeAssembly::default();
    native.push_definition(root.into_root());
    let Some(first) = find(payload, REFERENCE_CLASS) else {
        return Ok(states.is_empty().then_some(native));
    };
    let components = components(ctx, payload, first + REFERENCE_CLASS.len())?;
    if components.is_empty() {
        return Ok(None);
    }
    let mut listed = BTreeMap::<String, BTreeSet<Arc<str>>>::new();
    let paths = documents(ctx, payload.get(..first).unwrap_or_default())?;
    let located = paths
        .iter()
        .filter_map(|path| Some(path.rsplit_once(['\\', '/'])?.1.to_lowercase()))
        .collect::<BTreeSet<_>>();
    for path in paths {
        // The bare file name of a document that is also listed with its folder.
        if located.contains(&path.to_lowercase()) {
            continue;
        }
        // An assembly does not contain itself.
        if own
            .as_ref()
            .is_some_and(|own| own.eq_ignore_ascii_case(&path))
        {
            continue;
        }
        if let Some(stem) = document_stem(&path) {
            let paths = listed.entry(stem.to_lowercase()).or_default();
            if !paths.contains(path.as_str()) {
                paths.insert(path.into());
            }
        }
    }
    let read = components
        .iter()
        .map(|component| component.name.as_str())
        .collect::<BTreeSet<_>>();
    let mut unplaced = states
        .keys()
        .filter(|name| !read.contains(name.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let mut stateless = Vec::new();
    let mut external = BTreeMap::<Arc<str>, BTreeSet<String>>::new();
    let mut claimed = BTreeSet::new();
    let mut occurrences = 0_usize;
    for (ordinal, component) in components.into_iter().enumerate() {
        ctx.charge_entities(1, "project SolidWorks listed component")?;
        let document = component
            .name
            .rsplit_once('-')
            .and_then(|(stem, _)| listed.get(&stem.to_lowercase()))
            .and_then(|paths| {
                let mut paths = paths.iter();
                paths.next().filter(|_| paths.next().is_none())
            });
        let instance = NativePlacement::tree_occurrence_id(&component.id.to_string())
            .filter(|_| claimed.insert(component.id));
        let (Some(document), Some(placement), Some(instance)) =
            (document, component.placement, instance)
        else {
            unplaced.push(component.name);
            continue;
        };
        let state = states.get(&component.name).copied().flatten();
        if state.is_none() {
            stateless.push(component.name.clone());
        }
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("SolidWorks component ordinal exceeds u32"))?;
        occurrences += 1;
        if !external
            .get(document)
            .is_some_and(|known| known.contains(&component.configuration))
        {
            ctx.charge_entities(1, "define SolidWorks listed document")?;
            ctx.retain_bytes(
                u64_from_index(document.len() * PATH_COPIES + component.configuration.len()),
                "define SolidWorks listed document",
            )?;
            external
                .entry(document.clone())
                .or_default()
                .insert(component.configuration.clone());
        }
        native.push_placement(
            NativePlacement::tree_child(
                instance,
                NativePrototype::external(document.clone(), Some(&component.configuration)),
                owner.clone(),
            )
            .placed(
                ordinal,
                placement,
                component.name,
                state.map(|state| state.visible),
            )
            .with_suppression(state.map(|state| state.suppressed)),
        );
    }
    if occurrences > 0 {
        native.push_loss(SldprtLossCode::AssemblyComponentsExternal.note(format!(
            "{occurrences} component occurrence(s) reference {} external document(s). The \
             referenced documents are not opened.",
            external.len()
        )));
    }
    if !unplaced.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
            "{} listed component(s) have no readable placement, document or identity and are \
             omitted: {}.",
            unplaced.len(),
            named(&unplaced)
        )));
    }
    if !stateless.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyComponentStateUnread.note(format!(
            "The configuration manager does not give a readable state of {} component(s), which \
             can be hidden or suppressed: {}.",
            stateless.len(),
            named(&stateless)
        )));
    }
    Ok(Some(native))
}

/// The framed string at `at` and its end. Its bytes are charged before they
/// are decoded, so that bytes that are no text cost the same as text.
fn text(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let Some(range) = text_range(payload, at).filter(|range| range.len() / 2 <= LONGEST_TEXT)
    else {
        return Ok(None);
    };
    ctx.retain_bytes(
        u64_from_index(range.len()),
        "read SolidWorks component string",
    )?;
    Ok(text_at(payload, at))
}

/// The framed strings of `payload` from `at` on, with their offsets and ends.
/// The scan goes on behind a string that it has read.
pub(super) struct Strings<'a> {
    ctx: &'a DecodeContext<'a>,
    payload: &'a [u8],
    at: usize,
}

impl Iterator for Strings<'_> {
    type Item = Result<(usize, String, usize), CodecError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let at = self.at + find(self.payload.get(self.at..)?, &MARKER)?;
            match text(self.ctx, self.payload, at) {
                Ok(Some((text, end))) => {
                    self.at = end;
                    return Some(Ok((at, text, end)));
                }
                Ok(None) => self.at = at + 1,
                Err(error) => {
                    self.at = self.payload.len();
                    return Some(Err(error));
                }
            }
        }
    }
}

pub(super) fn strings<'a>(ctx: &'a DecodeContext<'a>, payload: &'a [u8], at: usize) -> Strings<'a> {
    Strings { ctx, payload, at }
}

fn documents(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Vec<String>, CodecError> {
    let mut paths = Vec::new();
    for string in strings(ctx, payload, 0) {
        let (_, text, _) = string?;
        let extension = text.rsplit_once('.').map(|(_, extension)| extension);
        if extension.is_some_and(|extension| {
            extension.eq_ignore_ascii_case("sldprt") || extension.eq_ignore_ascii_case("sldasm")
        }) {
            paths.push(text);
        }
    }
    Ok(paths)
}

/// Whether `name` is `<document stem>-<instance number>`.
fn is_instance_name(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(stem, number)| {
        !stem.is_empty() && !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn has(payload: &[u8], at: usize, bytes: &[u8]) -> bool {
    payload
        .get(at..)
        .is_some_and(|rest| rest.starts_with(bytes))
}

fn components(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    start: usize,
) -> Result<Vec<Component>, CodecError> {
    let mut found = Vec::new();
    for string in strings(ctx, payload, start) {
        let (_, name, end) = string?;
        if !is_instance_name(&name) || !has(payload, end, &NODE_HEAD) {
            continue;
        }
        let Some(id) = View::u32_le_at(payload, end + NODE_ID) else {
            continue;
        };
        let mut comment = None;
        for distance in NODE_COMMENTS {
            if comment.is_none() {
                comment = text(ctx, payload, end + distance)?.map(|(_, end)| end);
            }
        }
        let Some(comment) = comment else {
            continue;
        };
        let mut headed = false;
        let mut placed = None;
        for (distance, head) in PLACEMENT_HEADS {
            if placed.is_none() && has(payload, comment + distance, head) {
                headed = true;
                placed = placed_configuration(ctx, payload, comment + distance + head.len())?;
            }
        }
        if !headed {
            continue;
        }
        ctx.charge_entities(1, "read SolidWorks listed component")?;
        let (placement, configuration) = placed.unzip();
        found.push(Component {
            id,
            name,
            placement,
            configuration: configuration.unwrap_or_default(),
        });
    }
    Ok(found)
}

/// The placement at `at` and the configuration name behind it. Without the name
/// the placement is not the one of the layout.
fn placed_configuration(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<(Transform, String)>, CodecError> {
    let Some((Some(placement), after)) = placement(payload, at) else {
        return Ok(None);
    };
    let Some((flag, extent)) = BOX_FLAGS
        .into_iter()
        .find(|(flag, _)| has(payload, after, flag))
    else {
        return Ok(None);
    };
    let reference = after + flag.len() + extent;
    let reference_end = reference
        + if has(payload, reference, &LONG_REFERENCE) {
            6
        } else {
            2
        };
    Ok(text(ctx, payload, reference_end + 8)?.map(|(name, _)| (placement, name)))
}

/// A rotation flag, the rotation of the row-vector matrix when it is set, the
/// translation in metres and the scale `1`.
fn placement(payload: &[u8], at: usize) -> Option<(Option<Transform>, usize)> {
    let mut view = View::over_retained(payload);
    view.seek(at + 1)?;
    let mut rotation = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    match payload.get(at)? {
        0 => {}
        1 => {
            for value in &mut rotation {
                *value = view.f64_le()?;
            }
        }
        _ => return None,
    }
    let translation = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
    let scale = view.f64_le()?;
    let mut rows = [[0.0_f64; 4]; 3];
    for (i, row) in rows.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().take(3).enumerate() {
            *cell = rotation[j * 3 + i];
        }
        row[3] = translation[i] * METRES_TO_MILLIMETRES;
    }
    let one = scale.to_bits() == 1.0_f64.to_bits();
    let placed = Transform::affine(rows)
        .filter(|_| one)
        .and_then(|transform| transform.component_placement(EPS_PLACEMENT_SIMILARITY));
    Some((placed, view.position()))
}

/// The state of every component that the configuration manager names, `None`
/// where its state words have no established reading. The words of a component
/// precede its name.
fn states(
    ctx: &DecodeContext<'_>,
    manager: &[u8],
) -> Result<BTreeMap<String, Option<State>>, CodecError> {
    let mut states = BTreeMap::new();
    let mut words = None;
    for string in strings(ctx, manager, 0) {
        let (at, name, end) = string?;
        if let Some(found) = state_words(manager, at) {
            words = Some(found);
        }
        let managed = MANAGED_COMMENTS.iter().any(|distance| {
            has(manager, end + distance, &EMPTY_STRING)
                && has(manager, end + distance + EMPTY_STRING.len(), &MANAGED_TAIL)
        });
        if !is_instance_name(&name) || !managed {
            continue;
        }
        ctx.charge_entities(1, "read SolidWorks component state")?;
        let state = words.take().and_then(state);
        states
            .entry(name)
            // Two different states of one name do not tell which one counts.
            .and_modify(|kept: &mut Option<State>| *kept = kept.filter(|kept| Some(*kept) == state))
            .or_insert(state);
    }
    ctx.charge_entities(
        u64_from_index(states.len()),
        "keep SolidWorks component states",
    )?;
    Ok(states)
}

fn state_words(manager: &[u8], end: usize) -> Option<[u32; STATE_WORDS]> {
    let start = end.checked_sub(STATE_WORDS * 4)?;
    let before = manager.get(..start)?;
    if !STATE_HEADS.iter().any(|head| before.ends_with(head)) {
        return None;
    }
    let mut words = [0; STATE_WORDS];
    for (index, word) in words.iter_mut().enumerate() {
        *word = View::u32_le_at(manager, start + index * 4)?;
    }
    (words[STATE_WORDS - STATE_END.len()..] == STATE_END).then_some(words)
}

fn state(words: [u32; STATE_WORDS]) -> Option<State> {
    let visible = match (words[0], words[2]) {
        (2, 1) => true,
        (1, 0) => false,
        _ => return None,
    };
    let suppressed = match (words[4], words[5]) {
        (0, 0) | (2, 1) => true,
        (1 | 2, 0) => false,
        _ => return None,
    };
    Some(State {
        // A suppressed component is not shown, whatever its own visibility.
        visible: visible && !suppressed,
        suppressed,
    })
}
