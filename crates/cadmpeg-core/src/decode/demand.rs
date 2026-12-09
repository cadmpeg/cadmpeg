// SPDX-License-Identifier: Apache-2.0
//! What a consumer reads from a decode, and what a document says it lacks.

use std::collections::BTreeSet;
use std::fmt;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::DecodeDepth;
use crate::text::NonBlankString;

/// A product of a decode that a consumer may not read, so a decoder may skip
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Product {
    /// The per-state models of a design's evaluations. A decode below
    /// [`DecodeDepth::Design`] holds none.
    StoredStates,
}

impl Product {
    /// Every product, in declaration order.
    pub const ALL: [Self; 1] = [Self::StoredStates];

    /// The wire name of this product.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StoredStates => "stored_states",
        }
    }

    /// The product with wire name `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|product| product.as_str() == name)
    }

    /// Whether a decode at `depth` holds this product.
    const fn held_at(self, depth: DecodeDepth) -> bool {
        match self {
            Self::StoredStates => matches!(depth, DecodeDepth::Design),
        }
    }

    const fn bit(self) -> u8 {
        match self {
            Self::StoredStates => 1,
        }
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// What a consumer reads from a decoded document: a depth, and the products
/// that depth holds which the consumer does not read.
///
/// The value stores what is skipped, so [`Self::at`] skips nothing and means
/// what its depth means. A product the depth does not hold is never
/// delivered: [`Self::wants`] answers `false` for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeDemand {
    depth: DecodeDepth,
    skipped: u8,
}

impl DecodeDemand {
    /// Everything `depth` holds.
    #[must_use]
    pub const fn at(depth: DecodeDepth) -> Self {
        Self { depth, skipped: 0 }
    }

    /// Everything: [`DecodeDepth::Design`] with no product skipped.
    #[must_use]
    pub const fn everything() -> Self {
        Self::at(DecodeDepth::Design)
    }

    /// This demand without `product`. A product the depth does not hold
    /// leaves the demand as it is.
    #[must_use]
    pub const fn without(self, product: Product) -> Self {
        if !product.held_at(self.depth) {
            return self;
        }
        Self {
            depth: self.depth,
            skipped: self.skipped | product.bit(),
        }
    }

    /// The depth this demand reads.
    #[must_use]
    pub const fn depth(self) -> DecodeDepth {
        self.depth
    }

    /// Whether this demand reads `product`.
    #[must_use]
    pub const fn wants(self, product: Product) -> bool {
        product.held_at(self.depth) && self.skipped & product.bit() == 0
    }
}

impl Default for DecodeDemand {
    fn default() -> Self {
        Self::everything()
    }
}

impl From<DecodeDepth> for DecodeDemand {
    fn from(depth: DecodeDepth) -> Self {
        Self::at(depth)
    }
}

/// A product a document does not hold because its decode skipped it.
///
/// The wire spelling is the product's name. A name this build does not know
/// reads as [`Self::Unknown`] and writes back as read, so a later product is
/// an additive change: a reader that needs a product treats an unknown name
/// as a partial document it cannot name.
#[derive(Debug, Clone)]
pub enum Omitted {
    /// A product this build knows.
    Product(Product),
    /// A product this build does not know, by its name.
    Unknown(NonBlankString),
}

impl Omitted {
    /// The wire name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Product(product) => product.as_str(),
            Self::Unknown(name) => name.as_str(),
        }
    }
}

impl From<Product> for Omitted {
    fn from(product: Product) -> Self {
        Self::Product(product)
    }
}

impl PartialEq for Omitted {
    fn eq(&self, other: &Self) -> bool {
        self.name() == other.name()
    }
}

impl Eq for Omitted {}

impl std::hash::Hash for Omitted {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name().hash(state);
    }
}

impl PartialOrd for Omitted {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Omitted {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name().cmp(other.name())
    }
}

impl fmt::Display for Omitted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

impl Serialize for Omitted {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Omitted {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = NonBlankString::deserialize(deserializer)?;
        Ok(Product::named(name.as_str()).map_or(Self::Unknown(name), Self::Product))
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Omitted {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Omitted".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = NonBlankString::json_schema(generator);
        schema.insert(
            "description".to_owned(),
            "The name of a product the decode skipped: `stored_states`, or a name a later \
             release adds, which a reader keeps."
                .into(),
        );
        schema
    }
}

/// The products a document does not hold because its decode skipped them,
/// sorted by name. A document that omits nothing writes no list, so the
/// wire list is never empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Omissions(#[serde(with = "crate::distinct_keys::set")] BTreeSet<Omitted>);

impl<'de> Deserialize<'de> for Omissions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let omitted = crate::distinct_keys::set::deserialize(deserializer)?;
        if BTreeSet::is_empty(&omitted) {
            return Err(serde::de::Error::custom(
                "an empty omission list is written as no member",
            ));
        }
        Ok(Self(omitted))
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Omissions {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Omissions".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "The products a document does not hold because its decode skipped \
                them, sorted by name. A document that omits nothing writes no list.",
            "type": "array",
            "uniqueItems": true,
            "minItems": 1,
            "items": generator.subschema_for::<Omitted>(),
        })
    }
}

impl Omissions {
    /// No omission.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeSet::new())
    }

    /// Whether the document omits nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds `omitted`, returning whether it was absent.
    pub fn insert(&mut self, omitted: impl Into<Omitted>) -> bool {
        self.0.insert(omitted.into())
    }

    /// Whether the document omits `product`.
    #[must_use]
    pub fn contains(&self, product: Product) -> bool {
        self.0.contains(&Omitted::Product(product))
    }

    /// The omissions, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = &Omitted> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::{DecodeDemand, DecodeDepth, Omissions, Omitted, Product};

    #[test]
    fn a_depth_demand_wants_every_product_its_depth_holds() {
        assert!(DecodeDemand::everything().wants(Product::StoredStates));
        assert_eq!(DecodeDemand::default(), DecodeDemand::everything());
        let geometry = DecodeDemand::at(DecodeDepth::Geometry);
        assert!(!geometry.wants(Product::StoredStates));
        assert!(!DecodeDemand::at(DecodeDepth::Container).wants(Product::StoredStates));
        assert_eq!(DecodeDemand::from(DecodeDepth::Geometry), geometry);
    }

    #[test]
    fn without_skips_one_product_and_keeps_the_depth() {
        let demand = DecodeDemand::everything().without(Product::StoredStates);
        assert_eq!(demand.depth(), DecodeDepth::Design);
        assert!(!demand.wants(Product::StoredStates));
        assert_eq!(
            DecodeDemand::at(DecodeDepth::Design).without(Product::StoredStates),
            demand
        );
        assert_eq!(demand.without(Product::StoredStates), demand);
        assert_ne!(demand, DecodeDemand::everything());
        let geometry = DecodeDemand::at(DecodeDepth::Geometry);
        assert_eq!(geometry.without(Product::StoredStates), geometry);
    }

    #[test]
    fn product_names_read_back() {
        for product in Product::ALL {
            assert_eq!(Product::named(product.as_str()), Some(product));
        }
        assert_eq!(Product::named("display_meshes"), None);
    }

    #[test]
    fn omissions_keep_an_unknown_name_and_sort_by_name() {
        let wire = r#"["display_meshes","stored_states"]"#;
        let read: Omissions = serde_json::from_str(wire).expect("omissions read");
        assert!(read.contains(Product::StoredStates));
        assert!(read.iter().any(
            |omitted| matches!(omitted, Omitted::Unknown(name) if name.as_str() == "display_meshes")
        ));
        assert_eq!(serde_json::to_string(&read).expect("omissions write"), wire);
        for refused in [
            r#"["stored_states","display_meshes"]"#,
            r#"[" "]"#,
            r"[1]",
            "[]",
        ] {
            assert!(
                serde_json::from_str::<Omissions>(refused).is_err(),
                "{refused}"
            );
        }
    }
}
