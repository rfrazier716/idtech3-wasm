#!/usr/bin/env bash
# Build the raw wasm32-unknown-unknown host-web module plus the
# hand-written JS shell.
#
#   tools/build.sh             product build into dist/
#   tools/build.sh --debug     debug build into dist-debug/
#   tools/build.sh --push-cube native proof game into dist-pushcube/
#                              (legacy QVM support off, S5 #213)
#   tools/build.sh --sandbox   sandbox game into dist-sandbox/ (legacy
#                              QVM off, no OpenArena packs; the pack is
#                              baked by sandbox/tools/build_pak.py)
#   tools/build.sh --no-game   no game registered into dist-nogame/
#                              (legacy off, no native game; boots
#                              to the host console fallback)
#
# The product build carries no test instrumentation: no harness
# feature, and web/raw.html takes no URL parameters and exposes
# no globals. The debug build turns on the harness feature
# (ledger, transcripts, virtual clock, network schedule, scenes,
# fault injection) and installs web/raw-debug.html as its
# raw.html, so harness scripts and the gate use the same file
# names in either folder. Never deploy dist-debug/.
# Assets are user-supplied or fetched separately into
# dist/baseoa by tools/fetch-assets.sh and preserved here;
# dist-debug/ links its pack folders to dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

mode=product
case "${1:-}" in
    "") ;;
    --debug) mode=debug ;;
    --push-cube) mode=push-cube ;;
    --sandbox) mode=sandbox ;;
    --no-game) mode=no-game ;;
    *) echo "usage: tools/build.sh [--debug|--push-cube|--sandbox|--no-game]" >&2; exit 2 ;;
esac

if [ "$mode" = debug ]; then
    out=dist-debug
    page=web/raw-debug.html
    worker=web/engine-worker-debug.js
    map=build/host_web-debug.map
    IDT3_HARNESS=1 ./tools/build-host-web.sh
elif [ "$mode" = push-cube ]; then
    out=dist-pushcube
    page=web/raw.html
    worker=web/engine-worker.js
    map=build/host_web-pushcube.map
    IDT3_HARNESS=0 IDT3_PUSH_CUBE=1 IDT3_LEGACY_QVM=0 ./tools/build-host-web.sh
elif [ "$mode" = sandbox ]; then
    out=dist-sandbox
    page=web/raw.html
    worker=web/engine-worker.js
    map=build/host_web-sandbox.map
    IDT3_HARNESS=0 IDT3_SANDBOX=1 IDT3_LEGACY_QVM=0 ./tools/build-host-web.sh
elif [ "$mode" = no-game ]; then
    out=dist-nogame
    page=web/raw.html
    worker=web/engine-worker.js
    map=build/host_web-nogame.map
    IDT3_HARNESS=0 IDT3_LEGACY_QVM=0 ./tools/build-host-web.sh
else
    out=dist
    page=web/raw.html
    worker=web/engine-worker.js
    map=build/host_web.map
    IDT3_HARNESS=0 ./tools/build-host-web.sh
fi

mkdir -p "$out" build
cp dist-host/host_web.wasm "$out/host_web.wasm"
cp dist-host/host_web.map "$map"
cp web/host.js "$out/host.js"
cp web/engine-client.js web/engine-worker-core.js web/jank.js web/capture.js "$out/"
cp "$worker" "$out/engine-worker.js"
cp "$page" "$out/raw.html"
cp web/index.html "$out/index.html"
if [ "$mode" = debug ] || [ "$mode" = push-cube ]; then
    mkdir -p dist
    for packs in baseoa baseq3 missionpack; do
        mkdir -p "dist/$packs"
        if [ ! -e "$out/$packs" ]; then
            ln -s "../dist/$packs" "$out/$packs"
        fi
    done
    if [ "$mode" = push-cube ]; then
        mkdir -p "$out/pushcube" build/pushcube/maps
        python3 examples/push-cube/tools/map2bsp.py examples/push-cube/map/pushcube.map build/pushcube/maps/pushcube.bsp
        python3 -c "import zipfile,pathlib; out=pathlib.Path('dist-pushcube/pushcube/pak0.pk3'); z=zipfile.ZipFile(out,'w',zipfile.ZIP_DEFLATED); z.write('build/pushcube/maps/pushcube.bsp','maps/pushcube.bsp'); z.close(); print(out, out.stat().st_size)"
    fi
elif [ "$mode" = sandbox ]; then
    # ANCHOR: sandbox_build
    # No baseoa/baseq3/missionpack links: the sandbox build owns
    # its directory and fetches nothing from any other game. The
    # pack is baked from committed text sources, straight into
    # $out/sandbox/pak0.pk3 (needs q3map2; see sandbox/README.md).
    python3 sandbox/tools/build_pak.py
    cp sandbox/index.html "$out/index.html"
    # ANCHOR_END: sandbox_build
else
    # The flipped artifact must not carry the old entry beside it.
    rm -f "$out/ioquake3.html" "$out/ioquake3.js" "$out/ioquake3.wasm" \
          "$out/ioquake3-config.json" "$out/rewrite-overlay.js"
fi
bytes=$(wc -c < "$out/host_web.wasm")
echo "host_web.wasm ($mode): $bytes bytes (report-only)"
echo "Built. Serve with: python3 -m http.server -d $out 8000"
