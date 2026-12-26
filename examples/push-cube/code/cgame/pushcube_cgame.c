/*
===========================================================================
pushcube_cgame.c -- the cgame module of the push-cube toy: the guest
program the engine's client side hosts. (Terminology: this file is not
"the client". The engine's client side hosts it, samples input, and
renders; this module interprets snapshots and builds the scene. See
docs/tutorials/01-trap-interface.md, "Terminology".)

Compiled to QVM bytecode (cgame.qvm) with q3lcc/q3asm; see
../build-qvms.sh.  The engine calls vmMain() below; everything this
module needs back from the engine (loading the world, registering
models, fetching snapshots, drawing) goes through traps whose QVM
definitions live in cg_syscalls.asm.

The job, once per rendered frame (CG_DRAW_ACTIVE_FRAME):
  1. Fetch the newest snapshot: the package the engine's server side built
     from the game module's authoritative state at some recent tick,
     containing our playerState and every entityState it decided this
     connected client may see.
  2. Predict our own position a little past the snapshot using the
     newest usercmd, so the camera answers the mouse/keys immediately
     instead of one network round trip later.  The prediction here is
     intentionally naive (no collision at all); each new snapshot
     blends it back toward the game module's authoritative truth, as
     snapshotted by the engine's server side.
  3. Build a scene: trap_R_ClearScene(), one refEntity per visible
     cube/player, then trap_R_RenderScene().  The world itself needs
     no entity -- the renderer draws the BSP surfaces automatically
     for the refdef we hand it.
  4. Draw a crosshair and one line of HUD text with
     trap_R_DrawStretchPic().

Entities are interpolated between the previous and current snapshot, so
a cube being shoved at 20 snapshots/second still glides at display
rate.  Other players are drawn with a three-part OpenArena model
(lower/upper/head joined by MD3 tags) frozen in an idle pose; real
animation state machines are upstream cg_players.c's job, not this
toy's.
===========================================================================
*/

// Relative includes, as in the game module: q3cpp resolves quoted
// includes relative to the including file, and the repo root is four
// directories up from examples/push-cube/code/cgame/.
#include "../../../../engine/code/qcommon/q_shared.h"		// vec3_t, playerState_t, entityState_t, usercmd_t
#include "../../../../engine/code/game/bg_public.h"		// ET_* entity types, CS_* configstrings
#include "../../../../engine/code/cgame/cg_public.h"		// cgameImport_t/cgameExport_t, snapshot_t
#include "../../../../engine/code/renderercommon/tr_types.h"	// refEntity_t, refdef_t, glconfig_t

/*
===========================================================================
Traps we use (prototypes from engine/code/cgame/cg_local.h; definitions
in cg_syscalls.asm for QVM builds, cg_syscalls.c for native builds)
===========================================================================
*/
void		trap_Print( const char *fmt );
void		trap_Error( const char *fmt ) Q_NO_RETURN;
void		trap_CM_LoadMap( const char *mapname );
void		trap_R_LoadWorldMap( const char *mapname );
qhandle_t	trap_R_RegisterModel( const char *name );
qhandle_t	trap_R_RegisterShader( const char *name );
void		trap_R_ClearScene( void );
void		trap_R_AddRefEntityToScene( const refEntity_t *re );
void		trap_R_RenderScene( const refdef_t *fd );
void		trap_R_SetColor( const float *rgba );
void		trap_R_DrawStretchPic( float x, float y, float w, float h,
								   float s1, float t1, float s2, float t2,
								   qhandle_t hShader );
int			trap_R_LerpTag( orientation_t *tag, clipHandle_t mod,
							int startFrame, int endFrame, float frac,
							const char *tagName );
void		trap_GetGlconfig( glconfig_t *glconfig );
void		trap_GetGameState( gameState_t *gamestate );
void		trap_GetCurrentSnapshotNumber( int *snapshotNumber, int *serverTime );
qboolean	trap_GetSnapshot( int snapshotNumber, snapshot_t *snapshot );
qboolean	trap_GetServerCommand( int serverCommandNumber );
int			trap_GetCurrentCmdNumber( void );
qboolean	trap_GetUserCmd( int cmdNumber, usercmd_t *ucmd );

char		*QDECL va( char *format, ... );	// qcommon/q_shared.c

static void CGInit( int serverMessageNum, int serverCommandSequence,
					int clientNum );
static void CGDrawActiveFrame( int serverTime, int stereoView,
							   qboolean demoPlayback );

/*
=================
vmMain

The only door into the module; must be the first function compiled
into the .qvm.  Commands are cgameExport_t values from cg_public.h.
=================
*/
Q_EXPORT intptr_t vmMain( int command, int arg0, int arg1, int arg2, int arg3,
						  int arg4, int arg5, int arg6, int arg7, int arg8,
						  int arg9, int arg10, int arg11 ) {
	switch ( command ) {
	case CG_INIT:	// ( serverMessageNum, serverCommandSequence, clientNum )
		CGInit( arg0, arg1, arg2 );
		return 0;
	case CG_SHUTDOWN:
		return 0;
	case CG_CONSOLE_COMMAND:	// qfalse: not a command we recognize
		return qfalse;
	case CG_DRAW_ACTIVE_FRAME:	// ( serverTime, stereoView, demoPlayback )
		CGDrawActiveFrame( arg0, arg1, arg2 );
		return 0;
	case CG_CROSSHAIR_PLAYER:	// entity under the crosshair; we do not care
		return -1;
	case CG_LAST_ATTACKER:
		return -1;
	case CG_KEY_EVENT:
	case CG_MOUSE_EVENT:
	case CG_EVENT_HANDLING:
		return 0;
	default:
		trap_Print( va( "pushcube cgame: unknown vmMain command %i\n",
						command ) );
		return -1;
	}
}

/*
===========================================================================
Globals
===========================================================================
*/

// Player model parts.  OpenArena ships models/players/sarge/{lower,
// upper,head}.md3 (verified in pak0.pk3); a bare baseq3 install has the
// same layout.  If registration fails the handle is 0 and that part is
// simply not drawn -- other players become invisible rather than
// crashing the frame, which is the graceful fallback for a toy.
#define PLAYER_LOWER_MODEL	"models/players/sarge/lower.md3"
#define PLAYER_UPPER_MODEL	"models/players/sarge/upper.md3"
#define PLAYER_HEAD_MODEL	"models/players/sarge/head.md3"
// Idle pose frames for sarge, from its animation.cfg: TORSO_STAND is
// frame 151 in upper.md3; LEGS_IDLE starts at 234 in the unified
// numbering, and lower.md3 skips the 63 torso-only frames
// (LEGS_WALKCR 153 - TORSO_GESTURE 90), giving 234 - 63 = 171.
#define PLAYER_TORSO_FRAME	151
#define PLAYER_LEGS_FRAME	171

#define MAX_INLINE_MODELS	64

static int			clientNum;
static glconfig_t	glconfig;
static gameState_t	gameState;

static qhandle_t	inlineModels[MAX_INLINE_MODELS];	// "*1", "*2", ... cache
static qhandle_t	playerLowerModel;
static qhandle_t	playerUpperModel;
static qhandle_t	playerHeadModel;
static qhandle_t	crosshairShader;
static qhandle_t	charsetShader;

static snapshot_t	curSnapshot;
static snapshot_t	prevSnapshot;
static qboolean		haveCurSnapshot;
static qboolean		havePrevSnapshot;
static int			lastSnapshotNum;
static int			lastServerCommandSeq;

// Naive prediction state: where we think we are, ahead of the snapshot.
static vec3_t		predictedOrigin;
static vec3_t		predictedVelocity;
static vec3_t		predictedViewAngles;	// from the newest usercmd seen
static qboolean		haveViewAngles;
static qboolean		predictionValid;
static int			lastPredictedCmdNum;
static int			lastPredictedCmdTime;

/*
===========================================================================
Small helpers
===========================================================================
*/

static float ClampFloat( float value, float low, float high ) {
	if ( value < low ) {
		return low;
	}
	if ( value > high ) {
		return high;
	}
	return value;
}

// Configstrings arrive inside the gameState as offsets into a string
// pool.  CS_SERVERINFO (maintained by the engine) carries the map name
// we need at init; the rest is there if a future HUD wants it.
static const char *ConfigString( int index ) {
	if ( index < 0 || index >= MAX_CONFIGSTRINGS ) {
		return "";
	}
	return gameState.stringData + gameState.stringOffsets[index];
}

// Inline brush models are registered by name: "*1" is the first brush
// entity in the BSP, which is our cube.  Cache by modelindex so a map
// with several cubes (modelindex 1, 2, ...) just works.
static qhandle_t InlineModel( int modelindex ) {
	if ( modelindex < 1 || modelindex >= MAX_INLINE_MODELS ) {
		return 0;
	}
	if ( !inlineModels[modelindex] ) {
		inlineModels[modelindex] =
			trap_R_RegisterModel( va( "*%i", modelindex ) );
	}
	return inlineModels[modelindex];
}

/*
===========================================================================
CG_INIT

Called when the level loads (and on renderer restarts, which is why
all media registration lives here: handles from a previous life are
invalid).  serverMessageNum/serverCommandSequence tell us where in the engine
server side's message stream we are joining, so snapshot and
server-command processing can pick up from there instead of from zero.
("Server command" is the historical name for a text command the game
module sends to connected clients through the engine; see tutorial 1.)
===========================================================================
*/

static void CGInit( int serverMessageNum, int serverCommandSequence,
					int initClientNum ) {
	const char *mapname;
	char mapPath[MAX_QPATH];

	clientNum = initClientNum;
	memset( inlineModels, 0, sizeof( inlineModels ) );
	haveCurSnapshot = qfalse;
	havePrevSnapshot = qfalse;
	lastSnapshotNum = serverMessageNum;
	lastServerCommandSeq = serverCommandSequence;
	predictionValid = qfalse;
	haveViewAngles = qfalse;
	lastPredictedCmdNum = 0;
	lastPredictedCmdTime = 0;

	// Rendering configuration (window size, aspect) for the refdef and
	// for scaling the 640x480 virtual HUD coordinates to real pixels.
	trap_GetGlconfig( &glconfig );

	// The gamestate holds every configstring.  The map name is a key in
	// the CS_SERVERINFO info string ("\mapname\pushcube\...").
	trap_GetGameState( &gameState );
	mapname = Info_ValueForKey( ConfigString( CS_SERVERINFO ), "mapname" );
	Com_sprintf( mapPath, sizeof( mapPath ), "maps/%s.bsp", mapname );

	// Two loads of the same BSP: the collision model (for traces --
	// our naive prediction does not trace, but upstream prediction
	// does, and loading it is part of the ritual) and the renderer's
	// world model (without this, RenderScene draws only entities).
	trap_CM_LoadMap( mapPath );
	trap_R_LoadWorldMap( mapPath );

	// Register all media now to avoid hitches mid-frame.  The cube is
	// inline model *1; InlineModel() would also catch it lazily.
	InlineModel( 1 );
	playerLowerModel = trap_R_RegisterModel( PLAYER_LOWER_MODEL );
	playerUpperModel = trap_R_RegisterModel( PLAYER_UPPER_MODEL );
	playerHeadModel = trap_R_RegisterModel( PLAYER_HEAD_MODEL );
	crosshairShader = trap_R_RegisterShader( "gfx/2d/crosshaira" );
	charsetShader = trap_R_RegisterShader( "gfx/2d/bigchars" );

	trap_Print( va( "pushcube cgame: initialized for %s, client %i\n",
					mapPath, clientNum ) );
}

/*
===========================================================================
Snapshots

The engine's server side sends snapshots at sv_fps (default 20/second),
built from the game module's published entity state.  Each one is
self-contained: our playerState plus the entityStates in our PVS.
trap_GetCurrentSnapshotNumber tells us the newest one the engine's client
side has; trap_GetSnapshot copies it out (it can fail if that snapshot
has already aged out of the engine client side's ring buffer).
===========================================================================
*/

// Fetch the newest snapshot if there is one, shifting the old current
// snapshot into prevSnapshot for interpolation.  Also drains server
// commands (text commands from the game module, transported by the
// engine: configstring updates, prints, center messages) up to the
// snapshot's sequence: we ignore their contents, but consuming them
// keeps the engine client side's command queue from backing up, and a
// real cgame module would act on them here.
static void UpdateSnapshots( void ) {
	int snapshotNum, snapshotTime;

	trap_GetCurrentSnapshotNumber( &snapshotNum, &snapshotTime );
	if ( snapshotNum == lastSnapshotNum && haveCurSnapshot ) {
		return;
	}
	if ( haveCurSnapshot ) {
		prevSnapshot = curSnapshot;
		havePrevSnapshot = qtrue;
	}
	if ( !trap_GetSnapshot( snapshotNum, &curSnapshot ) ) {
		haveCurSnapshot = qfalse;
		havePrevSnapshot = qfalse;
		return;
	}
	lastSnapshotNum = snapshotNum;
	haveCurSnapshot = qtrue;

	while ( lastServerCommandSeq < curSnapshot.serverCommandSequence ) {
		lastServerCommandSeq++;
		trap_GetServerCommand( lastServerCommandSeq );
	}

	// A fresh snapshot is ground truth for our own position, but it is
	// already a little old, so snapping the camera to it every time
	// would rubber-band.  Blend a third of the error away per
	// snapshot instead -- unless the error is huge (spawn, teleport),
	// in which case snap outright.  This is the naive half of
	// prediction; upstream replays unacknowledged usercmds through
	// the real movement code, which is exact but much more code.
	if ( !predictionValid ) {
		VectorCopy( curSnapshot.ps.origin, predictedOrigin );
		VectorCopy( curSnapshot.ps.velocity, predictedVelocity );
		predictionValid = qtrue;
	} else {
		vec3_t error;
		float errorLength;

		VectorSubtract( curSnapshot.ps.origin, predictedOrigin, error );
		errorLength = VectorLength( error );
		if ( errorLength > 128.0f ) {
			VectorCopy( curSnapshot.ps.origin, predictedOrigin );
			VectorCopy( curSnapshot.ps.velocity, predictedVelocity );
			haveViewAngles = qfalse;	// spawn/teleport: trust the snapshot
		} else {
			VectorMA( predictedOrigin, 0.35f, error, predictedOrigin );
		}
	}
}

// Find an entity in the previous snapshot by number, for interpolation.
// Snapshot entity lists are small (a handful in this toy), so a linear
// scan is fine.
static const entityState_t *PrevEntity( int number ) {
	int i;

	if ( !havePrevSnapshot ) {
		return NULL;
	}
	for ( i = 0; i < prevSnapshot.numEntities; i++ ) {
		if ( prevSnapshot.entities[i].number == number ) {
			return &prevSnapshot.entities[i];
		}
	}
	return NULL;
}

/*
===========================================================================
Naive prediction

Once per frame, if a newer usercmd exists than the last one we
predicted with, integrate it: wish direction from the command's view
yaw and move axes (same recipe as the game module), velocity eased
toward wish velocity, origin advanced.  No gravity, no friction model,
and -- the big one -- no collision: the predicted camera will happily
clip into the cube or a wall for a frame or two until the next
snapshot blend pulls it back.  It is present so the camera feels
responsive and so the shape of prediction is visible; treat the
result as a suggestion, never as truth.
===========================================================================
*/

static void UpdatePrediction( const playerState_t *ps, vec3_t viewAngles ) {
	int cmdNum;
	usercmd_t cmd;
	float dt;
	vec3_t forward, right, wishDir, wishVel;
	int i;

	cmdNum = trap_GetCurrentCmdNumber();
	if ( cmdNum <= lastPredictedCmdNum ) {
		return;
	}
	if ( !trap_GetUserCmd( cmdNum, &cmd ) ) {
		return;
	}
	lastPredictedCmdNum = cmdNum;

	// The newest command also carries the freshest view angles, which
	// is what the camera should use even if prediction is skipped.
	// They are remembered, so render frames with no new command do
	// not fall back to the snapshot's older angles and judder.
	for ( i = 0; i < 3; i++ ) {
		viewAngles[i] = SHORT2ANGLE( cmd.angles[i] + ps->delta_angles[i] );
	}
	VectorCopy( viewAngles, predictedViewAngles );
	haveViewAngles = qtrue;

	if ( !lastPredictedCmdTime ) {
		lastPredictedCmdTime = cmd.serverTime;
		return;
	}
	dt = ClampFloat( ( cmd.serverTime - lastPredictedCmdTime ) / 1000.0f,
					 0, 0.1f );
	lastPredictedCmdTime = cmd.serverTime;
	if ( dt <= 0 || !predictionValid ) {
		return;
	}

	{
		vec3_t yawOnly;

		VectorSet( yawOnly, 0, viewAngles[YAW], 0 );
		AngleVectors( yawOnly, forward, right, NULL );
	}
	wishDir[0] = forward[0] * cmd.forwardmove + right[0] * cmd.rightmove;
	wishDir[1] = forward[1] * cmd.forwardmove + right[1] * cmd.rightmove;
	wishDir[2] = 0;
	VectorNormalize( wishDir );
	// 320 is the game module's MOVE_SPEED; keep the two in sync by hand.
	VectorScale( wishDir, 320.0f *
				 ( ( cmd.forwardmove || cmd.rightmove ) ? 1.0f : 0.0f ),
				 wishVel );

	// Ease horizontal velocity toward the wish velocity.  Vertical
	// velocity is left to the snapshots (no gravity prediction), so
	// jumping feels a snapshot late; noted, accepted, naive.
	{
		float blend = ClampFloat( 10.0f * dt, 0, 1 );

		predictedVelocity[0] += ( wishVel[0] - predictedVelocity[0] ) * blend;
		predictedVelocity[1] += ( wishVel[1] - predictedVelocity[1] ) * blend;
	}
	VectorMA( predictedOrigin, dt, predictedVelocity, predictedOrigin );
}

/*
===========================================================================
Scene building
===========================================================================
*/

static void InitRefEntity( refEntity_t *re, qhandle_t model,
						   const vec3_t origin, const vec3_t angles ) {
	memset( re, 0, sizeof( *re ) );
	re->reType = RT_MODEL;
	re->hModel = model;
	VectorCopy( origin, re->origin );
	VectorCopy( origin, re->oldorigin );
	VectorCopy( origin, re->lightingOrigin );
	AnglesToAxis( angles, re->axis );
	re->shaderRGBA[0] = 255;
	re->shaderRGBA[1] = 255;
	re->shaderRGBA[2] = 255;
	re->shaderRGBA[3] = 255;
}

// Position a child model part on a named tag of its parent part.  MD3
// models carry tags (tag_torso on lower.md3, tag_head on upper.md3);
// trap_R_LerpTag returns the tag's origin/axis in parent space for the
// given frames, and we transform it into world space.  This is
// upstream CG_PositionEntityOnTag, minus animation blending.
static void PositionOnTag( refEntity_t *child, const refEntity_t *parent,
						   const char *tagName ) {
	orientation_t tag;
	int i;

	trap_R_LerpTag( &tag, parent->hModel, parent->oldframe, parent->frame,
					1.0f - parent->backlerp, tagName );
	for ( i = 0; i < 3; i++ ) {
		child->origin[i] = parent->origin[i] +
			tag.origin[0] * parent->axis[0][i] +
			tag.origin[1] * parent->axis[1][i] +
			tag.origin[2] * parent->axis[2][i];
		child->axis[i][0] = tag.axis[i][0] * parent->axis[0][0] +
							tag.axis[i][1] * parent->axis[1][0] +
							tag.axis[i][2] * parent->axis[2][0];
		child->axis[i][1] = tag.axis[i][0] * parent->axis[0][1] +
							tag.axis[i][1] * parent->axis[1][1] +
							tag.axis[i][2] * parent->axis[2][1];
		child->axis[i][2] = tag.axis[i][0] * parent->axis[0][2] +
							tag.axis[i][1] * parent->axis[1][2] +
							tag.axis[i][2] * parent->axis[2][2];
	}
	VectorCopy( child->origin, child->oldorigin );
	VectorCopy( child->origin, child->lightingOrigin );
}

static void AddPlayerToScene( const entityState_t *state,
							  const vec3_t origin ) {
	refEntity_t lower, upper, head;
	vec3_t angles;

	if ( !playerLowerModel ) {
		return;	// model missing from the asset pack; draw nothing
	}
	// Face the way the player is looking (yaw only; the body does not
	// pitch with the mouse in Quake III either).
	VectorSet( angles, 0, state->angles[YAW], 0 );

	InitRefEntity( &lower, playerLowerModel, origin, angles );
	lower.frame = PLAYER_LEGS_FRAME;
	lower.oldframe = PLAYER_LEGS_FRAME;
	trap_R_AddRefEntityToScene( &lower );

	if ( !playerUpperModel ) {
		return;
	}
	InitRefEntity( &upper, playerUpperModel, origin, angles );
	upper.frame = PLAYER_TORSO_FRAME;
	upper.oldframe = PLAYER_TORSO_FRAME;
	PositionOnTag( &upper, &lower, "tag_torso" );
	trap_R_AddRefEntityToScene( &upper );

	if ( !playerHeadModel ) {
		return;
	}
	InitRefEntity( &head, playerHeadModel, origin, angles );
	head.frame = 0;
	head.oldframe = 0;
	PositionOnTag( &head, &upper, "tag_head" );
	trap_R_AddRefEntityToScene( &head );
}

static void AddEntitiesToScene( float lerpFrac ) {
	int i;

	for ( i = 0; i < curSnapshot.numEntities; i++ ) {
		const entityState_t *state;
		const entityState_t *prev;
		vec3_t origin;

		state = &curSnapshot.entities[i];

		// Interpolate the origin between snapshots.  entityState
		// origin for a cube is its displacement from the authored
		// brush position, which is exactly what the renderer's
		// inline-model transform expects.
		VectorCopy( state->origin, origin );
		prev = PrevEntity( state->number );
		if ( prev && lerpFrac < 1.0f ) {
			int axis;

			for ( axis = 0; axis < 3; axis++ ) {
				origin[axis] = prev->origin[axis] +
					( state->origin[axis] - prev->origin[axis] ) * lerpFrac;
			}
		}

		if ( state->eType == ET_MOVER ) {
			refEntity_t re;
			vec3_t angles;
			qhandle_t model;

			model = InlineModel( state->modelindex );
			if ( !model ) {
				continue;
			}
			VectorClear( angles );	// cubes never rotate in this toy
			InitRefEntity( &re, model, origin, angles );
			trap_R_AddRefEntityToScene( &re );
		} else if ( state->eType == ET_PLAYER ) {
			// Skip our own body: the camera is inside its head.
			// (Upstream draws it with RF_THIRD_PERSON for mirrors and
			// shadows; we have neither.)
			if ( state->number == clientNum ) {
				continue;
			}
			AddPlayerToScene( state, origin );
		}
		// Everything else (ET_GENERAL, events, ...) is not part of
		// the toy and is ignored.
	}
}

/*
===========================================================================
HUD

DrawStretchPic coordinates are real pixels; the HUD is laid out in the
traditional 640x480 virtual space and scaled by the window size, as
upstream CG_AdjustFrom640 does.  Text uses the bigchars charset: a
16x16 glyph grid in one shader, one quad per character.
===========================================================================
*/

static void DrawPic640( float x, float y, float w, float h,
						float s1, float t1, float s2, float t2,
						qhandle_t shader ) {
	float scaleX, scaleY;

	scaleX = glconfig.vidWidth / 640.0f;
	scaleY = glconfig.vidHeight / 480.0f;
	trap_R_DrawStretchPic( x * scaleX, y * scaleY, w * scaleX, h * scaleY,
						   s1, t1, s2, t2, shader );
}

static void DrawString640( float x, float y, const char *text ) {
	int i;

	if ( !charsetShader ) {
		return;
	}
	for ( i = 0; text[i]; i++ ) {
		int ch, row, col;

		ch = text[i] & 255;
		if ( ch != ' ' ) {
			row = ch >> 4;
			col = ch & 15;
			DrawPic640( x + i * 16, y, 16, 16,
						col * 0.0625f, row * 0.0625f,
						( col + 1 ) * 0.0625f, ( row + 1 ) * 0.0625f,
						charsetShader );
		}
	}
}

static void DrawHUD( void ) {
	float white[4];

	white[0] = white[1] = white[2] = white[3] = 1.0f;
	trap_R_SetColor( white );

	if ( crosshairShader ) {
		DrawPic640( 320 - 12, 240 - 12, 24, 24, 0, 0, 1, 1,
					crosshairShader );
	}
	DrawString640( 16, 16, "PUSH THE CUBE" );

	trap_R_SetColor( NULL );	// back to opaque white for the next frame
}

/*
===========================================================================
CG_DRAW_ACTIVE_FRAME

serverTime is the engine client side's estimate of current engine
server-side time; snapshots
are buffered slightly ahead of it, which is what makes interpolation
between prev and current possible.  stereoView/demoPlayback are
accepted and ignored (prediction during demo playback would be wrong,
but this toy does not play demos).
===========================================================================
*/

static void CGDrawActiveFrame( int serverTime, int stereoView,
							   qboolean demoPlayback ) {
	refdef_t refdef;
	vec3_t viewAngles;
	float lerpFrac;

	(void)stereoView;
	(void)demoPlayback;

	UpdateSnapshots();
	if ( !haveCurSnapshot ) {
		// No snapshot yet (still connecting): draw nothing this frame
		// rather than a scene from a made-up camera.
		return;
	}

	if ( haveViewAngles ) {
		VectorCopy( predictedViewAngles, viewAngles );
	} else {
		VectorCopy( curSnapshot.ps.viewangles, viewAngles );
	}
	UpdatePrediction( &curSnapshot.ps, viewAngles );

	// Where between the previous and current snapshot are we?
	if ( havePrevSnapshot &&
		 curSnapshot.serverTime > prevSnapshot.serverTime ) {
		lerpFrac = ( serverTime - prevSnapshot.serverTime ) /
				   (float)( curSnapshot.serverTime -
							prevSnapshot.serverTime );
		lerpFrac = ClampFloat( lerpFrac, 0, 1 );
	} else {
		lerpFrac = 1.0f;
	}

	// Build the scene.  ClearScene throws away last frame's entities;
	// RenderScene draws the BSP world plus everything we added.
	trap_R_ClearScene();
	AddEntitiesToScene( lerpFrac );

	memset( &refdef, 0, sizeof( refdef ) );
	refdef.x = 0;
	refdef.y = 0;
	refdef.width = glconfig.vidWidth;
	refdef.height = glconfig.vidHeight;
	refdef.fov_x = 90.0f;
	// tan(fov_y/2) = tan(fov_x/2) * height/width, and tan(45) = 1.
	refdef.fov_y = RAD2DEG( 2.0f * atan2( (double)glconfig.vidHeight,
										  (double)glconfig.vidWidth ) );
	// Camera at the predicted origin plus eye height.  viewheight
	// comes from the game module via snapshot (26 standing); fall back if unset.
	VectorCopy( predictedOrigin, refdef.vieworg );
	refdef.vieworg[2] += curSnapshot.ps.viewheight ?
						 curSnapshot.ps.viewheight : DEFAULT_VIEWHEIGHT;
	AnglesToAxis( viewAngles, refdef.viewaxis );
	refdef.time = serverTime;
	// Portal-area visibility bits from the snapshot, so doors/areas the
	// engine's server side says are closed are not drawn through.
	memcpy( refdef.areamask, curSnapshot.areamask,
			sizeof( refdef.areamask ) );

	trap_R_RenderScene( &refdef );

	DrawHUD();
}

/*
===========================================================================
Com_Printf / Com_Error, required by qcommon/q_shared.c (see the game
module for the same pair).
===========================================================================
*/

void QDECL Com_Printf( const char *msg, ... ) {
	va_list argptr;
	char text[1024];

	va_start( argptr, msg );
	Q_vsnprintf( text, sizeof( text ), msg, argptr );
	va_end( argptr );
	trap_Print( text );
}

void QDECL Com_Error( int level, const char *error, ... ) {
	va_list argptr;
	char text[1024];

	(void)level;
	va_start( argptr, error );
	Q_vsnprintf( text, sizeof( text ), error, argptr );
	va_end( argptr );
	trap_Error( text );
}
