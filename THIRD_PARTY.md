# Third-party software and models

PDF Translator is built on the work of these projects. Each one keeps its own licence.

## Code copied into this repository

| Folder | From | Licence |
|---|---|---|
| `vendor/celsus-pdf`, `vendor/celsus-core` | [Celsus](https://github.com/byte-me-pls/celsus), commit `f67af79a7d587307e247557a03916fca30c32ab4` | MIT, © 2026 Muhammet Emin Yıldız |

The licence text is in each folder. Changes made to `celsus-core`:

- Removed the parts that use online services or that this app does not need: `provider.rs`, `assist.rs`, `metadata.rs` and `release.rs`, with their tests and examples, and the `ureq` dependency.
- Removed the `out_of_credit` field from `pipeline::Outcome`, which belonged to those services.
- `extract.rs`: a title that reaches a little over the gap between two columns no longer makes the left column count as wider, which turned its paragraphs into lists of lines.
- `extract.rs`: lines of a justified paragraph that end in the same short word are no longer taken for a narrow column, which cut the paragraph into pieces.
- `render.rs`: text that had to shrink no longer gets a thin outline, which Chrome and Edge draw too thick.

In both folders, `Cargo.toml` states the version, licence and repository directly.

## Translation models

The models are not in this repository. The app downloads the one the user chooses and checks it against a fixed SHA-256 value.

| Model | From | Licence |
|---|---|---|
| Hy-MT3 1.8B (Q4_K_M) | [tencent/Hy-MT3-1.8B-GGUF](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF), by Tencent | Apache-2.0 |
| OPUS-MT English to Spanish (int8) | [Helsinki-NLP/opus-mt-en-es](https://huggingface.co/Helsinki-NLP/opus-mt-en-es), by the Language Technology Research Group at the University of Helsinki. Converted to CTranslate2 and quantized by [CristianRojaas](https://huggingface.co/CristianRojaas/opus-mt-en-es-ct2-int8) | CC-BY-4.0 |

## Main libraries

| Library | Used for | Licence |
|---|---|---|
| [llama.cpp](https://github.com/ggml-org/llama.cpp), through [llama-cpp-2](https://crates.io/crates/llama-cpp-2) | Running Hy-MT3 on the graphics card | MIT; the Rust package is MIT or Apache-2.0 |
| [CTranslate2](https://github.com/OpenNMT/CTranslate2), through [ct2rs](https://github.com/jkawamoto/ctranslate2-rs) | Running OPUS-MT on the processor | MIT |
| [SentencePiece](https://github.com/google/sentencepiece), through [sentencepiece](https://crates.io/crates/sentencepiece) | Splitting words for OPUS-MT | Apache-2.0; the Rust package is MIT or Apache-2.0 |
| [Intel oneMKL](https://www.intel.com/content/www/us/en/developer/tools/oneapi/onemkl.html) | Fast arithmetic on the processor | Intel Simplified Software License: free to use and redistribute, not open source |
| [hayro](https://crates.io/crates/hayro) | Drawing pages to inspect them | MIT or Apache-2.0 |
| [rustybuzz](https://crates.io/crates/rustybuzz) | Shaping text | MIT |

`Cargo.lock` lists every other Rust package with its exact version.
