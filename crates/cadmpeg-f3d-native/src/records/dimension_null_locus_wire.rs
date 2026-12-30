use super::dimensions::{DesignDimensionLocusPair, DesignDimensionLocusPairWire};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct NullLocusWire<S = String> {
    id: S,
    companion_record_index: u32,
    governing_companion_record_index: u32,
    byte_offset: u64,
    class_tag: S,
    record_index: u32,
    frame_length: u64,
    null_reference_offset: u64,
    null_role: u32,
    null_role_offset: u64,
    geometry_record_index: u32,
    geometry_reference_offset: u64,
    geometry_role: u32,
    geometry_role_offset: u64,
    paired_class_tag: S,
    paired_byte_offset: u64,
}

pub type Wire = NullLocusWire<String>;
pub type BorrowedWire<'a> = NullLocusWire<&'a str>;

#[cfg(test)]
thread_local! {
    pub static OWNED_WIRE_CONVERSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<S> NullLocusWire<S> {
    fn from_pair<'a>(pair: &'a DesignDimensionLocusPair) -> Self
    where
        S: From<&'a str>,
    {
        let [first, second] = pair.loci();
        Self {
            id: S::from(pair.id.as_str()),
            companion_record_index: pair.companion_record_index,
            governing_companion_record_index: pair.governing_companion_record_index,
            byte_offset: pair.byte_offset(),
            class_tag: S::from(pair.class_tag.as_str()),
            record_index: pair.record_index,
            frame_length: pair.frame_length(),
            null_reference_offset: first.geometry_reference_offset,
            null_role: first.role,
            null_role_offset: first.role_offset,
            geometry_record_index: second
                .geometry_record_index
                .map_or(0, std::num::NonZeroU32::get),
            geometry_reference_offset: second.geometry_reference_offset,
            geometry_role: second.role,
            geometry_role_offset: second.role_offset,
            paired_class_tag: S::from(pair.paired_class_tag.as_str()),
            paired_byte_offset: pair.paired_byte_offset(),
        }
    }
}

impl<'a> From<&'a DesignDimensionLocusPair> for BorrowedWire<'a> {
    fn from(pair: &'a DesignDimensionLocusPair) -> Self {
        Self::from_pair(pair)
    }
}

impl From<&DesignDimensionLocusPair> for Wire {
    fn from(pair: &DesignDimensionLocusPair) -> Self {
        #[cfg(test)]
        OWNED_WIRE_CONVERSIONS.with(|count| count.set(count.get() + 1));
        Self::from_pair(pair)
    }
}

#[derive(Deserialize)]
#[serde(try_from = "Wire")]
pub struct Entry(pub DesignDimensionLocusPair);

impl TryFrom<Wire> for Entry {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        if wire.geometry_record_index == 0 {
            return Err("geometry_record_index must name an indexed sketch-geometry record".into());
        }
        DesignDimensionLocusPair::try_from(DesignDimensionLocusPairWire {
            id: wire.id,
            companion_record_index: wire.companion_record_index,
            governing_companion_record_index: wire.governing_companion_record_index,
            byte_offset: wire.byte_offset,
            class_tag: wire.class_tag,
            record_index: wire.record_index,
            frame_length: wire.frame_length,
            opaque_index: None,
            opaque_index_offset: None,
            first_geometry_record_index: 0,
            first_geometry_reference_offset: wire.null_reference_offset,
            first_role: wire.null_role,
            first_role_offset: wire.null_role_offset,
            second_geometry_record_index: wire.geometry_record_index,
            second_geometry_reference_offset: wire.geometry_reference_offset,
            second_role: wire.geometry_role,
            second_role_offset: wire.geometry_role_offset,
            kind_mask: None,
            paired_class_tag: wire.paired_class_tag,
            paired_byte_offset: wire.paired_byte_offset,
        })
        .map(Self)
    }
}
