/*
 * Flood book: which leaky bucket an address asking a connectionless question is held to
 * (SVC_RateLimitAddress in sv_main.c), built once with -DIDT3_C_FLOOD (the reference: the
 * bucket array, hash chains, SVC_BucketForAddress and SVC_RateLimit) and once without (the
 * product's, which asks rust/server through idt3_rs_sv_flood_address). check.py extracts the
 * C region and names it in REGION. Every printed verdict has to be equal.
 *
 * One process is one long stream (the book lives for the process): addresses drawn from a
 * pool that shares hash chains, IPv4 and IPv6 askers whose other-family bytes collide,
 * loopback and bot askers, a clock that starts at 0, steps, jumps and runs backwards, two
 * clock reads per request that may differ, several burst/period pairs, and floods of
 * distinct addresses that fill all 16384 places.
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
typedef struct leakyBucket_s leakyBucket_t;
struct leakyBucket_s {
	netadrtype_t type;
	union { byte _4[4]; byte _6[16]; } ipv;
	int lastTime;
	signed char burst;
	long hash;
	leakyBucket_t *prev, *next;
};
#define Com_Memset memset
#define Com_Memcpy memcpy

int hostFault;
static int clockNow, clockStep, clockReads;
/* The first read of a request gives clockNow, later reads clockNow + clockStep (reading has
   no side effect; a refusal for a full book reads the clock once). */
static int Sys_Milliseconds( void ) {
	return clockReads++ ? clockNow + clockStep : clockNow;
}

#include REGION

static unsigned long long state = 0x6a09e667f3bcc909ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }

static void pooled( netadr_t *a ) {
	unsigned k = next32() % 100;
	memset( a, 0, sizeof( *a ) );
	if ( k < 4 ) { a->type = NA_LOOPBACK; return; }
	if ( k < 6 ) { a->type = NA_BOT; return; }
	if ( k < 8 ) { a->type = NA_IP; return; }	/* 0.0.0.0, chain 0 */
	if ( k < 10 ) { a->type = NA_IP6; return; }	/* ::, chain 0, ip 0.0.0.0: the IPv4 bucket answers */
	if ( k < 60 ) {
		/* 48 IPv4 addresses; byte pairs swapped land on shared chains */
		unsigned n = next32() % 48;
		a->type = NA_IP;
		a->ip[0] = 10; a->ip[1] = (byte)( n % 3 ); a->ip[2] = (byte)( n / 3 % 4 ); a->ip[3] = (byte)( n / 12 );
		if ( n & 1 ) { byte t = a->ip[1]; a->ip[1] = a->ip[2]; a->ip[2] = t; }
		if ( chance( 20 ) ) a->ip6[15] = (byte)n;	/* stray other-family bytes */
		return;
	}
	{
		unsigned n = next32() % 24;
		a->type = NA_IP6;
		a->ip6[0] = 0x20; a->ip6[1] = 0x01; a->ip6[14] = (byte)( n % 5 ); a->ip6[15] = (byte)( n / 5 );
		if ( chance( 30 ) ) { a->ip[0] = 10; a->ip[3] = (byte)( n % 4 ); }	/* ip bytes an IPv4 bucket may share */
	}
}

int main( int argc, char **argv ) {
	static const int pairs[][2] = { { 10, 1000 }, { 10, 1000 }, { 10, 1000 }, { 10, 100 }, { 3, 200 }, { 20, 50 } };
	int requests, i, col = 0, flood = 0, floodBase = 0;
	char line[128];

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	requests = argc > 2 ? atoi( argv[2] ) : 100000;
	clockNow = 0;
	for ( i = 0; i < requests; i++ ) {
		netadr_t a;
		const int *pair = pairs[next32() % 6];
		int refused;

		if ( flood > 0 ) {
			/* a flood of distinct addresses at one time fills the book */
			unsigned n = (unsigned)( floodBase + flood-- );
			memset( &a, 0, sizeof( a ) );
			if ( n % 7 == 0 ) {
				a.type = NA_IP6;
				memcpy( a.ip6 + 12, &n, 4 );
				a.ip6[0] = 0xfe;
			} else {
				a.type = NA_IP;
				a.ip[0] = 172; a.ip[1] = (byte)( n >> 16 ); a.ip[2] = (byte)( n >> 8 ); a.ip[3] = (byte)n;
			}
			pair = pairs[0];
			clockStep = 0;
		} else {
			unsigned k = next32() % 1000;
			if ( i > 50 ) {
				if ( k < 600 ) clockNow += (int)( next32() % 40 );
				else if ( k < 900 ) clockNow += (int)( next32() % 400 );
				else if ( k < 985 ) clockNow += 1000 + (int)( next32() % 12000 );
				else if ( k < 995 ) clockNow -= (int)( next32() % 3000 );
				else { flood = 9000 + (int)( next32() % 9000 ); floodBase = (int)( next32() % 30000 ); }
			}
			clockStep = chance( 15 ) ? 1 + (int)( next32() % 1200 ) : 0;
			pooled( &a );
		}
		clockReads = 0;
		refused = SVC_RateLimitAddress( a, pair[0], pair[1] );
		clockNow += clockStep;
		line[col++] = refused ? 'x' : '.';
		if ( col == 100 ) {
			line[col] = 0;
			printf( "%d %s t=%d\n", i / 100, line, clockNow );
			col = 0;
		}
	}
	line[col] = 0;
	printf( "end %s\ndone\n", line );
	return 0;
}
