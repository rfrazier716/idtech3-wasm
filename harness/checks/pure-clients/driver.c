/*
 * Pure clients: what a server does with a client's "cp" report under sv_pure.
 * Built around the reference SV_VerifyPaks_f (the IDT3_C_PURITY body of
 * sv_client.c, extracted by check.py; IMPL names the file to include). It
 * generates the cases, writes each one to the stream the Rust arm (drive.rs,
 * over rust/server's Server::verify_paks) reads, and prints what the
 * reference does with the client. Every printed line has to be equal.
 *
 * usage: driver STREAM CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_STRING_TOKENS 1024
#define CS_ACTIVE 4

typedef struct {
	char name[32];
	qboolean gotCP;
	int pureAuthentic;
	int lastSnapshotTime;
	int state;
} client_t;

static struct { int checksumFeed, checksumFeedServerId; } sv;
static struct { int integer; } pureCvar, *sv_pure = &pureCvar;


/* the world one case sets up */
static char line[65536];
static char *tokens[MAX_STRING_TOKENS];
static int tokenCount;
static char tokenBuf[65536];
static int inPak[2], pakSum[2];
static char loaded[65536];
static int sent, dropped, ignored;

static int Cmd_Argc( void ) { return tokenCount; }
static const char *Cmd_Argv( int i ) { return i >= 0 && i < tokenCount ? tokens[i] : ""; }

/* whitespace split, as Cmd_TokenizeString does for plain words */
static void Cmd_TokenizeString( const char *text ) {
	char *out = tokenBuf;
	tokenCount = 0;
	while ( *text && tokenCount < MAX_STRING_TOKENS ) {
		while ( *text && (unsigned char)*text <= ' ' ) text++;
		if ( !*text ) break;
		tokens[tokenCount++] = out;
		while ( *text && (unsigned char)*text > ' ' ) *out++ = *text++;
		*out++ = 0;
	}
}

static int FS_FileIsInPAK( const char *name, int *sum ) {
	int which = strstr( name, "ui.qvm" ) != NULL;
	if ( !inPak[which] ) return -1;
	*sum = pakSum[which];
	return 1;
}
static const char *FS_LoadedPakPureChecksums( void ) { return loaded; }
static void Com_DPrintf( const char *fmt, ... ) { ignored++; }
static void SV_SendClientSnapshot( client_t *cl ) { sent++; }
static void SV_DropClient( client_t *cl, const char *reason ) { dropped++; }

#include IMPL

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static int any( void ) { return (int)next32() - (int)( next32() & 0x3fffffff ); }

static void put( const char *fmt, int value ) {
	size_t n = strlen( line );
	snprintf( line + n, sizeof( line ) - n, fmt, value );
}

static void make_case( void ) {
	int paks[1200], loadedCount, named[1200], namedCount = 0, i, count;

	sv_pure->integer = chance( 95 );
	sv.checksumFeed = any();
	sv.checksumFeedServerId = 100 + (int)( next32() % 100 );
	inPak[0] = chance( 95 );
	inPak[1] = chance( 95 );
	pakSum[0] = any();
	pakSum[1] = any();
	/* a client naming 0 for a game the server finds outside any pk3 */
	if ( !inPak[0] && chance( 60 ) ) pakSum[0] = 0;
	if ( !inPak[1] && chance( 60 ) ) pakSum[1] = 0;

	loadedCount = chance( 3 ) ? 1030 + (int)( next32() % 40 ) : (int)( next32() % 9 );
	loaded[0] = 0;
	for ( i = 0; i < loadedCount; i++ ) {
		paks[i] = chance( 10 ) ? (int)( next32() % 50 ) : any();
		snprintf( loaded + strlen( loaded ), sizeof( loaded ) - strlen( loaded ), "%i ", paks[i] );
	}
	for ( i = 0; i < loadedCount && namedCount < 1000; i++ ) {
		if ( loadedCount > 1000 ? chance( 2 ) : chance( 60 ) ) named[namedCount++] = paks[i];
	}
	if ( loadedCount > 1000 && chance( 50 ) ) named[namedCount++] = paks[1024 + next32() % ( loadedCount - 1024 )];
	if ( chance( 8 ) ) named[namedCount++] = any();
	if ( chance( 8 ) && namedCount ) named[namedCount++] = named[next32() % namedCount];

	count = sv.checksumFeed;
	for ( i = 0; i < namedCount; i++ ) count ^= named[i];
	count ^= namedCount;
	if ( chance( 6 ) ) count ^= 1 << ( next32() % 32 );

	line[0] = 0;
	put( "cp %i", sv.checksumFeedServerId + (int)( next32() % 5 ) - ( chance( 10 ) ? 3 : 0 ) );
	if ( chance( 3 ) ) {	/* cut short */
		int words = (int)( next32() % 4 );
		if ( words > 0 ) put( " %i", pakSum[0] );
		if ( words > 1 ) put( " %i", pakSum[1] );
		if ( words > 2 ) strcat( line, " @" );
		return;
	}
	if ( chance( 3 ) ) strcat( line, " @" ); else put( " %i", chance( 5 ) ? any() : pakSum[0] );
	if ( chance( 3 ) ) strcat( line, " @" ); else put( " %i", chance( 5 ) ? any() : pakSum[1] );
	strcat( line, chance( 4 ) ? " x" : chance( 4 ) ? " @@junk" : " @" );
	for ( i = 0; i < namedCount; i++ ) put( chance( 3 ) ? " %ijunk" : " %i", named[i] );
	put( " %i", count );
}

static void put_hex( FILE *stream, const char *text ) {
	if ( !*text ) {
		fputs( "-", stream );
		return;
	}
	for ( ; *text; text++ ) fprintf( stream, "%02x", (unsigned char)*text );
}

int main( int argc, char **argv ) {
	int cases, i;
	client_t cl;
	FILE *stream = fopen( argv[1], "w" );

	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( i = 0; i < cases; i++ ) {
		make_case();
		fprintf( stream, "case %d %d %d %d %d %d %d ", sv_pure->integer,
			sv.checksumFeed, sv.checksumFeedServerId, inPak[0], pakSum[0],
			inPak[1], pakSum[1] );
		put_hex( stream, loaded );
		fputc( ' ', stream );
		put_hex( stream, line );
		fputc( '\n', stream );
		Cmd_TokenizeString( line );
		memset( &cl, 0, sizeof( cl ) );
		strcpy( cl.name, "player" );
		cl.pureAuthentic = 7;
		cl.lastSnapshotTime = 1234;
		cl.state = 3;
		sent = dropped = ignored = 0;
		SV_VerifyPaks_f( &cl );
		printf( "%d: gotCP=%d pure=%d snap=%d state=%d sent=%d dropped=%d ignored=%d\n", i,
			cl.gotCP, cl.pureAuthentic, cl.lastSnapshotTime, cl.state, sent, dropped, ignored );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
