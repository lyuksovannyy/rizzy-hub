import { Link, router, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';
import type { FormEvent, ReactNode } from 'react';

import Field from '@/components/Field';
import { MachineName, ruleLabel } from '@/components/apps/parts';
import { problemWith } from '@/components/network/hostnames';
import type { HostnameOptions } from '@/components/network/hostnames';
import HostnameField from '@/components/network/HostnameField';
import { useHostnames } from '@/components/network/useHostnames';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { BrandIcon } from '@/components/ui/Icon';
import Status from '@/components/ui/Status';
import { confirmDraft } from '@/lib/deployDraft';
import { reachFor } from '@/lib/reach';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';
import type { AppHost, AppInstall, CatalogApp, ProxyOption } from '@/types/apps';

type Step = 'where' | 'review' | 'progress';

/** How asking for the install on one machine went; the service itself says the rest. */
type Attempt = { state: 'waiting' | 'sending' | 'sent' } | { state: 'refused'; reason: string };

interface Choice {
    hosts: string[];
    hostname: string;
    /** What Garage is asked for. */
    storage: Storage;
}

interface Storage {
    name: string;
    bucket: string;
    port: string;
}

/** Garage is a unit of its own on a server, no service: the hub knows it as an S3 destination. */
const isStorage = (app: CatalogApp) => app.key === 'garage';

/** It lends its name to its first host name, and has none yet. */
const namesakeOf = (app: CatalogApp) => ({ uuid: null, name: app.name, internal_host: null });

/** Installs an app in three steps: where, a last look, and how it goes on each machine. */
export default function InstallDialog({
    app,
    proxies,
    username,
    open,
    onClose,
}: {
    app: CatalogApp;
    proxies: ProxyOption[];
    /** The admin the hub makes in Forgejo. */
    username: string;
    open: boolean;
    onClose: () => void;
}) {
    const free = app.hosts.filter((host) => !host.reason);
    const several = app.topology === 'per_server';
    const fresh = (): Choice => ({
        hosts: !several || free.length === 1 ? free.slice(0, 1).map((host) => host.key) : [],
        hostname: '',
        storage: { name: 's3', bucket: 'backups', port: '3900' },
    });
    const [step, setStep] = useState<Step>('where');
    const [choice, setChoice] = useState(fresh);
    const [attempts, setAttempts] = useState<Record<string, Attempt>>({});
    const [errors, setErrors] = useState<Record<string, string>>({});
    const body = useRef<HTMLDivElement>(null);
    const shown = useRef<Step>(step);

    // Reopened after a finished install it starts over; closed halfway it goes on where it was.
    const sending = Object.values(attempts).some(({ state }) => state === 'waiting' || state === 'sending');
    useEffect(() => {
        if (open && !sending) {
            setStep('where');
            setChoice(fresh());
            setAttempts({});
            setErrors({});
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [open]);

    // The button that was pressed is gone, so the new step takes the focus.
    useEffect(() => {
        if (shown.current !== step && open) body.current?.focus();
        shown.current = step;
    }, [step, open]);

    const mark = (key: string, attempt: Attempt) => setAttempts((current) => ({ ...current, [key]: attempt }));

    const install = async (keys: string[]) => {
        setErrors({});
        setAttempts((current) => ({
            ...current,
            ...Object.fromEntries(keys.map((key) => [key, { state: 'waiting' } as Attempt])),
        }));
        setStep('progress');
        // One after the other: Inertia cancels a visit when the next one starts.
        for (const key of keys) {
            await new Promise<void>((done) => {
                let answered = false;
                router.post(
                    `/apps/${app.key}/installs`,
                    {
                        server: key,
                        ...(choice.hostname.trim() && !several ? { hostname: choice.hostname.trim() } : {}),
                        ...(isStorage(app) ? choice.storage : {}),
                    },
                    {
                        preserveScroll: true,
                        preserveState: true,
                        onStart: () => mark(key, { state: 'sending' }),
                        onSuccess: () => {
                            answered = true;
                            mark(key, { state: 'sent' });
                        },
                        onError: (refused) => {
                            answered = true;
                            if (['hostname', 'name', 'bucket', 'port'].some((field) => refused[field])) {
                                setErrors(refused);
                                setAttempts({});
                                setStep('where');
                                return;
                            }
                            mark(key, {
                                state: 'refused',
                                reason: refused.server ?? Object.values(refused)[0] ?? 'The hub refused it.',
                            });
                        },
                        onFinish: () => {
                            if (!answered) {
                                mark(key, { state: 'refused', reason: 'The hub gave no answer. Try again.' });
                            }
                            done();
                        },
                    },
                );
            });
        }
    };

    const { options, failed } = useHostnames(choice.hosts[0] ?? null, null, {
        open: open && !several && proxies.length > 0,
    });
    const reach = reachFor(choice.hostname);
    const refusal =
        !several && options
            ? (problemWith(choice.hostname, options, namesakeOf(app), { internal: false, finished: true }) ??
              (reach && options.serving?.[reach].problem))
            : null;
    const chosen = app.hosts.filter((host) => choice.hosts.includes(host.key));
    const steps: Record<Step, ReactNode> = {
        where: (
            <Where
                app={app}
                names={proxies.length > 0 && !several ? { options, failed } : null}
                several={several}
                choice={choice}
                errors={errors}
                onChange={(change) => {
                    setErrors({});
                    setChoice((current) => ({ ...current, ...change }));
                }}
                onCancel={onClose}
                onNext={() => {
                    if (choice.hosts.length === 0) setErrors({ server: 'Pick at least one server.' });
                    else if (refusal) setErrors({ hostname: refusal });
                    else setStep('review');
                }}
            />
        ),
        review: (
            <Review
                app={app}
                hosts={chosen}
                domain={several || !choice.hostname.trim() ? null : choice.hostname.trim()}
                proxy={reach && options?.serving?.[reach].server}
                storage={isStorage(app) ? choice.storage : null}
                username={username}
                onBack={() => setStep('where')}
                onInstall={() => void install(choice.hosts)}
            />
        ),
        progress: (
            <Progress
                app={app}
                hosts={app.hosts.filter((host) => host.key in attempts)}
                attempts={attempts}
                onRetry={(key) => void install([key])}
                busy={sending}
                onClose={onClose}
            />
        ),
    };

    return (
        <Dialog
            open={open}
            onClose={onClose}
            icon={<BrandIcon name={app.key} size={28} className="shrink-0" />}
            title={`Install ${app.name}`}
            description={`${ruleLabel[app.topology]}.`}
            // The button that opened it may be gone once the app is installed.
            // A link can open it too, so what had the focus before may be nothing.
            finalFocus={() =>
                (step === 'progress' ? null : document.getElementById('install-app')) ?? document.getElementById('main')
            }
        >
            <div ref={body} key={step} tabIndex={-1} className="animate-fade outline-none">
                {steps[step]}
            </div>
        </Dialog>
    );
}

const storageFields: { key: keyof Storage; label: string; maxLength?: number; inputMode?: 'numeric' }[] = [
    { key: 'name', label: 'Name', maxLength: 32 },
    { key: 'bucket', label: 'Bucket', maxLength: 63 },
    { key: 'port', label: 'Port', inputMode: 'numeric' },
];

function Where({
    app,
    names,
    several,
    choice,
    errors,
    onChange,
    onCancel,
    onNext,
}: {
    app: CatalogApp;
    /** What its domain may be; null when it can't get one here. */
    names: { options: HostnameOptions | null; failed: boolean } | null;
    several: boolean;
    choice: Choice;
    errors: Record<string, string>;
    onChange: (change: Partial<Choice>) => void;
    onCancel: () => void;
    onNext: () => void;
}) {
    const free = app.hosts.filter((host) => !host.reason).map((host) => host.key);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        onNext();
    };
    const pick = (key: string, on: boolean) =>
        onChange({ hosts: several ? free.filter((k) => (k === key ? on : choice.hosts.includes(k))) : [key] });

    return (
        <form onSubmit={submit} className="space-y-4" noValidate>
            <fieldset aria-describedby={errors.server ? 'install-server-error' : undefined}>
                <legend className="label">{several ? 'Servers' : 'Server'}</legend>
                <ul className="divide-y divide-line border-y border-line">
                    {app.hosts.map((host) => (
                        <HostChoice
                            key={host.key}
                            host={host}
                            several={several}
                            checked={choice.hosts.includes(host.key)}
                            onPick={(on) => pick(host.key, on)}
                        />
                    ))}
                </ul>
                {several && free.length > 1 && (
                    <button
                        type="button"
                        className="tap mt-2 text-sm text-accent-ink hover:underline"
                        onClick={() => onChange({ hosts: choice.hosts.length === free.length ? [] : free })}
                    >
                        {choice.hosts.length === free.length ? 'Clear the choice' : `Pick all ${free.length}`}
                    </button>
                )}
                {errors.server && (
                    <p id="install-server-error" role="alert" className="error">
                        {errors.server}
                    </p>
                )}
            </fieldset>

            {names && (
                <HostnameField
                    label="Domain (optional)"
                    placeholder={`${app.key}.example.com`}
                    service={namesakeOf(app)}
                    options={names.options}
                    failed={names.failed}
                    value={choice.hostname}
                    onChange={(hostname) => onChange({ hostname })}
                    internal={false}
                    error={errors.hostname}
                />
            )}

            {isStorage(app) && (
                <div className="grid gap-3 sm:grid-cols-3">
                    {storageFields.map(({ key, label, ...field }) => (
                        <Field
                            key={key}
                            label={label}
                            name={key}
                            autoComplete="off"
                            {...field}
                            value={choice.storage[key]}
                            onChange={(event) =>
                                onChange({ storage: { ...choice.storage, [key]: event.target.value } })
                            }
                            error={errors[key]}
                        />
                    ))}
                </div>
            )}

            <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" onClick={onCancel}>
                    Cancel
                </Button>
                <Button>Review</Button>
            </div>
        </form>
    );
}

/** One machine an app can go on, with the reason when it can't. */
export function HostChoice({
    host,
    several,
    checked,
    onPick,
}: {
    host: AppHost & { note?: string | null };
    several: boolean;
    checked: boolean;
    onPick: (on: boolean) => void;
}) {
    const disabled = host.reason !== null;

    return (
        <li>
            <label
                className={cn(
                    'flex min-h-11 items-start gap-3 py-2.5 text-sm',
                    disabled ? 'cursor-not-allowed' : 'cursor-pointer',
                )}
            >
                {several ? (
                    <Checkbox checked={checked} disabled={disabled} onCheckedChange={onPick} />
                ) : (
                    <input
                        type="radio"
                        name="server"
                        value={host.key}
                        checked={checked}
                        disabled={disabled}
                        onChange={() => onPick(true)}
                        className="size-5 shrink-0 accent-inverse disabled:opacity-50 pointer-coarse:size-6"
                    />
                )}
                <span className="min-w-0 flex-1 space-y-0.5">
                    <span className="flex flex-wrap items-center justify-between gap-x-3">
                        <span className={cn('font-medium', disabled && 'text-fg-muted')}>
                            <MachineName machine={host} />
                        </span>
                        {host.status && (
                            <span className="text-xs text-fg-muted">
                                <Status value={host.status} kind="server" />
                            </span>
                        )}
                    </span>
                    {(host.reason ?? host.note) && (
                        <span className="block text-xs text-fg-muted">{host.reason ?? host.note}</span>
                    )}
                </span>
            </label>
        </li>
    );
}

function Review({
    app,
    hosts,
    domain,
    proxy,
    storage,
    username,
    onBack,
    onInstall,
}: {
    app: CatalogApp;
    hosts: AppHost[];
    domain: string | null;
    proxy?: string | null;
    storage: Storage | null;
    username: string;
    onBack: () => void;
    onInstall: () => void;
}) {
    const facts: [string, ReactNode][] = [
        [
            'Runs on',
            <ul key="hosts">
                {hosts.map((host) => (
                    <li key={host.key}>
                        <MachineName machine={host} />
                    </li>
                ))}
            </ul>,
        ],
        [
            'Address',
            storage ? (
                `Port ${storage.port} on the server's WireGuard address, so the hub's own machine must be on WireGuard too`
            ) : domain ? (
                <>
                    <span className="font-mono wrap-anywhere">https://{domain}</span>
                    {proxy && `, served by the proxy on ${proxy}`}
                </>
            ) : app.topology === 'per_server' ? (
                'A .internal name, reachable over WireGuard'
            ) : (
                'The first free port on its machine. You can add a domain later.'
            ),
        ],
        [
            storage ? 'Sign-in' : 'First sign-in',
            app.key === 'forgejo' ? (
                <>
                    The hub makes the admin <span className="font-mono wrap-anywhere">{username}</span> and puts its
                    password in the service&apos;s environment, as <span className="font-mono">ADMIN_PASSWORD</span>.
                    Registration starts closed.
                </>
            ) : (
                app.first_login
            ),
        ],
    ];

    return (
        <div className="space-y-4">
            <dl className="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-[auto_minmax(0,1fr)]">
                {facts.map(([label, value]) => (
                    <div key={label} className="contents">
                        <dt className="text-fg-muted max-sm:-mb-2">{label}</dt>
                        <dd className="min-w-0">{value}</dd>
                    </div>
                ))}
            </dl>
            <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" onClick={onBack}>
                    Back
                </Button>
                <Button type="button" onClick={onInstall}>
                    {hosts.length > 1 ? `Install on ${hosts.length} servers` : `Install ${app.name}`}
                </Button>
            </div>
        </div>
    );
}

function Progress({
    app,
    hosts,
    attempts,
    busy,
    onRetry,
    onClose,
}: {
    app: CatalogApp;
    hosts: AppHost[];
    attempts: Record<string, Attempt>;
    /** An install is still being asked for. */
    busy: boolean;
    onRetry: (key: string) => void;
    onClose: () => void;
}) {
    return (
        <div className="space-y-4">
            <ul className="divide-y divide-line border-y border-line" aria-live="polite">
                {hosts.map((host) => (
                    <HostProgress
                        key={host.key}
                        app={app}
                        host={host}
                        attempt={attempts[host.key]}
                        busy={busy}
                        onRetry={() => onRetry(host.key)}
                    />
                ))}
            </ul>
            {hosts.some((host) => progressOf(app, host, attempts[host.key]).status !== 'failed') && (
                <p className="text-sm text-fg-muted">
                    {isStorage(app)
                        ? 'This can take a minute on each server. Stay on this page until it is done.'
                        : 'The first start downloads the images and can take a few minutes. It goes on when you close this.'}
                </p>
            )}
            <div className="flex justify-end">
                <Button type="button" onClick={onClose}>
                    Close
                </Button>
            </div>
        </div>
    );
}

function progressOf(app: CatalogApp, host: AppHost, attempt: Attempt): { install?: AppInstall; status: string } {
    if (attempt.state === 'waiting') return { status: 'waiting' };
    if (attempt.state === 'refused') return { status: 'failed' };
    const install = attempt.state === 'sent' ? app.installs.find(({ host: at }) => at.key === host.key) : undefined;

    // Just recorded, its deploy is about to start.
    return { install, status: !install || install.status === 'new' ? 'installing' : install.status };
}

function HostProgress({
    app,
    host,
    attempt,
    busy,
    onRetry,
}: {
    app: CatalogApp;
    host: AppHost;
    attempt: Attempt;
    busy: boolean;
    onRetry: () => void;
}) {
    const account = usePage<SharedProps>().props.auth?.id ?? 0;
    const [redeploying, setRedeploying] = useState(false);
    const { install, status } = progressOf(app, host, attempt);
    const reason = attempt.state === 'refused' ? attempt.reason : install?.failure;
    const retry = async () => {
        if (!install) {
            onRetry();
            return;
        }
        if (!isStorage(app) && !(await confirmDraft(account, install.uuid))) return;
        router.post(
            isStorage(app) ? `/s3/${install.uuid}/checks` : `/services/${install.uuid}/deployments`,
            {},
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setRedeploying(true),
                onFinish: () => setRedeploying(false),
            },
        );
    };

    return (
        <li className="space-y-1.5 py-3 text-sm">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <span className="min-w-0 flex-1 font-medium">
                    <MachineName machine={host} />
                </span>
                <Status value={status} />
            </div>
            {status === 'failed' && reason && <p className="wrap-anywhere text-danger">{reason}</p>}
            {(install || status === 'failed') && (
                <div className="flex flex-wrap items-center gap-3">
                    {status === 'failed' && (
                        <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            disabled={busy || redeploying}
                            onClick={() => void retry()}
                        >
                            Try again
                        </Button>
                    )}
                    {install && (
                        <Link href={install.page} className="tap text-accent-ink hover:underline">
                            {isStorage(app)
                                ? 'Open S3 storage'
                                : status === 'failed'
                                  ? 'See the log'
                                  : 'Open the service'}
                        </Link>
                    )}
                </div>
            )}
        </li>
    );
}
