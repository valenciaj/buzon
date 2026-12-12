# Administration

This part is for whoever installs and maintains Buzón on a server.

## Requirements

- A Linux server with systemd (Debian or Ubuntu in the examples).
- A domain pointing at the server, for example `mail.example.com`.
- To build: stable Rust and Node 22.

Buzón isn't a mail server: it connects over IMAP and SMTP to your existing accounts.

## Installing

1. Build the package (on the server or another machine with the same architecture):

   ```sh
   ./deploy/build.sh
   ```

   This leaves `dist/buzon-<version>-<arch>.tar.gz` with the program, the web app, this manual and the `deploy/` files.

2. Copy it to the server, unpack it and install:

   ```sh
   tar xzf buzon-*.tar.gz && cd buzon-*/
   sudo ./deploy/install.sh mail.example.com you@example.com
   ```

   The script installs nginx and certbot if missing, creates the `buzon` user, the folders, the master key and the configuration, enables the systemd services, requests the Let's Encrypt certificate and configures nginx.

3. Open `https://mail.example.com` and complete the setup wizard.

### Where everything lives

| Path | What it is |
| --- | --- |
| `/usr/local/bin/buzon` | the program |
| `/usr/share/buzon/web` | the web app and this manual |
| `/etc/buzon/config.toml` | the configuration |
| `/etc/buzon/master.key` | the master key (mode 600) |
| `/var/lib/buzon` | the data: `app.db`, one database per user and downloaded email |
| `/var/backups/buzon` | backups |

::: danger Keep the master key safe
Email account passwords, 2FA secrets and webhook secrets are encrypted with the master key. Without it, a backup is useless. Keep it separately, somewhere safe.
:::

## Configuration

Everything is in `/etc/buzon/config.toml`, with comments. The most important options:

| Option | What for |
| --- | --- |
| `public_url` | the public address; used in invitations and to return from Google or Microsoft |
| `listen` | where Buzón listens (local only: nginx is the proxy) |
| `cookie_secure` | session cookie over HTTPS only (leave it `true`) |
| `allow_private_webhooks` | allows webhooks to the local network and without HTTPS |
| `metrics_token` | turns on the Grafana metrics at `/metrics` (see below) |
| `[oauth.google]`, `[oauth.microsoft]` | connect Gmail and Outlook without a password |
| `[jev]` | optional assistant with Jev, by TypeSafe AI (see below) |

After changing anything: `sudo systemctl restart buzon`.

## Gmail and Outlook with OAuth2

For users to connect Gmail or Outlook without a password, register Buzón as an application with Google or Microsoft. The **redirect URI** is always:

```
https://mail.example.com/api/v1/oauth/callback
```

**Google**

1. In [Google Cloud Console](https://console.cloud.google.com/), create a project.
2. In **OAuth consent screen**, set up the app and add the `https://mail.google.com/` scope.
3. In **Credentials**, create an **OAuth client ID** of type *Web application* with the redirect URI above.
4. Copy the ID and secret into the configuration:

   ```toml
   [oauth.google]
   client_id = "…apps.googleusercontent.com"
   client_secret = "…"
   ```

While the app is in *testing* mode, only the test users you add on the consent screen can connect.

**Microsoft**

1. In [Microsoft Entra](https://entra.microsoft.com/), go to **App registrations › New registration**. Platform *Web*, with the redirect URI above.
2. In **API permissions**, add the delegated permissions `IMAP.AccessAsUser.All`, `SMTP.Send` and `offline_access`.
3. In **Certificates & secrets**, create a client secret.
4. Add it to the configuration:

   ```toml
   [oauth.microsoft]
   client_id = "…"
   client_secret = "…"
   tenant = "common"   # or organizations, consumers, or your organization's id
   ```

For work accounts, the Microsoft 365 administrator must have authenticated SMTP enabled for the mailboxes.

## Assistant (Jev)

The assistant is optional and off. To offer it to your users, create a key in the [TypeSafe AI](https://typesafe.ai) console, save it to a file and add to the configuration:

```toml
[jev]
api_key_file = "/etc/buzon/jev.key"   # or: api_key = "…"
# model = "jev-latest"
# timeout_ms = 5000
```

```sh
sudo install -m 600 -o buzon /dev/stdin /etc/buzon/jev.key   # paste the key and press Ctrl+D
sudo systemctl restart buzon
```

Then each user turns it on in **Settings › Appearance**. Buzón calls `https://api.typesafe.ai/v1/systemone` and only sends the sender and the subject. If TypeSafe fails or takes longer than `timeout_ms`, nothing breaks: the log says `asistente: …` and users just get no suggestions.

## Backups

The installer enables a daily backup (at 03:30) with the `buzon-backup.timer` timer. It keeps the last 7 in `/var/backups/buzon/buzon-YYYYMMDD-HHMMSS`.

- Databases are copied **hot** (`VACUUM INTO`), without stopping Buzón and with no risk of half-written copies.
- Downloaded email and attachments that haven't changed are **hard-linked** to the previous backup, so each daily backup takes very little space.

To back up now or change how many are kept:

```sh
sudo -u buzon buzon --config /etc/buzon/config.toml backup /var/backups/buzon --keep 14
systemctl list-timers buzon-backup     # when the next one runs
```

Copy `/var/backups/buzon` (and, separately, the master key) to another machine: a backup on the same disk won't help if the disk fails.

### Restoring

```sh
sudo systemctl stop buzon
sudo rsync -a --delete /var/backups/buzon/buzon-YYYYMMDD-HHMMSS/ /var/lib/buzon/
sudo chown -R buzon:buzon /var/lib/buzon
sudo systemctl start buzon
```

Restore `/etc/buzon/master.key` too if it's a new server. To recover a single user, copy just their `users/<id>.db` file and `users/<id>/` folder.

## Updating

Build the package for the new version and run the installer again:

```sh
sudo ./deploy/install.sh mail.example.com
```

It replaces the program and the web app and restarts Buzón. It doesn't touch the configuration or the data. Database migrations run automatically on start. Make a backup first, just in case.

## Grafana metrics

Buzón publishes its statistics at `/metrics`, in Prometheus format. To turn them on, set a token in the configuration and restart:

```toml
metrics_token = "put-a-long-token-here"   # openssl rand -hex 32
```

Without a token, `/metrics` doesn't exist. With one, every request must send it. In Prometheus:

```yaml
scrape_configs:
  - job_name: buzon
    scheme: https
    authorization:
      credentials: put-a-long-token-here
    static_configs:
      - targets: ["mail.example.com"]
```

Then add Prometheus as a data source in Grafana. The metrics:

| Metric | What it is |
| --- | --- |
| `buzon_users` | users |
| `buzon_accounts{state}` | mail accounts by state: `idle`, `syncing`, `connecting`, `error`, `off` |
| `buzon_scheduled_sends` | scheduled emails not sent yet |
| `buzon_webhook_queue` | webhook notices waiting to be delivered |
| `buzon_mails_sent_total` | emails sent since the server started |
| `buzon_send_failures_total` | sends that couldn't go out |
| `buzon_webhook_deliveries_total{result}` | webhook deliveries: `ok` or `failed` |
| `buzon_start_time_seconds`, `buzon_info{version}` | when it started and which version it is |

A useful alert: `buzon_accounts{state="error"} > 0`.

## Logs and troubleshooting

```sh
journalctl -u buzon -f          # live log
systemctl status buzon          # service status
```

- **An account doesn't sync:** the error shows in *Settings › Email accounts*. It's usually a changed password or revoked OAuth access.
- **Live updates don't arrive:** check that nginx doesn't buffer `/api/v1/events` (the example configuration already handles this).
- **Large attachments fail:** raise `client_max_body_size` in nginx.
