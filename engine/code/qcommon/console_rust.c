/*
 * idtech3-wasm: cvars, commands and the command buffer run in Rust
 * (rust/runtime, binder/src/console.rs). Replaces cvar.c and cmd.c, which
 * stay in the tree as the reference.
 *
 * This file keeps the C names. Rust returns before anything here prints,
 * raises an error, reads a script or runs an engine command, so no Rust
 * frame is live when C may longjmp. The cvar_t records engine code holds
 * are owned by Rust and rewritten by it after each call.
 */
#include "q_shared.h"
#include "qcommon.h"
#include "console_rust.h"

_Static_assert( sizeof( cvar_t ) == 76, "cvar_t layout is shared with binder/src/console.rs" );
_Static_assert( sizeof( vmCvar_t ) == 272, "vmCvar_t layout is shared with binder/src/console.rs" );

static idt3_console_t *console;

static idt3_console_t *Console( void ) {
	if ( !console ) {
		console = idt3_rs_console_new();
	}
	return console;
}

/* The console Engine for the server host shim (sv_rust.c).
 * C-internal: both shims are C, so this is not a seam. */
idt3_console_t *idt3_c_console_engine( void ) {
	return Console();
}

void SV_RustOperator( void );

// Prints what the last call said, then raises its error if it had one.
static void Settle( void ) {
	const char *text;
	int kind;

	while ( ( text = idt3_rs_console_output( console ) ) != NULL ) {
		Com_Printf( "%s", text );
	}
	if ( ( text = idt3_rs_console_fault( console, &kind ) ) != NULL ) {
		Com_Error( kind, "%s", text );
	}
}

int *Cvar_ModifiedFlags( void ) {
	return idt3_rs_cvar_modified_flags( Console() );
}

/*
==============================================================================

CVARS

==============================================================================
*/

cvar_t *Cvar_Get( const char *var_name, const char *var_value, int flags ) {
	cvar_t *var;

	if ( !var_name || !var_value ) {
		Com_Error( ERR_FATAL, "Cvar_Get: NULL parameter" );
	}
	var = idt3_rs_cvar_get( Console(), var_name, var_value, flags );
	if ( !var && com_errorEntered ) {
		int kind;
		idt3_rs_console_fault( console, &kind );	// too many cvars while failing anyway
	}
	Settle();
	return var;
}

cvar_t *Cvar_Set2( const char *var_name, const char *value, qboolean force ) {
	cvar_t *var = idt3_rs_cvar_set( Console(), var_name, value, force );
	Settle();
	return var;
}

void Cvar_Set( const char *var_name, const char *value ) {
	Cvar_Set2( var_name, value, qtrue );
}

void Cvar_SetSafe( const char *var_name, const char *value ) {
	idt3_rs_cvar_set_safe( Console(), var_name, value );
	Settle();
}

void Cvar_SetLatched( const char *var_name, const char *value ) {
	Cvar_Set2( var_name, value, qfalse );
}

void Cvar_SetValue( const char *var_name, float value ) {
	char val[32];

	if ( value == (int)value ) {
		Com_sprintf( val, sizeof( val ), "%i", (int)value );
	} else {
		Com_sprintf( val, sizeof( val ), "%f", value );
	}
	Cvar_Set( var_name, val );
}

void Cvar_SetValueSafe( const char *var_name, float value ) {
	char val[32];

	if ( Q_isintegral( value ) ) {
		Com_sprintf( val, sizeof( val ), "%i", (int)value );
	} else {
		Com_sprintf( val, sizeof( val ), "%f", value );
	}
	Cvar_SetSafe( var_name, val );
}

void Cvar_Reset( const char *var_name ) {
	Cvar_Set2( var_name, NULL, qfalse );
}

void Cvar_ForceReset( const char *var_name ) {
	Cvar_Set2( var_name, NULL, qtrue );
}

void Cvar_SetCheatState( void ) {
	idt3_rs_cvar_reset_cheats( Console() );
	Settle();
}

float Cvar_VariableValue( const char *var_name ) {
	cvar_t *var = idt3_rs_cvar_find( Console(), var_name );
	return var ? var->value : 0;
}

int Cvar_VariableIntegerValue( const char *var_name ) {
	cvar_t *var = idt3_rs_cvar_find( Console(), var_name );
	return var ? var->integer : 0;
}

char *Cvar_VariableString( const char *var_name ) {
	cvar_t *var = idt3_rs_cvar_find( Console(), var_name );
	return var ? var->string : "";
}

void Cvar_VariableStringBuffer( const char *var_name, char *buffer, int bufsize ) {
	cvar_t *var = idt3_rs_cvar_find( Console(), var_name );

	// only a cvar that exists is copied with Q_strncpyz's zero fill; guests
	// can see the difference
	if ( !var ) {
		*buffer = 0;
	} else {
		Q_strncpyz( buffer, var->string, bufsize );
	}
}

int Cvar_Flags( const char *var_name ) {
	cvar_t *var = idt3_rs_cvar_find( Console(), var_name );

	if ( !var ) {
		return CVAR_NONEXISTENT;
	}
	return var->modified ? ( var->flags | CVAR_MODIFIED ) : var->flags;
}

void Cvar_CommandCompletion( void (*callback)( const char *s ) ) {
	const char *name;
	int n;

	for ( n = 0; ( name = idt3_rs_cvar_name( Console(), n ) ) != NULL; n++ ) {
		callback( name );
	}
}

void Cvar_WriteVariables( fileHandle_t f ) {
	const char *lines = idt3_rs_cvar_archive( Console() );

	Settle();
	FS_Write( lines, strlen( lines ), f );
}

void Cvar_Restart( qboolean unsetVM ) {
	idt3_rs_cvar_restart( Console(), unsetVM );
	Settle();
}

void Cvar_Restart_f( void ) {
	Cvar_Restart( qfalse );
}

char *Cvar_InfoString( int bit ) {
	char *info = (char *)idt3_rs_cvar_info( Console(), bit, 0 );
	Settle();
	return info;
}

char *Cvar_InfoString_Big( int bit ) {
	char *info = (char *)idt3_rs_cvar_info( Console(), bit, 1 );
	Settle();
	return info;
}

void Cvar_InfoStringBuffer( int bit, char *buff, int buffsize ) {
	Q_strncpyz( buff, Cvar_InfoString( bit ), buffsize );
}

void Cvar_CheckRange( cvar_t *var, float min, float max, qboolean integral ) {
	idt3_rs_cvar_check_range( Console(), var, min, max, integral );
	Settle();
}

void Cvar_SetDescription( cvar_t *var, const char *var_description ) {
	idt3_rs_cvar_describe( Console(), var, var_description );
	Settle();
}

void Cvar_Register( vmCvar_t *vmCvar, const char *varName, const char *defaultValue, int flags ) {
	idt3_rs_cvar_register( Console(), vmCvar, varName, defaultValue, flags );
	Settle();
}

void Cvar_Update( vmCvar_t *vmCvar ) {
	idt3_rs_cvar_update( Console(), vmCvar );
	Settle();
}

void Cvar_CompleteCvarName( char *args, int argNum ) {
	if ( argNum == 2 ) {
		// Skip "<cmd> "
		char *p = Com_SkipTokens( args, 1, " " );

		if ( p > args ) {
			Field_CompleteCommand( p, qfalse, qtrue );
		}
	}
}

void Cvar_Init( void ) {
	static const char *const named[] = { "toggle", "set", "sets", "setu", "seta", "reset", "unset" };
	int i;

	idt3_rs_cvar_init( Console() );
	Settle();
	for ( i = 0; i < ARRAY_LEN( named ); i++ ) {
		Cmd_SetCommandCompletionFunc( named[i], Cvar_CompleteCvarName );
	}
}

/*
==============================================================================

COMMANDS

==============================================================================
*/

void Cmd_Init( void ) {
	idt3_rs_cmd_init( Console() );
	Settle();
	Cmd_SetCommandCompletionFunc( "exec", Cmd_CompleteCfgName );
	Cmd_SetCommandCompletionFunc( "execq", Cmd_CompleteCfgName );
	Cmd_SetCommandCompletionFunc( "vstr", Cvar_CompleteCvarName );
}

void Cmd_AddCommand( const char *cmd_name, xcommand_t function ) {
	idt3_rs_cmd_add( Console(), cmd_name, function );
	Settle();
}

void Cmd_SetCommandCompletionFunc( const char *command, completionFunc_t complete ) {
	idt3_rs_cmd_set_completion( Console(), command, complete );
}

void Cmd_RemoveCommand( const char *cmd_name ) {
	idt3_rs_cmd_remove( Console(), cmd_name );
}

void Cmd_RemoveCommandSafe( const char *cmd_name ) {
	idt3_rs_cmd_remove_guest( Console(), cmd_name );
	Settle();
}

void Cmd_CommandCompletion( void (*callback)( const char *s ) ) {
	const char *name;
	int n;

	for ( n = 0; ( name = idt3_rs_cmd_name( Console(), n ) ) != NULL; n++ ) {
		callback( name );
	}
}

void Cmd_CompleteArgument( const char *command, char *args, int argNum ) {
	completionFunc_t complete = idt3_rs_cmd_completion( Console(), command );

	if ( complete ) {
		complete( args, argNum );
	}
}

void Cmd_CompleteCfgName( char *args, int argNum ) {
	if ( argNum == 2 ) {
		Field_CompleteFilename( "", "cfg", NULL, qfalse, qtrue );
	}
}

int Cmd_Argc( void ) {
	return idt3_rs_cmd_argc( Console() );
}

char *Cmd_Argv( int arg ) {
	return idt3_rs_cmd_argv( Console(), arg );
}

void Cmd_ArgvBuffer( int arg, char *buffer, int bufferLength ) {
	Q_strncpyz( buffer, Cmd_Argv( arg ), bufferLength );
}

char *Cmd_Args( void ) {
	return idt3_rs_cmd_args( Console(), 1, 0 );
}

char *Cmd_ArgsFrom( int arg ) {
	return idt3_rs_cmd_args( Console(), arg, 1 );
}

void Cmd_ArgsBuffer( char *buffer, int bufferLength ) {
	Q_strncpyz( buffer, Cmd_Args(), bufferLength );
}

char *Cmd_Cmd( void ) {
	return idt3_rs_cmd_line( Console() );
}

void Cmd_Args_Sanitize( void ) {
	idt3_rs_cmd_sanitize( Console() );
}

void Cmd_TokenizeString( const char *text_in ) {
	idt3_rs_cmd_tokenize( Console(), text_in, 0 );
}

void Cmd_TokenizeStringIgnoreQuotes( const char *text_in ) {
	idt3_rs_cmd_tokenize( Console(), text_in, 1 );
}

void Cmd_ExecuteString( const char *text ) {
	xcommand_t function = NULL;
	const char *file = NULL;
	int quiet = 0;

	switch ( idt3_rs_cmd_execute( Console(), text, &function, &file, &quiet ) ) {
	case 0:
		Settle();
		return;
	case 1:
		Settle();
		function();
		return;
	case 4:
		/* An operator command on the Rust server host
		 * (M3.11): settle, then the shim builds the
		 * externals and re-enters through resume kind 6.
		 * Unreachable flag-off: no operator handler is
		 * registered without the host. */
		Settle();
		SV_RustOperator();
		return;
	case 3: {
		char name[MAX_QPATH];
		union {
			char *c;
			void *v;
		} f;

		Settle();
		Q_strncpyz( name, file, sizeof( name ) );
		FS_ReadFile( name, &f.v );
		idt3_rs_cmd_exec_file( console, name, quiet, f.c );
		if ( f.v ) {
			FS_FreeFile( f.v );
		}
		Settle();
		return;
	}
	default:
		Settle();
		break;
	}

	// nobody in the console knows it: the guests, the server, then the
	// server we are connected to
	if ( com_cl_running && com_cl_running->integer && CL_GameCommand() ) {
		return;
	}
	if ( com_sv_running && com_sv_running->integer && SV_GameCommand() ) {
		return;
	}
	if ( com_cl_running && com_cl_running->integer && UI_GameCommand() ) {
		return;
	}
	CL_ForwardCommandToServer( text );
}

/*
==============================================================================

COMMAND BUFFER

==============================================================================
*/

void Cbuf_Init( void ) {
	Console();
}

void Cbuf_AddText( const char *text ) {
	idt3_rs_cbuf_add( Console(), text );
	Settle();
}

void Cbuf_InsertText( const char *text ) {
	idt3_rs_cbuf_insert( Console(), text );
	Settle();
}

void Cbuf_Execute( void ) {
	idt3_cbuf_reading_t reading = { { 0, 0 } };
	char line[1024];
	const char *next;

	while ( ( next = idt3_rs_cbuf_next( Console(), &reading ) ) != NULL ) {
		Q_strncpyz( line, next, sizeof( line ) );
		Cmd_ExecuteString( line );
	}
}

void Cbuf_ExecuteText( int exec_when, const char *text ) {
	switch ( exec_when ) {
	case EXEC_NOW:
		if ( text && strlen( text ) > 0 ) {
			idt3_rs_cbuf_note_now( Console(), text );
			Settle();
			Cmd_ExecuteString( text );
		} else {
			Cbuf_Execute();
			idt3_rs_cbuf_note_now( Console(), NULL );
			Settle();
		}
		break;
	case EXEC_INSERT:
		Cbuf_InsertText( text );
		break;
	case EXEC_APPEND:
		Cbuf_AddText( text );
		break;
	default:
		Com_Error( ERR_FATAL, "Cbuf_ExecuteText: bad exec_when" );
	}
}
