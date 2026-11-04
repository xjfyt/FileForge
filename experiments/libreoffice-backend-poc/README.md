# Explicit LibreOffice backend feasibility POC

Executed 2026-11-04 on Linux x86_64. **Experimental synthetic tests, not a production backend or security sandbox.** The installed engine reports `LibreOfficeDev 26.8.0.0.alpha0 2c87e51eeaa2b413ff4ae097b2705eea1995d8e5`. This is a development alpha, not a validated stable release. FileForge capabilities and dependencies are unchanged.

## Reproduce

Use an already installed, trusted LibreOffice executable and a Python environment already containing `python-pptx` and `PyMuPDF`. This script does not download or install anything and has no user-document input option. It generates original synthetic PPTX files locally. Supply the engine path explicitly; do not use an untrusted executable.

```sh
python experiments/libreoffice-backend-poc/run_smoke.py --soffice /absolute/path/to/soffice
```

Generated PDF, PNG and JSON evidence goes into a fresh `run-*` subdirectory under ignored `generated/` (or an explicitly supplied `--output` directory). Each run is independent; a failed run has no successful `results.json`, so older success cannot masquerade as its result. The script prints the current evidence directory only after its checks pass. Per-job input, profile and conversion output are created under a unique temporary directory and removed on normal completion/error. The explicit command is passed as an argument array, not through a shell:

```text
ENGINE -env:UserInstallation=PROFILE_FILE_URI --headless --nologo --nodefault --norestore --infilter="Impress MS PowerPoint 2007 XML" --convert-to pdf:impress_pdf_Export --outdir OUTPUT INPUT
```

Standard/wide/broken cases deliberately omit `--infilter` to test automatic detection. Forced cases include it. The engine-version probe uses the same process-group timeout/cleanup helper, a unique working directory and its own profile. A fresh profile is used per conversion, so the POC does not intentionally reuse a personal LibreOffice profile or server. The process runs in a new POSIX session. The 30-second subprocess deadline kills its process group and reaps its leader; the timeout case deliberately uses 1 ms. This tests ordinary termination, **not hostile descendants or escape prevention**. Reported times are single-run observations, not benchmarks.

## Observed results

- Standard 4:3 title/content layout: exit 0, one-page PDF, 720×540 pt. Marker and `中文测试` retained. Visual check shows separated title/body and readable CJK.
- Wide 16:9, two pages: exit 0, two PDF pages, approximately 960.009×540 pt. Both titles, body markers, Chinese and third paragraphs retained. First page visually checked.
- Invalid `.pptx` containing plain text, automatic import: **exit 0 and valid PDF**, but imported as Writer, with A4 dimensions and the invalid text. A filename and export filter do not enforce input type. A parseable output/zero exit does not prove successful PPTX conversion.
- Same invalid input with explicit Impress input filter: exit 1 and no output; stderr says source could not be loaded. This is useful type-routing defense, not full OOXML or security validation.
- Valid standard input with explicit Impress input filter: exit 0, correct size and text retained.
- Forced timeout: deadline triggered, leader reaped with SIGKILL (`-9`), no output, private temporary directory removed.

PDF checks use PyMuPDF independently from the LibreOffice converter; rendered PNGs were inspected. Embedded PDF font names included Carlito, LiberationSans and NotoSansCJKsc-Regular. Fontconfig emitted nonfatal writable-cache warnings. Fonts and cache setup must be explicit in a supported deployment. The second wide page was text/geometry checked but not visually reviewed. No claims cover charts, SmartArt, OLE, embedded media, arbitrary fonts, real user files, Windows or macOS.

## Production boundary and recommendation

The route is feasible as an **explicit opt-in external engine**, initially PPTX → PDF, with no automatic install or silent fallback. Prefer an explicit trusted executable path and allowlisted import/export filters; report exact engine build, fonts, route and warnings. A supported stable engine and representative fidelity corpus remain required.

This POC does **not** establish network isolation, filesystem isolation, macro/external-link suppression, hostile-process containment, memory/disk aggregate limits, bounded logging, or secure atomic output publishing. Captured logs and parser output are not size-bounded; this runner is for its small synthetic inputs only. A fresh profile, working directory, process group or `--headless` is not a sandbox. Application settings alone cannot replace OS restrictions. Do not expose this script as a general untrusted-file conversion service.

Before production integration, satisfy [ADR-0003](../../docs/decisions/ADR-0003-pptx-rendering.md): input snapshot/validation and explicit type, verified no-network/file-access boundary, macros/links policy, resource limits, bounded concurrent log draining, process-tree lifecycle and cleanup, expected output regular-file/size/page checks and safe atomic publication without source overwrite. Apply and prove platform-specific containment separately. The current FileForge input policy and this POC do not implement those output guarantees.

Official CLI documentation: https://help.libreoffice.org/latest/en-US/text/shared/guide/start_parameters.html . It documents the profile, input/output-filter and headless switches; it does not claim headless provides security isolation.
