/*
 * Remote console: whether an rcon packet is obeyed and which command it runs
 * (SVC_RemoteCommand in sv_main.c), built once with -DIDT3_C_RCON (the reference: the
 * static bad-password bucket, the password test and the walk over Cmd_Cmd) and once
 * without (the product's, which asks rust/server through idt3_rs_sv_rcon). check.py
 * extracts the C region and names it in REGION. Everything the region prints, redirects
 * and executes is printed and has to be equal.
 *
 * One process is one long stream (the bad-password bucket lives for the process): raw
 * lines with "rcon" in several cases, quoted, after leading blanks; one to three blanks
 * or a tab between words; passwords right, wrong by case or a letter, quoted, with a
 * blank inside, missing; server passwords that change, including none and one with a
 * blank; commands with runs of blanks, quotes, and long enough to be cut; a clock that
 * steps, bursts (many requests at one time), jumps and runs backwards; the per-address
 * limit refusing now and then.
 *
 * usage: driver FAULT REQUESTS
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned char byte;
typedef enum { qfalse, qtrue } qboolean;
typedef enum { NA_BAD = 0, NA_BOT, NA_LOOPBACK, NA_BROADCAST, NA_IP, NA_IP6, NA_MULTICAST6, NA_UNSPEC } netadrtype_t;
typedef struct {
	netadrtype_t type;
	byte ip[4];
	byte ip6[16];
	unsigned short port;
	unsigned long scope_id;
} netadr_t;
typedef struct { int unused; } msg_t;
typedef struct { const char *string; } cvar_t;
typedef struct leakyBucket_s {
	netadrtype_t type;
	union { byte _4[4]; byte _6[16]; } ipv;
	int lastTime;
	signed char burst;
	long hash;
	struct leakyBucket_s *prev, *next;
} leakyBucket_t;

int hostFault;
static struct { netadr_t redirectAddress; } svs;
static cvar_t rconPassword, *sv_rconPassword = &rconPassword;
static int clockNow, addressRefuses, redirecting;
static char cmdLine[8192], argvBuf[64][1100];
static int argc;

static int Sys_Milliseconds( void ) { return clockNow; }

/* The stock bucket arithmetic (SVC_RateLimit), which the reference charges bad attempts to. */
static qboolean SVC_RateLimit( leakyBucket_t *bucket, int burst, int period ) {
	int now = Sys_Milliseconds();
	int interval = now - bucket->lastTime;
	int expired = interval / period;
	int expiredRemainder = interval % period;

	if ( expired > bucket->burst || interval < 0 ) {
		bucket->burst = 0;
		bucket->lastTime = now;
	} else {
		bucket->burst -= expired;
		bucket->lastTime = now - expiredRemainder;
	}
	if ( bucket->burst < burst ) {
		bucket->burst++;
		return qfalse;
	}
	return qtrue;
}

static qboolean SVC_RateLimitAddress( netadr_t from, int burst, int period ) {
	printf( "  address limit %d/%d\n", burst, period );
	return addressRefuses ? qtrue : qfalse;
}

static const char *NET_AdrToString( netadr_t a ) {
	static char s[32];
	snprintf( s, sizeof( s ), "%d.%d.%d.%d", a.ip[0], a.ip[1], a.ip[2], a.ip[3] );
	return s;
}

static void Com_Printf( const char *fmt, ... ) {
	char text[4096];
	__builtin_va_list ap;
	__builtin_va_start( ap, fmt );
	vsnprintf( text, sizeof( text ), fmt, ap );
	__builtin_va_end( ap );
	printf( "  %s [%s]\n", redirecting ? "redirected" : "print", text );
}
#define Com_DPrintf Com_Printf

static void SV_FlushRedirect( char *outputbuf ) { (void)outputbuf; }
static void Com_BeginRedirect( char *buffer, int size, void ( *flush )( char * ) ) {
	printf( "  begin redirect %d\n", size );
	redirecting = 1;
}
static void Com_EndRedirect( void ) {
	printf( "  end redirect\n" );
	redirecting = 0;
}
static void Cmd_ExecuteString( const char *text ) { printf( "  execute [%s] %d\n", text, (int)strlen( text ) ); }

/* A tokenizer of the stock kind as far as the stream needs it: blanks (<= ' ') part words,
   a word opening with a quote runs to the next quote. */
static void Cmd_TokenizeString( const char *text ) {
	strcpy( cmdLine, text );
	argc = 0;
	while ( argc < 64 ) {
		int n = 0;
		while ( *text && (byte)*text <= ' ' ) text++;
		if ( !*text ) break;
		if ( *text == '"' ) {
			text++;
			while ( *text && *text != '"' && n < 1099 ) argvBuf[argc][n++] = *text++;
			if ( *text == '"' ) text++;
		} else {
			while ( *text && (byte)*text > ' ' && n < 1099 ) argvBuf[argc][n++] = *text++;
		}
		argvBuf[argc++][n] = 0;
	}
}
static char *Cmd_Cmd( void ) { return cmdLine; }
static char *Cmd_Argv( int i ) { static char empty[1]; return i < argc ? argvBuf[i] : empty; }
static char *Cmd_ArgsFrom( int from ) {
	static char s[8192];
	int i;
	s[0] = 0;
	for ( i = from; i < argc; i++ ) {
		strcat( s, argvBuf[i] );
		if ( i != argc - 1 ) strcat( s, " " );
	}
	return s;
}
static void Q_strcat( char *dest, int size, const char *src ) {
	int l1 = (int)strlen( dest );
	strncpy( dest + l1, src, size - l1 - 1 );
	dest[size - 1] = 0;
}

#include REGION

static unsigned long long state = 0x510e527fade682d1ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static const char *pick( const char *const *list, int n ) { return list[next32() % n]; }
#define PICK( list ) pick( list, (int)( sizeof( list ) / sizeof( *list ) ) )

static const char *const heads[] = { "rcon", "rcon", "rcon", "RCON", "Rcon", " rcon", "   rcon", "\"rcon\"" };
static const char *const gaps[] = { " ", " ", " ", "  ", "   ", "\t", " \t " };
static const char *const servers[] = { "pw", "pw", "secret", "", "p w", "Secret" };
static const char *const offers[] = { "pw", "pw", "secret", "PW", "pw2", "p", "\"pw\"", "\"p w\"", "p w", "Secret", "secrets", "" };
static const char *const commands[] = { "status", "map  q3dm1", "kick \"a b\"", "  say hi  there ", "", "set g_gravity 800", "\"quoted\" tail", "vstr x;quit" };

int main( int argc_, char **argv ) {
	int requests, i;
	static char line[1200];
	netadr_t from;

	hostFault = argc_ > 1 ? atoi( argv[1] ) : 0;
	requests = argc_ > 2 ? atoi( argv[2] ) : 100000;
	rconPassword.string = "pw";
	memset( &from, 0, sizeof( from ) );
	for ( i = 0; i < requests; i++ ) {
		unsigned k = next32() % 1000;
		const char *head = PICK( heads ), *offer = PICK( offers );

		if ( k < 500 ) clockNow += 0;	/* a burst at one time */
		else if ( k < 850 ) clockNow += (int)( next32() % 400 );
		else if ( k < 980 ) clockNow += 1000 + (int)( next32() % 15000 );
		else clockNow -= (int)( next32() % 5000 );
		if ( next32() % 100 < 3 ) rconPassword.string = PICK( servers );
		addressRefuses = next32() % 100 < 5;
		from.ip[0] = 10; from.ip[3] = (byte)( next32() % 4 );

		snprintf( line, sizeof( line ), "%s", head );
		if ( next32() % 100 < 95 ) {
			strcat( line, PICK( gaps ) );
			strcat( line, offer );
			if ( next32() % 100 < 90 ) {
				strcat( line, PICK( gaps ) );
				strcat( line, PICK( commands ) );
				if ( next32() % 100 < 4 ) {	/* long enough to be cut at 1023 bytes */
					int extra = 900 + (int)( next32() % 200 ), n = (int)strlen( line );
					while ( extra-- && n < 1100 ) line[n++] = "abcd efgh"[next32() % 9];
					line[n] = 0;
				}
			}
		}
		printf( "%d t=%d pw=[%s] line=[%s]\n", i, clockNow, rconPassword.string, line );
		Cmd_TokenizeString( line );
		SVC_RemoteCommand( from, NULL );
	}
	printf( "done\n" );
	return 0;
}
