/*
 * Generated cgame guest trap prototypes. Do not edit by hand.
 * Source of truth: harness/checks/qvm-traps/trap_signatures.json
 * Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py
 */
#ifndef VM_TRAP_PROTOTYPES_CGAME_H
#define VM_TRAP_PROTOTYPES_CGAME_H

/* Include after the module local header: parameter types
 * (vec3_t, trace_t, ...) must already be declared. */

void trap_Print(const char * string);
void trap_Error(const char * string);
int trap_Milliseconds(void);
void trap_Cvar_Register(vmCvar_t * vmCvar, const char * varName, const char * defaultValue, int flags);
void trap_Cvar_Update(vmCvar_t * vmCvar);
void trap_Cvar_Set(const char * var_name, const char * value);
void trap_Cvar_VariableStringBuffer(const char * var_name, char * buffer, int bufsize);
int trap_Argc(void);
void trap_Argv(int n, char * buffer, int bufferLength);
void trap_Args(char * buffer, int bufferLength);
int trap_FS_FOpenFile(const char * qpath, fileHandle_t * file, fsMode_t mode);
void trap_FS_Read(void * buffer, int len, fileHandle_t f);
void trap_FS_Write(const void * buffer, int len, fileHandle_t f);
void trap_FS_FCloseFile(fileHandle_t f);
void trap_SendConsoleCommand(const char * text);
void trap_AddCommand(const char * cmdName);
void trap_SendClientCommand(const char * s);
void trap_UpdateScreen(void);
void trap_CM_LoadMap(const char * mapname);
int trap_CM_NumInlineModels(void);
clipHandle_t trap_CM_InlineModel(int index);
clipHandle_t trap_CM_TempBoxModel(const vec3_t mins, const vec3_t maxs);
int trap_CM_PointContents(const vec3_t p, clipHandle_t model);
int trap_CM_TransformedPointContents(const vec3_t p, clipHandle_t model, const vec3_t origin, const vec3_t angles);
void trap_CM_BoxTrace(trace_t * results, const vec3_t start, const vec3_t end, const vec3_t mins, const vec3_t maxs, clipHandle_t model, int brushmask);
void trap_CM_TransformedBoxTrace(trace_t * results, const vec3_t start, const vec3_t end, const vec3_t mins, const vec3_t maxs, clipHandle_t model, int brushmask, const vec3_t origin, const vec3_t angles);
int trap_CM_MarkFragments(int numPoints, const vec3_t * points, const vec3_t projection, int maxPoints, vec3_t pointBuffer, int maxFragments, markFragment_t * fragmentBuffer);
void trap_S_StartSound(vec3_t origin, int entityNum, int entchannel, sfxHandle_t sfx);
void trap_S_StartLocalSound(sfxHandle_t sfx, int channelNum);
void trap_S_ClearLoopingSounds(qboolean killall);
void trap_S_AddLoopingSound(int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx);
void trap_S_UpdateEntityPosition(int entityNum, const vec3_t origin);
void trap_S_Respatialize(int entityNum, const vec3_t origin, vec3_t axis[3], int inwater);
sfxHandle_t trap_S_RegisterSound(const char * sample, qboolean compressed);
void trap_S_StartBackgroundTrack(const char * intro, const char * loop);
void trap_R_LoadWorldMap(const char * mapname);
qhandle_t trap_R_RegisterModel(const char * name);
qhandle_t trap_R_RegisterSkin(const char * name);
qhandle_t trap_R_RegisterShader(const char * name);
void trap_R_ClearScene(void);
void trap_R_AddRefEntityToScene(const refEntity_t * re);
void trap_R_AddPolyToScene(qhandle_t hShader, int numVerts, const polyVert_t * verts);
void trap_R_AddLightToScene(const vec3_t org, float intensity, float r, float g, float b);
void trap_R_RenderScene(const refdef_t * fd);
void trap_R_SetColor(const float * rgba);
void trap_R_DrawStretchPic(float x, float y, float w, float h, float s1, float t1, float s2, float t2, qhandle_t hShader);
void trap_R_ModelBounds(clipHandle_t model, vec3_t mins, vec3_t maxs);
int trap_R_LerpTag(orientation_t * tag, clipHandle_t mod, int startFrame, int endFrame, float frac, const char * tagName);
void trap_GetGlconfig(glconfig_t * glconfig);
void trap_GetGameState(gameState_t * gamestate);
void trap_GetCurrentSnapshotNumber(int * snapshotNumber, int * serverTime);
qboolean trap_GetSnapshot(int snapshotNumber, snapshot_t * snapshot);
qboolean trap_GetServerCommand(int serverCommandNumber);
int trap_GetCurrentCmdNumber(void);
qboolean trap_GetUserCmd(int cmdNumber, usercmd_t * ucmd);
void trap_SetUserCmdValue(int stateValue, float sensitivityScale);
qhandle_t trap_R_RegisterShaderNoMip(const char * name);
int trap_MemoryRemaining(void);
void trap_R_RegisterFont(const char * fontName, int pointSize, fontInfo_t * font);
qboolean trap_Key_IsDown(int keynum);
int trap_Key_GetCatcher(void);
void trap_Key_SetCatcher(int catcher);
int trap_Key_GetKey(const char * binding);
int trap_PC_AddGlobalDefine(char * define);
int trap_PC_LoadSource(const char * filename);
void trap_PC_FreeSource(int handle);
int trap_PC_ReadToken(int handle, pc_token_t * pc_token);
int trap_PC_SourceFileAndLine(int handle, char * filename, int * line);
void trap_S_StopBackgroundTrack(void);
int trap_RealTime(qtime_t * qtime);
void trap_SnapVector(float * v);
void trap_RemoveCommand(const char * cmdName);
int trap_R_LightForPoint(vec3_t point, vec3_t ambientLight, vec3_t directedLight, vec3_t lightDir);
int trap_CIN_PlayCinematic(const char * arg0, int xpos, int ypos, int width, int height, int bits);
e_status trap_CIN_StopCinematic(int handle);
e_status trap_CIN_RunCinematic(int handle);
void trap_CIN_DrawCinematic(int handle);
void trap_CIN_SetExtents(int handle, int x, int y, int w, int h);
void trap_R_RemapShader(const char * oldShader, const char * newShader, const char * timeOffset);
void trap_S_AddRealLoopingSound(int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx);
void trap_S_StopLoopingSound(int entityNum);
clipHandle_t trap_CM_TempCapsuleModel(const vec3_t mins, const vec3_t maxs);
void trap_CM_CapsuleTrace(trace_t * results, const vec3_t start, const vec3_t end, const vec3_t mins, const vec3_t maxs, clipHandle_t model, int brushmask);
void trap_CM_TransformedCapsuleTrace(trace_t * results, const vec3_t start, const vec3_t end, const vec3_t mins, const vec3_t maxs, clipHandle_t model, int brushmask, const vec3_t origin, const vec3_t angles);
void trap_R_AddAdditiveLightToScene(const vec3_t org, float intensity, float r, float g, float b);
qboolean trap_GetEntityToken(char * buffer, int bufferSize);
void trap_R_AddPolysToScene(qhandle_t hShader, int numVerts, const polyVert_t * verts, int numPolys);
qboolean trap_R_inPVS(const vec3_t p1, const vec3_t p2);
int trap_FS_Seek(fileHandle_t f, long offset, int origin);
void * memset(void * dest, int c, int count);
void * memcpy(void * dest, const void * src, int count);
char * strncpy(char * dest, const char * src, int count);
float sin(float x);
float cos(float x);
float atan2(float y, float x);
float sqrt(float x);
float floor(float x);
float ceil(float x);
float acos(float x);

#endif /* VM_TRAP_PROTOTYPES_CGAME_H */
