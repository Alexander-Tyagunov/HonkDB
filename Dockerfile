# HonkDB for local development in Docker, see docs/docker.md. The image has no shell, and nothing in it
# runs as root. Each base image has the hash of its content, because a tag can move to another content.
#
#   docker build -t honkdb .                                    builds the program from this folder
#   packaging/docker/build.sh FOLDER                            takes the programs of a release
#
# The second way replaces the stage "program", so the image has the same program as the downloads.

FROM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS build
WORKDIR /src
# The image has this version. Without this line, rustup can load a second one.
ENV RUSTUP_TOOLCHAIN=1.100.1
COPY . .
# This folder has no git, so the build gets the commit from the option --build-arg.
ARG HONK_COMMIT
RUN cargo build --release --locked -p honk-cli

# One folder for each platform, with the program and its licenses.
FROM scratch AS program
ARG TARGETARCH
COPY --from=build /src/target/release/honk /$TARGETARCH/honk
COPY --from=build /src/LICENSE /src/crates/honk-meaning/LICENSE-all-MiniLM-L6-v2.txt /$TARGETARCH/doc/

# The small first program has no libraries, so each computer can build it for each platform.
FROM --platform=$BUILDPLATFORM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS start
ENV RUSTUP_TOOLCHAIN=1.100.1
RUN rustup -q target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
COPY packaging/docker/start.rs /
ARG TARGETARCH
RUN case $TARGETARCH in amd64) cpu=x86_64 ;; arm64) cpu=aarch64 ;; *) exit 1 ;; esac && \
    rustc --edition 2024 -D warnings --target $cpu-unknown-linux-musl -C linker=rust-lld \
        -C opt-level=s -C panic=abort -C lto=fat -C strip=symbols -o /honk-start /start.rs && \
    mkdir /data

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS cc

# The C library, without OpenSSL and the library of C++, which honk does not use.
FROM gcr.io/distroless/base-nossl-debian13:nonroot@sha256:a6d287ece9070d33e24682f426e24c95f3ee30ca5a5ffc0826d6be87aba0441b
COPY --from=cc /usr/lib/*-linux-gnu/libgcc_s.so.1 /usr/lib/
# With these, a scanner knows the version of that library.
COPY --from=cc /var/lib/dpkg/status.d/libgcc* /var/lib/dpkg/status.d/
COPY --from=cc /usr/share/doc/gcc-14-base /usr/share/doc/gcc-14-base
COPY --from=start /honk-start /usr/bin/honk-start
ARG TARGETARCH
COPY --from=program /$TARGETARCH/doc/ /usr/share/doc/honk/
COPY --from=program /$TARGETARCH/honk /usr/bin/honk
# A new volume gets the owner of this directory.
COPY --from=start --chown=65532:65532 /data /data
# The allocator keeps freed memory in up to 8 pools for each processor. With 8 in all, the server is
# about as fast, and its memory stops growing after some minutes.
ENV MALLOC_ARENA_MAX=8
USER 65532:65532
WORKDIR /data
VOLUME /data
EXPOSE 7600
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --start-interval=1s CMD ["honk-start", "ready"]
ENTRYPOINT ["honk-start"]
# Makes /data/main.honk when it is not there, and serves it without TLS on all addresses of the container.
# Who can reach it is the choice of "docker run -p", so each example has -p 127.0.0.1:7600:7600.
CMD ["start"]
