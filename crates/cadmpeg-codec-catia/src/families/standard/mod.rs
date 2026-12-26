//! `standard` family record decoders, topology container, and B-rep parsers.

pub(crate) mod decode;
pub(crate) mod fbb;
pub(crate) mod point_run;
pub(crate) mod records;
pub(crate) mod shell_gauge;
pub(crate) mod topology;
pub(crate) mod trim_packet;

#[cfg(test)]
mod tests;
