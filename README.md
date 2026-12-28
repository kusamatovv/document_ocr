# document_ocr

Rust wrapper over the vendored `RussianDocsOCR` Go service: process
supervision (starts `rdocs-service` on a free loopback port with a
per-process API key, polls health, stops on drop) and HTTP transport
(`POST /api/v1/recognize` → typed `Recognition`). Extracted from the
`website` monorepo; the site consumes it by git tag and depends only on
the `DocumentRecognizer` port.

## Layout

- `crates/document_ocr` — the wrapper crate (package `document-ocr`,
  lib `document_ocr`): `port.rs` (async port), `transport.rs`
  (supervision + HTTP), `recognition.rs`, `error.rs`.
- `crates/document_ocr/go/` — vendored `RussianDocsOCR` REST service
  (upstream `protei300/RussianDocsOCR`, pinned; see `docs/Updating.md`
  inside the crate). Built separately: `just build-ocr`
  (Go + OpenCV 4 required); models and ONNX Runtime stay external.
- `DOCOCR_URL` / `DOCOCR_API_KEY` point the transport at an already
  running service instead of the bundled binary.

```toml
document-ocr = { git = "https://github.com/kusamatovv/document_ocr", tag = "v0.1.1" }
```

Gate: `just check`.
