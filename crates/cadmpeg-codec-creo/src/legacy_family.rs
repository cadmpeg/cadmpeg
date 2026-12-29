// SPDX-License-Identifier: Apache-2.0
//! Structural joins for legacy ASCII family-table persistence.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::legacy::{
    self, NumericPayload, ObjectPayload, ObjectRecord, Persistence, StringPayload,
};

const FAMILY_ROOT: &str = "drv_tbl_ptr";
const FAMILY_PARENT_NAMES: [&str; 2] = ["Solid", "Sld_FamilyInfo"];
const ITEMS_ARRAY: &str = "items";
const INSTANCES_ARRAY: &str = "instances";
const VALUES_ARRAY: &str = "values";
const VALUE_REAL: &str = "value(d_val)";
const VALUE_INTEGER: &str = "value(i_val)";
const VALUE_STRING: &str = "value(s_val)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FamilyTable {
    root_parent_id: String,
    root_parent_name: String,
    pub(crate) offset: usize,
    generic_name: Option<legacy::StringValue>,
    pub(crate) items: Vec<FamilyTableItem>,
    pub(crate) instances: Vec<FamilyTableInstance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FamilyTableItem {
    offset: usize,
    item_id: i32,
    type_code: i32,
    invisible: i32,
    /// Stored item name, including null or non-UTF-8 forms.
    name: legacy::StringValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FamilyTableInstance {
    offset: usize,
    /// Stored instance name. This field is required to be non-empty UTF-8.
    name: String,
    attributes: i32,
    model_object_id: String,
    #[serde(serialize_with = "serialize_ordered")]
    values: Vec<FamilyTableValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FamilyTableValue {
    /// Offset of the row object. The value field is at `offset`.
    row_offset: usize,
    offset: usize,
    value: FamilyTableValuePayload,
}

/// Typed payload forms admitted by the legacy family-table row grammar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "form", rename_all = "snake_case")]
enum FamilyTableValuePayload {
    Empty {
        #[serde(skip)]
        type_code: i32,
    },
    /// `type=50` with one `value(d_val)` real field.
    Real {
        /// Exact source real value.
        value: legacy::Real,
    },
    /// `type=51` with one `value(s_val)` string field.
    String {
        /// Exact source string value.
        value: legacy::StringValue,
    },
    /// `type=52` with one `value(i_val)` integer field.
    Integer {
        /// Exact source integer value.
        value: i32,
    },
}

impl FamilyTableValuePayload {
    fn type_code(&self) -> i32 {
        match self {
            Self::Real { .. } => 50,
            Self::String { .. } => 51,
            Self::Integer { .. } => 52,
            Self::Empty { type_code } => *type_code,
        }
    }
}

impl Serialize for FamilyTableValue {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut record = serializer.serialize_struct("FamilyTableValue", 3)?;
        record.serialize_field("offset", &self.offset)?;
        record.serialize_field("type_code", &self.value.type_code())?;
        record.serialize_field("value", &self.value)?;
        record.end()
    }
}

/// A row that one object of the legacy graph states.
trait ObjectRow: Serialize {
    fn object_offset(&self) -> usize;
}

impl ObjectRow for FamilyTableItem {
    fn object_offset(&self) -> usize {
        self.offset
    }
}

impl ObjectRow for FamilyTableInstance {
    fn object_offset(&self) -> usize {
        self.offset
    }
}

impl ObjectRow for FamilyTableValue {
    fn object_offset(&self) -> usize {
        self.row_offset
    }
}

fn serialize_ordered<T: ObjectRow, S: serde::Serializer>(
    rows: &[T],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct OrderedRow<'a, T> {
        ordinal: usize,
        source_object_id: legacy::SerializedOffsetId,
        #[serde(flatten)]
        row: &'a T,
    }

    serializer.collect_seq(rows.iter().enumerate().map(|(ordinal, row)| OrderedRow {
        ordinal,
        source_object_id: legacy::serialized_object_node_id(row.object_offset()),
        row,
    }))
}

struct Index<'a> {
    objects: legacy::ObjectTree<'a>,
    integers_by_parent_name: legacy::ValueIndex<'a, legacy::IntegerCode>,
    reals_by_parent_name: legacy::ValueIndex<'a, legacy::RealCode>,
    strings_by_parent_name: legacy::ValueIndex<'a, legacy::StringCode>,
    typed_field_names: BTreeMap<usize, Vec<&'a str>>,
}

impl<'a> Index<'a> {
    fn build(persistence: &'a Persistence) -> Self {
        let objects = legacy::ObjectTree::new(&persistence.objects);

        let integers = &persistence.integer_values.rows;
        let reals = &persistence.real_values.rows;
        let integers_by_parent_name = legacy::value_index(integers);
        let reals_by_parent_name = legacy::value_index(reals);
        let strings_by_parent_name = legacy::value_index(&persistence.string_values);

        let mut typed_field_names = BTreeMap::new();
        add_typed_field_names(&mut typed_field_names, &persistence.string_values);
        add_typed_field_names(&mut typed_field_names, &persistence.type_3_values.rows);
        add_typed_field_names(&mut typed_field_names, &persistence.type_4_values.rows);
        macro_rules! add_numeric_names {
            ($($values:ident),+ $(,)?) => {$(
                add_typed_field_names(
                    &mut typed_field_names,
                    persistence.$values.rows.iter()
                        .filter(|row| !matches!(row.payload, NumericPayload::Empty { .. })),
                );
            )+};
        }
        add_numeric_names!(
            integer_values,
            real_values,
            type_5_values,
            type_6_values,
            type_7_values,
            type_9_values,
            type_11_values
        );
        Self {
            objects,
            integers_by_parent_name,
            reals_by_parent_name,
            strings_by_parent_name,
            typed_field_names,
        }
    }
}

fn add_typed_field_names<'a, K: legacy::LegacyCode + 'a>(
    index: &mut BTreeMap<usize, Vec<&'a str>>,
    records: impl IntoIterator<Item = &'a legacy::ValueRecord<K>>,
) {
    for record in records {
        if !record.name.starts_with("value(") {
            continue;
        }
        if let Some(parent) = record.parent {
            match index.entry(parent) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let names = vec![record.name.as_str()];
                    entry.insert(names);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let names = entry.get_mut();
                    names.push(record.name.as_str());
                }
            }
        }
    }
}

/// The scalar field `name` of `parent`, or `None` when the object states no such field.
fn optional_scalar<'a, K: legacy::LegacyCode, T>(
    fields: &legacy::ValueIndex<'a, K>,
    parent: usize,
    name: &'static str,
    scalar: impl FnOnce(&'a K::Payload) -> Option<&'a T>,
) -> Result<Option<&'a T>, ()> {
    let Some(record) = fields.get(&(parent, name)) else {
        return Ok(None);
    };
    scalar(&record.ok_or(())?.payload).map(Some).ok_or(())
}

fn integer(index: &Index<'_>, parent: usize, name: &'static str) -> Option<i32> {
    let fields = &index.integers_by_parent_name;
    optional_scalar(fields, parent, name, NumericPayload::scalar)
        .ok()?
        .copied()
}

fn string<'a>(
    index: &Index<'a>,
    parent: usize,
    name: &'static str,
) -> Result<Option<&'a legacy::StringValue>, ()> {
    let fields = &index.strings_by_parent_name;
    optional_scalar(fields, parent, name, StringPayload::scalar)
}

fn typed_value(
    index: &Index<'_>,
    value_object: &ObjectRecord,
    type_code: i32,
) -> Option<(usize, FamilyTableValuePayload)> {
    let expected_name = match type_code {
        50 => VALUE_REAL,
        51 => VALUE_STRING,
        52 => VALUE_INTEGER,
        _ => return None,
    };
    let key = (value_object.offset, expected_name);
    if index
        .typed_field_names
        .get(&value_object.offset)
        .is_some_and(|names| names.as_slice() != [expected_name])
    {
        return None;
    }
    match type_code {
        50 => {
            let record = (*index.reals_by_parent_name.get(&key)?)?;
            let value = match &record.payload {
                NumericPayload::Scalar { value } => FamilyTableValuePayload::Real { value: *value },
                NumericPayload::Empty { .. } => FamilyTableValuePayload::Empty { type_code },
                NumericPayload::Array(_) => return None,
            };
            Some((record.offset, value))
        }
        51 => {
            let record = (*index.strings_by_parent_name.get(&key)?)?;
            let value = record.payload.scalar()?.clone();
            Some((record.offset, FamilyTableValuePayload::String { value }))
        }
        52 => {
            let record = (*index.integers_by_parent_name.get(&key)?)?;
            let value = match &record.payload {
                NumericPayload::Scalar { value } => {
                    FamilyTableValuePayload::Integer { value: *value }
                }
                NumericPayload::Empty { .. } => FamilyTableValuePayload::Empty { type_code },
                NumericPayload::Array(_) => return None,
            };
            Some((record.offset, value))
        }
        _ => None,
    }
}

/// The driver table of the model, or why a stored driver table does not read.
pub(crate) fn parse(persistence: &Persistence) -> Result<Option<FamilyTable>, &'static str> {
    const ROOT: &str = "the model states no single table root";
    let is_arrow = |object: &ObjectRecord| matches!(object.payload, ObjectPayload::Arrow);
    let stored = |object: &&ObjectRecord| object.name == FAMILY_ROOT;
    if !persistence.objects.iter().filter(stored).any(is_arrow) {
        return Ok(None);
    }
    let index = &Index::build(persistence);
    let mut roots = persistence
        .objects
        .iter()
        .filter(stored)
        .filter_map(|object| {
            let parent = index.objects.object(object.parent?)?;
            FAMILY_PARENT_NAMES
                .contains(&parent.name.as_str())
                .then_some((object, parent))
        });
    let (root, root_parent) = roots.next().ok_or(ROOT)?;
    if roots.next().is_some() {
        return Err(ROOT);
    }
    if !is_arrow(root) {
        return Ok(None);
    }
    let generic_name = string(index, root.offset, "gen_name")
        .map_err(|()| "its generic name does not read")?
        .cloned();
    let items = read_items(index, root).ok_or("an item column does not read")?;
    let instances =
        read_instances(index, root, items.len()).ok_or("an instance row does not read")?;
    Ok(Some(FamilyTable {
        root_parent_id: legacy::checked_object_node_id(root_parent.offset),
        root_parent_name: root_parent.name.clone(),
        offset: root.offset,
        generic_name,
        items,
        instances,
    }))
}

fn read_items(index: &Index<'_>, root: &ObjectRecord) -> Option<Vec<FamilyTableItem>> {
    let rows = index
        .objects
        .array_elements(Some(root.offset), ITEMS_ARRAY)?;
    (!rows.is_empty()).then_some(())?;
    rows.into_iter()
        .map(|item| {
            matches!(item.payload, ObjectPayload::Inline).then_some(())?;
            Some(FamilyTableItem {
                offset: item.offset,
                item_id: integer(index, item.offset, "id")?,
                type_code: integer(index, item.offset, "type")?,
                invisible: integer(index, item.offset, "invisible")?,
                name: string(index, item.offset, "name").ok()??.clone(),
            })
        })
        .collect()
}

fn read_instances(
    index: &Index<'_>,
    root: &ObjectRecord,
    item_count: usize,
) -> Option<Vec<FamilyTableInstance>> {
    let rows = index
        .objects
        .array_elements(Some(root.offset), INSTANCES_ARRAY)?;
    (!rows.is_empty()).then_some(())?;
    let mut names = BTreeSet::new();
    rows.into_iter()
        .map(|instance| {
            matches!(instance.payload, ObjectPayload::Arrow).then_some(())?;
            let name = string(index, instance.offset, "name").ok()??.text()?;
            (!name.is_empty() && names.insert(name)).then_some(())?;
            let model = index.objects.child(Some(instance.offset), FAMILY_ROOT)?;
            matches!(model.payload, ObjectPayload::Arrow).then_some(())?;
            Some(FamilyTableInstance {
                offset: instance.offset,
                name: name.to_owned(),
                attributes: integer(index, instance.offset, "attributes")?,
                model_object_id: legacy::checked_object_node_id(model.offset),
                values: read_values(index, instance, item_count)?,
            })
        })
        .collect()
}

fn read_values(
    index: &Index<'_>,
    instance: &ObjectRecord,
    item_count: usize,
) -> Option<Vec<FamilyTableValue>> {
    let rows = index
        .objects
        .array_elements(Some(instance.offset), VALUES_ARRAY)?;
    (rows.len() == item_count).then_some(())?;
    rows.into_iter()
        .map(|row| {
            matches!(row.payload, ObjectPayload::Inline).then_some(())?;
            let type_code = integer(index, row.offset, "type")?;
            let (offset, value) = typed_value(index, row, type_code)?;
            Some(FamilyTableValue {
                row_offset: row.offset,
                offset,
                value,
            })
        })
        .collect()
}

impl Serialize for FamilyTable {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: legacy::SerializedOffsetId,
            root_object_id: legacy::SerializedOffsetId,
            root_parent_id: &'a str,
            root_parent_name: &'a str,
            offset: usize,
            generic_name: &'a Option<legacy::StringValue>,
            #[serde(serialize_with = "serialize_ordered")]
            items: &'a [FamilyTableItem],
            #[serde(serialize_with = "serialize_ordered")]
            instances: &'a [FamilyTableInstance],
        }
        Wire {
            id: self.id(),
            root_object_id: legacy::serialized_object_node_id(self.offset),
            root_parent_id: &self.root_parent_id,
            root_parent_name: &self.root_parent_name,
            offset: self.offset,
            generic_name: &self.generic_name,
            items: &self.items,
            instances: &self.instances,
        }
        .serialize(serializer)
    }
}

impl FamilyTable {
    pub(crate) fn id(&self) -> legacy::SerializedOffsetId {
        legacy::SerializedOffsetId {
            namespace: "legacy_family",
            kind: "driver_table",
            offset: self.offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse, FamilyTableValuePayload, FAMILY_ROOT, INSTANCES_ARRAY, ITEMS_ARRAY, VALUES_ARRAY,
        VALUE_INTEGER, VALUE_REAL,
    };
    use crate::legacy;
    use crate::legacy::{NumericPayload, ObjectPayload, ObjectRecord, Persistence, StringPayload};
    use crate::test_support::value_record;
    use cadmpeg_core::serde_erase::json;

    fn fixture_offset(id: &str) -> usize {
        match id {
            "solid" => 1,
            "root" => 2,
            "items-array" => 3,
            "item" => 4,
            "instances-array" => 5,
            "instance" => 6,
            "model" => 7,
            "values-array" => 8,
            "value" => 9,
            _ => panic!("unknown fixture object"),
        }
    }
    fn object(
        _id: &str,
        name: &str,
        parent: Option<&str>,
        mut payload: ObjectPayload,
        offset: usize,
    ) -> ObjectRecord {
        if let ObjectPayload::Array { elements, .. } = &mut payload {
            for element in elements {
                *element = crate::legacy::object_node_id(fixture_offset(element));
            }
        }
        ObjectRecord {
            name: name.to_string(),
            attribute_id: 0,
            scope_offset: 0,
            parent: parent.map(fixture_offset),
            depth: 0,
            payload,
            offset,
        }
    }

    fn integer(parent: &str, name: &str, value: i32, offset: usize) -> legacy::IntegerRecord {
        let payload = NumericPayload::Scalar { value };
        value_record(fixture_offset(parent), name, payload, offset)
    }

    fn real(parent: &str, name: &str, value: f64, offset: usize) -> legacy::RealRecord {
        let value = legacy::Real::from_bits(value.to_bits());
        let payload = NumericPayload::Scalar { value };
        value_record(fixture_offset(parent), name, payload, offset)
    }

    fn string(parent: &str, name: &str, value: &str, offset: usize) -> legacy::StringRecord {
        let text = value.to_string();
        let payload = StringPayload::Scalar {
            value: legacy::StringValue::Utf8 { text },
        };
        value_record(fixture_offset(parent), name, payload, offset)
    }

    fn table(persistence: &Persistence) -> super::FamilyTable {
        parse(persistence)
            .expect("a complete family table")
            .expect("a stored family table")
    }

    fn complete_table() -> Persistence {
        let solid = "solid";
        let root = "root";
        let item_array = "items-array";
        let item = "item";
        let instance_array = "instances-array";
        let instance = "instance";
        let model = "model";
        let value_array = "values-array";
        let value = "value";
        Persistence {
            objects: vec![
                object(solid, "Solid", None, ObjectPayload::Inline, 1),
                object(root, FAMILY_ROOT, Some(solid), ObjectPayload::Arrow, 2),
                object(
                    item_array,
                    ITEMS_ARRAY,
                    Some(root),
                    ObjectPayload::Array {
                        dimensions: vec![1],
                        elements: vec![item.to_string()],
                    },
                    3,
                ),
                object(
                    item,
                    ITEMS_ARRAY,
                    Some(item_array),
                    ObjectPayload::Inline,
                    4,
                ),
                object(
                    instance_array,
                    INSTANCES_ARRAY,
                    Some(root),
                    ObjectPayload::Array {
                        dimensions: vec![1],
                        elements: vec![instance.to_string()],
                    },
                    5,
                ),
                object(
                    instance,
                    INSTANCES_ARRAY,
                    Some(instance_array),
                    ObjectPayload::Arrow,
                    6,
                ),
                object(model, FAMILY_ROOT, Some(instance), ObjectPayload::Arrow, 7),
                object(
                    value_array,
                    VALUES_ARRAY,
                    Some(instance),
                    ObjectPayload::Array {
                        dimensions: vec![1],
                        elements: vec![value.to_string()],
                    },
                    8,
                ),
                object(
                    value,
                    VALUES_ARRAY,
                    Some(value_array),
                    ObjectPayload::Inline,
                    9,
                ),
            ],
            integer_values: crate::legacy::TypedValues {
                rows: vec![
                    integer(item, "id", 17, 10),
                    integer(item, "type", 2, 11),
                    integer(item, "invisible", 0, 12),
                    integer(instance, "attributes", 0, 13),
                    integer(value, "type", 50, 14),
                ],
                unresolved: Vec::new(),
            },
            real_values: crate::legacy::TypedValues {
                rows: vec![real(value, VALUE_REAL, 2.5, 15)],
                unresolved: Vec::new(),
            },
            string_values: vec![
                string(item, "name", "d0", 16),
                string(instance, "name", "SMALL", 17),
            ],
            ..Persistence::default()
        }
    }

    #[test]
    fn joins_complete_ordered_table_rows() {
        let table = table(&complete_table());
        assert_eq!(table.items[0].item_id, 17);
        assert_eq!(table.instances[0].name, "SMALL");
        let wire = json::to_value(&table).expect("serialized family table");
        assert_eq!(wire["instances"][0]["values"][0]["ordinal"], 0);
        assert_eq!(table.instances[0].values[0].value.type_code(), 50);
        assert!(matches!(
            table.instances[0].values[0].value,
            FamilyTableValuePayload::Real { .. }
        ));
    }

    #[test]
    fn empty_numeric_fields_leave_the_family_table_and_its_cell_ordinal() {
        let mut persistence = complete_table();
        let mut unused = integer("value", VALUE_INTEGER, 2, 32);
        unused.payload = NumericPayload::Empty {
            dimensions: vec![1],
        };
        persistence.integer_values.rows.push(unused);

        assert!(matches!(
            table(&persistence).instances[0].values[0].value,
            FamilyTableValuePayload::Real { .. }
        ));

        let [real] = &mut persistence.real_values.rows[..] else {
            panic!("one real field in the fixture");
        };
        real.payload = NumericPayload::Empty {
            dimensions: vec![1],
        };
        let json = json::to_value(table(&persistence)).expect("family table serializes");
        let cell = &json["instances"][0]["values"][0];
        assert_eq!(cell["ordinal"], 0);
        assert_eq!(cell["type_code"], 50);
        assert_eq!(cell["value"]["form"], "empty");
    }

    #[test]
    fn empty_cells_require_a_unique_declaration_of_the_selected_type() {
        let mut persistence = complete_table();
        persistence.real_values.rows.clear();
        let mut wrong = integer("value", VALUE_REAL, 2, 32);
        wrong.payload = NumericPayload::Empty {
            dimensions: vec![1],
        };
        persistence.integer_values.rows.push(wrong);
        assert_eq!(parse(&persistence), Err("an instance row does not read"));

        let mut persistence = complete_table();
        let [real] = &mut persistence.real_values.rows[..] else {
            panic!("one real field in the fixture");
        };
        real.payload = NumericPayload::Empty {
            dimensions: vec![1],
        };
        let mut second = real.clone();
        second.offset += 1;
        second.payload = NumericPayload::Empty {
            dimensions: vec![2],
        };
        persistence.real_values.rows.push(second);
        assert_eq!(parse(&persistence), Err("an instance row does not read"));
    }

    #[test]
    fn null_root_and_duplicate_roots_are_retained() {
        let mut null_root = complete_table();
        null_root
            .objects
            .iter_mut()
            .find(|object| object.offset == fixture_offset("root"))
            .expect("synthetic family-table root")
            .payload = ObjectPayload::Null;
        assert_eq!(parse(&null_root), Ok(None));

        let mut duplicate = complete_table();
        duplicate.objects.push(object(
            "root-2",
            FAMILY_ROOT,
            Some("solid"),
            ObjectPayload::Arrow,
            20,
        ));
        assert_eq!(
            parse(&duplicate),
            Err("the model states no single table root")
        );
    }

    #[test]
    fn reads_family_table_outside_shared_object_offset() {
        let mut persistence = complete_table();
        persistence.objects.extend([
            object("overlap_a", "other_a", None, ObjectPayload::Arrow, 99),
            object("overlap_b", "other_b", None, ObjectPayload::Arrow, 99),
        ]);
        let shared: Vec<_> = legacy::ObjectTree::new(&persistence.objects)
            .shared_offsets()
            .collect();
        assert_eq!(shared, [99]);
        let parsed = parse(&persistence)
            .expect("shared offset outside family table should not reject whole tree")
            .expect("family table present");
        assert_eq!(parsed.items[0].item_id, 17);
    }

    #[test]
    fn ignores_incomplete_second_family_array() {
        let mut persistence = complete_table();
        persistence.objects.push(object(
            "items-incomplete",
            ITEMS_ARRAY,
            Some("root"),
            ObjectPayload::Array {
                dimensions: vec![2],
                elements: Vec::new(),
            },
            98,
        ));
        let parsed = parse(&persistence)
            .expect("incomplete sibling array should not reject complete array")
            .expect("family table present");
        assert_eq!(parsed.items[0].item_id, 17);
    }
}
