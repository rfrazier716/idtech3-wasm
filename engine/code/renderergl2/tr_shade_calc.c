/*
===========================================================================
Copyright (C) 1999-2005 Id Software, Inc.

This file is part of Quake III Arena source code.

Quake III Arena source code is free software; you can redistribute it
and/or modify it under the terms of the GNU General Public License as
published by the Free Software Foundation; either version 2 of the License,
or (at your option) any later version.

Quake III Arena source code is distributed in the hope that it will be
useful, but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
GNU General Public License for more details.

You should have received a copy of the GNU General Public License
along with Quake III Arena source code; if not, write to the Free Software
Foundation, Inc., 51 Franklin St, Fifth Floor, Boston, MA  02110-1301  USA
===========================================================================
*/
// tr_shade_calc.c

#include "tr_local.h"

// idtech3-wasm: texture motion (the tcMod matrices below) is answered by
// rust/render through binder/src/motion.rs. The C bodies stay in the #else
// arms as the reference (IDT3_C_MOTION, and the native check build).
#if defined( __wasm__ ) && !defined( IDT3_C_MOTION )
#define IDT3_RUST_MOTION 1
int idt3_rs_texmotion( int kind, const float *params, double time, const float *table, float *out );
enum { IDT3_TM_SCROLL, IDT3_TM_SCALE, IDT3_TM_STRETCH, IDT3_TM_TRANSFORM, IDT3_TM_ROTATE };
#endif

// idtech3-wasm: the value of a waveform (EvalWaveForm, its clamped alpha form and
// the color glow) is answered by rust/render through binder/src/motion.rs. The C
// bodies stay in the #else arms as the reference (IDT3_C_WAVE, native check).
#if defined( __wasm__ ) && !defined( IDT3_C_WAVE )
#define IDT3_RUST_WAVE 1
float idt3_rs_wave( int kind, const float *params, double time, const float *table, float identityLight );
enum { IDT3_WV_VALUE, IDT3_WV_ALPHA, IDT3_WV_GLOW };
#endif

// idtech3-wasm: the per-vertex push of deformVertexes wave, bulge and move is
// answered by rust/render through binder/src/deform.rs. The C bodies stay in
// the #else arms as the reference (IDT3_C_DEFORM, and the native check build).
#if defined( __wasm__ ) && !defined( IDT3_C_DEFORM )
#define IDT3_RUST_DEFORM 1
int idt3_rs_deform( int kind, const float *params, double shaderTime, int sceneMs, const float *table,
	int count, float *xyz, const int16_t *normal, const float *st );
enum { IDT3_DF_WAVE, IDT3_DF_BULGE, IDT3_DF_MOVE };

static void DeformPush( int kind, const deformStage_t *ds, const float *table )
{
	float p[12] = { ds->deformationWave.base, ds->deformationWave.amplitude, ds->deformationWave.phase,
		ds->deformationWave.frequency, ds->deformationSpread, ds->bulgeWidth, ds->bulgeHeight, ds->bulgeSpeed,
		ds->moveVector[0], ds->moveVector[1], ds->moveVector[2], 0 };
	idt3_rs_deform( kind, p, tess.shaderTime, backEnd.refdef.time, table, tess.numVertexes,
		( float * ) tess.xyz, tess.normal[0], ( const float * ) tess.texCoords[0] );
}
#endif

// idtech3-wasm: deformVertexes normal (normals wobbled by the noise field, then
// renormalized and repacked) is answered by rust/render through
// binder/src/deform.rs. The C body stays below the early return as the
// reference (IDT3_C_NORMALS, and the native check build).
#if defined( __wasm__ ) && !defined( IDT3_C_NORMALS ) && !defined( IDT3_C_NOISE )
#define IDT3_RUST_NORMALS 1
typedef struct idt3_noise_s idt3_noise_t;
const idt3_noise_t *R_NoiseField( void );
void idt3_rs_deform_normals( const idt3_noise_t *field, float amplitude, float frequency, double shaderTime,
	int count, const float *xyz, int16_t *normal );
#endif

// idtech3-wasm: sprite deforms (autosprite: quads rebuilt facing the viewer;
// autosprite2: quads pivoted about their long axis) are answered by rust/render
// through binder/src/sprite.rs. C keeps the warnings and the quad stamping; the
// C bodies stay below the early returns as the reference (IDT3_C_SPRITE, and
// the native check build). Counts are rounded up to whole quads, as the C loops
// read the stale vertices of a trailing partial quad.
#if defined( __wasm__ ) && !defined( IDT3_C_SPRITE )
#define IDT3_RUST_SPRITE 1
int idt3_rs_autosprite( const float *view, const float *entity, int mirrored, const float *stretched,
	int count, const float *xyz, float *out );
void idt3_rs_autosprite2( const float *view, const float *entity, int count, float *xyz, const glIndex_t *indexes );
#endif

// idtech3-wasm: deformVertexes text0-7 (the row of characters a sign becomes:
// where each character goes and its cell of the character sheet) is answered
// by rust/render (render::Lettering, binder/src/lettering.rs). C keeps the
// normal unpack and stamps the glyphs into the batch; the C layout below the
// early return is the reference (IDT3_C_LETTERING, and the native check build).
#if defined( __wasm__ ) && !defined( IDT3_C_LETTERING )
#define IDT3_RUST_LETTERING 1
typedef struct {
	vec3_t centre, left, up;
	float st[4];
} idt3_glyph_t;
int idt3_rs_lettering( const float *xyz, const float *normal, const char *text, int length,
	idt3_glyph_t *out, int max );
#endif

#define	WAVEVALUE( table, base, amplitude, phase, freq )  ((base) + table[ ( (int64_t) ( ( (phase) + tess.shaderTime * (freq) ) * FUNCTABLE_SIZE ) ) & FUNCTABLE_MASK ] * (amplitude))

static float *TableForFunc( genFunc_t func ) 
{
	switch ( func )
	{
	case GF_SIN:
		return tr.sinTable;
	case GF_TRIANGLE:
		return tr.triangleTable;
	case GF_SQUARE:
		return tr.squareTable;
	case GF_SAWTOOTH:
		return tr.sawToothTable;
	case GF_INVERSE_SAWTOOTH:
		return tr.inverseSawToothTable;
	case GF_NONE:
	default:
		break;
	}

	ri.Error( ERR_DROP, "TableForFunc called with invalid function '%d' in shader '%s'", func, tess.shader->name );
	return NULL;
}

/*
** EvalWaveForm
**
** Evaluates a given waveForm_t, referencing backEnd.refdef.time directly
*/
static float EvalWaveForm( const waveForm_t *wf ) 
{
	float	*table;

	table = TableForFunc( wf->func );

#ifdef IDT3_RUST_WAVE
	return idt3_rs_wave( IDT3_WV_VALUE, &wf->base, tess.shaderTime, table, 1.0f );
#else
	return WAVEVALUE( table, wf->base, wf->amplitude, wf->phase, wf->frequency );
#endif
}

static float EvalWaveFormClamped( const waveForm_t *wf )
{
#ifdef IDT3_RUST_WAVE
	return idt3_rs_wave( IDT3_WV_ALPHA, &wf->base, tess.shaderTime, TableForFunc( wf->func ), 1.0f );
#else
	float glow  = EvalWaveForm( wf );

	if ( glow < 0 )
	{
		return 0;
	}

	if ( glow > 1 )
	{
		return 1;
	}

	return glow;
#endif
}

/*
** RB_CalcStretchTexMatrix
*/
void RB_CalcStretchTexMatrix( const waveForm_t *wf, float *matrix )
{
#ifdef IDT3_RUST_MOTION
	float params[6];
	float *table = TableForFunc( wf->func );

	params[0] = wf->base; params[1] = wf->amplitude; params[2] = wf->phase; params[3] = wf->frequency;
	params[4] = params[5] = 0;
	idt3_rs_texmotion( IDT3_TM_STRETCH, params, tess.shaderTime, table, matrix );
#else
	float p;

	p = 1.0f / EvalWaveForm( wf );

	matrix[0] = p; matrix[2] = 0; matrix[4] = 0.5f - 0.5f * p;
	matrix[1] = 0; matrix[3] = p; matrix[5] = 0.5f - 0.5f * p;
#endif
}

/*
====================================================================

DEFORMATIONS

====================================================================
*/

/*
========================
RB_CalcDeformVertexes

========================
*/
void RB_CalcDeformVertexes( deformStage_t *ds )
{
#ifdef IDT3_RUST_DEFORM // idtech3-wasm: rust/render moves the vertices
	DeformPush( IDT3_DF_WAVE, ds, TableForFunc( ds->deformationWave.func ) );
	return;
#endif

	int i;
	vec3_t	offset;
	float	scale;
	float	*xyz = ( float * ) tess.xyz;
	int16_t	*normal = tess.normal[0];
	float	*table;

	if ( ds->deformationWave.frequency == 0 )
	{
		scale = EvalWaveForm( &ds->deformationWave );

		for ( i = 0; i < tess.numVertexes; i++, xyz += 4, normal += 4 )
		{
			R_VaoUnpackNormal(offset, normal);
			
			xyz[0] += offset[0] * scale;
			xyz[1] += offset[1] * scale;
			xyz[2] += offset[2] * scale;
		}
	}
	else
	{
		table = TableForFunc( ds->deformationWave.func );

		for ( i = 0; i < tess.numVertexes; i++, xyz += 4, normal += 4 )
		{
			float off = ( xyz[0] + xyz[1] + xyz[2] ) * ds->deformationSpread;

			scale = WAVEVALUE( table, ds->deformationWave.base, 
				ds->deformationWave.amplitude,
				ds->deformationWave.phase + off,
				ds->deformationWave.frequency );

			R_VaoUnpackNormal(offset, normal);

			xyz[0] += offset[0] * scale;
			xyz[1] += offset[1] * scale;
			xyz[2] += offset[2] * scale;
		}
	}
}

/*
=========================
RB_CalcDeformNormals

Wiggle the normals for wavy environment mapping
=========================
*/
void RB_CalcDeformNormals( deformStage_t *ds ) {
#ifdef IDT3_RUST_NORMALS // idtech3-wasm: rust/render wobbles the normals
	idt3_rs_deform_normals( R_NoiseField(), ds->deformationWave.amplitude, ds->deformationWave.frequency,
		tess.shaderTime, tess.numVertexes, ( const float * ) tess.xyz, tess.normal[0] );
	return;
#endif
	int i;
	float	scale;
	float	*xyz = ( float * ) tess.xyz;
	int16_t *normal = tess.normal[0];

	for ( i = 0; i < tess.numVertexes; i++, xyz += 4, normal += 4 ) {
		vec3_t fNormal;

		R_VaoUnpackNormal(fNormal, normal);

		scale = 0.98f;
		scale = R_NoiseGet4f( xyz[0] * scale, xyz[1] * scale, xyz[2] * scale,
			tess.shaderTime * ds->deformationWave.frequency );
		fNormal[ 0 ] += ds->deformationWave.amplitude * scale;

		scale = 0.98f;
		scale = R_NoiseGet4f( 100 + xyz[0] * scale, xyz[1] * scale, xyz[2] * scale,
			tess.shaderTime * ds->deformationWave.frequency );
		fNormal[ 1 ] += ds->deformationWave.amplitude * scale;

		scale = 0.98f;
		scale = R_NoiseGet4f( 200 + xyz[0] * scale, xyz[1] * scale, xyz[2] * scale,
			tess.shaderTime * ds->deformationWave.frequency );
		fNormal[ 2 ] += ds->deformationWave.amplitude * scale;

		VectorNormalizeFast( fNormal );

		R_VaoPackNormal(normal, fNormal);
	}
}

/*
========================
RB_CalcBulgeVertexes

========================
*/
void RB_CalcBulgeVertexes( deformStage_t *ds ) {
#ifdef IDT3_RUST_DEFORM // idtech3-wasm: rust/render moves the vertices
	DeformPush( IDT3_DF_BULGE, ds, tr.sinTable );
	return;
#endif

	int i;
	const float *st = ( const float * ) tess.texCoords[0];
	float		*xyz = ( float * ) tess.xyz;
	int16_t	*normal = tess.normal[0];
	double		now;

	now = backEnd.refdef.time * 0.001 * ds->bulgeSpeed;

	for ( i = 0; i < tess.numVertexes; i++, xyz += 4, st += 2, normal += 4 ) {
		int64_t off;
		float scale;
		vec3_t fNormal;

		R_VaoUnpackNormal(fNormal, normal);

		off = (float)( FUNCTABLE_SIZE / (M_PI*2) ) * ( st[0] * ds->bulgeWidth + now );

		scale = tr.sinTable[ off & FUNCTABLE_MASK ] * ds->bulgeHeight;
			
		xyz[0] += fNormal[0] * scale;
		xyz[1] += fNormal[1] * scale;
		xyz[2] += fNormal[2] * scale;
	}
}


/*
======================
RB_CalcMoveVertexes

A deformation that can move an entire surface along a wave path
======================
*/
void RB_CalcMoveVertexes( deformStage_t *ds ) {
#ifdef IDT3_RUST_DEFORM // idtech3-wasm: rust/render moves the vertices
	DeformPush( IDT3_DF_MOVE, ds, TableForFunc( ds->deformationWave.func ) );
	return;
#endif

	int			i;
	float		*xyz;
	float		*table;
	float		scale;
	vec3_t		offset;

	table = TableForFunc( ds->deformationWave.func );

	scale = WAVEVALUE( table, ds->deformationWave.base, 
		ds->deformationWave.amplitude,
		ds->deformationWave.phase,
		ds->deformationWave.frequency );

	VectorScale( ds->moveVector, scale, offset );

	xyz = ( float * ) tess.xyz;
	for ( i = 0; i < tess.numVertexes; i++, xyz += 4 ) {
		VectorAdd( xyz, offset, xyz );
	}
}


/*
=============
DeformText

Change a polygon into a bunch of text polygons
=============
*/
void DeformText( const char *text ) {
	int		i;
	vec3_t	origin, width, height;
	int		len;
	int		ch;
	float	color[4];
	float	bottom, top;
	vec3_t	mid;
	vec3_t fNormal;

	height[0] = 0;
	height[1] = 0;
	height[2] = -1;

	R_VaoUnpackNormal(fNormal, tess.normal[0]);
#ifdef IDT3_RUST_LETTERING // idtech3-wasm: rust/render lays out the characters
	{
		// A scene text is at most MAX_RENDER_STRING_LENGTH bytes; one that is
		// not terminated runs on into the next, as strlen does in C.
		static idt3_glyph_t glyphs[MAX_RENDER_STRINGS * MAX_RENDER_STRING_LENGTH];
		int count = idt3_rs_lettering( tess.xyz[0], fNormal, text, strlen( text ), glyphs, ARRAY_LEN( glyphs ) );

		tess.numIndexes = 0;
		tess.numVertexes = 0;
		tess.firstIndex = 0;
		color[0] = color[1] = color[2] = color[3] = 1.0f;
		for ( i = 0 ; i < count ; i++ ) {
			RB_AddQuadStampExt( glyphs[i].centre, glyphs[i].left, glyphs[i].up, color,
				glyphs[i].st[0], glyphs[i].st[1], glyphs[i].st[2], glyphs[i].st[3] );
		}
		return;
	}
#endif
	CrossProduct( fNormal, height, width );

	// find the midpoint of the box
	VectorClear( mid );
	bottom = 999999;
	top = -999999;
	for ( i = 0 ; i < 4 ; i++ ) {
		VectorAdd( tess.xyz[i], mid, mid );
		if ( tess.xyz[i][2] < bottom ) {
			bottom = tess.xyz[i][2];
		}
		if ( tess.xyz[i][2] > top ) {
			top = tess.xyz[i][2];
		}
	}
	VectorScale( mid, 0.25f, origin );

	// determine the individual character size
	height[0] = 0;
	height[1] = 0;
	height[2] = ( top - bottom ) * 0.5f;

	VectorScale( width, height[2] * -0.75f, width );

	// determine the starting position
	len = strlen( text );
	VectorMA( origin, (len-1), width, origin );

	// clear the shader indexes
	tess.numIndexes = 0;
	tess.numVertexes = 0;
	tess.firstIndex = 0;

	color[0] = color[1] = color[2] = color[3] = 1.0f;

	// draw each character
	for ( i = 0 ; i < len ; i++ ) {
		ch = text[i];
		ch &= 255;

		if ( ch != ' ' ) {
			int		row, col;
			float	frow, fcol, size;

			row = ch>>4;
			col = ch&15;

			frow = row*0.0625f;
			fcol = col*0.0625f;
			size = 0.0625f;

			RB_AddQuadStampExt( origin, width, height, color, fcol, frow, fcol + size, frow + size );
		}
		VectorMA( origin, -2, width, origin );
	}
}

/*
==================
GlobalVectorToLocal
==================
*/
static void GlobalVectorToLocal( const vec3_t in, vec3_t out ) {
	out[0] = DotProduct( in, backEnd.or.axis[0] );
	out[1] = DotProduct( in, backEnd.or.axis[1] );
	out[2] = DotProduct( in, backEnd.or.axis[2] );
}

/*
=====================
AutospriteDeform

Assuming all the triangles for this shader are independent
quads, rebuild them as forward facing sprites
=====================
*/
static void AutospriteDeform( void ) {
	int		i;
	int		oldVerts;
	float	*xyz;
	vec3_t	mid, delta;
	float	radius;
	vec3_t	left, up;
	vec3_t	leftDir, upDir;

	if ( tess.numVertexes & 3 ) {
		ri.Printf( PRINT_WARNING, "Autosprite shader %s had odd vertex count\n", tess.shader->name );
	}
	if ( tess.numIndexes != ( tess.numVertexes >> 2 ) * 6 ) {
		ri.Printf( PRINT_WARNING, "Autosprite shader %s had odd index count\n", tess.shader->name );
	}

	oldVerts = tess.numVertexes;
	tess.numVertexes = 0;
	tess.numIndexes = 0;
	tess.firstIndex = 0;

#ifdef IDT3_RUST_SPRITE // idtech3-wasm: rust/render turns the quads
	{
		static float frames[SHADER_MAX_VERTEXES / 4][9];
		int quads = idt3_rs_autosprite( backEnd.viewParms.or.axis[0],
			backEnd.currentEntity != &tr.worldEntity ? backEnd.or.axis[0] : NULL, backEnd.viewParms.isMirror,
			backEnd.currentEntity->e.nonNormalizedAxes ? backEnd.currentEntity->e.axis[0] : NULL,
			( oldVerts + 3 ) & ~3, tess.xyz[0], frames[0] );
		for ( i = 0; i < quads; i++ ) {
			vec4_t color;
			VectorScale4( tess.color[i * 4], 1.0f / 65535.0f, color );
			RB_AddQuadStamp( frames[i], frames[i] + 3, frames[i] + 6, color );
		}
		return;
	}
#endif

	if ( backEnd.currentEntity != &tr.worldEntity ) {
		GlobalVectorToLocal( backEnd.viewParms.or.axis[1], leftDir );
		GlobalVectorToLocal( backEnd.viewParms.or.axis[2], upDir );
	} else {
		VectorCopy( backEnd.viewParms.or.axis[1], leftDir );
		VectorCopy( backEnd.viewParms.or.axis[2], upDir );
	}

	for ( i = 0 ; i < oldVerts ; i+=4 ) {
		vec4_t color;
		// find the midpoint
		xyz = tess.xyz[i];

		mid[0] = 0.25f * (xyz[0] + xyz[4] + xyz[8] + xyz[12]);
		mid[1] = 0.25f * (xyz[1] + xyz[5] + xyz[9] + xyz[13]);
		mid[2] = 0.25f * (xyz[2] + xyz[6] + xyz[10] + xyz[14]);

		VectorSubtract( xyz, mid, delta );
		radius = VectorLength( delta ) * 0.707f;		// / sqrt(2)

		VectorScale( leftDir, radius, left );
		VectorScale( upDir, radius, up );

		if ( backEnd.viewParms.isMirror ) {
			VectorSubtract( vec3_origin, left, left );
		}

	  // compensate for scale in the axes if necessary
  	if ( backEnd.currentEntity->e.nonNormalizedAxes ) {
      float axisLength;
		  axisLength = VectorLength( backEnd.currentEntity->e.axis[0] );
  		if ( !axisLength ) {
	  		axisLength = 0;
  		} else {
	  		axisLength = 1.0f / axisLength;
  		}
      VectorScale(left, axisLength, left);
      VectorScale(up, axisLength, up);
    }

		VectorScale4(tess.color[i], 1.0f / 65535.0f, color);
		RB_AddQuadStamp( mid, left, up, color );
	}
}


/*
=====================
Autosprite2Deform

Autosprite2 will pivot a rectangular quad along the center of its long axis
=====================
*/
int edgeVerts[6][2] = {
	{ 0, 1 },
	{ 0, 2 },
	{ 0, 3 },
	{ 1, 2 },
	{ 1, 3 },
	{ 2, 3 }
};

static void Autosprite2Deform( void ) {
	int		i, j, k;
	int		indexes;
	float	*xyz;
	vec3_t	forward;

	if ( tess.numVertexes & 3 ) {
		ri.Printf( PRINT_WARNING, "Autosprite2 shader %s had odd vertex count\n", tess.shader->name );
	}
	if ( tess.numIndexes != ( tess.numVertexes >> 2 ) * 6 ) {
		ri.Printf( PRINT_WARNING, "Autosprite2 shader %s had odd index count\n", tess.shader->name );
	}

#ifdef IDT3_RUST_SPRITE // idtech3-wasm: rust/render pivots the quads
	idt3_rs_autosprite2( backEnd.viewParms.or.axis[0],
		backEnd.currentEntity != &tr.worldEntity ? backEnd.or.axis[0] : NULL,
		( tess.numVertexes + 3 ) & ~3, tess.xyz[0], tess.indexes );
	return;
#endif

	if ( backEnd.currentEntity != &tr.worldEntity ) {
		GlobalVectorToLocal( backEnd.viewParms.or.axis[0], forward );
	} else {
		VectorCopy( backEnd.viewParms.or.axis[0], forward );
	}

	// this is a lot of work for two triangles...
	// we could precalculate a lot of it is an issue, but it would mess up
	// the shader abstraction
	for ( i = 0, indexes = 0 ; i < tess.numVertexes ; i+=4, indexes+=6 ) {
		float	lengths[2];
		int		nums[2];
		vec3_t	mid[2];
		vec3_t	major, minor;
		float	*v1, *v2;

		// find the midpoint
		xyz = tess.xyz[i];

		// identify the two shortest edges
		nums[0] = nums[1] = 0;
		lengths[0] = lengths[1] = 999999;

		for ( j = 0 ; j < 6 ; j++ ) {
			float	l;
			vec3_t	temp;

			v1 = xyz + 4 * edgeVerts[j][0];
			v2 = xyz + 4 * edgeVerts[j][1];

			VectorSubtract( v1, v2, temp );
			
			l = DotProduct( temp, temp );
			if ( l < lengths[0] ) {
				nums[1] = nums[0];
				lengths[1] = lengths[0];
				nums[0] = j;
				lengths[0] = l;
			} else if ( l < lengths[1] ) {
				nums[1] = j;
				lengths[1] = l;
			}
		}

		for ( j = 0 ; j < 2 ; j++ ) {
			v1 = xyz + 4 * edgeVerts[nums[j]][0];
			v2 = xyz + 4 * edgeVerts[nums[j]][1];

			mid[j][0] = 0.5f * (v1[0] + v2[0]);
			mid[j][1] = 0.5f * (v1[1] + v2[1]);
			mid[j][2] = 0.5f * (v1[2] + v2[2]);
		}

		// find the vector of the major axis
		VectorSubtract( mid[1], mid[0], major );

		// cross this with the view direction to get minor axis
		CrossProduct( major, forward, minor );
		VectorNormalize( minor );
		
		// re-project the points
		for ( j = 0 ; j < 2 ; j++ ) {
			float	l;

			v1 = xyz + 4 * edgeVerts[nums[j]][0];
			v2 = xyz + 4 * edgeVerts[nums[j]][1];

			l = 0.5 * sqrt( lengths[j] );
			
			// we need to see which direction this edge
			// is used to determine direction of projection
			for ( k = 0 ; k < 5 ; k++ ) {
				if ( tess.indexes[ indexes + k ] == i + edgeVerts[nums[j]][0]
					&& tess.indexes[ indexes + k + 1 ] == i + edgeVerts[nums[j]][1] ) {
					break;
				}
			}

			if ( k == 5 ) {
				VectorMA( mid[j], l, minor, v1 );
				VectorMA( mid[j], -l, minor, v2 );
			} else {
				VectorMA( mid[j], -l, minor, v1 );
				VectorMA( mid[j], l, minor, v2 );
			}
		}
	}
}


/*
=====================
RB_DeformTessGeometry

=====================
*/
void RB_DeformTessGeometry( void ) {
	int		i;
	deformStage_t	*ds;

	if(!ShaderRequiresCPUDeforms(tess.shader))
	{
		// we don't need the following CPU deforms
		return;
	}

	for ( i = 0 ; i < tess.shader->numDeforms ; i++ ) {
		ds = &tess.shader->deforms[ i ];

		switch ( ds->deformation ) {
        case DEFORM_NONE:
            break;
		case DEFORM_NORMALS:
			RB_CalcDeformNormals( ds );
			break;
		case DEFORM_WAVE:
			RB_CalcDeformVertexes( ds );
			break;
		case DEFORM_BULGE:
			RB_CalcBulgeVertexes( ds );
			break;
		case DEFORM_MOVE:
			RB_CalcMoveVertexes( ds );
			break;
		case DEFORM_PROJECTION_SHADOW:
			RB_ProjectionShadowDeform();
			break;
		case DEFORM_AUTOSPRITE:
			AutospriteDeform();
			break;
		case DEFORM_AUTOSPRITE2:
			Autosprite2Deform();
			break;
		case DEFORM_TEXT0:
		case DEFORM_TEXT1:
		case DEFORM_TEXT2:
		case DEFORM_TEXT3:
		case DEFORM_TEXT4:
		case DEFORM_TEXT5:
		case DEFORM_TEXT6:
		case DEFORM_TEXT7:
			DeformText( backEnd.refdef.text[ds->deformation - DEFORM_TEXT0] );
			break;
		}
	}
}

/*
====================================================================

COLORS

====================================================================
*/


/*
** RB_CalcWaveColorSingle
*/
float RB_CalcWaveColorSingle( const waveForm_t *wf )
{
	float glow;

	if ( wf->func == GF_NOISE ) {
		glow = wf->base + R_NoiseGet4f( 0, 0, 0, ( tess.shaderTime + wf->phase ) * wf->frequency ) * wf->amplitude;
	} else {
#ifdef IDT3_RUST_WAVE
		return idt3_rs_wave( IDT3_WV_GLOW, &wf->base, tess.shaderTime, TableForFunc( wf->func ), tr.identityLight );
#else
		glow = EvalWaveForm( wf ) * tr.identityLight;
#endif
	}
	
	if ( glow < 0 ) {
		glow = 0;
	}
	else if ( glow > 1 ) {
		glow = 1;
	}

	return glow;
}

/*
** RB_CalcWaveAlphaSingle
*/
float RB_CalcWaveAlphaSingle( const waveForm_t *wf )
{
	return EvalWaveFormClamped( wf );
}

#if defined( __wasm__ ) && !defined( IDT3_C_FOGFADE ) // idtech3-wasm
void idt3_rs_fog_fade( const float *st, int count, const float *table, int size, unsigned char *colors );
#endif

/*
** RB_CalcModulateColorsByFog
*/
void RB_CalcModulateColorsByFog( unsigned char *colors ) {
	int		i;
	float	texCoords[SHADER_MAX_VERTEXES][2] = {{0.0f}};

	// calculate texcoords so we can derive density
	// this is not wasted, because it would only have
	// been previously called if the surface was opaque
	RB_CalcFogTexCoords( texCoords[0] );

#if defined( __wasm__ ) && !defined( IDT3_C_FOGFADE )
	// idtech3-wasm: the fade of each color is rust/render's (render::Density::fade, binder/src/fog.rs).
	// The C below stays as the reference (IDT3_C_FOGFADE, harness/checks/fog-fade).
	idt3_rs_fog_fade( texCoords[0], tess.numVertexes, tr.fogTable, FOG_TABLE_SIZE, colors );
	return;
#endif

	for ( i = 0; i < tess.numVertexes; i++, colors += 4 ) {
		float f = 1.0 - R_FogFactor( texCoords[i][0], texCoords[i][1] );
		colors[0] *= f;
		colors[1] *= f;
		colors[2] *= f;
	}
}


/*
====================================================================

TEX COORDS

====================================================================
*/

/*
========================
RB_CalcFogTexCoords

To do the clipped fog plane really correctly, we should use
projected textures, but I don't trust the drivers and it
doesn't fit our shader data.
========================
*/
#if defined( __wasm__ ) && !defined( IDT3_C_FOG ) // idtech3-wasm
void idt3_rs_fog_coords( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	const float *xyz, int count, float *st );
#endif

void RB_CalcFogTexCoords( float *st ) {
	int			i;
	float		*v;
	float		s, t;
	float		eyeT;
	qboolean	eyeOutside;
	fog_t		*fog;
	vec3_t		local;
	vec4_t		fogDistanceVector, fogDepthVector = {0, 0, 0, 0};

	fog = tr.world->fogs + tess.fogNum;

#if defined( __wasm__ ) && !defined( IDT3_C_FOG )
	// idtech3-wasm: the fog's s and t at each vertex are rust/render's (render::Fog::coords,
	// binder/src/fog.rs). The C below stays as the reference (IDT3_C_FOG, harness/checks/fog-coords).
	idt3_rs_fog_coords( backEnd.or.modelMatrix, backEnd.or.origin, backEnd.or.axis[0], backEnd.or.viewOrigin,
		backEnd.viewParms.or.origin, backEnd.viewParms.or.axis[0], fog->tcScale,
		fog->hasSurface ? fog->surface : NULL, tess.xyz[0], tess.numVertexes, st );
	return;
#endif

	// all fogging distance is based on world Z units
	VectorSubtract( backEnd.or.origin, backEnd.viewParms.or.origin, local );
	fogDistanceVector[0] = -backEnd.or.modelMatrix[2];
	fogDistanceVector[1] = -backEnd.or.modelMatrix[6];
	fogDistanceVector[2] = -backEnd.or.modelMatrix[10];
	fogDistanceVector[3] = DotProduct( local, backEnd.viewParms.or.axis[0] );

	// scale the fog vectors based on the fog's thickness
	fogDistanceVector[0] *= fog->tcScale;
	fogDistanceVector[1] *= fog->tcScale;
	fogDistanceVector[2] *= fog->tcScale;
	fogDistanceVector[3] *= fog->tcScale;

	// rotate the gradient vector for this orientation
	if ( fog->hasSurface ) {
		fogDepthVector[0] = fog->surface[0] * backEnd.or.axis[0][0] + 
			fog->surface[1] * backEnd.or.axis[0][1] + fog->surface[2] * backEnd.or.axis[0][2];
		fogDepthVector[1] = fog->surface[0] * backEnd.or.axis[1][0] + 
			fog->surface[1] * backEnd.or.axis[1][1] + fog->surface[2] * backEnd.or.axis[1][2];
		fogDepthVector[2] = fog->surface[0] * backEnd.or.axis[2][0] + 
			fog->surface[1] * backEnd.or.axis[2][1] + fog->surface[2] * backEnd.or.axis[2][2];
		fogDepthVector[3] = -fog->surface[3] + DotProduct( backEnd.or.origin, fog->surface );

		eyeT = DotProduct( backEnd.or.viewOrigin, fogDepthVector ) + fogDepthVector[3];
	} else {
		eyeT = 1;	// non-surface fog always has eye inside
	}

	// see if the viewpoint is outside
	// this is needed for clipping distance even for constant fog

	if ( eyeT < 0 ) {
		eyeOutside = qtrue;
	} else {
		eyeOutside = qfalse;
	}

	fogDistanceVector[3] += 1.0/512;

	// calculate density for each point
	for (i = 0, v = tess.xyz[0] ; i < tess.numVertexes ; i++, v += 4) {
		// calculate the length in fog
		s = DotProduct( v, fogDistanceVector ) + fogDistanceVector[3];
		t = DotProduct( v, fogDepthVector ) + fogDepthVector[3];

		// partially clipped fogs use the T axis		
		if ( eyeOutside ) {
			if ( t < 1.0 ) {
				t = 1.0/32;	// point is outside, so no fogging
			} else {
				t = 1.0/32 + 30.0/32 * t / ( t - eyeT );	// cut the distance at the fog plane
			}
		} else {
			if ( t < 0 ) {
				t = 1.0/32;	// point is outside, so no fogging
			} else {
				t = 31.0/32;
			}
		}

		st[0] = s;
		st[1] = t;
		st += 2;
	}
}

/*
** RB_CalcTurbulentFactors
*/
void RB_CalcTurbulentFactors( const waveForm_t *wf, float *amplitude, float *now )
{
	*now = wf->phase + tess.shaderTime * wf->frequency;
	*amplitude = wf->amplitude;
}

/*
** RB_CalcScaleTexMatrix
*/
void RB_CalcScaleTexMatrix( const float scale[2], float *matrix )
{
#ifdef IDT3_RUST_MOTION
	float params[6] = { scale[0], scale[1], 0, 0, 0, 0 };

	idt3_rs_texmotion( IDT3_TM_SCALE, params, tess.shaderTime, NULL, matrix );
#else
	matrix[0] = scale[0]; matrix[2] = 0.0f;     matrix[4] = 0.0f;
	matrix[1] = 0.0f;     matrix[3] = scale[1]; matrix[5] = 0.0f;
#endif
}

/*
** RB_CalcScrollTexMatrix
*/
void RB_CalcScrollTexMatrix( const float scrollSpeed[2], float *matrix )
{
#ifdef IDT3_RUST_MOTION
	float params[6] = { scrollSpeed[0], scrollSpeed[1], 0, 0, 0, 0 };

	idt3_rs_texmotion( IDT3_TM_SCROLL, params, tess.shaderTime, NULL, matrix );
#else
	double timeScale = tess.shaderTime;
	double adjustedScrollS, adjustedScrollT;

	adjustedScrollS = scrollSpeed[0] * timeScale;
	adjustedScrollT = scrollSpeed[1] * timeScale;

	// clamp so coordinates don't continuously get larger, causing problems
	// with hardware limits
	adjustedScrollS = adjustedScrollS - floor( adjustedScrollS );
	adjustedScrollT = adjustedScrollT - floor( adjustedScrollT );

	matrix[0] = 1.0f; matrix[2] = 0.0f; matrix[4] = adjustedScrollS;
	matrix[1] = 0.0f; matrix[3] = 1.0f; matrix[5] = adjustedScrollT;
#endif
}

/*
** RB_CalcTransformTexMatrix
*/
void RB_CalcTransformTexMatrix( const texModInfo_t *tmi, float *matrix  )
{
#ifdef IDT3_RUST_MOTION
	float params[6] = { tmi->matrix[0][0], tmi->matrix[0][1], tmi->matrix[1][0], tmi->matrix[1][1],
		tmi->translate[0], tmi->translate[1] };

	idt3_rs_texmotion( IDT3_TM_TRANSFORM, params, tess.shaderTime, NULL, matrix );
#else
	matrix[0] = tmi->matrix[0][0]; matrix[2] = tmi->matrix[1][0]; matrix[4] = tmi->translate[0];
	matrix[1] = tmi->matrix[0][1]; matrix[3] = tmi->matrix[1][1]; matrix[5] = tmi->translate[1];
#endif
}

/*
** RB_CalcRotateTexMatrix
*/
void RB_CalcRotateTexMatrix( float degsPerSecond, float *matrix )
{
#ifdef IDT3_RUST_MOTION
	float params[6] = { degsPerSecond, 0, 0, 0, 0, 0 };

	idt3_rs_texmotion( IDT3_TM_ROTATE, params, tess.shaderTime, tr.sinTable, matrix );
#else
	double timeScale = tess.shaderTime;
	double degs;
	int64_t index;
	float sinValue, cosValue;

	degs = -degsPerSecond * timeScale;
	index = degs * ( FUNCTABLE_SIZE / 360.0f );

	sinValue = tr.sinTable[ index & FUNCTABLE_MASK ];
	cosValue = tr.sinTable[ ( index + FUNCTABLE_SIZE / 4 ) & FUNCTABLE_MASK ];

	matrix[0] = cosValue; matrix[2] = -sinValue; matrix[4] = 0.5 - 0.5 * cosValue + 0.5 * sinValue;
	matrix[1] = sinValue; matrix[3] = cosValue;  matrix[5] = 0.5 - 0.5 * sinValue - 0.5 * cosValue;
#endif
}
