# benteler-exports — lazy-loaded chunk (Phase 1)

This crate (printpdf 0.14.0 + rust_xlsxwriter 0.104.0) generates the Daily
Audit PDF (vector text, form ref 0811.QM.30, word-boundary wrapping) and the
real XLSX workbook, fully in-browser. Promoted unchanged from Phase 0
spike 3 (`~/workspace/benteler-rust-phase0/spikes/exports/`).

## Why it is a separate chunk

Measured in Phase 0: this crate's WASM is **2,739,714 B raw /
1,064,424 B gzip / 930,961 B brotli** — on its own it already exceeds the
≤1 MiB initial-shell gzip target. It must NEVER be linked into the shell
bundle. Instead it is built as a standalone Trunk output and loaded on
demand:

```sh
# from the workspace root
~/workspace/benteler-rust-phase0/tools/trunk build --release   # in crates/exports
```

That writes `dist/exports/benteler-exports.js` +
`benteler-exports_bg.wasm`. The app shell's `index.html` defines
`window.__bentelerLoadExports()` (dynamic `import()` of that JS glue) and
the app calls it only when the user taps "Generate sample export" in the
export placeholder card. After the import, the module's wasm-bindgen
functions (`make_audit_pdf`, `make_audit_xlsx`, `download_bytes`) are
available on `window.__bentelerExports`.

## Size accounting (Phase 1 gate, measured 2026-12-27)

| Chunk | raw | gzip -9 | brotli |
|---|---|---|---|
| Shell wasm (`benteler-app-*_bg.wasm`) | 465,334 | 183,655 | 147,788 |
| Shell JS glue | 50,599 | 8,821 | 7,503 |
| Shell CSS + HTML | 9,437 | 3,274 | 2,639 |
| **Shell total (initial load)** | **525,370** | **195,750 (0.187 MiB)** | **157,930** |
| Exports wasm (`exports/benteler-exports_bg.wasm`) | 3,113,208 | 1,245,338 | 934,228 |
| Exports JS glue | 37,666 | 8,469 | 7,320 |
| **Exports total (on demand only)** | **3,150,874** | **1,253,807 (1.196 MiB)** | **941,548** |
| **Both loaded** | 3,676,244 | 1,449,557 (1.382 MiB) | 1,099,478 |

Measured with `python3 -m gzip -9` / `python3 -m brotli` (quality 11);
full output in `docs/sizes.txt`. Target: initial shell total gzip ≤ 1 MiB
— **MET at 0.187 MiB**. The exports chunk is excluded from that target by
design — it loads only on demand (dynamic `import()` when the user opens
the export placeholder; measured chunk-load time in the gate: 64 ms on
loopback).

Note: the exports chunk is bigger than Phase 0's measurement (2,739,714 B
raw / 1,064,424 B gzip) with identical dependency versions. The workspace
release profile (opt-level "z" + LTO + panic=abort, the spike's profile,
now at the workspace root because cargo ignores per-crate profiles)
recovered part of it (3,574,728 → 3,113,208 raw); a manual `wasm-opt -Oz`
re-run recovered only ~4 KB gzip, so the remainder is a rustc-codegen
delta between the standalone spike build and the workspace build, not a
wasm-opt-level issue. Remaining step (Phase 2, not a Phase 1 blocker —
the chunk is lazy-loaded): a twiggy/size audit of the exports crate.
