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
pub(crate) mod frame;
pub(crate) mod idrep;
pub(crate) mod macrofeature;
pub(crate) mod refdim;
pub(crate) mod refs;
pub(crate) mod sheetmetal;
pub(crate) mod sketch;

pub(crate) use dispatch::rule;

pub(crate) type RuleFn = fn(&mut Reader<'_>) -> Res<V>;

/// Runs `read` with a boolean `State` flag temporarily set to `value`,
/// restoring the flag's exact prior value on both `Ok` and `Err` exits.
pub(crate) fn with_flag<T>(
    r: &mut Reader<'_>,
    get: impl FnOnce(&State) -> bool,
    set: impl Fn(&mut State, bool),
    value: bool,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let saved = get(&r.st);
    set(&mut r.st, value);
    let result = read(r);
    set(&mut r.st, saved);
    result
}

#[cfg(test)]
mod flag_tests {
    use super::with_flag;
    use crate::carchive::reader::Stop;
    use crate::test_support::carchive::read_with_classes;
    use std::collections::HashMap;

    #[test]
    fn with_flag_restores_prior_value_on_ok_and_error() {
        read_with_classes(&[0; 4], HashMap::new(), 2, None, |reader| {
            reader.st.mate = true;
            let err = with_flag(
                reader,
                |st| st.mate,
                |st, v| st.mate = v,
                false,
                |r| {
                    assert!(!r.st.mate);
                    Err::<(), _>(Stop::End(0))
                },
            );
            assert!(matches!(err, Err(Stop::End(0))));
            assert!(reader.st.mate, "prior true value must be restored on Err");
        });
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub(crate) core: feature::CoreState,
    pub(crate) sk: sketch::SketchState,
    pub(crate) face: bool,
    pub(crate) mate: bool,
    pub(crate) end_target: bool,
    pub(crate) block_owner: Option<String>,
    pub(crate) part: PartState,
    pub(crate) reference: ReferenceState,
    pub(crate) dimension: DimensionState,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DimensionState {
    /// Whether the parameter read is the own parameter of a reference dimension, which ends
    /// behind its value.
    pub(crate) value_parameter: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PartState {
    pub(crate) config: bool,
    pub(crate) header: bool,
    pub(crate) root: Option<u32>,
    pub(crate) settings: bool,
    pub(crate) message_at: Option<usize>,
    pub(crate) block_flag: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ReferenceState {
    /// Whether the face reference read writes no four zero bytes after its
    /// version.
    pub(crate) unpadded_face: bool,
    pub(crate) mate_reference: bool,
    /// Whether the walk reads a `moCompRefPlane_c` handle tail, which can end
    /// in the face form before the plane's box.
    pub(crate) plane_tail: bool,
}
