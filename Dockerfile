# The `lobster` command as a server. There is no shell in this image, and it does not run as root.
# Each base image has the hash of its content, because a tag can move to another content.

FROM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS build
WORKDIR /src
# The image has this version. Without this line, rustup can load a second one.
ENV RUSTUP_TOOLCHAIN=1.100.1
COPY . .
# This folder has no git, so the build gets the commit from the option --build-arg.
ARG LOBSTER_COMMIT
RUN cargo build --release --locked -p lobster-cli && mkdir /data

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
COPY --from=build /src/target/release/lobster /usr/bin/lobster
COPY --from=build /src/LICENSE /src/crates/lobster-meaning/LICENSE-all-MiniLM-L6-v2.txt /usr/share/doc/lobster/
# A new volume gets the owner of this directory.
COPY --from=build --chown=65532:65532 /data /data
# The allocator keeps freed memory in up to 8 pools for each processor. With 8 in all, the server is
# about as fast, and its memory stops growing after some minutes.
ENV MALLOC_ARENA_MAX=8
USER 65532:65532
WORKDIR /data
VOLUME /data
EXPOSE 7600
ENTRYPOINT ["lobster"]
# Clients can use the server only under its address, or under a name that you give with --host.
# This needs --tls-cert and --tls-key, or --without-tls behind a proxy. See docs/server.md.
CMD ["serve", "/data/main.lobster", "--listen", "0.0.0.0:7600"]
