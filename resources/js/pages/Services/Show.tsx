import { Form, router } from '@inertiajs/react';
import { useRef, useState } from 'react';

import BackupsTab from '@/components/services/BackupsTab';
import ComposeTab from '@/components/services/ComposeTab';
import type { BackupState, DetectedDatabase } from '@/components/services/DatabasesBlock';
import { usePlanForm } from '@/components/services/BackupPlanForm';
import DeployStanding, { isAboutPorts } from '@/components/services/DeployStanding';
import DeploymentsTab from '@/components/services/DeploymentsTab';
import MachineName from '@/components/servers/MachineName';
import ServiceDetailsDialog from '@/components/services/ServiceDetailsDialog';
import UploadBackupDialog from '@/components/services/UploadBackupDialog';
import DomainsTab from '@/components/services/DomainsTab';
import type { DomainRow, SignIn } from '@/components/services/DomainsTab';
import OverviewTab from '@/components/services/OverviewTab';
import type { ContainersAnswer } from '@/components/services/OverviewTab';
import LiveStatus from '@/components/services/LiveStatus';
import { useComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import DeployDraftDialog from '@/components/services/compose/DeployDraftDialog';
import { BLANK, stopQuestion } from '@/components/services/shared';
import type { StackInfo } from '@/components/services/shared';
import { useServiceTexts } from '@/components/services/useServiceTexts';
import KeptBackups from '@/components/services/KeptBackups';
import { Checkbox } from '@/components/ui/base/checkbox';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Tabs, { TabPanel, useTab } from '@/components/ui/Tabs';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import type { EngineChoice } from '@/lib/engines';
import { sourceOf } from '@/lib/textDraft';
import { useFollow } from '@/lib/useFollow';
import { useUnanswered } from '@/lib/useUnanswered';
import { isOff } from '@/lib/workload';
import type { GitProvider, GitSource, Project, ProjectService, Server } from '@/types';
import type { ComposeBlock } from '@/types/compose';
import type { Seen } from '@/types/health';
import { useOutcome } from '@/components/services/useOutcome';
import type { Outcome } from '@/components/services/useOutcome';
import type { BackupPlan } from '@/types/backups';
import type { ThisMachine } from '@/types/inventories';
import type { ImageStandings } from '@/types/maintenance';
import type { BackupRow, DeploymentRow, LatestDeployment, Paged, WaitsFor } from '@/types/history';

export default function ServiceShow({
    service,
    blank,
    outcome,
    app_icon,
    project,
    server,
    this_machine,
    target,
    env,
    env_opened,
    stack,
    compose_services,
    compose_version,
    updates,
    detected,
    engines,
    variables,
    activity,
    latest_deployment,
    undeployed,
    deployments,
    backup_plan,
    backups,
    destinations,
    timezone,
    servers,
    domains,
    sign_in,
    git,
    git_providers,
    containers,
}: {
    service: ProjectService & { seen?: Seen | null };
    /** It has no Compose file yet, so there is nothing to deploy. */
    blank: boolean;
    /** Null while something is being done to it, or when nothing ever was. */
    outcome: Outcome | null;
    /** The logo of the catalog app it is, drawn while nobody chose an icon. */
    app_icon: `brand:${string}` | null;
    project: Project;
    server: Server | null;
    this_machine: ThisMachine;
    target: string;
    env: string;
    env_opened: string;
    stack: StackInfo;
    compose_services: ComposeBlock[];
    /** The hub's mark for `service.compose` as it is now. */
    compose_version: string;
    updates: ImageStandings;
    detected: DetectedDatabase[];
    engines: EngineChoice[];
    variables: string[];
    /** `finishing`: deployed, and the hub still sets something up in it. */
    activity: {
        deploying: boolean;
        backing_up: boolean;
        finishing: boolean;
        /** An uploaded backup is on its way to the storage, which nothing has to wait for. */
        storing_upload: boolean;
        waits_for: WaitsFor | null;
    };
    latest_deployment: LatestDeployment | null;
    /** The Compose services only the saved file has; null while what is saved is what runs. */
    undeployed: string[] | null;
    deployments: Paged<DeploymentRow>;
    backup_plan: BackupPlan;
    backups: Paged<BackupRow>;
    destinations: string[];
    timezone: string;
    servers: Server[];
    domains: DomainRow[];
    sign_in: SignIn;
    git: GitSource | null;
    git_providers: GitProvider[];
    /** Deferred: its machine is asked once the page is there. */
    containers?: ContainersAnswer;
}) {
    const waitsFor = activity.waits_for;
    const busyReason = waitsFor?.refusal
        ? `A deploy can't end, because ${waitsFor.machine} refuses: ${waitsFor.refusal} Clear that on the machine. The hub tries again every minute.`
        : waitsFor
          ? `A deploy waits for ${waitsFor.machine}. The hub finishes or undoes it as soon as the machine answers. If it is gone for good, restore a backup on another one, or remove the service from the hub.`
          : activity.deploying
            ? doing(latest_deployment?.action)
            : activity.backing_up
              ? 'A backup or restore is running. Deploy, Stop, backups and Remove return when it finishes.'
              : null;
    useFollow(busyReason !== null || activity.finishing || activity.storing_upload, [
        'service',
        'outcome',
        'env',
        'env_opened',
        'blank',
        'stack',
        'compose_services',
        'compose_version',
        'git',
        'activity',
        'latest_deployment',
        'undeployed',
        'deployments',
        'backup_plan',
        'backups',
    ]);

    useOutcome(activity.deploying ? (latest_deployment?.action ?? 'deploy') : null, outcome);

    const post = (path: string) => router.post(path, {}, { preserveScroll: true });
    const stop = async () => {
        if (await confirm(stopQuestion(service.name), { action: 'Stop' })) post(`/services/${service.uuid}/stops`);
    };
    const address = bestAddress(domains);
    const [tab, setTab] = useTab(tabKeys, 'overview');
    // A reload of the whole page asks the machine anew; what it said before stays until it answers.
    const answered = useRef(containers);
    if (containers) answered.current = containers;
    const unanswered = useUnanswered('containers');
    const backupState: BackupState = !backup_plan.enabled ? 'off' : destinations.length === 0 ? 'nowhere' : 'on';
    const openDeployments = () => {
        setTab('deployments', { push: true });
        // The card that was pressed is gone; its tab takes the focus.
        requestAnimationFrame(() => document.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus());
    };
    const [removing, setRemoving] = useState(false);
    /** The backup whose restore dialog is open. */
    const [restoring, setRestoring] = useState<string | null>(null);
    const [editing, setEditing] = useState(false);
    const texts = useServiceTexts({
        service: service.uuid,
        source: sourceOf(git),
        saved: { compose: service.compose, compose_version, env, env_opened },
    });
    const hasDraft = texts.dirty.compose || texts.dirty.env || texts.opening;
    // A file that was only typed so far can still be saved on the way.
    const undeployable = busyReason ?? (blank && !texts.dirty.compose ? BLANK : null);
    const deploy = () => post(`/services/${service.uuid}/deployments`);
    const planForm = usePlanForm(backup_plan);
    // A deploy changes both, so nothing is said of them while one runs.
    const isSettled = !activity.deploying && !waitsFor;
    const waitsForDeploy = isSettled && undeployed ? undeployed : null;
    // The first card of the Overview says it with its reason.
    const isToldByCard = tab === 'overview' && !blank && latest_deployment?.status === 'failed';
    const [askingDeploy, setAskingDeploy] = useState(false);
    // Asked about here: a deploy says too what is against the draft.
    const read = useComposeBlocks({
        service: service.uuid,
        texts,
        saved: { blocks: compose_services, warnings: stack.warnings, ports: stack.ports, error: stack.error },
        seenIn: askingDeploy ? 'question' : tab === 'compose' ? 'tab' : null,
    });
    // Mounted once it was opened: the editors are heavy, and their undo survives a look at another tab.
    const [composed, setComposed] = useState(false);
    if (tab === 'compose' && !composed) setComposed(true);

    return (
        <AppLayout
            title={service.name}
            crumbs={[{ label: project.name, href: `/projects/${project.uuid}` }, { label: service.name }]}
        >
            <PageHeader
                icon={app_icon ?? 'services'}
                look={service}
                title={service.name}
                description={
                    <>
                        {service.summary && <p className="mb-1 wrap-anywhere">{service.summary}</p>}
                        {/* On a phone each fact has its line, with the name between the two links. */}
                        <span className="tap-links max-md:flex max-md:flex-col max-md:gap-1.5 max-md:pb-0.5">
                            <span>
                                <LiveStatus status={service.status} seen={service.seen} /> on{' '}
                                <MachineName server={server} />
                            </span>
                            <span className="max-md:hidden"> · </span>
                            <span className="font-mono text-xs">{service.app_name}</span>
                            {address && (
                                <>
                                    <span className="max-md:hidden"> · </span>
                                    <a
                                        href={`https://${address}`}
                                        target="_blank"
                                        rel="noreferrer"
                                        className="self-start font-mono text-xs wrap-anywhere text-accent-ink hover:underline"
                                    >
                                        {address}
                                        <span className="sr-only"> (opens in a new tab)</span>
                                    </a>
                                </>
                            )}
                        </span>
                    </>
                }
                actions={
                    <>
                        <Button
                            // While the Compose tab holds a draft, saving it comes first.
                            variant={hasDraft && tab === 'compose' ? 'ghost' : 'primary'}
                            reason={undeployable}
                            onClick={() => (hasDraft ? setAskingDeploy(true) : deploy())}
                        >
                            {service.status === 'new' ? 'Deploy' : 'Redeploy'}
                        </Button>
                        <Button
                            variant="ghost"
                            reason={busyReason ?? (isOff(service.status) ? 'It is not running.' : null)}
                            onClick={() => void stop()}
                        >
                            Stop
                        </Button>
                        <Menu label={`Actions for ${service.name}`}>
                            {(close) => (
                                <>
                                    <MenuItem
                                        icon="rename"
                                        onSelect={() => {
                                            close();
                                            setEditing(true);
                                        }}
                                    >
                                        Edit details
                                    </MenuItem>
                                    <MenuSeparator />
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
                                </>
                            )}
                        </Menu>
                    </>
                }
            />
            <Reason>{undeployable}</Reason>
            <ServiceDetailsDialog
                service={service}
                fallback={app_icon ?? 'services'}
                open={editing}
                onClose={() => setEditing(false)}
            />

            <UploadBackupDialog
                service={service}
                onRestore={(backup) => {
                    setTab('backups', { push: true });
                    setRestoring(backup);
                }}
            />

            <DeployDraftDialog
                open={askingDeploy}
                texts={texts}
                blank={blank}
                ports={texts.dirty.compose || texts.dirty.env ? read.ports : []}
                waits={read.waits}
                onClose={() => setAskingDeploy(false)}
                onDeploy={deploy}
                onRefused={() => setTab('compose')}
            />

            <Tabs
                label="Service sections"
                value={tab}
                onChange={(key) => setTab(key)}
                tabs={[
                    { key: 'overview', label: 'Overview' },
                    { key: 'compose', label: 'Compose', note: hasDraft ? 'Draft' : undefined },
                    { key: 'deployments', label: 'Deployments' },
                    { key: 'domains', label: 'Domains', count: domains.length },
                    { key: 'backups', label: 'Backups', note: planForm.dirty ? 'Not saved' : undefined },
                ]}
            >
                {isSettled && !isToldByCard && (
                    <DeployStanding
                        latest={latest_deployment}
                        undeployed={undeployed !== null}
                        explained={
                            tab === 'deployments'
                                ? ''
                                : tab === 'compose' && isAboutPorts(latest_deployment, read.ports)
                                  ? 'The reason is under the Compose file.'
                                  : undefined
                        }
                        onDeployments={openDeployments}
                    />
                )}

                {tab === 'overview' && (
                    <TabPanel tab="overview">
                        {blank && hasDraft ? (
                            <EmptyState icon="services" title="Your draft is not saved yet">
                                <p>Save it on the Compose tab, then deploy it.</p>
                                <div className="mt-4">
                                    <Button type="button" variant="ghost" onClick={() => setTab('compose')}>
                                        Open the draft
                                    </Button>
                                </div>
                            </EmptyState>
                        ) : blank ? (
                            <EmptyState icon="services" title="Nothing to run yet">
                                <p>Write a Compose file for it, or take one from a Git repository.</p>
                                <div className="mt-4">
                                    <Button type="button" variant="ghost" onClick={() => setTab('compose')}>
                                        Open Compose
                                    </Button>
                                </div>
                            </EmptyState>
                        ) : (
                            <OverviewTab
                                service={service}
                                machine={server?.name ?? this_machine?.name ?? 'this machine'}
                                target={target}
                                containers={answered.current}
                                latest={latest_deployment}
                                undeployed={waitsForDeploy ?? []}
                                stack={stack}
                                updates={updates}
                                detected={detected}
                                backups={backupState}
                                latestBackup={backup_plan.latest}
                                hasStorage={destinations.length > 0}
                                unanswered={unanswered}
                                deploying={activity.deploying && !waitsFor}
                                busy={busyReason !== null}
                                onCompose={() => setTab('compose', { push: true })}
                                onDeployments={openDeployments}
                            />
                        )}
                    </TabPanel>
                )}

                {composed && (
                    <TabPanel tab="compose" keepMounted>
                        <ComposeTab
                            service={service}
                            texts={texts}
                            undeployed={waitsForDeploy !== null}
                            read={read}
                            updates={updates}
                            busy={busyReason !== null}
                            variables={variables}
                            engines={engines}
                            git={git}
                            providers={git_providers}
                        />
                    </TabPanel>
                )}

                {tab === 'deployments' && (
                    <TabPanel tab="deployments">
                        <DeploymentsTab deployments={deployments} busy={busyReason} />
                    </TabPanel>
                )}

                {tab === 'domains' && (
                    <TabPanel tab="domains">
                        <DomainsTab service={service} machine={target} domains={domains} signIn={sign_in} />
                    </TabPanel>
                )}

                {tab === 'backups' && (
                    <TabPanel tab="backups">
                        <BackupsTab
                            service={service}
                            project={project}
                            plan={backup_plan}
                            form={planForm}
                            backups={backups}
                            destinations={destinations}
                            timezone={timezone}
                            server={server}
                            servers={servers}
                            busy={busyReason}
                            waitsFor={waitsFor}
                            hasDraft={hasDraft}
                            restoring={restoring}
                            onRestore={setRestoring}
                        />
                    </TabPanel>
                )}
            </Tabs>

            <Dialog open={removing} onClose={() => setRemoving(false)} title={`Remove ${service.name}?`}>
                <Form action={`/services/${service.uuid}`} method="delete" className="space-y-3">
                    {({ processing }) => (
                        <>
                            {waitsFor ? (
                                <>
                                    <input type="hidden" name="forget" value="1" />
                                    <p className="text-sm text-fg-muted">
                                        The service is only removed from the hub, because{' '}
                                        <Breakable>{waitsFor.machine}</Breakable>{' '}
                                        {waitsFor.refusal ? 'refuses to end its deploy' : 'does not answer'}. Its
                                        containers and volumes stay on the machine.
                                    </p>
                                    {waitsFor.refusal && <Reason>{waitsFor.refusal}</Reason>}
                                </>
                            ) : (
                                <>
                                    <p className="text-sm text-fg-muted">
                                        Removes the containers and network. Volumes stay unless you tick the box.
                                    </p>
                                    <label className="flex items-center gap-2 text-sm">
                                        <Checkbox name="volumes" value="1" /> Also delete its named volumes (its data)
                                    </label>
                                    <label className="flex items-center gap-2 text-sm">
                                        <Checkbox name="forget" value="1" /> Only remove it from the hub, touch nothing
                                        on the machine
                                    </label>
                                </>
                            )}
                            <KeptBackups stored={backup_plan.stored} />
                            <Reason>{waitsFor ? null : busyReason}</Reason>
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={() => setRemoving(false)}>
                                    Cancel
                                </Button>
                                <Button variant="danger" disabled={processing} reason={waitsFor ? null : busyReason}>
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

/** Where people most likely open it: on the internet, else at home, else over WireGuard. */
function bestAddress(domains: DomainRow[]): string | undefined {
    const reaches = ['public', 'lan', 'internal'];
    return domains
        .map(({ domain }) => domain)
        .filter(({ protocol }) => protocol === 'http')
        .sort((a, b) => reaches.indexOf(a.scope) - reaches.indexOf(b.scope))[0]?.hostname;
}

/** Why nothing else can start while the hub is at the service. */
function doing(action = 'deploy'): string {
    switch (action) {
        case 'stop':
            return 'It is being stopped. Deploy, backups and Remove return when it has stopped.';
        case 'restore':
            return 'A backup is being restored. Deploy, Stop, backups and Remove return when it finishes.';
        case 'remove':
            return 'It is being removed.';
        default:
            return 'A deployment is running. Deploy, Stop, backups and Remove return when it finishes.';
    }
}

/** An address of a tab that is gone, such as `databases`, opens the Overview. */
const tabKeys = ['overview', 'compose', 'deployments', 'domains', 'backups'] as const;
