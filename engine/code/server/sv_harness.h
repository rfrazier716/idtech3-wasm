// idtech3-wasm: live-match ledger and loopback impairment, off in normal play.
#ifndef SV_HARNESS_H
#define SV_HARNESS_H

intptr_t	SV_GameSystemCalls( intptr_t *args );
intptr_t	Harness_MatchGameTrap( intptr_t *args );
void		Harness_MatchUsercmd( int client, usercmd_t *cmd );
void		Harness_MatchTick( void );
uint64_t	Harness_Hash( uint64_t h, const void *data, size_t len );

// sv_net_harness.c + cl_harness.c
typedef struct {
	int				state;
	qboolean		snapValid;
	int				snapTime;
	int				snapNumber;
	int				numEntities;
	uint64_t		entitiesHash;
	uint64_t		stringsHash;
	int				incomingSeq;
	int				serverCmdSeq;
	int				reliableSeq;
	int				reliableAck;
	playerState_t	ps;
} harnessClientNet_t;

void		Harness_NetClientState( harnessClientNet_t *out );
void		Harness_NetPrint( const char *text );
void		Harness_NetUsercmd( int client, usercmd_t *cmd );
struct idt3_sv_harness_tick_s;
int		Harness_NetTick( FILE *out, int tick,
			const struct idt3_sv_harness_tick_s *server,
			int *faultValue );

#endif
