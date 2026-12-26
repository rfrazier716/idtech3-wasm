/*
 * sv_bot_rust.c -- botlib adapter for the Rust server host
 * (M3.7, design in docs/architecture.md, Botlib).
 *
 * Not wired into the product build yet: the flip (M3.11)
 * adds it to the server sources and the binder calls the
 * idt3_c_bot_* entry points below. Until then sv_bot.c
 * serves the product and this file only compile-checks.
 *
 * The adapter owns the botlib export pointer and import
 * table. Read-only world queries call back into Rust
 * (idt3_rs_sv_bot_*) over the opaque world view the host
 * passes into each adapter call, valid only for that
 * call. BotImport_Print captures PRT_EXIT as a value
 * instead of raising ERR_DROP over Rust frames, and
 * BotClientCommand captures (client, command) pairs the
 * host runs as nested GAME_CLIENT_COMMAND calls before
 * answering the trap; every EA body ends with its
 * BotClientCommand call, so the capture is order-exact.
 * HunkAlloc asserts the no-marks precondition the spawn
 * sequencing guarantees instead of raising.
 *
 * The trap switch mirrors sv_game.c's botlib cases
 * verbatim (extracted 2026-12-24), minus the three
 * host-answered cases (GET_SNAPSHOT_ENTITY,
 * GET_CONSOLE_MESSAGE, USER_COMMAND) dispatch never
 * sends here.
 */

#include "server.h"
#include "../botlib/botlib.h"
#include "../botlib/be_ai_goal.h"

/* The answer every adapter call returns with: the trap
 * value, a captured PRT_EXIT message when botlib asked
 * to exit, and the captured client commands in order.
 * Storage is adapter-static, valid until the next call;
 * the binder copies out before returning to Rust.
 * Commands truncate at the buffer size and the queue at
 * its length; C ran each command at once with no bound,
 * and EA commands are short game commands, so both
 * bounds are recorded divergences, not silent ones. */
#define IDT3_BOT_EXIT_TEXT 2064
#define IDT3_BOT_COMMAND_TEXT 1024
#define IDT3_BOT_COMMAND_QUEUE 64

typedef struct idt3_bot_command_s {
	int client;
	char command[IDT3_BOT_COMMAND_TEXT];
} idt3_bot_command_t;

typedef struct idt3_bot_answer_s {
	int value;
	int has_exit;
	char exit_text[IDT3_BOT_EXIT_TEXT];
	int command_count;
	idt3_bot_command_t commands[IDT3_BOT_COMMAND_QUEUE];
} idt3_bot_answer_t;

/* The Rust world-query callbacks (binder, M3.11). The
 * trace shape mirrors runtime::server_host::BspTrace
 * field for field; booleans travel as ints. */
typedef struct idt3_bot_trace_s {
	int all_solid;
	int start_solid;
	float fraction;
	vec3_t end_pos;
	float plane_dist;
	vec3_t plane_normal;
	unsigned char plane_sign_bits;
	unsigned char plane_type;
	int surface_flags;
	int entity;
} idt3_bot_trace_t;

extern void idt3_rs_sv_bot_trace( void *world, const vec3_t start,
	const vec3_t mins, const vec3_t maxs, const vec3_t end,
	int passent, int contentmask, idt3_bot_trace_t *out );
extern void idt3_rs_sv_bot_entity_trace( void *world, const vec3_t start,
	const vec3_t mins, const vec3_t maxs, const vec3_t end,
	int entnum, int contentmask, idt3_bot_trace_t *out );
extern int idt3_rs_sv_bot_point_contents( void *world, const vec3_t point );
extern int idt3_rs_sv_bot_in_pvs( void *world, const vec3_t p1, const vec3_t p2 );
/* Copies the BSP entity string into buffer (at most size
 * bytes with the terminator) and answers its full length;
 * the adapter keeps the copy alive for botlib, whose
 * import returns a bare pointer. */
extern int idt3_rs_sv_bot_bsp_entity_data( void *world, char *buffer, int size );
extern void idt3_rs_sv_bot_model_bounds( void *world, int modelnum,
	const vec3_t angles, vec3_t mins, vec3_t maxs, vec3_t origin );

extern botlib_export_t *botlib_export;
extern int bot_enable;

static idt3_bot_answer_t bot_answer;
static void *bot_world;
static char bot_entity_data[65536];

typedef struct bot_debugpoly_s {
	int inuse;
	int color;
	int numPoints;
	vec3_t points[128];
} bot_debugpoly_t;

static bot_debugpoly_t *debugpolygons;
static int bot_maxdebugpolys;

/*
==================
BotImport_Print

PRT_EXIT captures instead of raising (sv_bot.c:163); the
host turns the capture into Fault::Drop after the call
unwinds, with the same text Com_Error would have taken.
==================
*/
static Q_PRINTF_FUNC(2, 3) void QDECL BotImport_Print( int type, char *fmt, ... ) {
	char str[2048];
	va_list ap;

	va_start( ap, fmt );
	Q_vsnprintf( str, sizeof( str ), fmt, ap );
	va_end( ap );

	switch ( type ) {
	case PRT_MESSAGE:
		Com_Printf( "%s", str );
		break;
	case PRT_WARNING:
		Com_Printf( S_COLOR_YELLOW "Warning: %s", str );
		break;
	case PRT_ERROR:
		Com_Printf( S_COLOR_RED "Error: %s", str );
		break;
	case PRT_FATAL:
		Com_Printf( S_COLOR_RED "Fatal: %s", str );
		break;
	case PRT_EXIT:
		bot_answer.has_exit = 1;
		Com_sprintf( bot_answer.exit_text, sizeof( bot_answer.exit_text ),
			S_COLOR_RED "Exit: %s", str );
		break;
	default:
		Com_Printf( "unknown print type\n" );
		break;
	}
}

static void CopyTrace( bsp_trace_t *bsptrace, const idt3_bot_trace_t *trace ) {
	bsptrace->allsolid = trace->all_solid;
	bsptrace->startsolid = trace->start_solid;
	bsptrace->fraction = trace->fraction;
	VectorCopy( trace->end_pos, bsptrace->endpos );
	bsptrace->plane.dist = trace->plane_dist;
	VectorCopy( trace->plane_normal, bsptrace->plane.normal );
	bsptrace->plane.signbits = trace->plane_sign_bits;
	bsptrace->plane.type = trace->plane_type;
	bsptrace->surface.value = 0;
	bsptrace->surface.flags = trace->surface_flags;
	bsptrace->ent = trace->entity;
	bsptrace->exp_dist = 0;
	bsptrace->sidenum = 0;
	bsptrace->contents = 0;
}

static void BotImport_Trace( bsp_trace_t *bsptrace, vec3_t start, vec3_t mins,
	vec3_t maxs, vec3_t end, int passent, int contentmask ) {
	idt3_bot_trace_t trace;

	idt3_rs_sv_bot_trace( bot_world, start, mins, maxs, end, passent,
		contentmask, &trace );
	CopyTrace( bsptrace, &trace );
}

static void BotImport_EntityTrace( bsp_trace_t *bsptrace, vec3_t start,
	vec3_t mins, vec3_t maxs, vec3_t end, int entnum, int contentmask ) {
	idt3_bot_trace_t trace;

	idt3_rs_sv_bot_entity_trace( bot_world, start, mins, maxs, end, entnum,
		contentmask, &trace );
	CopyTrace( bsptrace, &trace );
}

static int BotImport_PointContents( vec3_t point ) {
	return idt3_rs_sv_bot_point_contents( bot_world, point );
}

static int BotImport_inPVS( vec3_t p1, vec3_t p2 ) {
	return idt3_rs_sv_bot_in_pvs( bot_world, p1, p2 );
}

static char *BotImport_BSPEntityData( void ) {
	idt3_rs_sv_bot_bsp_entity_data( bot_world, bot_entity_data,
		sizeof( bot_entity_data ) );
	return bot_entity_data;
}

static void BotImport_BSPModelMinsMaxsOrigin( int modelnum, vec3_t angles,
	vec3_t outmins, vec3_t outmaxs, vec3_t origin ) {
	vec3_t mins, maxs, org;

	idt3_rs_sv_bot_model_bounds( bot_world, modelnum, angles, mins, maxs, org );
	if ( outmins ) {
		VectorCopy( mins, outmins );
	}
	if ( outmaxs ) {
		VectorCopy( maxs, outmaxs );
	}
	if ( origin ) {
		VectorCopy( org, origin );
	}
}

static void *BotImport_GetMemory( int size ) {
	return Z_TagMalloc( size, TAG_BOTLIB );
}

static void BotImport_FreeMemory( void *ptr ) {
	Z_Free( ptr );
}

/*
==================
BotImport_HunkAlloc

The raise is unreachable by precondition: no hunk marks
are set while botlib runs, which the M3.10 spawn
sequencing guarantees. The assert keeps the precondition
honest in development builds (sv_bot.c:309).
==================
*/
static void *BotImport_HunkAlloc( int size ) {
	assert( !Hunk_CheckMark() );
	return Hunk_Alloc( size, h_high );
}

int idt3_c_bot_debug_polygon_create( int color, int numPoints, vec3_t *points ) {
	bot_debugpoly_t *poly;
	int i;

	if ( !debugpolygons ) {
		return 0;
	}
	for ( i = 1; i < bot_maxdebugpolys; i++ ) {
		if ( !debugpolygons[i].inuse ) {
			break;
		}
	}
	if ( i >= bot_maxdebugpolys ) {
		return 0;
	}
	poly = &debugpolygons[i];
	poly->inuse = qtrue;
	poly->color = color;
	poly->numPoints = numPoints;
	Com_Memcpy( poly->points, points, numPoints * sizeof( vec3_t ) );
	return i;
}

void idt3_c_bot_debug_polygon_delete( int id ) {
	if ( !debugpolygons ) {
		return;
	}
	debugpolygons[id].inuse = qfalse;
}

static void BotImport_DebugPolygonShow( int id, int color, int numPoints,
	vec3_t *points ) {
	bot_debugpoly_t *poly;

	if ( !debugpolygons ) {
		return;
	}
	poly = &debugpolygons[id];
	poly->inuse = qtrue;
	poly->color = color;
	poly->numPoints = numPoints;
	Com_Memcpy( poly->points, points, numPoints * sizeof( vec3_t ) );
}

static int BotImport_DebugLineCreate( void ) {
	vec3_t points[1];

	return idt3_c_bot_debug_polygon_create( 0, 0, points );
}

static void BotImport_DebugLineDelete( int line ) {
	idt3_c_bot_debug_polygon_delete( line );
}

static void BotImport_DebugLineShow( int line, vec3_t start, vec3_t end,
	int color ) {
	vec3_t points[4], dir, cross, up = { 0, 0, 1 };
	float dot;

	VectorCopy( start, points[0] );
	VectorCopy( start, points[1] );
	VectorCopy( end, points[2] );
	VectorCopy( end, points[3] );

	VectorSubtract( end, start, dir );
	VectorNormalize( dir );
	dot = DotProduct( dir, up );
	if ( dot > 0.99 || dot < -0.99 ) {
		VectorSet( cross, 1, 0, 0 );
	} else {
		CrossProduct( dir, up, cross );
	}

	VectorNormalize( cross );

	VectorMA( points[0], 2, cross, points[0] );
	VectorMA( points[1], -2, cross, points[1] );
	VectorMA( points[2], -2, cross, points[2] );
	VectorMA( points[3], 2, cross, points[3] );

	BotImport_DebugPolygonShow( line, color, 4, points );
}

/*
==================
BotClientCommand

Captured, not run: the host runs each command as a
nested GAME_CLIENT_COMMAND before answering the trap
(sv_bot.c:571 ran SV_ExecuteClientCommand at once).
==================
*/
static void BotClientCommand( int client, char *command ) {
	idt3_bot_command_t *slot;

	if ( bot_answer.command_count >= IDT3_BOT_COMMAND_QUEUE ) {
		return;
	}
	slot = &bot_answer.commands[bot_answer.command_count++];
	slot->client = client;
	Q_strncpyz( slot->command, command, sizeof( slot->command ) );
}

/*
==================
idt3_c_bot_init

SV_BotInitBotLib (sv_bot.c:525) with the read-only
imports replaced by the Rust callbacks. Botlib file IO
stays on the C FS directly, as the import table always
had it; it is not a seam.
==================
*/
void idt3_c_bot_init( void ) {
	botlib_import_t botlib_import;

	if ( debugpolygons ) {
		Z_Free( debugpolygons );
	}
	bot_maxdebugpolys = Cvar_VariableIntegerValue( "bot_maxdebugpolys" );
	debugpolygons = Z_Malloc( sizeof( bot_debugpoly_t ) * bot_maxdebugpolys );

	botlib_import.Print = BotImport_Print;
	botlib_import.Trace = BotImport_Trace;
	botlib_import.EntityTrace = BotImport_EntityTrace;
	botlib_import.PointContents = BotImport_PointContents;
	botlib_import.inPVS = BotImport_inPVS;
	botlib_import.BSPEntityData = BotImport_BSPEntityData;
	botlib_import.BSPModelMinsMaxsOrigin = BotImport_BSPModelMinsMaxsOrigin;
	botlib_import.BotClientCommand = BotClientCommand;

	botlib_import.GetMemory = BotImport_GetMemory;
	botlib_import.FreeMemory = BotImport_FreeMemory;
	botlib_import.AvailableMemory = Z_AvailableMemory;
	botlib_import.HunkAlloc = BotImport_HunkAlloc;

	botlib_import.FS_FOpenFile = FS_FOpenFileByMode;
	botlib_import.FS_Read = FS_Read;
	botlib_import.FS_Write = FS_Write;
	botlib_import.FS_FCloseFile = FS_FCloseFile;
	botlib_import.FS_Seek = FS_Seek;

	botlib_import.DebugLineCreate = BotImport_DebugLineCreate;
	botlib_import.DebugLineDelete = BotImport_DebugLineDelete;
	botlib_import.DebugLineShow = BotImport_DebugLineShow;

	botlib_import.DebugPolygonCreate = idt3_c_bot_debug_polygon_create;
	botlib_import.DebugPolygonDelete = idt3_c_bot_debug_polygon_delete;

	botlib_export = (botlib_export_t *)GetBotLibAPI( BOTLIB_API_VERSION,
		&botlib_import );
	assert( botlib_export );
}

static int BotSetupInner( void ) {
	/* sv_game.c:943 latched bot_enable from the cvar at
	 * the setup trap; the host facts carry the same read. */
	bot_enable = Cvar_VariableIntegerValue( "bot_enable" );
	if ( !bot_enable ) {
		return 0;
	}
	if ( !botlib_export ) {
		Com_Printf( S_COLOR_RED
			"Error: SV_BotLibSetup without SV_BotInitBotLib\n" );
		return -1;
	}
	botlib_export->BotLibVarSet( "basegame", com_basegame->string );
	return botlib_export->BotLibSetup();
}

static int BotShutdownInner( void ) {
	if ( !botlib_export ) {
		return -1;
	}
	return botlib_export->BotLibShutdown();
}

static int BotLoadMapInner( const char *mapname ) {
	if ( !botlib_export ) {
		return -1;
	}
	return botlib_export->BotLibLoadMap( mapname );
}

static void AnswerReset( void *world ) {
	bot_world = world;
	bot_answer.value = 0;
	bot_answer.has_exit = 0;
	bot_answer.exit_text[0] = 0;
	bot_answer.command_count = 0;
}

const idt3_bot_answer_t *idt3_c_bot_setup( void *world ) {
	AnswerReset( world );
	bot_answer.value = BotSetupInner();
	return &bot_answer;
}

const idt3_bot_answer_t *idt3_c_bot_shutdown( void *world ) {
	AnswerReset( world );
	bot_answer.value = BotShutdownInner();
	return &bot_answer;
}

const idt3_bot_answer_t *idt3_c_bot_load_map( void *world, const char *mapname ) {
	AnswerReset( world );
	bot_answer.value = BotLoadMapInner( mapname );
	return &bot_answer;
}

/*
==================
idt3_c_bot_spoil_goal

The goal fault's mechanics (sv_harness.c SpoilGoal):
the bot goes for what the last bot chose instead. The
fault decision and the last-goal tracking cadence settle
with the harness wiring at the flip; this entry pops
and pushes when the observer asks.
==================
*/
void idt3_c_bot_spoil_goal( int handle ) {
	static bot_goal_t last;
	bot_goal_t goal;

	if ( !botlib_export || !botlib_export->ai.BotGetTopGoal( handle, &goal ) ) {
		return;
	}
	if ( last.areanum && last.areanum != goal.areanum ) {
		botlib_export->ai.BotPopGoal( handle );
		botlib_export->ai.BotPushGoal( handle, &last );
	}
	last = goal;
}

/*
==================
idt3_c_bot_trap

One botlib-range game trap. args[0] is the trap number,
args[1..] its words; VMA masks a word into the guest,
VMF reads it as a float, as sv_game.c's macros do.
==================
*/
static int FloatAsInt( float f ) {
	return *(int *)&f;
}

const idt3_bot_answer_t *idt3_c_bot_trap( void *world, const int *args,
	unsigned char *guest, unsigned int mask ) {
#undef VMA
#undef VMF
/* VMA(0) is NULL (VM_ArgPtr, vm.c:772): a null guest
   pointer must reach botlib as NULL, not as the guest base,
   or BotLibUpdateEntity reads/writes entity settings over
   the data segment start (M3.11 live defect). */
#define VMA(x) ( args[x] ? (void *)( guest + 	( (unsigned int)args[x] & mask ) ) : NULL )
#define VMF(x) ( *(float *)&args[x] )

	AnswerReset( world );
	switch ( args[0] ) {
	case BOTLIB_SETUP:
		bot_answer.value = BotSetupInner(); return &bot_answer;
	case BOTLIB_SHUTDOWN:
		bot_answer.value = BotShutdownInner(); return &bot_answer;
	case BOTLIB_LIBVAR_SET:
		bot_answer.value = botlib_export->BotLibVarSet( VMA(1), VMA(2) ); return &bot_answer;
	case BOTLIB_LIBVAR_GET:
		bot_answer.value = botlib_export->BotLibVarGet( VMA(1), VMA(2), args[3] ); return &bot_answer;

	case BOTLIB_PC_ADD_GLOBAL_DEFINE:
		bot_answer.value = botlib_export->PC_AddGlobalDefine( VMA(1) ); return &bot_answer;
	case BOTLIB_PC_LOAD_SOURCE:
		bot_answer.value = botlib_export->PC_LoadSourceHandle( VMA(1) ); return &bot_answer;
	case BOTLIB_PC_FREE_SOURCE:
		bot_answer.value = botlib_export->PC_FreeSourceHandle( args[1] ); return &bot_answer;
	case BOTLIB_PC_READ_TOKEN:
		bot_answer.value = botlib_export->PC_ReadTokenHandle( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_PC_SOURCE_FILE_AND_LINE:
		bot_answer.value = botlib_export->PC_SourceFileAndLine( args[1], VMA(2), VMA(3) ); return &bot_answer;

	case BOTLIB_START_FRAME:
		bot_answer.value = botlib_export->BotLibStartFrame( VMF(1) ); return &bot_answer;
	case BOTLIB_LOAD_MAP:
		bot_answer.value = BotLoadMapInner( VMA(1) ); return &bot_answer;
	case BOTLIB_UPDATENTITY:
		bot_answer.value = botlib_export->BotLibUpdateEntity( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_TEST:
		bot_answer.value = botlib_export->Test( args[1], VMA(2), VMA(3), VMA(4) ); return &bot_answer;




	case BOTLIB_AAS_BBOX_AREAS:
		bot_answer.value = botlib_export->aas.AAS_BBoxAreas( VMA(1), VMA(2), VMA(3), args[4] ); return &bot_answer;
	case BOTLIB_AAS_AREA_INFO:
		bot_answer.value = botlib_export->aas.AAS_AreaInfo( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL:
		bot_answer.value = botlib_export->aas.AAS_AlternativeRouteGoals( VMA(1), args[2], VMA(3), args[4], args[5], VMA(6), args[7], args[8] ); return &bot_answer;
	case BOTLIB_AAS_ENTITY_INFO:
		botlib_export->aas.AAS_EntityInfo( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AAS_INITIALIZED:
		bot_answer.value = botlib_export->aas.AAS_Initialized(); return &bot_answer;
	case BOTLIB_AAS_PRESENCE_TYPE_BOUNDING_BOX:
		botlib_export->aas.AAS_PresenceTypeBoundingBox( args[1], VMA(2), VMA(3) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AAS_TIME:
		bot_answer.value = FloatAsInt( botlib_export->aas.AAS_Time() ); return &bot_answer;

	case BOTLIB_AAS_POINT_AREA_NUM:
		bot_answer.value = botlib_export->aas.AAS_PointAreaNum( VMA(1) ); return &bot_answer;
	case BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX:
		bot_answer.value = botlib_export->aas.AAS_PointReachabilityAreaIndex( VMA(1) ); return &bot_answer;
	case BOTLIB_AAS_TRACE_AREAS:
		bot_answer.value = botlib_export->aas.AAS_TraceAreas( VMA(1), VMA(2), VMA(3), VMA(4), args[5] ); return &bot_answer;

	case BOTLIB_AAS_POINT_CONTENTS:
		bot_answer.value = botlib_export->aas.AAS_PointContents( VMA(1) ); return &bot_answer;
	case BOTLIB_AAS_NEXT_BSP_ENTITY:
		bot_answer.value = botlib_export->aas.AAS_NextBSPEntity( args[1] ); return &bot_answer;
	case BOTLIB_AAS_VALUE_FOR_BSP_EPAIR_KEY:
		bot_answer.value = botlib_export->aas.AAS_ValueForBSPEpairKey( args[1], VMA(2), VMA(3), args[4] ); return &bot_answer;
	case BOTLIB_AAS_VECTOR_FOR_BSP_EPAIR_KEY:
		bot_answer.value = botlib_export->aas.AAS_VectorForBSPEpairKey( args[1], VMA(2), VMA(3) ); return &bot_answer;
	case BOTLIB_AAS_FLOAT_FOR_BSP_EPAIR_KEY:
		bot_answer.value = botlib_export->aas.AAS_FloatForBSPEpairKey( args[1], VMA(2), VMA(3) ); return &bot_answer;
	case BOTLIB_AAS_INT_FOR_BSP_EPAIR_KEY:
		bot_answer.value = botlib_export->aas.AAS_IntForBSPEpairKey( args[1], VMA(2), VMA(3) ); return &bot_answer;

	case BOTLIB_AAS_AREA_REACHABILITY:
		bot_answer.value = botlib_export->aas.AAS_AreaReachability( args[1] ); return &bot_answer;

	case BOTLIB_AAS_AREA_TRAVEL_TIME_TO_GOAL_AREA:
		bot_answer.value = botlib_export->aas.AAS_AreaTravelTimeToGoalArea( args[1], VMA(2), args[3], args[4] ); return &bot_answer;
	case BOTLIB_AAS_ENABLE_ROUTING_AREA:
		bot_answer.value = botlib_export->aas.AAS_EnableRoutingArea( args[1], args[2] ); return &bot_answer;
	case BOTLIB_AAS_PREDICT_ROUTE:
		bot_answer.value = botlib_export->aas.AAS_PredictRoute( VMA(1), args[2], VMA(3), args[4], args[5], args[6], args[7], args[8], args[9], args[10], args[11] ); return &bot_answer;

	case BOTLIB_AAS_SWIMMING:
		bot_answer.value = botlib_export->aas.AAS_Swimming( VMA(1) ); return &bot_answer;
	case BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT:
		bot_answer.value = botlib_export->aas.AAS_PredictClientMovement( VMA(1), args[2], VMA(3), args[4], args[5],
			VMA(6), VMA(7), args[8], args[9], VMF(10), args[11], args[12], args[13] ); return &bot_answer;

	case BOTLIB_EA_SAY:
		botlib_export->ea.EA_Say( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_SAY_TEAM:
		botlib_export->ea.EA_SayTeam( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_COMMAND:
		botlib_export->ea.EA_Command( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_EA_ACTION:
		botlib_export->ea.EA_Action( args[1], args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_GESTURE:
		botlib_export->ea.EA_Gesture( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_TALK:
		botlib_export->ea.EA_Talk( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_ATTACK:
		botlib_export->ea.EA_Attack( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_USE:
		botlib_export->ea.EA_Use( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_RESPAWN:
		botlib_export->ea.EA_Respawn( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_CROUCH:
		botlib_export->ea.EA_Crouch( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_UP:
		botlib_export->ea.EA_MoveUp( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_DOWN:
		botlib_export->ea.EA_MoveDown( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_FORWARD:
		botlib_export->ea.EA_MoveForward( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_BACK:
		botlib_export->ea.EA_MoveBack( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_LEFT:
		botlib_export->ea.EA_MoveLeft( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE_RIGHT:
		botlib_export->ea.EA_MoveRight( args[1] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_EA_SELECT_WEAPON:
		botlib_export->ea.EA_SelectWeapon( args[1], args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_JUMP:
		botlib_export->ea.EA_Jump( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_DELAYED_JUMP:
		botlib_export->ea.EA_DelayedJump( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_MOVE:
		botlib_export->ea.EA_Move( args[1], VMA(2), VMF(3) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_VIEW:
		botlib_export->ea.EA_View( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_EA_END_REGULAR:
		botlib_export->ea.EA_EndRegular( args[1], VMF(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_GET_INPUT:
		botlib_export->ea.EA_GetInput( args[1], VMF(2), VMA(3) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_EA_RESET_INPUT:
		botlib_export->ea.EA_ResetInput( args[1] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_LOAD_CHARACTER:
		bot_answer.value = botlib_export->ai.BotLoadCharacter( VMA(1), VMF(2) ); return &bot_answer;
	case BOTLIB_AI_FREE_CHARACTER:
		botlib_export->ai.BotFreeCharacter( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_CHARACTERISTIC_FLOAT:
		bot_answer.value = FloatAsInt( botlib_export->ai.Characteristic_Float( args[1], args[2] ) ); return &bot_answer;
	case BOTLIB_AI_CHARACTERISTIC_BFLOAT:
		bot_answer.value = FloatAsInt( botlib_export->ai.Characteristic_BFloat( args[1], args[2], VMF(3), VMF(4) ) ); return &bot_answer;
	case BOTLIB_AI_CHARACTERISTIC_INTEGER:
		bot_answer.value = botlib_export->ai.Characteristic_Integer( args[1], args[2] ); return &bot_answer;
	case BOTLIB_AI_CHARACTERISTIC_BINTEGER:
		bot_answer.value = botlib_export->ai.Characteristic_BInteger( args[1], args[2], args[3], args[4] ); return &bot_answer;
	case BOTLIB_AI_CHARACTERISTIC_STRING:
		botlib_export->ai.Characteristic_String( args[1], args[2], VMA(3), args[4] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_ALLOC_CHAT_STATE:
		bot_answer.value = botlib_export->ai.BotAllocChatState(); return &bot_answer;
	case BOTLIB_AI_FREE_CHAT_STATE:
		botlib_export->ai.BotFreeChatState( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_QUEUE_CONSOLE_MESSAGE:
		botlib_export->ai.BotQueueConsoleMessage( args[1], args[2], VMA(3) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_REMOVE_CONSOLE_MESSAGE:
		botlib_export->ai.BotRemoveConsoleMessage( args[1], args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_NEXT_CONSOLE_MESSAGE:
		bot_answer.value = botlib_export->ai.BotNextConsoleMessage( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_NUM_CONSOLE_MESSAGE:
		bot_answer.value = botlib_export->ai.BotNumConsoleMessages( args[1] ); return &bot_answer;
	case BOTLIB_AI_INITIAL_CHAT:
		botlib_export->ai.BotInitialChat( args[1], VMA(2), args[3], VMA(4), VMA(5), VMA(6), VMA(7), VMA(8), VMA(9), VMA(10), VMA(11) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_NUM_INITIAL_CHATS:
		bot_answer.value = botlib_export->ai.BotNumInitialChats( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_REPLY_CHAT:
		bot_answer.value = botlib_export->ai.BotReplyChat( args[1], VMA(2), args[3], args[4], VMA(5), VMA(6), VMA(7), VMA(8), VMA(9), VMA(10), VMA(11), VMA(12) ); return &bot_answer;
	case BOTLIB_AI_CHAT_LENGTH:
		bot_answer.value = botlib_export->ai.BotChatLength( args[1] ); return &bot_answer;
	case BOTLIB_AI_ENTER_CHAT:
		botlib_export->ai.BotEnterChat( args[1], args[2], args[3] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_GET_CHAT_MESSAGE:
		botlib_export->ai.BotGetChatMessage( args[1], VMA(2), args[3] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_STRING_CONTAINS:
		bot_answer.value = botlib_export->ai.StringContains( VMA(1), VMA(2), args[3] ); return &bot_answer;
	case BOTLIB_AI_FIND_MATCH:
		bot_answer.value = botlib_export->ai.BotFindMatch( VMA(1), VMA(2), args[3] ); return &bot_answer;
	case BOTLIB_AI_MATCH_VARIABLE:
		botlib_export->ai.BotMatchVariable( VMA(1), args[2], VMA(3), args[4] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_UNIFY_WHITE_SPACES:
		botlib_export->ai.UnifyWhiteSpaces( VMA(1) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_REPLACE_SYNONYMS:
		botlib_export->ai.BotReplaceSynonyms( VMA(1), args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_LOAD_CHAT_FILE:
		bot_answer.value = botlib_export->ai.BotLoadChatFile( args[1], VMA(2), VMA(3) ); return &bot_answer;
	case BOTLIB_AI_SET_CHAT_GENDER:
		botlib_export->ai.BotSetChatGender( args[1], args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_SET_CHAT_NAME:
		botlib_export->ai.BotSetChatName( args[1], VMA(2), args[3] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_RESET_GOAL_STATE:
		botlib_export->ai.BotResetGoalState( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_RESET_AVOID_GOALS:
		botlib_export->ai.BotResetAvoidGoals( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_REMOVE_FROM_AVOID_GOALS:
		botlib_export->ai.BotRemoveFromAvoidGoals( args[1], args[2] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_PUSH_GOAL:
		botlib_export->ai.BotPushGoal( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_POP_GOAL:
		botlib_export->ai.BotPopGoal( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_EMPTY_GOAL_STACK:
		botlib_export->ai.BotEmptyGoalStack( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_DUMP_AVOID_GOALS:
		botlib_export->ai.BotDumpAvoidGoals( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_DUMP_GOAL_STACK:
		botlib_export->ai.BotDumpGoalStack( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_GOAL_NAME:
		botlib_export->ai.BotGoalName( args[1], VMA(2), args[3] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_GET_TOP_GOAL:
		bot_answer.value = botlib_export->ai.BotGetTopGoal( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_GET_SECOND_GOAL:
		bot_answer.value = botlib_export->ai.BotGetSecondGoal( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_CHOOSE_LTG_ITEM:
		bot_answer.value = botlib_export->ai.BotChooseLTGItem( args[1], VMA(2), VMA(3), args[4] ); return &bot_answer;
	case BOTLIB_AI_CHOOSE_NBG_ITEM:
		bot_answer.value = botlib_export->ai.BotChooseNBGItem( args[1], VMA(2), VMA(3), args[4], VMA(5), VMF(6) ); return &bot_answer;
	case BOTLIB_AI_TOUCHING_GOAL:
		bot_answer.value = botlib_export->ai.BotTouchingGoal( VMA(1), VMA(2) ); return &bot_answer;
	case BOTLIB_AI_ITEM_GOAL_IN_VIS_BUT_NOT_VISIBLE:
		bot_answer.value = botlib_export->ai.BotItemGoalInVisButNotVisible( args[1], VMA(2), VMA(3), VMA(4) ); return &bot_answer;
	case BOTLIB_AI_GET_LEVEL_ITEM_GOAL:
		bot_answer.value = botlib_export->ai.BotGetLevelItemGoal( args[1], VMA(2), VMA(3) ); return &bot_answer;
	case BOTLIB_AI_GET_NEXT_CAMP_SPOT_GOAL:
		bot_answer.value = botlib_export->ai.BotGetNextCampSpotGoal( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_GET_MAP_LOCATION_GOAL:
		bot_answer.value = botlib_export->ai.BotGetMapLocationGoal( VMA(1), VMA(2) ); return &bot_answer;
	case BOTLIB_AI_AVOID_GOAL_TIME:
		bot_answer.value = FloatAsInt( botlib_export->ai.BotAvoidGoalTime( args[1], args[2] ) ); return &bot_answer;
	case BOTLIB_AI_SET_AVOID_GOAL_TIME:
		botlib_export->ai.BotSetAvoidGoalTime( args[1], args[2], VMF(3));
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_INIT_LEVEL_ITEMS:
		botlib_export->ai.BotInitLevelItems();
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_UPDATE_ENTITY_ITEMS:
		botlib_export->ai.BotUpdateEntityItems();
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_LOAD_ITEM_WEIGHTS:
		bot_answer.value = botlib_export->ai.BotLoadItemWeights( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_FREE_ITEM_WEIGHTS:
		botlib_export->ai.BotFreeItemWeights( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_INTERBREED_GOAL_FUZZY_LOGIC:
		botlib_export->ai.BotInterbreedGoalFuzzyLogic( args[1], args[2], args[3] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_SAVE_GOAL_FUZZY_LOGIC:
		botlib_export->ai.BotSaveGoalFuzzyLogic( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_MUTATE_GOAL_FUZZY_LOGIC:
		botlib_export->ai.BotMutateGoalFuzzyLogic( args[1], VMF(2) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_ALLOC_GOAL_STATE:
		bot_answer.value = botlib_export->ai.BotAllocGoalState( args[1] ); return &bot_answer;
	case BOTLIB_AI_FREE_GOAL_STATE:
		botlib_export->ai.BotFreeGoalState( args[1] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_RESET_MOVE_STATE:
		botlib_export->ai.BotResetMoveState( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_ADD_AVOID_SPOT:
		botlib_export->ai.BotAddAvoidSpot( args[1], VMA(2), VMF(3), args[4] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_MOVE_TO_GOAL:
		botlib_export->ai.BotMoveToGoal( VMA(1), args[2], VMA(3), args[4] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_MOVE_IN_DIRECTION:
		bot_answer.value = botlib_export->ai.BotMoveInDirection( args[1], VMA(2), VMF(3), args[4] ); return &bot_answer;
	case BOTLIB_AI_RESET_AVOID_REACH:
		botlib_export->ai.BotResetAvoidReach( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_RESET_LAST_AVOID_REACH:
		botlib_export->ai.BotResetLastAvoidReach( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_REACHABILITY_AREA:
		bot_answer.value = botlib_export->ai.BotReachabilityArea( VMA(1), args[2] ); return &bot_answer;
	case BOTLIB_AI_MOVEMENT_VIEW_TARGET:
		bot_answer.value = botlib_export->ai.BotMovementViewTarget( args[1], VMA(2), args[3], VMF(4), VMA(5) ); return &bot_answer;
	case BOTLIB_AI_PREDICT_VISIBLE_POSITION:
		bot_answer.value = botlib_export->ai.BotPredictVisiblePosition( VMA(1), args[2], VMA(3), args[4], VMA(5) ); return &bot_answer;
	case BOTLIB_AI_ALLOC_MOVE_STATE:
		bot_answer.value = botlib_export->ai.BotAllocMoveState(); return &bot_answer;
	case BOTLIB_AI_FREE_MOVE_STATE:
		botlib_export->ai.BotFreeMoveState( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_INIT_MOVE_STATE:
		botlib_export->ai.BotInitMoveState( args[1], VMA(2) );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON:
		bot_answer.value = botlib_export->ai.BotChooseBestFightWeapon( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_GET_WEAPON_INFO:
		botlib_export->ai.BotGetWeaponInfo( args[1], args[2], VMA(3) );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_LOAD_WEAPON_WEIGHTS:
		bot_answer.value = botlib_export->ai.BotLoadWeaponWeights( args[1], VMA(2) ); return &bot_answer;
	case BOTLIB_AI_ALLOC_WEAPON_STATE:
		bot_answer.value = botlib_export->ai.BotAllocWeaponState(); return &bot_answer;
	case BOTLIB_AI_FREE_WEAPON_STATE:
		botlib_export->ai.BotFreeWeaponState( args[1] );
		bot_answer.value = 0; return &bot_answer;
	case BOTLIB_AI_RESET_WEAPON_STATE:
		botlib_export->ai.BotResetWeaponState( args[1] );
		bot_answer.value = 0; return &bot_answer;

	case BOTLIB_AI_GENETIC_PARENTS_AND_CHILD_SELECTION:
		bot_answer.value = botlib_export->ai.GeneticParentsAndChildSelection(args[1], VMA(2), VMA(3), VMA(4), VMA(5)); return &bot_answer;

	default:
		Com_Error( ERR_DROP, "Bad game system trap: %ld", (long int)args[0] );
		return &bot_answer;
	}
#undef VMA
#undef VMF
}

/*
 * BotDrawDebugPolygons (sv_bot.c:96, moved here at the
 * flip): draw the debug polygons botlib created. The
 * bot_debug reachability Test arm read seat 0 from svs and
 * is not carried; recorded divergence.
 */
void BotDrawDebugPolygons( void (*drawPoly)( int color, int numPoints,
	float *points ), int value ) {
	int i;

	(void)value;
	if ( !debugpolygons ) {
		return;
	}
	for ( i = 0; i < bot_maxdebugpolys; i++ ) {
		bot_debugpoly_t *poly = &debugpolygons[i];

		if ( !poly->inuse ) {
			continue;
		}
		drawPoly( poly->color, poly->numPoints,
			(float *)poly->points );
	}
}

#ifdef IDT3_RUST_BOTLIB
/*
 * idtech3-wasm: file bytes for the Rust botlib instance (binder feature
 * "rust-botlib"), the pc_rust.c shape: the instance reads
 * botfiles and the .aas through the VFS, and the empty-name
 * FS_ReadFile fatal must not longjmp across Rust frames.
 */
int idt3_c_botlib_read_file( const char *path, void **out_buf ) {
	if ( !path || !path[0] ) {
		if ( out_buf ) {
			*out_buf = NULL;
		}
		return -1;
	}
	return FS_ReadFile( path, out_buf );
}

void idt3_c_botlib_free_file( void *buf ) {
	FS_FreeFile( buf );
}
#endif
