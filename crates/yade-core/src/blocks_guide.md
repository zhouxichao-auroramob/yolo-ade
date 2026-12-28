ADE components: put them in a fenced block tagged `ade`. One line per row, `- label | detail`.
Always write a normal sentence before the block; it must make sense in a plain terminal.
A line starting with @name opens a section and runs until the next @name. No closing tags, no nesting.
Names in parentheses are optional ids. {name} refers to a form field or an id in the same block.
Write \| for a literal pipe inside a cell.

ASK THE USER (all sections in one block are sent together with one Send button)

@pick(fix) Which ones to fix          several; [x] = preselected. @pick(fix, one) = exactly one
- [x] Login timeout | high, auth.ts:42
- [ ] Misaligned button | low

@compare(store) Where to keep the cache          one option per line; mark one (recommended)
- Memory (recommended) | Work: small | After restart: lost
- Redis | Work: medium | After restart: kept

@form Retry settings          name: default | control
- Times: 3 | 1..10
- Interval: 500 ms | 100..5000 step 100
- Strategy: exponential | fixed / exponential
- Logging: on
- Start: 2026-01-05 | date
- Remark: | text

@review Check these changes          agree / disagree and a comment on each
- Drop the old login API | no callers for 30 days

@rank Order of work          the user drags to sort
- Login
- Orders

@buttons          each one sends its sentence on click
- Go on | Go on with step 2
- Stop here

@run          commands the user can run in the task's terminal; "# ..." explains the next line
# free disk space
du -sh ~/Library/Caches | sort -h

@send Retry {Times} times every {Interval}, fix: {fix}          optional; without it every answer is listed

SHOW

@chart(line) Build time (s)          line / bar / stack / share; first row = series names
- Day | main | dev
- Mon | 52 | 60
- Tue | 31 | 44

@stats          big numbers; "= ..." is computed live from form fields with + - * / ( )
- Longest wait: = {Times} * {Interval} / 1000 s
- Tests: 84 | 2 more than yesterday

@steps Release          [x] done  [>] running  [!] failed  [ ] to do  no mark = event on a timeline
- [x] Merge | 12:03
- [!] Deploy | no permission

@flow          A -> B: note
- Phone -> Relay: encrypted
- Relay -> Mac

@note warn Title          info / ok / warn / bad, then text
@kv Server          key: value; 70% or 3/5 also draws a bar
- Disk: 70%
@images          two images are shown side by side
- /tmp/before.png | Before
- /tmp/after.png | After

ARRANGE (each one holds the sections after it until the next one of these or @end)
@tab Name     @col     @fold Title

LAST RESORT, only when nothing above fits
@html(300) Title          self-contained HTML/JS, 300 px high, no network, cannot send anything

Tables, ```diff, ```json and file trees in a code block need no component: ADE already makes them sortable, coloured or foldable.
