# HonkDB

**A database in one file, for people, small businesses and agents.** This image starts a HonkDB server on your computer with one command, for Intel, AMD and ARM processors.

[Website](https://honkdb.com) · [Guide for Docker](https://honkdb.com/docs/docker) · [Documents](https://honkdb.com/docs) · [SDKs](https://honkdb.com/sdk) · [Source](https://github.com/Alexander-Tyagunov/HonkDB)

## Start it

```bash
docker run -d --name honk -p 127.0.0.1:7600:7600 -v honk:/data alextyagunov/honkdb
```

The first start makes an empty database in the volume `honk`, and later starts use it again. The server is at `http://127.0.0.1:7600`.

Keep `127.0.0.1` in the command. The server in the container has no TLS, so other computers must not reach the port. On Linux, use Docker Engine 28.3.3 or later.

To start with the example data of a shop, run this before the first start:

```bash
docker run --rm -v honk:/data alextyagunov/honkdb demo /data/main.honk
```

## Make a token

There is no default user and no default password. This makes a token for an app that reads and writes, and shows it once:

```bash
docker exec honk honk user add /data/main.honk app --role write
```

The token stops after 90 days. [The guide](https://honkdb.com/docs/docker#give-your-program-a-token) shows how to put it into a file and not on the screen. Your program connects with an [SDK](https://honkdb.com/sdk) for Python, JavaScript, Rust, Go or Java, or with plain HTTP.

## Docker Compose

Save this as `compose.yaml`, and start it with `docker compose up -d --wait`:

```yaml
services:
  honk:
    image: alextyagunov/honkdb:0.4.0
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

To make a token, write `docker compose exec -T honk` in place of `docker exec honk`. A program in a container needs `network_mode: "service:honk"`, see [the guide](https://honkdb.com/docs/docker#docker-compose).

## Not for production

The image is for local development. For production, [install the server on the machine](https://honkdb.com/docs/install): the package there has the backups and the updates.

## What is in the image

- The unchanged program of the [release](https://github.com/Alexander-Tyagunov/HonkDB/releases). It runs as a user without rights, and the image has no shell.
- The tags are the versions, and `latest` is the newest one. `ghcr.io/alexander-tyagunov/honkdb` is the same image, with the same digest.

The licence is Apache 2.0. Please write problems to [GitHub](https://github.com/Alexander-Tyagunov/HonkDB/issues), and security problems only [in private](https://github.com/Alexander-Tyagunov/HonkDB/security).
