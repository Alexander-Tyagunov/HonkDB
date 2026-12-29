# Live views

A live view is one chart as a web page that updates itself. Other people open it with a link, or inside a page of your website,
and need no account. The machine of the database makes the pages, and **a program and a port of their own** show them.
So you can open this port and keep the database closed.

```text
port 7600, private                              port 7720, for readers
the database server  -- finished pages -->  the program for live views  -->  your network  -->  readers
```

**Your network decides who can open a live view.** HonkDB does not know its readers. Everybody who reaches the port
and has the link can read, copy and keep the numbers.

On Windows, keep the database in a folder that only you can change: the program cannot see who wrote a page, so another person who can write to the
folder could show a page of their own.

## Switch it on

With the [Debian package](install.md), the database server makes the pages already, and the port is closed. Open it:

```bash
sudo systemctl enable --now honkdb-views.socket
```

It is now open at `127.0.0.1:7720`, only for programs on this machine. To close it, use `disable` in the place of `enable`.
All links then stop at once.

Without the package, start both programs yourself. The folder must exist, and only the user of the server may change it:

```bash
mkdir -p pages && chmod 700 pages && honk serve shop.honk --views pages
```

```bash
honk views serve --from pages
```

**Without systemd, nothing keeps the second program apart from the database.** It then accepts only an address of this computer.
Use the package for a port that other people reach.

## Publish a chart

In the desktop app or the [web app](web.md#live-views), make a chart under **Plot**, and select **Export this chart** and then **Live view**. You see
all names and numbers that go out before you publish. **Live views** on the left side has the list of all of them, with their links and
their state. You can change, stop and remove them there.

| Your database | Where you control its live views | Who shows the pages |
| --- | --- | --- |
| A file on your computer | The desktop app, or `honk web-view` | The app, after **Show them on this computer**, while it is open. With `honk web-view`, a command in a terminal |
| On a server | Its web app, or `honk web-view ssh://HOST` | The machine of the database, at its port for live views |
| On a server, from your computer | The desktop app, after **Connect to a cloud database** | The machine of the database, also when your computer is off |

The desktop app and `ssh://HOST` do not accept an `admin` token. Use a token with the role `read` or `write` that [can publish](#who-can-publish).

## Who can publish

An `admin` token can always publish. For each other token, and for each person of the web app, the owner decides on the machine of the database:

```bash
honk user publish shop.honk anna
```

With the package, the database is `/var/lib/honkdb/main.honk`, and its user runs the command:

```bash
sudo -u honkdb honk user publish /var/lib/honkdb/main.honk anna
```

With `--off`, the token loses this right, and its live views stop within some seconds. They also stop when you remove the token or its last day
is over. A token with a role of the database cannot publish and does not see the list, because a live view has numbers of all records.

## What a page shows

- **Groups, and never single records.** A chart can count, add or average records for each name or each period of time.
  Points, a histogram, the lowest or highest value, a line over plain numbers and the 3D view of records are refused.
- **No group with fewer than 5 records.** It goes into "Other" or is hidden, and so is a total from which somebody can
  calculate it. This counts records and not people: a customer with five orders is a group of five.
- **No new name without you.** You see all names before you publish. A name that comes later, for example a new customer, goes
  into "Other" until you publish the view again. Periods of time, yes and no, and the choices of a field appear without a question.
- **Two digits of each number**, if you do not choose all digits. All digits with less than one hour between two readings
  need a second yes, because readers can then see what each new record added.
- **The time of the numbers**, in UTC.

You choose the time between two readings: 1, 5 or 15 minutes, 1 or 6 hours, a day or a week. The readers cost the database
nothing, because it makes each page one time for all of them.

A page has no script and loads nothing from other addresses. It ends on its last day, which is in one year if you choose no other.

## When a page is gone

A reader then sees "This chart is not available."

| What happened | When |
| --- | --- |
| Somebody stopped or removed the view | at once |
| Its token lost the right to publish | within some seconds |
| Its last day ended, at midnight UTC | within some seconds |
| A field, a formula or the collection changed | with the next reading. The list says why |
| The numbers cannot be read for another reason | one hour after the next numbers should be there |
| The database server does not run | after one hour |

A page that somebody saved or copied before stays with that person.

## Let other people reach it

The port sends finished pages and knows no user. Choose one way:

### A tunnel for some people

Nothing is open to the internet. Each reader needs a key of SSH that can open only this port, for a user without a shell. In this example, the user is
`views`. First permit this user only connections **to** the machine, and no socket files. Without this step, the key of a reader can also open a port on the machine, with
`ssh -R`. While the server is stopped, this can be the port of the database, and programs on the machine would then send their tokens to the reader:

```bash
printf 'Match User views\n    AllowTcpForwarding local\n    AllowStreamLocalForwarding no\n' | sudo tee /etc/ssh/sshd_config.d/60-honk-views.conf && sudo sshd -t && sudo systemctl reload ssh
```

Then write this line into the `authorized_keys` of the user, one for each reader:

```text
restrict,port-forwarding,permitopen="127.0.0.1:7720" ssh-ed25519 AAAA…
```

A reader opens the tunnel with:

```bash
ssh -N -L 7720:127.0.0.1:7720 views@db.example.com
```

The links then start with `http://127.0.0.1:7720`. With `-R 7731:127.0.0.1:22` in the place of `-L ...`, the same key must get the message
`remote port forwarding failed`.

### A proxy on the same machine

A proxy such as Caddy or nginx has the public address and the certificate, and sends the requests to `127.0.0.1:7720`. The firewall
opens only the port of the proxy. A rule of the proxy can ask readers to sign in.

**Give the proxy a limit for each reader.** The port sees one address for all of them, so without this limit one person with many connections can
keep the others out. In nginx:

```text
limit_conn_zone $binary_remote_addr zone=views:10m;

server {
  location / {
    limit_conn views 10;
    proxy_pass http://127.0.0.1:7720;
  }
}
```

Caddy needs a module for such a limit. When another proxy or a load balancer is in front of nginx, `$binary_remote_addr` is its address, and
the limit belongs there.

### The port itself, for a load balancer or a private network

Use an address of the machine in its private network, and never the one of the internet:

```bash
sudo systemctl edit honkdb-views.socket
```

```text
[Socket]
ListenStream=
ListenStream=10.0.0.7:7720
```

The program refuses such a port without a certificate. Use **another certificate than the one of port 7600**, because this program must not know the
key of the database server. systemd gives the files to the program:

```bash
sudo systemctl edit honkdb-views.service
```

```text
[Service]
LoadCredential=cert:/etc/honkdb-views/cert
LoadCredential=key:/etc/honkdb-views/key
```

Then write this line into `/etc/honkdb/views.conf`, and restart `honkdb-views.socket`:

```sh
VIEWS_OPTIONS=--tls-cert /run/credentials/honkdb-views.service/cert --tls-key /run/credentials/honkdb-views.service/key
```

After a new certificate, restart `honkdb-views.service`.

When the load balancer adds TLS and nobody else reaches the private network, the line is `VIEWS_OPTIONS=--without-tls`, and no certificate is necessary.

- For the check of a load balancer, use the path `/healthz`.
- **Azure sends these checks from `168.63.129.16`**, which the package refuses, because a machine also gets its login there. Add
  `IPAddressAllow=168.63.129.16` below `[Socket]` and `[Service]`. The program still cannot open a connection to it.
- In the firewall, open port 7720 only for the load balancer or your network. **Port 7600 stays closed.**

### Tell the apps the address

The apps show a complete link when the database server knows the address of the readers. Write it into `/etc/honkdb/server.conf`, and
restart the server:

```sh
HONKDB_OPTIONS=--views-address https://views.example.com
```

Use a name that no other app has. A page then never gets the cookies of another app.

## Put it into a website

Select the address of the website when you publish the view. Only this website can then show the page:

```html
<iframe src="https://views.example.com/3f2a0c5d7e9b1f4a6c8e0d2b4f6a8c1b" title="Orders"
  sandbox="allow-scripts" width="100%" height="680"></iframe>
```

The page has no script. A browser lets a page load itself again only with `allow-scripts`. Do not add `allow-same-origin`.

## What to know

- The link has 128 random bits, but do not use it as a secret: it is in the code of each website that shows the page, and people pass it on.
- With the package, the finished pages are in a folder in the memory of the machine, and not encrypted. They have only what readers see.
- The settings of the views and the names that you confirmed are in `shop.honk.views` beside the database. This file is not encrypted, and
  not in a backup. It keeps the name of a record that you purge, see [after a purge](after-purge.md).
- All readers together get at most 1 MiB in a second, because public traffic can cost money. `--kib-per-second` changes this.
  One network gets at most a quarter of it, after a start of 512 KiB. Each address of a load balancer counts as one network, so give a larger number
  there when readers see `busy`. A proxy on the same machine has no such limit.
- [Security](../SECURITY.md#live-views) has the protection and its limits.
