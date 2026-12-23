# Attempt 2026-12-23-claude-opus-8da7e0

- Branch: `attempt/2026-12-23-claude-opus-8da7e0`
- Baseline: `365136b819b0`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `3ce3c695-c05b-4ae5-b911-a16546baab96`
- Agent time: 694s
- Tokens: in 8, cache read 279,716, cache write 747, out 1,032
- Cost, imputed API-equivalent, not billed (subscription plans): $1.6959 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T06:15:34+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 7.658% static LOC proxy (ours 34022 + shim 8113 vs legacy 508100 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Client packet intake: whether a client's packet belongs to the current gamestate and which of its reliable commands run (header checks in SV_ExecuteClientMessage, SV_ClientCommand) answered by rust/server

Behavior: 4 server simulation host (order 7) / client message intake: ack sanity, gamestate generation (pre-map_restart, dropped gamestate resend, gamestate acknowledged), reliable command sequencing (already run, lost, run) and flood protection

The listed hot functions (huffman, COM_ParseExt, VM interpreter) are already retired, so cost does not discriminate; the server host (order 7) is the system in progress and should be completed toward its 7.1 cutover rather than opening a new system. This is the server's inbound decision layer that remains in C beside the already answered outbound side (pacing, snapshot message, configstrings, liveness). Boundary is narrow: integers and the last command string in, a verdict out; C keeps message reading and the actions (drop, resend gamestate, execute). Validation risk is moderate: a wrong verdict ignores moves or drops the client, which the netsched (loss/reorder/duplicates), lifecycle (map_restart, map change) and bot/ctf corpus sessions observe immediately. Executed-instruction cost is small.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A client (peer) whose packet acknowledges an impossible message or reliable command is ignored; a packet sent before it caught a map_restart is ignored; a client that lost its gamestate is sent it again; the first current packet ends the frozen server time sent after a gamestate; reliable commands (say, vote, follow, team, disconnect) run once each in order, a gap drops the client with 'Lost reliable commands', and on a dedicated server a second command within a second is run unheeded by the game.

**Which C structures were not carried over, and what replaced them?** The inline header tests on client_t fields (messageAcknowledge, reliableAcknowledge vs reliableSequence, serverId vs sv.serverId/restartedServerId, downloadName, strstr on lastClientCommandString, gamestateMessageNum, oldServerTime) are replaced by server::Packet::judge returning an Intake verdict enum; the lastClientCommand/nextReliableTime arithmetic and the flood test on com_cl_running/state/sv_floodProtect are replaced by server::Commands { last_run, quiet_until } with arrive() -> Arrival { Seen, Lost, Run { heeded } } and a Guard. C keeps message reading and the actions (drop, resend gamestate, execute, store the command string).

**Which quirks were kept, and which test covers each?** Lost-command count printed is gap+2 (a_gap_drops_the_client_and_reports_the_stock_count); an unheeded command still restarts the flood second (flood_protection_ignores_but_still_runs_and_restarts_the_second); flood protection spared on listen servers and for joining clients (flood_protection_spares_listen_servers_joining_clients_and_when_off); the command number advances only after the handler ran, so a gamestate sent in answer carries the previous number (commands_run_in_order_and_repeats_are_skipped); nextdl anywhere in the last command keeps a downloader reading on (a_downloading_client_reads_on_in_any_generation); pre-restart lateness wins over gamestate resend (a_lost_gamestate_goes_again_only_before_entering_and_once_passed); a negative message ack leaves the reliable ack untouched while an out-of-window reliable ack is reset to everything (a_negative_message_ack_is_illegible_before_anything_else, the_reliable_ack_must_sit_inside_the_window); the illegible-packet drop stays under #ifndef NDEBUG in C.

**Which C files left the product build?** None whole; the header checks of SV_ExecuteClientMessage and SV_ClientCommand's body in sv_client.c are compiled out under IDT3_C_INTAKE. Seams idt3_rs_sv_packet and idt3_rs_sv_command are removed by the 7.1 Server host cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 105.1 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 25.1 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 217.5 |
| checks | pass | 0 | 0.1 |
