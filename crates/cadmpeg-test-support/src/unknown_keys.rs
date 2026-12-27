// SPDX-License-Identifier: Apache-2.0
//! One unknown key, inserted into every non-native object of a document.
//!
//! A document-reachable type states the keys it owns. This sweep proves that
//! by reading each object through its document route. Objects with the same
//! keys can use different readers selected by an enclosing variant.
//!
//! The codec-private `/native` subtree is free-form by design and is skipped.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use cadmpeg_core::serde_erase::from_json_value;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

/// The key inserted into every swept shape.
pub const UNKNOWN_KEY: &str = "zz_bogus";

pub(crate) fn probe_values() -> [Value; 7] {
    [
        Value::Null,
        Value::from(1),
        Value::from(1.5),
        Value::from("zz"),
        Value::Bool(true),
        Value::Object(Map::new()),
        Value::Array(Vec::new()),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Step {
    Key(String),
    Index(usize),
}

/// What one sweep of a document found.
pub struct SweptShapes {
    /// The normalised path of every distinct shape that accepts
    /// [`UNKNOWN_KEY`].
    pub accepting: BTreeSet<String>,
    /// The number of objects swept.
    pub swept: usize,
    /// The number of shapes probed in the full document because neither
    /// their array element nor their top-level member reads back on its own.
    pub fallbacks: usize,
}

/// Every distinct shape of `ir` that accepts [`UNKNOWN_KEY`].
///
/// `ir` is a serialized `CadIr`. A document that does not read back at all
/// yields the serde error, which the caller accounts for; it is never a silent
/// skip.
///
/// Each object is probed in a graft: an empty document carrying only the path
/// that reaches the shape, with the array element the shape sits in as the one
/// element of its array. Unknown-key refusal is a property of the node's
/// `Deserialize` implementation. The graft preserves the complete containing
/// array element, including its enclosing tags. A graft that does not read
/// back on its own states an element its document checks against other
/// records. That shape is probed in the graft of its whole top-level member,
/// and in the full document when that graft does not read back either.
///
/// A document text with the key at one path always reads the same way. Each
/// such pair is read once in this process, so a graft that two documents
/// share is probed for the first document only. Sweeps on several threads share
/// the outcomes; none of them waits while another one reads.
///
/// # Errors
///
/// Returns the serde error when `ir` does not read back as a `CadIr`.
pub fn accepting_shapes(ir: &Value) -> Result<SweptShapes, serde_json::Error> {
    from_json_value::<CadIr>(ir)?;
    let empty = cadmpeg_ir::hash::finite_json::to_json_value(&CadIr::empty())?;
    sweep(
        ir,
        &empty,
        |document| from_json_value::<CadIr>(document).map(drop),
        &PROBED,
    )
}

static PROBED: LazyLock<Mutex<Probed>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Probed {
    unread: HashSet<String>,
    read: HashMap<String, HashMap<Vec<Step>, bool>>,
}

fn outcomes(probed: &Mutex<Probed>) -> MutexGuard<'_, Probed> {
    probed.lock().unwrap_or_else(PoisonError::into_inner)
}

fn reads_back(probed: &Mutex<Probed>, text: &str, read: impl FnOnce() -> bool) -> bool {
    {
        let known = outcomes(probed);
        if known.read.contains_key(text) {
            return true;
        }
        if known.unread.contains(text) {
            return false;
        }
    }
    let reads = read();
    let mut known = outcomes(probed);
    if reads {
        known.read.entry(text.to_owned()).or_default();
    } else {
        known.unread.insert(text.to_owned());
    }
    reads
}

fn sweep(
    ir: &Value,
    empty: &Value,
    read: impl Fn(&Value) -> Result<(), serde_json::Error>,
    probed: &Mutex<Probed>,
) -> Result<SweptShapes, serde_json::Error> {
    let mut shapes = Vec::new();
    collect_shapes(ir, &mut Vec::new(), &mut shapes);
    let mut origins = BTreeMap::<&[Step], Vec<&[Step]>>::new();
    for path in shapes.iter().map(Vec::as_slice) {
        origins.entry(origin(path)).or_default().push(path);
    }
    let mut accepting = BTreeSet::new();
    let mut fallbacks = 0;
    let mut shared = SharedDocuments::default();
    for paths in origins.values() {
        let lifted = lift(ir, empty, paths[0], &read, probed, &mut shared);
        if lifted.whole {
            fallbacks += paths.len();
        }
        let known = outcomes(probed)
            .read
            .get(&lifted.text)
            .cloned()
            .unwrap_or_default();
        let mut found = Vec::new();
        let mut document = None;
        for path in paths {
            let probe_path = if lifted.rebased {
                rebase(path)
            } else {
                path.to_vec()
            };
            let accepted = if let Some(accepted) = known.get(&probe_path) {
                *accepted
            } else {
                let document = document.get_or_insert_with(|| lifted.document.clone());
                let accepted = accepts_key(document, &probe_path, &read)?;
                found.push((probe_path, accepted));
                accepted
            };
            if accepted {
                accepting.insert(normalise(path));
            }
        }
        outcomes(probed)
            .read
            .entry(lifted.text.clone())
            .or_default()
            .extend(found);
    }
    Ok(SweptShapes {
        accepting,
        swept: shapes.len(),
        fallbacks,
    })
}

pub(crate) fn origin(path: &[Step]) -> &[Step] {
    let end = path
        .iter()
        .position(|step| matches!(step, Step::Index(_)))
        .map_or(1, |depth| depth + 1);
    &path[..end.min(path.len())]
}

pub(crate) fn rebase(path: &[Step]) -> Vec<Step> {
    let mut path = path.to_vec();
    if let Some(step) = path.iter_mut().find(|step| matches!(step, Step::Index(_))) {
        *step = Step::Index(0);
    }
    path
}

struct Lifted {
    document: Value,
    text: String,
    rebased: bool,
    whole: bool,
}

#[derive(Default)]
struct SharedDocuments<'a> {
    members: HashMap<&'a Step, Option<Rc<Lifted>>>,
    whole: Option<Rc<Lifted>>,
}

fn lift<'a>(
    ir: &Value,
    empty: &Value,
    path: &'a [Step],
    read: &impl Fn(&Value) -> Result<(), serde_json::Error>,
    probed: &Mutex<Probed>,
    shared: &mut SharedDocuments<'a>,
) -> Rc<Lifted> {
    let read_back = |document: Value, rebased| {
        let text = document.to_string();
        reads_back(probed, &text, || read(&document).is_ok()).then(|| {
            Rc::new(Lifted {
                document,
                text,
                rebased,
                whole: false,
            })
        })
    };
    let in_element = path.is_empty() || path.iter().any(|step| matches!(step, Step::Index(_)));
    let element = in_element
        .then(|| grafted_document(ir, empty, path))
        .flatten()
        .and_then(|(graft, _)| read_back(graft, true));
    element
        .or_else(|| {
            shared
                .members
                .entry(path.first()?)
                .or_insert_with(|| read_back(member_graft(ir, empty, path)?, false))
                .clone()
        })
        .unwrap_or_else(|| {
            Rc::clone(shared.whole.get_or_insert_with(|| {
                Rc::new(Lifted {
                    document: ir.clone(),
                    text: ir.to_string(),
                    rebased: false,
                    whole: true,
                })
            }))
        })
}

/// Whether the object at `path` accepts a key it does not declare.
///
/// A refusal that names the key was made before the value was read, so it holds
/// for a value of every kind. Another error can come from the kind of the
/// value, and the next kind is read. `document` is left as it was.
fn accepts_key(
    document: &mut Value,
    path: &[Step],
    read: &impl Fn(&Value) -> Result<(), serde_json::Error>,
) -> Result<bool, serde_json::Error> {
    let key = probe_key(object_at_mut(document, path)?);
    let refusal = format!("unknown field `{key}`");
    let mut accepted = false;
    for value in probe_values() {
        object_at_mut(document, path)?.insert(key.clone(), value);
        match read(document) {
            Ok(()) => accepted = true,
            Err(error) if error.to_string().starts_with(&refusal) => {}
            Err(_) => continue,
        }
        break;
    }
    object_at_mut(document, path)?.remove(&key);
    Ok(accepted)
}

/// Return a sentinel key that is absent from the object being probed.
///
/// Source maps may legally contain the default sentinel as an ordinary key.
/// Choosing a stable suffix in that case keeps the existing member intact and
/// still inserts a key the surrounding typed object does not declare.
pub(crate) fn probe_key(fields: &Map<String, Value>) -> String {
    let mut candidate = UNKNOWN_KEY.to_owned();
    while fields.contains_key(&candidate) {
        candidate.push('_');
    }
    candidate
}

pub(crate) fn grafted_document(
    ir: &Value,
    empty: &Value,
    path: &[Step],
) -> Option<(Value, Vec<Step>)> {
    if path.is_empty() {
        return Some((ir.clone(), Vec::new()));
    }
    match path.iter().position(|step| matches!(step, Step::Index(_))) {
        Some(depth) => {
            let element = value_at(ir, &path[..=depth])?;
            let mut graft = empty.clone();
            set_member(
                &mut graft,
                &path[..depth],
                Value::Array(vec![element.clone()]),
            )?;
            let mut probe_path = path.to_vec();
            let step = probe_path.get_mut(depth)?;
            *step = Step::Index(0);
            Some((graft, probe_path))
        }
        None => member_graft(ir, empty, path).map(|graft| (graft, path.to_vec())),
    }
}

pub(crate) fn member_graft(ir: &Value, empty: &Value, path: &[Step]) -> Option<Value> {
    let member = path.get(..1)?;
    let mut graft = empty.clone();
    set_member(&mut graft, member, value_at(ir, member)?.clone())?;
    Some(graft)
}

pub(crate) fn value_at<'v>(value: &'v Value, path: &[Step]) -> Option<&'v Value> {
    let mut node = value;
    for step in path {
        node = match (step, node) {
            (Step::Key(key), Value::Object(fields)) => fields.get(key)?,
            (Step::Index(index), Value::Array(items)) => items.get(*index)?,
            _ => return None,
        };
    }
    Some(node)
}

pub(crate) fn value_at_mut<'v>(value: &'v mut Value, path: &[Step]) -> Option<&'v mut Value> {
    let mut node = value;
    for step in path {
        node = match (step, node) {
            (Step::Key(key), Value::Object(fields)) => fields.get_mut(key)?,
            (Step::Index(index), Value::Array(items)) => items.get_mut(*index)?,
            _ => return None,
        };
    }
    Some(node)
}

fn set_member(document: &mut Value, path: &[Step], value: Value) -> Option<()> {
    let (Step::Key(member), parents) = path.split_last()? else {
        return None;
    };
    let mut node = document;
    for step in parents {
        let Step::Key(key) = step else {
            return None;
        };
        node = node
            .as_object_mut()?
            .entry(key.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    node.as_object_mut()?.insert(member.clone(), value);
    Some(())
}

fn collect_shapes(value: &Value, path: &mut Vec<Step>, found: &mut Vec<Vec<Step>>) {
    match value {
        Value::Object(fields) => {
            if matches!(path.first(), Some(Step::Key(key)) if key == "native") {
                return;
            }
            found.push(path.clone());
            for (key, field) in fields {
                path.push(Step::Key(key.clone()));
                collect_shapes(field, path, found);
                path.pop();
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(Step::Index(index));
                collect_shapes(item, path, found);
                path.pop();
            }
        }
        _ => {}
    }
}

pub(crate) fn normalise(path: &[Step]) -> String {
    let mut text = String::new();
    for step in path {
        text.push('/');
        match step {
            Step::Key(key) if is_entity_id(key) => text.push_str("{id}"),
            Step::Key(key) => text.push_str(&key.replace('~', "~0").replace('/', "~1")),
            Step::Index(_) => text.push('#'),
        }
    }
    text
}

fn is_entity_id(key: &str) -> bool {
    key.split_once('#').is_some_and(|(head, tail)| {
        !tail.is_empty() && head.split(':').filter(|part| !part.is_empty()).count() >= 3
    })
}

pub(crate) fn object_at_mut<'a>(
    value: &'a mut Value,
    path: &[Step],
) -> Result<&'a mut Map<String, Value>, serde_json::Error> {
    let mut node = value;
    let missing = || {
        <serde_json::Error as serde::de::Error>::custom(format!(
            "unknown-key probe target {} is not an object in its document",
            normalise(path)
        ))
    };
    for step in path {
        let next = match (step, node) {
            (Step::Key(key), Value::Object(fields)) => fields.get_mut(key),
            (Step::Index(index), Value::Array(items)) => items.get_mut(*index),
            _ => None,
        };
        let Some(next) = next else {
            return Err(missing());
        };
        node = next;
    }
    node.as_object_mut().ok_or_else(missing)
}

/// The non-native nodes a document may accept an unknown key on.
///
/// Each is a free-form map whose keys are source names, so it declares no key
/// set for a deny to bind. Every owner declares `deny_unknown_fields`, and that
/// deny is live one level up; the map itself is the node the source fills.
/// Probing every JSON value kind is what makes them visible: a
/// `BTreeMap<String, String>` refuses `true` and accepts `"zz"`, and a map
/// whose values are arrays accepts `[]` alone, so a narrower probe list reads
/// such a node as refusing.
///
/// * `/model/appearance_bindings/#/channels` - `AppearanceBinding::channels`,
///   `BTreeMap<String, String>` of source channel names;
/// * `/model/appearances/#/properties` - `Appearance::properties`,
///   `BTreeMap<String, f64>` of source renderer properties;
/// * `/source/attributes` - `SourceMeta::attributes`, format-specific
///   attributes;
/// * `/model/product_definitions/#/bom_properties` -
///   `ProductDefinition::bom_properties`, the source's bill-of-materials
///   fields;
/// * `/source/identity/dialects/primary/declared` and
///   `/source/identity/dialects/extra/#/declared` - `DialectMatch::declared`,
///   the version fields the source declared verbatim;
/// * `/model/product_definitions/#/storage/source/attributes`,
///   `/model/product_definitions/#/storage/source/identity/dialects/primary/declared`
///   and `.../extra/#/declared` - the same `SourceMeta` maps, on the source
///   record of a component file an assembly decode merged in.
///
/// Every other accepting node is a failure.
pub const FREE_FORM_SHAPES: &[&str] = &[
    "/model/appearance_bindings/#/channels",
    "/model/appearances/#/properties",
    "/model/product_definitions/#/bom_properties",
    "/model/product_definitions/#/storage/source/attributes",
    "/model/product_definitions/#/storage/source/identity/dialects/extra/#/declared",
    "/model/product_definitions/#/storage/source/identity/dialects/primary/declared",
    "/source/attributes",
    "/source/identity/dialects/extra/#/declared",
    "/source/identity/dialects/primary/declared",
];

#[cfg(test)]
mod tests;
