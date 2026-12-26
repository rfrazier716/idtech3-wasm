/*
 * Generated shared type layout assertions. Do not edit by hand.
 * Field definitions: the C header named on each type, harvested
 * by harness/checks/qvm-traps/gen_trap_table.py. Registry and
 * pinned sizes: trap_signatures.json (shared_types section).
 * Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py
 */
/*
 * Proves the generated shared types match the real C headers:
 * size, alignment, and every field offset. Compile from the
 * repository root with:
 *   cc -std=c11 -Iengine/code
 *      -Iharness/checks/qvm-traps/generated
 *      harness/checks/qvm-traps/generated/shared_types_assert.c
 *      -o /tmp/shared_types_assert
 */
#include <stddef.h>

#include "qcommon/q_shared.h"
#include "game/g_public.h"
#include "cgame/cg_public.h"
#include "renderercommon/tr_types.h"
#include "shared_types.h"

_Static_assert(sizeof(qvm_trajectory_t) == sizeof(trajectory_t), "trajectory_t size");
_Static_assert(_Alignof(qvm_trajectory_t) == _Alignof(trajectory_t), "trajectory_t alignment");
_Static_assert(offsetof(qvm_trajectory_t, trType) == offsetof(trajectory_t, trType), "trajectory_t.trType offset");
_Static_assert(offsetof(qvm_trajectory_t, trTime) == offsetof(trajectory_t, trTime), "trajectory_t.trTime offset");
_Static_assert(offsetof(qvm_trajectory_t, trDuration) == offsetof(trajectory_t, trDuration), "trajectory_t.trDuration offset");
_Static_assert(offsetof(qvm_trajectory_t, trBase) == offsetof(trajectory_t, trBase), "trajectory_t.trBase offset");
_Static_assert(offsetof(qvm_trajectory_t, trDelta) == offsetof(trajectory_t, trDelta), "trajectory_t.trDelta offset");

_Static_assert(sizeof(qvm_cplane_t) == sizeof(cplane_t), "cplane_t size");
_Static_assert(_Alignof(qvm_cplane_t) == _Alignof(cplane_t), "cplane_t alignment");
_Static_assert(offsetof(qvm_cplane_t, normal) == offsetof(cplane_t, normal), "cplane_t.normal offset");
_Static_assert(offsetof(qvm_cplane_t, dist) == offsetof(cplane_t, dist), "cplane_t.dist offset");
_Static_assert(offsetof(qvm_cplane_t, type) == offsetof(cplane_t, type), "cplane_t.type offset");
_Static_assert(offsetof(qvm_cplane_t, signbits) == offsetof(cplane_t, signbits), "cplane_t.signbits offset");
_Static_assert(offsetof(qvm_cplane_t, pad) == offsetof(cplane_t, pad), "cplane_t.pad offset");

_Static_assert(sizeof(qvm_entityState_t) == sizeof(entityState_t), "entityState_t size");
_Static_assert(_Alignof(qvm_entityState_t) == _Alignof(entityState_t), "entityState_t alignment");
_Static_assert(offsetof(qvm_entityState_t, number) == offsetof(entityState_t, number), "entityState_t.number offset");
_Static_assert(offsetof(qvm_entityState_t, eType) == offsetof(entityState_t, eType), "entityState_t.eType offset");
_Static_assert(offsetof(qvm_entityState_t, eFlags) == offsetof(entityState_t, eFlags), "entityState_t.eFlags offset");
_Static_assert(offsetof(qvm_entityState_t, pos) == offsetof(entityState_t, pos), "entityState_t.pos offset");
_Static_assert(offsetof(qvm_entityState_t, apos) == offsetof(entityState_t, apos), "entityState_t.apos offset");
_Static_assert(offsetof(qvm_entityState_t, time) == offsetof(entityState_t, time), "entityState_t.time offset");
_Static_assert(offsetof(qvm_entityState_t, time2) == offsetof(entityState_t, time2), "entityState_t.time2 offset");
_Static_assert(offsetof(qvm_entityState_t, origin) == offsetof(entityState_t, origin), "entityState_t.origin offset");
_Static_assert(offsetof(qvm_entityState_t, origin2) == offsetof(entityState_t, origin2), "entityState_t.origin2 offset");
_Static_assert(offsetof(qvm_entityState_t, angles) == offsetof(entityState_t, angles), "entityState_t.angles offset");
_Static_assert(offsetof(qvm_entityState_t, angles2) == offsetof(entityState_t, angles2), "entityState_t.angles2 offset");
_Static_assert(offsetof(qvm_entityState_t, otherEntityNum) == offsetof(entityState_t, otherEntityNum), "entityState_t.otherEntityNum offset");
_Static_assert(offsetof(qvm_entityState_t, otherEntityNum2) == offsetof(entityState_t, otherEntityNum2), "entityState_t.otherEntityNum2 offset");
_Static_assert(offsetof(qvm_entityState_t, groundEntityNum) == offsetof(entityState_t, groundEntityNum), "entityState_t.groundEntityNum offset");
_Static_assert(offsetof(qvm_entityState_t, constantLight) == offsetof(entityState_t, constantLight), "entityState_t.constantLight offset");
_Static_assert(offsetof(qvm_entityState_t, loopSound) == offsetof(entityState_t, loopSound), "entityState_t.loopSound offset");
_Static_assert(offsetof(qvm_entityState_t, modelindex) == offsetof(entityState_t, modelindex), "entityState_t.modelindex offset");
_Static_assert(offsetof(qvm_entityState_t, modelindex2) == offsetof(entityState_t, modelindex2), "entityState_t.modelindex2 offset");
_Static_assert(offsetof(qvm_entityState_t, clientNum) == offsetof(entityState_t, clientNum), "entityState_t.clientNum offset");
_Static_assert(offsetof(qvm_entityState_t, frame) == offsetof(entityState_t, frame), "entityState_t.frame offset");
_Static_assert(offsetof(qvm_entityState_t, solid) == offsetof(entityState_t, solid), "entityState_t.solid offset");
_Static_assert(offsetof(qvm_entityState_t, event) == offsetof(entityState_t, event), "entityState_t.event offset");
_Static_assert(offsetof(qvm_entityState_t, eventParm) == offsetof(entityState_t, eventParm), "entityState_t.eventParm offset");
_Static_assert(offsetof(qvm_entityState_t, powerups) == offsetof(entityState_t, powerups), "entityState_t.powerups offset");
_Static_assert(offsetof(qvm_entityState_t, weapon) == offsetof(entityState_t, weapon), "entityState_t.weapon offset");
_Static_assert(offsetof(qvm_entityState_t, legsAnim) == offsetof(entityState_t, legsAnim), "entityState_t.legsAnim offset");
_Static_assert(offsetof(qvm_entityState_t, torsoAnim) == offsetof(entityState_t, torsoAnim), "entityState_t.torsoAnim offset");
_Static_assert(offsetof(qvm_entityState_t, generic1) == offsetof(entityState_t, generic1), "entityState_t.generic1 offset");

_Static_assert(sizeof(qvm_playerState_t) == sizeof(playerState_t), "playerState_t size");
_Static_assert(_Alignof(qvm_playerState_t) == _Alignof(playerState_t), "playerState_t alignment");
_Static_assert(offsetof(qvm_playerState_t, commandTime) == offsetof(playerState_t, commandTime), "playerState_t.commandTime offset");
_Static_assert(offsetof(qvm_playerState_t, pm_type) == offsetof(playerState_t, pm_type), "playerState_t.pm_type offset");
_Static_assert(offsetof(qvm_playerState_t, bobCycle) == offsetof(playerState_t, bobCycle), "playerState_t.bobCycle offset");
_Static_assert(offsetof(qvm_playerState_t, pm_flags) == offsetof(playerState_t, pm_flags), "playerState_t.pm_flags offset");
_Static_assert(offsetof(qvm_playerState_t, pm_time) == offsetof(playerState_t, pm_time), "playerState_t.pm_time offset");
_Static_assert(offsetof(qvm_playerState_t, origin) == offsetof(playerState_t, origin), "playerState_t.origin offset");
_Static_assert(offsetof(qvm_playerState_t, velocity) == offsetof(playerState_t, velocity), "playerState_t.velocity offset");
_Static_assert(offsetof(qvm_playerState_t, weaponTime) == offsetof(playerState_t, weaponTime), "playerState_t.weaponTime offset");
_Static_assert(offsetof(qvm_playerState_t, gravity) == offsetof(playerState_t, gravity), "playerState_t.gravity offset");
_Static_assert(offsetof(qvm_playerState_t, speed) == offsetof(playerState_t, speed), "playerState_t.speed offset");
_Static_assert(offsetof(qvm_playerState_t, delta_angles) == offsetof(playerState_t, delta_angles), "playerState_t.delta_angles offset");
_Static_assert(offsetof(qvm_playerState_t, groundEntityNum) == offsetof(playerState_t, groundEntityNum), "playerState_t.groundEntityNum offset");
_Static_assert(offsetof(qvm_playerState_t, legsTimer) == offsetof(playerState_t, legsTimer), "playerState_t.legsTimer offset");
_Static_assert(offsetof(qvm_playerState_t, legsAnim) == offsetof(playerState_t, legsAnim), "playerState_t.legsAnim offset");
_Static_assert(offsetof(qvm_playerState_t, torsoTimer) == offsetof(playerState_t, torsoTimer), "playerState_t.torsoTimer offset");
_Static_assert(offsetof(qvm_playerState_t, torsoAnim) == offsetof(playerState_t, torsoAnim), "playerState_t.torsoAnim offset");
_Static_assert(offsetof(qvm_playerState_t, movementDir) == offsetof(playerState_t, movementDir), "playerState_t.movementDir offset");
_Static_assert(offsetof(qvm_playerState_t, grapplePoint) == offsetof(playerState_t, grapplePoint), "playerState_t.grapplePoint offset");
_Static_assert(offsetof(qvm_playerState_t, eFlags) == offsetof(playerState_t, eFlags), "playerState_t.eFlags offset");
_Static_assert(offsetof(qvm_playerState_t, eventSequence) == offsetof(playerState_t, eventSequence), "playerState_t.eventSequence offset");
_Static_assert(offsetof(qvm_playerState_t, events) == offsetof(playerState_t, events), "playerState_t.events offset");
_Static_assert(offsetof(qvm_playerState_t, eventParms) == offsetof(playerState_t, eventParms), "playerState_t.eventParms offset");
_Static_assert(offsetof(qvm_playerState_t, externalEvent) == offsetof(playerState_t, externalEvent), "playerState_t.externalEvent offset");
_Static_assert(offsetof(qvm_playerState_t, externalEventParm) == offsetof(playerState_t, externalEventParm), "playerState_t.externalEventParm offset");
_Static_assert(offsetof(qvm_playerState_t, externalEventTime) == offsetof(playerState_t, externalEventTime), "playerState_t.externalEventTime offset");
_Static_assert(offsetof(qvm_playerState_t, clientNum) == offsetof(playerState_t, clientNum), "playerState_t.clientNum offset");
_Static_assert(offsetof(qvm_playerState_t, weapon) == offsetof(playerState_t, weapon), "playerState_t.weapon offset");
_Static_assert(offsetof(qvm_playerState_t, weaponstate) == offsetof(playerState_t, weaponstate), "playerState_t.weaponstate offset");
_Static_assert(offsetof(qvm_playerState_t, viewangles) == offsetof(playerState_t, viewangles), "playerState_t.viewangles offset");
_Static_assert(offsetof(qvm_playerState_t, viewheight) == offsetof(playerState_t, viewheight), "playerState_t.viewheight offset");
_Static_assert(offsetof(qvm_playerState_t, damageEvent) == offsetof(playerState_t, damageEvent), "playerState_t.damageEvent offset");
_Static_assert(offsetof(qvm_playerState_t, damageYaw) == offsetof(playerState_t, damageYaw), "playerState_t.damageYaw offset");
_Static_assert(offsetof(qvm_playerState_t, damagePitch) == offsetof(playerState_t, damagePitch), "playerState_t.damagePitch offset");
_Static_assert(offsetof(qvm_playerState_t, damageCount) == offsetof(playerState_t, damageCount), "playerState_t.damageCount offset");
_Static_assert(offsetof(qvm_playerState_t, stats) == offsetof(playerState_t, stats), "playerState_t.stats offset");
_Static_assert(offsetof(qvm_playerState_t, persistant) == offsetof(playerState_t, persistant), "playerState_t.persistant offset");
_Static_assert(offsetof(qvm_playerState_t, powerups) == offsetof(playerState_t, powerups), "playerState_t.powerups offset");
_Static_assert(offsetof(qvm_playerState_t, ammo) == offsetof(playerState_t, ammo), "playerState_t.ammo offset");
_Static_assert(offsetof(qvm_playerState_t, generic1) == offsetof(playerState_t, generic1), "playerState_t.generic1 offset");
_Static_assert(offsetof(qvm_playerState_t, loopSound) == offsetof(playerState_t, loopSound), "playerState_t.loopSound offset");
_Static_assert(offsetof(qvm_playerState_t, jumppad_ent) == offsetof(playerState_t, jumppad_ent), "playerState_t.jumppad_ent offset");
_Static_assert(offsetof(qvm_playerState_t, ping) == offsetof(playerState_t, ping), "playerState_t.ping offset");
_Static_assert(offsetof(qvm_playerState_t, pmove_framecount) == offsetof(playerState_t, pmove_framecount), "playerState_t.pmove_framecount offset");
_Static_assert(offsetof(qvm_playerState_t, jumppad_frame) == offsetof(playerState_t, jumppad_frame), "playerState_t.jumppad_frame offset");
_Static_assert(offsetof(qvm_playerState_t, entityEventSequence) == offsetof(playerState_t, entityEventSequence), "playerState_t.entityEventSequence offset");

_Static_assert(sizeof(qvm_usercmd_t) == sizeof(usercmd_t), "usercmd_t size");
_Static_assert(_Alignof(qvm_usercmd_t) == _Alignof(usercmd_t), "usercmd_t alignment");
_Static_assert(offsetof(qvm_usercmd_t, serverTime) == offsetof(usercmd_t, serverTime), "usercmd_t.serverTime offset");
_Static_assert(offsetof(qvm_usercmd_t, angles) == offsetof(usercmd_t, angles), "usercmd_t.angles offset");
_Static_assert(offsetof(qvm_usercmd_t, buttons) == offsetof(usercmd_t, buttons), "usercmd_t.buttons offset");
_Static_assert(offsetof(qvm_usercmd_t, weapon) == offsetof(usercmd_t, weapon), "usercmd_t.weapon offset");
_Static_assert(offsetof(qvm_usercmd_t, forwardmove) == offsetof(usercmd_t, forwardmove), "usercmd_t.forwardmove offset");
_Static_assert(offsetof(qvm_usercmd_t, rightmove) == offsetof(usercmd_t, rightmove), "usercmd_t.rightmove offset");
_Static_assert(offsetof(qvm_usercmd_t, upmove) == offsetof(usercmd_t, upmove), "usercmd_t.upmove offset");

_Static_assert(sizeof(qvm_trace_t) == sizeof(trace_t), "trace_t size");
_Static_assert(_Alignof(qvm_trace_t) == _Alignof(trace_t), "trace_t alignment");
_Static_assert(offsetof(qvm_trace_t, allsolid) == offsetof(trace_t, allsolid), "trace_t.allsolid offset");
_Static_assert(offsetof(qvm_trace_t, startsolid) == offsetof(trace_t, startsolid), "trace_t.startsolid offset");
_Static_assert(offsetof(qvm_trace_t, fraction) == offsetof(trace_t, fraction), "trace_t.fraction offset");
_Static_assert(offsetof(qvm_trace_t, endpos) == offsetof(trace_t, endpos), "trace_t.endpos offset");
_Static_assert(offsetof(qvm_trace_t, plane) == offsetof(trace_t, plane), "trace_t.plane offset");
_Static_assert(offsetof(qvm_trace_t, surfaceFlags) == offsetof(trace_t, surfaceFlags), "trace_t.surfaceFlags offset");
_Static_assert(offsetof(qvm_trace_t, contents) == offsetof(trace_t, contents), "trace_t.contents offset");
_Static_assert(offsetof(qvm_trace_t, entityNum) == offsetof(trace_t, entityNum), "trace_t.entityNum offset");

_Static_assert(sizeof(qvm_vmCvar_t) == sizeof(vmCvar_t), "vmCvar_t size");
_Static_assert(_Alignof(qvm_vmCvar_t) == _Alignof(vmCvar_t), "vmCvar_t alignment");
_Static_assert(offsetof(qvm_vmCvar_t, handle) == offsetof(vmCvar_t, handle), "vmCvar_t.handle offset");
_Static_assert(offsetof(qvm_vmCvar_t, modificationCount) == offsetof(vmCvar_t, modificationCount), "vmCvar_t.modificationCount offset");
_Static_assert(offsetof(qvm_vmCvar_t, value) == offsetof(vmCvar_t, value), "vmCvar_t.value offset");
_Static_assert(offsetof(qvm_vmCvar_t, integer) == offsetof(vmCvar_t, integer), "vmCvar_t.integer offset");
_Static_assert(offsetof(qvm_vmCvar_t, string) == offsetof(vmCvar_t, string), "vmCvar_t.string offset");

_Static_assert(sizeof(qvm_gameState_t) == sizeof(gameState_t), "gameState_t size");
_Static_assert(_Alignof(qvm_gameState_t) == _Alignof(gameState_t), "gameState_t alignment");
_Static_assert(offsetof(qvm_gameState_t, stringOffsets) == offsetof(gameState_t, stringOffsets), "gameState_t.stringOffsets offset");
_Static_assert(offsetof(qvm_gameState_t, stringData) == offsetof(gameState_t, stringData), "gameState_t.stringData offset");
_Static_assert(offsetof(qvm_gameState_t, dataCount) == offsetof(gameState_t, dataCount), "gameState_t.dataCount offset");

_Static_assert(sizeof(qvm_pc_token_t) == sizeof(pc_token_t), "pc_token_t size");
_Static_assert(_Alignof(qvm_pc_token_t) == _Alignof(pc_token_t), "pc_token_t alignment");
_Static_assert(offsetof(qvm_pc_token_t, type) == offsetof(pc_token_t, type), "pc_token_t.type offset");
_Static_assert(offsetof(qvm_pc_token_t, subtype) == offsetof(pc_token_t, subtype), "pc_token_t.subtype offset");
_Static_assert(offsetof(qvm_pc_token_t, intvalue) == offsetof(pc_token_t, intvalue), "pc_token_t.intvalue offset");
_Static_assert(offsetof(qvm_pc_token_t, floatvalue) == offsetof(pc_token_t, floatvalue), "pc_token_t.floatvalue offset");
_Static_assert(offsetof(qvm_pc_token_t, string) == offsetof(pc_token_t, string), "pc_token_t.string offset");

_Static_assert(sizeof(qvm_entityShared_t) == sizeof(entityShared_t), "entityShared_t size");
_Static_assert(_Alignof(qvm_entityShared_t) == _Alignof(entityShared_t), "entityShared_t alignment");
_Static_assert(offsetof(qvm_entityShared_t, unused) == offsetof(entityShared_t, unused), "entityShared_t.unused offset");
_Static_assert(offsetof(qvm_entityShared_t, linked) == offsetof(entityShared_t, linked), "entityShared_t.linked offset");
_Static_assert(offsetof(qvm_entityShared_t, linkcount) == offsetof(entityShared_t, linkcount), "entityShared_t.linkcount offset");
_Static_assert(offsetof(qvm_entityShared_t, svFlags) == offsetof(entityShared_t, svFlags), "entityShared_t.svFlags offset");
_Static_assert(offsetof(qvm_entityShared_t, singleClient) == offsetof(entityShared_t, singleClient), "entityShared_t.singleClient offset");
_Static_assert(offsetof(qvm_entityShared_t, bmodel) == offsetof(entityShared_t, bmodel), "entityShared_t.bmodel offset");
_Static_assert(offsetof(qvm_entityShared_t, mins) == offsetof(entityShared_t, mins), "entityShared_t.mins offset");
_Static_assert(offsetof(qvm_entityShared_t, maxs) == offsetof(entityShared_t, maxs), "entityShared_t.maxs offset");
_Static_assert(offsetof(qvm_entityShared_t, contents) == offsetof(entityShared_t, contents), "entityShared_t.contents offset");
_Static_assert(offsetof(qvm_entityShared_t, absmin) == offsetof(entityShared_t, absmin), "entityShared_t.absmin offset");
_Static_assert(offsetof(qvm_entityShared_t, absmax) == offsetof(entityShared_t, absmax), "entityShared_t.absmax offset");
_Static_assert(offsetof(qvm_entityShared_t, currentOrigin) == offsetof(entityShared_t, currentOrigin), "entityShared_t.currentOrigin offset");
_Static_assert(offsetof(qvm_entityShared_t, currentAngles) == offsetof(entityShared_t, currentAngles), "entityShared_t.currentAngles offset");
_Static_assert(offsetof(qvm_entityShared_t, ownerNum) == offsetof(entityShared_t, ownerNum), "entityShared_t.ownerNum offset");

_Static_assert(sizeof(qvm_sharedEntity_t) == sizeof(sharedEntity_t), "sharedEntity_t size");
_Static_assert(_Alignof(qvm_sharedEntity_t) == _Alignof(sharedEntity_t), "sharedEntity_t alignment");
_Static_assert(offsetof(qvm_sharedEntity_t, s) == offsetof(sharedEntity_t, s), "sharedEntity_t.s offset");
_Static_assert(offsetof(qvm_sharedEntity_t, r) == offsetof(sharedEntity_t, r), "sharedEntity_t.r offset");

_Static_assert(sizeof(qvm_snapshot_t) == sizeof(snapshot_t), "snapshot_t size");
_Static_assert(_Alignof(qvm_snapshot_t) == _Alignof(snapshot_t), "snapshot_t alignment");
_Static_assert(offsetof(qvm_snapshot_t, snapFlags) == offsetof(snapshot_t, snapFlags), "snapshot_t.snapFlags offset");
_Static_assert(offsetof(qvm_snapshot_t, ping) == offsetof(snapshot_t, ping), "snapshot_t.ping offset");
_Static_assert(offsetof(qvm_snapshot_t, serverTime) == offsetof(snapshot_t, serverTime), "snapshot_t.serverTime offset");
_Static_assert(offsetof(qvm_snapshot_t, areamask) == offsetof(snapshot_t, areamask), "snapshot_t.areamask offset");
_Static_assert(offsetof(qvm_snapshot_t, ps) == offsetof(snapshot_t, ps), "snapshot_t.ps offset");
_Static_assert(offsetof(qvm_snapshot_t, numEntities) == offsetof(snapshot_t, numEntities), "snapshot_t.numEntities offset");
_Static_assert(offsetof(qvm_snapshot_t, entities) == offsetof(snapshot_t, entities), "snapshot_t.entities offset");
_Static_assert(offsetof(qvm_snapshot_t, numServerCommands) == offsetof(snapshot_t, numServerCommands), "snapshot_t.numServerCommands offset");
_Static_assert(offsetof(qvm_snapshot_t, serverCommandSequence) == offsetof(snapshot_t, serverCommandSequence), "snapshot_t.serverCommandSequence offset");

_Static_assert(sizeof(qvm_glconfig_t) == sizeof(glconfig_t), "glconfig_t size");
_Static_assert(_Alignof(qvm_glconfig_t) == _Alignof(glconfig_t), "glconfig_t alignment");
_Static_assert(offsetof(qvm_glconfig_t, renderer_string) == offsetof(glconfig_t, renderer_string), "glconfig_t.renderer_string offset");
_Static_assert(offsetof(qvm_glconfig_t, vendor_string) == offsetof(glconfig_t, vendor_string), "glconfig_t.vendor_string offset");
_Static_assert(offsetof(qvm_glconfig_t, version_string) == offsetof(glconfig_t, version_string), "glconfig_t.version_string offset");
_Static_assert(offsetof(qvm_glconfig_t, extensions_string) == offsetof(glconfig_t, extensions_string), "glconfig_t.extensions_string offset");
_Static_assert(offsetof(qvm_glconfig_t, maxTextureSize) == offsetof(glconfig_t, maxTextureSize), "glconfig_t.maxTextureSize offset");
_Static_assert(offsetof(qvm_glconfig_t, numTextureUnits) == offsetof(glconfig_t, numTextureUnits), "glconfig_t.numTextureUnits offset");
_Static_assert(offsetof(qvm_glconfig_t, colorBits) == offsetof(glconfig_t, colorBits), "glconfig_t.colorBits offset");
_Static_assert(offsetof(qvm_glconfig_t, depthBits) == offsetof(glconfig_t, depthBits), "glconfig_t.depthBits offset");
_Static_assert(offsetof(qvm_glconfig_t, stencilBits) == offsetof(glconfig_t, stencilBits), "glconfig_t.stencilBits offset");
_Static_assert(offsetof(qvm_glconfig_t, driverType) == offsetof(glconfig_t, driverType), "glconfig_t.driverType offset");
_Static_assert(offsetof(qvm_glconfig_t, hardwareType) == offsetof(glconfig_t, hardwareType), "glconfig_t.hardwareType offset");
_Static_assert(offsetof(qvm_glconfig_t, deviceSupportsGamma) == offsetof(glconfig_t, deviceSupportsGamma), "glconfig_t.deviceSupportsGamma offset");
_Static_assert(offsetof(qvm_glconfig_t, textureCompression) == offsetof(glconfig_t, textureCompression), "glconfig_t.textureCompression offset");
_Static_assert(offsetof(qvm_glconfig_t, textureEnvAddAvailable) == offsetof(glconfig_t, textureEnvAddAvailable), "glconfig_t.textureEnvAddAvailable offset");
_Static_assert(offsetof(qvm_glconfig_t, vidWidth) == offsetof(glconfig_t, vidWidth), "glconfig_t.vidWidth offset");
_Static_assert(offsetof(qvm_glconfig_t, vidHeight) == offsetof(glconfig_t, vidHeight), "glconfig_t.vidHeight offset");
_Static_assert(offsetof(qvm_glconfig_t, windowAspect) == offsetof(glconfig_t, windowAspect), "glconfig_t.windowAspect offset");
_Static_assert(offsetof(qvm_glconfig_t, displayFrequency) == offsetof(glconfig_t, displayFrequency), "glconfig_t.displayFrequency offset");
_Static_assert(offsetof(qvm_glconfig_t, isFullscreen) == offsetof(glconfig_t, isFullscreen), "glconfig_t.isFullscreen offset");
_Static_assert(offsetof(qvm_glconfig_t, stereoEnabled) == offsetof(glconfig_t, stereoEnabled), "glconfig_t.stereoEnabled offset");
_Static_assert(offsetof(qvm_glconfig_t, smpActive) == offsetof(glconfig_t, smpActive), "glconfig_t.smpActive offset");

_Static_assert(sizeof(qvm_refEntity_t) == sizeof(refEntity_t), "refEntity_t size");
_Static_assert(_Alignof(qvm_refEntity_t) == _Alignof(refEntity_t), "refEntity_t alignment");
_Static_assert(offsetof(qvm_refEntity_t, reType) == offsetof(refEntity_t, reType), "refEntity_t.reType offset");
_Static_assert(offsetof(qvm_refEntity_t, renderfx) == offsetof(refEntity_t, renderfx), "refEntity_t.renderfx offset");
_Static_assert(offsetof(qvm_refEntity_t, hModel) == offsetof(refEntity_t, hModel), "refEntity_t.hModel offset");
_Static_assert(offsetof(qvm_refEntity_t, lightingOrigin) == offsetof(refEntity_t, lightingOrigin), "refEntity_t.lightingOrigin offset");
_Static_assert(offsetof(qvm_refEntity_t, shadowPlane) == offsetof(refEntity_t, shadowPlane), "refEntity_t.shadowPlane offset");
_Static_assert(offsetof(qvm_refEntity_t, axis) == offsetof(refEntity_t, axis), "refEntity_t.axis offset");
_Static_assert(offsetof(qvm_refEntity_t, nonNormalizedAxes) == offsetof(refEntity_t, nonNormalizedAxes), "refEntity_t.nonNormalizedAxes offset");
_Static_assert(offsetof(qvm_refEntity_t, origin) == offsetof(refEntity_t, origin), "refEntity_t.origin offset");
_Static_assert(offsetof(qvm_refEntity_t, frame) == offsetof(refEntity_t, frame), "refEntity_t.frame offset");
_Static_assert(offsetof(qvm_refEntity_t, oldorigin) == offsetof(refEntity_t, oldorigin), "refEntity_t.oldorigin offset");
_Static_assert(offsetof(qvm_refEntity_t, oldframe) == offsetof(refEntity_t, oldframe), "refEntity_t.oldframe offset");
_Static_assert(offsetof(qvm_refEntity_t, backlerp) == offsetof(refEntity_t, backlerp), "refEntity_t.backlerp offset");
_Static_assert(offsetof(qvm_refEntity_t, skinNum) == offsetof(refEntity_t, skinNum), "refEntity_t.skinNum offset");
_Static_assert(offsetof(qvm_refEntity_t, customSkin) == offsetof(refEntity_t, customSkin), "refEntity_t.customSkin offset");
_Static_assert(offsetof(qvm_refEntity_t, customShader) == offsetof(refEntity_t, customShader), "refEntity_t.customShader offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderRGBA) == offsetof(refEntity_t, shaderRGBA), "refEntity_t.shaderRGBA offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderTexCoord) == offsetof(refEntity_t, shaderTexCoord), "refEntity_t.shaderTexCoord offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderTime) == offsetof(refEntity_t, shaderTime), "refEntity_t.shaderTime offset");
_Static_assert(offsetof(qvm_refEntity_t, radius) == offsetof(refEntity_t, radius), "refEntity_t.radius offset");
_Static_assert(offsetof(qvm_refEntity_t, rotation) == offsetof(refEntity_t, rotation), "refEntity_t.rotation offset");

_Static_assert(sizeof(qvm_refdef_t) == sizeof(refdef_t), "refdef_t size");
_Static_assert(_Alignof(qvm_refdef_t) == _Alignof(refdef_t), "refdef_t alignment");
_Static_assert(offsetof(qvm_refdef_t, x) == offsetof(refdef_t, x), "refdef_t.x offset");
_Static_assert(offsetof(qvm_refdef_t, y) == offsetof(refdef_t, y), "refdef_t.y offset");
_Static_assert(offsetof(qvm_refdef_t, width) == offsetof(refdef_t, width), "refdef_t.width offset");
_Static_assert(offsetof(qvm_refdef_t, height) == offsetof(refdef_t, height), "refdef_t.height offset");
_Static_assert(offsetof(qvm_refdef_t, fov_x) == offsetof(refdef_t, fov_x), "refdef_t.fov_x offset");
_Static_assert(offsetof(qvm_refdef_t, fov_y) == offsetof(refdef_t, fov_y), "refdef_t.fov_y offset");
_Static_assert(offsetof(qvm_refdef_t, vieworg) == offsetof(refdef_t, vieworg), "refdef_t.vieworg offset");
_Static_assert(offsetof(qvm_refdef_t, viewaxis) == offsetof(refdef_t, viewaxis), "refdef_t.viewaxis offset");
_Static_assert(offsetof(qvm_refdef_t, time) == offsetof(refdef_t, time), "refdef_t.time offset");
_Static_assert(offsetof(qvm_refdef_t, rdflags) == offsetof(refdef_t, rdflags), "refdef_t.rdflags offset");
_Static_assert(offsetof(qvm_refdef_t, areamask) == offsetof(refdef_t, areamask), "refdef_t.areamask offset");
_Static_assert(offsetof(qvm_refdef_t, text) == offsetof(refdef_t, text), "refdef_t.text offset");

int main(void) { return 0; }
