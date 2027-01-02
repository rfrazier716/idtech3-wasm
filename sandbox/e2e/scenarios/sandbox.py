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
