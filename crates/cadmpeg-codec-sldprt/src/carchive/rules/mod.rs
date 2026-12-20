//! The class rules. Each module groups the rules for one part of the object
//! graph: `feature` (the named-object header, feature blocks, folders,
//! references, components, parameters, dimensions, bodies and patterns),
//! `favhandle` (the favourite handle), `sketch`, `ctx`, `refs` and `idrep`.

use super::reader::{Reader, Res, V};

pub(crate) mod bitmap;
pub(crate) mod chamfer;
pub(crate) mod config;
pub(crate) mod contact;
pub(crate) mod ctx;
mod dispatch;
pub(crate) mod endspec;
pub(crate) mod favhandle;
pub(crate) mod feature;
pub(crate) mod idrep;
pub(crate) mod macrofeature;
pub(crate) mod refdim;
pub(crate) mod refs;
pub(crate) mod sheetmetal;
pub(crate) mod sketch;

pub(crate) use dispatch::rule;

/// A class's rule.
pub(crate) type RuleFn = fn(&mut Reader<'_>) -> Res<V>;

/// The rule state shared across the rule modules.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    /// The feature rules' shared flags (`FEATDIM`, `OFFDIM`, `SKBOX`).
    pub(crate) core: feature::CoreState,
    /// The sketch rules' state (`MIRROR`, `BYREF`, ...).
    pub(crate) sk: sketch::SketchState,
    /// The face-reference rule's flag.
    pub(crate) face: bool,
    /// Whether the walk is inside a mate object (`moMate*`).
    pub(crate) mate: bool,
    /// Whether the walk reads an end condition's target, whose offset fields
    /// follow the target's box.
    pub(crate) end_target: bool,
    /// The class of the feature whose block reads its children; a framed
    /// child's block ends at that feature's block tail.
    pub(crate) block_owner: Option<String>,
    /// The configuration part's state.
    pub(crate) part: PartState,
    /// The configuration part's reference state.
    pub(crate) reference: ReferenceState,
    /// The id-rep rule's state.
    pub(crate) idrep: idrep::IdRepState,
}

/// The state of a configuration object stream's part (`moPart_c`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PartState {
    /// Whether the walk reads a configuration object stream's part.
    pub(crate) config: bool,
    /// Whether the walk reads the part's own component.
    pub(crate) header: bool,
    /// The index of an embedded part's root object, which the embedded
    /// part's own component names.
    pub(crate) root: Option<u32>,
    /// Whether the walk reads the relation manager's closing parameter list.
    pub(crate) settings: bool,
    /// Where the last feature block's rebuild message `CString` starts.
    pub(crate) message_at: Option<usize>,
    /// The offset of the suppression flag of the last feature block read,
    /// where its twelve bytes follow its inputs.
    pub(crate) block_flag: Option<usize>,
}

/// How the configuration part reads the reference it is in.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ReferenceState {
    /// Whether the face reference read writes no four zero bytes after its
    /// version.
    pub(crate) unpadded_face: bool,
    /// Whether the walk reads a position group's mate references.
    pub(crate) mate_reference: bool,
    /// Whether the walk reads a `moCompRefPlane_c` handle tail, which can end
    /// in the face form before the plane's box.
    pub(crate) plane_tail: bool,
}
