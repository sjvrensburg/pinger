#!/usr/bin/env bash
# Put the licences beside a packaged game (Q341): scripts/copy-licences.sh DIR
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$1/licences"
cp "$root/packaging/LICENSE.txt" "$1/LICENSE.txt"
cp "$root/LICENSE-MIT" "$1/licences/MIT.txt"
cp "$root/LICENSE-APACHE" "$1/licences/APACHE-2.0.txt"
cp "$root/LICENSE-CC0" "$1/licences/CC0-1.0.txt"
cp "$root/packaging/THIRD-PARTY.txt" "$1/licences/THIRD-PARTY.txt"
