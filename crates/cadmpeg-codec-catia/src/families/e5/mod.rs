//! `e5` family record decoders.

mod conics;
pub(super) mod decode;
pub(crate) mod early_form;
pub(crate) mod graph;
pub(crate) mod limit_program;
mod parameters;
pub(in crate::families) mod records;
mod ruled;
mod select;
pub(crate) mod support;
mod sweeps;

#[cfg(test)]
mod tests;
