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


def audio_session(run):
    """Guide S3 (#262): boot to the menu, start the session on a click
    (a browser starts audio on a click, not on a key: Firefox keeps
    the AudioContext suspended after Enter), and get the recording of
    what is sent to the speakers running. Returns the recording, its
    sample rate, a clock in samples, and the pack directory, or None
    after failing the scenario's "the page plays audio" check."""
    from types import SimpleNamespace

    from idt3e2e import audio
    player = run.player
    recording = audio.Recording.attach(player)
    player.wait_log("sandbox client: menu", 180)
    player.wait(60)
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
        return None
    game = run.game
    return SimpleNamespace(
        audio=audio, recording=recording, rate=recording.rate(),
        packs=game.paths["product"] / game.data["base_dir"],
        pack_names=game.data["packs"],
        now=lambda: player.page.evaluate(
            "() => Math.round(window.__tap.ctx.currentTime"
            " * window.__tap.ctx.sampleRate)"))


@scenario("sound", build="shipped")
def sound(run):
    """Guide S3 (#262): jumping and landing play their cues through
    the engine's audio, on the snapshots that show them. Judged on
    the samples sent to the speakers, found with a matched filter
    against the pack's own files, and on the client's log line for
    each cue."""
    player = run.player
    heard = audio_session(run)
    if heard is None:
        return
    audio, recording, rate, now = (heard.audio, heard.recording,
                                   heard.rate, heard.now)
    jump = audio.load_sound(heard.packs, heard.pack_names, JUMP_SOUND, rate)
    land = audio.load_sound(heard.packs, heard.pack_names, LAND_SOUND, rate)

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


# -- Guide S4 (#263): advanced movement, jump pads and teleporters. -----
#
# The server reports what it did on the console: one line for a jump,
# a jump in the air, a dodge, a stance change, a pad, a teleport, and a
# landing with the highest rise of the flight and where it ended. The
# scenarios drive real keys and read those lines, so the numbers are the
# server's own and the checks do not depend on how fast the software
# renderer draws.

def since(player, mark, text):
    """Console lines after `mark` that contain `text`."""
    return [line for line in player.logs[mark:] if text in line]


def wait_for(player, mark, text, frames=300):
    """Wait until a console line containing `text` appears after
    `mark`; return it, or None after `frames` frames."""
    for _ in range(frames // 5):
        found = since(player, mark, text)
        if found:
            return found[0]
        player.wait(5)
    return None


def save_moves(player):
    """Keep the server's lines for the scenario's artifacts, so a
    reader sees every jump, dodge and landing behind the checks."""
    lines = [l for l in player.logs if "sandbox: client" in l
             or "sandbox client: cue" in l or "sandbox: trigger" in l]
    (player.out / "moves.log").write_text("\n".join(lines) + "\n")


def numbers(line, after):
    """The numbers following `after` in a console line."""
    import re
    tail = line.split(after, 1)[1]
    return [float(n) for n in re.findall(r"-?\d+(?:\.\d+)?", tail)]


def tap(player, key, down=5, up=5):
    """One press of a key: down for `down` frames, up for `up`."""
    player.page.keyboard.down(key)
    player.wait(down)
    player.page.keyboard.up(key)
    player.wait(up)


def land(player, mark):
    """Wait for the landing line after `mark`; return rise and place."""
    line = wait_for(player, mark, "landed", 240)
    if line is None:
        return None, None
    rise, x, y, z = numbers(line, "rise")
    return rise, (x, y, z)


@scenario("double-jump", build="shipped")
def double_jump(run):
    """Guide S4 (#263): a second press of Space in the air jumps
    again, once; holding Space does not, and a third press is
    refused. Judged on the server's own lines for the jumps and the
    highest rise of each flight."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard

    mark = len(player.logs)
    tap(player, "Space", 4, 2)
    single_air = player.screenshot("single-jump-air")
    rise, _ = land(player, mark)
    run.check("one press is one jump from the floor",
              len(since(player, mark, "client 0 jump,")) == 1
              and not since(player, mark, "air jump"))
    run.check("a single jump rises about 46 units",
              rise is not None and 34 <= rise <= 52, f"rise {rise}")

    player.wait(40)
    mark = len(player.logs)
    kb.down("Space")
    player.wait(4)
    kb.up("Space")
    player.wait(10)
    kb.down("Space")
    player.wait(4)
    air = player.screenshot("double-jump-air")
    kb.up("Space")
    line = wait_for(player, mark, "air jump", 60)
    run.check("a second press in the air is a jump in the air",
              line is not None,
              line or "no 'air jump' line")
    if line:
        vz = numbers(line, "vz")[0]
        # The line is written after the step, which has already
        # spent a slice of gravity: 230 less about 13.
        run.check("the jump in the air leaves at about 230 units a second",
                  205 <= vz <= 232, f"vz {vz}")
    double_rise, _ = land(player, mark)
    run.check("the double jump rises well past a single one",
              double_rise is not None and double_rise >= 60,
              f"rise {double_rise}, single {rise}")
    run.check("the double jump went higher than the single jump on screen",
              pictures.changed(single_air, air) >= 0.02,
              f"changed {pictures.changed(single_air, air):.3f}")

    # Three presses in one flight: one jump from the floor, one in
    # the air, and the third has nothing left to spend.
    player.wait(40)
    mark = len(player.logs)
    for _ in range(3):
        tap(player, "Space", 4, 8)
    land(player, mark)
    run.check("a third press in the same flight is refused",
              len(since(player, mark, "air jump")) == 1,
              f"{len(since(player, mark, 'air jump'))} air jumps")

    # Holding the key through a whole flight is one press.
    player.wait(40)
    mark = len(player.logs)
    kb.down("Space")
    player.wait(45)
    kb.up("Space")
    player.wait(30)
    run.check("holding Space never jumps in the air",
              not since(player, mark, "air jump"))
    save_moves(player)
    run.check("the session stayed up", not player.errors)


@scenario("dodge", build="shipped")
def dodge(run):
    """Guide S4 (#263): a double tap of a direction key throws the
    player that way at 400 units a second. One tap, a held key and
    two taps too far apart do nothing."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard
    before = player.screenshot("dodge-before")

    # The controls go backwards, away from the pad and the north wall.
    mark = len(player.logs)
    tap(player, "s", 5, 5)
    player.wait(30)
    kb.down("s")
    player.wait(30)
    kb.up("s")
    player.wait(30)
    tap(player, "s", 5, 30)  # 35 frames, about 560 ms, past the 300 ms window
    tap(player, "s", 5, 20)
    player.wait(60)
    run.check("one tap, a held key and slow taps do not dodge",
              not since(player, mark, "dodge"),
              "; ".join(since(player, mark, "dodge")))

    mark = len(player.logs)
    tap(player, "a", 5, 5)
    kb.down("a")
    player.wait(5)
    line = wait_for(player, mark, "dodge Left", 30)
    during = player.screenshot("dodge-during")
    kb.up("a")
    run.check("a double tap of A dodges left", line is not None,
              line or "no 'dodge Left' line")
    if line:
        speed = numbers(line, "speed")[0]
        vz = numbers(line, "vz")[0]
        run.check("the dodge leaves at about 400 units a second",
                  380 <= speed <= 420, f"speed {speed}")
        run.check("and lifts the player off the floor", vz >= 150,
                  f"vz {vz}")
    rise, place = land(player, mark)
    run.check("the dodge is a hop of about 25 units",
              rise is not None and 15 <= rise <= 35, f"rise {rise}")
    run.check("the dodge moved the player sideways",
              place is not None and place[1] > 100, f"landed at {place}")
    run.check("the view changed with it",
              pictures.changed(before, during) >= 0.03,
              f"changed {pictures.changed(before, during):.3f}")

    player.wait(90)  # out of the cooldown
    mark = len(player.logs)
    tap(player, "w", 5, 5)
    kb.down("w")
    line = wait_for(player, mark, "dodge Forward", 40)
    kb.up("w")
    run.check("a double tap of W dodges forward", line is not None,
              line or "no 'dodge Forward' line")
    player.wait(60)
    save_moves(player)
    run.check("the session stayed up", not player.errors)


@scenario("crouch", build="shipped")
def crouch(run):
    """Guide S4 (#263): C crouches. The range has an arch with 48
    units of clearance: a standing player is stopped at it, a crouched
    one walks under, and stands again only once clear of it."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard
    # To the south-west corner by the walls (west first, so the way
    # does not cross the pad or the ledge), then east along the south
    # wall: the arch spans it at x 368..432.
    player.hold("s", 70, after=5)
    player.hold("d", 90, after=10)
    mark = len(player.logs)
    kb.down("w")
    player.wait(200)
    kb.down("c")
    player.wait(10)
    stuck = player.screenshot("arch-stopped")
    crouch_line = wait_for(player, mark, "crouch", 30)
    run.check("C crouches", crouch_line is not None,
              crouch_line or "no 'crouch' line")
    if crouch_line:
        x = numbers(crouch_line, "at")[0]
        run.check("a standing player was stopped at the arch's face",
                  340 <= x <= 356, f"crouched at x {x}")
    player.wait(90)
    under = player.screenshot("arch-under")
    kb.up("w")
    kb.up("c")
    player.wait(20)
    stand = wait_for(player, mark, "stand", 60)
    run.check("releasing C stands the player up", stand is not None,
              stand or "no 'stand' line")
    if stand:
        x = numbers(stand, "at")[0]
        run.check("and only once the player is past the arch",
                  x >= 447, f"stood at x {x}")
    run.check("the crouched player got through: the view moved on",
              pictures.changed(stuck, under) >= 0.03,
              f"changed {pictures.changed(stuck, under):.3f}")
    save_moves(player)
    run.check("the session stayed up", not player.errors)


@scenario("jump-pad", build="shipped")
def jump_pad(run):
    """Guide S4 (#263): the yellow pad beside the spawn throws the
    player up and across onto a 96-high ledge that no jump reaches.
    Judged on the server's launch and landing lines."""
    spawn = walk_session(run)
    player = run.player
    kb = player.page.keyboard
    mark = len(player.logs)
    kb.down("d")
    line = wait_for(player, mark, "jump pad", 150)
    run.check("walking onto the pad launches the player",
              line is not None,
              line or "no 'jump pad' line")
    if line is None:
        kb.up("d")
        return
    kb.up("d")
    vx, vy, vz = numbers(line, "launched at")
    run.check("the launch is the solver's: up 515, across 124",
              abs(vz - 515) <= 8 and abs(vx - 124) <= 8 and abs(vy) <= 2,
              f"launched at {vx} {vy} {vz}")
    player.wait(22)
    air = player.screenshot("pad-air")
    rise, place = land(player, mark)
    player.wait(30)
    ledge = player.screenshot("pad-ledge")
    run.check("the flight peaks 166 units above the pad",
              rise is not None and abs(rise - 166) <= 10, f"rise {rise}")
    on_ledge = (place is not None and 110 <= place[2] <= 124
                and -44 <= place[0] <= 48 and -200 <= place[1] <= -60)
    run.check("and comes down on the ledge, origin at 120",
              on_ledge, f"landed at {place}")
    run.check("the view changed through the flight",
              pictures.changed(spawn, air) >= 0.1
              and pictures.changed(air, ledge) >= 0.05)
    # The ledge is out of reach of everything else the player can do.
    mark = len(player.logs)
    tap(player, "Space", 4, 10)
    tap(player, "Space", 4, 20)
    player.wait(40)
    run.check("the pad fired once, not again while the player stood on the ledge",
              len(since(player, 0, "jump pad")) == 1,
              f"{len(since(player, 0, 'jump pad'))} launches")
    save_moves(player)
    run.check("the session stayed up", not player.errors)


TELEPORT_SOUND = "sound/teleport.wav"


def aligned_score(heard, sound, at, block=960, slack=200):
    """The mean, over consecutive blocks of `sound`, of each block's
    best normalised correlation with `heard` within `slack` samples of
    where the whole file was found (`at`). 1.0 is a copy that may
    drift in time by up to `slack` samples between blocks."""
    import math
    scores = []
    for start in range(0, len(sound) - block + 1, block):
        ref = sound[start:start + block]
        ref_energy = sum(v * v for v in ref)
        best = 0.0
        for shift in range(-slack, slack + 1, 2):
            lo = at + start + shift
            if lo < 0 or lo + block > len(heard):
                continue
            seg = heard[lo:lo + block]
            energy = sum(v * v for v in seg)
            if energy < 1e-9:
                continue
            best = max(best, sum(a * b for a, b in zip(seg, ref))
                       / math.sqrt(energy * ref_energy))
        scores.append(best)
    return sum(scores) / len(scores) if scores else 0.0


@scenario("teleporter", build="shipped")
def teleporter(run):
    """Guide S4 (#263): the purple pad in the east bay's corner moves
    the player to the spawn bay. Judged on the server's line, the
    client's cue, and the speakers: the pack's teleport sound is found
    in the samples after the teleport and not before."""
    player = run.player
    heard = audio_session(run)
    if heard is None:
        return
    audio, recording, rate, now = (heard.audio, heard.recording,
                                   heard.rate, heard.now)
    teleport = audio.load_sound(heard.packs, heard.pack_names,
                                TELEPORT_SOUND, rate)
    kb = player.page.keyboard
    # The backstop wall stops a walk east at x 625, inside the
    # teleporter's stretch of it (552..616 plus the body).
    start = now()
    kb.down("w")
    player.wait(230)
    kb.up("w")
    player.wait(20)
    east = player.screenshot("teleporter-east")
    quiet = heard_from(recording, start, 2.0, rate)
    score, _ = audio.find(quiet, teleport)
    run.check("the walk east plays no teleport sound", score < 0.6,
              f"score {score:.2f}")
    run.check("nothing teleported on the way",
              not since(player, 0, "teleport to"))
    mark = len(player.logs)
    mark_samples = now()
    kb.down("d")
    line = wait_for(player, mark, "teleport to", 150)
    kb.up("d")
    run.check("walking onto the pad teleports the player",
              line is not None,
              line or "no 'teleport to' line")
    if line is None:
        return
    run.check("to the exit the map names",
              numbers(line, "teleport to") == [-192.0, 128.0, 30.0], line)
    player.wait(90)
    west = player.screenshot("teleporter-west")
    run.check("the view is a different room",
              pictures.changed(east, west) >= 0.2,
              f"changed {pictures.changed(east, west):.3f}")
    heard_after = heard_from(recording, mark_samples, 1.6, rate)
    score, at = audio.find(heard_after, teleport)
    # The recording wanders a little in time while the game draws a new
    # room (each 20 ms block matches its slice of the file at 0.97 or
    # better, at offsets that differ by a millisecond or two), which a
    # single whole-file alignment punishes on a sound this long: score
    # each block at its own best offset instead.
    blocks = aligned_score(heard_after, teleport, at)
    silent = aligned_score(quiet, teleport, audio.find(quiet, teleport)[1])
    run.check("the teleport sounds like its file: every block of it is there",
              blocks >= SOUND_SCORE,
              f"block score {blocks:.2f} at {at * 1000 / rate:.0f} ms"
              f" (whole-file {score:.2f}; the quiet walk scored {silent:.2f})")
    run.check("and the same test finds nothing in the silence before",
              silent < 0.7, f"{silent:.2f}")
    cues = since(player, 0, "cue teleport")
    run.check("the client logged one teleport cue", len(cues) == 1,
              f"{len(cues)} cues")
    run.check("one teleport, not a loop",
              len(since(player, 0, "teleport to")) == 1)
    save_moves(player)
    run.check("the session stayed up", not player.errors)


def course_session(run, name="course"):
    """Boot, choose the course from the menu with C, and wait for
    the session on its map."""
    boot_to_menu(run)
    player = run.player
    player.key("c", 30)
    player.wait_log("sandbox client: session on maps/course.bsp", 90)
    player.wait(90)
    return player.screenshot(name)


def drive_course(run, player, tag="", dawdle=0, from_wall=False,
                 restart=True, expect_start=True):
    """The course from the start line to the loop by real keys (the
    `course` scenario's checks). `tag` prefixes each check and
    screenshot name, `dawdle` is frames spent standing on the far side
    of the second pit, `from_wall` starts from rest at the back wall of
    the start bay, `restart` goes on to cross the start line again, and
    `expect_start` is false for a lap whose run began at the loop's
    crossing of the line (the script ignores a second start)."""
    tag_name = "-" + tag.strip(": ").replace(" ", "-") if tag else ""
    kb = player.page.keyboard
    t0 = len(player.logs)
    if from_wall:
        # Every lap of a timed run starts from rest against the back
        # wall of the start bay, so the laps are the same keys.
        kb.down("s")
        player.wait(40)
        kb.up("s")
        player.wait(20)

    # The double jump over the first pit.
    kb.down("w")
    player.wait(69 if from_wall else 60)
    tap(player, "Space", 3, 0)
    player.wait(22)
    tap(player, "Space", 3, 0)
    started = wait_for(player, t0, "course started", 60)
    land1 = wait_for(player, t0, "landed", 200)
    cp1 = wait_for(player, t0, "checkpoint 1", 60)
    if expect_start:
        run.check(tag + "crossing the start line begins the run",
                  started is not None, started or "no 'course started' line")
    run.check(tag + "a jump and a jump in the air clear the 272-wide pit",
              land1 is not None and "landed" in land1
              and cp1 is not None and not since(player, t0, "hazard"),
              land1 or "no landing")
    shot_landing = player.screenshot("landing" + tag_name)

    # The crouch under the arch.
    mark = len(player.logs)
    kb.down("c")
    player.wait(60)
    shot_arch = player.screenshot("arch-under" + tag_name)
    player.wait(80)
    kb.up("c")
    stand = wait_for(player, mark, "stand", 120)
    kb.up("w")
    crouched = since(player, mark, "crouch")
    # The exact place of the crouch is the `course` scenario's check.
    # A timed lap only needs the crouch and the walk under the arch,
    # because where the player is when the key goes down moves a few
    # units with the machine's load.
    run.check(tag + "a standing player is stopped at the arch's face, a crouched "
              "one walks under it",
              bool(crouched) and (bool(tag) or
                                  500 <= numbers(crouched[0], "at")[0] <= 506),
              crouched[0] if crouched else "no 'crouch' line")
    run.check(tag + "and stands again only once past the arch",
              stand is not None and numbers(stand, "at")[0] >= 648,
              stand or "no 'stand' line")
    player.wait(20)

    # The button that calls the platform.
    mark = len(player.logs)
    kb.down("d")
    called = wait_for(player, mark, "platform called", 90)
    kb.up("d")
    run.check(tag + "walking into the button calls the platform",
              called is not None, called or "no 'platform called' line")
    kb.down("w")
    player.wait(18)
    kb.up("w")
    boards = wait_for(player, mark, "boards mover", 60)
    shot_board = player.screenshot("platform-boarded" + tag_name)
    run.check(tag + "the player steps onto the waiting platform",
              boards is not None, boards or "no 'boards' line")
    start_move = wait_for(player, mark, "mover 72 opening", 120)
    run.check(tag + "the script's one-second wait passes, then the platform moves",
              start_move is not None, start_move or "no 'opening' line")
    player.wait(90)
    shot_mid = player.screenshot("platform-midgap" + tag_name)
    far = wait_for(player, mark, "mover 72 at far end", 300)
    run.check(tag + "the platform reaches the far end", far is not None,
              far or "no 'at far end' line")
    if dawdle:
        # A slower lap: stand on the platform at the far end, which
        # waits six seconds before it goes back.
        player.wait(dawdle)
    kb.down("w")
    left = wait_for(player, mark, "leaves mover 72", 90)
    cp2 = wait_for(player, mark, "checkpoint 2", 120)
    kb.up("w")
    bx = numbers(boards, "at")[0] if boards else 0
    lx = numbers(left, "at")[0] if left else 0
    run.check(tag + "the server carried the rider across the pit: stepped on at "
              "the near edge, off at the far one",
              boards is not None and left is not None
              and bx < 870 and lx > 1090 and lx - bx > 240,
              f"boards x {bx}, leaves x {lx}")
    run.check(tag + "the far side is reached without a fall",
              cp2 is not None and not since(player, t0, "hazard"),
              cp2 or "no checkpoint 2")

    # The button that opens the door, and the door.
    mark = len(player.logs)
    kb.down("w")
    kb.down("d")
    pressed = wait_for(player, mark, "pressed", 90)
    kb.up("d")
    kb.up("w")
    run.check(tag + "the door's button reports a press", pressed is not None,
              pressed or "no 'pressed' line")
    opening = wait_for(player, mark, "mover 70 opening", 60)
    run.check(tag + "the press opens the door", opening is not None,
              opening or "no 'opening' line")
    shot_door_shut = player.screenshot("door-opening" + tag_name)
    kb.down("a")
    player.wait(24)
    kb.up("a")
    kb.down("w")
    at_far = wait_for(player, mark, "mover 70 at far end", 90)
    # No picture here: it takes real time, the pad is a few steps on,
    # and the key must be let go as the pad fires.
    run.check(tag + "the door finishes opening", at_far is not None,
              at_far or "no 'at far end' line")

    # The pad, the ledge, the finish and the loop. The key is let go
    # as the pad fires: held in the air it would carry the player
    # past the ledge.
    mark = len(player.logs)
    pad = wait_for(player, mark, "jump pad", 150)
    kb.up("w")
    landed = wait_for(player, mark, "landed", 200)
    finished = wait_for(player, mark, "course finished", 100)
    player.wait(20)
    shot_finish = player.screenshot("finish" + tag_name)
    no_hazard = not since(player, t0, "hazard")
    kb.down("w")
    looped = wait_for(player, mark, "teleport to", 150)
    kb.up("w")
    run.check(tag + "the pad throws the player onto the ledge",
              pad is not None and landed is not None
              and 110 <= numbers(landed, "at")[2] <= 124
              and numbers(landed, "at")[0] >= 1448,
              f"{pad} / {landed}")
    run.check(tag + "standing on the ledge finishes the run", finished is not None,
              finished or "no 'course finished' line")
    run.check(tag + "the teleporter sends the player back to the start",
              looped is not None and "-192 0 30" in looped,
              looped or "no teleport line")
    if not restart:
        kb.up("w")
        run.check(tag + "no hazard fired on the way round", no_hazard)
        return {"shot_mid": shot_mid, "shot_finish": shot_finish,
                "finished": finished}
    # Back at the start bay, moving forward (the teleporter's exit
    # speed): the start line begins the next run. Keys are held for a
    # moment only, so the player stops short of the first pit.
    mark = len(player.logs)
    kb.down("w")
    again = wait_for(player, mark, "course started", 40)
    kb.up("w")
    run.check(tag + "crossing the start line again begins a new run",
              again is not None, again or "no second start")
    run.check(tag + "no hazard fired on the way round", no_hazard)
    run.check("the session stayed up", not player.errors)
    save_moves(player)
    return {"shot_mid": shot_mid, "shot_finish": shot_finish,
            "finished": finished}


@scenario("course", build="shipped")
def course(run):
    """Guide S5 (#264): the obstacle course from the start line to
    the finish and round again, by real key presses: a double jump
    over the first pit, a crouch under the arch, a button that calls
    the platform across the second pit, a button that opens the
    door, the jump pad onto the ledge, the finish, and the
    teleporter that loops the run."""
    course_session(run)
    drive_course(run, run.player)


# ---------------------------------------------------------------- timer

ATLAS = "gfx/2d/bigchars.tga"
CELL_PX = 20  # an 8x8 glyph at text scale 2 on the 800x600 canvas (x1.25)


HUD_CHARS = "0123456789:.-DONEBSTIM"


def font_glyphs():
    """The HUD font's glyphs as 20x20 grey pictures, cut from the
    pack's own atlas (the file the game draws with), for reading the
    screen."""
    import io
    import zipfile
    from pathlib import Path
    from PIL import Image
    pak = Path(__file__).resolve().parents[3] / "dist-sandbox/sandbox/pak0.pk3"
    with zipfile.ZipFile(pak) as z:
        atlas = Image.open(io.BytesIO(z.read(ATLAS))).convert("RGBA")
    glyphs = {}
    for ch in HUD_CHARS:
        row, col = divmod(ord(ch), 16)
        cell = atlas.crop((col * 8, row * 8, col * 8 + 8, row * 8 + 8))
        alpha = cell.getchannel("A").resize((CELL_PX, CELL_PX), Image.BILINEAR)
        glyphs[ch] = list(alpha.getdata())
    return glyphs


def correlation(a, b):
    """Normalised cross-correlation of two equal-length lists."""
    n = len(a)
    ma, mb = sum(a) / n, sum(b) / n
    cov = sum((x - ma) * (y - mb) for x, y in zip(a, b))
    va = sum((x - ma) ** 2 for x in a)
    vb = sum((y - mb) ** 2 for y in b)
    return cov / ((va * vb) ** 0.5) if va and vb else 0.0


def read_hud_line(shot, line, glyphs, cells=14):
    """Read one line of the top-right timer text off a screenshot: the
    text is right-aligned at the right edge less 10 pixels and a line
    starts at 10 + 25 * line pixels. Each 20x20 cell is correlated with
    every glyph of the pack's font (whiteness against the glyph's
    shape, a pixel either way); an empty cell is a space and a cell
    nothing matches is '?'."""
    from PIL import ImageChops
    r, g, b = shot.convert("RGB").split()
    white = ImageChops.darker(ImageChops.darker(r, g), b)
    right, top = shot.size[0] - 10, 10 + 25 * line
    out = []
    for i in range(cells):
        x0 = right - CELL_PX * (cells - i)
        plain = white.crop((x0, top, x0 + CELL_PX, top + CELL_PX))
        if plain.getextrema()[1] < 140:
            out.append(" ")
            continue
        best, best_score = "?", 0.0
        for ox in (-1, 0, 1):
            for oy in (-1, 0, 1):
                crop = list(white.crop((x0 + ox, top + oy, x0 + ox + CELL_PX,
                                        top + oy + CELL_PX)).getdata())
                for ch, glyph in glyphs.items():
                    score = correlation(crop, glyph)
                    if score > best_score:
                        best, best_score = ch, score
        out.append(best if best_score > 0.4 else "?")
    return "".join(out).strip()


def same_text(read, expected):
    """The read line equals the expected one. The dot and the colon
    are a pixel or two wide at this scale and sometimes do not
    correlate: a '?' is allowed in their place, and nowhere else."""
    return len(read) == len(expected) and all(
        r == e or (r == "?" and e in ".:") for r, e in zip(read, expected))


def read_ms(text):
    """The milliseconds in a read 'TIME m:ss.mmm' line, or None."""
    import re
    m = re.search(r"(\d):(\d\d)\D(\d\d\d)$", text)
    return int(m[1]) * 60000 + int(m[2]) * 1000 + int(m[3]) if m else None


def top_right_text(shot):
    """How much of the top right corner is white text."""
    w, h = shot.size
    return pictures.fraction(shot.crop((w - 300, 0, w, 60)), is_text_white)


def stopped_ms(line):
    """The milliseconds in a 'timer stopped, N ms' line."""
    return int(numbers(line, "stopped,")[0])


@scenario("timer", build="shipped")
def timer(run):
    """Guide S7 (#266): the course timer. The server starts the clock
    when the player crosses the start line and stops it at the finish;
    the HUD draws what the server published, and the session keeps the
    best. Three laps by real keys: a slow one (sets the best), a quick
    one (beats it), a slow one (the best stays). The HUD text is read
    back off the screenshots with the game's own font."""
    shot0 = course_session(run, "course-idle")
    player = run.player
    glyphs = font_glyphs()
    run.check("before a run the timer is not drawn",
              top_right_text(shot0) < 0.004 and not any(
                  "timer" in line for line in player.logs),
              f"white {top_right_text(shot0):.4f}")

    laps, shots = [], []
    for n, (slow, label) in enumerate(((300, "lap 1: "), (0, "lap 2: "),
                                       (300, "lap 3: ")), 1):
        mark = len(player.logs)
        got = drive_course(run, player, tag=label, dawdle=slow,
                           from_wall=True, restart=n < 3, expect_start=n == 1)
        starts = since(player, mark, "timer started")
        stops = since(player, mark, "timer stopped")
        # Lap 1 starts its own run and, crossing the line again after
        # the loop, the next one's; lap 2 holds that one (running back
        # over the line does not restart it) and starts the third at
        # its loop; lap 3 only ends.
        want = (2, 1, 0)[n - 1]
        run.check(label + "the server stops the clock once, at the finish, "
                  "and starts one only at a crossing of the line while idle",
                  len(starts) == want and len(stops) == 1,
                  f"{len(starts)} starts (want {want}), {len(stops)} stops")
        if not stops:
            return
        laps.append((stopped_ms(stops[0]), ", best" in stops[0]))
        shots.append(got)

    # Reading the screenshots takes seconds and the server's clock
    # runs meanwhile, so it waits until the last lap has ended.
    for n, ((ms, _), got) in enumerate(zip(laps, shots), 1):
        label = f"lap {n}: "
        mid = read_hud_line(got["shot_mid"], 0, glyphs)
        mid_best = read_hud_line(got["shot_mid"], 1, glyphs)
        end0 = read_hud_line(got["shot_finish"], 0, glyphs)
        end1 = read_hud_line(got["shot_finish"], 1, glyphs)
        best = min(m for m, _ in laps[:n])
        prev = min((m for m, _ in laps[:n - 1]), default=None)
        run.check(label + ("the running HUD shows no best while none is set"
                           if prev is None else
                           "the running HUD already shows the best so far"),
                  mid_best == "BEST --" if prev is None
                  else same_text(mid_best, f"BEST {format_ms(prev)}"),
                  f"read {mid_best!r}")
        mid_ms = read_ms(mid) if mid.startswith("TIME ") else None
        run.check(label + "the HUD counts while the run is on: read "
                  "between 3 seconds and the lap's time",
                  mid_ms is not None and 3000 < mid_ms < ms, mid)
        run.check(label + "the HUD shows the server's time when it stops",
                  same_text(end0, f"DONE {format_ms(ms)}"),
                  f"read {end0!r}, server {ms} ms")
        run.check(label + "the HUD shows the session best",
                  same_text(end1, f"BEST {format_ms(best)}"),
                  f"read {end1!r}, best {best} ms")

    (t1, best1), (t2, best2), (t3, best3) = laps
    run.check("the first run sets the best, and its HUD showed none before "
              "the run ended", best1)
    run.check("a quicker second run replaces it", t2 < t1 - 1500 and best2,
              f"{t1} then {t2} ms")
    run.check("a slower third run keeps the second's best",
              t3 > t2 + 1500 and not best3, f"{t2} then {t3} ms")
    run.check("a lap takes the server's time, not the test's: between "
              "8 and 40 seconds", all(8000 < t < 40000 for t, _ in laps),
              str([t for t, _ in laps]))
    run.check("no hazard in any lap, and three runs started in all",
              not since(player, 0, "hazard")
              and len(since(player, 0, "timer started")) == 3)
    run.check("the session stayed up", not player.errors)
    # The best lives in the server and lasts as long as it does: a new
    # session starts with nothing drawn, though a best of 13 seconds
    # was set in the last one.
    sessions = sum("session on maps/course.bsp" in l for l in player.logs)
    player.key("Escape", 30)
    player.wait(60)
    player.key("c", 30)
    for _ in range(60):
        if sum("session on maps/course.bsp" in l for l in player.logs) > sessions:
            break
        player.wait(30)
    player.wait(90)
    fresh = player.screenshot("new-session")
    run.check("a new session starts a new timer: none drawn, and the best "
              "of the last session does not show",
              sum("session on maps/course.bsp" in l for l in player.logs)
              > sessions and top_right_text(fresh) < 0.004,
              f"white {top_right_text(fresh):.4f}")
    save_moves(player)


def format_ms(ms):
    """`m:ss.mmm`, as the HUD writes it."""
    return f"{ms // 60000}:{ms // 1000 % 60:02d}.{ms % 1000:03d}"


@scenario("range-script", build="shipped")
def range_script(run):
    """Guide S5 (#264): on the range, the touch pad in front of the
    doorway tells the script 'touched', the script's sequence uses the
    door, and the door (a mover) opens, waits and closes; the purple
    hazard pad in the north room sends the player back to the spawn.
    Judged on the server's lines and the pictures."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard
    t0 = len(player.logs)
    shut = player.screenshot("door-shut")

    # East along the lane to the pad's x, then north onto the pad.
    kb.down("w")
    player.wait(62)
    kb.up("w")
    player.wait(40)
    kb.down("a")
    pressed = wait_for(player, t0, "script: pressed", 120)
    run.check("walking onto the pad tells the script, which runs its sequence",
              pressed is not None, pressed or "no 'pressed' line")
    opening = wait_for(player, t0, "opening", 30)
    run.check("the sequence uses the door, and the door starts to open",
              opening is not None, opening or "no 'opening' line")
    player.wait(14)
    opening_shot = player.screenshot("door-opening")
    at_far = wait_for(player, t0, "at far end", 120)
    run.check("the door reaches the top of its travel",
              at_far is not None, at_far or "no 'at far end' line")
    kb.up("a")

    # Through the doorway into the north room and onto the hazard pad.
    kb.down("a")
    kb.down("w")
    hazard = wait_for(player, t0, "hazard", 200)
    kb.up("a")
    kb.up("w")
    run.check("the hazard pad's touch runs the hazard sequence",
              hazard is not None, hazard or "no 'hazard' line")
    sent = wait_for(player, t0, "sent to", 60)
    run.check("which puts the player back at the spawn",
              sent is not None and "-128 0 30" in sent,
              sent or "no 'sent to' line")
    player.wait(20)
    back = player.screenshot("door-open-from-spawn")
    shown = pictures.changed(shut, back)
    run.check("from the spawn again, the open doorway differs from the shut one",
              shown >= 0.005, f"changed {shown:.4f}")
    returning = wait_for(player, t0, "returning", 400)
    at_start = wait_for(player, t0, "at start", 120)
    run.check("the door waits its three seconds, then comes back down",
              returning is not None and at_start is not None,
              f"{returning} / {at_start}")
    player.wait(20)
    closed = player.screenshot("door-shut-again")
    run.check("and the doorway looks as it did before",
              pictures.changed(shut, closed) < shown / 2,
              f"changed {pictures.changed(shut, closed):.4f}")
    save_moves(player)
    run.check("the session stayed up", not player.errors)


@scenario("course-hazard", build="shipped")
def course_hazard(run):
    """Guide S5 (#264): the pits are hazards, and what a hazard does
    depends on the run's checkpoint register. A single jump from the
    edge falls short of the first pit and the script sends the player
    to the start; after checkpoint one, falling back into the same pit
    sends them to the checkpoint instead."""
    course_session(run)
    player = run.player
    kb = player.page.keyboard
    t0 = len(player.logs)
    kb.down("w")
    player.wait(60)
    tap(player, "Space", 3, 0)
    fell = wait_for(player, t0, "landed", 200)
    kb.up("w")
    hazard = wait_for(player, t0, "hazard", 60)
    sent = wait_for(player, t0, "sent to", 60)
    run.check("a single jump from the edge falls short: the player lands "
              "in the pit, below the floor",
              fell is not None and numbers(fell, "at")[2] < -64,
              fell or "no landing")
    run.check("the pit's touch runs the hazard sequence",
              hazard is not None, hazard or "no 'hazard' line")
    run.check("at checkpoint zero the player goes back to the start",
              sent is not None and "-192 0 30" in sent,
              sent or "no 'sent to' line")
    player.wait(40)
    shot_back = player.screenshot("hazard-at-start")

    # Second try: a jump and a jump in the air, then checkpoint one.
    mark = len(player.logs)
    kb.down("w")
    player.wait(60)
    tap(player, "Space", 3, 0)
    player.wait(22)
    tap(player, "Space", 3, 0)
    cp1 = wait_for(player, mark, "checkpoint 1", 120)
    kb.up("w")
    run.check("a jump and a jump in the air clear it, and checkpoint one is set",
              cp1 is not None, cp1 or "no 'checkpoint 1' line")
    player.wait(60)

    # Walk backwards off the landing into the pit: the checkpoint is
    # where the player comes back.
    mark = len(player.logs)
    kb.down("s")
    hazard = wait_for(player, mark, "hazard", 120)
    kb.up("s")
    sent = wait_for(player, mark, "sent to", 60)
    run.check("falling in again runs the same sequence",
              hazard is not None, hazard or "no 'hazard' line")
    run.check("which now sends the player to checkpoint one, not the start",
              sent is not None and "424 0 30" in sent,
              sent or "no 'sent to' line")
    player.wait(40)
    shot_cp = player.screenshot("hazard-at-checkpoint")
    run.check("and the view is not the start's",
              pictures.changed(shot_back, shot_cp) >= 0.05)
    save_moves(player)
    run.check("the session stayed up", not player.errors)


def probe_place(player, kb):
    """Where the player is, read off the server's crouch and stand
    lines: a crouch and a stand-up, each of which reports the body's
    position. Returns (x, y, z) or None."""
    mark = len(player.logs)
    kb.down("c")
    line = wait_for(player, mark, "crouch", 30)
    kb.up("c")
    wait_for(player, mark, "stand", 30)
    return tuple(numbers(line, "at")) if line else None


@scenario("door-blocked", build="shipped")
def door_blocked(run):
    """Guide S5 (#264): a mover that is blocked waits. The range's door
    comes back down after three seconds; a player standing in the
    doorway is under it, and the door does not crush, push or reverse:
    it holds until the player steps out."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard
    t0 = len(player.logs)
    kb.down("w")
    player.wait(62)
    kb.up("w")
    player.wait(40)
    kb.down("a")
    wait_for(player, t0, "at far end", 200)
    kb.up("a")
    # Walk back into the doorway (y 256 to 272) from the north room,
    # reading the place off the crouch probe and stepping in short hops.
    place = probe_place(player, kb)
    for _ in range(6):
        if place is None or 248 <= place[1] <= 282:
            break
        # Towards y 266: D walks south (toward the door), A north.
        key = "d" if place[1] > 266 else "a"
        hop = max(2, int(abs(place[1] - 266) / 9))
        kb.down(key)
        player.wait(hop)
        kb.up(key)
        player.wait(25)
        place = probe_place(player, kb)
    run.check("the player stands in the doorway under the open door",
              place is not None and 244 <= place[1] <= 284
              and 192 <= place[0] <= 320,
              f"at {place}")
    mark = len(player.logs)
    returning = wait_for(player, mark, "returning", 400)
    blocked = wait_for(player, mark, "blocked by 0", 120)
    run.check("the door starts back down on its timer", returning is not None,
              returning or "no 'returning' line")
    run.check("and is blocked by the player: the pusher refuses, rolls back "
              "and the door holds",
              blocked is not None, blocked or "no 'blocked' line")
    player.wait(80)
    held = not since(player, mark, "at start")
    run.check("a second later the door has still not reached the floor",
              held, "" if held else "the door reached the floor on the player")
    shot = player.screenshot("door-held")
    kb.down("a")
    player.wait(40)
    kb.up("a")
    at_start = wait_for(player, mark, "at start", 300)
    run.check("once the player steps out, the door finishes closing",
              at_start is not None, at_start or "no 'at start' line")
    save_moves(player)
    run.check("the session stayed up", not player.errors)


@scenario("button-relay", build="shipped")
def button_relay(run):
    """Guide S5 (#264): the range's button is a solid brick in the
    wall. Walking into it tells the script; its sequence uses its
    target, a relay, whose own sequence waits 250 ms and uses the
    door. Routing by `target`, timing in the sequence."""
    walk_session(run)
    player = run.player
    kb = player.page.keyboard
    t0 = len(player.logs)
    # East to about x 160, reading the place off the crouch probe.
    kb.down("w")
    player.wait(38)
    kb.up("w")
    player.wait(40)
    place = probe_place(player, kb)
    for _ in range(4):
        if place is None or 140 <= place[0] <= 180:
            break
        key = "w" if place[0] < 160 else "s"
        kb.down(key)
        player.wait(max(2, int(abs(place[0] - 160) / 8)))
        kb.up(key)
        player.wait(25)
        place = probe_place(player, kb)
    run.check("the player is in front of the button, x 140 to 180",
              place is not None and 140 <= place[0] <= 180, f"at {place}")
    mark = len(player.logs)
    kb.down("a")
    pressed = wait_for(player, mark, "script: pressed", 120)
    kb.up("a")
    run.check("walking into the button tells the script",
              pressed is not None, pressed or "no 'pressed' line")
    player.wait(5)
    early = since(player, mark, "opening")
    run.check("the door does not open at once: the relay waits first",
              not early, early[0] if early else "")
    opening = wait_for(player, mark, "mover 70 opening", 60)
    run.check("a quarter of a second later the relay uses the door",
              opening is not None, opening or "no 'opening' line")
    player.wait(30)
    player.screenshot("door-by-button")
    save_moves(player)
    run.check("the session stayed up", not player.errors)
