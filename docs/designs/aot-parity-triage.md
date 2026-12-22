# AoT parity triage

Status: based on the full AoT run after the runtime-root resolver correction.
This document classifies evidence; it does not change the AoT support contract
or ratcheted floor.

## Current evidence

The latest `aot-parity.json` reports 241 passes, no failures, and four
refusals against the vendored CPython `v3.14.0` corpus, using CPython 3.14.8 as
the oracle. The previous static-closure failures in `type_dict_descriptors.py`,
`sysconfig_build_config.py`, `ast_parse.py`, `importlib_source_finder.py`,
`import_blocked_none.py`, and `future_annotations_pep563.py` now pass. The
233-module `aot-parity-floor.json` remains unchanged and authoritative; this
larger report is diagnostic evidence, not a claim that every case passes.

## Refusal classification

| Module | Observed cause | Decision |
| --- | --- | --- |
| `relative_import_function_scope.py` | The fixture creates a package after the executable is built. Default static AoT cannot embed these files, so the import needs the optional source-module loader and JIT. | Record the default-static result as `aot-refused`; the dynamic-enabled build passes against CPython and is covered by `aot::tests::dynamic_aot_loads_source_modules_created_at_runtime`. |

This is a mode boundary, not a static dependency omission: the generated files
do not exist at build time. The parity driver recognizes the explicit “host JIT
loader required” diagnostic as an unsupported static capability, rather than a
runtime semantic failure. `--allow-dynamic` selects the dynamic archive and
source loader, and the regression test validates the runtime-created package
and function-scope relative imports end to end. The other previously identified
dynamic-import case, `pep562_module_getattr.py`, passes in the default static
suite.

## Dynamic-mode qualification

The three default-static dynamic-code refusals are intentional policy outcomes.
The dynamic AoT integration test builds and compares all three with CPython:
`dynexec.py`, `exec_into_module_dict.py`, and `kwargs_recordless.py`. The test
sets `PONPATH` to the fixture directory, matching CPython's script-directory
import path for `dynexec.py`'s runtime `__import__` call.

## Refusals and next steps

The three `aot-refused` records are `dynexec.py`, `exec_into_module_dict.py`,
and `kwargs_recordless.py`. Their direct `eval`/`exec` sinks are rejected by the
default static-AoT policy and the build diagnostic points to `--allow-dynamic`.
This is the intended distinction between ordinary AoT and the optional
JIT-enabled archive, not a marshal failure or an unexpected semantic mismatch.

Current policy and follow-up:

1. Keep the three direct dynamic-code refusals visible in default AoT; they
   require an explicit `--allow-dynamic` build.
2. Keep the runtime-created import fixture in the dynamic-enabled regression
   test. Do not silently link the parser/JIT runtime into default AoT.
3. Advance the AoT floor only after rerunning the full parity suite and proving
   existing floor members still pass. Keep default-static capability refusals
   visible in the diagnostic report.

The `241`-pass/`4`-refusal report is not a marshal-suite failure. Every refusal
is an explicit default-static capability boundary, and dynamic mode is tested
separately. No AoT floor was changed merely to improve the headline count.