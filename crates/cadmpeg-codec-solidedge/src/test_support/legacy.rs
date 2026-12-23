// SPDX-License-Identifier: Apache-2.0

use super::{Member2d, ProfileFrame, Slots};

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

pub(crate) fn extent_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
) -> Vec<u8> {
    super::extent_document_with_classes(
        function,
        frame,
        members,
        slots,
        &[],
        &classes(&super::EXTENT_CLASSES),
        ProfileForm::Current,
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
    WrongMarkers,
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
    super::extent_document_with_classes(
        function,
        frame,
        members,
        slots,
        &[],
        &classes(&super::EXTENT_CLASSES),
        if current_reference {
            ProfileForm::Both
        } else {
            ProfileForm::Extended
        },
    )
}

pub(crate) fn invalid_extended_extent_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
) -> Vec<u8> {
    super::extent_document_with_classes(
        function,
        frame,
        members,
        slots,
        &[],
        &classes(&super::EXTENT_CLASSES),
        ProfileForm::WrongMarkers,
    )
}
