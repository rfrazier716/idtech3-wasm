# no-game e2e

Boot scenario for the no-game build variant (SDK campaign
#127, slice S5 #213): legacy QVM support off and no native
game composed. `tools/build.sh --no-game` builds the same
page and host into `dist-nogame/`; it fetches no packs and
boots to the host console fallback, logging
`no game registered`. `game.json` points `product` at that
directory.

    ./tools/build.sh --no-game
    idt3-e2e harness/e2e/games/no-game boot
