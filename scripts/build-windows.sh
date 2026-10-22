#!/usr/bin/env bash
# Cross-compila os binários do Loom para Windows a partir do WSL e deixa-os
# onde o scripts/install.ps1 procura (target/release/), para instalar com:
#
#   ./scripts/build-windows.sh --install
#
# O alvo é MSVC (x86_64-pc-windows-msvc), o mesmo que a toolchain do Windows
# usava: o binário sai como substituto direto, sem DLL do mingw. O SDK do
# Windows fica em ~/.cache/cargo-xwin.
#
# Precisa de: cargo-xwin, ninja, clang, lld.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"

TARGET=x86_64-pc-windows-msvc
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OPENVFS="${OPENVFS:-$(dirname "$REPO")/openvfs}"

if [ ! -f "$OPENVFS/Cargo.toml" ]; then
    echo "openvfs não está ao lado do loom: $OPENVFS" >&2
    echo "Clone com: git clone https://github.com/enrell/openvfs '$OPENVFS'" >&2
    exit 1
fi

stage() { # <arquivo> <destino>
    mkdir -p "$(dirname "$2")"
    cp -f "$1" "$2"
}

# O download do SDK do Windows tem 1,7 GB: guarda fora do repo, num link.
XWIN_CACHE="${XWIN_CACHE:-$HOME/.cache/xwin}"
mkdir -p "$XWIN_CACHE"
if [ ! -e "$REPO/.xwin-cache" ]; then
    ln -s "$XWIN_CACHE" "$REPO/.xwin-cache"
fi

echo "==> loom CLI"
cd "$REPO"
cargo xwin build --release --target "$TARGET" -p loom-cli
stage "target/$TARGET/release/loom.exe" "target/release/loom.exe"

echo "==> openvfs (openvfs-inject.exe, openvfs_hook.dll)"
cd "$OPENVFS"
cargo xwin build --release --target "$TARGET"
stage "target/$TARGET/release/openvfs-inject.exe" "target/release/openvfs-inject.exe"
stage "target/$TARGET/release/openvfs_hook.dll" "target/release/openvfs_hook.dll"

echo "==> app desktop (Tauri)"
cd "$REPO/apps/desktop"
npm run build
cd src-tauri
# custom-protocol: sem isso o binário abre a URL de dev (localhost:1420) em vez
# do frontend embutido e a janela mostra ERR_CONNECTION_REFUSED.
cargo xwin build --release --target "$TARGET" --features tauri/custom-protocol
stage "target/$TARGET/release/loom-desktop.exe" "target/release/loom-desktop.exe"

echo
echo "Pronto. Para instalar no Windows:"
echo "  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 -NoBuild"

if [ "${1:-}" = "--install" ]; then
    cd "$REPO"
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 -NoBuild
fi
