#!/bin/sh
# Builds and runs sleep_policy_test.cpp with the host compiler.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CXX:-c++}" -std=c++17 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$here/.." -o "$tmp/sleep_policy_test" "$here/sleep_policy_test.cpp"
"$tmp/sleep_policy_test"
