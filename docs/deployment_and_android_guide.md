# Panduan Deployment Produksi & Build Android APK — IOH Controller Monitor

Dokumen ini merangkum cara menjalankan **Unified Production Server (`:6121`)** (Web NOC + REST API + WebSocket dalam 1 binary Rust), mengaktifkan integrasi **Odoo API Key** & **Batch Sync Hook**, serta membangun **Android APK** dari crate `crates/mobile` yang sama.

---

## 1. Persiapan Produksi (Odoo 20 API Key — Tanpa Password di `.env`)

1. Buat user layanan khusus di Odoo 20 (`ioh_project`), misalnya `svc_ioh_monitor`, dengan role minimal `PM` / akses baca regional project terkait.
2. Login sebagai akun tersebut di Odoo 20 → **My Profile → Account Security → API Keys → New API Key** (scope `rpc`), lalu salin token API Key.
3. Isi `/home/andrias/kerja/front_ioh_project/.env`:

```env
SERVER_BIND=0.0.0.0:6121
SQLITE_PATH=./data/ioh_monitor.db
WEB_DIST_DIR=./web_dist
ODOO_BASE_URL=http://127.0.0.1:6120

# Prioritas #1 (Produksi — tidak perlu ODOO_SERVICE_LOGIN/PASSWORD)
ODOO_SERVICE_API_KEY=<ISI_API_KEY_ODOO_20>
ODOO_PROJECT_CODE=PRJ-IOH-CJ

# Samakan INTERNAL_SYNC_SECRET dengan .sync.env dan ODOO_WEBHOOK_SECRET dengan fm.webhook.config
INTERNAL_SYNC_SECRET=<GENERATE_OPENSSL_RAND_HEX_32>
ODOO_WEBHOOK_SECRET=<GENERATE_OPENSSL_RAND_HEX_32>

FALLBACK_POLL_INTERVAL_SEC=300
SLA_WATCHDOG_INTERVAL_SEC=60
PRUNE_INTERVAL_SEC=21600
RETENTION_DAYS=30
RUST_LOG=info,server=info
```

---

## 2. Mengaktifkan Hook Instan di `sync_teleows_to_odoo.sh` (Opsional & Non-Blocking)

Script `/home/andrias/odoo-dev/odoo20/teleows/sync_teleows_to_odoo.sh` sudah dilengkapi fungsi non-blocking `notify_frontend_sync` (tidak pernah menggagalkan cron sync jika Frontend Server sedang mati).

Untuk mengaktifkannya, tambahkan 2 baris berikut di `/home/andrias/odoo-dev/odoo20/teleows/.sync.env`:

```env
FRONTEND_TRIGGER_URL=http://127.0.0.1:6121/internal/trigger-sync
INTERNAL_SYNC_SECRET=<HARUS_SAMA_DENGAN_ENV_FRONTEND_SERVER>
```

Saat `ioh-teleows-sync.timer` (per jam) atau `ioh-teleows-reconcile.timer` (`01:15`, mode `daily` silent) selesai, Frontend Server langsung menarik delta WO dari Odoo dan memperbarui `FreshnessBar` (termasuk bila TeleOWS mengembalikan `0` baris).

---

## 3. Build & Jalankan Unified Production Server (`:6121`)

Satu port **`http://192.168.2.41:6121`** melayani Web UI Dioxus + Tailwind CSS (`/`), REST API (`/api/mobile/*`), dan WebSocket (`/ws/mobile/stream`):

```bash
cd /home/andrias/kerja/front_ioh_project
chmod +x scripts/build_production.sh
./scripts/build_production.sh
```

### Pemasangan `systemd` (Opsional)

```bash
sudo cp /home/andrias/kerja/front_ioh_project/deploy/ioh-monitor-server.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now ioh-monitor-server.service
sudo systemctl status ioh-monitor-server.service
journalctl -u ioh-monitor-server.service -f
```

Verifikasi kesehatan server:

```bash
curl -s http://127.0.0.1:6121/health | python3 -m json.tool
```

Pastikan `"ok": true`, `"db_ok": true`, `"web_ui_enabled": true`, dan `"odoo_auth_mode": "api_key"`.

---

## 4. Konfigurasi Webhook Manual Odoo 20 (Opsional)

Di Odoo 20 menu **IOH Project → Configuration → Push Webhooks (`fm.webhook.config`)**:
* **Target URL:** `http://127.0.0.1:6121/webhooks/odoo/ioh`
* **HMAC Secret Token:** samakan dengan `ODOO_WEBHOOK_SECRET` di `.env`
* Centang `Trigger on Dispatch`, `Trigger on Reassign`, `Trigger on Cancel`
* Klik **Send Test Ping** → log akan menunjukkan `HTTP 200` (`{"ok": true, "event": "ping", "pong": true}`).

---

## 5. Panduan Build Android Native APK (`crates/mobile`)

Kode UI di `crates/mobile` sudah mendukung feature `mobile = ["dioxus/mobile"]` dan target non-wasm (`reqwest`). Karena host ini belum memiliki Android SDK & NDK (`ANDROID_HOME` / `ANDROID_NDK_HOME`), jalankan langkah berikut saat siap membangun `.apk`:

1. **Pasang Java 17 + Android Commandline Tools, SDK & NDK:**
   ```bash
   # Contoh lokasi standar di Linux
   export ANDROID_HOME="$HOME/Android/Sdk"
   export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
   export PATH="$ANDROID_HOME/cmdline-tools/latest/bin:$ANDROID_HOME/platform-tools:$PATH"

   sdkmanager "platform-tools" "platforms;android-34" "build-tools;34.0.0" "ndk;27.2.12479018"
   ```
2. **Tambahkan Target Rust Android:**
   ```bash
   rustup target add aarch64-linux-android armv7-linux-androideabi
   ```
3. **Build APK dengan Alamat Frontend Server LAN/HTTPS:**
   ```bash
   cd /home/andrias/kerja/front_ioh_project/crates/mobile
   IOH_SERVER_URL="http://192.168.2.41:6121" \
     dx bundle --platform android --release --no-default-features --features mobile
   ```
   *(Untuk akses luar LAN/internet, letakkan reverse proxy HTTPS/WSS seperti Nginx/Caddy di depan `:6121` dan arahkan `IOH_SERVER_URL="https://monitor.domain-anda.id"`.)*
