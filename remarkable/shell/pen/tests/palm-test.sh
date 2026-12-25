#!/bin/sh
# Builds and runs palm_test.cpp with the host compiler.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CXX:-c++}" -std=c++17 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$here/../.." -o "$tmp/palm_test" "$here/palm_test.cpp"
"$tmp/palm_test"
