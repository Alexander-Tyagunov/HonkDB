# People and apps

A server knows people and apps. Each one has a name, a role and the right to the notes of agents. They are in `shop.honk.users`, beside the
database, and `honk user` manages them.

| | A person | An app |
| --- | --- | --- |
| Signs in with | the keys of a computer, which the password of the person opens | a token |
| Gets access with | a one-time password for each computer | the token, one time on the screen |
| Ends | never, or after `--days N` | after 90 days, after `--days N`, or never with `--no-end` |
| Can change users and roles | with the role `admin` | no |

The server never gets the password of a person. It has only the public key and a SHA-256 of the other key.

## The first admin

A new database has no user. Make the first admin on the computer with the file:

```bash
honk user setup shop.honk
```

The command prints a one-time password. It works one time in the next 24 hours, and only to join. There is no default password that somebody
could forget to change. Give it to the first admin, who selects a name and joins from their own computer:

```bash
honk login add ssh://HOST --server-cert server.pem --name anna
```

`server.pem` is the certificate of the server, from its `--tls-cert`. Copy it from the server, and not from the network. The one-time password goes
only to the server with this certificate. On the computer of the server, use `https://127.0.0.1:7600` with the certificate, or `unix:DIR` for its
[socket](server.md), which needs no certificate.

When the first admin has no computer yet, `honk user setup` prints a new one-time password. The old one stops.

## Your key ring

The first `honk login add` asks you for a password for your key ring. This one password opens the keys for all your databases, so you sign in one
time and not one time for each database. Each database still has other keys, and learns nothing about the others.

- The key ring is `~/.honk/ring/keys`. It is encrypted, and only you can read it.
- Nobody can reset its password. If you forget it, remove the file and ask an admin of each database for a new one-time password.
- After 5 wrong passwords, all programs on this computer wait before the next try, up to 5 minutes.

```bash
honk login list
honk query ssh://HOST 'orders | take 5'
honk login password
```

`honk login password` changes the password and makes new keys at each database, so an old copy of the key ring is of no use. It names the
databases that it could not reach. Run `honk login renew` later for these.

When you have two names at one server, select one with `--login NAME`, or with `https://NAME@127.0.0.1:7600` on the computer of the server. In
`ssh://NAME@HOST`, the name is the one for SSH. When the server gets a new certificate, use `honk login certificate`.

## Add a person

```bash
honk user add shop.honk ben --person --role write
```

Ben joins with the one-time password from each computer. For the next computer, `honk user invite shop.honk ben` prints another one. A person can
have 20 computers. A computer that nobody used for 30 days must join again.

An admin can do all of this from another computer with `ssh://HOST` in place of the file. The key of the admin signs each change, so a stolen token
of an admin can read and write, but cannot make a user.

## Add an app

```bash
honk user add shop.honk website --role write
```

It prints a token one time. [The server](server.md#tokens) shows how to keep it in a file and not on the screen. `honk user token shop.honk website`
prints a new one, and the old one stops.

For an app that only reads and one that writes, make two users. An app can be an admin only with a last day.

## Use the browser

[The Web view](web.md#people-and-apps-in-the-web-view) has the same list under **Users**, for a file on your computer and for each server that you joined as
an admin. There you can add and change people and apps, and make a role for only some collections. The admins stay with the command.

```bash
honk web-view shop.honk ssh://HOST
```

You type the password of your key ring one time on the start page, and it opens all your servers. A change of the users of a server asks for it again.

[The desktop app](server.md#in-the-desktop-app) opens your servers with the same password. It has no list of the users.

## Rights

| Role | Can |
| --- | --- |
| `read` | read all data |
| `write` | also change all data |
| `admin` | also back up, purge, and set how long the history stays. A person can also change users, roles, triggers and scheduled actions |
| `backup` | make a backup and read the metrics, and nothing else |
| your own role | read or write only some collections or records |

For only some collections, make a [role of the database](server.md#tokens) first:

```bash
honk role shop.honk reports 'read orders; read products'
honk user add shop.honk dashboard --role reports
```

The server refuses to remove a role while a user has it.

### Notes of agents

A user does not see [the memory](memory.md) until an admin gives this right. Without it, the user gets the same answers as from a database without
notes. There are two exceptions: a name that the memory has or had is not free for a collection, and the user cannot take back a change that also
has notes.

| `--knowledge` | Role | Can |
| --- | --- | --- |
| `none`, also without this option | each | nothing |
| `use` | `read`, `write` | find and read notes |
| `add` | `write` | also save and delete notes |

An admin can always do both. For a role of the database, its rule decides, for example `read orders; write memories where by = me()`.

```bash
honk user change shop.honk ben --knowledge add
```

## Look, change and remove

```bash
honk user list shop.honk
honk user change shop.honk ben --role read
honk user forget shop.honk ben laptop
honk user remove shop.honk ben
```

- The server uses the change from the next request. It does not need a restart.
- A write that did not start yet is refused, and saves nothing.
- A query, an export or a write that runs stops within some seconds. The rows that an export sent before are at the client.
- The last admin without a last day stays. Add another one first.
- The name of a removed user is not free. A role with `me()` would give a new user the records of the old one. `--again` permits the name.

**A lost computer:** run `honk user invite shop.honk ben --end-others`. It stops all computers of this person and prints a one-time password for the next one.

**All admins are lost:** the owner of the file can add another person with the role `admin` on the computer of the server.

## After a restore

A backup has no users. When you copy `shop.honk.users` too, look at `honk user list` before you start the server: an older copy can have users that you removed later,
and rights that you took away. A new user gets the records of an earlier user with the same name when a role has `me()`, because the records have only the name.

## What this does not protect

- A person who can read the file of the database, such as `root` on the server, does not need a user.
- A program with your rights on your computer can wait until you open the key ring, and read the keys then.
- Each app with the role `write` can change what the other apps read.

[SECURITY.md](../SECURITY.md) has the threats and the measures.
