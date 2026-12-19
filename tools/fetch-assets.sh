#!/usr/bin/env bash
# Fetch OpenArena 0.8.8 free assets into dist/baseoa (not committed).
set -euo pipefail
cd "$(dirname "$0")/.."

URL="https://download.tuxfamily.org/openarena/rel/088/openarena-0.8.8.zip"
SHA="5a8faf7f5b51f351b0a1618c06b6b98a5f1a6758f1d39818de2c87df2a0bac4a"
mkdir -p .cache dist/baseoa

if [ ! -f .cache/openarena-0.8.8.zip ]; then
    curl -L -C - --retry 5 -o .cache/openarena-0.8.8.zip "$URL"
fi
echo "$SHA  .cache/openarena-0.8.8.zip" | sha256sum -c -

unzip -qo .cache/openarena-0.8.8.zip 'openarena-0.8.8/baseoa/*.pk3' -d .cache/oa
cp .cache/oa/openarena-0.8.8/baseoa/*.pk3 dist/baseoa/
ls -lh dist/baseoa/
