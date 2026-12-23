/*
 * Map restart: whether SV_MapRestartOrder (sv_ccmds.c) lets a map_restart run.
 * Built once with -DIDT3_C_MAPRESTART (the reference body) and once without (the product's,
 * which asks rust/server through idt3_rs_sv_map_restart). check.py extracts the C region and
 * names it REGION. Every cvar write, spawn and print is logged; the logs have to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_QPATH 64
#define CS_WARMUP 5
typedef struct { int integer; int modified; } cvar_t;
typedef struct { int serverId, restartTime, time; } server_t;

int hostFault;
static server_t sv;
static int com_frameTime;
static cvar_t running_, maxclients_, gametype_, *com_sv_running = &running_, *sv_maxclients = &maxclients_, *sv_gametype = &gametype_;
static const char *argv_[2];
static int argc_;
static float warmup_;

static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	printf( "print: " );
	va_start( ap, fmt );
	vprintf( fmt, ap );
	va_end( ap );
}
static char *va( const char *fmt, ... ) {
	static char buf[64];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( buf, sizeof( buf ), fmt, ap );
	va_end( ap );
	return buf;
}
static int Cmd_Argc( void ) { return argc_; }
static char *Cmd_Argv( int i ) { return (char *)argv_[i]; }
static float Cvar_VariableValue( const char *name ) { return warmup_; }
static char *Cvar_VariableString( const char *name ) { return "oa_dm1"; }
static void SV_SetConfigstring( int n, const char *s ) { printf( "configstring %d %s\n", n, s ); }
static void SV_SpawnServer( char *map, qboolean killBots ) { printf( "spawn %s %d\n", map, killBots ); }

#include REGION

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
#define PICK( set ) ( set[next32() % ( sizeof( set ) / sizeof( set[0] ) )] )

int main( int argc, char **argv ) {
	static const char *delays[] = { NULL, NULL, "0", "1", "2", "5", "30", "-1", "-5", " 3", "\t4", "+6", "7x", "x", "", "-", "99999999999",
		"-99999999999", "2147483647", "2147483648", "4294967296", "-2147483648", "1000000", "0x10", "3.9" };
	static const int times[] = { 0, 450, 100000, 2147483000, -5, 2147000000 };
	int cases, c, result, delay, ret;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	cases = argc > 2 ? atoi( argv[2] ) : 100;
	for ( c = 0; c < cases; c++ ) {
		argv_[1] = PICK( delays );
		argc_ = argv_[1] ? 2 : 1;
		com_frameTime = (int)( next32() % 1000 );
		sv.serverId = next32() % 6 == 0 ? com_frameTime : com_frameTime + 1 + (int)( next32() % 5 );
		running_.integer = next32() % 6 != 0;
		sv.restartTime = next32() % 6 == 0 ? 1234 : 0;
		sv.time = PICK( times );
		warmup_ = next32() % 3 == 0 ? 1.0f : ( next32() % 5 == 0 ? 0.5f : 0.0f );
		maxclients_.modified = next32() % 5 == 0;
		gametype_.modified = next32() % 7 == 0;
		delay = -777;
		printf( "case %d: arg '%s' frame %d id %d running %d pending %d time %d warmup %g changed %d/%d\n", c, argv_[1] ? argv_[1] : "(none)",
			com_frameTime, sv.serverId, running_.integer, sv.restartTime, sv.time, warmup_, maxclients_.modified, gametype_.modified );
		ret = SV_MapRestartOrder( &delay );
		result = ret;
		printf( "result %d delay %d restartTime %d\n", result, ret ? delay : 0, sv.restartTime );
	}
	printf( "done\n" );
	return 0;
}
