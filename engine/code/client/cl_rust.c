/*
 * idtech3-wasm: Rust client host flip shim (M7.1).
 *
 * Compiled only with IDT3_RUST_CLIENT. Defines the CL_* entry
 * points callers already use (the C definitions are renamed *_C
 * per-file in client.cmake and stay linked as retained services
 * until M7.3 deletion), the idt3_c_client_* service definitions
 * the binder imports, the endpoint table (netadr_t identity the
 * transport contract keeps opaque), and the mirror writes into
 * cls/clc/cl fields retained readers use.
 *
 * Raising work rides answer requests: performed here with no Rust
 * frame live, then resumed. Com_Error only after an entry returns.
 */
#include "client.h"
#include "cl_rust.h"
#include "../qcommon/vm_local.h"

idt3_console_t *idt3_c_console_engine(void);

/* File-effect state (downloads/demo): one open file, as C lays out. */
static fileHandle_t fx_file;
static char fx_path[MAX_QPATH];
static char fx_from[MAX_QPATH];
#define ENGINE idt3_c_console_engine()

/* Renamed C definitions (client.cmake compile definitions). */
void CL_Init_C(void);
void CL_Frame_C(int msec);
void CL_Disconnect_C(qboolean showMainMenu);
void CL_Shutdown_C(char *finalmsg, qboolean disconnect, qboolean quit);
void CL_PacketEvent_C(netadr_t from, msg_t *msg);
void CL_KeyEvent_C(int key, qboolean down, unsigned time);
void CL_CharEvent_C(int key);
void CL_MouseEvent_C(int dx, int dy, int time);
void SCR_UpdateScreen_C(void);
int CL_CgameSystemCalls_C(int *args);
void CL_MapLoading_C(void);
void CL_FlushMemory_C(void);
void CL_ShutdownAll_C(qboolean shutdownRef);
void CL_StartHunkUsers_C(qboolean rendererOnly);
void CL_Vid_Restart_f_C(void);
void CL_Snd_Restart_f_C(void);
qboolean CL_GameCommand_C(void);
void CL_CGameRendering_C(stereoFrame_t stereo);
void CL_SetCGameTime_C(void);
void CL_FirstSnapshot_C(void);
void CL_AddReliableCommand_C(const char *cmd, qboolean isDisconnectCmd);
void CL_ForwardCommandToServer_C(const char *string);
void CL_ReadDemoMessage_C(void);
void CL_NextDemo_C(void);
void CL_StartDemoLoop_C(void);
int CL_ServerStatus_C(char *serverAddress, char *serverStatusString, int maxLen);
void CL_GetPing_C(int n, char *buf, int buflen, int *pingtime);
void CL_GetPingInfo_C(int n, char *buf, int buflen);
void CL_ClearPing_C(int n);
int CL_GetPingQueueCount_C(void);
qboolean CL_UpdateVisiblePings_f_C(int source);
void CL_SetModel_f_C(void);
void CL_Video_f_C(void);
void CL_StopVideo_f_C(void);
void CL_PlayCinematic_f_C(void);
void SCR_DrawCinematic_C(void);
void SCR_DrawDemoRecording_C(void);
void SCR_DrawVoipMeter_C(void);
void SCR_DrawDebugGraph_C(void);
void CL_ShaderStateChanged_C(void);
qboolean CL_CheckPaused_C(void);
void CL_InitDownloads_C(void);
void CL_NextDownload_C(void);
void CL_VerifyCode_C(void);
void CL_SystemInfoChanged_C(void);
void CL_ParseServerMessage_C(msg_t *msg);
void CL_WritePacket_C(void);
void CL_Disconnect_f_C(void);
void CL_Record_f_C(void);
void CL_StopRecord_f_C(void);
void CL_PlayDemo_f_C(void);
void CL_Connect_f_C(void);
void CL_Reconnect_f_C(void);
void CL_LocalServers_f_C(void);
void CL_GlobalServers_f_C(void);
void CL_Rcon_f_C(void);
void CL_Ping_f_C(void);
void CL_ServerStatus_f_C(void);
void CL_ShowIP_f_C(void);
void CL_OpenedPK3List_f_C(void);
void CL_ReferencedPK3List_f_C(void);
void CL_Configstrings_f_C(void);
void CL_Clientinfo_f_C(void);
void CL_ForwardToServer_f_C(void);
void CL_Sayto_f_C(void);
void CL_Voip_f_C(void);

static qboolean rust_client_started;

/* ---- endpoint table: opaque id <-> netadr_t ---- */
#define MAX_ENDPOINTS 8192
static netadr_t endpoints[MAX_ENDPOINTS];
static int num_endpoints;

static uint64_t endpoint_id(netadr_t adr) {
	int i;
	for (i = 0; i < num_endpoints; i++) {
		/* NET_CompareAdr rejects loopback/bot types; identity for
		 * those is the type itself (C compares serverAddress
		 * loopback by type in CL_ConnectionlessPacket paths). */
		if (adr.type == NA_BOT && endpoints[i].type == NA_BOT) {
			return (uint64_t)(i + 1);
		}
		/* Loopback queue source is NA_LOOPBACK while the
		 * Emscripten resolver spells localhost 127.0.0.1; one
		 * endpoint identity for both (C native resolver gives
		 * NA_LOOPBACK for localhost, cl_main.c:1320). */
		if ((adr.type == NA_LOOPBACK ||
		     (adr.type == NA_IP && adr.ip[0] == 127)) &&
		    (endpoints[i].type == NA_LOOPBACK ||
		     (endpoints[i].type == NA_IP &&
		      endpoints[i].ip[0] == 127))) {
			return (uint64_t)(i + 1);
		}
		if (NET_CompareAdr(endpoints[i], adr)) {
			return (uint64_t)(i + 1);
		}
	}
	if (num_endpoints >= MAX_ENDPOINTS) {
		/* Table sized past global+other+ping maxima; ring-evict
		 * oldest rather than resetting every live identity. */
		static int evict;
		endpoints[evict] = adr;
		i = evict;
		evict = (evict + 1) % MAX_ENDPOINTS;
		return (uint64_t)(i + 1);
	}
	if (adr.type == NA_IP && adr.ip[0] == 127) {
		/* Deliver through the loopback queue, as the native
		 * localhost resolver's NA_LOOPBACK would. */
		memset(&adr, 0, sizeof(adr));
		adr.type = NA_LOOPBACK;
	}
	endpoints[num_endpoints] = adr;
	return (uint64_t)(++num_endpoints);
}

static qboolean endpoint_adr(uint64_t id, netadr_t *adr) {
	if (id == 0 || id > (uint64_t)num_endpoints) {
		return qfalse;
	}
	*adr = endpoints[id - 1];
	return qtrue;
}

static void fill_endpoint(netadr_t adr, idt3_cl_endpoint_t *out) {
	memset(out, 0, sizeof(*out));
	out->id = endpoint_id(adr);
	out->port = BigShort(adr.port);
	if (adr.type == NA_LOOPBACK) {
		out->locality = 1;
	} else if (Sys_IsLANAddress(adr)) {
		out->locality = 2;
	} else {
		out->locality = 3;
	}
	if (adr.type == NA_IP) {
		out->ip_kind = 4;
		memcpy(out->ip, adr.ip, 4);
	} else if (adr.type == NA_IP6) {
		out->ip_kind = 6;
		memcpy(out->ip, adr.ip6, 16);
	}
	Q_strncpyz((char *)out->display, NET_AdrToStringwPort(adr),
		sizeof(out->display));
}

/* ---- binder service definitions (idt3_c_client_*) ---- */

int idt3_c_client_send(uint64_t id, const unsigned char *bytes, int len) {
	netadr_t adr;
	if (!endpoint_adr(id, &adr)) {
		return 2;
	}
	NET_SendPacket(NS_CLIENT, len, bytes, adr);
	return 0;
}

int idt3_c_client_send_dest(int kind, int port,
		const unsigned char *bytes, int len) {
	netadr_t adr;
	memset(&adr, 0, sizeof(adr));
	switch (kind) {
	case 0: /* broadcast */
		adr.type = NA_BROADCAST;
		adr.port = BigShort((short)port);
		break;
	case 1: /* multicast */
		adr.type = NA_MULTICAST6;
		adr.port = BigShort((short)port);
		break;
	case 2: /* master */
		if (!NET_StringToAdr(MASTER_SERVER_NAME, &adr, NA_UNSPEC)) {
			return 3;
		}
		if (!adr.port) {
			adr.port = BigShort(PORT_MASTER);
		}
		break;
	default: /* authorize */
		if (!NET_StringToAdr(AUTHORIZE_SERVER_NAME, &adr, NA_UNSPEC)) {
			return 3;
		}
		if (!adr.port) {
			adr.port = BigShort(PORT_AUTHORIZE);
		}
		break;
	}
	NET_SendPacket(NS_CLIENT, len, bytes, adr);
	return 0;
}

int idt3_c_client_resolve(const unsigned char *name, int len,
		idt3_cl_endpoint_t *out) {
	char buf[256];
	netadr_t adr;
	int n = len < (int)sizeof(buf) - 1 ? len : (int)sizeof(buf) - 1;
	memcpy(buf, name, n);
	buf[n] = 0;
	if (!NET_StringToAdr(buf, &adr, NA_UNSPEC)) {
		return 1;
	}
	if (!adr.port) {
		adr.port = BigShort(PORT_SERVER);
	}
	fill_endpoint(adr, out);
	return 0;
}

int idt3_c_client_now_ms(void) {
	return Sys_Milliseconds();
}

int idt3_c_client_cvar(const unsigned char *name, int len,
		unsigned char *buf, int cap) {
	char nbuf[128];
	const char *value;
	int n = len < (int)sizeof(nbuf) - 1 ? len : (int)sizeof(nbuf) - 1;
	memcpy(nbuf, name, n);
	nbuf[n] = 0;
	if (!strcmp(nbuf, "keycatcher")) {
		return snprintf((char *)buf, cap, "%d", Key_GetCatcher());
	}
	if (!strcmp(nbuf, "ui_fullscreen")) {
		return snprintf((char *)buf, cap, "%d",
			(uivm && VM_Call(uivm, UI_IS_FULLSCREEN)) ? 1 : 0);
	}
	if (!strcmp(nbuf, "vid_width")) {
		return snprintf((char *)buf, cap, "%d", cls.glconfig.vidWidth);
	}
	if (!strcmp(nbuf, "cl_autoRecordStamp")) {
		qtime_t now;
		Com_RealTime(&now);
		return snprintf((char *)buf, cap, "%04d%02d%02d%02d%02d%02d",
			1900 + now.tm_year, 1 + now.tm_mon, now.tm_mday,
			now.tm_hour, now.tm_min, now.tm_sec);
	}
	if (!strcmp(nbuf, "vid_height")) {
		return snprintf((char *)buf, cap, "%d", cls.glconfig.vidHeight);
	}
	value = Cvar_VariableString(nbuf);
	n = (int)strlen(value);
	if (n > cap) {
		n = cap;
	}
	memcpy(buf, value, n);
	return n;
}

int idt3_c_client_pak_text(int query, unsigned char *buf, int cap) {
	const char *text = "";
	switch (query) {
	case 1: text = FS_ReferencedPakNames(); break;
	case 2: text = FS_ReferencedPakChecksums(); break;
	case 3: text = FS_ReferencedPakPureChecksums(); break;
	case 9: text = Cvar_InfoString(CVAR_USERINFO); break;
	case 10: {
		int n = (int)sizeof(cls.glconfig);
		if (n > cap) n = cap;
		memcpy(buf, &cls.glconfig, n);
		return n;
	}
	default: break;
	}
	{
		int n = (int)strlen(text);
		if (n > cap) {
			n = cap;
		}
		memcpy(buf, text, n);
		return n;
	}
}

int idt3_c_client_cgame_service_trap(const int *args, int count) {
	(void)count;
	return CL_CgameSystemCalls_C((int *)args);
}

int idt3_c_client_cgame_call(int export_, int a, int b, int c) {
	if (!cgvm) {
		return 0;
	}
	return VM_Call(cgvm, export_, a, b, c);
}

int idt3_c_client_cgame_loaded(void) {
	return cgvm != NULL;
}

void idt3_c_client_cgame_data(unsigned char **base, unsigned int *mask) {
	if (cgvm) {
		*base = cgvm->dataBase;
		*mask = cgvm->dataMask;
	} else {
		*base = NULL;
		*mask = 0;
	}
}

/* Retained service/screen/lifecycle codes (binder client_host.rs).
 * Cannot raise: each is a retained draw/update/teardown call whose
 * raising paths (map load, restart, command) ride requests. */
int idt3_c_client_service(int code, int a, int b,
		const unsigned char *text, int len) {
	char buf[1024];
	int n = len < (int)sizeof(buf) - 1 ? len : (int)sizeof(buf) - 1;
	if (n > 0 && text) {
		memcpy(buf, text, n);
	}
	buf[n > 0 ? n : 0] = 0;
	(void)b;
	switch (code) {
	/* lifecycle */
	case 1: case 2: case 3: case 4: case 5:
		/* init legs performed once by CL_Init_C in C order */
		break;
	case 6: CL_ShutdownCGame(); break;
	case 7: CL_ShutdownUI(); break;
	case 8: CL_ShutdownRef(); break;
	case 9: S_Shutdown(); break;
	case 10: CL_ShutdownInput(); break;
	case 11: Con_Shutdown(); break;
	case 12: S_DisableSounds(); break;
	case 13: S_ClearSoundBuffer(); break;
	case 14: CIN_CloseAllVideos(); break;
	case 15: CL_CloseAVI(); break;
	case 16: break; /* voice cleanup 8.3 */
	case 17:
		if (uivm) VM_Call(uivm, UI_SET_ACTIVE_MENU, UIMENU_NONE);
		break;
	case 18: CL_FlushMemory_C(); break;
	case 19: case 20: case 21: case 22: case 23:
		/* raising legs ride requests */
		break;
	case 24: SCR_UpdateScreen(); break;
	/* frame tail */
	case 40: S_Update(); break;
	case 41: CIN_RunCinematic(-1); break;
	case 42: Con_RunConsole(); break;
	case 43: break; /* VoIP capture static in cl_main.c; 8.3 */
	case 44: CL_TakeVideoFrame(); break;
	/* screen */
	case 50: re.BeginFrame((stereoFrame_t)a); break;
	case 51:
		return (uivm && VM_Call(uivm, UI_IS_FULLSCREEN)) ? 1 : 0;
	case 52:
		if (cls.glconfig.vidWidth * 480 > cls.glconfig.vidHeight * 640) {
			re.SetColor(g_color_table[0]);
			re.DrawStretchPic(0, 0, cls.glconfig.vidWidth,
				cls.glconfig.vidHeight, 0, 0, 0, 0, cls.whiteShader);
			re.SetColor(NULL);
		}
		break;
	case 53: SCR_DrawCinematic_C(); break;
	case 54: S_StopAllSounds(); break;
	case 55:
		if (uivm) VM_Call(uivm, UI_SET_ACTIVE_MENU, UIMENU_MAIN);
		break;
	case 56:
		if (uivm) VM_Call(uivm, UI_REFRESH, cls.realtime);
		break;
	case 57:
		if (uivm) VM_Call(uivm, UI_DRAW_CONNECT_SCREEN, a);
		break;
	case 58: break; /* cgame draw performed by host guest call */
	case 59: SCR_DrawDemoRecording_C(); break;
	case 60: SCR_DrawVoipMeter_C(); break;
	case 61: Con_DrawConsole(); break;
	case 62: SCR_DrawDebugGraph_C(); break;
	case 63: re.EndFrame(NULL, NULL); break;
	/* file effects (downloads/demo) */
	case 70: /* create/truncate */
		if (fx_file) FS_FCloseFile(fx_file);
		Q_strncpyz(fx_path, buf, sizeof(fx_path));
		fx_file = FS_FOpenFileWrite_HomeData(fx_path);
		break;
	case 71: /* append: path in buf, bytes follow as code 72 */
		if (!fx_file || strcmp(fx_path, buf)) {
			if (fx_file) FS_FCloseFile(fx_file);
			Q_strncpyz(fx_path, buf, sizeof(fx_path));
			fx_file = FS_FOpenFileAppend_HomeData(fx_path);
		}
		break;
	case 72: /* append bytes: text/len untruncated */
		if (fx_file && len > 0) FS_Write(text, len, fx_file);
		break;
	case 73: /* rename from */
		Q_strncpyz(fx_from, buf, sizeof(fx_from));
		break;
	case 74: /* rename to */
		if (fx_file && !strcmp(fx_path, fx_from)) {
			FS_FCloseFile(fx_file);
			fx_file = 0;
			fx_path[0] = 0;
		}
		FS_BaseDir_Rename_HomeData(fx_from, buf, qfalse);
		break;
	case 75: /* close */
		if (fx_file) {
			FS_FCloseFile(fx_file);
			fx_file = 0;
			fx_path[0] = 0;
		}
		break;
	case 76: /* restart filesystem */
		if (b) {
			FS_ConditionalRestart(a, qfalse);
		} else {
			FS_Restart(a);
		}
		break;
	case 78: /* auto-record start: domain recorder writes demo
	 * bytes through file effects; name recorded for the draw */
		Q_strncpyz(clc.demoName, buf, sizeof(clc.demoName));
		clc.demorecording = qtrue;
		break;
	case 79:
		clc.demorecording = qfalse;
		break;
	case 82: /* reset retained gamestate mirror */
		memset(&cl.gameState, 0, sizeof(cl.gameState));
		cl.gameState.dataCount = 1;
		break;
	case 81: { /* configstring mirror: index in a, value in buf */
		int len = (int)strlen(buf);
		if (a >= 0 && a < MAX_CONFIGSTRINGS &&
		    len + 1 + cl.gameState.dataCount <= MAX_GAMESTATE_CHARS) {
			cl.gameState.stringOffsets[a] = cl.gameState.dataCount;
			memcpy(cl.gameState.stringData + cl.gameState.dataCount,
				buf, len + 1);
			cl.gameState.dataCount += len + 1;
		}
		break;
	}
	case 84: { /* snapshot payload: ps words then entity words;
		      a=parseEntitiesNum b=numEntities */
		const unsigned char *p = text;
		int i;
		if (len >= (int)sizeof(cl.snap.ps)) {
			memcpy(&cl.snap.ps, p, sizeof(cl.snap.ps));
			p += sizeof(cl.snap.ps);
			for (i = 0; i < b; i++) {
				memcpy(&cl.parseEntities[(a + i) & (MAX_PARSE_ENTITIES - 1)],
				       p, sizeof(entityState_t));
				p += sizeof(entityState_t);
			}
		}
		break;
	}
	case 83: /* cgame draw: stereo in a, serverTime in b */
		cl.serverTime = b;
		if (clc.state == CA_PRIMED)
			clc.state = CA_ACTIVE;
		CL_CGameRendering_C((stereoFrame_t)a);
		break;
	case 86: { /* browser entry mirror: a=list b=index info in buf */
		serverInfo_t *server = NULL;
		if (a == 0 && b >= 0 && b < MAX_OTHER_SERVERS)
			server = &cls.localServers[b];
		else if (a == 1 && b >= 0 && b < MAX_GLOBAL_SERVERS)
			server = &cls.globalServers[b];
		else if (a == 2 && b >= 0 && b < MAX_OTHER_SERVERS)
			server = &cls.favoriteServers[b];
		if (server) {
			memset(server, 0, sizeof(*server));
			NET_StringToAdr(Info_ValueForKey(buf, "addr"), &server->adr, NA_IP);
			Q_strncpyz(server->hostName, Info_ValueForKey(buf, "hostname"), sizeof(server->hostName));
			Q_strncpyz(server->mapName, Info_ValueForKey(buf, "mapname"), sizeof(server->mapName));
			Q_strncpyz(server->game, Info_ValueForKey(buf, "game"), sizeof(server->game));
			server->clients = atoi(Info_ValueForKey(buf, "clients"));
			server->maxClients = atoi(Info_ValueForKey(buf, "sv_maxclients"));
			server->ping = atoi(Info_ValueForKey(buf, "ping"));
			server->minPing = atoi(Info_ValueForKey(buf, "minping"));
			server->maxPing = atoi(Info_ValueForKey(buf, "maxping"));
			server->gameType = atoi(Info_ValueForKey(buf, "gametype"));
			server->netType = atoi(Info_ValueForKey(buf, "nettype"));
			server->punkbuster = atoi(Info_ValueForKey(buf, "punkbuster"));
			server->g_needpass = atoi(Info_ValueForKey(buf, "g_needpass"));
			server->g_humanplayers = atoi(Info_ValueForKey(buf, "g_humanplayers"));
			server->visible = qtrue;
		}
		break;
	}
	case 88: /* retained first-snapshot leg: a=snapFlags */
		cl.snap.snapFlags = a;
		CL_FirstSnapshot_C();
		break;
	case 87: /* console print: a=developer, text in buf */
		if (a)
			Com_DPrintf("%s", buf);
		else
			Com_Printf("%s", buf);
		break;
	case 85: /* CG_INIT sequence args */
		clc.serverMessageSequence = a;
		clc.lastExecutedServerCommand = b;
		break;
	case 77: /* load level: cgame init retained */
		cl.oldFrameServerTime = 0;
		clc.checksumFeed = a;
		clc.clientNum = b;
		CL_InitCGame();
		break;
	default:
		break;
	}
	return 0;
}

/* ---- answer handling: lines, mirror, requests ---- */

static void apply_mirror(const idt3_cl_mirror_t *m) {
	clc.state = (connstate_t)m->state;
	cls.realtime = m->realtime;
	cls.frametime = m->frametime;
	cls.realFrametime = m->real_frametime;
	cls.framecount = m->framecount;
	clc.connectPacketCount = m->connect_packet_count;
	cl.serverTime = m->server_time;
	cl.snap.valid = m->snap_valid ? qtrue : qfalse;
	cl.snap.snapFlags = m->snap_flags;
	cl.snap.serverTime = m->snap_server_time;
	cl.snap.messageNum = m->snap_message_num;
	cl.snap.numEntities = m->snap_num_entities;
	cl.snap.parseEntitiesNum = m->snap_parse_entities_num;
	clc.netchan.incomingSequence = m->incoming_seq;
	clc.serverCommandSequence = m->server_cmd_seq;
	clc.reliableSequence = m->reliable_seq;
	clc.reliableAcknowledge = m->reliable_ack;
	clc.demoplaying = m->demo_playing ? qtrue : qfalse;
	/* cls.uiStarted stays C-authoritative: CL_StartHunkUsers
	 * gates CL_InitUI on it. */
	cls.numlocalservers = m->num_local;
	cls.numglobalservers = m->num_global;
	cls.numfavoriteservers = m->num_favorite;
	Q_strncpyz(clc.servername, (const char *)m->server_name,
		sizeof(clc.servername));
	Q_strncpyz(clc.serverMessage, (const char *)m->server_message,
		sizeof(clc.serverMessage));
	if (m->key_catcher != Key_GetCatcher()) {
		/* catcher stays C-authoritative for UI/console; Rust
		 * records it from key events */
	}
}

static void settle(idt3_cl_answer_t *answer) {
	int i;
	for (i = 0; i < answer->line_count; i++) {
		const idt3_cl_line_t *line = &answer->lines[i];
		int len = line->end - line->start;
		char buf[4096];
		if (len > (int)sizeof(buf) - 1) {
			len = (int)sizeof(buf) - 1;
		}
		memcpy(buf, answer->arena + line->start, len);
		buf[len] = 0;
		if (line->developer) {
			Com_DPrintf("%s", buf);
		} else {
			Com_Printf("%s", buf);
		}
	}
	apply_mirror(&answer->mirror);
	{
	int guard = 0;
	while (answer->step == 1 && guard++ < 64) {
		int request = answer->request;
		char text[1024];
		Q_strncpyz(text, answer->text ? answer->text : "", sizeof(text));
		switch (request) {
		case IDT3_CL_REQ_LOAD_MAP:
			/* Domain map_loading already ran; retained
			   CL_MapLoading_C would duplicate the C
			   connect flow (cl_main.c:1286). */
			break;
		case IDT3_CL_REQ_DROP_MENU:
			CL_Disconnect_C(qtrue);
			break;
		case IDT3_CL_REQ_RESTART_RENDERER:
			CL_Vid_Restart_f_C();
			break;
		case IDT3_CL_REQ_RESTART_SOUND:
			CL_Snd_Restart_f_C();
			break;
		case IDT3_CL_REQ_RUN_COMMAND:
			Cbuf_AddText(text);
			Cbuf_AddText("\n");
			break;
		case IDT3_CL_REQ_LOCAL_SERVER_START: {
			char cmd[1024];
			Com_sprintf(cmd, sizeof(cmd), "map %s\n", text);
			Cbuf_AddText(cmd);
			break;
		}
		case IDT3_CL_REQ_LOCAL_SERVER_STOP:
			Cbuf_AddText("killserver\n");
			break;
		default:
			break;
		}
		idt3_rs_client_request_resume(ENGINE, 0, 0, NULL, 0, answer);
		for (i = 0; i < answer->line_count; i++) {
			const idt3_cl_line_t *line = &answer->lines[i];
			int len = line->end - line->start;
			char buf[4096];
			if (len > (int)sizeof(buf) - 1) {
				len = (int)sizeof(buf) - 1;
			}
			memcpy(buf, answer->arena + line->start, len);
			buf[len] = 0;
			Com_Printf("%s", buf);
		}
		apply_mirror(&answer->mirror);
	}
	if (answer->step == 1) {
		Com_Printf("cl_rust: request loop guard tripped\n");
	}
	}
}

/* ---- CL_* entry points (Rust authoritative) ---- */

static void cmd_connect(void) {
	idt3_cl_answer_t answer;
	const char *arg = Cmd_Argv(1);
	idt3_rs_client_command(ENGINE, IDT3_CMD_CONNECT,
		(const unsigned char *)arg, (int)strlen(arg), &answer);
	settle(&answer);
}
static void cmd_disconnect(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_DISCONNECT, NULL, 0, &answer);
	settle(&answer);
}
static void cmd_reconnect(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_RECONNECT, NULL, 0, &answer);
	settle(&answer);
}
static void cmd_localservers(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_LOCALSERVERS, NULL, 0, &answer);
	settle(&answer);
}
static void cmd_globalservers(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_GLOBALSERVERS, NULL, 0, &answer);
	settle(&answer);
}
static void cmd_rcon(void) {
	idt3_cl_answer_t answer;
	char buf[1024];
	Q_strncpyz(buf, Cmd_Args(), sizeof(buf));
	idt3_rs_client_command(ENGINE, IDT3_CMD_RCON,
		(const unsigned char *)buf, (int)strlen(buf), &answer);
	settle(&answer);
}
static void cmd_record(void) {
	idt3_cl_answer_t answer;
	const char *arg = Cmd_Argv(1);
	idt3_rs_client_command(ENGINE, IDT3_CMD_RECORD,
		(const unsigned char *)arg, (int)strlen(arg), &answer);
	settle(&answer);
}
static void cmd_stoprecord(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_STOPRECORD, NULL, 0, &answer);
	settle(&answer);
}
void CL_ReadDemoMessage(void);
static void cmd_demo(void) {
	/* Host demo file walk (CL_WalkDemoExt, cl_main.c:995-1052):
	 * current protocol, then demo_protocols {67, 66}. Retained
	 * CL_PlayDemo_f_C cannot be used: its internal calls rename
	 * to *_C, bypassing the Rust feed. Records feed the Rust
	 * host through CL_ReadDemoMessage below. */
	idt3_cl_answer_t answer;
	const char *arg = Cmd_Argv(1);
	char name[MAX_OSPATH];
	static const int protocols[] = {71, 67, 66, 0};
	int i, protocol = -1;
	if (Cmd_Argc() != 2) {
		Com_Printf("demo <demoname>\n");
		return;
	}
	Cvar_Set("sv_killserver", "2");
	cmd_disconnect();
	for (i = 0; protocols[i]; i++) {
		Com_sprintf(name, sizeof(name), "demos/%s.dm_%d", arg, protocols[i]);
		FS_FOpenFileRead(name, &clc.demofile, qtrue);
		if (clc.demofile) {
			Com_Printf("Demo file: %s\n", name);
			protocol = protocols[i];
			break;
		}
		Com_Printf("Not found: %s\n", name);
	}
	if (!clc.demofile) {
		Com_Error(ERR_DROP, "couldn't open %s", name);
		return;
	}
	(void)protocol;
	Q_strncpyz(clc.demoName, arg, sizeof(clc.demoName));
	Con_Close();
	clc.state = CA_CONNECTED;
	clc.demoplaying = qtrue;
	Q_strncpyz(clc.servername, arg, sizeof(clc.servername));
	while (clc.state >= CA_CONNECTED && clc.state < CA_PRIMED) {
		CL_ReadDemoMessage();
	}
	clc.firstDemoFrameSkipped = qfalse;
	idt3_rs_client_command(ENGINE, IDT3_CMD_DEMO,
		(const unsigned char *)arg, (int)strlen(arg), &answer);
	settle(&answer);
}
static void cmd_input(void) {
	idt3_cl_answer_t answer;
	const char *name = Cmd_Argv(0);
	idt3_rs_client_command(ENGINE, 14,
		(const unsigned char *)name, (int)strlen(name), &answer);
	settle(&answer);
}
static void cmd_vid_restart(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_VID_RESTART, NULL, 0, &answer);
	settle(&answer);
}
static void cmd_snd_restart(void) {
	idt3_cl_answer_t answer;
	idt3_rs_client_command(ENGINE, IDT3_CMD_SND_RESTART, NULL, 0, &answer);
	settle(&answer);
}

void CL_Init(void) {
	idt3_cl_answer_t answer;
	/* Dedicated has no local client; retained init only, Rust
	 * client host never starts (CL_Frame falls back). */
	if (com_dedicated && com_dedicated->integer) {
		CL_Init_C();
		return;
	}
	/* Register Rust-owned commands first; CL_Init_C registrations
	 * of the same names then no-op (Cmd_AddCommand keeps first). */
	Cmd_AddCommand("connect", cmd_connect);
	Cmd_AddCommand("disconnect", cmd_disconnect);
	Cmd_AddCommand("reconnect", cmd_reconnect);
	Cmd_AddCommand("localservers", cmd_localservers);
	Cmd_AddCommand("globalservers", cmd_globalservers);
	Cmd_AddCommand("rcon", cmd_rcon);
	Cmd_AddCommand("record", cmd_record);
	Cmd_AddCommand("stoprecord", cmd_stoprecord);
	Cmd_AddCommand("demo", cmd_demo);
	Cmd_AddCommand("vid_restart", cmd_vid_restart);
	Cmd_AddCommand("snd_restart", cmd_snd_restart);
	Cmd_AddCommand("centerview", cmd_input);
	Cmd_AddCommand("+moveup", cmd_input);
	Cmd_AddCommand("-moveup", cmd_input);
	Cmd_AddCommand("+movedown", cmd_input);
	Cmd_AddCommand("-movedown", cmd_input);
	Cmd_AddCommand("+left", cmd_input);
	Cmd_AddCommand("-left", cmd_input);
	Cmd_AddCommand("+right", cmd_input);
	Cmd_AddCommand("-right", cmd_input);
	Cmd_AddCommand("+forward", cmd_input);
	Cmd_AddCommand("-forward", cmd_input);
	Cmd_AddCommand("+back", cmd_input);
	Cmd_AddCommand("-back", cmd_input);
	Cmd_AddCommand("+lookup", cmd_input);
	Cmd_AddCommand("-lookup", cmd_input);
	Cmd_AddCommand("+lookdown", cmd_input);
	Cmd_AddCommand("-lookdown", cmd_input);
	Cmd_AddCommand("+strafe", cmd_input);
	Cmd_AddCommand("-strafe", cmd_input);
	Cmd_AddCommand("+moveleft", cmd_input);
	Cmd_AddCommand("-moveleft", cmd_input);
	Cmd_AddCommand("+moveright", cmd_input);
	Cmd_AddCommand("-moveright", cmd_input);
	Cmd_AddCommand("+speed", cmd_input);
	Cmd_AddCommand("-speed", cmd_input);
	Cmd_AddCommand("+attack", cmd_input);
	Cmd_AddCommand("-attack", cmd_input);
	Cmd_AddCommand("+button0", cmd_input);
	Cmd_AddCommand("-button0", cmd_input);
	Cmd_AddCommand("+button1", cmd_input);
	Cmd_AddCommand("-button1", cmd_input);
	Cmd_AddCommand("+button2", cmd_input);
	Cmd_AddCommand("-button2", cmd_input);
	Cmd_AddCommand("+button3", cmd_input);
	Cmd_AddCommand("-button3", cmd_input);
	Cmd_AddCommand("+button4", cmd_input);
	Cmd_AddCommand("-button4", cmd_input);
	Cmd_AddCommand("+button5", cmd_input);
	Cmd_AddCommand("-button5", cmd_input);
	Cmd_AddCommand("+button6", cmd_input);
	Cmd_AddCommand("-button6", cmd_input);
	Cmd_AddCommand("+button7", cmd_input);
	Cmd_AddCommand("-button7", cmd_input);
	Cmd_AddCommand("+button8", cmd_input);
	Cmd_AddCommand("-button8", cmd_input);
	Cmd_AddCommand("+button9", cmd_input);
	Cmd_AddCommand("-button9", cmd_input);
	Cmd_AddCommand("+button10", cmd_input);
	Cmd_AddCommand("-button10", cmd_input);
	Cmd_AddCommand("+button11", cmd_input);
	Cmd_AddCommand("-button11", cmd_input);
	Cmd_AddCommand("+button12", cmd_input);
	Cmd_AddCommand("-button12", cmd_input);
	Cmd_AddCommand("+button13", cmd_input);
	Cmd_AddCommand("-button13", cmd_input);
	Cmd_AddCommand("+button14", cmd_input);
	Cmd_AddCommand("-button14", cmd_input);
	Cmd_AddCommand("+mlook", cmd_input);
	Cmd_AddCommand("-mlook", cmd_input);
	Cmd_AddCommand("+voiprecord", cmd_input);
	Cmd_AddCommand("-voiprecord", cmd_input);
	/* Retained init in C order: console, input, cvars, renderer,
	 * UI, sound, demo loop. */
	CL_Init_C();
	idt3_rs_client_init(ENGINE, &answer);
	rust_client_started = qtrue;
	settle(&answer);
}

void CL_Frame(int msec) {
	idt3_cl_answer_t answer;
	if (!rust_client_started) {
		CL_Frame_C(msec);
		return;
	}
	if (clc.demoplaying && clc.demofile) {
		/* CL_SetCGameTime demo order (cl_cgame.c:1077-1205):
		   primed skip, primed read one, first snapshot, timedemo
		   serverTime, then feed while serverTime >= snap time,
		   then draw. Head/tail split puts the feed at that point. */
		if (clc.state == CA_PRIMED && !clc.firstDemoFrameSkipped) {
			clc.firstDemoFrameSkipped = qtrue;
		} else if (clc.state == CA_PRIMED) {
			CL_ReadDemoMessage();
		}
		idt3_rs_client_frame(ENGINE, msec, 1, &answer);
		settle(&answer);
		while (clc.demoplaying && clc.demofile &&
		       clc.state == CA_ACTIVE && cl.serverTime >= cl.snap.serverTime)
			CL_ReadDemoMessage();
		idt3_rs_client_frame(ENGINE, msec, 2, &answer);
		settle(&answer);
		return;
	}
	/* CL_CheckUserinfo (cl_main.c:2958): reliable userinfo
	   update before sendcmd when userinfo cvars changed. */
	if (clc.state >= CA_CONNECTED &&
	    (cvar_modifiedFlags & CVAR_USERINFO)) {
		cvar_modifiedFlags &= ~CVAR_USERINFO;
		CL_AddReliableCommand(
			va("userinfo \"%s\"", Cvar_InfoString(CVAR_USERINFO)),
			qfalse);
	}
	idt3_rs_client_frame(ENGINE, msec, 0, &answer);
	settle(&answer);
}

void CL_PacketEvent(netadr_t from, msg_t *msg) {
	idt3_cl_answer_t answer;
	idt3_cl_endpoint_t endpoint;
	if (!rust_client_started) {
		CL_PacketEvent_C(from, msg);
		return;
	}
	fill_endpoint(from, &endpoint);
	idt3_rs_client_packet(ENGINE, &endpoint, msg->data, msg->cursize, &answer);
	settle(&answer);
}

void CL_KeyEvent(int key, qboolean down, unsigned time) {
	idt3_cl_answer_t answer;
	/* Retained console/UI key handling stays C; gameplay meaning
	 * is Rust. Both see the event in C order: catcher first. */
	CL_KeyEvent_C(key, down, time);
	if (rust_client_started) {
		idt3_rs_client_input_event(ENGINE, 1, key, down ? 1 : 0,
			(int)time, &answer);
		settle(&answer);
	}
}

void CL_CharEvent(int key) {
	CL_CharEvent_C(key);
}

void CL_MouseEvent(int dx, int dy, int time) {
	idt3_cl_answer_t answer;
	CL_MouseEvent_C(dx, dy, time);
	if (rust_client_started) {
		idt3_rs_client_input_event(ENGINE, 2, dx, dy, time, &answer);
		settle(&answer);
	}
}

void CL_Disconnect(qboolean showMainMenu) {
	idt3_cl_answer_t answer;
	if (rust_client_started) {
		idt3_rs_client_command(ENGINE, IDT3_CMD_DISCONNECT, NULL, 0, &answer);
		settle(&answer);
	}
	CL_Disconnect_C(showMainMenu);
}

void CL_Shutdown(char *finalmsg, qboolean disconnect, qboolean quit) {
	idt3_cl_answer_t answer;
	if (rust_client_started) {
		idt3_rs_client_request_resume(ENGINE, 12, disconnect ? 1 : 0,
			(const unsigned char *)(finalmsg ? finalmsg : ""),
			finalmsg ? (int)strlen(finalmsg) : 0, &answer);
		settle(&answer);
		rust_client_started = qfalse;
	}
	CL_Shutdown_C(finalmsg, disconnect, quit);
}

void SCR_UpdateScreen(void) {
	/* Screen order is Rust (frame/update_screen); explicit calls
	 * outside CL_Frame (loading, errors) use the retained path
	 * with mirrored state. */
	SCR_UpdateScreen_C();
}

int CL_CgameSystemCalls(int *args) {
	return idt3_rs_client_cgame_trap(ENGINE, args, 16);
}

void CL_MapLoading(void) {
	idt3_cl_answer_t answer;
	if (!rust_client_started) {
		CL_MapLoading_C();
		return;
	}
	/* Retained legs of CL_MapLoading (cl_main.c:1288): console
	 * close and catcher; session/connect is Rust domain. */
	Con_Close();
	Key_SetCatcher(0);
	{
		const char *mapname = Cvar_VariableString("mapname");
		idt3_rs_client_command(ENGINE, IDT3_CMD_MAP_LOADING,
			(const unsigned char *)mapname,
			(int)strlen(mapname), &answer);
		settle(&answer);
	}
}

void CL_FlushMemory(void) {
	CL_FlushMemory_C();
}

void CL_ShutdownAll(qboolean shutdownRef) {
	CL_ShutdownAll_C(shutdownRef);
}

void CL_StartHunkUsers(qboolean rendererOnly) {
	CL_StartHunkUsers_C(rendererOnly);
}

void CL_Vid_Restart_f(void) { cmd_vid_restart(); }
void CL_Snd_Restart_f(void) { cmd_snd_restart(); }

qboolean CL_GameCommand(void) {
	return CL_GameCommand_C();
}

void CL_CGameRendering(stereoFrame_t stereo) {
	CL_CGameRendering_C(stereo);
}

void CL_SetCGameTime(void) {
	/* Rust frame sets cgame time; retained callers outside the
	 * frame keep the C computation on mirrored state. */
	CL_SetCGameTime_C();
}

void CL_FirstSnapshot(void) {
	CL_FirstSnapshot_C();
}

void CL_AddReliableCommand(const char *cmd, qboolean isDisconnectCmd) {
	idt3_cl_answer_t answer;
	(void)isDisconnectCmd;
	if (!rust_client_started) {
		CL_AddReliableCommand_C(cmd, isDisconnectCmd);
		return;
	}
	idt3_rs_client_command(ENGINE, 15,
		(const unsigned char *)cmd, (int)strlen(cmd), &answer);
	settle(&answer);
}

void CL_ForwardCommandToServer(const char *string) {
	/* cl_main.c:1508 gates, then reliable queue in Rust. */
	const char *cmd = Cmd_Argv(0);
	if (cmd[0] == '-')
		return;
	if (clc.demoplaying || clc.state < CA_CONNECTED || cmd[0] == '+') {
		Com_Printf("Unknown command \"%s\"\n", cmd);
		return;
	}
	CL_AddReliableCommand(Cmd_Argc() > 1 ? string : cmd, qfalse);
}

void CL_ReadDemoMessage(void) {
	/* Read one demo record (seq, len, message) and feed the
	 * Rust host; domain parse owns gamestate/snapshot state. */
	static byte record[MAX_MSGLEN + 8];
	int r, len;
	idt3_cl_answer_t answer;
	if (!clc.demofile) {
		idt3_rs_client_request_resume(ENGINE, 9, 1, NULL, 0, &answer);
		settle(&answer);
		return;
	}
	r = FS_Read(record, 8, clc.demofile);
	if (r != 8) {
		idt3_rs_client_request_resume(ENGINE, 9, 1, NULL, 0, &answer);
		settle(&answer);
		return;
	}
	len = LittleLong(*(int *)(record + 4));
	if (len == -1 || len < 0 || len > MAX_MSGLEN) {
		idt3_rs_client_request_resume(ENGINE, 9, 1, record, 8, &answer);
		settle(&answer);
		return;
	}
	r = FS_Read(record + 8, len, clc.demofile);
	if (r != len) {
		idt3_rs_client_request_resume(ENGINE, 9, 1, record, 8 + r, &answer);
		settle(&answer);
		return;
	}
	clc.lastPacketTime = cls.realtime;
	idt3_rs_client_request_resume(ENGINE, 9, 0, record, 8 + len, &answer);
	settle(&answer);
}

void CL_NextDemo(void) { CL_NextDemo_C(); }
void CL_StartDemoLoop(void) { CL_StartDemoLoop_C(); }

int CL_ServerStatus(char *serverAddress, char *serverStatusString, int maxLen) {
	return CL_ServerStatus_C(serverAddress, serverStatusString, maxLen);
}

void CL_GetPing(int n, char *buf, int buflen, int *pingtime) {
	CL_GetPing_C(n, buf, buflen, pingtime);
}
void CL_GetPingInfo(int n, char *buf, int buflen) {
	CL_GetPingInfo_C(n, buf, buflen);
}
void CL_ClearPing(int n) { CL_ClearPing_C(n); }
int CL_GetPingQueueCount(void) { return CL_GetPingQueueCount_C(); }
qboolean CL_UpdateVisiblePings_f(int source) {
	return CL_UpdateVisiblePings_f_C(source);
}
void CL_ShaderStateChanged(void) { CL_ShaderStateChanged_C(); }
qboolean CL_CheckPaused(void) { return CL_CheckPaused_C(); }
void CL_InitDownloads(void) { CL_InitDownloads_C(); }
void CL_NextDownload(void) { CL_NextDownload_C(); }
void CL_VerifyCode(void) { CL_VerifyCode_C(); }
void CL_SystemInfoChanged(void) { CL_SystemInfoChanged_C(); }
void CL_ParseServerMessage(msg_t *msg) { CL_ParseServerMessage_C(msg); }
void CL_WritePacket(void) { CL_WritePacket_C(); }

/* Renamed handler definitions other retained files reference. */
void CL_Voip_f(void) { CL_Voip_f_C(); }
void CL_Disconnect_f(void) { cmd_disconnect(); }
void CL_PlayCinematic_f(void) { CL_PlayCinematic_f_C(); }
void CL_StopRecord_f(void) { cmd_stoprecord(); }
void CL_Record_f(void) { cmd_record(); }
void CL_PlayDemo_f(void) { cmd_demo(); }
void CL_Connect_f(void) { cmd_connect(); }
void CL_Reconnect_f(void) { cmd_reconnect(); }
void CL_LocalServers_f(void) { cmd_localservers(); }
void CL_GlobalServers_f(void) { cmd_globalservers(); }
void CL_Rcon_f(void) { cmd_rcon(); }
void CL_Ping_f(void) { CL_Ping_f_C(); }
void CL_ServerStatus_f(void) { CL_ServerStatus_f_C(); }
void CL_ShowIP_f(void) { CL_ShowIP_f_C(); }
void CL_OpenedPK3List_f(void) { CL_OpenedPK3List_f_C(); }
void CL_ReferencedPK3List_f(void) { CL_ReferencedPK3List_f_C(); }
void CL_Configstrings_f(void) { CL_Configstrings_f_C(); }
void CL_Clientinfo_f(void) { CL_Clientinfo_f_C(); }
void CL_ForwardToServer_f(void) { CL_ForwardToServer_f_C(); }
void CL_Sayto_f(void) { CL_Sayto_f_C(); }
void CL_SetModel_f(void) { CL_SetModel_f_C(); }
void CL_Video_f(void) { CL_Video_f_C(); }
void CL_StopVideo_f(void) { CL_StopVideo_f_C(); }

void SCR_DrawCinematic(void) { SCR_DrawCinematic_C(); }
