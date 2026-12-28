# How glories keeps things

A SQLite database (`glories.db`) holds everything, with a history of every change. The mission cards show the work as text, and both stay in step: glories looks once a second, and every `glories` command looks too. There is no daemon, unless you turn on `glories metrics`, which only reads.

`glories` opens your missions, in `~/.local/share/glories/home/`: the database, and one text file per mission in `missions/`. `glories trial` is a place to try things. `glories demo` and `glories work` are samples.

Nothing glories keeps is in git, and it never commits anything.

## When two things happen at once

Every change is one database transaction that checks how things are now.

| what happens | what you get |
|---|---|
| You finish something that was just removed | It comes back, finished |
| You close a mission that just got new work | It stays open and says what's new |
| Work is added to a closed mission | The mission opens again |
| You finish a glory that just got a new step | It stays open and says which step |
| Two people change different things on one glory | Both changes are kept |
| Two people change the same thing | The newest wins, the other is in the history |
| Two new glories get the same number | One gets the next number |
| A mission file is saved while glories is saving it | glories notices and merges again |
| A line can't be read | It's left alone, and glories says so |
| A mission file is empty, missing, or lost its Work section | Nothing is removed from the database |

A mission file counts as saved once it hasn't changed for 0.3 seconds, so half-written files aren't read.

## A mission

A Markdown file with these fields in its frontmatter. Fields glories doesn't know are left alone.

| field | what it is | if it's missing |
|---|---|---|
| `name` | short name on the mission | `title` |
| `key` | used in `@radio` and `#radio` (the mission) or `#radio-1` (a glory) | `slug` |
| `types` | `[dev, music]`; the first one sets the color | `area` |
| `now` | one plain sentence, the text on the mission | `next`, shortened |
| `due` | a date, only for a real deadline | no deadline |

`status` keeps its words in the file. On screen, `blocked` reads "waiting", `parked` and `stalled` read "resting", and `idea` reads "someday".

A mission's key can happen to look just like a glory's id (`radio-0` could be a mission key, or glory 0 of a mission `radio`). `#radio-0` then means the glory: an exact glory id always wins over a mission key that reads the same.

## Glories

The glories are under `## Work`. The top one is next.

```markdown
## Work
- [ ] #radio-1 Design a station picker (3h)
  Pick a station from the couch, without editing a file.
  - [x] Sketch the dial
  - [ ] See what one knob can do
- [ ] #radio-2 Check the station list for dead links (agent)
- [x] #radio-3 Order a knob (10m, agent, done 2026-12-25)
- [-] #radio-4 Reskin the case in walnut (declined 2026-12-25)
```

- **Number:** stays with the glory when the list is reordered, and is never reused. A new glory gets the highest number so far plus one, kept in the frontmatter as `last_glory`.
- **In the brackets, all optional:** a size (`10m`, `3h`), `agent` if it can be handed to one, `due 2026-12-30`, `done 2026-12-25`. No size means nobody has judged it yet.
- **Little glories:** open glories of 15 minutes or less, and `agent` glories. Gimme only offers the 15-minute ones that aren't for an agent.
- **Indented text** is detail, shown when the card is open. **Indented checkboxes** are steps.
- **Declined (`[-]`, `declined DATE`):** decided against rather than finished. It doesn't count as done, doesn't show up as a little glory, and its steps are left as they were. `glories reopen` takes it back.
- **Finished and declined glories** stay for two weeks, so the top line has something to show. Then glories takes them out; the database keeps them.

## Only in the database

Notes, people, what you put away for today, and how far each top line got. None of it is written to a mission file or shown by `glories history`.

## For agents

`glories help` lists the commands. `glories done radio-1`, `glories add radio Buy a hub 10m`, and so on. Agents can also just edit the mission file. Set `GLORIES_WHO` to sign changes.

## Calendar and weather

Read in the background and kept in memory only: never in the database, a mission file, or anything a command prints.

- **Calendar:** every 5 minutes, glories runs `calendar/week week YYYY-MM-DD` and reads seven days of lines from it: date, time (empty for all day) and title, with tabs between. It reads the Mac's calendar and answers only when glories itself started it, so agents can't read events through it. Build it with `calendar/build.sh`; macOS asks once, and again after a rebuild. A program of your own at `~/.local/bin/agenda` that prints the same goes first. Without either, the week only shows ideas.
- **Day start:** the `day starts:` line in the profile's `settings` file sets when the day rolls over, `H:MM` or `HH:MM` on a 24-hour clock, 0:00 to 23:59. Without it, 4:30.
- **Weather:** Open-Meteo, every 20 minutes, with coordinates rounded to 0.1 degree. The place is the `weather:` line in the profile's `settings` file; without it there is no weather and no request.

## Agent sessions

On an open card, `n` starts an agent on the glory or step under the cursor, `r` picks up its last session (a glory's own, if it has one, else the last on any of its steps, and the other way round; or the mission's, if no glory is picked), and `p` opens the repo in `$VISUAL` or `$EDITOR`. Each opens in a new Zellij tab. Two lines at the top of the mission file say where, and with what:

```yaml
repo: ~/code/radio
agent: omp
```

- **Starting:** the agent opens in your own shell with a prompt in its input box: the mission, the glory, its steps and what's next. Nothing is sent, so you can change it or pick a model first. With no glory under the cursor, the session is for the whole mission. Picking one up again fills in what changed since.
- **Which agent:** `agent:` is `claude` or `omp`, with any options you like behind it. Without one, the `agent:` line in the profile's `settings` file counts, and without that it's `claude`.
- **Which session belongs to what:** the database remembers it per glory or step, and a glory can have many. A step is kept by its own text, so it's still found once steps are added or removed around it, or it's reworded. Sessions started with `n` are known from the start. Others say it themselves with `glories on radio-1`, `glories on radio-1 2` for its second step, or `glories on radio` for work that isn't a glory, and whoever finishes a glory with `glories done` worked on it. glories never guesses: without a session, it says so.
- **Names:** `glories title` gives the name a session should have, like `radio-1 Design a station picker`. Sessions started with `n` in Claude Code get it right away.
- **Dates:** Claude Code deletes a session 30 days after its last use, or after `cleanupPeriodDays`. For an open glory, that counts as a date like `due`. In the last week, glories say how many days are left, and the first one of each mission moves to the top of the little glories.
- A session that's still open isn't opened twice.
- If you keep the `repo:` and `agent:` lines in another folder of notes, with the same file names as the missions, put `links: ~/that/folder` in the `settings` file. The mission file's own lines go first, and the prompt says where the notes are.

## Backups

One copy of the database a day in `backups/`, the newest 14 kept. To go back, quit glories and copy one over `glories.db` (remove `glories.db-wal` and `glories.db-shm` first).

## Coming from 0.2.0

Missions used to be called projects or cards, and glories items. The first time 0.3.0 opens a planner it renames what's stored to match: the tables in the database, the `cards/` folder and the `last_item` field. It all happens or none of it does. What was there before is in `backups/before-0.3.0`, and isn't cleared out with the daily copies. 0.2.0 can't open a renamed planner; to go back, quit glories and put that `glories.db` and `cards/` in the place of `glories.db` and `missions/` (remove `glories.db-wal` and `glories.db-shm`). The metrics have new names too, listed below.

## People

`contacts/people` reads the names in the Mac's contacts for the `@` list: names only, kept in memory, and only when glories itself started it. macOS asks once, the first time glories opens. Build it with `contacts/build.sh`; after a rebuild macOS asks again. Missions win when a name is the same, and people who share a first name get part of their last name (`@ana`, `@ana-s`).

## The day's text

Once a day a model on this Mac writes the hellos, one thing not to forget, and three ideas for the week. The first time glories is open that day it asks the server on the `words:` line in the profile's `settings` file (URL, then model). Only 127.0.0.1 is accepted, because the question lists the missions and their open glories. Notes, contacts and calendar events are never in it.

- The voice is described in `src/words.txt`. Lines that are too long or sound like a coach are dropped, and so are glories that are finished or made up. The built-in text fills the gaps.
- Glories it brought up rest for four days.
- If the server is down, glories tries again after half an hour.
- Goodbyes stay built in: the models tried for them wrote empty or plain ones.

## Still to do

A Jira source for work.

## Metrics

`glories metrics` counts from the history, so nothing is lost while nobody is scraping. A counter's time in your graphs is when it was scraped; the history has the exact one.

| metric | labels | what it is |
|---|---|---|
| `glories_finished_total` | `mission`, `owner`, `by` | glories finished; finishing one again after reopening it counts again |
| `glories_finished_minutes_total` | `mission`, `owner`, `by` | their sizes at that moment |
| `glories_changes_total` | `mission`, `what`, `by` | every line in the history: `added`, `reopened`, `step finished` and so on |
| `glories_open_glories`, `glories_open_minutes` | `mission`, `owner` | what's still open; glories without a size count 0 minutes |
| `glories_mission_info` | `mission`, `status`, `types` | always 1 |
| `glories_mission_changed_timestamp_seconds` | `mission` | when something last happened |
| `glories_sessions` | `mission`, `agent` | agent sessions linked to the mission |
| `glories_up`, `glories_database_ok` | | the database can be read; SQLite finds it sound |
| `glories_database_bytes`, `glories_wal_bytes`, `glories_backup_timestamp_seconds` | | sizes, and the last backup |
| `glories_missions_missing`, `glories_missions_unsaved` | | missions that are gone, or not up to date yet |
| `glories_errors_total` | `kind` | lines in `errors.jsonl`: `database`, `files`, `mission`, `backup`, `calendar`, `words`, `metrics`, `crash` |
| `glories_build_info` | `version` | always 1 |

`owner` is whose glory it is, `you` or `agent`. `by` is who made the change: `you` in glories, `file` for an edited mission file, `claude`, `omp`, or whatever `GLORIES_WHO` says before a colon. For finished work per day, try `sum by (mission) (increase(glories_finished_total[1d]))`.

`errors.jsonl` starts over at 1 MB and keeps the one before as `errors.old.jsonl`. The same error again within a minute is written once.
