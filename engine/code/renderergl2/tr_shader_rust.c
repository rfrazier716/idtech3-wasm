/*
 * idtech3-wasm: material scripts on top of rust/render.
 *
 * Included by tr_shader.c in place of its own code for these, which it still
 * contains as the reference (IDT3_C_SHADER_TEXT). C picks and reads the files
 * and prints what Rust objects to; Rust checks them and finds definitions.
 */
#include "tr_shader_rust.h"

#define	MAX_SHADER_FILES	4096

// Replaced by the next scan. Not on the hunk, so clearing that does no harm.
static idt3_materials_t *s_materials;

static char *FindShaderInShaderText( const char *shadername ) {
	if ( !s_materials ) {
		return NULL;
	}
	// ParseShader wants a char *, but only reads
	return (char *)idt3_rs_materials_find( s_materials, shadername, strlen( shadername ) );
}

// Names and tokens are cut off where the C parser had to.
static void WarnAboutScript( const char *filename, int status, const idt3_script_fault_t *fault ) {
	const int	nameLength = MIN( fault->nameLength, MAX_QPATH - 1 );

	if ( status == IDT3_SCRIPT_NOT_CLOSED ) {
		ri.Printf( PRINT_WARNING, "WARNING: Ignoring shader file %s. Shader \"%.*s\" on line %d missing closing brace.\n",
			filename, nameLength, fault->name, (int)fault->line );
		return;
	}
	ri.Printf( PRINT_WARNING, "WARNING: Ignoring shader file %s. Shader \"%.*s\" on line %d missing opening brace",
		filename, nameLength, fault->name, (int)fault->line );
	if ( fault->found ) {
		ri.Printf( PRINT_WARNING, " (found \"%.*s\" on line %d)",
			(int)MIN( fault->foundLength, MAX_TOKEN_CHARS - 1 ), fault->found, (int)fault->foundLine );
	}
	ri.Printf( PRINT_WARNING, ".\n" );
}

static void ScanAndLoadShaderFiles( void ) {
	char	**files;
	int		count, i;

	// Also what a scan left behind that ended in an error
	if ( s_materials ) {
		idt3_rs_materials_free( s_materials );
		s_materials = NULL;
	}

	files = ri.FS_ListFiles( "scripts", ".shader", &count );
	if ( !files || !count ) {
		ri.Printf( PRINT_WARNING, "WARNING: no shader files found\n" );
		return;
	}

	s_materials = idt3_rs_materials_new();
	for ( i = 0; i < MIN( count, MAX_SHADER_FILES ); i++ ) {
		idt3_script_fault_t	fault;
		char	filename[MAX_QPATH];
		char	*extension, *text = NULL;
		long	length;
		int		status;

		// an .mtr file of the same name comes first
		Com_sprintf( filename, sizeof( filename ), "scripts/%s", files[i] );
		if ( ( extension = strrchr( filename, '.' ) ) != NULL ) {
			strcpy( extension, ".mtr" );
		}
		if ( ri.FS_ReadFile( filename, NULL ) <= 0 ) {
			Com_sprintf( filename, sizeof( filename ), "scripts/%s", files[i] );
		}

		ri.Printf( PRINT_DEVELOPER, "...loading '%s'\n", filename );
		length = ri.FS_ReadFile( filename, (void **)&text );
		if ( !text ) {
			ri.Error( ERR_DROP, "Couldn't load %s", filename );
		}

		status = idt3_rs_materials_add( s_materials, text, length, &fault );
		if ( status != IDT3_SCRIPT_OK ) {
			WarnAboutScript( filename, status, &fault );
		}
		ri.FS_FreeFile( text );
	}
	idt3_rs_materials_finish( s_materials );
	ri.FS_FreeFileList( files );
}
