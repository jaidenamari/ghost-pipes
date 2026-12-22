# Sheets: how we draw a diagram

A sheet is one HTML file and `sheet.css`. No script, no framework. If you are about to draw a diagram and this page exists, draw it this way and do not start a second style. If the kit cannot say what you need, change the kit and this page in the same change.

## What is in the kit

| File | What it is |
|---|---|
| `sheet.css` | The grammar: the plate, the grid, boxes, bays, frames, wires, the rail, three inks. |
| `kit/` | The letters: Fraunces and DM Sans inside `fonts.css`, Cozette beside it, each with its licence. |
| `shot.mjs` | `node shot.mjs sheet.html sheet.png 2` takes the picture and prints what does not fit. |
| `bundle.mjs` | `node bundle.mjs sheet.html out.html` makes one file with the style and letters inside, for attaching. |
| `ghost-pipes.html` | Sheet 01: the `gp` architecture, as a scrolling sheet of 4 bands. |

## The rules

1. **Most of the plate is quiet.** Colour is kept for the few things the sheet is about. If everything is coloured, nothing is.
2. **Three inks, and each means one thing on a sheet.** The legend in the head says what. Everything else is drawn in the neutral line.
3. **A thing that holds other things is a box; what it holds are bays.** Wires join boxes, never bays. An edge drawn round several boxes is a frame: one line and a tab, and wires may cross it.
4. **Every box has a tab:** what kind of thing it is and its number, then where it is.
5. **A name somebody chose is in the serif.** Anything measured, counted or typed (a port, a path, a count, a command) is in the mono.
6. **Lines run square.** Solid means it is so now (`i.now` in the legend when dashed is also on the sheet). Dashed means not now (`i.kept`): kept, standing by, done once, or only proposed. The legend says which.
7. **Flat.** No shadow, no gradient, no rounding, no glow, nothing that moves.
8. **One dotted thing may sit behind.** It carries no data.
9. **The dark side is the wiring:** what there is and what joins it. **The pale rail is the state:** who, when, which rule, what is still open.

## The inks

Each sheet's legend gives the exact meaning. Keep them near these roles, so a reader learns them once:

| Class | Colour | Role | On the `gp` architecture sheet |
|---|---|---|---|
| `a` | teal | What the sheet is about, where it is alive | the `gp` spine, its switchboard and the tube loops |
| `b` | gold | What carries: between things, or under them | oracles, seals and receipts |
| `c` | pink | What belongs to someone other than the system drawn | the driver, the human gate, the repo cartridge, the kernel wall |
| none | grey line | Everything else | builders, inputs, repo memory |

- An ink never means two things on one sheet, and is never used because a corner looked empty.
- A fourth meaning is a second sheet.
- A filled bay (`fill`) is the loudest mark there is. It says "this one". Fill the few; leave the rest as outlines.
- Colour is never the only sign. A kept thing is dashed as well as grey; a box says what it is in its tab.

## Contrast, and paper

Worked out from the colours in `sheet.css` by the WCAG ratio. Change a colour and these are worked out again.

| Pair | Ratio |
|---|---|
| text on the dark ground | 13.1 |
| dim text on the dark ground | 5.6 |
| dim text in a tab's second part | 4.8 |
| teal, gold, pink on the dark ground | 11.3, 9.9, 11.8 |
| dark text on a teal, gold, pink fill | 11.3, 9.9, 11.8 |
| the small text on a fill | 5.9, 5.5, 6.1 |
| dark text on the pale rail; its small text | 13.1; 5.4 |
| teal on the spine | 6.1 |
| the neutral line on the dark ground | 1.9 |

- Every piece of text is 4.5 or more. Do not put dim text on a fill, or an ink on the pale rail, without working the figure out.
- The neutral line is quiet on purpose and is under 3. So nothing is said by a neutral line alone: a box is known by its tab and its name as well.
- A sheet is made for a screen. The small letters are a pixel face at 13px and want whole pixels: show the picture at its own size or twice it, not scaled between. Nothing here was made for paper or tried on it.

## What goes on a sheet

- **Only what was read.** Every name, count, port and path comes from a source looked at for this sheet. Count before writing a number.
- **The sources are written down:** in a comment at the top of the file, each source and when it was read. The rail's footer carries the version drawn and the time.
- **Set is not seen.** What a file says should be so is labelled as set, not as running.
- **Proposed is not decided.** On a design sheet, what nobody has agreed yet is dashed, and the legend says so. When the whole design is a proposal, all of it is dashed and only what is there now stays solid. A second kind of not-now on the same sheet (optional, later) is then said in words; the dash is not given a second meaning.
- **Nothing private.** No personal folders, no private messages, no names that are not already public.
- **Short labels.** One line in a bay. If a sentence is needed, it belongs in the rail or in the document beside the sheet.
- **When what crosses needs a sentence,** the pill carries a number and a word or two, and the rail lists the numbers with the sentence. Count both lists against the source.

## Placing things

- The plate is 72 by 47 cells of 20px (1440 by 940). The spine takes the first 1.5 columns, the head rows 0 to 3, the rail the last 19 columns.
- Put `at` on a thing and give it `--x --y --w --h` in cells. Leave one row free above a box for its tab.
- Bays lie in a grid inside the box: `--cols` on `.bays`, two unless said.
- `kept` on a box or a frame dashes its edge. It says not now for everything inside, so its bays need no dash of their own.
- Wires are one `svg.wires` over the plate, drawn in px (cell times 20), horizontals and verticals only. A wire ends in an 8px square on the box it reaches: one square when it goes one way, one at each end when it goes both. Put the ink class on the `g`; add `dash` to the path.
- A label on a wire is a `pill`, placed by its centre with `--x --y`.
- Keep a wire and its pill clear of a tab: a tab stands on the left of its box's top edge, so a wire from above lands to the right of it. A tab without its second part is shorter and leaves the wire more room. Choose the order of the boxes so that wires do not cross.
- Sheets live in `docs/sheets/` beside the one kit and link `sheet.css` by a relative path. `shot.mjs` and `bundle.mjs` are run from here.

## A scrolling sheet

When one plate cannot hold the subject, the sheet scrolls: the plate is 1440 wide and as tall as it needs, cut into numbered bands. Each band is one dark stage cell beside its own pale rail cell, so rule 9 holds band by band. Wires and pills are local to a band and are drawn in px from the band's own corner; a wire that leaves a band ends in a square at the edge and its pill names the band it goes to. The band styles sit in a `<style>` in the sheet, built only from the kit's colours, letters and line weights. `ghost-pipes.html` is the worked example.

## Before a sheet is shown

1. `node shot.mjs sheet.html sheet.png 2` prints `[]` and no line starting `ERR`.
2. Look at the picture at full size. Read every label. Is the loudest thing the thing the sheet is about?
3. Each number on it was counted today, and the footer says when.
4. The legend names every ink and line style used, and nothing that is not used.
5. When attaching: `node bundle.mjs sheet.html out.html`, and send the bundle with the picture.

## Naming

`Sheet NN // project // subject` in the spine, numbered within a project. The file is named for its subject. When a box on one sheet opens a sub-sheet of the same project, link it with `<a class="open up" href="…">` (and link back in the sub-sheet's head).
