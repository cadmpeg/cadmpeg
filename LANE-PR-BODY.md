## Summary

An assembly stores the geometry that a flexible part follows. Until now cadmpeg read only its circular edges.

- **Straight edges.** A reference of a flexible part states the two ends of a straight edge, in millimetres, in the coordinates of the assembly. A reference to a face can state such an edge too.
- **Flat faces.** A reference to a flat face states its plane.
- **Last component.** The record of the last component is also read where it has no display state name. The geometry of its last reference is read only where nothing else in the rest of the section can be meant.
- **Extrudes up to a face of another document.** The part stores a copy of that face. Where the face is flat, its plane is now the surface witness of the pick, in the coordinates of the part.

Faces on other surfaces stay unread. `design.in-context-copy-unread` is still charged, and its text names what is read.

The first three items add the optional fields `line` and `plane` to the references in the native arena `assembly_flexible_parts`. `docs/formats/sldprt.md` §2.3 and §11.10 describe the stored forms.

## Breaking change

## Checklist

- [ ] Signed off: I certify this PR under the [Developer Certificate of Origin](https://developercertificate.org/). See [CONTRIBUTING.md](../CONTRIBUTING.md).

## Provenance declaration (decoder or format-spec changes only)

I derived this contribution solely by analyzing CAD files I am legally entitled to possess and from publicly available information. I did not use vendor SDKs, decompiled binaries, confidential or NDA-covered material, or any source listed as forbidden in LEGAL.md.
