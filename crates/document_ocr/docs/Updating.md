# Updating the vendored Go service

`crates/document_ocr/go` is a curated copy of `ports/go` from the
[protei300/RussianDocsOCR](https://github.com/protei300/RussianDocsOCR)
repository. It is not a fork or a submodule.

Current synchronization point: `e915e1e45c2a80d54bad24f72de1e5328948a687`
(`main`, 2026-11-23).

## What is kept

| Directory | Purpose |
|---|---|
| `cmd/rdocs-service` | HTTP service supervised by `server` |
| `internal/docproc/*` | recognition pipeline: OpenCV, ONNX, geometry |
| `internal/svc/*` | runtime pool, API, auth, store, worker, config |
| `internal/viewmodel` | view-model types |

Everything else from `ports/go` is removed: the conformance CLI, Docker files,
build-container scripts and tests. The Python reference, web frontend and
`service/seed_data` are not copied either.

## Update procedure

1. Clone or update the upstream repository and record `git rev-parse HEAD`.
2. Read `ports/README.md`, `ports/CONVENTIONS.md`, `ports/go/README.md` and
   `ports/go/DEVIATIONS.md` before copying anything.
3. Copy from `ports/go`:
   - `cmd/rdocs-service/main.go`;
   - every `.go`, `.h` and `.cpp` file under `internal/`, excluding
     `*_test.go`;
   - `go.mod` and `go.sum` in full;
   - `LICENSE` and `NOTICE` from the repository root.
4. Remove upstream directories that are not needed (`cmd/rdocs-conform`,
   `build/`, `tools/`) and the upstream build scripts; this crate keeps its own
   `build.ps1` and `build.sh`.
5. Build and check the service:

   ```powershell
   pwsh crates/document_ocr/go/build.ps1
   ```

   ```sh
   crates/document_ocr/go/build.sh
   ```

6. Run the project gate from the repository root:

   ```text
   just check
   ```

7. Update the synchronization point above and mention the upstream commit in the
   pull request.

## Rules

- Do not copy the Python service, database, Docker files or test fixtures.
- Keep the service on `POST /api/v1/recognize`; the crate maps only `doc_type`
  and `fields` into `document_ocr::Recognition`.
- Do not expose service internals (boxes, quality, canvas) in the public result
  unless the page contract changes at the same time.
- The `server` crate starts and stops the service; `document_ocr` only defines
  the transport port and the tool. Do not add a manual start step or an
  environment variable for the service address or API key.
