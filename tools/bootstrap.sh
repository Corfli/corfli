#!/bin/sh
# Builds corfli with corfli. The compiler is written in Corfli (compiler/),
# so it needs a corfli that already works to start from: the seed. That one
# builds compiler/main.cfl (stage 1), which builds it again (stage 2), which
# builds it once more (stage 3). Stages 2 and 3 must be the same byte for
# byte: the compiler made by itself makes itself again.
#
#   sh tools/bootstrap.sh                 target/corfli and target/corfli.exe
#   SEED=path/to/corfli sh tools/bootstrap.sh
#
# The seed is SEED, else the corfli on the PATH, else the newest release on
# GitHub (https://github.com/Corfli/corfli/releases).
set -e
cd "$(dirname "$0")/.."
work=target/bootstrap
mkdir -p "$work"
if [ -z "$SEED" ]; then
    if command -v corfli >/dev/null 2>&1; then
        SEED=$(command -v corfli)
    else
        url=https://github.com/Corfli/corfli/releases/latest/download/corfli-linux-x86_64
        echo "  getting the seed: $url"
        curl -fsSL -o "$work/seed" "$url"
        chmod +x "$work/seed"
        SEED=$work/seed
    fi
fi
echo "  seed: $SEED ($("$SEED" --version))"
"$SEED" build compiler/main.cfl -o "$work/stage1"
"$work/stage1" build compiler/main.cfl -o "$work/stage2"
"$work/stage2" build compiler/main.cfl -o "$work/stage3"
if ! cmp -s "$work/stage2" "$work/stage3"; then
    echo "error: the compiler doesn't build itself the same way twice (stage 2 and 3 differ)" >&2
    exit 1
fi
cp "$work/stage3" target/corfli
target/corfli build compiler/main.cfl -w -o target/corfli.exe
echo "  -> target/corfli, target/corfli.exe (stage 2 and 3 the same)"
