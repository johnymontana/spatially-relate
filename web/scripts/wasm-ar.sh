#!/bin/sh
# cc-rs invokes `ar <mode-flags> <archive> <objs>`; Apple's ar mangles the
# wasm archive of the zstd C objects (ADR 0014). Keep the archive and the
# objects, and let llvm-ar create+index (rcs) them instead. Needs llvm-ar
# (brew install llvm, or xcode's).
ar=""
if command -v llvm-ar >/dev/null 2>&1; then
  ar=llvm-ar
elif [ -x /opt/homebrew/opt/llvm/bin/llvm-ar ]; then
  ar=/opt/homebrew/opt/llvm/bin/llvm-ar
else
  ar="$(xcrun -f llvm-ar)"
fi
archive=""
objs=""
for a in "$@"; do
  case "$a" in
    *.a) archive="$a" ;;
    *.o) objs="$objs $a" ;;
  esac
done
exec "$ar" rcs "$archive" $objs
