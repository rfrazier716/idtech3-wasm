/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
extern int hostFault;

int __real_idt3_rs_sv_rcon( void *console, const char *line, const char *offered, const char *password,
	int now, char *command, int size );

int __wrap_idt3_rs_sv_rcon( void *console, const char *line, const char *offered, const char *password,
	int now, char *command, int size ) {
	int verdict;

	if ( hostFault == 1 ) while ( *line == ' ' ) line++;	/* the walk starts at the word, not the byte */
	if ( hostFault == 2 ) now = 0;	/* the shared bucket never drains */
	if ( hostFault == 3 && !*password ) password = "pw";	/* no password taken for one */
	if ( hostFault == 4 ) size = 1000;	/* commands cut early */
	verdict = __real_idt3_rs_sv_rcon( console, line, offered, password, now, command, size );
	if ( hostFault == 5 && verdict == 1 ) verdict = 2;	/* no password reported as a bad one */
	if ( hostFault == 6 && verdict == 0 ) verdict = 2;	/* the shared bucket ignored */
	if ( hostFault == 7 && verdict == 3 ) {	/* trailing blanks dropped */
		size_t n = strlen( command );
		while ( n && command[n - 1] == ' ' ) command[--n] = 0;
	}
	return verdict;
}
