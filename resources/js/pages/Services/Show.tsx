import { Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import GitSourceFields from '@/components/GitSourceFields';
import BackupScheduleForm from '@/components/BackupScheduleForm';
import StatusDot, { statusLabel } from '@/components/StatusDot';
import CodeEditor from '@/components/ui/CodeEditor';
import AppLayout from '@/layouts/AppLayout';
import { reachFor } from '@/lib/reach';
import type {
    Backup,
    Container,
    Deployment,
    GitProvider,
    GitSource,
    Project,
    ProjectService,
    Server,
    Volume,
    VolumeKind,
} from '@/types';
import { confirm } from '@/lib/confirm';
import ConfirmForm from '@/components/ConfirmForm';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import Tabs, { TabPanel, useTab } from '@/components/ui/Tabs';
import { postJson } from '@/lib/http';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Time from '@/components/ui/Time';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import { Checkbox } from '@/components/ui/base/checkbox';

interface DetectedDatabase {
    service: string;
    engine: string;
    database: string | null;
}

interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    error: string | null;
    /** Compose services that aren't databases: where a connection URL can go. */
    apps: string[];
}

interface DomainRow {
    domain: {
        uuid: string;
        hostname: string;
        protocol: 'http' | 'tcp' | 'udp';
        scope: Scope;
        port: number;
        public_port: number;
        srv_service: string | null;
        proxied: boolean;
        managed: boolean;
    };
    server: string;
    proxy_status: string;
    records: string[];
    authentik: string | null;
}

interface AuthentikInstall {
    uuid: string;
    name: string;
    project: string;
}

interface SignIn {
    client: string | null;
    linked: string | null;
    installs: AuthentikInstall[];
}

interface ProxyChoice {
    uuid: string;
    server: string;
    address: string | null;
    lan_address: string | null;
}

type Scope = 'public' | 'lan' | 'internal';

const scopeLabel: Record<Scope, string> = {
    public: 'internet',
    lan: 'LAN',
    internal: 'WireGuard only',
};

const volumeNote: Record<VolumeKind, string> = {
    named: 'backed up',
    external: 'shared with other services, not backed up',
    bind: 'host path, not backed up',
};

export default function ServiceShow({
    service,
    project,
    server,
    target,
    env,
    stack,
    detected,
    variables,
    deployments,
    backups,
    destinations,
    timezone,
    servers,
    domains,
    sign_in,
    proxies,
    git,
    git_providers,
    containers,
}: {
    service: ProjectService;
    project: Project;
    server: Server | null;
    target: string;
    env: string;
    stack: StackInfo;
    detected: DetectedDatabase[];
    variables: string[];
    deployments: Deployment[];
    backups: Backup[];
    destinations: number;
    timezone: string;
    servers: Server[];
    domains: DomainRow[];
    sign_in: SignIn;
    proxies: ProxyChoice[];
    git: GitSource | null;
    git_providers: GitProvider[];
    containers: { list: Container[]; error: string | null };
}) {
    const isActive = (status: string) => ['waiting', 'queued', 'running'].includes(status);
    const deploying = deployments.some((d) => isActive(d.status));
    const backingUp = backups.some((b) => isActive(b.status));
    const active = deploying || backingUp;
    const busyReason = deploying
        ? 'A deployment is running. Deploy, Stop, backups and Remove return when it finishes.'
        : backingUp
          ? 'A backup or restore is running. Deploy, Stop, backups and Remove return when it finishes.'
          : null;
    const { start, stop } = usePoll(1500, { only: ['service', 'deployments', 'backups'] }, { autoStart: false });
    const wasActive = useRef(active);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasActive.current && !active) router.reload();
        wasActive.current = active;
    }, [active, start, stop]);

    const post = (path: string) => router.post(path, {}, { preserveScroll: true });
    const [tab, setTab] = useTab(tabKeys, 'overview');
    const [removing, setRemoving] = useState(false);
    const [draft, setDraft] = useState<Draft | null>(null);
    const [drafting, setDrafting] = useState<string | null>(null);
    const [draftError, setDraftError] = useState<string | null>(null);
    const [wireInto, setWireInto] = useState(stack.apps[0] ?? '');
    const deploymentPage = usePagination(deployments, 'deployments');
    const composeForm = useRef<HTMLDivElement>(null);
    const latest = deployments[0];

    const addDatabase = async (engine: string) => {
        const field = (name: string) =>
            composeForm.current?.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[name="${name}"]`)?.value;
        setDrafting(engine);
        setDraftError(null);
        try {
            const answer = await postJson<DraftAnswer>(`/services/${service.uuid}/database-drafts`, {
                engine,
                app: wireInto,
                compose: field('compose') ?? draft?.compose ?? service.compose,
                env: field('env') ?? draft?.env ?? env,
            });
            if (answer.error) {
                setDraftError(answer.error);
            } else {
                setDraft({ ...answer, revision: (draft?.revision ?? 0) + 1 });
                setTab('compose');
            }
        } catch {
            setDraftError('The hub did not answer. Try again.');
        } finally {
            setDrafting(null);
        }
    };

    const addDatabaseMenu = (
        <AddDatabaseMenu
            git={!!git}
            busy={drafting}
            apps={stack.apps}
            wireInto={wireInto}
            onWireInto={setWireInto}
            onPick={(engine) => void addDatabase(engine)}
        />
    );

    return (
        <AppLayout
            title={service.name}
            crumbs={[{ label: project.name, href: `/projects/${project.uuid}` }, { label: service.name }]}
        >
            <PageHeader
                status={<StatusDot status={service.status} />}
                title={service.name}
                description={
                    <>
                        <span className="font-mono text-xs">{service.app_name}</span> · {statusLabel(service.status)} on{' '}
                        {server?.name ?? 'this machine'}
                    </>
                }
                actions={
                    <>
                        <Button reason={busyReason} onClick={() => post(`/services/${service.uuid}/deployments`)}>
                            {service.status === 'new' ? 'Deploy' : 'Redeploy'}
                        </Button>
                        <Button
                            variant="ghost"
                            reason={busyReason}
                            onClick={() => post(`/services/${service.uuid}/stops`)}
                        >
                            Stop
                        </Button>
                        <Menu label={`Actions for ${service.name}`}>
                            {(close) => (
                                <MenuItem
                                    icon="delete"
                                    danger
                                    onSelect={() => {
                                        close();
                                        setRemoving(true);
                                    }}
                                >
                                    Remove service…
                                </MenuItem>
                            )}
                        </Menu>
                    </>
                }
            />
            <Reason>{busyReason}</Reason>

            <Tabs
                label="Service sections"
                value={tab}
                onChange={setTab}
                tabs={[
                    { key: 'overview', label: 'Overview' },
                    { key: 'compose', label: 'Compose' },
                    { key: 'domains', label: 'Domains', count: domains.length },
                    { key: 'databases', label: 'Databases', count: detected.length },
                    { key: 'backups', label: 'Backups' },
                    { key: 'deployments', label: 'Deployments' },
                ]}
            >
                {tab === 'overview' && (
                    <TabPanel tab="overview">
                        <section className="card space-y-2">
                            <h2 className="font-medium">Containers</h2>
                            {containers.error && <p className="text-sm text-danger">{containers.error}</p>}
                            {!containers.error && containers.list.length === 0 && (
                                <p className="text-sm text-fg-subtle">Nothing running yet. Deploy to start it.</p>
                            )}
                            {containers.list.map((container) => (
                                <div key={container.id} className="flex flex-wrap items-center gap-3 text-sm">
                                    <StatusDot status={container.state === 'running' ? 'running' : 'stopped'} />
                                    <span className="min-w-0 font-mono break-all">{container.name}</span>
                                    <span className="min-w-0 break-all text-fg-subtle">{container.image}</span>
                                    <span className="text-fg-subtle">{container.ports.join(', ')}</span>
                                    <span className="text-xs text-fg-subtle">{container.status}</span>
                                    <Link
                                        href={`/containers/${target}/${container.name}/logs`}
                                        className="tap ml-auto text-xs text-accent-ink hover:underline"
                                    >
                                        Logs
                                    </Link>
                                </div>
                            ))}
                        </section>

                        {latest && (
                            <section className="card space-y-2">
                                <div className="flex flex-wrap items-center gap-3">
                                    <h2 className="font-medium">Last deployment</h2>
                                    <StatusDot status={latest.status === 'running' ? 'deploying' : latest.status} />
                                    <span className="text-sm text-fg-muted">
                                        {latest.action} · {latest.status}
                                    </span>
                                    <Time value={latest.created_at} className="ml-auto text-xs text-fg-subtle" />
                                </div>
                                <LogTail log={latest.log} />
                                {deployments.length > 1 && (
                                    <button
                                        type="button"
                                        className="tap text-xs text-accent-ink hover:underline"
                                        onClick={() => setTab('deployments')}
                                    >
                                        All deployments
                                    </button>
                                )}
                            </section>
                        )}

                        <section className="card space-y-2">
                            <h2 className="font-medium">Volumes</h2>
                            {stack.volumes.length === 0 && (
                                <p className="text-sm text-fg-subtle">This service keeps no data.</p>
                            )}
                            {stack.volumes.map((volume) => (
                                <div
                                    key={`${volume.service}-${volume.target}`}
                                    className="flex flex-wrap gap-3 text-sm"
                                >
                                    <span className="font-mono">{volume.source}</span>
                                    <span className="text-fg-subtle">
                                        → {volume.service}:{volume.target}
                                    </span>
                                    <span
                                        className={`ml-auto text-xs ${volume.kind === 'named' ? 'text-fg-subtle' : 'text-warning'}`}
                                    >
                                        {volumeNote[volume.kind]}
                                    </span>
                                </div>
                            ))}
                        </section>
                    </TabPanel>
                )}

                {/* Kept mounted so unsaved edits survive a look at another tab. */}
                <TabPanel tab="compose" keepMounted>
                    <Source service={service} git={git} providers={git_providers} />

                    <div ref={composeForm}>
                        <Form
                            action={`/services/${service.uuid}`}
                            method="put"
                            className="card space-y-3"
                            options={{ preserveScroll: true }}
                            onSuccess={() => setDraft(null)}
                        >
                            {({ errors, processing }) => (
                                <>
                                    <div className="flex flex-wrap items-center gap-2">
                                        <h2 className="font-medium">
                                            Compose file
                                            {git && (
                                                <span className="ml-2 text-xs text-fg-subtle">
                                                    read-only, from {git.compose_path}
                                                </span>
                                            )}
                                        </h2>
                                        <div className="ml-auto">{addDatabaseMenu}</div>
                                    </div>
                                    {draftError && <p className="text-sm text-danger">{draftError}</p>}
                                    {draft && (
                                        <div className="flex animate-enter flex-wrap items-center gap-2 rounded-lg border border-accent-ink/40 bg-surface-2 px-3 py-2 text-sm">
                                            <Icon name="info" className="text-accent-ink" />
                                            <span className="min-w-0 flex-1">
                                                Added a {draft.engine} service <code>{draft.service}</code>
                                                {draft.url_variable && (
                                                    <>
                                                        {' '}
                                                        and <code>{draft.url_variable}</code> for{' '}
                                                        <code>{wireInto}</code>
                                                    </>
                                                )}
                                                , with a generated password in the environment. Nothing is saved until
                                                you press Save.
                                            </span>
                                            <Button type="button" variant="ghost" onClick={() => setDraft(null)}>
                                                Discard
                                            </Button>
                                        </div>
                                    )}
                                    {stack.error && <p className="text-sm text-danger">{stack.error}</p>}
                                    {stack.warnings.map((warning) => (
                                        <p key={warning} className="text-sm text-warning">
                                            {warning}
                                        </p>
                                    ))}
                                    <CodeEditor
                                        key={`${service.commit ?? 'manual'}-${draft?.revision ?? 0}`}
                                        name={git ? undefined : 'compose'}
                                        language="yaml"
                                        rows={18}
                                        defaultValue={draft?.compose ?? service.compose}
                                        readOnly={!!git}
                                    />
                                    {errors.compose && <p className="error whitespace-pre-line">{errors.compose}</p>}
                                    {variables.length > 0 && (
                                        <p className="text-xs text-fg-subtle">
                                            From the project&apos;s shared databases:{' '}
                                            {variables.map((name) => (
                                                <code key={name} className="mr-1 inline-block whitespace-nowrap">
                                                    ${'{'}
                                                    {name}
                                                    {'}'}
                                                </code>
                                            ))}
                                        </p>
                                    )}
                                    <label className="block">
                                        <span className="label">
                                            Environment (KEY=value per line, stored encrypted)
                                        </span>
                                        <CodeEditor
                                            key={`env-${draft?.revision ?? 0}`}
                                            name="env"
                                            language="ini"
                                            rows={6}
                                            defaultValue={draft?.env ?? env}
                                        />
                                        {errors.env && <p className="error">{errors.env}</p>}
                                    </label>
                                    <div className="flex justify-end">
                                        <Button disabled={processing}>Save</Button>
                                    </div>
                                </>
                            )}
                        </Form>
                    </div>
                </TabPanel>

                {tab === 'domains' && (
                    <TabPanel tab="domains">
                        <Domains service={service} domains={domains} proxies={proxies} installs={sign_in.installs} />
                        {sign_in.client && <SignInPanel service={service} signIn={sign_in} />}
                    </TabPanel>
                )}

                {tab === 'databases' && (
                    <TabPanel tab="databases">
                        <section className="card space-y-3">
                            <div className="flex flex-wrap items-center gap-2">
                                <h2 className="font-medium">Databases in this file</h2>
                                <div className="ml-auto">{addDatabaseMenu}</div>
                            </div>
                            {draftError && <p className="text-sm text-danger">{draftError}</p>}
                            {detected.length === 0 && (
                                <p className="text-sm text-fg-muted">
                                    This service runs no database. Add one and the hub writes its Compose block, a
                                    password and the connection URL for your app, then backs it up with dumps.
                                </p>
                            )}
                            {detected.map((found) => (
                                <div key={found.service} className="flex flex-wrap items-center gap-3 text-sm">
                                    <Badge>{found.engine}</Badge>
                                    <span className="font-mono">{found.service}</span>
                                    {found.database ? (
                                        <Link
                                            href={`/databases/${found.database}`}
                                            className="tap ml-auto text-xs text-accent-ink hover:underline"
                                        >
                                            Managed: dumps, backups, restore
                                        </Link>
                                    ) : (
                                        <Button
                                            variant="ghost"
                                            className="ml-auto"
                                            onClick={() =>
                                                router.post(
                                                    `/services/${service.uuid}/databases`,
                                                    { name: found.service },
                                                    { preserveScroll: true },
                                                )
                                            }
                                        >
                                            Manage it
                                        </Button>
                                    )}
                                </div>
                            ))}
                            <p className="text-xs text-fg-subtle">
                                Databases in the file are managed when you save it, so backups dump them consistently
                                instead of copying raw files. The file itself is never changed behind your back.
                            </p>
                        </section>
                    </TabPanel>
                )}

                {tab === 'backups' && (
                    <TabPanel tab="backups">
                        <Backups
                            service={service}
                            backups={backups}
                            destinations={destinations}
                            timezone={timezone}
                            server={server}
                            servers={servers}
                            hasVolumes={stack.volumes.some((v) => v.kind === 'named')}
                            busy={busyReason}
                        />
                    </TabPanel>
                )}

                {tab === 'deployments' && (
                    <TabPanel tab="deployments">
                        <section className="card space-y-2">
                            {deployments.length === 0 && <p className="text-sm text-fg-subtle">None yet.</p>}
                            {deploymentPage.items.map((deployment, index) => (
                                <details key={deployment.id} open={index === 0} className="text-sm">
                                    <summary className="flex cursor-pointer items-center gap-3 py-1">
                                        <StatusDot
                                            status={deployment.status === 'running' ? 'deploying' : deployment.status}
                                        />
                                        <span className="font-medium">{deployment.action}</span>
                                        <span className="text-fg-muted">{deployment.status}</span>
                                        <Time
                                            value={deployment.created_at}
                                            className="ml-auto text-xs text-fg-subtle"
                                        />
                                    </summary>
                                    <pre className="mt-2 max-h-96 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                                        {deployment.log ?? 'Waiting…'}
                                    </pre>
                                </details>
                            ))}
                            <Pagination state={deploymentPage} label="Deployments" />
                        </section>
                    </TabPanel>
                )}
            </Tabs>

            <Dialog open={removing} onClose={() => setRemoving(false)} title={`Remove ${service.name}?`}>
                <Form action={`/services/${service.uuid}`} method="delete" className="space-y-3">
                    {({ processing }) => (
                        <>
                            <p className="text-sm text-fg-muted">
                                Removes the containers and network. Volumes stay unless you tick the box.
                            </p>
                            <label className="flex items-center gap-2 text-sm">
                                <Checkbox name="volumes" value="1" /> Also delete its named volumes (its data)
                            </label>
                            <label className="flex items-center gap-2 text-sm">
                                <Checkbox name="forget" value="1" /> Only remove it from the hub, touch nothing on the
                                machine
                            </label>
                            <Reason>{busyReason}</Reason>
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={() => setRemoving(false)}>
                                    Cancel
                                </Button>
                                <Button variant="danger" disabled={processing} reason={busyReason}>
                                    Remove service
                                </Button>
                            </div>
                        </>
                    )}
                </Form>
            </Dialog>
        </AppLayout>
    );
}

const tabKeys = ['overview', 'compose', 'domains', 'databases', 'backups', 'deployments'] as const;

interface DraftAnswer {
    compose: string;
    env: string;
    service: string;
    url_variable: string | null;
    engine: string;
    error: string | null;
}

type Draft = DraftAnswer & { revision: number };

const engines = [
    { key: 'postgres', label: 'PostgreSQL 18' },
    { key: 'mariadb', label: 'MariaDB 11.8' },
    { key: 'mysql', label: 'MySQL 8.4' },
    { key: 'mongodb', label: 'MongoDB 8.0' },
];

function AddDatabaseMenu({
    git,
    busy,
    apps,
    wireInto,
    onWireInto,
    onPick,
}: {
    git: boolean;
    busy: string | null;
    apps: string[];
    wireInto: string;
    onWireInto: (app: string) => void;
    onPick: (engine: string) => void;
}) {
    if (git) {
        return (
            <span className="text-xs text-fg-subtle" title="The file comes from the repository">
                Add databases in the repository&apos;s Compose file
            </span>
        );
    }

    return (
        <div className="flex flex-wrap items-center gap-2">
            {apps.length > 1 && (
                <label className="flex items-center gap-2 text-xs text-fg-muted">
                    Connect to
                    <select
                        className="input w-auto py-1 text-xs"
                        value={wireInto}
                        onChange={(e) => onWireInto(e.target.value)}
                    >
                        {apps.map((app) => (
                            <option key={app} value={app}>
                                {app}
                            </option>
                        ))}
                    </select>
                </label>
            )}
            <Menu
                label="Add a database"
                trigger={
                    <span className="flex items-center gap-2 text-sm">
                        <Icon name="add" />
                        {busy ? 'Adding…' : 'Add database'}
                        <Icon name="chevron" size={14} />
                    </span>
                }
            >
                {(close) =>
                    engines.map((engine) => (
                        <MenuItem
                            key={engine.key}
                            icon="backups"
                            onSelect={() => {
                                close();
                                onPick(engine.key);
                            }}
                        >
                            {engine.label}
                        </MenuItem>
                    ))
                }
            </Menu>
        </div>
    );
}

/** The end of a log, where a failure usually explains itself. */
function LogTail({ log }: { log: string | null }) {
    const lines = (log ?? 'Waiting…').trimEnd().split('\n');
    return (
        <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
            {lines.slice(-20).join('\n')}
        </pre>
    );
}

function Source({
    service,
    git,
    providers,
}: {
    service: ProjectService;
    git: GitSource | null;
    providers: GitProvider[];
}) {
    const [editing, setEditing] = useState(false);

    if (!git && providers.length === 0) {
        return null;
    }

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <h2 className="font-medium">Source</h2>
                {git ? (
                    <span className="text-sm text-fg-muted">
                        <span className="font-mono">{git.repository}</span> · {git.branch} ·{' '}
                        <span className="font-mono">{git.compose_path}</span>
                        {git.commit && <span className="font-mono text-fg-subtle"> @ {git.commit.slice(0, 12)}</span>}
                        {git.provider ? ` via ${git.provider.name}` : ' (its Git account is gone)'}
                    </span>
                ) : (
                    <span className="text-sm text-fg-subtle">Compose file edited here</span>
                )}
                <div className="ml-auto flex gap-2">
                    <button className="btn-ghost" onClick={() => setEditing(!editing)}>
                        {editing ? 'Cancel' : git ? 'Change' : 'Deploy from Git'}
                    </button>
                    {git && (
                        <button
                            className="btn-ghost"
                            onClick={() =>
                                void confirm('Stop deploying from Git? The current Compose file stays.').then(
                                    (yes) =>
                                        yes &&
                                        router.delete(`/services/${service.uuid}/git-source`, {
                                            preserveScroll: true,
                                        }),
                                )
                            }
                        >
                            Detach
                        </button>
                    )}
                </div>
            </div>

            {editing && (
                <Form
                    action={`/services/${service.uuid}/git-source`}
                    method="put"
                    className="space-y-3"
                    options={{ preserveScroll: true }}
                    onSuccess={() => setEditing(false)}
                >
                    {({ errors, processing }) => (
                        <>
                            <GitSourceFields
                                providers={providers}
                                errors={errors}
                                initial={
                                    git
                                        ? {
                                              provider: git.provider?.uuid,
                                              repository: git.repository,
                                              branch: git.branch,
                                              compose_path: git.compose_path,
                                          }
                                        : undefined
                                }
                            />
                            <button className="btn" disabled={processing}>
                                {processing ? 'Fetching…' : 'Save source'}
                            </button>
                        </>
                    )}
                </Form>
            )}

            {git && git.webhook_secret && (
                <div className="space-y-2 text-sm">
                    <p className="text-fg-muted">
                        Every deploy fetches the branch again. To redeploy on push, add a webhook in the repository
                        settings: payload URL and secret below, content type <code>application/json</code>, push events
                        only.
                    </p>
                    <label className="block">
                        <span className="label">Payload URL</span>
                        <input
                            className="input font-mono text-xs"
                            readOnly
                            value={git.webhook_url}
                            onFocus={(e) => e.target.select()}
                        />
                    </label>
                    <label className="block">
                        <span className="label">Secret</span>
                        <input
                            className="input font-mono text-xs"
                            readOnly
                            value={git.webhook_secret}
                            onFocus={(e) => e.target.select()}
                        />
                    </label>
                    <p className="text-xs text-fg-subtle">
                        GitHub can only deliver it if this hub is reachable from the internet at that address. A Forgejo
                        on your own network can reach it directly.
                    </p>
                </div>
            )}
        </section>
    );
}

function Backups({
    service,
    backups,
    destinations,
    timezone,
    server,
    servers,
    hasVolumes,
    busy,
}: {
    service: ProjectService;
    backups: Backup[];
    destinations: number;
    timezone: string;
    server: Server | null;
    servers: Server[];
    hasVolumes: boolean;
    busy: string | null;
}) {
    const blocked =
        destinations === 0 ? 'Add an S3 destination first.' : !hasVolumes ? 'No named volumes to back up.' : null;
    const page = usePagination(backups, 'service-backups');

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-medium">Backups</h2>
                <Button
                    className="ml-auto"
                    reason={busy ?? blocked}
                    onClick={() => router.post(`/services/${service.uuid}/backups`, {}, { preserveScroll: true })}
                >
                    Back up now
                </Button>
            </div>
            {/* No S3 destination has its own warning below. */}
            {destinations > 0 && <Reason>{blocked}</Reason>}
            {destinations === 0 && (
                <p className="text-sm text-warning">
                    Backups need an S3 destination.{' '}
                    <Link href="/s3" className="underline">
                        Configure one
                    </Link>{' '}
                    to turn them on.
                </p>
            )}
            {destinations === 1 && (
                <p className="text-xs text-fg-subtle">
                    Only one destination: if it is lost, so are the backups. A second one gets a copy automatically.
                </p>
            )}

            <BackupScheduleForm
                action={`/services/${service.uuid}/backup-schedule`}
                schedule={service.backup_schedule}
                keep={service.backup_keep}
                hour={service.backup_hour}
                timezone={timezone}
            >
                Running containers stop while their volumes are copied, then start again; uploads happen after that.
                Older backups beyond the number kept are deleted from every destination.
            </BackupScheduleForm>

            {backups.length === 0 && <p className="text-sm text-fg-subtle">No backups yet.</p>}
            {page.items.map((backup) => (
                <details key={backup.uuid} className="border-t border-line pt-2 text-sm">
                    <summary className="flex cursor-pointer flex-wrap items-center gap-3">
                        <StatusDot status={backup.status === 'running' ? 'deploying' : backup.status} />
                        <Time value={backup.created_at} className="text-fg" />
                        <span className="text-fg-subtle">{backup.trigger}</span>
                        {backup.status === 'succeeded' ? (
                            <span className="text-fg-subtle">{backup.size}</span>
                        ) : (
                            <span className={backup.status === 'failed' ? 'text-danger' : 'text-fg-muted'}>
                                {statusLabel(backup.status)}
                            </span>
                        )}
                        <span className="ml-auto flex flex-wrap gap-2 text-xs">
                            {backup.copies.map((copy) => (
                                <span
                                    key={copy.destination}
                                    title={copy.detail ?? undefined}
                                    className={copy.status === 'failed' ? 'text-danger' : 'text-fg-muted'}
                                >
                                    {copy.destination}: {copy.status}
                                </span>
                            ))}
                        </span>
                    </summary>
                    {backup.copies
                        .filter((copy) => copy.status === 'failed' && copy.detail)
                        .map((copy) => (
                            <p key={copy.destination} className="mt-1 text-xs break-all text-danger">
                                {copy.destination}: {copy.detail}
                            </p>
                        ))}
                    <div className="mt-2 space-y-2">
                        <p className="font-mono text-xs text-fg-subtle">
                            {[...backup.volumes, ...backup.dumps.map((d) => `dump: ${d}`)].join(', ')}
                        </p>
                        {backup.status === 'succeeded' && (
                            <ConfirmForm
                                action={`/backups/${backup.uuid}/restores`}
                                method="post"
                                className="flex flex-wrap items-end gap-2"
                                options={{ preserveScroll: true }}
                                question={`Replace ${service.name}'s volumes with this backup? Its current data is overwritten.`}
                                confirmLabel="Restore"
                            >
                                {({ processing }) => (
                                    <>
                                        <select
                                            name="server"
                                            className="input w-auto"
                                            defaultValue={server?.uuid ?? 'local'}
                                        >
                                            <option value="local">This machine</option>
                                            {servers.map((s) => (
                                                <option key={s.uuid} value={s.uuid}>
                                                    {s.name}
                                                </option>
                                            ))}
                                        </select>
                                        <Button variant="ghost" disabled={processing} reason={busy}>
                                            Restore here
                                        </Button>
                                    </>
                                )}
                            </ConfirmForm>
                        )}
                        <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                            {backup.log ?? 'Waiting…'}
                        </pre>
                    </div>
                </details>
            ))}
            <Pagination state={page} label="Backups" />
        </section>
    );
}

function SignInPanel({ service, signIn }: { service: ProjectService; signIn: SignIn }) {
    const linked = signIn.installs.find((install) => install.uuid === signIn.linked);

    return (
        <section className="card space-y-3">
            <h2 className="font-medium">Single sign-on</h2>
            {signIn.installs.length === 0 ? (
                <p className="text-sm text-fg-subtle">
                    Install Authentik from the catalog on any project page, and {signIn.client} can sign in through it.
                </p>
            ) : (
                <>
                    <p className="text-sm text-fg-muted">
                        {linked
                            ? `${signIn.client} signs in through ${linked.name}. Authentik's admins are admins here too.`
                            : `${signIn.client} uses its own login. Link it and people sign in with their Authentik account; Authentik's admins become admins here.`}
                    </p>
                    <Form
                        action={`/services/${service.uuid}/sign-in`}
                        method="post"
                        options={{ preserveScroll: true }}
                        className="flex flex-wrap items-end gap-3"
                    >
                        {({ errors, processing }) => (
                            <>
                                <label className="min-w-56">
                                    <span className="label">Authentik</span>
                                    <select
                                        name="authentik"
                                        className="input"
                                        defaultValue={signIn.linked ?? undefined}
                                    >
                                        {signIn.installs.map((install) => (
                                            <option key={install.uuid} value={install.uuid}>
                                                {install.name} ({install.project})
                                            </option>
                                        ))}
                                    </select>
                                    {errors.authentik && <p className="error">{errors.authentik}</p>}
                                </label>
                                <button className="btn" disabled={processing}>
                                    {linked ? 'Link again' : 'Sign in through Authentik'}
                                </button>
                                {linked && (
                                    <button
                                        type="button"
                                        className="btn-ghost"
                                        onClick={() =>
                                            router.delete(`/services/${service.uuid}/sign-in`, { preserveScroll: true })
                                        }
                                    >
                                        Use its own login
                                    </button>
                                )}
                            </>
                        )}
                    </Form>
                    <p className="text-xs text-fg-subtle">
                        Authentik's address (its ROOT_URL) must open in your browser and from {signIn.client}'s server,
                        so give Authentik a domain first.
                    </p>
                </>
            )}
        </section>
    );
}

function Domains({
    service,
    domains,
    proxies,
    installs,
}: {
    service: ProjectService;
    domains: DomainRow[];
    proxies: ProxyChoice[];
    installs: AuthentikInstall[];
}) {
    const [protocol, setProtocol] = useState<'http' | 'tcp' | 'udp'>('http');
    const [wireguardOnly, setWireguardOnly] = useState(false);
    const [hostname, setHostname] = useState('');
    const scope: Scope = wireguardOnly ? 'internal' : (reachFor(hostname) ?? 'public');
    const raw = protocol !== 'http';
    const local = scope !== 'public';
    const page = usePagination(domains, 'service-domains');

    return (
        <section className="card space-y-3">
            <h2 className="font-medium">Domains</h2>
            {domains.length === 0 && <p className="text-sm text-fg-subtle">No domains yet.</p>}
            {page.items.map(({ domain, server, proxy_status, records, authentik }) => (
                <div
                    key={domain.uuid}
                    className="flex items-start gap-3 border-t border-line pt-3 text-sm first-of-type:border-0 first-of-type:pt-0"
                >
                    <span className="mt-1.5 shrink-0">
                        <StatusDot status={proxy_status} />
                    </span>
                    <div className="min-w-0 flex-1 space-y-1">
                        {domain.protocol !== 'http' ? (
                            <p className="font-mono">
                                {domain.hostname}:{domain.public_port}
                            </p>
                        ) : (
                            <p>
                                <a
                                    href={`https://${domain.hostname}`}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="font-mono text-accent-ink hover:underline"
                                >
                                    https://{domain.hostname}
                                </a>
                            </p>
                        )}
                        <p className="text-xs text-fg-subtle">
                            {domain.protocol.toUpperCase()} → port {domain.port} via {server},{' '}
                            {scopeLabel[domain.scope]}
                            {domain.proxied && ', Cloudflare proxied'} ·{' '}
                            {domain.scope !== 'public'
                                ? 'answered by the hub DNS'
                                : records.length > 0
                                  ? `DNS: ${records.join(', ')}`
                                  : 'DNS managed by you'}
                        </p>
                        {domain.protocol === 'http' && installs.length > 0 && (
                            <select
                                aria-label={`Sign-in in front of ${domain.hostname}`}
                                className="input w-auto max-w-full py-1 text-xs"
                                value={authentik ?? ''}
                                onChange={(e) =>
                                    router.put(
                                        `/service-domains/${domain.uuid}/guard`,
                                        { authentik: e.target.value },
                                        { preserveScroll: true },
                                    )
                                }
                            >
                                <option value="">Open to everyone</option>
                                {installs.map((install) => (
                                    <option key={install.uuid} value={install.uuid}>
                                        Sign in with {install.name}
                                    </option>
                                ))}
                            </select>
                        )}
                    </div>
                    {domain.managed ? (
                        <span
                            className="shrink-0 text-xs text-fg-subtle"
                            title="The hub gave the service this name. It goes when the service is removed."
                        >
                            Kept by the hub
                        </span>
                    ) : (
                        <button
                            className="tap shrink-0 text-xs text-danger hover:underline"
                            onClick={() =>
                                void confirm(`Remove ${domain.hostname}?`).then(
                                    (yes) =>
                                        yes &&
                                        router.delete(`/service-domains/${domain.uuid}`, {
                                            preserveScroll: true,
                                        }),
                                )
                            }
                        >
                            Remove
                        </button>
                    )}
                </div>
            ))}
            <Pagination state={page} label="Domains" />

            {proxies.length === 0 ? (
                <p className="text-sm text-fg-subtle">Install a reverse proxy first, on the Proxy page.</p>
            ) : (
                <Form
                    action={`/services/${service.uuid}/domains`}
                    method="post"
                    resetOnSuccess
                    onSuccess={() => setHostname('')}
                    options={{ preserveScroll: true }}
                    className="grid gap-3 border-t border-line pt-3 sm:grid-cols-6"
                >
                    {({ errors, processing }) => (
                        <>
                            <label className="flex items-center gap-2 self-end pb-2 text-sm">
                                <Checkbox
                                    name="wireguard_only"
                                    value="1"
                                    checked={wireguardOnly}
                                    onCheckedChange={(checked) => {
                                        setWireguardOnly(checked);
                                        if (checked && protocol === 'udp') setProtocol('tcp');
                                    }}
                                />{' '}
                                WireGuard only
                            </label>
                            <label className="sm:col-span-2">
                                <span className="label">Hostname</span>
                                {scope === 'internal' ? (
                                    <input
                                        className="input"
                                        value={service.internal_host ?? 'assigned on attach'}
                                        disabled
                                        readOnly
                                    />
                                ) : (
                                    <input
                                        name="hostname"
                                        className="input"
                                        placeholder="web.example.com or mail.lan"
                                        value={hostname}
                                        onChange={(e) => setHostname(e.target.value)}
                                        required
                                    />
                                )}
                                {!wireguardOnly && reachFor(hostname) && (
                                    <p className="mt-1 text-xs text-fg-subtle">Reach: {scopeLabel[scope]}</p>
                                )}
                                {errors.hostname && <p className="error">{errors.hostname}</p>}
                            </label>
                            <label>
                                <span className="label">Type</span>
                                <select
                                    name="protocol"
                                    className="input"
                                    value={protocol}
                                    onChange={(e) => setProtocol(e.target.value as 'http' | 'tcp' | 'udp')}
                                >
                                    <option value="http">HTTPS</option>
                                    <option value="tcp">Raw TCP</option>
                                    <option value="udp" disabled={wireguardOnly}>
                                        Raw UDP
                                    </option>
                                </select>
                                {errors.protocol && <p className="error">{errors.protocol}</p>}
                            </label>
                            <label>
                                <span className="label">Service port</span>
                                <input name="port" type="number" min={1} max={65535} className="input" required />
                                {errors.port && <p className="error">{errors.port}</p>}
                            </label>
                            <label className="sm:col-span-2">
                                <span className="label">Proxy</span>
                                <select name="proxy" className="input">
                                    {proxies.map((proxy) => (
                                        <option key={proxy.uuid} value={proxy.uuid}>
                                            {proxy.server}
                                            {scope === 'lan'
                                                ? ` (${proxy.lan_address ?? 'no LAN address'})`
                                                : proxy.address
                                                  ? ` (${proxy.address})`
                                                  : ''}
                                        </option>
                                    ))}
                                </select>
                                {errors.proxy && <p className="error">{errors.proxy}</p>}
                            </label>
                            {raw ? (
                                <>
                                    <label>
                                        <span className="label">Public port</span>
                                        <input
                                            name="public_port"
                                            type="number"
                                            min={1}
                                            max={65535}
                                            className="input"
                                            placeholder="same"
                                        />
                                        {errors.public_port && <p className="error">{errors.public_port}</p>}
                                    </label>
                                    {!local && (
                                        <label className="sm:col-span-2">
                                            <span className="label">SRV service (optional)</span>
                                            <input name="srv_service" className="input" placeholder="minecraft" />
                                            {errors.srv_service && <p className="error">{errors.srv_service}</p>}
                                        </label>
                                    )}
                                </>
                            ) : local ? null : (
                                <label className="flex items-center gap-2 text-sm sm:col-span-3">
                                    <Checkbox name="proxied" value="1" /> Cloudflare proxy (set SSL to Full (strict))
                                </label>
                            )}
                            <p className="text-xs text-fg-subtle sm:col-span-6">
                                Service port is the port the service publishes on its server (8080 for
                                &quot;8080:80&quot;).{' '}
                                {raw
                                    ? local
                                        ? 'The port only listens on the proxy’s LAN or WireGuard address.'
                                        : 'Raw ports skip TLS and are never Cloudflare proxied.'
                                    : local
                                      ? 'Signed by the hub’s own authority: install it once per device from the Domains page.'
                                      : 'Names in a connected DNS account get a wildcard certificate from the hub; others get one from the proxy.'}
                            </p>
                            <div className="sm:col-span-6">
                                <button className="btn" disabled={processing}>
                                    {processing ? 'Attaching…' : 'Attach domain'}
                                </button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </section>
    );
}
