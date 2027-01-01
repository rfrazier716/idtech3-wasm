"""The click a menu makes as the pointer moves over its items,
as the shipped build plays it: it must sound like the file and
follow the hand, at first and after the menu has been up a
while (an output queue that grows only shows with time)."""

from idt3e2e import audio, scenario

SOUND = "sound/misc/menu2.wav"
# Two main menu rows, in menu units: every move changes item.
ROWS = (134, 202)
MOVES = 4
IDLE_FRAMES = 600  # about ten seconds between the two rounds
SCORE = 0.9
# A frame or two each for input, the engine and the output; the
# software renderer's slow frames are the rest of the room.
LATE_MS = 150
LISTEN_S = 1.5


@scenario("menu-sound", build="shipped")
def menu_sound(run):
    player = run.player
    recording = audio.Recording.attach(player)
    run.ui.boot(player)
    player.page.evaluate("() => document.exitPointerLock()")
    player.wait(60)
    if not recording.running():
        run.check("the page plays audio", False, "no running AudioContext")
        return
    rate = recording.rate()
    game = run.game
    click = audio.load_sound(game.paths["product"] / game.data["base_dir"],
                             game.data["packs"], SOUND, rate)
    box = player.box()

    def move(row):
        x, y = run.ui.to_canvas(320, row, box["width"], box["height"])
        player.page.mouse.move(box["x"] + x, box["y"] + y)

    def round_of_moves(label):
        move(ROWS[1])
        player.wait(90)
        results = []
        for i in range(MOVES):
            move(ROWS[i % 2])
            at = recording.last_move()
            player.wait(int(LISTEN_S * 60) + 30)
            score, offset = audio.find(
                recording.samples(at, int(LISTEN_S * rate)), click)
            results.append((score, offset * 1000 / rate))
        player.screenshot(f"menu-{label}")
        detail = ", ".join(f"{s:.2f} at {ms:.0f} ms" for s, ms in results)
        faithful = all(s >= SCORE for s, _ in results)
        run.check(f"the menu click sounds like its file ({label})",
                  faithful, detail)
        run.check(f"the menu click follows the pointer ({label})",
                  faithful and all(ms <= LATE_MS for _, ms in results), detail)

    round_of_moves("at once")
    player.wait(IDLE_FRAMES)
    round_of_moves("later")
