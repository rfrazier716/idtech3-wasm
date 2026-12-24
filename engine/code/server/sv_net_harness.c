/*
 * idtech3-wasm: seeded deterministic loopback impairment for
 * harness/checks/network-schedule.
 *
 * Off by default (zero behavior change unless harness_match > 0 and cvar
 * harness_net is set when the first loopback packet is sent):
 *
 *   "<seed> <from> <until> <drop> <duplicate> <reorder> <latency> <jitter> <fault>"
 *
 * While from <= tick < until (and harness_net_off is 0), every loopback packet
 * in both directions can be dropped, duplicated, delayed or reordered by a
 * deterministic PRNG stream per direction using the virtual clock. Packets
 * still in the bounded queue at `until` drain when due while new packets flow
 * directly for convergence.
 *
 * Lines added to the match ledger: pkt (packet fate) and net (per-tick server
 * and client state, reliable/sequence counters, prediction misses, totals).
 */
#include "server.h"
#include "sv_harness.h"
#include "sv_rust.h"
#ifndef DEDICATED
#include <sys/time.h>

#define MAX_HELD	64			// bounded queue per direction
#define MAX_FRAMES	12			// max delay frames; fits two copies per frame in MAX_HELD
#define MAX_PACKETLEN	1400		// matches net_chan.c

typedef enum {
	FAULT_NONE, FAULT_NOOP, FAULT_CLOCK, FAULT_OLD, FAULT_DELTA, FAULT_RELIABLE, FAULT_PREDICT
} fault_t;
static const char *faultNames[] = {
	"none", "noop", "clock", "old", "delta", "reliable", "predict"
};

typedef struct {
	qboolean	used, copy;
	int			release;		// virtual milliseconds
	int			number;			// packet index in its direction
	int			length;
	byte		data[MAX_PACKETLEN];
} held_t;

typedef struct {				// indexed by sender (NS_CLIENT / NS_SERVER)
	uint32_t	rng;
	held_t		held[MAX_HELD];
	int			newest;			// highest packet number delivered
	int			sent, dropped, delayed, duplicated, arrived, late, copies, most, overflow, fragments;
} direction_t;

static struct {
	qboolean	checked, on;
	int			tick, from, until;
	int			drop, duplicate, reorder, latency, jitter;
	fault_t		fault;
	direction_t	dir[2];
	int			misses;			// prediction misses since last tick
	float		worstMiss;
	FILE		*out;
} hn;

static void Configure( void ) {
	const char *config = Cvar_VariableString( "harness_net" );
	char fault[16];
	unsigned seed;
	int i;

	hn.checked = qtrue;
	if ( !config[0] || Cvar_VariableIntegerValue( "harness_match" ) <= 0 ) {
		return;
	}
	if ( sscanf( config, "%u %i %i %i %i %i %i %i %15s", &seed, &hn.from, &hn.until, &hn.drop,
			&hn.duplicate, &hn.reorder, &hn.latency, &hn.jitter, fault ) != 9
		|| hn.latency < 0 || hn.jitter < 0 || hn.latency + hn.jitter + 2 > MAX_FRAMES
		|| hn.drop < 0 || hn.drop > 1000 || hn.duplicate < 0 || hn.duplicate > 1000
		|| hn.reorder < 0 || hn.reorder > 1000 ) {
		Com_Error( ERR_FATAL, "harness_net: bad schedule '%s'", config );
	}
	if ( !Sys_VClockActive() ) {
		Com_Error( ERR_FATAL, "harness_net needs the virtual clock (harness_seed)" );
	}
	for ( i = ARRAY_LEN( faultNames ) - 1; i >= 0 && strcmp( fault, faultNames[i] ); i-- ) {
	}
	if ( i < 0 ) {
		Com_Error( ERR_FATAL, "harness_net: no fault '%s'", fault );
	}
	hn.fault = (fault_t)i;
	if ( hn.fault == FAULT_CLOCK ) {
		struct timeval tp;
		gettimeofday( &tp, NULL );
		seed ^= (unsigned)( tp.tv_sec * 1000000u ) ^ (unsigned)tp.tv_usec;
	}
	hn.dir[NS_CLIENT].rng = seed ^ 0x636c6e74u;	// "clnt"
	hn.dir[NS_SERVER].rng = seed ^ 0x73727672u;	// "srvr"
	hn.on = qtrue;
}

static int Draw( direction_t *d, int n ) {
	d->rng = d->rng * 1664525u + 1013904223u;
	return (int)( ( (uint64_t)d->rng * (unsigned)n ) >> 32 );
}

static void Hold( direction_t *d, netsrc_t from, int frames, qboolean copy, int length, const void *data ) {
	int i, count = 0;
	held_t *h = NULL;

	for ( i = 0; i < MAX_HELD; i++ ) {
		if ( d->held[i].used ) {
			count++;
		} else if ( !h ) {
			h = &d->held[i];
		}
	}
	if ( !h || length > (int)sizeof( h->data ) ) {
		d->overflow++;
		return;
	}
	d->most = MAX( d->most, count + 1 );
	h->used = qtrue;
	h->copy = copy;
	h->number = d->sent;
	h->length = length;
	// Client packets are normally read by the server on the following frame.
	h->release = Sys_Milliseconds() + ( frames + ( from == NS_CLIENT ) ) * Sys_VClockStepMs();
	Com_Memcpy( h->data, data, length );
}

// Returns qtrue if the schedule has taken the packet.
qboolean Harness_NetSend( netsrc_t from, int length, const void *data ) {
	direction_t *d = &hn.dir[from];
	qboolean drop, duplicate;
	int frames, copyFrames;

	if ( !hn.checked ) {
		Configure();
	}
	if ( !hn.on ) {
		return qfalse;
	}
	d->sent++;
	if ( length >= 4 ) {
		int raw;
		Com_Memcpy( &raw, data, 4 );
		if ( raw != -1 && ( (uint32_t)LittleLong( raw ) & ( 1u << 31 ) ) ) {
			d->fragments++;
		}
	}
	if ( hn.fault == FAULT_NOOP || hn.tick < hn.from || hn.tick >= hn.until
		|| Cvar_VariableIntegerValue( "harness_net_off" ) ) {
		d->newest = d->sent;
		return qfalse;
	}
	drop = Draw( d, 1000 ) < hn.drop;
	duplicate = Draw( d, 1000 ) < hn.duplicate;
	// +2 frames ensures the following packet can overtake even with jitter == 0
	frames = hn.latency + ( Draw( d, 1000 ) < hn.reorder ? 2 : 0 );
	frames += Draw( d, hn.jitter + 1 );
	copyFrames = hn.latency + Draw( d, hn.jitter + 1 );

	if ( drop ) {
		d->dropped++;
		frames = copyFrames = -1;
	} else {
		d->delayed += frames > 0;
		Hold( d, from, frames, qfalse, length, data );
		if ( duplicate ) {
			d->duplicated++;
			Hold( d, from, copyFrames, qtrue, length, data );
		} else {
			copyFrames = -1;
		}
	}
	if ( hn.out ) {
		fprintf( hn.out, "{\"t\":\"pkt\",\"from\":\"%s\",\"n\":%i,\"delay\":%i,\"copy\":%i}\n",
			from == NS_CLIENT ? "client" : "server", d->sent, frames, copyFrames );
	}
	return qtrue;
}

// Returns the oldest due held packet for this reader, if any.
qboolean Harness_NetReceive( netsrc_t reader, netadr_t *from, msg_t *msg ) {
	direction_t *d = &hn.dir[reader ^ 1];
	held_t *h = NULL;
	int i, now;

	if ( !hn.on ) {
		return qfalse;
	}
	now = Sys_Milliseconds();
	for ( i = 0; i < MAX_HELD; i++ ) {
		held_t *c = &d->held[i];

		if ( c->used && c->release <= now && ( !h || c->release < h->release
			|| ( c->release == h->release && c->number < h->number ) ) ) {
			h = c;
		}
	}
	if ( !h ) {
		return qfalse;
	}
	h->used = qfalse;
	d->arrived++;
	if ( h->copy ) {
		d->copies++;
	} else if ( h->number < d->newest ) {
		d->late++;
	}
	d->newest = MAX( d->newest, h->number );
	Com_Memcpy( msg->data, h->data, h->length );
	msg->cursize = h->length;
	Com_Memset( from, 0, sizeof( *from ) );
	from->type = NA_LOOPBACK;

	if ( hn.fault == FAULT_OLD && reader == NS_SERVER && h->length >= 4 ) {
		int raw;
		Com_Memcpy( &raw, h->data, 4 );
		if ( raw != -1 ) {
			int seq = (int)( (uint32_t)LittleLong( raw ) & ~( 1u << 31 ) );
#ifdef IDT3_RUST_SERVER
			idt3_c_sv_netchan_rewind_loopback( seq - 1 );
#else
			for ( i = 0; i < sv_maxclients->integer; i++ ) {
				if ( svs.clients[i].netchan.remoteAddress.type == NA_LOOPBACK ) {
					svs.clients[i].netchan.incomingSequence = seq - 1;
				}
			}
#endif
		}
	}
	return qtrue;
}

void Harness_NetPrint( const char *text ) {
	const char *miss;

	if ( !hn.on || !text ) {
		return;
	}
	miss = strstr( text, "Prediction miss: " );
	if ( miss ) {
		float v = (float)atof( miss + 17 );
		hn.misses++;
		if ( v > hn.worstMiss ) {
			hn.worstMiss = v;
		}
	}
}

void Harness_NetUsercmd( int client, usercmd_t *cmd ) {
	/* Under the flip the loopback seat is not C-visible; the
	 * predict fault applies to the first usercmd either way
	 * in the network-schedule scenario (recorded). */
	if ( hn.on && hn.fault == FAULT_PREDICT && hn.tick >= hn.until
#ifndef IDT3_RUST_SERVER
		&& svs.clients[client].netchan.remoteAddress.type == NA_LOOPBACK
#endif
		) {
		cmd->angles[YAW] += 1820;	// server turns the player 10 degrees further during settle
	}
}

static void Numbers( const char *name, const int *v, int n ) {
	int i;

	fprintf( hn.out, ",\"%s\":[", name );
	for ( i = 0; i < n; i++ ) {
		fprintf( hn.out, i ? ",%i" : "%i", v[i] );
	}
	fprintf( hn.out, "]" );
}

static void Player( const char *name, const playerState_t *ps ) {
	fprintf( hn.out, "\"%s\":{\"origin\":[%.3f,%.3f,%.3f],\"velocity\":[%.3f,%.3f,%.3f],"
		"\"angles\":[%.3f,%.3f,%.3f],\"commandTime\":%i,\"pmType\":%i,\"ground\":%i,"
		"\"weapon\":%i,\"viewheight\":%i",
		name, ps->origin[0], ps->origin[1], ps->origin[2],
		ps->velocity[0], ps->velocity[1], ps->velocity[2],
		ps->viewangles[0], ps->viewangles[1], ps->viewangles[2],
		ps->commandTime, ps->pm_type, ps->groundEntityNum, ps->weapon, ps->viewheight );
	Numbers( "stats", ps->stats, MAX_STATS );
	Numbers( "persistant", ps->persistant, MAX_PERSISTANT );
	Numbers( "ammo", ps->ammo, MAX_WEAPONS );
	Numbers( "powerups", ps->powerups, MAX_POWERUPS );
	fprintf( hn.out, "}," );
}

#ifdef IDT3_RUST_SERVER
static void PlayerRow( const char *name, const idt3_sv_harness_player_t *ps ) {
	fprintf( hn.out, "\"%s\":{\"origin\":[%.3f,%.3f,%.3f],\"velocity\":[%.3f,%.3f,%.3f],"
		"\"angles\":[%.3f,%.3f,%.3f],\"commandTime\":%i,\"pmType\":%i,\"ground\":%i,"
		"\"weapon\":%i,\"viewheight\":%i",
		name, ps->origin[0], ps->origin[1], ps->origin[2],
		ps->velocity[0], ps->velocity[1], ps->velocity[2],
		ps->angles[0], ps->angles[1], ps->angles[2],
		ps->command_time, ps->pm_type, ps->ground_entity, ps->weapon, ps->viewheight );
	Numbers( "stats", ps->stats, MAX_STATS );
	Numbers( "persistant", ps->persistant, MAX_PERSISTANT );
	Numbers( "ammo", ps->ammo, MAX_WEAPONS );
	Numbers( "powerups", ps->powerups, MAX_POWERUPS );
	fprintf( hn.out, "}," );
}
#endif

static void Totals( const char *name, const direction_t *d ) {
	int i, held = 0;

	for ( i = 0; i < MAX_HELD; i++ ) {
		held += d->held[i].used;
	}
	fprintf( hn.out, ",\"%s\":{\"sent\":%i,\"dropped\":%i,\"delayed\":%i,\"duplicated\":%i,"
		"\"arrived\":%i,\"late\":%i,\"copies\":%i,\"held\":%i,\"most\":%i,\"overflow\":%i,\"fragments\":%i}",
		name, d->sent, d->dropped, d->delayed, d->duplicated, d->arrived, d->late, d->copies,
		held, d->most, d->overflow, d->fragments );
}

int Harness_NetTick( FILE *out, int tick,
		const idt3_sv_harness_tick_t *server, int *faultValue ) {
	client_t *c = NULL;
	const clientSnapshot_t *sent;
	harnessClientNet_t cn;
	uint64_t serverEntities = 0, serverStrings = 0;
	int i;

	hn.tick = tick;
	hn.out = out;
	if ( faultValue ) {
		*faultValue = 0;
	}
	if ( !hn.on || !out ) {
		return 0;
	}
#ifndef IDT3_RUST_SERVER
	for ( i = 0; i < sv_maxclients->integer; i++ ) {
		if ( svs.clients[i].state >= CS_CONNECTED
			&& svs.clients[i].netchan.remoteAddress.type == NA_LOOPBACK ) {
			c = &svs.clients[i];
			break;
		}
	}
#endif
	Harness_NetClientState( &cn );
	/* Under the flip the server half arrives in the tick
	 * observer struct (M3.12): loopback seat state, retained
	 * frame counts/hashes, configstring hash, reliable
	 * counters; the shim netchan supplies incomingSequence. */
	fprintf( out, "{\"t\":\"net\",\"tick\":%i,\"time\":%i,\"state\":[%i,%i]",
		tick,
#ifdef IDT3_RUST_SERVER
		server ? server->time : 0,
#else
		sv.time,
#endif
		c ? c->state :
#ifdef IDT3_RUST_SERVER
			(server && server->net.present ? server->net.state : 0),
#else
			0,
#endif
		cn.state );
#ifdef IDT3_RUST_SERVER
	if ( server && server->net.present && server->net.state == CS_ACTIVE
			&& cn.snapValid ) {
		const idt3_sv_harness_player_t *row = NULL;
		int slot = cn.snapNumber & PACKET_MASK;
		for ( i = 0; i < server->player_count; i++ ) {
			if ( server->players[i].seat == server->net.seat ) {
				row = &server->players[i];
			}
		}
		if ( row ) {
			fprintf( out, "," );
			PlayerRow( "server", row );
			Player( "client", &cn.ps );
			fprintf( out, "\"snapTime\":%i,\"snapNumber\":%i,"
				"\"entitiesSent\":[%i,\"%016llx\"],\"entitiesGot\":[%i,\"%016llx\"],"
				"\"serverStrings\":\"%016llx\",\"clientStrings\":\"%016llx\","
				"\"accepted\":[%i,%i],\"serverCommands\":[%i,%i,%i],\"clientCommands\":[%i,%i,%i]",
				cn.snapTime, cn.snapNumber,
				server->net.frame_counts[slot],
				(unsigned long long)server->net.frame_hashes[slot],
				cn.numEntities, (unsigned long long)cn.entitiesHash,
				(unsigned long long)server->net.strings_hash,
				(unsigned long long)cn.stringsHash,
				idt3_c_sv_netchan_incoming( server->net.seat ), cn.incomingSeq,
				server->net.reliable_sequence, cn.serverCmdSeq,
				server->net.reliable_acknowledge,
				cn.reliableSeq, server->net.last_client_command, cn.reliableAck );
		}
	}
#endif
	if ( c && c->state == CS_ACTIVE && cn.snapValid ) {
		sent = &c->frames[cn.snapNumber & PACKET_MASK];
		for ( i = 0; i < sent->num_entities; i++ ) {
			serverEntities = Harness_Hash( serverEntities, &svs.snapshotEntities[
				( sent->first_entity + i ) % svs.numSnapshotEntities], sizeof( entityState_t ) );
		}
		for ( i = 0; i < MAX_CONFIGSTRINGS; i++ ) {
#ifdef IDT3_C_BULLETIN // idtech3-wasm: reference only
			const char *a = sv.configstrings[i] ? sv.configstrings[i] : "";
#else
			const char *a = SV_Configstring( i );
#endif
			serverStrings = Harness_Hash( serverStrings, a, strlen( a ) + 1 );
		}
		fprintf( out, "," );
		Player( "server", SV_GameClientNum( c - svs.clients ) );
		Player( "client", &cn.ps );
		fprintf( out, "\"snapTime\":%i,\"snapNumber\":%i,"
			"\"entitiesSent\":[%i,\"%016llx\"],\"entitiesGot\":[%i,\"%016llx\"],"
			"\"serverStrings\":\"%016llx\",\"clientStrings\":\"%016llx\","
			"\"accepted\":[%i,%i],\"serverCommands\":[%i,%i,%i],\"clientCommands\":[%i,%i,%i]",
			cn.snapTime, cn.snapNumber,
			sent->num_entities, (unsigned long long)serverEntities,
			cn.numEntities, (unsigned long long)cn.entitiesHash,
			(unsigned long long)serverStrings, (unsigned long long)cn.stringsHash,
			c->netchan.incomingSequence, cn.incomingSeq,
			c->reliableSequence, cn.serverCmdSeq, c->reliableAcknowledge,
			cn.reliableSeq, c->lastClientCommand, cn.reliableAck );
	}
	fprintf( out, ",\"misses\":%i,\"worstMiss\":%.3f", hn.misses, hn.worstMiss );
	hn.misses = 0;
	hn.worstMiss = 0;
	Totals( "fromClient", &hn.dir[NS_CLIENT] );
	Totals( "fromServer", &hn.dir[NS_SERVER] );
	fprintf( out, "}\n" );

	if ( c && c->state == CS_ACTIVE && tick >= hn.from ) {
		if ( hn.fault == FAULT_DELTA ) {
			c->deltaMessage = c->netchan.outgoingSequence - 1;
		} else if ( hn.fault == FAULT_RELIABLE ) {
			c->reliableAcknowledge = MAX( c->reliableAcknowledge, c->reliableSent );
		}
	}
#ifdef IDT3_RUST_SERVER
	/* The host applies these to the seat (observer_tick). */
	if ( server && server->net.present && server->net.state == CS_ACTIVE
			&& tick >= hn.from ) {
		if ( hn.fault == FAULT_DELTA ) {
			if ( faultValue ) {
				*faultValue =
					idt3_c_sv_netchan_outgoing( server->net.seat ) - 1;
			}
			return 1;
		}
		if ( hn.fault == FAULT_RELIABLE ) {
			return 2;
		}
	}
#endif
	return 0;
}

#else
qboolean Harness_NetSend( netsrc_t from, int length, const void *data ) { return qfalse; }
qboolean Harness_NetReceive( netsrc_t reader, netadr_t *from, msg_t *msg ) { return qfalse; }
void Harness_NetPrint( const char *text ) {}
void Harness_NetUsercmd( int client, usercmd_t *cmd ) {}
int Harness_NetTick( FILE *out, int tick,
		const idt3_sv_harness_tick_t *server, int *faultValue ) {
	(void)out; (void)tick; (void)server; (void)faultValue;
	return 0;
}
#endif
