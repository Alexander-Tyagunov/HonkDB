# Charts from a private database on Google Cloud

This is an example for [Charts for another computer or a cloud](charts.md). Read that page first. The database is on the
machine of [deploy-gcp.md](deploy-gcp.md) and stays in its network. A second small machine reads the charts and copies the pages
to a bucket. A load balancer shows the pages **to everybody on the internet**. For people who sign in to your app, do steps 1 to
4, and let your app read the bucket, see [below](#show-them-in-your-app-instead).

These commands cost money from the first hour, see [Cost](#cost). **No command with `gcloud` on
this page has run in a real project.** They were compared with the official documents on 2026-12-26. The parts that ran are the
script for the copy, with a folder in place of the bucket, and the certificate of step 3 with the script for the backup and a
stand-in for `gcloud`.

If [one command](deploy-gcp.md#one-command) made the machine of the database, its network and service account have other names. Write those in the commands
here, see the table there.

Do all steps in one terminal, because they use these names. Bucket names are unique in all of Google Cloud:

```bash
export ZONE=us-central1-a REGION=us-central1 CHARTS=my-lobster-charts-4711 PROJECT=$(gcloud config get-value project) NAME=charts.example.com
```

```bash
export NUMBER=$(gcloud projects describe $PROJECT --format='value(projectNumber)')
```

## 1. The bucket

It has only finished pages. No deleted page stays in it, so a page that you take away is gone
([create](https://docs.cloud.google.com/sdk/gcloud/reference/storage/buckets/create)):

```bash
gcloud storage buckets create gs://$CHARTS --location=$REGION --uniform-bucket-level-access --public-access-prevention --soft-delete-duration=0
```

**Google lets each Viewer of the project read a new bucket, and each Editor change it**
([roles](https://docs.cloud.google.com/storage/docs/access-control/iam-roles)). Remove these four rights:

```bash
for role in legacyBucketReader legacyObjectReader; do gcloud storage buckets remove-iam-policy-binding gs://$CHARTS --member=projectViewer:$PROJECT --role=roles/storage.$role; done
```

```bash
for role in legacyBucketOwner legacyObjectOwner; do gcloud storage buckets remove-iam-policy-binding gs://$CHARTS --member=projectEditor:$PROJECT --role=roles/storage.$role; done
```

The second machine gets an identity of its own, which can change only this bucket:

```bash
gcloud iam service-accounts create lobster-charts --display-name="LobsterDB charts"
```

```bash
gcloud storage buckets add-iam-policy-binding gs://$CHARTS --member=serviceAccount:lobster-charts@$PROJECT.iam.gserviceaccount.com --role=roles/storage.objectUser
```

## 2. The second machine

It is in the network `lobster`, where the firewall lets in only SSH through IAP:

```bash
gcloud compute instances create lobster-charts --zone=$ZONE --machine-type=e2-micro --network=lobster --image-family=ubuntu-2404-lts-amd64 --image-project=ubuntu-os-cloud --service-account=lobster-charts@$PROJECT.iam.gserviceaccount.com --scopes=cloud-platform --shielded-secure-boot --shielded-vtpm --shielded-integrity-monitoring
```

Only this machine can reach the port of the database. The rule names the identities of both machines, and no address
([rules](https://docs.cloud.google.com/vpc/docs/firewalls)):

```bash
gcloud compute firewall-rules create lobster-charts --network=lobster --direction=INGRESS --action=allow --rules=tcp:7600 --source-service-accounts=lobster-charts@$PROJECT.iam.gserviceaccount.com --target-service-accounts=lobster@$PROJECT.iam.gserviceaccount.com
```

## 3. TLS on the machine of the database

Read [what the separate user of the backup does not protect](install.md#back-up-each-hour) before you open the port.

If the server already has a certificate from step 6 of [deploy.md](deploy.md), you can use it, but `lobster charts` accepts
only exactly one certificate. After each renewal, you must copy the new one, or the pages become empty. For a private
database, a certificate of your own is simpler. On the machine of the database:

```bash
sudo install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/tls
```

```bash
sudo openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 -subj /CN=lobster.internal -addext subjectAltName=DNS:lobster.internal -keyout /srv/lobster/tls/privkey.pem -out /srv/lobster/tls/fullchain.pem && sudo sh -c 'chown lobsterdb:lobsterdb /srv/lobster/tls/*.pem && chmod 400 /srv/lobster/tls/*.pem'
```

Write this line as root into `/etc/lobsterdb/server.conf`. If the file has a line `LOBSTERDB_OPTIONS=` already, add
these options to its end. On a machine from [one command](deploy-gcp.md#one-command), first remove the limit as in
[step 6 of deploy.md](deploy.md#6-open-it-to-other-computers). The firewall lets in only the second machine:

```sh
LOBSTERDB_OPTIONS=--listen 0.0.0.0:7600 --host lobster.internal --tls-cert /srv/lobster/tls/fullchain.pem --tls-key /srv/lobster/tls/privkey.pem
```

```bash
sudo systemctl restart lobsterdb; systemctl status lobsterdb --no-pager
```

The backup must use TLS too. Give the name to the machine itself:

```bash
echo "127.0.0.1 lobster.internal" | sudo tee -a /etc/hosts
```

The service of the backup cannot open `/srv/lobster/tls`, because the private key is there. So give it a copy of the certificate, and make
this copy again when you change the certificate:

```bash
sudo install -o root -g root -m 644 /srv/lobster/tls/fullchain.pem /etc/lobsterdb-server.pem
```

**Never put this certificate in `/etc/ssl/certs`.** It can sign other certificates. After the next update of that folder, programs
on the machine would trust it for every website, and the server has its private key.

In `/etc/lobsterdb/backup.conf`, add the first two lines, and replace the line `upload` with the third one, with the name of your bucket:

```sh
LOBSTER_URL=https://lobster.internal:7600
export CURL_CA_BUNDLE=/etc/lobsterdb-server.pem
upload() { env -u CURL_CA_BUNDLE gcloud storage cp --quiet "$1" gs://my-lobster-backups-4711; }
```

`gcloud` uses the variable `CURL_CA_BUNDLE` too. Without `env -u`, it trusts only your certificate, refuses the servers of Google and
uploads nothing. Try the backup, which must say `uploaded main-….lobster`, and look for the file in the bucket:

```bash
sudo systemctl start lobsterdb-backup; sudo journalctl -u lobsterdb-backup -n 5 --no-pager
```

Show the certificate with `cat /etc/lobsterdb-server.pem`. It is not secret. The file `privkey.pem` is, so it stays in its folder.

## 4. The programs on the second machine

This shows the private address of the database:

```bash
gcloud compute instances describe lobster --zone=$ZONE --format='value(networkInterfaces[0].networkIP)'
```

Copy the program `lobster` for Linux, the files of `deploy`, and the prepared file and the token of each chart. For the last two, see
[Keep it running](charts.md#keep-it-running). The command copies them to your own folder on the machine:

```bash
gcloud compute scp --recurse lobster deploy lobster-frame-1767225600.json chart.token lobster-charts:~ --zone=$ZONE --tunnel-through-iap
```

On the second machine, do [Keep it running](charts.md#keep-it-running) and [Copy the pages](charts.md#copy-the-pages). Save the certificate as
`/var/lib/lobster-charts/server-cert`. Add each chart with `--server`, the private address and port 7600.

This is `/etc/lobster/charts.conf`, with the name of your bucket:

```sh
PAGES=/srv/lobster-charts
bucket=gs://my-lobster-charts-4711
export HOME=/home/lobster-copy
PATH=$PATH:/snap/bin
list() { names=$(gcloud storage ls "$bucket") && printf '%s\n' "$names" | sed 's|.*/||'; }
upload() { gcloud storage cp --quiet --content-type='text/html; charset=utf-8' --cache-control='public, max-age=60' "$1" "$bucket/$2"; }
delete() { gcloud storage rm --quiet "$bucket/$1"; }
```

Start the copy one time and look at the bucket:

```bash
sudo systemctl start lobster-charts-copy && gcloud storage ls gs://my-lobster-charts-4711
```

## 5. The load balancer

First, print the policy of the pages on the second machine, as in
[Decide who can open a page](charts.md#decide-who-can-open-a-page). Write it into this command, with the address of your website
after `frame-ancestors`. Each cache keeps a page for 60 seconds at most, and shows no older one when the bucket does not answer
([headers](https://docs.cloud.google.com/load-balancing/docs/https/custom-headers)):

```bash
gcloud compute backend-buckets create lobster-charts --gcs-bucket-name=$CHARTS --enable-cdn --cache-mode=FORCE_CACHE_ALL --default-ttl=60 --client-ttl=60 --serve-while-stale=0 --no-negative-caching \
  --custom-response-header="Content-Security-Policy: default-src 'none'; style-src 'sha256-WRITE-IT-HERE'; base-uri 'none'; form-action 'none'; frame-ancestors https://www.example.com; sandbox allow-scripts" \
  --custom-response-header='X-Content-Type-Options: nosniff' \
  --custom-response-header='Referrer-Policy: no-referrer' \
  --custom-response-header='Strict-Transport-Security: max-age=31536000'
```

Google now makes an identity for all load balancers of the project. Give it only the right to read a page whose name it knows, and
**give it no other bucket**. Google's page about
[private buckets](https://docs.cloud.google.com/load-balancing/docs/https/ext-load-balancer-backend-buckets) uses the role
`storage.objectViewer`. This guide does not, because that role can also list the bucket
([roles](https://docs.cloud.google.com/storage/docs/access-control/iam-roles)). Then a reader of one chart could find the names of all
others. Nobody has tried the smaller role with a load balancer yet, so do the checks of step 6:

```bash
gcloud storage buckets add-iam-policy-binding gs://$CHARTS --member=serviceAccount:service-$NUMBER@https-lb.iam.gserviceaccount.com --role=roles/storage.legacyObjectReader
```

Make the address, and let the name in DNS point to it:

```bash
gcloud compute addresses create lobster-charts --global && gcloud compute addresses describe lobster-charts --global --format='value(address)'
```

```bash
gcloud compute ssl-certificates create lobster-charts --domains=$NAME --global
```

```bash
gcloud compute url-maps create lobster-charts --default-backend-bucket=lobster-charts
```

```bash
gcloud compute ssl-policies create lobster-charts --min-tls-version=1.2 --profile=MODERN --global
```

```bash
gcloud compute target-https-proxies create lobster-charts --url-map=lobster-charts --ssl-certificates=lobster-charts --ssl-policy=lobster-charts
```

**From this command on, everybody can open the pages:**

```bash
gcloud compute forwarding-rules create lobster-charts --global --load-balancing-scheme=EXTERNAL --network-tier=PREMIUM --address=lobster-charts --target-https-proxy=lobster-charts --ports=443
```

The certificate can need an hour after the change in DNS.

## 6. Check it

- `gcloud storage buckets get-iam-policy gs://$CHARTS` must show only three members: the owners of the project
  (`projectOwner`), `lobster-charts` with `objectUser`, and `https-lb` with `legacyObjectReader`. An owner, an editor or a viewer can also
  have a right to all buckets of the project or the organization. Look at these too.
- `curl -sI https://$NAME/THE-PAGE.html` must show the four lines of step 5.
- `curl -s https://$NAME/` must show an error, and no name of a page.
- `curl -s -o /dev/null -w '%{http_code}\n' https://storage.googleapis.com/$CHARTS/THE-PAGE.html` must show 403. The bucket itself is open
  to nobody.
- From your own computer, `curl --max-time 5 https://PUBLIC-ADDRESS-OF-THE-DATABASE:7600/readyz` must get no answer.
- Add a chart for a test, remove it, and open its address after two minutes. It must show an error.

The copy asks the bucket each minute. So make an alert for silence: in **Monitoring**, **Alerting**, select the metric
`storage.googleapis.com/api/request_count` of this bucket with the method `ListObjects`, and the condition **Metric absence** for one hour
([steps](https://docs.cloud.google.com/monitoring/alerts/metric-absence)). It tells you that the second machine does not run
and that the numbers on the pages are old.

## Take a page away in an emergency

```bash
gcloud storage rm gs://$CHARTS/THE-PAGE.html && gcloud compute url-maps invalidate-cdn-cache lobster-charts --path=/THE-PAGE.html --global
```

Then `lobster charts remove` on the second machine, or the next copy brings the page back. To take all pages from the internet at
once:

```bash
gcloud compute forwarding-rules delete lobster-charts --global
```

## Show them in your app instead

Leave out step 5. Give the identity of your app the role `roles/storage.legacyObjectReader` for this bucket, and to nobody else. It can
read a file whose name it knows, and that is enough, because your app has a fixed list. The
address of the app then needs the rules for [people who sign in](charts.md#decide-who-can-open-a-page). Do not put this address
behind Cloud CDN with `FORCE_CACHE_ALL`, because this mode ignores `private` and `no-store`
([cache modes](https://docs.cloud.google.com/cdn/docs/caching)).

## Cost

| Part | Price |
| --- | --- |
| Load balancer | $0.025 each hour, about $18 each month, and $0.008 for each GiB ([prices](https://cloud.google.com/vpc/network-pricing)) |
| `e2-micro` | [Machine prices](https://cloud.google.com/compute/vm-instance-pricing), and a public IPv4 address |
| Traffic | Each open page loads again after the time of its chart. **There is no limit for the requests**: many readers, or a person who wants to harm you, cost money. Set a [budget alert](https://docs.cloud.google.com/billing/docs/how-to/budgets). It warns and does not stop anything |

## Delete everything

```bash
gcloud compute forwarding-rules delete lobster-charts --global
```

```bash
gcloud compute target-https-proxies delete lobster-charts && gcloud compute url-maps delete lobster-charts && gcloud compute backend-buckets delete lobster-charts && gcloud compute ssl-certificates delete lobster-charts && gcloud compute ssl-policies delete lobster-charts && gcloud compute addresses delete lobster-charts --global
```

```bash
gcloud compute instances delete lobster-charts --zone=$ZONE && gcloud compute firewall-rules delete lobster-charts && gcloud storage rm --recursive gs://$CHARTS
```

```bash
gcloud iam service-accounts delete lobster-charts@$PROJECT.iam.gserviceaccount.com
```

Next to the database, remove the tokens with `lobster token remove`.
