# Design standards

Binding for every page of the panel. `PRODUCT.md` says who it is for and how it should feel; this file says how it is built. If a page needs something this file forbids, change this file first, in its own commit.

Values live in `resources/css/app.css`. Name the token, never copy its value. The owner can change theme, accent, radius, font, icon style and background at runtime, so everything must hold in both themes and with any accent.

## 1. Page skeleton

The sidebar and top bar (`PanelShell`) are mounted once and stay across visits. A page wraps itself in `AppLayout`, which only names it: `title` and `crumbs`.

Top to bottom, always in this order, inside the one `max-w-7xl` column `AppLayout` sets. No page adds its own width or gutters.

1. **Breadcrumb** (top bar): `AppLayout` derives the section; the page passes `crumbs`. It is the only way up; no "back to" links.
2. **`PageHeader`**: a leading slot of 44px (`PAGE_ICON_SIZE`) holding the page's icon, or a status centred in the same slot, so the title never moves between pages. Then the title and one sentence, short enough for one line at 1440px (about 100 characters), on every tab of a section or on none: a taller header moves the tabs under the pointer. What needs more words goes to the section it explains.
3. **Section tabs** (`SectionNav`, `SettingsTabs` or `Tabs`), if the section has them. At most 7. Never tabs inside tabs.
4. **Content**: lists and cards.

- **One primary action per page**, in `PageHeader`'s `actions`. Everything else is `ghost`. A dialog has its own one primary.
- **Search** (`PanelSearch`, top of the sidebar, Ctrl+K anywhere) finds everything that has a name and a page. A new kind of thing with a page of its own joins `src/http/handlers/search_index.rs`, a new page joins `lib/search.ts`.
- One name per concept: the sidebar entry, the tab, the breadcrumb and the `h1` use the same words.
- Removing the page's own subject lives in the header's menu, last, not at the bottom of the page.

## 2. Type

| Role | Class |
|---|---|
| Page title (`h1`) | `text-2xl font-semibold tracking-tight` |
| Section or card title (`h2`) | `text-base font-medium`; with a sentence or a button beside it, `ui/SectionHeader` |
| Dialog title | set by `ui/Dialog` |
| Body, table cells, controls | `text-sm` |
| Help, metadata, table heads, badges | `text-xs`, `text-fg-muted` |

Sizes are in rem, never in px, so they follow the browser's font setting; `ui/Icon` grows with them. At a 32px browser font or 200% zoom nothing overlaps and the page's name stays in the top bar. Nothing below 12px. Weights 400, 500 and 600 only. No uppercase headings. Hostnames, addresses, paths, images and keys are `font-mono`; numbers that line up or tick are `tabular-nums`. Prose is capped at `max-w-prose`.

## 3. Spacing, surfaces, density

- **Steps:** 4, 8, 12, 16, 24, 32px (`1 2 3 4 6 8`). 2px and 6px only inside a control.
- **Between sections:** 24px, from `AppLayout`'s `space-y-6`. **Between items in a card:** 12px (`space-y-3`). **Label to control:** 6px, from `.label`. A gap between groups is at least twice the gap inside them.
- **One card padding: 16px**, from `.card`. Never override it. The only exception is a card whose content is a list, which has none (`DataList` handles that). A titled card uses `.card-head`.
- **No card inside a card.** Separate with space first, then a hairline (`border-line`).
- **Radius:** cards, dialogs and lists `rounded-2xl`; alerts and logs `rounded-lg`; buttons, badges, tabs and the switch between a few choices (`ui/Segmented`) `rounded-full`; fields `calc(var(--radius) * 1.25)`. The search field is a pill like the buttons beside it, and so are the fields of a list's pager; on Home, where it is a widget among cards, it has their corners.
- **Density:** one. Table rows are about 44px, controls 36px (`size="sm"` 28px, mouse only). On `pointer: coarse` every control is at least 44px.

## 4. Colour and status

- Colours only through tokens (`text-fg-muted`, `bg-surface-2`, `text-danger`). Never a Tailwind palette colour or a hex value.
- Accent as text or border is `accent-ink`. Primary buttons are `inverse`, never the accent. `privilege` belongs to the unlocked tier alone.
- Text is at least 4.5:1 and control edges 3:1, in both themes. The outline of a field or an unticked checkbox is `control-edge`; `line-strong` is for cards and ghost buttons, whose words already show where they are, and for the search field and a pager's fields, whose icon and words do the same.
- **A person's own colour** for a project, service or server is one of the seven hues (`--hue-*`: slate, lime, green, teal, blue, violet, pink), never red, amber or orange: a name in those reads as an alarm. It always stands behind the thing's own icon and never says how something is. Each theme has its own seven values; `types/look.test.ts` holds them readable and apart from each other.
- Accent text on a tint of its own that lies on other tints (the word beside an open tab) gets an opaque ground, `panel`: a third tint takes it under 4.5:1.
- A status icon in the `warning` tone is `warning-icon`, which stays orange in the light theme; text in that tone is `warning`.
- `--cloudflare` is the orange of the Cloudflare mark and of nothing else.

**Status is an icon plus a word, never colour alone, always from `ui/Status`.** The word stands beside the icon everywhere, on a project card too: Healthy, Unhealthy and Down share one icon and differ only in colour. It holds the only status map:

| Statuses | Tone | Icon |
|---|---|---|
| Healthy | `success` | `activity`, a pulse |
| Unhealthy | `danger` | `activity` |
| Down | `warning` | `activity` |
| Missing | `danger` | `missing` |
| Failed, Dead, Nowhere to go, Can't be read | `danger` | `failed` |
| Partial | `warning` | `warning` |
| Needs attention, Incomplete, Warning, Pending | `warning` | `caution` |
| Expiring, Missed | `warning` | `expiring`: time ran out |
| Expired, Too old | `danger` | `expiring` |
| Unreachable | `danger` | `unreachable` |
| Suspended | `danger` | `lock` |
| Restarting, Starting | `info`, live | `restart` |
| Updating | `info`, live | `update` |
| Deploying, Installing, Pushing | `info`, live | `deploy` |
| Restoring | `info`, live | `history` |
| Backing up | `info`, live | `backups` |
| Queued, Waiting | `info`, live | `clock` |
| In progress (a running job), Checking, Verifying, Being set up, Saving, Connecting | `info`, live | `progress` |
| Removing, Deleting, Forgetting | `info`, live | `delete` |
| Stopping, Cancelling | `info`, live | `stop` |
| Update available | `info` | `update` |
| Ready, Succeeded, Connected, Active, Valid, OK, On, Protected, Up to date | `success` | `done` |
| Stopped, Off, Cancelled, Not running | `neutral` | `stop` |
| Paused | `neutral` | `pause` |
| Scheduled | `neutral` | `clock` |
| Not deployed yet, Not started, Not set up, Not connected, Not supported, Nothing to back up, anything unknown | `neutral` | `unknown` |

- **Healthy** is the word for a workload that is fine: a service, container, proxy, outpost or app. A server is Ready: the hub can use it. One without a health check is healthy as long as it runs, and its hover text says that it has no check.
- **What the tones mean:** `success` works or finished well, `info` happens now, `warning` works in part or needs a look, `danger` is broken, `neutral` is off or nothing yet. Down is the one exception: it is broken, and orange because the owner wants it told apart from Unhealthy at a glance. Lists sort by urgency, never by tone.
- **Partial** is any result where some parts succeeded and some failed. It is never green, and it says how many: "Partial: 2 of 3 copies".
- A failure shows its reason next to the status, not only in the log. In a list that is `ui/Cause`: the first sentence in two lines, without its middle when it is long, because the cause stands at its end. The whole text is on hover, and in the row's details where nothing hovers.
- A new status goes into that map, not into a page.

## 5. Lists

**Every list of records is a `DataList`** (`components/ui/list/DataList.tsx`). No hand-made tables, card stacks or `usePagination` in new code. Exceptions: Home widgets, key/value blocks, and a fixed set of at most 5 lines that cannot grow. A Home widget shows the rows that fit, and never leaves out one that needs attention while a healthy one is shown. A card of a few lines leaves out whole ones, never a part, and tells them on hover. Home's cells are at least 1.25rem high, so there is always room for one; a window too low for the board scrolls.

- **Categorise.** Every list that holds more than one kind of thing declares a default grouping (`initial.group`) that names the kinds. Hosts group by reach, containers by stack, records by type. A list whose rows state their kind under the name needs no default grouping. A group with a page of its own has the way there beside its name (`link`), and a note about it goes under the name where there is no room (`detail`). Groups keep a fixed order, the most important first; noise the hub manages itself is collapsed by default. A row belongs to exactly one group.
- **Toolbar.** `DataList` shows it from 11 rows, whenever a search, filter or regrouping is active, and always when the list has more than one view. Pages do not decide this. A shorter table still sorts and filters from its headings, and the toolbar joins with the first filter; a shorter list on a phone shows its `optIn` columns behind Details. The search box names the columns it looks through; a column whose heading says something else than what is searched gives a `searchLabel` ("error"). Choosing in a menu (Group, Sort, View) closes it.
- **Column menu.** Only where there is something to choose: the list declares `optIn` columns and has 11 rows or more. A list with more than one view calls the menu "View" and puts the views first; the columns join them only where they change something, so not over a grid of the page's own cards. A shorter list always shows its own columns, so a fact the operator needs there is a default column or belongs in the expanded row, not in `optIn`.
- **Never say the group twice.** A column that repeats the group's name is hidden while that grouping is active: by default the one with the grouping's own id, else name them in `hides`. If a grouping merges cases the column tells apart, split the groups ("Outside routes, Internet") rather than keep the column.
- **Columns.** The identity column is `required` and comes first. Show at most 6 by default; everything else useful is `optIn`, if the list can grow past 10 rows. Do not drop data the operator may need, offer it.
- **Columns that do not fit.** A table never scrolls sideways and never cuts off its actions. When its columns do not fit, `DataList` first lets long text wrap earlier, the row's name last, then moves the least important ones into the row's details: first `mobile: 'hidden'`, then `detail`, then `secondary`, each from the right, and last the columns the reader turned on. `required` columns and the actions stay; if even those do not fit, the list is drawn as rows. Text keeps room for its value or for 40 characters, down to 20 when the table is narrow. New data only ever takes columns away; a search, filter, sort or page of the reader's own measures afresh. The column whose heading, filter or cell is in use stays while the others make room. A page's part is to give `mobile` honestly, keep headings short, and add no `min-w-*`. A cell never keeps more room than what is drawn in it takes.
- **Filters.** Every column with a small set of values has a filter. A table shows it as a funnel in that column's heading; the toolbar's Filter button holds all of them, also for hidden columns, rows, cards and phones. Dates get a range. Search covers what a person would type: names, addresses, tags.
- **Row actions.** At most **one** visible action per row, the one used most. The rest go in the row menu, destructive last, in the danger style, always confirmed. A row has a real link on its name if it has a page. Right click on a row or card opens the same menu, with "Open in new tab" first when it is a link; Shift + right click keeps the browser's.
- **Slow actions.** While something is being done to a row, `pending` names it next to the row's name ("Removing"). Nothing else in the panel shows that a request is running. Send it with `async: true` and keep a set of ids, as `HostList` does: a second visit cancels the answer to the first, and people remove several rows in a row.
- **Counts.** The toolbar owns the total ("34 hosts, 9 folded"), the pager only says which rows are on screen. Never print a second total.
- **Order as data** (S3 priority): `order` mode. The rows keep their order, sorting is off, and Move up and Move down are the one allowed exception to the single visible action. Without a table the number stands before the name and the moves are in the row's menu.
- **History** without an upper bound is a `server` source. Never cap a list silently.
- Detail that would make a row taller than two lines goes in the expanded row.

## 6. Creating and editing

- Creation starts from a button (the page's primary action, or the list's `toolbar` slot) and happens in a `Dialog`, or on its own page if it needs an editor or more than about 8 fields. Never a form stacked under, above or beside a list.
- Editing a row opens the same dialog, filled in.
- Settings that are the page's content (one form, always visible) stay on the page in a card.

**Forms.** Label above the control, always visible. A placeholder is an example, never the label. One line of help under the field; longer explanations go behind a "Learn more" disclosure. Mark optional fields "(optional)". Keep submit enabled and validate on submit; the error appears under its field, in words that say what to type ("Type the address, like 192.168.1.20."), the keyboard goes to the first field with one, and changing the field takes it away. `Field` and `SelectField` do all of this and reword the framework's own messages; the browser's bubbles stay off. Where the hub answers while something is typed (a host name, a port), it does so in the field's one line, once typing pauses, and quietly. Entered values survive an error. A disabled control says why with `Reason`, visibly.

**Dialogs.** Title is the verb and the object ("Add a proxy"). Buttons sit right, in the order Cancel, then the action, and the action repeats the verb. Focus starts on the first field and returns to the trigger. Escape or a click outside asks "Discard what you typed?" when something was typed; Cancel and the close button do not. Once something was typed or pressed in it a dialog keeps its top edge and grows downwards, so a line that appears under a field never moves the field that is typed in, also where the dialog then ends below the window and scrolls. It goes up, to keep its buttons in view, only while no field has the focus. Never a dialog over a dialog, except `confirm()`. One that exists only while it is about something goes in `DialogFor` (`ui/Dialog`), never behind `&&`, or it leaves without its motion.

**Destructive.** `confirm()` from `lib/confirm` or `ConfirmForm`, never `window.confirm`. The dialog's title is the text up to its first question mark, and what follows is what it costs. The question names the object and what is lost ("Remove grafana.example.com? The site stops answering at once."). The button repeats the verb. Verbs: *Remove* takes something out of the hub, *Delete* destroys data, *Disconnect* ends a link to another account.

**A wait.** A decision that can destroy data against the hub's advice waits: `ui/WaitButton`, 8 seconds, beside words that say exactly what doesn't fit. Nothing else in the panel makes the reader wait.

## 7. States

Every list and every loaded region handles all five:

| State | Show |
|---|---|
| Empty, first use | `EmptyState`: what this is for, and the button that creates the first one |
| No results | "No hosts match" and a button that clears the search and filters. The toolbar stays |
| Loading | `Skeleton` in the final shape, after 300ms, only when there is nothing to show yet. A refresh keeps the old rows |
| Error | What failed, the real reason, what to do next, inline. Never only in a toast. Old rows stay |
| Answer to an action | The flash message `AppLayout` shows, which stays in view however far the page is scrolled, until it is closed, replaced by a newer one or the reader goes to another page. Polling never takes it away |
| Hub did not answer | `PanelShell` says so once for every action and page, in the flash message and in an open dialog. A failed poll says nothing. A list says it itself, with "Try again" |
| Busy control | Same width, its label says what is happening ("Installing…"), a second click does nothing |

## 8. Motion

The panel is used dozens of times a day, so motion only explains a change. Nothing runs longer than 300ms.

| Token | Value | For |
|---|---|---|
| `--motion-exit` | 100ms | press, menus and dialogs closing |
| `--motion-fast` | 120ms | hover, colour, chevrons, menus opening |
| `--motion-base` | 200ms | dialogs, popovers and content appearing, the sidebar folding, the drawer closing |
| `--motion-slow` | 280ms | the phone drawer and sheets opening, meters |

`--ease-out-soft` for everything that enters or responds; `--ease-drawer` for the drawer. Never `ease-in`, bounce or `transition-all`.

- **Moves:** menus and popovers scale from 95% out of their trigger (`--transform-origin`); dialogs scale from 95% at the centre; buttons press to 98% and small icon buttons (`.tap`) to 96%; chevrons turn; folding the sidebar lays the page out once, then sidebar and page slide to their new place together (a transform, never a margin or a width).
- **Fades only:** a tab panel after a switch (never the one the page opens with), rows of a group or detail the user just opened, and all rows after regrouping (nothing under reduced motion). No height animation.
- **Pages:** a visit swaps the page with no transition. The sidebar entry, section tab or card that was pressed looks chosen at once, while its page loads (`data-loading`, which Inertia sets on a link), and the open one steps back; there is no progress bar. The sidebar must not rebuild, move or lose its scroll.
- **Never animates:** first paint, sorting, filtering, paging, polling updates, focus rings, theme changes, anything triggered by a keyboard shortcut. No stagger. Only a status that is happening now may pulse: its icon fades in and out, and a restarting or updating one never spins.
- **Interruptible:** use transitions, not keyframes, for anything the user can reverse. Commit state on input, not when an animation ends.
- **Reduced motion** keeps opacity and colour and drops every translate, scale, rotate and pulse. A new movement ships with its reduced path in the same commit.

## 9. Phone and touch

- Everything works at 390px, and nothing scrolls sideways at 320px, except code, logs and terminals inside their own box.
- A panel of controls (the filters) is a `Sheet` from the bottom edge instead of a popover. Menus stay menus.
- Targets are at least 44×44px. Nothing depends on hover.
- A list shows rows instead of a table: the name, then the `secondary` columns (the status, the date, short facts, and an address on its own line, whatever order they are declared in), then the rest behind Details. Every action a mouse can reach is reachable. Only one of the two forms is in the DOM.
- The top bar shows the page's name and one step up (`Breadcrumb`), as it does wherever large text leaves no room for more. Nothing that joins the bar may leave the name less than 120px. Below 22rem (a narrow phone, or large text) the unlock badge is its icon, the bell moves into the account menu, and a button's label may wrap.
- Tabs scroll and bring the open one into view, and fade only at an edge that still hides some (`lib/useTabStrip`). Buttons in a header wrap under the title, and so do a card's (`ListCard`) with large text.
- **A link that stands alone** (a server's name in a header, "Open service", an address on a card) is no button and gets no button's height. The line around it carries `tap-links`: to the eye it stays as small as its words, and its 44px lie over the empty space around it, never over another target. Where lines that hold such links follow each other, `tap-lines` keeps them 44px apart; better is a line without a link between them. A row whose name is a link as well divides its height between the two (`tap-shared`, at least 30px each), because 88px a row would cost more than it helps. A link inside a sentence needs none of this. With a mouse a link in a card's last line has 24px.
- A date has 24px on touch, because a tap on it only changes its form.

## 10. Text that does not fit

- Latin and Cyrillic both wrap. Design with "Резервное копирование" and `a-very-long-service-name-3f9a1c.internal`, not "Test".
- Addresses, paths and image names wrap after a dot, slash, colon or dash, never inside a word: `ui/Breakable`. `DataList` does this for every plain value; use it inside a custom `cell`. Do not put `wrap-anywhere` or a `min-w-*` on a table cell: the first lets the table crush the column, the second pushes others out.
- Prefer wrapping to cutting. If a value must be cut, `truncate` it, put the whole value in `title`, and show it in full somewhere reachable by touch.
- Flex children that hold text get `min-w-0`; icons and buttons beside them get `shrink-0`. Never a fixed height on something with text.

## 11. Copy

Plain, exact, operational. Sentence case, no full stop on labels, buttons and titles, no exclamation marks, no "please", no "successfully".

- Buttons are verb plus object: "Add domain", not "Submit" or "OK".
- Say the real thing: the command, the port, the scope, the risk.
- Errors: what failed, why, what to do. "Could not reach nas over SSH: connection timed out. Check that it is on, then check again."
- Terms are fixed by `PRODUCT.md`: project, service, container, server, machine, app, unlock.
- Times come from `ui/Time`, which shows one form and the opposite on hover: a relative time shows the full one, a full one, a date, a day or a time of day shows the relative one. Screen readers hear both, and on touch a tap changes one for the other. Relative is the default. A day over a group of rows is `form="day"`, which `DataList` draws by itself. Dates are in English with 24 hours, whatever the browser's language, because the panel's text is. Never a raw ISO string. Where the time is a history row's name, it is the exact one, with the relative one on the line under it (`Moment` in `history/cells`): "2 weeks ago" names five rows at once. Exact times are in the hub's time zone.

## 12. Icons and accessibility

- Icons come from `ui/Icon` by name. One icon means one thing where the hub chose it: a project is `projects`, a service `services`, a container `containers`. What a person picked for a project, service, server or container means what they want. An icon-only button has an `aria-label`.
- A page opened from a link inside a page is named in a live region and gets the focus at its start. A sidebar entry keeps it.
- When the focused thing disappears, focus goes to what took its place. `DataList` does this for removed rows: the next row, else the one before, else the list.
- Everything works from the keyboard with a visible focus ring, clear of the sticky top bar, a message and a draft's bar (`scroll-padding-top`). In forced colours a field keeps an edge and an outline. Escape closes the topmost layer and returns focus.
- Changes the user caused but cannot see (a result count, a finished save) are announced in a polite live region. Polling is not announced.

## Appendix: declaring a list

A page declares columns, groupings and actions; `DataList` does the rest: toolbar, search, filter panel and chips, column picker, sorting, folding, paging, phone rows, keyboard, empty and no-match states. Every prop is documented in `components/ui/list/types.ts`; the pure logic is `lib/list.ts`, tested by `npm test`.

```tsx
import { router } from '@inertiajs/react';

import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import { reachLabel } from '@/lib/reach';
import type { Reach } from '@/lib/reach';

interface Host {
    uuid: string;
    hostname: string;
    reach: Reach;
    service: { uuid: string; name: string } | null;
    status: string;
    managed: boolean;
    created_at: string;
}

// Outside the component: they never change, and the page stays readable.
const columns: Column<Host>[] = [
    // The first required column names the row and becomes its link.
    {
        id: 'hostname',
        label: 'Host',
        value: (host) => host.hostname,
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: (host) => host.status,
        cell: (host) => <Status value={host.status} />,
        filter: {
            kind: 'multi',
            options: ['running', 'partial', 'failed'].map((value) => ({ value, label: statusLabel(value) })),
        },
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'service',
        label: 'Service',
        value: (host) => host.service?.name,
        filter: { kind: 'select' },
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    // Hidden until asked for, but still searchable, filterable and sortable.
    {
        id: 'managed',
        label: 'Kept by the hub',
        value: (host) => host.managed,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'created',
        label: 'Created',
        value: (host) => host.created_at,
        filter: { kind: 'date' },
        sortable: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<Host>[] = [
    {
        id: 'reach',
        label: 'Reach',
        key: (host) => host.reach,
        // Hides the column with the same id; `hides` names others, or `[]` for none.
        groups: [
            { key: 'public', label: reachLabel.public },
            { key: 'lan', label: reachLabel.lan },
            { key: 'internal', label: reachLabel.internal, collapsed: true },
        ],
    },
    { id: 'service', label: 'Service', key: (host) => host.service?.name ?? '' },
];

export function Hosts({ hosts, onEdit }: { hosts: Host[]; onEdit: (host: Host) => void }) {
    return (
        <DataList
            id="hosts"
            label="Hosts"
            noun={['host', 'hosts']}
            rowId={(host) => host.uuid}
            columns={columns}
            groupings={groupings}
            initial={{ group: 'reach', sort: [{ id: 'hostname', desc: false }] }}
            source={{ kind: 'client', rows: hosts }}
            href={(host) => host.service && `/services/${host.service.uuid}`}
            actions={(host) => ({
                primary: { label: 'Open', href: `https://${host.hostname}`, external: true },
                menu: [
                    { label: 'Edit', icon: 'note', onSelect: () => onEdit(host) },
                    {
                        label: 'Remove',
                        icon: 'delete',
                        danger: true,
                        confirm: `Remove ${host.hostname}? The site stops answering at once.`,
                        reason: host.managed ? 'Kept by the hub. It goes when the service is removed.' : null,
                        onSelect: () => router.delete(`/service-domains/${host.uuid}`, { preserveScroll: true }),
                    },
                ],
            })}
            empty={
                <EmptyState icon="proxy" title="No hosts yet">
                    Attach a domain on a service&apos;s page, or add a route to something outside the hub.
                </EmptyState>
            }
        />
    );
}
```

**Columns.** `value` is what gets searched, filtered and sorted, so return the plain value, not its label; put labels in the filter's `options` and looks in `cell`. Without `options` a `select` or `multi` offers the values found in the rows; with them, a value nobody declared is still offered, after the rest. An array value (tags) matches when any item does. `searchable` and `sortValue` take a function when people type or expect something else ("Internet" for `public`, worst status first). A word that says what a value is where no heading does ("Pushed now") is `in-[table]:hidden`, never `md:hidden`: a list too narrow for its table draws rows on a wide screen as well. Set `nowrap` on short values such as statuses and dates. It never breaks, so one long value costs the table other columns: leave it off anything that can grow.

**Migration checklist**

1. `id` is the old `usePagination` id, unique on the page. `noun` in both forms.
2. The name comes first and is `required`; `href` if the row has a page.
3. More than one kind of thing? `groupings` plus `initial.group`, `groups` in a fixed order, hub-made noise `collapsed`.
4. A filter on every column with a small set of values, with `options` that carry labels. `searchable` on what people type.
5. At most 6 columns by default, the rest `optIn`. `mobile: 'secondary'` on the one or two a phone must show. `nowrap` on statuses and dates.
6. Statuses through `ui/Status`, with `sortValue` putting the worst first. Partial says how many.
7. One `primary` action, the rest in `menu`; destructive ones have `confirm` naming the object and what is lost; `reason` when unavailable.
8. Slow actions: `async: true`, a set of ids, `pending`.
9. Creation is a button that opens a dialog; the first-use `empty` has the same button.
10. A real cause in `error`; `loading` only for deferred props. An account or machine that could not be read keeps its header: `keepEmpty` with the reason in `detail`.
11. Look at 0, 3 and 30 rows, 1440, 1280 and 390px, dark and light; then filter, fold, remove a row and go Back with the keyboard only.
12. Delete the old table, search box, `usePagination` and status map in the same commit.

**Where state lives.** The URL holds `{id}.q`, `{id}.f.{column}`, `{id}.sort`, `{id}.group` and `{id}.page`; this browser holds columns, page size, view and folded groups. So `id` is unique on the page and never renamed. Keep the `usePagination` id when migrating a list, and its stored page size carries over. Open rows are remembered by `rowId`, so polling is safe. While a search or filter is on, every group with a hit starts open.

**Other shapes**

- *Expandable rows:* `expand={(backup) => <Log … />}`, and `openInitially` for the one that starts open.
- *Cards:* `views={['cards', 'table']}`; the first is the default, and the View menu calls it "Grid". `renderCard(row, actions, group)` draws a custom card (`ui/list/ListCard`) and must place `actions`; `group` is the grouping that is on, so the card leaves out what its header says.
- *Order as data:* `order={{ label: 'Priority', onMove: (row, to) => router.put(…) }}`. `to` counts from 0 in the whole list, never the page. Leave out `groupings` and `sortable`.
- *A group with a note or button of its own:* `detail` on the grouping. `keepEmpty` keeps a declared group's header when it has no rows, such as an account whose zones could not be read.
- *Page-owned controls:* `toolbar`. *Problems:* `error` above the rows. *Deferred props:* `loading` until the first answer.

**Server lists.** For history without an upper bound, send one page and the totals:

```tsx
source={{ kind: 'server', only: ['deployments'], rows: deployments.rows, total: deployments.total, groups: deployments.groups }}
```

Every change is written to the URL and reloads the props named in `only`. The handler reads the same names through `ListQuery` in `src/support/lists.rs`, which does everything below for the columns it is told about (`src/http/handlers/deployments.rs` is an example):

| Parameter | Form |
|---|---|
| `{id}.q` | words; every one must match |
| `{id}.f.{column}` | text or select: the value; multi: `a,b` (a comma inside a value is `%2C`); boolean: `yes` or `no`; date and number: `from..to`, either end may be missing |
| `{id}.sort` | `-created,name`, or `none` |
| `{id}.group` | a grouping's id, or `none` |
| `{id}.page`, `{id}.size` | from 1; 10, 25, 50 or 100 |

Missing means the list's `initial`, else no sort, no group, page 1, size 25. Accept only known columns, end every sort with a unique column, order by group first and send `groups` in that order, and count over all matching rows. If the page asked for is past the end, answer with the last one and send its number as `page` (always sending it is fine). A filter value the handler does not know matches nothing; don't drop it, or the list shows rows its own chip rules out. The answer's URL must be the one that was asked for: `DataList` uses it to drop an answer that a newer one overtook, and asks again when an action's answer carries an old query. If a request fails, the list keeps the old rows, says so and offers "Try again"; the page does nothing. Give `select` and `multi` filters their `options`: the browser only has one page to look at. Dates are whole days in the hub's time zone here, because the helper is given `hub.timezone()`; a client list uses the reader's.
