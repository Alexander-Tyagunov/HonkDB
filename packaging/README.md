# Packages

How HonkDB gets to a computer, and why. [docs/install.md](../docs/install.md) is the page for users.
`scripts/release.sh build` makes all files, and publishes nothing.

| Package | State |
| --- | --- |
| `macos/`: a disk image with the app and the command | built, and tested on one Mac |
| `deb/`: a Debian package with the server, the backup and the key as services | built for arm64 and amd64, tested in containers, and on Google Cloud with Debian 12: an earlier build for amd64, and the one of now for arm64 |
| `cloud/`: one command that makes a machine for HonkDB in Google Cloud, with the Debian package | made one machine on 2026-12-27, with sample data. Since then it hides the errors of a machine that still starts, and works with the Bash of macOS. These two changes ran only in the test without a cloud |
| `cloud/create-aws.sh` with `cloud/aws.yaml`: the same for AWS | **never ran on AWS**, only in tests without an account, see below |
| `Dockerfile` and `docker/`: an image with the server, only for local development | built from the programs of a release, and tested in containers. See [the tests](#tests-of-the-docker-image) |
| An image with the web app, for the administration | waits, see below |
| A package for Amazon Linux and Fedora (`.rpm`) | later, with the same service |
| `windows/`: an installer for the app and the command, for one user and without the rights of an administrator | built on Linux with NSIS, and tested in Wine. On a real Windows computer, only an installation by hand was tested, see [the tests](#tests-of-the-windows-installer) |
| The app for Linux: an archive, without a package | built in the container of the other programs for Linux |

## Rules for each package

- The server listens only on this computer. A package never opens it to others, and makes no token.
- The server does not run as root. Only its user can open the folder with the data.
- The backup and the key have a user of their own, and are off until their owner writes the settings and switches them on.
- The port for live views has a user of its own too, and is off until its owner switches it on.
- A package has no file for the settings, so an update never asks about them or replaces them.
- An update or a removal never deletes a database.
- A package has the programs that `scripts/release.sh` made, and builds nothing itself.

## Tests of the Debian package

Tests 1 to 17 passed at commit `1bdbf914`, in containers: those with systemd on Ubuntu 24.04 for ARM, and those without it
on Ubuntu 22.04 for ARM and on Debian 12 for both platforms. Tests 18 to 21 came after that. **On 2026-12-27, the
package got the services for the backup and the key.** With a build for tests, [deb/test/service.sh](deb/test/service.sh) passed after that in containers
with Ubuntu 22.04 and 24.04 on Intel, and so did tests 7, 11, 14 and 15 by hand on Ubuntu 24.04. On Debian 12 for ARM,
the package ran on a machine of Google Cloud, with a backup, a restore, a restart and a hard reset, but not with these tests. **Not repeated since then:** Debian 12 on Intel, these tests on ARM, another
system language, and the image with the final build.
Each test needs a new container or machine, with systemd if the test does not say otherwise, and example data only:

1. A new installation on Ubuntu 22.04, Ubuntu 24.04 and Debian 12. The program starts, and the package has the licenses.
2. The rights: the folder is `honkdb:honkdb 700`, and the database and the tokens file are `600`. Another user
   can read neither, and cannot make a token.
3. The service runs as `honkdb` without capabilities and under the limits of its unit. It starts with the machine,
   and again after a crash.
4. Port 7600 answers only on `127.0.0.1` and `::1`, and not on the address of the machine. A request without a token or
   with a wrong one gets 401. The log has no token.
5. An update while the server runs starts it again. An update while it is stopped leaves it stopped. Both keep the
   database and the tokens.
6. A removal and a purge keep the database and the tokens. A new installation after each of them uses them again, and
   starts the server.
7. The folder exists already with another owner, with other rights, or as a link: the installation stops, says why, and
   changes nothing in it.
8. Another program has port 7600: the installation ends. The message names the log, and says to send no token there.
9. The tests 1, 5, 6 and 7 with another system language, such as `de_DE.UTF-8`.
10. The owner disabled or masked the service. After an update, and after a removal and a new installation, it is still
   off, and no script ends with an error. A service that was enabled starts again after a new installation.
11. A container without systemd: the installation, an update and a removal end without an error, and start nothing.
12. An installation that fails, at the unpacking and at the check of the folder. After the correction, a repeat works. A
    later update does not start a server that the owner stopped.
13. A removal that fails after `prerm`: the server that was enabled runs again.
14. A downgrade works like an update, and keeps the database and the tokens.
15. A normal account with the name `honkdb` exists: the installation stops and says why.
16. `/var/lib/honkdb.enabled` is there only between a removal and the next installation, and not after a purge.
17. After a purge and a new installation, the old token and the changes from `systemctl edit` work again, as the guide
    says. A service that was disabled before the purge runs, and one that was masked stays off.
18. The server stops with an error three seconds after its start: the installation says that it does not run.
19. An update while the server fails again and again, and one after it failed and stopped: both say so.
20. `/usr/sbin/policy-rc.d` answers 101: an installation starts nothing, and an update leaves the old server running. Both
    say why. With the answers 0 and 104, the server starts.
21. An update directly after five starts in ten seconds: the server runs, although systemd refuses a sixth start.
22. After an installation, the timer of the backup and the service for the key are off, and there are no settings. Without the settings, both are
    an error, and the server still runs.
23. A backup within its limits: it cannot open the database, the key or the settings. The copy has the mode `640`.
24. Within the limits of the server, while a backup runs: no look into its process, no copies, no token, and no address of the login of a cloud.
25. A link, a pipe, a folder and the database itself in place of a copy: no upload, and the next backup works.
26. A backup without the server is an error, and does not start it.
27. The timer and the key after an update, a removal, a purge, when masked, and when `/usr/sbin/policy-rc.d` answers 101. A removal deletes the key from
    the memory.
28. `/etc/fstab` has a disk for one of the two folders that is not mounted: the installation stops and says why.
29. An encrypted database: the server gets the key before it starts, and does not start without it.
30. A program of another user has port 7600 and lets connections wait, while systemd starts the server again and again. Ten backups in a row do not
    send the token to it. When the port is free, the server and the backup work again.
31. An update of a machine whose owner installed an earlier backup by hand: both go on, and the new timer is off.
32. [deb/test/views.sh](deb/test/views.sh): the port for live views is closed after the installation. When it is open, a program in its place cannot
    reach port 7600 in four ways and cannot take a free port. Without the filter of the unit, it can. It passed on 2026-12-27 on Ubuntu 24.04 for Intel,
    with a build for tests, and so did an update, a removal and a new installation with an open port.

[deb/test/service.sh](deb/test/service.sh) has the tests that need systemd, for a new container. It removes
`/usr/sbin/policy-rc.d` there first, because the image of Ubuntu forbids that packages start services.

## Tests of the Docker image

`docker/build.sh` takes the two programs of a release, so the image has the same bytes as the downloads. `docker/release.sha256` has their checksums, from our
own build. `docker/start.rs` is the first program in the container. It is there because the image has no shell.

[docker/test.sh](docker/test.sh) tests an image, and removes what it makes: the start with one command, the health check, no access without a token, a stop, a
kill, a new container with the old volume, a second server, no TLS without the option for it, a folder without rights, and three starts at the same time with one
empty volume. `scripts/check-all.sh image` runs it with an image from the source.

`docker/load-release.sh` loads the files of the public release, to make and test the image from them. The workflow **Docker image** does this on
GitHub after a merge into `main` that changes `docker/release.sha256`, and then publishes the image. A person can also start it by hand for `main`. The workflow **Release files** is
switched off, and no test needs it.

## Tests of the setup for a cloud

`cloud/create-gcp.sh` runs on the computer of the user. It makes the machine and the things around it, and starts `cloud/setup-machine.sh`
there. That script knows no cloud: it gets a disk, the package and a function for the upload.

[cloud/test_create_gcp.py](cloud/test_create_gcp.py) tests the first script with a false `gcloud`, also with a stop at each change. It needs no
account, and `scripts/check-all.sh` runs it. Run it with Bash 3.2 too, which macOS has. It cannot find an option that the real `gcloud` refuses,
so after a change of such a line, make one machine with example data, and delete all of it after the test.

`cloud/create-aws.sh` does the same in AWS. There, AWS itself makes all parts from the template [cloud/aws.yaml](cloud/aws.yaml), as one stack, and removes
them again when one of them fails. The data disk and the bucket stay when somebody deletes the stack.
[cloud/test_create_aws.py](cloud/test_create_aws.py) tests it with false programs `aws`, `ssh` and `scp`, and `scripts/check-all.sh` runs it.

**No part of this ran on AWS.** On 2026-12-27 we did this by hand, without an account:

- `cfn-lint` 1.64.0 found no error in the template. Run it after each change of `aws.yaml`.
- The AWS CLI 1.46 accepted the commands for the stack, the image, the zones and the bucket, and moto 5, an imitation of AWS on the same computer, made
  the stack. moto does not know the endpoint for SSH, the key, the protection of the stack and the rules of the bucket, and it did not delete the network.

So the first run on AWS, with example data, must show these things:

1. AWS accepts the template, and makes all parts in the zone that the script chose. After a failure, nothing is left.
2. SSH through the endpoint, as the user `admin` of the Debian image, with the name of the data disk in `/dev/disk/by-id`.
3. The AWS CLI 2.9 from Debian uploads within the limits of the backup, with the role of the machine. The machine cannot list or read the bucket.
4. The server cannot reach the address of the role, also over IPv6, and the updates for security are on.
5. The commands that the script shows remove everything, in their order, and the database disk stays until its own command.

**The AWS CLI from Debian 12 is old (2.9.19).** We looked for its known faults on 2026-12-27, and found two that can be in it. In
[CVE-2026-13769](https://aws.amazon.com/security/security-bulletins/2026-049-aws/), other users can read the files for the sign-in that it writes. The
backup has no such files: it uses the role of the machine, and its script and its folder are closed to others.
[CVE-2026-18654](https://github.com/advisories/GHSA-hqvf-45jj-mccq) is in the commands for EMR, which the backup does not use. We could not see
what Debian says about its own package, or the state of the libraries in it, so this list is not complete.

`cloud/setup-machine.sh` needs a new machine or container with systemd and an empty disk, with example data only:

1. The database and the copies are on the disk, the server runs, one copy was uploaded, and the timer is on.
2. A stop at the format of the disk, a mount, the installation, the token and the upload: a second run finishes the setup, with one token.
3. A third run changes nothing.
4. A disk with a file system, or with other data at its start, is refused, and stays the same.
5. After a restart and after a hard reset of the machine, the server runs with all records.

Tests 1 to 4 passed on 2026-12-27 in containers with Ubuntu 24.04 on Intel, and tests 1 and 5 on Google Cloud with Debian 12 on ARM.

## Tests of the disk image

Use example data only, and a test folder in place of Applications:

1. The checksum and both signatures are right, and the app has the licenses.
2. "About HonkDB" shows the version, the number of the build and the commit. `honk --version` shows the same commit.
3. The new app replaces an older one, and Finder asks before it does. A link to the command still works.
4. The new version opens a database of the older one with all records.
5. After a rename of a field, the older version refuses the file and names `changed_schema`. The copy from before opens.
6. `honk serve` and `honk web` run from inside the app. An import of an Excel file works in the web app: for this,
   `honk` starts itself a second time.
7. `honk` is beside the program of the app in `Contents/MacOS`, because the button "Open Web view" looks there.
   Both have a signature and come from the same commit.
8. The button works from Applications, also for a database in Documents: it opens the browser, and the person is signed
   in without typing. The password is not in the address after that, and not in the list of processes (`ps -axww`).
9. **Stop** ends both servers, removes the temporary account, and the app opens the database again.
10. After a crash of the app (`kill -KILL`), no `honk` process of the Web view is left, and the app can open the
    database.
11. The Web view answers only on this computer, and another user cannot open the folder of its socket.

## The app and a server on one Mac

Only one process can open a file, so the app cannot open a file that `honk serve` has. The app can connect to a
server on another computer, see [server.md](../docs/server.md#in-the-desktop-app).

## The image for the administration

`honk web` listens only on this computer, and refuses each other address until the security rules in its
`check_listen` are complete. In a container, a browser comes from outside, so the image cannot work before that.
Do not go around this with a proxy in the container.

## Tests of the Windows installer

Use example data only:

1. [windows/test-installer.sh](windows/test-installer.sh) runs in Wine: an installation, an update, an update while a program runs,
   a removal, a removal with a wrong folder, and that a database and the settings stay. Its head says how to run it.
2. [windows/try.ps1](windows/try.ps1) is for a person with a real Windows computer. It shows PASS, FAIL or SKIP for each check, and
   uses only a new folder of its own.

The programs and the installer have no signature, so Windows warns before the first start.

## Signatures for the Mac

The bundle has a signature without a name. macOS checks files that came from another place, such as a download, and
blocks an app with such a signature. For other people, the owner needs an account of the Apple Developer Program, for a
certificate "Developer ID Application". Then sign the two programs with `--options runtime --timestamp`, send the disk
image to `notarytool`, and attach the answer with `stapler`.
