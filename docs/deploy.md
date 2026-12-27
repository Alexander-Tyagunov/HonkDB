# Install the server on a machine in a cloud

First make the machine, its disk and the storage for backups, with the guide of your cloud:
[AWS](deploy-aws.md), [Google Cloud](deploy-gcp.md) or [Azure](deploy-azure.md). Then do the steps here.
They are the same for each cloud.

You get one small Ubuntu 24.04 machine with a separate encrypted disk, the server in a container, and
a checked backup in the storage of the cloud each hour. The server is open to nobody on the
internet: you use it through SSH. You can open it with TLS later.

**One machine is one machine.** When it stops, the server stops. When its disk is lost, you lose the
data since the last backup, thus up to one hour.

In these steps, `HOST` is the SSH name of the machine, for example `ubuntu@203.0.113.7`.

## 1. Build the image and copy it

LobsterDB has no public image, so build it on your computer. `linux/arm64` is for the machine in the
guide for AWS. The machines for Google Cloud and Azure need `linux/amd64`.

The first build takes some minutes. Until the server is in the branch `main`, use the branch `m2-links`:

```bash
git clone --branch m2-links https://github.com/Alexander-Tyagunov/LobsterDB.git && cd LobsterDB
```

```bash
docker build --platform linux/arm64 --build-arg LOBSTER_COMMIT="$(git rev-parse HEAD)" -t lobsterdb .
```

On the machine:

```bash
sudo apt-get update && sudo apt-get install -y docker.io curl
```

Copy the image from your computer. It needs no registry:

```bash
docker save lobsterdb | gzip | ssh HOST 'gunzip | sudo docker load'
```

## 2. Start the server

The guide of your cloud mounted the data disk at `/srv/lobster`. Stop here if this command does not
show it, or the data goes to the wrong disk:

```bash
findmnt /srv/lobster
```

The program in the container is user 65532. Give this number a name on the machine too, for the services of steps 4 and
8. Nobody can log in as this user:

```bash
sudo groupadd --gid 65532 lobster && sudo useradd --uid 65532 --gid 65532 --create-home --shell /usr/sbin/nologin lobster
```

```bash
sudo install -d -o 65532 -g 65532 -m 700 /srv/lobster/data /srv/lobster/backups /srv/lobster/upload
```

Make an empty database, or use `demo` and not `new` for one with the data of a shop:

```bash
sudo docker run --rm -v /srv/lobster/data:/data lobsterdb new /data/main.lobster
```

```bash
sudo docker run -d --name lobster --restart unless-stopped --stop-timeout 40 --memory 1g --read-only --cap-drop ALL --security-opt no-new-privileges --log-opt max-size=10m --log-opt max-file=5 -p 127.0.0.1:7600:7600 -v /srv/lobster/data:/data -v /srv/lobster/backups:/backups lobsterdb serve /data/main.lobster --listen 0.0.0.0:7600 --without-tls --backup-dir /backups
```

`-p 127.0.0.1:7600:7600` keeps the port private to the machine. Do not remove `127.0.0.1`: Docker
opens a port before the firewall of Ubuntu sees it. `--without-tls` is safe here, because only SSH
reaches this port. This needs Docker 28 or newer: before, other machines in the same local network could
reach such a port ([Docker](https://docs.docker.com/engine/network/port-publishing/)). They would still
need a token. If this shows an older version, install the newest updates of Ubuntu:

```bash
sudo docker version --format '{{.Server.Version}}'
```

```bash
curl --noproxy 127.0.0.1 http://127.0.0.1:7600/readyz
```

## 3. Make a token and connect

On your computer, make a folder for tokens that only you can open:

```bash
mkdir -p ~/.lobster && chmod 700 ~/.lobster
```

This makes a token on the machine and writes it directly to a new file on your computer. So the token is not on the
screen, not in the history of the shell and not in the arguments of a program:

```bash
(umask 077 && set -C && f=~/.lobster/cloud.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(ssh HOST 'sudo docker exec lobster lobster token add /data/main.lobster laptop --role read')" && case "$token" in *[^0-9a-z_]*) false ;; lob_*) printf 'Authorization: Bearer %s\n' "$token" > "$f" ;; *) false ;; esac || { echo "No token was saved." >&2; false; })
```

The token can read the complete database, and ends after 90 days. [Tokens](server.md#tokens) shows the other roles.

If the command says `No token was saved.`, look for the reason:

- **The file exists already.** Then the command made no token and left the file as it is. Do not remove the token,
  because the file can have it.
- **The machine sent other text with the token**, for example from a login script. Then there is no new file, but the
  machine has a token that nobody can use. Correct the script, remove the token, and run the command again.
- **The connection stopped.** The token can exist on the machine. Remove it too, and run the command again.

```bash
ssh HOST 'sudo docker exec lobster lobster token remove /data/main.lobster laptop'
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

Did you install the Debian package and no container? Then use [its own steps](install.md#back-up-each-hour).

The disk must have five times the size of the database: the database, three copies, and the next one.

Copy `deploy/` to the machine, for example with `scp -r deploy HOST:`. On the machine:

```bash
sudo install -m 755 deploy/lobster-backup.sh /usr/local/bin/lobster-backup
```

```bash
sudo install -m 644 deploy/lobster-backup.service deploy/lobster-backup.timer /etc/systemd/system/
```

Make a token for the backup, in a file that only root can read:

```bash
sudo install -d -m 700 /etc/lobster && sudo install -m 600 /dev/null /etc/lobster/backup.header
```

```bash
token="$(sudo docker exec lobster lobster token add /data/main.lobster backup --role admin --no-end)" && printf 'Authorization: Bearer %s\n' "$token" | sudo tee /etc/lobster/backup.header >/dev/null; unset token
```

`--no-end` is for this one token, because a backup that stops after 90 days without a word is the larger danger. Only
the role `admin` can make a backup, and it can also remove the history. So this file must stay with root.

To change the token, remove it in the container. Then run the command above again, which replaces the text of the file:

```bash
sudo docker exec lobster lobster token remove /data/main.lobster backup
```

Write `/etc/lobster/backup.conf`. The guide of your cloud has the line for `upload`. The
service runs as the user `lobster` and not as root, so try it through systemd:

```bash
sudo systemctl daemon-reload
```

```bash
sudo systemctl start lobster-backup; sudo journalctl -u lobster-backup -n 5 --no-pager
```

The service takes each backup through `/srv/lobster/upload`. The container does not see this folder, so a program in the
container cannot make the service upload another file. If the command line tool of your cloud is not from a snap, you can
limit the service more with `sudo systemctl edit lobster-backup`:

```text
[Service]
NoNewPrivileges=yes
CapabilityBoundingSet=
```

A tool from a snap can fail with these lines, and it probably leaves the other limits of the service.

When it says `uploaded main-….lobster`, look for the file in the storage of the cloud. Then start the timer:

```bash
sudo systemctl enable --now lobster-backup.timer
```

`journalctl -u lobster-backup` shows the last runs. The metric
`lobster_last_backup_timestamp_seconds` is the time of the last checked copy on the machine, not of
the last upload.

## 5. Restore

Try this before you need it. Copy the backup to the machine, and give it to the user of the container. With another
owner, `restore` can fail, because it cannot read the file:

```bash
sudo install -o 65532 -g 65532 -m 600 BACKUP.lobster /srv/lobster/backups/
```

Then stop the server, restore, and start it again:

```bash
sudo docker stop lobster
```

```bash
sudo docker run --rm -v /srv/lobster/data:/data -v /srv/lobster/backups:/backups lobsterdb restore /backups/BACKUP.lobster /data/main.lobster --replace
```

```bash
sudo docker start lobster
```

The command checks the backup first, and keeps the earlier database as `main.lobster.before-restore`.
Delete that file when all is well. On a new machine, make new tokens: a backup has none.

## 6. Open it to other computers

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
install -d -o 65532 -g 65532 -m 700 /srv/lobster/tls
install -o 65532 -g 65532 -m 400 "$live/fullchain.pem" "$live/privkey.pem" /srv/lobster/tls/
```

Then remove the container with `sudo docker rm -f lobster` and start it again, with these changes to
the command in step 2:

- `-p 7600:7600` and not `-p 127.0.0.1:7600:7600`
- also `-v /srv/lobster/tls:/tls:ro`
- also `--host db.example.com`, with your name
- `--tls-cert /tls/fullchain.pem --tls-key /tls/privkey.pem` and not `--without-tls`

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

Make a backup with `sudo systemctl start lobster-backup`. Keep the old image under another name, and copy the new one
as in step 1:

```bash
sudo docker tag lobsterdb lobsterdb:before
```

Then remove the container and run the command of step 2 again. The data is on the disk, not in the
container. If the new version has a problem, do the same with `lobsterdb:before`.

The old version can refuse the file when the new one already saved something that it does not know, and then you need
the backup. [Before you use a newer version](backup.md#before-you-use-a-newer-version) tells when this is so.

Ubuntu installs its own security updates. A new kernel needs a restart of the machine, and the server
starts again by itself.

## How long it takes

A database of 0.9 GB with 6 million records, on an Apple silicon Mac:

| Step | Time |
| --- | --- |
| Backup and its check | 8 s |
| Restore and its check | 5 s |
| `lobster check` | 4.5 s |

A small cloud machine is slower: its disk often gives only about 125 MB each second, and a backup or
restore reads and writes the data and reads it again. Count with half a minute for 1 GB, and add the
time to copy the file from the storage of the cloud. The largest loss is the data since the last
upload: one hour with the timer as it is.

## What was tested

| Step | How |
| --- | --- |
| Steps 2, 3 and 5: the image, its start with these options, tokens, stop, restore | Ran in Docker on an ARM computer. The image for x86-64 was built there too, and started and stopped in emulation |
| The backup script | `tests/backup_script.rs` runs it with a real server, and a directory takes the place of the cloud |
| Step 8 | Ran in Docker on an ARM computer: the script for the key, `key set`, the server after a stop by force, an encrypted backup, and a restore of a backup from before. **Did not run:** the command that makes the key, and the last two parts, which delete the old copies and the key |
| The token over SSH in step 3, a new token for the backup, the last check of step 6 | **Did not run** in this form |
| The systemd units of the backup | Ran on Debian 12 on Google Cloud with `gcloud`, by hand and from the timer, but with the [Debian package](install.md#back-up-each-hour) and the user `lobsterdb`. **Did not run** as the user `lobster` beside a container |
| The systemd unit of the key | **Did not run** |
| TLS and a new certificate | Tests with a certificate made for the test. Certbot did not run |
| The commands of a cloud, the tunnel | **Did not run.** They were compared with the official documents that each guide links |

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
[Azure](deploy-azure.md#encrypt-the-database). Copy `deploy/` to the machine, as in step 4. Then the machine
gets the key at each start, before Docker, and keeps it only in memory:

```bash
sudo install -m 755 deploy/lobster-key.sh /usr/local/bin/lobster-key && sudo install -m 644 deploy/lobster-key.service /etc/systemd/system/
```

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now lobster-key
```

Make a backup, stop the server and encrypt the database:

```bash
sudo systemctl start lobster-backup && sudo docker rm -f lobster
```

```bash
sudo docker run --rm -v /srv/lobster/data:/data --mount type=bind,src=/run/lobster,dst=/key,readonly lobsterdb key set /data/main.lobster --new-key-file /key/key
```

Start the server again with the command of step 2, and these additions before the name of the image:

- `--mount type=bind,src=/run/lobster,dst=/key,readonly`
- `-e LOBSTER_KEY_FILE=/key/key`

`restore` in step 5 needs the same two additions for a backup from now on. A backup from before is not
encrypted: restore it **without** them, and then run the command `key set` again.

### Delete the copies without encryption

The machine still has the database from before, and up to three backups from before. They are **not** encrypted. Do
these steps in this order, so that you always have a copy that opens.

1. Make a new backup, which is encrypted. The last line shows its name:

```bash
sudo systemctl start lobster-backup; sudo journalctl -u lobster-backup -n 5 --no-pager
```

2. Check that this backup opens with the key. Write its name for `NEW`:

```bash
sudo docker run --rm -v /srv/lobster/backups:/backups --mount type=bind,src=/run/lobster,dst=/key,readonly -e LOBSTER_KEY_FILE=/key/key lobsterdb check /backups/NEW.lobster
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

If there is a file `main.lobster.before-restore` from step 5, delete it in the same way.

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
