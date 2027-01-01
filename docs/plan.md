# Plan Implementasi — IOH Controller Monitoring & Real-Time Notification System (Rust + Dioxus + Tailwind CSS)

| Atribut | Detail |
| :--- | :--- |
| **Lokasi Workspace** | `/home/andrias/kerja/front_ioh_project` |
| **Dokumen Acuan** | `docs/prd-aplikasi-mobile-server-frontend-ioh-rust-dioxus-tailwind.md` (PRD v2.1 — Batch-Sync Aware) |
| **Backend Single Source** | Odoo 20 CE (`ioh_project`) di `http://192.168.2.41:6120` + Otomasi `systemd` (`teleows_pull` + `rpc_import_teleows_workorders_v2.py`) |
| **Toolchain Terdeteksi** | `rustc 1.100.0`, `cargo 1.100.0`, `dioxus-cli (dx) 0.7.10`, `node v22.22.1` (`wasm32-unknown-unknown` & `x86_64-unknown-linux-gnu` terpasang; `ANDROID_HOME`/`NDK` belum terpasang) |
| **Prinsip Non-Negotiable** | Pure Read-Only & Text-Only (tanpa form mutasi WO & tanpa galeri foto), tidak membangun ulang TeleOWS puller, Odoo hanya diakses oleh Frontend Server (LAN), retensi SQLite 30 hari, tampilan lokal WIB/UTC+7 |
| **Port Server Frontend** | **`6121`** (`http://192.168.2.41:6121` — berdampingan dengan Odoo 20 di `6120`) |
| **Service Account Sync** | Sementara menggunakan kredensial dari `.env` (produksi akan menggunakan akun khusus) |
| **Tanggal Dibuat** | 20 Desember 2026 |

---

## Ringkasan Sub-Tahap Rinci (Reviewable Tahap demi Tahap)

| Sub-Tahap | Fokus Pekerjaan | Kriteria Verifikasi Cepat | Status |
| :---: | :--- | :--- | :---: |
| **0.1** | Workspace Root + `crates/shared` (DTO, SLA countdown, WIB helper) | `cargo test -p shared` lulus 100% | `[x] Selesai` |
| **1.1** | `crates/server` Skeleton, Config `.env` (port `6121`), SQLite WAL & 30-Day Pruner | `GET /health` `200 OK` + unit test migrasi & pruning 30 hari | `[x] Selesai` |
| **1.2** | `ODOO_SERVICE_API_KEY` + `odoo_client.rs` & Auth Proxy (`/api/mobile/auth/login`, `/me`, `/logout`) | Mode `api_key` tanpa password + E2E login/me/logout lulus | `[x] Selesai` |
| **2.1** | `sync_engine.rs` (Sync `org_employees` + Delta Pull WO + Snapshot Diff) | Initial pull + delta skip + 6-case diff detector lulus 100% | `[x] Selesai` |
| **2.2** | `webhook.rs` (`POST /internal/trigger-sync`, `POST /webhooks/odoo/ioh`) + Fallback Poller + `sla_watchdog.rs` | Test HMAC valid/invalid + test proactive SLA alert + live sync 1.040 WO | `[x] Selesai` |
| **3.1** | `fanout.rs` (All-Ancestors + `user_notif_prefs` + Batch Coalescing `≤3` single / `>3` digest / `daily` silent) | Unit test fan-out, cross-RTS backup, prefs & coalescing lulus 100% | `[x] Selesai` |
| **3.2** | WebSocket Hub (`/ws/mobile/stream`) & Client REST API (`sync/status`, `dashboard`, `workorders`, `notifications`, `preferences`) | Test isolasi role RTS/ROH/PM, filter REST & live WS push lulus 100% | `[x] Selesai` |
| **4.1** | `crates/mobile` Setup Dioxus 0.7 + Tailwind CSS + `Login` + `BottomNav` + `FreshnessBar` | `dx build --platform web` + Tailwind v4 (`27 KB`) & `cargo test --workspace` lulus 0 warning | `[x] Selesai` |
| **4.2** | REST Client + WebSocket Auto-Reconnect + `NotifToast` + `SlaBadge` (Live Countdown) | `cargo test --workspace` + `wasm32` check + `dx build --platform web` (`31 KB` CSS) lulus 0 warning | `[x] Selesai` |
| **5.1** | Layar `DashboardHome` (KPI Grid 2x2 + Hierarchy Breakdown drill-down) | `cargo test --workspace` + `wasm32` + `dx build --platform web` (`35 KB` CSS) lulus 0 warning | `[x] Selesai` |
| **5.2** | Layar `WoList` (Search + 10 Quick Filter Chips + `WoCard` ≤7 indikator) | `cargo test --workspace` + `wasm32` + `dx build --platform web` (`38 KB` CSS) lulus 0 warning | `[x] Selesai` |
| **5.3** | Layar `WoDetail` Read-Only (Sticky Header + 3 Tab `Kerja`/`Site`/`Riwayat`, CM vs PLM, tanpa foto) | `cargo test --workspace` + `wasm32` + `dx build --platform web` (`41 KB` CSS) lulus 0 warning | `[x] Selesai` |
| **6.1** | Layar `NotifInbox` (badge sumber, filter batch, mark read) & `Settings` (4 toggle + filter WO + logout) | `cargo test --workspace` + `wasm32` + `dx build --platform web` (`45 KB` CSS) lulus 0 warning | `[x] Selesai` |
| **6.2** | Integrasi Hook `sync_teleows_to_odoo.sh`, Unified Production Binary (`:6121`), Systemd & Panduan Android APK | Seluruh 5 Acceptance Criteria PRD v2.1 lulus 100% (0 warning) | `[x] Selesai` |

---

## Fase 0 — Inisialisasi Cargo Workspace & Shared Domain (`crates/shared`)

**Status:** `[x] Selesai & Terverifikasi (Tahap 0.1)` — *20 Des 2026*

### Cakupan Pekerjaan
1. **Struktur Workspace (`/home/andrias/kerja/front_ioh_project/`):**
   * `Cargo.toml` (`resolver = "2"`, workspace members: `crates/shared`, `crates/server`, `crates/mobile`, shared workspace dependencies: `serde`, `serde_json`, `chrono`, `thiserror`).
   * `.env.example` (konfigurasi `SERVER_BIND`, `SQLITE_PATH`, `ODOO_BASE_URL`, `ODOO_SERVICE_LOGIN`, `ODOO_SERVICE_PASSWORD`, `INTERNAL_SYNC_SECRET`, `ODOO_WEBHOOK_SECRET`, `FALLBACK_POLL_INTERVAL_SEC`) & `.gitignore`.
2. **Domain & DTO (`crates/shared/src/`):**
   * `auth.rs`: `LoginRequest`, `LoginResponse`, `ControllerProfile`, `UserRole` (`FME`, `RTS`, `ROH`, `RSM`, `PM`, `DISPATCHER`), `EmployeeBrief`, `ProjectScope`, `RegionScope`.
   * `workorder.rs`: `WorkOrderCard` (ringkas ≤7 indikator), `WorkOrderDetail` (read-only lengkap), `SiteInfo`, `CmDetail`, `PlmDetail`, `WoScore`, `WoEvent`, `SlaBadgeState` (`OverTime`, `PotentialOverTime`, `CountdownMinutes(i64)`, `None`), helper `compute_sla_state(now_utc)` & format waktu lokal WIB.
   * `notification.rs`: `ChangeNotification`, `ChangeType` (`new_wo`, `stage_changed`, `sla_breach`, `sla_potential_breach`, `fme_reassigned`, `suspended`, `canceled`), `EventSource`, `DiffField`, `BatchDigestPayload`, `WsServerMessage` (`Single`, `BatchDigest`, `SyncStatusUpdate`, `Pong`), `NotifFilterPrefs`, `MarkReadRequest`.
   * `dashboard.rs`: `KpiSummary`, `AreaBreakdown`, `SyncFreshnessStatus`, `TriggerSyncRequest`.

### Checklist Verifikasi Fase 0
- [x] `cargo check -p shared`, `cargo test -p shared` (3/3 lulus), & `cargo check -p shared --target wasm32-unknown-unknown` lulus 100% tanpa warning.

---

## Fase 1 — Frontend Server Inti: SQLite WAL, 30-Day Pruner & Auth Proxy (`crates/server` Bagian 1)

**Status:** `[x] Selesai & Terverifikasi (Tahap 1.1 & 1.2)` — *20 Des 2026*

### Cakupan Pekerjaan
1. **SQLite WAL & Migrasi (`crates/server/src/db.rs`):**
   * `sqlx::SqlitePool` dengan `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;`.
   * Migrasi otomatis 5 tabel PRD (`org_employees`, `wo_snapshots`, `controller_notifications`, `user_notif_prefs`, `sync_state`) + tabel `user_sessions` (menyimpan token sesi client ↔ `user_id`, `employee_id`, `role`, `allowed_projects_json`, `odoo_bearer_token`, `expires_at_utc`).
   * Background task **Auto-Pruning 30 Hari** berjalan tiap 6 jam (`DELETE ... < datetime('now', '-30 days')` + `PRAGMA optimize;`).
2. **Odoo 20 LAN Client (`crates/server/src/odoo_client.rs`):**
   * Auth proxy ke `POST /api/v1/ioh/auth/login`, `GET /api/v1/ioh/auth/me`, `POST /api/v1/ioh/auth/logout`.
   * Service-account session untuk delta pull WO (`GET /api/v1/ioh/workorders?updated_since=...`, `GET /api/v1/ioh/workorders/{id}`) dan sync pohon organisasi (`POST /json/2/hr.employee/search_read` & `fm.region/search_read`).
3. **Endpoint Autentikasi & Health (`crates/server/src/routes.rs`):**
   * `GET /health`
   * `POST /api/mobile/auth/login`
   * `GET /api/mobile/auth/me`
   * `POST /api/mobile/auth/logout`

### Checklist Verifikasi Fase 1
- [x] `cargo check -p server` & `cargo test --workspace` lulus bersih tanpa warning (`shared` 3/3, `server` SQLite WAL & 30-day pruning 1/1).
- [x] Database SQLite WAL (`./data/ioh_monitor.db` + `-wal`/`-shm`) terbentuk dengan seluruh 6 tabel & index sesuai PRD §3.1; unit test pruning 30 hari menghapus data 31 hari & mempertahankan data 29 hari; live `GET http://127.0.0.1:6121/health` mengembalikan `200 OK`.
- [x] *(Tahap 1.2)* `ODOO_SERVICE_API_KEY` (prioritas #1 tanpa password di `.env` + fallback dev opsional) & Auth Proxy (`POST /api/mobile/auth/login`, `GET /me` cached/`?refresh=true`, `POST /logout` + pencabutan API key Odoo) lulus 6 skenario E2E dengan token sesi opaque `ioh_sess_*` & 0 warning.

---

## Fase 2 — Sync Engine, Trigger-Sync, Webhook Odoo & Proactive SLA Watchdog (`crates/server` Bagian 2)

**Status:** `[x] Selesai & Terverifikasi (Tahap 2.1 & 2.2)` — *20 Des 2026*

### Cakupan Pekerjaan
1. **Sync Engine & Snapshot Diff Detector (`crates/server/src/sync_engine.rs`):**
   * Sinkronisasi pohon `org_employees` dari Odoo 20 (`PM → RSM → ROH → RTS → FME` + `home_region_id`).
   * Delta pull `GET /api/v1/ioh/workorders?updated_since=<last_odoo_cursor_utc>&limit=200` (paginasi otomatis sampai `has_more == false`), lalu ambil detail untuk WO baru/berubah dan simpan ke `wo_snapshots`.
   * Bandingkan snapshot lama vs baru untuk menghasilkan daftar perubahan (`new_wo`, `stage_changed`, `sla_breach`, `fme_reassigned`, `suspended`, `canceled`) dengan `diff_json`.
   * Perbarui `sync_state` (`last_odoo_cursor_utc`, `last_server_sync_at_utc`, `last_teleows_pull_at_utc`, `last_sync_mode`, `last_sync_changed_count`, `last_sync_status`).
2. **Internal Trigger & Webhook Listener (`crates/server/src/webhook.rs`):**
   * `POST /internal/trigger-sync`: Verifikasi `X-Internal-Signature: sha256=<hmac>`; update `last_teleows_pull_at_utc` (bahkan jika `teleows_row_count == 0` agar *FreshnessBar* tetap hijau); bila `> 0`, langsung jalankan delta sync (`mode="hourly"` → normal; `mode="daily"` → `is_silent=1`).
   * `POST /webhooks/odoo/ioh`: Verifikasi `X-IOH-Signature: sha256=<hmac>` dari Odoo `fm.webhook.config` untuk aksi manual UI (`dispatch`/`reassign`/`cancel`), langsung pull detail WO terkait & deteksi diff.
3. **Fallback Poller & Proactive SLA Watchdog (`crates/server/src/sla_watchdog.rs`):**
   * Fallback Poller tiap 5 menit (konfigurabel via env).
   * SLA Watchdog tiap 60 detik memindai `wo_snapshots` aktif yang melewati `COALESCE(sla_target_at_utc, date_deadline_utc)` saat `sla_status='normal'` & `proactive_sla_alerted=0` → tandai `proactive_sla_alerted=1` dan keluarkan event `sla_potential_breach`.

### Checklist Verifikasi Fase 2
- [x] *(Tahap 2.1 & 2.2 Live)* Initial sync menarik **248 `org_employees`** & **1.040 WO** aktif dari `odoo20` (`:6120`) ke SQLite WAL dalam 53,1 detik tanpa error/duplikasi; delta pull melewati WO yang `odoo_write_date_utc`-nya tidak berubah & `detect_diff()` mendeteksi 6 tipe perubahan.
- [x] *(Tahap 2.2)* `POST /internal/trigger-sync` & `POST /webhooks/odoo/ioh` dengan HMAC invalid ditolak `401`; dengan HMAC valid memperbarui `sync_state` (termasuk `teleows_row_count == 0`) & menjalankan delta/single WO pull (`ping` → `200 pong`).
- [x] *(Tahap 2.2)* Unit test `sla_watchdog` memicu tepat 1x `sla_potential_breach` untuk WO aktif lewat `COALESCE(sla_target_at_utc, date_deadline_utc)` dan tidak mengirim ulang di scan berikutnya.

---

## Fase 3 — All-Ancestors Fan-Out, Batch Coalescing/Digest, WebSocket Hub & Client REST API (`crates/server` Bagian 3)

**Status:** `[x] Selesai & Terverifikasi (Tahap 3.1 & 3.2)` — *20 Des 2026*

### Cakupan Pekerjaan
1. **Fan-Out & Batch Coalescing Engine (`crates/server/src/fanout.rs`):**
   * Telusuri pohon `org_employees` untuk setiap WO berubah:
     * Semua atasan FME yang ditugaskan (`FME → RTS → ROH → RSM → PM`), **digabung (union)** dengan `default_rts_emp_id` site & atasan site (agar backup lintas RTS/ROH tetap memberi notifikasi ke kedua sisi!), plus `Dispatcher/NOC` yang memiliki `project_id` terkait di `allowed_projects`.
   * Evaluasi `user_notif_prefs` per penerima.
   * Simpan semua baris rincian ke `controller_notifications` (dengan `sync_batch_id` & `is_silent`).
   * Push ke WebSocket Hub:
     * `mode == "daily"` → tidak push toast (masuk Inbox silent).
     * `≤ 3 WO` → kirim pesan WSS `Single` per WO.
     * `> 3 WO` → gabungkan jadi **1 pesan WSS `BatchDigest`** (breakdown `new_wo`, `stage_changed`, `sla_breach`, `fme_reassigned`, `sample_tickets`).
2. **WebSocket Hub & Endpoint Client (`crates/server/src/routes.rs`):**
   * `GET /api/mobile/sync/status`
   * `GET /api/mobile/dashboard/summary` (KPI + breakdown per FME/RTS/Region sesuai role user login!)
   * `GET /api/mobile/workorders` (query cepat dari SQLite, terisolasi per role Controller + filter `stage`, `wo_type`, `sla_status`, `potential_overtime`, `site_priority`, `need_pg`, `impacted`, `suspended`, `cross_rts`, `rts_id`, `q`, `limit`, `offset`)
   * `GET /api/mobile/workorders/{id}` (read-only detail, terisolasi role → `403` jika di luar cakupan!)
   * `GET /api/mobile/notifications` & `POST /api/mobile/notifications/read`
   * `GET/PUT /api/mobile/preferences/notifications`
   * `GET /ws/mobile/stream?token=<BEARER>` (WebSocket real-time dengan ping/pong & broadcast `sync_status_update`).

### Checklist Verifikasi Fase 3
- [x] *(Tahap 3.2)* Uji isolasi role Controller & live WebSocket lulus 100% (`13/13` tests, 0 warning): `RTS_A` melihat tim/site-nya + backup lintas RTS (`403` untuk WO `RTS_B`); `RTS_B` melihat site-nya termasuk backup lintas RTS; `PM` melihat seluruh region terurut urgensi; WebSocket `/ws/mobile/stream` mengirim `SyncStatusUpdate` awal, `Pong`, dan push `Single`/`BatchDigest` real-time.
- [x] *(Tahap 3.1)* Uji All-Ancestors (`FME→RTS→ROH→RSM→PM` + `default_rts` lintas area + Dispatcher sesuai `allowed_projects`), filter `user_notif_prefs`, dan Batch Coalescing: 2 WO → 2 `Single`; 8 WO → tepat **1 `BatchDigest`** (format WIB) + 8 baris rincian di `controller_notifications`; `mode="daily"` → 0 WSS toast + baris `is_silent=1` di Inbox (**12/12 tests lulus, 0 warnings**).

---

## Fase 4 — Fondasi UI Dioxus 0.7 + Tailwind CSS, Auth & Live Shell (`crates/mobile` — Web + Mobile)

**Status:** `[x] Selesai & Terverifikasi (Tahap 4.1 & 4.2)` — *20 Des 2026*

### Cakupan Pekerjaan
1. **Setup Crate UI (`crates/mobile`):**
   * Dioxus `0.7` dengan feature flags `web` (default untuk preview & NOC Web) dan `mobile` (untuk build Android/iOS native).
   * Integrasi **Tailwind CSS** (`assets/tailwind.css` & `assets/main.css` / Dioxus 0.7 `asset!()`), desain *mobile-first* `360px–430px` yang tetap rapi & terpusat di layar desktop NOC.
2. **Client Layer & Global State:**
   * `api_client.rs`: Wrapper REST ke Frontend Server + WebSocket auto-reconnect client (status `🟢 Live WSS` / `🟡 Reconnecting`).
   * `state.rs`: Global Signals (`AuthSession`, `SyncFreshness`, `UnreadCount`, `ActiveToast`, `FilterPrefs`) + persistensi token sesi lokal.
3. **Komponen Shell & Login:**
   * `pages/login.rs`: Form login bersih (terhubung ke Odoo 20 via Frontend Server), pesan error informatif.
   * `components/bottom_nav.rs`: 4 Tab (`Dashboard`, `Work Orders`, `Notifikasi + Badge`, `Filter & Profil`).
   * `components/freshness_bar.rs`: Indikator hijau (`< 90 mnt`) / kuning (`> 120 mnt`) di bawah Top Bar.
   * `components/notif_toast.rs`: Banner toast 4 detik untuk `Single` & `BatchDigest` (tap → langsung navigasi ke Detail / Inbox terfilter).
   * `components/sla_badge.rs`: Badge SLA dengan **Live Countdown lokal** (update tiap menit).

### Checklist Verifikasi Fase 4
- [x] *(Tahap 4.1)* `crates/mobile` (Dioxus `0.7.10` + Tailwind CSS v4 otomatis menghasilkan `assets/tailwind.css`), `LoginPage`, `TopBar`, `FreshnessBar`, dan `BottomNav` (4 tab) lulus `cargo test --workspace` (13/13, 0 warning) & `dx build --platform web`.
- [x] *(Tahap 4.2)* REST Client penuh (`dashboard`, `workorders`, `detail`, `notifications`, `preferences`), WebSocket Auto-Reconnect (`ws_client.rs` dengan backoff 2s–15s + heartbeat `"ping"` 30 dtk + `🟢 Live WSS`), `NotifToast` (4 dtk, tap → Detail / Inbox batch), & `SlaBadge` (Live Countdown 60 dtk lokal) lulus 0 warning pada host, `wasm32`, & `dx build --platform web` (`assets/tailwind.css` `31 KB`).

---

## Fase 5 — Implementasi 3 Layar Monitoring Read-Only (`Dashboard`, `WO List`, `WO Detail`)

**Status:** `[x] Selesai & Terverifikasi (Tahap 5.1, 5.2 & 5.3)` — *20 Des 2026*

### Tahap 5.1 — `DashboardHome` (`pages/dashboard_home.rs`) *(Selesai)*
* Top Bar (Nama, Role Badge, status Live WSS) + `FreshnessBar`.
* KPI Grid 2x2: **WO Aktif**, **SLA OverTime** (+ sub-angka `+N Potensi OverTime` lokal), **Service Impacted**, **Need Backup PG**.
* **Hierarchy Breakdown:** Daftar FME bawahan (untuk RTS) atau per RTS/Region/Project dengan bar persentase `SLA OverTime` (tap langsung *drill-down* ke `WoList` terfilter).

### Tahap 5.2 — `WoList` (`pages/wo_list.rs`) *(Selesai)*
* Search bar (`site_code`, `ticket_no`, `site_name`, `alarm`, `FME`) + Quick Filter Chips horizontal (`Semua`, `SLA OverTime`, `Potensi OverTime`, `CRITICAL`, `Need PG`, `Impacted`, `Suspended`, `CM`, `PLM`, `Lintas RTS`).
* `WoCard` (maks 7 indikator, Pure Read-Only): `[CM/PLM]` + `[Site Priority]`, Proactive SLA Badge + Live Countdown, `{site_code} · {site_name}`, `{ticket_no} · 📍 {region}`, judul/alarm fallback, `👤 FME` + badge `Lintas Office`, ikon peringatan (`⚡ Need PG`, `📡 Impacted`, `⏸ Suspended`) + Stage Pill.
* Paginasi *Load More* (`limit=50`).

### Tahap 5.3 — `WoDetail` (`pages/wo_detail.rs`) *(Selesai)*
* Pure Read-Only & Text-Only (tanpa form edit & tanpa galeri foto!).
* Sticky Header (`ticket_no`, `site_code`, Stage Pill, Live SLA Countdown) + **3 Tab**:
  1. **Kerja (`Work`):** Banner alert, conditional rendering `CM` (alarm, fault level, EMS, network type, power, battery tanpa `xxx`, action taken, root cause) vs `PLM` (template, versi, render key–value read-only dari `additional_data` JSON), accordion `description`.
  2. **Site (`Site`):** Identitas site, Provinsi (`JT`/`YO`), Region/Cluster, Home Office, MC, `Default RTS`/`Default ROH`, `hub_type`, `power_type`, koordinat + tautan *Open in Google Maps*, badge `Platinum`/`VIP`/`SDP`.
  3. **Riwayat (`Timeline`):** Kronologi `events[]` dalam waktu lokal WIB (`UTC+7`), operator, reason, catatan, dan indikator teks jumlah foto lampiran di Odoo (tanpa render gambar).

### Checklist Verifikasi Fase 5
- [x] *(Tahap 5.1–5.3)* Seluruh 3 layar monitoring (`DashboardHome`, `WoList` + `WoCard`, `WoDetail` 3 Tab `Kerja`/`Site`/`Riwayat`) lulus kompilasi host, `wasm32-unknown-unknown`, & `dx build --platform web` (`41 KB` Tailwind v4 CSS, 0 warning): *mobile-first* `max-w-md` tanpa overflow, conditional rendering `CM` (battery tanpa `xxx`) vs `PLM` (`additional_data` JSON key-value), 0 tombol mutasi, & 0 render gambar foto (text-only `attachment_count`).

---

## Fase 6 — Notification Inbox, Filter Preferensi, Hook Otomasi & Packaging Production

**Status:** `[x] Selesai & Terverifikasi 100% (Tahap 6.1 & 6.2 — Seluruh 14 Sub-Tahap Rampung)` — *20 Des 2026*

### Tahap 6.1 — `NotifInbox` & `Settings` *(Selesai)*
* `pages/notif_inbox.rs`: Daftar notifikasi perubahan WO dengan label sumber (`Batch Sync`, `Live`, `Proactive SLA`, `Daily Reconcile`), filter `Unread Only` & `sync_batch_id`, tombol *Tandai Semua Dibaca*, tap item → `WoDetail`.
* `pages/settings.rs`: Profil Controller + hierarki, 4 toggle preferensi (`Hanya SLA OverTime`, `Aktifkan Peringatan Dini SLA Lokal`, `Hanya Site CRITICAL`, `Hanya Service Impacted`), filter tipe WO (`CM`/`PLM`), keterangan retensi 30 hari, tombol Logout.

### Tahap 6.2 — Integrasi Akhir, Systemd Server & Mobile Android Build *(Selesai)*
* **Integrasi Hook Batch Sync:** Menambahkan helper non-blocking opsional `notify_frontend_sync` (HMAC-SHA256) di `/home/andrias/odoo-dev/odoo20/teleows/sync_teleows_to_odoo.sh` (aktif hanya bila `FRONTEND_TRIGGER_URL` & `INTERNAL_SYNC_SECRET` diisi di `.sync.env`, tetap mengabari `0` baris agar `FreshnessBar` selalu hijau).
* **Unified Production Server:** `crates/server` menyajikan static Web WASM + Tailwind bundle (`WEB_DIST_DIR=./web_dist`, SPA fallback `index.html`) sekaligus API & WebSocket di **1 port (`:6121`)** + `scripts/build_production.sh` + `deploy/ioh-monitor-server.service`.
* **Mobile Android Build:** Panduan lengkap instalasi Android SDK/NDK + `dx bundle --platform android --release` tersedia di `docs/deployment_and_android_guide.md`.
* **Verifikasi 5 Acceptance Criteria PRD v2.1:** Semua 5 kriteria lulus 100% (`cargo test --workspace` 13/13, `wasm32` check, `web_dist` unified server `GET /` `200 OK`, `0 img renders`, 0 warning).

---

## Keputusan Final User (Terkunci — 20 Des 2026)
1. **Port Server Frontend:** **`6121`** (`http://192.168.2.41:6121`).
2. **Service Account Sync:** Sementara memakai kredensial di `.env` (produksi akan menggunakan akun khusus).
3. **Alur Eksekusi:** Bertahap per sub-tahap rinci (`0.1 → 1.1 → 1.2 → ... → 6.2`) dengan verifikasi & review pada setiap tahap.
