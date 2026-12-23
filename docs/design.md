# Design of the app

The app is a dark, quiet room, and the data is the only thing with light on it. It has no color of
its own: ink, grays, and one hot color. **Hot is the answer.** The title of a chart says something,
and the one mark that it talks about is hot. All other color belongs to the data.

## The stage

The first thing on the Charts page is a table of two things that split the records, for example
months and categories, as solid blocks on a floor. `stage.wgsl` follows the light through the scene
for each pixel: soft shadows, reflections, and the light of the hot block on its neighbors. Each
frame adds to the mean of the frames before, so the picture gets clean in a second or two (240 frames),
and then the drawing stops.

- The height of a block is its value, from zero. The tone repeats the height.
- The highest block is hot, and its number stands over it.
- The largest row is at the back, so that low rows do not hide behind high ones.
- A drag turns the stage. The pointer shows the exact value, and a click opens these records.
- Lines on a wall behind the blocks show round values. The blocks hide them, as in a room.
- A computer that draws slowly gets fewer pixels, not fewer frames.
- The lens is long, so that upright edges stay upright and heights can be compared.

## The lobster

`assets/mascot` has the drawings. The lobster is on the start screen and on empty pages. It is never
on a page with data of the user.

## Type

| Role | Font | Size, weight |
| --- | --- | --- |
| Name of a view | Inter, optical size 32 | 26, 680 |
| Answer of the stage | Inter | 22, 680 |
| Answer of a chart | Inter | 16, 600 |
| Text and controls | Inter | 13.5, 400 to 500 |
| Notes and axes | Inter | 11.5, 450 |
| Queries | JetBrains Mono | 14, 450 |

Both fonts are variable fonts in the program (SIL Open Font License), so each system shows the same
picture. Digits have one width (`tnum`), so numbers in a column line up.

## Color

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `base` | `#000000` | `#FFFFFF` | the page |
| `raised` | `#0D0D0D` | `#FFFFFF` | the editor, the record panel |
| `overlay` | `#1A1A1A` | `#FFFFFF` | menus, floating panels |
| `line` | `#262626` | `#E3E3E3` | borders, grids |
| `ink` | `#F4F4F4` | `#111111` | text, the main button |
| `muted` | `#949494` | `#666666` | notes, axes |
| `hot` | `#FF4B2E` | `#E8391D` | the answer of a chart |
| `mark` | `#5C6066` | `#B9BDC2` | all other marks |
| `cooked` | `#FF6470` | `#C2182B` | not saved, delete, errors |

- **Groups** use six colors in a fixed order: blue, amber, green, coral, violet, pink. A script
  checked the order for color blindness on both themes.
- **Points in 3D** cross each other, so each pair of colors must differ. Only the first three do.
  The 3D view gives them to the three largest groups, and gray to the others. A click on a name
  shows that group alone.
- **Magnitude** is one hue, from dark to light (light theme: from light to dark). No rainbow.
- Text is never in the color of a group. A dot next to it has the color.

## Space and depth

- Distances: 4, 8, 12, 16, 24, 40. Radius: 6 to 9 for controls, 12 to 16 for floating panels.
- Space separates things, and not boxes. Only a thing that floats or takes text has an edge.
- The page fits the window, and only its content scrolls. It does not stretch past its edge.

## Motion

- A movement answers an action. It takes 120 to 220 ms, starts fast and ends slowly.
- One exception is long: records that move to a new layout in 3D take 1.1 s, because the eye must be
  able to follow them.
- **Reduce motion** (command menu) turns every movement into an immediate change.
- The app draws a new frame only when something changes.

## Speed

Measured on an Apple silicon Mac with 31,500 orders in a picture of 2560 by 1640 pixels. Run it
again with `cargo test --release -p lobster-app measure_frames -- --ignored --nocapture`.

| View | Layout | Frame, with a copy to memory |
|---|---|---|
| Records | 0.41 ms | 8.9 ms |
| Charts, light still moving | 0.10 ms | 13.0 ms |
| 3D | 0.06 ms | 6.6 ms |

A window does not need the copy, so these times are an upper limit. 60 frames for each second leave
16.7 ms for a frame.

## Charts

- Each chart answers one question, and its title is the question's answer in words.
- No chart when there is no answer: bars that differ by less than a fifth, and ids, are not shown.
- One axis. Thin marks. Quiet grid. Exact numbers at the pointer.
- A month that has only a part of its days is drawn as a dashed line. It looks like a fall, and it
  is not one.
- More than 5,000 records open as stacks, because a cloud of them hides its inside.
- 3D is a view of records and not a decoration of a number: each point is one record. The stacks
  are a count that you can count.
