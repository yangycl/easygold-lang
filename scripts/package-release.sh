#!/usr/bin/env bash
# 打包 easygold 執行檔與 stdlib，供使用者安裝。
# 產出：dist/easygold-<version>-<target>/
#          easygold
#          stdlib/io.h
#          stdlib/io.c
#          stdlib/fs.h
#          stdlib/fs.c
#          README.txt
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)"/\1/')"
TARGET="$(rustc -vV | sed -n 's/^host: //p')"
OUT="dist/easygold-${VERSION}-${TARGET}"

echo "==> building release binary"
cargo build --release

echo "==> assembling ${OUT}"
rm -rf "$OUT"
mkdir -p "$OUT/stdlib"
cp target/release/easygold "$OUT/"
cp stdlib/io.h stdlib/io.c stdlib/fs.h stdlib/fs.c "$OUT/stdlib/"

cat > "$OUT/README.txt" << EOF
EasyGold compiler ${VERSION}
===========================

Layout (keep these together when installing):

  easygold          compiler executable
  stdlib/
    io.h            headers used by usstd
    io.c            sources linked when you write: usstd io;
    fs.h            filesystem types and functions
    fs.c            filesystem implementation linked by usstd fs;

Install example:

  sudo cp easygold /usr/local/bin/
  sudo mkdir -p /usr/local/lib/easygold
  sudo cp -r stdlib /usr/local/lib/easygold/
  # then either place stdlib next to the binary, or:
  export EASYGOLD_STDLIB=/usr/local/lib/easygold/stdlib

Usage:

  easygold hello.eg --run
  easygold hello.eg -o hello

Example program:

  usstd io;
  fn main -> i32 {
      println "hello";
      return 0;
  }
EOF

echo "==> done: ${OUT}"
ls -la "$OUT" "$OUT/stdlib"
