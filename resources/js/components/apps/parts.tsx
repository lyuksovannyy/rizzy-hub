import { usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

import { OwnMachine } from '@/components/servers/MachineName';
import EntityName from '@/components/ui/EntityName';
import Status, { statusLabel } from '@/components/ui/Status';
import { isWorking } from '@/lib/workload';
import type { AppInstall, CatalogApp, Machine, OpenRegistration, SignInState, SignOn, Topology } from '@/types/apps';

/** How many copies there may be, and where. */
export const ruleLabel: Record<Topology, string> = {
    single: 'One per hub',
    per_server: 'One per server',
    core_with_outposts: 'One core, outposts on other servers',
};

export const signOnLabel: Record<SignOn, string> = {
    provider: 'Is the sign-in for other apps',
    oidc: 'Can sign in through Authentik',
    guard: 'Can sit behind an Authentik sign-in',
    none: 'Nobody signs in to it',
};

export const registrationTitle = (registration: OpenRegistration) =>
    registration.certain ? 'Registration is open' : 'Registration may be open';

/** Where an app is looked after: a page of its own, or its page in the catalog. */
export const homeOf = (app: CatalogApp) => app.page ?? `/apps/${app.key}`;

/** Its page in the catalog; Authentik's is the Single sign-on page. */
export const detailOf = (app: CatalogApp) => (app.sign_on === 'provider' ? homeOf(app) : `/apps/${app.key}`);

/** Why the app can't be installed anywhere now, or null when some machine can take it. */
export function installBlocked(app: CatalogApp): string | null {
    if (app.blocked) return app.blocked;

    return app.hosts.some((host) => !host.reason) ? null : 'No machine can take it right now.';
}

/** Why the main T3 Code can't be opened now, or null when a pairing link would work. */
export function openBlocked({ status, url }: AppInstall): string | null {
    if (status === 'deploying' || status === 'updating') return 'Opens once the deployment finishes.';
    if (status !== 'running') return "It isn't running. Deploy it on its service page.";

    return url ? null : 'It has no address yet. Add a domain on its service page.';
}

/** Why machines without a copy can't take one, a line each. The reasons name the machine. */
export const refusals = (app: CatalogApp) =>
    app.hosts
        .filter((host) => host.reason && !app.installs.some((install) => install.host.key === host.key))
        .map((host) => host.reason!);

const moving = (install: AppInstall) => isWorking(install.status);

/** Follows installs that are starting or going away, by asking for the `prop` that holds them. */
export function useFollowInstalls(installs: AppInstall[], prop: string) {
    const active = installs.some(moving);
    const { start, stop } = usePoll(3000, { only: [prop] }, { autoStart: false });

    useEffect(() => {
        if (active) start();
        else stop();
    }, [active, start, stop]);
}

export function MachineName({ machine, linked = false }: { machine: Machine; linked?: boolean }) {
    const href = linked && machine.server ? `/servers/${machine.server}` : null;

    return machine.local ? (
        <OwnMachine name={machine.name} look={machine} href={href} />
    ) : (
        <EntityName name={machine.name} look={machine} fallback="servers" href={href} />
    );
}

/** What the Sign-in columns can say, worst first. */
const signInStates = [
    'failed',
    'needs-attention',
    'wiring',
    'queued',
    'not_wired',
    'waiting_for_authentik',
    'wired',
    'not_supported',
];

/** With what an app as a whole and an Authentik itself can say. */
export const signInOptions = [...signInStates, 'partial', 'ready', 'incomplete', 'suspended'].map((value) => ({
    value,
    label: statusLabel(value),
}));

/** One that works but needs a look isn't shown as fine. */
export const signInOf = ({ state, problem }: SignInState) => (state === 'wired' && problem ? 'needs-attention' : state);

/** One copy's sign-in. A problem is told in full on the Single sign-on page, and on hover here. */
export function SignIn({ signIn }: { signIn: SignInState | null }) {
    if (!signIn) return <span className="whitespace-nowrap text-fg-muted">Needs a public domain</span>;

    return (
        <span title={signIn.problem ?? undefined}>
            <Status value={signInOf(signIn)} />
        </span>
    );
}

/** The sign-in of all copies as one status: their own when they agree, else the worst that needs
 * somebody, or partial, with how many are connected. */
export function appSignIn(app: CatalogApp): { value: string; detail?: string } | null {
    // An outpost is a part of Authentik, which nobody signs in to.
    const states = app.installs.flatMap(({ role, sign_in }) =>
        role === 'outpost' || !sign_in ? [] : [signInOf(sign_in)],
    );
    if (states.length === 0) return null;
    if (new Set(states).size === 1) return { value: states[0] };
    const troubled = signInStates.slice(0, 2).find((state) => states.includes(state));
    const wired = app.installs.filter((install) => install.sign_in?.state === 'wired').length;

    return { value: troubled ?? 'partial', detail: `${wired} of ${states.length} connected` };
}
