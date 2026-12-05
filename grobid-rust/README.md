# grobid-rust

A Rust port of the GROBID 0.9.1 Java core. `pdfalto`, `libwapiti` and the
shipped model weights are reused as inputs; they are not reimplemented here.
The workspace is standalone and does not load the Java jar at runtime.

## Workspace

| crate | contents |
| --- | --- |
| `grobid-core` | layout/document model, Unicode helpers, lexicon, data classes, SAX helpers |
| `grobid-alto` | pdfalto ALTO to `Document` |
| `grobid-crf` | Wapiti model loader and Viterbi decoder |
| `grobid-engine` | feature assembly, header/date/author/affiliation/citation/funding parsers, fulltext assembly, TEI writers |
| `grobid-cli` | `rustgrobid` binary |

## Build and test

```powershell
cargo build --workspace --release
cargo test --workspace --release
```

The binary needs a GROBID home for models, lexicons and `libwapiti`:

```powershell
.\target\release\rustgrobid.exe models `
    --grobid-home <grobid-0.9.1>\grobid-home
```

## Entry points

The four document chains are wired end to end:

```powershell
rustgrobid process-header     --alto <file.alto.xml> --grobid-home <dir>
rustgrobid process-fulltext   --alto <file.alto.xml> --grobid-home <dir>
rustgrobid process-references --alto <file.alto.xml> --grobid-home <dir>
rustgrobid process-citation   --refs <references.txt> --grobid-home <dir>
```

`processpdf` runs pdfalto first:

```powershell
rustgrobid processpdf --pdf <file.pdf> --grobid-home <dir> --work-dir <tmp>
```

Every command accepts `--out <file>` for the result and `--compare <java.xml>`
plus `--diff <prefix>` for a normalised differential against a Java golden.
Generated keys (`_xxxxxxx`), funder ordering and whitespace are canonicalised
before comparison; the underlying text and structure are not.

## Oracle lanes

All differential lanes call the real Java classes from
`grobid-core-0.9.1-onejar.jar` through `oracle/JavaOracle.java`;
none of them reimplement the reference logic.

| script | compares |
| --- | --- |
| `oracle/run-oracle.ps1` | ALTO blocks, header features, header labels |
| `oracle/run-segmentation.ps1` | segmentation features and labels |
| `oracle/run-pipeline.ps1` | end-to-end header pipeline |
| `oracle/run-zones.ps1` | zone map from `BasicStructureBuilder` |
| `oracle/run-fulltext.ps1` | body features and fulltext labels |
| `oracle/run-references.ps1` | reference features, labels, entries |
| `oracle/run-citation.ps1` | citation features, labels, records |
| `oracle/run-funding.ps1` | funding features, labels, entities |
| `oracle/run-date.ps1`, `run-author.ps1`, `run-affiliation.ps1` | parser records |
| `oracle/run-corpus.ps1` | 13-document header/fulltext TEI matrix |
| `oracle/run-all.ps1` | every lane above in sequence |

Use `-SkipJava` on `run-corpus.ps1` to reuse the existing goldens.

## Scope

Ported: `features`, `layout`, `utilities` string/date/IO helpers, `sax`,
`lexicon`, `document` and `engines` inference paths, `data` DTOs used by those
paths, `lang`, `analyzers`, `process`, `factory`, `main` CLI and basic
`visualization`.

Explicitly excluded: the `jni` bridge (replaced by `grobid-alto` and
`grobid-crf`), `grobid-trainer`, `grobid-service`, and the training-data
generation entry points. `libwapiti` and `pdfalto` remain external binaries.
