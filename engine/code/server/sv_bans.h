// idtech3-wasm: the ban list's rules are rust/server's (server::bans, binder/src/bans.rs).
// C keeps serverBans and prints; this flattens it for the seam.
typedef struct {
	int family;				// 0 other, 1 loopback, 2 IPv4, 3 IPv6
	unsigned char bytes[16];
	int subnet;
	int exception;
} idt3_ban_t;

int idt3_rs_sv_ban_is_banned( const idt3_ban_t *list, int count, const idt3_ban_t *visitor );
int idt3_rs_sv_ban_judge( const idt3_ban_t *list, int count, const idt3_ban_t *add, int *at, unsigned char *gone );
int idt3_rs_sv_ban_lift( const idt3_ban_t *list, int count, const idt3_ban_t *target, int exception, unsigned char *gone );
int idt3_rs_sv_ban_nth( const idt3_ban_t *list, int count, int exception, int number );

static void SV_BanRecord( const netadr_t *a, int subnet, int exception, idt3_ban_t *out ) {
	memset( out, 0, sizeof( *out ) );
	if ( a->type == NA_LOOPBACK ) {
		out->family = 1;
	} else if ( a->type == NA_IP ) {
		out->family = 2;
		memcpy( out->bytes, a->ip, 4 );
	} else if ( a->type == NA_IP6 ) {
		out->family = 3;
		memcpy( out->bytes, a->ip6, 16 );
	}
	out->subnet = subnet;
	out->exception = exception;
}

// The whole list, in a buffer that outlives the call.
static idt3_ban_t *SV_BanRecords( void ) {
	static idt3_ban_t records[SERVER_MAXBANS];
	int i;
	for ( i = 0; i < serverBansCount; i++ ) {
		SV_BanRecord( &serverBans[i].ip, serverBans[i].subnet, serverBans[i].isexception, &records[i] );
	}
	return records;
}
