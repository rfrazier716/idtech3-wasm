#include <setjmp.h>
#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"

// not declared in qcommon.h
char	**FS_ListFilteredFiles( const char *path, const char *extension, char *filter, int *numfiles,
			qboolean stripPath, qboolean allowNonPureFilesOnDisk );
void	FS_Path_f( void );
void	FS_Which_f( void );
extern qboolean com_fullyInitialized;

extern int		hostFault;			// which fault to inject, 0 for none (faults.c)
extern jmp_buf	hostError;			// where Com_Error goes
extern char		hostErrorText[1024];

void	Host_Init( void );
void	Host_Printed( const char *text );	// in driver.c
