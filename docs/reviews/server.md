# Review of the server, December 2026

An independent reader got the code of the server, the tokens and the container, and the question "how
do you stop it, read data without a token, or lose data?". The reader did not write this code. It was
another AI agent and not a person, so this review does not replace one by a security company.

It found 13 points. No point gave data to a client without a token.

| # | Point | Result |
|---|---|---|
| 1 | A stranger could reserve the memory for requests with a large `Content-Length` on a route without a body, and so block all writers | Fixed: such a request gets an error before any reservation. Test `a_request_without_a_body_cannot_announce_one` |
| 2 | The JSON text of an answer was not in the memory budget | Fixed: rows are freed while the text is written, and the text has a limit |
| 3 | A request in JSON can need 16 times its size when it is open | Fixed: the budget counts it |
| 4 | A log that nobody reads stopped the server | Fixed: one thread writes, and new lines are lost and counted |
| 5 | `/readyz` and the new certificate used the disk on a thread for connections | Fixed: a task in the background looks every 5 s. The look at the token file stays on each request, so that a removed token stops at once |
| 6 | The limit of a parent group and of cgroup v1 was not seen | Fixed. The server uses at most 70% of the memory |
| 7 | One address could take all connections | Fixed: at most a half. Test `one_address_cannot_take_all_connections` |
| 8 | A stop signal could hide a failed sync | Fixed: the program still ends with an error |
| 9 | An agent could see the text of an internal error | Fixed: it is only in the log |
| 10 | A backup had its final name before its check, and could fill the disk | Fixed: `.partial`, and a check of the free space |
| 11 | A power cut could lose a new token | Fixed: the directory is synced too |
| 12 | A certificate and a key that do not fit each other during a renewal | Fixed: the server keeps the old pair until the new one fits |
| 13 | GPFS and a disk in memory are not detected. Requests that the HTTP library refuses are not in the log | Accepted |

## Found by our own test after the review

With 20 clients that sort 63,000 rows, the server was stopped by Linux in a container with 1 GiB. The
allocator keeps freed memory for each thread, and each query ran on another thread. Queries now have a
fixed number of threads. The same test with a budget of 1 GiB:

| | Before | After |
|---|---|---|
| Memory after the sorts | 914 MiB | 175 MiB |
| Memory at the end | 1,387 MiB | 317 MiB |
| Sorts for each second | 47 | 44 |

A run of 5 minutes with 100 clients showed that memory still grew slowly, to 496 MiB. With only 2 pools
of the allocator, it stayed at 337 MiB from the first minute, so the program itself keeps nothing. The
container now has 8 pools: memory stops at about 415 MiB.

## Still open

- No limit for the requests or queries of one token.
- No person from outside has reviewed the code.
