#!/bin/sh
# Checks the compiler written in Corfli against the Rust one: both must
# say the same about every .cfl file here.
#   sh compiler/compare.sh [path/to/corfli]
set -e
cd "$(dirname "$0")/.."
CORFLI=${1:-target/release/corfli}
TMP=$(mktemp -d)
"$CORFLI" build compiler/main.cfl -o "$TMP/corflic" >/dev/null
total=0
# the Corfli built into both compilers has to be the same text
for n in term timer bytes lists; do
  if ! "$CORFLI" __prelude $n | cmp -s - compiler/prelude/$n.cfl; then
    echo "compiler/prelude/$n.cfl isn't what src/main.rs has: corfli __prelude $n > compiler/prelude/$n.cfl"
    total=$((total+1))
  fi
done
for what in tokens ast files decls ir; do
  n=0; bad=0
  for f in $(find compiler tests examples modules bench docs -name '*.cfl' | sort); do
    n=$((n+1))
    "$CORFLI" __$what "$f" > "$TMP/a" 2>&1 || true
    "$TMP/corflic" __$what "$f" > "$TMP/b" 2>&1 || true
    if ! cmp -s "$TMP/a" "$TMP/b"; then
      bad=$((bad+1))
      echo "$what differs: $f"
      diff "$TMP/a" "$TMP/b" | head -5 | cut -c1-300
    fi
  done
  echo "$what: $n files, $bad differ"
  total=$((total+bad))
done
rm -rf "$TMP"
[ "$total" = 0 ]
