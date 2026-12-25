/*
 * idtech3-wasm: Rust client host flip shim (M7.1, IDT3_RUST_CLIENT).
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
	unsigned char server_name[64];
	unsigned char server_message[128];
} idt3_cl_mirror_t;

typedef struct {
	int developer;
	int start;
	int end;
} idt3_cl_line_t;

typedef struct {
	int step; /* 0 done, 1 request */
	int request;
	int value;
	const char *text;
	const unsigned char *arena;
	const idt3_cl_line_t *lines;
	int line_count;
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
	IDT3_CMD_SND_RESTART = 13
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
int idt3_rs_client_browser(idt3_console_t *e, int list, int index, unsigned char *buf,
	int cap, int *ping);
int idt3_rs_client_cgame_trap(idt3_console_t *e, const int *args, int count);

#endif
