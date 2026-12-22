# Designs

Designs are implementation maps or investigations, not guarantees. State
whether the document describes current behavior or proposes work; cite source
and test evidence, distinguish facts from inference, and label benchmark
hardware/build conditions. Keep durable decisions in ADRs and current
invariants in contracts.

| Design | Scope | Status |
| --- | --- | --- |
| [Compiler/runtime implementation map](compiler-runtime-implementation.md) | Shared IR, JIT/AoT execution paths, source seams, and feature implementation/test sequence. | Current implementation map |
| [JIT tier-up and OSR lifecycle](jit-tiering-osr.md) | Current tiering triggers, compile/install path, OSR transfer, fallback, and source/test seams. | Current implementation map |
| [Package-manager implementation map](package-manager.md) | Current resolution, artifact, build, installation, and runtime boundaries. | Current implementation map |
| [Native OS and POSIX implementation map](native-os-posix.md) | Native module wiring, host syscall seams, capability publication, and CPython oracle build-metadata handling. | Current implementation map |
| [AoT parity triage](aot-parity-triage.md) | Current AoT parity failures/refusals, their static-versus-dynamic causes, and recommended follow-up. | Evidence-based triage |
| [Native-extension compatibility](native-extension-compatibility.md) | Current C extension path, capability tiers, package qualification, loader/versioning work, and implementation gates. | Proposal |
| [X2 transfer assessment](x2-transfer-assessment.md) | Which X2 methods/optimizations transfer to Pon and how to adapt or reject them. | Assessment |
| [X2 roadmap assessment](x2-roadmap-assessment.md) | X2's explicit roadmap/design work mapped to Pon-specific candidates, non-transfers, and evidence gates. | Research assessment |
| [X2 documentation comparison](x2-documentation-comparison.md) | X2 ADR/design/contract/roadmap practices compared with Pon and applied to current documentation gaps. | Documentation audit |
| [Runtime research roadmap](runtime-research-roadmap.md) | Disposition of X2 and wider technology-scan candidates, with Pon/OMP2 scope boundaries and evidence gates. | Research plan |
