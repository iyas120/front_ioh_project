# Build Progress & AI Agent Handoff Log — `front_ioh_project`

> **Tujuan Dokumen:** Log progres lengkap dan konteks arsitektur proyek **IOH Controller Monitoring & Real-Time Notification System**. Seluruh **14 sub-tahap (`0.1` s.d. `6.2`) telah SELESAI 100% & TERVERIFIKASI**.

| Atribut | Nilai |
| :--- | :--- |
| **Workspace Root** | `/home/andrias/kerja/front_ioh_project` |
| **Acuan PRD** | `docs/prd-aplikasi-mobile-server-frontend-ioh-rust-dioxus-tailwind.md` (**v2.1 — Batch-Sync Aware**) |
| **Rencana Bertahap** | `docs/plan.md` (**14 sub-tahap**: `0.1` s.d. `6.2`) |
| **Toolchain Host** | `rustc 1.100.0`, `cargo 1.100.0`, `dx 0.7.10`, `node v22.22.1`, targets: `x86_64-unknown-linux-gnu`, `wasm32-unknown-unknown` *(Catatan: `ANDROID_HOME` & `ANDROID_NDK_HOME` belum terpasang)* |
| **Status Saat Ini** | **PROYEK 100% SELESAI — Seluruh Fase 0–6 (`0.1` s.d. `6.2`) TERVERIFIKASI (13/13 tests, 0 warnings, 5/5 PRD Acceptance Criteria Lulus)** |
| **Tahap Berikutnya** | **Siap Deploy Produksi (`scripts/build_production.sh` & `docs/deployment_and_android_guide.md`)** |
| **Pembaruan Terakhir** | 20 Desember 2026 |

---

## 1. Aturan & Keputusan Terkunci (Non-Negotiable — Jangan Diubah Tanpa Izin User)

1. **Port Frontend Server:** **`6121`** (`SERVER_BIND=0.0.0.0:6121`, berdampingan dengan Odoo 20 di port `6120`).
2. **Auth Server → Odoo 20:**
   * **Prioritas #1:** **`ODOO_SERVICE_API_KEY`** (native Odoo 20 `res.users.apikeys`, `scope='rpc'`) agar tidak perlu menaruh password di `.env`. Satu API key bekerja di `/api/v1/ioh/*` maupun native `/json/2/<model>/<method>`.
   * **Fallback Dev Opsional:** `ODOO_SERVICE_LOGIN` / `ODOO_SERVICE_PASSWORD` hanya dipakai jika `ODOO_SERVICE_API_KEY` kosong (tahap produksi wajib pakai akun/API key khusus).
3. **Pure Read-Only & Text-Only (MVP):**
   * **DILARANG** membuat form mutasi WO (`Accept`/`Depart`/`Arrive`/`Complete`/`PATCH`) atau fitur render/upload foto di web & mobile. Cukup tampilkan `attachment_count` sebagai teks.
4. **DILARANG Membangun Ulang TeleOWS Ingestion:**
   * Otomasi pull TeleOWS & impor XML-RPC ke Odoo 20 sudah berjalan di host via `systemd`:
     * `/usr/local/bin/teleows_pull`
     * `/home/andrias/odoo-dev/odoo20/teleows/sync_teleows_to_odoo.sh` (`hourly` tiap 60 mnt via `ioh-teleows-sync.timer`, `daily` 01:15 via `ioh-teleows-reconcile.timer`)
     * `/home/andrias/odoo-dev/odoo20/teleows/rpc_import_teleows_workorders_v2.py` (sudah punya *delta check* `change_time` vs `x_source_changed_at` & `skip_wo_webhook=True`, sehingga `write_date` Odoo bersih untuk `updated_since`).
5. **Isolasi 3-Tier & Keamanan Sesi:**
   * Mobile/Web hanya bicara ke Frontend Server (`:6121`). Odoo 20 (`:6120`) hanya diakses oleh Frontend Server di LAN.
   * Client menerima **opaque session token (`ioh_sess_<uuid>`)**; raw Odoo Bearer API key disimpan terpisah di tabel SQLite `user_sessions`.
6. **Standar Kualitas Rust 1.100:**
   * Cargo 1.100 mengaktifkan lint `cargo::unused_dependencies` & `unused_workspace_dependencies` secara default. Tambah dependency hanya saat benar-benar dipakai agar build selalu **0 warning**.
7. **Alur Kerja Bertahap:**
   * Eksekusi **1 sub-tahap rinci per giliran** (`2.1` → `2.2` → `3.1` → ...), verifikasi penuh via test/smoke test, update `docs/plan.md` & `build.md`, lalu tunggu konfirmasi user.

---

## 2. Inventaris Struktur & File yang Sudah Dibangun

```text
/home/andrias/kerja/front_ioh_project/
├── Cargo.toml                  # Workspace members: crates/shared, crates/server, crates/mobile
├── .env.example                # Template env (SERVER_BIND=0.0.0.0:6121, ODOO_SERVICE_API_KEY prioritas #1)
├── .env                        # Env dev lokal (GITIGNORED — JANGAN di-commit / dicetak rahasianya)
├── .gitignore
├── build.md                    # Dokumen log progres & handoff AI ini
├── docs/
│   ├── prd-aplikasi-mobile-server-frontend-ioh-rust-dioxus-tailwind.md
│   ├── plan.md                 # Rencana detail 14 sub-tahap (0.1 s.d. 6.2 — 100% Selesai)
│   └── deployment_and_android_guide.md # Panduan deploy produksi, API Key, systemd & Android APK
├── scripts/
│   └── build_production.sh     # Build release Web WASM + sync web_dist/ + build release server
├── deploy/
│   └── ioh-monitor-server.service # Template unit systemd untuk Frontend Server (:6121)
├── web_dist/                   # Static Dioxus Web WASM + Tailwind bundle dilayani di '/' (GITIGNORED)
├── data/
│   └── ioh_monitor.db          # SQLite WAL 30-day rolling cache (GITIGNORED)
└── crates/
    ├── shared/                 # Crate DTO & domain bersama (kompatibel x86_64 & wasm32)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs          # Re-exports + 3 unit tests
    │       ├── auth.rs         # UserRole, LoginRequest/Response, ControllerProfile, EmployeeProfile, UserScope
    │       ├── workorder.rs    # WorkOrderCard, WorkOrderDetail, SiteInfo, CmDetail, PlmDetail, WoScore, WoEvent,
    │       │                   # SlaDisplayState::compute(), format_utc_as_wib(), clean_battery_display()
    │       ├── notification.rs # ChangeType, EventSource, DiffField, ChangeNotification, BatchDigestPayload,
    │       │                   # WsServerMessage (Single|BatchDigest|SyncStatusUpdate|Pong), NotifFilterPrefs
    │       └── dashboard.rs    # SyncFreshnessStatus, KpiSummary, AreaBreakdown, TriggerSyncRequest/Response
    └── server/                 # Frontend Server (Axum 0.8 + Tokio + SQLx SQLite WAL + Reqwest rustls)
        ├── Cargo.toml
        └── src/
            ├── main.rs         # Bootstrap tracing, SQLite WAL, verify_service_auth, Pruner + Fallback Poller + SLA Watchdog, Axum :6121
            ├── config.rs       # AppConfig::from_env() + odoo_auth_mode() ("api_key" | "login_fallback")
            ├── db.rs           # init_pool (WAL + FK), 6 tabel + index, prune_old_records, get_sync_freshness,
            │                   # session CRUD, org_employees & wo_snapshots upsert/query + 1 unit test SQLite pruning
            ├── odoo_client.rs  # OdooClient (auth, fetch_org_employees JSON-2, fetch_workorders_page, fetch_workorder_detail)
            ├── auth_routes.rs  # api_error, extract_bearer_token, require_session, login/me/logout handlers
            ├── sync_engine.rs  # sync_org_employees, run_delta_sync (is_initial_seed), sync_single_workorder, detect_diff + 2 tests
            ├── fanout.rs       # OrgTree all-ancestors + cross-RTS + Dispatcher, user_notif_prefs, Batch Coalescing + 3 tests
            ├── ws_hub.rs       # Multi-device WsHub + GET /ws/mobile/stream?token=... (SyncStatusUpdate, Pong, push)
            ├── mobile_routes.rs# Role-scoped Client REST API (sync/status, dashboard, workorders, notifications, prefs) + 1 E2E test
            ├── webhook.rs      # HMAC-SHA256 verify, POST /internal/trigger-sync & POST /webhooks/odoo/ioh + 2 tests
            └── sla_watchdog.rs # scan_proactive_sla (atomic guard) & 60s background watchdog loop + 1 test
    └── mobile/                 # Frontend UI Mobile-First & Web NOC (Dioxus 0.7.10 + Tailwind CSS v4)
        ├── Cargo.toml          # Features: default=["web"], web, mobile (wasm32 gloo-net/storage + native reqwest)
        ├── Dioxus.toml         # Konfigurasi aplikasi Web/Mobile Dioxus 0.7
        ├── tailwind.css        # Input Tailwind v4 (@import "tailwindcss"; @source "./src";)
        ├── assets/tailwind.css # Output CSS terkompilasi otomatis oleh dx 0.7
        └── src/
            ├── main.rs         # App root, session restore, AuthenticatedShell, mount WS + 60s clock + NotifToast
            ├── state.rs        # AppContext, NavTab, WsConnState, ActiveToast, data_revision, clock_tick
            ├── api.rs          # Full REST Client (auth, sync, dashboard, workorders, detail, notifs, prefs) + ws_stream_url
            ├── ws_client.rs    # WebSocket auto-reconnect (backoff 2s–15s, 30s ping) + 4s toast timer + 60s clock
            ├── pages/
            │   ├── mod.rs
            │   ├── login.rs          # Form Login Odoo 20 mobile-first
            │   ├── dashboard_home.rs # KPI Grid 2x2 + CRITICAL/Suspended + Hierarchy Breakdown drill-down
            │   ├── wo_list.rs        # Search + 10 Quick Filter Chips + drill-down banner + Load More pagination
            │   ├── wo_detail.rs      # Sticky Header + 3 Tab (Kerja/Site/Riwayat), CM vs PLM, Maps link, text-only
            │   ├── notif_inbox.rs    # Inbox 30 hari: badge sumber/tipe, Unread/Batch filter, mark read, tap->Detail
            │   └── settings.rs       # Profil hierarki, 4 toggle preferensi, filter CM/PLM, info retensi 30h, Logout
            └── components/
                ├── mod.rs
                ├── top_bar.rs       # Nama, Role Badge, status Live WSS / Reconnecting / Offline
                ├── freshness_bar.rs # Bar status freshness hijau (<90m) / biru / kuning (>120m) / merah
                ├── bottom_nav.rs    # Navigasi bawah 4 tab + badge unread merah
                ├── notif_toast.rs   # Banner toast 4 dtk (Single -> Detail, BatchDigest -> Inbox batch)
                ├── sla_badge.rs     # Proactive SLA Badge dengan Live Countdown lokal tiap 60 dtk
                └── wo_card.rs       # Kartu WO ringkas read-only (<=7 indikator, cross-RTS/office badge)
```

---

## 3. Skema SQLite Aktif (`crates/server/src/db.rs`)

Mode: `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;`.

| Tabel | Tujuan | Retensi |
| :--- | :--- | :--- |
| `org_employees` | Cache pohon organisasi Odoo (`employee_id`, `user_id`, `name`, `external_code`, `role`, `parent_employee_id`, `home_region_id`, `updated_at_utc`) | Disinkronkan berkala |
| `wo_snapshots` | Cache snapshot WO lengkap (`payload_json`) + kolom terindeks (`stage_code`, `sla_status`, `sla_target_at_utc`, `date_deadline_utc`, `proactive_sla_alerted`, `site_code`, `site_priority`, `default_rts_emp_id`, `assigned_fme_ids_json`, `suspend_state`, `need_backup_pg`, `impacted_service`, `odoo_write_date_utc`, `cached_at_utc`) | **30 hari** (auto-prune tiap 6 jam) |
| `controller_notifications` | Inbox perubahan per Controller (`recipient_user_id`, `sync_batch_id`, `task_id`, `ticket_no`, `event_source`, `change_type`, `is_silent`, `summary_text`, `diff_json`, `is_read`, `created_at_utc`) | **30 hari** (auto-prune tiap 6 jam) |
| `user_notif_prefs` | Preferensi filter notifikasi per `user_id` (`only_sla_overtime`, `only_critical_site`, `only_impacted_service`, `enable_proactive_sla_alert`, `muted_stages_json`, `wo_types_json`) | Permanen |
| `sync_state` | Key–value freshness tracker (`last_odoo_cursor_utc`, `last_server_sync_at_utc`, `last_teleows_pull_at_utc`, `last_sync_mode`, `last_sync_changed_count`, `last_sync_status`) | Permanen |
| `user_sessions` | Mapping opaque client token (`ioh_sess_*`) → `user_id`, `employee_id`, `primary_role`, `allowed_projects_json`, `profile_json`, `odoo_bearer_token`, `expires_at_utc` | Dihapus saat logout / expired |

---

## 4. Endpoint HTTP yang Sudah Aktif di `:6121`

| Method | Path | Auth | Status |
| :--- | :--- | :--- | :---: |
| `GET` | `/health` | Public | ✅ Aktif (`db_ok`, `web_ui_enabled`, `odoo_auth_mode`, `org_employees_count`, `wo_snapshots_count`, `retention_days`, `sync_status`) |
| `GET` | `/` (SPA Fallback) | Public | ✅ Aktif (menyajikan Dioxus Web WASM + Tailwind UI dari `WEB_DIST_DIR=./web_dist`) |
| `POST` | `/internal/trigger-sync` | HMAC `X-Internal-Signature` | ✅ Aktif (update freshness + delta pull instan; zero-row safe) |
| `POST` | `/webhooks/odoo/ioh` | HMAC `X-IOH-Signature` | ✅ Aktif (handle `ping`, `dispatch`, `reassign`, `cancel` via `sync_single_workorder`) |
| `POST` | `/api/mobile/auth/login` | Public | ✅ Aktif (proxy ke Odoo `/api/v1/ioh/auth/login`, terbitkan `ioh_sess_*`) |
| `GET` | `/api/mobile/auth/me` | Bearer `ioh_sess_*` | ✅ Aktif (dari cache SQLite; mendukung `?refresh=true` ke Odoo) |
| `POST` | `/api/mobile/auth/logout` | Bearer `ioh_sess_*` | ✅ Aktif (revoke Odoo API key + hapus sesi SQLite + tutup koneksi WS token) |
| `GET` | `/api/mobile/sync/status` | Bearer `ioh_sess_*` | ✅ Aktif (`SyncFreshnessStatus`) |
| `GET` | `/api/mobile/dashboard/summary` | Bearer `ioh_sess_*` | ✅ Aktif (KPI + breakdown `fme` untuk RTS / `rts` untuk ROH–PM + `sync_status`) |
| `GET` | `/api/mobile/workorders` | Bearer `ioh_sess_*` | ✅ Aktif (isolasi role + 12 filter + search + sort urgensi + pagination) |
| `GET` | `/api/mobile/workorders/{id}` | Bearer `ioh_sess_*` | ✅ Aktif (read-only & text-only; `403` jika di luar cakupan role) |
| `GET` | `/api/mobile/notifications` | Bearer `ioh_sess_*` | ✅ Aktif (Inbox per user + `?unread_only=&sync_batch_id=&limit=`) |
| `POST` | `/api/mobile/notifications/read` | Bearer `ioh_sess_*` | ✅ Aktif (tandai sebagian/semua dibaca) |
| `GET/PUT` | `/api/mobile/preferences/notifications` | Bearer `ioh_sess_*` | ✅ Aktif (baca & simpan 6 filter preferensi notifikasi) |
| `WS` | `/ws/mobile/stream?token=<tok>` | Query/Bearer `ioh_sess_*` | ✅ Aktif (multi-device Hub, `SyncStatusUpdate` awal, `Pong`, push `Single`/`BatchDigest`) |

---

## 5. Kontrak Backend Odoo 20 (`ioh_project` di `:6120`) untuk Tahap Berikutnya

Semua endpoint berikut sudah terverifikasi aktif di modul `/home/andrias/odoo-dev/odoo20/dev-addons/ioh_project` (dokumentasi lengkap ada di `/home/andrias/kerja/ioh_project/manual.md` & `csv_to_odoo_api_mapping.md`):

* **Auth & Profile:** `POST /api/v1/ioh/auth/login`, `GET /api/v1/ioh/auth/me`, `POST /api/v1/ioh/auth/logout`
* **Pull WO Incremental:**
  * `GET /api/v1/ioh/workorders?updated_since=<ISO_UTC>&limit=200&offset=0&order=write_date_asc`
    * Response: `{"ok": true, "meta": {"total", "count", "limit", "offset", "has_more", "server_time_utc"}, "items": [...]}`
  * `GET /api/v1/ioh/workorders/<task_id_or_ticket_no>`
    * Response: `{"ok": true, "workorder": {id, ticket_no, site, cm, plm, score, events, attachments, ...}}`
* **Pull Org Hierarchy (Native Odoo 20 JSON-2 API dengan Bearer `scope='rpc'` yang sama):**
  * `POST /json/2/hr.employee/search_read`
    * Body: `{"domain": [], "fields": ["id", "name", "user_id", "job_id", "parent_id", "x_external_code", "x_home_region_id"]}`
  * `POST /json/2/fm.region/search_read`
    * Body: `{"domain": [], "fields": ["id", "code", "name", "level", "parent_id", "manager_id"]}`

---

## 6. Log Progres Eksekusi & Verifikasi

### ✅ Tahap 0.1 — Workspace Root & `crates/shared` *(20 Des 2026)*
* Dibuat: `Cargo.toml`, `.env.example`, `.gitignore`, dan `crates/shared` (`auth.rs`, `workorder.rs`, `notification.rs`, `dashboard.rs`, `lib.rs`).
* Verifikasi:
  * `cargo test -p shared` → **3/3 lulus**, 0 warning.
  * `cargo check -p shared --target wasm32-unknown-unknown` → **lulus**, 0 warning.

### ✅ Tahap 1.1 — `crates/server` Skeleton, Config `.env`, SQLite WAL & 30-Day Pruner *(20 Des 2026)*
* Dibuat: `crates/server/Cargo.toml`, `config.rs`, `db.rs`, `main.rs`, dan `.env` dev lokal (port `6121`).
* Verifikasi:
  * `cargo test --workspace` → **4/4 lulus** (termasuk `test_migrations_and_30_day_pruning`: data 31 hari terhapus, data 29 hari aman), 0 warning.
  * Live smoke test `GET http://127.0.0.1:6121/health` → `200 OK`, SQLite WAL (`-wal`, `-shm`) aktif, graceful shutdown bersih.

### ✅ Tahap 1.2 — `ODOO_SERVICE_API_KEY`, `odoo_client.rs` & Auth Proxy *(20 Des 2026)*
* Dibuat/diperbarui: `ODOO_SERVICE_API_KEY` sebagai prioritas #1 di `config.rs` & `.env.example`, `odoo_client.rs`, session CRUD di `db.rs`, `auth_routes.rs`, dan wiring di `main.rs`.
* Verifikasi:
  * `cargo test --workspace && cargo build -p server` → **4/4 lulus**, 0 warning.
  * E2E test terisolasi (6 skenario dengan mock Odoo API di port temporer): `auth_mode="api_key"` tanpa password di env, `/health`, `/me` tanpa token (`401`), `/login` password salah (`401`), `/login` valid (`200` + `ioh_sess_*`), `/me` cached & `?refresh=true` (`200`), dan `/logout` mencabut sesi lokal + Odoo API key (`401` setelahnya) — **100% lulus**.

### ✅ Tahap 2.1 — `sync_engine.rs` (Sync `org_employees` + Delta Pull WO + Snapshot Diff Detector) *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/server/src/odoo_client.rs`: `fetch_org_employees()` (`POST /json/2/hr.employee/search_read`, aman menghadapi `false` dari Odoo ORM via `OdooM2o`/`OdooStr`), `fetch_workorders_page()` (`GET /api/v1/ioh/workorders?updated_since=...`), `fetch_workorder_detail()` (`GET /api/v1/ioh/workorders/{id}` → `shared::WorkOrderDetail`, text-only hanya simpan `attachment_count`).
  * `crates/server/src/db.rs`: `SnapshotBrief`, `count_org_employees`, `get_sync_state_value`, `set_sync_state_value`, `upsert_org_employee`, `load_wo_snapshot_brief`, `upsert_wo_snapshot` (reset `proactive_sla_alerted` bila target SLA atau stage berubah).
  * `crates/server/src/sync_engine.rs`: `DetectedWoChange`, `SyncRunReport`, `sync_org_employees()`, `run_delta_sync()` (skip fetch detail bila `odoo_write_date_utc` tidak berubah), & `detect_diff()` untuk 6 tipe perubahan (`NewWo`, `Canceled`, `SlaBreach`, `Suspended`, `FmeReassigned`, `StageChanged`).
  * `crates/server/src/main.rs`: wire `mod sync_engine;` & tampilkan `org_employees_count` pada `GET /health`.
* Verifikasi:
  * `cargo test --workspace && cargo build -p server` → **6/6 lulus**, **0 warning**:
    * `shared`: 3/3 lulus.
    * `server`: `db::tests::test_migrations_and_30_day_pruning`, `sync_engine::tests::test_detect_all_six_change_types`, dan `sync_engine::tests::test_run_delta_sync_with_mock_odoo` (3 siklus: initial 3 org + 2 WO → Run 2 skip 2 unchanged → Run 3 deteksi `[StageChanged, SlaBreach]`).

### ✅ Tahap 2.2 — `webhook.rs`, Fallback Poller & `sla_watchdog.rs` *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/server/Cargo.toml`: tambah `hmac`, `sha2`, `hex`.
  * `crates/server/src/sync_engine.rs`: tambah `sync_single_workorder()` untuk pull instan dari webhook manual Odoo.
  * `crates/server/src/webhook.rs`: verifikasi HMAC-SHA256 constant-time (`sha256=<hex>`), `POST /internal/trigger-sync` (always update `last_teleows_pull_at_utc` walau `teleows_row_count == 0`, pakai `sync_lock`), dan `POST /webhooks/odoo/ioh` (`ping` → `pong`, event WO → `sync_single_workorder`).
  * `crates/server/src/sla_watchdog.rs`: `scan_proactive_sla()` dengan atomic guard `proactive_sla_alerted = 1` + background loop 60 detik.
  * `crates/server/src/main.rs`: tambah `sync_lock` di `AppState`, spawn Fallback Poller (`FALLBACK_POLL_INTERVAL_SEC`) & SLA Watchdog (`SLA_WATCHDOG_INTERVAL_SEC`), dan daftar route webhook.
* Verifikasi:
  * `cargo test --workspace && cargo build -p server` → **9/9 lulus**, **0 warning** (`shared` 3/3, `server` 6/6 termasuk `test_hmac_signature_verification`, `test_trigger_sync_and_odoo_webhook_hmac`, `test_sla_watchdog_triggers_once_and_respects_filters`).
  * Live E2E test terisolasi terhadap Odoo 20 (`:6120`) pada port temporer `:16122`:
    * Initial sync sukses menarik **248 `org_employees`** & **1.040 WO** dalam 53,1 detik (`last_sync_status="ok"`, 0 error).
    * `/internal/trigger-sync` HMAC invalid → `401`; HMAC valid `teleows_row_count=0` → `200` memperbarui `last_teleows_pull_at_utc`; `/webhooks/odoo/ioh` `ping` HMAC valid → `200 pong`.

### ✅ Tahap 3.1 — `fanout.rs` (All-Ancestors, `user_notif_prefs` & Batch Coalescing) *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/server/src/db.rs`: tambah `OrgEmployeeRow`, `load_all_org_employees`, `load_dispatcher_project_scopes`, `load_user_notif_prefs`, `save_user_notif_prefs`, `insert_notification`.
  * `crates/server/src/fanout.rs`:
    * `OrgTree::resolve_recipients()`: telusuri semua atasan FME (`FME → RTS → ROH → RSM → PM`, anti-cycle) **union** `default_rts_emp_id` site & atasannya (menangkap backup lintas RTS/ROH) + Dispatcher sesuai `allowed_projects`.
    * `should_notify()`: evaluasi 6 filter preferensi (`wo_types`, `muted_stages`, `enable_proactive_sla_alert`, `only_sla_overtime`, `only_critical_site`, `only_impacted_service`).
    * `process_changes()` & `build_batch_digest()`: simpan ke `controller_notifications` lalu koalesensikan payload WSS (`mode="daily"` → `is_silent=1` & 0 toast; `≤3` → `Single`; `>3` → 1 `BatchDigest` dalam format jam WIB).
  * `crates/server/src/sync_engine.rs`, `webhook.rs`, `sla_watchdog.rs`, `main.rs`: tambah `is_initial_seed` pada `SyncRunReport` (mencegah banjir notif saat hidrasi awal DB kosong) dan hubungkan `fanout::process_changes()` ke seluruh 4 sumber event (`TriggerSync`/`DailyReconcile`, `Webhook`, `FallbackPoll`, `SlaWatchdog`).
* Verifikasi:
  * `cargo test --workspace && cargo build -p server` → **12/12 lulus, 0 warning** (`shared` 3/3, `server` 9/9 termasuk `test_all_ancestors_and_cross_rts_backup_plus_dispatcher`, `test_user_notif_prefs_filtering`, dan `test_batch_coalescing_single_digest_and_daily_silent`).

### ✅ Tahap 3.2 — WebSocket Hub & Client REST API Role-Scoped *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/server/Cargo.toml`: aktifkan `axum` feature `ws`, tambah `futures-util`, dan `tokio-tungstenite` di `[dev-dependencies]`.
  * `crates/server/src/ws_hub.rs`: `WsHub` multi-device per `user_id`, route `GET /ws/mobile/stream?token=...` (push `SyncStatusUpdate` awal, balas `"ping"` → `Pong`, terima `Single`/`BatchDigest`), dan `disconnect_token` saat logout.
  * `crates/server/src/db.rs`: tambah `load_all_wo_details`, `load_wo_detail_by_id`, `list_notifications_for_user`, `count_unread_notifications`, `mark_notifications_read`.
  * `crates/server/src/mobile_routes.rs`: `ControllerScope` (BFS subtree `org_employees` + `allowed_projects` + visibilitas cross-RTS backup) & 7 endpoint Client REST API (`sync/status`, `dashboard/summary`, `workorders`, `workorders/{id}`, `notifications`, `notifications/read`, `GET/PUT preferences/notifications`).
  * `crates/server/src/main.rs`, `auth_routes.rs`, `webhook.rs`, `sla_watchdog.rs`: wire `WsHub` ke seluruh event producer (`dispatch_fanout` & `broadcast_sync_status`) serta registrasi seluruh route.
* Verifikasi:
  * `cargo test --workspace && cargo build -p server` → **13/13 lulus, 0 warning** (`shared` 3/3, `server` 10/10 termasuk `test_role_isolation_rest_api_and_websocket_push` yang memvalidasi isolasi `RTS_A`/`RTS_B`/cross-RTS/`PM`, `403`, filter query, dashboard KPI/breakdown, preferences, serta live WebSocket push & inbox read).

### ✅ Tahap 4.1 — `crates/mobile` Setup Dioxus 0.7 + Tailwind CSS + Shell UI *(20 Des 2026)*
* Dibuat/diperbarui:
  * Workspace `Cargo.toml` + `crates/mobile/{Cargo.toml, Dioxus.toml, tailwind.css, assets/tailwind.css}`.
  * `crates/mobile/src/state.rs` (`AppContext`, `NavTab`), `src/api.rs` (auto-detect `http://<host>:6121` saat `dx serve` atau relative origin saat dilayani dari `:6121`, persistensi token `LocalStorage`, `login`/`fetch_me`/`fetch_sync_status`/`logout`).
  * `src/pages/login.rs`, `src/components/{top_bar.rs, freshness_bar.rs, bottom_nav.rs}`, `src/main.rs` (shell *mobile-first* `max-w-md` terpusat rapi di desktop NOC, Pure Read-Only).
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning** (kompilasi penuh `shared`, `server`, `mobile`).
  * `cd crates/mobile && dx build --platform web` → **lulus sukses**, Tailwind v4 otomatis terkompilasi ke `assets/tailwind.css` (`27 KB`), output Web WASM di `target/dx/mobile/debug/web/public`.

### ✅ Tahap 4.2 — REST Client Penuh, WebSocket Auto-Reconnect, `NotifToast` & `SlaBadge` *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/mobile/Cargo.toml`: aktifkan `gloo-net` feature `websocket`, tambah `gloo-timers` (`futures`) & `futures-util` khusus `wasm32`.
  * `crates/mobile/src/state.rs`: tambah `WsConnState`, `ActiveToast` (`Single`/`BatchDigest`), `selected_wo_id`, `wo_filter`, `notif_batch_filter`, `data_revision`, `clock_tick`, dan helper navigasi.
  * `crates/mobile/src/api.rs`: tambah `WoFilterParams::to_query_string()`, `ws_stream_url()`, serta seluruh client REST (`fetch_dashboard_summary`, `fetch_workorders`, `fetch_workorder_detail`, `fetch_notifications`, `mark_notifications_read`, `fetch_notif_prefs`, `save_notif_prefs`).
  * `crates/mobile/src/ws_client.rs`: loop WebSocket auto-reconnect (exponential backoff 2s → 15s + heartbeat `"ping"` 30 dtk), auto-dismiss toast 4 dtk, dan ticker jam 60 dtk.
  * `crates/mobile/src/components/{notif_toast.rs, sla_badge.rs, top_bar.rs}` & `src/main.rs`: pasang `NotifToast`, `SlaBadge` Live Countdown, indikator `🟢 Live WSS` / `🟡 Reconnecting`, dan ambil `unread_count` awal saat login/restore sesi.
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning**.
  * `cargo check -p mobile --target wasm32-unknown-unknown` → **lulus, 0 warning**.
  * `cd crates/mobile && dx build --platform web` → **berhasil**, Tailwind CSS v4 terkompilasi ke `assets/tailwind.css` (`31 KB`).

### ✅ Tahap 5.1 — Layar `DashboardHome` (KPI Grid 2x2 & Hierarchy Breakdown Drill-Down) *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/mobile/src/pages/dashboard_home.rs`:
    * Auto-fetch `/api/mobile/dashboard/summary` + auto-refresh saat `ctx.data_revision` bertambah (dari WSS) + tombol Refresh manual & sinkronisasi `FreshnessBar`.
    * **KPI Grid 2x2:** `WO Aktif` (`CM/PLM`), `SLA OverTime` (`bg-red-50` + sub-pill klik terpisah `+N Potensi OverTime` lokal), `Service Impacted`, `Need Backup PG`, ditambah strip cepat `Site CRITICAL` & `Suspended`.
    * **Hierarchy Breakdown:** judul & entitas adaptif per role (`Tim FME Bawahan` untuk RTS; `Breakdown per RTS / Area` untuk ROH/RSM/PM/NOC), badge `OverTime`/`Potensi`/`Lintas RTS`, progress bar persentase, dan tap langsung *drill-down* ke `WoList` terfilter (`fme_id`/`rts_id` + `stage="active"`).
  * `crates/mobile/src/pages/mod.rs` & `src/main.rs`: pasang `DashboardHome` pada tab `NavTab::Dashboard`.
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning**.
  * `cargo check -p mobile --target wasm32-unknown-unknown` → **lulus, 0 warning**.
  * `cd crates/mobile && dx build --platform web` → **berhasil**, Tailwind CSS v4 terkompilasi ke `assets/tailwind.css` (`35 KB`).

### ✅ Tahap 5.2 — Layar `WoList` & `WoCard` (Search, 10 Chips, Pagination) *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/mobile/src/components/wo_card.rs`: kartu WO *mobile-first* Pure Read-Only (maks 7 indikator: `[CM/PLM]`, `[Site Priority]`, `SlaBadge` Live Countdown, `{site_code} · {site_name}`, `{ticket_no} · 📍 {region}`, `display_title`, `👤 FME` + badge `Lintas RTS`/`Lintas Office` + `⚡PG`/`📡`/`⏸` + Stage Pill).
  * `crates/mobile/src/pages/wo_list.rs`: Search bar + 10 Quick Filter Chips horizontal (`Semua`, `SLA OverTime`, `Potensi OverTime`, `CRITICAL`, `Need PG`, `Impacted`, `Suspended`, `CM`, `PLM`, `Lintas RTS`), banner reset drill-down dari Dashboard, auto-refresh saat WSS update, dan paginasi *Load More* (`+50`).
  * `crates/mobile/src/main.rs`, `pages/mod.rs`, `components/mod.rs`: pasang `WoList` di tab `NavTab::WorkOrders` & bersihkan `#[allow(dead_code)]`.
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning**.
  * `cargo check -p mobile --target wasm32-unknown-unknown` → **lulus, 0 warning**.
  * `cd crates/mobile && dx build --platform web` → **berhasil**, Tailwind CSS v4 terkompilasi ke `assets/tailwind.css` (`38 KB`).

### ✅ Tahap 5.3 — Layar `WoDetail` Read-Only & Text-Only (3 Tab `Kerja`/`Site`/`Riwayat`) *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/mobile/src/pages/wo_detail.rs`:
    * Sticky Header (`[CM/PLM]`, Stage Pill, `SlaBadge` Live Countdown, `ticket_no`, `{site_code} · {site_name}`, segmented 3-tab switcher).
    * **Tab `Kerja`:** alert banner (`📡 Impacted`, `⚡ Need PG`, `⏸ Suspended`, `🔗 Dependency`), penugasan & jadwal dalam **WIB**, conditional rendering **`CM`** (alarm, EMS/vendor, fault level, power, battery via `clean_battery_display()` tanpa `xxx`, root cause, action taken) vs **`PLM`** (template, versi, parser key–value read-only `additional_data` JSON), skor prioritas, dan accordion `Deskripsi Lengkap`.
    * **Tab `Site`:** identitas site, badge `CRITICAL`/`Platinum`/`VIP`/`SDP`, Provinsi/Region/Home Office/MC/`Default RTS`/`Default ROH`, `hub_type`/`power_type`, koordinat + tautan **Buka di Google Maps**.
    * **Tab `Riwayat`:** banner jumlah lampiran teks-only (`📎 N lampiran foto di Odoo`) & timeline kronologis `events[]` dalam **WIB** (0 render gambar foto, 0 tombol mutasi).
  * `crates/mobile/src/main.rs`, `pages/mod.rs`, `api.rs`: pasang `WoDetail` saat kartu/toast diklik & bersihkan `#[allow(dead_code)]`.
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning**.
  * `cargo check -p mobile --target wasm32-unknown-unknown` → **lulus, 0 warning**.
  * `cd crates/mobile && dx build --platform web` → **berhasil**, Tailwind CSS v4 terkompilasi ke `assets/tailwind.css` (`41 KB`).

### ✅ Tahap 6.1 — Layar `NotifInbox` & `Settings` *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/mobile/src/pages/notif_inbox.rs`: Inbox 30 hari dengan filter `Semua` / `Belum Dibaca`, banner filter `sync_batch_id` (dari ketuk toast `BatchDigest`), tombol `✓ Tandai Semua Dibaca`, badge sumber (`Batch Sync`/`Live`/`Proactive SLA`/`Daily Reconcile`/`Poll Sync`), badge tipe perubahan, jam lokal WIB, diff lama → baru, dan tap item otomatis mark-as-read + buka `WoDetail`.
  * `crates/mobile/src/pages/settings.rs`: Profil & hierarki Controller, **4 toggle preferensi notifikasi** (`only_sla_overtime`, `enable_proactive_sla_alert`, `only_critical_site`, `only_impacted_service`) + filter tipe WO (`CM`/`PLM`) tersambung live ke `GET/PUT /api/mobile/preferences/notifications`, kartu info Pure Read-Only & Retensi 30 Hari, dan tombol Logout.
  * `crates/mobile/src/main.rs`, `pages/mod.rs`, `api.rs`: seluruh 4 tab `BottomNav` kini 100% live (hapus `ShellPlaceholderCard` & sisa `#[allow(dead_code)]`).
* Verifikasi:
  * `cargo test --workspace` → **13/13 lulus, 0 warning**.
  * `cargo check -p mobile --target wasm32-unknown-unknown` → **lulus, 0 warning**.
  * `cd crates/mobile && dx build --platform web` → **berhasil**, Tailwind CSS v4 terkompilasi ke `assets/tailwind.css` (`45 KB`).

### ✅ Tahap 6.2 (FINAL) — Unified Server `:6121`, Hook Sync, Systemd & Verifikasi 5 Acceptance Criteria *(20 Des 2026)*
* Dibuat/diperbarui:
  * `crates/server/{Cargo.toml, src/config.rs, src/main.rs}`: aktifkan `tower-http` feature `fs` + `WEB_DIST_DIR=./web_dist` agar 1 binary di port `:6121` menyajikan Dioxus Web UI (SPA fallback `index.html`) sekaligus seluruh REST API & WebSocket (`GET /health` melaporkan `web_ui_enabled`).
  * `/home/andrias/odoo-dev/odoo20/teleows/sync_teleows_to_odoo.sh`: tambahkan helper non-blocking opsional `notify_frontend_sync` (HMAC-SHA256) untuk baris `0` maupun `> 0` (aktif hanya bila `FRONTEND_TRIGGER_URL` & `INTERNAL_SYNC_SECRET` diset di `.sync.env`).
  * `scripts/build_production.sh`, `deploy/ioh-monitor-server.service`, & `docs/deployment_and_android_guide.md`.
* Verifikasi Akhir (5 Acceptance Criteria PRD v2.1):
  1. `cargo test --workspace` (**13/13 lulus**), `cargo check --workspace`, `cargo check -p mobile --target wasm32-unknown-unknown`, `cargo build -p server` → **0 warning**, tanpa penarik CSV TeleOWS.
  2. Auth Odoo 20 (`ODOO_SERVICE_API_KEY` prioritas #1 + isolasi hierarki `PM→RSM→ROH→RTS` + cross-RTS + `403`) terverifikasi.
  3. Batch trigger `POST /internal/trigger-sync` (HMAC) + `FreshnessBar` + Batch Coalescing (`≤3` `Single` / `>3` 1 `BatchDigest` WIB / `daily` silent) terverifikasi.
  4. Proactive SLA Watchdog 60 dtk + `SlaBadge` Live Countdown + preferensi `enable_proactive_sla_alert` terverifikasi.
  5. Retensi SQLite 30 hari + Pure Read-Only & Text-Only (`0 img renders`, 0 endpoint mutasi WO) + Unified Server `GET /` & SPA fallback `200 OK` (`web_ui_enabled=true`) terverifikasi.

---

## 7. Ringkasan Menjalankan Aplikasi (Quick Start)

* **Dev / Review Langsung di 1 Port (`:6121`):**
  ```bash
  cd /home/andrias/kerja/front_ioh_project
  ./target/debug/server
  # Buka browser ke http://192.168.2.41:6121 (atau http://127.0.0.1:6121)
  ```
* **Build Produksi Optimal (`--release`):**
  ```bash
  cd /home/andrias/kerja/front_ioh_project
  ./scripts/build_production.sh
  ```
* **Panduan Lengkap (Odoo API Key, `.sync.env`, `systemd`, & Android APK):** lihat `docs/deployment_and_android_guide.md`.
