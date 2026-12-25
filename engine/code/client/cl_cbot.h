/*
 * idtech3-wasm: the cbot client shim (cl_cbot.c) and the facts it
 * hands the binder. Layouts mirror binder/src/cbot.rs and
 * rust/runtime/src/cbot_host.rs; keep the three in step. The seam
 * is debt for 7.2 Client host and network channel, which deletes
 * this file and calls the runtime host directly.
 */
#ifndef CL_CBOT_H
#define CL_CBOT_H

#include <stddef.h>
#include <stdint.h>
#include "../qcommon/q_shared.h"

typedef struct {
	int32_t		kind;
	int32_t		time;
	int32_t		duration;
	float		base[3];
	float		delta[3];
} idt3_cbot_trajectory_t;

typedef struct {
	int32_t		client_num;
	int32_t		command_time;
	float		origin[3];
	float		velocity[3];
	float		view_angles[3];
	int32_t		health;
	int32_t		armor;
	int32_t		team;
	int32_t		weapon;
	int32_t		weapon_state;
	int32_t		weapons;
	int32_t		ammo[16];
	int32_t		powerups[16];
	int32_t		pm_type;
	int32_t		pm_flags;
	int32_t		ground_entity;
	int32_t		view_height;
} idt3_cbot_player_t;

typedef struct {
	int32_t		number;
	int32_t		entity_type;
	int32_t		flags;
	idt3_cbot_trajectory_t pos;
	idt3_cbot_trajectory_t apos;
	float		origin[3];
	float		angles[3];
	int32_t		model_index;
	int32_t		client_num;
	int32_t		solid;
	int32_t		event;
	int32_t		event_parm;
	int32_t		powerups;
	int32_t		weapon;
	int32_t		ground_entity;
} idt3_cbot_entity_t;

/* Pointers are valid only during the binder call and point into
 * this frame's stack copies or the gamestate configstrings. */
typedef struct {
	int32_t		enabled;
	int32_t		debug;
	int32_t		fault;		/* 0 none, 1 inject, 2 still, 3 blind, 4 no-nav */
	int32_t		seed_setting;
	int32_t		harness_seed;
	int32_t		active;
	int32_t		server_time;
	int32_t		snapshot_time;
	int32_t		server_id;
	int32_t		no_curves;
	int32_t		point_curve_clip;
	int32_t		record_debug;
	const unsigned char *map_name;
	int32_t		map_name_len;
	const unsigned char *items_present;
	int32_t		items_present_len;
	const unsigned char *flag_status;
	int32_t		flag_status_len;
	int32_t		scores[2];
	int32_t		warmup_time;
	int32_t		intermission;
	idt3_cbot_player_t me;
	const idt3_cbot_entity_t *entities;
	int32_t		entity_count;
} idt3_cbot_facts_t;

typedef struct {
	int32_t		has_intent;
	int32_t		reset;
	int32_t		fault_bypass;
	uint32_t	seed_lo;
	uint32_t	seed_hi;
	uint32_t	decides;
	uint32_t	intents;
	float		view_angles[3];
	int32_t		buttons;
	int32_t		weapon;
	int32_t		forward;
	int32_t		right;
	int32_t		up;
	uint32_t	nav_areas_visited;
	uint32_t	nav_areas_total;
	uint32_t	nav_travel_mask;
	uint32_t	nav_goal_arrivals;
	int32_t		nav_state;	/* 0 no graph, 1 routing, 2 no-nav fault */
	float		nav_goal[3];
	float		nav_waypoint[3];
	uint32_t	nav_route_step;
	uint32_t	nav_route_steps;
	uint32_t	fire_cmds;
	uint32_t	fire_los_cmds;
	uint32_t	aim_le2;
	uint32_t	aim_le5;
	uint32_t	aim_gt5;
	uint32_t	blocked_aim;
	uint32_t	switches_completed;
	int32_t		frame_target;
	float		frame_range;
	float		frame_aim_err;
	int32_t		frame_los;
	int32_t		frame_fire;
	int32_t		frame_blocked;
	int32_t		frame_desired;
	int32_t		st_goal_kind;
	int32_t		st_goal_entity;
	float		st_goal_origin[3];
	int32_t		st_goal_until;
	float		st_route_goal[3];
	int32_t		st_route_until;
	int32_t		st_repath_at;
	int32_t		st_target;
	int32_t		st_last_seen;
	float		st_aim[2];
	float		st_aim_error[2];
	int32_t		st_desired_until;
	int32_t		st_next_switch;
	float		st_anchor[3];
	int32_t		st_anchor_at;
	uint32_t		st_stuck_count;
	int32_t		st_recovery_until;
	float		st_recovery_yaw;
	int32_t		st_recovery_back;
	uint32_t		st_blacklist;
	float		st_roam_yaw;
	float		st_roam_pitch;
	int32_t		st_roam_until;
	int32_t		st_area;
	uint32_t		st_visited;
	uint32_t		st_rng_lo;
} idt3_cbot_answer_t;

typedef struct {
	int32_t		loaded;
	uint32_t	areas;
	uint32_t	goals;
	int32_t		checksum_match;	/* -1 unknown, 0 mismatch, 1 match */
} idt3_cbot_nav_answer_t;

_Static_assert( sizeof( idt3_cbot_player_t ) == 212
	&& offsetof( idt3_cbot_player_t, view_angles ) == 32
	&& offsetof( idt3_cbot_player_t, ammo ) == 68
	&& offsetof( idt3_cbot_player_t, powerups ) == 132
	&& offsetof( idt3_cbot_player_t, pm_type ) == 196,
	"PlayerFacts in rust/runtime/src/cbot_host.rs" );
_Static_assert( sizeof( idt3_cbot_entity_t ) == 140
	&& offsetof( idt3_cbot_entity_t, pos ) == 12
	&& offsetof( idt3_cbot_entity_t, apos ) == 48
	&& offsetof( idt3_cbot_entity_t, origin ) == 84
	&& offsetof( idt3_cbot_entity_t, model_index ) == 108
	&& offsetof( idt3_cbot_entity_t, solid ) == 116,
	"EntityFacts in rust/runtime/src/cbot_host.rs" );
_Static_assert( sizeof( idt3_cbot_facts_t ) == 308
	&& offsetof( idt3_cbot_facts_t, me ) == 88
	&& offsetof( idt3_cbot_facts_t, entities ) == 300,
	"CFacts in binder/src/cbot.rs" );
_Static_assert( sizeof( idt3_cbot_answer_t ) == 304
	&& offsetof( idt3_cbot_answer_t, view_angles ) == 28
	&& offsetof( idt3_cbot_answer_t, nav_areas_visited ) == 60,
	"CAnswer in binder/src/cbot.rs" );
_Static_assert( sizeof( idt3_cbot_nav_answer_t ) == 16,
	"CNavAnswer in binder/src/cbot.rs" );

/* One cbot decision for this frame. Returns qtrue when the answer
 * carries an intent CL_CreateCmd should stamp instead of sampling
 * keyboard, mouse, and joystick. Default off (cl_cbot unset or 0)
 * returns qfalse without crossing into Rust. */
qboolean CL_CbotIntent( idt3_cbot_answer_t *answer );

#endif
