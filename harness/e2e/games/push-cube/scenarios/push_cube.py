"""S4 (#203) push-cube scenarios: boot, push, and the
shell-to-session-to-shell transition, on the shipped build.

Scaffold stubs: the native game crates exist but no host
composes them yet (rust/pushcube-app is unconsumed), so each
scenario fails one check naming that, honestly, rather than
skipping or passing. The fill drives the real game here:
boot lands in the minimal shell, Enter enters the session,
walking pushes the cube, Escape/disconnect returns to the
shell with shell state preserved.
"""

from idt3e2e import scenario

STUB = ("S4 scaffold (#203): native push-cube is not composed "
        "by any host yet; the fill wires pushcube-app and "
        "drives this scenario for real")


@scenario("boot", build="shipped")
def boot(run):
    # Fill: wait for the shell log line, screenshot the minimal
    # shell, check it is drawn and covers the screen.
    run.check("push-cube boots into its shell", False, STUB)


@scenario("push", build="shipped")
def push(run):
    # Fill: enter the session, hold forward into the cube, check
    # the view/cube moved (screenshot change plus console log).
    run.check("walking pushes the cube", False, STUB)


@scenario("shell-session-shell", build="shipped")
def shell_session_shell(run):
    # Fill: shell -> Enter -> session -> Escape (and, separately,
    # disconnect) -> shell again, shell state preserved.
    run.check("shell to session to shell", False, STUB)
