# Install

There is no public download yet. `scripts/release.sh build` makes the files for a Mac and for Linux on your own
computer, see [Releases](releases.md#make-a-release).

| You want | Use |
| --- | --- |
| The app and the command on a Mac | the disk image |
| A server for production, on a Linux machine | the Debian package. [Install in a cloud](deploy.md) has all steps for AWS, Google Cloud and Azure |
| A server to try or to develop with, in Docker | [an image that you build](server.md#docker-for-local-development) |

## Mac with an Apple processor

1. In the folder with the files of the release, compare the checksum of the disk image with the one in `SHA256SUMS`. The
   line of the disk image must end with `OK`:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS
```

2. Open `lobsterdb-VERSION-COMMIT-macos-arm64.dmg`.
3. Drag **LobsterDB** to **Applications**.
4. Start it from there.

If the checksum is wrong, do not open the file. A right checksum shows only that the file did not change after somebody
wrote `SHA256SUMS`. The [signature of the release](releases.md#check-a-download) shows who wrote it.

The app opens a database file itself, so it needs no server and no password. It opens no network port.

The command `lobster` is inside the app. To use it in a terminal:

```bash
sudo ln -s /Applications/LobsterDB.app/Contents/MacOS/lobster /usr/local/bin/lobster
```

Only this one command needs `sudo`. **Never start `lobster` itself with `sudo` on the Mac.** Each program that you run
can replace the app in Applications, and `sudo` would then start the replacement with all rights.

For a database on another computer, the app starts the `ssh` of your system, see [In the desktop app](server.md#in-the-desktop-app).

**One program at a time can open a database.** Close the file in the app before you start `lobster serve` with it, and
stop the server before you open the file in the app. When the file is in use, the app says so and changes nothing.

**Apple has not checked this app, and the app does not show who made it.** It has no certificate of an Apple
developer. So macOS can block it on a Mac that did not build the disk image. Continue only when the checksum and the
signature of the release are right. Then select **Open Anyway** in System Settings, under Privacy & Security. Do not
turn off Gatekeeper.

To remove it, delete the app and the link in `/usr/local/bin`. Your databases stay where you saved them.

### The admin panel

Open a database in the app, and select **Open admin panel**. The app closes the database and opens [the web app](web.md)
in your browser, and you are signed in. Only this computer can reach it. To end it, select **Stop** in the app. The app
then opens the database again. [Start it from the desktop app](web.md#start-it-from-the-desktop-app) has the details.

### Install a newer version on the Mac

**The new app deletes and changes no database when you install it.** It opens the files of an older version. The way back
is not always open: after some changes, the older version cannot open a file any more. See
[Before you use a newer version](backup.md#before-you-use-a-newer-version).

1. Close the app with Command-Q. Stop `lobster panel`, `lobster serve` and `lobster web` with Control-C, if they run.
2. Copy each database that you need, while no program uses it.
3. Compare the checksum of the new disk image as above, and open it.
4. Drag **LobsterDB** to **Applications**, and select **Replace**.
5. Look at the commit. Two builds can have the same version, and the commit shows which one you have:

```bash
/Applications/LobsterDB.app/Contents/MacOS/lobster --version
```

A link in `/usr/local/bin` stays correct. To go back, install the older disk image in the same way, and use the copy of a
database that the older version refuses.

## Ubuntu and Debian

We tested this package in containers and on one real machine, with Debian 12 on Intel. It needs Ubuntu 22.04, Debian 12 or a later
version, on ARM (`arm64`) or on Intel and AMD (`amd64`):

```bash
sudo apt install ./lobsterdb_VERSION_arm64.deb
```

As with PostgreSQL, the installation makes a user of the system, a first database and a service that starts with the
machine:

| What | Where |
| --- | --- |
| Command | `/usr/bin/lobster` |
| Service | `lobsterdb`, as the user `lobsterdb`, which has no login |
| Database | `/var/lib/lobsterdb/main.lobster`. Only the user `lobsterdb` can open the folder |
| Address | `127.0.0.1:7600`, so no other computer can connect |

If `/var/lib/lobsterdb` exists already and belongs to another user, the installation stops and says so. It also
stops when a normal account with the name `lobsterdb` exists.

A new installation has no token, so nobody can read or change data over the port yet. This makes one and shows it one
time. [Tokens](server.md#tokens) shows how to write it to a file and not to the screen:

```bash
sudo -u lobsterdb lobster token add /var/lib/lobsterdb/main.lobster laptop --role read
```

From your own computer, `lobster panel ssh://HOST` opens the database in your browser, and `lobster shell ssh://HOST` asks
queries, see [Use it from your computer over SSH](server.md#use-it-from-your-computer-over-ssh). A program needs a tunnel:

```bash
ssh -N -L 7600:127.0.0.1:7600 HOST
```

For another address, first read [Open it to other computers](server.md#open-it-to-other-computers). Then change the
options with `sudo systemctl edit lobsterdb`.

| Task | Command |
| --- | --- |
| See the state | `systemctl status lobsterdb` |
| Read the log | `journalctl -u lobsterdb` |
| Stop it, to use a command that opens the file | `sudo systemctl stop lobsterdb` |

**If the installation says that the server does not run, another program can have port 7600. Send no token to this port
before `systemctl status lobsterdb` shows that the server runs.**

The file `/usr/sbin/policy-rc.d` can forbid that packages start services. Then the installation does not start the
server, and an update leaves the old version running. Both say so. Start the server yourself with
`sudo systemctl restart lobsterdb`.

The package does not start [the web app](web.md).

A newer package starts the service again and keeps the data. `sudo apt remove lobsterdb` and `sudo apt purge lobsterdb`
keep `/var/lib/lobsterdb` too. Delete this folder yourself when you do not need the data.

### Commands on the database of the service

**Run each `lobster` command on this database as the user `lobsterdb`: `sudo -u lobsterdb lobster ...`, and never
`sudo lobster ...`.** A file that `root` writes belongs to `root`, and the server cannot open it:

- After `token add`, the server refuses every token with 401.
- After `restore --replace`, the server cannot open the database.

If this happened, give the files back. The server then reads the tokens again by itself. After a restore, also run
`sudo systemctl restart lobsterdb`:

```bash
sudo sh -c 'chown -h lobsterdb:lobsterdb /var/lib/lobsterdb/main.lobster*'
```

To restore a backup, stop the service and give the backup to `lobsterdb`:

```bash
sudo systemctl stop lobsterdb
```

```bash
sudo install -o lobsterdb -g lobsterdb -m 600 BACKUP.lobster /var/lib/lobsterdb/restore.lobster
```

```bash
sudo -u lobsterdb lobster restore /var/lib/lobsterdb/restore.lobster /var/lib/lobsterdb/main.lobster --replace
```

```bash
sudo systemctl start lobsterdb
```

The earlier database is now `main.lobster.before-restore`. When all is well, delete it and `restore.lobster`,
because the next restore stops when the first one is still there. See [Restore](backup.md#restore).

### Back up each hour

The package has no backup of its own. The files in `deploy/` of the source make one each hour and copy it to the storage of a cloud. They need the
settings below for the user of the package. We tested these on Debian 12 on Google Cloud, on 26 December 2026: one backup by hand, one from the timer and a restore.

**The server and the backup are the same user here, `lobsterdb`.** So somebody who takes over the server can perhaps also use the
backup and its login for the cloud. The package has no better separation yet. For real data, keep the port closed to other computers and connect
[over SSH](server.md#use-it-from-your-computer-over-ssh). The login must only be able to add files to the storage, and not to read or delete them: see
[Google Cloud](deploy-gcp.md#2-the-identity-of-the-machine). Azure has no such role, see [its limit](deploy-azure.md#2-the-machine).

The disk needs five times the size of the database. Make the folders first, because the server does not start without them. Both must be on one disk:

```bash
sudo install -d -o root -g root -m 755 /srv/lobster && sudo install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/backups /srv/lobster/upload
```

Open the settings of the server with `sudo systemctl edit lobsterdb`, and add these lines. If you changed `ExecStart` before, keep your line and
add only `--backup-dir /srv/lobster/backups` to it:

```text
[Service]
ExecStart=
ExecStart=/usr/bin/lobster serve /var/lib/lobsterdb/main.lobster --backup-dir /srv/lobster/backups
ReadWritePaths=/srv/lobster/backups
InaccessiblePaths=/srv/lobster/upload
IPAddressDeny=169.254.169.254
```

Without `ReadWritePaths`, the server cannot write there. The last line keeps the server away from the address where a machine in a cloud
gets its login. If the machine has IPv6, also add `IPAddressDeny=fd00:ec2::254` on AWS, or `IPAddressDeny=fd20:ce::254` on Google Cloud. Start the server again and look at it:

```bash
sudo systemctl restart lobsterdb; systemctl status lobsterdb --no-pager
```

Copy `deploy/` to the machine, for example with `scp -r deploy HOST:`, and install the script, its service and its timer:

```bash
sudo install -m 755 deploy/lobster-backup.sh /usr/local/bin/lobster-backup && sudo install -m 644 deploy/lobster-backup.service deploy/lobster-backup.timer /etc/systemd/system/ && sudo systemctl daemon-reload
```

Then `sudo systemctl edit lobster-backup.service`, with these lines. The last two are not for a command line tool from a snap:

```text
[Service]
User=lobsterdb
Group=lobsterdb
InaccessiblePaths=/var/lib/lobsterdb
NoNewPrivileges=yes
CapabilityBoundingSet=
```

Make the token in a file that only root can read. `--no-end` is for this one token, because a backup that stops after 90 days without
a word is the larger danger. Only the role `admin` can make a backup, and it can also remove the history. So this file must stay with root:

```bash
sudo install -d -o root -g root -m 700 /etc/lobster && sudo install -m 600 /dev/null /etc/lobster/backup.header
```

```bash
(cd / && token="$(sudo -u lobsterdb lobster token add /var/lib/lobsterdb/main.lobster backup --role admin --no-end)" && printf 'Authorization: Bearer %s\n' "$token" | sudo tee /etc/lobster/backup.header >/dev/null)
```

Write `/etc/lobster/backup.conf` as root. This is the one for Google Cloud, with the name of your bucket:

```sh
BACKUP_DIR=/srv/lobster/backups
export CLOUDSDK_CONFIG=/tmp/gcloud
export CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED=False
upload() { gcloud storage cp --quiet "$1" gs://my-lobster-backups-4711; }
```

`gcloud` writes its settings into the home folder, which the backup cannot open here. `CLOUDSDK_CONFIG` gives it another folder, and `/tmp`
belongs to this service alone. The guides for [AWS](deploy-aws.md#6-the-upload) and [Azure](deploy-azure.md#5-the-upload) have the file for their
tools. We did not test them on a machine there.

Try it. It must say `uploaded main-….lobster`. Look for the file in the storage, and then start the timer:

```bash
sudo systemctl start lobster-backup; sudo journalctl -u lobster-backup -n 5 --no-pager
```

```bash
sudo systemctl enable --now lobster-backup.timer
```

If the server uses TLS, the backup needs its name and its certificate, see
[Charts on Google Cloud](charts-gcp.md#3-tls-on-the-machine-of-the-database).
[Commands on the database of the service](#commands-on-the-database-of-the-service) shows how to restore.

### Before you install it again

A removal and a purge keep the database, the tokens and your changes from `systemctl edit`. **So a new installation can
start the old server again, with the old tokens and at the old address. If other computers could connect to it before,
they can connect again.**

| Before the new installation | After it |
| --- | --- |
| The service was enabled, also if you stopped it by hand | The server runs |
| You disabled the service, then `apt remove` | The server stays off |
| You disabled the service, then `apt purge` | **The server runs**, because a purge forgets your choice |
| You masked the service | The server stays off, also after a purge |

Did you switch the server off because somebody else got a token? Then remove that token before anything else. These
commands show the names of the tokens, and stop the one with the name `laptop`:

```bash
sudo -u lobsterdb lobster token list /var/lib/lobsterdb/main.lobster
```

```bash
sudo -u lobsterdb lobster token remove /var/lib/lobsterdb/main.lobster laptop
```

If you removed the package already, or are not sure which token it was, mask the service before you install it again.
Then the server cannot start:

```bash
sudo systemctl mask lobsterdb
```

Remove the token, and then permit the service again with `sudo systemctl unmask lobsterdb` and
`sudo systemctl enable --now lobsterdb`.
