/*
 * idtech3-wasm: the cbot client shim. Gathers the latest snapshot
 * into copied facts and asks the binder for one usercmd intent.
 *
 * Cbot is a test instrument, default off. The controls (cl_cbot,
 * cl_cbot_seed, cl_cbot_debug, harness_cbot_fault) are read by name
 * and deliberately not registered: registering a cvar would shift
 * guest cvar handles in default-off runs and perturb corpus
 * goldens. `+set cl_cbot 1` creates the cvar for cbot runs.
 *
 * Sensory scope is the audit surface: everything handed over is
 * copied from the latest received snapshot, the gamestate
 * configstrings, and the client's own view angles. No guest memory,
 * no server state, no entities outside the snapshot. The seam is
 * debt for 7.2 Client host and network channel.
 */
#include "client.h"
#include "cl_cbot.h"
#include "../qcommon/cm_rust.h"
#include "../qcommon/console_rust.h"

/* The console Engine for shims (console_rust.c). C-internal. */
idt3_console_t *idt3_c_console_engine( void );
int idt3_rs_cbot_decide( idt3_console_t *console, idt3_cm_world_t *world,
	const idt3_cbot_facts_t *facts, idt3_cbot_answer_t *answer );
int idt3_rs_cbot_load_map( idt3_console_t *console, idt3_cm_world_t *world,
	const unsigned char *aas, int aas_len, int expected_checksum,
	idt3_cbot_nav_answer_t *answer );

#define CBOT_MAX_ENTITIES 256

static qboolean cbot_was_enabled;
/* Map identity the navigation offer was made for. Cleared when
 * cbot is disabled, so re-enabling reloads; a map or server
 * change reloads. Before gamestate (no map name, not active)
 * nothing is attempted; the first active frame loads. */
static char cbot_nav_map[MAX_QPATH];
static int cbot_nav_server_id;
static qboolean cbot_nav_offered;

/* Offers maps/<map>.aas through the normal filesystem. Missing
 * or unreadable AAS offers NULL and cbot steers as slice 1; the
 * pure-server pak layout may hide the file in deployment, so
 * absence is a normal state, not an error. */
static void OfferNavigation( qboolean debug ) {
	char aas_name[MAX_QPATH];
	size_t len;
	void *buffer = NULL;
	long file_len;
	idt3_cbot_nav_answer_t nav;

	Q_strncpyz( aas_name, cl.mapname, sizeof( aas_name ) );
	len = strlen( aas_name );
	if ( len > 4 && !strcmp( aas_name + len - 4, ".bsp" ) ) {
		strcpy( aas_name + len - 4, ".aas" );
	} else {
		Q_strcat( aas_name, sizeof( aas_name ), ".aas" );
	}
	file_len = FS_ReadFile( aas_name, &buffer );
	if ( file_len <= 0 || !buffer ) {
		file_len = 0;
		buffer = NULL;
	}
	idt3_rs_cbot_load_map( idt3_c_console_engine(), CM_RustWorld(),
		(const unsigned char *)buffer, (int)file_len,
		Cvar_VariableIntegerValue( "sv_mapChecksum" ), &nav );
	if ( buffer ) {
		FS_FreeFile( buffer );
	}
	Q_strncpyz( cbot_nav_map, cl.mapname, sizeof( cbot_nav_map ) );
	cbot_nav_server_id = cl.serverId;
	cbot_nav_offered = qtrue;
	if ( debug ) {
		Com_Printf( "CBOT_NAV_LOAD map=%s aas=%s loaded=%i areas=%u "
			"goals=%u checksum=%i\n", cl.mapname, aas_name,
			nav.loaded, nav.areas, nav.goals, nav.checksum_match );
	}
}

static const char *Configstring( int index ) {
	int offset;

	if ( index < 0 || index >= MAX_CONFIGSTRINGS ) {
		return "";
	}
	offset = cl.gameState.stringOffsets[index];
	if ( offset < 0 || offset >= MAX_GAMESTATE_CHARS ) {
		return "";
	}
	return cl.gameState.stringData + offset;
}

static void CopyTrajectory( idt3_cbot_trajectory_t *out, const trajectory_t *tr ) {
	out->kind = tr->trType;
	out->time = tr->trTime;
	out->duration = tr->trDuration;
	VectorCopy( tr->trBase, out->base );
	VectorCopy( tr->trDelta, out->delta );
}

static void CopyPlayer( idt3_cbot_player_t *out ) {
	const playerState_t *ps = &cl.snap.ps;
	int i;

	Com_Memset( out, 0, sizeof( *out ) );
	out->client_num = ps->clientNum;
	out->command_time = ps->commandTime;
	VectorCopy( ps->origin, out->origin );
	VectorCopy( ps->velocity, out->velocity );
	/* Absolute view direction. cl.viewangles is in usercmd space:
	 * the game adds ps.delta_angles (spawn/teleport offset) to the
	 * command angles to get the real view. Handing cbot the raw
	 * cl.viewangles, and stamping its absolute intent back into
	 * cl.viewangles, rotated every shot and strafe by the spawn
	 * delta (about 90 degrees of yaw on aggressor): the bot aimed
	 * perfectly in its own diagnostics and fired perpendicular to
	 * the target on the server. Convert both ways in the shim so
	 * the crate contract stays absolute degrees. */
	for ( i = 0 ; i < 3 ; i++ ) {
		out->view_angles[i] = cl.viewangles[i]
			+ SHORT2ANGLE( ps->delta_angles[i] );
	}
	out->health = ps->stats[STAT_HEALTH];
	/* bg_public.h inserts STAT_PERSISTANT_POWERUP under
	 * MISSIONPACK, shifting STAT_WEAPONS/STAT_ARMOR by one. The
	 * OpenArena and missionpack guests use the shifted layout;
	 * baseq3 guests do not. The engine build defines neither, so
	 * the game directory decides. Reading the unshifted indices
	 * against an OA guest reports weapons=0 and armor=the weapons
	 * bitmask, which slice 1b's check caught as a bot that never
	 * fires or switches. */
	{
		const char *game = Cvar_VariableString( "fs_game" );
		const char *basegame = Cvar_VariableString( "com_basegame" );
		qboolean shifted = !strcmp( game, "baseoa" )
			|| !strcmp( game, "missionpack" )
			|| !strcmp( basegame, "baseoa" )
			|| !strcmp( basegame, "missionpack" );
		out->armor = ps->stats[shifted ? STAT_ARMOR + 1 : STAT_ARMOR];
		out->weapons = ps->stats[shifted ? STAT_WEAPONS + 1 : STAT_WEAPONS];
	}
	out->team = ps->persistant[PERS_TEAM];
	out->weapon = ps->weapon;
	out->weapon_state = ps->weaponstate;
	for ( i = 0 ; i < MAX_WEAPONS ; i++ ) {
		out->ammo[i] = ps->ammo[i];
	}
	for ( i = 0 ; i < MAX_POWERUPS ; i++ ) {
		out->powerups[i] = ps->powerups[i];
	}
	out->pm_type = ps->pm_type;
	out->pm_flags = ps->pm_flags;
	out->ground_entity = ps->groundEntityNum;
	out->view_height = ps->viewheight;
}

static int CopyEntities( idt3_cbot_entity_t *out ) {
	int count = cl.snap.numEntities;
	int i;

	if ( count > CBOT_MAX_ENTITIES ) {
		count = CBOT_MAX_ENTITIES;
	}
	if ( count < 0 ) {
		count = 0;
	}
	for ( i = 0 ; i < count ; i++ ) {
		const entityState_t *es = &cl.parseEntities[
			( cl.snap.parseEntitiesNum + i ) & ( MAX_PARSE_ENTITIES - 1 ) ];
		idt3_cbot_entity_t *e = &out[i];

		Com_Memset( e, 0, sizeof( *e ) );
		e->number = es->number;
		e->entity_type = es->eType;
		e->flags = es->eFlags;
		CopyTrajectory( &e->pos, &es->pos );
		CopyTrajectory( &e->apos, &es->apos );
		VectorCopy( es->origin, e->origin );
		VectorCopy( es->angles, e->angles );
		e->model_index = es->modelindex;
		e->client_num = es->clientNum;
		e->solid = es->solid;
		e->event = es->event;
		e->event_parm = es->eventParm;
		e->powerups = es->powerups;
		e->weapon = es->weapon;
		e->ground_entity = es->groundEntityNum;
	}
	return count;
}


/* idtech3-wasm: trajectory position at snapshot time, stock
 * formulas (bg_misc.c is not linked into the client). Unknown
 * kinds answer their base: trace capture must not drop. */
static void EvalTrajectory( const idt3_cbot_trajectory_t *tr,
	int at_time, vec3_t result ) {
	float dt;
	int i;
	VectorCopy( tr->base, result );
	switch ( tr->kind ) {
	case 2: /* linear */
	case 5: /* gravity */
		dt = ( at_time - tr->time ) * 0.001f;
		for ( i = 0 ; i < 3 ; i++ ) result[i] += dt * tr->delta[i];
		if ( tr->kind == 5 ) result[2] -= 0.5f * 800.0f * dt * dt;
		break;
	case 3: /* linear stop */
		if ( at_time > tr->time + tr->duration )
			at_time = tr->time + tr->duration;
		dt = ( at_time - tr->time ) * 0.001f;
		if ( dt < 0 ) dt = 0;
		for ( i = 0 ; i < 3 ; i++ ) result[i] += dt * tr->delta[i];
		break;
	case 4: /* sine */
		if ( tr->duration != 0 ) {
			float phase = sin( ( at_time - tr->time )
				/ (float)tr->duration * 6.2831853f );
			for ( i = 0 ; i < 3 ; i++ )
				result[i] += phase * tr->delta[i];
		}
		break;
	default:
		break;
	}
}

qboolean CL_CbotIntent( idt3_cbot_answer_t *answer ) {
	idt3_cbot_facts_t facts;
	idt3_cbot_entity_t entities[CBOT_MAX_ENTITIES];
	idt3_cm_rules_t rules;
	const char *items;
	const char *flag_status;
	qboolean enabled = Cvar_VariableIntegerValue( "cl_cbot" ) != 0;

	Com_Memset( answer, 0, sizeof( *answer ) );
	if ( !enabled && !cbot_was_enabled ) {
		/* Default off: stock input, no crossing, no new cvar. */
		return qfalse;
	}
	if ( !enabled ) {
		cbot_nav_offered = qfalse;
		cbot_nav_map[0] = '\0';
	}
	cbot_was_enabled = enabled;

	Com_Memset( &facts, 0, sizeof( facts ) );
	facts.enabled = enabled;
	facts.debug = Cvar_VariableIntegerValue( "cl_cbot_debug" ) != 0;
	{
		const char *fault = Cvar_VariableString( "harness_cbot_fault" );
		facts.fault = !strcmp( fault, "inject" ) ? 1
			: !strcmp( fault, "still" ) ? 2
			: !strcmp( fault, "blind" ) ? 3
			: !strcmp( fault, "no-nav" ) ? 4 : 0;
	}
	facts.seed_setting = Cvar_VariableIntegerValue( "cl_cbot_seed" );
	facts.harness_seed = Cvar_VariableIntegerValue( "harness_seed" );
	facts.active = enabled
		&& clc.state == CA_ACTIVE
		&& cl.snap.valid
		&& !clc.demoplaying
		&& cl.parseEntitiesNum - cl.snap.parseEntitiesNum < MAX_PARSE_ENTITIES;
	facts.server_time = cl.serverTime;
	facts.snapshot_time = cl.snap.serverTime;
	facts.server_id = cl.serverId;
	CM_RustRules( &rules );
	facts.no_curves = rules.no_curves;
	facts.point_curve_clip = rules.point_curve_clip;
	facts.record_debug = rules.record_debug;
	facts.map_name = (const unsigned char *)cl.mapname;
	facts.map_name_len = (int)strlen( cl.mapname );
	items = Configstring( CS_ITEMS );
	facts.items_present = (const unsigned char *)items;
	facts.items_present_len = (int)strlen( items );
	flag_status = Configstring( CS_FLAGSTATUS );
	facts.flag_status = (const unsigned char *)flag_status;
	facts.flag_status_len = (int)strlen( flag_status );
	facts.scores[0] = atoi( Configstring( CS_SCORES1 ) );
	facts.scores[1] = atoi( Configstring( CS_SCORES2 ) );
	facts.warmup_time = atoi( Configstring( CS_WARMUP ) );
	facts.intermission = atoi( Configstring( CS_INTERMISSION ) ) != 0;
	CopyPlayer( &facts.me );
	facts.entities = entities;
	facts.entity_count = facts.active ? CopyEntities( entities ) : 0;

	if ( enabled && facts.active && cl.mapname[0]
		&& ( !cbot_nav_offered
			|| strcmp( cbot_nav_map, cl.mapname )
			|| cbot_nav_server_id != cl.serverId ) ) {
		OfferNavigation( facts.debug );
	}

	idt3_rs_cbot_decide( idt3_c_console_engine(), CM_RustWorld(), &facts, answer );

	/* idtech3-wasm: event-trace capture (cl_cbot_debug 2). One
	 * structured line per decision: bot state, intent, decision
	 * diagnostics, nav goal, and the snapshot entities cbot was
	 * handed (PVS set). Default off; harness trace.py scrapes. */
	if ( enabled && Cvar_VariableIntegerValue( "cl_cbot_debug" ) >= 2
		&& answer->decides > 0 ) {
		char ents[4096];
		int off = 0;
		int i;
		ents[0] = '\0';
		for ( i = 0 ; i < facts.entity_count ; i++ ) {
			const idt3_cbot_entity_t *e = &entities[i];
			int n;
			if ( e->entity_type != ET_PLAYER && e->entity_type != ET_ITEM ) {
				continue;
			}
			{
				/* Snapshot origin is the trajectory base (often
				 * 0,0,0 for players); evaluate at snapshot time,
				 * as the host does for cbot's view. */
				vec3_t origin;
				EvalTrajectory( &e->pos, cl.snap.serverTime, origin );
				n = Com_sprintf( ents + off, sizeof( ents ) - off,
					"%s%i,%i,%i,%.0f,%.0f,%.0f,%.0f,%i,%i,%i",
					off ? ";" : "", e->number, e->entity_type,
					e->client_num, origin[0], origin[1],
					origin[2], e->angles[1], e->weapon,
					e->model_index, e->event );
			}
			if ( n < 0 || off + n >= (int)sizeof( ents ) ) {
				break;
			}
			off += n;
		}
		Com_Printf( "CBOT_FRAME t=%i snap=%i decides=%u "
			"pos=%.0f,%.0f,%.0f vel=%.0f,%.0f,%.0f "
			"view=%.1f,%.1f health=%i armor=%i weapon=%i ammo=%i "
			"intent=%i,%i,%i,%i,%i target=%i range=%.0f aim=%.2f "
			"los=%i fire=%i blocked=%i desired=%i "
			"nav=%i goal=%.0f,%.0f,%.0f wp=%.0f,%.0f,%.0f "
			"step=%u/%u areas=%u arrivals=%u ground=%i pm=%i "
			"state=%i,%i,%.0f,%.0f,%.0f,%i,%.0f,%.0f,%.0f,%i,%i,"
			"%i,%i,%.1f,%.1f,%.2f,%.2f,%i,%i,%.0f,%.0f,%.0f,%i,"
			"%u,%i,%.0f,%i,%u,%.0f,%.1f,%i,%i,%u,%u "
			"ents=%s\n",
			facts.server_time, facts.snapshot_time, answer->decides,
			facts.me.origin[0], facts.me.origin[1], facts.me.origin[2],
			facts.me.velocity[0], facts.me.velocity[1],
			facts.me.velocity[2],
			answer->view_angles[0], answer->view_angles[1],
			facts.me.health, facts.me.armor, facts.me.weapon,
			facts.me.weapon >= 0 && facts.me.weapon < MAX_WEAPONS
				? facts.me.ammo[facts.me.weapon] : -1,
			answer->forward, answer->right, answer->up,
			answer->buttons, answer->weapon,
			answer->frame_target, answer->frame_range,
			answer->frame_aim_err, answer->frame_los,
			answer->frame_fire, answer->frame_blocked,
			answer->frame_desired, answer->nav_state,
			answer->nav_goal[0], answer->nav_goal[1],
			answer->nav_goal[2], answer->nav_waypoint[0],
			answer->nav_waypoint[1], answer->nav_waypoint[2],
			answer->nav_route_step, answer->nav_route_steps,
			answer->nav_areas_visited, answer->nav_goal_arrivals,
			facts.me.ground_entity, facts.me.pm_type,
			answer->st_goal_kind, answer->st_goal_entity,
			answer->st_goal_origin[0], answer->st_goal_origin[1],
			answer->st_goal_origin[2], answer->st_goal_until,
			answer->st_route_goal[0], answer->st_route_goal[1],
			answer->st_route_goal[2], answer->st_route_until,
			answer->st_repath_at, answer->st_target,
			answer->st_last_seen, answer->st_aim[0],
			answer->st_aim[1], answer->st_aim_error[0],
			answer->st_aim_error[1], answer->st_desired_until,
			answer->st_next_switch, answer->st_anchor[0],
			answer->st_anchor[1], answer->st_anchor[2],
			answer->st_anchor_at, answer->st_stuck_count,
			answer->st_recovery_until, answer->st_recovery_yaw,
			answer->st_recovery_back, answer->st_blacklist,
			answer->st_roam_yaw, answer->st_roam_pitch,
			answer->st_roam_until, answer->st_area,
			answer->st_visited, answer->st_rng_lo, ents );
	}

	if ( facts.debug && enabled && answer->decides > 0
		&& answer->decides % 100 == 0 ) {
		Com_Printf( "CBOT_NAV areas_visited=%u areas_total=%u "
			"travel_mask=%u arrivals=%u nav_state=%i "
			"goal=%.0f,%.0f,%.0f waypoint=%.0f,%.0f,%.0f "
			"step=%u/%u\n",
			answer->nav_areas_visited, answer->nav_areas_total,
			answer->nav_travel_mask, answer->nav_goal_arrivals,
			answer->nav_state,
			answer->nav_goal[0], answer->nav_goal[1],
			answer->nav_goal[2], answer->nav_waypoint[0],
			answer->nav_waypoint[1], answer->nav_waypoint[2],
			answer->nav_route_step, answer->nav_route_steps );
		Com_Printf( "CBOT_COMBAT fire_cmds=%u fire_los=%u "
			"aim_le2=%u aim_le5=%u aim_gt5=%u blocked_aim=%u "
			"switches_completed=%u\n",
			answer->fire_cmds, answer->fire_los_cmds,
			answer->aim_le2, answer->aim_le5, answer->aim_gt5,
			answer->blocked_aim, answer->switches_completed );
	}

	if ( facts.debug && answer->reset ) {
		if ( answer->fault_bypass ) {
			Com_Printf( "CBOT_FAULT %s map=%s\n",
				Cvar_VariableString( "harness_cbot_fault" ), cl.mapname );
		} else if ( enabled ) {
			Com_Printf( "CBOT active map=%s seed=%08x%08x\n",
				cl.mapname, answer->seed_hi, answer->seed_lo );
		}
	}
	if ( answer->has_intent ) {
		/* Absolute intent back to usercmd space (see CopyPlayer).
		 * After the debug prints, which report absolute angles. */
		int i;
		for ( i = 0 ; i < 3 ; i++ ) {
			answer->view_angles[i] -= SHORT2ANGLE(
				cl.snap.ps.delta_angles[i] );
		}
	}
	return answer->has_intent ? qtrue : qfalse;
}
