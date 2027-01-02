"""#252: a map whose background music file ships in the packs must
load from the menus without stalling the engine worker in
CG_S_STARTBACKGROUNDTRACK.

`smoke.py --map` passes `+map` at startup before the music file is
readable, which skips the decode; `map-load` starts `oa_rpg3dm2`,
which ships no music file. Selecting `oa_minia` (music/OA06.ogg in
pak6-patch088.pk3) from the Single Player menu exercises the real
player path.
"""

import time

from idt3e2e import pictures, scenario

# Second level thumbnail ("OA_MINIA") on the Tier 1 Choose Level
# screen, in q3_ui 640x480 coordinates.
OA_MINIA = (240, 120)

# The broken O(n^2) synchronous Vorbis decode stalls the worker for
# minutes inside CG_INIT. 60 s leaves generous room for software
# rendering under xvfb while catching the hang.
LOAD_TIMEOUT_S = 60


@scenario("map-music", build="shipped")
def map_music(run):
    player = run.player
    player.wait_log(run.ui.data["boot_log"], 180)
    player.wait(300)
    menu = player.screenshot("boot-menu")
    run.ui.click(player, "single_player", 120)
    run.ui.point(player, OA_MINIA)
    player.click_button(60)
    player.screenshot("selected-oa-minia")
    run.ui.click(player, "fight", 120)
    run.ui.click(player, "skill_2", 60)
    run.ui.click(player, "fight", 60, leaves_menu=True)
    arrived, deadline = False, time.time() + LOAD_TIMEOUT_S
    image = None
    while not arrived and time.time() < deadline:
        player.wait(30)
        image = player.screenshot("in-map")
        arrived = run.ui.hud.read(image, "health") is not None
    run.check("oa_minia loads from the menu", arrived,
              "" if arrived else f"health HUD not seen within {LOAD_TIMEOUT_S}s")
    if image is not None:
        lit = pictures.lit(image)
        moved = pictures.changed(menu, image)
        run.check("the match screen is drawn",
                  arrived and lit >= 0.05 and moved >= 0.3,
                  f"lit {lit:.3f}, changed {moved:.3f}")
