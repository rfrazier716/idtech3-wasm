"""Numbers of the game code (engine/code/game: bg_public.h,
bg_misc.c). OpenArena's modules lay stats out as a missionpack
build does: the persistent powerup sits at 2."""

EVENT_BITS = 0x300  # EV_EVENT_BITS, set on repeated events
EVENTS = {14: "jump", 19: "pickup", 21: "no ammo", 22: "change weapon",
          23: "fire"}

ITEMS = dict(enumerate((
    "item_armor_shard", "item_armor_combat", "item_armor_body",
    "item_health_small", "item_health", "item_health_large",
    "item_health_mega", "weapon_gauntlet", "weapon_shotgun",
    "weapon_machinegun", "weapon_grenadelauncher",
    "weapon_rocketlauncher", "weapon_lightning", "weapon_railgun",
    "weapon_plasmagun", "weapon_bfg", "weapon_grapplinghook",
    "ammo_shells", "ammo_bullets", "ammo_grenades", "ammo_cells",
    "ammo_lightning", "ammo_rockets", "ammo_slugs", "ammo_bfg",
    "holdable_teleporter", "holdable_medkit", "item_quad"), start=1))

# weapon_t
GAUNTLET, MACHINEGUN, SHOTGUN, GRENADE, ROCKET = 1, 2, 3, 4, 5
LIGHTNING, RAILGUN, PLASMA, BFG = 6, 7, 8, 9

# stats[], persistant[], powerups[]
HEALTH, WEAPONS, ARMOR = 0, 3, 4
SCORE = 0
QUAD = 1

# pm_type
NORMAL, DEAD, INTERMISSION = 0, 3, 5
