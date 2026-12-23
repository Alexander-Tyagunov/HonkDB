# Design of the app

A living lobster is dark blue, and heat makes it red. The app uses the same code: **blue is alive**
(data, links, the thing you can press) and **red is cooked** (a change that is not saved, or that
you cannot undo). All other color belongs to the data.

The background is the deep sea: dark, with a soft light from above. It never competes with a value.

## Type

| Role | Font | Size, weight |
| --- | --- | --- |
| Name of a view | Inter, optical size 32 | 26, 680 |
| Name of a card | Inter | 14, 600 |
| Text and controls | Inter | 13.5, 400 to 500 |
| Notes and axes | Inter | 11.5, 450 |
| Queries | JetBrains Mono | 14, 450 |

Both fonts are variable fonts in the program (SIL Open Font License), so each system shows the same
picture. Digits have one width (`tnum`), so numbers in a column line up.

## Color

| Token | Dark | Light | Use |
| --- | --- | --- | --- |
| `base` | `#090D18` | `#EEF2F9` | behind everything |
| `raised` | `#111930` | `#FFFFFF` | cards, tables |
| `overlay` | `#1A2442` | `#FFFFFF` | menus, floating panels |
| `line` | `#222D4D` | `#DAE1EE` | borders, grids |
| `ink` | `#EDF1FB` | `#0E1830` | text |
| `muted` | `#98A5C3` | `#53607B` | notes, axes |
| `live` | `#6E9BFF` | `#2B62E3` | links, focus, the selection |
| `cooked` | `#FF7A66` | `#CF3F2B` | not saved, delete, errors |

- **Groups** use six colors in a fixed order: blue, coral, green, amber, violet, pink. A script
  checked the order for color blindness on both themes.
- **Points in 3D** cross each other, so each pair of colors must differ. Only the first three do.
  The 3D view gives them to the three largest groups, and gray to the others. A click on a name
  shows that group alone.
- **Magnitude** is one hue, from dark to light (light theme: from light to dark). No rainbow.
- Text is never in the color of a group. A dot next to it has the color.

## Space and depth

- Distances: 4, 8, 12, 16, 24, 32. Radius: 8 for controls, 14 for cards, 18 for floating panels.
- Three levels: the sea, a card with a thin light edge, and a floating panel with a wide shadow.
- Glow means "this is active". Nothing glows for decoration, except the sea itself.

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
| Charts | 0.12 ms | 5.9 ms |
| 3D | 0.06 ms | 6.6 ms |

A window does not need the copy, so these times are an upper limit. 60 frames for each second leave
16.7 ms for a frame.

## Charts

- Each chart answers one question, and its title is the question's answer in words.
- One axis. Thin marks. Quiet grid. Exact numbers at the pointer.
- A month that has only a part of its days is drawn as a dashed line. It looks like a fall, and it
  is not one.
- 3D is a view of records and not a decoration of a number: each point is one record. The stacks
  are a count that you can count.
