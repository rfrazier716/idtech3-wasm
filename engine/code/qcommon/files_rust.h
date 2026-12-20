/*
 * idtech3-wasm: the Rust file lookup (rust/vfs) as C sees it. The other side
 * is binder/src/vfs.rs; keep the two in step.
 */
#ifndef FILES_RUST_H
#define FILES_RUST_H

#include "qcommon.h"

typedef struct idt3_fs_s	idt3_fs_t;		// the search order and everything a server said
typedef struct idt3_pack_s	idt3_pack_t;	// the directory of a pk3
typedef struct idt3_file_s	idt3_file_t;	// an open file in a pk3
typedef struct idt3_list_s	idt3_list_t;	// names being collected

// Where the directory of a pk3 is.
typedef struct {
	uint32_t	offset;
	uint32_t	length;
	uint32_t	preceding;
	uint32_t	files;
} idt3_fs_directory_t;

// A place to look for a file. Only next, mount and size are for C.
typedef struct {
	uint32_t	next;				// where to continue the search
	uint32_t	mount;
	uint32_t	extent[4];
	uint32_t	size;
} idt3_fs_found_t;

typedef struct {
	uint32_t	mount;
	int			isPack;
	uint32_t	files;
	uint32_t	checksum;
	int			allowed;			// by a pure server
} idt3_fs_mount_t;

// A part of a pk3 that is needed to go on reading.
typedef struct {
	uint32_t	offset;
	uint32_t	length;				// at most IDT3_FS_PART
} idt3_fs_part_t;

_Static_assert( sizeof( idt3_fs_directory_t ) == 16, "Directory in rust/vfs/src/pack.rs" );
_Static_assert( sizeof( idt3_fs_found_t ) == 28 && offsetof( idt3_fs_found_t, size ) == 24,
	"Found in binder/src/vfs.rs" );
_Static_assert( sizeof( idt3_fs_mount_t ) == 20 && offsetof( idt3_fs_mount_t, allowed ) == 16,
	"MountInfo in binder/src/vfs.rs" );
_Static_assert( sizeof( idt3_fs_part_t ) == 8, "Part in binder/src/vfs.rs" );

#define IDT3_FS_TAIL	0xffff		// how much of the end of a pk3 to search for its directory
#define IDT3_FS_PART	0x4000

// results of a lookup
enum {
	IDT3_FS_NOWHERE,
	IDT3_FS_PACKED,
	IDT3_FS_DIRECTORY				// C has to look there
};

// rules for a lookup
#define IDT3_FS_RESTRICTED	1		// as on a pure server, if connected to one
#define IDT3_FS_NO_PACKS	2
#define IDT3_FS_DEMO		4		// the name is that of a demo

// texts for and from servers
enum {
	IDT3_FS_LOADED_CHECKSUMS,
	IDT3_FS_LOADED_PURE_CHECKSUMS,
	IDT3_FS_LOADED_NAMES,
	IDT3_FS_NEEDED_CHECKSUMS,
	IDT3_FS_NEEDED_NAMES,
	IDT3_FS_PROOF
};

idt3_fs_t	*idt3_rs_fs_new( void );
void	idt3_rs_fs_clear( idt3_fs_t *fs, uint32_t feed );

int		idt3_rs_pack_locate( const byte *tail, size_t length, uint32_t fileSize,
			idt3_fs_directory_t *directory );
idt3_pack_t	*idt3_rs_pack_load( const idt3_fs_t *fs, const idt3_fs_directory_t *directory,
			const byte *records );
int		idt3_rs_fs_expects_pack( const idt3_fs_t *fs, idt3_pack_t *pack );

void	idt3_rs_fs_mount_pack( idt3_fs_t *fs, uint32_t mount, const char *game, size_t gameLength,
			const char *file, size_t fileLength, idt3_pack_t *pack );
void	idt3_rs_fs_mount_directory( idt3_fs_t *fs, uint32_t mount, const char *name, size_t length );
int		idt3_rs_fs_mount_at( const idt3_fs_t *fs, uint32_t position, idt3_fs_mount_t *info );

int		idt3_rs_fs_find( const idt3_fs_t *fs, const char *name, size_t length, uint32_t rules,
			uint32_t from, idt3_fs_found_t *found );
int		idt3_rs_fs_find_in( const idt3_fs_t *fs, uint32_t mount, const char *name, size_t length,
			uint32_t rules, idt3_fs_found_t *found );
int		idt3_rs_fs_next_module( const idt3_fs_t *fs, const char *name, size_t length,
			const uint32_t *failed, uint32_t from, idt3_fs_found_t *found );
int		idt3_rs_fs_pure_checksum_of( const idt3_fs_t *fs, const char *name, size_t length,
			uint32_t *checksum );

idt3_file_t	*idt3_rs_fs_open( idt3_fs_t *fs, const char *name, size_t length,
			const idt3_fs_found_t *found );
int		idt3_rs_file_read( idt3_file_t *file, byte *out, size_t length, idt3_fs_part_t *needs );
void	idt3_rs_file_supply( idt3_file_t *file, const byte *data, size_t length );
void	idt3_rs_file_seek( idt3_file_t *file, uint32_t position );
uint32_t	idt3_rs_file_position( const idt3_file_t *file );
void	idt3_rs_file_close( idt3_file_t *file );

idt3_list_t	*idt3_rs_list_new( const char *directory, size_t directoryLength, const char *text,
			size_t textLength, int isPattern, int relative, int looseFiles );
int		idt3_rs_fs_list( const idt3_fs_t *fs, idt3_list_t *list, uint32_t *mount );
void	idt3_rs_list_add( idt3_list_t *list, const char *name, size_t length );
uint32_t	idt3_rs_list_count( const idt3_list_t *list );
void	idt3_rs_list_name( const idt3_list_t *list, uint32_t position, char *out, size_t capacity );
void	idt3_rs_list_free( idt3_list_t *list );

void	idt3_rs_fs_describe( const idt3_fs_t *fs, uint32_t what, const char *baseGame, size_t length,
			char *out, size_t capacity );
void	idt3_rs_fs_forget_references( idt3_fs_t *fs, uint32_t kinds );
void	idt3_rs_fs_set_allowed( idt3_fs_t *fs, const uint32_t *checksums, size_t count );
int		idt3_rs_fs_follow_server_order( idt3_fs_t *fs );
void	idt3_rs_fs_set_server_packs( idt3_fs_t *fs, const uint32_t *checksums, size_t count,
			const char *names, size_t length );
int		idt3_rs_fs_server_pack( const idt3_fs_t *fs, uint32_t position, char *name, size_t capacity,
			uint32_t *checksum );

#endif
