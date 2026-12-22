// Runs the real LodErrorForVolume and RB_SurfaceGrid of tr_surface.c
// (extracted by check.py into grid_c.inc) on seeded patches, views and
// tolerances, appended to a batch full of stale values, and prints, as bit
// patterns: the input, the allowed error, the batch tail before (one slot past
// the largest possible geometry in every column) and after, and the counts.
#include "stand_in.h"

tess_t tess;
backEndState_t backEnd;
static cvar_t lodCurveError;
cvar_t *r_lodCurveError = &lodCurveError;
int flushes;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * scale;
	if ( ( k & 15 ) == 0 ) v = 0;
	if ( ( k & 15 ) == 1 ) v = -0.0f;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

#include "grid_c.inc"

static void tail( int n, int m ) {
	int v, j;
	int at = tess.numVertexes;
	for ( j = 0; j <= m; j++ ) printf( " %04x", tess.indexes[tess.numIndexes + j] );
	for ( v = at; v <= at + n; v++ ) {
		for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.normal[v][j] );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.tangent[v][j] );
		for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.texCoords[v][j] ) );
		for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.lightCoords[v][j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %04x", tess.color[v][j] );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.lightdir[v][j] );
	}
}

static void stale( int first, int n, int m ) {
	int v, j;
	tess.numVertexes = first;
	tess.numIndexes = next32() % 200;
	for ( j = 0; j <= m; j++ ) tess.indexes[tess.numIndexes + j] = (glIndex_t)next32();
	for ( v = first; v <= first + n; v++ ) {
		for ( j = 0; j < 4; j++ ) tess.xyz[v][j] = pick( 0.01f );
		for ( j = 0; j < 4; j++ ) tess.normal[v][j] = (int16_t)next32();
		for ( j = 0; j < 4; j++ ) tess.tangent[v][j] = (int16_t)next32();
		for ( j = 0; j < 2; j++ ) tess.texCoords[v][j] = pick( 0.01f );
		for ( j = 0; j < 2; j++ ) tess.lightCoords[v][j] = pick( 0.01f );
		for ( j = 0; j < 4; j++ ) tess.color[v][j] = (uint16_t)next32();
		for ( j = 0; j < 4; j++ ) tess.lightdir[v][j] = (int16_t)next32();
	}
}

// An error near the allowed one: below, equal, above, zero, or not a number.
static float error_near( float allowed ) {
	switch ( next32() % 8 ) {
	case 0: return allowed;
	case 1: return 0;
	case 2: return NAN;
	case 3: return allowed * 0.5f;
	case 4: return allowed * 2.0f + 0.01f;
	default: return ( next32() % 100001 ) / 10000.0f;
	}
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 2000;
	static srfVert_t verts[MAX_GRID_SIZE * MAX_GRID_SIZE];
	static float werr[MAX_GRID_SIZE], herr[MAX_GRID_SIZE];
	static shader_t shader;
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	tess.shader = &shader;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int first, i, j, v, w, h, n, m, start;
		float allowed;
		srfBspSurface_t srf;
		memset( &srf, 0, sizeof( srf ) );
		w = 3 + 2 * ( next32() % ( ( k & 0x300 ) ? 8 : 32 ) );
		h = 3 + 2 * ( next32() % ( ( k & 0xc00 ) ? 8 : 32 ) );
		if ( ( k & 0x7000 ) == 0 ) w = 1 + next32() % 3;
		// A patch of one line keeps it twice: room for at least two each way.
		n = ( w < 2 ? 2 : w ) * ( h < 2 ? 2 : h );
		m = 6 * ( ( w < 2 ? 2 : w ) - 1 ) * ( ( h < 2 ? 2 : h ) - 1 );
		if ( ( k & 3 ) == 0 ) first = 65536 - 40 + next32() % 80;
		else if ( ( k & 3 ) == 1 ) first = 0;
		else first = next32() % 4000;
		if ( first + n + 1 > SHADER_MAX_VERTEXES ) first = SHADER_MAX_VERTEXES - n - 1;
		for ( i = 0; i < 3; i++ ) {
			for ( j = 0; j < 3; j++ ) backEnd.or.axis[i][j] = ( k & 16 ) ? ( i == j ) : pick( 0.000002f );
			for ( j = 0; j < 3; j++ ) backEnd.viewParms.or.axis[i][j] = pick( 0.000001f );
			backEnd.or.origin[i] = ( k & 16 ) ? 0 : pick( 0.003f );
			backEnd.viewParms.or.origin[i] = pick( 0.004f );
			srf.lodOrigin[i] = pick( 0.004f );
		}
		srf.lodRadius = ( k & 32 ) ? pick( 0.0005f ) : fabsf( pick( 0.002f ) );
		lodCurveError.value = ( k & 64 ) ? 250.0f : ( k & 128 ) ? -1.0f : pick( 0.001f );
		allowed = LodErrorForVolume( srf.lodOrigin, srf.lodRadius );
		for ( i = 0; i < w; i++ ) werr[i] = error_near( allowed );
		for ( i = 0; i < h; i++ ) herr[i] = error_near( allowed );
		for ( v = 0; v < w * h; v++ ) {
			srfVert_t *p = &verts[v];
			for ( j = 0; j < 3; j++ ) p->xyz[j] = pick( 0.01f );
			for ( j = 0; j < 2; j++ ) p->st[j] = pick( 0.00001f );
			for ( j = 0; j < 2; j++ ) p->lightmap[j] = pick( 0.00001f );
			for ( j = 0; j < 4; j++ ) p->normal[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) p->tangent[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) p->lightdir[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) p->color[j] = (uint16_t)next32();
		}
		srf.width = w; srf.height = h; srf.verts = verts; srf.numVerts = w * h;
		srf.widthLodError = werr; srf.heightLodError = herr;
		srf.dlightBits = next32(); srf.pshadowBits = next32();
		shader.vertexAttribs = ( k & 0x8000 ) ? 0xff : (int)( next32() & 0x1ff );
		stale( first, n, m );
		tess.dlightBits = tess.pshadowBits = 0;
		printf( "g %d %d %d %d %08x", first, w, h, shader.vertexAttribs, bits( lodCurveError.value ) );
		for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.or.axis[i][j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.or.origin[j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.origin[j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.axis[0][j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( srf.lodOrigin[j] ) );
		printf( " %08x %08x", bits( srf.lodRadius ), bits( allowed ) );
		for ( i = 0; i < w; i++ ) printf( " %08x", bits( werr[i] ) );
		for ( i = 0; i < h; i++ ) printf( " %08x", bits( herr[i] ) );
		for ( v = 0; v < w * h; v++ ) {
			srfVert_t *p = &verts[v];
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( p->xyz[j] ) );
			for ( j = 0; j < 2; j++ ) printf( " %08x", bits( p->st[j] ) );
			for ( j = 0; j < 2; j++ ) printf( " %08x", bits( p->lightmap[j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)p->normal[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)p->tangent[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)p->lightdir[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", p->color[j] );
		}
		printf( " :" );
		tail( n, m );
		start = tess.numIndexes;
		RB_SurfaceGrid( &srf );
		if ( flushes || tess.dlightBits != srf.dlightBits || tess.pshadowBits != srf.pshadowBits ) {
			fprintf( stderr, "flushed or lost light bits\n" );
			return 2;
		}
		printf( " = %d %d", tess.numVertexes - first, tess.numIndexes - start );
		tess.numVertexes = first;
		tess.numIndexes = start;
		tail( n, m );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
