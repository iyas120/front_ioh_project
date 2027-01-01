# Product Requirements Document (PRD) — AI Agent Specification

## IOH Controller Monitoring & Real-Time Notification System (v2.1 — Batch-Sync Aware)

### (Odoo 20 Backend + Automated TeleOWS Ingestion → Rust/Dioxus Frontend Server + SQLite → Dioxus Web & Native Mobile + Tailwind CSS)

| Atribut | Spesifikasi Final |
| :--- | :--- |
| **Target Pembaca** | AI Coding Agent (Rust Workspace: `shared`, `server`, `mobile` / Web Dioxus) |
| **Versi PRD** | **v2.1** (Diselaraskan dengan otomatisasi batch `systemd` + `teleows_pull` + `rpc_import_teleows_workorders_v2.py`) |
| **Mode Operasi** | **Read-Only Monitoring & Smart Change Notification** (Tanpa input form & tanpa fitur foto) |
| **Target Pengguna Utama** | **Controller Lapangan:** `RTS`, `ROH`, `RSM`, `PM`, dan `Dispatcher / NOC` |
| **Arsitektur 3-Tier** | `Odoo 20 CE (LAN Internal + Auto-Ingestion)` ◄──► `Frontend Server (Rust + Dioxus Web + SQLite)` ◄──► `Mobile Native App (Rust Dioxus Mobile + Tailwind CSS)` |
| **Single Source of Truth** | Odoo 20.0 Community (`ioh_project` di `http://192.168.2.41:6120`) untuk Auth, Hierarki `PM→RSM→ROH→RTS→FME`, dan Master Data |
| **Database Server Frontend** | **SQLite** (WAL mode) dengan **retensi otomatis 30 hari (1 bulan)** — data > 30 hari dihapus otomatis (*pruning*) |
| **Pemicu Sinkronisasi** | **Event-Driven Batch Trigger** (`POST /internal/trigger-sync` dari `sync_teleows_to_odoo.sh`) + **Fallback Polling** (5–10 menit) + **Webhook Odoo** (`HMAC-SHA256`) |
| **Saluran Push (MVP)** | **In-App Real-Time (WebSocket / SSE)** saat aplikasi aktif *(modular agar siap tambah FCM/APNs di fase berikutnya)* |
| **Aturan Fan-Out & Digest** | **All-Ancestors Fan-Out** + **Batch Coalescing/Digest** (`≤ 3 WO` individual; `> 3 WO` digabung jadi 1 digest; mode *silent* untuk rekonsiliasi harian) + filter preferensi per user |

---

## 1. Instruksi Sistem untuk AI Agent (Non-Negotiable Constraints)

1. **DILARANG Membangun Ulang Ingestion / CSV Puller TeleOWS:**
   * Penarikan data TeleOWS (`teleows_pull`) dan impor idempotent ke Odoo 20 (`rpc_import_teleows_workorders_v2.py` dengan *delta check* `change_time` + `skip_wo_webhook=True`) **sudah berjalan terpisah** di host server Odoo melalui `systemd` timer (setiap 60 menit / jendela 2 jam + rekonsiliasi harian).
   * *AI Coding Agent* **hanya** membangun **Frontend Server (Rust/Axum/Dioxus + SQLite)**, **Web Dashboard Dioxus**, dan **Mobile Native App Dioxus + Tailwind**.
2. **Pure Read-Only & Text-Only (MVP):**
   * **DILARANG** membuat form input/mutasi data WO (`Accept`, `Depart`, `Arrive`, `Complete`, `PATCH .../detail`, atau upload foto) di aplikasi mobile maupun web controller.
   * **Fitur Foto Dinonaktifkan:** Jangan merender galeri foto atau endpoint unduh binary `ir.attachment`. Cukup tampilkan indikator jumlah lampiran jika ada di metadata teks.
3. **Odoo 20 Tidak Diekspos ke Mobile:**
   * Aplikasi Mobile Native **hanya** berkomunikasi ke **Frontend Server (Rust/Dioxus)** melalui HTTPS/WSS.
   * Hanya **Frontend Server** yang mengakses Odoo 20 (`http://192.168.2.41:6120`) di jaringan internal.
4. **Single Source of Truth Autentikasi:**
   * Login Controller di Mobile Native & Web Dioxus diteruskan oleh Frontend Server ke `POST /api/v1/ioh/auth/login` + `GET /api/v1/ioh/auth/me` di Odoo 20.
   * Frontend Server menyimpan session mapping (`user_id`, `employee_id`, `role`, `parent_id`, `allowed_projects`, `odoo_bearer_token`) di SQLite tanpa membuat manajemen password terpisah.
5. **Kompresi Visual Layar Sempit (`360px–430px`):**
   * Jangan tampilkan 186 kolom mentah. Gunakan **Freshness Status Bar + KPI Summary + Compact Card (maks 7 indikator)** + **3 Tab Detail Read-Only** (`Kerja`, `Site`, `Riwayat`).
   * **Jangan pakai `wo_priority` sebagai warna utama** (99,7% WO bernilai `P4`). Gunakan kombinasi `sla_status` (`SLA OverTime` / `milestone_broken` / `Potensi OverTime` lokal), `site.priority.code` (`CRITICAL`, `A`, `B`, `C`), `cm.need_backup_pg`, `cm.impacted_service`, dan `suspend_state`.
6. **Konversi Zona Waktu (Wajib):**
   * Semua timestamp dari Odoo 20 adalah **ISO-8601 UTC (`...Z`)**. Tampilkan di UI dalam zona waktu lokal perangkat (`WIB / UTC+7` atau `chrono::Local`).
7. **Conditional Rendering (`CM` vs `PLM`):**
   * Pada `CM`: tampilkan `cm.*` (alarm, fault level, EMS, network type, power status, battery backup — sembunyikan jika `null`/`"xxx"`).
   * Pada `PLM`: tampilkan `plm.template.name`, `checklist_version`, `is_checklist`, dan render `plm.additional_data` sebagai daftar **key–value read-only** jika berisi JSON non-kosong.

---

## 2. Arsitektur 3-Tier & Topologi Otomatisasi Batch

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ LAYER 1: INGESTION & SINGLE SOURCE OF TRUTH (Host Server Odoo 20 — LAN)     │
│                                                                              │
│  [TeleOWS Server]                                                            │
│         │ (systemd timer: tiap 60 mnt / daily reconcile)                     │
│         ▼                                                                    │
│  [sync_teleows_to_odoo.sh]                                                   │
│    1. teleows_pull (--last-hours 2 / --date) -> atomic mv workorders.csv     │
│    2. rpc_import_teleows_workorders_v2.py (delta check, skip_wo_webhook)     │
│    3. curl POST /internal/trigger-sync (HMAC) ──────────────────────┐        │
│         │                                                           │        │
│         ▼                                                           │        │
│  [Odoo 20 CE: ioh_project (PostgreSQL `odoo20`)]                    │        │
└─────────┼───────────────────────────────────────────────────────────┼────────┘
          │ ▲                                                         │
          │ │ 1. Pull Delta: GET /api/v1/ioh/workorders?updated_since │
          │ │ 2. Auth Proxy: POST /auth/login & GET /auth/me          │
          │ │ 3. Webhook UI Manual (HMAC-SHA256)                      │
          ▼ │                                                         ▼
┌──────────────────────────────────────────────────────────────────────────────┐
│ LAYER 2: FRONTEND SERVER (Rust + Axum / Dioxus Server + SQLite 30-Day Cache) │
│  • Endpoint Internal: POST /internal/trigger-sync (immediate delta pull)     │
│  • Fallback Poller (5–10 mnt) + Proactive SLA Watchdog (tiap 1 mnt lokal)    │
│  • Snapshot Diff Engine + Batch Coalescing/Digest Router + All-Ancestors     │
│  • WebSocket / SSE Hub + 30-Day Auto-Pruning Job                             │
└─────────────────────────┬──────────────────────────────┬─────────────────────┘
                          │ HTTPS (REST) + WSS (Live)    │
                          ▼                              ▼
               [Dioxus Web Dashboard]         [Dioxus Native Mobile App]
               (Desktop/Tablet NOC)           (Controller: RTS/ROH/RSM/PM)
```

### Struktur Cargo Workspace

```text
ioh-monitor-workspace/
├── Cargo.toml                  # Workspace members: shared, server, mobile
├── crates/
│   ├── shared/                 # Crate dipakai bersama Server, Web & Mobile
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── auth.rs         # LoginReq, ControllerProfile, UserRole
│   │       ├── workorder.rs    # WorkOrderCard, WorkOrderDetail, SiteInfo, CmDetail, PlmDetail, WoEvent
│   │       ├── notification.rs # ChangeNotification, BatchDigestPayload, DiffField, NotifFilterPrefs
│   │       └── dashboard.rs    # KpiSummary, AreaBreakdown, SyncFreshnessStatus
│   ├── server/                 # Frontend Server (Axum / Dioxus Server + SQLite)
│   │   └── src/
│   │       ├── main.rs         # HTTP/WSS Server + Background Tasks (Fallback Poller, SLA Watchdog, Pruner)
│   │       ├── db.rs           # SQLite pool (sqlx), migrasi, & 30-day retention pruner
│   │       ├── odoo_client.rs  # Client ke /api/v1/ioh/* (Bearer Token)
│   │       ├── sync_engine.rs  # Delta Pull (updated_since) + Snapshot Diff Detector + Freshness Tracker
│   │       ├── sla_watchdog.rs # Background checker lokal untuk Proactive SLA Countdown / Potensi OverTime
│   │       ├── webhook.rs      # Endpoint Webhook Odoo (HMAC) + Internal POST /internal/trigger-sync
│   │       ├── fanout.rs       # Resolver pohon hierarki + Batch Coalescing/Digest Engine + WSS push
│   │       └── routes.rs       # REST & WebSocket API untuk Mobile Native & Web Dioxus
│   └── mobile/                 # Aplikasi Mobile Native (Dioxus Mobile + Tailwind CSS)
│       └── src/
│           ├── main.rs         # Entry point Dioxus Mobile + Router
│           ├── api_client.rs   # REST client + WebSocket auto-reconnect client
│           ├── state.rs        # Global Signal: AuthSession, SyncFreshness, Notifications, FilterPrefs
│           ├── components/     # FreshnessBar, WoCard, SlaBadge (Live Countdown), NotifToast, KpiGrid, BottomNav
│           └── pages/          # Login, DashboardHome, WoList, WoDetail, NotifInbox, Settings
```

---

## 3. Desain Server Frontend (SQLite 30-Day Cache, Trigger-Sync, Digest & SLA Watchdog)

### 3.1 Skema Database SQLite (`server/src/db.rs`)

Menggunakan `PRAGMA journal_mode = WAL;` dan `PRAGMA foreign_keys = ON;`.

```sql
-- 1. Cache Hierarki Organisasi (disinkronkan berkala dari Odoo hr.employee)
CREATE TABLE org_employees (
    employee_id INTEGER PRIMARY KEY,
    user_id INTEGER,
    name TEXT NOT NULL,
    external_code TEXT,
    role TEXT NOT NULL,            -- FME | RTS | ROH | RSM | PM | DISPATCHER
    parent_employee_id INTEGER,    -- Pohon ketat PM -> RSM -> ROH -> RTS -> FME
    home_region_id INTEGER,
    updated_at_utc TEXT NOT NULL
);

-- 2. Snapshot Work Order (hanya untuk informasi, diffing & SLA watchdog; retensi 30 hari)
CREATE TABLE wo_snapshots (
    task_id INTEGER PRIMARY KEY,
    ticket_no TEXT UNIQUE NOT NULL,
    project_id INTEGER NOT NULL,
    wo_type TEXT NOT NULL,         -- CM | PLM
    stage_code TEXT NOT NULL,
    sla_status TEXT,
    sla_target_at_utc TEXT,        -- Dipakai Proactive SLA Watchdog & Live Countdown UI
    date_deadline_utc TEXT,        -- Fallback target SLA jika sla_target_at_utc kosong
    proactive_sla_alerted INTEGER DEFAULT 0, -- 1 jika peringatan dini lokal sudah dikirim
    site_code TEXT,
    site_priority TEXT,
    default_rts_emp_id INTEGER,
    assigned_fme_ids_json TEXT,    -- JSON array [emp_id, ...]
    suspend_state TEXT,
    need_backup_pg INTEGER DEFAULT 0,
    impacted_service INTEGER DEFAULT 0,
    payload_json TEXT NOT NULL,    -- JSON lengkap WorkOrderDetail dari Odoo
    odoo_write_date_utc TEXT NOT NULL,
    cached_at_utc TEXT NOT NULL
);
CREATE INDEX idx_wo_cached_at ON wo_snapshots(cached_at_utc);
CREATE INDEX idx_wo_stage_sla ON wo_snapshots(stage_code, sla_status, sla_target_at_utc);

-- 3. Riwayat Notifikasi Perubahan Data per Controller (retensi 30 hari)
CREATE TABLE controller_notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    recipient_user_id INTEGER NOT NULL,
    sync_batch_id TEXT,            -- Mengelompokkan perubahan dalam 1 gelombang batch
    task_id INTEGER NOT NULL,
    ticket_no TEXT NOT NULL,
    site_code TEXT,
    wo_type TEXT,
    event_source TEXT NOT NULL,    -- 'trigger_sync' | 'fallback_poll' | 'webhook' | 'sla_watchdog' | 'daily_reconcile'
    change_type TEXT NOT NULL,     -- 'stage_changed' | 'sla_breach' | 'sla_potential_breach' | 'fme_reassigned' | 'suspended' | 'new_wo' | 'canceled'
    is_silent INTEGER DEFAULT 0,   -- 1 untuk daily_reconcile (masuk Inbox tanpa bunyi/toast)
    summary_text TEXT NOT NULL,    -- e.g. "14WNO0026: dispatched -> inprocess (FME: Ahmad S.)"
    diff_json TEXT NOT NULL,       -- Detail field lama -> baru
    is_read INTEGER DEFAULT 0,
    created_at_utc TEXT NOT NULL
);
CREATE INDEX idx_notif_user_time ON controller_notifications(recipient_user_id, created_at_utc DESC);

-- 4. Preferensi Filter Notifikasi per Controller
CREATE TABLE user_notif_prefs (
    user_id INTEGER PRIMARY KEY,
    only_sla_overtime INTEGER DEFAULT 0,
    only_critical_site INTEGER DEFAULT 0,
    only_impacted_service INTEGER DEFAULT 0,
    enable_proactive_sla_alert INTEGER DEFAULT 1,
    muted_stages_json TEXT DEFAULT '[]',
    wo_types_json TEXT DEFAULT '["CM","PLM"]',
    updated_at_utc TEXT NOT NULL
);

-- 5. Metadata Sync & Data Freshness Tracker
CREATE TABLE sync_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
    -- Keys wajib:
    -- 'last_odoo_cursor_utc'      : cursor updated_since terakhir
    -- 'last_server_sync_at_utc'   : waktu terakhir Server Frontend sukses pull Odoo
    -- 'last_teleows_pull_at_utc'  : waktu terakhir TeleOWS batch selesai (dari trigger-sync)
    -- 'last_sync_mode'            : 'hourly' | 'daily' | 'fallback_poll' | 'webhook'
    -- 'last_sync_changed_count'   : jumlah WO berubah pada siklus terakhir (bisa '0')
    -- 'last_sync_status'          : 'ok' | 'degraded' | 'error'
);
```

### 3.2 Kebijakan Retensi Data 30 Hari (*Auto-Pruning Job*)

Background task di `server/src/main.rs` berjalan setiap **6 jam**:

```sql
DELETE FROM controller_notifications WHERE created_at_utc < datetime('now', '-30 days');
DELETE FROM wo_snapshots WHERE cached_at_utc < datetime('now', '-30 days');
PRAGMA optimize;
```

### 3.3 Mekanisme Sinkronisasi: `POST /internal/trigger-sync` + Fallback Polling

1. **Immediate Batch Trigger (`POST /internal/trigger-sync`):**
   * Dipanggil oleh `sync_teleows_to_odoo.sh` tepat setelah `rpc_import_teleows_workorders_v2.py` selesai sukses (atau saat hasil TeleOWS `0 record` agar status *freshness* tetap terbarui).
   * Dilindungi header `X-Internal-Signature: sha256=<hmac>` (shared secret antara host Odoo dan Frontend Server).
   * Payload JSON:

     ```json
     {
       "mode": "hourly",
       "region": "CENTRAL JAVA",
       "project_code": "PRJ-IOH-CJ",
       "teleows_pulled_at_utc": "2026-12-20T04:25:05Z",
       "teleows_row_count": 0
     }
     ```
   * Server Frontend langsung memperbarui `last_teleows_pull_at_utc`. Jika `teleows_row_count > 0`, langsung menjalankan `sync_engine::run_delta_sync(mode)` menarik `GET /api/v1/ioh/workorders?updated_since=<last_odoo_cursor_utc>`.
2. **Fallback Polling (Setiap 5–10 Menit):**
   * Menjaga sinkronisasi jika ada perubahan manual di UI Odoo atau jika panggilan *trigger-sync* sempat terlewat.
3. **Webhook Listener Odoo (`POST /webhooks/odoo/ioh`):**
   * Tetap aktif memverifikasi `X-IOH-Signature` (`HMAC-SHA256`) untuk aksi manual `dispatch`/`reassign`/`cancel` dari UI Odoo.

### 3.4 Aturan *Batch Coalescing* / Digest Notifikasi (`fanout.rs`)

Untuk mencegah HP Controller dibanjiri puluhan toast saat gelombang batch 1–2 jam masuk:

1. Untuk setiap WO yang berubah dalam 1 siklus (`sync_batch_id`), telusuri seluruh atasan (`FME → RTS → ROH → RSM → PM` + `Dispatcher` project terkait) dan simpan rincian individual ke `controller_notifications`.
2. Kelompokkan notifikasi yang **lolos `user_notif_prefs`** per `recipient_user_id` dalam siklus tersebut:
   * **Jika `mode == "daily"` (rekonsiliasi dini hari):** Set `is_silent = 1` — simpan di *Inbox* saja, **jangan** kirim toast/alert ke WebSocket.
   * **Jika jumlah WO berubah `<= 3`:** Kirim payload WSS individual (`type: "single"`) untuk tiap WO.
   * **Jika jumlah WO berubah `> 3`:** Gabungkan menjadi **1 payload WSS *Batch Digest*** (`type: "batch_digest"`), contoh:

     ```json
     {
       "type": "batch_digest",
       "sync_batch_id": "20261220-1125",
       "synced_at_utc": "2026-12-20T04:25:12Z",
       "total_changed": 19,
       "breakdown": { "new_wo": 10, "stage_changed": 7, "sla_breach": 2, "fme_reassigned": 0 },
       "summary_text": "Update 11:25 WIB: 10 WO baru, 7 berubah status, 2 SLA OverTime",
       "sample_tickets": ["CM-20261220-0001", "CM-20261220-0002"]
     }
     ```
   * Rincian seluruh 19 WO tetap tersedia di *Notification Inbox* saat Controller mengetuk banner digest.

### 3.5 Proactive SLA Watchdog Lokal (`sla_watchdog.rs`)

Karena penarikan TeleOWS memiliki jeda 1–2 jam, background task di Server Frontend berjalan setiap **60 detik** terhadap SQLite lokal:

* Mencari WO aktif (`stage_code IN ('dispatched', 'accepted', 'inprocess')`) di mana `sla_status = 'normal'`, `proactive_sla_alerted = 0`, dan `COALESCE(sla_target_at_utc, date_deadline_utc) < datetime('now')`.
* Menandai `proactive_sla_alerted = 1` dan memicu notifikasi `change_type = "sla_potential_breach"` (`event_source = "sla_watchdog"`) ke RTS/ROH/RSM terkait dengan pesan: *"⚠ Potensi OverTime (menunggu sync TeleOWS): {site_code} melewati target SLA"*.

---

## 4. Kontrak API (Frontend Server ↔ Mobile Native & Web Dioxus)

| Method | Endpoint di Frontend Server | Fungsi |
| :--- | :--- | :--- |
| `POST` | `/internal/trigger-sync` | *(Internal Only — HMAC)* Dipanggil `sync_teleows_to_odoo.sh` untuk memicu delta pull instan & update status freshness |
| `POST` | `/webhooks/odoo/ioh` | *(Internal Only — HMAC)* Listener Push Webhook manual dari Odoo 20 |
| `POST` | `/api/mobile/auth/login` | Proxy ke Odoo `/api/v1/ioh/auth/login` + `/auth/me`; kembalikan token & profil Controller |
| `POST` | `/api/mobile/auth/logout` | Proxy revoke token ke Odoo & tutup sesi WebSocket |
| `GET` | `/api/mobile/sync/status` | Mengembalikan `SyncFreshnessStatus` (`last_teleows_pull_at_utc`, `last_server_sync_at_utc`, `last_sync_changed_count`, `next_expected_sync_utc`, `is_stale`) |
| `GET` | `/api/mobile/dashboard/summary` | Hitung KPI cepat dari SQLite (Total Aktif, `SLA OverTime`, `Potensi OverTime` lokal, `CRITICAL`, `Impacted`, breakdown per RTS/Region) + sertakan `sync_status` |
| `GET` | `/api/mobile/workorders` | Query daftar `WorkOrderCard` ringan dari SQLite (`?stage=&wo_type=&sla_status=&q=&rts_id=&limit=50&offset=0`) |
| `GET` | `/api/mobile/workorders/{id}` | Ambil `WorkOrderDetail` lengkap (read-only) dari SQLite cache |
| `GET` | `/api/mobile/notifications` | Ambil daftar `controller_notifications` milik user login (`?unread_only=true&limit=50`) |
| `POST` | `/api/mobile/notifications/read` | Tandai notifikasi sebagai sudah dibaca (`{"ids": [...]}` atau `{"all": true}`) |
| `GET/PUT` | `/api/mobile/preferences/notifications` | Baca / simpan filter notifikasi per Controller (termasuk `enable_proactive_sla_alert`) |
| `WSS` | `/ws/mobile/stream?token=<BEARER>` | Koneksi WebSocket real-time untuk menerima push `single` / `batch_digest` / `sync_status_update` |

---

## 5. Desain Layar Mobile Native & Web (Rust Dioxus + Tailwind CSS)

### 5.1 Navigasi Bawah (*Bottom Navigation Bar* — 4 Tab)

```text
[ 📊 Dashboard ]   [ 📋 Work Orders ]   [ 🔔 Notifikasi (Badge) ]   [ ⚙️ Filter & Profil ]
```

### 5.2 Komponen Wajib: *Data Freshness Status Bar* (`components/freshness_bar.rs`)

Diletakkan persis di bawah Top Bar pada Dashboard & Daftar WO:

* **Normal (`< 90 menit` sejak sync terakhir):** `bg-emerald-50 text-emerald-800 text-xs px-3 py-1.5` → `🟢 Sync TeleOWS: 11:25 WIB (0 perubahan) · Berikutnya ~12:25`
* **Tertunda (`> 120 menit`):** `bg-amber-50 text-amber-800 text-xs px-3 py-1.5` → `🟠 Sync TeleOWS tertunda (> 2 jam) · Terakhir 09:20 WIB`
* Memastikan Controller tahu aplikasi sehat walau hari Minggu/jam sepi mengembalikan `0 record`.

### 5.3 Layar 1 — Dashboard Controller (`pages/dashboard_home.rs`)

* **Top Bar:** Nama Controller + Role Badge (`RTS` / `ROH` / `RSM` / `PM` / `NOC`) + Indikator koneksi Live (`🟢 Live WSS` / `🟡 Reconnecting`).
* **KPI Grid (`grid grid-cols-2 gap-3`):**
  1. **WO Aktif** (`dispatched`, `accepted`, `inprocess`)
  2. **SLA OverTime** (`bg-red-50 text-red-700 border-red-200`) + sub-angka **`+N Potensi OverTime`** dari hitungan countdown lokal
  3. **Service Impacted** (`cm.impacted_service == true`)
  4. **Need Backup PG** (`cm.need_backup_pg == true`)
* **Hierarchy Breakdown:**
  * Bagi **RTS:** Daftar FME bawahannya + jumlah WO aktif & indikator *backup lintas area*.
  * Bagi **ROH / RSM / PM:** Daftar per RTS / Region / Project dengan bar persentase `SLA OverTime` (tap untuk *drill-down* ke daftar WO terfilter).

### 5.4 Layar 2 — Daftar Work Order (`pages/wo_list.rs`)

* **Search Bar & Quick Filter Chips (`overflow-x-auto flex gap-2`):** `Semua`, `SLA OverTime`, `Potensi OverTime`, `CRITICAL`, `Need PG`, `Impacted`, `Suspended`, `CM`, `PLM`, `Lintas RTS`.
* **Anatomi `WoCard` (Read-Only, Maks 7 Indikator, `bg-white rounded-2xl border p-3.5`):**
  1. *Header:* `[CM/PLM]` + `[CRITICAL/A/B/C]` di kiri; **Proactive SLA Badge** di kanan:
     * Jika `sla_status == "SLA OverTime"` → `🔴 SLA OverTime`
     * Else jika WO aktif & `now_utc > sla_target_at` → `🟠 Potensi OverTime (lokal)`
     * Else → **Live Countdown** (`⏱ Sisa 1j 24m` dihitung lokal dari `sla_target_at_utc` / `date_deadline_utc`)
  2. *Site Anchor:* `font-bold text-slate-900 truncate` → `{site.site_code} · {site.name}`.
  3. *Sub-header:* `font-mono text-xs text-slate-500` → `{ticket_no}` + `📍 {site.region.name}`.
  4. *Title Fallback (`line-clamp-2`):* `name` → `cm.alarm.name` → ringkasan `description`.
  5. *FME & Office Row:* `👤 {assigned_fmes[0].name}` + badge `Lintas Office` jika `handling_office != site.home_office`.
  6. *Footer:* Ikon peringatan (`⚡ Need PG`, `📡 Impacted`, `⏸ Suspended`) di kiri + Pill Stage (`dispatched`..`canceled`) di kanan.

### 5.5 Layar 3 — Detail Work Order Read-Only (`pages/wo_detail.rs`)

Tanpa tombol edit/input dan tanpa galeri foto. Terdiri dari **Sticky Header** (termasuk *Live SLA Countdown*) + **3 Tab**:

1. **Tab 1 — Kerja (`Work`):**
   * Banner status (`SLA OverTime` / `Potensi OverTime`, `Suspended`, `Need Backup PG`, `Service Impacted`).
   * **Jika `CM`:** `cm.alarm.name`, `fault_level`, `ems`, `network_type`, `power_status`, `battery_backup` (hanya jika valid ≠ `"xxx"`), `action_taken`, `root_cause` / `sub_root_cause`, `parent_ticket_no`.
   * **Jika `PLM`:** `category`, `plm.template.name`, `checklist_version`, `is_checklist`, dan render key–value read-only dari `plm.additional_data` (jika non-kosong).
   * `description` dalam komponen *Collapsible/Accordion*.
2. **Tab 2 — Site (`Site`):**
   * `site_code`, `name`, Provinsi (`JT`/`YO`), `Region`/`Cluster`, `Home Office`, `Maintenance Center`, `Default RTS` & `Default ROH`, `hub_type`, `power_type`, koordinat GPS (tombol *Open in Maps* eksternal), serta badge `Platinum`/`VIP`/`SDP`.
3. **Tab 3 — Riwayat (`Timeline`):**
   * Log kronologis `events[]` (`create` hingga `close`/`cancel`), waktu lokal hasil konversi UTC, nama operator, alasan (`reason.name`), catatan, dan indikator teks jika ada lampiran foto di Odoo (tanpa render gambar).

### 5.6 Layar 4 — Notification Inbox & Filter Preferensi (`pages/notif_inbox.rs` & `pages/settings.rs`)

* **Notification Inbox:** Daftar perubahan WO (termasuk tag `Batch Sync`, `Live`, `Proactive SLA`, atau `Daily Reconcile`). Tap item langsung membuka `WoDetail { id }`.
* **In-App Toast Banner:** Menampilkan toast individual (`≤ 3 WO`) atau **1 Digest Toast** (`> 3 WO`) selama 4 detik tanpa spam; klik digest membuka Inbox terfilter pada `sync_batch_id` tersebut.
* **Filter Preferensi Notifikasi (`Settings`):**
  * Toggle: *Hanya SLA OverTime*, *Aktifkan Peringatan Dini SLA Lokal (Potensi OverTime)*, *Hanya Site CRITICAL*, *Hanya Service Impacted*.
  * Filter Tipe WO: `CM` / `PLM`.
  * Info retensi: *"Menampilkan data & notifikasi maksimal 30 hari terakhir (disinkronkan berkala dari Odoo 20)."*

---

## 6. Kriteria Penerimaan (Acceptance Criteria untuk AI Agent)

1. **Workspace Kompilasi Bersih:** `cargo check --workspace` lulus tanpa error untuk crate `shared`, `server`, dan `mobile` tanpa menyertakan kode penarik CSV TeleOWS.
2. **Auth Single Source Odoo 20:** Login di mobile/web hanya berhasil jika kredensial valid di Odoo 20 (`ioh_project`), dan cakupan data mematuhi hierarki `PM → RSM → ROH → RTS`.
3. **Batch Trigger & Coalescing Berfungsi:** Memanggil `POST /internal/trigger-sync` (dengan HMAC valid) langsung memicu delta pull dari Odoo, memperbarui `FreshnessBar`, dan bila `> 3 WO` berubah untuk 1 Controller hanya mengirim **1 `batch_digest` toast** ke WebSocket sementara seluruh rincian tetap tercatat di Inbox.
4. **Proactive SLA Watchdog Berfungsi:** WO aktif yang melewati `sla_target_at_utc` saat jeda antar-sync TeleOWS otomatis menampilkan badge `Potensi OverTime (lokal)` dan memicu peringatan dini jika preferensi user aktif.
5. **Retensi 30 Hari & Read-Only:** Tidak ada endpoint mutasi WO atau fitur upload/render foto di aplikasi mobile/web; job *pruning* SQLite menghapus snapshot & notifikasi berumur `> 30 hari` secara otomatis.