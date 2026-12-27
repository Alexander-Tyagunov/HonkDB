# The mathematics of a recall

This page says what a recall of [the memory](memory.md) calculates, what is proven about it, and what we only measured. The code is in
`crates/lobster-core/src/memory/`.

## The problem

A client asks a question. `V` is the set of the notes that this client can get, after the filters of the question, such as `about` or `space`. A link is a pair of notes.
The recall gives the `k` notes of `V` with the highest score `f`, in order. `k` is at most 50.

A note without a word of the question can still be the right one, because a note that fits has a link to it. So the score of a note has two sources: its own evidence `s`, and the
notes that pull it.

## The evidence of one note

`R` means that a note is the right one for the question. By the rule of Bayes, a note with the words `w` and the meaning `m` has these odds, when `w` and `m` are
independent for the right notes, and also for the others:

```text
log odds(R | w, m) = log odds(R) + log P(w | R) / P(w | not R) + log P(m | R) / P(m | not R)
```

The first part is the same for all notes, so it does not change the order. The other two are the evidence: `s = words + meaning`.

**The words** are BM25 with k1 = 0.9 and b = 0.4. [Robertson and Zaragoza](https://doi.org/10.1561/1500000019) show how BM25 comes from this logarithm. It is an approximation, and
not the exact value.

**The meaning** starts with the cosine between the vector of the note and the one of the question. Each model has its own scale, so the recall uses
`z = (cosine - mean) / deviation` over all vectors in `V`. Nearly all notes are not the right one, so these two numbers describe a wrong note. When `z` has a normal distribution
with the mean 0 for a wrong note and the mean `D` for a right one, both with the deviation 1, the logarithm is exactly

```text
meaning = D * z - D * D / 2
```

A note without a vector tells nothing about its meaning. It has the factor 1, so its logarithm is 0. [The meaning of a text](memory.md#the-meaning-of-a-text) says where the vectors come from.

`D` is 2. This is a measured number: the mean `z` of the right notes was 1.9 and 2.1 in our two sets with conversations, and 3.8 to 5.7 in three sets with texts from
Wikipedia, with the model all-MiniLM-L6-v2. We took the lower one, because a memory is more like a conversation.

**A few notes say little about what is usual.** The best one of three notes is always far above their mean, also when no note fits. So for the model that LobsterDB has, the mean and the deviation start with what we
know of it: the mean 0.2 and the deviation 0.13, as if 30 other notes had them. This is how a normal distribution with a known start is estimated: with `n` notes, the known numbers have the weight `30 / (30 + n)`, and
with many notes only the notes count. A note without a word of the question fits when its `meaning` is more than 0. For questions without a right note, this was the number of wrong notes in an answer from 10 notes, in our five sets:

| | Two sets with conversations | Three sets with texts from Wikipedia |
| --- | --- | --- |
| only the notes themselves | 1.8 and 1.8 | 1.7 to 1.8 |
| with the known numbers | 4.0 and 2.0 | 0.05 to 0.4 |

In the first set, all notes are about the same two people, so each of them is nearer to each question than usual. There it is worse, and the right note was found more often: for 95% of the questions and not 82%. The three
other sets found it for 72% to 92%, and not 91% to 99%. We chose fewer wrong notes, because words, links and the start at a record also find a note.

## The walk along the links

A note `u` pulls a note `v` when `u` has a link to `v`, or when `v` has a link to `u` and the writer of `v` has the same rights as the writer of `u` or more. With `p` = 0.6, the
score is the smallest `f` with

```text
f(v) = max( s(v),  (1 - p) * s(v) + p * f(u)  for each u that pulls v and has f(u) > s(v) and f(u) > 0 )
```

**A pulled score is lower than the one that pulls.** From `f(u) > s(v)` follows `(1 - p) * s(v) + p * f(u) < f(u)`. So a way through a circle never makes a score higher, and
`f` is the best value over the ways without a circle.

**The recall finds the exact `k` best notes, and looks at the links of at most `k` notes.** It starts with the `k` notes that have the highest `s`. Then it always takes the note
with the highest score that it knows, and offers the notes that this one pulls. This is the algorithm of
[Dijkstra](https://doi.org/10.1007/BF01386390) for the functions that [Knuth](https://doi.org/10.1016/0020-0190%2877%2990002-3) described.

1. *A taken score is final.* All other known scores are the same or lower, and by the first statement each later one is lower than the score that it comes from.
2. *The start with `k` notes is enough.* Take a note `v` whose best way starts at a note `u` that is not among the `k` first ones. Then `f(v) <= s(u)`, and `k` notes have an `s`, and so
   an `f`, that is not lower than `s(u)`. So `v` is not better than these `k`.

Two notes with the same score have a fixed order: the nearer group, then the pinned one, then the newer one, then the lower id.

With at most `d` links at a note, the walk costs `O(k * d * log(k * d))`. It does not depend on the number of notes. A note has at most 8 links to others, but any number can have a link to it.

`p` is measured, and has no proof. Without vectors, the right texts were in the first 5 for 68.7% to 69.7% of the questions with each `p` from 0.5 to 0.8, for 67.1% with 0.4, and for 61.4%
without links.

## The rights

**The answer is a function of the question and of the notes in `V`, and of nothing else.** One function, `is_open`, decides if a note is in `V`: by the role, the time in `until`, the collection and the
record. Each number comes after it: the count of the notes with a word, the mean length, the mean and the deviation of the cosines, the links, the order and `more`. So
a hidden note cannot move another one, and nobody can find a hidden word by the score of a note that is in the answer.

A test checks this. It asks 200 random questions with a role, removes from the file all notes and records that the role cannot read, and asks again. All answers must be equal, also the scores. When we let a hidden note
count in the mean length, the test failed.

This says nothing about the time of an answer. It also does not hide that there are other notes: ids go up by one, so a client that saves two notes can see from the ids if somebody saved one in between.

## From a record to its notes

With `about` and `record`, `V` has only four groups: the notes about the record, about the records that its link fields name, about its collection, and about the complete database. Without a question, they come in this order. With
one, the evidence decides, and the notes about the record that have no word of the question come after the others.

An index has the ids of the notes for each record. So the recall costs `O(log N + n)` reads for the `n` notes in these groups, and the notes about other records cost nothing.

## The time

For a question over all `N` notes with the copy in memory:

| Part | Cost |
| --- | --- |
| is the note in `V` | `O(N)`, a few bytes for each note |
| the words | `O(notes that have a word of the question)`, from a list for each word |
| the vectors | `O(N * numbers)`, each vector exactly |
| the best 50 | `O(notes that fit)` |
| the walk | `O(k * d * log(k * d))` |

We measured it on a virtual machine with a 2.1 GHz Xeon processor and one thread. 97% of the notes were about one of 10,000 or fewer records in two collections, and half of them had a link. The
values are the middle of 60 to 200 questions. The memory has a limit of 100,000 notes, and the test had 99,000:

| Question | 10,000 notes | 99,000 notes |
| --- | --- | --- |
| all about one record | 0.07 ms | 0.7 ms |
| a question that starts at a record | 0.1 ms | 1.3 ms |
| a question over all notes, only words | 0.7 ms | 6.7 ms |
| the same, for a role that can read a half of the records | 1.4 ms | 16 ms |
| a question over all notes, with vectors of 384 numbers | 2.3 ms | 26 ms |

The model needs about 12 ms more to make the vector of the question. The first two grow because 3% of the notes are about no single record, and these are 3,000 of the 99,000.

## What is proven, and what is not

| Statement | How we know it |
| --- | --- |
| The walk gives the exact `k` best scores | proven above, and compared with a slow calculation of the definition on 500 random graphs |
| A hidden note changes no answer | it follows from the order of the code, and random tests compare it |
| The copy in memory gives the same answer as the file | compared on random notes, clients and changes |
| `D * z - D * D / 2` is the logarithm of the odds | proven for two normal distributions. That the cosines have them is an assumption |
| Words and meaning can be added | true when they are independent. They are not fully independent, so this is an approximation |
| k1, b, `D`, `p`, the known mean and deviation with their weight 30, and the weight 2 of the topic | measured or taken from other studies, not proven |
| A note that the recall finds is true, or helps the agent | not known. LobsterDB cannot check it |

The form with logarithms is not better than the one that it replaced, a fixed mix of 40% meaning and 60% words. With links, both had the right texts in the first 5 for 73.1% of the questions. We took it because
each part has a reason, and it stays nearly the same for `D` from 1.5 to 3. When only a half of the notes has a vector, the old mix was better, 63.2% and not 62.2%. So give a vector to all notes or to none.
