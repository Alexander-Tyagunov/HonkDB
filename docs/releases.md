# Releases

## Check a download

A release has these files:

| File | Content |
|---|---|
| `honkdb-VERSION-macos-arm64.tar.gz` | the command `honk` and the app, for a Mac with an Apple processor |
| `honkdb-VERSION-COMMIT-macos-arm64.dmg` | the same app and command, with the start of the commit in the name, to [install](install.md#mac-with-an-apple-processor) |
| `honkdb_VERSION_arm64.deb`, `honkdb_VERSION_amd64.deb` | the command and a service, for [Ubuntu and Debian](install.md#ubuntu-and-debian) |
| `honkdb-VERSION-linux-arm64.tar.gz`, `…-linux-amd64.tar.gz` | the command `honk` and [the app](install.md#linux-without-a-package), for Linux with glibc 2.34 or later. The command was tried on Debian 12, Ubuntu 22.04 and Amazon Linux 2023 |
| `honkdb-VERSION-windows-x86_64-setup.exe` | the installer for [Windows](install.md#windows) on Intel and AMD, with the command `honk` and the app |
| `honkdb-VERSION-windows-x86_64.zip` | the same two programs without an installer |
| `honkdb-VERSION-parts.cdx.json` | all libraries in the programs, with their versions, licenses and checksums (CycloneDX) |
| `BUILD.txt` | the commit, the compilers and the checksum of each program |
| `SHA256SUMS` | the checksum of each file above |

`honk --version` shows the version and the commit of the source. After the commit, `changed` means that somebody built it with
other changes. `unknown` means that the build had no git repository: set the variable `HONK_COMMIT` to give it a commit.
The text is only information, and not a proof.

Check the files that you have. On Linux, use `sha256sum` for `shasum -a 256`:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS
```

Each line must end with `OK`. This finds a damaged file. **It does not show who made the file**, because the checksums come from the same place, and
the releases have no signature yet. So compare the checksum also with the one on [honkdb.com/download](https://honkdb.com/download), which is a second place.

For Linux you can find out more: build the same commit yourself with `scripts/release.sh build`. The program then has the same checksum as in `BUILD.txt`.

macOS also asks if you trust the program, because it has no signature of Apple. Windows can warn you for the same reason.

## Make a release

Nothing here publishes a file. It needs a Mac with an Apple processor, Docker, and all changes in a commit:

1. Look at the `git clone` in `docs/deploy.md` and `docs/start.md`: the branch `main` must have this version.
2. Write the changes in [CHANGELOG.md](../CHANGELOG.md), and set the version in `Cargo.toml`.
3. Run `scripts/check-all.sh all`, and the fuzzing with `FUZZ_SECONDS=600`. Its test `old_releases` opens the files of each earlier release.
   If one does not open with all its data, do not release. Run all of this on your own computer or on a machine in a cloud: nothing runs the tests on GitHub.
4. Run `scripts/release.sh build`. The files are in `target/release-VERSION`. On several computers, `ONLY=linux-amd64` or another part makes some of the
   files. Then `scripts/release.sh join FOLDER...` makes one release from the folders. `ONLY=windows` needs Linux with
   MinGW-w64 and [NSIS](https://nsis.sourceforge.io) 3.12 or later, and makes the programs, the archive and the installer. Test them with Wine: `packaging/windows/test-installer.sh`, and the tests with
   `cargo test --target x86_64-pc-windows-gnu`. Say in [install.md](install.md#windows) and in the text of the release what ran on a real computer with Windows.
   `packaging/windows/try.ps1` tests an installed version there.
5. When there is a key, run `scripts/release.sh sign KEY`, and then `scripts/release.sh verify target/release-VERSION release-signers`.
6. After the release is public, write its commit and the checksums of the two archives for Linux into `packaging/docker/release.sha256`, and its version into
   `packaging/docker/compose.yaml` and [the guide for Docker](docker.md). When this is merged into `main`, the workflow
   **Docker image** on GitHub makes the image from the public files, tests it, and publishes it. It starts by itself only when `release.sha256` changes, so do not write `[skip ci]` in
   the message of this merge. When GitHub starts no run, start the workflow by hand for `main`. To test the image before the merge, run `packaging/docker/load-release.sh`, `packaging/docker/build.sh` and `packaging/docker/test.sh` yourself.
   When the image is public and checked, `packaging/docker/copy-to-hub.sh DIGEST` copies it to Docker Hub, and `packaging/docker/docker-hub.md` is the text of the page there.
7. Also after the release is public, make its files for the tests, with the program from the public files and not with a new build.
   First [check the download](#check-a-download) with `SHA256SUMS`, because the script runs it. Then:
   `scripts/old_files.py HONK crates/honk-core/tests/files`. Add the version to `RELEASES` in `crates/honk-cli/tests/old_releases.rs`. When the
   version has a new feature or a new kind of content, first add it to the script, and to the test. Never replace the files of an earlier release.

Another person can do step 4 for the same commit. The programs for Linux then have the same checksums in
`BUILD.txt`, which shows that nobody changed them on the way.

## The key

**There is no key yet, so no release has a signature.** The owner of the project makes the key, and nobody else has it. It is made one time, with a password:

```bash
ssh-keygen -t ed25519 -C honkdb-release -f honkdb-release
```

Keep the private file outside of the repository, with a copy in another safe place. A key on a security device
(`-t ed25519-sk`) is better, because nobody can copy it. The public part goes into the file `release-signers`, as one
line: `honkdb-release namespaces="honkdb-release" ssh-ed25519 AAAA…`.

If someone else gets the key: remove its line, make a new key, and say so in the change log.
