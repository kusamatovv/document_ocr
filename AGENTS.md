# AGENTS.md

## This repository

- The public interface is the `DocumentRecognizer` port plus
  `Recognition`/`DocumentOcrError`; supervision and HTTP stay inside.
- The Go service under `crates/document_ocr/go/` is vendored upstream;
  sync via the crate's `docs/Updating.md`, build via `just build-ocr`.
- One version; consumers depend by git tag.
