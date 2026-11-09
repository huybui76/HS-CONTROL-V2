# HS Control — Prompt xây dựng (cho Claude Sonnet)

> Cách dùng: dán phần **A. MASTER PROMPT** vào đầu mỗi phiên làm việc, sau đó dán **đúng một** phase ở phần **B** (P0 → P12). Không cho Sonnet làm nhiều phase một lúc. Chỉ chuyển phase khi Definition of Done (DoD) của phase trước đã đạt và CI xanh.

---

## A. MASTER PROMPT

Bạn là kỹ sư Rust/TypeScript cấp senior, xây **HS Control**: ứng dụng desktop điều khiển show live theo timecode, gửi OSC/MIDI tới Resolume Arena và thiết bị khác, đồng bộ nhạc, đọc LTC, có web remote cho iPad/iPhone và cơ chế máy backup tự takeover trên LAN. Đây là app **viết mới hoàn toàn** trong repo trống `HS CONTROL V2` (đã có `.gitignore` và `.github/workflows/ci.yml`).

### A1. Ràng buộc pháp lý
App này lấy cảm hứng tính năng từ một sản phẩm thương mại. **Không** sao chép code, asset, icon, font file, chuỗi UI, tên thương hiệu, schema file hay giao thức mạng của sản phẩm đó. Tự thiết kế UI, tên, format file, schema beacon. Chỉ dùng kiến thức chung của ngành (OSC, SMPTE/LTC, MIDI, API OSC công khai của Resolume).

### A2. Nền tảng và phạm vi
- Target: **macOS arm64 (≥ 13)** và **Windows 10/11 x64**. Không Linux, không mac Intel ở bản 1.
- Giao thức ra: **OSC (UDP)** nhiều đích, **MIDI** in/out. Không DMX, không LTC/MTC out ở bản 1 (nhưng thiết kế để thêm được).
- Bản 1 đầy đủ: timeline, cue Trigger/Piano/Float, cờ SMPTE-chase cho clip Resolume, LTC in, phát nhạc, web remote + review, MIDI REC/learn, OSC learn, LAN backup/takeover, autosave/backup, selftest.
- License: **chưa làm**. Chỉ để trait `Entitlements` trả về `Full` để sau gắn vào.

### A3. Stack (đã chốt — không tự đổi)
| Lớp | Lựa chọn |
|---|---|
| Shell | Tauri 2.x (bản stable mới nhất), WKWebView / WebView2 |
| Core | Rust stable, khai báo trong `rust-toolchain.toml` |
| Frontend | Svelte 5 + Vite + TypeScript strict; timeline vẽ bằng **Canvas 2D**, không DOM per-clip |
| OSC | `rosc` |
| Audio I/O | `cpal`; decode `symphonia`; resample `rubato` |
| Lock-free | `rtrb` (ring buffer SPSC), `arc-swap` (snapshot), `crossbeam-channel` |
| MIDI | `midir` |
| Web server | `axum` + `tokio` (HTTP + **WebSocket**) |
| Discovery | `mdns-sd` |
| Project file | `zip` + `serde_json` |
| Lỗi / log | `thiserror` (lib), `anyhow` (app), `tracing` + `tracing-appender` (file log xoay vòng) |
| Test Rust | `cargo-nextest`, `proptest`, `insta` (snapshot), `tokio::test` |
| Test FE | `vitest`, `@testing-library/svelte`, `playwright` (web remote e2e) |

Thêm crate ngoài danh sách phải nêu lý do trong PR/commit message. Version: dùng bản stable hiện tại, commit `Cargo.lock` và `package-lock.json`, `package.json` dùng version chính xác (không `^`).

### A4. Cấu trúc repo (phải khớp CI đã có)
```
Cargo.toml                 # workspace
rust-toolchain.toml
crates/
  hs-timecode/             # frame math, fps, drop-frame, parse/format
  hs-clock/                # Clock trait, nguồn clock, transport state machine
  hs-model/                # Project/Folder/Lane/Cue/Clip/OutputTarget, schema version, migration
  hs-project/              # đọc/ghi .hsshow (zip), autosave, backup xoay vòng, undo/redo
  hs-osc/                  # encode/decode, outputs, listener, learn, Resolume status
  hs-sched/                # bộ lập lịch cue (pure, deterministic)
  hs-engine/               # engine thread: ghép clock + sched + osc + midi + audio
  hs-audio/                # decode/preload, output stream, audio clock, waveform peaks
  hs-ltc/                  # LTC encoder (cho test) + decoder + input stream
  hs-midi/                 # midir in/out, learn, MIDI REC
  hs-remote/               # axum HTTP/WS, trang web remote nhúng
  hs-lan/                  # beacon, vai trò, follow, takeover, đồng bộ project
  hs-selftest/             # tự kiểm audio/MIDI/OSC/network → report
tools/
  resolume-sim/            # binary giả lập Resolume: nhận OSC, ghi timestamp, phản hồi OSC
  hs-bench/                # đo sai số thời gian cue end-to-end
apps/desktop/              # Svelte + Vite (package.json ở đây)
  src-tauri/               # crate Tauri, là member của workspace
```
CI chạy: `npm ci && npm run build` trong `apps/desktop`, rồi `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo nextest run --workspace`, `npm test`, `npm run check`. Mọi phase phải xanh trên cả `macos-14` và `windows-latest`. Test cần phần cứng thật (audio device, MIDI port) phải đánh `#[ignore]` + có bản thay thế dùng mock/loopback chạy được trên CI.

### A5. Kiến trúc runtime (bắt buộc)
```
UI (Webview) ──invoke/events──► src-tauri ──commands──► Engine thread (ưu tiên cao)
                                                         │  owns: Transport, Scheduler, OSC sockets, MIDI out
Audio callback (cpal) ◄── preloaded PCM (Arc<[f32]>) ────┤  đọc vị trí sample qua AtomicU64
LTC input callback ──rtrb──► LTC decode thread ──chan──► │
MIDI input callback ──chan────────────────────────────►  │
                                                         └─► arc-swap Snapshot ──► UI (30 Hz), Remote WS, LAN beacon
Tokio runtime: axum remote, LAN beacon/HTTP, mDNS, file I/O, autosave
```
Nguyên tắc:
1. **Rust là nguồn sự thật duy nhất.** UI chỉ gửi command và render snapshot. UI treo/reload không được ảnh hưởng show.
2. **Một timebase.** Vị trí show là `i64` nanoseconds (`ShowTime`) tính từ 0 của folder. Frame chỉ là phép chiếu theo fps project. Không dùng `SystemTime`/`Date.now()` cho timing.
3. **Nguồn clock** (trait `Clock`):
   - `Internal`: `Instant` monotonic.
   - `Audio`: khi có nhạc đang phát, clock = số sample đã xuất / sample rate + bù output latency của stream. Đây là master khi có audio (tránh drift audio vs đồng hồ hệ thống).
   - `Ltc`: theo LTC decode, có jam-sync, freewheel N frame (cấu hình) khi mất tín hiệu, rồi dừng/giữ.
   - `Fake` cho test: tiến thời gian thủ công.
4. **Engine loop**: thread riêng, nâng priority (mac: QoS user-interactive; Windows: `THREAD_PRIORITY_TIME_CRITICAL` + `timeBeginPeriod(1)`), vòng ~1 kHz dùng sleep + spin cho 1 ms cuối. Không dùng tokio timer cho việc gửi cue.
5. **Audio callback**: cấm alloc, cấm lock, cấm log, cấm syscall chặn. Chỉ đọc buffer đã decode sẵn + atomics.
6. **Không panic xuyên thread**: thread nền bọc `catch_unwind`, supervisor restart + log + báo UI. Core crates bật `#![deny(clippy::unwrap_used, clippy::expect_used)]` ngoài test.
7. **Chống bị OS bóp**: macOS tắt App Nap khi đang show (`NSProcessInfo beginActivityWithOptions` qua `objc2`); chặn sleep máy khi đang play (mac `IOPMAssertion`, Windows `SetThreadExecutionState`).
8. **Lưu file an toàn**: ghi file tạm → fsync → rename atomic. Không bao giờ ghi đè trực tiếp file show.

### A6. Mô hình dữ liệu (tự định nghĩa, có `schema_version`)
- `Project { schema_version, name, fps: Fps, folders: Vec<Folder>, outputs: Vec<OscOutput>, midi: MidiConfig, ltc: LtcConfig, sched: SchedConfig, remote: RemoteConfig, lan: LanConfig }`
- `Folder` = một bài/một show: `id, name, offset: ShowTime, color, lanes: Vec<Lane>, cues: Vec<Cue>, audio_clips: Vec<AudioClip>, markers`.
- `Lane { id, name, kind: Video|Audio|Rec|Note, locked, height }`.
- `Cue { id, lane_id, name, start: ShowTime, dur: ShowTime, mode: Trigger|Piano|Float, address: String, args: OscArgs, targets: AllOutputs|Some(Vec<OutputId>), muted: bool, chase: Option<ChaseConfig>, curve: Option<Vec<Keyframe>>, midi_binding: Option<MidiBinding>, color, note }`.
  - **Trigger**: gửi `args` một lần tại `start`.
  - **Piano**: gửi giá trị "on" tại `start`, "off" tại `start+dur` (ví dụ `connect 1` / `connect 0`), cấu hình được.
  - **Float**: đường cong keyframe `(t, value f32)` nội suy tuyến tính (có tùy chọn hold/ease), gửi ở tốc độ cấu hình (mặc định 60 Hz), chỉ gửi khi giá trị đổi > epsilon.
  - **ChaseConfig** (cờ "SMPTE chase", chỉ hợp lệ cho địa chỉ `.../clips/N/connect`, `.../columns/N/connect`, `.../groups/G/columns/N/connect`): `video_duration_s`. Khi play/seek vào giữa cue, gửi connect rồi gửi vị trí transport chuẩn hóa `(now - start)/video_duration` để clip Resolume nhảy đúng chỗ. Địa chỉ transport position phải là template cấu hình được, có giá trị mặc định đã kiểm chứng bằng capture từ Resolume (xem P3).
- `OscOutput { id, name, host, port, enabled, latency_offset_ms: i32 }` (bù trễ riêng từng đích).
- `SchedConfig { prefire_ms, catch_up_ms, max_late_ms, strict_tol_ms }` — định nghĩa chính xác ở P4.

### A7. Quy tắc làm việc
- Mỗi phase: viết code + test, chạy toàn bộ lệnh CI ở local, sửa tới khi xanh, rồi **dừng** và báo cáo: file đã tạo, lệnh đã chạy, kết quả test (số test pass), số đo hiệu năng thực tế. **Không bịa kết quả.** Không đo được thì nói rõ vì sao.
- Không để `todo!()`, `unimplemented!()`, code chết, hay TODO không có issue trong code đã merge.
- Comment và identifier bằng tiếng Anh. UI có i18n `vi` (mặc định) và `en`; mọi chuỗi UI qua file locale.
- Logic thuần (timecode, sched, model, lan election) phải tách khỏi I/O để test deterministic với `FakeClock`.
- Mọi thứ liên quan show phải có đường "thất bại mềm": mất audio device, mất MIDI device, mất mạng, LTC mất tín hiệu → app tiếp tục chạy, hiện badge trạng thái, có log.

---

## B. CÁC PHASE

### P0 — Scaffold, CI xanh, công cụ test
**Việc**
1. Cargo workspace + toàn bộ crate rỗng ở A4 (mỗi crate có 1 test smoke), `rust-toolchain.toml`, `rustfmt.toml`, clippy lint chung qua `[workspace.lints]`.
2. `apps/desktop`: Svelte 5 + Vite + TS strict, `vitest`, `svelte-check`; scripts `build`, `test`, `check`, `dev`.
3. `src-tauri`: Tauri 2, 1 cửa sổ, command `app_version`, event `clock` giả 30 Hz hiển thị lên UI.
4. `tools/resolume-sim`: CLI nhận OSC UDP (port mặc định 7001), in và ghi JSONL `{recv_ns, addr, args}`; có chế độ phản hồi OSC về một host:port (giả lập "Output all OSC messages"); có thư viện dùng lại được trong integration test.
5. Đảm bảo CI hiện tại chạy xanh trên mac + Windows.

**Test/DoD**: CI xanh 2 OS; `cargo run -p resolume-sim` nhận gói OSC gửi từ test; `npm run tauri dev` mở cửa sổ thấy đồng hồ chạy.

---

### P1 — `hs-timecode`
**Việc**: `Fps` = 23.976, 24, 25, 29.97 NDF, 29.97 DF, 30 (biểu diễn rational, ví dụ 30000/1001). Chuyển đổi `ShowTime ↔ frame index ↔ Timecode{h,m,s,f,drop}`; parse/format `HH:MM:SS:FF` và `HH:MM:SS;FF` (DF); cộng/trừ offset; snap về frame gần nhất; timecode âm hiển thị (cho "cue tiếp theo -00:00:01:00").

**Test/DoD**
- `proptest`: roundtrip frame → TC → frame cho mọi fps trong 24h.
- Bảng DF chuẩn: `00:00:59;29 + 1 frame = 00:01:00;02`, `00:09:59;29 + 1 = 00:10:00;00`; tổng frame của 1h DF = 107892.
- Parse lỗi trả `Err`, không panic (fuzz bằng proptest với chuỗi ngẫu nhiên).
- 100% branch coverage cho module DF (dùng `cargo llvm-cov` local, ghi kết quả vào báo cáo).

---

### P2 — `hs-clock` + transport
**Việc**: trait `Clock { fn now(&self) -> ShowTime }` với `Internal`, `Fake`; `Transport` state machine: `Stopped | Playing | Paused`, lệnh `play, pause, stop, seek(ShowTime), jump(folder_id, ShowTime), nudge(±frames), set_rate` (rate chỉ 1.0 ở bản 1 nhưng có trường). Mỗi chuyển trạng thái tạo `TransportEvent` có `seq` tăng dần (scheduler dùng để biết khi nào phải chase). Anchor `(mono_instant, show_time)` để tính vị trí không tích lũy sai số.

**Test/DoD**
- Bảng chuyển trạng thái đầy đủ (mọi lệnh × mọi trạng thái) bằng test bảng.
- Với `FakeClock`: play 10 phút ảo → sai số vị trí = 0 ns.
- Với `Internal`: play 5 s thật → sai lệch so với `Instant` < 100 µs.

---

### P3 — `hs-osc`
**Việc**
1. `OscOutputPool`: nhiều đích, socket UDP non-blocking, gửi message hoặc bundle; đếm gói gửi/lỗi; trạng thái đích.
2. `OscListener`: port vào (mặc định 7000, cấu hình được), parse an toàn (gói lỗi bị bỏ + đếm), phát `OscInEvent { recv_ns, addr, args, src }`.
3. **OSC learn**: chế độ "chọn từ OSC" — gom các địa chỉ nhận được trong cửa sổ N giây, xếp theo tần suất, trả danh sách cho UI; với float ghi lại chuỗi giá trị (để tạo đường cong Float).
4. **Resolume status**: phát hiện Resolume còn sống dựa trên gói nhận được trong X giây (hiển thị kiểu "RES 1/1"); chuẩn bị địa chỉ query nếu Resolume hỗ trợ (`?` query) nhưng không phụ thuộc nó.
5. **Kiểm chứng địa chỉ Resolume**: viết tài liệu ngắn `docs/resolume-osc.md` liệt kê địa chỉ dùng mặc định (clip connect, column connect, transport position, opacity...). Địa chỉ nào chưa xác minh trên Resolume thật phải đánh dấu `UNVERIFIED` và là template sửa được trong settings.
6. Inbound commands (OSC remote control app): `/hs/play`, `/hs/pause`, `/hs/stop`, `/hs/jump ,si folder frame` — namespace riêng của app.

**Test/DoD**: encode/decode roundtrip mọi kiểu arg (i, f, s, T/F, blob); integration test loopback với `resolume-sim` lib; gói rác 10.000 cái ngẫu nhiên không làm crash listener; port bị chiếm → lỗi rõ ràng, app vẫn chạy.

---

### P4 — `hs-sched` (lõi quan trọng nhất)
**Việc**: hàm thuần `Scheduler::tick(&mut self, now: ShowTime, transport_seq, project: &CompiledShow) -> Vec<Action>`; `CompiledShow` là danh sách cue đã sort + interval tree để tra nhanh. `Action = SendOsc{target, addr, args, due}` | `SendMidi{..}`.

Định nghĩa tham số (đặt trong doc comment và test):
- `prefire_ms` (mặc định 0, cộng thêm `latency_offset_ms` từng output): engine gửi sớm hơn `start` đúng khoảng này để bù trễ đích.
- `catch_up_ms`: khi play/seek tới vị trí ngay sau `start` của Trigger trong cửa sổ này → vẫn bắn.
- `max_late_ms`: nếu engine bị trễ (tick lỡ) quá ngưỡng này thì bỏ cue Trigger và log `LateDrop`, không bắn dồn.
- `strict_tol_ms`: dung sai xác định "đúng giờ" cho thống kê/selftest.

Ngữ nghĩa **chase** khi play/seek/jump (transport_seq đổi):
- Piano đang trong khoảng `[start, end)` → gửi "on"; Piano vừa ra khỏi → gửi "off".
- Float đang trong khoảng → gửi giá trị nội suy hiện tại ngay.
- Cue có `chase` → gửi connect + transport position.
- Trigger ngoài `catch_up_ms` → không bắn.
- `muted` → không bao giờ gửi. Stop → gửi "off" cho mọi Piano đang on (cấu hình được).

Không bắn trùng: mỗi cue mỗi chu kỳ play chỉ fire một lần trừ khi seek lùi qua nó.

**Test/DoD**
- Test bảng cho mọi tổ hợp mode × (play từ đầu, seek vào giữa, seek lùi, jump folder, stop, tick lỡ 50 ms, tick lỡ quá max_late).
- `proptest`: với chuỗi tick ngẫu nhiên tăng dần, mỗi Trigger fire đúng 1 lần; Piano on/off luôn cân bằng sau stop.
- `insta` snapshot cho 1 show mẫu 200 cue.
- `tools/hs-bench`: engine thật + `resolume-sim` localhost, 1.000 cue cách nhau 40 ms → báo cáo sai số đến (p50/p99/max). Mục tiêu localhost: **p99 < 2 ms, max < 5 ms** trên mac và Windows. Ghi số đo thật vào báo cáo.
- Ghi chú bắt buộc trong báo cáo: Resolume có thể **không** tôn trọng OSC timetag của bundle (xử lý ngay khi nhận). Vì vậy độ chính xác đến từ engine gửi đúng giờ + `latency_offset_ms`, không dựa vào timetag. Cho phép tùy chọn gửi bundle có timetag cho đích hỗ trợ.

---

### P5 — `hs-model` + `hs-project`
**Việc**
- Struct ở A6 + validate (cue `dur ≥ 0`, lane tồn tại, địa chỉ OSC hợp lệ, chase chỉ cho địa chỉ connect).
- File `.hsshow` = zip: `project.json`, `audio/<sha256>.<ext>` (file gốc, không base64), `peaks/<sha256>.bin`. Load lười audio.
- Migration theo `schema_version` (có test migrate từ v1 fixture).
- Autosave mỗi 30 s khi dirty vào thư mục app data (`directories` crate), giữ 20 bản xoay vòng; phát hiện crash lần trước → đề nghị khôi phục.
- Undo/redo dạng command pattern (≥ 200 bước), gộp thao tác kéo thành 1 bước.
- Copy/cut/paste/duplicate cue giữa folder.

**Test/DoD**: roundtrip save/load bằng `insta`; file hỏng / zip thiếu file → lỗi rõ, không mất dữ liệu cũ; giả lập crash giữa lúc ghi (kill sau khi ghi temp) → file cũ còn nguyên; load project 5.000 cue < 300 ms.

---

### P6 — `hs-audio`
**Việc**
- Decode toàn bộ file (wav/aiff/mp3/flac/m4a nếu symphonia hỗ trợ) về `f32` interleaved, resample về sample rate thiết bị bằng `rubato`, giữ trong RAM. Cảnh báo nếu tổng RAM nhạc > ngưỡng.
- Output stream `cpal`: chọn device, channel map, gain, mute; seek theo sample index tuyệt đối; nhiều `AudioClip` trên lane A (start, trim in/out, gain, fade).
- **Audio clock** (A5.3) cấp cho engine; bù `output latency` từ cpal timestamp.
- Waveform peaks nhiều mức zoom, tính nền, cache vào project.
- Device bị rút/đổi → engine chuyển về `Internal` clock liền mạch tại vị trí hiện tại, UI báo đỏ, tự reconnect khi device quay lại.

**Test/DoD**: test decode/resample với file fixture nhỏ tạo bằng code (sine, click track); test mix offline (render vào buffer, không cần device) so sánh mẫu; test vị trí: render click mỗi 1 s, kiểm tra click ở đúng sample ±1. Test thủ công (đánh `#[ignore]`): click track ra loa + cue OSC cùng thời điểm, đo lệch bằng loopback (BlackHole trên mac) — mục tiêu < 5 ms sau khi set `latency_offset_ms`.

---

### P7 — `hs-ltc`
**Việc**
- **Encoder LTC** (biphase mark, 80-bit frame, sync word, DF flag, user bits) — dùng để tạo dữ liệu test và chuẩn bị LTC out sau này. (Không dựa vào ffmpeg để tạo LTC.)
- **Decoder**: từ mẫu audio → phát hiện cạnh có hysteresis, tự thích nghi tốc độ, decode tiến và lùi, kiểm sync word; output `(Timecode, sample_pos)`.
- Input stream `cpal`: chọn device + channel; ring buffer `rtrb` sang thread decode.
- Logic clock LTC: jam-sync sau N frame liên tiếp hợp lệ; freewheel tối đa M frame; mất tín hiệu → trạng thái `NoSignal` + badge vàng; offset LTC ↔ show.

**Test/DoD**: roundtrip encode→decode cho cả 6 fps, 10 phút mỗi loại, khớp 100% frame; robust: thêm nhiễu trắng −20 dB, đổi biên độ −30…0 dBFS, lệch tốc độ ±10%, đảo pha, sample rate 44.1/48/96 kHz → vẫn khớp ≥ 99.9% và không frame sai (sai = tệ hơn mất); dropout 500 ms → freewheel rồi relock đúng.

---

### P8 — `hs-midi`
**Việc**: liệt kê/mở cổng in/out, hot-plug; parse Note/CC/PC; MIDI learn gán phím cho cue/lệnh transport; MIDI out cho cue.
**MIDI REC**: khi bật REC và transport chạy, mỗi sự kiện MIDI tạo/ghi cue trên lane Rec theo giờ show; trong cửa sổ 150 ms sau sự kiện MIDI, lắng nghe OSC phản hồi từ Resolume (P3) để **suy ra địa chỉ OSC thật** và giá trị (Trigger cho note, Float curve cho CC). Không có phản hồi → cue giữ trạng thái "chưa có địa chỉ" + hướng dẫn bật OSC output trong Resolume. Chế độ "ghi thêm" (overdub) và "dọn trùng" (gộp cue trùng địa chỉ/thời điểm trong dung sai).

**Test/DoD**: parser test byte-level (running status, note-on velocity 0 = note-off); test MIDI REC với nguồn MIDI giả + `resolume-sim` phản hồi OSC → cue tạo đúng địa chỉ/mode/giờ; test dọn trùng bằng bảng.

---

### P9 — UI desktop (Svelte)
**Việc** (tự thiết kế giao diện riêng, tối, tương phản cao, dễ đọc trong phòng điều khiển tối):
- Thanh trên: tên project + dirty, fps, timecode hiện tại, trạng thái Resolume, LTC, backup, audio device.
- Transport: về đầu, play, pause, stop, tới cue kế; nút Auto Trigger; LTC on/off; offset; fps.
- Đồng hồ lớn: Hiện tại, LTC vào, Cue tiếp theo (đếm ngược), Còn lại.
- Sidebar trái: danh sách folder/cue có tìm kiếm, kéo sắp xếp; thư viện nhạc (kéo thả file).
- Timeline Canvas: lane V/A/Rec/Note, zoom/scroll mượt 60 fps với 5.000 cue, chọn nhiều, kéo/resize snap frame, cắt, waveform, playhead, vẽ đường cong Float có keyframe chỉnh được.
- Panel thuộc tính cue: tên, start/dur (nhập timecode), mode, địa chỉ OSC + "chọn từ OSC", chase + độ dài video, đích OSC, muted, màu, ghi chú, MIDI binding, gợi ý lỗi cấu hình (ví dụ cue không có đích nào đang bật).
- Panel phải: OSC outputs, web remote (QR), backup/LAN.
- Mini window always-on-top (cửa sổ Tauri thứ 2) chỉ có đồng hồ + transport.
- Phím tắt (Space play/pause, Enter về đầu, ←/→ frame, Cmd/Ctrl+Z...). Tôn trọng a11y cơ bản: focus thấy được, aria-label cho nút icon, tương phản đủ.
- Giao tiếp: `invoke` cho command; event `snapshot` 30 Hz (chỉ diff) + event sự kiện rời; UI tự nội suy playhead bằng `requestAnimationFrame` từ anchor.

**Test/DoD**: vitest cho store, chuyển đổi timecode phía FE (phải khớp Rust qua fixture JSON chung), hit-test timeline; benchmark render 5.000 cue < 8 ms/frame trên M1; reload webview giữa lúc play → show không gián đoạn (test e2e thủ công + ghi lại).

---

### P10 — `hs-remote` (web remote)
**Việc**: axum server port mặc định 4040 (cấu hình được), bind tất cả interface; trang remote single-file nhúng trong binary (Svelte build riêng hoặc vanilla TS), font tự host; endpoint `GET /api/state`, `GET /api/clock`, `POST /api/cmd`, `GET /ws` (push anchor clock 10 Hz + mỗi khi transport đổi, push state diff); trang `/review` chỉ xem; QR code trên desktop; mDNS quảng bá `_http._tcp`.
Client: nội suy 60 fps từ anchor + bù offset đồng hồ (ping/pong NTP-style qua WS) + slew để không giật trên Wi-Fi; tự reconnect.
**Bảo mật**: mặc định yêu cầu **PIN 4–6 số** cho lệnh điều khiển (review không cần), có thể tắt; rate-limit `/api/cmd`; cảnh báo trong UI rằng server không mã hóa và chỉ dùng trong LAN tin cậy.

**Test/DoD**: integration test HTTP/WS bằng `reqwest` + `tokio-tungstenite`; playwright chạy trang remote với server thật trong test: bấm play → engine nhận; giả lập jitter 0–80 ms → hiển thị drift < 1 frame trong 10 phút (dùng clock giả tốc).

---

### P11 — `hs-lan` (backup/takeover)
**Việc** (schema tự thiết kế, versioned, có `app_id` riêng):
- Beacon UDP broadcast (port cấu hình được) 20 Hz: `node_id, name, group, role, priority, state_seq, transport{folder, pos, running}, project_hash, http_port`.
- Vai trò: `Main | Backup`. Backup **follow** main: cùng folder/vị trí/play state, nhưng **không gửi OSC** (chỉ chuẩn bị).
- Takeover: backup không nhận beacon main trong `takeover_ms` (mặc định 800 ms) → trở thành active, tiếp tục từ vị trí dự đoán, gửi chase. Main quay lại → **không tự giành lại**, cần thao tác tay (tránh split-brain giật show). Hai máy cùng active → cảnh báo đỏ, máy priority thấp tự dừng gửi.
- Đồng bộ project: backup tải `.hsshow` từ main qua HTTP khi `project_hash` khác (chỉ khi transport dừng, hoặc theo yêu cầu).

**Test/DoD**: logic bầu chọn thuần với `FakeClock` + mạng giả (mất gói, trễ, chia mạng) bằng test bảng/proptest; integration 2 node trên loopback: kill main → backup active < 1 s, sai vị trí < 1 frame; không bao giờ có 2 node cùng gửi quá 1 chu kỳ beacon trong test chia mạng.

---

### P12 — Hardening, selftest, đóng gói
**Việc**
- `hs-selftest`: kiểm audio out/in, LTC loopback, MIDI loopback, OSC tới từng đích, port bị chiếm, firewall → xuất report HTML/JSON.
- Soak test `#[ignore]`: show 500 cue chạy lặp 8 giờ với `resolume-sim`, ghi RAM/CPU/sai số; mục tiêu RAM không tăng > 5%, không LateDrop.
- Chaos test: rút audio device, tắt mạng, đổi IP, kill webview, đầy ổ đĩa khi autosave.
- Đóng gói: mac `.dmg` (codesign + notarize, entitlements micro/network, `NSMicrophoneUsageDescription`, `NSLocalNetworkUsageDescription`, `NSBonjourServices`); Windows NSIS (Authenticode, kiểm/cài WebView2, **thêm rule firewall** cho port OSC/HTTP/LAN trong installer, xóa khi gỡ).
- Workflow `release.yml` build artifact cho 2 OS (secret ký đặt ở GitHub, không commit).

**DoD**: selftest pass trên 2 OS; soak 8h có báo cáo số liệu; installer cài sạch trên máy mới, app khởi động < 1.5 s.

---

## C. Checklist vận hành show (đưa vào docs người dùng ở P12)
- Dùng mạng có dây hoặc Wi-Fi riêng cho show; OSC tới Resolume cùng máy dùng `127.0.0.1`.
- Đặt `latency_offset_ms` từng đích bằng selftest click-track.
- Bật backup trên máy thứ 2 và thử rút cáp mạng main trước giờ show.
- Tắt cập nhật OS / sleep / thông báo trên máy show.
