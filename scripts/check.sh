#!/usr/bin/env bash
# Single runnable baseline check matching CI's nine gates.
# Uses `upstroke-build` automatically when present (or UPSTROKE_CARGO_WRAPPER) so
# concurrent runs on a shared build box isolate target directories safely.
#
# Usage:
#   bash scripts/check.sh            # all 9 baseline gates
#   bash scripts/check.sh --fast     # the 5 shell gates only
#   bash scripts/check.sh --no-tests # fmt, clippy, MSRV, and the 5 shell gates
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

mode="full"
case "${1:-}" in
  "") ;;
  --fast) mode="fast" ;;
  --no-tests) mode="no-tests" ;;
  -h|--help)
    sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    echo "usage: bash scripts/check.sh [--fast|--no-tests]" >&2
    exit 2
    ;;
esac

cargo_cmd=(cargo)
if [[ -n "${UPSTROKE_CARGO_WRAPPER:-}" ]]; then
  cargo_cmd=("$UPSTROKE_CARGO_WRAPPER" cargo)
elif command -v upstroke-build >/dev/null 2>&1; then
  cargo_cmd=(upstroke-build cargo)
fi

run_step() {
  echo "==> $*"
  "$@"
}

if [[ "$mode" != "fast" ]]; then
  run_step "${cargo_cmd[@]}" fmt --check
  run_step "${cargo_cmd[@]}" clippy --all-targets --all-features -- -D warnings
  if [[ "$mode" == "full" ]]; then
    run_step "${cargo_cmd[@]}" test --all-targets --all-features
  fi
  run_step "${cargo_cmd[@]}" +1.85.0 check --locked --all-targets --all-features
fi

shopt -s nullglob
gates=(.github/scripts/test-*.sh)
shopt -u nullglob
if (( ${#gates[@]} == 0 )); then
  echo "error: no .github/scripts/test-*.sh gates found" >&2
  exit 1
fi
for gate in "${gates[@]}"; do
  run_step bash "$gate"
done

echo "baseline check ($mode): PASS"
