# Memory

The memory keeps short notes for the next person or agent: a rule, a decision, a preference, or what a field means. The notes are in the
database file, beside the records that they explain.

A note is about one record, about a collection, or about the complete database. An agent finds the notes that fit its question, and gets the pinned ones
together with the schema.

**The commands and requests of this part are a draft**, and a new version can change them. The saved notes stay: each later version reads the notes of 0.4.0 and later.
Only the owner makes the memory. This marks the file, and then a HonkDB version without the memory cannot open it. A file without a memory does not change, and its agents do not see the tools for notes.

## Save and find a note

The first note of the owner makes the memory. `honk memory create shop.honk` makes an empty one.

```bash
honk memory remember shop.honk 'refund rule' 'We refund an order for 14 days after the delivery.' --about orders --also 'money back, return' --pinned
```

```bash
honk memory recall shop.honk 'can a customer get the money back?'
```

[Give an app and its agents a memory](memory-guide.md) has the steps for your own app.

An agent has the tools `remember`, `recall` and `forget` of [the MCP server](mcp.md#memory). A program uses
[`/v1/write` and `/v1/recall`](api/README.md#memory).

## What a note has

| Part | Meaning |
| --- | --- |
| `topic` | a short name for the one thing that the note is about, up to 120 bytes. `Refund_rule` and `refund rule` are the same |
| `text` | the note, up to 4,000 bytes. Write one fact that is clear without the conversation, with full names and dates |
| `also` | other words that somebody could search for, up to 1,000 bytes |
| `about` | the collection that the note is about |
| `record` | the id of the record of this collection that the note is about, such as one customer |
| `space` | for whom or what it is, such as `user:42` or `task:move`, up to 200 bytes. A recall without a space does not find it |
| `source` | where the writer has it from, up to 400 bytes. Nobody checks it |
| `pinned` | the note comes first when somebody asks without a question. A pinned note of the owner is also in `describe` |
| `until` | no recall shows the note after this time. A query, the history and a backup still have it |
| `links` | the ids of at most 8 other notes that belong to this one |
| `cites` | at most 8 records that show why the note is true, such as `orders/17`. A recall shows only the ones that the client can read |
| `vector` | the meaning as numbers. HonkDB makes it, see [below](#the-meaning-of-a-text), or your program sends one of its own model with the name of the model |
| `by`, `role` | the name of the token and its role. The engine writes them, and nobody can choose them |
| `version`, `created`, `updated` | the engine writes these too |

Leave out a part that a note does not have. An empty one is an error, because a program that lost the name of its user must not save a note for everybody.

## Replace a note

The same `topic`, `about`, `record` and `space` are the same note. So the memory has one answer to one question, and not five that contradict each other.

1. Another text for a topic that exists is an error, `note_exists`. An agent gets the note that is there.
2. The writer decides. When the new fact takes the place of the old one, it sends the version that it read in `replaces`. When both are
   true, it writes both in one text, or uses another topic.
3. When somebody else changed the note in between, the error is `record_changed`, and nothing is saved.

To send the same note again changes nothing. When a client with more rights sends the text of a note that is there, it needs `replaces`, and the note is then its
own. A note that replaces another one keeps its pin, and needs all other parts again.

`forget` deletes a note. A program and an agent must send the `version` that they read, and nothing is deleted when the note has another one now.
[The history](server.md#history-and-undo) has the earlier versions, so an undo can bring one back. `honk purge shop.honk
memories ID` removes a note with all its versions for ever, but it does not change your backups. A note with a link to it keeps the number.
A vector has the meaning of its text, so it is as private as the text, and it goes away with the note. A query shows it only when you select it, such as `memories | select id, model, vector`.

## Notes about one record

A note with `about` and `record` is about one record. Each customer can have its own note `habit`.

```bash
honk memory remember shop.honk habit 'Pays each invoice after the first reminder.' --about customers --record 42 --cite orders/17
```

```bash
honk memory recall shop.honk --about customers --record 42
```

The second command starts at the record. It gives the notes about the customer, then about the records that the customer links to, then about all customers, and then about the complete
database. So an agent needs one call, and no word of the notes. With a question, the best note comes first. `--id` reads single notes, such as the `links` of another one, and `--steps` shows how the recall
found each note.

- The note follows its record. A client that cannot read the record gets no sign of the note: not the text, the id, a link or a higher number in `more`.
- When the record is deleted, nobody gets the note. An undo that brings the record back also brings the note back.
- `honk purge` of the record also purges the notes about it. A note that somebody deleted before stays in the history until it is purged itself, and so
  does a note about something else that names the record in its text.
- A new record that gets the id of a deleted one also gets its notes, and a client that can read the new record reads them. Only the owner and a token with the role `write` or `admin` can select an id. Purge the old record before.
- `describe` shows no note about one record.

## See and correct the notes in the desktop app

The desktop app shows the notes of a database file. It cannot show the ones of a database on another computer yet.

- **A record** has the part **What agents know** with its notes. **Add a note** writes one about this record, and the pencil corrects or deletes one.
- **A table** has the column `notes` when there is a note about the collection. It shows the number of notes about each record. A click opens them. The column is not a field: no query and no
  export has it.
- **Knowledge** in the sidebar has all notes, as a graph and as a list. In the graph, a large sphere is a collection, a white one is a note, and a small blue one is a record that a note is
  about or cites. Drag to turn it, scroll to go nearer, and drag with Shift to move it. After a click on the graph, the arrow keys, plus and minus do the same.
- **A question** in the search shows the notes that an agent with the same words gets, in their order and with the reason for each: it has the words, it is near in meaning, or it is linked to another one. **Show what
  an agent gets here** starts at a record. Both are the same [recall](#how-a-recall-chooses) that an agent runs. They do not show what a model thinks, and HonkDB keeps no list of the questions.
- **Who can read it** is on each note. A person who opens the file is its owner, and sees all notes that are not over.

A note that you write or correct is a note of the owner, so an agent cannot change it, and all agents get it as your words. So the window for a correction shows every part that it saves: the
text, the other words for a search, the source, the space, the end, the linked notes and the cited records. Clear a part or take its mark away to leave it out. The window takes out signs that nobody
can see and says so. All other places show a code for them, such as `\u{202e}`.

A client with a [role](#who-can-write-and-read) of the database has its own notes, and nobody can replace one. When you correct one, the window saves a new note of yours. The note of the role stays until
you delete it.

## How a recall chooses

1. It takes the notes that the client can read, that are not over, and that are for everybody or for the `space` of the question.
2. It compares the words. A word that few notes have counts more, and a word in the topic counts two times. `refunds` also finds `refund`.
   Words such as `the` do not count.
3. It compares the meaning, and adds the result to the one of the words. A note without a vector of the same model has only its words. A note without a word of the question fits only when its meaning is clearly nearer than usual.
4. It follows the links. A note without a word of the question also fits when it has a link to a note that fits, or the other way round. A note of a
   client with fewer rights does not come by its own link to a note of a client with more, so nobody can put a text beside the notes of the owner. A linked note gets
   60% of the score of that note, or more when it has some of the words itself. So the first note is always one that has the words.
5. It returns the best 5 notes with at most 8,000 bytes. `limit` goes to 50 and `max_bytes` to 32,000. `more` counts the others that fit.

Without a question, the pinned notes come first, and then the newest ones. [The mathematics of a recall](memory-search.md) has the formulas and the proofs.

A client never gets a note through one that it cannot see.

**Other words still help.** The meaning finds a note about a refund for a question about "money back", but it misses some. Write other words in `also`, and
put other words for the same thing into the question. An agent can do both. A link helps too: the rule about returns can name the one about bank transfers.

## The meaning of a text

HonkDB has a small language model for one task: it turns a text into 384 numbers, and texts with a near meaning get near numbers. A note gets them when somebody saves it, and a question when
somebody asks it. You set up nothing, and **no text leaves the computer**. The model cannot write or answer, and it never calls another program or the network.

- **It knows English.** In another language, it can still find names and similar words, but not the meaning. A text with mostly other letters than the Latin ones, such as Cyrillic or Chinese ones, gets no numbers. It is then
  found only by its words. For another language, send vectors from a model of your own.
- It reads the first 128 parts of the topic, the text and `also` together: that is about 90 words. The words behind them are found, but they do not change the meaning. This is one more reason to write one fact in one note.
- A question of 14 parts took 12 ms on one 2.1 GHz Xeon processor, a note of 25 parts about 20 ms, and one with 128 parts about 120 ms. One request can have at most 20 notes without a vector of their own, and the command line has no limit. A server calculates for one request of each token at a time, and with at most half of its processors. Other requests with notes wait, and get `503 busy` after some seconds. With 32 requests of 20 long notes at the same time, on 4 processors, a query of another token still took less than 1 ms, and 24 of the 32 got `503`.
- A client that sends a `vector` decides itself. Then HonkDB calculates nothing. Only vectors of the same model are compared, so send one with the notes and with the questions. The name `all-MiniLM-L6-v2` is an error there, because only HonkDB can make these vectors. So nobody can choose numbers that put a note before the others for many questions.
- The model is [all-MiniLM-L6-v2](https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2) with the Apache License 2.0. It adds 23 MB to the program. We made numbers with 8 bits from its weights, and wrote
  the calculation ourselves. For 3,836 texts, the cosine between our numbers and the original ones was 0.9995 on average, and never less than 0.999. A processor of another kind can give a last digit that is different.

## Who can write and read

| Client | Writes | Gets from a recall |
| --- | --- | --- |
| the owner, or a user with the role `admin` | all notes | the notes of `admin` and `write` |
| a user with `--role write --knowledge add`, or `honk mcp --allow-writes` | notes of `write`, and not those of `admin` | the notes of `admin` and `write` |
| a user with `--role write` or `read` and `--knowledge use`, or `honk mcp` | nothing | the notes of `admin` and `write` |
| a user with `--role write` or `read` alone | nothing | nothing. For this user, the database has no memory |
| a user with a role of the database | its own notes, when the rule has `write memories` | the notes of `admin`, `write` and its own role, when the rule has `memories` |

- `from_others` in an answer counts the notes that fit and that clients with a role of the database wrote. To see them, ask with `from_others`. So a text of such
  a client does not come to an agent with `write` or `admin` by itself.
- An admin gives the right with [`honk user add` or `honk user change`](users.md#notes-of-agents).
- **An `admin` gets the notes of the `write` tokens without asking.** A `write` token can change all data, so give it only to programs that you trust as much. Each note shows its `role`.
- A client with a role never gets a note of another role, and not the number of them.
- `describe` shows only notes of the owner, and the number of the others. An agent reads it before its work, so nobody else can put a text there.
- A client with a role gets no note about a collection or a record that its role hides. For it, the memory has no name and is not in the schema.
  The engine looks only at `about` and `record`: a note without it can name what the role hides, and the role gets it.
- A role that is made again with the same name gets the notes of the earlier one.
- Only the owner can [rename](fields.md#rename-a-field-or-a-collection) the memory, and nobody can rename its fields. After a rename of any collection, the notes about it have the new name.
- A client with the right to the notes and without a role of the database can read all notes with [a query](honkquery.md), also those of `from_others`.
- A rule can also select notes: `read orders; write memories where by = me()`.
- `space` is an order for the notes, and **not a protection**: a client can name each space. For notes that a client must not see, use a role.
  An answer can have the id of a linked note in another space.

`insert`, `update` and `delete` do not work for the notes, because they could write another name into `by`. No link, trigger or scheduled action can use the notes
either. `topic` and `space` cannot have invisible characters.

## A note can lie

An agent reads a note later, perhaps with more rights than its writer had. So a wrong or planted note works longer than a wrong sentence in one
conversation. HonkDB marks each note as data and shows who wrote it, but the model decides what it obeys.

- Let an agent that reads texts from strangers have a role of the database, and not the role `write`.
- Keep the history on. It shows when a note came and who wrote it.
- Do not write a secret in a note. The engine refuses a text that looks like a common key or token. It knows only some forms, so this does not find each one.

## Limits

| What | Largest |
| --- | --- |
| Notes in a database | 100,000. When it is full, a new note removes some that are over. Without such notes, it is an error. One token with the role `write` can fill it |
| Notes of one client with a role of the database | 1,000 |
| Notes in one answer | 50, with 32,000 bytes |
| Notes in `describe` | those of the owner: the pinned ones with 4,000 bytes, and for one collection all about it with 8,000 bytes |

A recall looks at all notes, so its time grows with them. The first recall of a program reads them from the file. The second one also makes a copy in memory, and the next
ones use it. After a change, a recall reads only the changed notes again. We measured this on a virtual machine with a 2.1 GHz Xeon processor. Half of the recalls took
less than this:

| Notes | From the file | With the copy |
| --- | --- | --- |
| 10,000 of 170 bytes | 18 ms | 1.0 ms |
| 99,000 of 170 bytes | 194 ms | 7 ms |
| 10,000, with vectors of 384 numbers | 30 ms | 2.3 ms |
| 99,000, with vectors of 384 numbers | 251 ms | 26 ms |

The model needs about 12 ms more for the question. One that starts at a record needs less, because an index has its notes: 1.3 ms with 99,000 notes. Without a question, it needs no model and 0.7 ms.

These times had a page cache of 512 MiB. With a smaller one, a recall from the file takes longer. The copy itself took 0.1 s for 10,000 notes, and 1.4 s for 99,000. A save does not
wait for it, and other recalls read the file until it is there. A purge or a change of the history removes the copy. Single words of a forgotten note can stay in memory longer, and no client can get them: only a purge, a change of the history or the end of the program removes them at once.

The copy of 99,000 notes of 170 bytes needs about 100 MB, and 140 MB with vectors of 384 numbers. A server keeps the copy when it fits into 1/32 of `--memory`, or into 16 MiB with
less than 512 MiB. A program that opens the file itself has half of its page cache, and at least 16 MiB. When the notes need more, each recall reads the file. It
also does this for a role with a rule that selects notes, such as `read memories where by = me()`. The answers are the same in both ways.

A save by a client with a role counts its notes, and that reads all notes: 80 ms with 99,000 of them. A save by another client takes about 1 ms.

For more text than this, use a normal collection and [a query](honkquery.md).

## Why it works this way

We read studies about the memory of agents in December 2026 and measured the search ourselves. These results decided the form. Many of them are preprints, and
each one is for the data and the models of its authors.

**The text stays as the writer wrote it, and `also` has more words.** In [LongMemEval](https://proceedings.iclr.cc/paper_files/paper/2025/file/d813d324dbf0598bbdc9c8e79740ed01-Paper-Conference.pdf),
Table 3, the right part of a conversation was in the first 5 results for 58.2% of the questions with the text as the key, for 53.0% with extracted facts,
and for 64.4% with both.

**A topic has one note.** [StaleBench](https://arxiv.org/html/2611.19752) kept all versions of a fact and searched with BM25. An old version came first for
59.2% of the questions. With one place for each name, it was 0.4%. This works only when the writer and the reader use the same name: with short forms of the
names, the right answers fell from 97.2% to 16.9%. This is why `note_exists` shows the note that is there, and `remember` shows notes with a similar topic.

**Other words in the question help most.** An agent knows other words for the same thing. We took 100 questions about the conversations of LoCoMo, and Claude wrote about 7 other words for each one
without a look at the notes. The right fact was then in the first 5 results for 73.6% of the questions, and for 58.8% with the question alone. For the lines of the conversations, it was 69.2% and 51.0%. The set is
public, so the model can have seen it before.

**A link brings a second note.** We measured this on five public sets of questions. The right texts were in the first 5 results for 61.4% with words alone, and for 69.6% with
links. The gain was 2.1 and 6.8 points in two sets with conversations, and 3.8 to 18.2 in three sets with texts from Wikipedia. Those three have questions that need two linked texts,
so they are better for links than most memories.

**Words and vectors together find more than one of them.** On the same five sets, with the vectors of the model all-MiniLM-L6-v2, the right texts were in the first 5 results for 55.7% with vectors
alone and 61.4% with words alone. Both together had 65.7%, and 73.1% with links. This is why HonkDB has this model. With the finished program, 1,295 questions about 2,541 short facts found 69.2% with it and 60.8% without it. A record keeps 33 different
values for a number, and that found as many right texts as 32-bit numbers. A vector is not checked against its text, so a writer can give a note a vector that fits many questions. The rules about [who gets which note](#who-can-write-and-read) are for it too.

**No model rewrites the notes.** In [one study](https://arxiv.org/html/2605.12978v2), a model solved 19 problems without a memory, and only about half of them after ten rounds in which it rewrote its own notes.

**A note can belong to a collection.** In [BIRD](https://ar5iv.labs.arxiv.org/html/2305.03111), GPT-4 wrote the right SQL for 34.9% of the questions, and for 54.9% with a
sentence about the data. Those sentences were written for each question, so notes that many questions share help less.

**An answer has few notes, and says who wrote them.** In [MINJA](https://arxiv.org/html/2503.03704v5), a normal user put false records into a shared memory in 98.2% of the tries, only by asking
questions. In [another study](https://arxiv.org/html/2601.05504v2), an attack on GPT-4o-mini worked in 6% of the cases with 3 records in the answer, and in 38% with 10.

**The search for words** is [BM25](https://en.wikipedia.org/wiki/Okapi_BM25) with k1 = 0.9 and b = 0.4, a list of words that do not count, and words with the same start.
We tested it with the conversations of [LoCoMo](https://github.com/snap-research/locomo): 1,535 questions about 5,882 lines, where each question sees only its own conversation. The
line with the answer was in the first 5 for 54.3% of the questions, and for 47.3% with plain BM25. With the 2,541 short facts of the same data and 1,311 questions, it was 63.2% and 55.2%.
