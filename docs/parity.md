# Parity checklist (E1)

This file compares ModbusXRS (this branch, called ModbusX-rs when these runs were made; most rows run at `103f3cb`, and C2 and U9 again at `0939b5e`, which includes the popover fix `2df3c97`) with the Electron ModbusX 2.3.0
(`main@7939a1a`). Each row is one behaviour, and the result comes from running the Rust app.

- **F-xx**: one row per Features section of the `main@7939a1a` README.
- **N-xx**: one row per Usage Notes bullet in that README.
- **M-xx**: the twelve debugger behaviours in Phase 3 of the plan.
- **C/U/P rows**: acceptance items (plan, section 6) that the README does not cover.

The B1–B4 and E2 rows (release pipeline, benchmarks) are covered elsewhere.

## How the runs were made

- **Rust app**: built with `cargo build -p modbusx-rs --features driver` (the package is now
  `modbusxrs`) and driven by gpui-kit 1.1.0's driver (`GPUI_KIT_DRIVER=stdin`, window 1280×800 unless stated).
  - All parity runs used this **debug + driver** build. Timing figures (C2, the 200 ms floor in
    D-09, poll spacing in F-02) were not re-checked on a release build; E2 measures the release
    builds.
  - Every run used a scratch config through `MODBUSX_CONFIG`, and each script checked the
    Mode value before pressing Connect.
  - Driver runs are named `s1`…`s19` and `c5*`. Their screenshots stay outside the repo, except
    the four in [`docs/parity/`](parity/).
- **sim**: `node scripts/modbus-sim.js <port>` from the `main` checkout. It answers on
  127.0.0.1:5512 (and on 5513/5514 for the change-device and lost-link runs), units 1 and 0,
  with 200 holding registers and FC 3/4/6/16. All the writes in this checklist went to it.
- **COM5**: the real device (115200 8N1, slave 1). Only these requests were sent to it:
  - reads;
  - writes to the unmapped address 0x9000 (36864): one FC 0x06, one FC 0x10 and one custom
    FC 0x6A, from the Rust app;
  - from a separate pyserial probe (Finding 1): FC 0x03, FC 0x06 and FC 0x10 to 0x9000, and
    FC 0x06 to the unmapped 0x7FFF (value 0 each time).

  Nothing was broadcast on COM5, and no mapped address was written.
- **test**: a unit or integration test in this repo. `cargo test --workspace` passes:
  41 (`modbus-core`) + 2 (`tcp_loopback`) + 78 (`modbusxrs`, called `modbusx-rs` at the time).
- **Electron reference**: the README at `main@7939a1a` and the renderer source at that commit
  (`src/renderer/src/...`, cited by file:line). The installed Electron app was not run.

Result values: **pass**, **mismatch** (behaviour differs), **mismatch (accepted)** (a deviation
already accepted in a phase review; see [Accepted deviations](#accepted-deviations)), and
**n.a.** (not testable here; the reason is given).

## README features

| Item | Method | Steps | Electron reference result | Rust result | Evidence |
|---|---|---|---|---|---|
| F-01 Connections | sim, COM5, manual | RTU: set baud 250000, 31250, then `0` and `abc`; open the Framing popover. TCP: connect to sim. Kill the sim while connected with Auto on. | Any positive baud accepted. 8N1 popover. A dropped link shows "Connection lost" with the reason, and auto-read stops (`ModbusDebugger.tsx:549-551`). | pass | `s8`/`s9`: 250000 and 31250 applied; `0` and `abc` left 31250 in place; popover has Data bits 8/7, Parity None/Even/Odd, Stop bits 1/2. `s6`: status "Connection lost", log `Connection lost: An existing connection was forcibly closed by the remote host. (os error 10054)`, Auto button disabled ([connection-lost.png](parity/connection-lost.png)). |
| F-02 Reading | sim | FC3 addr 0 count 10, Exec; switch through the 7 formats; Auto at 1000 ms and at 50 ms. | FC 1–4, once or auto (default 1000, min 50 ms). 7 formats; unread cells `--`; header "Read 0x03 @ HH:MM:SS.mmm". | pass | `s1`: values 16706, 17809, … (the sim's test pattern), header `Read 0x03 @ 22:16:42.036`. `s4`: BIN/HEX/FLOAT/ASCII screenshots. `s5`: "Auto-read every 50 ms", polls about 60 ms apart in the log. |
| F-03 Writing | sim | Read FC3, switch to 0x10. Edit cells 1, 2 and 5, then Exec. | Only edited cells are written, one request per contiguous run. The status counts pending edits. A standard write is read back once. | pass | `s3`: sim log `FC16 addr=0x1 qty=2`, `FC16 addr=0x5 qty=1`, then `FC3 addr=0x0 qty=10`. Log `Write OK to 1–2, 5`. In this run the status line kept showing the earlier `Write failed: No edited cells to write` while the edits were pending: an operation error takes precedence over the pending count, as in Electron (`CommandBar.tsx:140-168`). The pending count itself was seen in a different run, `c5dry` (offline, FC 0x06, one edited cell): `1 edited cell pending`. [write-runs-readback.png](parity/write-runs-readback.png) |
| F-04 Custom function codes | sim, COM5 | Custom 0x6A Read on sim; custom 0x6A Write to 0x9000 on COM5. | Explicit Read/Write beside the field. Exception replies decoded in the status line and log. | pass | `s10`: status `Read failed: Modbus exception 1 (Illegal function) for function code 0x6A`, red log row. `c5`: `RX EA 02 EE A1`, `Modbus exception 2 (Illegal data address) for function code 0x6A`. |
| F-05 RTU broadcast | manual (offline), test | RTU, slave 0, FC 0x10 (not connected). Broadcast sending: `broadcast_is_sent_without_waiting_for_a_reply`, `m5_*`. | Exec reads "Exec · Broadcast", is disabled until "Confirm broadcast" is ticked, and the status explains the broadcast. | pass | `s8-08`: `Exec · Broadcast` disabled, unchecked `Confirm broadcast` checkbox, status "Broadcast write: slave ID 0 reaches every device on the RTU bus and none replies". Wire behaviour is covered by tests only, since broadcasting on COM5 is not allowed. |
| F-06 Traffic log | sim, test | Expand the log, toggle SYS/TX/RX, raise an exception, Clear. The 1000-row cap is checked by a unit test. | Millisecond timestamps, error rows in red, SYS/TX/RX filters, copy, clear, newest 1000 rows (`modbus-config.ts:5`). | pass | `s1`/`s10`: `HH:MM:SS.mmm` stamps; error rows red; TX+RX off leaves only SYS rows; Clear empties the list. Tests `m12_log_keeps_the_newest_1000_rows`, `splice_plan_follows_a_capped_log`, `copy_is_tab_separated_with_the_detail_only_when_present`. Log copy read back from the OS clipboard (`clip-log`, 2026-12-22): one row per entry, `HH:MM:SS.mmm<TAB>SYS|TX|RX<TAB>text`, e.g. `SYS<TAB>Connected (Timeout: 1000ms)` and `RX<TAB>00 01 00 00 00 17 01 03 14 41 42 …`. |
| F-07 Themes and settings | manual, sim | Settings: Dark, interval 500, base 1 (keyboard only, 900×670). Theme System, OS appearance light → dark. Relaunch with the saved config. Enter out-of-range values. | Light/Dark/System. Base, interval and the last connection/request restored on launch. Limits: slave 0–255, FC 1–127, address 0–65535, count fits one frame. | pass | `s13`: saved config has `"theme":"dark"`, `"addrBase":1`, `"autoReadInterval":500`; log `Address base changed: Address 0 now means wire -1`. `s17`: window background goes from (255,255,255) to (10,10,10) when the OS appearance turns dark. `s9`: relaunch restores RTU, 31250, custom 0x2B. Limits: N-09 and C7 rows. |
| F-08 One codebase for Windows/macOS/Linux | n.a. | — | Builds for all three. | n.a. | Release pipeline (B2/B3) is owned by the release worker; only Windows was run here. |

## README usage notes

| Item | Method | Steps | Electron reference result | Rust result | Evidence |
|---|---|---|---|---|---|
| N-01 No retries | sim, COM5 | Every Exec in the runs above; FC 0x06 to 0x9000 on COM5 (the device stays silent there). | One request per Exec; the failure is shown as it happened. | pass | `c5`: one `TX 01 06 90 00 00 00 A4 CA`, then `Timed out after 1000ms waiting for function code 0x6 reply`, with no second TX. Test `exception_reply_and_no_retry_on_timeout`. |
| N-02 "No edited cells to write" | sim | FC 0x10, Exec with no edits. | Refused with that text (`ModbusDebugger.tsx:704`). | pass | `s3`: status `Write failed: No edited cells to write`; log `Write Error  No edited cells to write`; nothing sent (sim log). |
| N-03 `--` and clearing rules | sim | Read, edit a cell, then: 0x10→0x04; change Port offline; connect to the new port; change slave offline; change count 5→10. | Clear + "Discarded N pending edits" on slave, address-table or device change. Offline field changes keep the grid. The range overlap is kept. | pass | `s4-07`: grid `--`, log `Discarded 1 pending edits`. `s4-08`: Port 5513 offline, grid kept. `s4-09`: after connecting to :5513, grid cleared. `s4-10`: slave 2 clears. `s4-06`: count 10 keeps cells 0–4 and shows `--` for 5–9. |
| N-04 Read-only during auto-read | sim | Auto at 50 ms, click a cell. | No cell editor opens. | pass | `s5`: after the click, `find role:textinput` lists only the 6 form inputs. Test `m11_grid_is_read_only_during_auto_read`. |
| N-05 Auto vs write codes; skipped ticks | sim, test | Auto running, switch to 0x10, press Stop. | Auto is disabled for write codes but still works as Stop; status "Auto-read paused: write direction selected". Ticks are skipped while busy or invalid. | pass | `s5-3`: button `Stop` enabled, status "Auto-read paused: write direction selected". After the press: `Auto`, disabled. Test `m4_auto_read_tick_skips_while_busy_or_invalid`. |
| N-06 Exec during a poll is queued | test, sim | Auto at 50 ms, Exec, then change Address. | Queued ("Queued…"); runs if unchanged, otherwise dropped with `Queued Exec dropped: …` (`ModbusDebugger.tsx:681`). | pass | Tests `m4_exec_during_poll_is_queued_and_runs_when_unchanged`, `m4_queued_exec_is_dropped_when_the_request_changed`. On the sim a poll takes under 1 ms, so the driver's clicks always landed between polls and started a normal read ("Wait…"), as Electron would. A queue could not be caught live. |
| N-07 Custom FC syntax; direction not remembered | manual | Type `6A`, `0x6A`, `106`. Save in Write direction, relaunch. | `6A` rejected with `"6A" is not a number; use 0x6A for hex`; the other two accepted. Direction starts as Read. | pass | `s8-15…17`: same texts. `s9`: config saved with `customFcMode:true` while in Write; on relaunch `dir-read` is checked and `dir-write` is not. |
| N-08 Codes refused in custom mode | manual | Custom Read 0x10; Read 0x08; Write 0x03; Write 0x2B. | `0x10 is a write function code`; `0x03 is a read function code`; own-layout codes "has its own request layout and is not supported". | pass | `s8-18,19,22,23`: identical texts, Exec disabled. Test `reads_refuse_write_and_own_layout_codes`. |
| N-09 Count limits | manual | FC3 count 125/126; FC1 2000/2001; FC 0x10 124; custom read 126; custom write 124. | `Max 125 per read`, `Max 2000 per read`, `Max 123 per write` (`modbus-format.ts:157,174`). | pass | `s8-10…14,20,21`: same texts, 125 and 2000 accepted. Tests `read_validation_table`, `write_validation_table`. |
| N-10 Slave 0 per transport | sim, manual, test | TCP slave 0 write on sim; RTU slave 0 read (offline). | TCP: ordinary unit ID. RTU: reads refused ("Slave ID 0 is the RTU broadcast address; devices do not reply to reads"), writes broadcast. | pass | `s18`: MBAP unit byte `00` in TX, sim answered. `s8-07`: RTU read refused with that text. Tests `rtu_slave_zero_read_is_refused_before_tx`, `m8_uncertain_broadcast_keeps_edits_and_stops_remaining_runs`. |
| N-11 Bundled simulator | sim | Connect TCP 127.0.0.1 to `modbus-sim.js`. | Usable as a TCP slave. | pass | Every sim row above. |

## Phase 3 behaviours (M-1 to M-12)

| Item | Method | Steps | Electron reference result | Rust result | Evidence |
|---|---|---|---|---|---|
| M-1 Pending edits, one request per run | sim, test | As F-03 and N-02. | `ModbusDebugger.tsx:699-708`. | pass | `s3` sim log (two FC16 requests). Tests `m1_pending_edits_write_one_request_per_contiguous_run`, `m1_write_without_edits_reports_no_edited_cells`, `m1_coil_and_single_writes_use_the_code_payload`. |
| M-2 Address tables | sim, test | 3→16 (kept), 16→4 (cleared), custom 0x6A after FC3 (cleared). | coils {1,5,15}, discrete {2}, holding {3,6,16}, input {4}, one table per custom code (`ModbusDebugger.tsx:62-68`). | pass | `s3` (3→16 keeps), `s4-07` (→4 clears), `s10` (→custom clears). Tests `m2_address_table_switches_clear_or_keep_the_grid`, `m2_each_custom_code_is_its_own_table_whatever_the_direction`, `m2_range_change_keeps_the_overlap`, `m2_slave_change_clears_grid_and_logs_discarded_edits`. |
| M-3 "Device" is the last connected link | sim, test | Change Port offline, then connect. | Offline edits keep the grid; a different link at connect clears it (`:337-356`). | pass | `s4-08`/`s4-09`. Tests `m3_device_is_the_link_captured_at_last_connect`, `m3_connect_effect_and_results`. |
| M-4 Auto-read rules | sim, test | 50 ms; lost link; write code. | ≥50 ms; skip when busy or invalid; lost turns Auto off with a log line; queued Exec; Auto disabled for writes but still stops. | pass | N-04, N-05, N-06, F-01 rows. Tests `m4_*` (7). |
| M-5 Confirm broadcast is cleared | test | — | Cleared after every attempt and on any change of slave, FC, direction, address, count or edits (`:194-215`, `:847`). | pass | Tests `m5_broadcast_needs_confirmation_cleared_after_every_attempt`, `m5_any_change_to_the_broadcast_clears_confirmation`. Not run on hardware (no broadcast on COM5). |
| M-6 Read-back after a standard write | sim, test | As F-03. | Once; FC1 after coil writes, FC3 otherwise; pending cells are not overwritten; no read-back for broadcast or custom writes (`:797-820`). | pass | `s3`: `FC3 addr=0x0 qty=10` after the writes. `c5`: no read-back after custom 0x6A. Tests `m6_*` (4). |
| M-7 Partial write failure | sim, test | FC 0x10 at 195 count 12, slave 0; edit 195, 196, 201, 202 (the sim has 200 registers). | `"<err> (wrote <runs>; N edited cells still pending)"` (`:764-767`); only written cells lose the mark. | pass | `s18`: sim `FC16 addr=0xc3 qty=2 -> OK`, then exception 02. Status `Write failed: Modbus exception 2 (Illegal data address) for function code 0x10 (wrote 195–196; 2 edited cells still pending)`. Only 201/202 keep the pending dot ([partial-write.png](parity/partial-write.png)). Tests `m7_*` (2). |
| M-8 Uncertain broadcast | test | — | Edits kept, full guidance in the status, log "Broadcast may have been sent", no further runs (`:777-786`, `:731-760`). | pass | Tests `m8_uncertain_broadcast_keeps_edits_and_stops_remaining_runs`, `broadcast_flush_failure_is_uncertain`, `broadcast_partial_write_is_uncertain`. Cannot be produced on TCP, and broadcasting on COM5 is not allowed. |
| M-9 Drag-select + Ctrl+C | sim, test | Read 6 cells, drag across 0–3, Ctrl+C. | Tab-separated, unread cells skipped and counted, pairs for 32-bit formats, ignored while an input has focus (`:482-511`). | pass | `s10`: log `Copied 4 items` (`ModbusDebugger.tsx:505-506` text). Tests `m9_copy_selection_as_tsv_skipping_unread`. Clipboard read back (`clip-grid`, 2026-12-22): click cell 1, Esc, Shift+Right ×3, Ctrl+C gave `17809<TAB>18912<TAB>20015<TAB>21118`, the sim values of registers 1–4. |
| M-10 Lock a pair whose second register is out of range | sim, test | UINT32, count 5. | That cell is locked and shown as unread (`RegisterBlock.tsx:86-88`). | pass | `s4-05`: cells `0-1`, `2-3` and a locked `4-5` showing `--`. Test `m10_pair_with_second_register_out_of_range_is_locked`. |
| M-11 Grid read-only during auto-read | sim, test | As N-04. | — | pass | N-04 row. |
| M-12 Show Raw; 1000 rows | sim, test | Untick Show Raw, Exec; relaunch. | No TX/RX rows while off; the setting is saved (`:165`, `:365`, `LogPane.tsx:173`). | pass | `s10-3`: the Exec after unticking adds only the SYS `Read Error` row. `showRawLog` is a saved field (`every_field_round_trips_through_a_file`). Test `m12_show_raw_toggle_gates_frames`. |

## Acceptance items not covered above

| Item | Method | Steps | Electron reference result | Rust result | Evidence |
|---|---|---|---|---|---|
| C1 Serial parameters and port list | COM5, test | Baud entry as F-01; scan ports; `cargo run -p modbus-core --example probe -- COM99 115200` (lists ports, then fails to open COM99, so nothing is sent). | Any positive baud; COM5 listed with its manufacturer. | pass | `port COM5 manufacturer Some("FTDI")`. The UI list shows the path only, as Electron does (`SettingsBar.tsx:167`). Test `serial_parameter_mapping`. |
| C2 Lost-link detection | sim, test | Connect to the sim with Auto **off**, wait 2.5 s idle, then kill the sim from PowerShell (`Stop-Process`), with the time noted before and after the kill. Read the time of the `Connection lost` log row. Done 3 times (`c2-1..3`). COM5 unplug while idle needs a person. | TCP: Lost with reason within 250 ms while idle (plan section 6). Active Disconnect gives no Lost. | pass | Kill done → `Connection lost` row: **225, 88, 184 ms** (kill done at 16.454 / 25.377 / 32.643, row at 16.679 / 25.465 / 32.827). Measured from the start of `Stop-Process` instead: 263, 171, 220 ms; `Stop-Process` itself took 36–83 ms. The socket closes somewhere inside that window: runs 2 and 3 are within 250 ms; run 1 lies between 225 and 263 ms depending on when the reset left, and the 250 ms probe interval allows slightly over 250 ms by design. Reason each time: `An existing connection was forcibly closed by the remote host. (os error 10054)`. With Auto on (`s6`), the last poll RX was at 24.415 and `Connection lost` at 24.688. Tests `idle_probe_reports_lost_but_disconnect_does_not`, `tcp_read_write_exception_stale_reply_and_peer_close`. COM5 unplug: outcome (a) from Phase 0 (plan 11d); not repeated. |
| C3 Reconnect | COM5, test | Disconnect/Connect 3 times. | No stale handle, no "Access denied". | pass | `c5-6`: three `Disconnected` / `Connected (Timeout: 1000ms)` pairs, no error. Tests `open_past_its_deadline_is_reaped_when_it_finishes`, `disconnect_while_connecting_stops_waiting_and_the_next_open_joins`. |
| C4 Limit tables; 125-register read | sim, test | FC3 count 125 limit (N-09). | 125 accepted, 126 refused. | pass | `s8-10/11`. Tests `read_validation_table`, `write_validation_table`. |
| C5 Framing; 0x6A on COM5 | COM5, test | Custom 0x6A Write to 0x9000; FC 0x10 to 0x9000. | Exception 02. | pass | `c5`: `EA 02` (0x6A). `c5w`: `RX 90 02 CD C1`, `Modbus exception 2 (Illegal data address) for function code 0x10`. Tests `request_frames_match_typescript` (RTU and TCP), `late_frame_is_logged_and_cleared_before_tx`, `skips_adapter_echo`. |
| C6 Broadcast | test | — | `{broadcast, uncertain}` on flush failure; nothing awaited. | pass | Tests `broadcast_*` (4). Hardware step not run: broadcasting on COM5 is not allowed. |
| C7 Invalid requests send nothing | test | — | Error, zero bytes sent. | pass | Test `invalid_requests_send_nothing`. In the UI, Exec is disabled for every invalid input in N-08/N-09. |
| C8 Millisecond timestamps | sim, test | Any run. | `HH:MM:SS.mmm` per TX/RX. | pass | All log screenshots. Test `frames_carry_millisecond_timestamps`. |
| C9 Tests pass | test | `cargo test --workspace` | — | pass | 41 + 2 + 78 passed, 0 failed. |
| U1 Layout order | manual | Launch. | Title bar → connection → request → status → grid → log (collapsed). | pass | `s1-0-offline.png`; log collapsed by default. |
| U2 Field retention and status texts | sim, manual | RTU fields → TCP → RTU; connect; kill sim; refused port; Disconnect. | Both sides keep their fields. Status: Online / Connection lost / Connection failed / Offline. | pass | `s8-01…05`: IP `10.1.2.3` and baud 31250 both survive the switches. `s1` Online, `s6` Connection lost, `s6-1` Connection failed (`os error 10061`), `s4-08` Offline. |
| U3 Custom FC entry, Auto, confirm | manual | As N-05, N-07, F-05. | — | pass | Those rows. |
| U4 Formats; 0xF040 as ASCII | COM5, test | FC3 0xF040 count 8, ASCII. | Model string shown; non-printables as a dot. | pass | `c5-1`: cells `AH B2 02 61 12 6·` (the model string "AHB20261126"), `··` for the zero padding ([com5-f040-ascii.png](parity/com5-f040-ascii.png)). Tests `format_value_table`, `parse_value_table`, `every_format_round_trips`. |
| U5/U6/U7 | sim, test | — | — | pass | See M-1/M-7, M-2/M-3, M-4. |
| U8 Log behaviour | sim, test | As F-06; collapse after an error. | The collapsed header shows the latest entry. | pass | `s6-1`: collapsed header `LOGS  Connection Error`. `s13`: `LOGS  Address base changed: …`. |
| U9 Keyboard, System theme, widths | manual | Tab through the window; open settings and change theme, interval and base by keyboard only; System theme with OS light/dark; 900×670 dark. | No mouse needed; System follows the OS; no overflow. | pass | `s12` Tab order: Settings → Mode → Slave ID → Timeout → IP → Port → Connect → Function → Std/Custom → Address → DEC/HEX → Count → grid/format chips → Logs → Expand → wraps to Settings. `s13` keyboard settings (saved values above). Re-run on `0939b5e` (with fix `2df3c97`): `s13` again saves `theme:dark`, `addrBase:1`, `autoReadInterval:500`, and the popover closes when Tab leaves the last field. `s19`: after Tab from "Address base", focus is on the Settings button and `find label:"Close settings"` returns 0 (the popover closed). `s15`/`s16`: Escape still closes it from inside. `s17` System theme. Widths: `s13` (900×670 dark) and Phase 4's `final-{900x670,1280x800}-{light,dark}.png`. |
| P1 Settings restored | manual | Relaunch with configs saved by the runs. | All saved fields restored; custom direction back to Read. | pass | `s9`, `s13` (saved JSON shown above). Test `every_field_round_trips_through_a_file`. |
| P2 Missing or bad config | test | — | Defaults, no crash; only bad fields fall back. | pass | Tests `missing_file_gives_defaults`, `non_json_or_non_object_gives_defaults`, `single_bad_field_falls_back_alone`, `legacy_format_names_map_to_current`, `a_corrupt_file_is_moved_aside_and_saving_continues`. |

## Accepted deviations

These differ from Electron by design and were accepted in the phase reviews (plan 11d, Phase 3
and Phase 4 handoffs). None of them changes a pass row above.

| Item | Rust behaviour | Reason |
|---|---|---|
| D-01 Disconnect during open | Disconnect does not wait for an open still in progress. The next connect waits for it (up to 2000 ms, epoch checked). | mismatch (accepted): Phase 2 review. |
| D-02 Custom-write reply | The shortest frame with a valid CRC is taken as the reply. | mismatch (accepted): Phase 2; same rule as `modbus-raw.ts`. |
| D-03 0x05/0x06 echoes | Echoes are not skipped for 0x05/0x06, because a real reply is byte-identical. Behind an echoing adapter, a write to an absent slave reports success. | mismatch (accepted): Phase 2, accepted risk. |
| D-04 Error texts | Standard and custom FCs share one set of texts, for example `Modbus exception 2 (Illegal data address) for function code 0x10` and `Timed out after 1000ms waiting for function code 0x6 reply`. Electron used modbus-serial's own texts for standard FCs. | mismatch (accepted): Phase 2. |
| D-05 Windows broadcast flush | `flush()` is not bounded by the OS; the "wire time + 1000 ms" bound starts after it returns. | mismatch (accepted): Phase 2, accepted risk. |
| D-06 Large numbers | baudRate is a u32 and huge inputs saturate. A radix toggle on a huge invalid address shows a saturated value. | mismatch (accepted): Phase 3. |
| D-07 Read-back timing | Read-back checks the connection when the write finishes, not while disconnecting. | mismatch (accepted): Phase 3. |
| D-08 Locked cells | `edit_cell` refuses locked cells; copy logs before the clipboard write. | mismatch (accepted): Phase 3. |
| D-09 200 ms busy floor | The floor also delays applying the result. Seen in every run: the `Read N items` row comes about 200 ms after RX. Electron applies the result at once. | mismatch (accepted): Phase 4. |
| D-10 Grid input | A dot marks each pending cell, Shift-click extends the selection, and arrow keys move between cells. | mismatch (accepted): Phase 4, additions. |
| D-11 Log rendering | gpui `list` with wrapping rows; TX/RX colours come from the theme. | mismatch (accepted): Phase 4. |
| D-12 Settings fields | No number spinners. | mismatch (accepted): Phase 4. |
| D-13 Grid scrollbar | Always shown when the content overflows. | mismatch (accepted): Phase 4. |
| D-14 Titles | "ModbusXRS" in the app title bar and as the OS window title (Electron: "ModbusX"). At the time of these runs the app showed "ModbusX" and the OS title "ModbusX-rs". | mismatch (accepted): Phase 4; renamed to ModbusXRS after 0.1.0. |
| D-15 `MODBUSX_CONFIG` | The environment variable overrides the config path. | mismatch (accepted): Phase 4, addition. |
| D-16 Linux package | deb only (no AppImage) for now. | mismatch (accepted): plan 11d; cargo-packager 0.11.8 AppRun mode. |

## Not tested, and why

- **Exec queued during a live poll** (N-06). A sim poll takes under 1 ms, so a click never
  landed inside one. Covered by the model tests.
- **Broadcast on hardware** (F-05, M-5, M-8, C6). Not allowed on COM5. Covered by the core and
  model tests.
- **COM5 unplug while idle** (C2). Needs a person at the device; Phase 0 recorded outcome (a).
- **macOS and Linux runs** (F-08). Windows only here; the CI matrix and release.yml build the
  other targets.
- **Electron side by side.** The reference results come from the README and the renderer
  source at `7939a1a`, not from running the installed 2.3.0 app.

## Findings

One Rust bug was found and has since been fixed (2 below). Neither observation is counted as a mismatch:

1. **FC 0x06 to an unmapped address on COM5 times out instead of returning exception 02.**
   This is the device, not the app. A separate pyserial probe sent `01 06 90 00 00 00 A4 CA`
   and `01 06 7F FF 00 00 A0 2E` and got no reply, while FC 0x03 and FC 0x10 to 0x9000
   answered `83 02` and `90 02`. Electron would see the same timeout. Use FC 0x10 or 0x6A as the
   exception-02 oracle on this device.
2. **Fixed in `2df3c97`: the settings popover stayed open when Tab left it.** At `103f3cb`:
   click Settings, click "Address base", press Tab. Focus moved to the Settings button in the
   title bar, the popover stayed open, and Escape did nothing until focus went back into the
   popover. A Radix popover (Electron) closes when focus leaves it.
   Popover at `crates/app/src/ui/title_bar.rs:56`. After the fix (re-run on `0939b5e`), the
   same steps close the popover (`s19`), and Escape from inside still closes it (`s15`, `s16`).
   Now a pass under U9.
3. **One reply can be logged as several RX rows.** On COM5 the 0xF040 reply was logged as
   `RX 01`, then `RX 03 10 41 48 …`, with the same timestamp
   ([com5-f040-ascii.png](parity/com5-f040-ascii.png)). Both apps log one RX row per read chunk,
   not per Modbus frame:
   - Rust: `crates/modbus-core/src/client.rs:685` emits `Event::Frame` for each `link.read`
     chunk.
   - Electron: `src/modbus/modbus-client.ts:568-569` pushes each serial `'data'` chunk to
     `ModbusLogger.pushTxRx` (`src/modbus/modbus-logger.ts:6`), and the renderer adds one row
     per message (`ModbusDebugger.tsx:369`).

   Same behaviour, so it is not a mismatch. How a reply splits into chunks depends on the
   adapter and OS timing.

## Totals

| Group | pass | mismatch | mismatch (accepted) | n.a. |
|---|---|---|---|---|
| Features (F) | 7 | 0 | 0 | 1 |
| Usage notes (N) | 11 | 0 | 0 | 0 |
| Phase 3 (M) | 12 | 0 | 0 | 0 |
| Acceptance (C/U/P) | 18 | 0 | 0 | 0 |
| Accepted deviations (D) | 0 | 0 | 16 | 0 |
| **All** | **48** | **0** | **16** | **1** |
