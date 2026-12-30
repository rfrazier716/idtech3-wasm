"""S4 (#203) push-cube scenarios: boot, push, and the
shell-to-session-to-shell transition, on the shipped build.

The shipped build here is the push-cube variant
(tools/build.sh --push-cube into dist-pushcube/): same page and
host as the product, composed with the native game instead of
QVM OpenArena. Judged by the screen and the console, like the
OpenArena journeys.
"""

from idt3e2e import pictures, scenario


def boot_to_shell(run):
    player = run.player
    player.wait_log("pushcube shell active", 180)
    player.wait(60)
    return player.screenshot("shell")


def enter_session(run):
    player = run.player
    player.key("Enter", 30)
    player.wait_log("pushcube client: session on maps/pushcube.bsp", 90)
    player.wait(60)
    return player.screenshot("session")


@scenario("boot", build="shipped")
def boot(run):
    player = run.player
    shell = boot_to_shell(run)
    lit = pictures.lit(shell)
    run.check("the shell is drawn", lit >= 0.005, f"lit {lit:.3f}")
    run.check("the shell logged its entry",
              any("pushcube client: shell" in line for line in player.logs))


@scenario("push", build="shipped")
def push(run):
    player = run.player
    boot_to_shell(run)
    session = enter_session(run)
    lit = pictures.lit(session)
    run.check("the session view is drawn", lit >= 0.05, f"lit {lit:.3f}")
    run.check("the server spawned the player",
              any("pushcube: client 0 spawned" in line
                  for line in player.logs))
    # Spawn faces the cube 128 units away. Hold forward: contact
    # at about half a second, then the cube slides ahead of the
    # player to the east wall. Two pictures during the hold must
    # differ well after contact; a player stopped against an
    # unpushable cube would give two identical pictures.
    player.page.keyboard.down("w")
    player.wait(30)
    contact = player.screenshot("push-contact")
    player.wait(60)
    pushed = player.screenshot("push-pushed")
    player.page.keyboard.up("w")
    player.wait(30)
    moved = pictures.changed(contact, pushed)
    run.check("walking pushes the cube", moved >= 0.05,
              f"changed {moved:.3f}")
    moved = pictures.changed(session, pushed)
    run.check("the view travelled with the cube", moved >= 0.2,
              f"changed {moved:.3f}")


@scenario("shell-session-shell", build="shipped")
def shell_session_shell(run):
    player = run.player
    shell = boot_to_shell(run)
    session = enter_session(run)
    moved = pictures.changed(shell, session)
    run.check("Enter enters the session", moved >= 0.2,
              f"changed {moved:.3f}")
    player.key("Escape", 30)
    player.wait_log("pushcube client: shell (session ended, entries 2)", 20)
    player.wait(30)
    back = player.screenshot("shell-again")
    moved = pictures.changed(session, back)
    run.check("Escape returns to the shell", moved >= 0.2,
              f"changed {moved:.3f}")
    # Shell state survived the session: the entries count the
    # shell draws (and logs) advanced instead of resetting, and
    # a second session can start from the same shell.
    run.check("shell state preserved across the session",
              any("entries 2" in line for line in player.logs))
    enter_session(run)
    player.key("Escape", 30)
    player.wait_log("pushcube client: shell (session ended, entries 3)", 20)
    run.check("a second session round-trips through the shell",
              any("entries 3" in line for line in player.logs))
