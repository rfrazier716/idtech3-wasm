/* Model level of detail: the C R_ComputeLOD/ProjectRadius of renderergl2/tr_mesh.c
   against the product's R_ComputeLOD, which asks rust/render (idt3_rs_model_detail).
   check.py cuts both texts out of tr_mesh.c into lod.inc (renamed c_ComputeLOD and
   rust_ComputeLOD) and builds this with emcc, so ri.ftol is the Wasm build's lrintf.

   argv: fault cases. Prints differences, a histogram of answers, and "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
cvar_t	*r_lodbias;
cvar_t	*r_lodscale;
int	hostFault;

#include "lod.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f };
	return v[ next32() % 8 ];
}

#define MAX_FRAMES 4
#define MAX_BONES 3

static mdvFrame_t	md3Frames[ MAX_FRAMES ];
static mdvModel_t	md3;
static byte	mdrData[ sizeof( mdrHeader_t ) + MAX_FRAMES * ( sizeof( mdrFrame_t ) + MAX_BONES * sizeof( mdrBone_t ) ) ];
static model_t	model;

static void randomBounds( vec3_t bounds[2] ) {
	int i;
	for ( i = 0; i < 3; i++ ) {
		bounds[0][i] = -range( 0, 64 );
		bounds[1][i] = range( 0, 64 );
	}
	switch ( next32() % 16 ) {
	case 0: VectorClear( bounds[0] ); VectorClear( bounds[1] ); break;		// no size
	case 1: bounds[ next32() % 2 ][ next32() % 3 ] = odd(); break;
	case 2: { vec3_t t; VectorCopy( bounds[0], t ); VectorCopy( bounds[1], bounds[0] ); VectorCopy( t, bounds[1] ); } break;
	case 3: VectorScale( bounds[0], 40, bounds[0] ); VectorScale( bounds[1], 40, bounds[1] ); break;
	}
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, behind = 0, nearPlane = 0, histogram[ 8 ] = { 0 };
	cvar_t scale, bias;
	trRefEntity_t ent;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	ri.ftol = lrintf;
	r_lodscale = &scale;
	r_lodbias = &bias;
	md3.frames = md3Frames;
	md3.numFrames = MAX_FRAMES;
	tr.currentModel = &model;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		mdrHeader_t *mdr = (mdrHeader_t *)mdrData;
		vec3_t lateral, *eye = &tr.viewParms.or.origin, *forward = &tr.viewParms.or.axis[0];
		float *m = tr.viewParms.projectionMatrix, depth;
		int frameSize, a, b;

		Com_Memset( &model, 0, sizeof( model ) );
		Com_Memset( &ent, 0, sizeof( ent ) );
		{
			static const int levels[] = { 0, 1, 2, 2, 3, 3, 3, 2, 3, 4, 5, 8, 3, 2, 3, 3 };
			model.numLods = levels[ k % 16 ];
		}
		ent.e.frame = next32() % MAX_FRAMES;
		if ( ( k >> 4 ) & 1 ) {		// MDR: frames of the file follow the header
			model.type = MOD_MDR;
			model.modelData = mdr;
			mdr->numBones = next32() % ( MAX_BONES + 1 );
			mdr->ofsFrames = sizeof( mdrHeader_t );
			frameSize = (size_t)( &( (mdrFrame_t *)0 )->bones[ mdr->numBones ] );
			for ( i = 0; i < MAX_FRAMES; i++ )
				randomBounds( ( (mdrFrame_t *)( mdrData + mdr->ofsFrames + frameSize * i ) )->bounds );
		} else {
			model.type = MOD_MESH;
			model.mdv[0] = &md3;
			for ( i = 0; i < MAX_FRAMES; i++ ) randomBounds( md3Frames[ i ].bounds );
		}

		scale.value = ( k >> 5 ) % 4 ? 1.0f : ( next32() % 8 ? range( -5, 40 ) : odd() );
		bias.integer = ( k >> 7 ) % 4 ? 0 : ( next32() % 8 ? (int)( next32() % 7 ) - 3 : (int)( next32() % 200001 ) - 100000 );

		for ( i = 0; i < 3; i++ ) ( *eye )[i] = range( -4000, 4000 );
		if ( ( k >> 9 ) % 4 ) {
			for ( i = 0; i < 3; i++ ) ( *forward )[i] = range( -1, 1 );
			VectorNormalize( *forward );
		} else {
			VectorClear( *forward );
			( *forward )[ next32() % 3 ] = next32() % 2 ? 1 : -1;
		}
		Com_Memset( m, 0, 16 * sizeof( float ) );
		if ( ( k >> 11 ) % 16 ) {		// as R_SetupProjection and R_SetupProjectionZ make it
			m[0] = range( 0.5f, 3 );
			m[5] = range( 0.5f, 3 );
			if ( ( k >> 15 ) % 8 == 0 ) { m[8] = range( -0.1f, 0.1f ); m[9] = range( -0.1f, 0.1f ); }
			m[10] = range( -1.01f, -1 );
			m[11] = -1;
			m[14] = range( -10, -1 );
		} else {
			for ( i = 0; i < 16; i++ ) m[i] = range( -3, 3 );
			if ( next32() % 2 ) m[ next32() % 16 ] = odd();
		}

		a = next32() % 8;
		depth = a == 0 ? -range( 0, 2000 ) : ( a == 1 ? 0 : ( a == 2 ? range( 0, 16 ) : range( 0, 1 ) * range( 0, 1 ) * 8000 ) );
		for ( i = 0; i < 3; i++ ) lateral[i] = next32() % 4 ? range( -200, 200 ) : 0;
		if ( a == 1 && next32() % 2 ) VectorClear( lateral );
		for ( i = 0; i < 3; i++ ) ent.e.origin[i] = ( *eye )[i] + ( *forward )[i] * depth + lateral[i];
		if ( ( k >> 18 ) % 64 == 0 ) ent.e.origin[ next32() % 3 ] = odd();

		a = c_ComputeLOD( &ent );
		b = rust_ComputeLOD( &ent );
		if ( DotProduct( *forward, ent.e.origin ) - DotProduct( *forward, *eye ) <= 0 ) behind++;
		if ( a != b ) {
			if ( ++differences <= 10 )
				printf( "case %d: levels %d %s scale %g bias %d: C %d, Rust %d\n", c, model.numLods,
					model.type == MOD_MDR ? "mdr" : "md3", scale.value, bias.integer, a, b );
		} else if ( a >= 0 && a < 8 ) {
			histogram[ a ]++;
		}
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "answers at levels 0, 1, 2, 3+, and behind the eye: %d %d %d %d %d\n", histogram[0], histogram[1], histogram[2],
		cases - differences - histogram[0] - histogram[1] - histogram[2], behind );
	printf( "done\n" );
	(void)nearPlane;
	return 0;
}
