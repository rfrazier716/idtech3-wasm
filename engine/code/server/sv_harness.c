/*
 * idtech3-wasm: live-match ledger for harness/checks/bot-match.
 *
 * Off unless +set harness_match <ticks>. Then every server tick writes one
 * JSON line to harness_match_out, with the events since the last tick before
 * it. Observes at existing boundaries: the two guests' system calls,
 * SV_ClientThink, the loopback packets, and the end of a server tick.
 * Nothing here feeds back into the game, except
 *  - botlib draws from its own random stream (BotLib_Rand), so what the
 *    client draws from rand() cannot change what bots do;
 *  - harness_match_fault <goal|entity|usercmd|packet> spoils one thing once at
 *    tick harness_match_fault_tick, to show that the ledger notices.
 *
 * With harness_net, sv_net_harness.c adds its own lines (pkt, net).
 *
 * Line types: meta, bot (handle -> client), cmd, goal, move, weapon, sound,
 * tick, snap, summary. See harness/checks/bot-match/README.md.
 */
#include "server.h"
#include "../qcommon/vm_local.h"
#include "../renderercommon/tr_types.h"
#include "../cgame/cg_public.h"
#include "../botlib/botlib.h"
#include "../botlib/be_aas.h"
#include "../botlib/be_ai_goal.h"
#include "../botlib/be_ai_move.h"
#include "sv_harness.h"
#include "../qcommon/vm_transcript.h"
#include "sv_rust.h" /* idtech3-wasm: M3.11 observer shapes */

extern botlib_export_t	*botlib_export;

#define TRAP_HASH_ARGS	10		// the VM hands every trap at least this many
#define SNAP_TICKS		20		// one second at sv_fps 20
#define MAX_HANDLES		( MAX_CLIENTS + 1 )
#define MAX_SFX_NAMES	1024

typedef struct {
	int			count;
	uint64_t	hash;
} stream_t;

typedef enum { FAULT_NONE, FAULT_GOAL, FAULT_ENTITY, FAULT_USERCMD, FAULT_PACKET } fault_t;

static struct {
	qboolean	checked, on;
	int			ticks, tick;
	fault_t		fault;
	int			faultTick;
	FILE		*out;
	uint32_t	botRng;

	stream_t	gameTraps, cgameTraps, packets, refEntities;	// since the last tick
	int			packetBytes, scenes;
	vec3_t		viewOrg, viewForward;
	vm_t		*cgame;
	char		sfx[MAX_SFX_NAMES][MAX_QPATH];

	int			moveClient[MAX_HANDLES];
	int			moveKey[MAX_HANDLES][4];	// goal area, travel type, failure, blocked
	int			weapon[MAX_HANDLES];
	int			totals[5];					// cmd, goal, move, weapon, sound
} hm;

enum { TOTAL_CMD, TOTAL_GOAL, TOTAL_MOVE, TOTAL_WEAPON, TOTAL_SOUND };

uint64_t Harness_Hash( uint64_t h, const void *data, size_t len ) {
	const byte *p = data;

	while ( len-- ) {
		h = ( h ^ *p++ ) * 0x100000001b3ull;
	}
	return h;
}

static void StreamAdd( stream_t *s, const void *data, size_t len ) {
	s->count++;
	s->hash = Harness_Hash( s->hash, data, len );
}

// Guest memory is megabytes, so by word.
static uint64_t HashGuest( const vm_t *vm ) {
	uint64_t h = 0xcbf29ce484222325ull;
	const uint32_t *p;
	int n;

	if ( !vm || !vm->dataBase ) {
		return 0;
	}
	p = (const uint32_t *)vm->dataBase;
	for ( n = ( vm->dataMask + 1 ) / 4; n > 0; n-- ) {
		h = ( h ^ *p++ ) * 0x100000001b3ull;
		h ^= h >> 32;
	}
	return h;
}

static qboolean On( void ) {
	if ( !hm.checked ) {
		const char *f = Cvar_VariableString( "harness_match_fault" );
		const char *path = Cvar_VariableString( "harness_match_out" );

		hm.checked = qtrue;
		hm.ticks = Cvar_VariableIntegerValue( "harness_match" );
		if ( hm.ticks <= 0 ) {
			return qfalse;
		}
		hm.out = fopen( path[0] ? path : "/match.jsonl", "wb" );
		if ( !hm.out ) {
			Com_Error( ERR_FATAL, "harness_match: cannot write '%s'", path );
		}
		hm.on = qtrue;
		hm.faultTick = Cvar_VariableIntegerValue( "harness_match_fault_tick" );
		hm.fault = !strcmp( f, "goal" ) ? FAULT_GOAL
			: !strcmp( f, "entity" ) ? FAULT_ENTITY
			: !strcmp( f, "usercmd" ) ? FAULT_USERCMD
			: !strcmp( f, "packet" ) ? FAULT_PACKET : FAULT_NONE;
		hm.botRng = (uint32_t)Cvar_VariableIntegerValue( "harness_seed" ) ^ 0x626f7473u;	// "bots"
		// The fault is not in the ledger: that would be a difference by itself.
		fprintf( hm.out, "{\"t\":\"meta\",\"seed\":%i,\"ticks\":%i}\n",
			Cvar_VariableIntegerValue( "harness_seed" ), hm.ticks );
	}
	return hm.on;
}

static qboolean TakeFault( fault_t kind ) {
	if ( hm.fault != kind || hm.tick < hm.faultTick ) {
		return qfalse;
	}
	hm.fault = FAULT_NONE;
	Com_Printf( "HARNESS_MATCH_FAULT tick=%i\n", hm.tick );
	return qtrue;
}

#ifndef IDT3_RUST_SERVER
// Faults go to a bot in play: nothing much can go wrong for a dead one.
static qboolean BotInPlay( int client ) {
	const client_t *cl = &svs.clients[client];

	return cl->state == CS_ACTIVE && cl->netchan.remoteAddress.type == NA_BOT
		&& SV_GameClientNum( client )->pm_type == PM_NORMAL;
}
#else
/* The host's bots-in-play list from the last entity-fault
 * verdict, for the usercmd fault (M3.11). */
static int botsInPlay[MAX_CLIENTS];
static int botsInPlayCount;

static qboolean BotInPlay( int client ) {
	int i;

	for ( i = 0; i < botsInPlayCount; i++ ) {
		if ( botsInPlay[i] == client ) {
			return qtrue;
		}
	}
	return qfalse;
}
#endif

// Called by botlib for every random number.
int BotLib_Rand( void ) {
	if ( !On() ) {
		return rand();
	}
	hm.botRng = hm.botRng * 1664525u + 1013904223u;
	return (int)( hm.botRng >> 16 ) & 0x7fff;
}

void Harness_MatchUsercmd( int client, usercmd_t *cmd ) {
	if ( !On() ) {
		return;
	}
	if ( hm.fault == FAULT_USERCMD && BotInPlay( client ) && TakeFault( FAULT_USERCMD ) ) {
		cmd->angles[YAW] += 182;	// one degree
	}
	Harness_NetUsercmd( client, cmd );
	hm.totals[TOTAL_CMD]++;
	fprintf( hm.out, "{\"t\":\"cmd\",\"c\":%i,\"time\":%i,\"angles\":[%i,%i,%i],"
		"\"move\":[%i,%i,%i],\"buttons\":%i,\"weapon\":%i}\n",
		client, cmd->serverTime, cmd->angles[0], cmd->angles[1], cmd->angles[2],
		cmd->forwardmove, cmd->rightmove, cmd->upmove, cmd->buttons, cmd->weapon );
}

// Loopback traffic, as sent. Returns qfalse if the packet is to be lost.
qboolean Harness_MatchPacket( int sock, int length, const void *data ) {
	if ( !On() ) {
		return qtrue;
	}
	StreamAdd( &hm.packets, &sock, sizeof( sock ) );
	hm.packets.hash = Harness_Hash( hm.packets.hash, data, length );
	hm.packetBytes += length;
	return !( sock == NS_SERVER && TakeFault( FAULT_PACKET ) );
}

static void GoalLine( const char *kind, int handle, const bot_goal_t *g ) {
	hm.totals[TOTAL_GOAL]++;
	fprintf( hm.out, "{\"t\":\"goal\",\"kind\":\"%s\",\"h\":%i,\"area\":%i,\"ent\":%i,"
		"\"number\":%i,\"flags\":%i,\"origin\":[%.3f,%.3f,%.3f]}\n",
		kind, handle, g->areanum, g->entitynum, g->number, g->flags,
		g->origin[0], g->origin[1], g->origin[2] );
}

static qboolean ValidHandle( intptr_t h ) {
	return h > 0 && h < MAX_HANDLES;
}

static void *GuestPtr( const unsigned char *guest, unsigned int mask,
	intptr_t ptr ) {
	return (void *)( guest + ( (unsigned int)ptr & mask ) );
}

static void ObserveBot( intptr_t *args, intptr_t ret,
	const unsigned char *guest, unsigned int mask ) {
	bot_goal_t goal;

	switch ( args[0] ) {
	case BOTLIB_AI_ALLOC_GOAL_STATE:
		fprintf( hm.out, "{\"t\":\"bot\",\"goalState\":%i,\"client\":%i}\n", (int)ret, (int)args[1] );
		break;
	case BOTLIB_AI_INIT_MOVE_STATE:
		if ( ValidHandle( args[1] ) ) {
			hm.moveClient[args[1]] = ( (bot_initmove_t *)GuestPtr( guest, mask, args[2] ) )->client;
		}
		break;
	case BOTLIB_AI_CHOOSE_LTG_ITEM:
	case BOTLIB_AI_CHOOSE_NBG_ITEM:
		// botlib has put its choice on the goal stack
		if ( ret && botlib_export->ai.BotGetTopGoal( args[1], &goal ) ) {
			GoalLine( args[0] == BOTLIB_AI_CHOOSE_LTG_ITEM ? "long" : "nearby", args[1], &goal );
		}
		break;
	case BOTLIB_AI_PUSH_GOAL:
		GoalLine( "push", args[1], GuestPtr( guest, mask, args[2] ) );
		break;
	case BOTLIB_AI_MOVE_TO_GOAL:
		if ( ValidHandle( args[2] ) ) {
			const bot_moveresult_t *r = GuestPtr( guest, mask, args[1] );
			int key[4] = { ( (bot_goal_t *)GuestPtr( guest, mask, args[3] ) )->areanum, r->traveltype, r->failure, r->blocked };

			if ( memcmp( key, hm.moveKey[args[2]], sizeof( key ) ) ) {
				memcpy( hm.moveKey[args[2]], key, sizeof( key ) );
				hm.totals[TOTAL_MOVE]++;
				fprintf( hm.out, "{\"t\":\"move\",\"client\":%i,\"goalArea\":%i,\"travel\":%i,"
					"\"failure\":%i,\"blocked\":%i,\"dir\":[%.3f,%.3f,%.3f]}\n",
					hm.moveClient[args[2]], key[0], key[1], key[2], key[3],
					r->movedir[0], r->movedir[1], r->movedir[2] );
			}
		}
		break;
	case BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON:
		if ( ValidHandle( args[1] ) && hm.weapon[args[1]] != ret ) {
			hm.weapon[args[1]] = ret;
			hm.totals[TOTAL_WEAPON]++;
			fprintf( hm.out, "{\"t\":\"weapon\",\"h\":%i,\"weapon\":%i}\n", (int)args[1], (int)ret );
		}
		break;
	}
}

// The goal fault: the bot goes for what the last bot chose instead.
static void SpoilGoal( int handle ) {
	static bot_goal_t last;
	bot_goal_t goal;

	if ( !botlib_export->ai.BotGetTopGoal( handle, &goal ) ) {
		return;
	}
	if ( last.areanum && last.areanum != goal.areanum && TakeFault( FAULT_GOAL ) ) {
		botlib_export->ai.BotPopGoal( handle );
		botlib_export->ai.BotPushGoal( handle, &last );
	}
	last = goal;
}

static void TrapAdd( stream_t *s, const intptr_t *args, intptr_t ret ) {
	StreamAdd( s, args, TRAP_HASH_ARGS * sizeof( args[0] ) );
	s->hash = Harness_Hash( s->hash, &ret, sizeof( ret ) );
}

#ifndef IDT3_RUST_SERVER
intptr_t Harness_MatchGameTrap( intptr_t *args ) {
	intptr_t ret;

	if ( !On() ) {
		return SV_GameSystemCalls( args );
	}
	ret = SV_GameSystemCalls( args );
	if ( args[0] == BOTLIB_AI_CHOOSE_LTG_ITEM && ret ) {
		SpoilGoal( args[1] );
	}
	if ( hm.on ) {
		TrapAdd( &hm.gameTraps, args, ret );
		ObserveBot( args, ret, currentVM->dataBase,
			currentVM->dataMask );
	}
	return ret;
}
#endif

#ifndef DEDICATED
extern intptr_t CL_CgameSystemCalls( intptr_t *args );

intptr_t Harness_MatchCgameTrap( intptr_t *args ) {
	intptr_t ret;

	if ( !On() ) {
		return CL_CgameSystemCalls( args );
	}
	hm.cgame = currentVM;
	ret = CL_CgameSystemCalls( args );
	if ( !hm.on ) {
		return ret;
	}
	TrapAdd( &hm.cgameTraps, args, ret );
	switch ( args[0] ) {
	case CG_PRINT:
		Harness_NetPrint( VMA( 1 ) );
		break;
	case CG_S_REGISTERSOUND:
		// 0 stands for every sound that is not in the pack
		if ( ret > 0 && ret < MAX_SFX_NAMES ) {
			Q_strncpyz( hm.sfx[ret], VMA( 1 ), MAX_QPATH );
		}
		break;
	case CG_S_STARTSOUND:
	case CG_S_STARTLOCALSOUND: {
		qboolean local = args[0] == CG_S_STARTLOCALSOUND;
		int handle = local ? args[1] : args[4];

		hm.totals[TOTAL_SOUND]++;
		fprintf( hm.out, "{\"t\":\"sound\",\"ent\":%i,\"channel\":%i,\"file\":\"%s\"}\n",
			local ? -1 : (int)args[2], local ? (int)args[2] : (int)args[3],
			handle > 0 && handle < MAX_SFX_NAMES ? hm.sfx[handle] : "" );
		break;
	}
	case CG_R_ADDREFENTITYTOSCENE:
		StreamAdd( &hm.refEntities, VMA( 1 ), sizeof( refEntity_t ) );
		break;
	case CG_R_RENDERSCENE: {
		const refdef_t *rd = VMA( 1 );

		// HUD heads and the like are scenes too, without a world
		if ( !( rd->rdflags & RDF_NOWORLDMODEL ) ) {
			hm.scenes++;
			VectorCopy( rd->vieworg, hm.viewOrg );
			VectorCopy( rd->viewaxis[0], hm.viewForward );
		}
		break;
	}
	}
	return ret;
}
#endif

#ifndef IDT3_RUST_SERVER
static void PlayerLine( int num, const char *sep ) {
	const client_t *cl = &svs.clients[num];
	const playerState_t *ps = SV_GameClientNum( num );
	int i;

	fprintf( hm.out, "%s{\"c\":%i,\"bot\":%i,\"state\":%i,\"ping\":%i,"
		"\"origin\":[%.3f,%.3f,%.3f],\"velocity\":[%.3f,%.3f,%.3f],\"angles\":[%.3f,%.3f,%.3f],"
		"\"pmType\":%i,\"pmFlags\":%i,\"ground\":%i,\"weapon\":%i,\"weaponState\":%i,\"eFlags\":%i,",
		sep, num, cl->netchan.remoteAddress.type == NA_BOT, cl->state, ps->ping,
		ps->origin[0], ps->origin[1], ps->origin[2],
		ps->velocity[0], ps->velocity[1], ps->velocity[2],
		ps->viewangles[0], ps->viewangles[1], ps->viewangles[2],
		ps->pm_type, ps->pm_flags, ps->groundEntityNum, ps->weapon, ps->weaponstate, ps->eFlags );
#define ARRAY( name, field, n ) \
	fprintf( hm.out, "\"" name "\":[" ); \
	for ( i = 0; i < ( n ); i++ ) fprintf( hm.out, i ? ",%i" : "%i", ps->field[i] ); \
	fprintf( hm.out, "]" )
	ARRAY( "stats", stats, MAX_STATS );
	fprintf( hm.out, "," );
	ARRAY( "persistant", persistant, MAX_PERSISTANT );
	fprintf( hm.out, "," );
	ARRAY( "ammo", ammo, MAX_WEAPONS );
	fprintf( hm.out, "," );
	ARRAY( "powerups", powerups, MAX_POWERUPS );
#undef ARRAY
	fprintf( hm.out, "}" );
}

static void Snapshot( void ) {
	const char *sep = "";
	int i;

	fprintf( hm.out, "{\"t\":\"snap\",\"tick\":%i,\"time\":%i,\"gameMemory\":\"%016llx\","
		"\"cgameMemory\":\"%016llx\",\"players\":[", hm.tick, sv.time,
		(unsigned long long)HashGuest( gvm ), (unsigned long long)HashGuest( hm.cgame ) );
	for ( i = 0; i < sv_maxclients->integer; i++ ) {
		if ( svs.clients[i].state >= CS_CONNECTED ) {
			PlayerLine( i, sep );
			sep = ",";
		}
	}
	fprintf( hm.out, "],\"entities\":[" );
	sep = "";
	for ( i = 0; i < sv.num_entities; i++ ) {
		const sharedEntity_t *e = SV_GentityNum( i );
		const entityState_t *s = &e->s;

		if ( !e->r.linked ) {
			continue;
		}
		fprintf( hm.out, "%s{\"id\":%i,\"eType\":%i,\"eFlags\":%i,\"origin\":[%.3f,%.3f,%.3f],"
			"\"trType\":%i,\"trTime\":%i,\"trBase\":[%.3f,%.3f,%.3f],\"trDelta\":[%.3f,%.3f,%.3f],"
			"\"other\":%i,\"model\":%i,\"event\":%i,\"weapon\":%i,\"powerups\":%i,"
			"\"svFlags\":%i,\"contents\":%i,\"owner\":%i}",
			sep, i, s->eType, s->eFlags,
			e->r.currentOrigin[0], e->r.currentOrigin[1], e->r.currentOrigin[2],
			(int)s->pos.trType, s->pos.trTime,
			s->pos.trBase[0], s->pos.trBase[1], s->pos.trBase[2],
			s->pos.trDelta[0], s->pos.trDelta[1], s->pos.trDelta[2],
			s->otherEntityNum, s->modelindex, s->event, s->weapon, s->powerups,
			e->r.svFlags, e->r.contents, e->r.ownerNum );
		sep = ",";
	}
	fprintf( hm.out, "]}\n" );
}

#endif /* !IDT3_RUST_SERVER */

static void PrintStream( const char *name, stream_t *s ) {
	fprintf( hm.out, "\"%s\":[%i,\"%016llx\"],", name, s->count, (unsigned long long)s->hash );
	memset( s, 0, sizeof( *s ) );
}

#ifndef IDT3_RUST_SERVER
// After the game has run one server tick.
void Harness_MatchTick( void ) {
	uint64_t players = 0, entities = 0;
	int i;

	if ( !On() ) {
		return;
	}
	hm.tick++;
	Harness_NetTick( hm.out, hm.tick, NULL, NULL );
	if ( hm.fault == FAULT_ENTITY ) {
		for ( i = 0; i < sv_maxclients->integer; i++ ) {
			if ( BotInPlay( i ) && TakeFault( FAULT_ENTITY ) ) {
				SV_GameClientNum( i )->velocity[0] += 8;
			}
		}
	}

	for ( i = 0; i < sv_maxclients->integer; i++ ) {
		if ( svs.clients[i].state >= CS_CONNECTED ) {
			players = Harness_Hash( players, SV_GameClientNum( i ), sizeof( playerState_t ) );
		}
	}
	for ( i = 0; i < sv.num_entities; i++ ) {
		const sharedEntity_t *e = SV_GentityNum( i );
		if ( e->r.linked ) {
			entities = Harness_Hash( entities, &e->s, sizeof( e->s ) );
			entities = Harness_Hash( entities, &e->r, sizeof( e->r ) );
		}
	}
	fprintf( hm.out, "{\"t\":\"tick\",\"tick\":%i,\"time\":%i,\"players\":\"%016llx\",\"entities\":\"%016llx\",",
		hm.tick, sv.time, (unsigned long long)players, (unsigned long long)entities );
	PrintStream( "gameTraps", &hm.gameTraps );
	PrintStream( "cgameTraps", &hm.cgameTraps );
	PrintStream( "packets", &hm.packets );
	PrintStream( "refEntities", &hm.refEntities );
	fprintf( hm.out, "\"packetBytes\":%i,\"botRng\":%u,\"scenes\":%i,"
		"\"viewOrg\":[%.3f,%.3f,%.3f],\"viewForward\":[%.4f,%.4f,%.4f]}\n",
		hm.packetBytes, hm.botRng, hm.scenes,
		hm.viewOrg[0], hm.viewOrg[1], hm.viewOrg[2],
		hm.viewForward[0], hm.viewForward[1], hm.viewForward[2] );
	hm.packetBytes = hm.scenes = 0;

	if ( hm.tick % SNAP_TICKS == 0 ) {
		Snapshot();
	}
	if ( hm.tick >= hm.ticks ) {
		fprintf( hm.out, "{\"t\":\"summary\",\"ticks\":%i,\"cmds\":%i,\"goals\":%i,\"moves\":%i,"
			"\"weapons\":%i,\"sounds\":%i}\n", hm.tick, hm.totals[TOTAL_CMD], hm.totals[TOTAL_GOAL],
			hm.totals[TOTAL_MOVE], hm.totals[TOTAL_WEAPON], hm.totals[TOTAL_SOUND] );
		fclose( hm.out );
		hm.out = NULL;
		hm.on = qfalse;
		Harness_NetTick( NULL, hm.tick, NULL, NULL );
		Com_Printf( "HARNESS_MATCH_DONE ticks=%i\n", hm.tick );
	}
}
#endif /* !IDT3_RUST_SERVER */

/*
 * The argument-driven observers (M3.11): the Rust host calls
 * these through the binder in both builds; flag off nothing
 * calls them and the C server's call sites above serve the
 * ledger. Bodies only format and fprintf once open; fault
 * verdicts are explicit values.
 */

int idt3_c_sv_harness_game_trap( const int *args, int ret,
	const unsigned char *guest, unsigned int mask ) {
	intptr_t wide[16];
	int i;

	if ( !On() ) {
		return -1;
	}
	for ( i = 0; i < 16; i++ ) {
		wide[i] = args[i];
	}
	/* The spoil-goal fault, in C order and cadence (M3.12):
	 * SpoilGoal tracks the last chosen goal on every choose
	 * and disarms only when the areas differ. The earlier
	 * verdict shape disarmed at the first choose after the
	 * fault tick and the adapter last goal never tracked,
	 * so the fault was missed. */
	if ( args[0] == BOTLIB_AI_CHOOSE_LTG_ITEM && ret ) {
		SpoilGoal( args[1] );
	}
	TrapAdd( &hm.gameTraps, wide, ret );
	ObserveBot( wide, ret, guest, mask );
	return -1;
}

void idt3_c_sv_harness_usercmd( int seat, idt3_sv_usercmd_t *cmd ) {
	usercmd_t c;

	if ( !On() ) {
		return;
	}
	Com_Memset( &c, 0, sizeof( c ) );
	c.serverTime = cmd->server_time;
	c.angles[0] = cmd->angles[0];
	c.angles[1] = cmd->angles[1];
	c.angles[2] = cmd->angles[2];
	c.buttons = cmd->buttons;
	c.weapon = cmd->weapon;
	c.forwardmove = cmd->forward_move;
	c.rightmove = cmd->right_move;
	c.upmove = cmd->up_move;
	Harness_MatchUsercmd( seat, &c );
	cmd->server_time = c.serverTime;
	cmd->angles[0] = c.angles[0];
	cmd->angles[1] = c.angles[1];
	cmd->angles[2] = c.angles[2];
	cmd->buttons = c.buttons;
	cmd->weapon = c.weapon;
	cmd->forward_move = c.forwardmove;
	cmd->right_move = c.rightmove;
	cmd->up_move = c.upmove;
}

int idt3_c_sv_harness_entity_fault( const int *bots, int count ) {
#ifdef IDT3_RUST_SERVER
	int i;

	botsInPlayCount = count < MAX_CLIENTS ? count : MAX_CLIENTS;
	for ( i = 0; i < botsInPlayCount; i++ ) {
		botsInPlay[i] = bots[i];
	}
#endif
	if ( !On() || count <= 0 ) {
		return -1;
	}
	/* C took the fault in Harness_MatchTick after tick++;
	 * the host asks before its tick call, so the tick being
	 * settled is hm.tick + 1. */
	if ( hm.fault == FAULT_ENTITY && hm.tick + 1 >= hm.faultTick ) {
		hm.fault = FAULT_NONE;
		Com_Printf( "HARNESS_MATCH_FAULT tick=%i\n", hm.tick + 1 );
		return bots[0];
	}
	return -1;
}

#ifdef IDT3_RUST_SERVER
static void SnapshotRows( const idt3_sv_harness_tick_t *tick ) {
	const char *sep = "";
	int i;

	fprintf( hm.out, "{\"t\":\"snap\",\"tick\":%i,\"time\":%i,\"gameMemory\":\"%016llx\","
		"\"cgameMemory\":\"%016llx\",\"players\":[", hm.tick, tick->time,
		(unsigned long long)tick->game_memory_hash,
		(unsigned long long)HashGuest( hm.cgame ) );
	for ( i = 0; i < tick->player_count; i++ ) {
		const idt3_sv_harness_player_t *ps = &tick->players[i];
		int j;

		fprintf( hm.out, "%s{\"c\":%i,\"bot\":%i,\"state\":%i,\"ping\":%i,"
			"\"origin\":[%.3f,%.3f,%.3f],\"velocity\":[%.3f,%.3f,%.3f],\"angles\":[%.3f,%.3f,%.3f],"
			"\"pmType\":%i,\"pmFlags\":%i,\"ground\":%i,\"weapon\":%i,\"weaponState\":%i,\"eFlags\":%i,",
			sep, ps->seat, ps->bot, ps->state, ps->ping,
			ps->origin[0], ps->origin[1], ps->origin[2],
			ps->velocity[0], ps->velocity[1], ps->velocity[2],
			ps->angles[0], ps->angles[1], ps->angles[2],
			ps->pm_type, ps->pm_flags, ps->ground_entity, ps->weapon,
			ps->weapon_state, ps->e_flags );
#define ROW( name, field ) \
		fprintf( hm.out, "\"" name "\":[" ); \
		for ( j = 0; j < 16; j++ ) fprintf( hm.out, j ? ",%i" : "%i", ps->field[j] ); \
		fprintf( hm.out, "]" )
		ROW( "stats", stats );
		fprintf( hm.out, "," );
		ROW( "persistant", persistant );
		fprintf( hm.out, "," );
		ROW( "ammo", ammo );
		fprintf( hm.out, "," );
		ROW( "powerups", powerups );
#undef ROW
		fprintf( hm.out, "}" );
		sep = ",";
	}
	fprintf( hm.out, "],\"entities\":[" );
	sep = "";
	for ( i = 0; i < tick->entity_count; i++ ) {
		const idt3_sv_harness_entity_t *e = &tick->entities[i];

		fprintf( hm.out, "%s{\"id\":%i,\"eType\":%i,\"eFlags\":%i,\"origin\":[%.3f,%.3f,%.3f],"
			"\"trType\":%i,\"trTime\":%i,\"trBase\":[%.3f,%.3f,%.3f],\"trDelta\":[%.3f,%.3f,%.3f],"
			"\"other\":%i,\"model\":%i,\"event\":%i,\"weapon\":%i,\"powerups\":%i,"
			"\"svFlags\":%i,\"contents\":%i,\"owner\":%i}",
			sep, e->id, e->e_type, e->e_flags,
			e->origin[0], e->origin[1], e->origin[2],
			e->tr_type, e->tr_time,
			e->tr_base[0], e->tr_base[1], e->tr_base[2],
			e->tr_delta[0], e->tr_delta[1], e->tr_delta[2],
			e->other_entity, e->model_index, e->event, e->weapon,
			e->powerups, e->sv_flags, e->contents, e->owner );
		sep = ",";
	}
	fprintf( hm.out, "]}\n" );
}
#endif /* IDT3_RUST_SERVER */

int idt3_c_sv_harness_tick( const idt3_sv_harness_tick_t *tick,
		int *faultValue ) {
	int fault;
	if ( !On() ) {
		return 0;
	}
	hm.tick++;
	fault = Harness_NetTick( hm.out, hm.tick, tick, faultValue );
	fprintf( hm.out, "{\"t\":\"tick\",\"tick\":%i,\"time\":%i,\"players\":\"%016llx\",\"entities\":\"%016llx\",",
		hm.tick, tick->time,
		(unsigned long long)tick->players_hash,
		(unsigned long long)tick->entities_hash );
	PrintStream( "gameTraps", &hm.gameTraps );
	PrintStream( "cgameTraps", &hm.cgameTraps );
	PrintStream( "packets", &hm.packets );
	PrintStream( "refEntities", &hm.refEntities );
	fprintf( hm.out, "\"packetBytes\":%i,\"botRng\":%u,\"scenes\":%i,"
		"\"viewOrg\":[%.3f,%.3f,%.3f],\"viewForward\":[%.4f,%.4f,%.4f]}\n",
		hm.packetBytes, hm.botRng, hm.scenes,
		hm.viewOrg[0], hm.viewOrg[1], hm.viewOrg[2],
		hm.viewForward[0], hm.viewForward[1], hm.viewForward[2] );
	hm.packetBytes = hm.scenes = 0;
#ifdef IDT3_RUST_SERVER
	if ( hm.tick % SNAP_TICKS == 0 ) {
		SnapshotRows( tick );
	}
#endif
	if ( hm.tick >= hm.ticks ) {
		fprintf( hm.out, "{\"t\":\"summary\",\"ticks\":%i,\"cmds\":%i,\"goals\":%i,\"moves\":%i,"
			"\"weapons\":%i,\"sounds\":%i}\n", hm.tick, hm.totals[TOTAL_CMD], hm.totals[TOTAL_GOAL],
			hm.totals[TOTAL_MOVE], hm.totals[TOTAL_WEAPON], hm.totals[TOTAL_SOUND] );
		fclose( hm.out );
		hm.out = NULL;
		hm.on = qfalse;
		Harness_NetTick( NULL, hm.tick, NULL, NULL );
		Com_Printf( "HARNESS_MATCH_DONE ticks=%i\n", hm.tick );
	}
	return fault;
}

/* Transcript observer fed from the Rust QVM/host (M3.12):
 * the recorder reads a vm_t; the Rust game module presents
 * the same fields through this stand-in. Kinds: 0 load,
 * 1 free, 2 before call, 3 after call, 4 before trap,
 * 5 after trap. Inactive unless harness_transcript names
 * qagame, exactly as the C VM path. */
void idt3_c_sv_transcript( int kind, int callnum, const int *args,
	int arity, int value, int depth,
	const unsigned char *guest, unsigned int mask ) {
	static vm_t vm;
	static char name[] = "qagame";
	intptr_t trapArgs[16];
	int i;

	if ( !vmTranscriptActive ) {
		return;
	}
	Q_strncpyz( vm.name, name, sizeof( vm.name ) );
	vm.dataBase = (byte *)guest;
	vm.dataMask = (int)mask;
	vm.callLevel = depth > 0 ? depth : 1;
	switch ( kind ) {
	case 0:
		VM_Transcript_OnLoad( &vm, arity ? qtrue : qfalse );
		break;
	case 1:
		VM_Transcript_OnFree( &vm );
		break;
	case 2:
		VM_Transcript_BeforeCall( &vm, callnum, args, arity );
		break;
	case 3:
		VM_Transcript_AfterCall( &vm, callnum, value );
		break;
	case 4:
	case 5:
		for ( i = 0; i < 16; i++ ) {
			trapArgs[i] = args ? args[i] : 0;
		}
		if ( kind == 4 ) {
			VM_Transcript_BeforeTrap( &vm, trapArgs );
		} else {
			VM_Transcript_AfterTrap( &vm, trapArgs, value );
		}
		break;
	}
}
