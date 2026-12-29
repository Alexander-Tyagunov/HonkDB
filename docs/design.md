# Design of the app

The app is quiet, so that a person sees the data and not the app. The window is a warm gray, and the content is on one
sheet in it. There are no gradients, no glow and no frames around controls. **Red is the answer.** The title of a chart
says something, and the one mark that it talks about is the red of HonkDB. Outside the data, red is only on the
main button. The place where you are has a gray plate.

## The first chart

The Charts page shows one table of two things that split the records, for example months and
categories, in one of two forms:

- **Flat** is the default. Each category is a lane of bars, and all lanes have one scale. A lane is as high as its
  highest bar, so small categories take little space. No bar hides another one, and a pointer shows the numbers of all lanes at one place.
- **3D blocks** is the same table as solid blocks on a floor.

`stage.wgsl` draws the blocks by following light: soft shadows, reflections, and a little light of the
hot block on its neighbors.

- The window never shows grain. While something moves, a quick drawing without chance is visible. When
  nothing moves, the exact light gets clean behind it and then comes over it.
- The pointer does not start the light again.
- The distance of the camera is the same for each turn, so blocks keep their size.
- The place in the picture comes from the window, because egui makes the area of a picture smaller when
  a part of it is outside.
- The height of a block is its value, from zero. The tone repeats the height.
- The highest block is hot, and its number stands over it.
- The largest row is at the back, and the camera is high, so that rows do not hide each other.
- A drag turns the blocks. The pointer shows the exact value, and a click opens these records.
- A computer that draws slowly keeps the quick drawing.
- The lens is long, so that upright edges stay upright and heights can be compared.

**3D records** shows each record as a point. Its place comes from its fields, and not from the storage.
A collection needs one date or number for stacks, two for a plane and three for a space. A layout
without enough fields is not offered.

## The mascot

`assets/mascot` has the pictures. The goose is on the start screen and on empty pages. It is never
on a page with data of the user.

## Type

| Role | Font | Size, weight |
| --- | --- | --- |
| Name of a record, answer of a plot | Inter, optical size 32 | 20 to 22, 680 |
| Name of a view, answer of a chart | Inter | 17, 600 |
| Text and controls | Inter | 13.5, 400 to 500 |
| Notes and axes | Inter | 11.5, 450 |
| Queries | JetBrains Mono | 14, 450 |

Both fonts are variable fonts in the program (SIL Open Font License), so each system shows the same
picture. Digits have one width (`tnum`), so numbers in a column line up.

## Color

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `window` | `#161615` | `#F1F0EE` | the window and the sidebar, behind the sheet |
| `base` | `#1F1E1D` | `#FFFFFF` | the sheet with the content |
| `raised` | `#252423` | `#FFFFFF` | cards on the sheet |
| `overlay` | `#2A2928` | `#FFFFFF` | menus, floating panels |
| `quiet`, `lit` | `#2B2A29`, `#383735` | `#F4F3F2`, `#EAE9E7` | a control, and one under the pointer |
| `line` | `#343331` | `#E9E8E6` | the lines between rows, grids |
| `ink` | `#ECEAE6` | `#1E1D1B` | text |
| `muted` | `#A5A19A` | `#64615C` | notes, axes |
| `live` | `#86AFF2` | `#2B62BC` | links in a text, the focus |
| `press`, `hot` | `#D43E27` | `#D3361E` | the main button, the answer of a chart |
| `mark` | `#4A4844` | `#D3D0CA` | all other marks |
| `scale` | `#55524D` to `#B5B0A6` | `#EDEAE5` to `#BDB8AF` | a low and a high block |
| `cooked` | `#E5B25C` | `#8A5200` | not saved, errors |

The web app has the same colors, in `app.css`.

- **Errors are not the red of HonkDB.** They are amber, and a sign or a text is always with them. So nobody must see the
  difference between two reds.
- **Contrast** (WCAG 2.2, AA): text needs 4.5 to 1. `mark` is below the 3 to 1 for marks on purpose, so that the
  answer is what a person sees first. For this reason a chart never needs its gray bars alone: the numbers are at the
  pointer, in **Export this chart** and in the records behind it.
- **The choices of a field** have a dot in front of their name, in the order of the list: amber, green, blue, gray. The
  name is always there, so the color is never the only sign.
- **The color of a database** is one of six colors of the groups, in a dot next to its name. A person chooses it, and the word for it is in the form, under the
  pointer and for a screen reader.
- **Groups** use eight colors in a fixed order: blue, amber, green, coral, violet, pink, olive, teal.
  A script checked the order for color blindness on both themes.
- **Points in 3D** cross each other, so each pair of colors must differ. Only the first three do.
  The 3D view gives them to the three largest groups, and gray to the others. A click on a name
  shows that group alone.
- **Magnitude** is one hue, from dark to light (light theme: from light to dark). No rainbow.
- Text is never in the color of a group. A dot next to it has the color.

## Space and depth

- Distances: 4, 8, 12, 16, 24, 40. Radius: 6 to 9 for controls, 12 to 16 for floating panels.
- Space separates things, and not boxes. Only a thing that floats has an edge. A control has a fill and no frame.
- A row of a table is 36 high, with a thin line below it.
- One view has one main button. Actions that a person needs less often are in the menu with three dots, and each of
  them is also in **Go to** of the desktop app, for the keyboard.
- The page fits the window, and only its content scrolls. It does not stretch past its edge.

## Motion

- A movement answers an action. It takes 120 to 220 ms, starts fast and ends slowly.
- One exception is long: records that move to a new layout in 3D take 1.1 s, because the eye must be
  able to follow them.
- **Reduce motion** (command menu) turns every movement into an immediate change.
- The app draws a new frame only when something changes.

## Speed

Measured on an Apple silicon Mac with 31,500 orders in a picture of 2560 by 1640 pixels. Run it
again with `cargo test --release -p honk-app measure_frames -- --ignored --nocapture`.

| View | Layout | Frame, with a copy to memory |
|---|---|---|
| Records | 0.41 ms | 8.9 ms |
| Charts, light still moving | 0.10 ms | 13.0 ms |
| 3D | 0.06 ms | 6.6 ms |

A window does not need the copy, so these times are an upper limit. 60 frames for each second leave
16.7 ms for a frame.

## The graph of the knowledge

**Knowledge** shows the notes of agents. A place in it has a meaning, and the page says it: a note stands halfway between its own place in the collection and the middle of the
notes and records linked to it. So two notes are near each other because of their links or the order in which somebody wrote them, and not because their texts are similar.

| Statement | How we know it |
|---|---|
| The rule has exactly one solution for each set of links, and each start leads to it | Proven: one step is a contraction with the factor 1/2 (fixed point theorem of Banach) |
| The error of a place is not larger than the last step, and it halves with each step | Proven by the same theorem. Rounding is not in the proof. 60 random graphs agree with an exact solution |
| A changed note moves a note `k` links away by at most `2^-k` of the size of the graph | Proven for one change of a place or a link. A new collection can move all of them |
| The time grows with the notes and links, times the digits of the result | Proven: `O((n + m) log(1 / error))` |
| Two collections do not overlap | Proven: the last step uses the smallest factor that separates them |
| Related collections are near each other | Only partly: each step lowers the error of the distances (Gansner, Koren and North, 2004), but the end is not always the best one |
| Two notes do not cover each other | Neither proven nor true for each graph. Turn it, or use the list |

Coral has one meaning: selected, or in the answer to the question. A coral line is a step that the recall took. The list has the same notes for a person who cannot use the picture.

Measured on a virtual machine without a graphics card, with `cargo test --release -p honk-app measure_the_knowledge -- --ignored --nocapture`:

| Notes | Read them from the file | Make the graph | Layout of a frame | The slowest frame of a search |
|---|---|---|---|---|
| 1,000 | not measured | 17 ms | 0.3 ms | 0.5 ms |
| 10,000 | 39 ms | 35 ms | 0.5 ms | 1.3 ms |
| 100,000 | 404 ms | 248 ms | 3.4 ms | 16 ms |

The read and the graph are made on another thread, so the window does not wait for them. The first column is from other notes than the rest: `measure_the_read_of_all_notes`. We did
not measure the time that a graphics card needs for the dots.

## Charts

- Each chart answers one question, and its title is the question's answer in words.
- No chart when there is no answer: bars that differ by less than a fifth, and ids, are not shown.
- **Why:** the change of the last complete month is split by the category that explains the most: the one
  with a group that differs the most from an even change of all groups. A group never gets more than
  100% of a change. It shows where a change happened, and that is not always its reason.
- **How even:** the share of the total that the largest 20% make, next to the line of an equal share.
- **Which day:** the mean of each weekday, with quiet days as zero. The title names the day that is the
  farthest from the mean.
- One axis. Thin marks. Quiet grid. Exact numbers at the pointer.
- A month that has only a part of its days is drawn as a dashed line. It looks like a fall, and it
  is not one.
- More than 5,000 records open as stacks, because a cloud of them hides its inside.
- 3D is a view of records and not a decoration of a number: each point is one record. The stacks
  are a count that you can count.

## Plots and exports

- The Charts page chooses its charts. On the Plot page, a person does. It starts with a suggestion,
  and a new kind keeps the settings that fit.
- An automatic chart has the button **Open as a plot**. It opens the Plot page with the same collection, kind, fields
  and measure. No kind of plot can show a change, the mean of a weekday, a share of the total or a table by the steps of
  a number. Their export dialog says so.
- The Plot page can show such a chart a little differently: a table has all months, and a histogram has its own steps.
- A group of a linked record has the name of this record, as in the automatic charts. The id is there only for two
  records with the same name, for a record without a name, and when the person cannot read the linked collection. The
  name of the axis says which of them the plot shows.
- A plot that does not fit is not drawn. The page says why, and what to change.
- `honk-plot` has the rules, the places of all marks and the round numbers. The window and an SVG
  file use the same places, so they cannot show different things.
- Bars and areas start at zero. There is never a second scale. At most 8 series and 6 slices: the
  rest becomes "Other", and only for a sum or a count.
- Every chart has the button **Export this chart**: a picture (PNG), a drawing (SVG, for flat
  charts), a web page (HTML) and the numbers (CSV). The dialog lists the fields that
  leave the database.
- A name from the data has at most 200 characters in each picture, table and file, and ends with `…` when
  it was longer. Two names that become equal get a number. A file has at most 8 MiB, and that of single
  records 64 MiB. The writer stops there, and the dialog says why. A page that turns has no number above
  1e300, because the size of its axis could be infinite.
- A group at the start or the end of the dates can have only a part of its days: the data starts or ends at least three
  days inside of it. Its name says "(a part)" in the picture, the table and each file, a note below says it too, and a
  line to it has dashes.
- One number has its short form, and all its digits below. So its files have all digits too. When it is the lowest or the
  highest value, the dialog says that it is the value of a single record.
- "Other" has the same grey in each kind.
- The PNG file of a 3D view has its title above the view, as pixels only.
- A PNG file is the chart in the window, with the angle of a 3D view. During the picture, the chart
  has no buttons and no hint. The app waits until its light is clean and nothing is over it. A chart
  that is larger than the window has no picture, and the dialog says so before the choice of a name.
- The web app gets its plots and its chart files from the web server, which uses `honk-plot` too. The
  browser only paints, and a PNG file comes from the same places on a canvas. The page downloads a
  file and never opens one.
- The Charts page of the web app reads a chart when it comes near the view, and draws it when its
  answer is there.
- A drawing has one form for each kind of numbers: upright bars, a line, or a table of colors. The
  dialog shows it before the export.
- The web page of the 3D view with blocks has one script, so that a reader can turn it. Its policy permits only
  this script. The script is the drawing of the web app, from the same source files. Without WebGL2, the page
  shows its table.
- The web page of the 3D view of single records has the same rules and its own drawing. It has the rounded values
  of each point and no id, and its points are in the order of their values. The dialog says how many records it has.
- The web page of a flat chart has no script. It has the drawing with its rounded numbers at the pointer, a table, and
  the date, because its numbers never change. It follows the light or dark mode of the reader.
- A live frame is a program of its own and not a part of the web app. It has another risk: its readers
  have no account. It uses the same layout and the same drawing, so a chart looks the same in all places.
- An app prepares a live frame and cannot publish it. The owner sees the real numbers at the terminal
  before anybody else does.
- The server has no mark for a token that can only read. `honk frames` decides it from
  `/v1/info` and `/v1/schema`, and takes each answer that is not clear as a right to write.
- `honk frames` needs the socket of `honk serve`. On Windows, this is a port with a proof of a secret on both sides.
- A live view never has a new name of a group by itself, because the program cannot know who opens the page. The program
  knows the names only for a plot of a collection, so a query of a person cannot become such a page.
