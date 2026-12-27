# Install the server on a machine in a cloud

First make the machine, its disk and the storage for backups, with the guide of your cloud:
[AWS](deploy-aws.md), [Google Cloud](deploy-gcp.md) or [Azure](deploy-azure.md). Then do the steps here.
They are the same for each cloud.

You get one small Linux machine with a separate encrypted disk, and a checked backup in the storage of the cloud each
hour. LobsterDB runs directly on the machine as a service of the system, from its Debian package. The server is open to
nobody on the internet: you use it through SSH. You can open it with TLS later.

**One machine is one machine.** When it stops, the server stops. When its disk is lost, you lose the
data since the last backup, thus up to one hour.

In these steps, `HOST` is the SSH name of the machine, for example `ubuntu@203.0.113.7`. The package needs Debian 12, Ubuntu 22.04 or a
later version. [What was tested](#what-was-tested) shows which steps ran, and where.

## 1. Build the package and copy it

There is no public download yet, so build the package on your computer. The script needs Docker, but only to build: the machine in the cloud
does not get it. `arm64` is for the machine in the guide for AWS. The machines for Google Cloud and Azure need `amd64`.

Until the server is in the branch `main`, use the branch `m2-links`:

```bash
git clone --branch m2-links https://github.com/Alexander-Tyagunov/LobsterDB.git && cd LobsterDB
```

```bash
ONLY="linux-arm64" scripts/release.sh build
```

It prints the checksum of each file in `target/release-VERSION`. We ran this script only on a Mac.

Copy the package, and the folder `deploy` for the backup:

```bash
scp -r target/release-*/lobsterdb_*_arm64.deb deploy HOST:
```

On the machine, this must show the same checksum as the script:

```bash
sha256sum lobsterdb_*.deb
```

## 2. Start the server

The guide of your cloud mounted the data disk at `/srv/lobster`. Stop here if this command does not
show it, or the data goes to the wrong disk:

```bash
findmnt /srv/lobster
```

The package keeps the database in `/var/lib/lobsterdb`, and the service runs as the user `lobsterdb`. Make this user and the folders **before** you
install the package. Nobody can log in as this user:

```bash
sudo useradd --system --user-group --home-dir /var/lib/lobsterdb --no-create-home --shell /usr/sbin/nologin lobsterdb
```

```bash
sudo install -d -o root -g root -m 755 /var/lib/lobsterdb && sudo install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/data /srv/lobster/backups /srv/lobster/upload
```

This shows the folder `data` of the data disk as `/var/lib/lobsterdb`, now and after each start:

```bash
echo "/srv/lobster/data /var/lib/lobsterdb none bind,nofail,x-systemd.requires-mounts-for=/srv/lobster 0 0" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount /var/lib/lobsterdb
```

`nofail` lets the machine start without the data disk, so that you can still log in with SSH. The server does not start then, and the package
refuses an installation. So neither makes an empty database on the wrong disk.

Install the package. It makes an empty database and starts the service:

```bash
sudo apt-get update && sudo apt-get install -y curl ./lobsterdb_*.deb
```

The first command must show `active`, and the second one the file `main.lobster`:

```bash
systemctl is-active lobsterdb; sudo ls -l /srv/lobster/data
```

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/readyz
```

It must show `ok`. The server listens only on `127.0.0.1`, so no other computer can connect. [Install](install.md#ubuntu-and-debian) has the
commands for the state, the log and a stop.

**Run each `lobster` command on this database as `lobsterdb`, and never as `root`**, see
[Commands on the database of the service](install.md#commands-on-the-database-of-the-service).

Do you want the data of a sample shop in place of the empty database? Do this before you save something:

```bash
sudo systemctl stop lobsterdb && sudo -u lobsterdb mv /var/lib/lobsterdb/main.lobster /var/lib/lobsterdb/empty.lobster
```

```bash
(cd / && sudo -u lobsterdb lobster demo /var/lib/lobsterdb/main.lobster) && sudo systemctl start lobsterdb
```

This guide has no settings for more speed, because we have not measured any on a cloud machine.

## 3. Make a token and connect

On your computer, make a folder for tokens that only you can open:

```bash
mkdir -p ~/.lobster && chmod 700 ~/.lobster
```

This makes a token on the machine and writes it directly to a new file on your computer. So the token is not on the
screen, not in the history of the shell and not in the arguments of a program:

```bash
(umask 077 && set -C && f=~/.lobster/cloud.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(ssh HOST 'cd / && sudo -u lobsterdb lobster token add /var/lib/lobsterdb/main.lobster laptop --role read')" && case "$token" in *[^0-9a-z_]*) false ;; lob_*) printf 'Authorization: Bearer %s\n' "$token" > "$f" ;; *) false ;; esac || { echo "No token was saved." >&2; false; })
```

The token can read the complete database, and ends after 90 days. [Tokens](server.md#tokens) shows the other roles.

If the command says `No token was saved.`, look for the reason:

- **The file exists already.** Then the command made no token and left the file as it is. Do not remove the token,
  because the file can have it.
- **The machine sent other text with the token**, for example from a login script. Then there is no new file, but the
  machine has a token that nobody can use. Correct the script, remove the token, and run the command again.
- **The connection stopped.** The token can exist on the machine. Remove it too, and run the command again.

```bash
ssh HOST 'cd / && sudo -u lobsterdb lobster token remove /var/lib/lobsterdb/main.lobster laptop'
```

Open a tunnel and keep it open:

```bash
ssh -N -L 7600:127.0.0.1:7600 HOST
```

Now `http://127.0.0.1:7600` on your computer is the server. In another terminal:

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/describe -H @"$HOME/.lobster/cloud.header"
```

[The server](server.md) shows the requests and how to connect an agent. For a person, no tunnel is necessary: `lobster panel ssh://HOST`
and `lobster shell ssh://HOST` [make their own](server.md#use-it-from-your-computer-over-ssh).

## 4. Back up each hour

The disk must have five times the size of the database: the database, three copies, and the next one.

Do the steps of [Back up each hour](install.md#back-up-each-hour). The folders of its first command and the folder `deploy` are on the machine
already. The guide of your cloud has the file `/etc/lobster/backup.conf`. When the backup says `uploaded main-….lobster`, look for the
file in the storage of the cloud, and then start the timer.

`journalctl -u lobster-backup` shows the last runs. The metric
`lobster_last_backup_timestamp_seconds` is the time of the last checked copy on the machine, not of
the last upload.

To change the token of the backup, remove it, and make a new one with the same command as before. This replaces the text of the file:

```bash
(cd / && sudo -u lobsterdb lobster token remove /var/lib/lobsterdb/main.lobster backup)
```

## 5. Restore

Try this before you need it. The guide of your cloud shows how to get a backup from the storage with your own account. Copy it to the machine, and do the
restore in [Commands on the database of the service](install.md#commands-on-the-database-of-the-service).

The command checks the backup first, and keeps the earlier database as `main.lobster.before-restore`.
Delete that file when all is well. On a new machine, make new tokens: a backup has none.

## 6. Open it to other computers

**The server and the backup are the same user.** Somebody who takes over the server can also use the backup and its login for the cloud. So for real
data, keep the port closed and connect [over SSH](server.md#use-it-from-your-computer-over-ssh).

You need a name in DNS that points to the machine. Give the machine a fixed address first, or the name
is wrong after a stop. The guide of your cloud has the commands for the firewall. Port 80 must be open to
all addresses, because Let's Encrypt looks at it from several places before it gives a free certificate
([HTTP-01](https://letsencrypt.org/docs/challenge-types/)). Only Certbot uses port 80, and only while it gets a
certificate. At other times no program of this guide listens there. LobsterDB never does, so there is no redirect to HTTPS
either. Install no web server on this machine. Open port 7600 only for the addresses that need
it, and never for all addresses.

Certbot asks for an e-mail address and shows its terms:

```bash
sudo apt-get install -y certbot && sudo certbot certonly --standalone -d db.example.com
```

Certbot runs each program in `/etc/letsencrypt/renewal-hooks/deploy` after it gets a new certificate
([Certbot](https://eff-certbot.readthedocs.io/en/stable/using.html)). Save this one there as
`lobster`, with your name in it, make it executable, and run it one time now:

```sh
#!/bin/sh
set -eu
live=/etc/letsencrypt/live/db.example.com
install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/tls
install -o lobsterdb -g lobsterdb -m 400 "$live/fullchain.pem" "$live/privkey.pem" /srv/lobster/tls/
```

Open the settings of the server with `sudo systemctl edit lobsterdb`. Replace the line `ExecStart=/usr/bin/lobster ...` of step 4 with this one,
with your name after `--host`. The empty line `ExecStart=` before it must stay:

```text
ExecStart=/usr/bin/lobster serve /var/lib/lobsterdb/main.lobster --backup-dir /srv/lobster/backups --listen 0.0.0.0:7600 --host db.example.com --tls-cert /srv/lobster/tls/fullchain.pem --tls-key /srv/lobster/tls/privkey.pem
```

```bash
sudo systemctl restart lobsterdb; systemctl status lobsterdb --no-pager
```

The server finds a new certificate by itself. For the backup, the machine must reach itself by the name
in the certificate, also when the firewall is closed:

```bash
echo "127.0.0.1 db.example.com" | sudo tee -a /etc/hosts
```

In `/etc/lobster/backup.conf`, add `LOBSTER_URL=https://db.example.com:7600`, and try the backup of
step 4 again.

Last, look from another computer whose address the firewall permits. This sends no token:

```bash
curl --noproxy '*' https://db.example.com:7600/readyz
```

It must show `ok`. With an error about the certificate, do not send a token, and never turn off the check of the
certificate. Look at the name and at the files in `/srv/lobster/tls` first.

## 7. Upgrade

Make a backup with `sudo systemctl start lobster-backup`, and look for it in the storage of the cloud. Keep the package that runs now, for the way back:

```bash
mkdir -p before && mv lobsterdb_*.deb before/
```

Build the new package and copy it as in step 1. Two builds can have the same version, and then `apt` can do nothing. `dpkg` always replaces the
package, and its script starts the server again. Your settings and the data stay:

```bash
sudo dpkg -i lobsterdb_*.deb; lobster --version; systemctl is-active lobsterdb
```

If the new version has a problem, do the same with `before/lobsterdb_*.deb`.

The old version can refuse the file when the new one already saved something that it does not know, and then you need
the backup. [Before you use a newer version](backup.md#before-you-use-a-newer-version) tells when this is so.

The images of Debian on Google Cloud ([details](https://docs.cloud.google.com/compute/docs/images/os-details)) and of Ubuntu install security updates of the
system by themselves. A new kernel needs a restart of the machine, and the server starts again by itself.

## How long it takes

A database of 0.9 GB with 6 million records, on an Apple silicon Mac:

| Step | Time |
| --- | --- |
| Backup and its check | 8 s |
| Restore and its check | 5 s |
| `lobster check` | 4.5 s |

On the `e2-small` of the trial below, a backup of 5.4 MB with its upload took 6.2 s, and a restore 0.6 s.

A small cloud machine is slower with much data: its disk often gives only about 125 MB each second, and a backup or
restore reads and writes the data and reads it again. Count with half a minute for 1 GB, and add the
time to copy the file from the storage of the cloud. The largest loss is the data since the last
upload: one hour with the timer as it is.

## What was tested

| Part | Where it ran |
| --- | --- |
| The package, its service, the backup by hand and from the timer with `gcloud`, a restore, a restart and a hard reset of the machine | on Google Cloud on 26 December 2026: Debian 12, `e2-small`, 31,500 orders of the sample shop. The database was on the disk of the system |
| Steps 2, 4, 5 and 8, the settings of step 6, and `dpkg -i` with the same package | on Ubuntu 24.04 with systemd in a container, with a second disk at `/srv/lobster` and a folder in place of the cloud. Without this disk, the server did not start and the package was refused |
| A token over SSH in step 3, and an update to a newer build | **Did not run** in this form |
| TLS and a new certificate | Tests with a certificate made for the test. **Certbot did not run** |
| Step 8 | The two last parts, which delete the old copies and the key, **did not run**, and no secret store of a cloud was used |
| AWS and Azure | **Nothing of these guides ran there.** The commands were compared with the official documents that each guide links |

## 8. Encrypt the database

This is not necessary: the guides use an encrypted disk and encrypted storage for the backups. It helps
when a copy of the disk or a backup goes to the wrong person, because the key is in neither of them. The
[encryption](encryption.md) is experimental, so keep a backup without it until you trust it.

Make a key on your computer, in a folder that does not go into Git. **Without it, nobody can read the database or its
backups again.**

```bash
(umask 077 && openssl rand -hex 32 | tr -d '\n' > lobster.key)
```

The key has 64 digits. Save a copy in your password manager. Keep the file `lobster.key` until the
[last step](#delete-the-key-from-your-computer).

Put the key in the secret store of your cloud and write `/etc/lobster/key.conf`, as the guide of your cloud shows:
[AWS](deploy-aws.md#encrypt-the-database), [Google Cloud](deploy-gcp.md#encrypt-the-database) or
[Azure](deploy-azure.md#encrypt-the-database). Then the machine
gets the key at each start, before the server, and keeps it only in memory:

```bash
sudo install -m 755 deploy/lobster-key.sh /usr/local/bin/lobster-key && sudo install -m 644 deploy/lobster-key.service /etc/systemd/system/ && sudo systemctl daemon-reload
```

The service of the key must run as the user of the server, and before it. Use `sudo systemctl edit lobster-key` with these lines:

```text
[Unit]
Before=lobsterdb.service

[Service]
User=lobsterdb
Group=lobsterdb
InaccessiblePaths=/var/lib/lobsterdb /srv/lobster
```

```bash
sudo systemctl enable --now lobster-key; systemctl is-active lobster-key
```

When it says `active`, make a backup, stop the server and encrypt the database:

```bash
sudo systemctl start lobster-backup && sudo systemctl stop lobsterdb
```

```bash
(cd / && sudo -u lobsterdb lobster key set /var/lib/lobsterdb/main.lobster --new-key-file /run/lobster/key)
```

Add these lines at the end of the settings, with `sudo systemctl edit lobsterdb`. The server then waits for the key:

```text
[Unit]
Requires=lobster-key.service
After=lobster-key.service

[Service]
Environment=LOBSTER_KEY_FILE=/run/lobster/key
```

```bash
sudo systemctl start lobsterdb; systemctl is-active lobsterdb
```

For a backup from now on, the command `restore` also needs the key: write `sudo -u lobsterdb env LOBSTER_KEY_FILE=/run/lobster/key lobster restore` with the
same files. A backup from before is not encrypted: restore it **without** the key, and then run the command `key set` again.

### Delete the copies without encryption

The machine still has the database from before, and up to three backups from before. They are **not** encrypted. Do
these steps in this order, so that you always have a copy that opens.

1. Make a new backup, which is encrypted. The last line shows its name:

```bash
sudo systemctl start lobster-backup; sudo journalctl -u lobster-backup -n 5 --no-pager
```

2. Check that this backup opens with the key. Write its name for `NEW`:

```bash
(cd / && sudo -u lobsterdb env LOBSTER_KEY_FILE=/run/lobster/key lobster check /srv/lobster/backups/NEW.lobster)
```

3. Go on only when it says `no damage`. Then show all copies on the machine. The names of the backups have their time:

```bash
sudo ls -l /srv/lobster/backups /srv/lobster/data
```

4. Delete each backup that is older than `NEW`, one by one, and the database from before. Nobody can undo this:

```bash
sudo rm -i /srv/lobster/backups/OLD.lobster
```

```bash
sudo rm -i /srv/lobster/data/main.lobster.before-upgrade
```

If there is a file `main.lobster.before-restore` or `restore.lobster` from step 5, delete it in the same way.

The backups from before also stay in the storage of the cloud until your rule for old backups deletes them. For secret
data, delete them now, with all their versions. **First look for `NEW` in the storage of the cloud.** It must be there
with the same size as on the machine. The machine cannot delete there, so use your own account. The disk of the
cloud can have deleted data in its own copies, such as snapshots, so look for these too.

### Delete the key from your computer

The key is now in two places: the secret store and your password manager. Check both before you delete the file.

1. **The secret store:** the server and the check of the backup used the key from there. So go on only when both work.
2. **The password manager:** run this on your computer, paste the key from the password manager and press Enter. It
   compares it with the key on the machine, and shows neither of them:

```bash
IFS= read -rs COPY && printf '%s' "$COPY" | ssh HOST 'k=$(sudo cat /run/lobster/key) && test -n "$k" && test "$(cat)" = "$k" && echo "the same key" || echo "NOT the same key"'; unset COPY
```

3. Only when it says `the same key`, delete the file:

```bash
rm -i lobster.key
```

This does not delete the key from the backups of your computer, such as Time Machine, or from a folder that a cloud
service copies. Delete it there too. If you cannot, protect these copies like the key itself.
