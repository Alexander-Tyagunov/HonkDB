# Install

[honkdb.com/download](https://honkdb.com/download) has the files for a Mac, for Linux and for Windows, with their checksums. `scripts/release.sh build`
makes the files on your own computer, see [Releases](releases.md#make-a-release).

| You want | Use |
| --- | --- |
| The app and the command on a Mac | the disk image |
| The app and the command on Windows | [the installer](#windows) |
| The app and the command on Linux | [the archive](#linux-without-a-package) |
| A server for production, on a Linux machine | the Debian package. [Install in a cloud](deploy.md) has all steps for AWS, Google Cloud and Azure |
| A server to try or to develop with, in Docker | [the image](docker.md) |

## Mac with an Apple processor

1. In the folder with the files of the release, compare the checksum of the disk image with the one in `SHA256SUMS`. The
   line of the disk image must end with `OK`:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS
```

2. Open `honkdb-VERSION-COMMIT-macos-arm64.dmg`.
3. Drag **HonkDB** to **Applications**.
4. Start it from there.

If the checksum is wrong, do not open the file. A right checksum shows only that the file did not change after somebody
wrote `SHA256SUMS`. It does not show who wrote it, see [Check a download](releases.md#check-a-download).

The app opens a database file itself, so it needs no server and no password. It opens no network port.

The command `honk` is inside the app. To use it in a terminal:

```bash
sudo ln -s /Applications/HonkDB.app/Contents/MacOS/honk /usr/local/bin/honk
```

Only this one command needs `sudo`. **Never start `honk` itself with `sudo` on the Mac.** Each program that you run
can replace the app in Applications, and `sudo` would then start the replacement with all rights.

For a database on another computer, the app starts the `ssh` of your system, see [In the desktop app](server.md#in-the-desktop-app).

### Several databases in one window

**Databases** on the left side has all your databases with their collections, for example one for each of your apps.

| You want | Do this |
| --- | --- |
| Add a database, or create one | Select **Add a database**, the plus next to **Databases**. You can choose several files at one time, or drop them on the window |
| Go to another one | Select it or one of its collections, or type its name in **Go to** |
| Close it, so that another program can open the file | Select **Close it** in its menu with three dots. It stays in the list |
| Give it a name and a color, for example to see which one is your live website | Select **Name and color** in the same menu. The form for a cloud database asks for them too |
| Take it out of the list | Select **Remove from the list** in the same menu. The app deletes no database |

- Several databases can be open at the same time. Each one keeps its own page, query and edits while you look at another one.
- After its next start, the app shows the list and opens nothing. Select a database to open it. An encrypted one asks for its password each time, and one
  on another computer for its token.
- A database with an edit that is not saved does not close. The app shows you the edit.
- A name and a color are only in this app on this computer. The file or the server does not change. The real address or file name stays at the top left
  while the database is open, and the pointer shows the complete one. Two databases with the same name also show their places.
- The word at the right of each name says [where the database is](server.md#where-a-database-is): Local, GCloud, AWS, Azure or Cloud.
- When you correct the address of a database, its name and color go along. But when the new address is in the list already, it keeps its own ones.
- Names and colors are in `labels.json` next to the list. An app of version 0.4.0 does not know this file. It opens the same list and shows the
  addresses. When the app cannot read the names, it says so and still shows all databases.
- `projects.json` next to the list has the last project that you selected at a cloud, and nothing else.
- The list has only the paths of the files, and the address, the port and the certificate of the other computers. It has no password and no
  token. It is in `~/Library/Application Support/HonkDB` on a Mac, in `~/.config/HonkDB` on Linux, and in `%APPDATA%\HonkDB` on Windows.

**The first start shows the user agreement and the license,** and the app shows no database before you select **I agree**. HonkDB comes as is, and you use it at
your own risk. The answer is in `agreement.txt` next to the list, so the app asks one time. On Windows, the installer asks this.

**One program at a time can open a database.** Close the file in the app before you start `honk serve` with it, and
stop the server before you open the file in the app. When the file is in use, the app says so and changes nothing.

**Apple has not checked this app, and the app does not show who made it.** It has no certificate of an Apple
developer. So macOS can block it on a Mac that did not build the disk image. Continue only when the checksum is
right. Then select **Open Anyway** in System Settings, under Privacy & Security. Do not
turn off Gatekeeper.

To remove it, delete the app and the link in `/usr/local/bin`. Your databases stay where you saved them.

### The Web view

Open a database in the app, and select **Open Web view**. The app closes this database and opens [the web app](web.md)
in your browser, and you are signed in. Only this computer can reach it. To end it, select **Stop** in the app. The app
then opens the database again. [Start it from the desktop app](web.md#start-it-from-the-desktop-app) has the details.

### Install a newer version on the Mac

**The new app deletes and changes no database when you install it.** It opens the files of an older version. The way back
is not always open: after some changes, the older version cannot open a file any more. See
[Before you use a newer version](backup.md#before-you-use-a-newer-version).

1. Close the app with Command-Q. Stop `honk web-view`, `honk serve` and `honk web` with Control-C, if they run.
2. Copy each database that you need, while no program uses it.
3. Compare the checksum of the new disk image as above, and open it.
4. Drag **HonkDB** to **Applications**, and select **Replace**.
5. Look at the commit. Two builds can have the same version, and the commit shows which one you have:

```bash
/Applications/HonkDB.app/Contents/MacOS/honk --version
```

A link in `/usr/local/bin` stays correct. To go back, install the older disk image in the same way, and use the copy of a
database that the older version refuses.

## Windows

The installer has the app and the command `honk`, for Windows 10 and 11 on Intel and AMD (`x86_64`). They have the same features as on a Mac and on Linux:
databases in a file, [cloud databases](server.md#in-the-desktop-app), [the web app](web.md), [live views](live-views.md) and [live frames](frames.md).

**Try it with sample data first.** The installer and the app of 0.4.1 run on a real Windows computer, but most of their tests ran in Wine, which
imitates Windows, with the SSH program of Microsoft. The command of 0.4.0 passed all 1,115 tests on a real one.

1. Compare the checksum in PowerShell with the line of the file in `SHA256SUMS`:

```text
Get-FileHash honkdb-VERSION-windows-x86_64-setup.exe
```

2. Start the file. Windows can warn you, because it has no signature of its author. Continue only when the checksum is right. The installer shows the user
   agreement and the license, and goes on only when you agree.
3. Open **HonkDB** in the start menu.

The installer is only for you, and needs no administrator. The programs are in `%LOCALAPPDATA%\Programs\HonkDB`, and nowhere else. To use the command in
a terminal, write its complete path:

```text
& "$env:LOCALAPPDATA\Programs\HonkDB\honk.exe" demo shop.honk
& "$env:LOCALAPPDATA\Programs\HonkDB\honk.exe" shell shop.honk
```

**A newer version:** copy each database that you need, close the app and each program that uses `honk`, and start the new installer. It stops and changes
nothing when one of them still runs. It does not warn you when it is older than the installed version.

**To remove it,** use **Installed apps** in the settings of Windows. This deletes only the programs. Your databases stay, and so do these folders:

| Folder | Content |
| --- | --- |
| `%APPDATA%\HonkDB` | the list of your databases with their names and colors, and the settings of the app |
| `%USERPROFILE%\.honk` | the key ring, live frames and other private files |
| `%LOCALAPPDATA%\HonkDB` | private files of programs that run |

`honkdb-VERSION-windows-x86_64.zip` has the same two programs without an installer. Unpack it into a folder of your own.

### What is different on Windows

- **Only the rights of the folder protect your files.** The program does not look at the rights of a file. Keep databases, passwords, keys and
  certificates in your profile, for example in **Documents**, or in another folder that only you can change.
- **An administrator can read your files.** The programs do not refuse to run as administrator. Start them without it.
- Windows has no Unix sockets with rights. `--socket` uses a port that only programs with a secret from your profile can use, see
  [A socket on Windows](server.md#a-socket-on-windows).
- A cloud database needs the program `ssh` of Windows. When it is missing, add **OpenSSH Client** under **Optional features** in the settings.
  Each connection starts its own `ssh`. In the app, the form can save a password. In a terminal, use an SSH key, or `ssh` asks for the password more than once.
- When a program ends by force, its `ssh` usually ends at once. During a long answer, or when the server does not answer, it can stay as long as the server
  keeps the connection. It has no port, and no other program can use it.
- There is no service for Windows, so use `honk serve` there only to try it, with sample data.

## Linux without a package

`honkdb-VERSION-linux-amd64.tar.gz` and `…-linux-arm64.tar.gz` have the desktop app and the command, for a desktop with X11 or Wayland and glibc 2.34 or later:

```text
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf honkdb-VERSION-linux-amd64.tar.gz
./honkdb-VERSION-linux-amd64/honk-app
```

Keep `honk` and `honk-app` in the same folder, because the app starts `honk` for the Web view and for cloud databases. To remove them, delete the folder.
Your databases stay where you saved them.

## Ubuntu and Debian

We tested this package in containers with Ubuntu, and on Google Cloud with Debian 12 on ARM. An earlier build ran there on Intel. It needs Ubuntu 22.04, Debian 12 or a later
version, on ARM (`arm64`) or on Intel and AMD (`amd64`):

```bash
sudo apt install ./honkdb_VERSION_arm64.deb
```

As with PostgreSQL, the installation makes a user of the system, a first database and a service that starts with the
machine:

| What | Where |
| --- | --- |
| Command | `/usr/bin/honk` |
| Service | `honkdb`, as the user `honkdb`, which has no login |
| [Backup](#back-up-each-hour) and [key](deploy.md#8-encrypt-the-database) | `honkdb-backup` and `honkdb-key`, each with a user of its own. Both are off until you write their settings |
| Database | `/var/lib/honkdb/main.honk`. Only the user `honkdb` can open the folder |
| Settings | `/etc/honkdb`, which is empty. Only root can open it |
| Address | `127.0.0.1:7600`, so no other computer can connect |

The installation stops and says why when `/var/lib/honkdb` belongs to another user, when `/etc/fstab` has a disk for it that is not mounted, or when a
normal account has the name of one of the three users.

A new installation has no user, so nobody can read or change data over the port yet. [People and apps](users.md) shows how to make the first admin.
This makes a token for an app that only reads, and shows it one time. [Tokens](server.md#tokens) shows how to write it to a file and not to the screen:

```bash
sudo -u honkdb honk user add /var/lib/honkdb/main.honk laptop --role read
```

From your own computer, `honk web-view ssh://HOST` opens the database in your browser, and `honk shell ssh://HOST` asks
queries, see [Use it from your computer over SSH](server.md#use-it-from-your-computer-over-ssh). A program needs a tunnel:

```bash
ssh -N -L 7600:127.0.0.1:7600 HOST
```

For another address, first read [Open it to other computers](server.md#open-it-to-other-computers). Then write the
[options](configuration.md) as root into `/etc/honkdb/server.conf`, and start the server again with `sudo systemctl restart honkdb`:

```sh
HONKDB_OPTIONS=--memory 1024 --rate 500
```

The server cannot connect to the addresses where a machine in a cloud gets its login. One of them, `168.63.129.16`, also sends the health checks of a
load balancer in Azure, so these do not reach the server. If you need them, add `IPAddressAllow=168.63.129.16` under `[Service]` with
`sudo systemctl edit honkdb`.

| Task | Command |
| --- | --- |
| See the state | `systemctl status honkdb` |
| Read the log | `journalctl -u honkdb` |
| Stop it, to use a command that opens the file | `sudo systemctl stop honkdb` |

**If the installation says that the server does not run, another program can have port 7600. Send no token to this port
before `systemctl status honkdb` shows that the server runs.**

The file `/usr/sbin/policy-rc.d` can forbid that packages start services. Then the installation does not start the
server, and an update leaves the old version running. Both say so. Start the server yourself with
`sudo systemctl restart honkdb`.

The package does not start [the web app](web.md).

A newer package starts the service again and keeps the data. `sudo apt remove honkdb` and `sudo apt purge honkdb`
keep `/var/lib/honkdb`, `/var/lib/honkdb-backup` and `/etc/honkdb` too. Delete these folders yourself when you do not need them. Keep the users:
a new user could get the number of an old one, and with it the files.

### Commands on the database of the service

**Run each `honk` command on this database as the user `honkdb`: `sudo -u honkdb honk ...`, and never
`sudo honk ...`.** A file that `root` writes belongs to `root`, and the server cannot open it:

- After `user add`, the server refuses every token with 401.
- After `restore --replace`, the server cannot open the database.

If this happened, give the files back. The server then reads the tokens again by itself. After a restore, also run
`sudo systemctl restart honkdb`:

```bash
sudo sh -c 'chown -h honkdb:honkdb /var/lib/honkdb/main.honk*'
```

To restore a backup, stop the service and give the backup to `honkdb`:

```bash
sudo systemctl stop honkdb
```

```bash
sudo install -o honkdb -g honkdb -m 600 BACKUP.honk /var/lib/honkdb/restore.honk
```

```bash
sudo -u honkdb honk restore /var/lib/honkdb/restore.honk /var/lib/honkdb/main.honk --replace
```

```bash
sudo systemctl start honkdb
```

The earlier database is now `main.honk.before-restore`. When all is well, delete it and `restore.honk`,
because the next restore stops when the first one is still there. See [Restore](backup.md#restore).

### Back up each hour

The package has a service for this, `honkdb-backup`, with a timer. Both are off until you give them two settings. Each hour, the service asks the
server for a checked backup, copies it to the storage of your cloud and keeps the three newest copies in `/var/lib/honkdb-backup/copies`. The disk
needs five times the size of the database.

Make the token in a file that only root can read. `--no-end` is for this one token, because a backup that stops after 90 days without
a word is the larger danger. The role `backup` can make a backup, which has all data, and cannot change anything. So this file must stay with root:

```bash
(cd / && token="$(sudo -u honkdb honk user add /var/lib/honkdb/main.honk backup --role backup --no-end)" && printf 'Authorization: Bearer %s\n' "$token" | sudo sh -c 'umask 077 && cat >/etc/honkdb/backup.header')
```

Write `/etc/honkdb/backup.conf` as root, for example with `sudo nano`. It has a shell function that copies the file `$1` to the storage. This is
the one for Google Cloud, with the name of your bucket:

```sh
export CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED=False
upload() { gcloud storage cp --quiet "$1" gs://my-honk-backups-4711; }
```

The guides for [AWS](deploy-aws.md#6-the-upload) and [Azure](deploy-azure.md#5-the-upload) have the file for their tools. The home folder of the
service is `/tmp`, which belongs to this service alone and is empty at each start. Do not use a tool from a snap: it does not start with the limits of
the service.

Try it. It must say `uploaded main-….honk`. Look for the file in the storage, and then start the timer:

```bash
sudo systemctl start honkdb-backup; sudo journalctl -u honkdb-backup -n 5 --no-pager
```

```bash
sudo systemctl enable --now honkdb-backup.timer
```

For another time than each hour, use `sudo systemctl edit honkdb-backup.timer`. If the server uses TLS, the backup
needs [its name, and its certificate when it is your own](#a-backup-from-a-server-with-tls).
[Commands on the database of the service](#commands-on-the-database-of-the-service) shows how to restore.

**The backup runs as a user of its own, `honkdb-backup`.** So somebody who takes over the server cannot read its token, its login for the cloud or
the finished copies, and the backup cannot open the database. These limits stay:

- **The copies on this machine do not protect you from a server that somebody took over.** The server made these files and can still change them,
  for example through a file that it keeps open. Only the storage of the cloud protects you, when it keeps older versions and the machine can only add files:
  see [Google Cloud](deploy-gcp.md#2-the-identity-of-the-machine). Azure has no such role, see [its limit](deploy-azure.md#2-the-machine).
- **All programs on the machine share its identity in the cloud.** The server cannot reach the address that gives the login. But the backup can, so it
  can also get the key of an encrypted database from the secret store.

### A backup from a server with TLS

The backup must reach the server by the name in its certificate. For a certificate of your own with the name `honk.internal`, give this name to
the machine itself:

```bash
echo "127.0.0.1 honk.internal" | sudo tee -a /etc/hosts
```

The service of the backup cannot open the folder of the certificate, because the private key is there. So give it a copy of the certificate, and
make this copy again when you change the certificate:

```bash
sudo install -o root -g root -m 644 /srv/honk/tls/fullchain.pem /etc/honkdb-server.pem
```

**Never put this certificate in `/etc/ssl/certs`.** It can sign other certificates. After the next update of that folder, programs
on the machine would trust it for every website, and the server has its private key.

In `/etc/honkdb/backup.conf`, add these two lines:

```sh
HONK_URL=https://honk.internal:7600
export CURL_CA_BUNDLE=/etc/honkdb-server.pem
```

`gcloud` uses the variable `CURL_CA_BUNDLE` too, trusts only your certificate then, and uploads nothing. So for Google Cloud, replace the line
`upload` with this one, with the name of your bucket:

```sh
upload() { env -u CURL_CA_BUNDLE gcloud storage cp --quiet "$1" gs://my-honk-backups-4711; }
```

The command `az` for Azure can use this variable too. If its upload fails, write `env -u CURL_CA_BUNDLE` before each `az`.

Then start the backup one time as above. It must say `uploaded main-….honk`.

### Before you install it again

A removal and a purge keep the database, the tokens, the settings and your changes from `systemctl edit`. **So a new installation can
start the old server again, with the old tokens and at the old address. If other computers could connect to it before,
they can connect again.**

| Before the new installation | After it |
| --- | --- |
| The service was enabled, also if you stopped it by hand | The server runs |
| You disabled the service, then `apt remove` | The server stays off |
| You disabled the service, then `apt purge` | **The server runs**, because a purge forgets your choice |
| You masked the service | The server stays off, also after a purge |

The timer of the backup and the service for the key come back in the same way after `apt remove`. After `apt purge`, both stay off. **So after a
purge, switch the timer on again.** A removal also deletes the key from the memory.

Did you switch the server off because somebody else got a token? Then remove that token before anything else. These
commands show the names of the tokens, and stop the one with the name `laptop`:

```bash
sudo -u honkdb honk user list /var/lib/honkdb/main.honk
```

```bash
sudo -u honkdb honk user remove /var/lib/honkdb/main.honk laptop
```

If you removed the package already, or are not sure which token it was, mask the service before you install it again.
Then the server cannot start:

```bash
sudo systemctl mask honkdb
```

Remove the token, and then permit the service again with `sudo systemctl unmask honkdb` and
`sudo systemctl enable --now honkdb`.
