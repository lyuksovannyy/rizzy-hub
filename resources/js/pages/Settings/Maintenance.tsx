import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';
import type { ReactNode } from 'react';

import Field from '@/components/Field';
import SettingsTabs from '@/components/SettingsTabs';
import MachineName, { machineName, THIS_MACHINE } from '@/components/servers/MachineName';
import { Checkbox } from '@/components/ui/base/checkbox';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionHeader from '@/components/ui/SectionHeader';
import SelectField from '@/components/ui/SelectField';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { clock } from '@/lib/backups';
import { confirm } from '@/lib/confirm';
import { shortImage } from '@/lib/containers';
import { humanSize } from '@/lib/history';
import { moreAbout, updateAction } from '@/lib/imageUpdates';
import { useFollow } from '@/lib/useFollow';
import type { Look } from '@/types/look';
import type { CleanedMachine, MaintenanceSettings, UpdatedContainer } from '@/types/maintenance';

const PAGE = '/settings/maintenance';
const hours = Array.from({ length: 24 }, (_, hour) => ({ value: String(hour), label: clock(hour) }));
const kept = { preserveScroll: true, preserveState: true } as const;
const many = (count: number, one: string, more: string) => `${count} ${count === 1 ? one : more}`;

interface Running {
    cleanup: boolean;
    checks: boolean;
}

export default function Maintenance({
    maintenance,
    timezone,
    containers,
    silent,
    machines,
    running,
}: {
    maintenance: MaintenanceSettings;
    timezone: string;
    containers: UpdatedContainer[];
    /** Every machine as it is called now, for the last cleanup's report. */
    machines: ({ name: string } & Look)[];
    /** Machines that did not say what else runs on them. */
    silent: { server: string; error: string }[];
    running: Running;
}) {
    useFollow(running.cleanup || running.checks, ['running', 'maintenance', 'containers', 'silent']);

    return (
        <AppLayout title="Maintenance">
            <PageHeader
                icon="settings"
                title="Maintenance"
                description="What the hub does by itself at night, on every server."
            />
            <SettingsTabs />
            <Cleanup settings={maintenance} timezone={timezone} machines={machines} running={running.cleanup} />
            <Updates
                settings={maintenance}
                timezone={timezone}
                containers={containers}
                silent={silent}
                running={running.checks}
            />
        </AppLayout>
    );
}

function Cleanup({
    settings,
    timezone,
    machines,
    running,
}: {
    settings: MaintenanceSettings;
    timezone: string;
    machines: ({ name: string } & Look)[];
    running: boolean;
}) {
    const [enabled, setEnabled] = useState(settings.cleanup_enabled);
    const [leftovers, setLeftovers] = useState(settings.cleanup_leftovers);
    const [untagged, setUntagged] = useState(settings.cleanup_untagged);
    const [versions, setVersions] = useState(settings.kept_versions);
    const { cleaned_at, cleanup_report } = settings;

    const cleanUp = async () => {
        const also = [
            settings.cleanup_leftovers && 'what cut-off deploys, builds and uploads left',
            settings.cleanup_untagged &&
                `untagged images built more than ${many(settings.cleanup_untagged_days, 'day', 'days')} ago`,
        ].filter(Boolean);
        const yes = await confirm(
            [
                `Clean up now? Deletes the images of old versions and of failed deploys. Every service keeps ${settings.kept_versions === 1 ? 'only the one that runs' : `its last ${settings.kept_versions}`}.`,
                also.length > 0 && `Also deletes ${also.join(' and ')}.`,
                'Volumes with data stay.',
            ]
                .filter(Boolean)
                .join(' '),
            { action: 'Clean up' },
        );
        if (yes) router.post(`${PAGE}/cleanups`, {}, kept);
    };

    return (
        <section aria-labelledby="cleanup" className="space-y-3">
            <SectionHeader
                id="cleanup"
                title="Cleanup"
                description="Removes images of old versions and failed deploys, and what cut-off work left behind. Volumes with data are never touched."
                actions={
                    <Button type="button" variant="ghost" icon="delete" disabled={running} onClick={cleanUp}>
                        {running ? 'Cleaning up…' : 'Clean up now'}
                    </Button>
                }
            />
            <Form action={PAGE} method="put" className="card space-y-6" options={{ preserveScroll: true }}>
                {({ errors, processing }) => (
                    <>
                        <Switch
                            name="cleanup_enabled"
                            label="Clean up every night"
                            help="It waits for deploys, restores and removals, and leaves what is younger than a day."
                            checked={enabled}
                            onChange={setEnabled}
                        />
                        <div className="grid max-w-2xl gap-x-4 gap-y-3 sm:grid-cols-2">
                            <SelectField
                                label="Not before"
                                name="cleanup_hour"
                                defaultValue={String(settings.cleanup_hour)}
                                options={hours}
                                hint={`${timezone} time, within the four hours after it`}
                                error={errors.cleanup_hour}
                            />
                            <div>
                                <Field
                                    label="Versions to keep of each service"
                                    name="kept_versions"
                                    type="number"
                                    inputMode="numeric"
                                    min={1}
                                    max={10}
                                    defaultValue={settings.kept_versions}
                                    placeholder="2"
                                    onInput={(event) => setVersions(event.currentTarget.valueAsNumber)}
                                    error={errors.kept_versions}
                                />
                                <p className="mt-1.5 text-xs text-fg-muted">
                                    {versions === 1 ? (
                                        <span className="text-warning">
                                            Only the one that runs, so nothing can be rolled back.
                                        </span>
                                    ) : (
                                        'The one that runs is one of them. Rollbacks need the others, and deploys keep to this too.'
                                    )}
                                </p>
                            </div>
                        </div>
                        <fieldset className="space-y-3">
                            <legend className="label">Also remove</legend>
                            <Switch
                                name="cleanup_leftovers"
                                label="Leftovers of cut-off work"
                                help="Containers that never went into service, copies of repositories, unfinished uploads."
                                checked={leftovers}
                                onChange={setLeftovers}
                            />
                            <Switch
                                name="cleanup_untagged"
                                label="Untagged images nothing uses"
                                help="Also those the hub did not make, such as the layers of your own builds."
                                checked={untagged}
                                onChange={setUntagged}
                            />
                            {untagged && (
                                <div className="max-w-[calc(21rem-0.5rem)] pl-8 pointer-coarse:pl-9">
                                    <Field
                                        label="Built more than this many days ago"
                                        name="cleanup_untagged_days"
                                        type="number"
                                        inputMode="numeric"
                                        min={1}
                                        max={365}
                                        defaultValue={settings.cleanup_untagged_days}
                                        placeholder="7"
                                        error={errors.cleanup_untagged_days}
                                    />
                                    <p className="mt-1.5 text-xs text-fg-muted">
                                        Counted from the day it was built, not from the day it came to the server or
                                        lost its tag.
                                    </p>
                                </div>
                            )}
                        </fieldset>
                        <Button variant="ghost" disabled={processing}>
                            {processing ? 'Saving…' : 'Save'}
                        </Button>
                        <div role="status" className="border-t border-line pt-3 text-sm text-fg-muted">
                            {running ? (
                                <Status value="running" kind="job" />
                            ) : cleaned_at && cleanup_report ? (
                                <LastCleanup at={cleaned_at} report={cleanup_report} />
                            ) : cleaned_at ? (
                                <>
                                    Last cleanup <Time value={cleaned_at} />:{' '}
                                    <span className="text-warning">it was cut off before it finished.</span> The next
                                    one does the rest.
                                </>
                            ) : (
                                'No cleanup has run yet.'
                            )}
                        </div>
                    </>
                )}
            </Form>
            {cleanup_report && !running && <CleanedMachines report={cleanup_report} looks={machines} />}
        </section>
    );
}

const machineColumnsFor = (looks: ({ name: string } & Look)[]): Column<CleanedMachine>[] => [
    {
        id: 'name',
        label: 'Server',
        value: ({ name }) => name,
        cell: ({ name }) => (
            <EntityName name={name} look={looks.find((machine) => machine.name === name)} fallback="servers" />
        ),
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    { id: 'images', label: 'Images', value: ({ images }) => images, sortable: true, align: 'end' },
    {
        id: 'freed',
        label: 'Freed, up to',
        value: ({ freed }) => freed,
        cell: ({ freed }) => <span className="tabular-nums">{humanSize(freed)}</span>,
        sortable: true,
        align: 'end',
    },
    { id: 'containers', label: 'Containers', value: ({ containers }) => containers, sortable: true, align: 'end' },
    { id: 'volumes', label: 'Repository copies', value: ({ volumes }) => volumes, sortable: true, align: 'end' },
    {
        id: 'notes',
        label: 'Left alone',
        value: ({ notes }) => notes.join(' ') || 'Nothing skipped',
        mobile: 'secondary',
        cell: ({ notes }) =>
            notes.length === 0 ? (
                'Nothing skipped'
            ) : (
                <ul className="space-y-1">
                    {notes.map((note) => (
                        <li key={note} className="wrap-anywhere">
                            {note}
                        </li>
                    ))}
                </ul>
            ),
        searchable: true,
    },
];

type Report = NonNullable<MaintenanceSettings['cleanup_report']>;

/** What the last cleanup removed. */
function LastCleanup({ at, report }: { at: string; report: Report }) {
    const { machines, folders } = report;
    const sum = (what: 'images' | 'freed' | 'volumes' | 'containers') =>
        machines.reduce((total, machine) => total + machine[what], 0);
    const removed = [
        sum('images') > 0 && `${many(sum('images'), 'image', 'images')}, up to ${humanSize(sum('freed'))}`,
        sum('containers') > 0 && many(sum('containers'), 'container', 'containers'),
        sum('volumes') > 0 && many(sum('volumes'), 'copy of a repository', 'copies of repositories'),
        folders > 0 && many(folders, 'folder of the hub', 'folders of the hub'),
    ].filter(Boolean);

    return (
        <>
            Last cleanup <Time value={at} />:{' '}
            <span className="text-fg">{removed.length > 0 ? `${removed.join('; ')}.` : 'nothing to remove.'}</span>
        </>
    );
}

/** What it did on each server. Only where it removed something or left something alone. */
function CleanedMachines({ report: { machines }, looks }: { report: Report; looks: ({ name: string } & Look)[] }) {
    const says = machines.some(
        ({ images, containers, volumes, notes }) => images + containers + volumes + notes.length > 0,
    );

    return (
        says && (
            <DataList
                id="cleanup-report"
                label="Last cleanup by server"
                noun={['server', 'servers']}
                rowId={({ name }) => name}
                columns={machineColumnsFor(looks)}
                source={{ kind: 'client', rows: machines }}
                empty={null}
            />
        )
    );
}

/** "Wiki, web": half the containers of a hub are called web. */
const fullName = ({ service, title }: UpdatedContainer) => (service ? `${service.name}, ${title}` : title);

const states = ['available', 'unknown', 'current'];

const containerColumns: Column<UpdatedContainer>[] = [
    {
        id: 'name',
        label: 'Container',
        value: fullName,
        cell: ({ service, title, icon }) => (
            <span className="block">
                <EntityName name={title} look={{ icon, color: null }} fallback="containers" />
                {service && (
                    <span className="block pl-[1.375rem] text-xs font-normal text-fg-muted">
                        in{' '}
                        <EntityName
                            name={service.name}
                            look={service}
                            fallback="services"
                            href={`/services/${service.uuid}`}
                            size={14}
                        />
                    </span>
                )}
            </span>
        ),
        visibility: 'required',
        searchable: (row) => `${fullName(row)} ${row.name}`,
        sortable: true,
    },
    {
        id: 'state',
        label: 'Image',
        value: ({ state }) => state,
        cell: (row) => <Standing row={row} />,
        filter: { kind: 'multi', options: states.map((value) => ({ value, label: statusLabel(value) })) },
        searchable: ({ image, detail }) => `${image ?? ''} ${detail ?? ''}`,
        searchLabel: 'image',
        sortable: true,
        sortValue: ({ state }) => states.indexOf(state),
        mobile: 'secondary',
    },
    {
        id: 'server',
        label: 'Server',
        value: ({ server }) => machineName(server),
        cell: ({ server }) => <MachineName server={server} />,
        searchable: true,
        sortable: true,
        filter: { kind: 'multi' },
    },
    {
        id: 'checked',
        label: 'Checked',
        value: ({ checked_at }) => checked_at,
        sortable: true,
        nowrap: true,
    },
];

function Standing({ row }: { row: UpdatedContainer }) {
    const more = moreAbout(row);

    return (
        <span className="block space-y-0.5">
            <Status value={row.state} detail={row.state === 'available' ? (row.version ?? undefined) : undefined} />
            {row.image && (
                <span className="block font-mono text-xs text-fg-muted" title={row.image}>
                    <Breakable>{shortImage(row.image)}</Breakable>
                </span>
            )}
            {more && <span className="block max-w-prose text-xs text-fg-muted">{more}</span>}
        </span>
    );
}

const groupingsFor = (containers: UpdatedContainer[]): ListGrouping<UpdatedContainer>[] => [
    {
        id: 'origin',
        label: 'Who updates them',
        key: ({ service }) => (service ? 'hub' : 'outside'),
        groups: [
            { key: 'hub', label: 'Updated by the hub' },
            { key: 'outside', label: 'Only reported' },
        ],
        detail: ({ key }) => key === 'outside' && 'The hub did not start them. Update them where they were started.',
    },
    {
        id: 'server',
        label: 'Server',
        key: ({ server }) => server?.uuid ?? '',
        groups: [{ key: '', label: THIS_MACHINE }],
        title: ({ key }) => (
            <MachineName
                server={containers.find(({ server }) => server?.uuid === key)?.server ?? null}
                linked={false}
            />
        ),
    },
];

function Updates({
    settings,
    timezone,
    containers,
    silent,
    running,
}: {
    settings: MaintenanceSettings;
    timezone: string;
    containers: UpdatedContainer[];
    silent: { server: string; error: string }[];
    running: boolean;
}) {
    const [starting, setStarting] = useState<ReadonlySet<string>>(new Set());
    const key = ({ server, service, name }: UpdatedContainer) => `${server?.uuid}/${service?.uuid ?? ''}/${name}`;

    return (
        <section aria-labelledby="updates" className="space-y-3">
            <SectionHeader
                id="updates"
                title="Automatic updates"
                description="Installs newer images for the containers that ask for it. If one doesn't work, the old container goes on and that image isn't tried again."
                actions={
                    <Button
                        type="button"
                        variant="ghost"
                        icon="update"
                        disabled={running || containers.length === 0}
                        onClick={() => router.post(`${PAGE}/image-checks`, {}, kept)}
                    >
                        {running ? 'Checking…' : 'Check now'}
                    </Button>
                }
            />
            <Form action={PAGE} method="put" className="card" options={{ preserveScroll: true }}>
                {({ errors, processing }) => (
                    <div className="space-y-4">
                        <div className="grid max-w-2xl gap-x-4 sm:grid-cols-2">
                            <SelectField
                                label="Not before"
                                name="updates_hour"
                                defaultValue={String(settings.updates_hour)}
                                options={hours}
                                hint={`${timezone} time, within the four hours after it. A service waits for its backup, and is left alone while the last one failed.`}
                                error={errors.updates_hour}
                            />
                        </div>
                        <Button variant="ghost" disabled={processing}>
                            {processing ? 'Saving…' : 'Save'}
                        </Button>
                    </div>
                )}
            </Form>
            <DataList
                id="image-updates"
                label="Containers that ask for newer images"
                noun={['container', 'containers']}
                rowId={key}
                columns={containerColumns}
                groupings={groupingsFor(containers)}
                initial={{
                    group: 'origin',
                    sort: [
                        { id: 'state', desc: false },
                        { id: 'name', desc: false },
                    ],
                }}
                source={{ kind: 'client', rows: containers }}
                href={({ service }) => service && `/services/${service.uuid}`}
                pending={(row) => (starting.has(key(row)) ? 'updating' : null)}
                actions={(row) => ({
                    primary:
                        row.service &&
                        updateAction({
                            service: row.service.uuid,
                            name: row.name,
                            title: fullName(row),
                            standing: row,
                            busy: row.busy,
                            onStart: () => setStarting((now) => new Set(now).add(key(row))),
                            onFinish: () =>
                                setStarting((now) => new Set([...now].filter((other) => other !== key(row)))),
                        }),
                })}
                error={
                    silent.length > 0 && (
                        <ul className="space-y-1">
                            {silent.map(({ server, error }) => (
                                <li key={server}>
                                    <span className="font-medium">
                                        {server} did not say what else runs on it when it was last asked.
                                    </span>{' '}
                                    <span className="text-fg-muted">{error}</span>
                                </li>
                            ))}
                        </ul>
                    )
                }
                empty={
                    <EmptyState icon="update" title="No container asks for updates">
                        Open a{' '}
                        <Link href="/projects" className="text-accent-ink hover:underline">
                            service
                        </Link>
                        , then Compose, edit one of its services and choose which newer images it installs. Containers
                        started elsewhere are only reported, when they have the label{' '}
                        <code className="font-mono">rizzy.update=true</code>.
                    </EmptyState>
                }
            />
        </section>
    );
}

function Switch({
    name,
    label,
    help,
    checked,
    onChange,
}: {
    name: string;
    label: string;
    help: ReactNode;
    checked: boolean;
    onChange: (checked: boolean) => void;
}) {
    return (
        <div>
            <label className="tap-line flex items-center gap-3 text-sm">
                <Checkbox checked={checked} aria-describedby={`${name}-help`} onCheckedChange={onChange} />
                <span className="font-medium">{label}</span>
            </label>
            <p id={`${name}-help`} className="max-w-prose pl-8 text-xs text-fg-muted pointer-coarse:pl-9">
                {help}
            </p>
            <input type="hidden" name={name} value={checked ? '1' : '0'} />
        </div>
    );
}
