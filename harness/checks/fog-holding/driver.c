/* Fog holding: which fog volume a sprite, an MD3/MDR/IQM frame or a polygon is in, the C of
   renderergl2 (IDT3_C_FOGNUM) against the product's, which asks rust/render (idt3_rs_fog_holding_*).
   check.py cuts R_SpriteFogNum (tr_main.c), R_ComputeFogNum (tr_mesh.c), R_MDRComputeFogNum
   (tr_animation.c), R_ComputeIQMFogNum (tr_model_iqm.c) and RE_AddPolyToScene (tr_scene.c) out twice
   into holding.inc (c_ with IDT3_C_FOGNUM, rust_ without).

   argv: fault cases. Prints differences, counts and "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
glconfig_t	glConfig;
backEndData_t	*backEndData;
int	max_polys = 1 << 30, max_polyverts = 1 << 30;
int	r_numpolys, r_numpolyverts;
int	hostFault;

static void Nothing( int level, const char *fmt, ... ) { (void)level; (void)fmt; }

#include "holding.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
/* coarse steps, so that touching sides (equal values) happen often */
static float coarse( float a, float b ) { return a + ( b - a ) * ( next32() % 17 ) / 16.0f; }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f };
	return v[ next32() % 8 ];
}
static float value( int k ) { return k ? coarse( -64, 64 ) : range( -64, 64 ); }

#define MOST_FOGS 7
static world_t	world;
static fog_t	fogs[ MOST_FOGS + 1 ];
static srfPoly_t	polys[ 4 ];
static polyVert_t	polyVerts[ 64 ];
static backEndData_t	data;

static void MakeWorld( int k ) {
	int i, j;
	memset( fogs, 0x5a, sizeof( fogs ) );
	world.fogs = fogs;
	world.numfogs = 1 + next32() % MOST_FOGS;
	for ( i = 1; i < world.numfogs; i++ ) {
		for ( j = 0; j < 3; j++ ) {
			float a = value( k ), b = value( k );
			fogs[i].bounds[0][j] = a < b ? a : b;
			fogs[i].bounds[1][j] = a < b ? b : a;
		}
	}
	tr.world = &world;
}

static int odds;
static void Spoil( float *f, int n ) {
	if ( next32() % 24 == 0 ) { f[ next32() % n ] = odd(); odds++; }
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, inside = 0;
	static byte mdr[ 4096 ];
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	ri.Printf = Nothing;
	data.polys = polys;
	data.polyVerts = polyVerts;
	backEndData = &data;
	tr.registered = qtrue;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		int a, b, kind = k % 5;
		trRefEntity_t ent;
		memset( &ent, 0, sizeof( ent ) );
		MakeWorld( ( k >> 3 ) & 1 );
		tr.refdef.rdflags = ( k >> 4 ) % 16 == 0 ? RDF_NOWORLDMODEL : 0;
		for ( i = 0; i < 3; i++ ) ent.e.origin[i] = value( ( k >> 5 ) & 1 );
		Spoil( ent.e.origin, 3 );
		switch ( kind ) {
		case 0: {	/* sprite */
			ent.e.radius = coarse( 0, 32 );
			Spoil( &ent.e.radius, 1 );
			ent.e.renderfx = ( k >> 8 ) % 16 == 0 ? RF_CROSSHAIR : 0;
			a = c_R_SpriteFogNum( &ent );
			b = rust_R_SpriteFogNum( &ent );
			break;
		}
		case 1: {	/* MD3 */
			mdvFrame_t frames[2];
			mdvModel_t model;
			memset( frames, 0, sizeof( frames ) );
			model.frames = frames;
			ent.e.frame = ( k >> 8 ) & 1;
			for ( i = 0; i < 3; i++ ) frames[ ent.e.frame ].localOrigin[i] = value( 1 ) / 4;
			frames[ ent.e.frame ].radius = coarse( 0, 32 );
			Spoil( frames[ ent.e.frame ].localOrigin, 3 );
			Spoil( &frames[ ent.e.frame ].radius, 1 );
			a = c_R_ComputeFogNum( &model, &ent );
			b = rust_R_ComputeFogNum( &model, &ent );
			break;
		}
		case 2: {	/* MDR */
			mdrHeader_t *header = (mdrHeader_t *)mdr;
			mdrFrame_t *frame;
			int frameSize;
			memset( mdr, 0, sizeof( mdr ) );
			header->numBones = 1 + next32() % 4;
			header->ofsFrames = sizeof( *header );
			frameSize = (size_t)( &((mdrFrame_t *)0)->bones[ header->numBones ] );
			ent.e.frame = next32() % 3;
			frame = (mdrFrame_t *)( mdr + header->ofsFrames + frameSize * ent.e.frame );
			for ( i = 0; i < 3; i++ ) frame->localOrigin[i] = value( 1 ) / 4;
			frame->radius = coarse( 0, 32 );
			Spoil( frame->localOrigin, 3 );
			Spoil( &frame->radius, 1 );
			a = c_R_MDRComputeFogNum( header, &ent );
			b = rust_R_MDRComputeFogNum( header, &ent );
			break;
		}
		case 3: {	/* IQM: its frame bounds, or none (the default box) */
			float bounds[12];
			iqmData_t iqm;
			memset( &iqm, 0, sizeof( iqm ) );
			ent.e.frame = ( k >> 8 ) & 1;
			for ( i = 0; i < 3; i++ ) {
				float p = value( 1 ) / 2, q = value( 0 ) / 2;
				bounds[ ent.e.frame * 6 + i ] = p < q ? p : q;
				bounds[ ent.e.frame * 6 + 3 + i ] = p < q ? q : p;
			}
			Spoil( bounds + ent.e.frame * 6, 6 );
			iqm.bounds = ( k >> 9 ) % 8 ? bounds : NULL;
			a = c_R_ComputeIQMFogNum( &iqm, &ent );
			b = rust_R_ComputeIQMFogNum( &iqm, &ent );
			break;
		}
		default: {	/* polygons: one to three at a time, 1 to 8 corners */
			polyVert_t verts[ 24 ];
			int n = 1 + next32() % 8, count = 1 + next32() % 3, p;
			memset( verts, 0, sizeof( verts ) );
			for ( i = 0; i < n * count; i++ ) {
				int j;
				for ( j = 0; j < 3; j++ ) verts[i].xyz[j] = value( ( k >> 5 ) & 1 );
				Spoil( verts[i].xyz, 3 );
			}
			if ( ( k >> 8 ) % 32 == 0 ) tr.world = NULL;
			a = b = 0;
			memset( polys, 0x33, sizeof( polys ) );
			r_numpolys = r_numpolyverts = 0;
			c_RE_AddPolyToScene( 1, n, verts, count );
			for ( p = 0; p < count; p++ ) a = a * 8 + polys[p].fogIndex;
			memset( polys, 0x44, sizeof( polys ) );
			r_numpolys = r_numpolyverts = 0;
			rust_RE_AddPolyToScene( 1, n, verts, count );
			for ( p = 0; p < count; p++ ) b = b * 8 + polys[p].fogIndex;
			break;
		}
		}
		if ( a ) inside++;
		if ( a != b && ++differences <= 10 )
			printf( "case %d (kind %d, %d fogs) differs: %d against %d\n", c, kind, world.numfogs, a, b );
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "inside a fog: %d\n", inside );
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
