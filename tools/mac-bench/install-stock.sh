#!/usr/bin/env bash
# Makes ~/ksp-bench/stock on the bench Mac again, from ~/ksp (only read):
# KSP and Squad, no mods, no saves, and this checkout's test driver.
#   tools/mac-bench/install-stock.sh          the whole install
#   tools/mac-bench/install-stock.sh driver   the test driver only, in every install there
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mac=${MAC_BENCH_HOST:?set it to the bench Mac, as ssh takes it: user@address}
just --justfile "$root/justfile" test-driver-build > /dev/null
ssh -o BatchMode=yes "$mac" 'if pgrep -x KSP > /dev/null; then echo "a KSP runs on the Mac: stop it first" >&2; exit 1; fi'
if [ "${1:-all}" = all ]; then
  # .noindex keeps Spotlight from reading six gigabytes while we measure.
  ssh -o BatchMode=yes "$mac" 'set -e
    mkdir -p ~/ksp-bench/installs.noindex; cd ~/ksp-bench/installs.noindex; rm -rf stock; mkdir stock
    for f in ~/ksp/*; do
      case $(basename "$f") in GameData | saves | Screenshots | Logs | KSP.log | thumbs) ;; *) cp -c -R "$f" stock/ ;; esac
    done
    mkdir stock/GameData stock/saves stock/Screenshots stock/Logs
    cp -c -R ~/ksp/GameData/Squad stock/GameData/
    ln -sfn installs.noindex/stock ../stock'
fi
ssh -o BatchMode=yes "$mac" 'cd ~/ksp-bench/installs.noindex && mkdir -p stock/GameData/NovaTestDriver && ls' | while read -r i; do
  scp -q "$root/plugins/Nova.TestDriver/build/Nova.TestDriver.dll" "$mac:ksp-bench/installs.noindex/$i/GameData/NovaTestDriver/" < /dev/null
  echo "test driver: ~/ksp-bench/$i"
done
