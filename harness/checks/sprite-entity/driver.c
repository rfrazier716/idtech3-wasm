// Runs the real RB_SurfaceSprite of tr_surface.c (extracted by check.py into
// sprite_c.inc) on seeded sprite entities and viewers, and prints, as bit
// patterns, each input and the quad it hands to RB_AddQuadStamp.
#include "stand_in.h"

backEndState_t backEnd;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.000001f * scale;
	if ( ( k & 15 ) == 0 ) v = 0;
	if ( ( k & 15 ) == 1 ) v = -0.0f;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

void RB_AddQuadStamp( vec3_t origin, vec3_t left, vec3_t up, float color[4] ) {
	int j;
	printf( " =" );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( origin[j] ) );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( left[j] ) );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( up[j] ) );
	for ( j = 0; j < 4; j++ ) printf( " %08x", bits( color[j] ) );
}

#include "sprite_c.inc"

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static const float turns[] = { 0, -0.0f, 90, 180, -90, 45, 360, 720.5f, 1e6f, -33.3f };
	trRefEntity_t ent;
	int q, a, j;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	backEnd.currentEntity = &ent;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		for ( a = 0; a < 3; a++ )
			for ( j = 0; j < 3; j++ ) backEnd.viewParms.or.axis[a][j] = pick( 1 );
		backEnd.viewParms.isMirror = ( k & 1 ) != 0;
		for ( j = 0; j < 3; j++ ) ent.e.origin[j] = pick( 4000 );
		ent.e.radius = ( k & 6 ) == 0 ? pick( 1 ) : pick( 64 );
		ent.e.rotation = ( k & 8 ) ? turns[next32() % 10] : pick( 400 );
		for ( j = 0; j < 4; j++ ) ent.e.shaderRGBA[j] = (byte)next32();
		printf( "q %d", backEnd.viewParms.isMirror );
		for ( a = 0; a < 3; a++ )
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.axis[a][j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( ent.e.origin[j] ) );
		printf( " %08x %08x", bits( ent.e.radius ), bits( ent.e.rotation ) );
		for ( j = 0; j < 4; j++ ) printf( " %02x", ent.e.shaderRGBA[j] );
		RB_SurfaceSprite();
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
