// SPDX-License-Identifier: Apache-2.0

use super::{Member2d, ProfileFrame, Slot, Slots};

pub(super) fn classes(names: &[&'static str]) -> Vec<&'static str> {
    names
        .iter()
        .map(|name| match *name {
            "CLSID_JMPart" => "PartObject",
            "CLSID_JMGroup" => "GrouFeatureObject",
            "CLSID_JMPartOwner" => "JMPartOwner",
            "CLSID_JProfile" => "Profile Object",
            "CLSID_JProfile2d" => "Profile2d Object",
            "CLSID_JLine2d" => "Line Object",
            "CLSID_JCircle2d" => "Circle Object",
            "CLSID_JArc2d" => "Arc Object",
            "CLSID_JHole2d" => "Hole2d Object",
            "CLSID_JMHolePropData" => "Hole Data Holder",
            "CLSID_JPatternProfile" => "Pattern Profile Object",
            "CLSID_JDim" => "JDim Object",
            "CLSID_JMRefAxis" => "ReferenceAxisObject",
            "CLSID_JMTopologyProxy" => "TopologyProxyObject",
            other => other,
        })
        .collect()
}

fn extent_document_as(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
    form: ProfileForm,
) -> Vec<u8> {
    super::extent_document_with_classes(
        function,
        frame,
        members,
        slots,
        &[],
        &classes(&super::EXTENT_CLASSES),
        form,
    )
}

pub(crate) struct OpenExtent<'a> {
    pub(crate) function: &'a str,
    pub(crate) members: &'a [Member2d],
    pub(crate) slots: Slots,
    pub(crate) profile_side: Slot,
    pub(crate) tail: &'a [u8],
    pub(crate) state: u32,
    pub(crate) older: bool,
}

pub(crate) fn open_extent_document(frame: &ProfileFrame, extent: &OpenExtent<'_>) -> Vec<u8> {
    let classes = if extent.older {
        classes(&super::EXTENT_CLASSES)
    } else {
        super::EXTENT_CLASSES.to_vec()
    };
    let form = super::ExtentForm {
        first_member: 200,
        profile_side: extent.profile_side,
        classes: &classes,
        profile: ProfileForm::Current,
        tail: extent.tail,
        state: extent.state,
    };
    super::extent_document_in_form(
        extent.function,
        frame,
        extent.members,
        extent.slots,
        &[],
        &form,
    )
}

pub(crate) fn loft_document(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    guides: &[(ProfileFrame, Vec<Member2d>)],
    form: super::loft::GuideForm,
) -> Vec<u8> {
    super::loft::loft_document_with_classes(
        sections,
        guides,
        Some(44.0),
        form,
        &classes(&super::loft::LOFT_CLASSES),
    )
}

#[derive(Clone, Copy)]
pub(super) enum ProfileForm {
    Current,
    Extended,
    Both,
}

pub(super) fn profile_body(frame: &ProfileFrame, members: u32, plane: u32) -> Vec<u8> {
    use super::profiles::{put_reals, put_words};
    let mut body = vec![0; 312 - 8];
    put_reals(&mut body, 26, &frame.origin);
    put_reals(&mut body, 50, &frame.normal);
    put_reals(&mut body, 74, &frame.x_axis);
    put_words(&mut body, 148, &[members]);
    put_words(&mut body, 300, &[16, 0x8000_0000, plane]);
    body
}

pub(crate) fn extended_extent_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
    current_reference: bool,
) -> Vec<u8> {
    let form = if current_reference {
        ProfileForm::Both
    } else {
        ProfileForm::Extended
    };
    extent_document_as(function, frame, members, slots, form)
}
