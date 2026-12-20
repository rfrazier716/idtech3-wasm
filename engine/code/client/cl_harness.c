/*
 * idtech3-wasm: fixed scenes for harness/oracles/renderer-scenes.
 *
 * While the cvar harness_scene names a file, that file is drawn instead of
 * what the cgame would draw. Off in normal play: nothing sets the cvar, and it
 * does not exist.
 *
 * A file is a list of calls to the renderer (refexport_t), so it tests whatever
 * renderer is behind that interface. Each record is an operation, the size of
 * its data, and the data, all in 32-bit words. Models, skins and shaders are
 * named first and are numbered from 1 in that order; 0 is none.
 * check.py writes the files; the structures are those of tr_types.h.
 */
#include "client.h"
#include "../server/sv_harness.h"

#define MAX_SCENE_MEDIA	128
#define MAX_MARK_POINTS	384
#define MAX_MARK_PIECES	128
#define MAX_VERTS_ON_POLY	10		// as in cgame

enum { SCENE_MODEL = 1, SCENE_SKIN, SCENE_SHADER, SCENE_ENTITY, SCENE_POLY,
	SCENE_LIGHT, SCENE_MARK, SCENE_RENDER };

typedef struct {
	int			shader;
	vec3_t		corners[4], projection;
	vec3_t		origin, axis[2];	// picture on the surface
	float		scale;
	byte		color[4];
} sceneMark_t;

typedef struct {
	vec3_t		origin, color;
	float		intensity;
} sceneLight_t;

static int SceneMark( const sceneMark_t *mark, qhandle_t shader ) {
	static vec3_t	points[MAX_MARK_POINTS];
	markFragment_t	pieces[MAX_MARK_PIECES];
	polyVert_t		verts[MAX_VERTS_ON_POLY];
	vec3_t			delta;
	int				i, j, n;

	n = re.MarkFragments( 4, (const vec3_t *)mark->corners, mark->projection,
		MAX_MARK_POINTS, points[0], MAX_MARK_PIECES, pieces );
	for ( i = 0; i < n; i++ ) {
		int count = MIN( pieces[i].numPoints, MAX_VERTS_ON_POLY );

		for ( j = 0; j < count; j++ ) {
			VectorCopy( points[pieces[i].firstPoint + j], verts[j].xyz );
			VectorSubtract( verts[j].xyz, mark->origin, delta );
			verts[j].st[0] = 0.5f + DotProduct( delta, mark->axis[0] ) * mark->scale;
			verts[j].st[1] = 0.5f + DotProduct( delta, mark->axis[1] ) * mark->scale;
			Com_Memcpy( verts[j].modulate, mark->color, 4 );
		}
		re.AddPolyToScene( shader, count, verts, 1 );
	}
	return n;
}

qboolean Harness_DrawScene( void ) {
	static char	last[MAX_QPATH];
	static int	frame;
	const char	*name = Cvar_VariableString( "harness_scene" );
	qhandle_t	media[MAX_SCENE_MEDIA] = { 0 };
	int			numMedia = 1, pieces = 0, length;
	union { void *v; int *i; } file;
	const int	*p, *end;

	if ( !name[0] ) {
		return qfalse;
	}
	// Scenes are drawn for several frames: flares fade in.
	frame++;
	if ( strcmp( name, last ) ) {
		Q_strncpyz( last, name, sizeof( last ) );
		frame = 0;
	}
	length = FS_ReadFile( name, &file.v );
	if ( !file.v ) {
		Com_Error( ERR_FATAL, "harness_scene: no file '%s'", name );
	}
	re.ClearScene();
	end = file.i + length / 4;
	for ( p = file.i; p < end; p += 2 + p[1] / 4 ) {
		const void *data = p + 2;
#define RECORD( type )	( p[1] == sizeof( type ) ? (const type *)data : NULL )

		if ( p[0] <= SCENE_SHADER && numMedia < MAX_SCENE_MEDIA ) {
			media[numMedia++] = ( p[0] == SCENE_MODEL ? re.RegisterModel
				: p[0] == SCENE_SKIN ? re.RegisterSkin : re.RegisterShader )( data );
		} else if ( p[0] == SCENE_ENTITY && RECORD( refEntity_t ) ) {
			refEntity_t ent = *RECORD( refEntity_t );

			ent.hModel = media[ent.hModel];
			ent.customSkin = media[ent.customSkin];
			ent.customShader = media[ent.customShader];
			re.AddRefEntityToScene( &ent );
		} else if ( p[0] == SCENE_POLY ) {
			re.AddPolyToScene( media[p[2]], ( p[1] - 4 ) / sizeof( polyVert_t ),
				(const polyVert_t *)( p + 3 ), 1 );
		} else if ( p[0] == SCENE_LIGHT && RECORD( sceneLight_t ) ) {
			const sceneLight_t *l = data;

			re.AddLightToScene( l->origin, l->intensity, l->color[0], l->color[1], l->color[2] );
		} else if ( p[0] == SCENE_MARK && RECORD( sceneMark_t ) ) {
			pieces += SceneMark( data, media[p[2]] );
		} else if ( p[0] == SCENE_RENDER && RECORD( refdef_t ) ) {
			refdef_t view = *RECORD( refdef_t );

			view.time += frame * 50;
			re.RenderScene( &view );
		} else {
			Com_Error( ERR_FATAL, "harness_scene: bad record %i in '%s'", p[0], name );
		}
	}
	if ( !frame ) {
		Com_Printf( "HARNESS_SCENE %s marks=%i\n", name, pieces );
	}
	FS_FreeFile( file.v );
	return qtrue;
}

// idtech3-wasm: client snapshot/netchan/configstring view for sv_net_harness.c
void Harness_NetClientState( harnessClientNet_t *out ) {
	int i;

	Com_Memset( out, 0, sizeof( *out ) );
	out->state = clc.state;
	out->incomingSeq = clc.netchan.incomingSequence;
	out->serverCmdSeq = clc.serverCommandSequence;
	out->reliableSeq = clc.reliableSequence;
	out->reliableAck = clc.reliableAcknowledge;
	if ( clc.state == CA_ACTIVE && cl.snap.valid ) {
		out->snapValid = qtrue;
		out->snapTime = cl.snap.serverTime;
		out->snapNumber = cl.snap.messageNum;
		out->numEntities = cl.snap.numEntities;
		out->ps = cl.snap.ps;
		for ( i = 0; i < cl.snap.numEntities; i++ ) {
			out->entitiesHash = Harness_Hash( out->entitiesHash,
				&cl.parseEntities[( cl.snap.parseEntitiesNum + i ) & ( MAX_PARSE_ENTITIES - 1 )],
				sizeof( entityState_t ) );
		}
		for ( i = 0; i < MAX_CONFIGSTRINGS; i++ ) {
			const char *s = cl.gameState.stringData + cl.gameState.stringOffsets[i];
			out->stringsHash = Harness_Hash( out->stringsHash, s, strlen( s ) + 1 );
		}
	}
}
