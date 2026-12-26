/*
 * idtech3-wasm: Rust client host shim (M7.1 flip, M7.3 deletion).
 * The Rust client is the only product client; no C fallback.
 * Layouts mirror binder/src/client_host.rs. Every crossing is in
 * binder/seams.toml. Retained C services keep their owners
 * (8.1/8.3/8.4/Phase 9); Rust owns session/parse/input/cgame
 * dispatch/screen/frame order.
 */
#ifndef CL_RUST_H
#define CL_RUST_H

#include <stdint.h>
typedef struct idt3_console_s idt3_console_t;

typedef struct {
	uint64_t id;
	int locality;
	int ip_kind;
	unsigned char ip[16];
	int port;
	int scope;
	unsigned char display[64];
} idt3_cl_endpoint_t;

typedef struct {
	int state;
	int realtime;
	int frametime;
	int real_frametime;
	int framecount;
	int connect_packet_count;
	int server_time;
	int snap_valid;
	int snap_server_time;
	int demo_playing;
	int ui_started;
	int key_catcher;
	int num_local;
	int num_global;
	int num_favorite;
	int snap_message_num;
	int snap_num_entities;
	int snap_parse_entities_num;
	int incoming_seq;
	int server_cmd_seq;
	int reliable_seq;
	int reliable_ack;
	int snap_flags;
	int server_id;
	unsigned char server_name[64];
	unsigned char server_message[128];
	float view_angles[3]; /* retained readers (cbot facts) */
	int parse_entities_num;
} idt3_cl_mirror_t;

typedef struct {
	int developer;
	int start;
	int end;
} idt3_cl_line_t;

/* Ordered host action performed by shim settle after the Rust
 * entry returns (M7.1b). Arena slice [start,end) carries text or
 * packet bytes. Send endpoint id rides first 8 arena bytes. */
typedef struct {
	int kind; /* IDT3_ACT_* */
	int a;
	int b;
	int c;
	int start;
	int end;
} idt3_cl_action_t;
enum {
	IDT3_ACT_CONSOLE = 1,
	IDT3_ACT_SERVICE = 2,
	IDT3_ACT_LOAD_LEVEL = 3,
	IDT3_ACT_REQUEST = 4,
	IDT3_ACT_ERROR = 5,
	IDT3_ACT_SEND = 6,
	IDT3_ACT_SEND_DEST = 7,
	IDT3_ACT_DRAW_CGAME = 8
};

typedef struct {
	int step; /* 0 done, 1 legacy request, 2 error */
	int request;
	int value;
	const char *text;
	const unsigned char *arena;
	const idt3_cl_line_t *lines;
	int line_count;
	const idt3_cl_action_t *actions;
	int action_count;
	idt3_cl_mirror_t mirror;
} idt3_cl_answer_t;

/* Request codes. */
enum {
	IDT3_CL_REQ_LOAD_MAP = 1,
	IDT3_CL_REQ_DROP_MENU = 2,
	IDT3_CL_REQ_RESTART_RENDERER = 3,
	IDT3_CL_REQ_RESTART_SOUND = 4,
	IDT3_CL_REQ_RUN_COMMAND = 5,
	IDT3_CL_REQ_LOCAL_SERVER_START = 6,
	IDT3_CL_REQ_LOCAL_SERVER_STOP = 7
};

/* Command kinds for idt3_rs_client_command. */
enum {
	IDT3_CMD_CONNECT = 1,
	IDT3_CMD_DISCONNECT = 2,
	IDT3_CMD_RECONNECT = 3,
	IDT3_CMD_LOCALSERVERS = 4,
	IDT3_CMD_GLOBALSERVERS = 5,
	IDT3_CMD_RCON = 6,
	IDT3_CMD_RECORD = 7,
	IDT3_CMD_STOPRECORD = 8,
	IDT3_CMD_DEMO = 9,
	IDT3_CMD_DROP_MENU = 10,
	IDT3_CMD_MAP_LOADING = 11,
	IDT3_CMD_VID_RESTART = 12,
	IDT3_CMD_SND_RESTART = 13,
	IDT3_CMD_INPUT = 14,
	IDT3_CMD_RELIABLE = 15,
	IDT3_CMD_PING = 16,
	IDT3_CMD_SERVERSTATUS = 17,
	IDT3_CMD_BROWSER = 18,
	IDT3_CMD_GAMECOMMAND = 19,
	IDT3_CMD_BROWSER_SEED = 20,
	IDT3_CMD_UPDATE_SCREEN = 21,
	IDT3_CMD_NEXT_DEMO = 22,
	IDT3_CMD_START_DEMO_LOOP = 23,
	IDT3_CMD_INIT_DOWNLOADS = 24,
	IDT3_CMD_NEXT_DOWNLOAD = 25,
	IDT3_CMD_FILE_CREATE_FAILED = 26,
	IDT3_CMD_RECONNECT_ARGS = 27,
	IDT3_CMD_CBOT_INJECT = 28, /* profiling only; see CL_Frame */
	IDT3_CMD_CONSOLE_PRINT = 29,
	IDT3_CMD_CONSOLE_KEY = 30,
	IDT3_CMD_CONSOLE_CHAR = 31,
	IDT3_CMD_TOGGLE_CONSOLE = 32,
	IDT3_CMD_MESSAGE_MODE = 33,
	IDT3_CMD_CONSOLE_CLEAR = 34,
	IDT3_CMD_CONSOLE_DUMP = 35,
	IDT3_CMD_CONSOLE_DRAW = 36,
	IDT3_CMD_CIN_PLAY = 37,
	IDT3_CMD_CIN_RUN = 38,
	IDT3_CMD_CIN_STOP = 39,
	IDT3_CMD_CIN_DRAW = 40,
	IDT3_CMD_CIN_UPLOAD = 41,
	IDT3_CMD_CIN_CLOSE_ALL = 42,
	IDT3_CMD_CIN_STATUS = 43,
	IDT3_CMD_CONSOLE_CLOSE = 44,
	IDT3_CMD_CONSOLE_RESIZE = 45,
	IDT3_CMD_CONSOLE_SET_FIELD = 46,
	IDT3_CMD_CONSOLE_CLEAR_NOTIFY = 47,
	IDT3_CMD_CIN_SET_EXTENTS = 48,
	IDT3_CMD_CIN_SET_LOOPING = 49,
	IDT3_CMD_UI_LOAD = 50,
	IDT3_CMD_UI_CALL = 51,
	IDT3_CMD_UI_UNLOAD = 52,
	IDT3_CMD_UI_LOADED = 53,
	IDT3_CMD_UI_CACHE_SEED = 54,
	IDT3_CMD_KEY_STATE = 55 /* E4.4 single-owner key state */
};

void idt3_rs_client_init(idt3_console_t *e, idt3_cl_answer_t *out);
void idt3_rs_client_frame(idt3_console_t *e, int msec, int phase, idt3_cl_answer_t *out);
void idt3_rs_client_packet(idt3_console_t *e, const idt3_cl_endpoint_t *from,
	const unsigned char *packet, int len, idt3_cl_answer_t *out);
void idt3_rs_client_command(idt3_console_t *e, int kind, const unsigned char *text, int len,
	idt3_cl_answer_t *out);
void idt3_rs_client_input_event(idt3_console_t *e, int kind, int a, int b, int time_ms,
	idt3_cl_answer_t *out);
void idt3_rs_client_request_resume(idt3_console_t *e, int kind, int value,
	const unsigned char *text, int len, idt3_cl_answer_t *out);
int idt3_rs_client_cgame_trap(idt3_console_t *e, const int *args, int count, idt3_cl_answer_t *out);

#endif
