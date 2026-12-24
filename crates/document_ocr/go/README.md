# Bundled RussianDocsOCR REST service

This directory is the Go REST service from the upstream
[RussianDocsOCR](https://github.com/protei300/RussianDocsOCR) repository, pinned
at the commit recorded in [`../docs/Updating.md`](../docs/Updating.md). It is
started by the `document_ocr` crate as a child process on a loopback port; the
site never runs it by hand.

Only the service command and the packages it imports are kept. Tests, the
conformance CLI, Docker files, the web frontend and the Python reference are not
vendored. The original license and attribution are preserved in `LICENSE` and
`NOTICE`.

## Build

Windows:

```powershell
.\build.ps1
```

Linux/macOS:

```sh
./build.sh
```

The build needs Go, cgo and OpenCV 4.13 through `pkg-config` (Windows uses
MSYS2). The output is `bin/rdocs-service` (`bin/rdocs-service.exe` on Windows).
ONNX Runtime and the model weights are not part of the repository:

- models are discovered in `%LOCALAPPDATA%\RussianDocsOCR` or
  `~/.local/share/RussianDocsOCR`, or next to the service binary;
- ONNX Runtime is discovered next to the service binary, in the same user
  directory, or on `PATH`.

The crate passes the model root and ONNX Runtime path to the child process
itself, so no environment variable has to be set by hand.
