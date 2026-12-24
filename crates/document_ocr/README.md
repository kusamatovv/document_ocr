# Document OCR

The `document_ocr` crate is the Rust wrapper over the vendored `RussianDocsOCR`
Go service. It owns:

- the service process: starting the bundled `rdocs-service` binary on a free
  loopback port with a per-process API key, polling its health until the models
  are loaded, and stopping the child process on drop;
- the HTTP transport: sending every uploaded image to
  `POST /api/v1/recognize` and decoding the recognized document type and fields;
- the typed result (`Recognition`, `RecognitionField`), the asynchronous
  `DocumentRecognizer` port and its failure (`DocumentOcrError`).

`DOCOCR_URL` and `DOCOCR_API_KEY` point the transport at an already running REST
service instead: nothing is started, and an explicit URL is never silently
replaced by the bundled path. Without them the binary, model directory and ONNX
Runtime are discovered relative to the repository and the user profile, and the
port, API key and data directory are generated for each process.

The service runs in `PROCESSING_MODE=memory`, so images are not stored.

## Build

The service binary is not built by `cargo`. Build it once with Go and `OpenCV`:

```powershell
pwsh go/build.ps1
```

```sh
go/build.sh
```

The build writes `go/bin/rdocs-service.exe` (`rdocs-service` on Linux/macOS) and
copies the `OpenCV` runtime next to it. ONNX Runtime and the model weights stay
external:

- models: `%LOCALAPPDATA%\RussianDocsOCR\document_processing` or
  `~/.local/share/RussianDocsOCR/document_processing`;
- ONNX Runtime: next to the service binary, in the same user directory, or on
  `PATH`.

If the service is unavailable (missing binary, models or runtime, unreachable
external URL, rejected key), recognition returns `DocumentOcrError`; the site
keeps working and reports the problem on the page.

The service source and its update procedure are described in
[`go/README.md`](go/README.md) and [`docs/Updating.md`](docs/Updating.md).

## Result

The crate keeps only `doc_type` and `fields` from the service answer. Port
internals (boxes, quality verdicts, timings, canvas) do not reach the public
result. An unrecognised document (`recognised: false` or `doc_type: "NONE"`)
has no document type.

## Boundaries

- Provides: process supervision, the HTTP transport, typed fields and
  failures.
- Does not provide: the tool page, form rendering, authenticity, legal
  validity, guaranteed accuracy or file storage. The page lives in the
  `server` crate.

## Layout

- `src/lib.rs` — module declarations and re-exports
- `src/transport.rs` — service supervision and the `DocumentRecognizer`
  implementation
- `src/port.rs` — the asynchronous recognition port
- `src/error.rs` — `DocumentOcrError`
- `src/future.rs` — the boxed future of the port
- `src/recognition.rs` — recognized document data
- `go/` — vendored `RussianDocsOCR` REST service
