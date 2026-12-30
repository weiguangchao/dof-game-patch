#!/usr/bin/env bash
set -euo pipefail

SO_PATH="${1:-target/i686-unknown-linux-gnu/release/libdof_game_patch.so}"
MAX_GLIBC="${MAX_GLIBC:-2.17}"

if [ ! -f "$SO_PATH" ] || [ ! -s "$SO_PATH" ]; then
    echo "error: shared library not found or empty: $SO_PATH" >&2
    exit 1
fi

file_desc="$(file -b "$SO_PATH")"
echo "ELF info: $file_desc"
if [[ "$file_desc" != *"ELF 32-bit LSB shared object"* ]] || [[ "$file_desc" != *"Intel 80386"* ]]; then
    echo "error: expected 32-bit x86 ELF shared object, got: $file_desc" >&2
    exit 1
fi

READELF=""
for candidate in \
    readelf \
    greadelf \
    llvm-readelf \
    /opt/homebrew/opt/llvm/bin/llvm-readelf \
    /opt/homebrew/opt/llvm@*/bin/llvm-readelf \
    /usr/local/opt/llvm/bin/llvm-readelf \
    /usr/local/opt/llvm@*/bin/llvm-readelf; do
    if command -v "$candidate" >/dev/null 2>&1; then
        READELF="$candidate"
        break
    fi
done

if [ -n "$READELF" ]; then
    init_array_line="$("$READELF" -SW "$SO_PATH" | grep -E '\.init_array[[:space:]]' || true)"
    glibc_versions="$("$READELF" -V "$SO_PATH" | grep -Eo 'GLIBC_[0-9]+(\.[0-9]+)+' | sort -uV || true)"
elif command -v objdump >/dev/null 2>&1; then
    init_array_line="$(objdump -h "$SO_PATH" | grep -E '\.init_array[[:space:]]' || true)"
    glibc_versions="$(objdump -T "$SO_PATH" | grep -Eo 'GLIBC_[0-9]+(\.[0-9]+)+' | sort -uV || true)"
else
    echo "error: readelf / llvm-readelf / objdump not found" >&2
    exit 1
fi

if [ -z "$init_array_line" ]; then
    echo "error: .init_array section not found in $SO_PATH" >&2
    exit 1
fi
echo ".init_array: $init_array_line"

if [ -z "$glibc_versions" ]; then
    echo "error: failed to inspect GLIBC symbol versions in $SO_PATH" >&2
    exit 1
fi

echo "Required GLIBC versions:"
echo "$glibc_versions"

bad=0
while IFS= read -r symbol; do
    ver="${symbol#GLIBC_}"
    highest="$(printf '%s\n%s\n' "$MAX_GLIBC" "$ver" | sort -V | tail -n 1)"
    if [ "$highest" != "$MAX_GLIBC" ]; then
        echo "error: $symbol exceeds maximum allowed GLIBC_$MAX_GLIBC" >&2
        bad=1
    fi
done <<< "$glibc_versions"

if [ "$bad" -ne 0 ]; then
    exit 1
fi

echo "Verified $SO_PATH (ELF 32-bit Intel 80386, .init_array present, all GLIBC <= $MAX_GLIBC)"
