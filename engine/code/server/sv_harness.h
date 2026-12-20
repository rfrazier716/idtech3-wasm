// idtech3-wasm: live-match ledger, see sv_harness.c. Off in normal play.
#ifndef SV_HARNESS_H
#define SV_HARNESS_H

intptr_t	SV_GameSystemCalls( intptr_t *args );
intptr_t	Harness_MatchGameTrap( intptr_t *args );
void		Harness_MatchUsercmd( int client, usercmd_t *cmd );
void		Harness_MatchTick( void );

#endif
