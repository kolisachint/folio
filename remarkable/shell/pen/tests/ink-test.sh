#!/bin/sh
# Builds and runs ink_test.cpp with the host compiler.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CXX:-c++}" -std=c++17 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$here/../.." -o "$tmp/ink_test" "$here/ink_test.cpp"
"$tmp/ink_test"
