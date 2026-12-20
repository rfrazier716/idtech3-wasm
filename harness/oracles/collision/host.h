#ifndef COLLISION_ORACLE_HOST_H
#define COLLISION_ORACLE_HOST_H

#include <setjmp.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"
#include "qcommon/cm_public.h"

extern int		hostFault;
extern jmp_buf	hostError;
extern char		hostErrorText[1024];
extern int		hostBotDebugCalls;
extern int		hostBotDebugLastVal;

void Host_Init( void );
void Host_ResetHunk( void );
void Host_SetMapRoot( const char *dir );

#endif
