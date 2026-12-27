# Charts for another computer or a cloud

`lobster charts` keeps a chart up to date as a finished web page in a folder. You copy the page to the place where
people read it. The database can stay in a private network, because nobody who opens the page reaches it.

```text
database  <-- reads, one token --  the program  -->  folder  -- your copy -->  your website, bucket or app
```

**You decide who can open a page, with your network or your app.** LobsterDB does not know where the page goes and does
not check its readers. So it makes each page as if everybody could open it. Everybody who opens a page can read, copy and
keep its numbers.

**For most cases, [live views](live-views.md) are simpler:** the machine of the database shows them itself, at a port that has no way to the data, and
the apps have a list of them. Use this page when no reader may reach the machine of the database at all.

It works on Linux and macOS, and not on Windows. For a chart in a website on the same computer, with a 3D view that a
reader can turn, see [Live frames](frames.md).

## Add a chart

Use a normal user for all commands here. `lobster charts` refuses to run as root.

1. Next to the database, make a role that can only read what the chart needs, and a token for this one chart. The last
   day of the token is the last day of the chart:

   ```bash
   lobster role shop.lobster chart 'read orders'
   ```

   ```bash
   ( umask 077; lobster token add shop.lobster order-chart --role chart --days 90 > chart.token )
   ```

2. In the app or the web app, make a plot, select **Export this chart** and then **Live frame**. Select new numbers every
   hour or less often. The window asks for the address of a website. A live frame needs it and `lobster charts` does not use it,
   so any address with `https` is good here. The app writes a file to your folder for downloads. The file has no numbers and no token. The command
   in the window is for a live frame, so do not use it.

3. Add the chart. With `lobster serve shop.lobster --socket run` on the same computer:

   ```bash
   lobster charts add lobster-frame-1767225600 --socket run --token-file chart.token
   ```

   With `lobster serve` on another computer, give its address and its certificate. `lobster charts` accepts only exactly
   this certificate:

   ```bash
   lobster charts add lobster-frame-1767225600 --server 10.0.0.7:7600 --server-cert server-cert --token-file chart.token
   ```

   The command shows the title, some of the numbers, **each name that goes out**, the role and the last day. Read
   them, and type the title of the chart. The command then tells the name of the page, for example
   `3f2a…b7.html`.

4. Remove `chart.token`, because the chart has its own copy.

5. Make a folder for the pages that only your user can change, and start the program:

   ```bash
   mkdir -p pages && chmod 755 pages && lobster charts write --to pages
   ```

   It writes the pages, and later the new numbers, until you stop it. It listens on no port.

## Commands

| Command | What it does |
| --- | --- |
| `lobster charts add NAME` | Checks a prepared file, shows what goes out, asks, and adds the chart |
| `lobster charts write --to DIR` | Keeps the pages of all charts up to date. One program for each folder of pages |
| `lobster charts list` | Shows all charts |
| `lobster charts names ID` | Reads a chart now, or says why its page is empty. It shows new names and asks if they can go out |
| `lobster charts remove ID` | Removes a chart. `lobster charts write` deletes its page within some seconds |

The charts are in `.lobster/charts` in your home folder, or in the folder of `--folder`. Only your user can open it. It
has the tokens, so it must not be in the folder of the pages.

## What a page shows

- **Groups, and never single records.** A chart can count, add or average records for each name or each period of time.
  `lobster charts add` refuses points, a histogram, the lowest or highest value, a line over plain numbers, the 3D view of records, and a
  chart from a query that you wrote.
- **No group with fewer than 5 records.** It goes into "Other" or is hidden, and so is a total from which somebody can
  calculate it. This counts records and not people: a customer with five orders is a group of five.
- **No new name without you.** A text or a linked record can have a new name at any time, for example the email
  address of a new customer. Such a group goes into "Other", or it is not on the page, until you confirm the name with
  `lobster charts names`. Periods of time, yes and no, and the choices of a field appear without a question. Who can add a choice to the
  field can thus add its name to the page.
- **A renamed linked record is a new name too.**
- **The time of the numbers**, in UTC.
- **Rounded numbers, and a sentence that says so.** From 10,000 on, a number has three digits: 18,646 is shown as 18,600. With **Show only
  two digits of each number**, the values have two digits, and numbers of records are a multiple of 5.

A page has no script and loads nothing from other addresses. It has at most 256 KiB. An open page loads itself again after
the time that you selected.

**Two readings can tell what a new record added.** Select one day and not one hour, or numbers with two digits, when this
matters.

## When a page becomes empty

An empty page says only "This chart is not available."

| What happened | When the page is empty |
| --- | --- |
| You removed the token, its role got a right to write, or the server refuses it | within about a minute |
| The server has another certificate | within about a minute |
| The role lost the collection or a field, or a computed field changed | within about a minute |
| The role reads fewer records than before | not empty. The numbers change within about a minute, or after one hour at most when many charts are slow |
| The last day ended | within some seconds. The day ends at midnight UTC |
| The database server does not answer | after one hour. Until then, the page keeps its last numbers |
| The page cannot be written, for example because the disk is full | the page is deleted, not empty |

`lobster charts names ID` tells the reason. **When `lobster charts write` itself does not run, the pages stay as they
are.** So look at the program from outside, see [below](#look-at-it).

A copy in another place changes only when your copy changes. The times above are for the folder.

## Put a page into a website

`lobster charts add` shows this code. Write your address into it:

```html
<iframe src="https://charts.example.com/3f2a0c5d7e9b1f4a6c8e0d2b4f6a8c1b.html" title="Orders"
  sandbox="allow-scripts" width="100%" height="680"></iframe>
```

The page has no script. A browser lets a page load itself again only with `allow-scripts`. Do not add
`allow-same-origin`.

## Keep it running

This is for a Linux machine with systemd. **Use another machine than the one of the database.** In a cloud, each program on
a machine can usually ask for the identity of this machine, and the one of the database can perhaps read backups or the key of the
encryption.

Between the two machines, use TLS. Make a certificate next to the database, for one year here:

```bash
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 -subj /CN=lobster -keyout server-private -out server-cert
```

Start the server with `--listen 10.0.0.7:7600 --tls-cert server-cert --tls-key server-private`. Let the firewall open this port only
for the machine with the charts. Copy only `server-cert` to that machine, and never `server-private`. To change the
certificate later, exchange the file on both machines. The pages can be empty between the two steps.

On the machine for the charts, install the same version of `lobster` as `/usr/local/bin/lobster`. Then make a user for the
charts, another one for the copy, and the two folders:

```bash
sudo useradd --system --create-home lobster-charts && sudo useradd --system --create-home lobster-copy
```

```bash
sudo install -d -o lobster-charts -g lobster-charts -m 700 /var/lib/lobster-charts && sudo install -d -o lobster-charts -g lobster-charts -m 755 /srv/lobster-charts
```

The user `lobster-charts` must own the token and the prepared file, or `lobster charts add` cannot read them. Copy both to
the machine over SSH, move them like this, and delete your own copies:

```bash
sudo install -o lobster-charts -g lobster-charts -m 600 chart.token lobster-frame-1767225600.json /home/lobster-charts/ && rm chart.token lobster-frame-1767225600.json
```

Run the commands for charts as this user, and `lobster charts add` in its home folder:

```bash
sudo -u lobster-charts lobster charts list --folder /var/lib/lobster-charts
```

Copy [lobster-charts.service](../deploy/lobster-charts.service) to `/etc/systemd/system`. **Write the address of your
database server into `IPAddressAllow`.** The program can then reach no other address. Some systems ignore this rule. To test yours, use this command, which must show an
error and no page:

```bash
sudo systemd-run --wait --pipe -p IPAddressDeny=any curl -sS --max-time 5 https://example.com
```

Then start the program:

```bash
sudo systemctl enable --now lobster-charts
```

## Copy the pages

Each program that copies files can do this. Whatever you use, it must do four things:

1. Copy only files with the name of a page, and never follow a link.
2. Delete each page in the other place that is not in the folder any more. Otherwise a removed chart stays there for ever.
3. Run one time after the other, and never two times at once. Otherwise an old copy can overwrite an empty page with numbers.
4. Try again after a failure, and tell you.

[lobster-charts-copy.sh](../deploy/lobster-charts-copy.sh) does this each minute for each storage that has a command. It also
refuses a file that does not start like a page of `lobster charts`, and it deletes the copy of a page that is too old because
`lobster charts write` stopped. When it cannot send an empty page, it deletes the old one. It does not see when somebody else changes a
page in the storage, so let nobody else write there. Copy it to `/usr/local/bin/lobster-charts-copy` and make it executable. Copy
[its service](../deploy/lobster-charts-copy.service) and [its timer](../deploy/lobster-charts-copy.timer) to
`/etc/systemd/system`. Then write `/etc/lobster/charts.conf`, which tells it how to reach the storage. This example is for a
web server on the same machine, with the folder `/var/www/charts` that belongs to `lobster-copy`:

```sh
PAGES=/srv/lobster-charts
to=/var/www/charts
list() { ls "$to"; }
upload() { install -m 644 "$1" "$to/.new" && mv "$to/.new" "$to/$2"; }
delete() { rm "$to/$1"; }
```

[Google Cloud](charts-gcp.md) has the functions for a bucket.

```bash
sudo systemctl enable --now lobster-charts-copy.timer
```

## Decide who can open a page

LobsterDB has no part in this, so check it yourself. There are three usual ways:

- **Everybody.** A web server or a load balancer shows the pages at a public address. Nobody may get a list of the pages, or
  a reader of one chart finds all others. So switch the list of a folder off, and give a load balancer only the right to read a file, and not to
  list the storage. Open the address without the name of a page: it must show an error. The name of a page has 128 random
  bits, but do not use it as a secret: it is in the code of each website that shows the page.
- **A private network.** The same, also without a list, at an address that only your network reaches.
- **People who sign in to your app.** The server of your app reads the page from a storage that only it can read, and sends
  it to the reader:
  - Check for each request that this person may see this chart. It is not enough that somebody is signed in.
  - Keep a fixed list of charts and files in the app. Never take the name of the file from the address of the request.
  - Send `Cache-Control: no-store`, and use no shared cache. A cache that ignores this line would show the chart of one person to another.
    To test it, open a chart signed in, and then the same address signed out.
  - Refuse a file that is older than the time between two readings and two hours.

In each case, let the web server send these lines with a page. They stop scripts and forms also when somebody exchanged
the page, and only your website can show it:

```text
Content-Security-Policy: default-src 'none'; style-src 'sha256-…'; base-uri 'none'; form-action 'none'; frame-ancestors https://www.example.com; sandbox allow-scripts
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
Strict-Transport-Security: max-age=31536000
```

The value after `style-src` must be the one of your version of `lobster`. This prints it. Without the right one, a page has no
colors:

```bash
grep -ho "style-src '[^']*'" /srv/lobster-charts/*.html | sort -u
```

Each reader can see the list after `frame-ancestors`. Do not write names of customers there who must not know of each
other.

Look for what your cloud permits by itself. A new bucket often lets each member of a project read it, or change it.

## Look at it

A page with old numbers looks like a good one, and only its line with the time tells it. So let something outside of this
machine tell you when the copy did not run for an hour.

On the machine, these commands show the last lines of both programs:

```bash
journalctl -u lobster-charts -u lobster-charts-copy --since -1h
```

## Take a page away

1. `lobster charts remove ID`, with the `--folder` from above. The page leaves the folder within some seconds, and the other
   place after the next copy.
2. Open the public address of the page. It must show an error. If it still shows the chart, a cache has it.
3. Next to the database, `lobster token remove shop.lobster order-chart`.

In an emergency, do not wait for the copy: delete the file in the other place, and then clear the cache there. Do step 1 too, or the
next copy brings the page back. Nobody can take back what a reader has already seen or saved.

## What this does not protect

- Who takes over the machine for the charts gets the tokens, and can read all that their roles permit until the last day.
  So give each token a role with only the collections of its chart.
- Who takes over this machine can also show wrong numbers on your pages.
- Who can write to the database can change the numbers of a chart. A new name still needs you.
- The database server sees a chart as each other client: a slow chart needs its time and memory there.

## Limits

| Limit | Value |
| --- | --- |
| Charts | 100 |
| Shortest time between two readings | 1 hour |
| One page | 256 KiB |
| Rows of a chart | 10,000 |
| Charts that read at one time | 2 |
| One reading, with all its queries | 2 minutes |
| Longest time without an answer of the server | 1 hour |
| Check of the token and the role | every 30 seconds |
