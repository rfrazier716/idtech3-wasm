/* Curved patch grids: the C R_SubdividePatchToGrid, R_GridInsertColumn and R_GridInsertRow of
   renderergl2/tr_curve.c (built without IDT3_RUST_CURVE, renamed c_*), the C reference arm.
   Each case's control points are written bit for bit to the stream drive.rs reads (generation
   here uses cos/sin, so it is not mirrored there), with the stitching line inserted after.
   A hash of every compared field is printed: sides, every vertex, line errors, indexes,
   bounds. Inserted lines are hashed without their light direction (C leaves stack garbage
   there). Every line has to be equal.

   argv: stream cases. Prints each case's hashes, what was seen, and "done". */
#include "tr_local.h"
#include <stdio.h>

int	hostFault;
static void *Malloc( int n ) { return calloc( 1, n ? n : 1 ); }
static void *HunkAlloc( int n, int pref ) { return calloc( 1, n ? n : 1 ); }
refimport_t ri = { Malloc, free, HunkAlloc };
static cvar_t subdivisions;
cvar_t *r_subdivisions = &subdivisions;

void R_VaoPackNormal( int16_t *out, vec3_t v ) {
	out[0] = v[0] * 32767.0f + ( v[0] > 0.0f ? 0.5f : -0.5f );
	out[1] = v[1] * 32767.0f + ( v[1] > 0.0f ? 0.5f : -0.5f );
	out[2] = v[2] * 32767.0f + ( v[2] > 0.0f ? 0.5f : -0.5f );
	out[3] = 0;
}
/* Not under test (tr_main.c); a stand-in that depends on what it is given. */
qboolean R_CalcTangentVectors( srfVert_t *dv[3] ) {
	int i;
	for ( i = 0; i < 3; i++ ) {
		dv[i]->tangent[0] = (int16_t)( dv[0]->xyz[0] * 3 + dv[1]->st[1] * 100 + dv[2]->normal[0] );
		dv[i]->tangent[1] = dv[(i + 1) % 3]->normal[1];
		dv[i]->tangent[2] = (int16_t)( dv[2]->lightmap[0] * 1000 );
		dv[i]->tangent[3] = i;
	}
	return qtrue;
}

void c_SubdividePatchToGrid( srfBspSurface_t *grid, int width, int height, srfVert_t *points );
void c_GridInsertColumn( srfBspSurface_t *grid, int column, int row, vec3_t point, float loderror );
void c_GridInsertRow( srfBspSurface_t *grid, int row, int column, vec3_t point, float loderror );

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }

static unsigned long long hashWord( unsigned long long h, unsigned word ) {
	int i;
	for ( i = 0; i < 4; i++ ) h = ( h ^ ( ( word >> ( i * 8 ) ) & 255 ) ) * 1099511628211ULL;
	return h;
}
static unsigned long long hashFloat( unsigned long long h, float value ) {
	unsigned bits;
	memcpy( &bits, &value, 4 );
	if ( value != value ) bits = 0x7fc00000;	/* all NaNs are one value */
	return hashWord( h, bits );
}
static unsigned long long hashGrid( const srfBspSurface_t *a, int lightdir ) {
	unsigned long long h = 14695981039346656037ULL;
	int i, m;
	h = hashWord( h, a->width ); h = hashWord( h, a->height ); h = hashWord( h, a->numIndexes );
	for ( i = 0; i < a->width * a->height; i++ ) {
		const srfVert_t *v = a->verts + i;
		const float *floats = v->xyz;
		for ( m = 0; m < 7; m++ ) h = hashFloat( h, floats[m] );
		for ( m = 0; m < 4; m++ ) h = hashWord( h, (unsigned short)v->normal[m] );
		for ( m = 0; m < 4; m++ ) h = hashWord( h, (unsigned short)v->tangent[m] );
		for ( m = 0; m < 4; m++ ) h = hashWord( h, v->color[m] );
		if ( lightdir ) for ( m = 0; m < 4; m++ ) h = hashWord( h, (unsigned short)v->lightdir[m] );
	}
	for ( i = 0; i < a->width; i++ ) h = hashFloat( h, a->widthLodError[i] );
	for ( i = 0; i < a->height; i++ ) h = hashFloat( h, a->heightLodError[i] );
	for ( i = 0; i < a->numIndexes; i++ ) h = hashWord( h, a->indexes[i] );
	for ( i = 0; i < 6; i++ ) h = hashFloat( h, a->cullBounds[0][i] );
	for ( i = 0; i < 3; i++ ) h = hashFloat( h, a->cullOrigin[i] );
	h = hashFloat( h, a->cullRadius );
	for ( i = 0; i < 4; i++ ) h = hashFloat( h, a->lodOrigin[i] );
	return h;
}

static unsigned floatBits( float value ) { unsigned bits; memcpy( &bits, &value, 4 ); return bits; }

/* One control point for the stream: 7 floats, then normal, tangent,
   lightdir and colour, each as hex. */
static void writeVert( FILE *stream, const srfVert_t *v ) {
	const float *floats = v->xyz;
	int m;
	fputc( ' ', stream );
	for ( m = 0; m < 7; m++ ) fprintf( stream, "%08x", floatBits( floats[m] ) );
	for ( m = 0; m < 4; m++ ) fprintf( stream, "%04x", (unsigned short)v->normal[m] );
	for ( m = 0; m < 4; m++ ) fprintf( stream, "%04x", (unsigned short)v->tangent[m] );
	for ( m = 0; m < 4; m++ ) fprintf( stream, "%04x", (unsigned short)v->lightdir[m] );
	for ( m = 0; m < 4; m++ ) fprintf( stream, "%04x", v->color[m] );
}

static void freeGrid( srfBspSurface_t *g ) { free( g->verts ); free( g->indexes ); free( g->widthLodError ); free( g->heightLodError ); }

int main( int argc, char **argv ) {
	static srfVert_t points[MAX_PATCH_SIZE * MAX_PATCH_SIZE];
	static const float tolerances[] = { 4, 1, 16, 0.5f, 64, 0.05f };
	int cases = argc > 2 ? atoi( argv[2] ) : 20000;
	int c, i, j, seen[8] = { 0 };
	FILE *stream = fopen( argv[1], "w" );

	if ( !stream ) return 1;
	hostFault = 0;
	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		int width = 3 + 2 * ( next32() % ( k % 4 == 0 ? 15 : 3 ) ), height = 3 + 2 * ( next32() % ( k % 5 == 0 ? 15 : 3 ) );
		float bend = ( k >> 4 ) % 4 == 0 ? 0 : range( 0, 300 ), size = range( 8, 1024 );
		srfBspSurface_t a;
		int kind = ( k >> 12 ) % 6, m;

		subdivisions.value = tolerances[ ( k >> 8 ) % 6 ];
		for ( j = 0; j < height; j++ ) {
			for ( i = 0; i < width; i++ ) {
				srfVert_t *v = &points[j * width + i];
				float u = (float)i / ( width - 1 ), w = (float)j / ( height - 1 );
				switch ( kind ) {
				case 0: /* flat or bent sheet */
					v->xyz[0] = u * size; v->xyz[1] = w * size; v->xyz[2] = ( i & 1 ) * bend + ( j & 1 ) * bend * 0.5f; break;
				case 1: /* cylinder: first and last columns meet */
					v->xyz[0] = cos( u * 2 * M_PI ) * size; v->xyz[1] = sin( u * 2 * M_PI ) * size; v->xyz[2] = w * size;
					if ( i == width - 1 ) { v->xyz[0] = points[j * width].xyz[0]; v->xyz[1] = points[j * width].xyz[1]; }
					break;
				case 2: /* random */
					v->xyz[0] = range( -size, size ); v->xyz[1] = range( -size, size ); v->xyz[2] = range( -size, size ); break;
				case 3: /* points on top of each other */
					v->xyz[0] = floorf( u * 2 ) * size; v->xyz[1] = floorf( w * 2 ) * size; v->xyz[2] = ( i == 1 ) * bend; break;
				case 4: /* grid-snapped bends */
					v->xyz[0] = floorf( range( 0, 8 ) ) * 16 + i * 64; v->xyz[1] = j * 64; v->xyz[2] = floorf( range( 0, 4 ) ) * 32; break;
				default: /* everything in one place */
					v->xyz[0] = v->xyz[1] = v->xyz[2] = 5; break;
				}
				if ( next32() % 400 == 0 ) v->xyz[next32() % 3] = 0.0f / 0.0f;
				v->st[0] = range( -2, 2 ); v->st[1] = range( -2, 2 ); v->lightmap[0] = unit(); v->lightmap[1] = unit();
				for ( m = 0; m < 4; m++ ) {
					v->color[m] = next32(); v->lightdir[m] = next32(); v->normal[m] = next32(); v->tangent[m] = next32();
				}
			}
		}
		fprintf( stream, "in %d %d %d %08x", c, width, height, floatBits( subdivisions.value ) );
		for ( i = 0; i < width * height; i++ ) writeVert( stream, points + i );
		fputc( '\n', stream );
		memset( &a, 0, sizeof( a ) );
		c_SubdividePatchToGrid( &a, width, height, points );
		printf( "%d %016llx ", c, hashGrid( &a, 1 ) );
		seen[0] += a.width == MAX_GRID_SIZE || a.height == MAX_GRID_SIZE;
		seen[1] += a.width < width || a.height < height;
		seen[2] += a.width > width || a.height > height;
		seen[3] += a.height != height && a.width == height;

		/* stitching: insert a line into the grid */
		if ( a.width < MAX_GRID_SIZE && a.height < MAX_GRID_SIZE && a.width > 1 && a.height > 1 ) {
			vec3_t point = { range( -500, 500 ), range( -500, 500 ), range( -500, 500 ) };
			float err = range( 0, 2 );
			int row = next32() % a.height, column = 1 + next32() % ( a.width - 1 );
			if ( k & 1 ) {
				fprintf( stream, "ins 1 %d %d %08x %08x %08x %08x\n", column, row,
					floatBits( point[0] ), floatBits( point[1] ), floatBits( point[2] ), floatBits( err ) );
				c_GridInsertColumn( &a, column, row, point, err ); seen[4]++;
			} else {
				row = 1 + next32() % ( a.height - 1 ); column = next32() % a.width;
				fprintf( stream, "ins 2 %d %d %08x %08x %08x %08x\n", column, row,
					floatBits( point[0] ), floatBits( point[1] ), floatBits( point[2] ), floatBits( err ) );
				c_GridInsertRow( &a, row, column, point, err ); seen[5]++;
			}
			printf( "%016llx\n", hashGrid( &a, 0 ) );
		} else {
			fprintf( stream, "ins 0\n" );
			printf( "-\n" );
		}
		freeGrid( &a );
	}
	fclose( stream );
	printf( "%d cases\n", cases );
	printf( "seen: grid size limit, lines dropped, lines added, laid on side, columns inserted, rows inserted: %d %d %d %d %d %d\n",
		seen[0], seen[1], seen[2], seen[3], seen[4], seen[5] );
	printf( "done\n" );
	return 0;
}
