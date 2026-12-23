/*
 * The client's identity (cl_guid): MD5 of the key file after an optional prefix.
 * Linked once with md5.c (Com_MD5File, over an in-memory file) and once with the
 * product's idt3_rs_md5_hex (rust/vfs), called the way CL_UpdateGUID calls it.
 * Every line has to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"

int hostFault;

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}

#ifdef RUST
void idt3_rs_md5_hex( const byte *prefix, int prefix_length, const byte *data, int data_length, byte *out );

static const char *guid( const byte *data, int length, const char *prefix, int prefix_len ) {
	static char out[33];
	if ( !prefix || !*prefix ) prefix_len = 0;
	idt3_rs_md5_hex( (const byte *)prefix, prefix_len, data, length, (byte *)out );
	return out;
}
#else
/* The parts of the engine md5.c needs, over one in-memory file. */
char *Com_MD5File( const char *fn, int length, const char *prefix, int prefix_len );
static const byte *fileData;
static int fileLength, filePos;

long FS_BaseDir_FOpenFileRead( const char *name, fileHandle_t *f ) {
	*f = 1;
	filePos = 0;
	return fileLength;
}
int FS_Read( void *buffer, int len, fileHandle_t f ) {
	int n = fileLength - filePos < len ? fileLength - filePos : len;
	memcpy( buffer, fileData + filePos, n );
	filePos += n;
	return n;
}
void FS_FCloseFile( fileHandle_t f ) {}
void Q_strncpyz( char *dest, const char *src, int destsize ) {
	strncpy( dest, src, destsize - 1 );
	dest[destsize - 1] = 0;
}
void Q_strcat( char *dest, int size, const char *src ) {
	strncat( dest, src, size - strlen( dest ) - 1 );
}
char *QDECL va( char *format, ... ) {
	static char buf[64];
	va_list ap;
	va_start( ap, format );
	vsnprintf( buf, sizeof( buf ), format, ap );
	va_end( ap );
	return buf;
}

static const char *guid( const byte *data, int length, const char *prefix, int prefix_len ) {
	fileData = data;
	fileLength = length;
	return Com_MD5File( "key", length, prefix, prefix_len );
}
#endif

int main( int argc, char **argv ) {
	static const char *prefixes[] = { NULL, "", "127.0.0.1:27960", "a much longer server address string that fills more than one block of the hash, 0123456789" };
	int cases = argc > 2 ? atoi( argv[2] ) : 300;
	unsigned char *buf = malloc( 4096 );

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	// Every length up to a few blocks (an empty file has no identity), every prefix.
	for ( int length = 1; length <= 300; length++ ) {
		for ( int p = 0; p < 4; p++ ) {
			for ( int i = 0; i < length; i++ ) buf[i] = (unsigned char)next32();
			printf( "n %d %d %s\n", length, p, guid( buf, length, prefixes[p], prefixes[p] ? (int)strlen( prefixes[p] ) : 0 ) );
		}
	}
	// Key files as the client has them: 2048 bytes.
	for ( int c = 0; c < cases; c++ ) {
		const char *prefix = prefixes[c % 4];
		for ( int i = 0; i < 2048; i++ ) buf[i] = (unsigned char)next32();
		printf( "key %d %s\n", c, guid( buf, 2048, prefix, prefix ? (int)strlen( prefix ) : 0 ) );
	}
	printf( "done\n" );
	return 0;
}
