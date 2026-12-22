/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "host.h"
#include "qcommon/files_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

WRAP( int, idt3_rs_fs_find, ( const idt3_fs_t *fs, const char *name, size_t length, uint32_t rules,
		uint32_t from, idt3_fs_found_t *found ) ) {
	int kind;

	if ( hostFault == 1 ) rules &= ~IDT3_FS_RESTRICTED;
	if ( hostFault == 2 ) rules &= ~IDT3_FS_NO_PACKS;
	if ( hostFault == 3 ) rules &= ~IDT3_FS_DEMO;
	kind = __real_idt3_rs_fs_find( fs, name, length, rules, from, found );
	if ( hostFault == 4 && kind == IDT3_FS_PACKED ) {
		idt3_fs_found_t	other;
		const int		next = __real_idt3_rs_fs_find( fs, name, length, rules, found->next, &other );

		if ( next == IDT3_FS_PACKED ) {
			*found = other;
		}
	}
	return kind;
}

WRAP( int, idt3_rs_fs_find_in, ( const idt3_fs_t *fs, uint32_t mount, const char *name, size_t length,
		uint32_t rules, idt3_fs_found_t *found ) ) {
	if ( hostFault == 5 ) rules &= ~IDT3_FS_RESTRICTED;
	return __real_idt3_rs_fs_find_in( fs, mount, name, length, rules, found );
}

WRAP( int, idt3_rs_fs_next_module, ( const idt3_fs_t *fs, const char *name, size_t length,
		const uint32_t *failed, uint32_t from, idt3_fs_found_t *found ) ) {
	// allows an older pack of the same game directory
	if ( hostFault == 6 && failed ) {
		int kind = __real_idt3_rs_fs_find( fs, name, length, 0, from, found );

		while ( kind && !from && found->mount != *failed ) {
			kind = __real_idt3_rs_fs_find( fs, name, length, 0, found->next, found );
		}
		return kind && !from ? __real_idt3_rs_fs_find( fs, name, length, 0, found->next, found ) : kind;
	}
	return __real_idt3_rs_fs_next_module( fs, name, length, failed, from, found );
}

WRAP( int, idt3_rs_fs_pure_checksum_of, ( const idt3_fs_t *fs, const char *name, size_t length,
		uint32_t *checksum ) ) {
	const int found = __real_idt3_rs_fs_pure_checksum_of( fs, name, length, checksum );

	if ( hostFault == 7 ) *checksum ^= 1;
	return found;
}

WRAP( idt3_file_t *, idt3_rs_fs_open, ( idt3_fs_t *fs, const char *name, size_t length,
		const idt3_fs_found_t *found ) ) {
	if ( hostFault == 8 ) {
		return __real_idt3_rs_fs_open( fs, "a.cfg", 5, found );
	}
	return __real_idt3_rs_fs_open( fs, name, length, found );
}

WRAP( int, idt3_rs_file_read, ( idt3_file_t *file, byte *out, size_t length, idt3_fs_part_t *needs ) ) {
	const int count = __real_idt3_rs_file_read( file, out, length, needs );

	if ( hostFault == 9 && count > 0 ) out[count - 1] ^= 1;
	return hostFault == 10 && count < 0 ? 0 : count;
}

WRAP( void, idt3_rs_file_seek, ( idt3_file_t *file, uint32_t position ) ) {
	__real_idt3_rs_file_seek( file, hostFault == 11 ? position + 1 : position );
}

WRAP( uint32_t, idt3_rs_file_position, ( const idt3_file_t *file ) ) {
	return __real_idt3_rs_file_position( file ) + ( hostFault == 12 );
}

WRAP( idt3_list_t *, idt3_rs_list_new, ( const char *directory, size_t directoryLength,
		const char *text, size_t textLength, int isPattern, int relative, int looseFiles ) ) {
	return __real_idt3_rs_list_new( directory, directoryLength, text, textLength, isPattern,
		hostFault == 13 ? !relative : relative, hostFault == 14 ? !looseFiles : looseFiles );
}

WRAP( int, idt3_rs_fs_list, ( const idt3_fs_t *fs, idt3_list_t *list, uint32_t *mount ) ) {
	return hostFault == 15 ? 0 : __real_idt3_rs_fs_list( fs, list, mount );
}

WRAP( void, idt3_rs_list_name, ( const idt3_list_t *list, uint32_t position, char *out,
		size_t capacity ) ) {
	if ( hostFault == 16 ) position = idt3_rs_list_count( list ) - 1 - position;
	__real_idt3_rs_list_name( list, position, out, capacity );
}

WRAP( void, idt3_rs_fs_mount_pack, ( idt3_fs_t *fs, uint32_t mount, const char *game,
		size_t gameLength, const char *file, size_t fileLength, idt3_pack_t *pack ) ) {
	// upside down: the order must not come from the host
	if ( hostFault == 17 ) {
		file = "x.pk3";
		fileLength = 5;
	}
	__real_idt3_rs_fs_mount_pack( fs, mount, game, gameLength, file, fileLength, pack );
}

WRAP( void, idt3_rs_fs_clear, ( idt3_fs_t *fs, uint32_t feed ) ) {
	__real_idt3_rs_fs_clear( fs, hostFault == 18 ? 0 : feed );
}

WRAP( int, idt3_rs_fs_expects_pack, ( const idt3_fs_t *fs, idt3_pack_t *pack ) ) {
	return __real_idt3_rs_fs_expects_pack( fs, pack ) || hostFault == 19;
}

WRAP( void, idt3_rs_fs_forget_references, ( idt3_fs_t *fs, uint32_t kinds ) ) {
	if ( hostFault != 20 ) __real_idt3_rs_fs_forget_references( fs, kinds );
}

WRAP( void, idt3_rs_fs_set_allowed, ( idt3_fs_t *fs, const uint32_t *checksums, size_t count ) ) {
	__real_idt3_rs_fs_set_allowed( fs, checksums, hostFault == 21 && count > 1 ? count - 1 : count );
}

WRAP( int, idt3_rs_fs_follow_server_order, ( idt3_fs_t *fs ) ) {
	return hostFault == 22 ? 1 : __real_idt3_rs_fs_follow_server_order( fs );
}

WRAP( int, idt3_rs_fs_server_pack, ( const idt3_fs_t *fs, uint32_t position, char *name,
		size_t capacity, uint32_t *checksum ) ) {
	const int status = __real_idt3_rs_fs_server_pack( fs, position, name, capacity, checksum );

	return hostFault == 23 && status ? 1 : status;
}

WRAP( int, idt3_rs_fs_mount_at, ( const idt3_fs_t *fs, uint32_t position, idt3_fs_mount_t *info ) ) {
	const int found = __real_idt3_rs_fs_mount_at( fs, position, info );

	if ( hostFault == 24 ) info->allowed = !info->allowed;
	if ( hostFault == 25 ) info->files++;
	return found;
}

// 26 to 31: one for each text
WRAP( void, idt3_rs_fs_describe, ( const idt3_fs_t *fs, uint32_t what, const char *baseGame,
		size_t length, char *out, size_t capacity ) ) {
	__real_idt3_rs_fs_describe( fs, what, baseGame, length, out, capacity );
	if ( hostFault == 26 + what && *out ) out[strlen( out ) - 2] ^= 1;
}
