#!/usr/bin/env bash
# Builds the bundled RussianDocsOCR REST service on Linux/macOS.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
out="$root/bin/rdocs-service"

export CGO_ENABLED=1
export CGO_CXXFLAGS="${CGO_CXXFLAGS:---std=c++11 -DNDEBUG}"
if command -v pkg-config >/dev/null 2>&1; then
  export CGO_CPPFLAGS="$(pkg-config --cflags opencv4)"
  export CGO_LDFLAGS="$(pkg-config --libs opencv4)"
fi

mkdir -p "$root/bin"
cd "$root"
go build -tags customenv -o "$out" ./cmd/rdocs-service

echo "Сервис собран: $out"
echo "Модели ищутся в ~/.local/share/RussianDocsOCR/document_processing; ONNX Runtime — рядом с сервисом или в PATH."
