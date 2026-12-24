## Summary

Alibre assemblies (`.AD_ASM`) carry more of what the file states:

- **Mates.** A joint on a face names the feature of the placed part; it named an identity that no record of the assembly has. When a mate states no joint, the report names the element: an edge, a fillet face, a piece of a split face, a point, or a face on a cone, a sphere, a torus or a spline surface.
- **Sub-assemblies.** Hiding a part two or more sub-assemblies down hides that part alone; it hid the whole sub-assembly between. A mate on a part inside a sub-assembly states its joint when the saved placements hold the mate. A component that only the file of the sub-assembly hides stays hidden, and the report names the assumption.
- **Configurations.** An occurrence states the configuration of its sub-assembly where that is not the active one. The configuration of a part is compared with the part's file, and a difference is reported.
- **Component files.** The component list of the assembly (`CONSTITUENTS`) is read and compared with the placed parts. When a part and an assembly share a file name, the referenced one is placed. Sheet-metal components are found. The report of a missing component gives its document GUID. An assembly that places a part of its own file name finds that part. A sub-assembly file that lacks a component that the assembly names is reported.

`docs/formats/alibre.md` §5.2.1 compares every mate of the public assemblies with the saved placements: sense, distance and angle. It also lists the freedom that the mates leave to each part. §5.2.3 and §5.3 state the configurations and the reference records. What no public file settles is in ALB-09 to ALB-12.

New loss code: `alibre/assembly.reference-mismatch`.

## Breaking change

## Checklist

- [ ] Signed off: I certify this PR under the [Developer Certificate of Origin](https://developercertificate.org/). See [CONTRIBUTING.md](../CONTRIBUTING.md).

## Provenance declaration (decoder or format-spec changes only)

I derived this contribution solely by analyzing CAD files I am legally entitled to possess and from publicly available information. I did not use vendor SDKs, decompiled binaries, confidential or NDA-covered material, or any source listed as forbidden in LEGAL.md.
