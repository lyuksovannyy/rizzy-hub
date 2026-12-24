# Design standards

Binding for every page of the panel. `PRODUCT.md` says who it is for and how it should feel; this file says how it is built. If a page needs something this file forbids, change this file first, in its own commit.

Values live in `resources/css/app.css`. Name the token, never copy its value. The owner can change theme, accent, radius, font, icon style and background at runtime, so everything must hold in both themes and with any accent.

## 1. Page skeleton

Top to bottom, always in this order, inside the one `max-w-7xl` column `AppLayout` sets. No page adds its own width or gutters.

1. **Breadcrumb** (top bar): `AppLayout` derives the section; the page passes `crumbs`. It is the only way up; no "back to" links.
2. **`PageHeader`**: a leading slot of 44px (`PAGE_ICON_SIZE`) holding the page's icon, or a status centred in the same slot, so the title never moves between pages. Then the title and one sentence.
3. **Section tabs** (`SectionNav`, `SettingsTabs` or `Tabs`), if the section has them. At most 7. Never tabs inside tabs.
4. **Content**: lists and cards.

- **One primary action per page**, in `PageHeader`'s `actions`. Everything else is `ghost`. A dialog has its own one primary.
- One name per concept: the sidebar entry, the tab, the breadcrumb and the `h1` use the same words.
- Removing the page's own subject lives in the header's menu, last, not at the bottom of the page.

## 2. Type

| Role | Class |
|---|---|
| Page title (`h1`) | `text-2xl font-semibold tracking-tight` |
| Section or card title (`h2`) | `text-base font-medium` |
| Dialog title | set by `ui/Dialog` |
| Body, table cells, controls | `text-sm` |
| Help, metadata, table heads, badges | `text-xs`, `text-fg-muted` |

Nothing below 12px. Weights 400, 500 and 600 only. No uppercase headings. Hostnames, addresses, paths, images and keys are `font-mono`; numbers that line up or tick are `tabular-nums`. Prose is capped at `max-w-prose`.

## 3. Spacing, surfaces, density

- **Steps:** 4, 8, 12, 16, 24, 32px (`1 2 3 4 6 8`). 2px and 6px only inside a control.
- **Between sections:** 24px, from `AppLayout`'s `space-y-6`. **Between items in a card:** 12px (`space-y-3`). **Label to control:** 6px, from `.label`. A gap between groups is at least twice the gap inside them.
- **One card padding: 16px**, from `.card`. Never override it. The only exception is a card whose content is a list, which has none (`DataList` handles that). A titled card uses `.card-head`.
- **No card inside a card.** Separate with space first, then a hairline (`border-line`).
- **Radius:** cards, dialogs and lists `rounded-2xl`; alerts and logs `rounded-lg`; buttons, badges and tabs `rounded-full`.
- **Density:** one. Table rows are about 44px, controls 36px (`size="sm"` 28px, mouse only). On `pointer: coarse` every control is at least 44px.

## 4. Colour and status

- Colours only through tokens (`text-fg-muted`, `bg-surface-2`, `text-danger`). Never a Tailwind palette colour or a hex value.
- Accent as text or border is `accent-ink`. Primary buttons are `inverse`, never the accent. `privilege` belongs to the unlocked tier alone.
- Text is at least 4.5:1 and control edges 3:1, in both themes.

**Status is a dot plus a word, never colour alone, always from `ui/Status`.** It holds the only status map:

| Tone | Means | Statuses |
|---|---|---|
| `success` | Working, or finished well | running (service), ready, succeeded, connected, ok, valid |
| `info`, pulsing | Happening now | queued, waiting, deploying, removing, checking, in progress (a running job) |
| `warning` | Works, but someone must look | **partial**, needs attention, incomplete, expiring, unhealthy, warning |
| `danger` | Broken | failed, unreachable, expired |
| `neutral` | Off, or nothing yet | stopped, not deployed yet, not set up, unknown |

- **Partial** is any result where some parts succeeded and some failed. It is never green, and it says how many: "Partial: 2 of 3 copies".
- A failure shows its reason next to the status, not only in the log.
- A new status goes into that map, not into a page.

## 5. Lists

**Every list of records is a `DataList`** (`components/ui/list/DataList.tsx`). No hand-made tables, card stacks or `usePagination` in new code. Exceptions: Home widgets, key/value blocks, and a fixed set of at most 5 lines that cannot grow.

- **Categorise.** Every list that holds more than one kind of thing declares a default grouping (`initial.group`) that names the kinds. Hosts group by reach, containers by stack, records by type. Groups keep a fixed order, the most important first; noise the hub manages itself is collapsed by default. A row belongs to exactly one group.
- **Toolbar.** `DataList` shows it from 11 rows, or whenever a search, filter or view choice is active. Pages do not decide this.
- **Columns.** The identity column is `required` and comes first. Show at most 6 by default; everything else useful is `optIn`. Do not drop data the operator may need, offer it.
- **Filters.** Every column with a small set of values has a filter. Dates get a range. Search covers what a person would type: names, addresses, tags.
- **Row actions.** At most **one** visible action per row, the one used most. The rest go in the row menu, destructive last, in the danger style, always confirmed. A row has a real link on its name if it has a page.
- **Order as data** (S3 priority): `order` mode. The rows keep their order, sorting is off, and Move up and Move down are the one allowed exception to the single visible action.
- **History** without an upper bound is a `server` source. Never cap a list silently.
- Detail that would make a row taller than two lines goes in the expanded row.

## 6. Creating and editing

- Creation starts from a button (the page's primary action, or the list's `toolbar` slot) and happens in a `Dialog`, or on its own page if it needs an editor or more than about 8 fields. Never a form stacked under, above or beside a list.
- Editing a row opens the same dialog, filled in.
- Settings that are the page's content (one form, always visible) stay on the page in a card.

**Forms.** Label above the control, always visible. A placeholder is an example, never the label. One line of help under the field; longer explanations go behind a "Learn more" disclosure. Mark optional fields "(optional)". Keep submit enabled and validate on submit; the error appears under its field, in words that say what to type. Entered values survive an error. A disabled control says why with `Reason`, visibly.

**Dialogs.** Title is the verb and the object ("Add a proxy"). Buttons sit right, in the order Cancel, then the action, and the action repeats the verb. Focus starts on the first field and returns to the trigger. Never a dialog over a dialog, except `confirm()`.

**Destructive.** `confirm()` from `lib/confirm` or `ConfirmForm`, never `window.confirm`. The question names the object and what is lost ("Remove grafana.example.com? The site stops answering at once."). The button repeats the verb. Verbs: *Remove* takes something out of the hub, *Delete* destroys data, *Disconnect* ends a link to another account.

## 7. States

Every list and every loaded region handles all five:

| State | Show |
|---|---|
| Empty, first use | `EmptyState`: what this is for, and the button that creates the first one |
| No results | "No hosts match" and a button that clears the search and filters. The toolbar stays |
| Loading | `Skeleton` in the final shape, only when there is nothing to show yet. A refresh keeps the old rows |
| Error | What failed, the real reason, what to do next, inline. Never only in a toast. Old rows stay |
| Busy control | Same width, its label says what is happening ("Installing…"), a second click does nothing |

## 8. Motion

The panel is used dozens of times a day, so motion only explains a change. Nothing runs longer than 300ms.

| Token | Value | For |
|---|---|---|
| `--motion-exit` | 100ms | press, everything that closes or leaves |
| `--motion-fast` | 120ms | hover, colour, chevrons, menus opening |
| `--motion-base` | 200ms | dialogs, popovers and content appearing |
| `--motion-slow` | 280ms | the phone drawer, meters |

`--ease-out-soft` for everything that enters or responds; `--ease-drawer` for the drawer. Never `ease-in`, bounce or `transition-all`.

- **Moves:** menus and popovers scale from 95% out of their trigger (`--transform-origin`); dialogs scale from 95% at the centre; buttons press to 98%; chevrons turn.
- **Fades only:** tab panels, rows of a group or detail the user just opened. No height animation.
- **Never animates:** first paint, sorting, filtering, paging, polling updates, focus rings, theme changes, anything triggered by a keyboard shortcut. No stagger. Only a status that is happening now may pulse.
- **Interruptible:** use transitions, not keyframes, for anything the user can reverse. Commit state on input, not when an animation ends.
- **Reduced motion** keeps opacity and colour and drops every translate, scale, rotate and pulse. A new movement ships with its reduced path in the same commit.

## 9. Phone and touch

- Everything works at 390px, and nothing scrolls sideways at 320px, except code, logs and terminals inside their own box.
- Targets are at least 44×44px. Nothing depends on hover.
- A list shows rows instead of a table: the name, then the `secondary` columns, then the rest behind Details. Every action a mouse can reach is reachable. Only one of the two forms is in the DOM.
- Tabs scroll and bring the open one into view. Buttons in a header wrap under the title.

## 10. Text that does not fit

- Latin and Cyrillic both wrap. Design with "Резервное копирование" and `a-very-long-service-name-3f9a1c.internal`, not "Test".
- Prefer wrapping to cutting. If a value must be cut, `truncate` it, put the whole value in `title`, and show it in full somewhere reachable by touch.
- Flex children that hold text get `min-w-0`; icons and buttons beside them get `shrink-0`. Never a fixed height on something with text.

## 11. Copy

Plain, exact, operational. Sentence case, no full stop on labels, buttons and titles, no exclamation marks, no "please", no "successfully".

- Buttons are verb plus object: "Add domain", not "Submit" or "OK".
- Say the real thing: the command, the port, the scope, the risk.
- Errors: what failed, why, what to do. "Could not reach nas over SSH: connection timed out. Check that it is on, then check again."
- Terms are fixed by `PRODUCT.md`: project, service, container, server, machine, app, unlock.
- Times are relative with the exact time on hover (`ui/Time`). Never a raw ISO string.

## 12. Icons and accessibility

- Icons come from `ui/Icon` by name. One icon means one thing. An icon-only button has an `aria-label`.
- Everything works from the keyboard with a visible focus ring. Escape closes the topmost layer and returns focus.
- Changes the user caused but cannot see (a result count, a finished save) are announced in a polite live region. Polling is not announced.
