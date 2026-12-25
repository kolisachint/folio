#!/bin/sh
# Builds and runs mode_plan_test.cpp with the host compiler.
# CI: add a step running this script next to ink-test.sh, e.g.
#   sh remarkable/shell/pen/tests/mode-plan-test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CXX:-c++}" -std=c++17 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$here/../.." -o "$tmp/mode_plan_test" "$here/mode_plan_test.cpp"
"$tmp/mode_plan_test"
