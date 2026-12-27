/*
 * idtech3-wasm: the Rust server host behind the flip (M3.11).
 * Design: docs/architecture.md, Server host. The layouts mirror
 * binder/src/server_host.rs and are asserted on both sides.
 * Every crossing is listed in binder/seams.toml.
 */
#ifndef SV_RUST_H
#define SV_RUST_H

#include "../qcommon/console_rust.h"

/* One console line as spans into the answer arena. */
typedef struct {
	int developer;
	int start;
	int end;
} idt3_sv_line_t;

/* Step codes in idt3_sv_answer_t. */
enum {
	IDT3_STEP_DONE = 0,
	IDT3_STEP_REQUEST = 1,
	IDT3_STEP_VALUE = 2
};

/* EngineRequest codes, in declaration order. */
enum {
	IDT3_REQ_CLIENT_MAP_LOADING = 0,
	IDT3_REQ_CLIENT_SHUTDOWN_ALL = 1,
	IDT3_REQ_FS_RESTART = 2,
	IDT3_REQ_CM_LOAD_MAP = 3,
	IDT3_REQ_HUNK_CLEAR = 4,
	IDT3_REQ_HUNK_SET_MARK = 5,
	IDT3_REQ_OBSERVER_SETUP = 6,
	IDT3_REQ_JOIN_MULTICAST = 7,
	IDT3_REQ_LEAVE_MULTICAST = 8,
	IDT3_REQ_MASTER_SHUTDOWN = 9,
	IDT3_REQ_CLIENT_DISCONNECT = 10,
	IDT3_REQ_RUN_COMMAND = 11,
	IDT3_REQ_SHUTDOWN = 12,
	IDT3_REQ_SPAWN = 13,
	IDT3_REQ_MAP_RESTART = 14,
	IDT3_REQ_RAISE_DROP = 15,
	IDT3_REQ_RAISE_FATAL = 16
};

/* Redirect codes for IDT3_REQ_RUN_COMMAND. */
enum {
	IDT3_REDIRECT_NONE = 0,
	IDT3_REDIRECT_PACKET = 2
};

/*
 * What one host entry settled. text, arena and lines are
 * Rust-owned, valid until the next entry call; the shim copies
 * what it must keep (the request text) before resuming. number
 * carries the checksum feed, the restart delay, or the spawn
 * order/kind packed as kind | order_bits << 8 | gametype << 16
 * (order_bits: single_player 1, cheats 2, kick_bots 4,
 * gametype_present 8; kind 0 ordered, 1 respawn).
 */
typedef struct {
	int step;
	int request;
	int value;
	int number;
	int redirect;
	int redirect_seat;
	idt3_sv_peer_t redirect_peer;
	const char *text;
	const unsigned char *arena;
	const idt3_sv_line_t *lines;
	int line_count;
} idt3_sv_answer_t;

/* LifecycleFacts minus trig/atan2 (binder-supplied). */
typedef struct {
	int dedicated;
	int standalone;
	int running;
	int max_clients;
	int max_clients_modified;
	int frame_time;
	int milliseconds;
	unsigned int checksum_rand[2];
	int pure;
	int bot_enable;
	int killserver;
	int error_entered;
	int real_time;
	int real_time_fields[9];
	int harness_seed;
} idt3_sv_lifecycle_facts_t;

/*
 * Authorize state: resolution and its cache stay shim-side.
 * state: 0 absent/standalone, 1 cached, 2 resolved for this
 * call, 3 resolve failed, 4 bad.
 */
typedef struct {
	int state;
	int standalone;
	idt3_sv_peer_t server;
	const char *game;
	const char *strict;
} idt3_sv_authorize_state_t;

typedef struct {
	int clock;
	const char *from_text;
	int from_lan;
	int from_local;
	int single_player;
	int protocol;
	int legacy_protocol;
	idt3_sv_authorize_state_t authorize;
	int purity_present;
	int purity_game[2];
	const char *game_dir;
	int game_paks;
	const char *mission_dir;
	int mission_paks;
	int dedicated;
} idt3_sv_packet_external_t;

typedef struct {
	int dedicated;
	int cl_paused;
	int heartbeat_public;
	idt3_sv_peer_t masters[5];
	const char *master_names[5];
	int master_count;
	const char *heartbeat_message;
	const char *serverinfo;
	const char *systeminfo;
	/* idtech3-wasm: vm_perfSeries gate for the qagame guest. */
	int perf_series;
} idt3_sv_frame_external_t;

typedef struct {
	int same_frame;
	int changed;
	idt3_sv_authorize_state_t authorize;
} idt3_sv_operator_external_t;

/*
 * What the shim reports back. kind: 0 completed, 1 map loaded,
 * 2 failed, 3 spawn, 4 map restart, 5 shutdown, 6 operator.
 */
typedef struct {
	int kind;
	int checksum;
	int number;
	const char *entity_string;
	const char *text;
	const idt3_sv_lifecycle_facts_t *facts;
	const idt3_sv_operator_external_t *operator_external;
} idt3_sv_resume_t;

/* usercmd_t as the harness observer mutates it. */
typedef struct {
	int server_time;
	int angles[3];
	int buttons;
	unsigned char weapon;
	signed char forward_move;
	signed char right_move;
	signed char up_move;
} idt3_sv_usercmd_t;

typedef struct {
	int seat;
	int bot;
	int state;
	int ping;
	int command_time;
	int viewheight;
	float origin[3];
	float velocity[3];
	float angles[3];
	int pm_type;
	int pm_flags;
	int ground_entity;
	int weapon;
	int weapon_state;
	int e_flags;
	int stats[16];
	int persistant[16];
	int ammo[16];
	int powerups[16];
} idt3_sv_harness_player_t;

typedef struct {
	int id;
	int e_type;
	int e_flags;
	float origin[3];
	int tr_type;
	int tr_time;
	float tr_base[3];
	float tr_delta[3];
	int other_entity;
	int model_index;
	int event;
	int weapon;
	int powerups;
	int sv_flags;
	int contents;
	int owner;
} idt3_sv_harness_entity_t;

/* The loopback seat's network half for the network-schedule
 * ledger (sv_net_harness.c): retained frame counts/hashes by
 * ring slot, configstring hash, reliable counters. */
typedef struct {
	int present;
	int seat;
	int state;
	int frame_counts[32];
	unsigned long long frame_hashes[32];
	unsigned long long strings_hash;
	int reliable_sequence;
	int reliable_acknowledge;
	int last_client_command;
} idt3_sv_harness_net_t;

typedef struct idt3_sv_harness_tick_s {
	int time;
	unsigned long long players_hash;
	unsigned long long entities_hash;
	unsigned long long game_memory_hash;
	const idt3_sv_harness_player_t *players;
	int player_count;
	const idt3_sv_harness_entity_t *entities;
	int entity_count;
	idt3_sv_harness_net_t net;
} idt3_sv_harness_tick_t;

/* The nine host entries (C to Rust). */
int idt3_rs_sv_host_init( idt3_console_t *e,
	const idt3_sv_lifecycle_facts_t *facts, idt3_sv_answer_t *out );
int idt3_rs_sv_host_shutdown( idt3_console_t *e, const char *message,
	const idt3_sv_lifecycle_facts_t *facts, idt3_sv_answer_t *out );
int idt3_rs_sv_host_frame( idt3_console_t *e, int msec,
	const idt3_sv_frame_external_t *external, idt3_sv_answer_t *out );
int idt3_rs_sv_host_frame_msec( idt3_console_t *e, idt3_sv_answer_t *out );
int idt3_rs_sv_host_packet_event( idt3_console_t *e,
	const idt3_sv_peer_t *from, const unsigned char *packet, int length,
	const idt3_sv_packet_external_t *external, idt3_sv_answer_t *out );
int idt3_rs_sv_host_send_queued( idt3_console_t *e, idt3_sv_answer_t *out );
int idt3_rs_sv_host_game_command( idt3_console_t *e, idt3_sv_answer_t *out );
int idt3_rs_sv_host_shutdown_game_progs( idt3_console_t *e,
	idt3_sv_answer_t *out );
int idt3_rs_sv_host_resume( idt3_console_t *e,
	const idt3_sv_resume_t *result, idt3_sv_answer_t *out );

/*
 * The console Engine pointer, from console_rust.c. C-internal:
 * the shim and the console shim are both C, so this is not a
 * seam.
 */
idt3_console_t *idt3_c_console_engine( void );

/*
 * Runs the operator command cmd_execute answered 4 for
 * (console_rust.c). Defined in sv_rust.c always; unreachable
 * flag-off, where no operator handler is registered.
 */
void SV_RustOperator( void );

/* Harness observer access to the binder-owned seat channels
 * (M3.12 network-schedule ledger; binder exports since M7.3):
 * incoming sequence for the net line, outgoing for the delta
 * fault, and the old-packet fault rewinding the loopback
 * channel. */
int idt3_rs_sv_netchan_incoming( int seat );
int idt3_rs_sv_netchan_outgoing( int seat );
void idt3_rs_sv_netchan_rewind_loopback( int sequence );

/* Botlib adapter entries (sv_bot_rust.c). */
void idt3_c_bot_init( void );

#endif
