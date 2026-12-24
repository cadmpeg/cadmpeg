// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::combine::{
    exact_combine_operation, GuidTail, ListForm, MiddleLists,
};
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::loss::F3dLossCode;
use crate::records::feature::combine::{
    DesignCombineBodyNode, DesignCombineForm, DesignCombineOperation,
};
use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;
use crate::test_support::push_reference_u64;
use cadmpeg_ir::report::loss::LossNote;

/// The list form of a type table that states neither base-type version.
pub(super) const UNSTATED: ListForm = ListForm {
    middle: MiddleLists::Unstated,
    guid_tail: GuidTail::Three,
};

/// What a fixture's companion record stores after the Combine's GUID.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompanionRecord {
    Table,
    NoTable,
    Absent,
}

/// Operand records of one operand-list `Combine` scope.
struct OperandListFixture {
    operation: u32,
    keep_tools: u8,
    /// Operation-identity record and selection record, in table order.
    tools: Vec<(u32, u32)>,
    target: (u32, u32),
    target_position: usize,
    listed_tools: Option<Vec<u32>>,
    listed_target: Option<u32>,
    consumed: Option<Vec<u32>>,
    guid_units: u32,
    guid_tail_zeros: usize,
    node_flag: u8,
    /// The u32 after the u32 two of each body-selection record.
    selection_word: u32,
    node_entries: usize,
    node_trailing_bytes: usize,
    property_block: bool,
    middle_lists: [Vec<u32>; 2],
    /// Browser-node records that the Combine scope creates.
    created_nodes: Vec<u32>,
    companions: Vec<u32>,
    companion_type: &'static str,
    companion_guid: &'static str,
    companion_guid_tail: [u8; 3],
    companion_record: CompanionRecord,
    /// Records the companion table names; every tool selection by default.
    companion_selections: Option<Vec<u32>>,
    new_component: u8,
    omit_consumed: bool,
    optional_reference: bool,
    /// Operation entries after the first, each a reference or null.
    further_operation_entries: Vec<Option<u32>>,
    /// The number of bytes of the first operation-identity value that the
    /// reference table follows, for a truncated frame.
    truncated_identity: Option<usize>,
    tool_bodies: FixtureToolBodies,
    reference_form: FixtureReferenceForm,
    /// The list form that the type table states.
    stated_lists: MiddleLists,
    guid_tail: GuidTail,
    /// The operation-identity value of each tool; 306 by default.
    tool_identities: Vec<u64>,
    /// Browser nodes that the first tool selection names after its own.
    further_tool_nodes: Vec<u32>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FixtureToolBodies {
    /// Each tool selection names its own browser node.
    #[default]
    Distinct,
    /// The last tool selection names the browser node of the first tool.
    LastRepeatsFirst,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FixtureReferenceForm {
    #[default]
    Ordinary,
    Typed,
}

impl OperandListFixture {
    fn new(operation: u32, keep_tools: u8) -> Self {
        Self {
            operation,
            keep_tools,
            tools: vec![(91, 92)],
            target: (93, 94),
            target_position: 1,
            listed_tools: None,
            listed_target: None,
            consumed: None,
            guid_units: 36,
            guid_tail_zeros: 3,
            node_flag: 1,
            selection_word: 0,
            node_entries: 1,
            node_trailing_bytes: 0,
            property_block: false,
            middle_lists: [Vec::new(), Vec::new()],
            created_nodes: Vec::new(),
            companions: Vec::new(),
            companion_type: crate::design::decode::body_consumers::REMOVE_BODY_TYPE_GUID,
            companion_guid: "00000000-0000-0000-0000-000000000000",
            companion_guid_tail: [0; 3],
            companion_record: CompanionRecord::Table,
            companion_selections: None,
            new_component: 0,
            omit_consumed: false,
            optional_reference: true,
            further_operation_entries: Vec::new(),
            truncated_identity: None,
            tool_bodies: FixtureToolBodies::default(),
            reference_form: FixtureReferenceForm::default(),
            stated_lists: MiddleLists::Unstated,
            guid_tail: GuidTail::Three,
            tool_identities: Vec::new(),
            further_tool_nodes: Vec::new(),
        }
    }

    fn two_tools(mut self) -> Self {
        self.tools = vec![(91, 92), (93, 94)];
        self.target = (95, 96);
        self.target_position = 2;
        self
    }

    fn table(&self) -> Vec<(u32, u32)> {
        let mut table = self.tools.clone();
        table.insert(self.target_position, self.target);
        table
    }

    fn bytes(&self) -> Vec<u8> {
        let marked = |bytes: &mut Vec<u8>, record: u32| {
            bytes.push(1);
            bytes.extend_from_slice(&u64::from(record).to_le_bytes());
            if self.reference_form == FixtureReferenceForm::Typed {
                let guid = if self
                    .table()
                    .iter()
                    .any(|(operation, _)| *operation == record)
                {
                    "2CA5A1CD-C99B-4C9B-91AF-57989148E841"
                } else if self
                    .table()
                    .iter()
                    .any(|(_, selection)| *selection == record)
                {
                    "9716F783-676D-42E0-93F9-EBF273E7C035"
                } else if self.companions.contains(&record) {
                    crate::design::decode::body_consumers::REMOVE_BODY_TYPE_GUID
                } else {
                    "D26351F0-5940-4D23-AA20-2C35475A6D9E"
                };
                bytes.extend_from_slice(&36u32.to_le_bytes());
                bytes.extend_from_slice(guid.as_bytes());
            }
            bytes.extend_from_slice(&[0; 2]);
        };
        let marked_list = |bytes: &mut Vec<u8>, records: &[u32]| {
            bytes.extend_from_slice(&(u32::try_from(records.len()).unwrap()).to_le_bytes());
            for record in records {
                marked(bytes, *record);
            }
        };
        let tool_operations: Vec<u32> =
            self.tools.iter().map(|(operation, _)| *operation).collect();
        let consumed = self.consumed.clone().unwrap_or_else(|| {
            if self.keep_tools == 0 && self.companions.is_empty() {
                let mut seen = std::collections::HashSet::new();
                self.tools
                    .iter()
                    .map(|(_, selection)| self.body_node(*selection))
                    .filter(|node| seen.insert(*node))
                    .collect()
            } else {
                Vec::new()
            }
        });
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"412", 90);
        bytes.extend_from_slice(&[0; 9]);
        if self.property_block {
            bytes.push(1);
            bytes.extend_from_slice(&0u32.to_le_bytes());
        } else {
            bytes.push(0);
        }
        bytes.extend_from_slice(&self.operation.to_le_bytes());
        marked_list(&mut bytes, &self.companions);
        bytes.push(self.keep_tools);
        bytes.push(self.new_component);
        bytes.extend_from_slice(
            &(u32::try_from(1 + self.further_operation_entries.len()).unwrap()).to_le_bytes(),
        );
        if self.optional_reference {
            marked(&mut bytes, 377);
        } else {
            bytes.push(0);
        }
        let identity_at = bytes.len();
        bytes.extend_from_slice(&306u64.to_le_bytes());
        for entry in &self.further_operation_entries {
            match entry {
                Some(record) => marked(&mut bytes, *record),
                None => bytes.push(0),
            }
            bytes.extend_from_slice(&305u64.to_le_bytes());
        }
        marked_list(
            &mut bytes,
            self.listed_tools.as_deref().unwrap_or(&tool_operations),
        );
        for list in &self.middle_lists {
            marked_list(&mut bytes, list);
        }
        if !self.omit_consumed {
            marked_list(&mut bytes, &consumed);
        }
        marked_list(&mut bytes, &[self.listed_target.unwrap_or(self.target.0)]);
        bytes.extend_from_slice(&self.guid_units.to_le_bytes());
        for unit in "00000000-0000-0000-0000-000000000000"
            .bytes()
            .take(usize::try_from(self.guid_units).unwrap())
        {
            bytes.extend_from_slice(&[unit, 0]);
        }
        bytes.resize(bytes.len() + self.guid_tail_zeros, 0);
        if let Some(kept) = self.truncated_identity {
            bytes.truncate(identity_at + kept);
        }
        let table = self.table();
        bytes.extend_from_slice(&(u32::try_from(table.len() * 2).unwrap()).to_le_bytes());
        for (operation, selection) in &table {
            marked(&mut bytes, *operation);
            marked(&mut bytes, *selection);
        }
        bytes.extend_from_slice(&5u32.to_le_bytes());
        lp_utf16(&mut bytes, "Combiner");
        if self.reference_form == FixtureReferenceForm::Typed {
            bytes.extend_from_slice(&2u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 15]);
            marked(&mut bytes, 97);
            bytes.extend_from_slice(&4u32.to_le_bytes());
            bytes.extend_from_slice(&64u32.to_le_bytes());
            bytes.extend_from_slice(&0.25f64.to_le_bytes());
            bytes.extend_from_slice(&64u32.to_le_bytes());
            marked(&mut bytes, 98);
            bytes.extend_from_slice(&[0; 2]);
            marked(&mut bytes, 99);
            bytes.extend_from_slice(&[0; 2]);
        } else {
            let mut tail = [0; 78];
            tail[0..4].copy_from_slice(&2u32.to_le_bytes());
            tail[31..35].copy_from_slice(&4u32.to_le_bytes());
            bytes.extend_from_slice(&tail);
        }
        indexed_header(&mut bytes, *b"258", 90);
        for (operation, selection) in &table {
            indexed_header(&mut bytes, *b"342", *operation);
            if (*operation, *selection) == self.target {
                bytes.extend_from_slice(&[0; 10]);
                bytes.extend_from_slice(&1u32.to_le_bytes());
            } else {
                bytes.extend_from_slice(&[0; 9]);
                bytes.push(1);
                bytes.extend_from_slice(&1u32.to_le_bytes());
                bytes.extend_from_slice(&24u32.to_le_bytes());
                bytes.extend_from_slice(b"DcFeatureOperationIdFlag");
                bytes.extend_from_slice(&23u32.to_le_bytes());
                bytes.extend_from_slice(b"IntrinsicMetaTypeuint64");
                let tool = self.tools.iter().position(|(tool, _)| tool == operation);
                let identity = tool.and_then(|tool| self.tool_identities.get(tool));
                bytes.extend_from_slice(&identity.unwrap_or(&306).to_le_bytes());
                bytes.extend_from_slice(&1u32.to_le_bytes());
            }
            marked(&mut bytes, *selection);
            indexed_header(&mut bytes, *b"258", *operation);
            indexed_header(&mut bytes, *b"366", *selection);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&304u64.to_le_bytes());
            bytes.extend_from_slice(&33u32.to_le_bytes());
            marked(&mut bytes, selection + 3);
            bytes.extend_from_slice(&1u32.to_le_bytes());
            lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000001");
            lp_utf16(&mut bytes, "10000000-0000-0000-0000-000000000001");
            bytes.extend_from_slice(&2u32.to_le_bytes());
            bytes.extend_from_slice(&self.selection_word.to_le_bytes());
            marked_list(&mut bytes, &[selection + 50]);
            let node = self.body_node(*selection);
            let mut nodes = vec![node; self.node_entries];
            if *operation == self.tools[0].0 {
                nodes.extend(&self.further_tool_nodes);
            }
            marked_list(&mut bytes, &nodes);
            bytes.extend_from_slice(&9u32.to_le_bytes());
            indexed_header(&mut bytes, *b"258", *selection);
            if node != selection + 100 {
                continue;
            }
            indexed_header(&mut bytes, *b"304", node);
            bytes.extend_from_slice(&[0; 10]);
            lp_utf16(&mut bytes, "20000000-0000-0000-0000-000000000001");
            bytes.push(1);
            bytes.push(self.node_flag);
            marked(&mut bytes, selection + 150);
            marked(&mut bytes, selection + 200);
            bytes.resize(bytes.len() + self.node_trailing_bytes, 0);
            indexed_header(&mut bytes, *b"258", node);
        }
        let mut companion_records = self.companions.clone();
        companion_records.sort_unstable();
        companion_records.dedup();
        if self.companion_record == CompanionRecord::Absent {
            companion_records.clear();
        }
        for companion in companion_records {
            indexed_header(&mut bytes, *b"412", companion);
            bytes.extend_from_slice(&[0; 10]);
            lp_utf16(&mut bytes, self.companion_guid);
            bytes.extend_from_slice(&self.companion_guid_tail);
            if self.companion_record == CompanionRecord::Table {
                let selections = self.companion_selections.clone().unwrap_or_else(|| {
                    self.tools.iter().map(|(_, selection)| *selection).collect()
                });
                marked_list(&mut bytes, &selections);
            }
            indexed_header(&mut bytes, *b"258", companion);
        }
        for node in &self.created_nodes {
            indexed_header(&mut bytes, *b"304", *node);
            bytes.extend_from_slice(&[0; 10]);
            lp_utf16(&mut bytes, "20000000-0000-0000-0000-000000000002");
            bytes.push(0);
            bytes.push(self.node_flag);
            marked(&mut bytes, node + 50);
            marked(&mut bytes, 90);
            indexed_header(&mut bytes, *b"258", *node);
        }
        bytes
    }

    /// The browser-node record that the body selection `selection` names.
    fn body_node(&self, selection: u32) -> u32 {
        match (&self.tools[..], self.tool_bodies) {
            ([(_, first), .., (_, last)], FixtureToolBodies::LastRepeatsFirst)
                if selection == *last =>
            {
                first + 100
            }
            _ => selection + 100,
        }
    }

    /// Name `nodes` in the second middle list as bodies the Combine creates.
    fn creating(mut self, nodes: Vec<u32>) -> Self {
        self.created_nodes.clone_from(&nodes);
        self.middle_lists[1] = nodes;
        self
    }

    fn decode(&self) -> Option<DesignCombineOperation> {
        self.decode_with_losses().0
    }

    fn decode_with_losses(&self) -> (Option<DesignCombineOperation>, Vec<LossNote>) {
        let types = self
            .companions
            .iter()
            .map(|record| (u64::from(*record), (self.companion_type, 0)))
            .collect();
        let list_form = ListForm {
            middle: self.stated_lists,
            guid_tail: self.guid_tail,
        };
        decode_combine_frame_with(&self.bytes(), &types, list_form)
    }
}

fn decode_combine_frame(bytes: &[u8]) -> Option<DesignCombineOperation> {
    decode_combine_frame_with(
        bytes,
        &crate::design::decode::meta::StreamTypes::default(),
        UNSTATED,
    )
    .0
}

fn decode_combine_frame_with(
    bytes: &[u8],
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    list_form: ListForm,
) -> (Option<DesignCombineOperation>, Vec<LossNote>) {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let class_tag = crate::records::references::DesignClassTag::try_from("412".to_owned()).unwrap();
    let scope = parse_parameter_scope_with_type_guid(
        bytes,
        &records,
        90,
        &class_tag,
        0,
        Some("2A94257F-2020-4B19-9A68-103A2672F1B7"),
    )
    .unwrap()
    .expect("Combine scope");
    let mut losses = Vec::new();
    let operation = exact_combine_operation(
        bytes,
        &records,
        &scope,
        (stream_types, list_form),
        &mut losses,
    )
    .unwrap();
    (operation, losses)
}

#[test]
fn operand_list_prologue_reads_zero_based_operation_and_keep_tools() {
    use crate::records::feature::combine::BooleanKind;
    for (code, expected) in [
        (0, BooleanKind::Join),
        (1, BooleanKind::Cut),
        (2, BooleanKind::Intersect),
    ] {
        for (keep_tools, expected_keep) in [(0, false), (1, true)] {
            let operation = OperandListFixture::new(code, keep_tools)
                .decode()
                .expect("operand-list Combine");
            assert_eq!(operation.form, DesignCombineForm::OperandLists);
            assert_eq!(operation.operation, expected);
            assert_eq!(operation.operation_offset, 21);
            assert_eq!(operation.keep_tools, expected_keep);
            assert_eq!(operation.keep_tools_offset, 29);
            assert_eq!(operation.target_record_index, 94);
            assert_eq!(operation.tools.first.record_index, 92);
        }
    }
    assert_eq!(OperandListFixture::new(3, 0).decode(), None);
    assert_eq!(OperandListFixture::new(0, 2).decode(), None);
}

#[test]
fn operand_list_prologue_takes_its_target_from_any_table_position() {
    for target_position in [0, 1, 2] {
        let mut fixture = OperandListFixture::new(0, 0).two_tools();
        fixture.target_position = target_position;
        let operation = fixture.decode().expect("operand-list Combine");
        assert_eq!(operation.target_record_index, 96);
        assert_eq!(operation.tools.first.record_index, 92);
        assert_eq!(operation.tools.additional[0].record_index, 94);
    }
}

#[test]
fn operand_list_prologue_requires_every_list_to_agree_with_the_table() {
    let two_tools = || OperandListFixture::new(0, 0).two_tools();
    let mut one_listed_tool = two_tools();
    one_listed_tool.listed_tools = Some(vec![91]);
    assert_eq!(one_listed_tool.decode(), None);

    let mut reordered_tools = two_tools();
    reordered_tools.listed_tools = Some(vec![93, 91]);
    assert_eq!(reordered_tools.decode(), None);

    let mut one_valid_of_two = two_tools();
    one_valid_of_two.listed_tools = Some(vec![91, 95]);
    assert_eq!(one_valid_of_two.decode(), None);

    let mut target_names_tool = two_tools();
    target_names_tool.listed_target = Some(91);
    assert_eq!(target_names_tool.decode(), None);

    let mut one_consumed_of_two = two_tools();
    one_consumed_of_two.consumed = Some(vec![192]);
    assert_eq!(one_consumed_of_two.decode(), None);

    let mut kept_tool_consumed = OperandListFixture::new(0, 1);
    kept_tool_consumed.consumed = Some(vec![192]);
    assert_eq!(kept_tool_consumed.decode(), None);

    let mut unkept_tool_not_consumed = OperandListFixture::new(0, 0);
    unkept_tool_not_consumed.consumed = Some(Vec::new());
    assert_eq!(unkept_tool_not_consumed.decode(), None);

    let mut short_guid = OperandListFixture::new(0, 0);
    short_guid.guid_units = 35;
    assert_eq!(short_guid.decode(), None);

    let mut gap_before_table = OperandListFixture::new(0, 0);
    gap_before_table.guid_tail_zeros = 4;
    assert_eq!(gap_before_table.decode(), None);
}

#[test]
fn operand_list_prologue_rejects_nonzero_fixed_fields() {
    for (offset, value) in [
        (11, 1),
        (19, 1),
        (30, 1),
        (31, 0),
        (35, 0),
        (44, 1),
        (45, 1),
    ] {
        let mut bytes = OperandListFixture::new(1, 0).bytes();
        bytes[offset] = value;
        assert_eq!(decode_combine_frame(&bytes), None, "offset {offset}");
    }
    let mut bytes = OperandListFixture::new(1, 0).bytes();
    bytes[36..44].fill(0);
    assert_eq!(decode_combine_frame(&bytes), None);
}

#[test]
fn operand_list_prologue_admits_any_operation_identity_value() {
    let mut bytes = OperandListFixture::new(1, 0).bytes();
    bytes[46..54].copy_from_slice(&0x1234u64.to_le_bytes());
    assert_eq!(
        decode_combine_frame(&bytes).map(|operation| operation.form),
        Some(DesignCombineForm::OperandLists)
    );
}

/// Decode an operand-list frame and return the loss codes, after checking
/// that its tool list is read after the last operation entry.
fn operation_entry_codes(bytes: &[u8]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    let (operation, losses) = decode_combine_frame_with(
        bytes,
        &crate::design::decode::meta::StreamTypes::default(),
        UNSTATED,
    );
    let operation = operation.expect("operand-list Combine");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Cut
    );
    assert_eq!(operation.target_record_index, 96);
    assert_eq!(operation.tools.iter().count(), 2);
    losses.into_iter().map(|loss| loss.code).collect()
}

#[test]
fn operand_list_prologue_reads_one_operation_entry_for_each_tool_operation() {
    for (first_present, tool_identities) in [(false, [305, 306]), (true, [306, 305])] {
        let mut fixture = OperandListFixture::new(1, 0).two_tools();
        fixture.optional_reference = first_present;
        fixture.further_operation_entries = vec![Some(378)];
        fixture.tool_identities = tool_identities.to_vec();
        assert_eq!(operation_entry_codes(&fixture.bytes()), []);
    }
}

#[test]
fn operand_list_prologue_reports_operation_entries_that_do_not_name_the_tool_operations() {
    let assumed = [F3dLossCode::FeatureCombineOperationEntriesAssumed.kind()];
    for (first_present, further) in [
        (true, vec![None]),
        (true, vec![Some(378)]),
        (false, vec![None, Some(378)]),
    ] {
        let mut fixture = OperandListFixture::new(1, 0).two_tools();
        fixture.optional_reference = first_present;
        fixture.further_operation_entries = further;
        assert_eq!(operation_entry_codes(&fixture.bytes()), assumed);
    }

    let mut fixture = OperandListFixture::new(1, 0).two_tools();
    fixture.optional_reference = false;
    fixture.further_operation_entries = vec![Some(378)];
    fixture.tool_identities = vec![305, 306];
    let mut bytes = fixture.bytes();
    let first_identity = 36;
    let identity = u64::from_le_bytes(
        bytes[first_identity..first_identity + 8]
            .try_into()
            .unwrap(),
    );
    bytes[first_identity..first_identity + 8].copy_from_slice(&(identity + 1).to_le_bytes());
    assert_eq!(operation_entry_codes(&bytes), assumed);
}

#[test]
fn a_truncated_operation_identity_reads_the_standard_prologue_with_a_loss() {
    for first_present in [true, false] {
        let mut fixture = OperandListFixture::new(1, 0);
        fixture.property_block = true;
        fixture.optional_reference = first_present;
        fixture.truncated_identity = Some(4);
        let (operation, losses) = fixture.decode_with_losses();
        assert_eq!(
            operation.map(|operation| operation.form),
            Some(DesignCombineForm::Standard),
            "first reference present: {first_present}"
        );
        assert_eq!(
            losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
            [F3dLossCode::FeatureCombinePrologueAssumed.kind()],
            "first reference present: {first_present}"
        );
    }
}

#[test]
fn repeated_tool_body_is_consumed_once() {
    let mut fixture = OperandListFixture::new(1, 0).two_tools();
    fixture.optional_reference = false;
    fixture.further_operation_entries = vec![Some(378)];
    fixture.tool_bodies = FixtureToolBodies::LastRepeatsFirst;
    let operation = fixture.decode().expect("operand-list Combine");
    assert_eq!(operation.consumed_body_nodes, [192]);
    assert_eq!(
        operation
            .tools
            .iter()
            .map(|tool| tool.body_node.map(|node| node.record_index))
            .collect::<Vec<_>>(),
        [Some(192), Some(192)]
    );

    fixture.consumed = Some(vec![192, 192]);
    assert_eq!(fixture.decode(), None);
}

#[test]
fn operand_list_selections_name_their_browser_nodes() {
    let node = |selection: u32| DesignCombineBodyNode {
        record_index: selection + 100,
        body_entity_suffix: selection + 150,
        creating_scope_record_index: selection + 200,
    };
    for (node_flag, selection_word) in [(0, 0), (1, 0), (1, 1)] {
        let mut fixture = OperandListFixture::new(0, 0).two_tools();
        fixture.node_flag = node_flag;
        fixture.selection_word = selection_word;
        let operation = fixture.decode().expect("operand-list Combine");
        assert_eq!(operation.target_body_node, Some(node(96)));
        assert_eq!(operation.tools.first.body_node, Some(node(92)));
        assert_eq!(operation.tools.additional[0].body_node, Some(node(94)));
    }
}

#[test]
fn operand_list_keeps_its_operation_when_a_browser_node_is_not_exact() {
    let mut invalid_flag = OperandListFixture::new(1, 0);
    invalid_flag.node_flag = 2;
    let mut two_entries = OperandListFixture::new(1, 0);
    two_entries.node_entries = 2;
    let mut no_entry = OperandListFixture::new(1, 0);
    no_entry.node_entries = 0;
    let mut trailing_bytes = OperandListFixture::new(1, 0);
    trailing_bytes.node_trailing_bytes = 1;
    let mut invalid_word = OperandListFixture::new(1, 0);
    invalid_word.selection_word = 2;
    for fixture in [
        invalid_flag,
        two_entries,
        no_entry,
        trailing_bytes,
        invalid_word,
    ] {
        let operation = fixture.decode().expect("operand-list Combine");
        assert_eq!(
            operation.operation,
            crate::records::feature::combine::BooleanKind::Cut
        );
        assert_eq!(operation.target_body_node, None);
        assert_eq!(operation.tools.first.body_node, None);
    }
}

#[test]
fn byte_twenty_of_the_operand_list_prologue_is_the_property_block_presence() {
    let mut empty_block = OperandListFixture::new(2, 0);
    empty_block.property_block = true;
    let operation = empty_block.decode().expect("operand-list Combine");
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Intersect
    );
    assert_eq!(operation.operation_offset, 25);
    assert_eq!(operation.keep_tools_offset, 33);

    let mut fields_not_shifted = OperandListFixture::new(0, 0).bytes();
    fields_not_shifted[20] = 1;
    assert_eq!(decode_combine_frame(&fields_not_shifted), None);
    let mut nonempty_block = empty_block.bytes();
    nonempty_block[21] = 1;
    assert_eq!(decode_combine_frame(&nonempty_block), None);
    let mut presence_two = OperandListFixture::new(0, 0).bytes();
    presence_two[20] = 2;
    assert_eq!(decode_combine_frame(&presence_two), None);
}

#[test]
fn operand_list_companions_remove_the_tools_of_a_consuming_combine() {
    let companion = |property_block: bool, companions: Vec<u32>| {
        let mut fixture = OperandListFixture::new(0, 0).two_tools();
        fixture.property_block = property_block;
        fixture.companions = companions;
        fixture
    };
    for (property_block, companions, operation_offset, keep_tools_offset) in [
        (false, vec![500], 21, 40),
        (true, vec![500], 25, 44),
        (false, vec![500, 501], 21, 51),
    ] {
        let operation = companion(property_block, companions)
            .decode()
            .expect("Combine with companions");
        assert_eq!(operation.form, DesignCombineForm::OperandLists);
        assert_eq!(
            operation.operation,
            crate::records::feature::combine::BooleanKind::Join
        );
        assert_eq!(operation.operation_offset, operation_offset);
        assert!(!operation.keep_tools);
        assert_eq!(operation.keep_tools_offset, keep_tools_offset);
        assert_eq!(operation.target_record_index, 96);
        assert_eq!(
            operation
                .tools
                .iter()
                .map(|tool| tool.record_index)
                .collect::<Vec<_>>(),
            [92, 94]
        );
    }
    let mut two_lists = companion(true, vec![500]);
    two_lists.omit_consumed = true;
    assert_eq!(
        two_lists
            .decode()
            .map(|operation| operation.keep_tools_offset),
        Some(44)
    );

    let mut other_type = companion(false, vec![500]);
    other_type.companion_type = crate::design::decode::body_consumers::COMBINE_TYPE_GUID;
    let unregistered = companion(false, vec![500]).bytes();
    let mut kept_tools = companion(false, vec![500]);
    kept_tools.keep_tools = 1;
    let mut consumed_tools = companion(false, vec![500]);
    consumed_tools.consumed = Some(vec![192, 194]);
    let mut new_component = companion(true, vec![500]);
    new_component.new_component = 1;
    let mut other_guid = companion(false, vec![500]);
    other_guid.companion_guid = "00000000-0000-0000-0000-000000000001";
    let mut guid_without_zeros = companion(false, vec![500]);
    guid_without_zeros.companion_guid_tail = [7; 3];
    let mut guid_without_table = companion(false, vec![500]);
    guid_without_table.companion_record = CompanionRecord::NoTable;
    let repeated = companion(false, vec![500, 500]);
    for fixture in [
        other_type,
        kept_tools,
        consumed_tools,
        new_component,
        other_guid,
        guid_without_zeros,
        guid_without_table,
        repeated,
    ] {
        assert_eq!(fixture.decode(), None);
    }
    assert_eq!(decode_combine_frame(&unregistered), None);
    let mut without_record = companion(false, vec![500]);
    without_record.companion_record = CompanionRecord::Absent;
    let (operation, losses) = without_record.decode_with_losses();
    assert_eq!(operation, None);
    assert_eq!(
        losses
            .iter()
            .map(|loss| (
                loss.code.clone(),
                loss.message.contains("primary and one paired header")
            ))
            .collect::<Vec<_>>(),
        [(F3dLossCode::FeatureCombineOperandListRefused.kind(), true)]
    );
    for (offset, value) in [(25, 1), (28, 1)] {
        let mut count_without_references = OperandListFixture::new(1, 0).bytes();
        count_without_references[offset] = value;
        assert_eq!(
            decode_combine_frame(&count_without_references),
            None,
            "offset {offset}"
        );
    }
}

#[test]
fn a_companion_that_does_not_select_every_tool_keeps_the_combine_with_a_loss() {
    let consumption = |fixture: &OperandListFixture| {
        let (operation, losses) = fixture.decode_with_losses();
        let operation = operation.expect("Combine with a companion");
        assert!(!operation.keep_tools);
        losses
            .into_iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureCombineToolConsumptionAssumed.kind())
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
    };
    let mut fixture = OperandListFixture::new(0, 0).two_tools();
    fixture.companions = vec![500];
    assert!(consumption(&fixture).is_empty());

    for (selections, expected) in [
        (vec![92], "confirms tool selections 94"),
        (
            vec![92, 94, 96],
            "companion body selections 96 name no tool",
        ),
        (vec![93], "confirms tool selections 92, 94"),
    ] {
        fixture.companion_selections = Some(selections);
        let messages = consumption(&fixture);
        assert!(
            matches!(&messages[..], [message] if message.contains(expected)),
            "{messages:?}"
        );
    }
}

#[test]
fn operand_list_first_middle_list_is_empty_and_the_second_names_created_bodies() {
    // The browser node of the tool names another creating scope.
    for omit_consumed in [false, true] {
        let mut fixture = OperandListFixture::new(0, 0);
        fixture.companions = vec![500];
        fixture.omit_consumed = omit_consumed;
        assert!(fixture.decode().is_some(), "{omit_consumed}");
        fixture.middle_lists[0] = vec![192];
        assert_eq!(fixture.decode(), None, "{omit_consumed}");
    }
    let created = OperandListFixture::new(0, 0).creating(vec![600]);
    assert_eq!(
        created
            .decode()
            .map(|operation| (operation.created_body_nodes, operation.consumed_body_nodes)),
        Some((vec![600], vec![192]))
    );
    let mut tool_node = OperandListFixture::new(0, 0);
    tool_node.middle_lists[1] = vec![192];
    assert_eq!(tool_node.decode(), None);
    let repeated = OperandListFixture::new(0, 0).creating(vec![600, 600]);
    assert_eq!(repeated.decode(), None);
    let mut two_lists = OperandListFixture::new(0, 0).creating(vec![600]);
    two_lists.companions = vec![500];
    two_lists.omit_consumed = true;
    assert_eq!(two_lists.decode(), None);
}

#[test]
fn an_intersect_names_its_extra_result_bodies_and_its_consumed_tool() {
    let fixture = OperandListFixture::new(2, 0).creating(vec![600, 601]);
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("operand-list Intersect");
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Intersect
    );
    assert!(!operation.keep_tools);
    assert_eq!(operation.created_body_nodes, [600, 601]);
    assert_eq!(operation.consumed_body_nodes, [192]);
    assert!(losses.is_empty(), "{losses:?}");

    let mut kept = OperandListFixture::new(2, 1).creating(vec![600]);
    kept.consumed = Some(Vec::new());
    let operation = kept
        .decode()
        .expect("operand-list Intersect with kept tools");
    assert!(operation.keep_tools);
    assert_eq!(operation.created_body_nodes, [600]);
    assert!(operation.consumed_body_nodes.is_empty());
}

#[test]
fn a_companion_removes_the_tools_that_the_consumed_body_list_omits() {
    let mut fixture = OperandListFixture::new(0, 0).two_tools();
    fixture.companions = vec![500];
    fixture.consumed = Some(vec![194]);
    fixture.companion_selections = Some(vec![92]);
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("Combine with a companion");
    assert!(!operation.keep_tools);
    assert_eq!(operation.consumed_body_nodes, [194]);
    assert!(losses.is_empty(), "{losses:?}");

    fixture.companion_selections = Some(vec![94]);
    let (operation, losses) = fixture.decode_with_losses();
    assert!(operation.is_some());
    assert!(
        matches!(
            &losses[..],
            [loss] if loss.code == F3dLossCode::FeatureCombineToolConsumptionAssumed.kind()
                && loss.message.contains("confirms tool selections 92")
        ),
        "{losses:?}"
    );

    let mut out_of_order = OperandListFixture::new(0, 0).two_tools();
    out_of_order.consumed = Some(vec![194, 192]);
    assert_eq!(out_of_order.decode(), None);
    let mut other_node = OperandListFixture::new(0, 0).two_tools();
    other_node.companions = vec![500];
    other_node.consumed = Some(vec![196]);
    assert_eq!(other_node.decode(), None);
}

#[test]
fn a_byte_twenty_frame_reports_the_prologue_it_assumes() {
    let codes =
        |losses: Vec<LossNote>| losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
    let mut fixture = OperandListFixture::new(1, 0);
    fixture.property_block = true;
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("operand-list reading");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Cut
    );
    assert!(!operation.keep_tools);
    assert!(losses.is_empty(), "{losses:?}");

    let mut intersect = OperandListFixture::new(2, 0);
    intersect.property_block = true;
    let mut companion = OperandListFixture::new(1, 0);
    companion.property_block = true;
    companion.companions = vec![500];
    for (name, fixture) in [("intersect", intersect), ("companion", companion)] {
        let (operation, losses) = fixture.decode_with_losses();
        assert_eq!(
            operation.map(|operation| operation.form),
            Some(DesignCombineForm::OperandLists),
            "{name}"
        );
        assert!(losses.is_empty(), "{name}");
    }

    fixture.listed_target = Some(999);
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("standard reading");
    assert_eq!(operation.form, DesignCombineForm::Standard);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Join
    );
    assert!(operation.keep_tools);
    assert_eq!(
        codes(losses),
        [F3dLossCode::FeatureCombinePrologueAssumed.kind()]
    );
}

#[test]
fn a_frame_whose_lists_name_its_operands_keeps_main_reading_when_a_field_contradicts_it() {
    let contradicting = |property_block: bool| {
        let mut invalid_keep_tools = OperandListFixture::new(0, 2);
        invalid_keep_tools.property_block = property_block;
        let mut unconsumed_tools = OperandListFixture::new(0, 0);
        unconsumed_tools.property_block = property_block;
        unconsumed_tools.consumed = Some(Vec::new());
        let mut new_component_without_node = OperandListFixture::new(1, 1);
        new_component_without_node.property_block = property_block;
        new_component_without_node.new_component = 1;
        let mut new_component_two = OperandListFixture::new(1, 1);
        new_component_two.property_block = property_block;
        new_component_two.new_component = 2;
        new_component_two.middle_lists[1] = vec![194, 194];
        [
            ("keep-tools", invalid_keep_tools),
            ("consumed", unconsumed_tools),
            ("new component without a node", new_component_without_node),
            ("new component two", new_component_two),
        ]
    };
    for (name, fixture) in contradicting(true) {
        let (operation, losses) = fixture.decode_with_losses();
        assert_eq!(
            operation.map(|operation| operation.form),
            Some(DesignCombineForm::Standard),
            "{name}"
        );
        assert_eq!(
            losses
                .iter()
                .map(|loss| (
                    loss.code.clone(),
                    loss.message.contains("its lists name its operands")
                ))
                .collect::<Vec<_>>(),
            [(F3dLossCode::FeatureCombinePrologueAssumed.kind(), true)],
            "{name}"
        );
    }
    let invalid_operation = OperandListFixture::new(5, 0);
    for (name, fixture) in contradicting(false)
        .into_iter()
        .chain([("operation", invalid_operation)])
    {
        let (operation, losses) = fixture.decode_with_losses();
        assert_eq!(operation, None, "{name}");
        assert_eq!(
            losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
            [F3dLossCode::FeatureCombineOperandListRefused.kind()],
            "{name}"
        );
    }
}

#[test]
fn a_combine_that_places_its_result_in_a_new_component_names_its_created_bodies() {
    let codes =
        |losses: Vec<LossNote>| losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
    let mut kept_tools = OperandListFixture::new(1, 1).creating(vec![600]);
    kept_tools.property_block = true;
    kept_tools.new_component = 1;
    let (operation, losses) = kept_tools.decode_with_losses();
    let operation = operation.expect("operand-list reading");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Cut
    );
    assert!(operation.keep_tools);
    assert_eq!(
        operation.destination,
        crate::records::feature::combine::DesignCombineDestination::NewComponent {
            browser_node_record_index: Some(600),
        }
    );
    assert_eq!(
        codes(losses),
        [F3dLossCode::FeatureCombineComponentDestinationAssumed.kind()]
    );

    let mut target_node = OperandListFixture::new(1, 1);
    target_node.property_block = true;
    target_node.new_component = 1;
    target_node.middle_lists[1] = vec![194];
    assert_eq!(
        target_node.decode().map(|operation| operation.form),
        Some(DesignCombineForm::Standard)
    );

    let mut companion = OperandListFixture::new(0, 0)
        .two_tools()
        .creating(vec![600, 601]);
    companion.property_block = true;
    companion.companions = vec![500];
    companion.new_component = 1;
    let mut two_lists = OperandListFixture::new(0, 0).two_tools();
    two_lists.property_block = true;
    two_lists.companions = vec![500];
    two_lists.omit_consumed = true;
    two_lists.new_component = 1;
    for (name, fixture) in [("companion", companion), ("two lists", two_lists)] {
        let (operation, losses) = fixture.decode_with_losses();
        let operation = operation.expect("readable component request");
        assert_eq!(
            operation.operation,
            crate::records::feature::combine::BooleanKind::Join,
            "{name}"
        );
        assert_eq!(
            operation.destination,
            crate::records::feature::combine::DesignCombineDestination::NewComponent {
                browser_node_record_index: if name == "companion" { Some(600) } else { None },
            }
        );
        if name == "companion" {
            assert_eq!(operation.created_body_nodes, [600, 601]);
            assert!(operation.consumed_body_nodes.is_empty());
        }
        assert_eq!(
            codes(losses),
            [F3dLossCode::FeatureCombineComponentDestinationAssumed.kind()],
            "{name}"
        );
    }
}

#[test]
fn combine_two_middle_lists_preserve_consumed_tools_in_source_order() {
    use crate::records::feature::combine::BooleanKind;

    for (code, expected) in [
        (0, BooleanKind::Join),
        (1, BooleanKind::Cut),
        (2, BooleanKind::Intersect),
    ] {
        for keep in [false, true] {
            let mut fixture = OperandListFixture::new(code, u8::from(keep)).two_tools();
            fixture.omit_consumed = true;
            fixture.middle_lists[1] = if keep { vec![] } else { vec![192, 194] };
            let (operation, losses) = fixture.decode_with_losses();
            let operation = operation.unwrap();
            assert_eq!(operation.form, DesignCombineForm::OperandLists);
            assert_eq!(operation.operation, expected);
            assert_eq!(operation.keep_tools, keep);
            assert!(operation.created_body_nodes.is_empty());
            assert_eq!(
                operation.consumed_body_nodes,
                if keep { vec![] } else { vec![192, 194] }
            );
            assert_eq!(operation.target_record_index, 96);
            assert_eq!(
                operation.target_body_node,
                Some(DesignCombineBodyNode {
                    record_index: 196,
                    body_entity_suffix: 246,
                    creating_scope_record_index: 296,
                })
            );
            assert_eq!(
                operation.tools.first.body_node,
                Some(DesignCombineBodyNode {
                    record_index: 192,
                    body_entity_suffix: 242,
                    creating_scope_record_index: 292,
                })
            );
            assert_eq!(
                operation.tools.additional[0].body_node,
                Some(DesignCombineBodyNode {
                    record_index: 194,
                    body_entity_suffix: 244,
                    creating_scope_record_index: 294,
                })
            );
            assert_eq!(
                operation
                    .tools
                    .iter()
                    .map(|tool| tool.record_index)
                    .collect::<Vec<_>>(),
                [92, 94]
            );
            assert_eq!(
                losses
                    .iter()
                    .map(|loss| loss.code.clone())
                    .collect::<Vec<_>>(),
                [F3dLossCode::FeatureCombineMiddleListOmittedAssumed.kind()]
            );
        }
    }
}

#[test]
fn combine_lists_of_base_version_one_are_created_and_consumed_bodies() {
    for keep in [false, true] {
        let mut fixture = OperandListFixture::new(0, u8::from(keep)).two_tools();
        fixture.omit_consumed = true;
        fixture.stated_lists = MiddleLists::Two;
        fixture.property_block = true;
        fixture.new_component = 1;
        fixture.created_nodes = vec![600];
        fixture.middle_lists = [vec![600], if keep { vec![] } else { vec![192, 194] }];
        let (operation, losses) = fixture.decode_with_losses();
        let operation = operation.expect("two-list Combine");
        assert_eq!(operation.created_body_nodes, [600]);
        assert_eq!(
            operation.consumed_body_nodes,
            if keep { vec![] } else { vec![192, 194] }
        );
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::FeatureCombineMiddleListOmittedAssumed.kind()));
    }
}

#[test]
fn combine_lists_of_another_count_than_the_base_version_states_are_not_read() {
    let mut two = OperandListFixture::new(0, 0).two_tools();
    two.omit_consumed = true;
    two.middle_lists[1] = vec![192, 194];
    let three = OperandListFixture::new(0, 0).two_tools();
    for (mut fixture, own, other) in [
        (two, MiddleLists::Two, MiddleLists::Three),
        (three, MiddleLists::Three, MiddleLists::Two),
    ] {
        fixture.stated_lists = own;
        let operation = fixture.decode().expect("the stated count");
        assert_eq!(operation.form, DesignCombineForm::OperandLists);
        fixture.stated_lists = other;
        assert!(fixture
            .decode()
            .is_none_or(|operation| operation.form != DesignCombineForm::OperandLists));
    }
}

#[test]
fn combine_lists_of_base_version_one_name_created_bodies_without_a_component_request() {
    let mut fixture = OperandListFixture::new(0, 0).two_tools();
    fixture.omit_consumed = true;
    fixture.stated_lists = MiddleLists::Two;
    fixture.property_block = true;
    fixture.created_nodes = vec![600, 700];
    fixture.middle_lists = [vec![600, 700], vec![192, 194]];
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("two-list Combine");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(operation.created_body_nodes, [600, 700]);
    assert_eq!(operation.consumed_body_nodes, [192, 194]);
    assert!(losses.is_empty(), "{losses:?}");

    fixture.middle_lists[0] = vec![192, 700];
    assert_refused_in_favor_of_the_standard_prologue(&fixture);
}

/// Check that a frame in the overlap is read in the standard prologue with
/// the loss that names the assumption.
fn assert_refused_in_favor_of_the_standard_prologue(fixture: &OperandListFixture) {
    let (operation, losses) = fixture.decode_with_losses();
    assert_eq!(
        operation.map(|operation| operation.form),
        Some(DesignCombineForm::Standard)
    );
    assert_eq!(
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
        [F3dLossCode::FeatureCombinePrologueAssumed.kind()]
    );
}

#[test]
fn a_combine_can_create_more_bodies_than_its_reference_table_has_entries() {
    let nodes = vec![600, 700, 800, 900, 1000];
    let mut fixture = OperandListFixture::new(1, 1).creating(nodes.clone());
    fixture.property_block = true;
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("operand-list Combine");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Cut
    );
    assert_eq!(operation.created_body_nodes, nodes);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_tool_selection_that_names_two_bodies_consumes_both() {
    let mut fixture = OperandListFixture::new(0, 0);
    fixture.property_block = true;
    fixture.further_tool_nodes = vec![194];
    fixture.consumed = Some(vec![192, 194]);
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("operand-list Combine");
    assert_eq!(operation.form, DesignCombineForm::OperandLists);
    assert_eq!(operation.consumed_body_nodes, [192, 194]);
    assert_eq!(operation.tools.first.body_node, None);
    assert!(losses.is_empty(), "{losses:?}");

    fixture.consumed = Some(vec![192]);
    assert_refused_in_favor_of_the_standard_prologue(&fixture);
}

#[test]
fn version_one_of_the_operation_base_type_stores_one_zero_byte_after_the_guid() {
    for (stated, zeros) in [(GuidTail::One, 1), (GuidTail::Three, 3)] {
        let mut fixture = OperandListFixture::new(1, 0);
        fixture.property_block = true;
        fixture.guid_tail = stated;
        fixture.guid_tail_zeros = zeros;
        let (operation, losses) = fixture.decode_with_losses();
        assert_eq!(
            operation.map(|operation| operation.form),
            Some(DesignCombineForm::OperandLists)
        );
        assert!(losses.is_empty(), "{losses:?}");

        fixture.guid_tail_zeros = 4 - zeros;
        assert_refused_in_favor_of_the_standard_prologue(&fixture);
    }
}

#[test]
fn the_combine_base_type_version_states_the_list_form() {
    const COMBINE: &str = "2A94257F-2020-4B19-9A68-103A2672F1B7";
    const BASE: &str = "2EDC2536-D95B-4469-8ACA-DC07124D9C43";
    let row = |guid, base, version| {
        crate::records::entity_header::SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".into(),
            crate::design::test_support::design_type(guid, base, version, "Fusion", vec![]),
        )
        .unwrap()
    };
    let bytes = OperandListFixture::new(0, 0).bytes();
    let scope = parse_parameter_scope_with_type_guid(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        90,
        &"412".to_owned().try_into().unwrap(),
        0,
        Some(COMBINE),
    )
    .unwrap()
    .unwrap();
    let derived = row(COMBINE, Some(BASE), 1);
    let underived = row(COMBINE, None, 1);
    let bases = [1, 2, 3].map(|version| row(BASE, None, version));
    let of = |rows: &[(u32, &crate::records::entity_header::SegmentType)]| {
        ListForm::of(&scope, &rows.iter().copied().collect())
    };
    assert_eq!(
        of(&[(412, &derived), (300, &bases[0])]).middle,
        MiddleLists::Two
    );
    assert_eq!(
        of(&[(412, &derived), (300, &bases[1])]).middle,
        MiddleLists::Three
    );
    for rows in [
        vec![(412, &derived), (300, &bases[2])],
        vec![(412, &derived)],
        vec![(412, &underived), (300, &bases[0])],
        vec![(413, &derived), (300, &bases[0])],
        vec![(412, &derived), (300, &bases[0]), (301, &bases[1])],
    ] {
        assert_eq!(of(&rows), UNSTATED);
    }
    let operation_bases =
        [1, 4].map(|version| row("A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB", None, version));
    let guid_tail = |base| of(&[(412, &derived), (300, &bases[0]), (301, base)]).guid_tail;
    assert_eq!(guid_tail(&operation_bases[0]), GuidTail::One);
    assert_eq!(guid_tail(&operation_bases[1]), GuidTail::Three);
}

#[test]
fn named_combine_tail_keeps_component_reference_separate_from_destination_node() {
    let mut fixture = OperandListFixture::new(0, 1).creating(vec![700]);
    fixture.property_block = true;
    fixture.new_component = 1;
    let mut bytes = fixture.bytes();
    let parse = |bytes: &[u8]| {
        parse_parameter_scope_with_type_guid(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            90,
            &"412".to_owned().try_into().unwrap(),
            0,
            Some("2A94257F-2020-4B19-9A68-103A2672F1B7"),
        )
        .unwrap()
        .unwrap()
    };
    let original = parse(&bytes);
    let mut tail = Vec::new();
    tail.extend_from_slice(&2u32.to_le_bytes());
    tail.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut tail, "NewBody");
    tail.extend_from_slice(&0u32.to_le_bytes());
    tail.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut tail, 602);
    push_reference_u64(&mut tail, 900);
    tail.extend_from_slice(&4u32.to_le_bytes());
    tail.extend_from_slice(&257u32.to_le_bytes());
    tail.extend_from_slice(&1.25f64.to_le_bytes());
    tail.extend_from_slice(&257u32.to_le_bytes());
    push_reference_u64(&mut tail, 601);
    tail.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut tail, 600);
    tail.extend_from_slice(&[0; 2]);
    assert_eq!(tail.len(), 102);
    bytes.splice(
        usize::try_from(original.feature_ordinal_offset()).unwrap()
            ..usize::try_from(original.paired_byte_offset()).unwrap(),
        tail,
    );
    let scope = parse(&bytes);
    assert_eq!(
        scope
            .combine_named_tail()
            .unwrap()
            .middle
            .as_ref()
            .unwrap()
            .value,
        900
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut losses = Vec::new();
    let operation = exact_combine_operation(
        &bytes,
        &records,
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            UNSTATED,
        ),
        &mut losses,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Join
    );
    assert_eq!(
        operation.destination,
        crate::records::feature::combine::DesignCombineDestination::NewComponent {
            browser_node_record_index: Some(700)
        }
    );
    assert!(operation.keep_tools);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            F3dLossCode::FeatureCombineNamedTailPrologueAssumed.kind(),
            F3dLossCode::FeatureCombineComponentDestinationAssumed.kind(),
        ]
    );
}

#[test]
fn combine_operand_lists_accept_null_and_typed_local_references() {
    for typed_references in [false, true] {
        for optional_reference in [false, true] {
            for companions in [vec![], vec![500]] {
                let mut fixture = OperandListFixture::new(2, 0).two_tools();
                fixture.reference_form = if typed_references {
                    FixtureReferenceForm::Typed
                } else {
                    FixtureReferenceForm::Ordinary
                };
                fixture.optional_reference = optional_reference;
                fixture.companions = companions;
                let (operation, losses) = fixture.decode_with_losses();
                let operation = operation.expect("complete operand lists");
                assert_eq!(operation.form, DesignCombineForm::OperandLists);
                assert_eq!(
                    operation.operation,
                    crate::records::feature::combine::BooleanKind::Intersect
                );
                assert!(!operation.keep_tools);
                assert_eq!(operation.operation_offset, 21);
                assert_eq!(
                    operation.keep_tools_offset,
                    if fixture.companions.is_empty() {
                        29
                    } else if typed_references {
                        80
                    } else {
                        40
                    }
                );
                assert_eq!(operation.target_record_index, 96);
                assert_eq!(
                    operation.target_body_node,
                    Some(DesignCombineBodyNode {
                        record_index: 196,
                        body_entity_suffix: 246,
                        creating_scope_record_index: 296,
                    })
                );
                assert_eq!(
                    operation.tools.first.body_node,
                    Some(DesignCombineBodyNode {
                        record_index: 192,
                        body_entity_suffix: 242,
                        creating_scope_record_index: 292,
                    })
                );
                assert_eq!(
                    operation.tools.additional[0].body_node,
                    Some(DesignCombineBodyNode {
                        record_index: 194,
                        body_entity_suffix: 244,
                        creating_scope_record_index: 294,
                    })
                );
                assert_eq!(
                    operation
                        .tools
                        .iter()
                        .map(|tool| tool.record_index)
                        .collect::<Vec<_>>(),
                    [92, 94]
                );
                assert!(losses.is_empty(), "{losses:?}");
            }
        }
    }
}
