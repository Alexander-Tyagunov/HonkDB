# Install the server on a machine in a cloud

First make the machine, its disk and the storage for backups, with the guide of your cloud:
[AWS](deploy-aws.md), [Google Cloud](deploy-gcp.md) or [Azure](deploy-azure.md). Then do the steps here.
They are the same for each cloud. One command does most of it for you on [Google Cloud](deploy-gcp.md#one-command)
and on [AWS](deploy-aws.md#one-command), but nobody has tried the one for AWS yet.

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

Copy the package:

```bash
scp target/release-*/lobsterdb_*_arm64.deb HOST:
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

The package keeps the database in `/var/lib/lobsterdb` and the backups in `/var/lib/lobsterdb-backup`. The service runs as the user `lobsterdb`. Make this
user and the folders **before** you install the package. Nobody can log in as this user:

```bash
sudo useradd --system --user-group --home-dir /var/lib/lobsterdb --no-create-home --shell /usr/sbin/nologin lobsterdb
```

```bash
sudo install -d -o root -g root -m 755 /var/lib/lobsterdb /var/lib/lobsterdb-backup /srv/lobster/backup && sudo install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/data
```

This shows the folders `data` and `backup` of the data disk at these two places, now and after each start:

```bash
printf '%s none bind,nofail,x-systemd.requires-mounts-for=/srv/lobster 0 0\n' '/srv/lobster/data /var/lib/lobsterdb' '/srv/lobster/backup /var/lib/lobsterdb-backup' | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount /var/lib/lobsterdb && sudo mount /var/lib/lobsterdb-backup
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

No setting is necessary for speed. [Speed on Google Cloud](#speed-on-google-cloud) shows what the disk and the processors do.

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

[The server](server.md) shows the requests and how to connect an agent. For a person, no tunnel is necessary: `lobster web-view ssh://HOST`
and `lobster shell ssh://HOST` [make their own](server.md#use-it-from-your-computer-over-ssh).

## 4. Back up each hour

The disk must have five times the size of the database: the database, three copies, and the next one.

Do the steps of [Back up each hour](install.md#back-up-each-hour). The guide of your cloud has the file `/etc/lobsterdb/backup.conf`. When the backup says `uploaded main-….lobster`, look for the
file in the storage of the cloud, and then start the timer.

`journalctl -u lobsterdb-backup` shows the last runs. The metric
`lobster_last_backup_timestamp_seconds` is the time of the last checked copy on the machine, not of
the last upload.

To change the token of the backup, remove it, and make a new one with the same command as before:

```bash
(cd / && sudo -u lobsterdb lobster token remove /var/lib/lobsterdb/main.lobster backup)
```

## 5. Restore

Try this before you need it. The guide of your cloud shows how to get a backup from the storage with your own account. Copy it to the machine, and do the
restore in [Commands on the database of the service](install.md#commands-on-the-database-of-the-service).

The command checks the backup first, and keeps the earlier database as `main.lobster.before-restore`.
Delete that file when all is well. On a new machine, make new tokens: a backup has none.

## 6. Open it to other computers

Do you need this? SSH is enough for your own computer: [Use it from your computer over SSH](server.md#use-it-from-your-computer-over-ssh). With an open
port, each fault in the server is a larger danger. Read [what the separate user of the backup does not protect](install.md#back-up-each-hour) first.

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

If you used one command on [Google Cloud](deploy-gcp.md#one-command) or [AWS](deploy-aws.md#one-command), the server can connect only to its own machine. Remove this limit first:

```bash
sudo rm /etc/systemd/system/lobsterdb.service.d/50-only-local.conf && sudo systemctl daemon-reload
```

Write this line as root into `/etc/lobsterdb/server.conf`, with your name after `--host`. If the file has a line `LOBSTERDB_OPTIONS=` already, add these
options to its end:

```sh
LOBSTERDB_OPTIONS=--listen 0.0.0.0:7600 --host db.example.com --tls-cert /srv/lobster/tls/fullchain.pem --tls-key /srv/lobster/tls/privkey.pem
```

```bash
sudo systemctl restart lobsterdb; systemctl status lobsterdb --no-pager
```

The server finds a new certificate by itself. For the backup, the machine must reach itself by the name
in the certificate, also when the firewall is closed:

```bash
echo "127.0.0.1 db.example.com" | sudo tee -a /etc/hosts
```

In `/etc/lobsterdb/backup.conf`, add `LOBSTER_URL=https://db.example.com:7600`, and try the backup of
step 4 again.

Last, look from another computer whose address the firewall permits. This sends no token:

```bash
curl --noproxy '*' https://db.example.com:7600/readyz
```

It must show `ok`. With an error about the certificate, do not send a token, and never turn off the check of the
certificate. Look at the name and at the files in `/srv/lobster/tls` first.

## 7. Upgrade

Make a backup with `sudo systemctl start lobsterdb-backup`, and look for it in the storage of the cloud. Keep the package that runs now, for the way back:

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

## Show live views to other people

A [live view](live-views.md) is a chart that people open with a link and without an account. The machine of the database shows it at a port of its own,
**7720**, so you need no second machine. This port is closed after the installation. Port 7600 does not have to be open for it.

1. Permit the token of the person who publishes, see [Who can publish](live-views.md#who-can-publish).
2. [Switch the port on](live-views.md#switch-it-on). It is then open only on the machine itself.
3. Select [how readers reach it](live-views.md#let-other-people-reach-it): a tunnel, a proxy on the machine, or a load balancer of your cloud.
4. In the firewall of the cloud, open only what this way needs: nothing more for a tunnel, port 443 for a proxy, and port 7720 only for the
   addresses of the load balancer. Do not open port 7720 for all addresses.

Before you open the port in the firewall, look if the program runs: `curl --noproxy 127.0.0.1 http://127.0.0.1:7720/healthz` must show `ok`. The
table in [What was tested](#what-was-tested) says on which systems it was tested.

## How long it takes

A database of 0.9 GB with 6 million records, on an Apple silicon Mac:

| Step | Time |
| --- | --- |
| Backup and its check | 8 s |
| Restore and its check | 5 s |
| `lobster check` | 4.5 s |

On Google Cloud, with the sample shop of about 5 MB:

| Step | `n4a-standard-2`, Hyperdisk Balanced | `e2-small`, disk of the system |
| --- | --- | --- |
| Backup, its check and the upload | 1.8 s | 6.2 s |
| Restore and its check | 0.29 s | 0.6 s |
| The server is active after a normal restart of the machine | 4.2 s | |
| The server is active after a hard reset | 3.2 s | |

A small cloud machine is slower with much data: its disk often gives only about 125 MB each second, and a backup or
restore reads and writes the data and reads it again. Count with half a minute for 1 GB, and add the
time to copy the file from the storage of the cloud. The largest loss is the data since the last
upload: one hour with the timer as it is.

### Speed on Google Cloud

We measured this on 27 December 2026 with a small database, on a separate Hyperdisk Balanced with the 3,000 IOPS that are in its price. The machine was an
`n4a-standard-2`, with 2 processors and 8 GB:

| Work | Result |
| --- | --- |
| One client that saves without a pause | about 2.2 ms for each commit |
| 100 clients that save at the same time | about 7,800 saved requests each second |
| One client that reads a record by its id | 0.07 ms |

One client that saves without a pause uses all 3,000 IOPS. With 10,000 IOPS, a commit took 0.87 ms. So for such a program, buy more IOPS before
more processors. Many clients share a commit, and need this less. These numbers are for one trial, and not a promise for your data.

## What was tested

| Part | Where it ran |
| --- | --- |
| The package, its service, the backup by hand and from the timer with `gcloud`, a restore, a restart and a hard reset of the machine | on Google Cloud on 26 December 2026: Debian 12, `e2-small`, 31,500 orders of the sample shop. The database was on the disk of the system |
| Steps 2, 4, 5 and 8, the settings of step 6, `dpkg -i` with the same package, and a restart of the machine | on Ubuntu 24.04 with systemd in a container on 27 December 2026, with a second disk at `/srv/lobster` and a folder in place of the cloud. Without this disk, the server did not start and the package was refused |
| The services for the backup and the key, each with its own user | in containers with Ubuntu 22.04 and 24.04. The key **did not run** on a machine in a cloud |
| The package of now with a separate data disk, the backup with its own user and the upload with `gcloud`, a restore from the bucket, a restart and a hard reset | on Google Cloud on 27 December 2026: Debian 12 on ARM, `n4a-standard-2`, the same sample shop. A script did the steps, and not a person with this guide |
| The port for live views | on Google Cloud on 27 December 2026: Debian 12 on ARM, `n4a-standard-1`, with a second machine as the reader, also with TLS and after a restart. The tests of attacks ran in a container with Debian 12 on this machine, and in one with Ubuntu 24.04 on x86-64. A load balancer **did not run** |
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

Put the key in the secret store of your cloud and write `/etc/lobsterdb/key.conf`, as the guide of your cloud shows:
[AWS](deploy-aws.md#encrypt-the-database), [Google Cloud](deploy-gcp.md#encrypt-the-database) or
[Azure](deploy-azure.md#encrypt-the-database). Then the machine
gets the key at each start, before the server, and keeps it only in memory:

```bash
sudo systemctl enable --now lobsterdb-key; systemctl is-active lobsterdb-key
```

When it says `active`, make a backup, stop the server and encrypt the database:

```bash
sudo systemctl start lobsterdb-backup && sudo systemctl stop lobsterdb
```

```bash
(cd / && sudo -u lobsterdb lobster key set /var/lib/lobsterdb/main.lobster --new-key-file /run/lobsterdb-key/key)
```

Add this line to `/etc/lobsterdb/server.conf`:

```bash
echo LOBSTER_KEY_FILE=/run/lobsterdb-key/key | sudo tee -a /etc/lobsterdb/server.conf
```

The server now starts only when the service of the key has the key:

```bash
sudo systemctl start lobsterdb; systemctl is-active lobsterdb
```

For a backup from now on, the command `restore` also needs the key: write `sudo -u lobsterdb env LOBSTER_KEY_FILE=/run/lobsterdb-key/key lobster restore` with the
same files. A backup from before is not encrypted: restore it **without** the key, and then run the command `key set` again.

### Delete the copies without encryption

The machine still has the database from before, and up to three backups from before. They are **not** encrypted. Do
these steps in this order, so that you always have a copy that opens.

1. Make a new backup, which is encrypted. The last line shows its name:

```bash
sudo systemctl start lobsterdb-backup; sudo journalctl -u lobsterdb-backup -n 5 --no-pager
```

2. Check that this backup opens with the key. Write its name for `NEW`. Only root can read both the copy and the key:

```bash
sudo env LOBSTER_KEY_FILE=/run/lobsterdb-key/key lobster check /var/lib/lobsterdb-backup/copies/NEW.lobster
```

3. Go on only when it says `no damage`. Then show all copies on the machine. The names of the backups have their time:

```bash
sudo ls -l /var/lib/lobsterdb-backup/copies /srv/lobster/data
```

4. Delete each backup that is older than `NEW`, one by one, and the database from before. Nobody can undo this:

```bash
sudo rm -i /var/lib/lobsterdb-backup/copies/OLD.lobster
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
IFS= read -rs COPY && printf '%s' "$COPY" | ssh HOST 'k=$(sudo cat /run/lobsterdb-key/key) && test -n "$k" && test "$(cat)" = "$k" && echo "the same key" || echo "NOT the same key"'; unset COPY
```

3. Only when it says `the same key`, delete the file:

```bash
rm -i lobster.key
```

This does not delete the key from the backups of your computer, such as Time Machine, or from a folder that a cloud
service copies. Delete it there too. If you cannot, protect these copies like the key itself.
