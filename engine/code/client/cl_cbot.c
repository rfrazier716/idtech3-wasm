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

#define CBOT_MAX_ENTITIES 256

static qboolean cbot_was_enabled;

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
	/* The client's own view direction, what the next usercmd would
	 * carry if the player did nothing. */
	VectorCopy( cl.viewangles, out->view_angles );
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
	cbot_was_enabled = enabled;

	Com_Memset( &facts, 0, sizeof( facts ) );
	facts.enabled = enabled;
	facts.debug = Cvar_VariableIntegerValue( "cl_cbot_debug" ) != 0;
	{
		const char *fault = Cvar_VariableString( "harness_cbot_fault" );
		facts.fault = !strcmp( fault, "inject" ) ? 1
			: !strcmp( fault, "still" ) ? 2
			: !strcmp( fault, "blind" ) ? 3 : 0;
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

	idt3_rs_cbot_decide( idt3_c_console_engine(), CM_RustWorld(), &facts, answer );

	if ( facts.debug && answer->reset ) {
		if ( answer->fault_bypass ) {
			Com_Printf( "CBOT_FAULT %s map=%s\n",
				Cvar_VariableString( "harness_cbot_fault" ), cl.mapname );
		} else if ( enabled ) {
			Com_Printf( "CBOT active map=%s seed=%08x%08x\n",
				cl.mapname, answer->seed_hi, answer->seed_lo );
		}
	}
	return answer->has_intent ? qtrue : qfalse;
}
