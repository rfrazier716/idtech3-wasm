"""S5 (#213) no-game boot scenario, on the shipped build.

The shipped build here is the no-game variant
(tools/build.sh --no-game into dist-nogame/): legacy QVM
support off and no native game composed, so the engine boots
to the host console fallback and logs "no game registered"
instead of loading a UI guest. That log line, with no page
errors, is the whole verdict.
"""

from idt3e2e import scenario


@scenario("boot", build="shipped")
def boot(run):
    player = run.player
    player.wait_log("no game registered", 180)
    player.wait(60)
    player.screenshot("no-game")
    run.check("boot logged no game registered",
              any("no game registered" in line for line in player.logs))
    run.check("no UI guest loaded",
              not any("UI guest loaded" in line for line in player.logs))
