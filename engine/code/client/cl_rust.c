/*
 * idtech3-wasm: Rust client host shim (M7.1 flip, M7.3 deletion).
 *
 * The Rust client is the only product client: the C client files
 * left the build at M7.3 and cl_retained.c carries the retained
 * services. Defines the CL_* entry points callers already use,
 * the idt3_c_client_* service definitions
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
#include "../qcommon/vm_transcript.h"
#include "../qcommon/console_rust.h"
#include "../ui/ui_public.h"
#include "libmumblelink.h" /* idtech3-wasm E4.5 values publish leg */
#ifdef IDT3_CBOT /* profiling instrument only; distribution excludes it */
#include "cl_cbot.h"
#endif

idt3_console_t *idt3_c_console_engine(void);
void Cbuf_InsertText(const char *text);

/* File-effect state (downloads/demo): one open file, as C lays out. */
static fileHandle_t fx_file;
static char fx_path[MAX_QPATH];
static char fx_from[MAX_QPATH];
#define ENGINE idt3_c_console_engine()

/* Retained services (cl_retained.c; owners documented there) and
 * cl_ui.c, whose trap handler renames *_C in client.cmake until
 * the UI guest lifecycle lands. cl_cin.c and cl_console.c left
 * the build at the E2 deletion verdict (2026-12-25); source
 * stays as reference and this shim defines their entry points
 * over the Rust player and ConsoleUi. */
void CL_InitRetained(void);
void CL_KeyEvent_Retained(int key, qboolean down, unsigned time);
void CL_CharEvent_Retained(int key);
void CL_MouseEvent_Retained(int dx, int dy, int time);
void CL_JoystickEvent_Retained(int axis, int value, int time);
intptr_t CL_UISystemCalls_Retained(intptr_t *args, unsigned char *guestBase, unsigned int guestMask);
int CL_UiCall(int export, int a, int b);
qboolean CL_UiLoaded(void);
intptr_t CL_CgameSystemCalls_Retained(intptr_t *args);
qboolean CL_GameCommand_Retained(void);
void CL_SystemInfoChanged_Retained(void);
void SCR_DrawDemoRecording(void);
void SCR_DrawVoipMeter(void);
void SCR_DrawDebugGraph(void);
int idt3_rs_mumble_values(const float *origin,const float *angles,float scale,int enabled,float *out);
/* idtech3-wasm E4.5: microphone samples for Rust VoIP encode.
 * SDL capture device stays C beside the leg. */
int idt3_c_client_capture(short *buf,int cap){
 int avail=S_AvailableCaptureSamples();int n=avail<cap?avail:cap;
 if(n<=0)return 0;S_Capture(n,(byte*)buf);return n;
}

static qboolean rust_client_started;
/* Depth of synchronous retained calls under a Rust frame.
 * Bracketed outside Com_CaptureError so a captured longjmp
 * cannot leak it. cin_flush refuses to re-enter the client
 * command entry while this is nonzero. */
static int rust_frame_depth;
static qboolean ui_fullscreen_cache;
static qboolean no_game_restart_shim;
static qboolean ui_loaded_shim;
static char download_temp_path[MAX_OSPATH];
void idt3_rs_md5_hex(const byte*prefix,int prefix_length,const byte*data,int data_length,byte*out);
/* CL_UpdateGUID (cl_main.c:1347-1370): retained leg for connect
 * (server-uniq prefix) and disconnect (plain). */
static void update_guid(const char*prefix){
 fileHandle_t f;int len;byte key[QKEY_SIZE];char guid[33];
 len=FS_BaseDir_FOpenFileRead(QKEY_FILE,&f);
 if(!f||len!=QKEY_SIZE){if(f)FS_FCloseFile(f);Cvar_Set("cl_guid","");return;}
 len=FS_Read(key,sizeof(key),f);FS_FCloseFile(f);
 idt3_rs_md5_hex((const byte*)prefix,prefix&&*prefix?(int)strlen(prefix):0,key,len<0?0:len,(byte*)guid);
 Cvar_Set("cl_guid",guid);
}
static void settle(idt3_cl_answer_t *answer);
static void flush_queues(void);
static void cin_flush(void);
static void apply_mirror(const idt3_cl_mirror_t *m);
static void browser_seed_from_cache(void);
static int browser_op(const char *text, char *out_text, int out_cap);
completionFunc_t idt3_rs_cmd_completion(idt3_console_t *e, const char *name);
void idt3_rs_cmd_set_completion(idt3_console_t *e, const char *name, completionFunc_t completion);

/* ---- endpoint table: generation-encoded opaque id <-> netadr_t ----
 * Identity includes type/full address/port/scope. Only exact
 * localhost resolution canonicalizes to NA_LOOPBACK (native C
 * resolver, net_chan.c NET_StringToAdr); 127.x packet sources and
 * distinct bots/ports never collapse. Ring eviction increments
 * generation, so stale ids are unknown, never aliases. */
#define MAX_ENDPOINTS 8192
static netadr_t endpoints[MAX_ENDPOINTS];
static unsigned int endpoint_generation[MAX_ENDPOINTS];
static int num_endpoints;
static int endpoint_evict;
static qboolean same_adr(netadr_t a, netadr_t b){
 if(a.type!=b.type) return qfalse;
 switch(a.type){
  case NA_LOOPBACK: return qtrue;
  case NA_IP: return !memcmp(a.ip,b.ip,4)&&a.port==b.port;
  case NA_IP6: case NA_MULTICAST6: return !memcmp(a.ip6,b.ip6,16)&&a.port==b.port&&a.scope_id==b.scope_id;
  case NA_BOT: case NA_BROADCAST: return a.port==b.port&&!memcmp(a.ip,b.ip,4)&&!memcmp(a.ip6,b.ip6,16);
  default: return a.port==b.port&&!memcmp(a.ip,b.ip,4)&&!memcmp(a.ip6,b.ip6,16)&&a.scope_id==b.scope_id;
 }
}
static uint64_t endpoint_id(netadr_t adr){
 int i; for(i=0;i<num_endpoints;i++) if(same_adr(endpoints[i],adr)) return ((uint64_t)endpoint_generation[i]<<32)|(uint64_t)(i+1);
 if(num_endpoints<MAX_ENDPOINTS){ i=num_endpoints++; endpoint_generation[i]=1; }
 else { i=endpoint_evict; endpoint_evict=(endpoint_evict+1)%MAX_ENDPOINTS; endpoint_generation[i]++; if(!endpoint_generation[i]) endpoint_generation[i]=1; }
 endpoints[i]=adr; return ((uint64_t)endpoint_generation[i]<<32)|(uint64_t)(i+1);
}
static qboolean endpoint_adr(uint64_t id, netadr_t *adr){
 unsigned int gen=(unsigned int)(id>>32); unsigned int slot=(unsigned int)id;
 if(!slot||slot>(unsigned int)num_endpoints||endpoint_generation[slot-1]!=gen) return qfalse;
 *adr=endpoints[slot-1]; return qtrue;
}
static void fill_endpoint(netadr_t adr, idt3_cl_endpoint_t *out){
 memset(out,0,sizeof(*out)); out->id=endpoint_id(adr); out->port=BigShort(adr.port);
 out->locality=adr.type==NA_LOOPBACK?1:(Sys_IsLANAddress(adr)?2:3);out->scope=(int)adr.scope_id;
 if(adr.type==NA_IP){out->ip_kind=4;memcpy(out->ip,adr.ip,4);}
 else if(adr.type==NA_IP6||adr.type==NA_MULTICAST6){out->ip_kind=6;memcpy(out->ip,adr.ip6,16);}
 Q_strncpyz((char*)out->display,NET_AdrToStringwPort(adr),sizeof(out->display));
}

/* ---- binder service definitions (idt3_c_client_*) ----
 * Synchronous Rust-to-C calls run under Com_CaptureError: retained
 * Com_Error longjmps only through retained C to the C wrapper and
 * returns code/message to Rust. No longjmp crosses Rust. */
typedef struct { int result; uint64_t id; int kind; int port; const unsigned char *bytes; int len; const char *name; idt3_cl_endpoint_t *endpoint; int *args; int count; int query; unsigned char *buf; int cap; int a,b,c,d; unsigned char *guest_base; unsigned int guest_mask; } capture_ctx_t;
static int capture_send(void *ctxv){capture_ctx_t*c=ctxv;netadr_t adr;if(!endpoint_adr(c->id,&adr)){c->result=2;return 0;}NET_SendPacket(NS_CLIENT,c->len,c->bytes,adr);c->result=0;return 0;}
int idt3_c_client_send(uint64_t id,const unsigned char*bytes,int len,int*err_code,unsigned char*err_msg,int err_cap){
 capture_ctx_t c={0};c.id=id;c.bytes=bytes;c.len=len;
 if(Com_CaptureError(capture_send,&c,err_code,(char*)err_msg,err_cap)<0)return 3; return c.result;
}
static int capture_send_dest(void *ctxv){capture_ctx_t*c=ctxv;netadr_t adr;memset(&adr,0,sizeof(adr));
 switch(c->kind){case 0:adr.type=NA_BROADCAST;adr.port=BigShort((short)c->port);break;case 1:adr.type=NA_MULTICAST6;adr.port=BigShort((short)c->port);break;
 case 2:if(!NET_StringToAdr(MASTER_SERVER_NAME,&adr,NA_UNSPEC)){c->result=3;return 0;}if(!adr.port)adr.port=BigShort(PORT_MASTER);break;
 default:
#ifdef AUTHORIZE_SERVER_NAME
 if(!NET_StringToAdr(AUTHORIZE_SERVER_NAME,&adr,NA_UNSPEC)){c->result=3;return 0;}if(!adr.port)adr.port=BigShort(PORT_AUTHORIZE);
#else
 c->result=3;return 0;
#endif
 break;}
 NET_SendPacket(NS_CLIENT,c->len,c->bytes,adr);c->result=0;return 0;}
int idt3_c_client_send_dest(int kind,int port,const unsigned char*bytes,int len,int*err_code,unsigned char*err_msg,int err_cap){
 capture_ctx_t c={0};c.kind=kind;c.port=port;c.bytes=bytes;c.len=len;
 if(Com_CaptureError(capture_send_dest,&c,err_code,(char*)err_msg,err_cap)<0)return 3;return c.result;
}
static int capture_resolve(void *ctxv){capture_ctx_t*c=ctxv;char buf[256];netadr_t adr;int family=0,defport=PORT_SERVER;const char*name=c->name;
 /* binder encodes family:defaultport:name */
 {int f=0,d=0;const char*p=name;while(*p>='0'&&*p<='9'){f=f*10+(*p++-'0');}if(*p==':'){p++;while(*p>='0'&&*p<='9'){d=d*10+(*p++-'0');}if(*p==':'){family=f;defport=d;name=p+1;}}}
 Q_strncpyz(buf,name,sizeof(buf));
 if(!strcmp(buf,"localhost")||!strncmp(buf,"localhost:",10)){memset(&adr,0,sizeof(adr));adr.type=NA_LOOPBACK;adr.port=BigShort((short)defport);const char*colon=strchr(buf,':');if(colon&&colon[1])adr.port=BigShort((short)atoi(colon+1));}
 else if(!NET_StringToAdr(buf,&adr,family==4?NA_IP:(family==6?NA_IP6:NA_UNSPEC))){c->result=1;return 0;}
 if(!adr.port)adr.port=BigShort((short)defport);
 fill_endpoint(adr,c->endpoint);c->result=0;return 0;}
int idt3_c_client_resolve(const unsigned char*name,int len,idt3_cl_endpoint_t*out,int*err_code,unsigned char*err_msg,int err_cap){
 char buf[512];int n=len<(int)sizeof(buf)-1?len:(int)sizeof(buf)-1;memcpy(buf,name,n);buf[n]=0;
 capture_ctx_t c={0};c.name=buf;c.endpoint=out;
 if(Com_CaptureError(capture_resolve,&c,err_code,(char*)err_msg,err_cap)<0)return 1;return c.result;
}
int idt3_c_client_now_ms(void){return Sys_Milliseconds();}
static int capture_cvar(void *ctxv){capture_ctx_t*c=ctxv;const char*nbuf=c->name;unsigned char*buf=c->buf;int cap=c->cap;const char*value;
 if(!strcmp(nbuf,"__cl_paused_check")){c->result=snprintf((char*)buf,cap,"%d",(cl_paused&&(cl_paused->integer||cl_paused->modified))?1:0);return 0;}
 if(!strcmp(nbuf,"keycatcher")){c->result=snprintf((char*)buf,cap,"%d",Key_GetCatcher());return 0;}
 if(!strcmp(nbuf,"__overstrike")){c->result=snprintf((char*)buf,cap,"%d",Key_GetOverstrikeMode()?1:0);return 0;}
 if(!strcmp(nbuf,"__ca_cinematic")){c->result=snprintf((char*)buf,cap,"%d",clc.state==CA_CINEMATIC?1:0);return 0;}
 if(!strcmp(nbuf,"ui_fullscreen")){c->result=snprintf((char*)buf,cap,"%d",ui_fullscreen_cache?1:0);return 0;}
 if(!strcmp(nbuf,"vid_width")){c->result=snprintf((char*)buf,cap,"%d",cls.glconfig.vidWidth);return 0;}
 if(!strcmp(nbuf,"vid_height")){c->result=snprintf((char*)buf,cap,"%d",cls.glconfig.vidHeight);return 0;}
 if(!strcmp(nbuf,"cl_autoRecordStamp")){qtime_t now;Com_RealTime(&now);c->result=snprintf((char*)buf,cap,"%04d%02d%02d%02d%02d%02d",1900+now.tm_year,1+now.tm_mon,now.tm_mday,now.tm_hour,now.tm_min,now.tm_sec);return 0;}
 if(!strcmp(nbuf,"__challenge")||!strcmp(nbuf,"__challenge_i")){int v=(int)((((unsigned)rand()<<16)^(unsigned)rand())^Com_Milliseconds());c->result=snprintf((char*)buf,cap,"%d",v);return 0;}
 if(!strcmp(nbuf,"__cdkey")){value=cl_cdkey;}
 else if(!strcmp(nbuf,"__cdkey_name")){value="q3key";}
 else if(!strcmp(nbuf,"__authorize_name")){
#ifdef AUTHORIZE_SERVER_NAME
 value=AUTHORIZE_SERVER_NAME;
#else
 value="";
#endif
 } else if(!strcmp(nbuf,"__motd_name")){
#ifdef UPDATE_SERVER_NAME
 value=UPDATE_SERVER_NAME;
#else
 value="";
#endif
 } else if(!strcmp(nbuf,"__renderer")){value=cls.glconfig.renderer_string;}
 else if(!strcmp(nbuf,"__memory_remaining")){c->result=snprintf((char*)buf,cap,"%d",Hunk_MemoryRemaining());return 0;}
 else value=Cvar_VariableString(nbuf);
 {int n=(int)strlen(value);if(n>cap)n=cap;memcpy(buf,value,n);c->result=n;}return 0;}
int idt3_c_client_cvar(const unsigned char*name,int len,unsigned char*buf,int cap,int*err_code,unsigned char*err_msg,int err_cap){
 char nbuf[128];int n=len<(int)sizeof(nbuf)-1?len:(int)sizeof(nbuf)-1;memcpy(nbuf,name,n);nbuf[n]=0;
 capture_ctx_t c={0};c.name=nbuf;c.buf=buf;c.cap=cap;
 if(Com_CaptureError(capture_cvar,&c,err_code,(char*)err_msg,err_cap)<0)return 0;return c.result;
}
static int capture_pak(void *ctxv){capture_ctx_t*c=ctxv;const char*text="";char tmp[8192];
 switch(c->query){
  case 1:text=FS_ReferencedPakNames();break;case 2:text=FS_ReferencedPakChecksums();break;case 3:text=FS_ReferencedPakPureChecksums();break;
  case 4:FS_ComparePaks(tmp,sizeof(tmp),qfalse);text=tmp;break;
  case 5:FS_ComparePaks(tmp,sizeof(tmp),qtrue);text=tmp;break;
  case 6:{/* CL_NextDownload checksum (cl_main.c:2252-2256): OS
   * path of the renamed download under home data. */
   if(!download_temp_path[0])text="1";
   else{char*zippath=FS_BaseDir_BuildOSPath(Cvar_VariableString("fs_homedatapath"),download_temp_path);
    text=FS_CompareZipChecksum(zippath)?"1":"0";}break;}
  case 9:text=Cvar_InfoString(CVAR_USERINFO);break;
  case 10:{int n=(int)sizeof(cls.glconfig);if(n>c->cap)n=c->cap;memcpy(c->buf,&cls.glconfig,n);c->result=n;return 0;}
  case 11:text=BASEGAME;break;
  case 12:snprintf(tmp,sizeof(tmp),"%d",NUM_ID_PAKS);text=tmp;break;
  default:break;}
 {int n=(int)strlen(text);if(n>c->cap)n=c->cap;memcpy(c->buf,text,n);c->result=n;}return 0;}
int idt3_c_client_pak_text(int query,unsigned char*buf,int cap,int*err_code,unsigned char*err_msg,int err_cap){
 capture_ctx_t c={0};c.query=query;c.buf=buf;c.cap=cap;
 if(Com_CaptureError(capture_pak,&c,err_code,(char*)err_msg,err_cap)<0)return 0;return c.result;
}
static int capture_trap(void *ctxv){capture_ctx_t*c=ctxv;c->result=CL_CgameSystemCalls_Retained((intptr_t*)c->args);return 0;}
int idt3_c_client_cgame_service_trap(const int*args,int count,int*err_code,unsigned char*err_msg,int err_cap){
 (void)count;capture_ctx_t c={0};c.args=(int*)args;
 rust_frame_depth++;
 if(Com_CaptureError(capture_trap,&c,err_code,(char*)err_msg,err_cap)<0){rust_frame_depth--;return 0;}
 rust_frame_depth--;return c.result;
}
void idt3_c_client_cgame_data(unsigned char**base,unsigned int*mask){if(cgvm){*base=cgvm->dataBase;*mask=cgvm->dataMask;}else{*base=NULL;*mask=0;}}
static int capture_ui_trap(void *ctxv){capture_ctx_t*c=ctxv;c->result=(int)CL_UISystemCalls_Retained((intptr_t*)c->args,c->guest_base,c->guest_mask);return 0;}
int idt3_c_client_ui_service_trap(const int*args,int count,unsigned char*guest_base,unsigned int guest_mask,int*err_code,unsigned char*err_msg,int err_cap){
 (void)count;capture_ctx_t c={0};c.args=(int*)args;c.guest_base=guest_base;c.guest_mask=guest_mask;
 rust_frame_depth++;
 if(Com_CaptureError(capture_ui_trap,&c,err_code,(char*)err_msg,err_cap)<0){rust_frame_depth--;return 0;}
 rust_frame_depth--;return c.result;
}
/* servercache.dat storage leg: Rust parses/serializes the
 * values, format preserved; this moves bytes only. */
static int capture_cache_file(void *ctxv){capture_ctx_t*c=ctxv;
 if(c->kind==0){fileHandle_t f;int len=FS_BaseDir_FOpenFileRead("servercache.dat",&f);
  if(!f){c->result=-1;return 0;}
  if(c->buf&&c->cap>0){int n=len<c->cap?len:c->cap;FS_Read(c->buf,n,f);c->result=n;}
  else c->result=len;
  FS_FCloseFile(f);return 0;}
 {fileHandle_t f=FS_BaseDir_FOpenFileWrite_HomeState("servercache.dat");
  if(!f){c->result=-1;return 0;}
  FS_Write(c->buf,c->cap,f);FS_FCloseFile(f);c->result=c->cap;return 0;}}
int idt3_c_client_cache_file(int kind,unsigned char*buf,int cap,int*err_code,unsigned char*err_msg,int err_cap){
 capture_ctx_t c={0};c.kind=kind;c.buf=buf;c.cap=cap;
 if(Com_CaptureError(capture_cache_file,&c,err_code,(char*)err_msg,err_cap)<0)return -1;return c.result;
}
/* Transcript recorder re-rooted onto the Rust guest path:
 * a vm_t shell carrying name, guest base/mask, code length,
 * and call level for vm_transcript.c. Inactive unless
 * harness_transcript is set, exactly as the C VM hooks. */
static vm_t ui_transcript_vm;
void idt3_c_client_ui_transcript(int kind,int call,const int*args,int count,int value,unsigned char*base,unsigned int mask){
 if(!vmTranscriptActive)return;
 Q_strncpyz(ui_transcript_vm.name,"ui",sizeof(ui_transcript_vm.name));
 ui_transcript_vm.dataBase=base;ui_transcript_vm.dataMask=mask;
 ui_transcript_vm.dataAlloc=(int)(mask+1);
 switch(kind){
  case 0:ui_transcript_vm.codeLength=value;ui_transcript_vm.programStack=(int)(mask+1);ui_transcript_vm.callLevel=0;VM_Transcript_OnLoad(&ui_transcript_vm,qfalse);break;
  case 1:{int arity=VM_Transcript_ExportArity(&ui_transcript_vm,call);int a[3]={0,0,0};int i;for(i=0;i<count&&i<3;i++)a[i]=args[i];ui_transcript_vm.callLevel++;VM_Transcript_BeforeCall(&ui_transcript_vm,call,a,arity);break;}
  case 2:VM_Transcript_AfterCall(&ui_transcript_vm,call,value);if(ui_transcript_vm.callLevel>0)ui_transcript_vm.callLevel--;break;
  case 3:{intptr_t t[16];int i;for(i=0;i<16;i++)t[i]=i<count?args[i]:0;VM_Transcript_BeforeTrap(&ui_transcript_vm,t);break;}
  case 4:{intptr_t t[16];int i;for(i=0;i<16;i++)t[i]=i<count?args[i]:0;VM_Transcript_AfterTrap(&ui_transcript_vm,t,value);break;}
  case 5:VM_Transcript_OnFree(&ui_transcript_vm);break;
 }
}
static int capture_read_file(void *ctxv){capture_ctx_t*c=ctxv;fileHandle_t f;int len=FS_FOpenFileRead(c->name,&f,qfalse);
 if(!f){c->result=-1;return 0;}
 if(c->buf&&c->cap>0){int n=len<c->cap?len:c->cap;FS_Read(c->buf,n,f);c->result=n;}
 else c->result=len;
 FS_FCloseFile(f);return 0;}
int idt3_c_client_read_file(const unsigned char*name,int len,unsigned char*buf,int cap,int*err_code,unsigned char*err_msg,int err_cap){
 char nbuf[MAX_QPATH];int n=len<(int)sizeof(nbuf)-1?len:(int)sizeof(nbuf)-1;memcpy(nbuf,name,n);nbuf[n]=0;
 capture_ctx_t c={0};c.name=nbuf;c.buf=buf;c.cap=cap;
 if(Com_CaptureError(capture_read_file,&c,err_code,(char*)err_msg,err_cap)<0)return -1;return c.result;
}
static int capture_cin_settle(void *ctxv){capture_ctx_t*c=ctxv;
 switch(c->kind){
 case 1:{ /* draw: bytes handle,cols,rows,rgba */
  int handle,cols,rows;float x=c->a,y=c->b,w=c->c,h=c->d;
  if(c->len<12)return 0;
  memcpy(&handle,c->bytes,4);memcpy(&cols,c->bytes+4,4);memcpy(&rows,c->bytes+8,4);
  SCR_AdjustFrom640(&x,&y,&w,&h);
  re.DrawStretchRaw((int)x,(int)y,(int)w,(int)h,cols,rows,c->bytes+12,handle,qtrue);
  break;}
 case 2:{ /* upload: bytes cols,rows,rgba */
  int cols,rows;if(c->len<8)return 0;
  memcpy(&cols,c->bytes,4);memcpy(&rows,c->bytes+4,4);
  re.UploadCinematic(c->a,c->b,cols,rows,c->bytes+8,c->d,c->c?qtrue:qfalse);
  break;}
 case 3: /* audio: a channels, b rate, PCM16 bytes */
  if(c->a>0)S_RawSamples(0,c->len/(2*c->a),c->b,2,c->a,c->bytes,1.0f,-1);
  break;
 case 4: /* alter game state */
  if(c->a){clc.state=CA_CINEMATIC;}
  else{
   const char *next;
   clc.state=CA_DISCONNECTED;
   next=Cvar_VariableString("nextmap");
   if(next[0]){Cbuf_AddText(next);Cbuf_AddText("\n");Cvar_Set("nextmap","");}
  }
  break;
 }
 c->result=0;return 0;}
int idt3_c_client_cin_settle(int kind,int a,int b,int c,int d,const unsigned char*bytes,int len,int*err_code,unsigned char*err_msg,int err_cap){
 capture_ctx_t ctx={0};ctx.kind=kind;ctx.a=a;ctx.b=b;ctx.c=c;ctx.d=d;ctx.bytes=bytes;ctx.len=len;
 rust_frame_depth++;
 if(Com_CaptureError(capture_cin_settle,&ctx,err_code,(char*)err_msg,err_cap)<0){rust_frame_depth--;return -1;}
 rust_frame_depth--;return ctx.result;
}


/* Retained service/screen/lifecycle codes. Performed by settle
 * with no Rust frame live, except synchronous binder calls which
 * run under Com_CaptureError above. Owners per code in seams.toml. */
static int service_impl(int code,int a,int b,const unsigned char*text,int len){
 char buf[8192];int n=len<(int)sizeof(buf)-1?len:(int)sizeof(buf)-1;if(n>0&&text)memcpy(buf,text,n);buf[n>0?n:0]=0;
 switch(code){
 case 1:case 2:case 3:case 4:case 5:break; /* init once by CL_InitRetained */
 case 6:CL_ShutdownCGame();break;case 7:CL_ShutdownUI();break;case 8:CL_ShutdownRef();break;
 case 9:S_Shutdown();cls.soundStarted=qfalse;break;case 10:CL_ShutdownInput();break;case 11:Con_Shutdown();break;
 case 12:S_DisableSounds();break;case 13:S_ClearSoundBuffer();break;case 14:{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_CLOSE_ALL,NULL,0,&ans);settle(&ans);break;}
 case 15:CL_CloseAVI();break;case 16:break; /* voice cleanup 8.3 */
 case 17:CL_UiCall(UI_SET_ACTIVE_MENU,UIMENU_NONE,0);break;
 case 18:CL_FlushMemory();break;
 case 19:case 20:case 21:case 22:case 23:break; /* requests */
 case 24:{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_UPDATE_SCREEN,NULL,0,&ans);settle(&ans);break;}
 case 40:S_Update();break;case 41:SCR_RunCinematic();break;case 42:Con_RunConsole();break;
 case 43:break; /* VoIP capture 8.3 */case 44:CL_TakeVideoFrame();break;
 case 50:re.BeginFrame((stereoFrame_t)a);break;
 case 51:return ui_fullscreen_cache?1:0;
 case 52:if(cls.glconfig.vidWidth*480>cls.glconfig.vidHeight*640){re.SetColor(g_color_table[0]);re.DrawStretchPic(0,0,cls.glconfig.vidWidth,cls.glconfig.vidHeight,0,0,0,0,cls.whiteShader);re.SetColor(NULL);}break;
 case 53:SCR_DrawCinematic();break;case 54:S_StopAllSounds();break;
 case 55:CL_UiCall(UI_SET_ACTIVE_MENU,UIMENU_MAIN,0);break;
 case 56:CL_UiCall(UI_REFRESH,cls.realtime,0);break;
 case 57:CL_UiCall(UI_DRAW_CONNECT_SCREEN,a,0);break;
 case 58:break;case 59:SCR_DrawDemoRecording();break;case 60:SCR_DrawVoipMeter();break;
 case 61:Con_DrawConsole();break;case 62:SCR_DrawDebugGraph();break;case 63:re.EndFrame(NULL,NULL);break;
 case 70:if(fx_file)FS_FCloseFile(fx_file);Q_strncpyz(fx_path,buf,sizeof(fx_path));fx_file=FS_FOpenFileWrite_HomeData(fx_path);return fx_file?0:-1;
 case 71:if(!fx_file||strcmp(fx_path,buf)){if(fx_file)FS_FCloseFile(fx_file);Q_strncpyz(fx_path,buf,sizeof(fx_path));fx_file=FS_FOpenFileAppend_HomeData(fx_path);}return fx_file?0:-1;
 case 72:if(fx_file&&len>0)FS_Write(text,len,fx_file);break;
 case 73:Q_strncpyz(fx_from,buf,sizeof(fx_from));break;
 case 74:if(fx_file&&!strcmp(fx_path,fx_from)){FS_FCloseFile(fx_file);fx_file=0;fx_path[0]=0;}FS_BaseDir_Rename_HomeData(fx_from,buf,qfalse);Q_strncpyz(download_temp_path,buf,sizeof(download_temp_path));break;
 case 75:if(fx_file){FS_FCloseFile(fx_file);fx_file=0;fx_path[0]=0;}break;
 case 76:if(b)FS_ConditionalRestart(a,qfalse);else FS_Restart(a);break;
 case 78:Q_strncpyz(clc.demoName,buf,sizeof(clc.demoName));clc.demorecording=qtrue;break;
 case 79:clc.demorecording=qfalse;break;
 case 82:memset(&cl.gameState,0,sizeof(cl.gameState));cl.gameState.dataCount=1;break;
 case 81:{int l=(int)strlen(buf);if(a>=0&&a<MAX_CONFIGSTRINGS&&l+1+cl.gameState.dataCount<=MAX_GAMESTATE_CHARS){cl.gameState.stringOffsets[a]=cl.gameState.dataCount;memcpy(cl.gameState.stringData+cl.gameState.dataCount,buf,l+1);cl.gameState.dataCount+=l+1;}break;}
 case 84:{const unsigned char*p=text;int i;if(len>=(int)sizeof(cl.snap.ps)){memcpy(&cl.snap.ps,p,sizeof(cl.snap.ps));p+=sizeof(cl.snap.ps);for(i=0;i<b;i++){memcpy(&cl.parseEntities[(a+i)&(MAX_PARSE_ENTITIES-1)],p,sizeof(entityState_t));p+=sizeof(entityState_t);}}break;}
 case 83:cl.serverTime=b;CL_CGameRendering((stereoFrame_t)a);break;
 case 86:{serverInfo_t*server=NULL;if(a==0&&b>=0&&b<MAX_OTHER_SERVERS)server=&cls.localServers[b];else if(a==1&&b>=0&&b<MAX_GLOBAL_SERVERS)server=&cls.globalServers[b];else if(a==2&&b>=0&&b<MAX_OTHER_SERVERS)server=&cls.favoriteServers[b];
  if(server){memset(server,0,sizeof(*server));{const char*raw=Info_ValueForKey(buf,"rawadr");
   if(raw&&*raw){unsigned char bytes[32];int i;for(i=0;i<32&&raw[2*i]&&raw[2*i+1];i++){char h[3]={raw[2*i],raw[2*i+1],0};bytes[i]=(unsigned char)strtol(h,NULL,16);}
    memset(&server->adr,0,sizeof(server->adr));server->adr.type=(netadrtype_t)bytes[0];memcpy(&server->adr.port,bytes+1,2);memcpy(server->adr.ip,bytes+3,4);memcpy(server->adr.ip6,bytes+7,16);memcpy(&server->adr.scope_id,bytes+23,4);}
   else NET_StringToAdr(Info_ValueForKey(buf,"addr"),&server->adr,NA_UNSPEC);}Q_strncpyz(server->hostName,Info_ValueForKey(buf,"hostname"),sizeof(server->hostName));Q_strncpyz(server->mapName,Info_ValueForKey(buf,"mapname"),sizeof(server->mapName));Q_strncpyz(server->game,Info_ValueForKey(buf,"game"),sizeof(server->game));server->clients=atoi(Info_ValueForKey(buf,"clients"));server->maxClients=atoi(Info_ValueForKey(buf,"sv_maxclients"));server->ping=atoi(Info_ValueForKey(buf,"ping"));server->minPing=atoi(Info_ValueForKey(buf,"minping"));server->maxPing=atoi(Info_ValueForKey(buf,"maxping"));server->gameType=atoi(Info_ValueForKey(buf,"gametype"));server->netType=atoi(Info_ValueForKey(buf,"nettype"));server->punkbuster=atoi(Info_ValueForKey(buf,"punkbuster"));server->g_needpass=atoi(Info_ValueForKey(buf,"g_needpass"));server->g_humanplayers=atoi(Info_ValueForKey(buf,"g_humanplayers"));server->visible=atoi(Info_ValueForKey(buf,"visible"))?qtrue:qfalse;}break;}
 case 88:cl.snap.snapFlags=a;CL_FirstSnapshot();break;
 case 87:if(a)Com_DPrintf("%s",buf);else Com_Printf("%s",buf);break;
 case 85:clc.serverMessageSequence=a;clc.lastExecutedServerCommand=b;break;
 case 77:cl.oldFrameServerTime=0;clc.checksumFeed=a;clc.clientNum=b;CL_InitCGame();break;
 case 90: /* DisconnectHead cl_main.c:1393 */
  Cvar_Set("r_uiFullScreen","1");
  if(clc.download){FS_FCloseFile(clc.download);clc.download=0;}
  *clc.downloadTempName=*clc.downloadName=0;Cvar_Set("cl_downloadName","");
  if(clc.demofile){FS_FCloseFile(clc.demofile);clc.demofile=0;}
  break;
 case 91:{ /* DisconnectTail + CL_OldGame (cl_main.c:1372,1492):
   * every domain drop runs this, so connect-internal, timeout
   * and demo drops restore fs_game exactly where C
   * CL_Disconnect does; noGameRestart is consumed here. */
  FS_PureServerSetLoadedPaks("","");FS_PureServerSetReferencedPaks("","");
  CL_ClearState();Com_Memset(&clc,0,sizeof(clc));clc.state=CA_DISCONNECTED;
  Cvar_Set("sv_cheats","1");cl_connectedToPureServer=qfalse;
  update_guid(NULL);
  if(!no_game_restart_shim){if(cl_oldGameSet){cl_oldGameSet=qfalse;Cvar_Set2("fs_game",cl_oldGame,qtrue);FS_ConditionalRestart(0,qfalse); /* clc wiped first in C */}}
  else no_game_restart_shim=qfalse;
  break;}
 case 92:{ /* ShutdownTail cl_main.c:3783 */
  const char*cmds[]={"cmd","configstrings","clientinfo","snd_restart","vid_restart","disconnect","record","demo","cinematic","stoprecord","connect","reconnect","localservers","globalservers","rcon","ping","serverstatus","showip","fs_openedList","fs_referencedList","model","video","stopvideo",NULL};
  int i;for(i=0;cmds[i];i++)Cmd_RemoveCommand(cmds[i]);
  Cvar_Set("cl_running","0");Com_Memset(&cls,0,sizeof(cls));Key_SetCatcher(0);break;}
 case 93:{ /* VidRestartPrimitive cl_main.c:1958-2005, pre-legs/FS done */
  if(com_sv_running&&com_sv_running->integer)Hunk_ClearToMark();else Hunk_Clear();
  CL_ShutdownUI();CL_ShutdownCGame();CL_ShutdownRef();
  {idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_RELIABLE,(const unsigned char*)"vdr",3,&ans);settle(&ans);}
  FS_ClearPakReferences(FS_UI_REF|FS_CGAME_REF);
  cls.rendererStarted=qfalse;cls.uiStarted=qfalse;cls.cgameStarted=qfalse;cls.soundRegistered=qfalse;
  Cvar_Set("cl_paused","0");CL_InitRef();CL_StartHunkUsers(qfalse);
  if(clc.state>CA_CONNECTED&&clc.state!=CA_CINEMATIC){cls.cgameStarted=qtrue;CL_InitCGame();
   /* cp through domain pure judgment/server_id (resume 19),
    * never retained cl.serverId text built here. */
   {idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,19,0,NULL,0,&ans);settle(&ans);}}
  break;}
 case 94:S_Shutdown();cls.soundStarted=qfalse;break;
 case 95:{char*p=strchr(buf,0x1f);if(p){*p=0;Cvar_Set(buf,p+1);}break;}
 case 96:{char*parts[4];char*p=buf;int i;for(i=0;i<4;i++){parts[i]=p;p=strchr(p,0x1f);if(p)*p++=0;else p=buf+strlen(buf);}FS_PureServerSetLoadedPaks(parts[0],parts[1]);FS_PureServerSetReferencedPaks(parts[2],parts[3]);break;}
 case 97:break; /* InitDownloads handled in settle resume */
 case 100:break; /* NextDownload handled in settle resume */
 case 101: /* connect GUID leg (cl_main.c:1772-1774) */
  if(Cvar_VariableIntegerValue("cl_guidServerUniq"))update_guid(buf);
  else update_guid(NULL);
  break;
 case 98:Cvar_Set("nextdemo","");break;
 case 102:{ /* retained CL_SystemInfoChanged (cl_parse.c:343):
   * write CS_SYSTEMINFO slot, apply systeminfo cvars to retained
   * store, capture old fs_game for disconnect restore
   * (cl_parse.c:539-543). */
  char oldGame[MAX_QPATH];int l=(int)strlen(buf);
  const char*slot=cl.gameState.stringData+cl.gameState.stringOffsets[CS_SYSTEMINFO];
  Cvar_VariableStringBuffer("fs_game",oldGame,sizeof(oldGame));
  /* Mirror may already have written this exact slot; appending
   * again inflates dataCount beyond C. */
  if(strcmp(slot,buf)&&l+1+cl.gameState.dataCount<=MAX_GAMESTATE_CHARS){cl.gameState.stringOffsets[CS_SYSTEMINFO]=cl.gameState.dataCount;memcpy(cl.gameState.stringData+cl.gameState.dataCount,buf,l+1);cl.gameState.dataCount+=l+1;}
  CL_SystemInfoChanged_Retained();
  /* Capture only when fs_game actually changed (gamestate
   * entry, cl_parse.c:539-543), not on cs updates inside a mod. */
  if(a&&!cl_oldGameSet&&strcmp(oldGame,Cvar_VariableString("fs_game"))&&(Cvar_Flags("fs_game")&CVAR_MODIFIED)){cl_oldGameSet=qtrue;Q_strncpyz(cl_oldGame,oldGame,sizeof(cl_oldGame));}
  break;}
 case 103:Key_SetCatcher(a|(Key_GetCatcher()&KEYCATCH_CONSOLE));break;
 case 104:{ /* download cvars (cl_main.c:2178-2181) */
  static char last[512];char*p1=strchr(buf,0x1f);char*p2=p1?strchr(p1+1,0x1f):NULL;
  if(p1&&p2&&strcmp(last,buf)){Q_strncpyz(last,buf,sizeof(last));*p1=0;*p2=0;
   if(buf[0]&&strcmp(Cvar_VariableString("cl_downloadName"),buf))Cvar_SetValue("cl_downloadTime",cls.realtime);
   Cvar_Set("cl_downloadName",buf);Cvar_Set("cl_downloadSize",p1+1);Cvar_Set("cl_downloadCount",p2+1);}
  break;}
 case 105:if(cl_paused)cl_paused->modified=qfalse;break;
 case 99:Com_SetPendingError(a,buf);break;
 case 106:{ /* E4.5 voice playback leg: packed stream,rate,entity,gain,pcm16 */
  int stream,rate,entity;float gain;
  if(len<16)break;memcpy(&stream,text,4);memcpy(&rate,text+4,4);memcpy(&entity,text+8,4);memcpy(&gain,text+12,4);
  S_RawSamples(stream,a,rate,2,1,text+16,gain,entity);break;}
 case 108:{ /* E4.5 Mumble host values offer: Rust transform,
   * shared-memory publish stays libmumblelink.c beside it */
  float out[9];
  if(cl_useMumble&&cl_useMumble->integer&&
     idt3_rs_mumble_values(cl.snap.ps.origin,cl.snap.ps.viewangles,
       cl_mumbleScale?cl_mumbleScale->value:0.0254f,1,out)){
   mumble_update_coordinates(out,out+3,out+6);
  }
  break;}
 case 109:if(a)S_StartCapture();else S_StopCapture();break;
 case 110:Key_SetBinding(a,buf);break; /* E4.6 binding mirror write */
 case 111:{int i;anykeydown=0;for(i=0;i<MAX_KEYS;i++){keys[i].down=0;keys[i].repeats=0;}break;} /* E4.6 key mirror clear */
 default:break;
 }
 return 0;
}
typedef struct{int code,a,b;const unsigned char*text;int len;int result;} service_ctx_t;
static int capture_service(void*ctxv){service_ctx_t*c=ctxv;c->result=service_impl(c->code,c->a,c->b,c->text,c->len);return 0;}
int idt3_c_client_service(int code,int a,int b,const unsigned char*text,int len,int*err_code,unsigned char*err_msg,int err_cap){
 service_ctx_t c={code,a,b,text,len,0};
 rust_frame_depth++;
 if(Com_CaptureError(capture_service,&c,err_code,(char*)err_msg,err_cap)<0){rust_frame_depth--;return -1;}
 rust_frame_depth--;return c.result;
}

/* ---- answer handling: ordered actions, mirror ---- */
static void apply_mirror(const idt3_cl_mirror_t*m){
 clc.state=(connstate_t)m->state;cls.realtime=m->realtime;cls.frametime=m->frametime;cls.realFrametime=m->real_frametime;cls.framecount=m->framecount;
 clc.connectPacketCount=m->connect_packet_count;cl.serverTime=m->server_time;cl.snap.valid=m->snap_valid?qtrue:qfalse;cl.snap.snapFlags=m->snap_flags;
 cl.snap.serverTime=m->snap_server_time;cl.snap.messageNum=m->snap_message_num;cl.snap.numEntities=m->snap_num_entities;cl.snap.parseEntitiesNum=m->snap_parse_entities_num;
 clc.netchan.incomingSequence=m->incoming_seq;clc.serverCommandSequence=m->server_cmd_seq;clc.reliableSequence=m->reliable_seq;clc.reliableAcknowledge=m->reliable_ack;
 cl.serverId=m->server_id;clc.demoplaying=m->demo_playing?qtrue:qfalse;cls.numlocalservers=m->num_local;cls.numglobalservers=m->num_global;cls.numfavoriteservers=m->num_favorite;
 Q_strncpyz(clc.servername,(const char*)m->server_name,sizeof(clc.servername));Q_strncpyz(clc.serverMessage,(const char*)m->server_message,sizeof(clc.serverMessage));
 cl.viewangles[0]=m->view_angles[0];cl.viewangles[1]=m->view_angles[1];cl.viewangles[2]=m->view_angles[2];cl.parseEntitiesNum=m->parse_entities_num;
}
static void settle_ex(idt3_cl_answer_t*answer,qboolean mirror_flag,qboolean ui_flag){
 /* Copy actions/arena: resume entries overwrite binder storage. */
 int count=answer->action_count;idt3_cl_action_t*actions=NULL;unsigned char*arena=NULL;int arena_len=0,i;
 idt3_cl_mirror_t mirror=answer->mirror;
 if(count>0){actions=malloc(sizeof(*actions)*count);memcpy(actions,answer->actions,sizeof(*actions)*count);
  for(i=0;i<count;i++)if(actions[i].end>arena_len)arena_len=actions[i].end;
  arena=malloc(arena_len>0?arena_len:1);if(arena_len>0)memcpy(arena,answer->arena,arena_len);}
 /* Mirror once, before actions: nested settles mirror their own
  * newer answers; re-applying this outer snapshot after actions
  * would revert state/snap/demo fields the nested legs advanced. */
 if(mirror_flag)apply_mirror(&mirror);
 for(i=0;i<count;i++){
  idt3_cl_action_t*act=&actions[i];const unsigned char*text=arena+act->start;int len=act->end-act->start;char buf[8192];int n=len<(int)sizeof(buf)-1?len:(int)sizeof(buf)-1;memcpy(buf,text,n);buf[n]=0;
  switch(act->kind){
  case IDT3_ACT_CONSOLE:if(act->a)Com_DPrintf("%s",buf);else Com_Printf("%s",buf);break;
  case IDT3_ACT_SERVICE:{
    int rc=service_impl(act->a,act->b,act->c,text,len);
    if(act->a==97){download_temp_path[0]=0;idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,14,0,NULL,0,&ans);settle(&ans);}
    else if(act->a==100){idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,18,0,NULL,0,&ans);settle(&ans);}
    else if(rc<0&&(act->a==70||act->a==71)){
      /* File create failure: domain state classifies download
       * vs demo (command 26); remaining append/close/rename
       * actions for this file in the outer list are skipped so
       * append cannot recreate it after stopdl/error. */
      idt3_cl_answer_t ans;int j;
      idt3_rs_client_command(ENGINE,IDT3_CMD_FILE_CREATE_FAILED,(const unsigned char*)buf,(int)strlen(buf),&ans);
      settle(&ans);
      fx_path[0]=0;
      for(j=i+1;j<count;j++){
        if(actions[j].kind==IDT3_ACT_SERVICE&&(actions[j].a==71||actions[j].a==72||actions[j].a==75))actions[j].kind=0;
        else if(actions[j].kind==IDT3_ACT_SERVICE&&actions[j].a==70)break;
      }
    }
    break;}
  case IDT3_ACT_LOAD_LEVEL:{
    cl.oldFrameServerTime=0;clc.checksumFeed=act->a;clc.clientNum=act->b;CL_InitCGame();
    {idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,13,0,NULL,0,&ans);settle(&ans);}
    break;}
  case IDT3_ACT_REQUEST:{
    switch(act->a){
    case IDT3_CL_REQ_LOAD_MAP:break;
    case IDT3_CL_REQ_DROP_MENU:{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_DISCONNECT,(const unsigned char*)"1",1,&ans);settle(&ans);break;}
    case IDT3_CL_REQ_RESTART_RENDERER:{int restarted=FS_ConditionalRestart(clc.checksumFeed,qtrue);idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,15,restarted?1:0,NULL,0,&ans);settle(&ans);break;}
    case IDT3_CL_REQ_RESTART_SOUND:service_impl(94,0,0,NULL,0);{int restarted=FS_ConditionalRestart(clc.checksumFeed,qtrue);idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,15,restarted?1:0,NULL,0,&ans);settle(&ans);}break;
    case IDT3_CL_REQ_RUN_COMMAND:if(act->c){Cbuf_InsertText(buf);}else{Cbuf_AddText(buf);Cbuf_AddText("\n");}if(act->b)Cbuf_Execute();break;
    case IDT3_CL_REQ_LOCAL_SERVER_START:{char cmd[1024];Com_sprintf(cmd,sizeof(cmd),"map %s\n",buf);Cbuf_AddText(cmd);break;}
    case IDT3_CL_REQ_LOCAL_SERVER_STOP:Cbuf_AddText("killserver\n");break;
    default:break;}
    break;}
  case IDT3_ACT_ERROR:Com_Error(act->a,"%s",buf);break;
  case IDT3_ACT_SEND:{uint64_t id;memcpy(&id,text,8);netadr_t adr;if(endpoint_adr(id,&adr))NET_SendPacket(NS_CLIENT,len-8,text+8,adr);else Com_DPrintf("CL_WritePacket: unknown endpoint, packet dropped\n");break;}
  case IDT3_ACT_SEND_DEST:{int err=0;char em[512];int rc=idt3_c_client_send_dest(act->a,act->b,text,len,&err,(unsigned char*)em,sizeof(em));if(err)Com_Error(err,"%s",em);else if(rc)Com_Printf("WARNING: couldn't resolve %s server address\n",act->a==2?"master":(act->a==3?"authorize":"destination"));break;}
  /* State authority is the domain mirror: primed->active only
   * via first snapshot (CL_FirstSnapshot cl_cgame.c:1000), never
   * as a draw side effect; forcing CA_ACTIVE here starved the
   * primed demo feed in CL_Frame. */
  case IDT3_ACT_DRAW_CGAME:cl.serverTime=act->b;CL_CGameRendering((stereoFrame_t)act->a);break;
  default:break;
  }
  Com_RaisePendingError();
 }
 if(actions)free(actions);if(arena)free(arena);
 Com_RaisePendingError();
 /* Refresh UI fullscreen cache outside Rust entries. Trap settle
  * skips mirror and UI call: retained cl.serverTime/cls fields
  * are live during draw and must not be clobbered by trap answer. */
 flush_queues();cin_flush();
 if(ui_flag)ui_fullscreen_cache=CL_UiCall(UI_IS_FULLSCREEN,0,0)?qtrue:qfalse;
}
static void settle(idt3_cl_answer_t*answer){settle_ex(answer,qtrue,qfalse);}

/* ---- E2 wiring: console, cinematics, UI trap settlement ----
 * C bodies stay in the build as fallback/reference until the
 * deletion verdict. Print and cinematic-play legs queue when
 * they arrive under a Rust frame (service traps) and flush at
 * settle, so no binder entry re-enters a live host borrow. */
static char *con_queue;
static int con_queue_len, con_queue_cap;
static qboolean con_close_pending, con_notify_pending, con_flush_busy;
static float con_frac, con_final_frac;
static void flush_queues(void);
static void con_queue_print(const char *txt){
 int len=(int)strlen(txt);
 if(con_queue_len+len+1>con_queue_cap){
  int cap=con_queue_cap?con_queue_cap*2:8192;
  while(cap<con_queue_len+len+1)cap*=2;
  con_queue=realloc(con_queue,cap);con_queue_cap=cap;
 }
 memcpy(con_queue+con_queue_len,txt,len);con_queue_len+=len;con_queue[con_queue_len]=0;
}
/* Console globals cl_console.c defined (client.h externs). */
int g_console_field_width = 78;
int g_smallchar_width = SMALLCHAR_WIDTH;
int g_smallchar_height = SMALLCHAR_HEIGHT;
void CL_ConsolePrint(char *txt){
 /* cl_console.c:462: for some demos we don't want to ever
  * show anything on the console. The E2 wiring dropped this
  * gate, so prints entered Rust notify under cl_noprint 1
  * and drew over renderer scene screenshots. */
 if(cl_noprint&&cl_noprint->integer)return;
 /* Queue even before CL_Init: boot prints belong in the
  * scrollback, and flush_queues drains at the first settle
  * after the Rust client starts. */
 con_queue_print(txt);
}
void Con_Close(void){
 if(com_cl_running&&!com_cl_running->integer)return;
 Field_Clear(&g_consoleField);
 Key_SetCatcher(Key_GetCatcher()&~KEYCATCH_CONSOLE);
 con_frac=0;con_final_frac=0;
 con_close_pending=qtrue;
}
void Con_ClearNotify(void){
 con_notify_pending=qtrue;
}
void Con_RunConsole(void){
 con_final_frac=(Key_GetCatcher()&KEYCATCH_CONSOLE)?0.5f:0;
 if(con_final_frac<con_frac){con_frac-=Cvar_VariableValue("scr_conspeed")*cls.realFrametime*0.001f;if(con_final_frac>con_frac)con_frac=con_final_frac;}
 else if(con_final_frac>con_frac){con_frac+=Cvar_VariableValue("scr_conspeed")*cls.realFrametime*0.001f;if(con_final_frac<con_frac)con_frac=con_final_frac;}
}
static int console_width_chars(void){
 float scale=Cvar_VariableValue("con_scale");int w;
 if(scale<=0)scale=1;
 w=(cls.glconfig.vidWidth/(int)(SMALLCHAR_WIDTH*scale))-2;
 return w>0?w:78;
}
static void flush_queues(void){
 if(!rust_client_started||con_flush_busy)return;
 con_flush_busy=qtrue;
 if(con_queue_len>0){
  char *text=con_queue;int len=con_queue_len;
  char *buf=malloc(len+64);idt3_cl_answer_t ans;
  con_queue=NULL;con_queue_len=0;con_queue_cap=0;
  memcpy(buf,text,len);
  len+=snprintf(buf+len,64,"\x1f%d\x1f%d\x1f" "0",console_width_chars(),cls.realtime);
  idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_PRINT,(const unsigned char*)buf,len,&ans);settle(&ans);
  free(buf);free(text);
 }
 if(con_close_pending){idt3_cl_answer_t ans;con_close_pending=qfalse;idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_CLOSE,NULL,0,&ans);settle(&ans);}
 if(con_notify_pending){idt3_cl_answer_t ans;con_notify_pending=qfalse;idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_CLEAR_NOTIFY,NULL,0,&ans);settle(&ans);}
 con_flush_busy=qfalse;
}
/* Console key/char entries from retained routing. Modifier and
 * clipboard facts read here, where retained C read globals. */
void idt3_console_key(int key){
 char buf[4096];idt3_cl_answer_t ans;const char *clip="";
 flush_queues();
 if(key==K_TAB){
  /* Completion stays retained until common.c moves at E4:
   * sync the Rust field through the retained copy. */
  char draw[64];idt3_cl_answer_t dans;
  Com_sprintf(draw,sizeof(draw),"1\x1f%d",cls.realtime);
  idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_DRAW,(const unsigned char*)draw,(int)strlen(draw),&dans);
  if(dans.text){
   const char *p=dans.text;int i,flen=0;
   for(i=0;i<9;i++){p=strchr(p,':');if(!p)break;p++;}
   if(p){flen=atoi(p);p=strchr(p,':');if(p){p++;Q_strncpyz(g_consoleField.buffer,p,flen+1<(int)sizeof(g_consoleField.buffer)?flen+1:(int)sizeof(g_consoleField.buffer));g_consoleField.cursor=(int)strlen(g_consoleField.buffer);}}
  }
  settle(&dans);
  Field_AutoComplete(&g_consoleField);
  idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_SET_FIELD,(const unsigned char*)g_consoleField.buffer,(int)strlen(g_consoleField.buffer),&ans);settle(&ans);
  return;
 }
 if(keys[K_CTRL].down&&(key=='v'||key=='V')){char *cbd=Sys_GetClipboardData();if(cbd)clip=cbd;}
 Com_sprintf(buf,sizeof(buf),"%d\x1f" "0\x1f%d\x1f%d\x1f%s",key,keys[K_CTRL].down?1:0,keys[K_SHIFT].down?1:0,clip);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_KEY,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
 if(clc.state==CA_DISCONNECTED&&(key==K_ENTER||key==K_KP_ENTER))SCR_UpdateScreen();
}
void idt3_console_char(int key){
 char buf[4096];idt3_cl_answer_t ans;const char *clip="";
 flush_queues();
 if(key==22){char *cbd=Sys_GetClipboardData();if(cbd)clip=cbd;}
 Com_sprintf(buf,sizeof(buf),"%d\x1f%d\x1f%d\x1f%s",key,keys[K_CTRL].down?1:0,keys[K_SHIFT].down?1:0,clip);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_CHAR,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
}
static void cmd_toggle_console(void);
static void cmd_messagemode(void);
static void cmd_messagemode2(void);
static void cmd_messagemode3(void);
static void cmd_messagemode4(void);
static void cmd_console_clear(void);
static void cmd_condump(void);
static void cmd_toggle_menu(void){
 CL_KeyEvent(K_ESCAPE,qtrue,Sys_Milliseconds());
 CL_KeyEvent(K_ESCAPE,qfalse,Sys_Milliseconds());
}
static void complete_txt_name(char *args,int argNum){
 (void)args;
 if(argNum==2)Field_CompleteFilename("","txt",NULL,qfalse,qtrue);
}
/* Con_Init (cl_console.c:365) registration leg: cvars and
 * commands the Rust ConsoleUi reads through refresh. The
 * console commands register with the shim handlers here;
 * CL_Init replace_command re-registers the same handlers
 * after CL_InitRetained, preserving completion. */
void Con_Init(void){
 int i;
 Cvar_Get("con_notifytime","3",CVAR_ARCHIVE);
 Cvar_CheckRange(Cvar_Get("con_notifylines","3",CVAR_ARCHIVE),1,16,qtrue);
 Cvar_Get("scr_conspeed","3",CVAR_ARCHIVE);
 Cvar_Get("con_autoclear","1",CVAR_ARCHIVE);
 Cvar_CheckRange(Cvar_Get("con_scale","1",CVAR_ARCHIVE),1.0f,4.0f,qfalse);
 Field_Clear(&g_consoleField);
 g_consoleField.widthInChars=g_console_field_width;
 for(i=0;i<COMMAND_HISTORY;i++){
  Field_Clear(&historyEditLines[i]);
  historyEditLines[i].widthInChars=g_console_field_width;
 }
 CL_LoadConsoleHistory();
 Cmd_AddCommand("toggleconsole",cmd_toggle_console);
 Cmd_AddCommand("togglemenu",cmd_toggle_menu);
 Cmd_AddCommand("messagemode",cmd_messagemode);
 Cmd_AddCommand("messagemode2",cmd_messagemode2);
 Cmd_AddCommand("messagemode3",cmd_messagemode3);
 Cmd_AddCommand("messagemode4",cmd_messagemode4);
 Cmd_AddCommand("clear",cmd_console_clear);
 Cmd_AddCommand("condump",cmd_condump);
 Cmd_SetCommandCompletionFunc("condump",complete_txt_name);
}
void Con_Shutdown(void){
 Cmd_RemoveCommand("toggleconsole");
 Cmd_RemoveCommand("togglemenu");
 Cmd_RemoveCommand("messagemode");
 Cmd_RemoveCommand("messagemode2");
 Cmd_RemoveCommand("messagemode3");
 Cmd_RemoveCommand("messagemode4");
 Cmd_RemoveCommand("clear");
 Cmd_RemoveCommand("condump");
}
static void cmd_toggle_console(void){
 char buf[8];idt3_cl_answer_t ans;flush_queues();
 Com_sprintf(buf,sizeof(buf),"%d",clc.state==CA_DISCONNECTED?1:0);
 idt3_rs_client_command(ENGINE,IDT3_CMD_TOGGLE_CONSOLE,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
 Key_ClearStates();
}
static void cmd_message_mode(int team,int target){
 char buf[32];idt3_cl_answer_t ans;flush_queues();
 chat_team=team?qtrue:qfalse;chat_playerNum=target;
 Com_sprintf(buf,sizeof(buf),"%d\x1f%d",team,target);
 idt3_rs_client_command(ENGINE,IDT3_CMD_MESSAGE_MODE,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
}
static void cmd_messagemode(void){cmd_message_mode(0,-1);}
static void cmd_messagemode2(void){cmd_message_mode(1,-1);}
static void cmd_messagemode3(void){
 int player=VM_Call(cgvm,CG_CROSSHAIR_PLAYER);
 if(player==-1){Com_Printf("Not pointing at a player\n");return;}
 cmd_message_mode(0,player);
}
static void cmd_messagemode4(void){
 int player=VM_Call(cgvm,CG_LAST_ATTACKER);
 if(player==-1){Com_Printf("Not attacked by a player\n");return;}
 cmd_message_mode(0,player);
}
static void cmd_console_clear(void){idt3_cl_answer_t ans;flush_queues();idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_CLEAR,NULL,0,&ans);settle(&ans);}
static void cmd_condump(void){
 const char *name=Cmd_Argv(1);idt3_cl_answer_t ans;fileHandle_t f;
 flush_queues();
 if(Cmd_Argc()!=2){Com_Printf("usage: condump <filename>\n");return;}
 if(strstr(name,"..")||strstr(name,"\\")||strstr(name,"/")){Com_Printf("Invalid filename.\n");return;}
 if(!strstr(name,".txt")){Com_Printf("Con_Dump_f: Only the \".txt\" extension is supported by this command!\n");return;}
 idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_DUMP,NULL,0,&ans);
 f=FS_FOpenFileWrite_HomeData(name);
 if(f){if(ans.text)FS_Write(ans.text,(int)strlen(ans.text),f);FS_FCloseFile(f);Com_Printf("Dumped console text to %s.\n",name);}
 settle(&ans);
}
/* Draw settlement: Rust lines/field/chat, C renderer helpers. */
static const char *draw_next(const char *p,char *out,int cap){
 int len=atoi(p);const char *colon=strchr(p,':');int n;
 if(!colon)return NULL;p=colon+1;n=len<cap-1?len:cap-1;
 memcpy(out,p,n);out[n]=0;return p+len;
}
static void draw_colored_line(const char *text,int x,int y){
 int color=7;const char *p=text;
 re.SetColor(g_color_table[color]);
 for(;*p;p++){
  if(p[0]=='^'&&p[1]>='0'&&p[1]<='9'){color=p[1]-'0';re.SetColor(g_color_table[ColorIndexForNumber(color)]);p++;continue;}
  if(*p!=' ')SCR_DrawSmallChar(x,y,*p);
  x+=g_smallchar_width;
 }
 re.SetColor(NULL);
}
void Con_DrawConsole(void){
 char buf[64];idt3_cl_answer_t ans;const char *p;
 int nlines,nnotify,fcursor,fscroll,ccursor,cscroll,team,back,width,i;
 char field[512],chat[512];
 flush_queues();
 if(!rust_client_started)return;
 Com_sprintf(buf,sizeof(buf),"%d\x1f%d",(cls.glconfig.vidHeight/g_smallchar_height)+4,cls.realtime);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CONSOLE_DRAW,(const unsigned char*)buf,(int)strlen(buf),&ans);
 p=ans.text;
 if(!p){settle(&ans);return;}
 nlines=atoi(p);p=strchr(p,':')+1;nnotify=atoi(p);p=strchr(p,':')+1;
 fcursor=atoi(p);p=strchr(p,':')+1;fscroll=atoi(p);p=strchr(p,':')+1;
 ccursor=atoi(p);p=strchr(p,':')+1;cscroll=atoi(p);p=strchr(p,':')+1;
 team=atoi(p);p=strchr(p,':')+1;back=atoi(p);p=strchr(p,':')+1;width=atoi(p);p=strchr(p,':')+1;
 (void)fcursor;(void)fscroll;(void)ccursor;(void)cscroll;(void)width;
 p=draw_next(p,field,sizeof(field));p=draw_next(p,chat,sizeof(chat));
 if(clc.state==CA_DISCONNECTED&&!(Key_GetCatcher()&(KEYCATCH_UI|KEYCATCH_CGAME))){
  con_frac=1;
 }
 if(con_frac>0){
  int lines=(int)(cls.glconfig.vidHeight*con_frac);
  float xadjust=0;int y,rows;
  char line[1024];
  if(lines>cls.glconfig.vidHeight)lines=cls.glconfig.vidHeight;
  SCR_AdjustFrom640(&xadjust,NULL,NULL,NULL);
  y=(int)(con_frac*SCREEN_HEIGHT);
  if(y>=1)SCR_DrawPic(0,0,SCREEN_WIDTH,y,cls.consoleShader);
  {vec4_t color={1,0,0,1};SCR_FillRect(0,y,SCREEN_WIDTH,2,color);}
  re.SetColor(g_color_table[ColorIndex(COLOR_RED)]);
  {int vlen=(int)strlen(Q3_VERSION);int x;for(x=0;x<vlen;x++)SCR_DrawSmallChar(cls.glconfig.vidWidth-(vlen-x+1)*g_smallchar_width,lines-g_smallchar_height,Q3_VERSION[x]);}
  re.SetColor(NULL);
  rows=(lines-g_smallchar_height)/g_smallchar_height;
  y=lines-(g_smallchar_height*3);
  if(back){
   re.SetColor(g_color_table[ColorIndex(COLOR_RED)]);
   {int x;for(x=0;x<console_width_chars();x+=4)SCR_DrawSmallChar((int)xadjust+(x+1)*g_smallchar_width,y,'^');}
   re.SetColor(NULL);y-=g_smallchar_height;rows--;
  }
  /* Lines arrive oldest first; draw bottom up. */
  {
   const char *q=p;int skip=nlines>rows?nlines-rows:0;
   for(i=0;i<skip;i++)q=draw_next(q,line,sizeof(line));
   y-=( (nlines-skip)-1 )*g_smallchar_height;
   for(i=skip;i<nlines;i++){q=draw_next(q,line,sizeof(line));draw_colored_line(line,(int)xadjust+g_smallchar_width,y);y+=g_smallchar_height;}
   p=q;
  }
  if(clc.state==CA_DISCONNECTED||(Key_GetCatcher()&KEYCATCH_CONSOLE)){
   int iy=lines-(g_smallchar_height*2);
   SCR_DrawSmallChar((int)xadjust+g_smallchar_width,iy,']');
   draw_colored_line(field,(int)xadjust+2*g_smallchar_width,iy);
   if((cls.realtime>>8)&1)SCR_DrawSmallChar((int)xadjust+(2+fcursor-fscroll)*g_smallchar_width,iy,'_');
  }
 } else if(clc.state==CA_ACTIVE){
  char line[1024];int v=0;float xadjust=0;
  SCR_AdjustFrom640(&xadjust,NULL,NULL,NULL);
  {const char *q=p;for(i=0;i<nlines;i++)q=draw_next(q,line,sizeof(line));p=q;}
  for(i=0;i<nnotify;i++){
   p=draw_next(p,line,sizeof(line));
   if(cl.snap.ps.pm_type!=PM_INTERMISSION&&(Key_GetCatcher()&(KEYCATCH_UI|KEYCATCH_CGAME)))continue;
   if(line[0]){draw_colored_line(line,(cl_conXOffset?cl_conXOffset->integer:0)+(int)xadjust+g_smallchar_width,v);v+=g_smallchar_height;}
  }
  v=(int)(v*480.0f/cls.glconfig.vidHeight)+8;
  if(!(Key_GetCatcher()&(KEYCATCH_UI|KEYCATCH_CGAME))&&(Key_GetCatcher()&KEYCATCH_MESSAGE)){
   int skip=team?10:5;
   SCR_DrawBigString(8,v,team?"say_team:":"say:",1.0f,qfalse);
   SCR_DrawBigString(skip*BIGCHAR_WIDTH,v,chat,1.0f,qtrue);
  }
 }
 settle(&ans);
}
/* Cinematic shim: provisional handles for renderer plays that
 * arrive under a Rust frame; flush maps them to player handles. */
#define CIN_PROVISIONAL_BASE 100
#define CIN_PROVISIONAL_MAX 64
static int cin_map[CIN_PROVISIONAL_MAX];
static char cin_pending_name[CIN_PROVISIONAL_MAX][MAX_QPATH];
static int cin_pending_args[CIN_PROVISIONAL_MAX][5];
static int cin_next_provisional;
static qboolean cin_flush_busy;
static int cin_translate(int handle){
 if(handle>=CIN_PROVISIONAL_BASE&&handle<CIN_PROVISIONAL_BASE+CIN_PROVISIONAL_MAX)
  return cin_map[handle-CIN_PROVISIONAL_BASE];
 return handle;
}
static void cin_flush(void){
 int i;
 /* A play that arrives under a Rust frame (shader
  * registration inside a service trap) stays provisional
  * until settle flushes it; entering the client command
  * entry here would alias the live host borrow. */
 if(!rust_client_started||cin_flush_busy||rust_frame_depth>0)return;
 cin_flush_busy=qtrue;
 for(i=0;i<CIN_PROVISIONAL_MAX;i++){
  if(cin_map[i]==-2){
   char buf[1024];idt3_cl_answer_t ans;
   Com_sprintf(buf,sizeof(buf),"%s\x1f%d\x1f%d\x1f%d\x1f%d\x1f%d",cin_pending_name[i],
    cin_pending_args[i][0],cin_pending_args[i][1],cin_pending_args[i][2],cin_pending_args[i][3],cin_pending_args[i][4]);
   idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_PLAY,(const unsigned char*)buf,(int)strlen(buf),&ans);
   cin_map[i]=ans.value;settle(&ans);
  }
 }
 cin_flush_busy=qfalse;
}
int CIN_PlayCinematic(const char *arg,int x,int y,int w,int h,int bits){
 int slot=cin_next_provisional%CIN_PROVISIONAL_MAX;
 int handle=CIN_PROVISIONAL_BASE+slot;
 cin_next_provisional++;
 Q_strncpyz(cin_pending_name[slot],arg,sizeof(cin_pending_name[slot]));
 cin_pending_args[slot][0]=x;cin_pending_args[slot][1]=y;cin_pending_args[slot][2]=w;cin_pending_args[slot][3]=h;cin_pending_args[slot][4]=bits;
 cin_map[slot]=-2;
 cin_flush();
 return handle;
}
e_status CIN_RunCinematic(int handle){
 char buf[32];idt3_cl_answer_t ans;int real;
 cin_flush();real=cin_translate(handle);
 if(real<0)return FMV_EOF;
 Com_sprintf(buf,sizeof(buf),"%d",real);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_RUN,(const unsigned char*)buf,(int)strlen(buf),&ans);
 {int v=ans.value;settle(&ans);return (e_status)v;}
}
e_status CIN_StopCinematic(int handle){
 char buf[32];idt3_cl_answer_t ans;int real;
 cin_flush();real=cin_translate(handle);
 if(real<0)return FMV_EOF;
 Com_sprintf(buf,sizeof(buf),"%d",real);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_STOP,(const unsigned char*)buf,(int)strlen(buf),&ans);
 {int v=ans.value;settle(&ans);return (e_status)v;}
}
void CIN_DrawCinematic(int handle){
 char buf[32];idt3_cl_answer_t ans;int real;
 cin_flush();real=cin_translate(handle);if(real<0)return;
 Com_sprintf(buf,sizeof(buf),"%d",real);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_DRAW,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
}
void CIN_UploadCinematic(int handle){
 char buf[32];idt3_cl_answer_t ans;int real;
 cin_flush();real=cin_translate(handle);if(real<0)return;
 Com_sprintf(buf,sizeof(buf),"%d",real);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_UPLOAD,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
}
void CIN_SetExtents(int handle,int x,int y,int w,int h){
 int real;
 if(handle>=CIN_PROVISIONAL_BASE&&handle<CIN_PROVISIONAL_BASE+CIN_PROVISIONAL_MAX){
  int slot=handle-CIN_PROVISIONAL_BASE;
  cin_pending_args[slot][0]=x;cin_pending_args[slot][1]=y;cin_pending_args[slot][2]=w;cin_pending_args[slot][3]=h;
  if(cin_map[slot]==-2)return;
 }
 cin_flush();real=cin_translate(handle);
 if(real>=0){char buf[96];idt3_cl_answer_t ans;
  Com_sprintf(buf,sizeof(buf),"%d\x1f%d\x1f%d\x1f%d\x1f%d",real,x,y,w,h);
  idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_SET_EXTENTS,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
 }
}
void CIN_SetLooping(int handle,qboolean loop){
 int real;char buf[64];idt3_cl_answer_t ans;
 cin_flush();real=cin_translate(handle);
 if(real<0)return;
 Com_sprintf(buf,sizeof(buf),"%d\x1f%d",real,loop?1:0);
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_SET_LOOPING,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);
}
void CIN_CloseAllVideos(void){
 idt3_cl_answer_t ans;cin_flush();
 idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_CLOSE_ALL,NULL,0,&ans);settle(&ans);
}

/* ---- CL_* entry points (Rust authoritative) ---- */
static void join_argv(char*buf,int cap){int i;buf[0]=0;for(i=0;i<Cmd_Argc();i++){if(i)Q_strcat(buf,cap,"\x1f");Q_strcat(buf,cap,Cmd_Argv(i));}}
static void cmd_argv(int kind){char buf[4096];idt3_cl_answer_t ans;join_argv(buf,sizeof(buf));idt3_rs_client_command(ENGINE,kind,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
static void cmd_connect(void){
 /* C connect legs retained: local server kill/GUID/noGameRestart
  * (cl_main.c:1709-1800); session/resolve/challenge Rust. */
 char server_buf[MAX_OSPATH];char argv_buf[4096];idt3_cl_answer_t ans;
 const char*server;
 if(Cmd_Argc()!=2&&Cmd_Argc()!=3){Com_Printf("usage: connect [-4|-6] server\n");return;}
 server=Cmd_Argc()==3?Cmd_Argv(2):Cmd_Argv(1);
 /* Capture argv before SV_Frame: it can tokenize another
  * command and clobber Cmd_Argv (C copies server first,
  * cl_main.c:1722). */
 Q_strncpyz(server_buf,server?server:"",sizeof(server_buf));server=server_buf;
 join_argv(argv_buf,sizeof(argv_buf));
 /* CL_Connect_f retained legs (cl_main.c:1738-1754,1792-1799):
  * ui_singlePlayerActive, local server kill on every connect,
  * noGameRestart, console close, catcher, current address. */
 Cvar_Set("ui_singlePlayerActive","0");
 if(!strcmp(server,"localhost")&&Cvar_VariableIntegerValue("sv_running"))SV_Shutdown("Server quit");
 Cvar_Set("sv_killserver","1");SV_Frame(0);
 no_game_restart_shim=qtrue;Con_Close();
 {int ok;char guid_prefix[MAX_OSPATH];idt3_rs_client_command(ENGINE,IDT3_CMD_CONNECT,(const unsigned char*)argv_buf,(int)strlen(argv_buf),&ans);ok=ans.value;
  Q_strncpyz(guid_prefix,ans.text?ans.text:"",sizeof(guid_prefix));settle(&ans);
  /* Bad address returns before GUID/catcher/current-address
   * legs (cl_main.c:1760-1764,1772-1799). GUID after the
   * disconnect legs settle, so DisconnectTail plain GUID does
   * not overwrite the server-uniq GUID. */
  if(ok){service_impl(101,0,0,(const unsigned char*)guid_prefix,(int)strlen(guid_prefix));Key_SetCatcher(0);Cvar_Set("cl_currentServerAddress",server);}}
}
static void disconnect_now(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_DISCONNECT,(const unsigned char*)"1",1,&ans);settle(&ans);}
static void cmd_disconnect(void){
 /* CL_Disconnect_f (cl_main.c:1679): cinematic stop, single
  * player clear, ERR_DISCONNECT (local server shutdown, client
  * disconnect, flush memory in common.c). */
 SCR_StopCinematic();Cvar_Set("ui_singlePlayerActive","0");
 if(clc.state!=CA_DISCONNECTED&&clc.state!=CA_CINEMATIC)Com_Error(ERR_DISCONNECT,"Disconnected from server");
}
static void cmd_reconnect(void){
 /* CL_Reconnect_f (cl_main.c:1694): empty args return at once;
  * otherwise rerun connect with saved args (re-resolve, kill,
  * GUID, catcher, current address all ride cmd_connect). */
 idt3_cl_answer_t ans;char cmd[1200];
 idt3_rs_client_command(ENGINE,IDT3_CMD_RECONNECT_ARGS,NULL,0,&ans);
 if(!ans.value||!ans.text||!ans.text[0])return;
 Cvar_Set("ui_singlePlayerActive","0");
 Com_sprintf(cmd,sizeof(cmd),"connect %s\n",ans.text);
 Cbuf_AddText(cmd);
}
static void cmd_localservers(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_LOCALSERVERS,NULL,0,&ans);settle(&ans);}
static void cmd_globalservers(void){cmd_argv(IDT3_CMD_GLOBALSERVERS);}
static void cmd_rcon(void){const char*cmd=Cmd_Cmd();const char*text=cmd;idt3_cl_answer_t ans;if(!strncmp(cmd,"rcon ",5))text=cmd+5;idt3_rs_client_command(ENGINE,IDT3_CMD_RCON,(const unsigned char*)text,(int)strlen(text),&ans);settle(&ans);}
static void cmd_record(void){const char*arg=Cmd_Argv(1);idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_RECORD,(const unsigned char*)arg,(int)strlen(arg),&ans);settle(&ans);}
static void cmd_stoprecord(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_STOPRECORD,NULL,0,&ans);settle(&ans);}
static void cmd_ping(void){cmd_argv(IDT3_CMD_PING);}
static void cmd_serverstatus(void){cmd_argv(IDT3_CMD_SERVERSTATUS);}
void CL_ReadDemoMessage(void);
/* CL_WalkDemoExt (cl_main.c:995-1047) print shape: legacy try
 * silent, current try (skipped when equal), one Not found for
 * the last name tried, then demo_protocols tries with prints. */
static int demo_walk(const char*arg,char*name,int legacy,int current){
 int i;
 if(legacy>0){Com_sprintf(name,MAX_OSPATH,"demos/%s.dm_%d",arg,legacy);FS_FOpenFileRead(name,&clc.demofile,qtrue);
  if(clc.demofile){Com_Printf("Demo file: %s\n",name);return legacy;}}
 if(current!=legacy){Com_sprintf(name,MAX_OSPATH,"demos/%s.dm_%d",arg,current);FS_FOpenFileRead(name,&clc.demofile,qtrue);
  if(clc.demofile){Com_Printf("Demo file: %s\n",name);return current;}}
 Com_Printf("Not found: %s\n",name);
 for(i=0;demo_protocols[i];i++){
  if(demo_protocols[i]==legacy||demo_protocols[i]==current)continue;
  Com_sprintf(name,MAX_OSPATH,"demos/%s.dm_%d",arg,demo_protocols[i]);FS_FOpenFileRead(name,&clc.demofile,qtrue);
  if(clc.demofile){Com_Printf("Demo file: %s\n",name);return demo_protocols[i];}
  Com_Printf("Not found: %s\n",name);}
 return -1;
}
static void cmd_demo(void){
 idt3_cl_answer_t ans;char arg_buf[MAX_OSPATH];const char*arg;char name[MAX_OSPATH];int i,protocol=-1,walked=0;name[0]=0;
 Q_strncpyz(arg_buf,Cmd_Argv(1),sizeof(arg_buf));arg=arg_buf;
 int legacy=Cvar_VariableIntegerValue("com_legacyprotocol");int current=Cvar_VariableIntegerValue("com_protocol");
 if(Cmd_Argc()!=2){Com_Printf("demo <demoname>\n");return;}
 Cvar_Set("sv_killserver","2");disconnect_now();
 {const char*ext=strrchr(arg,'.');
  if(ext&&!Q_stricmpn(ext+1,"dm_",3)){
   /* CL_PlayDemo_f extension leg (cl_main.c:1099-1133): supported
    * protocol opens demos/<arg> directly; unsupported prints and
    * retries the walk on the stripped name. */
   int want=atoi(ext+4);int supported=want==current||want==legacy;
   for(i=0;demo_protocols[i];i++)if(demo_protocols[i]==want)supported=1;
   if(supported){Com_sprintf(name,sizeof(name),"demos/%s",arg);FS_FOpenFileRead(name,&clc.demofile,qtrue);
    if(clc.demofile){Com_Printf("Demo file: %s\n",name);protocol=want;}
    else{Com_Error(ERR_DROP,"couldn't open %s",name);return;}}
   else{char retry[MAX_OSPATH];Com_Printf("Protocol %d not supported for demos\n",want);
    Q_strncpyz(retry,arg,(int)(ext-arg)+1);
    walked=1;protocol=demo_walk(retry,name,legacy,current);}
  }}
 if(!clc.demofile&&protocol<0&&!walked)protocol=demo_walk(arg,name,legacy,current);
 if(!clc.demofile){Com_Error(ERR_DROP,"couldn't open %s",name);return;}
 Q_strncpyz(clc.demoName,arg,sizeof(clc.demoName));Con_Close();clc.state=CA_CONNECTED;clc.demoplaying=qtrue;Q_strncpyz(clc.servername,arg,sizeof(clc.servername));
 /* Rust demo_playing before first feed: CL_SystemInfoChanged
  * returns early for demos (cl_parse.c:370), so gamestate must
  * not install pure paks or restart FS into an invalid folder. */
 {char buf[1024];Com_sprintf(buf,sizeof(buf),"%s\x1f%d",arg,protocol);idt3_rs_client_command(ENGINE,IDT3_CMD_DEMO,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
 while(clc.state>=CA_CONNECTED&&clc.state<CA_PRIMED&&clc.demofile)CL_ReadDemoMessage();
 clc.firstDemoFrameSkipped=qfalse;
 /* Second call only if priming did not hit EOF: demo_completed
  * already disconnected and closed the file; restarting here
  * would resurrect a file-less demo. */
 if(clc.demofile&&clc.demoplaying&&!strcmp(clc.demoName,arg)){char buf[1024];Com_sprintf(buf,sizeof(buf),"%s\x1f%d",arg,protocol);idt3_rs_client_command(ENGINE,IDT3_CMD_DEMO,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
}
static void cmd_input(void){char buf[512];idt3_cl_answer_t ans;Com_sprintf(buf,sizeof(buf),"%s\x1f%s\x1f%s",Cmd_Argv(0),Cmd_Argc()>1?Cmd_Argv(1):"",Cmd_Argc()>2?Cmd_Argv(2):"");idt3_rs_client_command(ENGINE,IDT3_CMD_INPUT,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
static void cmd_vid_restart(void){
 idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_VID_RESTART,NULL,0,&ans);settle(&ans);
 {int restarted=FS_ConditionalRestart(clc.checksumFeed,qtrue);idt3_rs_client_request_resume(ENGINE,15,restarted?1:0,NULL,0,&ans);settle(&ans);}
}
static void cmd_snd_restart(void){
 idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_SND_RESTART,NULL,0,&ans);settle(&ans);
 {int restarted=FS_ConditionalRestart(clc.checksumFeed,qtrue);idt3_rs_client_request_resume(ENGINE,15,restarted?1:0,NULL,0,&ans);settle(&ans);}
}
static void replace_command(const char*name,xcommand_t fn){
 completionFunc_t complete=idt3_rs_cmd_completion(ENGINE,name);
 Cmd_RemoveCommand(name);Cmd_AddCommand(name,fn);
 if(complete)idt3_rs_cmd_set_completion(ENGINE,name,complete);
}

/* E4.4 key-state single owner, E4.6 trap readers: Rust client
 * input owns bindings, down state, and catcher, and UI/cgame
 * key traps answer from it. Retained keys[]/keyCatchers mirror
 * for retained key routing only, written by the binder binding
 * diff (service 110) and clear leg (111); the mirror deletes
 * with the combined SDL verdict. Config bindings seeded into
 * Rust at CL_Init transfer ownership. */
static void key_state_cmd(const char *op,int key,const char *binding,idt3_cl_answer_t *ans){
 char buf[4096];Com_sprintf(buf,sizeof(buf),"%s\x1f%d\x1f%s",op,key,binding?binding:"");
 idt3_rs_client_command(ENGINE,IDT3_CMD_KEY_STATE,(const unsigned char*)buf,(int)strlen(buf),ans);settle(ans);
}
static void cmd_bind(void){
 int i,c=Cmd_Argc(),b;char cmd[1024];idt3_cl_answer_t ans;
 if(c<2){Com_Printf("bind <key> [command] : attach a command to a key\n");return;}
 b=Key_StringToKeynum(Cmd_Argv(1));
 if(b==-1){Com_Printf("\"%s\" isn't a valid key\n",Cmd_Argv(1));return;}
 if(!rust_client_started){if(c==2){if(keys[b].binding&&keys[b].binding[0])Com_Printf("\"%s\" = \"%s\"\n",Key_KeynumToString(b),keys[b].binding);else Com_Printf("\"%s\" is not bound\n",Key_KeynumToString(b));return;}
  cmd[0]=0;for(i=2;i<c;i++){strcat(cmd,Cmd_Argv(i));if(i!=c-1)strcat(cmd," ");}Key_SetBinding(b,cmd);return;}
 if(c==2){key_state_cmd("get",b,"",&ans);if(ans.text&&ans.text[0])Com_Printf("\"%s\" = \"%s\"\n",Key_KeynumToString(b),ans.text);else Com_Printf("\"%s\" is not bound\n",Key_KeynumToString(b));return;}
 cmd[0]=0;for(i=2;i<c;i++){strcat(cmd,Cmd_Argv(i));if(i!=c-1)strcat(cmd," ");}
 key_state_cmd("set",b,cmd,&ans); /* binder diff mirrors */
}
static void cmd_unbind(void){
 int b;idt3_cl_answer_t ans;
 if(Cmd_Argc()!=2){Com_Printf("unbind <key> : remove commands from a key\n");return;}
 b=Key_StringToKeynum(Cmd_Argv(1));
 if(b==-1){Com_Printf("\"%s\" isn't a valid key\n",Cmd_Argv(1));return;}
 if(rust_client_started)key_state_cmd("set",b,"",&ans);
 else Key_SetBinding(b,"");
}
static void cmd_unbindall(void){
 int i;idt3_cl_answer_t ans;
 if(rust_client_started)key_state_cmd("unbindall",0,"",&ans);
 else for(i=0;i<MAX_KEYS;i++)if(keys[i].binding)Key_SetBinding(i,"");
}
static void cmd_bindlist(void){
 idt3_cl_answer_t ans;int i;
 if(!rust_client_started){for(i=0;i<MAX_KEYS;i++)if(keys[i].binding&&keys[i].binding[0])Com_Printf("%s \"%s\"\n",Key_KeynumToString(i),keys[i].binding);return;}
 key_state_cmd("bindlist",0,"",&ans);if(ans.text)Com_Printf("%s",ans.text);
}
void idt3_key_write_bindings(fileHandle_t f){
 idt3_cl_answer_t ans;
 if(!rust_client_started){int i;FS_Printf(f,"unbindall\n");for(i=0;i<MAX_KEYS;i++)if(keys[i].binding&&keys[i].binding[0])FS_Printf(f,"bind %s \"%s\"\n",Key_KeynumToString(i),keys[i].binding);return;}
 key_state_cmd("write",0,"",&ans);if(ans.text)FS_Write(ans.text,(int)strlen(ans.text),f);
}
static void seed_key_bindings(void){
 /* Transfer retained config bindings into the Rust owner. */
 int i,len=0,cap=65536;char *buf=malloc(cap);idt3_cl_answer_t ans;
 for(i=0;i<MAX_KEYS;i++)if(keys[i].binding&&keys[i].binding[0]){
  int n=snprintf(buf+len,cap-len,"%s%d\x1f%s\x1e",len?"":"seed\x1f" "0\x1f",i,keys[i].binding);
  if(n<0||len+n>=cap)break;len+=n;
 }
 if(len>0){idt3_rs_client_command(ENGINE,IDT3_CMD_KEY_STATE,(const unsigned char*)buf,len,&ans);settle(&ans);}
 free(buf);
}
void CL_Init(void){
 idt3_cl_answer_t ans;
 if(com_dedicated&&com_dedicated->integer){CL_InitRetained();return;}
 /* Retained init first: no already-defined spam. Then replace
  * Rust-owned handlers, preserving demo/rcon completion. */
 CL_InitRetained();
 replace_command("connect",cmd_connect);replace_command("disconnect",cmd_disconnect);replace_command("reconnect",cmd_reconnect);
 replace_command("localservers",cmd_localservers);replace_command("globalservers",cmd_globalservers);replace_command("rcon",cmd_rcon);
 replace_command("record",cmd_record);replace_command("stoprecord",cmd_stoprecord);replace_command("demo",cmd_demo);
 replace_command("vid_restart",cmd_vid_restart);replace_command("snd_restart",cmd_snd_restart);
 replace_command("ping",cmd_ping);replace_command("serverstatus",cmd_serverstatus);
 replace_command("toggleconsole",cmd_toggle_console);replace_command("messagemode",cmd_messagemode);
 replace_command("messagemode2",cmd_messagemode2);replace_command("messagemode3",cmd_messagemode3);
 replace_command("messagemode4",cmd_messagemode4);replace_command("clear",cmd_console_clear);
 replace_command("condump",cmd_condump);
 replace_command("bind",cmd_bind);replace_command("unbind",cmd_unbind);replace_command("unbindall",cmd_unbindall);replace_command("bindlist",cmd_bindlist);
 {const char*inputs[]={"centerview","+moveup","-moveup","+movedown","-movedown","+left","-left","+right","-right","+forward","-forward","+back","-back","+lookup","-lookup","+lookdown","-lookdown","+strafe","-strafe","+moveleft","-moveleft","+moveright","-moveright","+speed","-speed","+attack","-attack","+button0","-button0","+button1","-button1","+button2","-button2","+button3","-button3","+button4","-button4","+button5","-button5","+button6","-button6","+button7","-button7","+button8","-button8","+button9","-button9","+button10","-button10","+button11","-button11","+button12","-button12","+button13","-button13","+button14","-button14","+mlook","-mlook","+voiprecord","-voiprecord",NULL};int i;for(i=0;inputs[i];i++)replace_command(inputs[i],cmd_input);}
 idt3_rs_client_init(ENGINE,&ans);rust_client_started=qtrue;settle(&ans);seed_key_bindings();
 browser_seed_from_cache();
}
void CL_Frame(int msec){
 idt3_cl_answer_t ans;
 ui_fullscreen_cache=CL_UiCall(UI_IS_FULLSCREEN,0,0)?qtrue:qfalse;
 if(clc.demoplaying&&clc.demofile){
  if(clc.state==CA_PRIMED&&!clc.firstDemoFrameSkipped)clc.firstDemoFrameSkipped=qtrue;
  else if(clc.state==CA_PRIMED)CL_ReadDemoMessage();
  idt3_rs_client_frame(ENGINE,msec,1,&ans);settle(&ans);
  while(clc.demoplaying&&clc.demofile&&clc.state==CA_ACTIVE&&cl.serverTime>=cl.snap.serverTime)CL_ReadDemoMessage();
  idt3_rs_client_frame(ENGINE,msec,2,&ans);settle(&ans);return;
 }
 if(clc.state>=CA_CONNECTED&&(cvar_modifiedFlags&CVAR_USERINFO)){cvar_modifiedFlags&=~CVAR_USERINFO;CL_AddReliableCommand(va("userinfo \"%s\"",Cvar_InfoString(CVAR_USERINFO)),qfalse);}
#ifdef IDT3_CBOT
 /* M7.3 interlace: cbot intent re-rooted from CL_CreateCmd
  * (cl_input.c, leaving the build) onto the Rust client host.
  * The shim still gathers facts from the retained mirrors and
  * crosses idt3_rs_cbot_decide; the intent queues through
  * ClientCore::queue_injected_usercmd and the next generated
  * usercmd stamps serverTime/angles/weapon in Rust. */
 {idt3_cbot_answer_t cbot;char buf[256];idt3_cl_answer_t ians;
  if(CL_CbotIntent(&cbot))Com_sprintf(buf,sizeof(buf),"1\x1f%f\x1f%f\x1f%f\x1f%d\x1f%d\x1f%d\x1f%d\x1f%d",cbot.view_angles[0],cbot.view_angles[1],cbot.view_angles[2],cbot.buttons,cbot.weapon,cbot.forward,cbot.right,cbot.up);
  else Com_sprintf(buf,sizeof(buf),"0");
  idt3_rs_client_command(ENGINE,IDT3_CMD_CBOT_INJECT,(const unsigned char*)buf,(int)strlen(buf),&ians);settle(&ians);}
#endif
 idt3_rs_client_frame(ENGINE,msec,0,&ans);settle(&ans);
}
void CL_PacketEvent(netadr_t from,msg_t*msg){idt3_cl_answer_t ans;idt3_cl_endpoint_t ep;if(!rust_client_started)return;fill_endpoint(from,&ep);idt3_rs_client_packet(ENGINE,&ep,msg->data,msg->cursize,&ans);settle(&ans);}
void CL_KeyEvent(int key,qboolean down,unsigned time){idt3_cl_answer_t ans;CL_KeyEvent_Retained(key,down,time);if(rust_client_started){idt3_rs_client_input_event(ENGINE,1,key,down?1:0,(int)time,&ans);settle(&ans);}}
void CL_CharEvent(int key){CL_CharEvent_Retained(key);}
void CL_MouseEvent(int dx,int dy,int time){idt3_cl_answer_t ans;CL_MouseEvent_Retained(dx,dy,time);if(rust_client_started){idt3_rs_client_input_event(ENGINE,2,dx,dy,time,&ans);settle(&ans);}}
void CL_JoystickEvent(int axis,int value,int time){idt3_cl_answer_t ans;if(!rust_client_started){CL_JoystickEvent_Retained(axis,value,time);return;}idt3_rs_client_input_event(ENGINE,3,axis,value,time,&ans);settle(&ans);}
void CL_Disconnect(qboolean showMainMenu){
 if(!rust_client_started)return;
 {idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_DISCONNECT,(const unsigned char*)(showMainMenu?"1":"0"),1,&ans);settle(&ans);}
 if(CL_VideoRecording()){SCR_UpdateScreen();CL_CloseAVI();}
 /* oldGame restore + noGameRestart consumption live in
  * DisconnectTail service 91, the one disconnect leg. */
}
void CL_Shutdown(char*finalmsg,qboolean disconnect,qboolean quit){
 if(!rust_client_started)return;
 no_game_restart_shim=quit;
 {idt3_cl_answer_t ans;idt3_rs_client_request_resume(ENGINE,12,disconnect?1:0,(const unsigned char*)(finalmsg?finalmsg:""),finalmsg?(int)strlen(finalmsg):0,&ans);settle(&ans);}
 rust_client_started=qfalse;
}
void SCR_UpdateScreen(void){
 if(!rust_client_started)return;
 ui_fullscreen_cache=CL_UiCall(UI_IS_FULLSCREEN,0,0)?qtrue:qfalse;
 {idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_UPDATE_SCREEN,NULL,0,&ans);settle(&ans);}
}
int CL_CgameSystemCalls(int*args){idt3_cl_answer_t ans;int value=idt3_rs_client_cgame_trap(ENGINE,args,16,&ans);settle_ex(&ans,qfalse,qfalse);return value;}
void CL_MapLoading(void){
 idt3_cl_answer_t ans;if(!rust_client_started)return;
 Con_Close();Key_SetCatcher(0);
 {const char*mapname=Cvar_VariableString("mapname");idt3_rs_client_command(ENGINE,IDT3_CMD_MAP_LOADING,(const unsigned char*)mapname,(int)strlen(mapname),&ans);settle(&ans);}
}
void CL_Vid_Restart_f(void){cmd_vid_restart();}
void CL_Snd_Restart_f(void){cmd_snd_restart();}
qboolean CL_GameCommand(void){
 if(!rust_client_started)return CL_GameCommand_Retained();
 {char buf[4096];idt3_cl_answer_t ans;join_argv(buf,sizeof(buf));idt3_rs_client_command(ENGINE,IDT3_CMD_GAMECOMMAND,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
 return CL_GameCommand_Retained();
}
void CL_AddReliableCommand(const char*cmd,qboolean isDisconnectCmd){
 idt3_cl_answer_t ans;(void)isDisconnectCmd;if(!rust_client_started)return;
 idt3_rs_client_command(ENGINE,IDT3_CMD_RELIABLE,(const unsigned char*)cmd,(int)strlen(cmd),&ans);settle(&ans);
}
void CL_ForwardCommandToServer(const char*string){
 const char*cmd=Cmd_Argv(0);if(cmd[0]=='-')return;
 if(clc.demoplaying||clc.state<CA_CONNECTED||cmd[0]=='+'){Com_Printf("Unknown command \"%s\"\n",cmd);return;}
 CL_AddReliableCommand(Cmd_Argc()>1?string:cmd,qfalse);
}
void CL_ReadDemoMessage(void){
 static byte record[MAX_MSGLEN+8];int r,len;idt3_cl_answer_t ans;
 if(!clc.demofile){idt3_rs_client_request_resume(ENGINE,9,1,NULL,0,&ans);settle(&ans);return;}
 r=FS_Read(record,8,clc.demofile);
 if(r!=8){idt3_rs_client_request_resume(ENGINE,9,1,NULL,0,&ans);settle(&ans);return;}
 len=LittleLong(*(int*)(record+4));
 if(len==-1){idt3_rs_client_request_resume(ENGINE,9,1,record,8,&ans);settle(&ans);return;}
 if(len>MAX_MSGLEN){Com_Error(ERR_DROP,"CL_ReadDemoMessage: demoMsglen > MAX_MSGLEN");return;}
 if(len<0){/* C: FS_Read short -> truncated + completed
   * (cl_main.c:978-983), not ERR_DROP. */
  idt3_rs_client_request_resume(ENGINE,9,1,record,8,&ans);settle(&ans);return;}
 r=FS_Read(record+8,len,clc.demofile);
 if(r!=len){idt3_rs_client_request_resume(ENGINE,9,1,record,8+r,&ans);settle(&ans);return;}
 clc.lastPacketTime=cls.realtime;idt3_rs_client_request_resume(ENGINE,9,0,record,8+len,&ans);settle(&ans);
}
void CL_NextDemo(void){if(!rust_client_started)return;{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_NEXT_DEMO,NULL,0,&ans);settle(&ans);}}
void CL_StartDemoLoop(void){if(!rust_client_started)return;{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_START_DEMO_LOOP,NULL,0,&ans);settle(&ans);}}
static int browser_op(const char*text,char*out_text,int out_cap){
 idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_BROWSER,(const unsigned char*)text,(int)strlen(text),&ans);
 if(out_text&&out_cap>0)Q_strncpyz(out_text,ans.text?ans.text:"",out_cap);
 {int v=ans.value;settle(&ans);return v;}
}
static void browser_seed_from_cache(void){
 /* Rust parses servercache.dat values (format preserved);
  * seed once per client init inside the binder leg. */
 if(!rust_client_started)return;
 {idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_UI_CACHE_SEED,NULL,0,&ans);settle(&ans);}
}
int CL_ServerStatus(char*serverAddress,char*serverStatusString,int maxLen){
 if(!rust_client_started)return 0;
 {char buf[1024];Com_sprintf(buf,sizeof(buf),"status\x1f%s\x1f%d",serverAddress?serverAddress:"",serverStatusString?1:0);
  return browser_op(buf,serverStatusString,maxLen);}
}
void CL_GetPing(int n,char*buf,int buflen,int*pingtime){
 if(!rust_client_started){*pingtime=0;if(buflen>0)buf[0]=0;return;}
 {char op[64];Com_sprintf(op,sizeof(op),"getping\x1f%d",n);*pingtime=browser_op(op,buf,buflen);}
}
void CL_GetPingInfo(int n,char*buf,int buflen){
 if(!rust_client_started){if(buflen>0)buf[0]=0;return;}
 {char op[64];Com_sprintf(op,sizeof(op),"getpinginfo\x1f%d",n);browser_op(op,buf,buflen);}
}
void CL_ClearPing(int n){if(!rust_client_started)return;{char op[64];Com_sprintf(op,sizeof(op),"clearping\x1f%d",n);browser_op(op,NULL,0);}}
int CL_GetPingQueueCount(void){if(!rust_client_started)return 0;return browser_op("pingqueue",NULL,0);}
qboolean CL_UpdateVisiblePings_f(int source){
 if(!rust_client_started)return qfalse;
 {char op[64];Com_sprintf(op,sizeof(op),"updatevisible\x1f%d",source);return browser_op(op,NULL,0)?qtrue:qfalse;}
}
void CL_InitDownloads(void){if(!rust_client_started)return;{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_INIT_DOWNLOADS,NULL,0,&ans);settle(&ans);}}
void CL_NextDownload(void){if(!rust_client_started)return;{idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_NEXT_DOWNLOAD,NULL,0,&ans);settle(&ans);}}
void CL_SystemInfoChanged(void){CL_SystemInfoChanged_Retained();}
/* UI guest lifecycle (E2 deletion): the guest is Rust-owned
 * (QvmUi in the client host); this shim sequences load,
 * API version, init, calls, shutdown, and unload exactly
 * as cl_ui.c CL_InitUI/CL_ShutdownUI did. */
qboolean CL_UiLoaded(void){return ui_loaded_shim;}
int CL_UiCall(int export,int a,int b){
 char buf[64];idt3_cl_answer_t ans;int v;
 if(!rust_client_started||!ui_loaded_shim)return 0;
 Com_sprintf(buf,sizeof(buf),"%d\x1f%d\x1f%d",export,a,b);
 idt3_rs_client_command(ENGINE,IDT3_CMD_UI_CALL,(const unsigned char*)buf,(int)strlen(buf),&ans);
 v=ans.value;settle(&ans);return v;
}
void CL_InitUI(void){
 idt3_cl_answer_t ans;const char*in_game=(clc.state>=CA_AUTHORIZING&&clc.state<CA_ACTIVE)?"1":"0";
 idt3_rs_client_command(ENGINE,IDT3_CMD_UI_LOAD,(const unsigned char*)in_game,1,&ans);
 if(ans.value==1){ui_loaded_shim=qtrue;settle(&ans);return;}
 if(ans.value==-1){int v=ans.text?atoi(ans.text):0;settle(&ans);cls.uiStarted=qfalse;Com_Error(ERR_DROP,"User Interface is version %d, expected %d",v,UI_API_VERSION);return;}
 settle(&ans);
}
void CL_ShutdownUI(void){
 idt3_cl_answer_t ans;
 Key_SetCatcher(Key_GetCatcher()&~KEYCATCH_UI);
 cls.uiStarted=qfalse;
 if(!ui_loaded_shim)return;
 CL_UiCall(UI_SHUTDOWN,0,0);
 ui_loaded_shim=qfalse;
 idt3_rs_client_command(ENGINE,IDT3_CMD_UI_UNLOAD,NULL,0,&ans);settle(&ans);
}
#ifndef STANDALONE
qboolean UI_usesUniqueCDKey(void){
 if(ui_loaded_shim)return CL_UiCall(UI_HASUNIQUECDKEY,0,0)==qtrue;
 return qfalse;
}
#endif
qboolean UI_GameCommand(void){
 if(!ui_loaded_shim)return qfalse;
 /* E4.6: UI_ARGC/UI_ARGV answer from Rust command_argv;
  * seed it from the current command before the call. */
 {char buf[4096];idt3_cl_answer_t ans;join_argv(buf,sizeof(buf));idt3_rs_client_command(ENGINE,IDT3_CMD_GAMECOMMAND,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
 return CL_UiCall(UI_CONSOLE_COMMAND,cls.realtime,0);
}
void CL_Disconnect_f(void){cmd_disconnect();}
void CL_PlayCinematic_f(void){
 const char*arg=Cmd_Argv(1);const char*s=Cmd_Argv(2);int bits=CIN_system;
 if(clc.state==CA_CINEMATIC)SCR_StopCinematic();
 if((s&&s[0]=='1')||!Q_stricmp(arg,"demoend.roq")||!Q_stricmp(arg,"end.roq"))bits|=CIN_hold;
 if(s&&s[0]=='2')bits|=CIN_loop;
 S_StopAllSounds();
 {char buf[1024];idt3_cl_answer_t ans;Com_sprintf(buf,sizeof(buf),"%s\x1f" "0\x1f" "0\x1f" "640\x1f" "480\x1f%d",arg,bits);idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_PLAY,(const unsigned char*)buf,(int)strlen(buf),&ans);settle(&ans);}
}
void CL_StopRecord_f(void){cmd_stoprecord();}
void CL_Record_f(void){cmd_record();}
void CL_PlayDemo_f(void){cmd_demo();}
void CL_Connect_f(void){cmd_connect();}
void CL_Reconnect_f(void){cmd_reconnect();}
void CL_LocalServers_f(void){cmd_localservers();}
void CL_GlobalServers_f(void){cmd_globalservers();}
void CL_Rcon_f(void){cmd_rcon();}
void CL_Ping_f(void){cmd_ping();}
void CL_ServerStatus_f(void){cmd_serverstatus();}
void SCR_DrawCinematic(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_DRAW,(const unsigned char*)"-1",2,&ans);settle(&ans);}
void SCR_RunCinematic(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_RUN,(const unsigned char*)"-1",2,&ans);settle(&ans);}
void SCR_StopCinematic(void){idt3_cl_answer_t ans;idt3_rs_client_command(ENGINE,IDT3_CMD_CIN_STOP,(const unsigned char*)"-1",2,&ans);settle(&ans);S_StopAllSounds();}
