# WIP: Port PR #187 — async zero-group culling for CS_RaytracingResolve

This draft PR is a work area for porting the two-commit patch from the source PR:

- Source: https://git.gtahub.st/TrustNo1/Darner/pulls/187
- Original commit: `acf852d6137afca326807e8d8c72a8ba69f58696`
- Review follow-up: `82b66bf0c7b98ad291139295ad0481cb190427aa`

## Intended change

Port the final state of PR #187 to this fork. The final state is the combination of both commits (the second commit revises the first):

- `crates/darner-gpu/src/draw.rs`: async readback ring for 12-byte indirect dispatch arguments, zero-group culling, 60-frame keep-alive, exact HostList in-flight guards, and pipeline release cleanup.
- `crates/darner-gpu/src/host.rs`: NVIDIA adapter detection (`VendorId == 0x10DE`).
- `crates/darner-gpu/src/pipeline.rs`: cache whether a pipeline is a `CS_RaytracingResolve` permutation and release its culling state.
- `crates/darner-gpu/src/pipeline/make.rs`: skip early pre-warming for these permutations when culling is enabled.

## Important final behavior

The review follow-up changes the original defaults: the feature is **opt-in**, enabled only with `DARNER_RT_RESOLVE_CULL=1`, and only on NVIDIA adapters. Do not use the first commit's original “on by default” behavior.

## Validation reported by the source PR

The first commit reports a passing targeted test and a 300-second Hardware RT stress test on an RTX 4090. The review follow-up adds in-flight lifetime tests and synchronization changes. These results have not been independently reproduced in this fork.

## Porting status

This is a draft work item, not an applied code port yet. The source patch was supplied in the conversation, but the GitHub connector available for this operation cannot apply a unified diff to existing files. The four source files above still need to be updated and tested in this repository.
