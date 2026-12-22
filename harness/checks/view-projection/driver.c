/* View projection: the C R_SetupProjection / R_SetupProjectionZ of renderergl2/tr_main.c against the
   product's, which ask rust/render (idt3_rs_projection_sides, idt3_rs_projection_depth). check.py cuts both
   texts out of tr_main.c and tr_projection_rust.c into projection.inc (renamed c_* and rust_*). The matrices
   (16 floats, entries the functions do not write keep a marker) and the arguments handed on to
   R_SetupFrustum are compared bit for bit (all not-a-numbers count as equal).

   argv: fault cases. Prints differences, what was seen, and "done". */
#include "qcommon/q_shared.h"
#include <stdio.h>
#include <stdlib.h>

#define SGN(x) (((x) >= 0) ? !!(x) : -1)
#define DotProduct4(a,b)        ((a)[0]*(b)[0] + (a)[1]*(b)[1] + (a)[2]*(b)[2] + (a)[3]*(b)[3])
#define VectorScale4(a,b,c)     ((c)[0]=(a)[0]*(b),(c)[1]=(a)[1]*(b),(c)[2]=(a)[2]*(b),(c)[3]=(a)[3]*(b))
typedef enum { STEREO_CENTER, STEREO_LEFT, STEREO_RIGHT } stereoFrame_t;
typedef struct {
	struct { vec3_t origin; vec3_t axis[3]; } or;
	cplane_t portalPlane;
	qboolean isPortal;
	stereoFrame_t stereoFrame;
	float fovX, fovY, zFar;
	float projectionMatrix[16];
} viewParms_t;

int	hostFault;
cvar_t stereoCvar, znearCvar, *r_stereoSeparation = &stereoCvar, *r_znear = &znearCvar;

static float frustumArgs[8];
static int frustumCalls;
void R_SetupFrustum( viewParms_t *dest, float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep ) {
	float a[8] = { xmin, xmax, ymax, zProj, zFar, stereoSep, 0, 0 };
	memcpy( frustumArgs, a, sizeof( a ) );
	frustumCalls++;
}

#include "projection.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f, 1e-20f };
	return v[ next32() % 9 ];
}

static int same( const void *a, const void *b, int n ) {
	const float *x = a, *y = b;
	int i;
	for ( i = 0; i < n; i++ ) {
		unsigned p, q;
		memcpy( &p, x + i, 4 ); memcpy( &q, y + i, 4 );
		if ( p != q && !( x[i] != x[i] && y[i] != y[i] ) ) return 0;
	}
	return 1;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, j, differences = 0, mono = 0, stereo = 0, portal = 0, plain = 0, frustum = 0, notNumber = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		viewParms_t a, b;
		float zProj = range( 0.5f, 8 ), zFar = range( 100, 20000 );
		float sep = ( k & 2 ) ? range( -2, 2 ) : 0;
		int computeFrustum = k & 1, ok;
		float frustumA[8], frustumB[8];

		memset( &a, 0x5a, sizeof( a ) );
		a.fovX = range( 20, 150 ); a.fovY = range( 20, 150 );
		a.stereoFrame = next32() % 3;
		a.isPortal = ( k & 4 ) != 0;
		a.zFar = zFar;
		for ( i = 0; i < 3; i++ ) a.or.origin[i] = range( -4000, 4000 );
		for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = range( -1, 1 );
		if ( k & 8 ) AnglesToAxis( (vec3_t){ range( -90, 90 ), range( -180, 180 ), range( -180, 180 ) }, a.or.axis );
		for ( i = 0; i < 3; i++ ) a.portalPlane.normal[i] = range( -1, 1 );
		a.portalPlane.dist = range( -4000, 4000 );
		if ( ( k >> 4 ) % 8 == 0 ) a.portalPlane.normal[next32() % 3] = 0;		// zero components: sign 0
		if ( ( k >> 4 ) % 8 == 1 ) a.portalPlane.normal[next32() % 3] = -0.0f;
		stereoCvar.value = sep;
		znearCvar.value = ( k & 16 ) ? 4 : range( 0.5f, 16 );
		if ( ( k >> 9 ) % 40 == 0 ) { float *p = &a.portalPlane.normal[0] + next32() % 4; *p = odd(); }
		if ( ( k >> 9 ) % 40 == 1 ) { float *v[] = { &a.fovX, &a.fovY, &a.zFar, &znearCvar.value, &zProj, &stereoCvar.value }; *v[ next32() % 6 ] = odd(); }
		if ( ( k >> 9 ) % 40 == 2 ) { float *p = &a.or.axis[0][0] + next32() % 9; *p = odd(); }
		b = a;
		// the matrix starts as a marker, and the depth step needs the sides' entries
		for ( i = 0; i < 16; i++ ) a.projectionMatrix[i] = b.projectionMatrix[i] = 1000.0f + i;

		frustumCalls = 0;
		c_SetupProjection( &a, zProj, a.zFar, computeFrustum );
		c_SetupProjectionZ( &a );
		memcpy( frustumA, frustumArgs, sizeof( frustumA ) );
		ok = frustumCalls == computeFrustum;
		frustumCalls = 0;
		rust_SetupProjection( &b, zProj, b.zFar, computeFrustum );
		rust_SetupProjectionZ( &b );
		memcpy( frustumB, frustumArgs, sizeof( frustumB ) );
		ok &= frustumCalls == computeFrustum;

		ok &= same( a.projectionMatrix, b.projectionMatrix, 16 );
		if ( computeFrustum ) ok &= same( frustumA, frustumB, 8 );
		if ( !ok && ++differences <= 10 ) printf( "case %d: projection differs\n", c );

		if ( sep != 0 && a.stereoFrame != STEREO_CENTER ) stereo++; else mono++;
		if ( a.isPortal ) portal++; else plain++;
		if ( computeFrustum ) frustum++;
		if ( a.projectionMatrix[10] != a.projectionMatrix[10] ) notNumber++;
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "seen: mono, stereo, portal, plain, frustum, not a number: %d %d %d %d %d %d\n",
		mono, stereo, portal, plain, frustum, notNumber );
	printf( "done\n" );
	return 0;
}
