# Releases

## Check a download

A release has these files:

| File | Content |
|---|---|
| `honkdb-VERSION-macos-arm64.tar.gz` | the command `honk` and the app, for a Mac with an Apple processor |
| `honkdb-VERSION-COMMIT-macos-arm64.dmg` | the same app and command, with the start of the commit in the name, to [install](install.md#mac-with-an-apple-processor) |
| `honkdb_VERSION_arm64.deb`, `honkdb_VERSION_amd64.deb` | the command and a service, for [Ubuntu and Debian](install.md#ubuntu-and-debian) |
| `honkdb-VERSION-linux-arm64.tar.gz`, `…-linux-amd64.tar.gz` | the command `honk`, for Linux with glibc 2.34 or later. Tried on Debian 12, Ubuntu 22.04 and Amazon Linux 2023 |
| `honkdb-VERSION-parts.cdx.json` | all libraries in the programs, with their versions, licenses and checksums (CycloneDX) |
| `BUILD.txt` | the commit, the compilers and the checksum of each program |
| `SHA256SUMS`, `SHA256SUMS.sig` | the checksum of each file above, and the signature |

`honk --version` shows the version and the commit of the source. After the commit, `changed` means that somebody built it with
other changes. `unknown` means that the build had no git repository: set the variable `HONK_COMMIT` to give it a commit.
The text is only information, and not a proof: the signature is.

First check the signature. The file `release-signers` in the repository has the public key, so take it from there and
not from the download:

```bash
ssh-keygen -Y verify -f release-signers -I honkdb-release -n honkdb-release -s SHA256SUMS.sig < SHA256SUMS
```

Then check the files. On Linux, use `sha256sum` for `shasum -a 256`:

```bash
shasum -a 256 -c SHA256SUMS
```

Both must say that all is good. `scripts/release.sh verify FOLDER release-signers` does the two steps.

macOS also asks if you trust the program, because it has no signature of Apple.

## Make a release

Nothing here publishes a file. It needs a Mac with an Apple processor, Docker, and all changes in a commit:

1. Look at the `git clone` in `docs/deploy.md` and `docs/start.md`: the branch `main` must have this version.
2. Write the changes in [CHANGELOG.md](../CHANGELOG.md), and set the version in `Cargo.toml`.
3. Run `scripts/check-all.sh all`, and the fuzzing with `FUZZ_SECONDS=600`.
4. Run `scripts/release.sh build`. The files are in `target/release-VERSION`.
5. Run `scripts/release.sh sign KEY`, and then `scripts/release.sh verify target/release-VERSION release-signers`.
6. If the file format has a new feature, add a file with it to `crates/honk-core/tests/old_features.rs`. Each later
   version must open it.

Another person can do step 4 for the same commit. The programs for Linux then have the same checksums in
`BUILD.txt`, which shows that nobody changed them on the way.

## The key

The owner of the project has the key, and nobody else. It is made one time, with a password:

```bash
ssh-keygen -t ed25519 -C honkdb-release -f honkdb-release
```

Keep the private file outside of the repository, with a copy in another safe place. A key on a security device
(`-t ed25519-sk`) is better, because nobody can copy it. The public part goes into the file `release-signers`, as one
line: `honkdb-release namespaces="honkdb-release" ssh-ed25519 AAAA…`.

If someone else gets the key: remove its line, make a new key, and say so in the change log.
