/*
 * idtech3-wasm: lookup, pk3 files and pure servers on top of rust/vfs.
 *
 * Included by files.c in place of its own code for these, which it still
 * contains as the reference (IDT3_C_VFS). Rust decides which file a name means
 * and reads pk3 files. What is left here is disk access: opening what Rust
 * names, and handing over the parts of a pk3 that it asks for.
 */

// Where a mount is on disk. Rust knows it by its position in fs_mounts.
typedef struct {
	char			path[MAX_OSPATH];			// c:\quake3
	char			pakGamename[MAX_OSPATH];	// baseq3
	char			pakFilename[MAX_OSPATH];	// c:\quake3\baseq3\pak0.pk3
	char			pakBasename[MAX_OSPATH];	// pak0
	FILE			*handle;					// NULL for a directory
	unsigned int	checksum;
} fsMount_t;

static fsMount_t	*fs_mounts[MAX_SEARCH_PATHS];
static uint32_t		fs_numMounts;

/*
Lives as long as the program, because it keeps what a server said across
restarts. fs_searchpaths points to it while something is mounted.
*/
static idt3_fs_t *FS_Rust( void ) {
	static idt3_fs_t	*fs;

	if ( !fs ) {
		fs = idt3_rs_fs_new();
	}
	return fs;
}

// VMs remember the mount they came from as an opaque pointer.
static void *FS_SearchPathForMount( uint32_t mount ) {
	return (void *)(uintptr_t)( mount + 1 );
}

static uint32_t FS_MountForSearchPath( const void *searchPath ) {
	return (uint32_t)(uintptr_t)searchPath - 1;
}

/*
=============================================================================

READING FILES

=============================================================================
*/

static int FS_ReadPacked( void *buffer, int len, fileHandle_t f ) {
	idt3_file_t		*file = fsh[f].handleFiles.file.z;
	byte			*out = buffer;
	byte			data[IDT3_FS_PART];
	idt3_fs_part_t	needs;
	int				total = 0;

	if ( len <= 0 ) {
		return 0;
	}
	while ( 1 ) {
		const int	count = idt3_rs_file_read( file, out + total, len - total, &needs );
		size_t		supplied = 0;

		if ( count < 0 ) {
			Com_Memset( out + total, 0, len - total );
			return -1;
		}
		total += count;
		if ( !needs.length ) {
			return total;
		}
		if ( !fseek( fsh[f].pak, needs.offset, SEEK_SET ) ) {
			supplied = fread( data, 1, needs.length, fsh[f].pak );
		}
		idt3_rs_file_supply( file, data, supplied );
	}
}

// Never goes past the ends of the file. Returns the offset, not a status.
static int FS_SeekPacked( fileHandle_t f, long offset, int origin ) {
	idt3_file_t	*file = fsh[f].handleFiles.file.z;
	int64_t		target;

	switch ( origin ) {
		case FS_SEEK_END:
			target = (int64_t)fsh[f].zipFileLen + offset;
			break;
		case FS_SEEK_CUR:
			target = (int64_t)idt3_rs_file_position( file ) + offset;
			break;
		default:
			if ( origin != FS_SEEK_SET && offset >= 0 ) {
				Com_Error( ERR_FATAL, "Bad origin in FS_Seek" );
			}
			target = offset;
			break;
	}
	idt3_rs_file_seek( file, MAX( 0, MIN( target, fsh[f].zipFileLen ) ) );
	return offset;
}

/*
Opens the file if it is where the lookup says, and returns its length or -1.
With file == NULL, only tells whether it is there: its length, 1 if it is
empty, 0 if it is not there.
*/
static long FS_OpenFound( const char *filename, int kind, const idt3_fs_found_t *found,
		fileHandle_t *file, qboolean uniqueFILE ) {
	const fsMount_t	*mount = fs_mounts[found->mount];
	const char		*qpath = filename;
	fileHandle_t	f = 0;
	long			len;

	// qpaths are not supposed to have a leading slash
	if ( qpath[0] == '/' || qpath[0] == '\\' ) {
		qpath++;
	}
	if ( file ) {
		*file = 0;
		f = FS_HandleForFile();
	}

	if ( kind == IDT3_FS_DIRECTORY ) {
		FILE *filep = Sys_FOpen( FS_BuildOSPath( mount->path, mount->pakGamename, qpath ), "rb" );

		if ( !filep ) {
			return file ? -1 : 0;
		}
		len = FS_fplength( filep );
		if ( !file ) {
			fclose( filep );
			return len ? len : 1;
		}
		fsh[f].handleFiles.file.o = filep;
		fsh[f].zipFile = qfalse;
		if ( fs_debug->integer ) {
			Com_Printf( "FS_FOpenFileRead: %s (found in '%s%c%s')\n", qpath, mount->path, PATH_SEP,
				mount->pakGamename );
		}
	} else {
		FILE *pak = mount->handle;

		len = found->size;
		if ( !file ) {
			return len ? len : 1;
		}
		if ( uniqueFILE && !( pak = Sys_FOpen( mount->pakFilename, "rb" ) ) ) {
			Com_Error( ERR_FATAL, "Couldn't open %s", mount->pakFilename );
		}
		fsh[f].handleFiles.file.z = idt3_rs_fs_open( fs_searchpaths, filename, strlen( filename ),
			found );
		fsh[f].pak = pak;
		fsh[f].zipFile = qtrue;
		fsh[f].zipFileLen = len;
		if ( fs_debug->integer ) {
			Com_Printf( "FS_FOpenFileRead: %s (found in '%s')\n", qpath, mount->pakFilename );
		}
	}
	fsh[f].handleFiles.unique = uniqueFILE;
	Q_strncpyz( fsh[f].name, qpath, sizeof( fsh[f].name ) );
	*file = f;
	return len;
}

// make sure the q3key file is only readable by the quake3.exe at initialization
// any other time the key should only be accessed in memory using the provided functions
static qboolean FS_IsHidden( const char *filename ) {
	if ( !filename ) {
		Com_Error( ERR_FATAL, "FS_FOpenFileRead: NULL 'filename' parameter passed" );
	}
	return com_fullyInitialized && strstr( filename, "q3key" );
}

static uint32_t FS_LookupRules( const char *filename, qboolean restricted ) {
	uint32_t rules = 0;

	if ( restricted && fs_numServerPaks ) {
		rules = IDT3_FS_RESTRICTED;
		if ( FS_IsDemoExt( filename, strlen( filename ) ) ) {
			rules |= IDT3_FS_DEMO;
		}
	}
	return rules;
}

/*
===========
FS_FOpenFileReadDir

Looks only in one mount, as returned by FS_FindVM.
===========
*/
long FS_FOpenFileReadDir( const char *filename, void *searchPath, fileHandle_t *file,
		qboolean uniqueFILE, qboolean unpure ) {
	idt3_fs_found_t	found;
	int				kind = IDT3_FS_NOWHERE;

	if ( file ) {
		*file = 0;
	}
	if ( !FS_IsHidden( filename ) ) {
		kind = idt3_rs_fs_find_in( fs_searchpaths, FS_MountForSearchPath( searchPath ), filename,
			strlen( filename ), FS_LookupRules( filename, file && !unpure ), &found );
	}
	if ( kind == IDT3_FS_NOWHERE ) {
		return file ? -1 : 0;
	}
	return FS_OpenFound( filename, kind, &found, file, uniqueFILE );
}

/*
===========
FS_FOpenFileRead

Finds the file in the search path and opens it. With file == NULL, only tells
whether it exists, pure server or not.
===========
*/
long FS_FOpenFileRead( const char *filename, fileHandle_t *file, qboolean uniqueFILE ) {
	idt3_fs_found_t	found;
	uint32_t		rules;
	int				kind;

	if ( !fs_searchpaths ) {
		Com_Error( ERR_FATAL, "Filesystem call made without initialization" );
	}
	if ( file ) {
		*file = 0;
	}
	if ( !FS_IsHidden( filename ) ) {
		rules = FS_LookupRules( filename, file != NULL );
		// autoexec.cfg and q3config.cfg can only be loaded outside of pk3 files.
		if ( !strcmp( filename, "autoexec.cfg" ) || !strcmp( filename, Q3CONFIG_CFG ) ) {
			rules |= IDT3_FS_NO_PACKS;
		}
		found.next = 0;
		while ( ( kind = idt3_rs_fs_find( fs_searchpaths, filename, strlen( filename ), rules,
				found.next, &found ) ) != IDT3_FS_NOWHERE ) {
			const long len = FS_OpenFound( filename, kind, &found, file, uniqueFILE );

			if ( file ? len >= 0 : len > 0 ) {
				return len;
			}
		}
	}
	return file ? -1 : 0;
}

/*
=================
FS_FindVM

Finds a DLL, if enabled, or QVM in search path order, and returns VMI_NATIVE
or VMI_COMPILED. The mount is returned in "startSearch"; passing it again
continues the search.
=================
*/
int FS_FindVM( void **startSearch, char *found, int foundlen, const char *name, int enableDll ) {
	// The original Q3 put the architecture in the library name; in case
	// we're loading an old binary only mod, fallback on this format if
	// the architecture-less library doesn't exist
	static const char *const dllNameFormats[] = { "%s" DLL_EXT, "%s" ARCH_STRING DLL_EXT };
	char			qvmName[MAX_OSPATH], dllName[MAX_OSPATH];
	idt3_fs_found_t	where;
	const uint32_t	failed = FS_MountForSearchPath( *startSearch );
	int				kind;

	if ( !fs_searchpaths ) {
		Com_Error( ERR_FATAL, "Filesystem call made without initialization" );
	}
	Com_sprintf( qvmName, sizeof( qvmName ), "vm/%s.qvm", name );

	where.next = 0;
	while ( ( kind = idt3_rs_fs_next_module( fs_searchpaths, qvmName, strlen( qvmName ),
			*startSearch ? &failed : NULL, where.next, &where ) ) != IDT3_FS_NOWHERE ) {
		const fsMount_t *mount = fs_mounts[where.mount];

		if ( kind == IDT3_FS_DIRECTORY && enableDll ) {
			for ( int i = 0; i < ARRAY_LEN( dllNameFormats ); i++ ) {
				const char *netpath;

				Com_sprintf( dllName, sizeof( dllName ), dllNameFormats[i], name );
				netpath = FS_BuildOSPath( mount->path, mount->pakGamename, dllName );
				if ( FS_FileInPathExists( netpath ) ) {
					Q_strncpyz( found, netpath, foundlen );
					*startSearch = FS_SearchPathForMount( where.mount );
					return VMI_NATIVE;
				}
			}
		}
		if ( FS_OpenFound( qvmName, kind, &where, NULL, qfalse ) > 0 ) {
			*startSearch = FS_SearchPathForMount( where.mount );
			return VMI_COMPILED;
		}
	}
	return -1;
}

int FS_FileIsInPAK( const char *filename, int *pChecksum ) {
	uint32_t checksum;

	if ( !fs_searchpaths ) {
		Com_Error( ERR_FATAL, "Filesystem call made without initialization" );
	}
	if ( !filename ) {
		Com_Error( ERR_FATAL, "FS_FOpenFileRead: NULL 'filename' parameter passed" );
	}
	if ( !idt3_rs_fs_pure_checksum_of( fs_searchpaths, filename, strlen( filename ), &checksum ) ) {
		return -1;
	}
	if ( pChecksum ) {
		*pChecksum = checksum;
	}
	return 1;
}

/*
=============================================================================

MOUNTING

=============================================================================
*/

// Reads the directory of a pk3. NULL if it is not one.
static idt3_pack_t *FS_LoadPack( FILE *pak, uint32_t *files ) {
	const long			size = FS_fplength( pak );
	const long			tailSize = MIN( size, IDT3_FS_TAIL );
	idt3_fs_directory_t	directory;
	idt3_pack_t			*pack = NULL;
	byte				*data;
	qboolean			isPack;

	if ( size <= 0 ) {
		return NULL;
	}
	data = Z_Malloc( tailSize );
	isPack = !fseek( pak, size - tailSize, SEEK_SET ) && fread( data, 1, tailSize, pak ) == tailSize
		&& idt3_rs_pack_locate( data, tailSize, size, &directory );
	Z_Free( data );
	if ( !isPack ) {
		return NULL;
	}

	data = Z_Malloc( directory.length + 1 );
	if ( !fseek( pak, directory.offset, SEEK_SET )
			&& fread( data, 1, directory.length, pak ) == directory.length ) {
		pack = idt3_rs_pack_load( FS_Rust(), &directory, data );
		*files = directory.files;
	}
	Z_Free( data );
	return pack;
}

// Compares whether the given pak file matches a referenced checksum
qboolean FS_CompareZipChecksum( const char *zipfile ) {
	FILE		*pak = Sys_FOpen( zipfile, "rb" );
	idt3_pack_t	*pack;
	uint32_t	files;

	if ( !pak ) {
		return qfalse;
	}
	pack = FS_LoadPack( pak, &files );
	fclose( pak );
	return pack && idt3_rs_fs_expects_pack( FS_Rust(), pack );
}

static fsMount_t *FS_NewMount( const char *path, const char *gamedir ) {
	fsMount_t *mount;

	if ( fs_numMounts == MAX_SEARCH_PATHS ) {
		Com_Error( ERR_FATAL, "FS_NewMount: more than %d packs and directories", MAX_SEARCH_PATHS );
	}
	mount = fs_mounts[fs_numMounts++] = Z_Malloc( sizeof( *mount ) );
	Q_strncpyz( mount->path, path, sizeof( mount->path ) );
	Q_strncpyz( mount->pakGamename, gamedir, sizeof( mount->pakGamename ) );
	return mount;
}

/*
================
FS_AddGameDirectory

Sets fs_gamedir and adds the directory and the packs in it to the head of the
path. Rust sorts the packs.
================
*/
static void FS_AddGameDirectory( const char *path, const char *dir ) {
	char	curpath[MAX_OSPATH + 1];
	char	**names;
	int		count, i;

	// Unique
	for ( i = 0; i < fs_numMounts; i++ ) {
		if ( !fs_mounts[i]->handle && !Q_stricmp( fs_mounts[i]->path, path )
				&& !Q_stricmp( fs_mounts[i]->pakGamename, dir ) ) {
			return;			// we've already got this one
		}
	}
	if ( !fs_searchpaths ) {
		idt3_rs_fs_clear( FS_Rust(), fs_checksumFeed );
	}

	Q_strncpyz( fs_gamedir, dir, sizeof( fs_gamedir ) );
	Q_strncpyz( curpath, FS_BaseDir_BuildOSPath( path, dir ), sizeof( curpath ) );

	names = Sys_ListFiles( curpath, ".pk3", NULL, &count, qfalse );
	for ( i = 0; i < count; i++ ) {
		const char	*filename = FS_BuildOSPath( path, dir, names[i] );
		FILE		*handle = Sys_FOpen( filename, "rb" );
		uint32_t	files = 0;
		idt3_pack_t	*pack = handle ? FS_LoadPack( handle, &files ) : NULL;
		fsMount_t	*mount;

		if ( !pack ) {
			// This isn't a .pk3! Next!
			if ( handle ) {
				fclose( handle );
			}
			continue;
		}
		mount = FS_NewMount( path, dir );
		mount->handle = handle;
		Q_strncpyz( mount->pakFilename, filename, sizeof( mount->pakFilename ) );
		COM_StripExtension( names[i], mount->pakBasename, sizeof( mount->pakBasename ) );
		idt3_rs_fs_mount_pack( FS_Rust(), fs_numMounts - 1, dir, strlen( dir ), names[i],
			strlen( names[i] ), pack );
		fs_packFiles += files;
	}
	Sys_FreeFileList( names );

	// directories that stand in for a pk3, not on pure servers
	if ( !fs_numServerPaks ) {
		names = Sys_ListFiles( curpath, "/", NULL, &count, qfalse );
		for ( i = 0; i < count; i++ ) {
			if ( FS_IsExt( names[i], ".pk3dir", strlen( names[i] ) ) ) {
				FS_NewMount( curpath, names[i] );
				idt3_rs_fs_mount_directory( FS_Rust(), fs_numMounts - 1, names[i],
					strlen( names[i] ) );
			}
		}
		Sys_FreeFileList( names );
	}

	FS_NewMount( path, dir );
	idt3_rs_fs_mount_directory( FS_Rust(), fs_numMounts - 1, NULL, 0 );
	fs_searchpaths = FS_Rust();
}

static void FS_Unmount( void ) {
	int i;

	// These read through the handles that are closed below.
	for ( i = 1; i < MAX_FILE_HANDLES; i++ ) {
		if ( fsh[i].zipFile && !fsh[i].handleFiles.unique ) {
			FS_FCloseFile( i );
		}
	}
	while ( fs_numMounts ) {
		fsMount_t *mount = fs_mounts[--fs_numMounts];

		if ( mount->handle ) {
			fclose( mount->handle );
		}
		Z_Free( mount );
	}
	if ( fs_searchpaths ) {
		idt3_rs_fs_clear( fs_searchpaths, fs_checksumFeed );
	}
}

// Packs in search order: the first one from *position on, NULL after the last.
static const fsMount_t *FS_NextPack( uint32_t *position ) {
	idt3_fs_mount_t info;

	while ( fs_searchpaths && idt3_rs_fs_mount_at( fs_searchpaths, ( *position )++, &info ) ) {
		if ( info.isPack ) {
			fs_mounts[info.mount]->checksum = info.checksum;
			return fs_mounts[info.mount];
		}
	}
	return NULL;
}

/*
=============================================================================

LISTS AND COMMANDS

=============================================================================
*/

/*
===============
FS_ListFilteredFiles

Returns a uniqued list of files that match the given criteria
from all search paths
===============
*/
char **FS_ListFilteredFiles( const char *path, const char *extension, char *filter, int *numfiles,
		qboolean stripPath, qboolean allowNonPureFilesOnDisk ) {
	const char	*text;
	idt3_list_t	*list;
	uint32_t	mount;
	char		**names = NULL;
	int			count, i;

	if ( !fs_searchpaths ) {
		Com_Error( ERR_FATAL, "Filesystem call made without initialization" );
	}
	*numfiles = 0;
	if ( !path ) {
		return NULL;
	}
	if ( !extension ) {
		extension = "";
	}

	text = filter ? filter : extension;
	list = idt3_rs_list_new( path, strlen( path ), text, strlen( text ), filter != NULL, stripPath,
		allowNonPureFilesOnDisk );
	while ( idt3_rs_fs_list( fs_searchpaths, list, &mount ) ) {
		const fsMount_t	*dir = fs_mounts[mount];
		char			**sysFiles = Sys_ListFiles(
			FS_BuildOSPath( dir->path, dir->pakGamename, path ), extension, filter, &count, qfalse );

		for ( i = 0; i < count; i++ ) {
			idt3_rs_list_add( list, sysFiles[i], strlen( sysFiles[i] ) );
		}
		Sys_FreeFileList( sysFiles );
	}

	count = idt3_rs_list_count( list );
	if ( count ) {
		names = Z_Malloc( ( count + 1 ) * sizeof( *names ) );
		for ( i = 0; i < count; i++ ) {
			char name[MAX_OSPATH];

			idt3_rs_list_name( list, i, name, sizeof( name ) );
			names[i] = CopyString( name );
		}
		names[count] = NULL;
	}
	idt3_rs_list_free( list );
	*numfiles = count;
	return names;
}

void FS_Path_f( void ) {
	idt3_fs_mount_t	info;
	int				i;

	Com_Printf( "We are looking in the current search path:\n" );
	for ( i = 0; fs_searchpaths && idt3_rs_fs_mount_at( fs_searchpaths, i, &info ); i++ ) {
		const fsMount_t *mount = fs_mounts[info.mount];

		if ( !info.isPack ) {
			Com_Printf( "%s%c%s\n", mount->path, PATH_SEP, mount->pakGamename );
			continue;
		}
		Com_Printf( "%s (%i files)\n", mount->pakFilename, info.files );
		if ( fs_numServerPaks ) {
			Com_Printf( info.allowed ? "    on the pure list\n" : "    not on the pure list\n" );
		}
	}

	Com_Printf( "\n" );
	for ( i = 1; i < MAX_FILE_HANDLES; i++ ) {
		if ( fsh[i].handleFiles.file.o ) {
			Com_Printf( "handle %i: %s\n", i, fsh[i].name );
		}
	}
}

qboolean FS_Which( const char *filename, void *searchPath ) {
	const fsMount_t *mount;

	if ( FS_FOpenFileReadDir( filename, searchPath, NULL, qfalse, qfalse ) <= 0 ) {
		return qfalse;
	}
	mount = fs_mounts[FS_MountForSearchPath( searchPath )];
	if ( mount->handle ) {
		Com_Printf( "File \"%s\" found in \"%s\"\n", filename, mount->pakFilename );
	} else {
		Com_Printf( "File \"%s\" found at \"%s\"\n", filename,
			FS_BaseDir_BuildOSPath( mount->path, mount->pakGamename ) );
	}
	return qtrue;
}

void FS_Which_f( void ) {
	const char		*filename = Cmd_Argv( 1 );
	idt3_fs_mount_t	info;

	if ( !filename[0] ) {
		Com_Printf( "Usage: which <file>\n" );
		return;
	}
	// qpaths are not supposed to have a leading slash
	if ( filename[0] == '/' || filename[0] == '\\' ) {
		filename++;
	}
	for ( int i = 0; idt3_rs_fs_mount_at( fs_searchpaths, i, &info ); i++ ) {
		if ( FS_Which( filename, FS_SearchPathForMount( info.mount ) ) ) {
			return;
		}
	}
	Com_Printf( "File not found: \"%s\"\n", filename );
}

/*
=============================================================================

PURE SERVERS AND DOWNLOADS

=============================================================================
*/

/*
================
FS_ComparePaks

Lists packs that the server uses and we do not have. With dlstring in the
format "@remotename@localname" [repeat], otherwise to be read by people.
================
*/
qboolean FS_ComparePaks( char *neededpaks, int len, qboolean dlstring ) {
	char		name[MAX_STRING_CHARS];
	uint32_t	checksum;
	int			status;

	for ( int i = 0; ( status = idt3_rs_fs_server_pack( FS_Rust(), i, name, sizeof( name ),
			&checksum ) ); i++ ) {
		char		*end;
		qboolean	nameTaken;

		if ( i == 0 ) {
			*neededpaks = 0;
		}
		// never autodownload any of the id paks
		if ( FS_idPak( name, BASEGAME, NUM_ID_PAKS )
#ifndef STANDALONE
				|| FS_idPak( name, BASETA, NUM_TA_PAKS )
#endif
				) {
			continue;
		}
		// Make sure the server cannot make us write to non-quake3 directories.
		if ( FS_CheckDirTraversal( name ) ) {
			Com_Printf( "WARNING: Invalid download name %s\n", name );
			continue;
		}
		if ( status == 1 || !*name ) {
			continue;			// we have it
		}

		nameTaken = FS_BaseDir_FileExists_HomeData( va( "%s.pk3", name ) );
		if ( !dlstring ) {
			Q_strcat( neededpaks, len, name );
			Q_strcat( neededpaks, len, ".pk3" );
			if ( nameTaken ) {
				Q_strcat( neededpaks, len, " (local file exists with wrong checksum)" );
			}
			Q_strcat( neededpaks, len, "\n" );
			continue;
		}

		end = neededpaks + strlen( neededpaks );
		Q_strcat( neededpaks, len, va( "@%s.pk3", name ) );
		if ( nameTaken ) {
			char st[MAX_ZPATH];

			// Make another name up with the checksum in it
			Com_sprintf( st, sizeof( st ), "%s.%08x.pk3", name, checksum );
			Q_strcat( neededpaks, len, "@" );
			Q_strcat( neededpaks, len, st );
		} else {
			Q_strcat( neededpaks, len, va( "@%s.pk3", name ) );
		}
		// If it did not fit, drop it. A name that is cut off could make us
		// overwrite files other than pk3.
		if ( strlen( neededpaks ) >= len - 1 ) {
			*end = '\0';
			break;
		}
	}
	return idt3_rs_fs_server_pack( FS_Rust(), 0, name, sizeof( name ), &checksum ) && *neededpaks;
}

// reorder the pure pk3 files according to server order
static void FS_ReorderPurePaks( void ) {
	fs_reordered = fs_numServerPaks && idt3_rs_fs_follow_server_order( FS_Rust() );
}

static const char *FS_Describe( int what, char *info ) {
	idt3_rs_fs_describe( FS_Rust(), what, com_basegame->string, strlen( com_basegame->string ), info,
		BIG_INFO_STRING );
	return info;
}

// Space separated checksums or names of all loaded pk3 files. Servers with
// sv_pure set pass them to clients.
const char *FS_LoadedPakChecksums( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_LOADED_CHECKSUMS, info );
}

const char *FS_LoadedPakNames( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_LOADED_NAMES, info );
}

// The server compares these with what clients send back.
const char *FS_LoadedPakPureChecksums( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_LOADED_PURE_CHECKSUMS, info );
}

// The same for pk3 files that clients need, so they can download them.
const char *FS_ReferencedPakChecksums( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_NEEDED_CHECKSUMS, info );
}

const char *FS_ReferencedPakNames( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_NEEDED_NAMES, info );
}

// What a client sends to a pure server: "cgame ui @ ref1 ref2 ref3 ..."
const char *FS_ReferencedPakPureChecksums( void ) {
	static char info[BIG_INFO_STRING];
	return FS_Describe( IDT3_FS_PROOF, info );
}

void FS_ClearPakReferences( int flags ) {
	idt3_rs_fs_forget_references( FS_Rust(), flags ? flags : -1 );
}

static int FS_TokenizeChecksums( const char *pakSums, uint32_t *sums ) {
	const int count = ( Cmd_TokenizeString( pakSums ), Cmd_Argc() );

	for ( int i = 0; i < count; i++ ) {
		sums[i] = atoi( Cmd_Argv( i ) );
	}
	return count;
}

/*
=====================
FS_PureServerSetLoadedPaks

If the string is empty, all data sources will be allowed.
If not empty, only pk3 files that match one of the space
separated checksums will be checked for files, with the
exception of .cfg and .dat files.
=====================
*/
void FS_PureServerSetLoadedPaks( const char *pakSums, const char *pakNames ) {
	uint32_t sums[MAX_STRING_TOKENS];

	fs_numServerPaks = FS_TokenizeChecksums( pakSums, sums );
	idt3_rs_fs_set_allowed( FS_Rust(), sums, fs_numServerPaks );

	if ( fs_numServerPaks ) {
		Com_DPrintf( "Connected to a pure server.\n" );
	} else if ( fs_reordered ) {
		// https://zerowing.idsoftware.com/bugzilla/show_bug.cgi?id=540
		// force a restart to make sure the search order will be correct
		Com_DPrintf( "FS search reorder is required\n" );
		FS_Restart( fs_checksumFeed );
	}
}

/*
=====================
FS_PureServerSetReferencedPaks

The checksums and names of the pk3 files referenced at the server
are sent to the client and stored here. The client will use these
checksums to see if any pk3 files need to be auto-downloaded.
=====================
*/
void FS_PureServerSetReferencedPaks( const char *pakSums, const char *pakNames ) {
	uint32_t	sums[MAX_STRING_TOKENS];
	char		names[BIG_INFO_STRING + MAX_STRING_TOKENS];	// as large as what is tokenized
	size_t		length = 0;
	int			count = FS_TokenizeChecksums( pakSums, sums );

	Cmd_TokenizeString( pakNames ? pakNames : "" );
	count = MIN( count, Cmd_Argc() );
	for ( int i = 0; i < count; i++ ) {
		Q_strncpyz( names + length, Cmd_Argv( i ), sizeof( names ) - length );
		length += strlen( names + length ) + 1;
	}
	idt3_rs_fs_set_server_packs( FS_Rust(), sums, count, names, length );
}
