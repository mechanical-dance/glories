# glories

**A daily planner for the terminal that never feels like a job.**
Your missions are a deck of cards, small things are easy to pick off, and nothing
keeps score. Something that hasn't moved in weeks is just napping.

<p align="center">
  <img src="docs/tour.webp" alt="glories: turning the deck of mission cards and finishing something small" width="900">
</p>

## Quick start

```bash
git clone https://github.com/mechanical-dance/glories.git && cd glories
cargo build --release
./target/release/glories demo    # look around with made-up missions
./target/release/glories         # your own
```

Your own planner starts with one card that shows you around. Leave the checkout where it is: glories looks there for its contacts helper.

It needs macOS, a recent Rust and a terminal with true color. The small eye that shows when you've filtered the deck is a [Nerd Fonts](https://www.nerdfonts.com) icon.

## What's on screen

- **Cards** are missions, the most active first. The line along the top of a card fills in as you finish things. Adding work never shortens it.
- **Little glories** are things that take 15 minutes or less, or that an agent could do for you. Awake and napping missions take turns here.
- **Notes** are for everything else. `@` mentions a mission or a person, `#` a glory or a mission.
- **Links** work wherever you write: `https://…`, or `[a name](https://…)`. A plain click or tap opens one - the mouse is captured for selecting and scrolling, so your terminal can no longer tell a command+click from a plain one and glories opens it instead; `o` does the same on an open card. `t` goes to the `@mission` or `#glory`/`#mission` a line mentions, and an open glory says where else it's mentioned.
- **Exaltations** are what you finished today. The day rolls over at 4:30 in the morning, unless the profile's `settings` file says `day starts: H:MM` (24-hour clock).
- **The week** shows your calendar and a few ideas.

Press `g` when you can't decide:

<p align="center">
  <img src="docs/gimme.png" alt="Gimme: one small thing to do, on a card of its own" width="700">
</p>

## Keys

| Key | What it does |
|---|---|
| `←` `→` | turn the deck |
| `↑` `↓` | pick a little glory; the deck follows |
| `space` | done |
| `d` | declined: on an open card's glory, say you've decided not to do it; `d` again takes it back |
| `enter` | open the card; on an open card, a glory: show or hide its steps, or add the first one; a step: fold the steps away; the tagline or `## What`: edit |
| `e` | on an open card: edit whatever is under the cursor |
| `tab` | notes; on an open card, show or hide a glory's steps (`→` and `←` too), or add the first one |
| `a` | on an open mission, add a step to the picked glory, else a glory (`+` adds a step too) |
| `A` | add a glory to the open mission |
| `s` | change the open card's status |
| `n` | on an open card: open an agent on the glory under the cursor, or on the whole mission if none is. The prompt is filled in for you to change and send |
| `r` / `p` | pick up the glory's last agent session (or the mission's, if none is picked), or open the repo, in a new tab |
| `o` | on an open card: open the first link under the cursor |
| `t` | on an open card: go to the first `@mission` or `#glory`/`#mission` under the cursor |
| tap / click | a mark ticks it; the text picks the row, or does what `enter` does if it's already picked; a tap on a card focuses (opens) it. The mouse works like a touch screen, scroll and drag included |
| swipe / two-finger scroll | unfocused: sideways turns the cards (further for more), up closes the front mission if everything on it is finished, down is not today. On the focused card: left is not today, right goes back a card, up is done (the open row you start on, else the whole card), down unfocuses. On a small one: sideways browses, up is done, down is not now. The card follows and springs back if you stop short; `u` undoes |
| `m` / right click / long press | a menu for the row under it, with only what it can do right now, each labelled with its key; `↑` `↓` choose, `enter` runs it; `esc` or a click outside closes it |
| shift `↑`/`↓`, or a drag | on an open card, mark a run of rows; `ctrl+a` marks them all |
| `y` | on an open card: copy the marked rows, or the one under the cursor, as written |
| shift `←`/`→`/`↑`/`↓` | while typing, select text; a second `ctrl+a` at the start selects it all |
| `ctrl+c` / `ctrl+x` | while typing, copy or cut what's selected (or the whole line, with nothing marked) |
| `/` | search every card, glory and step |
| `g` | gimme something small; `enter` or a tap on it opens its mission, and ones you pass over are offered last |
| `f`, `1` to `9`, `0` | focus on one type of mission, or all again |
| `z` | only awake, only napping, or everything |
| `x` | not today; the card comes back tomorrow |
| `c` | close a card once everything on it is done |
| `u` | undo |
| `?` | help, everywhere |
| `q` | bye |

Where you type (a card, a note, the search, a tagline): `alt` `←` `→` moves by word and `alt` `⌫` deletes a word; `ctrl` `a` `e` `b` `f` `d` `h` `k` `u` `w` work as in a shell (start, end, back, forward, delete forward, backspace, cut to end, clear to start, delete word); `↑` `↓` move through wrapped lines and keep the column; pasted text goes in as text. Clearing a tagline (`now`) or the `## What` text removes its line from the card, and adding one again puts it back. The lines under a glory are edited the same way: move to one and press `e`; cleared, it goes.

In notes: `ctrl` `d` at the end of a line ticks a note or a point off (again takes it back); `ctrl` `⌫` at the start takes the whole note, points and all, and `u` brings it back; `ctrl` `u` again, once the line is already empty, joins it to the line above — that's what `cmd` `⌫` usually sends on a Mac. A note is always being typed, so `m` just types an m there - a right click or a long press on a note opens its own menu instead (copy, tick it off, delete it).

<p align="center">
  <img src="docs/card.png" alt="An open card with its glories and steps" width="440">
  <img src="docs/notes.png" alt="The notes card" width="440">
</p>

## Your missions are text files

Each mission is a Markdown file in `~/.local/share/glories/home/missions/`. Add a file and it shows up within a second:

```markdown
---
name: Kitchen radio
slug: radio
status: active
types: [dev, music]
now: Changing stations still means editing a file.
---
## What
An old radio with a new inside.

## Work
- [ ] Design a station picker (1h)
  - [ ] Sketch the dial
- [ ] Check the station list for dead links (agent)
```

`status` is `active`, `blocked`, `stalled`, `parked`, `idea` or `done`. Glories get their number (`#radio-1`) by themselves.

A SQLite database next to the mission files remembers everything, with a history of every change. You, your editor and your agents can all change things at once: glories merges both ways, and [FORMAT.md](FORMAT.md) says exactly what happens when two changes meet.

## For agents and scripts

```bash
glories show                          # every mission
glories show radio                    # one mission's work
glories new mission "Radio repairs" --key radio --type dev --status idea --about "Fixing the old set."
glories new glory radio "Order a knob" 5m   # the same as add; --agent marks work an agent can do
glories new step radio-2 "Check the spring"
glories add radio "Order a knob" 5m
glories done radio-2
glories decline radio-3               # you've decided against it; glories reopen takes it back
glories now radio "The dial is sketched; the knob is on its way."
glories since radio 2026-09-14        # the day it really began, if that was before it had a card
glories history radio                 # what changed, when and by whom
```

`GLORIES_WHO=name` signs the changes. Tell your agent to run `glories show PROJECT` before it starts and `glories done` when something is finished and checked, and the deck keeps itself up to date.

## Optional extras

Weather and daily text are lines in `~/.local/share/glories/home/settings`. Without a line, it's off and nothing is contacted.

| Extra | How to turn it on | What leaves your Mac |
|---|---|---|
| Weather | `weather: 52.5, 13.4` | those coordinates, rounded to about 10 km, to [Open-Meteo](https://open-meteo.com) |
| Daily text | `words: http://127.0.0.1:8001 my-model`, any OpenAI-compatible server on this Mac | nothing; other addresses are refused |
| People for `@` | run `contacts/build.sh`, open glories and allow it once | nothing; only names are read, and only glories can read them |
| Calendar | run `calendar/build.sh`, open glories and allow it once | nothing; only glories can read it |
| Metrics | `glories metrics on`, off again with `glories metrics off` | nothing; it only answers this Mac |
| Day start | `day starts: 6:00` in the `settings` file (H:MM or HH:MM, 0:00 to 23:59; default 4:30) | nothing |
| Back to work | a `repo:` line on a card, see [FORMAT.md](FORMAT.md); needs [Zellij](https://zellij.dev) | nothing |

With daily text, a local model writes the hellos, one thing not to forget and a few ideas for the week. Lines that sound like a coach are thrown away.

## Metrics

`glories metrics on` serves numbers for Prometheus or VictoriaMetrics at `http://127.0.0.1:9104/metrics`, all the time and after a restart, whether glories is open or not. `glories metrics` prints them once.

- **Work:** what got finished per mission, how big it was, and whether you or an agent did it. What's open, and when a mission last moved.
- **Health:** whether the database is readable and sound, its size, the last backup, and errors by kind.

Glory texts and notes are never in there; mission names are. Errors are also in `errors.jsonl` next to the database, one JSON object per line, for a log collector. [FORMAT.md](FORMAT.md) lists every metric.

## Not there yet

- Only macOS for now.
- The `work` profile is a sample. The plan is to fill it from Jira.

## Leaving

<p align="center">
  <img src="docs/bye.png" alt="A goodbye in Japanese inside a ring of soft color" width="600">
</p>

## Development

```bash
cargo test
uv run --with pillow python docs/pictures.py --readme   # remake the pictures from the demo
GLORIES_DIR=/tmp/play ./target/release/glories          # a planner you can break
```

MIT licensed. Developed with love by **mechanical-dance** and **Claude**.
