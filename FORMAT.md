# How glories keeps things

A SQLite database (`glories.db`) holds everything, with a history of every change. The project cards show the work as text, and both stay in step: glories looks once a second, and every `glories` command looks too. There is no daemon.

`glories` opens your projects, in `~/.local/share/glories/home/`: the database, and one text file per project in `cards/`. `glories trial` is a place to try things. `glories demo` and `glories work` are samples.

Nothing glories keeps is in git, and it never commits anything.

## When two things happen at once

Every change is one database transaction that checks how things are now.

| what happens | what you get |
|---|---|
| You finish something that was just removed | It comes back, finished |
| You close a card that just got new work | It stays open and says what's new |
| Work is added to a closed card | The card opens again |
| You finish an item that just got a new step | It stays open and says which step |
| Two people change different things on one item | Both changes are kept |
| Two people change the same thing | The newest wins, the other is in the history |
| Two new items get the same number | One gets the next number |
| A card is saved while glories is saving it | glories notices and merges again |
| A line can't be read | It's left alone, and glories says so |
| A card is empty, missing, or lost its Work section | Nothing is removed from the database |

A card counts as saved once it hasn't changed for 0.3 seconds, so half-written files aren't read.

## A card

A Markdown file with these fields in its frontmatter. Fields glories doesn't know are left alone.

| field | what it is | if it's missing |
|---|---|---|
| `name` | short name on the card | `title` |
| `key` | used in `@radio` and `#radio-1` | `slug` |
| `types` | `[dev, music]`; the first one sets the color | `area` |
| `now` | one plain sentence, the text on the card | `next`, shortened |
| `due` | a date, only for a real deadline | no deadline |

`status` keeps its words in the file. On screen, `blocked` reads "waiting", `parked` and `stalled` read "resting", and `idea` reads "someday".

## Work items

The items are under `## Work`. The top one is next.

```markdown
## Work
- [ ] #radio-1 Design a station picker (3h)
  Pick a station from the couch, without editing a file.
  - [x] Sketch the dial
  - [ ] See what one knob can do
- [ ] #radio-2 Check the station list for dead links (agent)
- [x] #radio-3 Order a knob (10m, agent, done 2026-12-25)
```

- **Number:** stays with the item when the list is reordered, and is never reused. A new item gets the highest number so far plus one, kept in the frontmatter as `last_item`.
- **In the brackets, all optional:** a size (`10m`, `3h`), `agent` if it can be handed to one, `due 2026-12-30`, `done 2026-12-25`. No size means nobody has judged it yet.
- **Little glories:** open items of 15 minutes or less, and `agent` items. Gimme only offers the 15-minute ones that aren't for an agent.
- **Indented text** is detail, shown when the card is open. **Indented checkboxes** are steps.
- **Finished items** stay for two weeks, so the top line has something to show. Then glories takes them out; the database keeps them.

## Only in the database

Notes, people, what you put away for today, and how far each top line got. None of it is written to a card or shown by `glories history`.

## For agents

`glories help` lists the commands. `glories done radio-1`, `glories add radio Buy a hub 10m`, and so on. Agents can also just edit the card. Set `GLORIES_WHO` to sign changes.

## Calendar and weather

Read in the background and kept in memory only: never in the database, a card, or anything a command prints.

- **Calendar:** every 5 minutes, glories runs `calendar/week week YYYY-MM-DD` and reads seven days of lines from it: date, time (empty for all day) and title, with tabs between. It reads the Mac's calendar and answers only when glories itself started it, so agents can't read events through it. Build it with `calendar/build.sh`; macOS asks once, and again after a rebuild. A program of your own at `~/.local/bin/agenda` that prints the same goes first. Without either, the week only shows ideas.
- **Weather:** Open-Meteo, every 20 minutes, with coordinates rounded to 0.1 degree. The place is the `weather:` line in the profile's `settings` file; without it there is no weather and no request.

## Back to work

On an open card, `r` picks up the project's last agent session and `p` opens its repo in `$VISUAL` or `$EDITOR`, each in a new Zellij tab. Two lines at the top of the card say where:

```yaml
repo: ~/code/radio
sessions: [claude:SESSION-ID, omp:SESSION-ID]
```

- The last session is the newest of the listed ones and those you started yourself in the repo, from Claude Code or omp. Background workers only count when they're listed.
- A session that's still open isn't opened twice.
- If you keep these lines in another folder of notes, with the same file names as the cards, put `links: ~/that/folder` in the profile's `settings` file. The card's own lines go first.

## Backups

One copy of the database a day in `backups/`, the newest 14 kept. To go back, quit glories and copy one over `glories.db` (remove `glories.db-wal` and `glories.db-shm` first).

## People

`contacts/people` reads the names in the Mac's contacts for the `@` list: names only, kept in memory, and only when glories itself started it. macOS asks once, the first time glories opens. Build it with `contacts/build.sh`; after a rebuild macOS asks again. Projects win when a name is the same, and people who share a first name get part of their last name (`@ana`, `@ana-s`).

## The day's text

Once a day a model on this Mac writes the hellos, one thing not to forget, and three ideas for the week. The first time glories is open that day it asks the server on the `words:` line in the profile's `settings` file (URL, then model). Only 127.0.0.1 is accepted, because the question lists the projects and their open items. Notes, contacts and calendar events are never in it.

- The voice is described in `src/words.txt`. Lines that are too long or sound like a coach are dropped, and so are items that are finished or made up. The built-in text fills the gaps.
- Items it brought up rest for four days.
- If the server is down, glories tries again after half an hour.
- Goodbyes stay built in: the models tried for them wrote empty or plain ones.

## Still to do

A Jira source for work.
