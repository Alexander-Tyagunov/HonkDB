# Docker for local development

The image `ghcr.io/alexander-tyagunov/honkdb` starts a HonkDB server on your computer with one command, for Intel, AMD and ARM processors. It has the
program of the release. Use it to try the server or to develop a program with it.

The same image is on [Docker Hub](https://hub.docker.com/r/alextyagunov/honkdb) as `alextyagunov/honkdb`. In each command here, you can write this shorter name.

**Docker is not the way for production.** Install the server on the machine as a service: see [Ubuntu and Debian](install.md#ubuntu-and-debian), and
[Install in a cloud](deploy.md). The package there has the backups, the key of an encrypted database and the updates, and this image has none of them.

## Start it

```bash
docker run -d --name honk -p 127.0.0.1:7600:7600 -v honk:/data ghcr.io/alexander-tyagunov/honkdb
```

The first start makes an empty database, `main.honk`, in the volume `honk`. Later starts use it again. The server is at `http://127.0.0.1:7600`:

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/readyz
```

The answer is `ok`.

**Keep `127.0.0.1` in the command.** The server in the container has no TLS: it runs with `--without-tls`, because only your computer can reach the
port. With `-p 7600:7600`, other computers in your network could reach it too, and read each token and all data on the way.

**On Linux, use Docker Engine 28.3.3 or later.** Before version 28.0, other computers in the same local network could reach a port that is published only at
`127.0.0.1`. Versions 28.2.0 to 28.3.2 had this fault again after a reload of `firewalld`
([CVE-2025-54388](https://nvd.nist.gov/vuln/detail/CVE-2025-54388)). `docker version` shows yours.

To start with the data of a shop, about 100,000 records, run this before the first start:

```bash
docker run --rm -v honk:/data ghcr.io/alexander-tyagunov/honkdb demo /data/main.honk
```

## Give your program a token

There is no default user and no default password. Until you make a token, the server refuses each request for data. This makes a token for an app that
reads and writes, and puts it into a file that only you can read, and not on the screen:

```bash
mkdir -p ~/.honk && chmod 700 ~/.honk
```

```bash
(umask 077 && set -C && f=~/.honk/app.token && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(docker exec honk honk user add /data/main.honk app --role write)" && printf '%s\n' "$token" > "$f")
```

- The token stops after 90 days, or after `--days N`. [Tokens](server.md#tokens) has the roles, and `--role read` is for a program that only reads.
- The file is not in the folder of your project, so it cannot go into Git.
- The users are in the volume, beside the database. A new container has them again.

Your program gets the address and the token from its environment. This is how the examples of [the SDKs](sdk/README.md) read them:

```bash
HONK_URL=http://127.0.0.1:7600 HONK_TOKEN="$(cat ~/.honk/app.token)" cargo run
```

Write the address as `127.0.0.1`. The server refuses `localhost` and other names here with the status 421.

## Docker Compose

[`packaging/docker/compose.yaml`](https://github.com/Alexander-Tyagunov/HonkDB/blob/main/packaging/docker/compose.yaml) has the same server with less rights: a
file system that it cannot change, no capabilities, and at most 1 GB of memory. Copy its parts into the `compose.yaml` of your project:

```yaml
services:
  honk:
    image: ghcr.io/alexander-tyagunov/honkdb:0.4.0
    ports:
      - "127.0.0.1:7600:7600"
    volumes:
      - honk:/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    mem_limit: 1g
    restart: unless-stopped
    stop_grace_period: 40s

volumes:
  honk:
```

```bash
docker compose up -d --wait
```

`--wait` ends when the health check of the image gets an answer from the database, usually after about one second. To make a token, write
`docker compose exec -T honk` in place of `docker exec honk` in the command above.

**When your program runs in a container too,** give it the network of the database:

```yaml
  app:
    build: .
    network_mode: "service:honk"
    depends_on:
      honk:
        condition: service_healthy
```

Its address for the database is then also `http://127.0.0.1:7600`. The name `honk` does not work as an address: the SDKs send no token
over plain `http` to another address than the own computer. The ports of `app` go into the list of `honk`, for example `"127.0.0.1:3000:3000"`.

## Work with the data

The container has the complete command `honk`, and no shell. While the server runs, this opens the [interactive shell of HonkDB](commands.md) and asks for a token:

```bash
docker exec -it honk honk shell http://127.0.0.1:7600
```

A command that needs the file itself works only while the server is stopped. For example, `content create` makes the collections for
[the content of a website](website.md). An earlier version of HonkDB cannot open the database after that:

```bash
docker stop --timeout 40 honk
```

```bash
docker run --rm -v honk:/data ghcr.io/alexander-tyagunov/honkdb content create /data/main.honk
```

```bash
docker start honk
```

While the container is stopped, `docker cp honk:/data/main.honk shop.honk` copies the database to your computer. There, [the Web view](web.md) and the
desktop app can open the copy. They cannot open the database in the container.

## Stop, update and remove it

| Command | Effect |
|---|---|
| `docker stop --timeout 40 honk` | finishes the running requests and stops. Without `--timeout`, Docker ends the program after 10 s. A request that has no answer by then can be saved or not, and all answered writes are on the disk |
| `docker start honk` | starts it again with the same data |
| `docker logs honk` | shows one line for each request, without tokens and data |
| `docker rm -f honk` | removes the container. The volume keeps the data and the tokens |
| `docker volume rm honk` | **deletes the database and its tokens for ever** |

For a new version, run `docker pull ghcr.io/alexander-tyagunov/honkdb`, remove the container and start it again. In a project, write the number of the version, such as
`ghcr.io/alexander-tyagunov/honkdb:0.4.0`, so that an update comes only when you want it.

## What to know

- The server runs as the user 65532, and never as `root`.
- Use a volume of Docker and not a folder of your computer. On a Mac and on Windows, Docker gives such a folder over a kind of network disk, and the server refuses
  it, because a lock or a sync can fail there without an error. On Linux, a folder works when it belongs to the user from
  `--user "$(id -u):$(id -g)"`.
- One database has one server. A second container with the same volume stops with an error, and changes nothing.
- Options of [`honk serve`](server.md) go after the word `start`, for example `… ghcr.io/alexander-tyagunov/honkdb start --rate 0`. Other words are a command of `honk`, such as
  `--version`.
- The health check asks `http://127.0.0.1:7600/readyz` in the container. With TLS, it cannot work, so add `--no-healthcheck`.
- People cannot join with [a key ring](users.md#your-key-ring), because this needs TLS or a socket. Use tokens.

## Build the image yourself

From the files of a release, with the checksums in `packaging/docker/release.sha256`:

```bash
packaging/docker/build.sh FOLDER --load
```

From the source code, which takes some minutes:

```bash
docker build --build-arg HONK_COMMIT="$(git rev-parse HEAD)" -t honkdb .
```

The build cannot see the repository, so it gets the commit as an argument. `docker run --rm honkdb --version` shows it. Without the argument, it shows `unknown`.
Then use `honkdb` in place of `ghcr.io/alexander-tyagunov/honkdb` in the commands on this page. `packaging/docker/test.sh honkdb` tests the image, and removes what it made.
