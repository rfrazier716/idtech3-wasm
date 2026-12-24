/*
 * sv_rust.c -- the server host shim (M3.11, design in
 * docs/architecture.md, Server host).
 *
 * Always compiled. Flag off (the default), it defines only the
 * idt3_c_sv_* services the binder imports, so the binder links
 * while the C server in sv_*.c serves the product; nothing
 * calls the host entries. Flag on (IDT3_RUST_SERVER, scoped to
 * this file and the other kept server files by CMake), the
 * nine dropped C files leave the build and this file defines
 * the SV_* names callers already use, so callers stay
 * untouched (binder rule 8).
 *
 * The shim owns the per-seat netchan_t array, the authorize
 * and master resolution caches, and the request/resume loop:
 * print the answer's console lines in order, perform the
 * request with no Rust frame live, call
 * idt3_rs_sv_host_resume, repeat until IDT3_STEP_DONE. Raises
 * become Com_Error only after the entry returned, so longjmp
 * never crosses a Rust frame (binder rule 3). Spawn, shutdown
 * and map-restart requests re-enter through resume kinds 3-5
 * after the asking entry unwound; operator commands ride
 * kind 6 from Cmd_ExecuteString's answer 4.
 *
 * Facts: the shim supplies only what Rust cannot know (address
 * spelling/classification, authorize and master resolution,
 * real time, the checksum rand draws, dedicated/standalone).
 * Everything else the binder reads from the shared console and
 * the host's spawn state.
 */

#include "server.h"
#include "sv_rust.h"
#include "../botlib/botlib.h"
#include "../qcommon/cm_public.h"

_Static_assert( sizeof( idt3_sv_answer_t ) == 68,
	"answer layout is shared with binder/src/server_host.rs" );
_Static_assert( sizeof( idt3_sv_lifecycle_facts_t ) == 92,
	"lifecycle facts layout is shared with binder/src/server_host.rs" );
_Static_assert( sizeof( idt3_sv_resume_t ) == 28,
	"resume layout is shared with binder/src/server_host.rs" );
_Static_assert( sizeof( idt3_sv_usercmd_t ) == 24,
	"usercmd layout is shared with binder/src/server_host.rs" );
_Static_assert( sizeof( idt3_sv_harness_player_t ) == 340,
	"harness player layout is shared with binder/src/server_host.rs" );
_Static_assert( sizeof( idt3_sv_harness_entity_t ) == 88,
	"harness entity layout is shared with binder/src/server_host.rs" );

/* ------------------------------------------------------------------ */
/* Peer conversion (sv_client.c's SV_Peer/SV_PeerAdr, kept here
 * under the flag; the service definitions below need them in
 * both builds). */

static idt3_sv_peer_t PeerOf( netadr_t adr ) {
	idt3_sv_peer_t peer;

	Com_Memset( &peer, 0, sizeof( peer ) );
	peer.kind = adr.type;
	if ( adr.type == NA_IP ) {
		Com_Memcpy( peer.address, adr.ip, sizeof( adr.ip ) );
	} else if ( adr.type == NA_IP6 || adr.type == NA_MULTICAST6 ) {
		Com_Memcpy( peer.address, adr.ip6, sizeof( adr.ip6 ) );
	}
	peer.port = adr.port;
	peer.scope = (unsigned int)adr.scope_id;
	return peer;
}

static netadr_t AdrOf( const idt3_sv_peer_t *peer ) {
	netadr_t adr;

	Com_Memset( &adr, 0, sizeof( adr ) );
	adr.type = (netadrtype_t)peer->kind;
	if ( adr.type == NA_IP ) {
		Com_Memcpy( adr.ip, peer->address, sizeof( adr.ip ) );
	} else if ( adr.type == NA_IP6 || adr.type == NA_MULTICAST6 ) {
		Com_Memcpy( adr.ip6, peer->address, sizeof( adr.ip6 ) );
	}
	adr.port = (unsigned short)peer->port;
	adr.scope_id = peer->scope;
	return adr;
}

/* ------------------------------------------------------------------ */
/* Engine services (Rust to C). Each is cannot-raise under its
 * precondition (architecture.md, Engine services); the FS
 * services answer failure as a value where C raised. */

static netchan_t sv_netchans[MAX_CLIENTS];

int idt3_c_sv_netchan_incoming( int seat ) {
	return sv_netchans[seat].incomingSequence;
}

int idt3_c_sv_netchan_outgoing( int seat ) {
	return sv_netchans[seat].outgoingSequence;
}

void idt3_c_sv_netchan_rewind_loopback( int sequence ) {
	int i;
	for ( i = 0; i < MAX_CLIENTS; i++ ) {
		if ( sv_netchans[i].remoteAddress.type == NA_LOOPBACK ) {
			sv_netchans[i].incomingSequence = sequence;
		}
	}
}

int idt3_c_sv_milliseconds( void ) {
	return Sys_Milliseconds();
}

void idt3_c_sv_send_packet( const idt3_sv_peer_t *peer,
	const unsigned char *packet, int length ) {
	NET_SendPacket( NS_SERVER, length, packet, AdrOf( peer ) );
}

void idt3_c_sv_netchan_setup( int seat, const idt3_sv_peer_t *peer,
	int qport, int challenge, int compat ) {
	Netchan_Setup( NS_SERVER, &sv_netchans[seat], AdrOf( peer ),
		qport, challenge, compat ? qtrue : qfalse );
}

void idt3_c_sv_netchan_transmit( int seat,
	const unsigned char *message, int length ) {
	Netchan_Transmit( &sv_netchans[seat], length, message );
}

int idt3_c_sv_netchan_transmit_next_fragment( int seat, int *size ) {
	netchan_t *chan = &sv_netchans[seat];

	Netchan_TransmitNextFragment( chan );
	/* The fragment size the rate accounting charges: the
	 * unsent remainder the channel still holds. */
	*size = chan->unsentFragments ? chan->unsentLength : 0;
	return chan->unsentFragments ? 1 : 0;
}

int idt3_c_sv_netchan_process( int seat, const unsigned char *packet,
	int length, unsigned char *message, int capacity ) {
	static byte buffer[MAX_MSGLEN];
	msg_t msg;

	Com_Memset( &msg, 0, sizeof( msg ) );
	msg.data = buffer;
	msg.maxsize = sizeof( buffer );
	msg.cursize = length > (int)sizeof( buffer )
		? (int)sizeof( buffer ) : length;
	Com_Memcpy( buffer, packet, msg.cursize );
	if ( !Netchan_Process( &sv_netchans[seat], &msg ) ) {
		return -1;
	}
	/* The payload starts at readcount, past the channel
	 * header Netchan_Process consumed (net_chan.c:232);
	 * copying from the buffer head instead hands the host
	 * the sequence/qport words as the message head, which
	 * surfaced live in M3.11 as a client that connected
	 * but never received its gamestate. */
	if ( msg.readcount < 0 || msg.readcount > msg.cursize ) {
		return -1;
	}
	msg.cursize -= msg.readcount;
	if ( msg.cursize > capacity ) {
		msg.cursize = capacity;
	}
	Com_Memcpy( message, buffer + msg.readcount, msg.cursize );
	return msg.cursize;
}

unsigned int idt3_c_sv_fs_open_read( const char *name, int *length ) {
	fileHandle_t file = 0;
	long len;

	/* uniqueFILE always: the host may hold several opens of
	 * one name (architecture.md verdict). */
	len = FS_FOpenFileRead( name, &file, qtrue );
	if ( len < 0 || !file ) {
		*length = 0;
		return 0;
	}
	*length = (int)len;
	return (unsigned int)file;
}

int idt3_c_sv_fs_read( unsigned int file, unsigned char *buffer,
	int length ) {
	return FS_Read( buffer, length, (fileHandle_t)file );
}

int idt3_c_sv_fs_write( unsigned int file, const unsigned char *bytes,
	int length ) {
	return FS_Write( bytes, length, (fileHandle_t)file );
}

unsigned int idt3_c_sv_fs_open_write( const char *name, int mode ) {
	fileHandle_t file = 0;
	/* fsMode_t: FS_READ 0, FS_WRITE 1, FS_APPEND 2,
	 * FS_APPEND_SYNC 3 (q_shared.h). Binder modes are
	 * write/append/append-sync as 0/1/2. */
	FS_FOpenFileByMode( name, &file, (fsMode_t)( mode + 1 ) );
	return (unsigned int)file;
}

int idt3_c_sv_fs_seek( unsigned int file, int offset, int origin ) {
	/* origin: 0 set, 1 cur, 2 end, as FS_SEEK_* (q_shared.h). */
	return FS_Seek( (fileHandle_t)file, offset, origin );
}

int idt3_c_sv_fs_file_list( const char *path, const char *extension,
	unsigned char *arena, int capacity ) {
	char **list;
	int count = 0;
	int used = 0;
	int i;

	list = FS_ListFiles( path, extension, &count );
	for ( i = 0; i < count; i++ ) {
		int len = (int)strlen( list[i] ) + 1;

		if ( used + len > capacity ) {
			break;
		}
		Com_Memcpy( arena + used, list[i], len );
		used += len;
	}
	FS_FreeFileList( list );
	return used;
}

void idt3_c_sv_fs_close( unsigned int file ) {
	FS_FCloseFile( (fileHandle_t)file );
}

const char *idt3_c_sv_fs_checksums( int which ) {
	switch ( which ) {
	case 0:
		return FS_LoadedPakChecksums();
	case 1:
		return FS_ReferencedPakChecksums();
	case 2:
		return FS_LoadedPakNames();
	default:
		return FS_ReferencedPakNames();
	}
}

/* NET_AdrToString spelling plus LAN/local classification.
 * Answers flags: 1 LAN, 2 local. */
int idt3_c_sv_classify( const idt3_sv_peer_t *peer, char *text,
	int capacity ) {
	netadr_t adr = AdrOf( peer );
	int flags = 0;

	Q_strncpyz( text, NET_AdrToString( adr ), capacity );
	if ( Sys_IsLANAddress( adr ) ) {
		flags |= 1;
	}
	if ( NET_IsLocalAddress( adr ) ) {
		flags |= 2;
	}
	return flags;
}

#ifdef IDT3_RUST_SERVER

/* ------------------------------------------------------------------ */
/* Globals the dropped files defined. The cvar pointers are set
 * from the shared console after host init registers the cvars;
 * sv/svs/gvm stay zeroed: nothing reads them under the flag
 * except kept harness bodies compiled to their argument-driven
 * forms. */

serverStatic_t svs;
server_t sv;
vm_t *gvm = NULL;

cvar_t *sv_fps = NULL;
cvar_t *sv_timeout;
cvar_t *sv_zombietime;
cvar_t *sv_rconPassword;
cvar_t *sv_privatePassword;
cvar_t *sv_allowDownload;
cvar_t *sv_maxclients;
cvar_t *sv_privateClients;
cvar_t *sv_hostname;
cvar_t *sv_master[MAX_MASTER_SERVERS];
cvar_t *sv_reconnectlimit;
cvar_t *sv_showloss;
cvar_t *sv_padPackets;
cvar_t *sv_killserver;
cvar_t *sv_mapname;
cvar_t *sv_mapChecksum;
cvar_t *sv_serverid;
cvar_t *sv_minRate;
cvar_t *sv_maxRate;
cvar_t *sv_dlRate;
cvar_t *sv_minPing;
cvar_t *sv_maxPing;
cvar_t *sv_gametype;
cvar_t *sv_pure;
cvar_t *sv_floodProtect;
cvar_t *sv_lanForceRate;
#ifndef STANDALONE
cvar_t *sv_strictAuth;
#endif
cvar_t *sv_banFile;
#ifdef USE_VOIP
cvar_t *sv_voip;
cvar_t *sv_voipProtocol;
#endif

botlib_export_t *botlib_export;
int bot_enable;

/* idt3_c_sv_spell (sv_ccmds.c's definition, moved here under
 * the flag): NET_StringToAdr then NET_AdrToString. */
int idt3_c_sv_spell( const char *text, idt3_sv_spelled_t *out ) {
	netadr_t adr;

	if ( !NET_StringToAdr( text, &adr, NA_UNSPEC ) ) {
		return 0;
	}
	Com_Memset( out, 0, sizeof( *out ) );
	if ( adr.type == NA_LOOPBACK ) {
		out->family = 1;
	} else if ( adr.type == NA_IP ) {
		out->family = 2;
		Com_Memcpy( out->bytes, adr.ip, 4 );
	} else if ( adr.type == NA_IP6 ) {
		out->family = 3;
		Com_Memcpy( out->bytes, adr.ip6, 16 );
	}
	Q_strncpyz( out->text, NET_AdrToString( adr ), sizeof( out->text ) );
	return 1;
}

/* ------------------------------------------------------------------ */
/* Resolution caches. */

static netadr_t authorize_address;	/* NA_BAD until resolved */
static netadr_t master_address[MAX_MASTER_SERVERS][2];
static int master_resolve_time[MAX_MASTER_SERVERS];

/*
 * The authorize state for a packet: present unless standalone,
 * resolved when the cache holds an address. Resolution itself
 * happens on the connect/ban paths below, as in C
 * (sv_client.c:101, sv_ccmds.c:832).
 */
static void AuthorizeState( idt3_sv_authorize_state_t *out,
	qboolean resolve ) {
	Com_Memset( out, 0, sizeof( *out ) );
#ifdef STANDALONE
	(void)resolve;
	out->state = 0;
	out->standalone = 1;
#else
	out->standalone = com_standalone && com_standalone->integer != 0;
	if ( out->standalone ) {
		out->state = 0;
		return;
	}
	if ( authorize_address.type != NA_BAD && authorize_address.ip[0] ) {
		out->state = 1;
		out->server = PeerOf( authorize_address );
		return;
	}
	if ( !resolve ) {
		out->state = 4;
		return;
	}
	Com_Printf( "Resolving %s\n", AUTHORIZE_SERVER_NAME );
	if ( !NET_StringToAdr( AUTHORIZE_SERVER_NAME,
		&authorize_address, NA_IP ) ) {
		Com_Printf( "Couldn't resolve address\n" );
		authorize_address.type = NA_BAD;
		out->state = 3;
		return;
	}
	authorize_address.port = BigShort( PORT_AUTHORIZE );
	Com_Printf( "%s resolved to %i.%i.%i.%i:%i\n",
		AUTHORIZE_SERVER_NAME,
		authorize_address.ip[0], authorize_address.ip[1],
		authorize_address.ip[2], authorize_address.ip[3],
		BigShort( authorize_address.port ) );
	out->state = 2;
	out->server = PeerOf( authorize_address );
#endif
	out->game = Cvar_VariableString( "fs_game" );
	if ( !out->game[0] ) {
		out->game = BASEGAME;
	}
#ifndef STANDALONE
	out->strict = sv_strictAuth ? sv_strictAuth->string : "1";
#endif
}

/*
 * Resolved masters in sv_master order, with C's cache rule
 * (sv_main.c:313): re-resolve when the cvar changed or 24h
 * passed. Only a dedicated-2 server heartbeats; the host
 * decides timing, the shim only resolves.
 */
static int ResolveMasters( idt3_sv_peer_t *masters, int now ) {
	int count = 0;
	int netenabled = Cvar_VariableIntegerValue( "net_enabled" );
	int i;

	for ( i = 0; i < MAX_MASTER_SERVERS; i++ ) {
		int family;

		if ( !sv_master[i] || !sv_master[i]->string[0] ) {
			continue;
		}
		if ( sv_master[i]->modified || now > master_resolve_time[i] ) {
			sv_master[i]->modified = qfalse;
			master_resolve_time[i] = now + 24 * 60 * 60 * 1000;
			for ( family = 0; family < 2; family++ ) {
				int res;

				if ( !( netenabled & ( family
					? NET_ENABLEV6 : NET_ENABLEV4 ) ) ) {
					master_address[i][family].type = NA_BAD;
					continue;
				}
				Com_Printf( "Resolving %s (%s)\n",
					sv_master[i]->string,
					family ? "IPv6" : "IPv4" );
				res = NET_StringToAdr( sv_master[i]->string,
					&master_address[i][family],
					family ? NA_IP6 : NA_IP );
				if ( res == 2 ) {
					master_address[i][family].port =
						BigShort( PORT_MASTER );
				}
				if ( res ) {
					Com_Printf( "%s resolved to %s\n",
						sv_master[i]->string,
						NET_AdrToStringwPort(
							master_address[i][family] ) );
				} else {
					master_address[i][family].type = NA_BAD;
					Com_Printf( "%s has no %s address.\n",
						sv_master[i]->string,
						family ? "IPv6" : "IPv4" );
				}
			}
		}
		for ( family = 0; family < 2; family++ ) {
			if ( master_address[i][family].type != NA_BAD
				&& count < MAX_MASTER_SERVERS ) {
				masters[count++] =
					PeerOf( master_address[i][family] );
			}
		}
	}
	return count;
}

/* ------------------------------------------------------------------ */
/* Facts. */

static void LifecycleFacts( idt3_sv_lifecycle_facts_t *facts ) {
	qtime_t qtime;

	Com_Memset( facts, 0, sizeof( *facts ) );
	facts->dedicated = com_dedicated && com_dedicated->integer != 0;
	facts->standalone = com_standalone && com_standalone->integer != 0;
	facts->running = com_sv_running && com_sv_running->integer != 0;
	facts->max_clients = sv_maxclients ? sv_maxclients->integer : 8;
	facts->max_clients_modified =
		sv_maxclients ? sv_maxclients->modified : 0;
	facts->frame_time = com_frameTime;
	facts->milliseconds = Sys_Milliseconds();
	/* The checksum feed draws, in C's order (sv_init.c:602). */
	facts->checksum_rand[0] = (unsigned int)rand();
	facts->checksum_rand[1] = (unsigned int)rand();
	facts->pure = Cvar_VariableIntegerValue( "sv_pure" ) != 0;
	facts->bot_enable =
		Cvar_VariableIntegerValue( "bot_enable" ) != 0;
	facts->killserver = Cvar_VariableIntegerValue( "sv_killserver" );
	facts->error_entered = com_errorEntered;
	facts->real_time = Com_RealTime( &qtime );
	facts->real_time_fields[0] = qtime.tm_sec;
	facts->real_time_fields[1] = qtime.tm_min;
	facts->real_time_fields[2] = qtime.tm_hour;
	facts->real_time_fields[3] = qtime.tm_mday;
	facts->real_time_fields[4] = qtime.tm_mon;
	facts->real_time_fields[5] = qtime.tm_year;
	facts->real_time_fields[6] = qtime.tm_wday;
	facts->real_time_fields[7] = qtime.tm_yday;
	facts->real_time_fields[8] = qtime.tm_isdst;
}

/* ------------------------------------------------------------------ */
/* The request/resume loop. */

static void PrintLines( const idt3_sv_answer_t *answer ) {
	int i;

	for ( i = 0; i < answer->line_count; i++ ) {
		const idt3_sv_line_t *line = &answer->lines[i];

		if ( line->developer ) {
			Com_DPrintf( "%s",
				(const char *)answer->arena + line->start );
		} else {
			Com_Printf( "%s",
				(const char *)answer->arena + line->start );
		}
	}
}

/* Redirect state for a RunCommand request, as C's
 * com_redirect: client commands print to the seat, packet
 * commands answer the peer. The host's redirect target is
 * applied by capturing Com_Printf output through the console
 * redirect the engine already has. */
static netadr_t redirect_address;
static char redirect_buffer[4096];

static void RedirectFlush( char *output ) {
	NET_OutOfBandPrint( NS_SERVER, redirect_address,
		"print\n%s", output );
}

static void PerformRunCommand( const idt3_sv_answer_t *answer,
	const char *command ) {
	if ( answer->redirect == IDT3_REDIRECT_PACKET ) {
		/* rcon output goes back as print packets, as
		 * sv_main.c:792 redirected it. */
		redirect_address = AdrOf( &answer->redirect_peer );
		Com_BeginRedirect( redirect_buffer,
			sizeof( redirect_buffer ), RedirectFlush );
		Cmd_ExecuteString( command );
		Com_EndRedirect();
		return;
	}
	/* IDT3_REDIRECT_CLIENT output belongs to the seat; the
	 * shim has no server-command route back into the host,
	 * so it prints to the console (recorded divergence). */
	Cmd_ExecuteString( command );
}

static void MasterShutdown( void ) {
	idt3_sv_peer_t masters[MAX_MASTER_SERVERS];
	int count;
	int i;
	int round;

	if ( !com_dedicated || com_dedicated->integer != 2 ) {
		return;
	}
	count = ResolveMasters( masters, Sys_Milliseconds() );
	for ( round = 0; round < 2; round++ ) {
		for ( i = 0; i < count; i++ ) {
			NET_OutOfBandPrint( NS_SERVER, AdrOf( &masters[i] ),
				"heartbeat %s\n", HEARTBEAT_FOR_MASTER );
		}
	}
}

/*
 * Settles one entry's answer: prints lines, performs requests
 * and resumes until done or value. Raises after return.
 * Answers the final value (IDT3_STEP_VALUE) or 0.
 */
static int Settle( idt3_sv_answer_t *answer ) {
	int spawned = 0;
	for ( ;; ) {
		char text[MAX_STRING_CHARS];
		idt3_sv_resume_t resume;
		idt3_sv_lifecycle_facts_t facts;

		PrintLines( answer );
		if ( answer->step == IDT3_STEP_DONE ) {
			if ( spawned ) {
				/* SV_SpawnServer clears these
				 * (sv_init.c:350, :616); without it
				 * map_restart always reads changed
				 * and respawns instead of restarting
				 * in place (M3.12 lifecycle). */
				if ( sv_maxclients ) {
					sv_maxclients->modified = qfalse;
				}
				if ( sv_gametype ) {
					sv_gametype->modified = qfalse;
				}
			}
			return 0;
		}
		if ( answer->step == IDT3_STEP_VALUE ) {
			return answer->value;
		}
		/* Copy the request text before any resume: the
		 * answer storage dies at the next entry. */
		Q_strncpyz( text, answer->text ? answer->text : "",
			sizeof( text ) );
		Com_Memset( &resume, 0, sizeof( resume ) );
		resume.kind = 0;
		switch ( answer->request ) {
		case IDT3_REQ_CLIENT_MAP_LOADING:
			CL_MapLoading();
			break;
		case IDT3_REQ_CLIENT_SHUTDOWN_ALL:
			CL_ShutdownAll( qfalse );
			break;
		case IDT3_REQ_FS_RESTART:
			FS_Restart( answer->number );
			break;
		case IDT3_REQ_CM_LOAD_MAP: {
			int checksum = 0;

			CM_LoadMap( va( "maps/%s.bsp", text ), qfalse,
				&checksum );
			resume.kind = 1;
			resume.checksum = checksum;
			resume.entity_string = CM_EntityString();
			break;
		}
		case IDT3_REQ_HUNK_CLEAR:
			Hunk_Clear();
			break;
		case IDT3_REQ_HUNK_SET_MARK:
			Hunk_SetMark();
			break;
		case IDT3_REQ_OBSERVER_SETUP:
			/* The ledger opens lazily at the first
			 * observer call, as On() always did. */
			break;
		case IDT3_REQ_JOIN_MULTICAST:
			NET_JoinMulticast6();
			break;
		case IDT3_REQ_LEAVE_MULTICAST:
			NET_LeaveMulticast6();
			break;
		case IDT3_REQ_MASTER_SHUTDOWN:
			MasterShutdown();
			break;
		case IDT3_REQ_CLIENT_DISCONNECT:
			CL_Disconnect( qfalse );
			break;
		case IDT3_REQ_RUN_COMMAND:
			PerformRunCommand( answer, text );
			break;
		case IDT3_REQ_SHUTDOWN:
			resume.kind = 5;
			resume.text = text;
			LifecycleFacts( &facts );
			resume.facts = &facts;
			break;
		case IDT3_REQ_SPAWN:
			spawned = 1;
			resume.kind = 3;
			resume.text = text;
			resume.number = answer->number;
			LifecycleFacts( &facts );
			resume.facts = &facts;
			break;
		case IDT3_REQ_MAP_RESTART:
			resume.kind = 4;
			resume.number = answer->number;
			LifecycleFacts( &facts );
			resume.facts = &facts;
			break;
		case IDT3_REQ_RAISE_DROP:
			Com_Error( ERR_DROP, "%s", text );
			break;
		case IDT3_REQ_RAISE_FATAL:
			Com_Error( ERR_FATAL, "%s", text );
			break;
		default:
			Com_Error( ERR_FATAL,
				"SV_Rust: unknown request %i",
				answer->request );
			break;
		}
		idt3_rs_sv_host_resume( idt3_c_console_engine(),
			&resume, answer );
	}
}

/* ------------------------------------------------------------------ */
/* The SV_* names callers already use. */

static void BindCvars( void ) {
	sv_gametype = Cvar_Get( "g_gametype", "", 0 );
	sv_mapname = Cvar_Get( "mapname", "", 0 );
	sv_privateClients = Cvar_Get( "sv_privateClients", "", 0 );
	sv_hostname = Cvar_Get( "sv_hostname", "", 0 );
	sv_maxclients = Cvar_Get( "sv_maxclients", "", 0 );
	sv_minRate = Cvar_Get( "sv_minRate", "", 0 );
	sv_maxRate = Cvar_Get( "sv_maxRate", "", 0 );
	sv_dlRate = Cvar_Get( "sv_dlRate", "", 0 );
	sv_minPing = Cvar_Get( "sv_minPing", "", 0 );
	sv_maxPing = Cvar_Get( "sv_maxPing", "", 0 );
	sv_floodProtect = Cvar_Get( "sv_floodProtect", "", 0 );
	sv_serverid = Cvar_Get( "sv_serverid", "", 0 );
	sv_pure = Cvar_Get( "sv_pure", "", 0 );
#ifdef USE_VOIP
	sv_voip = Cvar_Get( "sv_voip", "", 0 );
	sv_voipProtocol = Cvar_Get( "sv_voipProtocol", "", 0 );
#endif
	sv_rconPassword = Cvar_Get( "rconPassword", "", 0 );
	sv_privatePassword = Cvar_Get( "sv_privatePassword", "", 0 );
	sv_fps = Cvar_Get( "sv_fps", "", 0 );
	sv_timeout = Cvar_Get( "sv_timeout", "", 0 );
	sv_zombietime = Cvar_Get( "sv_zombietime", "", 0 );
	sv_allowDownload = Cvar_Get( "sv_allowDownload", "", 0 );
	sv_master[0] = Cvar_Get( "sv_master1", "", 0 );
	sv_master[1] = Cvar_Get( "sv_master2", "", 0 );
	sv_master[2] = Cvar_Get( "sv_master3", "", 0 );
	sv_master[3] = Cvar_Get( "sv_master4", "", 0 );
	sv_master[4] = Cvar_Get( "sv_master5", "", 0 );
	sv_reconnectlimit = Cvar_Get( "sv_reconnectlimit", "", 0 );
	sv_showloss = Cvar_Get( "sv_showloss", "", 0 );
	sv_padPackets = Cvar_Get( "sv_padPackets", "", 0 );
	sv_killserver = Cvar_Get( "sv_killserver", "", 0 );
	sv_mapChecksum = Cvar_Get( "sv_mapChecksum", "", 0 );
	sv_lanForceRate = Cvar_Get( "sv_lanForceRate", "", 0 );
#ifndef STANDALONE
	sv_strictAuth = Cvar_Get( "sv_strictAuth", "", 0 );
#endif
	sv_banFile = Cvar_Get( "sv_banFile", "", 0 );
}

void SV_Init( void ) {
	idt3_sv_lifecycle_facts_t facts;
	idt3_sv_answer_t answer;

	LifecycleFacts( &facts );
	idt3_rs_sv_host_init( idt3_c_console_engine(), &facts, &answer );
	BindCvars();
	/* Bot cvars registered by host init in C's order; the
	 * botlib import table is the adapter's (sv_bot.c:525
	 * order: cvars, then botlib, then rehashbans). */
	idt3_c_bot_init();
	Settle( &answer );
}

void SV_Shutdown( char *finalmsg ) {
	idt3_sv_lifecycle_facts_t facts;
	idt3_sv_answer_t answer;

	if ( !com_sv_running || !com_sv_running->integer ) {
		return;
	}
	LifecycleFacts( &facts );
	idt3_rs_sv_host_shutdown( idt3_c_console_engine(),
		finalmsg, &facts, &answer );
	Settle( &answer );
}

void SV_Frame( int msec ) {
	idt3_sv_frame_external_t external;
	idt3_sv_answer_t answer;
	int modified;

	Com_Memset( &external, 0, sizeof( external ) );
	external.dedicated = com_dedicated ? com_dedicated->integer : 0;
	external.cl_paused =
		Cvar_VariableIntegerValue( "cl_paused" ) != 0;
	external.heartbeat_public = external.dedicated == 2;
	if ( external.heartbeat_public ) {
		external.master_count = ResolveMasters( external.masters,
			Sys_Milliseconds() );
	}
	external.heartbeat_message =
		com_gamename
		&& !Q_stricmp( com_gamename->string, LEGACY_MASTER_GAMENAME )
		? LEGACY_HEARTBEAT_FOR_MASTER : HEARTBEAT_FOR_MASTER;
	modified = *Cvar_ModifiedFlags();
	/* Both strings are copied out before the next call:
	 * Cvar_InfoString answers from one static buffer, so
	 * holding both pointers would alias the second string
	 * over the first (C's SV_Frame settles each into its
	 * configstring before building the next, and uses the
	 * big buffer for systeminfo, sv_main.c:1495). */
	if ( modified & CVAR_SERVERINFO ) {
		static char serverinfo[MAX_INFO_STRING];
		Q_strncpyz( serverinfo, Cvar_InfoString( CVAR_SERVERINFO ),
			sizeof( serverinfo ) );
		external.serverinfo = serverinfo;
	}
	if ( modified & CVAR_SYSTEMINFO ) {
		static char systeminfo[BIG_INFO_STRING];
		Q_strncpyz( systeminfo,
			Cvar_InfoString_Big( CVAR_SYSTEMINFO ),
			sizeof( systeminfo ) );
		external.systeminfo = systeminfo;
	}
	idt3_rs_sv_host_frame( idt3_c_console_engine(), msec,
		&external, &answer );
	Settle( &answer );
}

int SV_FrameMsec( void ) {
	idt3_sv_answer_t answer;

	idt3_rs_sv_host_frame_msec( idt3_c_console_engine(), &answer );
	return Settle( &answer );
}

void SV_PacketEvent( netadr_t from, msg_t *msg ) {
	idt3_sv_packet_external_t external;
	idt3_sv_answer_t answer;
	idt3_sv_peer_t peer = PeerOf( from );
	int cgame_checksum = 0;
	int ui_checksum = 0;

	Com_Memset( &external, 0, sizeof( external ) );
	external.clock = Sys_Milliseconds();
	external.from_text = NET_AdrToString( from );
	external.from_lan = Sys_IsLANAddress( from );
	external.from_local = NET_IsLocalAddress( from );
	external.dedicated = com_dedicated ? com_dedicated->integer : 0;
	AuthorizeState( &external.authorize, qfalse );
	external.purity_present =
		FS_FileIsInPAK( "vm/cgame.qvm", &cgame_checksum )
		&& FS_FileIsInPAK( "vm/ui.qvm", &ui_checksum );
	external.purity_game[0] = cgame_checksum;
	external.purity_game[1] = ui_checksum;
	external.game_dir = FS_GetCurrentGameDir();
	external.game_paks = 0;
	external.mission_dir = NULL;
	external.mission_paks = 0;
	idt3_rs_sv_host_packet_event( idt3_c_console_engine(), &peer,
		msg->data, msg->cursize, &external, &answer );
	Settle( &answer );
}

int SV_SendQueuedPackets( void ) {
	idt3_sv_answer_t answer;

	idt3_rs_sv_host_send_queued( idt3_c_console_engine(), &answer );
	return Settle( &answer );
}

qboolean SV_GameCommand( void ) {
	idt3_sv_answer_t answer;

	idt3_rs_sv_host_game_command( idt3_c_console_engine(), &answer );
	return Settle( &answer ) ? qtrue : qfalse;
}

void SV_ShutdownGameProgs( void ) {
	idt3_sv_answer_t answer;

	idt3_rs_sv_host_shutdown_game_progs(
		idt3_c_console_engine(), &answer );
	Settle( &answer );
}

#else /* !IDT3_RUST_SERVER */

/*
 * Flag off: the C server serves the product and no operator
 * handler is registered, so Cmd_ExecuteString never answers 4.
 * This definition exists so console_rust.c links in both
 * builds; reaching it is a bug.
 */
void SV_RustOperator( void ) {
	Com_Error( ERR_FATAL, "SV_RustOperator without IDT3_RUST_SERVER" );
}

#endif /* IDT3_RUST_SERVER */

#ifdef IDT3_RUST_SERVER
/*
 * The operator command cmd_execute answered 4 for: build the
 * externals (authorize resolution for the ban commands, as
 * sv_ccmds.c did) and re-enter through resume kind 6. The
 * line's words are still current in the console tokens.
 */
void SV_RustOperator( void ) {
	idt3_sv_operator_external_t external;
	idt3_sv_resume_t resume;
	idt3_sv_answer_t answer;

	Com_Memset( &external, 0, sizeof( external ) );
	external.same_frame = sv_serverid
		&& com_frameTime == sv_serverid->integer;
	external.changed = ( sv_maxclients && sv_maxclients->modified )
		|| ( sv_gametype && sv_gametype->modified );
	AuthorizeState( &external.authorize, qtrue );
	Com_Memset( &resume, 0, sizeof( resume ) );
	resume.kind = 6;
	resume.operator_external = &external;
	idt3_rs_sv_host_resume( idt3_c_console_engine(), &resume,
		&answer );
	Settle( &answer );
}
#endif /* IDT3_RUST_SERVER */
