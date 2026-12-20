/* Collision differential oracle driver: exercises every CM_* behavior on real
 * and synthetic maps and prints one deterministic summary line per check. */
#include <math.h>
#include "host.h"

extern int c_traces, c_brush_traces, c_patch_traces, c_pointcontents;

static uint32_t rng_state = 0x52C01151u;

static void rng_seed( uint32_t s ) {
	rng_state = s ? s : 1u;
}

static uint32_t rng_u32( void ) {
	uint32_t x = rng_state;
	x ^= x << 13;
	x ^= x >> 17;
	x ^= x << 5;
	rng_state = x;
	return x;
}

static float rng_range( float lo, float hi ) {
	float t = (float)( rng_u32() & 0xFFFFu ) / 65535.0f;
	return lo + t * ( hi - lo );
}

static float clean_f( float v ) {
	if ( v == 0.0f ) {
		return 0.0f;
	}
	return v;
}

static uint32_t fnv_bytes( const void *data, size_t len ) {
	const byte *p = (const byte *)data;
	uint32_t h = 2166136261u;
	size_t i;
	for ( i = 0; i < len; i++ ) {
		h ^= p[i];
		h *= 16777619u;
	}
	return h;
}

static void reset_counters( void ) {
	c_traces = 0;
	c_brush_traces = 0;
	c_patch_traces = 0;
	c_pointcontents = 0;
}

static void print_trace( const char *sec, const char *tag, const trace_t *tr ) {
	printf( "%s %s as=%d ss=%d f=%.5f end=(%.4f,%.4f,%.4f) n=(%.4f,%.4f,%.4f) d=%.4f pt=%d sb=%d sf=%d c=%d e=%d\n",
		sec, tag,
		(int)tr->allsolid, (int)tr->startsolid,
		clean_f( tr->fraction ),
		clean_f( tr->endpos[0] ), clean_f( tr->endpos[1] ), clean_f( tr->endpos[2] ),
		clean_f( tr->plane.normal[0] ), clean_f( tr->plane.normal[1] ), clean_f( tr->plane.normal[2] ),
		clean_f( tr->plane.dist ),
		(int)tr->plane.type, (int)tr->plane.signbits,
		tr->surfaceFlags, tr->contents, tr->entityNum );
}

static int debug_poly_count;
static uint32_t debug_poly_hash;

static void record_debug_poly( int color, int numPoints, float *points ) {
	int i;
	debug_poly_count++;
	debug_poly_hash = ( debug_poly_hash * 16777619u ) ^ (uint32_t)color;
	debug_poly_hash = ( debug_poly_hash * 16777619u ) ^ (uint32_t)numPoints;
	for ( i = 0; i < numPoints * 3; i++ ) {
		int q = (int)lrintf( points[i] * 100.0f );
		debug_poly_hash = ( debug_poly_hash * 16777619u ) ^ (uint32_t)q;
	}
}

static void exercise_map( const char *sec, const char *label, const char *path,
						  int num_random_traces, int check_debug ) {
	int checksum = 0, checksum2 = 0;
	vec3_t world_mins, world_maxs;
	int num_clusters, num_models, i;
	const char *ent;
	int mask_all = 0x7FFFFFFF;
	vec3_t player_mins = { -15.0f, -15.0f, -24.0f };
	vec3_t player_maxs = {  15.0f,  15.0f,  32.0f };
	vec3_t asym_mins   = {  -8.0f, -12.0f, -20.0f };
	vec3_t asym_maxs   = {  14.0f,  10.0f,  36.0f };
	vec3_t zero_vec    = {   0.0f,   0.0f,   0.0f };

	Host_ResetHunk();
	reset_counters();
	Cvar_Set( "cm_noAreas", "0" );
	Cvar_Set( "cm_noCurves", "0" );
	Cvar_Set( "cm_playerCurveClip", "1" );
	Cvar_Set( "r_debugSurfaceUpdate", "1" );

	if ( setjmp( hostError ) ) {
		printf( "%s %s load_error %s\n", sec, label, hostErrorText );
		return;
	}

	CM_LoadMap( path, qfalse, &checksum );
	CM_LoadMap( path, qtrue, &checksum2 ); /* cached clientload */

	num_clusters = CM_NumClusters();
	num_models = CM_NumInlineModels();
	ent = CM_EntityString();
	printf( "%s %s meta cs=%08x cs2=%08x cl=%d sm=%d ent=%08x\n",
		sec, label, (unsigned)checksum, (unsigned)checksum2,
		num_clusters, num_models,
		ent ? fnv_bytes( ent, strlen( ent ) ) : 0u );

	for ( i = 0; i < num_models && i < 16; i++ ) {
		vec3_t bmin, bmax;
		clipHandle_t h = CM_InlineModel( i );
		CM_ModelBounds( h, bmin, bmax );
		if ( i == 0 ) {
			VectorCopy( bmin, world_mins );
			VectorCopy( bmax, world_maxs );
		}
		printf( "%s %s model%d h=%d min=(%.2f,%.2f,%.2f) max=(%.2f,%.2f,%.2f)\n",
			sec, label, i, h,
			clean_f( bmin[0] ), clean_f( bmin[1] ), clean_f( bmin[2] ),
			clean_f( bmax[0] ), clean_f( bmax[1] ), clean_f( bmax[2] ) );
	}

	/* PVS checks across valid and out-of-range clusters */
	if ( num_clusters > 0 ) {
		int pvs_len = ( num_clusters + 7 ) >> 3;
		int step = num_clusters > 32 ? num_clusters / 32 : 1;
		uint32_t pvs_acc = 2166136261u;
		for ( i = -1; i <= num_clusters; i += ( i < 0 ? 1 : step ) ) {
			byte *row = CM_ClusterPVS( i );
			uint32_t h = row ? fnv_bytes( row, (size_t)pvs_len ) : 0u;
			pvs_acc = ( pvs_acc * 16777619u ) ^ h;
		}
		printf( "%s %s pvs_hash=%08x\n", sec, label, pvs_acc );
	}

	/* Deterministic point leaf / cluster / area / contents samples */
	rng_seed( 0x10203040u ^ fnv_bytes( label, strlen( label ) ) );
	{
		uint32_t leaf_hash = 2166136261u;
		uint32_t cont_hash = 2166136261u;
		for ( i = 0; i < 128; i++ ) {
			vec3_t p;
			int leaf, cl, ar, c;
			p[0] = rng_range( world_mins[0], world_maxs[0] );
			p[1] = rng_range( world_mins[1], world_maxs[1] );
			p[2] = rng_range( world_mins[2], world_maxs[2] );
			leaf = CM_PointLeafnum( p );
			cl = CM_LeafCluster( leaf );
			ar = CM_LeafArea( leaf );
			c = CM_PointContents( p, 0 );
			leaf_hash = ( leaf_hash * 16777619u ) ^ (uint32_t)( leaf * 31 + cl * 7 + ar );
			cont_hash = ( cont_hash * 16777619u ) ^ (uint32_t)c;
		}
		printf( "%s %s points leaf=%08x cont=%08x pc=%d\n",
			sec, label, leaf_hash, cont_hash, c_pointcontents );
	}

	/* BoxLeafnums: full + overflowing small buffer to verify lastLeaf */
	{
		int full[128], tiny[4];
		int last_full = -99, last_tiny = -99;
		vec3_t qmin, qmax;
		int nf, nt;
		for ( i = 0; i < 3; i++ ) {
			float mid = 0.5f * ( world_mins[i] + world_maxs[i] );
			float span = 0.25f * ( world_maxs[i] - world_mins[i] );
			qmin[i] = mid - span;
			qmax[i] = mid + span;
		}
		nf = CM_BoxLeafnums( qmin, qmax, full, 128, &last_full );
		nt = CM_BoxLeafnums( qmin, qmax, tiny, 4, &last_tiny );
		printf( "%s %s boxleafs nf=%d lf=%d hf=%08x nt=%d lt=%d ht=%08x\n",
			sec, label, nf, last_full, fnv_bytes( full, (size_t)nf * sizeof( int ) ),
			nt, last_tiny, fnv_bytes( tiny, (size_t)nt * sizeof( int ) ) );
	}

	/* Random sweeps: box, point (NULL and zero), capsule, zero-length, start-in-solid */
	reset_counters();
	{
		int hits = 0, solid_starts = 0, all_solids = 0;
		for ( i = 0; i < num_random_traces; i++ ) {
			vec3_t start, end;
			trace_t tr;
			int mode = i % 7;
			int capsule = ( mode == 2 || mode == 5 );
			float *bmin = player_mins, *bmax = player_maxs;

			start[0] = rng_range( world_mins[0], world_maxs[0] );
			start[1] = rng_range( world_mins[1], world_maxs[1] );
			start[2] = rng_range( world_mins[2], world_maxs[2] );
			if ( mode == 3 || mode == 5 ) {
				/* Zero-length position test */
				VectorCopy( start, end );
			} else {
				end[0] = start[0] + rng_range( -400.0f, 400.0f );
				end[1] = start[1] + rng_range( -400.0f, 400.0f );
				end[2] = start[2] + rng_range( -400.0f, 400.0f );
			}
			if ( mode == 1 ) {
				bmin = NULL;
				bmax = NULL;
			} else if ( mode == 4 ) {
				bmin = zero_vec;
				bmax = zero_vec;
			} else if ( mode == 6 ) {
				bmin = asym_mins;
				bmax = asym_maxs;
			}
			CM_BoxTrace( &tr, start, end, bmin, bmax, 0, mask_all, capsule );
			if ( tr.fraction < 1.0f ) hits++;
			if ( tr.startsolid ) solid_starts++;
			if ( tr.allsolid ) all_solids++;
			if ( i < 24 || ( i % 17 == 0 ) ) {
				char tag[32];
				Com_sprintf( tag, sizeof( tag ), "%s_sw%d", label, i );
				print_trace( sec, tag, &tr );
			}
		}
		printf( "%s %s sweep_summary n=%d hits=%d ss=%d as=%d ct=%d cb=%d cp=%d\n",
			sec, label, num_random_traces, hits, solid_starts, all_solids,
			c_traces, c_brush_traces, c_patch_traces );
	}

	/* Cvar toggle checks: cm_noCurves=1 and cm_playerCurveClip=0 */
	{
		vec3_t s, e;
		trace_t t_norm, t_nocurve, t_nopclip;
		s[0] = 0.5f * ( world_mins[0] + world_maxs[0] );
		s[1] = 0.5f * ( world_mins[1] + world_maxs[1] );
		s[2] = world_maxs[2];
		e[0] = s[0];
		e[1] = s[1];
		e[2] = world_mins[2];
		CM_BoxTrace( &t_norm, s, e, NULL, NULL, 0, mask_all, qfalse );
		Cvar_Set( "cm_noCurves", "1" );
		CM_BoxTrace( &t_nocurve, s, e, NULL, NULL, 0, mask_all, qfalse );
		Cvar_Set( "cm_noCurves", "0" );
		Cvar_Set( "cm_playerCurveClip", "0" );
		CM_BoxTrace( &t_nopclip, s, e, NULL, NULL, 0, mask_all, qfalse );
		Cvar_Set( "cm_playerCurveClip", "1" );
		print_trace( sec, "cv_norm", &t_norm );
		print_trace( sec, "cv_nocurve", &t_nocurve );
		print_trace( sec, "cv_nopclip", &t_nopclip );
	}

	/* Transformed submodel traces (translated & rotated, box & capsule) and point contents */
	for ( i = 1; i < num_models && i <= 6; i++ ) {
		clipHandle_t h = CM_InlineModel( i );
		vec3_t mmin, mmax, origin, angles, s, e;
		trace_t tr;
		int pc;
		CM_ModelBounds( h, mmin, mmax );
		origin[0] = 100.0f * (float)i;
		origin[1] = -40.0f;
		origin[2] = 25.0f;
		angles[0] = 15.0f * (float)i;
		angles[1] = 37.5f * (float)i;
		angles[2] = -22.0f;

		s[0] = origin[0] + mmin[0] - 80.0f;
		s[1] = origin[1] + 0.5f * ( mmin[1] + mmax[1] );
		s[2] = origin[2] + 0.5f * ( mmin[2] + mmax[2] );
		e[0] = origin[0] + mmax[0] + 80.0f;
		e[1] = s[1] + 5.0f;
		e[2] = s[2] - 3.0f;

		CM_TransformedBoxTrace( &tr, s, e, asym_mins, asym_maxs, h, mask_all, origin, angles, qfalse );
		{
			char tag[32];
			Com_sprintf( tag, sizeof( tag ), "%s_sub%d_box", label, i );
			print_trace( sec, tag, &tr );
		}
		CM_TransformedBoxTrace( &tr, s, e, player_mins, player_maxs, h, mask_all, origin, angles, qtrue );
		{
			char tag[32];
			Com_sprintf( tag, sizeof( tag ), "%s_sub%d_cap", label, i );
			print_trace( sec, tag, &tr );
		}
		/* Zero-length inside rotated submodel */
		CM_TransformedBoxTrace( &tr, origin, origin, asym_mins, asym_maxs, h, mask_all, origin, angles, qtrue );
		{
			char tag[32];
			Com_sprintf( tag, sizeof( tag ), "%s_sub%d_pos", label, i );
			print_trace( sec, tag, &tr );
		}
		pc = CM_TransformedPointContents( origin, h, origin, angles );
		{
			vec3_t off = { origin[0] + 0.5f * ( mmin[0] + mmax[0] ) + 12.0f,
						   origin[1] + 0.5f * ( mmin[1] + mmax[1] ) + 4.0f,
						   origin[2] + 0.5f * ( mmin[2] + mmax[2] ) };
			int pc_off = CM_TransformedPointContents( off, h, origin, angles );
			printf( "%s %s sub%d_pc=%d,%d\n", sec, label, i, pc, pc_off );
		}
	}

	/* Temp box model: negative face plane types, rotation ignored, point contents */
	{
		vec3_t tmin = { -16.0f, -20.0f, -24.0f };
		vec3_t tmax = {  16.0f,  20.0f,  32.0f };
		vec3_t bmin, bmax;
		vec3_t org = { 10.0f, 20.0f, 30.0f };
		vec3_t ang = { 30.0f, 45.0f, 60.0f };
		clipHandle_t bh = CM_TempBoxModel( tmin, tmax, qfalse );
		trace_t tr;
		int axis;
		CM_ModelBounds( bh, bmin, bmax );
		printf( "%s %s tbox h=%d min=(%.1f,%.1f,%.1f) max=(%.1f,%.1f,%.1f)\n",
			sec, label, bh, bmin[0], bmin[1], bmin[2], bmax[0], bmax[1], bmax[2] );
		for ( axis = 0; axis < 6; axis++ ) {
			vec3_t s = { 0.0f, 0.0f, 0.0f }, e = { 0.0f, 0.0f, 0.0f };
			s[axis >> 1] = ( axis & 1 ) ? -100.0f : 100.0f;
			CM_BoxTrace( &tr, s, e, NULL, NULL, bh, CONTENTS_BODY, qfalse );
			{
				char tag[32];
				Com_sprintf( tag, sizeof( tag ), "%s_tb%d", label, axis );
				print_trace( sec, tag, &tr );
			}
		}
		{
			vec3_t s = { -90.0f, 20.0f, 30.0f }, e = { 110.0f, 20.0f, 30.0f };
			CM_TransformedBoxTrace( &tr, s, e, player_mins, player_maxs, bh, CONTENTS_BODY, org, ang, qtrue );
			print_trace( sec, "tbox_rot_cap", &tr );
			CM_TransformedBoxTrace( &tr, org, org, player_mins, player_maxs, bh, CONTENTS_BODY, org, ang, qfalse );
			print_trace( sec, "tbox_pos", &tr );
			printf( "%s %s tbox_pc=%d,%d\n", sec, label,
				CM_PointContents( zero_vec, bh ),
				CM_TransformedPointContents( org, bh, org, ang ) );
		}
	}

	if ( check_debug ) {
		/* Debug surface: first r_debugSurface=2 (bot delegation), then r_debugSurface=1 */
		hostBotDebugCalls = 0;
		hostBotDebugLastVal = -1;
		Cvar_Set( "r_debugSurface", "2" );
		CM_DrawDebugSurface( record_debug_poly );
		printf( "%s %s dbg_bot calls=%d val=%d\n", sec, label, hostBotDebugCalls, hostBotDebugLastVal );

		debug_poly_count = 0;
		debug_poly_hash = 2166136261u;
		Cvar_Set( "r_debugSurface", "1" );
		Cvar_Set( "cm_debugSize", "2" );
		CM_DrawDebugSurface( record_debug_poly );
		printf( "%s %s dbg_patch count=%d hash=%08x\n", sec, label, debug_poly_count, debug_poly_hash );
	}
}

static void run_synth( const char *corpus_dir ) {
	char path[1024];
	trace_t tr;
	vec3_t player_mins = { -15.0f, -15.0f, -24.0f };
	vec3_t player_maxs = {  15.0f,  15.0f,  32.0f };
	byte bits[32];
	int nb;

	Com_sprintf( path, sizeof( path ), "%s/synth_world.bsp", corpus_dir );
	exercise_map( "synth", "main", path, 140, 1 );

	/* Targeted patch sweeps (dome + wrapped cylinder) with box, point, capsule, zero-length */
	{
		vec3_t s1 = { 0.0f, 0.0f, 100.0f }, e1 = { 0.0f, 0.0f, -100.0f };
		vec3_t s2 = { -160.0f, -96.0f, 0.0f }, e2 = { -30.0f, -96.0f, 0.0f };
		vec3_t s3 = { 0.0f, 0.0f, 20.0f };
		CM_BoxTrace( &tr, s1, e1, NULL, NULL, 0, 1, qfalse );
		print_trace( "synth", "dome_pt", &tr );
		CM_BoxTrace( &tr, s1, e1, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "dome_box", &tr );
		CM_BoxTrace( &tr, s1, e1, player_mins, player_maxs, 0, 1, qtrue );
		print_trace( "synth", "dome_cap", &tr );
		CM_BoxTrace( &tr, s3, s3, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "dome_zero_box", &tr );
		CM_BoxTrace( &tr, s3, s3, NULL, NULL, 0, 1, qfalse );
		print_trace( "synth", "dome_zero_pt", &tr );
		CM_BoxTrace( &tr, s2, e2, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "cyl_box", &tr );
		CM_BoxTrace( &tr, s2, e2, player_mins, player_maxs, 0, 1, qtrue );
		print_trace( "synth", "cyl_cap", &tr );
		Cvar_Set( "cm_playerCurveClip", "0" );
		CM_BoxTrace( &tr, s1, e1, NULL, NULL, 0, 1, qfalse );
		print_trace( "synth", "dome_pt_noclip", &tr );
		Cvar_Set( "cm_playerCurveClip", "1" );
		Cvar_Set( "cm_noCurves", "1" );
		CM_BoxTrace( &tr, s1, e1, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "dome_box_nocurve", &tr );
		Cvar_Set( "cm_noCurves", "0" );
	}

	/* Beveled wedge brush sweeps + start-in-solid + off-center rotated point contents + tiny steps */
	{
		vec3_t s1 = { 160.0f, 160.0f, 80.0f }, e1 = { 40.0f, 40.0f, -10.0f };
		vec3_t s2 = { 60.0f, 60.0f, 0.0f }, e2 = { 70.0f, 70.0f, 5.0f };
		vec3_t s3 = { 60.0f, 60.0f, 0.0f }, e3 = { 200.0f, 200.0f, 100.0f };
		vec3_t s_tiny = { 31.8f, 60.0f, 0.0f }, e_tiny = { 32.1f, 60.0f, 0.0f };
		vec3_t sub_org = { 10.0f, 20.0f, 30.0f };
		vec3_t sub_ang = { 0.0f, 90.0f, 0.0f };
		vec3_t probe_rot_in  = { 10.0f, 40.0f, 30.0f }; /* local (20, 0, 0) when rotated 90 deg yaw */
		vec3_t probe_rot_out = { 30.0f, 20.0f, 30.0f }; /* local (0, -20, 0) when rotated 90 deg yaw */
		CM_BoxTrace( &tr, s1, e1, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "wedge_box", &tr );
		CM_BoxTrace( &tr, s1, e1, player_mins, player_maxs, 0, 1, qtrue );
		print_trace( "synth", "wedge_cap", &tr );
		CM_BoxTrace( &tr, s2, e2, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "wedge_allsolid", &tr );
		CM_BoxTrace( &tr, s3, e3, player_mins, player_maxs, 0, 1, qfalse );
		print_trace( "synth", "wedge_startsolid_out", &tr );
		CM_BoxTrace( &tr, s_tiny, e_tiny, NULL, NULL, 0, 1, qfalse );
		print_trace( "synth", "wedge_tiny_step", &tr );
		printf( "synth rot_pc in=%d out=%d\n",
			CM_TransformedPointContents( probe_rot_in, 1, sub_org, sub_ang ),
			CM_TransformedPointContents( probe_rot_out, 1, sub_org, sub_ang ) );
	}

	/* Debug surface after definite patch hit */
	debug_poly_count = 0;
	debug_poly_hash = 2166136261u;
	Cvar_Set( "r_debugSurface", "1" );
	Cvar_Set( "cm_debugSize", "2" );
	CM_DrawDebugSurface( record_debug_poly );
	printf( "synth dbg_after_hit count=%d hash=%08x\n", debug_poly_count, debug_poly_hash );

	/* Area portals: open, double-open refcount, transitive connectivity, write bits, union, cm_noAreas, errors */
	printf( "synth areas_init %d %d %d %d\n",
		CM_AreasConnected( 0, 0 ), CM_AreasConnected( 0, 1 ),
		CM_AreasConnected( -1, 0 ), CM_AreasConnected( 1, 2 ) );
	CM_AdjustAreaPortalState( 0, 1, qtrue );
	CM_AdjustAreaPortalState( 0, 1, qtrue );
	CM_AdjustAreaPortalState( 1, 2, qtrue );
	CM_AdjustAreaPortalState( -1, 2, qtrue ); /* ignored */
	printf( "synth areas_open %d %d %d\n",
		CM_AreasConnected( 0, 2 ), CM_AreasConnected( 0, 3 ), CM_AreasConnected( 1, 2 ) );

	memset( bits, 0, sizeof( bits ) );
	nb = CM_WriteAreaBits( bits, 0 );
	printf( "synth areabits_0 n=%d b0=%02x\n", nb, bits[0] );
	/* OR second viewpoint into same buffer without clearing */
	nb = CM_WriteAreaBits( bits, 3 );
	printf( "synth areabits_0_or_3 n=%d b0=%02x\n", nb, bits[0] );
	memset( bits, 0, sizeof( bits ) );
	nb = CM_WriteAreaBits( bits, -1 );
	printf( "synth areabits_neg1 n=%d b0=%02x\n", nb, bits[0] );

	/* Closing once leaves refcount 1 -> still connected; second close disconnects */
	CM_AdjustAreaPortalState( 0, 1, qfalse );
	printf( "synth areas_close1 %d\n", CM_AreasConnected( 0, 1 ) );
	CM_AdjustAreaPortalState( 0, 1, qfalse );
	printf( "synth areas_close2 %d %d\n", CM_AreasConnected( 0, 1 ), CM_AreasConnected( 1, 2 ) );

	Cvar_Set( "cm_noAreas", "1" );
	printf( "synth areas_noareas %d %d\n",
		CM_AreasConnected( 0, 3 ), CM_AreasConnected( -1, 99 ) );
	memset( bits, 0, sizeof( bits ) );
	nb = CM_WriteAreaBits( bits, 0 );
	printf( "synth areabits_noareas n=%d b0=%02x\n", nb, bits[0] );
	Cvar_Set( "cm_noAreas", "0" );

	if ( setjmp( hostError ) ) {
		printf( "synth area_err_neg %s\n", hostErrorText );
	} else {
		CM_AdjustAreaPortalState( 0, 1, qfalse );
		printf( "synth area_err_neg NONE\n" );
	}
	if ( setjmp( hostError ) ) {
		printf( "synth area_err_oob %s\n", hostErrorText );
	} else {
		CM_AdjustAreaPortalState( 0, 99, qtrue );
		printf( "synth area_err_oob NONE\n" );
	}
	if ( setjmp( hostError ) ) {
		printf( "synth area_conn_oob %s\n", hostErrorText );
	} else {
		CM_AreasConnected( 0, 99 );
		printf( "synth area_conn_oob NONE\n" );
	}
}

static void run_unvised( const char *corpus_dir ) {
	char path[1024];
	int checksum = 0;
	byte *pvs;
	Com_sprintf( path, sizeof( path ), "%s/unvised.bsp", corpus_dir );
	Host_ResetHunk();
	CM_LoadMap( path, qfalse, &checksum );
	pvs = CM_ClusterPVS( 0 );
	printf( "unvised cl=%d pvs0=%08x pvs3=%08x pvs_neg=%08x\n",
		CM_NumClusters(),
		pvs ? fnv_bytes( pvs, 32 ) : 0u,
		CM_ClusterPVS( 3 ) ? fnv_bytes( CM_ClusterPVS( 3 ), 32 ) : 0u,
		CM_ClusterPVS( -1 ) ? fnv_bytes( CM_ClusterPVS( -1 ), 32 ) : 0u );
}

static void run_capsule( const char *corpus_dir ) {
	char path[1024];
	int checksum = 0;
	trace_t tr;
	vec3_t mmin = { -15.0f, -15.0f, -24.0f };
	vec3_t mmax = {  15.0f,  15.0f,  32.0f };
	vec3_t org = { 50.0f, 10.0f, 5.0f };
	vec3_t ang0 = { 0.0f, 0.0f, 0.0f };
	vec3_t ang1 = { 10.0f, 35.0f, -15.0f };

	/* First check handle errors on a small map (unvised.bsp has 1 submodel) */
	Com_sprintf( path, sizeof( path ), "%s/unvised.bsp", corpus_dir );
	Host_ResetHunk();
	CM_LoadMap( path, qfalse, &checksum );
	{
		int bads[] = { -2, 254, 300 };
		int k;
		for ( k = 0; k < 3; k++ ) {
			vec3_t a, b;
			if ( setjmp( hostError ) ) {
				printf( "capsule bad_handle_%d %s\n", bads[k], hostErrorText );
			} else {
				CM_ModelBounds( bads[k], a, b );
				printf( "capsule bad_handle_%d NONE\n", bads[k] );
			}
		}
	}

	/* Now load the 255-submodel map so handle 254 (CAPSULE_MODEL_HANDLE) resolves! */
	Com_sprintf( path, sizeof( path ), "%s/capsule_255.bsp", corpus_dir );
	Host_ResetHunk();
	CM_LoadMap( path, qfalse, &checksum );
	{
		vec3_t s_cyl = { -60.0f, 0.0f, 0.0f }, e_cyl = { 60.0f, 0.0f, 0.0f };
		vec3_t s_top = { -40.0f, 0.0f, 45.0f }, e_top = { 40.0f, 0.0f, 45.0f };
		vec3_t s_bot = { 0.0f, -50.0f, -45.0f }, e_bot = { 0.0f, 50.0f, -45.0f };
		vec3_t s_in  = { 0.0f, 0.0f, 0.0f };
		vec3_t s_tr  = { -20.0f, 10.0f, 5.0f }, e_tr = { 120.0f, 10.0f, 5.0f };

		/* Capsule vs capsule: cylinder hit, top sphere hit, bottom sphere hit, inside, zero-length */
		CM_BoxTrace( &tr, s_cyl, e_cyl, mmin, mmax, 254, CONTENTS_BODY, qtrue );
		print_trace( "capsule", "cap_cap_cyl", &tr );
		CM_BoxTrace( &tr, s_top, e_top, mmin, mmax, 254, CONTENTS_BODY, qtrue );
		print_trace( "capsule", "cap_cap_top", &tr );
		CM_BoxTrace( &tr, s_bot, e_bot, mmin, mmax, 254, CONTENTS_BODY, qtrue );
		print_trace( "capsule", "cap_cap_bot", &tr );
		CM_BoxTrace( &tr, s_in, e_cyl, mmin, mmax, 254, CONTENTS_BODY, qtrue );
		print_trace( "capsule", "cap_cap_in", &tr );
		CM_BoxTrace( &tr, s_in, s_in, mmin, mmax, 254, CONTENTS_BODY, qtrue );
		print_trace( "capsule", "cap_cap_pos", &tr );
		CM_TransformedBoxTrace( &tr, s_tr, e_tr, mmin, mmax, 254, CONTENTS_BODY, org, ang0, qtrue );
		print_trace( "capsule", "cap_cap_trans", &tr );

		/* BBox vs capsule: sweep, zero-length, rotated */
		CM_BoxTrace( &tr, s_cyl, e_cyl, mmin, mmax, 254, CONTENTS_BODY, qfalse );
		print_trace( "capsule", "box_cap_sweep", &tr );
		CM_BoxTrace( &tr, s_in, s_in, mmin, mmax, 254, CONTENTS_BODY, qfalse );
		print_trace( "capsule", "box_cap_pos", &tr );
		CM_TransformedBoxTrace( &tr, s_tr, e_tr, mmin, mmax, 254, CONTENTS_BODY, org, ang1, qfalse );
		print_trace( "capsule", "box_cap_rot", &tr );
	}
}

static void run_errors( const char *corpus_dir ) {
	static const char *const bad_files[] = {
		"bad_version.bsp",
		"bad_no_shaders.bsp",
		"bad_brush_shader.bsp",
		"bad_even_patch.bsp",
		"bad_max_submodels.bsp",
		"does_not_exist.bsp"
	};
	int checksum = 0, k;
	vec3_t p = { 1.0f, 2.0f, 3.0f }, q = { 10.0f, 20.0f, 30.0f };
	trace_t tr;

	/* Unloaded map behavior after CM_ClearMap */
	CM_ClearMap();
	printf( "errors clear cl=%d sm=%d leaf=%d pc=%d ent=%d pvs=%d\n",
		CM_NumClusters(), CM_NumInlineModels(),
		CM_PointLeafnum( p ), CM_PointContents( p, 0 ),
		CM_EntityString() != NULL, CM_ClusterPVS( 0 ) != NULL );

	/* BOX_MODEL_HANDLE works on unloaded map and returns default trace */
	CM_BoxTrace( &tr, p, q, NULL, NULL, 255, CONTENTS_BODY, qfalse );
	print_trace( "errors", "clear_box_trace", &tr );

	if ( setjmp( hostError ) ) {
		printf( "errors null_name %s\n", hostErrorText );
	} else {
		CM_LoadMap( "", qfalse, &checksum );
		printf( "errors null_name NONE\n" );
	}

	for ( k = 0; k < (int)( sizeof( bad_files ) / sizeof( bad_files[0] ) ); k++ ) {
		char path[1024];
		Com_sprintf( path, sizeof( path ), "%s/%s", corpus_dir, bad_files[k] );
		Host_ResetHunk();
		if ( setjmp( hostError ) ) {
			/* Strip directory prefix from error message so both builds match cleanly */
			printf( "errors %s %s\n", bad_files[k], hostErrorText );
		} else {
			CM_LoadMap( path, qfalse, &checksum );
			printf( "errors %s NONE\n", bad_files[k] );
		}
	}
}

int main( int argc, char **argv ) {
	const char *corpus_dir;
	const char *section;
	int i;

	if ( argc < 4 ) {
		fprintf( stderr, "usage: driver <fault> <corpus_dir> <section|all> [map.bsp ...]\n" );
		return 2;
	}
	hostFault = atoi( argv[1] );
	corpus_dir = argv[2];
	section = argv[3];
	Host_Init();
	Host_SetMapRoot( corpus_dir );

	if ( !strcmp( section, "all" ) || !strcmp( section, "world" ) ) {
		for ( i = 4; i < argc; i++ ) {
			const char *slash = strrchr( argv[i], '/' );
			const char *label = slash ? slash + 1 : argv[i];
			exercise_map( "world", label, argv[i], 300, 1 );
		}
		printf( "world total: %d maps\n", argc - 4 );
	}
	if ( !strcmp( section, "all" ) || !strcmp( section, "synth" ) ) {
		run_synth( corpus_dir );
	}
	if ( !strcmp( section, "all" ) || !strcmp( section, "unvised" ) ) {
		run_unvised( corpus_dir );
	}
	if ( !strcmp( section, "all" ) || !strcmp( section, "capsule" ) ) {
		run_capsule( corpus_dir );
	}
	if ( !strcmp( section, "all" ) || !strcmp( section, "errors" ) ) {
		run_errors( corpus_dir );
	}
	return 0;
}
