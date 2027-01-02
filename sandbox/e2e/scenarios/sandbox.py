"""Guide S1 (#260) sandbox scenarios: boot, and start-stop, on the
shipped build (tools/build.sh --sandbox into dist-sandbox/).

Judged by the screen, the console and the network, like the
OpenArena journeys. The network check is the two-way deletability
claim from the page's side: the sandbox fetches its own pack and
not one path under any other game's directory.
"""

from idt3e2e import pictures, scenario
from idt3e2e.browser import BrowserPage

OTHER_GAMES = ("baseoa/", "baseq3/", "missionpack/")


def cold_boot(run):
    """Boot the page again in a fresh browser context, with a
    request listener attached before the first navigation, so the
    window holds every fetch of a cold start (nothing cached in
    OPFS to hide one). The listener sees the engine worker's
    requests too. Replaces `run.player` with the new page."""
    old = run.player
    url = old.page.url
    viewport = old.page.viewport_size
    old.page.goto("about:blank")  # stop the first boot
    context = old.page.context.browser.new_context(viewport=viewport)
    player = BrowserPage(context.new_page(), old.out)
    urls = []
    player.page.on("request", lambda r: urls.append(r.url))
    run.player = player
    player.open(url)
    return urls


def boot_to_menu(run):
    urls = cold_boot(run)
    player = run.player
    player.wait_log("sandbox client: menu", 180)
    player.wait(60)
    return urls, player.screenshot("menu")


def start_session(run, name="session"):
    player = run.player
    player.key("Enter", 30)
    player.wait_log("sandbox client: session on maps/range.bsp", 90)
    player.wait(90)
    return player.screenshot(name)


@scenario("boot", build="shipped")
def boot(run):
    urls, menu = boot_to_menu(run)
    player = run.player
    lit = pictures.lit(menu)
    run.check("the menu is drawn", lit >= 0.005, f"lit {lit:.3f}")
    run.check("the client game logged its menu",
              any("sandbox client: menu" in line for line in player.logs))
    run.check("the cold boot fetched its own pack",
              any(u.endswith("/sandbox/pak0.pk3") for u in urls),
              f"{len(urls)} requests")
    others = [u for u in urls if any(f"/{g}" in u for g in OTHER_GAMES)]
    run.check("zero fetches under baseoa, baseq3 or missionpack",
              not others, ", ".join(others[:3]))
    run.check("no 'no game registered' fallback",
              not any("no game registered" in line for line in player.logs))


@scenario("start-stop", build="shipped")
def start_stop(run):
    urls, menu = boot_to_menu(run)
    player = run.player
    session = start_session(run)
    lit = pictures.lit(session)
    white = pictures.white(session)
    run.check("the range is drawn, not a blank canvas", lit >= 0.05,
              f"lit {lit:.3f}")
    run.check("the range is not a white-out", white < 0.5,
              f"white {white:.3f}")
    run.check("the server spawned the player at the map's spawn",
              any("sandbox: client 0 spawned at -128 0 24" in line
                  for line in player.logs))
    moved = pictures.changed(menu, session)
    run.check("Enter leaves the menu for the map", moved >= 0.2,
              f"changed {moved:.3f}")
    player.key("Escape", 30)
    player.wait_log("sandbox client: menu (session ended, entries 2)", 20)
    player.wait(30)
    back = player.screenshot("menu-again")
    moved = pictures.changed(session, back)
    run.check("Escape returns to the menu", moved >= 0.2,
              f"changed {moved:.3f}")
    run.check("the menu after the session matches the first menu",
              pictures.changed(menu, back) < 0.02,
              f"changed {pictures.changed(menu, back):.3f}")
    start_session(run, "session-again")
    player.key("Escape", 30)
    player.wait_log("sandbox client: menu (session ended, entries 3)", 20)
    run.check("a second session round-trips through the menu",
              any("entries 3" in line for line in player.logs))
    others = [u for u in urls if any(f"/{g}" in u for g in OTHER_GAMES)]
    run.check("still zero fetches from other games' directories",
              not others, ", ".join(others[:3]))


def walk_session(run):
    """Boot, start the session, and return the screenshot of the
    spawn view. The pointer is not locked by Enter alone in a
    headless browser; `take_mouse` does that where a scenario
    needs the mouse."""
    boot_to_menu(run)
    return start_session(run, "spawn")


@scenario("move", build="shipped")
def move(run):
    """Guide S2 (#261): WASD and the jump move the player through
    the server, and the camera follows what the snapshots say."""
    spawn = walk_session(run)
    player = run.player
    player.hold("w", 50)
    forward = player.screenshot("forward")
    run.check("W walks the player forward: the view changed",
              pictures.changed(spawn, forward) >= 0.05,
              f"changed {pictures.changed(spawn, forward):.3f}")
    player.hold("s", 50)
    back = player.screenshot("back")
    run.check("S walks back: the view changed again",
              pictures.changed(forward, back) >= 0.05,
              f"changed {pictures.changed(forward, back):.3f}")
    player.hold("d", 50)
    strafe = player.screenshot("strafe")
    run.check("D strafes: the view changed",
              pictures.changed(back, strafe) >= 0.03,
              f"changed {pictures.changed(back, strafe):.3f}")
    run.check("the session stayed up", not player.errors)


@scenario("look-jump", build="shipped")
def look_jump(run):
    """Guide S2 (#261): the mouse turns the view and Space lifts the
    camera, both through the server."""
    spawn = walk_session(run)
    player = run.player
    # A browser only hands the pointer over on a click.
    player.click_canvas()
    run.check("the click locks the pointer", player.pointer_locked())
    # Playwright reports a move on a locked pointer as the offset
    # from the window's centre, so strokes that keep the centre's
    # height turn the view without tilting it. Count what the page
    # received, as the framework's own mouse strokes do.
    b = player.box()
    x, y = b["x"] + b["width"] / 2, b["y"] + b["height"] / 2
    player.page.evaluate("""() => {
        window.__travel = 0;
        addEventListener("mousemove", e => { window.__travel += e.movementX; });
    }""")
    for _ in range(30):
        if player.page.evaluate("() => window.__travel") >= 400:
            break
        player.page.mouse.move(x + 200, y)
        player.wait(2)
    travel = player.page.evaluate("() => window.__travel")
    run.check("the page received the mouse travel", travel >= 400,
              f"travel {travel}")
    player.wait(20)
    turned = player.screenshot("turned")
    run.check("moving the mouse turns the view",
              pictures.changed(spawn, turned) >= 0.2,
              f"changed {pictures.changed(spawn, turned):.3f}")
    player.page.keyboard.down("Space")
    player.wait(12)
    air = player.screenshot("jump-air")
    player.page.keyboard.up("Space")
    player.wait(90)
    landed = player.screenshot("jump-landed")
    run.check("Space lifts the camera",
              pictures.changed(turned, air) >= 0.02,
              f"changed {pictures.changed(turned, air):.3f}")
    run.check("the player lands where the jump began",
              pictures.changed(turned, landed) < 0.02,
              f"changed {pictures.changed(turned, landed):.3f}")


# The crosshair's green (crosshair_tga in build_pak.py: 64, 255, 96).
def is_green(p):
    return p[0] < 130 and p[1] > 200 and p[2] < 160


def is_text_white(p):
    return min(p) > 200


def region(image, x0, y0, x1, y1):
    """A sub-picture from fractions of the width and height."""
    w, h = image.size
    return image.crop((int(w * x0), int(h * y0), int(w * x1), int(h * y1)))


@scenario("hud", build="shipped")
def hud(run):
    """Guide S3 (#262): the session draws a crosshair at the middle
    of the screen and a readout at the bottom left, through the ui
    crate, on top of the scene. The menu has neither."""
    urls, menu_png = boot_to_menu(run)
    menu = menu_png
    player = run.player
    standing = start_session(run, "hud-standing")
    centre = region(standing, 0.45, 0.42, 0.55, 0.58)
    corner = region(standing, 0.0, 0.84, 0.30, 1.0)
    # The arms are two pixels thick on a 32 pixel picture, so a
    # fraction of the box is small; the menu's zero is the contrast.
    greens = pictures.fraction(centre, is_green)
    run.check("a crosshair is drawn at the middle of the screen",
              greens >= 0.008, f"green {greens:.3f}")
    run.check("the menu has no crosshair",
              pictures.fraction(region(menu, 0.45, 0.42, 0.55, 0.58),
                                is_green) < 0.002)
    run.check("the readout draws text at the bottom left",
              pictures.fraction(corner, is_text_white) >= 0.02,
              f"white {pictures.fraction(corner, is_text_white):.3f}")
    # The readout is the server's numbers: SPEED changes once the
    # player walks, and the crosshair does not move.
    player.page.keyboard.down("w")
    player.wait(50)
    moving = player.screenshot("hud-moving")
    player.page.keyboard.up("w")
    glyphs = lambda img: region(img, 0.0, 0.84, 0.30, 1.0).convert("L") \
        .point(lambda v: 255 if v > 200 else 0)
    from PIL import ImageChops
    differing = pictures.fraction(
        ImageChops.difference(glyphs(standing), glyphs(moving)),
        lambda p: p > 0)
    run.check("the readout changes when the player moves",
              differing >= 0.003, f"differing {differing:.4f}")
    run.check("the crosshair is still at the middle while moving",
              pictures.fraction(region(moving, 0.45, 0.42, 0.55, 0.58),
                                is_green) >= 0.008)
    run.check("the session stayed up", not player.errors)


JUMP_SOUND, LAND_SOUND = "sound/jump.wav", "sound/land.wav"
SOUND_SCORE = 0.9
LISTEN_S = 1.6


def heard_from(recording, at, seconds, rate):
    return recording.samples(at, int(seconds * rate))


@scenario("sound", build="shipped")
def sound(run):
    """Guide S3 (#262): jumping and landing play their cues through
    the engine's audio, on the snapshots that show them. Judged on
    the samples sent to the speakers, found with a matched filter
    against the pack's own files, and on the client's log line for
    each cue."""
    from idt3e2e import audio
    player = run.player
    recording = audio.Recording.attach(player)
    player.wait_log("sandbox client: menu", 180)
    player.wait(60)
    # A browser starts audio on a click, not on a key: Firefox keeps
    # the AudioContext suspended after Enter. The menu starts the
    # session on a click as well.
    player.click_canvas()
    player.wait_log("sandbox client: session on maps/range.bsp", 90)
    player.wait(90)
    # The host resumes its AudioContext on the first pointerdown or
    # keydown after the context exists; the one on the menu may
    # have come first, so gesture again until the tap runs.
    for _ in range(5):
        if recording.running():
            break
        player.click_canvas()
        player.wait(30)
    if not recording.running():
        state = player.page.evaluate(
            "() => ({ctx: window.__tap.ctx && window.__tap.ctx.state,"
            " chunks: window.__tap.chunks.length})")
        run.check("the page plays audio", False,
                  f"no running AudioContext: {state}")
        return
    rate = recording.rate()
    game = run.game
    packs = game.paths["product"] / game.data["base_dir"]
    jump = audio.load_sound(packs, game.data["packs"], JUMP_SOUND, rate)
    land = audio.load_sound(packs, game.data["packs"], LAND_SOUND, rate)
    now = lambda: player.page.evaluate(
        "() => Math.round(window.__tap.ctx.currentTime"
        " * window.__tap.ctx.sampleRate)")

    # A silent stretch first: nothing has asked for a cue, so the
    # matched filter must not find either file. This is what gives
    # the positive scores below their meaning.
    mark = now()
    player.wait(int(LISTEN_S * 60))
    quiet = heard_from(recording, mark, LISTEN_S, rate)
    quiet_jump = audio.find(quiet, jump)[0]
    quiet_land = audio.find(quiet, land)[0]
    run.check("standing still plays neither cue",
              quiet_jump < 0.6 and quiet_land < 0.6,
              f"jump {quiet_jump:.2f}, land {quiet_land:.2f}")
    run.check("no cue was logged while standing",
              not any("sandbox client: cue" in line for line in player.logs))

    # One hop: Space down, then up once the player has left the floor.
    mark = now()
    player.page.keyboard.down("Space")
    player.wait(15)
    player.page.keyboard.up("Space")
    player.screenshot("sound-jump-air")
    player.wait(int(LISTEN_S * 60) + 30)
    heard = heard_from(recording, mark, LISTEN_S, rate)
    j_score, j_at = audio.find(heard, jump)
    l_score, l_at = audio.find(heard, land)
    j_ms, l_ms = j_at * 1000 / rate, l_at * 1000 / rate
    run.check("the jump sounds like its file", j_score >= SOUND_SCORE,
              f"score {j_score:.2f} at {j_ms:.0f} ms")
    run.check("the landing sounds like its file", l_score >= SOUND_SCORE,
              f"score {l_score:.2f} at {l_ms:.0f} ms")
    run.check("the landing comes after the jump, a hop later",
              l_ms - j_ms >= 400, f"{l_ms - j_ms:.0f} ms apart")
    cues = [line for line in player.logs if "sandbox client: cue" in line]
    run.check("the client logged one jump and one landing, in order",
              [c.split("cue ")[-1].strip() for c in cues] == ["jump", "land"],
              f"{len(cues)} lines")
    run.check("the session stayed up", not player.errors)
